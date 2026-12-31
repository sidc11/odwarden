use std::fmt::Write;
use std::fs;
use std::io::IsTerminal;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};

use crate::agents::{self, Change};
use crate::config::{self, FILE_NAME};
use crate::git::Repo;
use crate::git::hooks::{HookFile, Kind};
use crate::{index, store};

use super::hook::is_installed;
use super::scan::{IGNORE, REPORT};
use super::{confirm, print};

#[derive(clap::Args)]
pub struct Args {
    /// Remove without asking
    #[arg(long)]
    yes: bool,
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let mut hooks = Vec::new();
    for kind in [Kind::Commit, Kind::Message] {
        let hook = HookFile::locate(&repo, kind)?;
        if is_installed(&hook)? {
            hooks.push(hook);
        }
    }
    let (shared, own): (Vec<_>, Vec<_>) = hooks.iter().partition(|hook| hook.is_shared());
    let edits = agents::plan_uninstall(&repo.root)?;
    let report = repo.root.join(REPORT);

    let mut out = String::new();
    for hook in &own {
        let _ = writeln!(
            out,
            "  the check in {}; a hook that was there before stays",
            hook.path().display()
        );
    }
    for edit in edits.iter().filter(|edit| edit.change == Change::Written) {
        let _ = if edit.deletes_file() {
            writeln!(out, "  {}", edit.file)
        } else {
            writeln!(out, "  the part of OdWarden in {}", edit.file)
        };
    }
    if report.is_file() {
        let _ = writeln!(out, "  {REPORT}");
    }
    let has_work = !out.is_empty();
    if has_work {
        print(&format!("OdWarden will remove:\n{out}"))?;
        if !args.yes && !confirm("\nRemove these? [y/N] ")? {
            print("\nNothing was removed.")?;
            if !std::io::stdin().is_terminal() {
                print(" Add `--yes` to agree without a terminal.")?;
            }
            print("\n")?;
            return Ok(ExitCode::from(1));
        }
        for hook in own {
            hook.uninstall()?;
        }
        for edit in &edits {
            edit.apply(&repo.root)?;
        }
        remove_report(&report)?;
        print("\nRemoved. Commits in this repository are no longer checked.\n")?;
    } else {
        print("OdWarden is not installed in this repository.\n")?;
    }
    for hook in shared {
        print(&format!(
            "\nNote: the check in {} stays, because other repositories may use it too.\nRun \
             `odwarden hook uninstall` to remove it for all of them.\n",
            hook.path().display()
        ))?;
    }
    for edit in edits.iter().filter(|edit| edit.change == Change::KeptOther) {
        print(&format!("\nNote: {} is your own and stays.\n", edit.file))?;
    }
    print(&kept(&repo)?)?;
    Ok(ExitCode::SUCCESS)
}

/// Only what OdWarden wrote; the folder goes away when nothing else is in it.
fn remove_report(report: &Path) -> Result<()> {
    if !report.is_file() {
        return Ok(());
    }
    fs::remove_file(report).with_context(|| format!("cannot delete {}", report.display()))?;
    let folder = report.parent().context("the report is in a folder")?;
    let ignore = folder.join(".gitignore");
    let is_alone = fs::read_dir(folder)?.count() == 1;
    if is_alone && fs::read(&ignore).is_ok_and(|content| content == IGNORE) {
        fs::remove_file(&ignore)?;
        fs::remove_dir(folder)?;
    }
    Ok(())
}

/// What stays, because it belongs to the user or to all repositories.
fn kept(repo: &Repo) -> Result<String> {
    let mut out = String::new();
    let mut add = |path: &Path, what: &str| {
        if path.exists() {
            let _ = writeln!(out, "  {}  ({what})", path.display());
        }
    };
    add(&repo.root.join(FILE_NAME), "settings of this repository");
    let restore = repo.git_path("odwarden/restore")?;
    add(&restore, "restore points with your code");
    if let Some(file) = config::user_file() {
        add(&file, "your settings for all repositories");
    }
    if let Some(folder) = store::file().as_deref().and_then(Path::parent) {
        add(folder, "scans, prompts and code of all repositories");
    }
    if let Some(folder) = index::cache_folder() {
        add(&folder, "cache");
    }
    if out.is_empty() {
        return Ok(out);
    }
    Ok(format!(
        "\nThese stay. Delete them yourself if you do not need them:\n{out}\nTo remove the program: \
         `uv tool uninstall odwarden`, or the tool that you installed it with.\n"
    ))
}
