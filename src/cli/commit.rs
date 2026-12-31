use std::process::{Command, ExitCode};

use anyhow::{Context, Result};

use crate::git::Repo;
use crate::git::snapshot::{Scope, staged_changes};
use crate::report::Format;
use crate::summary::Summary;

use super::check::{CHECKED, exit_code};
use super::scan::{Options, content_key, scan};
use super::{print, watch};

#[derive(clap::Args)]
pub struct Args {
    /// The commit message; use it again for another paragraph. Without it, Git
    /// opens your editor
    #[arg(short, long, value_name = "TEXT")]
    message: Vec<String>,
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let changes = staged_changes(&repo)?;
    watch::wait_for_review(&repo)?;
    let options = Options {
        // Before the check: whatever is staged later gets another key.
        content_key: Some(content_key(&repo)?),
        ..Options::new(Scope::Staged)
    };
    let done = scan(repo, options)?;
    if !done.stopped {
        print(&done.report.render(Format::Text))?;
    }
    if done.stopped || done.report.blocked {
        return Ok(exit_code(&done));
    }
    print(&format!("\n{}\n", Summary::new(&changes, &done.files)))?;
    let mut commit = Command::new("git");
    commit.arg("commit");
    for message in &args.message {
        commit.arg("-m").arg(message);
    }
    if let Some(id) = done.id {
        commit.env(CHECKED, id.to_string());
    }
    let status = commit.status().context("cannot run git")?;
    let code = status.code().and_then(|code| u8::try_from(code).ok());
    Ok(ExitCode::from(code.unwrap_or(1)))
}
