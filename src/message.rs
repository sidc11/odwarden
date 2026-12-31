//! Commit messages in the format of the official skill `odoo-git`:
//! `[TAG] scope: summary`, an empty line, and why the change is made.
//!
//! Only rules that a program can decide are checked. Whether a text really
//! explains the reason is left to the reader.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::git::RawChange;

const TAGS: [&str; 14] = [
    "FIX", "IMP", "REF", "ADD", "REM", "MOV", "REV", "PERF", "CLN", "LINT", "I18N", "REL", "MERGE",
    "CLA",
];
/// The header says everything about these.
const WITHOUT_BODY: [&str; 7] = ["MOV", "CLN", "LINT", "I18N", "REL", "MERGE", "CLA"];
const MAX_HEADER: usize = 80;
/// More modules than this are written as `*`.
const MAX_SCOPE: usize = 3;
const REASON: &str = "<why this change is needed, and for whom>";
const SUMMARY: &str = "<what this commit does, as a command: \"keep open orders visible\">";

static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    // Several modules can be written as `pos_*` or `{sale,stock}_margin`.
    Regex::new(r"^\[([A-Z0-9]+)\] (?:([\w./{}*,-]+(?:, [\w./{}*,-]+)*): )?(\S.*)$")
        .expect("pattern is tested")
});
static START: LazyLock<Regex> = LazyLock::new(|| {
    // The start of a header that is not quite right.
    Regex::new(r"^\s*(?:\[\s*(\w+)\s*\]\s*)?(?:([\w./{}*,-]+(?:, [\w./{}*,-]+)*)\s*:\s+)?")
        .expect("pattern is tested")
});
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?:task|opw|runbot)-\d+|(?:fixes|closes) \S*#\d+|[a-z][a-z-]*-(?:by|of|commit|for): .*)$")
        .expect("pattern is tested")
});
static CREDIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:co-authored-by:.*\b(?:claude|copilot|chatgpt|codex|gemini|cursor)\b.*|.{0,4}generated (?:with|by) .*\b(?:claude|copilot|chatgpt|codex|gemini|cursor)\b.*)$",
    )
    .expect("pattern is tested")
});

/// Every rule that this message breaks. Messages that Git writes are correct.
/// `text` has no comments any more.
pub fn problems(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let lines: Vec<&str> = text.trim().lines().map(str::trim_end).collect();
    let Some(header) = lines.first().filter(|_| !is_automatic(text)) else {
        return found;
    };
    let body = &lines[1..];
    let mut tag = None;
    // A signed contributor agreement belongs to no module.
    let parts = HEADER.captures(header);
    let has_scope = |parts: &regex::Captures| parts.get(2).is_some() || &parts[1] == "CLA";
    if let Some(parts) = parts.filter(has_scope) {
        let name = parts.get(1).map_or("", |part| part.as_str());
        tag = TAGS.into_iter().find(|known| *known == name);
        if tag.is_none() {
            found.push(format!(
                "`[{name}]` is not a tag. Use one of: {}",
                TAGS.join(", ")
            ));
        }
        let summary = &parts[3];
        if summary.ends_with('.') && !summary.ends_with("...") {
            found.push("the first line must not end with a period".to_owned());
        }
        let word = summary.trim_end_matches('.').to_lowercase();
        if matches!(
            word.as_str(),
            "bugfix"
                | "bugfixes"
                | "fix"
                | "fixes"
                | "improvement"
                | "improvements"
                | "change"
                | "changes"
                | "update"
                | "updates"
                | "wip"
        ) {
            found.push(format!("`{word}` does not say what the commit does"));
        }
    } else {
        found.push("the first line must look like `[TAG] module: summary`".to_owned());
    }
    let length = header.chars().count();
    if length > MAX_HEADER {
        found.push(format!(
            "the first line has {length} letters; at most {MAX_HEADER} are allowed"
        ));
    }
    if body.first().is_some_and(|line| !line.is_empty()) {
        found.push("the second line must be empty".to_owned());
    }
    let explains = body
        .iter()
        .any(|line| !line.is_empty() && !REFERENCE.is_match(line));
    if !explains && tag.is_some_and(|tag| !WITHOUT_BODY.contains(&tag)) {
        found.push("the text that says why the change is made is missing".to_owned());
    }
    if text.contains([
        '\u{2013}', '\u{2014}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2026}',
    ]) {
        found.push("use plain -, ', \" and ... instead of typographic signs".to_owned());
    }
    if [REASON, SUMMARY]
        .iter()
        .any(|part| text.contains(&part[..12]))
    {
        found.push("replace the parts in <...> with your own words".to_owned());
    }
    if let Some(line) = body.iter().find(|line| CREDIT.is_match(line)) {
        found.push(format!(
            "remove this line, only people are credited: {line}"
        ));
    }
    found
}

/// Written by Git, or replaced before anybody sees it.
fn is_automatic(text: &str) -> bool {
    [
        "Merge ",
        "Revert \"",
        "Reapply \"",
        "fixup! ",
        "squash! ",
        "amend! ",
    ]
    .iter()
    .any(|start| text.trim_start().starts_with(start))
}

/// The same message in the right format, as far as that is certain. The reason
/// is never invented.
pub fn suggest(text: &str, changes: &[RawChange], modules: &BTreeSet<String>) -> String {
    let text = text.trim();
    let (header, body) = text.split_once('\n').unwrap_or((text, ""));
    let parts = START.captures(header).expect("it also matches nothing");
    let rest = header[parts[0].len()..].trim();
    let written = parts.get(1).map(|tag| tag.as_str().to_uppercase());
    let tag = written
        .as_deref()
        .and_then(|tag| TAGS.into_iter().find(|known| *known == tag))
        .unwrap_or_else(|| guess_tag(rest, changes));
    let mut touched: Vec<String> = weigh(changes, modules);
    if touched.len() > MAX_SCOPE {
        touched.truncate(1);
        touched.push("*".to_owned());
    }
    let scope = match parts.get(2) {
        Some(scope) => scope.as_str().to_owned(),
        None if touched.is_empty() => "*".to_owned(),
        None => touched.join(", "),
    };
    let summary = rest.trim_end_matches('.');
    let summary = if summary.is_empty() { SUMMARY } else { summary };
    let kept: Vec<&str> = body.lines().filter(|line| !CREDIT.is_match(line)).collect();
    let kept = plain(kept.join("\n").trim());
    let has_reason = kept
        .lines()
        .any(|line| !line.is_empty() && !REFERENCE.is_match(line));
    let mut out = plain(&format!("[{tag}] {scope}: {summary}"));
    if !has_reason && !WITHOUT_BODY.contains(&tag) {
        out.push_str("\n\n");
        out.push_str(REASON);
    }
    if !kept.is_empty() {
        out.push_str("\n\n");
        out.push_str(&kept);
    }
    out + "\n"
}

fn plain(text: &str) -> String {
    text.replace(['\u{2013}', '\u{2014}'], "-")
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201c}', '\u{201d}'], "\"")
        .replace('\u{2026}', "...")
}

fn guess_tag(summary: &str, changes: &[RawChange]) -> &'static str {
    let all = |test: &dyn Fn(&RawChange) -> bool| !changes.is_empty() && changes.iter().all(test);
    let has_manifest = |status: u8| {
        let mut changes = changes.iter().filter(|change| change.status == status);
        changes.any(|change| change.path.ends_with("__manifest__.py"))
    };
    let first = summary.split_whitespace().next().unwrap_or_default();
    if all(&|change| {
        change
            .path
            .components()
            .any(|part| part.as_os_str() == "i18n")
    }) {
        "I18N"
    } else if has_manifest(b'A') {
        "ADD"
    } else if all(&|change| change.status == b'D') {
        "REM"
    } else if all(&|change| change.status == b'R' && change.old_id == change.new_id) {
        "MOV"
    } else if first.to_lowercase().starts_with("fix") {
        "FIX"
    } else {
        "IMP"
    }
}

/// The modules in this change, the one with the most files first.
fn weigh(changes: &[RawChange], modules: &BTreeSet<String>) -> Vec<String> {
    let mut counts: Vec<(usize, &str)> = Vec::new();
    for change in changes {
        let Some(name) = module(&change.path, modules) else {
            continue;
        };
        match counts.iter_mut().find(|(_, known)| *known == name) {
            Some((count, _)) => *count += 1,
            None => counts.push((1, name)),
        }
    }
    counts.sort_by_key(|(count, name)| (std::cmp::Reverse(*count), *name));
    counts
        .into_iter()
        .map(|(_, name)| name.to_owned())
        .collect()
}

/// `modules` has the folders of the modules; the name is the last part.
fn module<'a>(path: &Path, modules: &'a BTreeSet<String>) -> Option<&'a str> {
    let folder = path
        .ancestors()
        .skip(1)
        .find_map(|folder| modules.get(folder.to_str()?))?;
    folder.rsplit('/').next().filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "[FIX] shop, portal: keep open orders visible\n\nCustomers lost track of \
                        them.\n\ntask-1234\n";

    #[test]
    fn good_messages_pass() {
        for text in [
            GOOD,
            "[IMP] shop, *: show the email\n\nThe team needs it.",
            "[REF] *: use Domain\n\nThe old form is slow.",
            "[I18N] shop: update German",
            "[MOV] shop: move the reports",
            "[CLA] add a new member",
            "[FIX] {sale,stock}_margin, pos_*: keep the cost\n\nwhy",
            "Merge branch 'main'",
            "Revert \"[FIX] shop: x\"\n\nThis reverts commit 1.",
            "fixup! [FIX] shop: x",
            "",
        ] {
            assert_eq!(problems(text), Vec::<String>::new(), "{text}");
        }
    }

    #[test]
    fn every_mistake_is_named() {
        for (text, part) in [
            ("fix the orders", "must look like"),
            ("[FIX]shop: x\n\nwhy", "must look like"),
            ("[BUG] shop: x\n\nwhy", "not a tag"),
            ("[FIX] shop: repair it.\n\nwhy", "period"),
            ("[FIX] shop: bugfix\n\nwhy", "does not say"),
            ("[FIX] shop: repair it\nwhy", "second line"),
            ("[FIX] shop: repair it", "why the change"),
            ("[FIX] shop: repair it\n\ntask-12", "why the change"),
            ("[FIX] shop: repair it\n\nIt\u{2019}s broken", "typographic"),
            (
                "[FIX] shop: repair it\n\n<why this change",
                "your own words",
            ),
            (
                "[FIX] shop: repair it\n\nwhy\n\nCo-authored-by: Copilot <a@b.c>",
                "only people",
            ),
        ] {
            let found = problems(text);
            assert_eq!(found.len(), 1, "{text}: {found:?}");
            assert!(found[0].contains(part), "{text}: {found:?}");
        }
        let long = format!("[FIX] shop: {}\n\nwhy", "x".repeat(80));
        assert!(problems(&long)[0].contains("92 letters"));
    }

    fn change(status: u8, path: &str) -> RawChange {
        RawChange {
            old_mode: String::new(),
            new_mode: String::new(),
            old_id: "1".into(),
            new_id: "2".into(),
            status,
            old_path: path.into(),
            path: path.into(),
        }
    }

    #[test]
    fn a_suggestion_keeps_the_words_and_invents_no_reason() {
        let modules = ["addons/shop", "addons/blog", "a", "b"]
            .map(str::to_owned)
            .into();
        let changes = [
            change(b'M', "addons/blog/a.py"),
            change(b'M', "addons/shop/a.py"),
            change(b'M', "addons/shop/b.py"),
        ];
        let suggest = |text: &str, changes: &[RawChange]| suggest(text, changes, &modules);
        assert_eq!(
            suggest("Fix the orders.", &changes),
            format!("[FIX] shop, blog: Fix the orders\n\n{REASON}\n")
        );
        assert_eq!(
            suggest("[imp] show it\n\nIt\u{2019}s needed", &changes),
            "[IMP] shop, blog: show it\n\nIt's needed\n"
        );
        assert_eq!(suggest(GOOD, &changes), GOOD);
        let empty = suggest("", &[change(b'A', "addons/shop/__manifest__.py")]);
        assert!(empty.starts_with("[ADD] shop: <what"), "{empty}");
        assert_eq!(problems(&empty).len(), 1);
        assert!(suggest("", &[change(b'M', "addons/shop/i18n/de.po")]).starts_with("[I18N] shop"));
        assert!(suggest("x", &[change(b'D', "a/x.py")]).starts_with("[REM] a: x"));
        assert!(suggest("x", &[change(b'M', "README")]).starts_with("[IMP] *: x"));
    }
}
