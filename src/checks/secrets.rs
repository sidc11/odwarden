//! Secrets with a published, unmistakable format. There is deliberately no
//! guessing from variable names or randomness, and identifiers that are public
//! by design (publishable keys, browser API keys) are not listed.

use std::sync::LazyLock;

use regex::bytes::{Regex, RegexSet};

use crate::finding::Finding;
use crate::git::snapshot::{File, lines};

use super::line_at;

const RULE: &str = "security/exposed-secret";
const FIX: &str = "Remove it from the code, read it from outside the repository (for example an \
                   environment variable or the server configuration), and revoke it if it was \
                   ever shared.";
pub const MASK: &str = "********";

struct Format {
    name: &'static str,
    /// Fixed start of the secret. It is public, so it may be shown.
    prefix: &'static str,
    pattern: &'static str,
}

const FORMATS: [Format; 17] = [
    format("GitHub token", "gh", r"gh[pousr]_[A-Za-z0-9]{36}"),
    format(
        "GitHub token",
        "github_pat_",
        r"github_pat_[A-Za-z0-9]{22}_[A-Za-z0-9]{59}",
    ),
    format(
        "GitLab access token",
        "glpat-",
        r"glpat-[A-Za-z0-9_-]{20,}(?:\.[a-z0-9.]+)?",
    ),
    format(
        "Slack token",
        "xox",
        r"xox[abeprs]-[0-9]{9,13}-[0-9]{9,13}-[A-Za-z0-9-]{20,}",
    ),
    format(
        "Slack webhook address",
        "https://hooks.slack.com/services/",
        r"https://hooks\.slack\.com/services/T[A-Z0-9]{8,12}/B[A-Z0-9]{8,12}/[A-Za-z0-9]{24}",
    ),
    format("Stripe live key", "sk_live_", r"sk_live_[A-Za-z0-9]{24,}"),
    format("Stripe live key", "rk_live_", r"rk_live_[A-Za-z0-9]{24,}"),
    format(
        "Google OAuth client secret",
        "GOCSPX-",
        r"GOCSPX-[A-Za-z0-9_-]{28}",
    ),
    format(
        "OpenAI API key",
        "sk-",
        r"sk-(?:[a-z]+-)?[A-Za-z0-9_-]{20,}T3BlbkFJ[A-Za-z0-9_-]{20,}",
    ),
    format(
        "Anthropic API key",
        "sk-ant-",
        r"sk-ant-[a-z]+[0-9]{2}-[A-Za-z0-9_-]{80,}",
    ),
    format("npm token", "npm_", r"npm_[A-Za-z0-9]{36}"),
    format(
        "PyPI token",
        "pypi-",
        r"pypi-AgEIcHlwaS5vcmc[A-Za-z0-9_-]{50,}",
    ),
    format(
        "SendGrid API key",
        "SG.",
        r"SG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}",
    ),
    format("Hugging Face token", "hf_", r"hf_[A-Za-z]{34}"),
    format("DigitalOcean token", "do", r"do[opr]_v1_[a-f0-9]{64}"),
    format(
        "Shopify access token",
        "shp",
        r"shp(?:at|ca|pa|ss)_[a-fA-F0-9]{32}",
    ),
    // The key id alone is not secret, so it counts only next to its secret.
    format("AWS access key", "AKIA", r"AKIA[A-Z2-7]{16}"),
];
const AWS: usize = FORMATS.len() - 1;

const fn format(name: &'static str, prefix: &'static str, pattern: &'static str) -> Format {
    Format {
        name,
        prefix,
        pattern,
    }
}

static REGEXES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    FORMATS
        .iter()
        .map(|format| compile(&format!(r"(?-u:\b){}", format.pattern)))
        .collect()
});

/// Finds in one pass which formats are worth a closer look.
static ANY: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new(REGEXES.iter().map(Regex::as_str)).expect("patterns are tested")
});

/// The header alone is common in code that builds or reads keys. The key itself
/// must follow, directly or as a string with `\n`, quotes and joins.
/// Password-protected keys do not match.
static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r#"-----BEGIN (?:(?:RSA|EC|DSA|OPENSSH) PRIVATE KEY|PRIVATE KEY|PGP PRIVATE KEY BLOCK)-----(?:\\[rn]|[\s"'+\\,])*[A-Za-z0-9+/]{40}"#,
    )
});

static AWS_SECRET: LazyLock<Regex> = LazyLock::new(|| compile(r"[A-Za-z0-9/+]+"));

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("patterns are tested")
}

pub fn check(file: &File) -> Vec<Finding> {
    let content = file.content.as_slice();
    let mut findings = Vec::new();
    let mut add = |line: u32, message: String| {
        findings.push(Finding::fact(RULE, &file.path, line, message, FIX));
    };

    for index in ANY.matches(content) {
        let mut last_line = 0;
        for found in REGEXES[index].find_iter(content) {
            let line = line_at(content, found.start());
            // One finding per line and format is enough to act on.
            if line == last_line || !is_complete(content, found.end()) || !is_real(found.as_bytes())
            {
                continue;
            }
            let format = &FORMATS[index];
            if index == AWS {
                let Some(secret) = aws_secret_near(content, line) else {
                    continue;
                };
                if !file.is_changed(line) && !file.is_changed(secret) {
                    continue;
                }
            } else if !file.is_changed(line) {
                continue;
            }
            last_line = line;
            add(
                line,
                format!("{} ({}{MASK}) in the code.", format.name, format.prefix),
            );
        }
    }
    for found in PRIVATE_KEY.find_iter(content) {
        let first = line_at(content, found.start());
        let last = line_at(content, found.end());
        if (first..=last).any(|line| file.is_changed(line)) {
            add(first, format!("Private key ({MASK}) in the code."));
        }
    }
    findings
}

/// Whether there is a secret anywhere in this content, changed or not.
pub fn is_in(content: &[u8]) -> bool {
    !check(&File::new("".into(), content.to_vec(), None)).is_empty()
}

/// Masks every known secret in text that is about to be shown.
pub fn redact(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for index in ANY.matches(text.as_bytes()) {
        let mask = format!("{}{MASK}", FORMATS[index].prefix);
        bytes = REGEXES[index]
            .replace_all(&bytes, regex::bytes::NoExpand(mask.as_bytes()))
            .into_owned();
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A longer word that merely starts like a secret is something else.
fn is_complete(content: &[u8], end: usize) -> bool {
    !content
        .get(end)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

/// Leaves out placeholders such as `ghp_xxxxxxxx` and `sk_live_1234567890...`.
fn is_real(secret: &[u8]) -> bool {
    let text = String::from_utf8_lossy(secret).to_lowercase();
    let mut different: Vec<u8> = text.bytes().collect();
    different.sort_unstable();
    different.dedup();
    let repeats = text
        .as_bytes()
        .windows(6)
        .any(|part| part.iter().all(|byte| *byte == part[0]));
    let placeholder = ["example", "123456789", "abcdefgh", "your", "placeholder"]
        .iter()
        .any(|word| text.contains(word));
    different.len() >= 10 && !repeats && !placeholder
}

/// Line of a 40-character AWS secret within five lines of the key id.
fn aws_secret_near(content: &[u8], id_line: u32) -> Option<u32> {
    (1u32..)
        .zip(lines(content))
        .skip_while(|(number, _)| number + 5 < id_line)
        .take_while(|(number, _)| *number <= id_line + 5)
        .find(|(_, line)| {
            AWS_SECRET.find_iter(line).any(|word| {
                let word = word.as_bytes();
                word.len() == 40
                    && word.iter().any(u8::is_ascii_lowercase)
                    && word.iter().any(u8::is_ascii_uppercase)
                    && word.iter().any(u8::is_ascii_digit)
                    && is_real(word)
            })
        })
        .map(|(number, _)| number)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Random-looking text. The samples are built here, so that this file
    /// itself holds nothing that looks like a secret.
    fn random(length: usize) -> String {
        "q7Zk2Vw9Xb4Tn8Rm3Lc6Hd5Js"
            .chars()
            .cycle()
            .take(length)
            .collect()
    }

    fn found(content: &str) -> Vec<(u32, String)> {
        let file = File::new("a.py".into(), content.into(), None);
        check(&file)
            .into_iter()
            .map(|finding| (finding.line, finding.message))
            .collect()
    }

    fn samples() -> Vec<String> {
        let hex: String = "4f9a1c7be2d8".chars().cycle().take(64).collect();
        let letters: String = "qZkVwXbTnRmLcHdJs".chars().cycle().take(34).collect();
        let join = "T3Blbk".to_owned() + "FJ";
        vec![
            format!("ghp_{}", random(36)),
            format!("github_pat_{}_{}", random(22), random(59)),
            format!("glpat-{}", random(20)),
            format!("xoxb-{}-{}-{}", "293847561029", "564738291045", random(24)),
            format!(
                "https://hooks.slack.com/services/T{}/B{}/{}",
                "02KD8SJ4L",
                "03MX7QP9Z",
                random(24)
            ),
            format!("sk_live_{}", random(24)),
            format!("rk_live_{}", random(99)),
            format!("GOCSPX-{}", random(28)),
            format!("sk-proj-{}{join}{}", random(20), random(20)),
            format!("sk-ant-api03-{}", random(95)),
            format!("npm_{}", random(36)),
            format!("pypi-AgEIcHlwaS5vcmc{}", random(60)),
            format!("SG.{}.{}", random(22), random(43)),
            format!("hf_{letters}"),
            format!("dop_v1_{hex}"),
            format!("shpat_{}", &hex[..32]),
        ]
    }

    #[test]
    fn every_format_is_found_and_masked() {
        for secret in samples() {
            let text = format!("x = 1\nkey = '{secret}'\n");
            let results = found(&text);
            assert_eq!(results.len(), 1, "{secret}");
            assert_eq!(results[0].0, 2);
            assert!(results[0].1.contains(MASK));
            let tail = &secret[secret.len() - 12..];
            assert!(!results[0].1.contains(tail), "{secret}");
            assert!(!redact(&text).contains(tail), "{secret}");
        }
    }

    #[test]
    fn placeholders_and_longer_words_are_ignored() {
        for text in [
            format!("ghp_{}", "x".repeat(36)),
            format!("ghp_{}", "abcdefghijklmnopqrstuvwxyz0123456789"),
            format!("ghp_{}", random(60)),
            format!("sk_test_{}", random(24)),
            format!("pk_live_{}", random(24)),
            "password = 'hunter2'".to_owned(),
        ] {
            assert!(found(&text).is_empty(), "{text}");
        }
    }

    #[test]
    fn private_keys_need_a_real_body() {
        let header = format!("-----BEGIN {} KEY-----", "RSA PRIVATE");
        let body = random(64);
        assert_eq!(found(&format!("\n{header}\n{body}\n"))[0].0, 2);
        assert_eq!(found(&format!("k = '{header}\\n{body}'")).len(), 1);
        assert_eq!(
            found(&format!("k = (\n '{header}\\n'\n '{body}')")).len(),
            1
        );
        assert!(found(&format!("if text.startswith('{header}'):")).is_empty());
        assert!(found(&format!("{header}\n...\n")).is_empty());
        let public = format!("-----BEGIN {} KEY-----\n{body}", "PUBLIC");
        assert!(found(&public).is_empty());
    }

    #[test]
    fn aws_key_id_counts_only_with_its_secret() {
        let id = format!("AKIA{}", "Q3ZV7KWXB4TNMRLC");
        assert!(found(&format!("id = '{id}'\n")).is_empty());
        let both = format!("id = '{id}'\nsecret = '{}'\n", random(40));
        assert_eq!(found(&both).len(), 1);
        let hash = "4f9a1c7be2d84f9a1c7be2d84f9a1c7be2d84f9a";
        assert!(found(&format!("id = '{id}'\ncommit = '{hash}'\n")).is_empty());
    }
}
