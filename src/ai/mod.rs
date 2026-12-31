//! The AI review: which questions are asked, how they run, and what comes back.
//!
//! An answer passes two steps before anybody sees it: `validate` compares it
//! with the code, and `verify` asks a separate question that tries to disprove
//! it. Everything else is deleted.

pub mod ask;
pub mod claude_api;
pub mod claude_code;
mod context;
pub mod process;
pub mod prompt;
pub mod provider;
mod validate;
mod verify;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use serde_json::Value;

use crate::checks::hints::Hint;
use crate::checks::secrets;
use crate::config::{AiConfig, Config};
use crate::finding::Finding;
use crate::git::Repo;
use crate::git::snapshot::{File, Scope, Snapshot};
use crate::index::Index;
use crate::rules::{Pack, mapping};

use ask::{Asker, Memory, Question};
pub use ask::{Call, Progress};
pub use claude_api::ClaudeApi;
pub use claude_code::ClaudeCode;
use context::Related;
use prompt::Job;
use provider::{Failure, Provider};
pub use validate::Candidate;
pub use verify::{CHECK as VERIFICATION, Example, MAX_EXAMPLES};

/// A change that needs more questions is not reviewed completely.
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
    /// The daily token limit or the spending limit is reached.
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

    pub fn from_name(name: &str) -> Self {
        let all = [
            Self::Done,
            Self::Off,
            Self::NotNeeded,
            Self::Skipped,
            Self::Budget,
        ];
        let found = all.into_iter().find(|status| status.name() == name);
        found.unwrap_or(Self::Incomplete)
    }
}

/// What the report says about the review. The findings are in the report itself.
#[derive(Debug, Serialize)]
pub struct Review {
    pub status: Status,
    /// Why the review is not complete.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Every answer was known from an earlier scan of the same code.
    pub from_cache: bool,
}

impl Review {
    pub fn without_calls(status: Status) -> Self {
        Self {
            status,
            reason: None,
            from_cache: false,
        }
    }
}

/// What the user decided about earlier findings.
#[derive(Default)]
pub struct Known {
    /// Ids of findings that are wrong.
    pub wrong: HashSet<String>,
    /// The newest of them, for the question of step 2.
    pub examples: Vec<Example>,
}

/// Everything that comes out of a review.
pub struct Outcome {
    pub review: Review,
    /// Only what both steps confirmed.
    pub findings: Vec<Finding>,
    pub calls: Vec<Call>,
    /// Answers to save, by key.
    pub learned: Vec<(String, Value)>,
    /// What went into step 2. Only `odwarden eval` may use this, to measure
    /// what the step is worth.
    pub candidates: Vec<Candidate>,
}

/// Everything that is needed to ask, so that the code can be dropped.
#[derive(Default)]
pub struct Plan {
    jobs: Vec<Job>,
    related: Vec<Related>,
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
        related,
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

    /// The size of every question, in bytes.
    pub fn sizes(&self) -> impl Iterator<Item = usize> {
        let asked = self.jobs.iter().take(MAX_JOBS);
        asked.map(|job| job.system.len() + job.prompt.len())
    }
}

/// What a review needs besides the plan.
pub struct Setup<'a> {
    pub provider: &'a dyn Provider,
    pub config: &'a AiConfig,
    pub pack: &'a Pack,
    pub known: &'a Known,
    pub memory: Memory<'a>,
    /// Only counted when there is a daily limit.
    pub used_today: u64,
    pub stop: &'a AtomicBool,
    /// Told about every answer.
    pub progress: Progress<'a>,
    /// For a deep review: the fingerprint of the project that the AI can read.
    pub project: Option<&'a str>,
}

/// Asks everything in the plan and confirms the answers. `files` are the ones
/// the plan was made for.
pub fn review(mut plan: Plan, files: &[File], setup: &Setup) -> Outcome {
    let is_too_large = plan.jobs.len() > MAX_JOBS;
    plan.jobs.truncate(MAX_JOBS);
    let stop = setup.stop;
    let mut asker = Asker::new(
        setup.provider,
        setup.config,
        setup.memory,
        setup.used_today,
        stop,
        setup.progress,
    );
    asker.project = setup.project;
    if setup.project.is_some() {
        plan.jobs.iter_mut().for_each(Job::deep);
    }
    let questions = plan.jobs.iter().map(|job| Question {
        check: job.pass.name(),
        system: job.system.clone(),
        prompt: job.prompt.clone(),
        schema: job.schema(),
    });
    let answers = asker.ask(questions.collect());
    let mut candidates = Vec::new();
    for (job, answer) in plan.jobs.iter().zip(answers) {
        let Some(answer) = answer else { continue };
        match validate::candidates(job, &answer.value, files) {
            Some(found) => {
                candidates.extend(found);
                asker.learn(answer.key, answer.value);
            }
            None => asker.failures.push(Failure::BadResponse(
                "the findings do not have the right form".to_owned(),
            )),
        }
    }
    candidates.retain(|candidate| !setup.known.wrong.contains(&candidate.id));
    merge(&mut candidates);
    // Only files that were sent before are sent again.
    let sent: HashSet<_> = plan.jobs.iter().flat_map(|job| &job.files).collect();
    let sent: Vec<&File> = files
        .iter()
        .filter(|file| sent.contains(&file.path))
        .collect();
    let findings = verify::confirm(
        &candidates,
        &sent,
        &plan.related,
        &setup.known.examples,
        setup.pack,
        &mut asker,
    );
    // The most general reason explains the most.
    let failure = asker.failures.iter().find(|failure| failure.is_general());
    let failure = failure.or(asker.failures.first());
    let (status, reason) = if stop.load(Ordering::Relaxed) {
        (Status::Incomplete, Some(Failure::Stopped.message()))
    } else if let Some(failure) = failure {
        (Status::Incomplete, Some(failure.message()))
    } else if let Some(reason) = asker.over_budget {
        (Status::Budget, Some(reason.to_owned()))
    } else if is_too_large {
        let reason = "the change is too large, only a part of it was reviewed";
        (Status::Incomplete, Some(reason.to_owned()))
    } else {
        (Status::Done, None)
    };
    Outcome {
        review: Review {
            status,
            reason,
            from_cache: status == Status::Done && asker.calls.is_empty(),
        },
        findings,
        calls: asker.calls,
        learned: asker.learned,
        candidates,
    }
}

/// Sorts the findings and keeps one for the same rule and line. The same
/// problem under another rule is recognized in step 2.
fn merge(candidates: &mut Vec<Candidate>) {
    candidates.sort_by(|a, b| {
        (&a.file, a.line, &a.rule.id, a.severity).cmp(&(&b.file, b.line, &b.rule.id, b.severity))
    });
    candidates.dedup_by(|a, b| (&a.file, a.line, &a.rule.id) == (&b.file, b.line, &b.rule.id));
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::Mutex;

    use serde_json::json;

    use super::provider::{Reply, Request, Usage};
    use super::*;

    const RULE: &str = "odoo-security/dont-over-sudo";

    type Script = Box<dyn Fn(&Request) -> Result<Value, Failure> + Sync>;

    struct Fake {
        script: Script,
        asked: Mutex<Vec<String>>,
    }

    impl Provider for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }

        fn ask(&self, request: &Request, _: &AtomicBool) -> Reply {
            self.asked.lock().unwrap().push(request.prompt.to_owned());
            let usage = Usage {
                input: 100,
                ..Usage::default()
            };
            Reply {
                raw: "raw".into(),
                usage,
                answer: (self.script)(request),
            }
        }
    }

    /// Several scans of the same project, which share the saved answers.
    struct Project {
        fake: Fake,
        known: Known,
        limit: Option<u64>,
        saved: RefCell<HashMap<String, Value>>,
    }

    impl Project {
        fn new(script: impl Fn(&Request) -> Result<Value, Failure> + Sync + 'static) -> Self {
            Self {
                fake: Fake {
                    script: Box::new(script),
                    asked: Mutex::default(),
                },
                known: Known::default(),
                limit: None,
                saved: RefCell::default(),
            }
        }

        fn scan(&self, code: &str) -> Outcome {
            let pack = Pack::shipped().unwrap();
            let files = [File::new("a/models/a.py".into(), code.into(), None)];
            let plan = Plan {
                jobs: prompt::jobs(&[&files[0]], &[], &[], &pack),
                ..Plan::default()
            };
            let mut config = AiConfig::default();
            config.daily_token_limit = self.limit;
            let outcome = review(
                plan,
                &files,
                &Setup {
                    provider: &self.fake,
                    config: &config,
                    pack: &pack,
                    known: &self.known,
                    memory: &|key| self.saved.borrow().get(key).cloned(),
                    used_today: 0,
                    stop: &AtomicBool::new(false),
                    progress: &|_, _, _| {},
                    project: None,
                },
            );
            self.saved.borrow_mut().extend(outcome.learned.clone());
            outcome
        }

        fn asked(&self) -> usize {
            self.fake.asked.lock().unwrap().len()
        }
    }

    fn is_verification(request: &Request) -> bool {
        request.schema["properties"]["verdicts"].is_object()
    }

    fn finding(rule: &str, file: &str, line: i64, quote: &str) -> Value {
        json!({"rule": rule, "severity": "blocker", "file": file, "line": line, "quote": quote,
               "problem": "problem", "failure": "failure", "fix": "fix"})
    }

    /// The security pass finds these, and step 2 gives this verdict to all.
    fn finds(
        found: Vec<Value>,
        verdict: &'static str,
    ) -> impl Fn(&Request) -> Result<Value, Failure> + Sync + 'static {
        move |request| {
            Ok(if is_verification(request) {
                let count = request.prompt.matches("\nReport ").count();
                let verdicts = (1..=count).map(|report| {
                    json!({"report": report, "against": "x", "verdict": verdict,
                           "failure": "It fails.", "severity": "warning", "same_as": 0})
                });
                json!({"verdicts": verdicts.collect::<Vec<_>>()})
            } else if request.system.contains(&format!("<rule id=\"{RULE}\">")) {
                json!({"findings": found})
            } else {
                json!({"findings": []})
            })
        }
    }

    fn one() -> Vec<Value> {
        vec![finding(RULE, "a/models/a.py", 1, "self.sudo()")]
    }

    const CODE: &str = "x = self.sudo()\n";

    #[test]
    fn a_confirmed_finding_is_linked_to_the_official_rule() {
        let project = Project::new(finds(one(), "confirmed"));
        let outcome = project.scan(CODE);
        assert_eq!(outcome.review.status, Status::Done);
        assert_eq!(outcome.calls.len(), 4);
        assert_eq!(outcome.calls[3].check, VERIFICATION);
        let found = &outcome.findings[0];
        assert_eq!(found.failure.as_deref(), Some("It fails."));
        // Step 2 decides about the severity.
        assert_eq!(found.severity.name(), "warning");
        assert_eq!(
            found.rule_url.as_deref(),
            Some(
                "https://github.com/odoo/odoo/blob/fc9151d7c79e4a6131099de3fc0ab7d52b25fd9b/\
                 skills/odoo-security/SKILL.md#dont-over-sudo"
            )
        );
    }

    #[test]
    fn what_is_not_confirmed_is_deleted() {
        for verdict in ["disproved", "not_certain"] {
            let outcome = Project::new(finds(one(), verdict)).scan(CODE);
            assert!(outcome.findings.is_empty());
            assert_eq!(outcome.review.status, Status::Done);
        }
    }

    #[test]
    fn invented_files_rules_and_code_are_deleted_without_a_question() {
        let project = Project::new(finds(
            vec![
                finding(RULE, "b.py", 1, "self.sudo()"),
                finding("my/rule", "a/models/a.py", 1, "self.sudo()"),
                finding(RULE, "a/models/a.py", 0, "self.sudo()"),
                finding(RULE, "a/models/a.py", 1, "self.env.cr.commit()"),
            ],
            "confirmed",
        ));
        let outcome = project.scan(CODE);
        assert!(outcome.findings.is_empty() && outcome.candidates.is_empty());
        assert_eq!(outcome.review.status, Status::Done);
        assert_eq!(project.asked(), 3);
    }

    #[test]
    fn without_a_confirmation_nothing_is_reported() {
        let answer = finds(one(), "confirmed");
        let project = Project::new(move |request| {
            if is_verification(request) {
                Err(Failure::Timeout(std::time::Duration::from_secs(1)))
            } else {
                answer(request)
            }
        });
        let outcome = project.scan(CODE);
        assert!(outcome.findings.is_empty());
        assert_eq!(outcome.review.status, Status::Incomplete);
        // The next scan only repeats what failed.
        project.scan(CODE);
        assert_eq!(project.asked(), 5);
    }

    #[test]
    fn the_same_code_gives_the_same_answer_without_a_question() {
        let project = Project::new(finds(one(), "confirmed"));
        let first = project.scan(CODE);
        assert!(!first.review.from_cache);
        let second = project.scan(CODE);
        assert!(second.review.from_cache && second.calls.is_empty());
        assert_eq!(
            json!(first.findings).to_string(),
            json!(second.findings).to_string()
        );
        assert_eq!(project.asked(), 4);
        project.scan("x = self.sudo()  # new\n");
        assert_eq!(project.asked(), 8);
    }

    #[test]
    fn a_wrong_finding_is_an_example_and_the_others_stay() {
        let code = "x = self.sudo()\ny = self.sudo()\n";
        let both = vec![
            finding(RULE, "a/models/a.py", 1, "x = self.sudo()"),
            finding(RULE, "a/models/a.py", 2, "y = self.sudo()"),
        ];
        let mut project = Project::new(finds(both, "confirmed"));
        let first = project.scan(code);
        assert_eq!(first.findings.len(), 2);
        project.known.wrong.insert(first.findings[0].id.clone());
        project.known.examples.push(Example {
            rule: RULE.into(),
            message: "Bad sudo".into(),
            code: "x = self.sudo()".into(),
            reason: Some("It is\nneeded".into()),
        });
        let second = project.scan(code);
        assert_eq!(second.findings.len(), 1);
        assert_eq!(second.findings[0].id, first.findings[1].id);
        assert!(second.review.from_cache);
        // For other code the example is part of the question.
        let third = project.scan(&format!("import a\n{code}"));
        assert!(!third.review.from_cache);
        let asked = project.fake.asked.lock().unwrap();
        let last = asked.last().unwrap();
        assert!(last.contains("Bad sudo") && last.contains("Why it is wrong: It is\u{fffd}needed"));
    }

    #[test]
    fn an_answer_in_another_form_is_incomplete_and_not_saved() {
        let project = Project::new(|_| Ok(json!({"findings": [{"rule": 1}]})));
        for asked in [3, 6] {
            let outcome = project.scan(CODE);
            assert_eq!(outcome.review.status, Status::Incomplete);
            assert_eq!(project.asked(), asked);
        }
    }

    fn large() -> String {
        (0..20_000).map(|n| format!("x{n} = {n}\n")).collect()
    }

    #[test]
    fn a_daily_limit_stops_asking() {
        let mut project = Project::new(|_| Ok(json!({"findings": []})));
        project.limit = Some(250);
        assert_eq!(project.scan(&large()).review.status, Status::Budget);
        assert!(project.asked() < 6, "{}", project.asked());
        let project = Project::new(|_| Ok(json!({"findings": []})));
        let outcome = project.scan(&large());
        assert_eq!(project.asked(), MAX_JOBS);
        assert!(outcome.review.reason.unwrap().contains("too large"));
    }

    #[test]
    fn a_general_failure_is_not_repeated() {
        let project = Project::new(|_| Err(Failure::UsageLimit));
        let outcome = project.scan(&large());
        assert!(project.asked() <= ask::PARALLEL + 2, "{}", project.asked());
        assert_eq!(outcome.calls.len(), project.asked());
        assert_eq!(outcome.calls[0].status, "usage_limit");
        assert_eq!(outcome.review.status, Status::Incomplete);
    }
}
