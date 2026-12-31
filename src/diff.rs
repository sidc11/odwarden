//! The code of a scan, kept so that the dashboard can show findings in it. The
//! text has the form of `git diff`, without the header of the file.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;

use crate::checks::hints::text::mask_real;
use crate::checks::secrets;
use crate::git::snapshot::{File, lines};

/// Unchanged lines around a change.
const CONTEXT: usize = 3;
/// Lines around a finding where the change itself is not kept.
const NEAR: usize = 8;
/// Longer lines are cut: they are generated.
const MAX_LINE: usize = 500;
/// Size of the code that is kept, in bytes.
const MAX_FILE: usize = 200_000;
const MAX_SCAN: usize = 1_000_000;

pub struct FileDiff {
    pub path: String,
    /// The name before, when the file was renamed.
    pub old_path: Option<String>,
    pub code: String,
    /// Why something is missing: [`SECRET`] or [`CUT`].
    pub note: Option<&'static str>,
}

/// The file has a secret, so nothing of it is kept.
pub const SECRET: &str = "secret";
/// Only the first part and the places of the findings are kept.
pub const CUT: &str = "cut";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Same,
    Added,
    Removed,
}

#[derive(Debug, PartialEq)]
pub struct Line {
    pub kind: Kind,
    /// Numbers in the old and the new version, where known.
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

/// The changes in these files. With `whole`, everything was under review
/// whether it changed or not, so only the places of the findings are kept.
/// `found` gives the lines with a finding.
pub fn of(files: &[File], whole: bool, found: impl Fn(&File) -> BTreeSet<u32>) -> Vec<FileDiff> {
    let mut left = MAX_SCAN;
    let mut diffs = Vec::new();
    for file in files {
        let old = file.previous.as_ref();
        let mut diff = FileDiff {
            path: secrets::redact(&file.path.to_string_lossy()),
            old_path: old
                .filter(|old| old.path != file.path)
                .map(|old| secrets::redact(&old.path.to_string_lossy())),
            code: String::new(),
            note: None,
        };
        let found = found(file);
        if secrets::is_in(&file.content) || old.is_some_and(|old| secrets::is_in(&old.content)) {
            diff.note = Some(SECRET);
            diffs.push(diff);
            continue;
        }
        let limit = if whole { 0 } else { left.min(MAX_FILE) };
        let is_cut = write(file, whole, limit, &found, &mut diff.code);
        diff.note = (is_cut && !whole).then_some(CUT);
        left = left.saturating_sub(diff.code.len());
        if !diff.code.is_empty() || diff.note.is_some() {
            diffs.push(diff);
        }
    }
    diffs
}

/// Returns true when a part of the change did not fit.
fn write(file: &File, whole: bool, limit: usize, found: &BTreeSet<u32>, out: &mut String) -> bool {
    let new: Vec<&[u8]> = lines(&file.content).collect();
    let old: Vec<&[u8]> = file
        .previous
        .as_ref()
        .map(|old| lines(&old.content).collect())
        .unwrap_or_default();
    // The lines of the new version that are written, counted from 0.
    let mut shown: Vec<Range<usize>> = Vec::new();
    let mut is_cut = false;
    if limit > 0 {
        let hunks: Vec<(Range<usize>, Range<usize>)> = file
            .hunks()
            .into_iter()
            .map(|hunk| {
                let range = |range: Range<u32>| range.start as usize..range.end as usize;
                (range(hunk.before), range(hunk.after))
            })
            .collect();
        let mut index = 0;
        while index < hunks.len() && !is_cut {
            // Changes that are close to each other share their context.
            let mut last = index;
            while hunks
                .get(last + 1)
                .is_some_and(|next| next.1.start.saturating_sub(hunks[last].1.end) <= 2 * CONTEXT)
            {
                last += 1;
            }
            let (before, after) = &hunks[index];
            let context = CONTEXT.min(after.start).min(before.start);
            let mut writer = Writer {
                path: &file.path,
                out,
                limit,
                is_full: false,
            };
            writer.start(before.start - context + 1, after.start - context + 1);
            let first = after.start - context;
            let mut at = first;
            for (before, after) in &hunks[index..=last] {
                at = writer.add(' ', &new, at..after.start);
                writer.add('-', &old, before.clone());
                if !writer.is_full {
                    at = writer.add('+', &new, after.clone());
                }
            }
            let end = (at + CONTEXT).min(new.len());
            at = writer.add(' ', &new, at..end);
            is_cut = writer.is_full;
            shown.push(first..at);
            index = last + 1;
        }
    }
    for line in found {
        // An error at the end of a file can be on the line after the last one.
        let line = (*line as usize).min(new.len()).saturating_sub(1);
        if new.is_empty() || shown.iter().any(|range| range.contains(&line)) {
            continue;
        }
        let near = line.saturating_sub(NEAR)..(line + NEAR + 1).min(new.len());
        // Findings close to each other must not repeat the same lines.
        let start = shown
            .iter()
            .filter(|range| range.end <= line)
            .map(|range| range.end)
            .fold(near.start, usize::max);
        let mut writer = Writer {
            path: &file.path,
            out,
            limit: usize::MAX,
            is_full: false,
        };
        writer.start(0, start + 1);
        for index in start..near.end {
            let number = u32::try_from(index + 1).unwrap_or(u32::MAX);
            let is_added = !whole && file.is_changed(number);
            writer.add(if is_added { '+' } else { ' ' }, &new, index..index + 1);
        }
        shown.push(start..near.end);
    }
    is_cut || (limit == 0 && !file.hunks().is_empty())
}

struct Writer<'a> {
    path: &'a Path,
    out: &'a mut String,
    limit: usize,
    is_full: bool,
}

impl Writer<'_> {
    /// Line numbers start with 1; 0 stands for "not known".
    fn start(&mut self, old: usize, new: usize) {
        self.out.push_str(&format!("@@ -{old} +{new} @@\n"));
    }

    /// Returns the line after the last one that was written.
    fn add(&mut self, mark: char, from: &[&[u8]], range: Range<usize>) -> usize {
        for index in range.clone() {
            if self.is_full || self.out.len() >= self.limit {
                self.is_full = true;
                return index;
            }
            self.out.push(mark);
            // The same values are hidden as in a prompt.
            let text = mask_real(self.path, &String::from_utf8_lossy(from[index]));
            let mut chars = text.chars();
            let start = chars.by_ref().take(MAX_LINE);
            self.out.extend(start.map(|c| {
                if c.is_control() && c != '\t' {
                    '\u{fffd}'
                } else {
                    c
                }
            }));
            if chars.next().is_some() {
                self.out.push('…');
            }
            self.out.push('\n');
        }
        range.end
    }
}

/// Reads the saved form again: one list of lines per place.
pub fn parse(code: &str) -> Vec<Vec<Line>> {
    let mut places: Vec<Vec<Line>> = Vec::new();
    let (mut old, mut new) = (0, 0);
    for line in code.lines() {
        if let Some(header) = line.strip_prefix("@@ -") {
            let mut numbers = header
                .split([' ', '+'])
                .filter_map(|part| part.parse().ok());
            old = numbers.next().unwrap_or(0);
            new = numbers.next().unwrap_or(0);
            places.push(Vec::new());
            continue;
        }
        let Some(place) = places.last_mut() else {
            continue;
        };
        let next = |number: &mut u32| {
            let current = (*number > 0).then_some(*number);
            *number += u32::from(*number > 0);
            current
        };
        let mut chars = line.chars();
        let (kind, old, new) = match chars.next() {
            Some('+') => (Kind::Added, None, next(&mut new)),
            Some('-') => (Kind::Removed, next(&mut old), None),
            _ => (Kind::Same, next(&mut old), next(&mut new)),
        };
        place.push(Line {
            kind,
            old,
            new,
            text: chars.as_str().to_owned(),
        });
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::snapshot::Previous;

    fn file(old: Option<&str>, new: &str) -> File {
        let previous = old.map(|old| Previous {
            path: "old.py".into(),
            content: old.into(),
        });
        File::new("a.py".into(), new.into(), previous)
    }

    fn numbered(count: usize) -> String {
        (1..=count).map(|n| format!("line {n}\n")).collect()
    }

    fn diff(file: File, whole: bool, found: &[u32]) -> Vec<FileDiff> {
        of(&[file], whole, |_| found.iter().copied().collect())
    }

    #[test]
    fn a_change_has_context_and_the_right_numbers() {
        let old = numbered(30);
        let new = old
            .replace("line 10\n", "changed\nmore\n")
            .replace("line 25\n", "");
        let diffs = diff(file(Some(&old), &new), false, &[]);
        assert_eq!(diffs[0].old_path.as_deref(), Some("old.py"));
        let places = parse(&diffs[0].code);
        assert_eq!(places.len(), 2);
        let shown: Vec<(Kind, Option<u32>, Option<u32>)> = places[0]
            .iter()
            .map(|line| (line.kind, line.old, line.new))
            .collect();
        assert_eq!(shown.len(), 9);
        assert_eq!(shown[0], (Kind::Same, Some(7), Some(7)));
        assert_eq!(shown[3], (Kind::Removed, Some(10), None));
        assert_eq!(shown[4], (Kind::Added, None, Some(10)));
        assert_eq!(shown[6], (Kind::Same, Some(11), Some(12)));
        for line in places.iter().flatten() {
            let (source, number) = match line.new {
                Some(number) => (&new, number),
                None => (&old, line.old.unwrap()),
            };
            let expected = source.lines().nth(number as usize - 1).unwrap();
            assert_eq!(line.text, expected);
        }
    }

    #[test]
    fn a_large_change_keeps_the_places_of_the_findings() {
        let content = numbered(100_000);
        let diffs = diff(file(None, &content), false, &[2, 90_000, 90_003]);
        assert_eq!(diffs[0].note, Some(CUT));
        assert!(diffs[0].code.len() < MAX_FILE + 2000);
        let places = parse(&diffs[0].code);
        let all: Vec<u32> = places
            .iter()
            .flatten()
            .filter_map(|line| line.new)
            .collect();
        for line in [2, 90_000, 90_003] {
            assert_eq!(all.iter().filter(|n| **n == line).count(), 1, "{line}");
        }
    }

    #[test]
    fn whole_files_only_keep_the_places_of_the_findings() {
        assert!(diff(file(None, &numbered(50)), true, &[]).is_empty());
        let diffs = diff(file(None, &numbered(50)), true, &[20]);
        let places = parse(&diffs[0].code);
        assert_eq!(places.len(), 1);
        assert_eq!(places[0].len(), 2 * NEAR + 1);
        assert!(places[0].iter().all(|line| line.kind == Kind::Same));
        assert_eq!(diffs[0].note, None);
    }

    #[test]
    fn a_file_with_a_secret_is_not_kept() {
        let token = format!("ghp_{}", "q7Zk2Vw9Xb4Tn8Rm3Lc6Hd5Jsq7Zk2Vw9Xb4");
        let diffs = diff(file(None, &format!("a = 1\nx = '{token}'\n")), false, &[2]);
        assert_eq!((diffs[0].code.as_str(), diffs[0].note), ("", Some(SECRET)));
        let diffs = diff(file(None, "password = 'hunter2-prod'\n"), false, &[]);
        assert!(!diffs[0].code.contains("hunter2") && diffs[0].note.is_none());
    }
}
