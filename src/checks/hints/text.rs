//! Values that look like a password, in any text file.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::checks::secrets::{self, MASK};
use crate::checks::{extension, line_at};
use crate::git::snapshot::File;

use super::Match;

const RULE: &str = "security/hardcoded-password";

/// `password = "value"`, `'api_key': 'value'` and `<field name="token">value<`.
static QUOTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?P<start>[\w-]*(?:password|passwd|pwd|secret|token|api[_-]?key)["']?(?:\s*[:=]\s*["']|\s*>))(?P<value>[^"'<\s]{6,})(?P<end>["'<])"#,
    )
    .expect("pattern is tested")
});

/// `password = value` in settings files, where quotes are not needed.
static UNQUOTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?im)(?P<start>^\s*[\w.-]*(?:password|passwd|pwd|secret|token|api[_-]?key)\s*[:=][ \t]*)(?P<value>[^"'\s#]{6,})(?P<end>)"#,
    )
    .expect("pattern is tested")
});

pub fn find(file: &File) -> Vec<Match> {
    // Translations and data tables only hold texts about passwords.
    let kind = extension(&file.path);
    if matches!(kind.as_str(), "po" | "pot" | "csv" | "md" | "rst" | "svg") {
        return Vec::new();
    }
    let Ok(content) = std::str::from_utf8(&file.content) else {
        return Vec::new();
    };
    let is_settings = matches!(
        kind.as_str(),
        "env" | "ini" | "conf" | "cfg" | "yml" | "yaml" | "properties"
    ) || file.path.file_name().is_some_and(|name| name == ".env");
    let unquoted = is_settings.then(|| UNQUOTED.captures_iter(content));
    QUOTED
        .captures_iter(content)
        .chain(unquoted.into_iter().flatten())
        .filter(|found| looks_real(&found["value"]))
        .map(|found| {
            let start = found.name("value").expect("always in a match").start();
            Match::new(RULE, line_at(content.as_bytes(), start))
        })
        .collect()
}

/// Hides every value behind a password-like name, real or not, and all known
/// secrets.
pub fn mask(line: &str) -> String {
    if line.contains("PRIVATE KEY") {
        return MASK.to_owned();
    }
    let hide = |found: &Captures| format!("{}{MASK}{}", &found["start"], &found["end"]);
    let line = QUOTED.replace_all(line, hide);
    secrets::redact(&UNQUOTED.replace_all(&line, hide))
}

/// Leaves out names (`access_token`), placeholders and values filled in later.
fn looks_real(value: &str) -> bool {
    let lower = value.to_lowercase();
    let is_name = value
        .chars()
        .all(|c| c.is_alphabetic() || "_-./:".contains(c));
    let is_filled_in = value.contains(['{', '$', '%', '(', '[', '*']);
    let is_placeholder = ["example", "xxxx", "your", "change", "dummy", "test"]
        .iter()
        .any(|word| lower.contains(word));
    !is_name && !is_filled_in && !is_placeholder
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;
    use super::*;

    #[test]
    fn values_that_look_like_a_password_match() {
        for (path, content) in [
            ("a.py", "DB_PASSWORD = 'hunter2-prod'\n"),
            ("a.py", "x = {'api_key': \"8f3k2j9d\"}\n"),
            ("a.js", "const secret = 'q7Zk2Vw9';\n"),
            ("a.xml", "<field name=\"smtp_password\">hunter2</field>\n"),
            ("odoo.conf", "admin_passwd = hunter2\n"),
            (".env", "API_TOKEN=q7Zk2Vw9\n"),
        ] {
            let expected = ["1 security/hardcoded-password"];
            assert_eq!(found(path, content), expected, "{content}");
        }
    }

    #[test]
    fn names_and_placeholders_do_not() {
        for (path, content) in [
            ("a.py", "token = 'access_token'\n"),
            ("a.py", "password = 'change-me-1'\n"),
            ("a.py", "password = get_password('main1')\n"),
            ("a.py", "token = f'{prefix}-1'\n"),
            ("a.xml", "<field name=\"password\" type=\"char\"/>\n"),
            ("odoo.conf", "admin_passwd = $ADMIN1\n"),
        ] {
            assert!(found(path, content).is_empty(), "{content}");
        }
    }

    #[test]
    fn values_are_masked() {
        for line in [
            "PASSWORD = 'hunter2-prod'",
            "PASSWORD='test-hunter2'; b(password=\"hunter2\")",
            "password = hunter2",
            "<field name=\"password\">hunter2</field>",
            "k = '-----BEGIN PRIVATE KEY-----hunter2'",
        ] {
            let masked = mask(line);
            assert!(masked.contains(MASK), "{masked}");
            assert!(!masked.contains("hunter2"), "{masked}");
        }
        assert_eq!(
            mask("record.sudo().write(vals)"),
            "record.sudo().write(vals)"
        );
    }
}
