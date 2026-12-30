//! Local checks. They need no network and no AI, and report only what is certain.

mod debugger;
pub mod hints;
mod markers;
pub mod names;
pub mod secrets;
pub mod syntax;
mod templates;
mod tree;

use std::path::Path;

use crate::finding::Finding;
use crate::git::snapshot::{File, Snapshot};
use crate::policy::exceptions::{self, Decision, Exception};

#[derive(Default)]
pub struct Outcome {
    pub findings: Vec<Finding>,
    /// Findings a person accepted, with the reason.
    pub exceptions: Vec<Exception>,
    /// Things that could not be checked.
    pub notices: Vec<String>,
}

/// `names` is the result of [`names::check`], which needs the index.
pub fn run(snapshot: &Snapshot, names: &[Finding]) -> Outcome {
    let mut outcome = Outcome::default();
    for path in &snapshot.too_large {
        outcome
            .notices
            .push(format!("{}: too large, not checked", path.display()));
    }
    for file in &snapshot.files {
        let first = outcome.findings.len();
        check_file(file, &mut outcome);
        // A broken file gives one finding about that, and no others.
        let own = names.iter().filter(|finding| finding.file == file.path);
        outcome.findings.extend(own.cloned());
        for finding in outcome.findings.split_off(first) {
            match exceptions::decide(&finding, file) {
                Decision::Accepted(exception) => {
                    outcome.exceptions.push(exception);
                    continue;
                }
                Decision::NoReason => outcome.notices.push(format!(
                    "{}:{}: the exception for {} needs a reason after the brackets",
                    file.path.display(),
                    finding.line,
                    finding.rule
                )),
                Decision::None => {}
            }
            outcome.findings.push(finding);
        }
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
        outcome.findings.extend(debugger::check(file));
        outcome.findings.extend(templates::check(file));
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

/// Code copied from another project, which nobody here edits by hand.
pub fn is_third_party(path: &Path) -> bool {
    let path = path.to_string_lossy();
    let has = |folder: &str| path.starts_with(&folder[1..]) || path.contains(folder);
    has("/static/lib/") || has("/node_modules/") || path.ends_with(".min.js")
}

/// Lower-case file extension.
pub fn extension(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}
