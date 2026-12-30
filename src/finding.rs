//! The one type every reported problem uses.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Blocker,
    Warning,
}

/// Where a finding comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Proven by a local check, without judgement.
    Fact,
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub rule: &'static str,
    pub severity: Severity,
    #[serde(serialize_with = "path_as_text")]
    pub file: PathBuf,
    pub line: u32,
    pub message: String,
    pub fix: String,
    pub source: Source,
}

impl Finding {
    /// A proven problem that must be fixed before the commit.
    pub fn fact(rule: &'static str, file: &Path, line: u32, message: String, fix: &str) -> Self {
        Self {
            rule,
            severity: Severity::Blocker,
            file: file.to_path_buf(),
            line,
            message,
            fix: fix.to_owned(),
            source: Source::Fact,
        }
    }
}

/// File names may hold any bytes, which JSON strings cannot.
pub fn path_as_text<S: serde::Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&path.to_string_lossy())
}
