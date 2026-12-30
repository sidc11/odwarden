//! `odwarden.toml` in the root of the repository. Every setting is optional.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::finding::Severity;

pub const FILE_NAME: &str = "odwarden.toml";
const SUPPORTED_ODOO: &str = "20.0";

/// Documented settings that this version accepts but does not use yet.
const NOT_USED_YET: [&str; 3] = ["odoo_path", "ai", "policy.stable_policy"];

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Config {
    pub odoo_version: String,
    /// Folders that contain modules, relative to the repository root.
    pub addons_paths: Vec<PathBuf>,
    pub policy: Policy,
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
        let path = root.join(FILE_NAME);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).with_context(|| format!("{FILE_NAME} is not valid")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok((Self::default(), Vec::new()))
            }
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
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
