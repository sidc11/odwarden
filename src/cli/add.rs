use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Result, bail};

use crate::git::Repo;
use crate::git::snapshot::Scope;
use crate::git::trial::Trial;
use crate::report::Format;

use super::check::exit_code;
use super::print;
use super::scan::{Options, scan};

#[derive(clap::Args)]
pub struct Args {
    /// The files or folders to stage, as for `git add`
    #[arg(required = true, value_name = "PATH")]
    paths: Vec<OsString>,
    /// Only the local checks: no AI, and nothing leaves this computer
    #[arg(long)]
    local: bool,
    /// How to print the result
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let real = Repo::discover()?;
    let trial = Trial::add(Path::new("."), &[], &args.paths)?;
    let expected = staged(&trial.repo, &trial)?;
    let options = Options {
        name: "add",
        only: Some(trial.files.clone()),
        local: args.local,
        ..Options::new(Scope::Staged)
    };
    let done = scan(trial.repo.clone(), options)?;
    if !done.stopped {
        print(&done.report.render(args.format))?;
    }
    if done.stopped || done.report.blocked {
        eprintln!("\nNothing was staged.");
        return Ok(exit_code(&done));
    }
    let mut add = std::process::Command::new("git");
    if !add
        .arg("add")
        .arg("--")
        .args(&args.paths)
        .status()?
        .success()
    {
        bail!("`git add` failed");
    }
    if staged(&real, &trial)? != expected {
        bail!("a file was changed during the check, so other content is staged now. Run it again");
    }
    eprintln!("\nStaged.");
    Ok(ExitCode::SUCCESS)
}

/// The staged content of the files that the check was about.
fn staged(repo: &Repo, trial: &Trial) -> Result<BTreeSet<Vec<u8>>> {
    let all = repo.staged_state()?;
    let is_checked = |line: &&[u8]| {
        let tab = line.iter().position(|&byte| byte == b'\t');
        tab.is_some_and(|tab| {
            let mut path = crate::git::paths(&line[tab + 1..]);
            path.next().is_some_and(|path| trial.files.contains(&path))
        })
    };
    let lines = all.split(|&byte| byte == 0).filter(is_checked);
    Ok(lines.map(<[u8]>::to_vec).collect())
}
