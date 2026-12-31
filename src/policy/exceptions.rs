//! Findings that a person decided to accept, written in the code as
//! `odwarden: ignore[rule-id] reason`, on the same line or in a comment on the
//! line above. The reason is required.

use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::finding::{Finding, path_as_text};
use crate::git::snapshot::{File, lines};

#[derive(Clone, Debug, Serialize)]
pub struct Exception {
    pub rule: String,
    #[serde(serialize_with = "path_as_text")]
    pub file: PathBuf,
    pub line: u32,
    pub reason: String,
}

pub enum Decision {
    /// The finding stays.
    None,
    /// There is a comment for this finding, but it does not say why.
    NoReason,
    Accepted(Exception),
}

static COMMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:#|//|/\*|<!--|--|;)\s*odwarden:\s*ignore\[([^\]]*)\]:?\s*(.*?)\s*(?:-->|\*/)?\s*$",
    )
    .expect("pattern is tested")
});

pub fn decide(finding: &Finding, file: &File) -> Decision {
    let own = finding.line as usize;
    let mut decision = Decision::None;
    let near = lines(&file.content)
        .enumerate()
        .map(|(index, text)| (index + 1, String::from_utf8_lossy(text)))
        .skip(own.saturating_sub(2))
        .take_while(|(number, _)| *number <= own);
    for (number, text) in near {
        let Some(found) = COMMENT.captures(&text) else {
            continue;
        };
        // A comment behind other code belongs to that code only.
        let starts_line = text[..found.get(0).expect("whole match").start()]
            .trim()
            .is_empty();
        let names_rule = found[1].split(',').any(|rule| rule.trim() == finding.rule);
        if !names_rule || (number != own && !starts_line) {
            continue;
        }
        if found[2].chars().any(char::is_alphanumeric) {
            return Decision::Accepted(Exception {
                rule: finding.rule.clone(),
                file: finding.file.clone(),
                line: finding.line,
                reason: found[2].to_owned(),
            });
        }
        decision = Decision::NoReason;
    }
    decision
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reason, or `None` when the finding on line 2 stays.
    fn reason(content: &str) -> Option<String> {
        let file = File::new("a.py".into(), content.into(), None);
        let finding = Finding::fact("a/rule", &file.path, 2, String::new(), "");
        match decide(&finding, &file) {
            Decision::Accepted(exception) => Some(exception.reason),
            _ => None,
        }
    }

    #[test]
    fn a_comment_with_a_reason_is_accepted() {
        for content in [
            "\nx = 1  # odwarden: ignore[a/rule] test key\n",
            "# odwarden: ignore[a/rule] test key\nx = 1\n",
            "    // odwarden:ignore[b/rule, a/rule]: test key\r\nx\r\n",
            "<!-- odwarden: ignore[a/rule] test key -->\n<a/>",
            "/* odwarden: ignore[a/rule] test key */\nx",
        ] {
            assert_eq!(reason(content).as_deref(), Some("test key"), "{content}");
        }
    }

    #[test]
    fn anything_else_is_not() {
        for content in [
            "\nx = 1  # odwarden: ignore[a/rule]\n",
            "<!-- odwarden: ignore[a/rule] -->\n<a/>",
            "\nx = 1  # odwarden: ignore[] test key\n",
            "\nx = 1  # odwarden: ignore[b/rule] test key\n",
            "\nx = 1  # odwarden: ignore test key\n",
            "\nx = 'odwarden: ignore[a/rule] test key'\n",
            "y = 1  # odwarden: ignore[a/rule] test key\nx = 1\n",
            "\nx = 1\n# odwarden: ignore[a/rule] test key\n",
        ] {
            assert_eq!(reason(content), None, "{content}");
        }
    }

    #[test]
    fn a_missing_reason_is_told_apart() {
        let content = "\nx = 1  # odwarden: ignore[a/rule]\n";
        let file = File::new("a.py".into(), content.into(), None);
        let finding = Finding::fact("a/rule", &file.path, 2, String::new(), "");
        assert!(matches!(decide(&finding, &file), Decision::NoReason));
    }
}
