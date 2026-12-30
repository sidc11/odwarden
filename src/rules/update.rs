//! Imports newer skills from an Odoo checkout. The files are read from the last
//! commit there, so that the recorded commit is always the real source.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use imara_diff::{Algorithm, Diff, InternedInput};

use super::{INFO, Info, LICENCES, Pack, data_folder, mapping};
use crate::git::Repo;

const VERSION: &str = "20.0";
const SOURCE: &str = "https://github.com/odoo/odoo";
const MAX_SIZE: u64 = 1024 * 1024;

/// Where an updated pack is kept.
pub fn folder() -> Option<PathBuf> {
    Some(data_folder()?.join("rules/odoo-20"))
}

/// Reads the skills and licence files of an Odoo checkout.
pub fn from_odoo(path: &Path) -> Result<Pack> {
    let repo = Repo::at(path)?;
    let release = repo
        .git(["show", "HEAD:odoo/release.py"])
        .with_context(|| format!("{} is not an Odoo checkout", path.display()))?;
    let release = String::from_utf8_lossy(&release).replace(' ', "");
    if !release.contains("\nversion_info=(20,0,") {
        bail!("{} is not Odoo {VERSION}", path.display());
    }
    let listed = repo.git([
        "ls-tree",
        "-r",
        "-z",
        "--full-tree",
        "HEAD",
        "--",
        "skills",
        LICENCES[0],
        LICENCES[1],
    ])?;
    let listed = String::from_utf8(listed).context("a file name is not text")?;
    let mut ids: BTreeMap<&str, &str> = BTreeMap::new();
    for line in listed.split('\0').filter(|line| !line.is_empty()) {
        let (head, name) = line.split_once('\t').context("unexpected list from git")?;
        // `mode type id`; links and submodules are not copied.
        if let [mode, "blob", id] = head.split(' ').collect::<Vec<_>>()[..]
            && mode.starts_with("100")
        {
            ids.insert(name, id);
        }
    }
    let wanted: Vec<&str> = ids.values().copied().collect();
    let blobs = repo.read_blobs(&wanted, MAX_SIZE)?;
    let mut files = BTreeMap::new();
    for (name, id) in ids {
        let content = blobs
            .get(id)
            .with_context(|| format!("{name} is too large"))?;
        let text = String::from_utf8(content.clone())
            .with_context(|| format!("{name} is not a text file"))?;
        files.insert(name.to_owned(), text);
    }
    if !files.keys().any(|name| name.starts_with("skills/")) {
        bail!("there is no `skills` folder in {}", path.display());
    }
    let line = |args: [&str; 3]| -> Result<String> {
        Ok(String::from_utf8(repo.git(args)?)?.trim().to_owned())
    };
    let info = Info {
        odoo_version: VERSION.to_owned(),
        source: SOURCE.to_owned(),
        commit: line(["rev-parse", "--verify", "HEAD"])?,
        commit_time: line(["show", "-s", "--format=%ct"])?.parse()?,
    };
    Pack::new(info, files)
}

/// What an update would change, for a person to read. `None`: nothing.
pub fn difference(old: &Pack, new: &Pack) -> Option<String> {
    if old.files == new.files {
        return None;
    }
    let mut out = format!("From {} to {}\n", old.version(), new.version());
    let names: BTreeSet<&String> = old.files.keys().chain(new.files.keys()).collect();
    for name in names {
        let (before, after) = (old.files.get(name), new.files.get(name));
        let state = match (before, after) {
            (None, _) => "new",
            (_, None) => "removed",
            (before, after) if before == after => continue,
            _ => "changed",
        };
        let _ = writeln!(out, "\n{name} ({state})");
        let before = before.map(String::as_str).unwrap_or_default();
        let after = after.map(String::as_str).unwrap_or_default();
        lines(before, after, &mut out);
    }
    let used = used_sections();
    let missing: Vec<&str> = used
        .iter()
        .copied()
        .filter(|id| new.section(id).is_none())
        .collect();
    if !missing.is_empty() {
        let _ = write!(
            out,
            "\nThese sections no longer exist and will not be checked until OdWarden itself is \
             updated:\n  {}\n",
            missing.join("\n  ")
        );
    }
    let known: BTreeSet<&str> = old.section_ids().collect();
    let mut added: Vec<&str> = new.section_ids().filter(|id| !known.contains(id)).collect();
    added.sort_unstable();
    if !added.is_empty() {
        let _ = write!(
            out,
            "\nThese sections are new and will not be used until OdWarden itself is updated:\n  \
             {}\n",
            added.join("\n  ")
        );
    }
    Some(out)
}

fn lines(before: &str, after: &str, out: &mut String) {
    let mut input = InternedInput::default();
    input.update_before(before.lines());
    input.update_after(after.lines());
    let (old, new): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    for hunk in Diff::compute(Algorithm::Histogram, &input).hunks() {
        let _ = writeln!(out, "  line {}:", hunk.after.start + 1);
        for line in &old[hunk.before.start as usize..hunk.before.end as usize] {
            let _ = writeln!(out, "  - {line}");
        }
        for line in &new[hunk.after.start as usize..hunk.after.end as usize] {
            let _ = writeln!(out, "  + {line}");
        }
    }
}

/// Every section that the mapping can name.
fn used_sections() -> BTreeSet<&'static str> {
    const ONE_OF_EACH: [&str; 13] = [
        "a/__manifest__.py",
        "a/models/a.py",
        "a/controllers/a.py",
        "a/report/a.py",
        "a/tests/a.py",
        "a/views/a.xml",
        "a/security/a.csv",
        "a/static/src/a.js",
        "a/static/src/a.xml",
        "a/static/src/a.scss",
        "a/static/tests/a.js",
        "a/static/lib/a.js",
        "a.sh",
    ];
    let paths = ONE_OF_EACH.iter().map(Path::new);
    paths
        .flat_map(mapping::sections)
        .map(|(_, id)| id)
        .collect()
}

/// Writes the pack to a folder, replacing what is there in one step.
pub fn save(pack: &Pack, folder: &Path) -> Result<()> {
    let parent = folder.parent().context("this folder cannot be used")?;
    fs::create_dir_all(parent)?;
    if folder.exists() && Pack::read(folder).is_err() && fs::read_dir(folder)?.next().is_some() {
        bail!(
            "{} exists and does not hold a rule pack; it was not changed",
            folder.display()
        );
    }
    let new = tempfile::Builder::new()
        .prefix(".new-rules-")
        .tempdir_in(parent)?;
    let content = new.path().join("pack");
    for (name, text) in &pack.files {
        let path = content.join(name);
        fs::create_dir_all(path.parent().expect("a file is in a folder"))?;
        fs::write(path, text)?;
    }
    let info = format!(
        "# Written by `odwarden rules update`. All other files in this folder are unmodified\n\
         # copies from Odoo, Copyright Odoo S.A., under the LGPLv3: see LICENSE and COPYRIGHT.\n{}",
        toml::to_string(&pack.info)?
    );
    fs::write(content.join(INFO), info)?;
    if folder.exists() {
        // The old pack goes away together with the temporary folder.
        fs::rename(folder, new.path().join("old"))?;
    }
    fs::rename(content, folder)?;
    Ok(())
}
