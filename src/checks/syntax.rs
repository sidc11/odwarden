//! Python and XML files that cannot be parsed.

use std::borrow::Cow;
use std::path::Path;
use std::sync::LazyLock;

use regex::bytes::Regex;
use roxmltree::{Document, Error as XmlError, ParsingOptions};

use crate::finding::Finding;
use crate::git::snapshot::File;

use super::{Outcome, extension, line_at};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Language {
    Python,
    Xml,
}

/// Why a file cannot be used.
struct Problem {
    line: u32,
    message: String,
}

enum Parsed {
    Valid,
    Invalid(Problem),
    /// The file declares an encoding other than UTF-8.
    OtherEncoding,
}

pub fn check(file: &File, outcome: &mut Outcome) {
    let Some(language) = language(&file.path) else {
        return;
    };
    let problem = match parse(language, &file.content) {
        Parsed::Valid => return,
        Parsed::OtherEncoding => {
            outcome.notices.push(format!(
                "{}: syntax not checked, the file is not in UTF-8",
                file.path.display()
            ));
            return;
        }
        Parsed::Invalid(problem) => problem,
    };
    if !file.is_changed(problem.line) && was_invalid(file, language) {
        return;
    }
    let (rule, fix) = match language {
        Language::Python => (
            "syntax/python",
            "Correct the syntax on this line or just before it.",
        ),
        Language::Xml => (
            "syntax/xml",
            "Correct the XML on this line or just before it.",
        ),
    };
    outcome.findings.push(Finding::fact(
        rule,
        &file.path,
        problem.line,
        problem.message,
        fix,
    ));
}

/// Whether the file was already broken before this change.
fn was_invalid(file: &File, language: Language) -> bool {
    file.previous.as_ref().is_some_and(|previous| {
        self::language(&previous.path) == Some(language)
            && matches!(parse(language, &previous.content), Parsed::Invalid(_))
    })
}

fn language(path: &Path) -> Option<Language> {
    match extension(path).as_str() {
        "py" => Some(Language::Python),
        "xml" => Some(Language::Xml),
        _ => None,
    }
}

fn parse(language: Language, content: &[u8]) -> Parsed {
    let content = content.strip_prefix(b"\xef\xbb\xbf").unwrap_or(content);
    let text = match std::str::from_utf8(content) {
        Ok(text) => text,
        Err(_) if declares_other_encoding(language, content) => return Parsed::OtherEncoding,
        Err(error) => {
            return Parsed::Invalid(Problem {
                line: line_at(content, error.valid_up_to()),
                message: "The file contains bytes that are not valid UTF-8.".to_owned(),
            });
        }
    };
    let problem = match language {
        Language::Python => python_problem(text),
        Language::Xml => xml_problem(text),
    };
    problem.map_or(Parsed::Valid, Parsed::Invalid)
}

/// Python reads the encoding from a comment in the first two lines, XML from
/// its declaration.
fn declares_other_encoding(language: Language, content: &[u8]) -> bool {
    static PYTHON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\A(?-u:[ \t\f]*(?:#[^\n]*)?\n)?(?-u:[ \t\f]*#[^\n]*?coding[:=][ \t]*([-\w.]+))",
        )
        .expect("pattern is tested")
    });
    static XML: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\A<\?xml[^>]*?encoding\s*=\s*["']([^"']+)"#).expect("pattern is tested")
    });
    let pattern = match language {
        Language::Python => &PYTHON,
        Language::Xml => &XML,
    };
    pattern.captures(content).is_some_and(|found| {
        let name = String::from_utf8_lossy(&found[1]).to_lowercase();
        !matches!(name.as_str(), "utf-8" | "utf8" | "utf_8")
    })
}

fn python_problem(text: &str) -> Option<Problem> {
    let error = ruff_python_parser::parse_module(text).err()?;
    let offset = error.location.start().to_usize();
    Some(Problem {
        line: line_at(text.as_bytes(), offset),
        message: format!("Python syntax error: {}.", error.error),
    })
}

pub fn parse_xml(text: &str) -> Result<Document<'_>, XmlError> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(text, options)
}

fn xml_problem(text: &str) -> Option<Problem> {
    // An empty file is used as a placeholder, also in Odoo itself.
    if text.trim().is_empty() {
        return None;
    }
    let error = parse_xml(text).err()?;
    let last_line = || line_at(text.as_bytes(), text.trim_end().len());
    let (line, message): (u32, Cow<str>) = match &error {
        // Limits of this parser, or names defined in a file that is not read
        // here: the document may be fine.
        XmlError::NodesLimitReached
        | XmlError::AttributesLimitReached
        | XmlError::NamespacesLimitReached
        | XmlError::EntityReferenceLoop(_)
        | XmlError::EntityResolver(..) => return None,
        XmlError::UnknownEntityReference(..) if text.contains("<!DOCTYPE") => return None,
        XmlError::UnexpectedCloseTag(expected, actual, at) => (
            at.row,
            format!("expected the closing tag `{expected}`, found `{actual}`").into(),
        ),
        XmlError::UnclosedRootNode | XmlError::UnexpectedEndOfStream => (
            last_line(),
            "the file ends before every tag is closed".into(),
        ),
        XmlError::NoRootNode => (1, "the file has no element".into()),
        XmlError::UnknownEntityReference(name, at) => {
            (at.row, format!("unknown entity `&{name};`").into())
        }
        XmlError::MalformedEntityReference(at) => (at.row, "`&` must be written as `&amp;`".into()),
        other => (other.pos().row, without_position(&other.to_string())),
    };
    Some(Problem {
        line,
        message: format!("Invalid XML: {message}."),
    })
}

/// The parser adds ` at <line>:<column>`, which the finding already has.
fn without_position(message: &str) -> Cow<'static, str> {
    let end = message.rfind(" at ").unwrap_or(message.len());
    let (text, position) = message.split_at(end);
    let is_position = position
        .trim_start_matches(" at ")
        .chars()
        .all(|c| c.is_ascii_digit() || c == ':');
    if is_position { text } else { message }.to_owned().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::snapshot::Previous;

    fn found(path: &str, content: impl Into<Vec<u8>>) -> Vec<(u32, String)> {
        let mut outcome = Outcome::default();
        check(&File::new(path.into(), content.into(), None), &mut outcome);
        let findings = outcome.findings.into_iter();
        findings.map(|f| (f.line, f.message)).collect()
    }

    #[test]
    fn valid_files_pass() {
        for code in [
            "",
            "\u{feff}x = 1\n",
            "# -*- coding: utf-8 -*-\nx = f'{a!r:>{b}}'\n",
            "match x:\n    case {'a': 1, **rest} if rest:\n        pass\n",
            "type A[T] = list[T]\n",
        ] {
            assert!(found("a.py", code).is_empty(), "{code}");
        }
        for xml in [
            "",
            "\n",
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<odoo/>",
            "<t t-name=\"a\"><t t-if=\"a &gt; 1\"/>&#160;</t>",
            "<!DOCTYPE a [<!ENTITY b 'c'>]><a>&b;</a>",
            "<!DOCTYPE html PUBLIC \"x\" \"y\"><html>&nbsp;</html>",
        ] {
            assert!(found("a.xml", xml).is_empty(), "{xml}");
        }
        assert!(found("notes.txt", "def (").is_empty());
    }

    #[test]
    fn python_errors_have_the_right_line() {
        assert_eq!(found("a.py", "x = 1\ndef f(:\n    pass\n")[0].0, 2);
        assert_eq!(found("a.py", "print 'old'\n")[0].0, 1);
        assert_eq!(found("a.PY", "if x:\npass\n")[0].0, 2);
        assert_eq!(found("a.py", b"x = 1\ny = '\xe9'\n".to_vec())[0].0, 2);
    }

    #[test]
    fn xml_errors_have_the_right_line() {
        let (line, message) = found("a.xml", "<odoo>\n<record>\n</odoo>\n").remove(0);
        assert_eq!(line, 3);
        assert!(message.contains("`record`"), "{message}");
        assert_eq!(found("a.xml", "<odoo>\n<a>\n")[0].0, 2);
        assert_eq!(found("a.xml", "<a>\n1 & 2</a>")[0].0, 2);
        assert_eq!(found("a.xml", "<a>\n&nbsp;</a>")[0].0, 2);
        assert_eq!(found("a.xml", "<a b='1'\nb='2'/>")[0].0, 2);
        assert_eq!(found("a.xml", "<!-- <odoo/> -->")[0].0, 1);
    }

    #[test]
    fn other_encodings_are_only_a_notice() {
        for (path, content) in [
            (
                "a.py",
                b"#!/usr/bin/python\n# coding: latin-1\nx = '\xe9'\n".to_vec(),
            ),
            (
                "a.xml",
                b"<?xml version='1.0' encoding='iso-8859-1'?><a>\xe9</a>".to_vec(),
            ),
        ] {
            let mut outcome = Outcome::default();
            check(&File::new(path.into(), content, None), &mut outcome);
            assert!(outcome.findings.is_empty());
            assert_eq!(outcome.notices.len(), 1);
        }
    }

    fn after_change(old_path: &str, old: &str, new: &str) -> usize {
        let previous = Previous {
            path: old_path.into(),
            content: old.into(),
        };
        let mut outcome = Outcome::default();
        check(
            &File::new("a.py".into(), new.into(), Some(previous)),
            &mut outcome,
        );
        outcome.findings.len()
    }

    #[test]
    fn errors_from_before_the_change_are_not_reported() {
        let broken = "def f(:\n    pass\n";
        assert_eq!(after_change("a.py", broken, &format!("{broken}x = 1\n")), 0);
        // Broken by this change, although the parser points to an old line.
        let old = "x = (1)\ny = 2\n";
        assert_eq!(after_change("a.py", old, "x = (1\ny = 2\n"), 1);
        assert_eq!(after_change("a.py", broken, "def g(:\n    pass\n"), 1);
        // It only became a Python file now.
        assert_eq!(after_change("a.txt", broken, broken), 1);
    }
}
