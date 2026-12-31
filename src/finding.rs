//! The one type every reported problem uses.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Blocker,
    Warning,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Blocker => "blocker",
            Self::Warning => "warning",
        }
    }
}

/// Where a finding comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Proven by a local check, without judgement.
    Fact,
    /// Reported by the AI review and confirmed by a second, separate question.
    Ai,
}

impl Severity {
    pub fn from_name(name: &str) -> Self {
        if name == Self::Warning.name() {
            Self::Warning
        } else {
            Self::Blocker
        }
    }
}

impl Source {
    pub fn from_name(name: &str) -> Self {
        if name == Self::Ai.name() {
            Self::Ai
        } else {
            Self::Fact
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Fact => "fact",
            Self::Ai => "ai",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    /// The same problem in the same code always has the same id.
    pub id: String,
    pub rule: String,
    /// Where a person can read the rule.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_url: Option<String>,
    pub severity: Severity,
    #[serde(serialize_with = "path_as_text")]
    pub file: PathBuf,
    pub line: u32,
    pub message: String,
    /// The situation in which it goes wrong.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    pub fix: String,
    pub source: Source,
    /// The code around it, without secrets. Only for findings of the AI.
    #[serde(skip)]
    pub code: Option<String>,
}

impl Finding {
    /// A proven problem that must be fixed before the commit. It gets its id
    /// when the file is known, in `checks::run`.
    pub fn fact(rule: &'static str, file: &Path, line: u32, message: String, fix: &str) -> Self {
        Self {
            id: String::new(),
            rule: rule.to_owned(),
            rule_url: None,
            severity: Severity::Blocker,
            file: file.to_path_buf(),
            line,
            message,
            failure: None,
            fix: fix.to_owned(),
            source: Source::Fact,
            code: None,
        }
    }
}

/// File names may hold any bytes, which JSON strings cannot.
pub fn path_as_text<S: serde::Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&path.to_string_lossy())
}
