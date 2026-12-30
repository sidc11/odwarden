//! `odwarden.toml` in the root of the repository. Every setting is optional.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::finding::Severity;

pub const FILE_NAME: &str = "odwarden.toml";
const SUPPORTED_ODOO: &str = "20.0";

/// Documented settings that this version accepts but does not use yet.
const NOT_USED_YET: [&str; 2] = ["ai", "policy.stable_policy"];

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Config {
    pub odoo_version: String,
    /// Folders that contain modules, relative to the repository root.
    pub addons_paths: Vec<PathBuf>,
    /// The Odoo source code.
    pub odoo_path: Option<PathBuf>,
    pub policy: Policy,
}

/// Paths that differ per computer, in `~/.config/odwarden/odwarden.toml`. They
/// are used in every repository, after the paths of the repository itself.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct UserConfig {
    addons_paths: Vec<PathBuf>,
    odoo_path: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub block_on: Vec<Severity>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            odoo_version: SUPPORTED_ODOO.to_owned(),
            addons_paths: vec![PathBuf::from(".")],
            odoo_path: None,
            policy: Policy::default(),
        }
    }
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            block_on: vec![Severity::Blocker],
        }
    }
}

impl Config {
    /// Loads the settings, plus notices the user should see.
    pub fn load(root: &Path) -> Result<(Self, Vec<String>)> {
        let (mut config, notices) = match read(&root.join(FILE_NAME))? {
            Some(text) => {
                Self::parse(&text).with_context(|| format!("{FILE_NAME} is not valid"))?
            }
            None => (Self::default(), Vec::new()),
        };
        if let Some(path) = user_file()
            && let Some(text) = read(&path)?
        {
            let user: UserConfig = toml::from_str(&text)
                .with_context(|| format!("{} is not valid", path.display()))?;
            config.add(user);
        }
        Ok((config, notices))
    }

    fn add(&mut self, user: UserConfig) {
        self.addons_paths.extend(user.addons_paths);
        self.odoo_path = self.odoo_path.take().or(user.odoo_path);
    }

    /// Every folder that may hold modules, in the order Odoo searches them.
    pub fn module_folders(&self, root: &Path) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = self
            .addons_paths
            .iter()
            .map(|path| absolute(root, path))
            .collect();
        if let Some(path) = &self.odoo_path {
            let odoo = absolute(root, path);
            folders.extend([odoo.join("odoo/addons"), odoo.join("addons")]);
        }
        let mut seen = std::collections::HashSet::new();
        folders.retain(|folder| seen.insert(folder.clone()));
        folders
    }

    fn parse(text: &str) -> Result<(Self, Vec<String>)> {
        let mut notices = Vec::new();
        let config: Self = serde_ignored::deserialize(toml::Deserializer::parse(text)?, |key| {
            let key = key.to_string();
            if !NOT_USED_YET.contains(&key.as_str()) {
                notices.push(format!("{FILE_NAME}: unknown setting `{key}` is ignored"));
            }
        })?;
        if config.odoo_version != SUPPORTED_ODOO {
            notices.push(format!(
                "{FILE_NAME}: Odoo {} is not supported, the rules are for Odoo {SUPPORTED_ODOO}",
                config.odoo_version
            ));
        }
        Ok((config, notices))
    }
}

fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
}

fn user_file() -> Option<PathBuf> {
    let folder = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(folder.join("odwarden").join(FILE_NAME))
}

/// A path from the settings. `~` is the home folder, as in a terminal.
fn absolute(root: &Path, path: &Path) -> PathBuf {
    let full = match (path.strip_prefix("~"), std::env::var_os("HOME")) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => root.join(path),
    };
    // Links and `..` must not hide that a folder is inside the repository.
    full.canonicalize().unwrap_or(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_the_defaults() {
        let (config, notices) = Config::parse("").unwrap();
        assert_eq!(config.addons_paths, [PathBuf::from(".")]);
        assert_eq!(config.policy.block_on, [Severity::Blocker]);
        assert!(notices.is_empty());
    }

    #[test]
    fn documented_example_loads_without_notices() {
        let (config, notices) = Config::parse(
            r#"
            odoo_version = "20.0"
            addons_paths = ["addons", "extra"]
            odoo_path = "/opt/odoo"
            [ai]
            model = "sonnet"
            [policy]
            block_on = ["blocker", "warning"]
            stable_policy = false
            "#,
        )
        .unwrap();
        assert_eq!(config.addons_paths.len(), 2);
        assert_eq!(config.policy.block_on.len(), 2);
        assert!(notices.is_empty(), "{notices:?}");
    }

    #[test]
    fn paths_of_the_user_come_after_those_of_the_project() {
        let (mut config, _) = Config::parse("odoo_path = \"/a/odoo\"").unwrap();
        config.add(toml::from_str("odoo_path = \"/b\"\naddons_paths = [\"/enterprise\"]").unwrap());
        assert_eq!(
            config.module_folders(Path::new("/repo")),
            [
                "/repo/.",
                "/enterprise",
                "/a/odoo/odoo/addons",
                "/a/odoo/addons"
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn typing_mistakes_are_mentioned() {
        let (_, notices) = Config::parse("adons_paths = []\n[policy]\nblok_on = []").unwrap();
        assert_eq!(notices.len(), 2);
        assert!(notices[1].contains("policy.blok_on"));
    }

    #[test]
    fn other_odoo_versions_are_mentioned() {
        let (_, notices) = Config::parse("odoo_version = \"18.0\"").unwrap();
        assert!(notices[0].contains("18.0"));
    }

    #[test]
    fn invalid_values_are_errors() {
        assert!(Config::parse("addons_paths = 3").is_err());
        assert!(Config::parse("[policy]\nblock_on = [\"maybe\"]").is_err());
    }
}
