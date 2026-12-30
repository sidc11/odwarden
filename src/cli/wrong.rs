use std::fmt::Write;
use std::process::ExitCode;

use anyhow::{Result, bail};

use crate::git::Repo;
use crate::report::printable;
use crate::store::{Store, Wrong};

use super::print;

#[derive(clap::Args)]
pub struct Args {
    /// The id in brackets behind a finding. Without it, everything that is
    /// marked as wrong in this project is listed
    id: Option<String>,
    /// Why it is wrong. This helps the AI to judge similar code
    #[arg(long, value_name = "TEXT", requires = "id", conflicts_with = "undo")]
    reason: Option<String>,
    /// Take the mark away, so that it can be reported again
    #[arg(long, requires = "id")]
    undo: bool,
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let mut store = Store::open()?;
    let Some(id) = &args.id else {
        print(&list(&store.wrong(&repo.root)?))?;
        return Ok(ExitCode::SUCCESS);
    };
    let id = id.trim_matches(['[', ']']).to_lowercase();
    if args.undo {
        if !store.unmark_wrong(&repo.root, &id)? {
            bail!("no finding with the id {id} is marked as wrong in this project");
        }
        print(&format!("{id} can be reported again.\n"))?;
    } else {
        if !store.mark_wrong(&repo.root, &id, args.reason.as_deref())? {
            bail!("no scan of this project has a finding with the id {id}");
        }
        print(&format!(
            "{id} is removed and will not be reported again for the same code.\n"
        ))?;
    }
    Ok(ExitCode::SUCCESS)
}

fn list(wrong: &[Wrong]) -> String {
    if wrong.is_empty() {
        return "Nothing is marked as wrong in this project.\n".to_owned();
    }
    let mut out = String::new();
    for finding in wrong {
        let _ = writeln!(
            out,
            "{}  {}:{}   {}\n  {}",
            finding.fingerprint,
            printable(&finding.file),
            finding.line,
            finding.rule,
            printable(&finding.message)
        );
        if let Some(reason) = &finding.reason {
            let _ = writeln!(out, "  Wrong because: {}", printable(reason));
        }
    }
    out
}
