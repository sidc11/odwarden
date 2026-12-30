use std::fmt::Write;
use std::process::ExitCode;

use anyhow::Result;
use clap::Subcommand;

use crate::checks::hints;
use crate::config::Config;
use crate::git::Repo;
use crate::git::snapshot::{Scope, Snapshot};

use super::{ScopeArgs, print, with_large_stack};

#[derive(Subcommand)]
pub enum Action {
    /// Print the private hints. They are not problems, only places to look at
    Hints(ScopeArgs),
}

pub fn run(action: Action) -> Result<ExitCode> {
    let Action::Hints(scope) = action;
    let repo = Repo::discover()?;
    let (config, _) = Config::load(&repo.root)?;
    let snapshot = Snapshot::take(&repo, &Scope::from(scope), &config.addons_paths)?;
    let hints = with_large_stack(move || hints::find(&snapshot))?;
    let mut out = String::new();
    for hint in &hints {
        let _ = writeln!(out, "{hint:?}");
    }
    let _ = writeln!(out, "{} hints", hints.len());
    print(&out)?;
    Ok(ExitCode::SUCCESS)
}
