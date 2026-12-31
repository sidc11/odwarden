//! Explains a finding in simple words. The texts are part of the program, so
//! this needs neither tokens nor a network connection.

use std::fmt::Write;

use crate::checks::secrets::redact;
use crate::report::printable;
use crate::rules::Pack;
use crate::store::Saved;

const TEXTS: &str = include_str!("texts.md");

/// What is known about one rule.
#[derive(Debug, PartialEq)]
pub struct Text {
    /// What the problem is, in simple words.
    pub reason: &'static str,
    pub risk: &'static str,
    pub bad: &'static str,
    pub good: &'static str,
}

/// Every rule with a text, for the help of the dashboard.
pub fn all() -> impl Iterator<Item = (&'static str, Text)> {
    let ids = TEXTS.lines().filter_map(|line| line.strip_prefix("# "));
    ids.filter_map(|id| Some((id, text(id)?)))
}

pub fn text(rule: &str) -> Option<Text> {
    let block = TEXTS.split("\n# ").find_map(|block| {
        let (id, text) = block.split_once('\n')?;
        (id.trim_start_matches("# ") == rule).then_some(text)
    })?;
    let (reason, rest) = block.split_once("\nRisk: ")?;
    let (risk, rest) = rest.split_once("\nBad:\n")?;
    let (bad, good) = rest.split_once("\nGood:\n")?;
    Some(Text {
        reason,
        risk,
        bad,
        good: good.trim_end(),
    })
}

/// The explanation of a finding that was reported before.
pub fn finding(saved: &Saved, pack: &Pack) -> String {
    let mut out = format!(
        "{}  {}:{}   {}   [{}]\n  {}\n",
        saved.severity.to_uppercase(),
        printable(&saved.file),
        saved.line,
        saved.rule,
        saved.id,
        printable(&saved.message)
    );
    if let Some(failure) = &saved.failure {
        let _ = writeln!(out, "  When: {}", printable(failure));
    }
    let _ = writeln!(out, "  Fix: {}\n", printable(&saved.fix));
    out.push_str(&rule(&saved.rule, pack).unwrap_or_else(|| {
        "There is no further text about this rule in this version of OdWarden.\n".to_owned()
    }));
    redact(&out)
}

/// The explanation of a rule; `None` when nothing is known about it.
pub fn rule(id: &str, pack: &Pack) -> Option<String> {
    let section = pack.section(id);
    let mut out = String::new();
    if let Some(text) = text(id) {
        let _ = write!(
            out,
            "Why this is a problem\n  {}\n\nWhat could go wrong\n  {}\n\nBad\n{}\n\nGood\n{}\n",
            text.reason, text.risk, text.bad, text.good
        );
    } else {
        // A rule of a newer pack: the official text is better than nothing.
        let _ = write!(out, "The official rule\n\n{}", section?.text);
    }
    if let Some(section) = section {
        let _ = writeln!(out, "\nThe official rule: {}", pack.address(section));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::rules::mapping;

    const FACTS: [&str; 18] = [
        "syntax/python",
        "syntax/xml",
        "git/merge-marker",
        "security/exposed-secret",
        "correctness/debugger",
        "template/t-raw",
        "odoo/unknown-model",
        "odoo/unknown-field",
        "odoo/unknown-xml-id",
        "odoo/missing-depends",
        "odoo/missing-access",
        "odoo/file-not-in-manifest",
        "odoo/file-not-imported",
        "odoo/removed",
        "stable/method-signature",
        "stable/data-model",
        "stable/removed-xml-id",
        "stable/translation-template",
    ];

    /// Every rule that a finding can have is explained without an AI.
    #[test]
    fn every_rule_has_a_complete_text() {
        let pack = Pack::shipped().unwrap();
        let files = [
            "a/__manifest__.py",
            "a/controllers/a.py",
            "a/report/a.py",
            "a/tests/a.py",
            "a/views/a.xml",
            "a/security/ir.access.csv",
            "a/static/src/a.js",
            "a/static/tests/a.js",
            "a/static/src/a.xml",
            "a/static/src/a.scss",
            "a/static/img/a.png",
            "a/other.toml",
        ];
        let of_files = files
            .iter()
            .flat_map(|file| mapping::sections(Path::new(file)))
            .map(|(_, id)| id);
        for id in of_files.clone() {
            assert!(pack.section(id).is_some(), "{id}");
        }
        for id in FACTS.into_iter().chain(of_files) {
            let text = text(id).unwrap_or_else(|| panic!("{id} is not explained"));
            for part in [text.reason, text.risk, text.bad, text.good] {
                assert!(!part.trim().is_empty(), "{id}");
            }
            assert!(!text.good.contains("\n# "), "{id}");
        }
    }

    #[test]
    fn every_text_belongs_to_a_known_rule() {
        let pack = Pack::shipped().unwrap();
        for line in TEXTS.lines().filter(|line| line.starts_with("# ")) {
            let id = &line[2..];
            assert!(FACTS.contains(&id) || pack.section(id).is_some(), "{id}");
        }
    }

    #[test]
    fn a_rule_without_a_text_shows_the_official_one() {
        let pack = Pack::shipped().unwrap();
        let other = pack.section_ids().find(|id| text(id).is_none()).unwrap();
        assert!(rule(other, &pack).unwrap().starts_with("The official rule"));
        assert_eq!(rule("no/such-rule", &pack), None);
    }
}
