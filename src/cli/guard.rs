use std::ffi::OsString;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::git::snapshot::Scope;
use crate::git::trial::Trial;
use crate::guard::{Add, Decision, decide};

use super::scan::{Options, scan};
use super::{print, with_large_stack};

/// Claude Code shows about 10,000 characters.
const MAX_REASON: usize = 8000;

/// Runs before every command of Claude Code. Exit code 2 would stop the command,
/// so an error of the guard itself gives 1: the command runs, and the user sees
/// the error. The commit hook still checks everything.
pub fn run() -> ExitCode {
    let done = with_large_stack(|| {
        let mut input = String::new();
        std::io::stdin().read_to_string(&mut input)?;
        let input: Value = serde_json::from_str(&input).context("the input is not JSON")?;
        answer(&input)
    });
    match done.and_then(|result| result) {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(reason)) => {
            let answer = json!({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }});
            match print(&format!("{answer}\n")) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::from(2),
            }
        }
        Err(error) => {
            let text = crate::checks::secrets::redact(&format!("{error:#}"));
            eprintln!("OdWarden could not check this command: {text}");
            ExitCode::from(1)
        }
    }
}

/// Why the command must not run, or `None`.
fn answer(input: &Value) -> Result<Option<String>> {
    if input["tool_name"] != "Bash" {
        return Ok(None);
    }
    let command = input["tool_input"]["command"].as_str().unwrap_or_default();
    let folder = input["cwd"]
        .as_str()
        .map_or_else(|| ".".into(), PathBuf::from);
    match decide(command, &folder) {
        Decision::Allow => Ok(None),
        Decision::Stop(reason) => Ok(Some(format!("OdWarden: {reason}"))),
        Decision::Check(adds) => {
            for add in adds {
                if let Some(reason) = check(&add)? {
                    return Ok(Some(reason));
                }
            }
            Ok(None)
        }
    }
}

fn check(add: &Add) -> Result<Option<String>> {
    let files: Vec<OsString> = add.files.iter().map(Into::into).collect();
    // When this fails, the real command fails too, and Git says why.
    let Ok(trial) = Trial::add(&add.folder, &add.options, &files) else {
        return Ok(None);
    };
    let options = Options {
        name: "add",
        only: Some(trial.files.clone()),
        local: true,
        record: false,
        ..Options::new(Scope::Staged)
    };
    let done = scan(trial.repo.clone(), options)?;
    if !done.report.blocked {
        return Ok(None);
    }
    let mut reason = format!(
        "OdWarden stopped this command, so nothing was staged.\n\n{}",
        done.report.fix_list()
    );
    if reason.len() > MAX_REASON {
        reason.truncate(reason.floor_char_boundary(MAX_REASON));
        reason.push_str("\n... and more. `odwarden check --local --working` shows all.\n");
    }
    reason.push_str(if add.is_guess {
        "\nThe command does not name the files, so all changes were checked. Write the names of the \
         files in the command to stage only those.\n"
    } else {
        "\nIf this command also repairs the files, run `git add` afterwards as a separate command.\n"
    });
    Ok(Some(reason))
}
