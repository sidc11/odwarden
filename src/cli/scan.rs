//! One scan from start to end, for every command that checks code.

use std::collections::HashSet;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

use crate::ai::provider::Provider;
use crate::ai::{self, ClaudeApi, ClaudeCode, Known, Plan, Review, Setup, Status};
use crate::checks::{self, hints, names, stable};
use crate::config::{Config, OnAiError, ProviderKind};
use crate::diff;
use crate::export;
use crate::files;
use crate::finding::{Finding, Source};
use crate::git::Repo;
use crate::git::snapshot::{File, Scope, Snapshot};
use crate::index::Index;
use crate::policy::{self, identity::digest};
use crate::report::Report;
use crate::rules::Pack;
use crate::store::{Scan, Store};

use super::{load_index, with_large_stack};

/// Another place for the `claude` program. Deliberately not a setting of the
/// project: a repository must not choose which program runs.
pub const PROGRAM: &str = "ODWARDEN_CLAUDE";
/// The confirmed problems of the last scan, for AI agents.
pub const REPORT: &str = ".odwarden/report.md";

/// What the folder of the report has in its `.gitignore`.
pub const IGNORE: &[u8] = b"*\n";

pub struct Options {
    pub scope: Scope,
    /// What the report calls the scope.
    pub name: &'static str,
    /// Only these files of the scope.
    pub only: Option<HashSet<PathBuf>>,
    pub local: bool,
    /// Run the AI review also when the local checks already block.
    pub full: bool,
    /// The AI can read and search the project.
    pub deep: bool,
    /// Save the scan and write the report for AI agents.
    pub record: bool,
    /// See [`content_key`].
    pub content_key: Option<String>,
    /// Told what the scan is doing.
    pub progress: Box<dyn Fn(Step) + Sync>,
}

/// What a scan is doing, for the dashboard.
pub enum Step<'a> {
    Local,
    Ask {
        check: &'a str,
        done: usize,
        total: usize,
    },
}

impl Options {
    pub fn new(scope: Scope) -> Self {
        Self {
            name: scope.name(),
            scope,
            only: None,
            local: false,
            full: false,
            deep: false,
            record: true,
            content_key: None,
            progress: Box::new(|_| {}),
        }
    }
}

pub struct Done {
    pub report: Report,
    /// The files that were checked.
    pub files: Vec<File>,
    /// The user pressed Ctrl+C.
    pub stopped: bool,
    /// The number of the scan, when it could be saved.
    pub id: Option<i64>,
}

/// The program for AI work.
pub fn program() -> PathBuf {
    std::env::var_os(PROGRAM)
        .unwrap_or_else(|| "claude".into())
        .into()
}

pub fn scan(repo: Repo, options: Options) -> Result<Done> {
    let start = Instant::now();
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let Options {
        scope,
        name: scope_name,
        only,
        local,
        full,
        deep,
        record,
        content_key,
        progress,
    } = options;
    progress(Step::Local);
    // Then the whole content is under review, and not a change.
    let whole = matches!(scope, Scope::Files(_) | Scope::Module(_));
    let repo = Arc::new(repo);
    let (config, mut notices) = Config::load(&repo.root)?;
    let config = Arc::new(config);
    let (pack, problem) = Pack::load()?;
    let pack = Arc::new(pack);
    notices.extend(problem);
    let mut snapshot = Snapshot::take(&repo, &scope, &config.addons_paths)?;
    if let Some(only) = only {
        snapshot.files.retain(|file| only.contains(&file.path));
        snapshot.too_large.retain(|path| only.contains(path));
    }
    let mut index = load_index(&repo, &config, &scope, &snapshot)?;
    if index.is_none() && config.policy.stable_policy && !snapshot.files.is_empty() {
        index = Some(Index::load(&repo, &config, &scope)?);
    }
    let scope = Arc::new(scope);

    let mut store = Store::open();
    let known = store.as_ref().map(|store| known(store, &repo));
    let known = Arc::new(known.unwrap_or_default());
    let is_off = local || config.ai.provider == ProviderKind::None;
    let checks = {
        let (repo, config, pack) = (Arc::clone(&repo), Arc::clone(&config), Arc::clone(&pack));
        let (known, scope) = (Arc::clone(&known), Arc::clone(&scope));
        move || {
            let names = index.as_ref().map(|index| names::check(&snapshot, index));
            let mut names = names.unwrap_or_default();
            if config.policy.stable_policy
                && !whole
                && let Some(index) = &index
            {
                names.findings.extend(stable::check(&snapshot, index));
            }
            let outcome = checks::run(&snapshot, &names.findings, &known.wrong);
            let blocked = policy::blocks(&config.policy, &outcome.findings);
            let next = if is_off {
                Next::Nothing(Status::Off)
            } else if blocked && !full {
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
    let (mut outcome, missing, files, next) = with_large_stack(checks)?;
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
                let (ai, project) = connect(&repo, &config, deep.then_some(&*scope))?;
                provider = Some(ai.name());
                let done = ask(
                    plan,
                    &files,
                    ai.as_ref(),
                    project.as_deref(),
                    &config,
                    &pack,
                    &known,
                    &store,
                    &stop,
                    &|check, done, total| progress(Step::Ask { check, done, total }),
                );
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
        scope: scope_name.to_owned(),
        blocked: blocked || stopped,
        files_checked: files.len(),
        duration_ms: start.elapsed().as_millis(),
        findings: outcome.findings,
        exceptions: outcome.exceptions,
        notices,
        ai: review,
    };
    let diffs = if record {
        diff::of(&files, whole, |file| {
            let own = report.findings.iter().filter(|f| f.file == file.path);
            own.map(|finding| finding.line).collect()
        })
    } else {
        Vec::new()
    };
    let user = (record && !report.exceptions.is_empty()).then(|| repo.user());
    let scan = Scan {
        project: &repo.root,
        started_ms: i64::try_from(now.as_millis())?,
        duration_ms: report.duration_ms,
        scope: scope_name,
        branch: repo.branch(),
        head: repo.head(),
        blocked: report.blocked,
        stopped,
        block_on: &config.policy.block_on,
        files_checked: files.len(),
        ai_status: report.ai.status.name(),
        ai_reason: report.ai.reason.as_deref(),
        provider,
        model: &config.ai.model,
        rule_pack: &pack.version(),
        content_key: content_key.as_deref(),
        findings: &report.findings,
        exceptions: &report.exceptions,
        user: user.flatten(),
        notices: &report.notices,
        files: &diffs,
        calls: &calls,
        learned: &learned,
        keep_prompts_days: config.storage.keep_prompts_days.get(),
    };
    let mut id = None;
    if record {
        // A check that worked must not fail because it could not be saved.
        let saved = store.as_mut().map_err(|error| format!("{error:#}"));
        match saved.and_then(|store| store.save(&scan).map_err(|error| format!("{error:#}"))) {
            Ok(number) => id = Some(number),
            Err(error) => eprintln!("OdWarden: this scan could not be saved ({error})"),
        }
        if !stopped && let Err(error) = write_report(&repo.root, &report) {
            eprintln!("OdWarden: {REPORT} could not be written ({error:#})");
        }
    }
    if stopped {
        eprintln!("OdWarden: stopped");
    }
    Ok(Done {
        report,
        files,
        stopped,
        id,
    })
}

/// The AI from the settings. For a deep review it gets a copy of the project in
/// the version of `deep`, whose fingerprint is returned too.
fn connect(
    repo: &Repo,
    config: &Config,
    deep: Option<&Scope>,
) -> Result<(Box<dyn Provider>, Option<String>)> {
    let is_api = config.ai.provider == ProviderKind::ClaudeApi;
    Ok(match deep {
        Some(_) if is_api => {
            bail!("`--deep` needs the provider `claude-code`; the API provider cannot read files")
        }
        Some(scope) => {
            let copy = |folder: &Path| export::for_review(repo, scope, folder);
            let (claude, project) = ClaudeCode::deep(program(), copy)?;
            (Box::new(claude), Some(project))
        }
        None if is_api => (Box::new(ClaudeApi::new()?), None),
        None => (Box::new(ClaudeCode::new(program())?), None),
    })
}

/// Recognizes the same staged content, checked in the same way.
pub fn content_key(repo: &Repo) -> Result<String> {
    let (config, _) = Config::load(&repo.root)?;
    let (pack, _) = Pack::load()?;
    Ok(digest([
        repo.staged_state()?,
        repo.head().unwrap_or_default().into_bytes(),
        format!("{config:?}").into_bytes(),
        pack.version().into_bytes(),
        env!("CARGO_PKG_VERSION").into(),
    ]))
}

/// The folder ignores itself, so the user's own `.gitignore` does not change.
fn write_report(root: &Path, report: &Report) -> Result<()> {
    prepare_folder(root)?;
    files::replace(&root.join(REPORT), report.fix_list().as_bytes(), 0o600)
}

/// Makes the folder for files about the last run, which Git ignores.
pub fn prepare_folder(root: &Path) -> Result<()> {
    let path = root.join(REPORT);
    let folder = path.parent().expect("the report is in a folder");
    if folder.is_symlink() {
        anyhow::bail!("{} is a link", folder.display());
    }
    std::fs::create_dir_all(folder)?;
    let ignore = folder.join(".gitignore");
    if ignore.symlink_metadata().is_err() {
        files::replace(&ignore, IGNORE, 0o644)?;
    }
    Ok(())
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
    project: Option<&str>,
    config: &Config,
    pack: &Pack,
    known: &Known,
    store: &Result<Store>,
    stop: &Arc<AtomicBool>,
    progress: ai::Progress,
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
        progress,
        project,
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
