use std::process::ExitCode;

use anyhow::Result;
use serde_json::json;

use crate::ci;
use crate::git::Repo;
use crate::git::snapshot::Scope;
use crate::report::Format;
use crate::store::Store;

use super::scan::{self, Done, Options, Step, scan};
use super::{ScopeArgs, print, watch};

/// The usual exit code after Ctrl+C. It is not 0, so a commit stops too.
pub const STOPPED: u8 = 130;
/// `odwarden commit` gives the number of its scan to the hook in this variable.
pub const CHECKED: &str = "ODWARDEN_SCAN";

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
    /// Let the AI read and search the project, for a slower and more thorough
    /// review. It cannot change or run anything
    #[arg(long, conflicts_with = "local")]
    deep: bool,
    /// Print what happens as JSON lines, for the dashboard
    #[arg(long, hide = true)]
    progress: bool,
    /// Started by `odwarden watch`: a commit of the same content waits for it
    #[arg(long, hide = true)]
    early: bool,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let scope = Scope::from(args.scope);
    if matches!(scope, Scope::Staged) && is_checked(&repo) {
        print("OdWarden: passed (already checked by `odwarden commit`)\n")?;
        return Ok(ExitCode::SUCCESS);
    }
    // Held until the end of the program.
    let _early = if args.early {
        Some(watch::Review::begin(&repo)?)
    } else {
        if matches!(scope, Scope::Staged) && !args.local && !args.deep {
            watch::wait_for_review(&repo)?;
        }
        None
    };
    let done = scan(
        repo,
        Options {
            local: args.local,
            full: args.full,
            deep: args.deep,
            progress: if args.progress {
                Box::new(tell)
            } else {
                Box::new(|_| {})
            },
            ..Options::new(scope)
        },
    )?;
    if args.progress {
        print(&format!("{}\n", json!({"scan": done.id})))?;
    } else if !done.stopped {
        match args.format {
            Format::Github => ci::add_summary(&done.report.render(Format::Md)),
            Format::Gitlab => eprint!("{}", done.report.render(Format::Text)),
            _ => {}
        }
        print(&done.report.render(args.format))?;
    }
    Ok(exit_code(&done))
}

/// The dashboard reads this in `web::runs`.
fn tell(step: Step) {
    let line = match step {
        Step::Local => json!({"step": "local"}),
        Step::Ask { check, done, total } => json!({"step": check, "done": done, "total": total}),
    };
    // The scan goes on when nobody listens any more.
    let _ = print(&format!("{line}\n"));
}

pub fn exit_code(done: &Done) -> ExitCode {
    if done.stopped {
        ExitCode::from(STOPPED)
    } else {
        ExitCode::from(u8::from(done.report.blocked))
    }
}

/// Whether `odwarden commit` has just checked exactly this content. The variable
/// alone proves nothing: the scan must be saved and must fit what is staged now.
fn is_checked(repo: &Repo) -> bool {
    let scan = std::env::var(CHECKED).ok().and_then(|id| id.parse().ok());
    scan.is_some_and(|scan| {
        let key = scan::content_key(repo);
        let found = key.and_then(|key| Store::open()?.has_passed(&repo.root, scan, &key));
        found.unwrap_or(false)
    })
}
