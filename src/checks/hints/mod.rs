//! Places that deserve a closer look by the AI review. A hint is not a problem:
//! it is never reported, counted, saved as an issue or used to block.
//!
//! [`Hint`] is deliberately not a `Finding`: it cannot be converted into one and
//! cannot be serialized, so it does not fit into a report.

mod javascript;
mod python;
pub mod text;

use std::fmt;
use std::path::{Path, PathBuf};

use crate::git::snapshot::{File, Snapshot, lines};
use crate::report::printable;

use super::names::Doubt;
use super::tree::Language;
use super::{debugger, is_third_party};

/// Longer lines are cut, because generated code can have very long ones.
const MAX_EXCERPT: usize = 160;

pub struct Hint {
    rule: &'static str,
    file: PathBuf,
    line: u32,
    /// The line of code, with passwords and secrets masked.
    excerpt: String,
}

impl Hint {
    pub fn rule(&self) -> &'static str {
        self.rule
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn line(&self) -> u32 {
        self.line
    }
}

/// Only for `odwarden debug hints`.
impl fmt::Debug for Hint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = self.file.to_string_lossy();
        let (file, code) = (printable(&file), printable(&self.excerpt));
        write!(f, "{file}:{} {}  {code}", self.line, self.rule)
    }
}

/// A match in one file, before it is known whether the line was changed.
struct Match {
    rule: &'static str,
    line: u32,
    /// Another line that causes the match, such as the start of the loop.
    cause: Option<u32>,
}

impl Match {
    fn new(rule: &'static str, line: u32) -> Self {
        Self {
            rule,
            line,
            cause: None,
        }
    }
}

/// The hints for the changed lines, sorted by file and line. `doubts` are names
/// that could not be checked for certain.
pub fn find(snapshot: &Snapshot, doubts: &[Doubt]) -> Vec<Hint> {
    let files = snapshot.files.iter();
    files.flat_map(|file| in_file(file, doubts)).collect()
}

fn in_file(file: &File, doubts: &[Doubt]) -> Vec<Hint> {
    // Test code is not reachable for users, and other projects review their own.
    if is_third_party(&file.path) || is_test(file) {
        return Vec::new();
    }
    let mut matches = text::find(file);
    let doubts = doubts.iter().filter(|doubt| doubt.file == file.path);
    matches.extend(doubts.map(|doubt| Match::new(doubt.rule, doubt.line)));
    match Language::of(&file.path) {
        Some(Language::Python) => matches.extend(python::find(&file.content)),
        Some(Language::JavaScript) => matches.extend(javascript::find(&file.content)),
        None => {}
    }
    let stops = debugger::find(file).into_iter();
    matches.extend(
        stops
            .filter(|stop| stop.deliberate)
            .map(|stop| Match::new("correctness/debug-mode", stop.line)),
    );
    matches.retain(|found| {
        file.is_changed(found.line) || found.cause.is_some_and(|line| file.is_changed(line))
    });
    if matches.is_empty() {
        return Vec::new();
    }
    matches.sort_by_key(|found| (found.line, found.rule));
    matches.dedup_by_key(|found| (found.line, found.rule));
    let code: Vec<&[u8]> = lines(&file.content).collect();
    matches
        .into_iter()
        .map(|found| Hint {
            rule: found.rule,
            file: file.path.clone(),
            line: found.line,
            excerpt: code
                .get(found.line as usize - 1)
                .map(|line| excerpt(line))
                .unwrap_or_default(),
        })
        .collect()
}

fn is_test(file: &File) -> bool {
    file.path
        .parent()
        .is_some_and(|folder| folder.iter().any(|part| part == "tests"))
}

/// Masked first and cut afterwards: half a secret would not be recognized.
fn excerpt(line: &[u8]) -> String {
    let masked = text::mask(&String::from_utf8_lossy(line));
    masked.trim().chars().take(MAX_EXCERPT).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::git::snapshot::Previous;

    /// The rules that match, as `line rule`.
    pub fn found(path: &str, content: &str) -> Vec<String> {
        in_file(&File::new(path.into(), content.into(), None), &[])
            .iter()
            .map(|hint| format!("{} {}", hint.line, hint.rule))
            .collect()
    }

    #[test]
    fn only_changed_code_gives_hints() {
        let old = "def f(a):\n    a.sudo()\n";
        let changed = |old: &str, new: &str| {
            let previous = Previous {
                path: "a.py".into(),
                content: old.into(),
            };
            in_file(&File::new("a.py".into(), new.into(), Some(previous)), &[]).len()
        };
        assert_eq!(changed(old, &format!("{old}    a.x()\n")), 0);
        assert_eq!(changed(old, &format!("{old}    a.b.sudo()\n")), 1);
        // The query is old, but the loop around it is new.
        let query = "with a:\n    b.search([])\n";
        assert_eq!(
            changed(query, "for a in c:\n    b.search([])\n"),
            1,
            "new loop"
        );
    }

    #[test]
    fn tests_and_copied_libraries_are_skipped() {
        let code = "a.sudo()\n";
        assert_eq!(found("sale/models/a.py", code).len(), 1);
        assert!(found("sale/tests/a.py", code).is_empty());
        assert!(found("sale/static/lib/x/a.py", code).is_empty());
    }

    #[test]
    fn a_deliberate_debugger_stop_is_a_hint() {
        let code = "def _debug(self):\n    breakpoint()\n";
        assert_eq!(found("a.py", code), ["2 correctness/debug-mode"]);
        assert!(found("a.py", "breakpoint()\n").is_empty());
    }

    #[test]
    fn long_and_unusual_lines_are_safe_to_print() {
        let code = format!("a.sudo('\u{1b}[2J{}')\n", "é".repeat(500));
        let hints = in_file(&File::new("a.py".into(), code.into(), None), &[]);
        let text = format!("{:?}", hints[0]);
        assert!(!text.contains('\u{1b}'));
        assert!(text.chars().count() < 250);
    }
}
