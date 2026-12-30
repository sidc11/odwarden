use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{ErrorKind, IsTerminal};
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail};

use crate::config::{Config, ProviderKind};
use crate::git::Repo;
use crate::git::snapshot::Scope;
use crate::git::trial::Trial;
use crate::report::Format;
use crate::restore::Point;

use super::check::exit_code;
use super::scan::{Options, REPORT, program, scan};
use super::{print, undo};

#[derive(clap::Args)]
pub struct Args {
    /// All changes since the last commit, and not only what is staged
    #[arg(long)]
    working: bool,
}

const TASK: &str = "\
Read the report of OdWarden and fix every problem in it. Solve the cause with the smallest change, \
and change nothing else. Ask me when you are not sure what the code should do. Do not hide a \
problem with an `odwarden: ignore` comment and do not mark it as wrong; tell me when you think that \
it is wrong. Do not stage or commit anything: the files are checked again when I close this \
session. The report: ";

pub fn run(args: &Args) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let (config, _) = Config::load(&repo.root)?;
    if config.ai.provider == ProviderKind::None {
        bail!("the AI is switched off in the settings (`provider = \"none\"`)");
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!("this command needs a terminal, because you decide about every edit");
    }
    let scope = if args.working {
        Scope::Working
    } else {
        Scope::Staged
    };
    let done = scan(repo.clone(), Options::new(scope))?;
    if done.stopped {
        return Ok(exit_code(&done));
    }
    print(&done.report.render(Format::Text))?;
    if done.report.findings.is_empty() {
        print("\nThere is nothing to fix.\n")?;
        return Ok(exit_code(&done));
    }
    let point = Point::save(&repo, "before `odwarden fix`")?;
    print("\nA restore point is saved. Claude Code starts now and asks before every edit.\n")?;
    let started = Command::new(program())
        .current_dir(&repo.root)
        // The user approves the edits, whatever the settings say.
        .args(["--permission-mode", "manual"])
        .arg(format!("{TASK}{REPORT}"))
        .status();
    if let Err(error) = started {
        point.delete()?;
        if error.kind() == ErrorKind::NotFound {
            bail!("Claude Code was not found. Install it, or give {REPORT} to another AI tool");
        }
        return Err(error).context("Claude Code cannot be started");
    }
    let changes = point.changes(&repo)?;
    if changes.is_empty() {
        point.delete()?;
        print("\nNothing was changed.\n")?;
        return Ok(exit_code(&done));
    }
    Point::clean_up(&repo)?;
    print(&format!(
        "\nChanged:\n{}\nChecking again...\n",
        undo::files("", changes.files())
    ))?;
    // The edits are not staged, so the files on disk are checked.
    let mut files: BTreeSet<OsString> = changes.files().map(Into::into).collect();
    files.extend(done.files.iter().map(|file| file.path.clone().into()));
    let staged: BTreeSet<_> = crate::git::paths(&repo.git(["ls-files", "-z"])?).collect();
    files.retain(|path| {
        repo.root.join(path).symlink_metadata().is_ok()
            || staged.contains(path.as_ref() as &std::path::Path)
    });
    let files: Vec<OsString> = files.into_iter().collect();
    let trial = Trial::add_exactly(&repo, &files)?;
    let options = Options {
        name: "working",
        only: Some(trial.files.clone()),
        ..Options::new(Scope::Staged)
    };
    let again = scan(trial.repo.clone(), options)?;
    if !again.stopped {
        print(&again.report.render(Format::Text))?;
    }
    print(
        "\nNothing was staged or committed. Look at the edits with `git diff`, then use `git add`.\n\
         `odwarden undo` goes back to how it was before.\n",
    )?;
    Ok(exit_code(&again))
}
