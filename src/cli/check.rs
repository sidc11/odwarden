use std::process::ExitCode;
use std::time::Instant;

use anyhow::Result;

use crate::checks;
use crate::config::Config;
use crate::git::Repo;
use crate::git::snapshot::{Scope, Snapshot};
use crate::policy;
use crate::report::{Format, Report};

use super::{ScopeArgs, print, with_large_stack};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    scope: ScopeArgs,
    /// How to print the result
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let start = Instant::now();
    let scope = Scope::from(args.scope);
    let repo = Repo::discover()?;
    let (config, mut notices) = Config::load(&repo.root)?;
    let snapshot = Snapshot::take(&repo, &scope, &config.addons_paths)?;
    let (outcome, files_checked) =
        with_large_stack(move || (checks::run(&snapshot), snapshot.files.len()))?;
    notices.extend(outcome.notices);
    let report = Report {
        version: 1,
        scope: scope.name(),
        blocked: policy::blocks(&config.policy, &outcome.findings),
        files_checked,
        duration_ms: start.elapsed().as_millis(),
        findings: outcome.findings,
        exceptions: outcome.exceptions,
        notices,
    };
    print(&report.render(args.format))?;
    Ok(ExitCode::from(u8::from(report.blocked)))
}
