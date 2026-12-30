use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Result, anyhow};

use crate::checks;
use crate::config::Config;
use crate::git::Repo;
use crate::git::snapshot::{Scope, Snapshot};
use crate::policy;
use crate::report::{Format, Report};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    scope: ScopeArgs,
    /// How to print the result
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
}

#[derive(clap::Args)]
#[group(multiple = false)]
struct ScopeArgs {
    /// Changes added with `git add` (default)
    #[arg(long)]
    staged: bool,
    /// All changes since the last commit, staged or not, and new files
    #[arg(long)]
    working: bool,
    /// Whole files or folders as they are on disk
    #[arg(long, value_name = "PATH", num_args = 1..)]
    files: Option<Vec<PathBuf>>,
    /// One whole module as it is on disk
    #[arg(long, value_name = "NAME")]
    module: Option<String>,
    /// Commits of this branch that are not in REF
    #[arg(long, value_name = "REF")]
    base: Option<String>,
}

impl From<ScopeArgs> for Scope {
    fn from(args: ScopeArgs) -> Self {
        if let Some(paths) = args.files {
            Self::Files(paths)
        } else if let Some(name) = args.module {
            Self::Module(name)
        } else if let Some(revision) = args.base {
            Self::Base(revision)
        } else if args.working {
            Self::Working
        } else {
            Self::Staged
        }
    }
}

pub fn run(args: Args) -> Result<ExitCode> {
    let start = Instant::now();
    let scope = Scope::from(args.scope);
    let repo = Repo::discover()?;
    let (config, mut notices) = Config::load(&repo.root)?;
    let snapshot = Snapshot::take(&repo, &scope, &config.addons_paths)?;
    let (outcome, files_checked) =
        with_large_stack(move || (checks::run(&snapshot), snapshot.files.len()))?;
    notices.extend(outcome.notices);
    let report = Report {
        version: 1,
        scope: scope.name(),
        blocked: policy::blocks(&config.policy, &outcome.findings),
        files_checked,
        duration_ms: start.elapsed().as_millis(),
        findings: outcome.findings,
        notices,
    };
    print(&report.render(args.format))?;
    Ok(ExitCode::from(u8::from(report.blocked)))
}

/// The parsers call themselves for every nested bracket or tag, so strange code
/// needs a lot of stack. Linux only provides the part that is really used.
fn with_large_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(work)?
        .join()
        .map_err(|_| anyhow!("a check stopped unexpectedly; please report this"))
}

/// Like `print!`, but `odwarden check | head` must not fail.
fn print(text: &str) -> Result<()> {
    match std::io::stdout().write_all(text.as_bytes()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(error.into()),
        _ => Ok(()),
    }
}
