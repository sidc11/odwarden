use std::io::{IsTerminal, stdin};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};

use crate::report::printable;
use crate::rules::{Pack, update};

use super::print;

#[derive(clap::Subcommand)]
pub enum Action {
    /// Show which rules are used and where they come from
    Show,
    /// Print the licence and copyright of the official Odoo rules
    License,
    /// Import the rules from an Odoo checkout, after showing what changes
    Update {
        /// Folder with the Odoo source code. Its last commit is used
        #[arg(long, value_name = "PATH")]
        from: PathBuf,
        /// Apply the update without asking
        #[arg(long)]
        yes: bool,
        /// Write to this folder; used to make the pack that OdWarden ships
        #[arg(long, value_name = "PATH", hide = true)]
        to: Option<PathBuf>,
    },
}

pub fn run(action: Action) -> Result<ExitCode> {
    let (pack, problem) = Pack::load()?;
    if let Some(problem) = problem {
        eprintln!("Note: {problem}");
    }
    match action {
        Action::Show => print(&format!(
            "Rules: {} ({} sections)\nSource: {}/tree/{}/skills\nThese are unmodified files from \
             Odoo, Copyright Odoo S.A., under the LGPLv3.\n`odwarden rules license` prints the \
             licence.\n",
            pack.version(),
            pack.section_ids().count(),
            pack.info.source,
            pack.info.commit
        ))?,
        Action::License => print(&pack.licence_text())?,
        Action::Update { from, yes, to } => {
            let new = update::from_odoo(&from)?;
            let folder = to
                .clone()
                .or_else(update::folder)
                .context("the home folder is not known")?;
            let old = if to.is_some() {
                Pack::read(&folder).ok()
            } else {
                Some(pack)
            };
            if let Some(old) = &old {
                let Some(difference) = update::difference(old, &new) else {
                    print(&format!("The rules are up to date: {}\n", old.version()))?;
                    return Ok(ExitCode::SUCCESS);
                };
                let lines = difference.lines().map(|line| printable(line) + "\n");
                print(&lines.collect::<String>())?;
                if new.info.commit_time <= old.info.commit_time {
                    print("\nThis checkout is not newer than the current rules. Not changed.\n")?;
                    return Ok(ExitCode::from(1));
                }
            }
            if !yes && !is_confirmed()? {
                print("\nNot changed. Add `--yes` to apply this update.\n")?;
                return Ok(ExitCode::from(1));
            }
            update::save(&new, &folder)?;
            print(&format!(
                "\nUpdated to {}: {}\n",
                new.version(),
                folder.display()
            ))?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn is_confirmed() -> Result<bool> {
    if !stdin().is_terminal() {
        return Ok(false);
    }
    print("\nApply this update? [y/N] ")?;
    let mut answer = String::new();
    stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}
