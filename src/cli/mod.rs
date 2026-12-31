//! Command line.

mod add;
mod agents;
mod check;
mod commit;
mod dashboard;
mod debug;
mod doctor;
mod eval;
mod explain;
mod fix;
mod guard;
mod hook;
mod init;
mod message;
mod rules;
mod scan;
mod stats;
mod try_module;
mod undo;
mod uninstall;
mod watch;
mod wrong;

use std::io::{ErrorKind, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, anyhow};
use clap::{CommandFactory, Parser, Subcommand};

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
    /// Set up this repository: settings, Git hook and files for AI agents. Asks first
    Init(init::Args),
    /// Check code for problems
    Check(check::Args),
    /// Check files, and stage them with `git add` only when they pass
    Add(add::Args),
    /// Check what is staged, show what the commit does, then run `git commit`
    Commit(commit::Args),
    /// Fix the reported problems together with Claude Code. You approve every edit
    Fix(fix::Args),
    /// Go back to how the files were before `odwarden fix`
    Undo(undo::Args),
    /// Explain a problem in simple words, with a bad and a good example
    Explain(explain::Args),
    /// Remove a wrong finding everywhere and never report it again for the same code
    Wrong(wrong::Args),
    /// Check the installation, and say how to repair each problem
    Doctor,
    /// Review staged changes already before the commit, until you stop it with Ctrl+C
    Watch(watch::Args),
    /// Show every scan, prompt and token count in the browser, only on this computer
    Dashboard(dashboard::Args),
    /// Show tokens and cost of the AI review, by day and by type of check
    Stats(stats::Args),
    /// Show or update the official Odoo rules that the AI review uses
    #[command(subcommand)]
    Rules(rules::Action),
    /// Manage the Git hook that checks every commit
    #[command(subcommand)]
    Hook(hook::Action),
    /// Install a module in a new temporary database, run its tests, and remove the database
    Try(try_module::Args),
    /// Check or suggest a commit message in the format of Odoo
    #[command(subcommand)]
    Message(message::Action),
    /// Teach AI agents in this repository to use OdWarden
    #[command(subcommand)]
    Agents(agents::Action),
    /// Look at a command before Claude Code runs it. Reads the call from the input
    #[command(hide = true)]
    Guard,
    /// Remove the Git hook and the files for AI agents from this repository. Asks first
    Uninstall(uninstall::Args),
    /// Measure how good the AI review is, with prepared changes. Uses many tokens
    Eval(eval::Args),
    /// For developing OdWarden itself
    #[command(subcommand, hide = true)]
    Debug(debug::Action),
}

pub fn run() -> Result<ExitCode> {
    match Cli::parse().command {
        Command::Init(args) => init::run(&args),
        Command::Watch(args) => watch::run(&args),
        Command::Uninstall(args) => uninstall::run(&args),
        Command::Check(args) => check::run(args),
        Command::Add(args) => add::run(args),
        Command::Commit(args) => commit::run(&args),
        Command::Fix(args) => fix::run(&args),
        Command::Undo(args) => undo::run(&args),
        Command::Explain(args) => explain::run(&args),
        Command::Try(args) => try_module::run(&args),
        Command::Message(action) => message::run(&action),
        Command::Agents(action) => agents::run(&action),
        Command::Guard => Ok(guard::run()),
        Command::Wrong(args) => wrong::run(&args),
        Command::Eval(args) => eval::run(args),
        Command::Doctor => doctor::run(),
        Command::Dashboard(args) => dashboard::run(&args),
        Command::Stats(args) => stats::run(args),
        Command::Rules(action) => rules::run(action),
        Command::Hook(action) => hook::run(action),
        Command::Debug(action) => debug::run(action),
    }
}

/// Every command that the help shows, with what it does.
pub fn commands() -> Vec<(String, String)> {
    let mut found = Vec::new();
    for command in Cli::command().get_subcommands() {
        if command.is_hide_set() {
            continue;
        }
        let about = |command: &clap::Command| {
            let text = command.get_about().map(ToString::to_string);
            text.unwrap_or_default()
        };
        let name = format!("odwarden {}", command.get_name());
        let mut inner = command.get_subcommands().peekable();
        if inner.peek().is_none() {
            found.push((name, about(command)));
        } else {
            found.extend(inner.map(|inner| (format!("{name} {}", inner.get_name()), about(inner))));
        }
    }
    found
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

/// Asks on the terminal. Without one, the answer is no.
fn confirm(question: &str) -> Result<bool> {
    let input = std::io::stdin();
    if !input.is_terminal() {
        return Ok(false);
    }
    print(question)?;
    std::io::stdout().flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// Like `print!`, but `odwarden check | head` must not fail.
fn print(text: &str) -> Result<()> {
    match std::io::stdout().write_all(text.as_bytes()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(error.into()),
        _ => Ok(()),
    }
}
