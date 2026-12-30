use std::fmt::Write;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::Result;
use clap::Subcommand;

use crate::checks::{hints, names};
use crate::config::Config;
use crate::git::Repo;
use crate::git::snapshot::{Scope, Snapshot};
use crate::index::Index;

use super::{ScopeArgs, load_index, print, with_large_stack};

#[derive(Subcommand)]
pub enum Action {
    /// Print the private hints. They are not problems, only places to look at
    Hints(ScopeArgs),
    /// Load the index of names and print how long that takes
    Index(ScopeArgs),
}

pub fn run(action: Action) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let (config, _) = Config::load(&repo.root)?;
    let out = match action {
        Action::Hints(scope) => hints(&repo, &config, &Scope::from(scope))?,
        Action::Index(scope) => index(&repo, &config, &Scope::from(scope))?,
    };
    print(&out)?;
    Ok(ExitCode::SUCCESS)
}

fn hints(repo: &Repo, config: &Config, scope: &Scope) -> Result<String> {
    let snapshot = Snapshot::take(repo, scope, &config.addons_paths)?;
    let index = load_index(repo, config, scope, &snapshot)?;
    let hints = with_large_stack(move || {
        let names = index.map(|index| names::check(&snapshot, &index));
        hints::find(&snapshot, &names.unwrap_or_default().doubts)
    })?;
    let mut out = String::new();
    for hint in &hints {
        let _ = writeln!(out, "{hint:?}");
    }
    let _ = writeln!(out, "{} hints", hints.len());
    Ok(out)
}

fn index(repo: &Repo, config: &Config, scope: &Scope) -> Result<String> {
    let start = Instant::now();
    let index = Index::load(repo, config, scope)?;
    Ok(format!(
        "{} modules, {} files, {} read again, {} ms\n",
        index.modules.len(),
        index.stats.files,
        index.stats.updated,
        start.elapsed().as_millis()
    ))
}
