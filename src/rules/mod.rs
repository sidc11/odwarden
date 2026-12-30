//! The official Odoo skills, unmodified, split into the sections that a finding
//! can refer to. A copy is part of the program; `odwarden rules update` can put
//! a newer one next to it.

pub mod mapping;
pub mod update;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};

static SHIPPED: Dir = include_dir!("$CARGO_MANIFEST_DIR/rulepacks/odoo-20");

/// Describes the pack. Everything else in the folder is a copy from Odoo.
const INFO: &str = "pack.toml";
const LICENCES: [&str; 2] = ["LICENSE", "COPYRIGHT"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
    pub odoo_version: String,
    pub source: String,
    pub commit: String,
    /// When the commit was made, in seconds since 1970.
    pub commit_time: i64,
}

pub struct Pack {
    pub info: Info,
    /// The copied files, by path: `skills/odoo-security/SKILL.md`, `LICENSE`.
    pub files: BTreeMap<String, String>,
    sections: HashMap<String, Section>,
}

#[derive(Clone, Debug)]
pub struct Section {
    /// The rule id, such as `odoo-guidelines/orm/set-a-state-never-flip-it`.
    pub id: String,
    pub title: String,
    pub text: String,
    /// The file and the heading, as in a web address.
    link: String,
}

impl Pack {
    /// The newer one of the shipped pack and the one from `rules update`.
    pub fn load() -> Result<(Self, Option<String>)> {
        let shipped = Self::shipped()?;
        let Some(folder) = update::folder().filter(|folder| folder.exists()) else {
            return Ok((shipped, None));
        };
        match Self::read(&folder) {
            Ok(own) if own.info.commit_time > shipped.info.commit_time => Ok((own, None)),
            Ok(_) => Ok((shipped, None)),
            Err(error) => Ok((
                shipped,
                Some(format!(
                    "the updated rules in {} cannot be read, the built-in ones are used ({error:#})",
                    folder.display()
                )),
            )),
        }
    }

    pub fn shipped() -> Result<Self> {
        let mut files = BTreeMap::new();
        let mut todo = vec![&SHIPPED];
        while let Some(folder) = todo.pop() {
            todo.extend(folder.dirs());
            for file in folder.files() {
                let text = file.contents_utf8().context("a rule file is not text")?;
                files.insert(file.path().to_string_lossy().into_owned(), text.to_owned());
            }
        }
        Self::from_files(files)
    }

    pub fn read(folder: &Path) -> Result<Self> {
        let mut files = BTreeMap::new();
        let mut todo = vec![folder.to_path_buf()];
        while let Some(current) = todo.pop() {
            for entry in std::fs::read_dir(&current)? {
                let path = entry?.path();
                if path.is_dir() {
                    todo.push(path);
                } else {
                    let name = path.strip_prefix(folder)?.to_string_lossy().into_owned();
                    files.insert(name, std::fs::read_to_string(&path)?);
                }
            }
        }
        Self::from_files(files)
    }

    fn from_files(mut files: BTreeMap<String, String>) -> Result<Self> {
        let info = files
            .remove(INFO)
            .with_context(|| format!("{INFO} is missing"))?;
        Self::new(toml::from_str(&info)?, files)
    }

    pub fn new(info: Info, files: BTreeMap<String, String>) -> Result<Self> {
        for name in LICENCES {
            if !files.contains_key(name) {
                return Err(anyhow!("{name} is missing"));
            }
        }
        let mut sections = HashMap::new();
        for (path, text) in &files {
            for section in split(path, text) {
                sections.insert(section.id.clone(), section);
            }
        }
        Ok(Self {
            info,
            files,
            sections,
        })
    }

    /// Saved with every scan.
    pub fn version(&self) -> String {
        let commit = &self.info.commit;
        let short = commit.get(..8).unwrap_or(commit);
        format!("odoo-{}@{short}", self.info.odoo_version)
    }

    pub fn section(&self, id: &str) -> Option<&Section> {
        self.sections.get(id)
    }

    pub fn section_ids(&self) -> impl Iterator<Item = &str> {
        self.sections.keys().map(String::as_str)
    }

    /// Where a person can read the rule.
    pub fn address(&self, section: &Section) -> String {
        let (source, commit) = (&self.info.source, &self.info.commit);
        format!("{source}/blob/{commit}/{}", section.link)
    }

    pub fn licence_text(&self) -> String {
        LICENCES.map(|name| self.files[name].as_str()).join("\n")
    }
}

/// Splits a skill into its sections. In `SKILL.md` these are the headings of
/// the second level, in a guideline file those of the first.
fn split(path: &str, text: &str) -> Vec<Section> {
    let inner = path.strip_prefix("skills/").unwrap_or_default();
    let Some(name) = inner.strip_suffix(".md") else {
        return Vec::new();
    };
    let (prefix, mark) = match name.split('/').collect::<Vec<_>>()[..] {
        [skill, "SKILL"] => (skill.to_owned(), "## "),
        [skill, "guidelines", file] => (format!("{skill}/{file}"), "# "),
        _ => return Vec::new(),
    };
    let mut sections: Vec<Section> = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        in_code ^= line.trim_start().starts_with("```");
        if let Some(title) = line.strip_prefix(mark).filter(|_| !in_code) {
            let anchor = anchor(title);
            sections.push(Section {
                id: format!("{prefix}/{anchor}"),
                title: title.replace('`', ""),
                text: String::new(),
                link: format!("{path}#{anchor}"),
            });
        }
        if let Some(section) = sections.last_mut() {
            section.text.push_str(line);
            section.text.push('\n');
        }
    }
    sections
}

/// The name GitHub gives to a heading.
fn anchor(title: &str) -> String {
    title
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// `~/.local/share/odwarden`, for data that is kept.
pub fn data_folder() -> Option<PathBuf> {
    let absolute = |name: &str| {
        let path = PathBuf::from(std::env::var_os(name)?);
        path.is_absolute().then_some(path)
    };
    let folder =
        absolute("XDG_DATA_HOME").or_else(|| Some(absolute("HOME")?.join(".local/share")))?;
    Some(folder.join("odwarden"))
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    use super::*;

    #[test]
    fn the_shipped_pack_is_complete() {
        let pack = Pack::shipped().unwrap();
        assert_eq!(pack.info.commit.len(), 40);
        assert!(pack.info.source.starts_with("https://github.com/odoo/odoo"));
        assert!(pack.files["LICENSE"].contains("GNU LESSER GENERAL PUBLIC LICENSE"));
        assert!(pack.files["COPYRIGHT"].contains("Odoo S.A."));
        assert_eq!(pack.version(), "odoo-20.0@fc9151d7");
    }

    /// The tables in the skills link to sections; all of them must be found.
    #[test]
    fn every_link_in_the_skills_leads_to_a_section() {
        let pack = Pack::shipped().unwrap();
        let link = Regex::new(r"\]\(guidelines/(\w+)\.md#([^)]+)\)").unwrap();
        let own = Regex::new(r"\]\(#([^)]+)\)").unwrap();
        let mut found = 0;
        for skill in ["odoo-guidelines", "odoo-web-guidelines", "odoo-security"] {
            let text = &pack.files[&format!("skills/{skill}/SKILL.md")];
            let files = link
                .captures_iter(text)
                .map(|part| format!("{skill}/{}/{}", &part[1], &part[2]));
            let own = own
                .captures_iter(text)
                .map(|part| format!("{skill}/{}", &part[1]));
            for id in files.chain(own) {
                assert!(pack.section(&id).is_some(), "{id}");
                found += 1;
            }
        }
        assert!(found > 60, "{found}");
    }

    #[test]
    fn code_blocks_do_not_start_a_section() {
        let text = "# One `x`\n```\n# not a title\n```\n## Why\n# Two\n";
        let sections = split("skills/a/guidelines/b.md", text);
        let ids: Vec<&str> = sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a/b/one-x", "a/b/two"]);
        assert_eq!(sections[0].title, "One x");
        assert!(sections[0].text.contains("## Why"));
    }
}
