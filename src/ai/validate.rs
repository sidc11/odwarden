//! Step 1: what a program can check about the answers without another question.
//! A finding is deleted unless it names a rule that was sent, says how it
//! fails, and quotes code of a changed line.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use super::prompt::{self, Job, show};
use crate::finding::Severity;
use crate::git::snapshot::{File, lines};
use crate::policy::identity;
use crate::rules::Section;

/// How far the line can be from the number the AI gave.
const MAX_DISTANCE: usize = 15;
/// Lines after removed code that can show what goes wrong without it.
const AFTER_REMOVED: usize = 3;
/// A shorter quote, such as `)`, must be the whole line.
const MIN_QUOTE: usize = 4;

/// A finding that nothing has confirmed yet. Deliberately not a `Finding`, and
/// without a way to print or save it: only `verify.rs` can make one of it.
#[derive(Clone)]
pub struct Candidate {
    pub id: String,
    pub rule: Section,
    pub severity: Severity,
    pub file: PathBuf,
    pub line: u32,
    /// The line of code, without secrets.
    pub quote: String,
    pub problem: String,
    pub failure: String,
    pub fix: String,
}

/// The valid findings in an answer. `None` when the answer does not have the
/// expected form.
pub fn candidates(job: &Job, answer: &Value, files: &[File]) -> Option<Vec<Candidate>> {
    #[derive(Deserialize)]
    struct Item {
        rule: String,
        severity: Severity,
        file: String,
        line: usize,
        quote: String,
        problem: String,
        failure: String,
        fix: String,
    }
    let items: Vec<Item> = Vec::deserialize(answer.get("findings")?).ok()?;
    // Several findings are often about the same file.
    let mut known: HashMap<&Path, Shown> = HashMap::new();
    let check = |item: Item| {
        let rule = job.rules.iter().find(|rule| rule.id == item.rule)?;
        // Only files that were sent; the answer names them as they were shown.
        let path = job
            .files
            .iter()
            .find(|path| prompt::name(path) == item.file)?;
        let file = files.iter().find(|file| file.path == *path)?;
        let says_something = |text: &str| text.chars().any(char::is_alphabetic);
        if !says_something(&item.problem) || !says_something(&item.failure) {
            return None;
        }
        let shown = known.entry(path).or_insert_with(|| Shown::new(file));
        let line = shown.locate(&item.quote, item.line)?;
        let number = u32::try_from(line + 1).ok()?;
        let content = lines(&file.content).nth(line).unwrap_or_default();
        Some(Candidate {
            id: identity::of_ai(&rule.id, file, number),
            rule: rule.clone(),
            severity: item.severity,
            file: file.path.clone(),
            line: number,
            quote: show(path, String::from_utf8_lossy(content).trim()),
            problem: item.problem,
            failure: item.failure,
            fix: item.fix,
        })
    };
    Some(items.into_iter().filter_map(check).collect())
}

/// A changed file as the AI saw it.
struct Shown<'a> {
    file: &'a File,
    changes: Vec<Change>,
    /// Every line. Hiding secrets in a long file takes time and is rarely
    /// needed: only when a quoted line is not part of the change.
    all: OnceCell<Vec<String>>,
    count: usize,
}

struct Change {
    /// Where the change is now, counted from 0.
    start: usize,
    /// The lines that stand for this change, with their number.
    new: Vec<(usize, String)>,
    removed: Vec<String>,
}

impl<'a> Shown<'a> {
    fn new(file: &'a File) -> Self {
        let old = file.previous.as_ref().map_or(&[][..], |old| &old.content);
        let old: Vec<&[u8]> = lines(old).collect();
        let new: Vec<&[u8]> = lines(&file.content).collect();
        let changes = file.hunks().into_iter().map(|hunk| {
            let (start, end) = (hunk.after.start as usize, hunk.after.end as usize);
            // Removed code has no line any more, so the lines around stand for it.
            let range = if hunk.before.len() > hunk.after.len() {
                start.saturating_sub(1)..(end + AFTER_REMOVED).min(new.len())
            } else {
                start..end
            };
            let removed = &old[hunk.before.start as usize..hunk.before.end as usize];
            Change {
                start,
                new: range
                    .map(|line| (line, normal(&file.path, new[line])))
                    .collect(),
                removed: removed
                    .iter()
                    .map(|line| normal(&file.path, line))
                    .collect(),
            }
        });
        Self {
            file,
            changes: changes.collect(),
            all: OnceCell::new(),
            count: new.len(),
        }
    }

    fn exists(&self, code: &str) -> bool {
        let all = self.all.get_or_init(|| {
            let lines = lines(&self.file.content);
            lines.map(|line| normal(&self.file.path, line)).collect()
        });
        all.iter().any(|line| is_in(code, line))
    }

    /// The changed line that the quote belongs to, counted from 0, closest to
    /// the number the AI gave (counted from 1). `None` when a quoted line does
    /// not exist, or when none of them belongs to the change.
    fn locate(&self, quote: &str, number: usize) -> Option<usize> {
        let number = number.checked_sub(1)?;
        let quoted: Vec<String> = quote
            .lines()
            .map(squeeze)
            .filter(|line| !line.is_empty() && line != "...")
            .collect();
        let mut best: Option<usize> = None;
        for line in &quoted {
            let mut places = self.places(line);
            let code = without_mark(line);
            if places.is_empty() {
                places = self.places(code);
            }
            if places.is_empty() && !self.exists(line) && !self.exists(code) {
                return None;
            }
            let near = places
                .into_iter()
                .filter(|place| place.abs_diff(number) <= MAX_DISTANCE);
            best = near
                .chain(best)
                .min_by_key(|place| (place.abs_diff(number), *place));
        }
        best
    }

    /// The changed lines with this code. A removed line counts as the line that
    /// is now in its place.
    fn places(&self, code: &str) -> Vec<usize> {
        let mut found = Vec::new();
        for change in &self.changes {
            let own = change.new.iter().filter(|(_, line)| is_in(code, line));
            found.extend(own.map(|(number, _)| *number));
            if change.removed.iter().any(|line| is_in(code, line)) {
                found.push(change.start.min(self.count.saturating_sub(1)));
            }
        }
        found
    }
}

fn normal(path: &Path, line: &[u8]) -> String {
    squeeze(&show(path, &String::from_utf8_lossy(line)))
}

/// Without differences in spaces.
fn squeeze(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The answer can contain the number and the mark from the prompt.
fn without_mark(line: &str) -> &str {
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = rest.trim_start();
    rest.strip_prefix(['+', '-']).unwrap_or(rest).trim_start()
}

fn is_in(quote: &str, line: &str) -> bool {
    quote == line || (quote.chars().count() >= MIN_QUOTE && line.contains(quote))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::snapshot::Previous;

    const OLD: &str = "a = 1\ndef f(self):\n    self.check_access('write')\n    self.sudo().write(vals)\n    return True\n";

    fn locate(new: &str, quote: &str, number: usize) -> Option<usize> {
        let previous = Previous {
            path: "a.py".into(),
            content: OLD.into(),
        };
        let file = File::new("a.py".into(), new.into(), Some(previous));
        Shown::new(&file).locate(quote, number).map(|line| line + 1)
    }

    #[test]
    fn a_quote_must_be_on_a_changed_line() {
        let new = OLD.replace("(vals)", "(vals or {})");
        let changed = "self.sudo().write(vals or {})";
        assert_eq!(locate(&new, changed, 4), Some(4));
        // A wrong number is corrected, and copied marks do not matter.
        assert_eq!(locate(&new, changed, 1), Some(4));
        assert_eq!(locate(&new, &format!("     4 +   {changed}"), 4), Some(4));
        assert_eq!(locate(&new, "write(vals  or {})", 4), Some(4));
        assert_eq!(
            locate(&new, &format!("def f(self):\n{changed}"), 2),
            Some(4)
        );
        // Code that did not change, does not exist, says nothing or is far away.
        assert_eq!(locate(&new, "return True", 5), None);
        assert_eq!(locate(&new, "self.env.cr.execute(query)", 4), None);
        assert_eq!(locate(&new, &format!("{changed}\nx = 5"), 4), None);
        assert_eq!(locate(&new, ")", 4), None);
        assert_eq!(locate(&new, "", 4), None);
        assert_eq!(locate(&new, changed, 0), None);
        assert_eq!(locate(&new, changed, 40), None);
    }

    #[test]
    fn a_removed_line_counts_as_the_line_in_its_place() {
        let new = OLD.replace("    self.check_access('write')\n", "");
        assert_eq!(locate(&new, "self.check_access('write')", 3), Some(3));
        assert_eq!(locate(&new, "self.sudo().write(vals)", 3), Some(3));
        assert_eq!(locate(&new, "return True", 4), Some(4));
        assert_eq!(locate(&new, "a = 1", 1), None);
    }

    #[test]
    fn a_whole_new_file_can_be_quoted_and_an_empty_one_not() {
        let file = File::new("a.py".into(), "x = 1\r\ny = 22\r\n".into(), None);
        assert_eq!(Shown::new(&file).locate("y = 22", 2), Some(1));
        let file = File::new("a.py".into(), Vec::new(), None);
        assert_eq!(Shown::new(&file).locate("y = 22", 1), None);
    }
}
