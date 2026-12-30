use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::process::ExitCode;

use anyhow::Result;

use crate::config::Config;
use crate::git::Repo;
use crate::git::snapshot::Scope;
use crate::index::Index;
use crate::index::registry::Registry;

use super::print;

/// Shows which modules are known. Names can only be checked when every module
/// that is needed is found.
pub fn run() -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let (config, notices) = Config::load(&repo.root)?;
    let index = Index::load(&repo, &config, &Scope::Working)?;
    let mut out = String::new();
    for notice in notices {
        let _ = writeln!(out, "Note: {notice}");
    }
    let odoo = match &config.odoo_path {
        Some(path) => path.display().to_string(),
        None => "not set".to_owned(),
    };
    let _ = writeln!(out, "Odoo source: {odoo}");
    for folder in config.module_folders(&repo.root) {
        if !folder.is_dir() {
            let _ = writeln!(out, "Folder not found: {}", folder.display());
        }
    }
    let own: Vec<&str> = index.own_modules().collect();
    let _ = writeln!(
        out,
        "Modules: {} known, {} of them in this repository",
        index.modules.len(),
        own.len()
    );
    let mut needed: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for module in own {
        for missing in Registry::new(&index, module).missing {
            needed.entry(missing).or_default().insert(module);
        }
    }
    for (missing, modules) in &needed {
        let state = if index.modules.contains_key(*missing) {
            "Not readable"
        } else {
            "Missing"
        };
        let modules: Vec<&str> = modules.iter().copied().collect();
        let _ = writeln!(
            out,
            "{state}: `{missing}`, needed by {}",
            modules.join(", ")
        );
    }
    let _ = if needed.is_empty() {
        writeln!(out, "Every needed module is known: names are checked.")
    } else {
        writeln!(out, "\n{HOW_TO_FIX}")
    };
    print(&out)?;
    Ok(ExitCode::from(u8::from(!needed.is_empty())))
}

const HOW_TO_FIX: &str = "Names are not checked in modules that need these. Set `odoo_path`, and \
    `addons_paths` for other folders such as Enterprise,\nin `odwarden.toml` of the repository, or \
    in `~/.config/odwarden/odwarden.toml` for this computer only.";

/// The note in a report when names could not be checked.
pub fn not_checked(missing: &BTreeSet<String>) -> String {
    const SHOWN: usize = 5;
    let names: Vec<&str> = missing.iter().take(SHOWN).map(String::as_str).collect();
    let more = match missing.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!(
        "Names of models, fields and XML ids were not checked everywhere: module {}{more} is not \
         known. Run `odwarden doctor` to see what to set.",
        names.join(", ")
    )
}
