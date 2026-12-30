//! Command line.

mod check;
mod hook;

use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

/// Checks Odoo code before it is committed, and reports only confirmed problems.
///
/// Exit codes: 0 = passed, 1 = blocked, 2 = OdWarden itself failed.
#[derive(Parser)]
#[command(name = "odwarden", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check code for problems
    Check(check::Args),
    /// Manage the Git hook that checks every commit
    #[command(subcommand)]
    Hook(hook::Action),
}

pub fn run() -> Result<ExitCode> {
    match Cli::parse().command {
        Command::Check(args) => check::run(args),
        Command::Hook(action) => hook::run(action),
    }
}
