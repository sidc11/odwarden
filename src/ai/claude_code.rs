//! Claude Code as a program that answers one question. It gets no tools, none
//! of the user's settings and an empty folder to work in, so that text in the
//! reviewed code cannot make it do anything.
//!
//! Only for `odwarden check --deep` it can read and search, in a copy of the
//! project and nowhere else. It still cannot change or run anything.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::Result;
use serde_json::Value;
use tempfile::TempDir;

use super::process::{self, End};
use super::provider::{Failure, Provider, Reply, Request, Usage};

/// Set by a Claude Code session for the programs it starts. The review is not
/// part of that session.
const SESSION_VARIABLES: [&str; 8] = [
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
];
const RETRIES: &str = "CLAUDE_CODE_MAX_RETRIES";
/// Options without which a review is not possible or not safe.
const NEEDED: [&str; 4] = [
    "--tools",
    "--json-schema",
    "--setting-sources",
    "--strict-mcp-config",
];
const STATE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_DETAIL: usize = 300;
/// The name of the folder with the copy of the project.
const PROJECT: &str = "project";
/// What it may use for a deep review.
const READ_ONLY: &str = "Read,Grep,Glob";
/// Reading other files takes more time than one answer.
const DEEP_TIME: u32 = 5;

pub struct ClaudeCode {
    program: PathBuf,
    folder: TempDir,
    asked: AtomicUsize,
    /// The copy of the project is in the folder `project`.
    is_deep: bool,
}

impl ClaudeCode {
    pub fn new(program: PathBuf) -> Result<Self> {
        let folder = tempfile::Builder::new().prefix("odwarden-").tempdir()?;
        std::fs::create_dir(folder.path().join("empty"))?;
        Ok(Self {
            program,
            folder,
            asked: AtomicUsize::new(0),
            is_deep: false,
        })
    }

    /// For a deep review. `copy` writes the project into the given folder.
    pub fn deep(
        program: PathBuf,
        copy: impl FnOnce(&Path) -> Result<String>,
    ) -> Result<(Self, String)> {
        let mut provider = Self::new(program)?;
        let project = provider.folder.path().join(PROJECT);
        std::fs::create_dir(&project)?;
        let content = copy(&project)?;
        provider.is_deep = true;
        Ok((provider, content))
    }

    fn command(&self, request: &Request) -> std::io::Result<Command> {
        // A file, because a command line is limited in size.
        let number = self.asked.fetch_add(1, Ordering::Relaxed);
        let rules = self.folder.path().join(format!("rules-{number}.md"));
        std::fs::write(&rules, request.system)?;
        let mut command = Command::new(&self.program);
        let (folder, tools) = if self.is_deep {
            (PROJECT, READ_ONLY)
        } else {
            ("empty", "")
        };
        command
            .current_dir(self.folder.path().join(folder))
            .args(["-p", "--tools", tools, "--strict-mcp-config"])
            .args(["--setting-sources", "", "--disable-slash-commands"])
            .args(["--no-session-persistence", "--output-format", "json"])
            .args(["--model", request.model])
            .arg("--system-prompt-file")
            .arg(rules)
            .args(["--json-schema", &request.schema.to_string()]);
        clean(&mut command);
        if self.is_deep {
            // Whatever needs a permission is refused, such as files elsewhere.
            command.args(["--permission-mode", "manual"]);
        }
        // By default it keeps trying for minutes when there is no connection.
        if std::env::var_os(RETRIES).is_none() {
            command.env(RETRIES, "2");
        }
        Ok(command)
    }
}

/// Removes what belongs to another program that started this one.
fn clean(command: &mut Command) {
    for name in SESSION_VARIABLES {
        command.env_remove(name);
    }
    // Git sets these for a hook.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
}

/// What `odwarden doctor` tells about the program.
pub struct State {
    pub version: String,
    /// It has every option that the review needs.
    pub is_usable: bool,
    /// `None` when it did not say.
    pub logged_in: Option<bool>,
}

/// Asks the program about itself, which uses no tokens. `None`: it cannot run.
pub fn state(program: &Path) -> Option<State> {
    let ask = |args: &[&str]| {
        let mut command = Command::new(program);
        command.current_dir(std::env::temp_dir()).args(args);
        clean(&mut command);
        process::run(&mut command, "", STATE_TIMEOUT, &AtomicBool::new(false))
    };
    let (version, help, login) = std::thread::scope(|scope| {
        let help = scope.spawn(|| ask(&["--help"]));
        let login = scope.spawn(|| ask(&["auth", "status", "--json"]));
        (ask(&["--version"]), help.join(), login.join())
    });
    if version.end != End::Exited(true) {
        return None;
    }
    let help = help.map(|done| done.stdout).unwrap_or_default();
    // It reports a missing login with a failure, but still as JSON.
    let login = login.map(|done| done.stdout).unwrap_or_default();
    let login: Value = serde_json::from_str(&login).unwrap_or_default();
    Some(State {
        version: shorten(version.stdout.lines().next().unwrap_or_default()),
        is_usable: NEEDED.iter().all(|option| help.contains(option)),
        logged_in: login["loggedIn"].as_bool(),
    })
}

impl Provider for ClaudeCode {
    fn name(&self) -> &'static str {
        "claude-code"
    }

    fn ask(&self, request: &Request, stop: &AtomicBool) -> Reply {
        let mut command = match self.command(request) {
            Ok(command) => command,
            Err(error) => {
                return Reply {
                    raw: String::new(),
                    usage: Usage::default(),
                    answer: Err(Failure::Other(error.to_string())),
                };
            }
        };
        let timeout = request.timeout * if self.is_deep { DEEP_TIME } else { 1 };
        let done = process::run(&mut command, request.prompt, timeout, stop);
        let result = result(&done.stdout);
        let usage = result.as_ref().map(usage).unwrap_or_default();
        let answer = match done.end {
            End::Failed(ErrorKind::NotFound | ErrorKind::PermissionDenied) => Err(
                Failure::NotInstalled(self.program.to_string_lossy().into_owned()),
            ),
            End::Failed(_) => Err(Failure::Other(shorten(&done.stderr))),
            End::Stopped => Err(Failure::Stopped),
            End::Timeout => Err(Failure::Timeout(timeout)),
            End::Exited(success) => answer(result, success, &done.stderr),
        };
        let mut raw = done.stdout;
        if !done.stderr.is_empty() {
            raw = format!("{raw}\n[error output]\n{}", done.stderr);
        }
        Reply { raw, usage, answer }
    }
}

/// The last JSON object that is a result; warnings may be printed before it.
fn result(output: &str) -> Option<Value> {
    let is_result = |value: &Value| value["type"] == "result";
    serde_json::from_str(output)
        .ok()
        .into_iter()
        .chain(
            output
                .lines()
                .rev()
                .filter_map(|line| serde_json::from_str(line).ok()),
        )
        .find(is_result)
}

fn usage(result: &Value) -> Usage {
    let count = |name: &str| result["usage"][name].as_u64().unwrap_or_default();
    Usage {
        input: count("input_tokens"),
        output: count("output_tokens"),
        cache_read: count("cache_read_input_tokens"),
        cache_write: count("cache_creation_input_tokens"),
        cost: result["total_cost_usd"].as_f64().unwrap_or_default(),
    }
}

fn answer(result: Option<Value>, success: bool, stderr: &str) -> Result<Value, Failure> {
    let Some(mut result) = result else {
        return Err(if success {
            Failure::BadResponse("it is not the expected JSON".to_owned())
        } else {
            failure(None, "", &shorten(stderr))
        });
    };
    if success && result["is_error"] != true {
        return match result["structured_output"].take() {
            Value::Null => Err(Failure::BadResponse(
                "it has no list of findings".to_owned(),
            )),
            answer => Ok(answer),
        };
    }
    let text = result["result"].as_str();
    let text = text.or(result["subtype"].as_str()).unwrap_or(stderr);
    let kind = result["api_error"].as_str().unwrap_or_default();
    let status = result["api_error_status"].as_u64();
    Err(failure(status, kind, &shorten(text)))
}

/// Recognizes an error by its number or name, and by its text in versions of
/// Claude Code that do not report these.
fn failure(status: Option<u64>, kind: &str, text: &str) -> Failure {
    let lower = text.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if kind == "connection_failed" {
        Failure::Offline
    } else if kind == "no_credential" || matches!(status, Some(401 | 403)) {
        Failure::NotLoggedIn
    } else if status == Some(429) {
        Failure::UsageLimit
    } else if status.is_some() {
        Failure::Other(text.to_owned())
    } else if says(&["/login", "not logged in", "invalid api key"]) {
        Failure::NotLoggedIn
    } else if says(&["hit your", "usage limit", "rate limit", "limit reached"]) {
        Failure::UsageLimit
    } else if says(&[
        "econnrefused",
        "enotfound",
        "eai_again",
        "connection",
        "network",
    ]) {
        Failure::Offline
    } else if text.is_empty() {
        Failure::Other("an error without a message".to_owned())
    } else {
        Failure::Other(text.to_owned())
    }
}

fn shorten(text: &str) -> String {
    text.trim().chars().take(MAX_DETAIL).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(output: &str, success: bool, stderr: &str) -> Result<Value, Failure> {
        answer(result(output), success, stderr)
    }

    /// Shortened copies of what Claude Code 2.1.358 really prints.
    #[test]
    fn real_errors_are_recognized() {
        let error = |fields: &str| {
            let text =
                format!(r#"{{"type":"result","subtype":"success","is_error":true,{fields}}}"#);
            read(&text, false, "").unwrap_err()
        };
        assert_eq!(
            error(
                r#""api_error_status":null,"api_error":"no_credential","result":"Not logged in · Please run /login""#
            ),
            Failure::NotLoggedIn
        );
        assert_eq!(
            error(
                r#""api_error_status":null,"api_error":"connection_failed","result":"API Error: Connection refused (ECONNREFUSED)""#
            ),
            Failure::Offline
        );
        assert_eq!(
            error(r#""api_error_status":429,"result":"API Error: Request rejected (429)""#),
            Failure::UsageLimit
        );
        assert_eq!(
            error(r#""api_error_status":401,"result":"Invalid API key""#),
            Failure::NotLoggedIn
        );
        assert!(matches!(
            error(r#""api_error_status":404,"result":"There's an issue with the selected model""#),
            Failure::Other(text) if text.contains("model")
        ));
        // Older versions only have the text.
        assert_eq!(
            error(r#""result":"You've hit your session limit · resets 3pm""#),
            Failure::UsageLimit
        );
    }

    #[test]
    fn answers_that_cannot_be_used() {
        let bad = |output: &str| matches!(read(output, true, ""), Err(Failure::BadResponse(_)));
        assert!(bad(""));
        assert!(bad("Hello!"));
        assert!(bad("[1, 2]"));
        assert!(bad(
            r#"{"type":"result","result":"I cannot help with that"}"#
        ));
        assert_eq!(
            read("", false, "error: unknown option '--tools'\n"),
            Err(Failure::Other("error: unknown option '--tools'".to_owned()))
        );
    }

    #[test]
    fn a_good_answer_and_its_usage() {
        let output = concat!(
            "Warning: something\n",
            r#"{"type":"result","is_error":false,"total_cost_usd":0.25,"structured_output":{"findings":[]},"#,
            r#""usage":{"input_tokens":3,"output_tokens":4,"cache_read_input_tokens":5,"cache_creation_input_tokens":6}}"#,
            "\n"
        );
        assert_eq!(
            read(output, true, "").unwrap()["findings"],
            serde_json::json!([])
        );
        let expected = Usage {
            input: 3,
            output: 4,
            cache_read: 5,
            cache_write: 6,
            cost: 0.25,
        };
        assert_eq!(usage(&result(output).unwrap()), expected);
    }
}
