//! Local checks. They need no network and no AI, and report only what is certain.

mod markers;
pub mod secrets;
mod syntax;

use crate::finding::Finding;
use crate::git::snapshot::{File, Snapshot};

#[derive(Default)]
pub struct Outcome {
    pub findings: Vec<Finding>,
    /// Things that could not be checked.
    pub notices: Vec<String>,
}

pub fn run(snapshot: &Snapshot) -> Outcome {
    let mut outcome = Outcome::default();
    for path in &snapshot.too_large {
        outcome
            .notices
            .push(format!("{}: too large, not checked", path.display()));
    }
    for file in &snapshot.files {
        check_file(file, &mut outcome);
    }
    outcome
        .findings
        .sort_by(|a, b| (a.severity, &a.file, a.line).cmp(&(b.severity, &b.file, b.line)));
    outcome
}

fn check_file(file: &File, outcome: &mut Outcome) {
    outcome.findings.extend(secrets::check(file));
    let markers = markers::check(file);
    if markers.is_empty() {
        syntax::check(file, outcome);
    } else {
        // Merge markers break the syntax too; one finding is enough.
        outcome.findings.extend(markers);
    }
}

/// Number of the line (first line is 1) that contains this byte.
fn line_at(content: &[u8], offset: usize) -> u32 {
    let before = &content[..offset.min(content.len())];
    let breaks = before.iter().filter(|&&byte| byte == b'\n').count();
    u32::try_from(breaks).unwrap_or(u32::MAX - 1) + 1
}

/// Lower-case file extension.
fn extension(path: &std::path::Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}
