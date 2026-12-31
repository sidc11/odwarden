//! `odwarden.toml` in the root of the repository. Every setting is optional.

use std::io::ErrorKind;
use std::num::{NonZeroU32, NonZeroU64};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::finding::Severity;

pub const FILE_NAME: &str = "odwarden.toml";
pub const SUPPORTED_ODOO: &str = "20.0";
/// Spending limit for one check with the API, in US dollars.
const DEFAULT_MAX_COST: f64 = 1.0;

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Config {
    pub odoo_version: String,
    /// Folders that contain modules, relative to the repository root.
    pub addons_paths: Vec<PathBuf>,
    /// The Odoo source code.
    pub odoo_path: Option<PathBuf>,
    pub ai: AiConfig,
    pub policy: Policy,
    /// Only from the settings of the user, because all projects share the record.
    #[serde(skip)]
    pub storage: Storage,
    /// Only from the settings of the user: a project must not choose a program.
    #[serde(skip)]
    pub server: Server,
}

/// `[try]` in the settings of the user: how `odwarden try` starts Odoo.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    /// The Python with the libraries of Odoo.
    pub python: Option<PathBuf>,
    /// Settings of an Odoo server, to connect to PostgreSQL.
    pub odoo_conf: Option<PathBuf>,
}

/// `[storage]` in the settings of the user.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Storage {
    /// After this time, prompts, answers and code are deleted from the record.
    pub keep_prompts_days: NonZeroU32,
}

impl Default for Storage {
    fn default() -> Self {
        Self {
            keep_prompts_days: NonZeroU32::new(90).expect("not zero"),
        }
    }
}

/// `[ai]`: the settings of the project, combined with those of the user.
#[derive(Debug, Deserialize)]
#[serde(from = "AiOptions")]
pub struct AiConfig {
    pub provider: ProviderKind,
    pub model: String,
    /// Time for one question.
    pub timeout_sec: u64,
    pub on_ai_error: OnAiError,
    /// Tokens per day, for all projects together.
    pub daily_token_limit: Option<u64>,
    /// The most that one check may cost, in US dollars at list price.
    pub max_cost_usd: Option<f64>,
    /// What was really written, to combine it with the settings of the user.
    written: AiOptions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    ClaudeCode,
    /// With an API key, for CI. Only the settings of the user can choose it.
    ClaudeApi,
    /// No AI review: nothing leaves this computer.
    None,
}

/// What a review that could not finish means for the commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnAiError {
    Warn,
    Block,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct AiOptions {
    provider: Option<ProviderKind>,
    model: Option<Model>,
    timeout_sec: Option<NonZeroU64>,
    on_ai_error: Option<OnAiError>,
    daily_token_limit: Option<u64>,
    max_cost_usd: Option<Money>,
}

/// An amount in US dollars that is more than nothing.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Deserialize)]
#[serde(try_from = "f64")]
struct Money(f64);

impl TryFrom<f64> for Money {
    type Error = String;

    fn try_from(amount: f64) -> Result<Self, String> {
        (amount.is_finite() && amount > 0.0)
            .then_some(Self(amount))
            .ok_or_else(|| "this must be more than 0".to_owned())
    }
}

/// A model name that is safe to give to another program.
#[derive(Clone, Debug, Deserialize)]
#[serde(try_from = "String")]
struct Model(String);

impl TryFrom<String> for Model {
    type Error = String;

    fn try_from(name: String) -> Result<Self, String> {
        let is_safe = name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-:/@[]".contains(c));
        is_safe
            .then_some(Self(name))
            .ok_or_else(|| "this is not the name of a model".to_owned())
    }
}

impl From<AiOptions> for AiConfig {
    fn from(written: AiOptions) -> Self {
        let provider = written.provider.unwrap_or(ProviderKind::ClaudeCode);
        // Every call to the API costs money, so there is always a limit.
        let default_cost = (provider == ProviderKind::ClaudeApi).then_some(DEFAULT_MAX_COST);
        Self {
            provider,
            model: written
                .model
                .as_ref()
                .map_or_else(|| "sonnet".to_owned(), |model| model.0.clone()),
            timeout_sec: written.timeout_sec.map_or(90, NonZeroU64::get),
            on_ai_error: written.on_ai_error.unwrap_or(OnAiError::Warn),
            daily_token_limit: written.daily_token_limit,
            max_cost_usd: written.max_cost_usd.map(|cost| cost.0).or(default_cost),
            written,
        }
    }
}

impl Default for AiConfig {
    fn default() -> Self {
        AiOptions::default().into()
    }
}

impl AiConfig {
    /// For `odwarden eval`, which does not use the settings of a project.
    pub fn for_model(model: &str, timeout_sec: u64) -> Result<Self> {
        let model = Model::try_from(model.to_owned()).map_err(anyhow::Error::msg)?;
        Ok(AiOptions {
            model: Some(model),
            timeout_sec: NonZeroU64::new(timeout_sec),
            ..AiOptions::default()
        }
        .into())
    }

    /// The project decides, except that a user can always switch the AI off
    /// and lower the limits. Only the user can choose the API, because a cloned
    /// repository must not spend their money.
    fn combine(&self, user: AiOptions) -> Self {
        let own = self.written.clone();
        let is_off = |options: &AiOptions| options.provider == Some(ProviderKind::None);
        let provider = if is_off(&own) || is_off(&user) {
            Some(ProviderKind::None)
        } else {
            Some(user.provider.unwrap_or(ProviderKind::ClaudeCode))
        };
        let limits = own.daily_token_limit.into_iter();
        let costs = own.max_cost_usd.into_iter().chain(user.max_cost_usd);
        AiOptions {
            provider,
            model: own.model.or(user.model),
            timeout_sec: own.timeout_sec.or(user.timeout_sec),
            on_ai_error: own.on_ai_error.or(user.on_ai_error),
            daily_token_limit: limits.chain(user.daily_token_limit).min(),
            max_cost_usd: costs.reduce(|a, b| if b < a { b } else { a }),
        }
        .into()
    }
}

/// Paths that differ per computer and settings for the AI, in `~/.config/odwarden/odwarden.toml`. They
/// are used in every repository, after the paths of the repository itself.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct UserConfig {
    addons_paths: Vec<PathBuf>,
    odoo_path: Option<PathBuf>,
    ai: AiOptions,
    storage: Storage,
    #[serde(rename = "try")]
    server: Server,
}

impl UserConfig {
    fn load() -> Result<Self> {
        let Some(path) = user_file() else {
            return Ok(Self::default());
        };
        let text = read(&path)?.unwrap_or_default();
        toml::from_str(&text).with_context(|| format!("{} is not valid", path.display()))
    }
}

impl Storage {
    pub fn load() -> Result<Self> {
        Ok(UserConfig::load()?.storage)
    }
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub block_on: Vec<Severity>,
    /// Also check the rules for changes to a released version.
    pub stable_policy: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            odoo_version: SUPPORTED_ODOO.to_owned(),
            addons_paths: vec![PathBuf::from(".")],
            odoo_path: None,
            ai: AiConfig::default(),
            policy: Policy::default(),
            storage: Storage::default(),
            server: Server::default(),
        }
    }
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            block_on: vec![Severity::Blocker],
            stable_policy: false,
        }
    }
}

impl Config {
    /// Loads the settings, plus notices the user should see.
    pub fn load(root: &Path) -> Result<(Self, Vec<String>)> {
        let (mut config, mut notices) = match read(&root.join(FILE_NAME))? {
            Some(text) => {
                Self::parse(&text).with_context(|| format!("{FILE_NAME} is not valid"))?
            }
            None => (Self::default(), Vec::new()),
        };
        let wants_api = config.ai.provider == ProviderKind::ClaudeApi;
        config.add(UserConfig::load()?);
        if wants_api && config.ai.provider == ProviderKind::ClaudeCode {
            notices.push(format!(
                "{FILE_NAME}: only the settings of the user can choose the provider `claude-api`"
            ));
        }
        Ok((config, notices))
    }

    fn add(&mut self, user: UserConfig) {
        self.addons_paths.extend(user.addons_paths);
        self.odoo_path = self.odoo_path.take().or(user.odoo_path);
        self.ai = self.ai.combine(user.ai);
        self.storage = user.storage;
        self.server = user.server;
    }

    /// The Odoo source code, as a full path.
    pub fn odoo_folder(&self, root: &Path) -> Option<PathBuf> {
        Some(absolute(root, self.odoo_path.as_ref()?))
    }

    /// Every folder that may hold modules, in the order Odoo searches them.
    pub fn module_folders(&self, root: &Path) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = self
            .addons_paths
            .iter()
            .map(|path| absolute(root, path))
            .collect();
        if let Some(odoo) = self.odoo_folder(root) {
            folders.extend([odoo.join("odoo/addons"), odoo.join("addons")]);
        }
        let mut seen = std::collections::HashSet::new();
        folders.retain(|folder| seen.insert(folder.clone()));
        folders
    }

    fn parse(text: &str) -> Result<(Self, Vec<String>)> {
        let mut notices = Vec::new();
        let config: Self = serde_ignored::deserialize(toml::Deserializer::parse(text)?, |key| {
            notices.push(format!("{FILE_NAME}: unknown setting `{key}` is ignored"));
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

/// `None` when there is no such file.
pub fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// Whether settings already have a list of module folders.
pub fn has_addons_paths(text: &str) -> bool {
    text.parse::<toml::Table>()
        .is_ok_and(|table| table.contains_key("addons_paths"))
}

pub fn user_file() -> Option<PathBuf> {
    let folder = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(folder.join("odwarden").join(FILE_NAME))
}

/// A path from the settings. `~` is the home folder, as in a terminal.
pub fn absolute(root: &Path, path: &Path) -> PathBuf {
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
    fn a_user_can_switch_the_ai_off_and_lower_the_limit() {
        let combine = |project: &str, user: &str| {
            let (mut config, _) = Config::parse(project).unwrap();
            config.add(toml::from_str(user).unwrap());
            config.ai
        };
        let ai = combine(
            "[ai]\nmodel = \"opus\"\ndaily_token_limit = 900",
            "[ai]\nmodel = \"haiku\"\ntimeout_sec = 5\ndaily_token_limit = 100",
        );
        assert_eq!((ai.model.as_str(), ai.timeout_sec), ("opus", 5));
        assert_eq!(ai.daily_token_limit, Some(100));
        let ai = combine(
            "[ai]\nprovider = \"claude-code\"",
            "[ai]\nprovider = \"none\"",
        );
        assert_eq!(ai.provider, ProviderKind::None);
    }

    #[test]
    fn only_the_user_can_choose_the_api() {
        let combine = |project: &str, user: &str| {
            let (mut config, _) = Config::parse(project).unwrap();
            config.add(toml::from_str(user).unwrap());
            config.ai
        };
        let api = "[ai]\nprovider = \"claude-api\"\n";
        let project = combine(api, "");
        assert_eq!(project.provider, ProviderKind::ClaudeCode);
        assert_eq!(project.max_cost_usd, None);
        let user = combine("[ai]\nprovider = \"claude-code\"\nmax_cost_usd = 50", api);
        assert_eq!(user.provider, ProviderKind::ClaudeApi);
        assert_eq!(user.max_cost_usd, Some(50.0));
        assert_eq!(combine("", api).max_cost_usd, Some(DEFAULT_MAX_COST));
        // The lower limit counts.
        let both = combine(
            "[ai]\nmax_cost_usd = 50",
            &format!("{api}max_cost_usd = 0.5"),
        );
        assert_eq!(both.max_cost_usd, Some(0.5));
        assert_eq!(
            combine("[ai]\nprovider = \"none\"", api).provider,
            ProviderKind::None
        );
        assert!(Config::parse("[ai]\nmax_cost_usd = 0").is_err());
        assert!(Config::parse("[ai]\nmax_cost_usd = nan").is_err());
    }

    #[test]
    fn only_the_user_decides_how_long_prompts_are_kept() {
        let (mut config, notices) = Config::parse("[storage]\nkeep_prompts_days = 1").unwrap();
        assert_eq!(config.storage.keep_prompts_days.get(), 90);
        assert!(notices[0].contains("storage"));
        config.add(toml::from_str("[storage]\nkeep_prompts_days = 7").unwrap());
        assert_eq!(config.storage.keep_prompts_days.get(), 7);
        assert!(toml::from_str::<UserConfig>("[storage]\nkeep_prompts_days = 0").is_err());
    }

    #[test]
    fn a_model_cannot_be_an_option() {
        assert!(Config::parse("[ai]\nmodel = \"--settings=x\"").is_err());
        assert!(Config::parse("[ai]\nmodel = \"claude-sonnet-5[1m]\"").is_ok());
        assert!(Config::parse("[ai]\ntimeout_sec = 0").is_err());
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
