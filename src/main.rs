//! OdWarden: reviews Odoo code before it is committed.

mod agents;
mod ai;
mod checks;
mod ci;
mod cli;
mod config;
mod detect;
mod diff;
mod eval;
mod explain;
mod export;
mod files;
mod finding;
mod git;
mod guard;
mod index;
mod message;
mod policy;
mod report;
mod restore;
mod rules;
mod store;
mod summary;
mod web;

use std::process::ExitCode;

/// Exit code for "the tool itself failed", as opposed to "problems found".
const TOOL_ERROR: u8 = 2;

fn main() -> ExitCode {
    // A panic must not look like a normal result, so it becomes a tool error.
    match std::panic::catch_unwind(cli::run) {
        Ok(Ok(code)) => code,
        Ok(Err(error)) => {
            let text = checks::secrets::redact(&format!("{error:#}"));
            eprintln!("OdWarden error: {text}");
            ExitCode::from(TOOL_ERROR)
        }
        Err(_) => ExitCode::from(TOOL_ERROR),
    }
}
