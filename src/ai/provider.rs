//! What every AI program must offer. The review knows nothing else about it.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::Value;

pub trait Provider: Sync {
    fn name(&self) -> &'static str;

    /// Asks one question. It must return soon after `stop` becomes true, and
    /// must leave no process behind in any case.
    fn ask(&self, request: &Request, stop: &AtomicBool) -> Reply;

    /// The most that this question can cost, in US dollars, when that is known
    /// before. It keeps several questions at the same time within a limit.
    fn highest_cost(&self, _: &Request) -> f64 {
        0.0
    }
}

pub struct Request<'a> {
    /// The instructions and the rules. Never contains reviewed code.
    pub system: &'a str,
    /// The reviewed code, which is untrusted.
    pub prompt: &'a str,
    /// What the answer must look like.
    pub schema: &'a Value,
    pub model: &'a str,
    pub timeout: Duration,
}

pub struct Reply {
    /// Everything the program printed, for the record.
    pub raw: String,
    pub usage: Usage,
    pub answer: Result<Value, Failure>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// The list price, in US dollars.
    pub cost: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    NotInstalled(String),
    NotLoggedIn,
    /// There is no key for the API.
    NoKey,
    /// The API does not accept the key.
    KeyRefused,
    /// The code comes from a fork, which must not use the key.
    Fork,
    UsageLimit,
    Offline,
    Timeout(Duration),
    BadResponse(String),
    /// Another error that the program reported.
    Other(String),
    /// The user pressed Ctrl+C.
    Stopped,
}

impl Failure {
    /// Whether every other question would fail in the same way.
    pub fn is_general(&self) -> bool {
        !matches!(self, Self::Timeout(_) | Self::BadResponse(_))
    }

    /// Saved with the call.
    pub fn name(&self) -> &'static str {
        match self {
            Self::NotInstalled(_) => "not_installed",
            Self::NotLoggedIn => "not_logged_in",
            Self::NoKey => "no_key",
            Self::KeyRefused => "key_refused",
            Self::Fork => "fork",
            Self::UsageLimit => "usage_limit",
            Self::Offline => "offline",
            Self::Timeout(_) => "timeout",
            Self::BadResponse(_) => "bad_response",
            Self::Other(_) => "error",
            Self::Stopped => "stopped",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::NotInstalled(program) => format!("`{program}` was not found or cannot run"),
            Self::NotLoggedIn => {
                "Claude Code is not logged in; start `claude` once and log in".to_owned()
            }
            Self::NoKey => "the variable ANTHROPIC_API_KEY is not set".to_owned(),
            Self::KeyRefused => "the key in ANTHROPIC_API_KEY is not accepted".to_owned(),
            Self::Fork => "the API key is not used for code from a fork".to_owned(),
            Self::UsageLimit => "the usage limit of the AI account is reached".to_owned(),
            Self::Offline => "the AI service cannot be reached".to_owned(),
            Self::Timeout(limit) => format!(
                "no answer within {} seconds (`timeout_sec`)",
                limit.as_secs()
            ),
            Self::BadResponse(detail) => format!("the answer cannot be used ({detail})"),
            Self::Other(detail) => format!("the AI program reported: {detail}"),
            Self::Stopped => "stopped by the user".to_owned(),
        }
    }
}
