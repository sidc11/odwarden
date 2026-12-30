use std::io::IsTerminal;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

use crate::ai::provider::Provider;
use crate::ai::{self, Call, ClaudeCode, Plan, Review, Status};
use crate::checks::{self, hints, names};
use crate::config::{Config, OnAiError, ProviderKind};
use crate::finding::Finding;
use crate::git::Repo;
use crate::git::snapshot::{Scope, Snapshot};
use crate::policy;
use crate::report::{Format, Report};
use crate::rules::Pack;
use crate::store::{Scan, Store};

use super::{ScopeArgs, load_index, print, with_large_stack};

/// The usual exit code after Ctrl+C. It is not 0, so a commit stops too.
const STOPPED: u8 = 130;
/// Another place for the `claude` program. Deliberately not a setting of the
/// project: a repository must not choose which program runs.
const PROGRAM: &str = "ODWARDEN_CLAUDE";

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

    let is_off = args.local || config.ai.provider == ProviderKind::None;
    let local = {
        let (repo, config, pack) = (Arc::clone(&repo), Arc::clone(&config), Arc::clone(&pack));
        move || {
            let names = index.as_ref().map(|index| names::check(&snapshot, index));
            let names = names.unwrap_or_default();
            let outcome = checks::run(&snapshot, &names.findings);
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
            (outcome, names.missing, snapshot.files.len(), next)
        }
    };
    let (outcome, missing, files_checked, next) = with_large_stack(local)?;
    if !missing.is_empty() {
        notices.push(super::doctor::not_checked(&missing));
    }
    notices.extend(outcome.notices);

    let mut store = Store::open();
    let stop = Arc::new(AtomicBool::new(false));
    let mut provider = None;
    let (review, calls) = match next {
        Next::Nothing(status) => (Review::without_calls(status), Vec::new()),
        Next::Ask(plan) => {
            notices.extend(plan.left_out().iter().cloned());
            if plan.is_empty() {
                (Review::without_calls(Status::NotNeeded), Vec::new())
            } else {
                let program = std::env::var_os(PROGRAM).unwrap_or_else(|| "claude".into());
                let claude = ClaudeCode::new(program.into())?;
                provider = Some(claude.name());
                ask(plan, &claude, &config, &pack, &store, &stop)
            }
        }
    };
    let stopped = stop.load(Ordering::Relaxed);
    let blocked = blocks(&config, &outcome.findings, &review);
    let report = Report {
        version: 1,
        scope: scope_name,
        blocked: blocked || stopped,
        files_checked,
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
        files_checked,
        ai_status: report.ai.status.name(),
        ai_reason: report.ai.reason.as_deref(),
        provider,
        model: &config.ai.model,
        rule_pack: &pack.version(),
        findings: &report.findings,
        calls: &calls,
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

fn ask(
    plan: Plan,
    provider: &dyn Provider,
    config: &Config,
    pack: &Pack,
    store: &Result<Store>,
    stop: &Arc<AtomicBool>,
) -> (Review, Vec<Call>) {
    let used = match (config.ai.daily_token_limit, store) {
        (None, _) => 0,
        // Without the record the limit cannot be kept, so nothing is spent.
        (Some(_), store) => store
            .as_ref()
            .ok()
            .and_then(|store| store.used_today().ok())
            .unwrap_or(u64::MAX),
    };
    // From here on the AI program must be stopped before this one ends.
    let finished = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM, SIGHUP] {
        let normal = signal_hook::flag::register_conditional_default(signal, Arc::clone(&finished));
        if normal.is_ok() {
            let _ = signal_hook::flag::register(signal, Arc::clone(stop));
        }
    }
    if std::io::stderr().is_terminal() {
        eprintln!("OdWarden: AI review is running, Ctrl+C stops it...");
    }
    let result = ai::review(plan, provider, &config.ai, pack, used, stop);
    finished.store(true, Ordering::Relaxed);
    result
}

/// Proven problems block. What the AI says does not, but a team can decide that
/// a review which failed does.
fn blocks(config: &Config, findings: &[Finding], review: &Review) -> bool {
    let failed = review.status == Status::Incomplete;
    policy::blocks(&config.policy, findings)
        || (failed && config.ai.on_ai_error == OnAiError::Block)
}
