use std::process::ExitCode;

use anyhow::Result;

use crate::git::Repo;
use crate::git::hooks::{HookFile, Installed, Status};

#[derive(clap::Subcommand)]
pub enum Action {
    /// Check every commit in this repository; an existing hook keeps running
    Install {
        /// Allow a hooks folder outside this repository (`core.hooksPath`).
        /// Every repository that uses that folder is then checked too
        #[arg(long)]
        shared: bool,
    },
    /// Remove the check and restore the hook that was there before
    Uninstall,
    /// Show whether commits are checked (exit code 0 = yes, 1 = no)
    Status,
}

pub fn run(action: Action) -> Result<ExitCode> {
    let hook = HookFile::locate(&Repo::discover()?)?;
    let path = hook.path().display();
    match action {
        Action::Install { shared } => {
            let program = std::env::current_exe()?;
            match hook.install(&program, shared)? {
                Installed::New => println!("Commits are now checked: {path}"),
                Installed::WithExisting => {
                    println!(
                        "Commits are now checked: {path}\nYour existing hook still runs first."
                    );
                }
                Installed::Unchanged => println!("Already installed: {path}"),
                Installed::Refreshed => println!("Already installed, updated: {path}"),
            }
        }
        Action::Uninstall => {
            if hook.uninstall()? {
                println!("Commits are no longer checked: {path}");
            } else {
                println!("The hook is not installed, nothing to do: {path}");
            }
        }
        Action::Status => match hook.status()? {
            Status::Installed => println!("Installed: {path}"),
            Status::NotExecutable => {
                println!("Installed, but Git skips it because it is not executable: {path}");
                return Ok(ExitCode::from(1));
            }
            Status::OtherHook => {
                println!("Not installed; another hook exists: {path}");
                return Ok(ExitCode::from(1));
            }
            Status::Missing => {
                println!("Not installed: {path}");
                return Ok(ExitCode::from(1));
            }
        },
    }
    Ok(ExitCode::SUCCESS)
}
