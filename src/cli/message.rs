use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;
use std::process::{ExitCode, Stdio};

use anyhow::{Context, Result, bail};

use crate::git::Repo;
use crate::git::snapshot::{Scope, list_versions, staged_changes};
use crate::index::MANIFEST;
use crate::message::{problems, suggest};
use crate::report::printable;

use super::print;

/// Git writes the changes below this line with `commit --verbose`.
const SCISSORS: &str = " ------------------------ >8 ------------------------";

#[derive(clap::Subcommand)]
pub enum Action {
    /// Check a commit message in a file. The hook of `hook install --message` does this
    Check {
        /// The file with the message
        file: PathBuf,
    },
    /// Suggest a message for what is staged. It uses no AI and leaves the reason to you
    Suggest {
        /// What the commit does, or a message to bring into the right format
        #[arg(default_value = "")]
        text: String,
    },
}

pub fn run(action: &Action) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    match action {
        Action::Check { file } => {
            let text =
                std::fs::read(file).with_context(|| format!("cannot read {}", file.display()))?;
            let text = clean(&repo, &String::from_utf8_lossy(&text))?;
            let found = problems(&text);
            if found.is_empty() {
                return Ok(ExitCode::SUCCESS);
            }
            let mut out =
                "OdWarden: the commit message is not in the format of Odoo\n\n".to_owned();
            for problem in &found {
                out.push_str(&format!("- {}\n", printable(problem)));
            }
            let indented: String = suggestion(&repo, &text)?
                .lines()
                .map(|line| format!("  {}\n", printable(line)).replace("  \n", "\n"))
                .collect();
            out.push_str(&format!(
                "\nSuggestion:\n\n{indented}\nYour message is kept. To edit it and commit again:\n  \
                 git commit -e -F \"$(git rev-parse --git-path COMMIT_EDITMSG)\"\n"
            ));
            eprint!("{out}");
            Ok(ExitCode::from(1))
        }
        Action::Suggest { text } => {
            print(&suggestion(&repo, text)?)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn suggestion(repo: &Repo, text: &str) -> Result<String> {
    let modules: BTreeSet<String> = list_versions(repo, &Scope::Staged)?
        .into_iter()
        .filter(|file| file.path.file_name().is_some_and(|name| name == MANIFEST))
        .filter_map(|file| Some(file.path.parent()?.to_str()?.to_owned()))
        .collect();
    Ok(suggest(text, &staged_changes(repo)?, &modules))
}

/// The message as Git will save it: without comments and the changes below.
fn clean(repo: &Repo, text: &str) -> Result<String> {
    let end = text
        .split_inclusive('\n')
        .scan(0, |position, line| {
            let start = *position;
            *position += line.len();
            Some((start, line))
        })
        .find(|(_, line)| line.trim_end().ends_with(SCISSORS))
        .map_or(text.len(), |(start, _)| start);
    let mut child = repo
        .command()
        .args(["stripspace", "--strip-comments"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("cannot run git")?;
    let mut input = child.stdin.take().context("git has no input")?;
    // It answers only after the end of the input.
    input.write_all(&text.as_bytes()[..end])?;
    drop(input);
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!("git stripspace failed");
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
