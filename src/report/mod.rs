//! Turns a result into text, Markdown or JSON. Every format goes through the
//! same masking, so a secret cannot reach any output.

use std::fmt::Write;

use serde::Serialize;

use crate::checks::secrets::redact;
use crate::finding::{Finding, Severity};
use crate::policy::exceptions::Exception;

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Format {
    Text,
    Json,
    Md,
}

#[derive(Serialize)]
pub struct Report {
    /// Version of the JSON layout.
    pub version: u32,
    pub scope: &'static str,
    pub blocked: bool,
    pub files_checked: usize,
    pub duration_ms: u128,
    pub findings: Vec<Finding>,
    /// Findings a person accepted in the code. They do not block.
    pub exceptions: Vec<Exception>,
    pub notices: Vec<String>,
}

impl Report {
    pub fn render(&self, format: Format) -> String {
        redact(&match format {
            Format::Text => self.text(),
            Format::Json => {
                serde_json::to_string_pretty(self).expect("a report is always valid JSON") + "\n"
            }
            Format::Md => self.markdown(),
        })
    }

    fn text(&self) -> String {
        let mut out = format!("OdWarden: {}\n", self.summary());
        for finding in &self.findings {
            let _ = write!(
                out,
                "\n{:<8} {}:{}   {}\n  {}\n  Fix: {}\n",
                severity(finding),
                file_name(finding),
                finding.line,
                finding.rule,
                printable(&finding.message),
                finding.fix,
            );
        }
        for exception in &self.exceptions {
            let _ = write!(out, "\nIgnored: {}\n", describe(exception));
        }
        for notice in &self.notices {
            let _ = write!(out, "\nNote: {}\n", printable(notice));
        }
        out
    }

    fn markdown(&self) -> String {
        let mut out = format!("# OdWarden: {}\n", self.summary());
        for finding in &self.findings {
            let _ = write!(
                out,
                "\n- [ ] **{}** `{}:{}` ({})\n  - Problem: {}\n  - Fix: {}\n",
                severity(finding),
                file_name(finding).replace('`', "'"),
                finding.line,
                finding.rule,
                printable(&finding.message),
                finding.fix,
            );
        }
        if !self.exceptions.is_empty() {
            out.push_str("\n## Ignored\n\n");
            for exception in &self.exceptions {
                let _ = writeln!(out, "- {}", describe(exception));
            }
        }
        if !self.notices.is_empty() {
            out.push_str("\n## Notes\n\n");
            for notice in &self.notices {
                let _ = writeln!(out, "- {}", printable(notice));
            }
        }
        out
    }

    fn summary(&self) -> String {
        let result = match (self.blocked, self.scope) {
            (true, "staged") => "commit blocked",
            (true, _) => "blocked",
            (false, _) => "passed",
        };
        let files = count(self.files_checked, "file");
        if self.findings.is_empty() {
            return format!("{result} ({files} checked)");
        }
        let of = |severity| {
            let findings = self.findings.iter();
            findings.filter(|f| f.severity == severity).count()
        };
        let parts: Vec<String> = [
            (of(Severity::Blocker), "blocker"),
            (of(Severity::Warning), "warning"),
        ]
        .into_iter()
        .filter(|(number, _)| *number > 0)
        .map(|(number, name)| count(number, name))
        .collect();
        format!("{result} ({}, {files} checked)", parts.join(", "))
    }
}

fn describe(exception: &Exception) -> String {
    printable(&format!(
        "{}:{} {} ({})",
        exception.file.to_string_lossy(),
        exception.line,
        exception.rule,
        exception.reason
    ))
}

fn severity(finding: &Finding) -> &'static str {
    match finding.severity {
        Severity::Blocker => "BLOCKER",
        Severity::Warning => "WARNING",
    }
}

fn count(number: usize, name: &str) -> String {
    format!("{number} {name}{}", if number == 1 { "" } else { "s" })
}

fn file_name(finding: &Finding) -> String {
    printable(&finding.file.to_string_lossy())
}

/// File names and code are untrusted: control characters could move the cursor
/// or hide lines in the terminal.
pub fn printable(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn report(file: &str) -> Report {
        Report {
            version: 1,
            scope: "staged",
            blocked: true,
            files_checked: 2,
            duration_ms: 5,
            findings: vec![Finding::fact(
                "syntax/python",
                Path::new(file),
                12,
                "Broken.".into(),
                "Repair it.",
            )],
            exceptions: Vec::new(),
            notices: vec!["b.xml: too large, not checked".into()],
        }
    }

    #[test]
    fn text_shows_place_problem_and_fix() {
        let text = report("a b.py").render(Format::Text);
        assert!(text.starts_with("OdWarden: commit blocked (1 blocker, 2 files checked)\n"));
        assert!(text.contains("BLOCKER  a b.py:12   syntax/python\n  Broken.\n  Fix: Repair it."));
        assert!(text.contains("Note: b.xml"));
    }

    #[test]
    fn json_can_be_read_back() {
        let json = report("a.py").render(Format::Json);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["blocked"], true);
        assert_eq!(value["findings"][0]["severity"], "blocker");
        assert_eq!(value["findings"][0]["source"], "fact");
        assert_eq!(value["findings"][0]["line"], 12);
    }

    #[test]
    fn markdown_is_a_task_list() {
        let text = report("a.py").render(Format::Md);
        assert!(text.contains("- [ ] **BLOCKER** `a.py:12`"));
    }

    #[test]
    fn secrets_and_control_characters_in_file_names_are_hidden() {
        let token = format!("ghp_{}", "q7Zk2Vw9Xb4Tn8Rm3Lc6Hd5Jsq7Zk2Vw9Xb4T");
        for format in [Format::Text, Format::Json, Format::Md] {
            let text = report(&format!("{token}.py\u{1b}[2J")).render(format);
            assert!(!text.contains(&token[8..]), "{text}");
            assert!(!text.contains('\u{1b}'), "{text}");
        }
    }
}
