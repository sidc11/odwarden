//! Recognizes the same finding again. The id depends on the code around the
//! finding and not on line numbers or on the words of the AI, so it stays the
//! same until somebody changes that code.

use std::ops::Range;
use std::path::Path;

use ruff_python_ast::Stmt;
use ruff_text_size::Ranged;
use sha2::{Digest, Sha256};

use crate::checks::extension;
use crate::finding::Finding;
use crate::git::snapshot::{File, lines};

/// Lines before and after, where there is no function around the line.
const NEAR: usize = 5;

/// A local check can find two things in one line, which only differ in the message.
pub fn of_fact(finding: &Finding, file: &File) -> String {
    id(&finding.rule, file, finding.line, &finding.message)
}

/// The words of the AI are different every time, so they do not count.
pub fn of_ai(rule: &str, file: &File, line: u32) -> String {
    id(rule, file, line, "")
}

fn id(rule: &str, file: &File, line: u32, message: &str) -> String {
    let code: Vec<&[u8]> = lines(&file.content).collect();
    let index = (line as usize).saturating_sub(1);
    let own = code.get(index).copied().unwrap_or_default();
    let path = file.path.to_string_lossy();
    let mut parts = vec![
        rule.as_bytes(),
        path.as_bytes(),
        message.as_bytes(),
        own.trim_ascii(),
    ];
    let around = around(&file.path, &file.content, index, code.len());
    parts.extend(code[around].iter().map(|line| line.trim_ascii_end()));
    digest(parts)[..8].to_owned()
}

/// A fingerprint of several texts, as hexadecimal digits.
pub fn digest<T: AsRef<[u8]>>(parts: impl IntoIterator<Item = T>) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        let part = part.as_ref();
        // The length keeps "ab" + "c" and "a" + "bc" apart.
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    let bytes = hasher.finalize();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The lines that belong together with this one, counted from 0: the whole
/// function with its decorators in Python, otherwise a few lines around it.
pub fn around(path: &Path, content: &[u8], line: usize, count: usize) -> Range<usize> {
    let function = (extension(path) == "py")
        .then(|| std::str::from_utf8(content).ok())
        .flatten()
        .and_then(|source| function(source, line));
    let range = function.unwrap_or(line.saturating_sub(NEAR)..line + NEAR + 1);
    range.start.min(count)..range.end.min(count)
}

fn function(source: &str, line: usize) -> Option<Range<usize>> {
    let parsed = ruff_python_parser::parse_module(source).ok()?;
    let start: usize = source.split_inclusive('\n').take(line).map(str::len).sum();
    let text = source[start..].split('\n').next().unwrap_or_default();
    let offset = start + (text.len() - text.trim_start().len());
    let mut todo: Vec<&Stmt> = parsed.syntax().body.iter().collect();
    while let Some(stmt) = todo.pop() {
        let (first, last) = (
            stmt.range().start().to_usize(),
            stmt.range().end().to_usize(),
        );
        if !(first..last).contains(&offset) {
            continue;
        }
        match stmt {
            Stmt::ClassDef(class) => todo.extend(&class.body),
            Stmt::FunctionDef(_) => {
                let number =
                    |offset: usize| source[..offset].bytes().filter(|b| *b == b'\n').count();
                return Some(number(first)..number(last) + 1);
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "import x\n\n\nclass A:\n    a = 1\n\n    @route(auth='user')\n    def f(self):\n        y = 1\n        return y\n\n    def g(self):\n        return 2\n";

    fn at(content: &str, line: u32) -> String {
        of_ai("r", &File::new("a.py".into(), content.into(), None), line)
    }

    #[test]
    fn the_id_follows_the_function_and_not_the_line_number() {
        let id = at(CODE, 9);
        assert_eq!(id.len(), 8);
        assert_eq!(id, at(&format!("# more\n{CODE}"), 10));
        assert_eq!(id, at(&CODE.replace("return 2", "return 3"), 9));
        // The rest of the function and its decorator can make it a real problem.
        assert_ne!(id, at(&CODE.replace("return y", "return 0"), 9));
        assert_ne!(id, at(&CODE.replace("'user'", "'public'"), 9));
        assert_ne!(id, at(CODE, 10));
    }

    #[test]
    fn every_line_has_an_id() {
        for (path, content) in [
            ("a.xml", "<a>\n<b/>\n</a>"),
            ("a.py", "def f(:\n"),
            ("b", ""),
        ] {
            for line in 0..5 {
                let file = File::new(path.into(), content.into(), None);
                assert_eq!(of_ai("r", &file, line).len(), 8);
            }
        }
        assert_ne!(digest(["ab", "c"]), digest(["a", "bc"]));
    }
}
