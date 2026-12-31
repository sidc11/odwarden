use std::process::ExitCode;

use anyhow::Result;

use crate::git::Repo;
use crate::git::hooks::{HookFile, Installed, Kind, Status};

#[derive(clap::Subcommand)]
pub enum Action {
    /// Check every commit in this repository; an existing hook keeps running
    Install {
        /// Allow a hooks folder outside this repository (`core.hooksPath`).
        /// Every repository that uses that folder is then checked too
        #[arg(long)]
        shared: bool,
        /// Also check that commit messages have the format of Odoo:
        /// `[TAG] module: summary`, and why the change is made
        #[arg(long)]
        message: bool,
    },
    /// Remove the checks and restore the hook that was there before
    Uninstall,
    /// Show whether commits are checked (exit code 0 = yes, 1 = no)
    Status,
}

pub fn run(action: Action) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let hook = HookFile::locate(&repo, Kind::Commit)?;
    let of_message = HookFile::locate(&repo, Kind::Message)?;
    let path = hook.path().display();
    match action {
        Action::Install { shared, message } => {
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
            // An installed one is kept up to date without the option.
            if message || is_installed(&of_message)? {
                of_message.install(&program, shared)?;
                println!(
                    "Commit messages are checked: {}",
                    of_message.path().display()
                );
            }
        }
        Action::Uninstall => {
            if of_message.uninstall()? {
                println!(
                    "Commit messages are no longer checked: {}",
                    of_message.path().display()
                );
            }
            if hook.uninstall()? {
                println!("Commits are no longer checked: {path}");
            } else {
                println!("The hook is not installed, nothing to do: {path}");
            }
        }
        Action::Status => match hook.status()? {
            Status::Installed => {
                println!("Installed: {path}");
                if is_installed(&of_message)? {
                    println!("Installed: {}", of_message.path().display());
                }
            }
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

pub fn is_installed(hook: &HookFile) -> Result<bool> {
    Ok(matches!(
        hook.status()?,
        Status::Installed | Status::NotExecutable
    ))
}
