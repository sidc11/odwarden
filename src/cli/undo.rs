use std::fmt::Write;
use std::io::{BufRead, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};

use crate::git::Repo;
use crate::report::printable;
use crate::restore::{Changes, Point};

use super::print;

/// More files than this are only counted.
const SHOWN: usize = 30;

#[derive(clap::Args)]
pub struct Args {
    /// Which restore point; 1 is the newest. `--list` shows all
    #[arg(default_value_t = 1)]
    number: usize,
    /// Show the restore points and change nothing
    #[arg(long, conflicts_with_all = ["number", "yes"])]
    list: bool,
    /// Do not ask
    #[arg(long)]
    yes: bool,
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let mut points = Point::list(&repo)?;
    if args.list {
        print(&list(&points))?;
        return Ok(ExitCode::SUCCESS);
    }
    if points.is_empty() {
        bail!("there is no restore point; `odwarden fix` saves one before it starts");
    }
    if args.number == 0 || args.number > points.len() {
        bail!("there is no restore point {}; see --list", args.number);
    }
    let point = points.remove(args.number - 1);
    point.check_head(&repo)?;
    let changes = point.changes(&repo)?;
    if changes.is_empty() {
        print(&format!(
            "Nothing has changed since this was saved ({}).\n",
            describe(&point)
        ))?;
        return Ok(ExitCode::SUCCESS);
    }
    print(&format!(
        "Go back to: {}\n{}",
        describe(&point),
        what_happens(&changes)
    ))?;
    if !args.yes {
        if !std::io::stdin().is_terminal() {
            bail!("nothing was changed; use --yes to agree without a terminal");
        }
        print("Continue? [y/N] ")?;
        let mut answer = String::new();
        std::io::stdin().lock().read_line(&mut answer)?;
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            print("Nothing was changed.\n")?;
            return Ok(ExitCode::from(1));
        }
    }
    // What is there now can be wanted back too.
    Point::save(&repo, "before `odwarden undo`")?;
    point.restore(&repo, &changes).context(
        "not everything was restored; `odwarden undo` goes back to how it was before this command",
    )?;
    Point::clean_up(&repo)?;
    let rest = point.changes(&repo)?;
    if !rest.is_empty() {
        print(&format!(
            "Restored, but these are still different:\n{}",
            files("", rest.files())
        ))?;
        return Ok(ExitCode::from(1));
    }
    print("Restored. Run `odwarden undo` again to take this back.\n")?;
    Ok(ExitCode::SUCCESS)
}

fn list(points: &[Point]) -> String {
    if points.is_empty() {
        return "There are no restore points.\n".to_owned();
    }
    let mut out = String::new();
    for (number, point) in (1..).zip(points) {
        let _ = writeln!(out, "{number}  {}", describe(point));
    }
    out
}

fn describe(point: &Point) -> String {
    let ago = match point.minutes_ago() {
        0 => "just now".to_owned(),
        1 => "1 minute ago".to_owned(),
        minutes @ 2..120 => format!("{minutes} minutes ago"),
        minutes @ 120..2880 => format!("{} hours ago", minutes / 60),
        minutes => format!("{} days ago", minutes / 1440),
    };
    format!("{}, {ago}", point.label())
}

fn what_happens(changes: &Changes) -> String {
    let mut out = files("restore", changes.changed()) + &files("delete ", changes.new.iter());
    if changes.is_index_changed {
        out.push_str("  restore what is staged\n");
    }
    out
}

pub fn files<'a>(action: &str, paths: impl Iterator<Item = &'a PathBuf>) -> String {
    let paths: Vec<_> = paths.collect();
    let mut out = String::new();
    for path in paths.iter().take(SHOWN) {
        let _ = writeln!(out, "  {action} {}", printable(&path.to_string_lossy()));
    }
    if paths.len() > SHOWN {
        let _ = writeln!(out, "  {action} {} more files", paths.len() - SHOWN);
    }
    out
}
