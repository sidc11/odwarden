//! Command line.

mod check;
mod debug;
mod doctor;
mod eval;
mod hook;
mod rules;
mod stats;
mod wrong;

use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, anyhow};
use clap::{Parser, Subcommand};

use crate::checks::names;
use crate::config::Config;
use crate::git::Repo;
use crate::git::snapshot::{Scope, Snapshot};
use crate::index::Index;

/// Checks Odoo code before it is committed, and reports only confirmed problems.
///
/// Exit codes: 0 = passed, 1 = blocked, 2 = OdWarden itself failed, 130 = stopped.
#[derive(Parser)]
#[command(name = "odwarden", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check code for problems
    Check(check::Args),
    /// Remove a wrong finding everywhere and never report it again for the same code
    Wrong(wrong::Args),
    /// Show whether everything that the checks need is found
    Doctor,
    /// Show tokens and cost of the AI review, by day and by type of check
    Stats(stats::Args),
    /// Show or update the official Odoo rules that the AI review uses
    #[command(subcommand)]
    Rules(rules::Action),
    /// Manage the Git hook that checks every commit
    #[command(subcommand)]
    Hook(hook::Action),
    /// Measure how good the AI review is, with prepared changes. Uses many tokens
    Eval(eval::Args),
    /// For developing OdWarden itself
    #[command(subcommand, hide = true)]
    Debug(debug::Action),
}

pub fn run() -> Result<ExitCode> {
    match Cli::parse().command {
        Command::Check(args) => check::run(args),
        Command::Wrong(args) => wrong::run(&args),
        Command::Eval(args) => eval::run(args),
        Command::Doctor => doctor::run(),
        Command::Stats(args) => stats::run(args),
        Command::Rules(action) => rules::run(action),
        Command::Hook(action) => hook::run(action),
        Command::Debug(action) => debug::run(action),
    }
}

/// Which code to look at.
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

/// The index of names, unless nothing in this change needs it.
fn load_index(
    repo: &Repo,
    config: &Config,
    scope: &Scope,
    snapshot: &Snapshot,
) -> Result<Option<Index>> {
    names::needs_index(snapshot)
        .then(|| Index::load(repo, config, scope))
        .transpose()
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
