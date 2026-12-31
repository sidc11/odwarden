//! Asks questions: several at the same time, within the daily limit, and only
//! when the answer is not known already.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::prompt;
use super::provider::{Failure, Provider, Request, Usage};
use crate::checks::secrets;
use crate::config::AiConfig;
use crate::policy::identity::digest;

/// Questions that run at the same time.
pub const PARALLEL: usize = 3;
/// Time until a question looks again if there is money for it.
const WAIT: Duration = Duration::from_millis(50);
const TOKEN_LIMIT: &str = "the daily token limit is reached (`daily_token_limit`)";
const COST_LIMIT: &str = "the spending limit for one check is reached (`max_cost_usd`)";

pub struct Question {
    /// Kind of check, for the statistics.
    pub check: &'static str,
    pub system: String,
    pub prompt: String,
    pub schema: Value,
}

/// One question that was asked, for the record.
pub struct Call {
    pub check: &'static str,
    pub system: String,
    pub prompt: String,
    pub response: String,
    /// `ok`, or the name of the failure.
    pub status: &'static str,
    pub error: Option<String>,
    pub usage: Usage,
    /// Milliseconds since 1970.
    pub started_ms: i64,
    pub duration: Duration,
}

pub struct Answer {
    /// Recognizes the same question again.
    pub key: String,
    pub value: Value,
}

/// Gives the saved answer for a key.
pub type Memory<'a> = &'a dyn Fn(&str) -> Option<Value>;

/// Gets the kind of check, how many questions are answered, and how many there are.
pub type Progress<'a> = &'a (dyn Fn(&str, usize, usize) + Sync);

/// Everything about the questions of one scan.
pub struct Asker<'a> {
    provider: &'a dyn Provider,
    config: &'a AiConfig,
    memory: Memory<'a>,
    stop: &'a AtomicBool,
    progress: Progress<'a>,
    /// Tokens of today. Only counted when there is a daily limit.
    used: u64,
    /// The content of the project, when the AI can read it.
    pub project: Option<&'a str>,
    pub calls: Vec<Call>,
    pub failures: Vec<Failure>,
    /// Good answers that are not saved yet, by key.
    pub learned: Vec<(String, Value)>,
    /// Which limit is reached.
    pub over_budget: Option<&'static str>,
    /// Money for the questions of this scan, in US dollars.
    spent: f64,
    /// The remaining questions would fail too.
    halted: bool,
}

/// What the workers share.
struct Shared {
    todo: VecDeque<(usize, String, Question)>,
    answers: Vec<Option<Answer>>,
    calls: Vec<Call>,
    failures: Vec<Failure>,
    used: u64,
    halted: bool,
    over_budget: Option<&'static str>,
    spent: f64,
    /// What the questions that run now can cost at most.
    reserved: f64,
}

impl<'a> Asker<'a> {
    pub fn new(
        provider: &'a dyn Provider,
        config: &'a AiConfig,
        memory: Memory<'a>,
        used_today: u64,
        stop: &'a AtomicBool,
        progress: Progress<'a>,
    ) -> Self {
        Self {
            provider,
            config,
            memory,
            stop,
            progress,
            used: used_today,
            project: None,
            calls: Vec::new(),
            failures: Vec::new(),
            learned: Vec::new(),
            over_budget: None,
            spent: 0.0,
            halted: false,
        }
    }

    /// A key for everything that decides about an answer.
    pub fn key(&self, parts: &[&str]) -> String {
        let own = [prompt::VERSION, self.provider.name(), &self.config.model];
        // Another file of the project can change the answer of a deep review.
        digest(own.iter().chain(parts).chain(self.project.as_slice()))
    }

    pub fn recall(&self, key: &str) -> Option<Value> {
        (self.memory)(key)
    }

    /// Saves an answer, unless it was saved before.
    pub fn learn(&mut self, key: String, value: Value) {
        if self.recall(&key).is_none() {
            self.learned.push((key, value));
        }
    }

    /// The answers in the order of the questions; `None` for a question that
    /// failed or was not asked.
    pub fn ask(&mut self, questions: Vec<Question>) -> Vec<Option<Answer>> {
        let mut todo = VecDeque::new();
        let mut answers = Vec::new();
        for (number, question) in questions.into_iter().enumerate() {
            let schema = question.schema.to_string();
            let key = self.key(&[&question.system, &question.prompt, &schema]);
            let known = self.recall(&key);
            if known.is_none() {
                todo.push_back((number, key.clone(), question));
            }
            answers.push(known.map(|value| Answer { key, value }));
        }
        let total = todo.len();
        let report = self.progress;
        let tell = move |check: &str, done| report(check, done, total);
        if let Some((_, _, question)) = todo.front() {
            tell(question.check, 0);
        }
        let workers = PARALLEL.min(total);
        let progress = Mutex::new(Shared {
            todo,
            answers,
            calls: Vec::new(),
            failures: Vec::new(),
            used: self.used,
            halted: self.halted,
            over_budget: None,
            spent: self.spent,
            reserved: 0.0,
        });
        let (provider, config, stop) = (self.provider, self.config, self.stop);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| work(&progress, provider, config, stop, &tell));
            }
        });
        let done = progress.into_inner().expect("no worker panics");
        self.used = done.used;
        self.halted = done.halted;
        self.over_budget = self.over_budget.or(done.over_budget);
        self.spent = done.spent;
        self.calls.extend(done.calls);
        self.failures.extend(done.failures);
        done.answers
    }
}

fn work(
    progress: &Mutex<Shared>,
    provider: &dyn Provider,
    config: &AiConfig,
    stop: &AtomicBool,
    tell: &(dyn Fn(&str, usize) + Sync),
) {
    loop {
        let (number, key, question, reserved) = {
            let mut progress = progress.lock().expect("no worker panics");
            if progress.halted || stop.load(Ordering::Relaxed) || progress.todo.is_empty() {
                return;
            }
            let limit = config.daily_token_limit;
            if limit.is_some_and(|limit| progress.used >= limit) {
                progress.over_budget = Some(TOKEN_LIMIT);
                return;
            }
            let (_, _, next) = progress.todo.front().expect("checked before");
            let highest = provider.highest_cost(&request(next, config));
            if let Some(limit) = config.max_cost_usd
                && (progress.spent >= limit || progress.spent + progress.reserved + highest > limit)
            {
                if progress.reserved > 0.0 {
                    // The others usually cost much less than they could.
                    drop(progress);
                    std::thread::sleep(WAIT);
                    continue;
                }
                progress.over_budget = Some(COST_LIMIT);
                return;
            }
            progress.reserved += highest;
            let (number, key, question) = progress.todo.pop_front().expect("checked before");
            (number, key, question, highest)
        };
        let (call, answer) = ask(question, provider, config, stop);
        let mut progress = progress.lock().expect("no worker panics");
        progress.used += tokens(&call.usage);
        progress.reserved -= reserved;
        if progress.reserved < 1e-9 {
            progress.reserved = 0.0;
        }
        // Without an answer nobody knows what it cost.
        progress.spent += match &answer {
            Err(Failure::Timeout(_) | Failure::Offline | Failure::Stopped) => reserved,
            _ => call.usage.cost,
        };
        tell(call.check, progress.calls.len() + 1);
        progress.calls.push(call);
        match answer {
            Ok(value) => progress.answers[number] = Some(Answer { key, value }),
            Err(failure) => {
                progress.halted |= failure.is_general();
                progress.failures.push(failure);
            }
        }
    }
}

fn request<'a>(question: &'a Question, config: &'a AiConfig) -> Request<'a> {
    Request {
        system: &question.system,
        prompt: &question.prompt,
        schema: &question.schema,
        model: &config.model,
        timeout: Duration::from_secs(config.timeout_sec),
    }
}

/// What counts for the daily limit. Text read from the cache costs almost
/// nothing and is left out.
pub fn tokens(usage: &Usage) -> u64 {
    usage.input + usage.output + usage.cache_write
}

fn ask(
    question: Question,
    provider: &dyn Provider,
    config: &AiConfig,
    stop: &AtomicBool,
) -> (Call, Result<Value, Failure>) {
    let start = Instant::now();
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let reply = provider.ask(&request(&question, config), stop);
    let error = reply.answer.as_ref().err();
    let call = Call {
        check: question.check,
        system: question.system,
        prompt: question.prompt,
        response: secrets::redact(&reply.raw),
        status: error.map_or("ok", Failure::name),
        error: error.map(|error| secrets::redact(&error.message())),
        usage: reply.usage,
        started_ms: now.map_or(0, |time| {
            i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
        }),
        duration: start.elapsed(),
    };
    (call, reply.answer)
}
