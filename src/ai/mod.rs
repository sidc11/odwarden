//! The AI review: which questions are asked, how they run, and what comes back.
//!
//! Until findings are confirmed by a second step, they are only a preview: they
//! are no [`crate::finding::Finding`], never block and are not saved as issues.

mod claude_code;
mod context;
mod process;
pub mod prompt;
pub mod provider;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::checks::hints::Hint;
use crate::checks::secrets;
use crate::config::{AiConfig, Config};
use crate::finding::{Severity, path_as_text};
use crate::git::Repo;
use crate::git::snapshot::{File, Scope, Snapshot};
use crate::index::Index;
use crate::rules::{Pack, mapping};

pub use claude_code::ClaudeCode;
use prompt::Job;
use provider::{Failure, Provider, Request, Usage};

/// Questions that run at the same time.
const PARALLEL: usize = 3;
/// A change that needs more is not reviewed completely.
const MAX_JOBS: usize = 12;

/// What happened with the AI review.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Done,
    /// Switched off with `--local` or in the settings.
    Off,
    /// No file in the change needs it.
    NotNeeded,
    /// Proven problems have to be fixed first.
    Skipped,
    /// The daily token limit is reached.
    Budget,
    /// Something went wrong, or the change is too large.
    Incomplete,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Off => "off",
            Self::NotNeeded => "not_needed",
            Self::Skipped => "skipped",
            Self::Budget => "budget",
            Self::Incomplete => "incomplete",
        }
    }
}

/// The result for the report.
#[derive(Debug, Serialize)]
pub struct Review {
    pub status: Status,
    /// Why it is not complete, for the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What the AI said, which nothing has confirmed.
    pub unconfirmed_preview: Vec<Suggestion>,
}

impl Review {
    pub fn without_calls(status: Status) -> Self {
        Self {
            status,
            reason: None,
            unconfirmed_preview: Vec::new(),
        }
    }
}

/// A finding of the AI before anything confirmed it. Deliberately not a
/// `Finding`, so that it cannot block or be saved as one.
#[derive(Clone, Debug, Serialize)]
pub struct Suggestion {
    pub rule: String,
    pub rule_title: String,
    pub rule_url: String,
    pub severity: Severity,
    #[serde(serialize_with = "path_as_text")]
    pub file: PathBuf,
    pub line: u32,
    pub problem: String,
    pub failure: String,
    pub fix: String,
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

/// Everything that is needed to ask, so that the code can be dropped.
#[derive(Default)]
pub struct Plan {
    jobs: Vec<Job>,
    /// Files that need a review and do not get one, with the reason.
    left_out: Vec<String>,
}

/// Decides what to ask. Uses the index only for code around the change, so a
/// missing index or an unreadable file there never stops a review.
pub fn plan(
    repo: &Repo,
    config: &Config,
    scope: &Scope,
    snapshot: &Snapshot,
    hints: &[Hint],
    index: Option<&Index>,
    pack: &Pack,
) -> Plan {
    let mut left_out = Vec::new();
    let mut files: Vec<&File> = Vec::new();
    for file in &snapshot.files {
        if !mapping::is_reviewed(&file.path) || file.hunks().is_empty() {
            continue;
        }
        // The previous version counts too, because removed lines are shown.
        let old = file.previous.as_ref();
        if secrets::is_in(&file.content) || old.is_some_and(|old| secrets::is_in(&old.content)) {
            left_out.push(format!(
                "{}: contains a secret, so it was not sent to the AI",
                file.path.display()
            ));
            continue;
        }
        files.push(file);
    }
    let related = index
        .filter(|_| !files.is_empty())
        .and_then(|index| context::find(repo, config, scope, snapshot, index).ok())
        .unwrap_or_default();
    Plan {
        jobs: prompt::jobs(&files, hints, &related, pack),
        left_out,
    }
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    pub fn left_out(&self) -> &[String] {
        &self.left_out
    }
}

/// Asks everything in the plan. `used_today` is only counted when there is a
/// daily limit.
pub fn review(
    mut plan: Plan,
    provider: &dyn Provider,
    config: &AiConfig,
    pack: &Pack,
    used_today: u64,
    stop: &AtomicBool,
) -> (Review, Vec<Call>) {
    let is_too_large = plan.jobs.len() > MAX_JOBS;
    plan.jobs.truncate(MAX_JOBS);
    let state = Mutex::new(State {
        todo: plan.jobs.into(),
        used: used_today,
        ..State::default()
    });
    let work = || {
        loop {
            let job = {
                let mut state = state.lock().expect("no worker panics");
                if state.halted || stop.load(Ordering::Relaxed) || state.todo.is_empty() {
                    return;
                }
                if config
                    .daily_token_limit
                    .is_some_and(|limit| state.used >= limit)
                {
                    state.over_budget = true;
                    return;
                }
                state.todo.pop_front().expect("checked before")
            };
            let (call, answer) = ask(&job, provider, config, stop);
            let mut state = state.lock().expect("no worker panics");
            state.used += tokens(&call.usage);
            state.calls.push(call);
            match answer {
                Ok(answer) => {
                    let (found, all_valid) = suggestions(&job, &answer, pack);
                    state.found.extend(found);
                    if !all_valid {
                        let failure = Failure::BadResponse("a part of it is not valid".to_owned());
                        state.failures.push(failure);
                    }
                }
                Err(failure) => {
                    state.halted |= failure.is_general();
                    state.failures.push(failure);
                }
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..PARALLEL {
            scope.spawn(work);
        }
    });
    let mut state = state.into_inner().expect("no worker panics");
    state.found.sort_by(|a, b| {
        (a.severity, &a.file, a.line, &a.rule).cmp(&(b.severity, &b.file, b.line, &b.rule))
    });
    state
        .found
        .dedup_by(|a, b| (&a.file, a.line, &a.rule) == (&b.file, b.line, &b.rule));
    // The most general reason explains the most.
    let failure = state.failures.iter().find(|failure| failure.is_general());
    let failure = failure.or(state.failures.first());
    let (status, reason) = if stop.load(Ordering::Relaxed) {
        (Status::Incomplete, Some(Failure::Stopped.message()))
    } else if let Some(failure) = failure {
        (Status::Incomplete, Some(failure.message()))
    } else if state.over_budget {
        let reason = "the daily token limit is reached (`daily_token_limit`)";
        (Status::Budget, Some(reason.to_owned()))
    } else if is_too_large {
        let reason = "the change is too large, only a part of it was reviewed";
        (Status::Incomplete, Some(reason.to_owned()))
    } else {
        (Status::Done, None)
    };
    let review = Review {
        status,
        reason,
        unconfirmed_preview: state.found,
    };
    (review, state.calls)
}

#[derive(Default)]
struct State {
    todo: VecDeque<Job>,
    calls: Vec<Call>,
    found: Vec<Suggestion>,
    failures: Vec<Failure>,
    used: u64,
    /// The remaining questions would fail too.
    halted: bool,
    over_budget: bool,
}

/// What counts for the daily limit. Text read from the cache costs almost
/// nothing and is left out.
pub fn tokens(usage: &Usage) -> u64 {
    usage.input + usage.output + usage.cache_write
}

fn ask(
    job: &Job,
    provider: &dyn Provider,
    config: &AiConfig,
    stop: &AtomicBool,
) -> (Call, Result<Value, Failure>) {
    let start = Instant::now();
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let reply = provider.ask(
        &Request {
            system: &job.system,
            prompt: &job.prompt,
            schema: &job.schema(),
            model: &config.model,
            timeout: Duration::from_secs(config.timeout_sec),
        },
        stop,
    );
    let error = reply.answer.as_ref().err();
    let call = Call {
        check: job.pass.name(),
        system: job.system.clone(),
        prompt: job.prompt.clone(),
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

/// The findings in an answer, and whether all of them could be used.
fn suggestions(job: &Job, answer: &Value, pack: &Pack) -> (Vec<Suggestion>, bool) {
    #[derive(Deserialize)]
    struct Item {
        rule: String,
        severity: Severity,
        file: String,
        line: u32,
        problem: String,
        failure: String,
        fix: String,
    }
    let Some(items) = answer["findings"].as_array() else {
        return (Vec::new(), false);
    };
    let read = |item: &Value| {
        let item = Item::deserialize(item).ok()?;
        let rule = job.rules.iter().find(|rule| rule.id == item.rule)?;
        // Only files that were sent; the answer names them as they were shown.
        let file = job
            .files
            .iter()
            .find(|file| crate::report::printable(&file.to_string_lossy()) == item.file)?;
        (item.line > 0).then(|| Suggestion {
            rule: rule.id.clone(),
            rule_title: rule.title.clone(),
            rule_url: pack.address(rule),
            severity: item.severity,
            file: file.clone(),
            line: item.line,
            problem: item.problem,
            failure: item.failure,
            fix: item.fix,
        })
    };
    let found: Vec<Suggestion> = items.iter().filter_map(read).collect();
    let all_valid = found.len() == items.len();
    (found, all_valid)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use serde_json::json;

    use super::provider::Reply;
    use super::*;

    /// Answers every question in the same way.
    struct Fake {
        answer: Result<Value, Failure>,
        asked: AtomicUsize,
    }

    impl Provider for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }

        fn ask(&self, _: &Request, _: &AtomicBool) -> Reply {
            self.asked.fetch_add(1, Ordering::Relaxed);
            let usage = Usage {
                input: 100,
                ..Usage::default()
            };
            Reply {
                raw: "raw".into(),
                usage,
                answer: self.answer.clone(),
            }
        }
    }

    fn run(
        code: &str,
        answer: Result<Value, Failure>,
        limit: Option<u64>,
    ) -> (Review, Vec<Call>, usize) {
        let pack = Pack::shipped().unwrap();
        let file = File::new("a/models/a.py".into(), code.into(), None);
        let plan = Plan {
            jobs: prompt::jobs(&[&file], &[], &[], &pack),
            left_out: Vec::new(),
        };
        let fake = Fake {
            answer,
            asked: AtomicUsize::new(0),
        };
        let mut config = AiConfig::default();
        config.daily_token_limit = limit;
        let (review, calls) = review(plan, &fake, &config, &pack, 0, &AtomicBool::new(false));
        (review, calls, fake.asked.into_inner())
    }

    fn finding(rule: &str, file: &str, line: i64) -> Value {
        json!({"rule": rule, "severity": "blocker", "file": file, "line": line, "quote": "x",
               "problem": "p", "failure": "f", "fix": "x"})
    }

    #[test]
    fn answers_are_linked_to_the_official_rule() {
        let rule = "odoo-security/dont-over-sudo";
        let answer = json!({"findings": [finding(rule, "a/models/a.py", 1)]});
        let (review, calls, _) = run("x = 1\n", Ok(answer), None);
        // The other two passes did not send this rule, so it is not valid there.
        assert_eq!(calls.len(), 3);
        assert_eq!(review.unconfirmed_preview.len(), 1);
        assert_eq!(
            review.unconfirmed_preview[0].rule_url,
            "https://github.com/odoo/odoo/blob/fc9151d7c79e4a6131099de3fc0ab7d52b25fd9b/skills/\
             odoo-security/SKILL.md#dont-over-sudo"
        );
    }

    #[test]
    fn invented_files_rules_and_lines_are_dropped() {
        let answer = json!({"findings": [
            finding("odoo-security/dont-over-sudo", "b.py", 1),
            finding("my/rule", "a/models/a.py", 1),
            finding("odoo-security/dont-over-sudo", "a/models/a.py", 0),
            {"rule": 1},
        ]});
        let (review, ..) = run("x = 1\n", Ok(answer), None);
        assert!(review.unconfirmed_preview.is_empty());
        assert_eq!(review.status, Status::Incomplete);
    }

    #[test]
    fn a_daily_limit_stops_asking() {
        let empty = Ok(json!({"findings": []}));
        let large: String = (0..20_000).map(|n| format!("x{n} = {n}\n")).collect();
        let (review, _, asked) = run(&large, empty.clone(), Some(250));
        assert_eq!(review.status, Status::Budget);
        assert!(asked < 6, "{asked}");
        let (review, _, asked) = run(&large, empty, None);
        assert_eq!(asked, MAX_JOBS);
        assert!(review.reason.unwrap().contains("too large"));
    }

    #[test]
    fn a_general_failure_is_not_repeated() {
        let large: String = (0..20_000).map(|n| format!("x{n} = {n}\n")).collect();
        let (review, calls, asked) = run(&large, Err(Failure::UsageLimit), None);
        assert!(asked <= PARALLEL + 2, "{asked}");
        assert_eq!(calls.len(), asked);
        assert_eq!(calls[0].status, "usage_limit");
        assert_eq!(review.status, Status::Incomplete);
    }
}
