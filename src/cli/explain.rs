use std::process::ExitCode;

use anyhow::{Result, bail};

use crate::explain;
use crate::git::Repo;
use crate::rules::Pack;
use crate::store::Store;

use super::print;

#[derive(clap::Args)]
pub struct Args {
    /// The id in brackets behind a finding, or the name of a rule such as
    /// `odoo/unknown-field`
    id: String,
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let id = args.id.trim_matches(['[', ']']).to_lowercase();
    let (pack, _) = Pack::load()?;
    let out = if id.contains('/') {
        explain::rule(&id, &pack)
    } else {
        let repo = Repo::discover()?;
        let found = Store::open()?.finding(&repo.root, &id)?;
        found.map(|found| explain::finding(&found, &pack))
    };
    let Some(out) = out else {
        bail!("no scan of this project has a finding with the id {id}, and it is not a rule");
    };
    print(&out)?;
    Ok(ExitCode::SUCCESS)
}
