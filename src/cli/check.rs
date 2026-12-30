use std::io::IsTerminal;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

use crate::ai::provider::Provider;
use crate::ai::{self, ClaudeCode, Known, Plan, Review, Setup, Status};
use crate::checks::{self, hints, names};
use crate::config::{Config, OnAiError, ProviderKind};
use crate::finding::{Finding, Source};
use crate::git::Repo;
use crate::git::snapshot::{File, Scope, Snapshot};
use crate::policy;
use crate::report::{Format, Report};
use crate::rules::Pack;
use crate::store::{Scan, Store};

use super::{ScopeArgs, load_index, print, with_large_stack};

/// The usual exit code after Ctrl+C. It is not 0, so a commit stops too.
const STOPPED: u8 = 130;
/// Another place for the `claude` program. Deliberately not a setting of the
/// project: a repository must not choose which program runs.
pub const PROGRAM: &str = "ODWARDEN_CLAUDE";

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    scope: ScopeArgs,
    /// How to print the result
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
    /// Only the local checks: no AI, and nothing leaves this computer
    #[arg(long)]
    local: bool,
    /// Run the AI review also when the local checks already block
    #[arg(long, conflicts_with = "local")]
    full: bool,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let start = Instant::now();
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let scope = Scope::from(args.scope);
    let repo = Arc::new(Repo::discover()?);
    let (config, mut notices) = Config::load(&repo.root)?;
    let config = Arc::new(config);
    let (pack, problem) = Pack::load()?;
    let pack = Arc::new(pack);
    notices.extend(problem);
    let snapshot = Snapshot::take(&repo, &scope, &config.addons_paths)?;
    let index = load_index(&repo, &config, &scope, &snapshot)?;
    let scope_name = scope.name();

    let mut store = Store::open();
    let known = store.as_ref().map(|store| known(store, &repo));
    let known = Arc::new(known.unwrap_or_default());
    let is_off = args.local || config.ai.provider == ProviderKind::None;
    let local = {
        let (repo, config, pack) = (Arc::clone(&repo), Arc::clone(&config), Arc::clone(&pack));
        let known = Arc::clone(&known);
        move || {
            let names = index.as_ref().map(|index| names::check(&snapshot, index));
            let names = names.unwrap_or_default();
            let outcome = checks::run(&snapshot, &names.findings, &known.wrong);
            let blocked = policy::blocks(&config.policy, &outcome.findings);
            let next = if is_off {
                Next::Nothing(Status::Off)
            } else if blocked && !args.full {
                Next::Nothing(Status::Skipped)
            } else {
                let hints = hints::find(&snapshot, &names.doubts);
                let index = index.as_ref();
                let plan = ai::plan(&repo, &config, &scope, &snapshot, &hints, index, &pack);
                Next::Ask(plan)
            };
            // The program ends soon; giving the memory back would only take time.
            std::mem::forget(index);
            (outcome, names.missing, snapshot.files, next)
        }
    };
    let (mut outcome, missing, files, next) = with_large_stack(local)?;
    if !missing.is_empty() {
        notices.push(super::doctor::not_checked(&missing));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let mut provider = None;
    let mut calls = Vec::new();
    let mut learned = Vec::new();
    let review = match next {
        Next::Nothing(status) => Review::without_calls(status),
        Next::Ask(plan) => {
            notices.extend(plan.left_out().iter().cloned());
            if plan.is_empty() {
                Review::without_calls(Status::NotNeeded)
            } else {
                let program = std::env::var_os(PROGRAM).unwrap_or_else(|| "claude".into());
                let claude = ClaudeCode::new(program.into())?;
                provider = Some(claude.name());
                let done = ask(plan, &files, &claude, &config, &pack, &known, &store, &stop);
                for finding in done.findings {
                    let file = files.iter().find(|file| file.path == finding.file);
                    outcome.add(finding, file.expect("only files under review"));
                }
                outcome.sort();
                calls = done.calls;
                learned = done.learned;
                done.review
            }
        }
    };
    notices.extend(outcome.notices);
    let stopped = stop.load(Ordering::Relaxed);
    let blocked = blocks(&config, &outcome.findings, &review);
    let report = Report {
        version: 2,
        scope: scope_name,
        blocked: blocked || stopped,
        files_checked: files.len(),
        duration_ms: start.elapsed().as_millis(),
        findings: outcome.findings,
        exceptions: outcome.exceptions,
        notices,
        ai: review,
    };
    let scan = Scan {
        project: &repo.root,
        started_ms: i64::try_from(now.as_millis())?,
        duration_ms: report.duration_ms,
        scope: scope_name,
        branch: repo.branch(),
        head: repo.head(),
        blocked: report.blocked,
        files_checked: files.len(),
        ai_status: report.ai.status.name(),
        ai_reason: report.ai.reason.as_deref(),
        provider,
        model: &config.ai.model,
        rule_pack: &pack.version(),
        findings: &report.findings,
        calls: &calls,
        learned: &learned,
    };
    // A check that worked must not fail because it could not be saved.
    let saved = store.as_mut().map_err(|error| format!("{error:#}"));
    let saved = saved.and_then(|store| store.save(&scan).map_err(|error| format!("{error:#}")));
    if let Err(error) = saved {
        eprintln!("OdWarden: this scan could not be saved ({error})");
    }
    if stopped {
        eprintln!("OdWarden: stopped");
        return Ok(ExitCode::from(STOPPED));
    }
    print(&report.render(args.format))?;
    Ok(ExitCode::from(u8::from(report.blocked)))
}

/// What to do after the local checks.
enum Next {
    Ask(Plan),
    Nothing(Status),
}

/// What the user marked as wrong. Facts are no example for the AI.
fn known(store: &Store, repo: &Repo) -> Known {
    let wrong = store.wrong(&repo.root).unwrap_or_default();
    let of_ai = wrong.iter().filter(|w| w.source == Source::Ai.name());
    let examples = of_ai.take(ai::MAX_EXAMPLES).map(|wrong| ai::Example {
        rule: wrong.rule.clone(),
        message: wrong.message.clone(),
        code: wrong.code.clone().unwrap_or_default(),
        reason: wrong.reason.clone(),
    });
    Known {
        examples: examples.collect(),
        wrong: wrong.into_iter().map(|wrong| wrong.fingerprint).collect(),
    }
}

#[allow(clippy::too_many_arguments)] // Used once, only to keep `run` readable.
fn ask(
    plan: Plan,
    files: &[File],
    provider: &dyn Provider,
    config: &Config,
    pack: &Pack,
    known: &Known,
    store: &Result<Store>,
    stop: &Arc<AtomicBool>,
) -> ai::Outcome {
    let used = match (config.ai.daily_token_limit, store) {
        (None, _) => 0,
        // Without the record the limit cannot be kept, so nothing is spent.
        (Some(_), store) => store
            .as_ref()
            .ok()
            .and_then(|store| store.used_today().ok())
            .unwrap_or(u64::MAX),
    };
    let finished = stop_on_signals(stop);
    if std::io::stderr().is_terminal() {
        eprintln!("OdWarden: AI review is running, Ctrl+C stops it...");
    }
    let setup = Setup {
        provider,
        config: &config.ai,
        pack,
        known,
        memory: &|key| store.as_ref().ok()?.answer(key),
        used_today: used,
        stop,
    };
    let outcome = ai::review(plan, files, &setup);
    finished.store(true, Ordering::Relaxed);
    outcome
}

/// While the AI program runs, Ctrl+C has to stop that one first. Afterwards the
/// result is set to true, and signals work as usual again.
pub fn stop_on_signals(stop: &Arc<AtomicBool>) -> Arc<AtomicBool> {
    let finished = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM, SIGHUP] {
        let normal = signal_hook::flag::register_conditional_default(signal, Arc::clone(&finished));
        if normal.is_ok() {
            let _ = signal_hook::flag::register(signal, Arc::clone(stop));
        }
    }
    finished
}

/// Proven and confirmed problems block. A team can decide that a review which
/// failed does too.
fn blocks(config: &Config, findings: &[Finding], review: &Review) -> bool {
    let failed = review.status == Status::Incomplete;
    policy::blocks(&config.policy, findings)
        || (failed && config.ai.on_ai_error == OnAiError::Block)
}
