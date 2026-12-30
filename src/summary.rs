//! Describes a commit in simple words. It says what is touched and never that
//! something is wrong: only confirmed findings may do that.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display, Formatter};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::checks::{extension, is_third_party};
use crate::git::RawChange;
use crate::git::snapshot::{File, lines};
use crate::report::printable;

/// More than this is hard to review for a person.
const MANY_FILES: usize = 50;
const MANY_LINES: usize = 1000;
/// Places that are named; more are counted.
const SHOWN: usize = 3;

pub struct Summary {
    files: usize,
    added: usize,
    removed: usize,
    /// Lines that somebody wrote, without translations and copied libraries.
    written: usize,
    /// What changed in each module.
    modules: BTreeMap<String, Module>,
    /// The places that touch each sensitive area.
    areas: BTreeMap<Area, BTreeSet<String>>,
}

#[derive(Default)]
struct Module {
    new: usize,
    edited: usize,
    deleted: usize,
    moved: usize,
    kinds: BTreeSet<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Area {
    Access,
    Sudo,
    Deletion,
}

impl Area {
    fn name(self) -> &'static str {
        match self {
            Self::Access => "access rights",
            Self::Sudo => "`sudo`, which skips the access rights",
            Self::Deletion => "deleting data",
        }
    }
}

static ACCESS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r#"ir\.access|ir\.rule|ir\.model\.access|res\.groups|\bgroups\s*=|implied_ids"#)
});
static SUDO: LazyLock<Regex> = LazyLock::new(|| pattern(r"\.sudo\(|SUPERUSER_ID"));
static DELETION: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"\.unlink\(|(?i:\bdelete\s+from\b|\btruncate\s+(table\s+)?\w|\bdrop\s+(table|column)\b)|<delete\s|ondelete\s*=\s*['"]cascade"#,
    )
});

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("pattern is tested")
}

impl Summary {
    /// `changes` are all staged changes, `files` those with text.
    pub fn new(changes: &[RawChange], files: &[File]) -> Self {
        let mut summary = Self {
            files: changes.len(),
            added: 0,
            removed: 0,
            written: 0,
            modules: BTreeMap::new(),
            areas: BTreeMap::new(),
        };
        for change in changes {
            let module = summary.modules.entry(module(&change.path)).or_default();
            match change.status {
                b'A' | b'C' => module.new += 1,
                b'D' => module.deleted += 1,
                b'R' => module.moved += 1,
                _ => module.edited += 1,
            }
            module.kinds.insert(kind(&change.path));
            if kind(&change.path) == "access rights" {
                summary.touch(Area::Access, printable(&change.path.to_string_lossy()));
            }
        }
        for file in files {
            summary.read(file);
        }
        summary
    }

    fn read(&mut self, file: &File) {
        let code: Vec<&[u8]> = lines(&file.content).collect();
        let is_written =
            !is_third_party(&file.path) && !matches!(extension(&file.path).as_str(), "po" | "pot");
        let name = printable(&file.path.to_string_lossy());
        for hunk in file.hunks() {
            let (added, removed) = (hunk.after.len(), hunk.before.len());
            self.added += added;
            self.removed += removed;
            if !is_written {
                continue;
            }
            self.written += added + removed;
            for index in hunk.after {
                let text = String::from_utf8_lossy(code[index as usize]);
                let text = text.trim_start();
                // Documents and comments only talk about it.
                let is_code = matches!(
                    extension(&file.path).as_str(),
                    "py" | "xml" | "csv" | "js" | "sql"
                );
                if !is_code || ["#", "//", "*", "--"].iter().any(|c| text.starts_with(c)) {
                    continue;
                }
                let place = || format!("{name}:{}", index + 1);
                if ACCESS.is_match(text) && kind(&file.path) != "access rights" {
                    self.touch(Area::Access, place());
                }
                if SUDO.is_match(text) {
                    self.touch(Area::Sudo, place());
                }
                if DELETION.is_match(text) {
                    self.touch(Area::Deletion, place());
                }
            }
        }
    }

    fn touch(&mut self, area: Area, place: String) {
        self.areas.entry(area).or_default().insert(place);
    }
}

/// The folder at the top that the file is in.
fn module(path: &Path) -> String {
    let mut parts = path.iter();
    match (parts.next(), parts.next()) {
        (Some(folder), Some(_)) => printable(&folder.to_string_lossy()),
        _ => "main folder".to_owned(),
    }
}

/// What a file is for, by the usual names in Odoo modules.
fn kind(path: &Path) -> &'static str {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let has = |folder: &str| path.iter().rev().skip(1).any(|part| part == folder);
    let kind = extension(path);
    match kind.as_str() {
        _ if has("tests") => "tests",
        _ if has("security") || name.starts_with("ir.access") => "access rights",
        _ if has("migrations") || has("upgrades") => "database updates",
        "po" | "pot" => "translations",
        _ if name == "__manifest__.py" => "module settings",
        _ if has("controllers") => "web addresses",
        "py" => "Python code",
        "js" | "ts" => "JavaScript",
        "css" | "scss" => "styles",
        _ if has("report") || has("reports") => "reports",
        _ if has("views") => "views",
        "xml" | "csv" if has("data") || has("demo") => "data",
        "xml" => "views",
        "md" | "rst" | "txt" => "documents",
        _ => "other files",
    }
}

impl Display for Summary {
    fn fmt(&self, out: &mut Formatter) -> fmt::Result {
        let plural = if self.files == 1 { "" } else { "s" };
        writeln!(
            out,
            "This commit: {} file{plural}, {} lines added, {} removed",
            self.files, self.added, self.removed
        )?;
        for (name, module) in &self.modules {
            let counts = [
                (module.new, "new"),
                (module.edited, "changed"),
                (module.moved, "moved"),
                (module.deleted, "deleted"),
            ];
            let counts: Vec<String> = counts
                .iter()
                .filter(|(count, _)| *count > 0)
                .map(|(count, word)| format!("{count} {word}"))
                .collect();
            let kinds: Vec<&str> = module.kinds.iter().copied().collect();
            writeln!(
                out,
                "  {name}: {} ({})",
                counts.join(", "),
                kinds.join(", ")
            )?;
        }
        if !self.areas.is_empty() {
            writeln!(out, "Sensitive areas in this commit, worth a second look:")?;
        }
        for (area, places) in &self.areas {
            let shown: Vec<&str> = places.iter().take(SHOWN).map(String::as_str).collect();
            let more = match places.len().saturating_sub(SHOWN) {
                0 => String::new(),
                more => format!(" and {more} more"),
            };
            writeln!(out, "  {}: {}{more}", area.name(), shown.join(", "))?;
        }
        if self.files > MANY_FILES || self.written > MANY_LINES {
            writeln!(
                out,
                "Warning: this commit is very large. Smaller commits are easier to check and to undo."
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(status: u8, path: &str) -> RawChange {
        RawChange {
            old_mode: "100644".into(),
            new_mode: "100644".into(),
            old_id: "a".into(),
            new_id: "b".into(),
            status,
            old_path: path.into(),
            path: path.into(),
        }
    }

    fn text(files: &[(&str, &str)]) -> String {
        let changes: Vec<_> = files.iter().map(|(path, _)| change(b'A', path)).collect();
        let files: Vec<_> = files
            .iter()
            .map(|(path, content)| File::new((*path).into(), (*content).into(), None))
            .collect();
        Summary::new(&changes, &files).to_string()
    }

    #[test]
    fn it_says_what_changed_and_which_areas_are_touched() {
        let text = text(&[
            (
                "shop/models/a.py",
                "x = 1\nself.sudo().unlink()\n# no .sudo() here\n",
            ),
            ("shop/security/ir.access.csv", "id\n"),
            ("README.md", "Never use .sudo() or .unlink().\n"),
        ]);
        assert!(text.contains("3 files, 5 lines added, 0 removed"), "{text}");
        assert!(
            text.contains("  shop: 2 new (Python code, access rights)"),
            "{text}"
        );
        assert!(text.contains("  main folder: 1 new (documents)"), "{text}");
        assert!(
            text.contains("skips the access rights: shop/models/a.py:2\n"),
            "{text}"
        );
        assert!(
            text.contains("deleting data: shop/models/a.py:2\n"),
            "{text}"
        );
        assert!(
            text.contains("access rights: shop/security/ir.access.csv\n"),
            "{text}"
        );
        assert!(!text.contains("very large"));
    }

    #[test]
    fn deletion_in_sql_and_in_field_definitions() {
        for code in [
            "cr.execute('DELETE FROM a')",
            "cr.execute('drop table a')",
            "a_id = fields.Many2one('a', ondelete='cascade')",
        ] {
            assert!(
                text(&[("a/b.py", code)]).contains("deleting data"),
                "{code}"
            );
        }
        for code in ["def unlink(self):", "deleted = 1", "text.truncate(5)"] {
            assert!(!text(&[("a/b.py", code)]).contains("Sensitive"), "{code}");
        }
    }

    #[test]
    fn only_a_large_commit_gets_a_warning() {
        let code = "x = 1\n".repeat(1001);
        assert!(text(&[("a/b.py", &code)]).contains("very large"));
        assert!(!text(&[("a/i18n/b.po", &code)]).contains("very large"));
    }
}
