//! `odwarden try`: installs a module in a new database and removes it again.

use std::fmt::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde_json::json;
use tempfile::TempDir;

use crate::ai::process::{self, End, Finished};
use crate::checks::secrets::redact;
use crate::config::{Config, FILE_NAME, absolute};
use crate::export;
use crate::files;
use crate::git::Repo;
use crate::git::snapshot::find_module;
use crate::index::MANIFEST;
use crate::report::printable;

use super::check::STOPPED;
use super::print;
use super::scan::{prepare_folder, stop_on_signals};

const SCRIPT: &str = include_str!("database.py");
const LOG: &str = ".odwarden/try.log";
/// For one question to PostgreSQL.
const DATABASE_TIME: Duration = Duration::from_secs(60);
/// Longer error texts are only in the log.
const MAX_LINES: usize = 8;
const MAX_ERRORS: usize = 10;

#[derive(clap::Args)]
pub struct Args {
    /// Name of a module in this repository
    module: String,
    /// First install the version of a commit, then update to the current files,
    /// as on a customer's server
    #[arg(long, value_name = "COMMIT", num_args = 0..=1, default_missing_value = "HEAD")]
    update: Option<String>,
    /// Also load the demo data
    #[arg(long)]
    demo: bool,
    /// The Python that has the libraries of Odoo
    #[arg(long, value_name = "FILE")]
    python: Option<PathBuf>,
    /// Settings of an Odoo server; only its connection to PostgreSQL is used
    #[arg(long, value_name = "FILE")]
    odoo_conf: Option<PathBuf>,
    /// Stop after this many seconds
    #[arg(long, value_name = "SECONDS", default_value_t = 1800)]
    timeout: u64,
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let (config, _) = Config::load(&repo.root)?;
    find_module(&repo, &args.module, &config.addons_paths)?;
    let Some(odoo) = config.odoo_folder(&repo.root) else {
        bail!("the Odoo source is not known. Set `odoo_path` in {FILE_NAME}");
    };
    if !odoo.join("odoo-bin").is_file() {
        bail!("{} has no `odoo-bin`", odoo.display());
    }
    let folders = config.module_folders(&repo.root);
    let temp = tempfile::Builder::new().prefix("odwarden-").tempdir()?;
    let old = temp.path().join("old");
    let old_folders: Vec<PathBuf> = folders
        .iter()
        .map(|folder| match folder.strip_prefix(&repo.root) {
            Ok(inner) => old.join(inner),
            Err(_) => folder.clone(),
        })
        .collect();
    if let Some(commit) = &args.update {
        export::commit(&repo, commit, &old)?;
        let is_there = |folder: &PathBuf| folder.join(&args.module).join(MANIFEST).is_file();
        if !old_folders.iter().any(is_there) {
            bail!("the module `{}` does not exist in `{commit}`", args.module);
        }
    }
    let conf = args.odoo_conf.as_ref().or(config.server.odoo_conf.as_ref());
    let connection = match conf {
        Some(file) => Connection::read(&absolute(&repo.root, file))?,
        None => Connection::default(),
    };
    let chosen = args.python.as_ref().or(config.server.python.as_ref());
    let python = chosen.map_or_else(|| find_python(&odoo), |path| program(&repo.root, path));

    let stop = Arc::new(AtomicBool::new(false));
    let finished = stop_on_signals(&stop);
    let start = Instant::now();
    let mut server = Server {
        database: Database::create(python, connection, &stop)?,
        odoo,
        temp,
        limit: Duration::from_secs(args.timeout),
        start,
        demo: args.demo,
        log: String::new(),
    };
    eprintln!(
        "Trying `{}` in the temporary database {} ...",
        args.module, server.database.name
    );
    let result = server.run(args, &folders, &old_folders, &stop);
    let removed = server.database.drop_now();
    let log = std::mem::take(&mut server.log);
    drop(server);
    finished.store(true, Ordering::Relaxed);

    prepare_folder(&repo.root)?;
    files::replace(&repo.root.join(LOG), log.as_bytes(), 0o600)?;
    let outcome = result?;
    let mut out = String::new();
    let code = match outcome {
        Outcome::Stopped => {
            let _ = writeln!(out, "Stopped.");
            ExitCode::from(STOPPED)
        }
        Outcome::Good(tests) => {
            let _ = writeln!(
                out,
                "OK: `{}` works, {tests}, {} s",
                args.module,
                start.elapsed().as_secs()
            );
            ExitCode::SUCCESS
        }
        Outcome::Bad(errors) => {
            let _ = writeln!(out, "FAILED: `{}`\n", args.module);
            for error in errors.iter().take(MAX_ERRORS) {
                let mut lines = error.lines();
                let _ = writeln!(out, "- {}", shown(lines.next().unwrap_or_default()));
                for line in lines {
                    let _ = writeln!(out, "  {}", shown(line));
                }
            }
            if errors.len() > MAX_ERRORS {
                let _ = writeln!(out, "- and {} more", errors.len() - MAX_ERRORS);
            }
            let _ = writeln!(out, "\nThe full log: {LOG}");
            ExitCode::from(1)
        }
    };
    if removed.is_ok() {
        out.push_str("The temporary database is removed.\n");
    }
    print(&out)?;
    removed?;
    Ok(code)
}

fn shown(line: &str) -> String {
    printable(&redact(line))
}

enum Outcome {
    /// With the number of tests.
    Good(String),
    Bad(Vec<String>),
    Stopped,
}

struct Server {
    database: Database,
    odoo: PathBuf,
    temp: TempDir,
    limit: Duration,
    start: Instant,
    demo: bool,
    log: String,
}

impl Server {
    fn run(
        &mut self,
        args: &Args,
        folders: &[PathBuf],
        old_folders: &[PathBuf],
        stop: &AtomicBool,
    ) -> Result<Outcome> {
        if let Some(commit) = &args.update {
            let problems = self.start("-i", &args.module, old_folders, false, stop)?;
            if stop.load(Ordering::Relaxed) {
                return Ok(Outcome::Stopped);
            }
            if !problems.is_empty() {
                bail!(
                    "the version in `{commit}` cannot be installed, so the update cannot be \
                     tried: {}. The full log: {LOG}",
                    shown(problems[0].lines().next().unwrap_or_default())
                );
            }
        }
        let action = if args.update.is_some() { "-u" } else { "-i" };
        let problems = self.start(action, &args.module, folders, true, stop)?;
        Ok(if stop.load(Ordering::Relaxed) {
            Outcome::Stopped
        } else if problems.is_empty() {
            Outcome::Good(tests(&self.log))
        } else {
            Outcome::Bad(problems)
        })
    }

    /// Runs Odoo once. Returns what went wrong.
    fn start(
        &mut self,
        action: &str,
        module: &str,
        folders: &[PathBuf],
        with_tests: bool,
        stop: &AtomicBool,
    ) -> Result<Vec<String>> {
        let temp = self.temp.path();
        let conf = temp.join("odoo.conf");
        files::replace(&conf, self.database.connection.conf().as_bytes(), 0o600)?;
        let log = temp.join("odoo.log");
        std::fs::write(&log, "")?;
        let mut command = Command::new(&self.database.python);
        command
            .current_dir(temp)
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env_remove("ODOO_RC")
            .env_remove("PGHOST_REPLICA")
            .env_remove("PGPORT_REPLICA")
            .arg(self.odoo.join("odoo-bin"))
            .arg("-c")
            .arg(&conf)
            .args(["-d", &self.database.name, action, module])
            .arg(format!("--addons-path={}", addons_path(folders)?))
            .arg(format!("--data-dir={}", temp.join("data").display()))
            .arg(format!("--logfile={}", log.display()))
            .arg(format!("--http-port={}", free_port()?))
            .args(["--workers=0", "--max-cron-threads=0", "--stop-after-init"]);
        if self.demo {
            command.arg("--with-demo");
        }
        if with_tests {
            command.arg(format!("--test-tags=/{module}"));
        }
        let left = self.limit.saturating_sub(self.start.elapsed());
        let done = process::run(&mut command, "", left, stop);
        let text = std::fs::read(&log).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        self.log.push_str(&text);
        self.log.push_str(&done.stderr);
        let mut problems = errors(&text);
        match done.end {
            End::Stopped => return Ok(Vec::new()),
            End::Failed(_) => bail!("cannot start Odoo: {}", done.stderr),
            End::Timeout => problems.push(format!(
                "Odoo was stopped after {} seconds; `--timeout` changes that",
                self.limit.as_secs()
            )),
            // It stopped before it could write a log.
            End::Exited(false) if problems.is_empty() => problems.push(last_lines(&done.stderr)),
            End::Exited(_) => {}
        }
        if problems.is_empty() {
            // Odoo only warns about a module that it cannot find or install.
            let state = self.database.state(module, stop)?;
            if state != "installed" {
                problems.push(format!(
                    "Odoo did not install the module; its state is `{state}`"
                ));
            }
        }
        Ok(problems)
    }
}

/// A database that exists as long as this value.
struct Database {
    name: String,
    python: PathBuf,
    connection: Connection,
    is_there: bool,
}

impl Database {
    fn create(python: PathBuf, connection: Connection, stop: &AtomicBool) -> Result<Self> {
        let mut noise = [0; 8];
        getrandom::fill(&mut noise).context("no random numbers")?;
        let name = noise
            .iter()
            .fold("odwarden_test_".to_owned(), |name, byte| {
                name + &format!("{byte:02x}")
            });
        let mut database = Self {
            name,
            python,
            connection,
            // Also when it is stopped in the middle.
            is_there: true,
        };
        let done = database.ask("create", "", stop);
        if done.end == End::Exited(true) {
            return Ok(database);
        }
        let error = done.stderr.trim();
        // Then it belongs to somebody else.
        database.is_there =
            error != "exists" && done.end != End::Exited(false) || done.stdout.contains("created");
        match done.end {
            End::Stopped => bail!("stopped"),
            End::Failed(_) => bail!("cannot run {}: {error}", database.python.display()),
            _ if error == "no psycopg2" => bail!(
                "{} does not have the libraries of Odoo. Name the right Python with `--python`, or \
                 as `python` under `[try]` in your own settings",
                database.python.display()
            ),
            _ => bail!(
                "cannot create a temporary database: {}\nPostgreSQL must run, and its user must be \
                 allowed to create databases. `--odoo-conf` names a file with the connection",
                shown(&error.replace(['\n', '\t'], " "))
            ),
        }
    }

    fn state(&self, module: &str, stop: &AtomicBool) -> Result<String> {
        let done = self.ask("state", module, stop);
        if done.end != End::Exited(true) {
            bail!(
                "cannot read the temporary database: {}",
                shown(done.stderr.trim())
            );
        }
        Ok(done.stdout.trim().to_owned())
    }

    fn drop_now(&mut self) -> Result<()> {
        if !self.is_there {
            return Ok(());
        }
        // Not twice, when it fails.
        self.is_there = false;
        // Ctrl+C must not leave it behind.
        let done = self.ask("drop", "", &AtomicBool::new(false));
        if done.end != End::Exited(true) {
            bail!(
                "the temporary database {} could not be removed: {}\nRemove it with: dropdb {}",
                self.name,
                shown(done.stderr.trim()),
                self.name
            );
        }
        Ok(())
    }

    fn ask(&self, action: &str, module: &str, stop: &AtomicBool) -> Finished {
        let job = json!({
            "action": action,
            "name": self.name,
            "module": module,
            "system": self.connection.system.as_deref().unwrap_or("postgres"),
            "connection": self.connection.parameters(),
        });
        let mut command = Command::new(&self.python);
        // The current folder must not have files that Python loads by accident.
        command.args(["-c", SCRIPT]).current_dir("/");
        process::run(&mut command, &job.to_string(), DATABASE_TIME, stop)
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        if let Err(error) = self.drop_now() {
            eprintln!("OdWarden: {error}");
        }
    }
}

/// How to reach PostgreSQL. What is missing is decided by its own variables,
/// such as `PGHOST`, or is the local server.
#[derive(Default)]
struct Connection {
    /// Name in the settings of Odoo, name for PostgreSQL, and value.
    values: Vec<(&'static str, &'static str, String)>,
    system: Option<String>,
    bin_path: Option<String>,
}

impl Connection {
    /// Nothing else of the file is used: its database and folders are real.
    fn read(file: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(file)
            .with_context(|| format!("cannot read {}", file.display()))?;
        let value = |name: &str| {
            let mut lines = text.lines().filter_map(|line| line.split_once('='));
            let (_, value) = lines.find(|(key, _)| key.trim() == name)?;
            let value = value.trim();
            // Odoo writes this for "not set".
            (!value.is_empty() && !matches!(value, "False" | "None")).then(|| value.to_owned())
        };
        let names = [
            ("db_host", "host"),
            ("db_port", "port"),
            ("db_user", "user"),
            ("db_password", "password"),
            ("db_sslmode", "sslmode"),
        ];
        Ok(Self {
            values: names
                .into_iter()
                .filter_map(|(odoo, own)| Some((odoo, own, value(odoo)?)))
                .collect(),
            system: value("db_system"),
            bin_path: value("bin_path"),
        })
    }

    fn parameters(&self) -> serde_json::Map<String, serde_json::Value> {
        let values = self.values.iter();
        values
            .map(|(_, name, value)| ((*name).to_owned(), json!(value)))
            .collect()
    }

    /// Settings for Odoo. A password on the command line could be seen by others.
    fn conf(&self) -> String {
        let mut out = "[options]\n".to_owned();
        for (name, _, value) in &self.values {
            let _ = writeln!(out, "{name} = {value}");
        }
        for (name, value) in [("db_system", &self.system), ("bin_path", &self.bin_path)] {
            if let Some(value) = value {
                let _ = writeln!(out, "{name} = {value}");
            }
        }
        out
    }
}

/// A name without a folder is searched by the system. A link is kept, because
/// the `python` of a virtual environment is one.
fn program(root: &Path, path: &Path) -> PathBuf {
    if path.components().count() == 1 {
        return path.to_owned();
    }
    let Some(name) = path.file_name() else {
        return path.to_owned();
    };
    absolute(root, path.parent().unwrap_or(path)).join(name)
}

fn find_python(odoo: &Path) -> PathBuf {
    let active = std::env::var_os("VIRTUAL_ENV").map(PathBuf::from);
    let near = [Some(odoo), odoo.parent()].into_iter().flatten();
    let near = near.flat_map(|folder| ["venv", ".venv", "env"].map(|name| folder.join(name)));
    active
        .into_iter()
        .chain(near)
        .map(|folder| folder.join("bin/python"))
        .find(|python| python.is_file())
        .unwrap_or_else(|| "python3".into())
}

/// Odoo refuses folders without modules.
fn addons_path(folders: &[PathBuf]) -> Result<String> {
    let has_module = |folder: &&PathBuf| {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        entries
            .map(|entry| entry.path().join(MANIFEST))
            .any(|manifest| manifest.is_file())
    };
    let mut parts = Vec::new();
    for folder in folders.iter().filter(has_module) {
        match folder.to_str() {
            Some(text) if !text.contains(',') => parts.push(text),
            _ => bail!("Odoo cannot use the folder {}", folder.display()),
        }
    }
    Ok(parts.join(","))
}

/// The tests can open pages, and the usual port may be in use.
fn free_port() -> Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).context("no free port")?;
    Ok(listener.local_addr()?.port())
}

/// The errors in a log of Odoo, each one once and without the call stack.
fn errors(log: &str) -> Vec<String> {
    static START: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d,\d+ \d+ ([A-Z]+) \S+ \S+: (.*)$")
            .expect("pattern is tested")
    });
    let mut entries: Vec<(String, Vec<&str>)> = Vec::new();
    let mut is_error = false;
    for line in log.lines() {
        if let Some(parts) = START.captures(line) {
            is_error = matches!(&parts[1], "ERROR" | "CRITICAL");
            if is_error {
                entries.push((parts[2].trim().to_owned(), Vec::new()));
            }
        } else if is_error && let Some((_, rest)) = entries.last_mut() {
            rest.push(line);
        }
    }
    let mut found: Vec<String> = Vec::new();
    for (message, rest) in entries {
        let frame = rest.iter().rposition(|line| line.starts_with("  File \""));
        let cause = frame.map_or(rest.as_slice(), |frame| {
            // The lines of code below the last frame are indented too.
            let after = &rest[frame + 1..];
            let code = after.iter().take_while(|line| line.starts_with("    "));
            &after[code.count()..]
        });
        let lines = cause.iter().map(|line| line.trim_end());
        let lines: Vec<&str> = lines
            .filter(|line| !line.is_empty())
            .take(MAX_LINES)
            .collect();
        let text = if is_summary(&message) && !lines.is_empty() {
            lines.join("\n")
        } else {
            [vec![message.as_str()], lines].concat().join("\n")
        };
        if !found.contains(&text) {
            found.push(text);
        }
    }
    if !found.iter().all(|text| is_summary(text)) {
        found.retain(|text| !is_summary(text));
    }
    found
}

/// Messages that only say that there are other errors.
fn is_summary(text: &str) -> bool {
    let starts = [
        "Failed to load registry",
        "Failed to initialize database",
        "At least one test failed",
    ];
    starts.iter().any(|start| text.starts_with(start)) || text.contains(" error(s) of ")
}

fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let last = &lines[lines.len().saturating_sub(MAX_LINES)..];
    if last.is_empty() {
        "Odoo stopped without a message".to_owned()
    } else {
        format!("Odoo stopped:\n{}", last.join("\n"))
    }
}

fn tests(log: &str) -> String {
    static TOTAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"error\(s\) of (\d+) tests").expect("pattern is tested"));
    match TOTAL.captures_iter(log).last() {
        Some(total) if &total[1] == "1" => "1 test passed".to_owned(),
        Some(total) if &total[1] != "0" => format!("{} tests passed", &total[1]),
        _ => "it has no tests".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "\
2026-12-31 10:00:00,001 77 INFO odwarden_test_1 odoo.modules.loading: loading shop/views/a.xml
2026-12-31 10:00:00,002 77 ERROR odwarden_test_1 odoo.registry: Failed to load registry
Traceback (most recent call last):
  File \"/odoo/a.py\", line 1, in f
    run()
    ^^^^^
odoo.tools.convert.ParseError: while parsing /shop/views/a.xml:4
Field \"colour\" does not exist in model \"shop.order\"

2026-12-31 10:00:00,003 77 WARNING odwarden_test_1 odoo.x: careful
not an error
2026-12-31 10:00:00,004 77 ERROR odwarden_test_1 odoo.x: 1 failed, 0 error(s) of 3 tests when loading
2026-12-31 10:00:00,005 77 CRITICAL ? odoo.x: Failed to initialize database `x`.
";

    #[test]
    fn errors_are_shown_without_the_call_stack() {
        assert_eq!(
            errors(LOG),
            [
                "odoo.tools.convert.ParseError: while parsing /shop/views/a.xml:4\nField \
                 \"colour\" does not exist in model \"shop.order\""
            ]
        );
        assert_eq!(tests(LOG), "3 tests passed");
        assert_eq!(tests(""), "it has no tests");
    }

    #[test]
    fn only_the_connection_is_read_from_the_settings_of_odoo() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("odoo.conf");
        let text = "[options]\ndb_name = real\ndb_user = me\ndb_password = a=b\ndb_host = False\n\
                    data_dir = /real\nadmin_passwd = x\n";
        std::fs::write(&file, text).unwrap();
        let connection = Connection::read(&file).unwrap();
        assert_eq!(
            connection.conf(),
            "[options]\ndb_user = me\ndb_password = a=b\n"
        );
        assert_eq!(
            json!(connection.parameters()),
            json!({"user": "me", "password": "a=b"})
        );
    }
}
