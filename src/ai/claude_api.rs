//! The Claude API with a key, for CI, where nobody can log in to Claude Code.
//!
//! The request is sent by the program `curl`. The key is given to it on its
//! input, so that it is in no list of processes, no file and no message.

use std::fmt::Write;
use std::io::ErrorKind;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::process::{self, End};
use super::provider::{Failure, Provider, Reply, Request, Usage};
use crate::ci;

pub const KEY: &str = "ANTHROPIC_API_KEY";
/// Another address, only for tests. Not a setting: it would receive the key.
const ADDRESS: &str = "ODWARDEN_API_URL";
const DEFAULT_ADDRESS: &str = "https://api.anthropic.com";
const API_VERSION: &str = "2026-10-21";
const MAX_OUTPUT: u32 = 16_000;
/// Waiting time before another attempt, when the service is busy.
const PAUSES: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(6)];
const MAX_DETAIL: usize = 300;

/// List prices in US dollars per million tokens: input, output, read from cache.
const PRICES: [(&str, f64, f64, f64); 14] = [
    ("claude-sonnet-5-6", 2.0, 10.0, 0.1),
    ("claude-sonnet-5-5", 2.0, 10.0, 0.1),
    ("claude-sonnet-5", 2.0, 10.0, 0.2),
    ("claude-sonnet-4-6", 3.0, 15.0, 0.3),
    ("claude-opus-5-6", 4.0, 20.0, 0.2),
    ("claude-opus-5-5", 4.0, 20.0, 0.2),
    ("claude-opus-5", 5.0, 25.0, 0.5),
    ("claude-opus-4-8", 5.0, 25.0, 0.5),
    ("claude-opus-4-7", 5.0, 25.0, 0.5),
    ("claude-opus-4-6", 5.0, 25.0, 0.5),
    ("claude-haiku-5-5", 0.1, 0.5, 0.01),
    ("claude-fable-5-2", 8.0, 40.0, 0.2),
    ("claude-fable-5-1", 10.0, 50.0, 0.25),
    ("claude-fable-5", 10.0, 50.0, 1.0),
];

/// The short names mean the same as in Claude Code: the newest model.
fn full_name(model: &str) -> &str {
    match model {
        "sonnet" => "claude-sonnet-5-6",
        "opus" => "claude-opus-5-6",
        "haiku" => "claude-haiku-5-5",
        "fable" => "claude-fable-5-2",
        other => other,
    }
}

struct Price {
    input: f64,
    output: f64,
    cache_read: f64,
}

impl Price {
    fn of(model: &str) -> Option<Self> {
        let name = full_name(model);
        let (_, input, output, cache_read) = PRICES.into_iter().find(|price| price.0 == name)?;
        Some(Self {
            input: input / 1e6,
            output: output / 1e6,
            cache_read: cache_read / 1e6,
        })
    }

    #[allow(clippy::cast_precision_loss)] // Nobody pays for that many tokens.
    fn cost(&self, usage: &Usage) -> f64 {
        // Text that is written to the cache costs a quarter more.
        self.input.mul_add(
            (usage.cache_write as f64).mul_add(1.25, usage.input as f64),
            self.output * usage.output as f64,
        ) + self.cache_read * usage.cache_read as f64
    }
}

pub struct ClaudeApi {
    key: Result<String, Failure>,
    address: String,
    /// The requests are too large for a command line.
    folder: TempDir,
    asked: AtomicUsize,
}

impl ClaudeApi {
    pub fn new() -> Result<Self> {
        let address = std::env::var(ADDRESS).unwrap_or_else(|_| DEFAULT_ADDRESS.to_owned());
        Ok(Self {
            key: key(),
            address,
            folder: tempfile::Builder::new().prefix("odwarden-").tempdir()?,
            asked: AtomicUsize::new(0),
        })
    }

    fn try_ask(&self, request: &Request, stop: &AtomicBool) -> Result<Reply, Failure> {
        let key = self.key.as_ref().map_err(Clone::clone)?;
        let Some(price) = Price::of(request.model) else {
            return Err(Failure::Other(format!(
                "the price of the model `{}` is not known, so `max_cost_usd` cannot be kept. Use \
                 one of: {}",
                request.model,
                PRICES.map(|price| price.0).join(", ")
            )));
        };
        let number = self.asked.fetch_add(1, Ordering::Relaxed);
        let file = self.folder.path().join(format!("request-{number}.json"));
        std::fs::write(&file, body(request).to_string())
            .map_err(|error| Failure::Other(error.to_string()))?;
        let settings = settings(&self.address, key, &file.to_string_lossy())?;
        let start = Instant::now();
        let mut pauses = PAUSES.into_iter();
        loop {
            let left = request.timeout.saturating_sub(start.elapsed());
            let (raw, result) = send(&settings, left, stop);
            let is_busy = matches!(&result, Ok((status, _)) if matches!(status, 429 | 500..=599));
            if is_busy
                && let Some(pause) = pauses.next()
                && start.elapsed() + pause < request.timeout
                && wait(pause, stop)
            {
                continue;
            }
            let (status, value) = match result {
                Ok(found) => found,
                Err(Failure::Timeout(_)) => {
                    return Ok(failed(raw, Failure::Timeout(request.timeout)));
                }
                Err(failure) => return Ok(failed(raw, failure)),
            };
            let mut usage = usage(&value);
            usage.cost = price.cost(&usage);
            return Ok(Reply {
                raw,
                usage,
                answer: answer(status, &value),
            });
        }
    }
}

fn failed(raw: String, failure: Failure) -> Reply {
    Reply {
        raw,
        usage: Usage::default(),
        answer: Err(failure),
    }
}

fn key() -> Result<String, Failure> {
    if ci::is_from_fork() {
        return Err(Failure::Fork);
    }
    let key = std::env::var(KEY).unwrap_or_default();
    let key = key.trim();
    if key.is_empty() {
        return Err(Failure::NoKey);
    }
    // Anything else could change the settings of `curl`.
    let is_plain = key
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte));
    if is_plain {
        Ok(key.to_owned())
    } else {
        Err(Failure::KeyRefused)
    }
}

impl Provider for ClaudeApi {
    fn name(&self) -> &'static str {
        "claude-api"
    }

    fn ask(&self, request: &Request, stop: &AtomicBool) -> Reply {
        self.try_ask(request, stop)
            .unwrap_or_else(|failure| failed(String::new(), failure))
    }

    #[allow(clippy::cast_precision_loss)]
    fn highest_cost(&self, request: &Request) -> f64 {
        // One token has about four letters of English, and more than two of code.
        let input = (request.system.len() + request.prompt.len()) as f64 / 2.0;
        Price::of(request.model).map_or(0.0, |price| {
            price
                .input
                .mul_add(input, price.output * f64::from(MAX_OUTPUT))
        })
    }
}

fn body(request: &Request) -> Value {
    json!({
        "model": full_name(request.model),
        "max_tokens": MAX_OUTPUT,
        "thinking": {"type": "adaptive"},
        "system": request.system,
        "messages": [{"role": "user", "content": request.prompt}],
        "output_config": {
            "effort": "medium",
            "format": {"type": "json_schema", "schema": request.schema},
        },
    })
}

/// The settings for `curl`, which it reads from its input.
fn settings(address: &str, key: &str, file: &str) -> Result<String, Failure> {
    let is_local = ["http://127.0.0.1:", "http://localhost:"]
        .iter()
        .any(|start| address.starts_with(start));
    let is_clean = !address.contains(['"', '\\', '\n', '\r', '@']);
    if !is_clean || !(is_local || address.starts_with("https://")) {
        return Err(Failure::Other(format!(
            "{ADDRESS} must start with https://, because the key is sent there"
        )));
    }
    let quote = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
    let mut out = String::new();
    let _ = writeln!(out, "url = \"{address}/v1/messages\"");
    let _ = writeln!(out, "header = \"x-api-key: {key}\"");
    let _ = writeln!(out, "header = \"anthropic-version: {API_VERSION}\"");
    let _ = writeln!(out, "header = \"content-type: application/json\"");
    // Without it, `curl` waits for a permission to send a large text.
    let _ = writeln!(out, "header = \"expect:\"");
    let _ = writeln!(out, "data-binary = \"@{}\"", quote(file));
    let protocol = if is_local { "http" } else { "https" };
    let _ = writeln!(out, "proto = \"={protocol}\"");
    out.push_str("silent\nshow-error\nwrite-out = \"\\n%{http_code}\"\n");
    Ok(out)
}

/// Sends the request once. Returns the text, and the status with the answer.
fn send(
    settings: &str,
    timeout: Duration,
    stop: &AtomicBool,
) -> (String, Result<(u64, Value), Failure>) {
    let mut command = Command::new("curl");
    // The first option: the settings of the user do not count.
    command.args(["--disable", "--config", "-"]).env_remove(KEY);
    let done = process::run(&mut command, settings, timeout, stop);
    let (text, status) = done.stdout.rsplit_once('\n').unwrap_or(("", ""));
    let result = match done.end {
        End::Failed(ErrorKind::NotFound | ErrorKind::PermissionDenied) => {
            Err(Failure::NotInstalled("curl".to_owned()))
        }
        End::Failed(_) => Err(Failure::Other(shorten(&done.stderr))),
        End::Stopped => Err(Failure::Stopped),
        End::Timeout => Err(Failure::Timeout(timeout)),
        End::Exited(false) => Err(Failure::Offline),
        End::Exited(true) => match (status.parse(), serde_json::from_str(text)) {
            (Ok(status), Ok(value)) => Ok((status, value)),
            // A proxy or a busy service can answer with a page.
            (Ok(status), Err(_)) => Ok((status, Value::Null)),
            _ => Err(Failure::BadResponse("it is not the expected JSON".into())),
        },
    };
    let mut raw = text.to_owned();
    if !done.stderr.is_empty() {
        let _ = write!(raw, "\n[error output]\n{}", done.stderr);
    }
    (raw, result)
}

/// Returns `false` when the user stopped it.
fn wait(time: Duration, stop: &AtomicBool) -> bool {
    let start = Instant::now();
    while start.elapsed() < time {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

fn usage(value: &Value) -> Usage {
    let count = |name: &str| value["usage"][name].as_u64().unwrap_or_default();
    Usage {
        input: count("input_tokens"),
        output: count("output_tokens"),
        cache_read: count("cache_read_input_tokens"),
        cache_write: count("cache_creation_input_tokens"),
        cost: 0.0,
    }
}

fn answer(status: u64, value: &Value) -> Result<Value, Failure> {
    if status != 200 {
        let detail = value["error"]["message"].as_str().unwrap_or("no details");
        return Err(match status {
            401 => Failure::KeyRefused,
            402 | 429 => Failure::UsageLimit,
            _ => Failure::Other(format!("error {status}: {}", shorten(detail))),
        });
    }
    let reason = value["stop_reason"].as_str().unwrap_or_default();
    if reason != "end_turn" {
        return Err(Failure::BadResponse(match reason {
            "max_tokens" => "it is too long".to_owned(),
            "refusal" => "the AI refused to answer".to_owned(),
            other => format!("it stopped with `{}`", shorten(other)),
        }));
    }
    let parts = value["content"].as_array().into_iter().flatten();
    let text: String = parts
        .filter(|part| part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
        .collect();
    serde_json::from_str(&text)
        .map_err(|_| Failure::BadResponse("it is not the expected JSON".to_owned()))
}

fn shorten(text: &str) -> String {
    text.trim().chars().take(MAX_DETAIL).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_and_errors_are_recognized() {
        let good = json!({"stop_reason": "end_turn", "content": [
            {"type": "thinking", "thinking": ""},
            {"type": "text", "text": "{\"findings\":[]}"}
        ]});
        assert_eq!(answer(200, &good), Ok(json!({"findings": []})));
        for reason in ["max_tokens", "refusal", "schema_enforcement_failed"] {
            let cut = json!({"stop_reason": reason, "content": good["content"]});
            assert!(matches!(answer(200, &cut), Err(Failure::BadResponse(_))));
        }
        assert_eq!(answer(401, &Value::Null), Err(Failure::KeyRefused));
        assert_eq!(answer(429, &Value::Null), Err(Failure::UsageLimit));
        let error = json!({"error": {"message": "model: unknown"}});
        assert_eq!(
            answer(404, &error),
            Err(Failure::Other("error 404: model: unknown".into()))
        );
    }

    #[test]
    fn the_price_counts_every_kind_of_token() {
        let usage = Usage {
            input: 1_000_000,
            output: 100_000,
            cache_read: 1_000_000,
            cache_write: 1_000_000,
            cost: 0.0,
        };
        let cost = Price::of("sonnet").unwrap().cost(&usage);
        assert!((cost - (2.0 + 1.0 + 0.1 + 2.5)).abs() < 1e-9, "{cost}");
        assert!(Price::of("gpt").is_none());
    }

    #[test]
    fn the_key_is_only_sent_over_a_safe_connection() {
        assert!(settings("https://api.anthropic.com", "k", "/f").is_ok());
        assert!(settings("http://127.0.0.1:80", "k", "/f").is_ok());
        for bad in [
            "http://example.com",
            "http://127.0.0.1:80@example.com",
            "file:///etc",
            "https://a\"\nx",
        ] {
            assert!(settings(bad, "k", "/f").is_err(), "{bad}");
        }
    }
}
