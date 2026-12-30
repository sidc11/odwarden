use std::os::unix::fs::PermissionsExt;
use std::process::ExitCode;

use anyhow::Result;

use crate::agents::{self, Change};
use crate::git::Repo;

use super::print;

#[derive(clap::Subcommand)]
pub enum Action {
    /// Add the guard for Claude Code, a skill and a part of `AGENTS.md`. Your own
    /// settings and texts in these files stay
    Install,
    /// Remove these again
    Uninstall,
}

pub fn run(action: &Action) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let (changes, word) = match action {
        Action::Install => (agents::install(&repo.root)?, "Updated"),
        Action::Uninstall => (agents::uninstall(&repo.root)?, "Removed from"),
    };
    let mut out = String::new();
    for (file, change) in &changes {
        out += &match change {
            Change::Written => format!("{word}: {file}\n"),
            Change::Unchanged => format!("Nothing to do: {file}\n"),
            Change::KeptOther => format!("Kept, because it is your own: {file}\n"),
        };
    }
    if changes.is_empty() {
        out.push_str("Nothing is installed.\n");
    }
    if matches!(action, Action::Install) && !is_on_path() {
        out.push_str(
            "\nNote: Claude Code cannot find `odwarden`, so the guard does not work yet. Put the \
             folder of the program in PATH.\n",
        );
    }
    print(&out)?;
    Ok(ExitCode::SUCCESS)
}

/// The settings are shared with the team, so they hold no path of this computer.
fn is_on_path() -> bool {
    let folders = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&folders).any(|folder| {
        std::fs::metadata(folder.join("odwarden"))
            .is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
    })
}
