//! Reviews staged changes early. The answers of the AI are saved, so the check
//! in the commit hook then needs no AI any more and still decides by itself.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Seek, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rustix::process::{Pid, Signal, kill_process};

use crate::checks::secrets::redact;
use crate::config::{self, Config, FILE_NAME, ProviderKind};
use crate::git::Repo;
use crate::git::snapshot::staged_changes;

use super::print;
use super::scan::{content_key, stop_on_signals};

/// How often the files of Git are looked at. This is a few calls of `stat`, and
/// works on every kind of disk.
const POLL: Duration = Duration::from_millis(250);

#[derive(clap::Args)]
pub struct Args {
    /// Start when nothing was staged for this many seconds
    #[arg(long, value_name = "SECONDS", default_value_t = 3)]
    wait: u64,
}

pub fn run(args: &Args) -> Result<ExitCode> {
    let repo = Repo::discover()?;
    let (config, _) = Config::load(&repo.root)?;
    let only_one = open(&repo, "odwarden/watch.lock")?;
    match only_one.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => bail!("`odwarden watch` already runs in this repository"),
        Err(TryLockError::Error(error)) => return Err(error).context("cannot lock"),
    }
    let mut out = format!("Watching what is staged in {}\n", repo.root.display());
    out.push_str(&match (config.ai.provider, config.ai.daily_token_limit) {
        (ProviderKind::None, _) => "The AI is switched off, so only the local checks run.\n".into(),
        (_, Some(limit)) => {
            format!("The AI review uses tokens of your account, at most {limit} per day.\n")
        }
        (_, None) => "The AI review uses tokens of your account. `daily_token_limit` in the \
                      settings limits them.\n"
            .into(),
    });
    out.push_str("Ctrl+C stops it.\n");
    print(&out)?;

    let stop = Arc::new(AtomicBool::new(false));
    let finished = stop_on_signals(&stop);
    let watch = Watch {
        files: files(&repo)?,
        quiet: Duration::from_secs(args.wait),
        stop: &stop,
        repo,
    };
    watch.run();
    finished.store(true, Ordering::Relaxed);
    print("\nStopped watching.\n")?;
    Ok(ExitCode::SUCCESS)
}

/// Files that change when something is staged or committed, or when the settings
/// change.
fn files(repo: &Repo) -> Result<Vec<PathBuf>> {
    let mut files = vec![repo.root.join(FILE_NAME)];
    files.extend(config::user_file());
    for name in ["index", "HEAD", "logs/HEAD"] {
        files.push(repo.git_path(name)?);
    }
    Ok(files)
}

/// Recognizes the version of a file without reading it.
type Stamp = Option<(u64, i64, i64, u64)>;

struct Watch<'a> {
    repo: Repo,
    files: Vec<PathBuf>,
    quiet: Duration,
    stop: &'a AtomicBool,
}

impl Watch<'_> {
    fn run(&self) {
        let mut seen = None;
        let mut reviewed = None;
        while !self.is_stopped() {
            let now = self.stamps();
            if seen.as_ref() == Some(&now) {
                sleep(POLL);
                continue;
            }
            let Some(now) = self.wait_until_quiet(now) else {
                return;
            };
            seen = Some(now);
            // Git may be in the middle of something, or the settings may have a
            // mistake. The next change is another chance.
            if let Err(error) = self.review(&mut reviewed) {
                eprintln!("OdWarden: {}", redact(&format!("{error:#}")));
            }
        }
    }

    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn stamps(&self) -> Vec<Stamp> {
        let stamp = |path: &PathBuf| {
            let data = path.metadata().ok()?;
            Some((data.ino(), data.mtime(), data.mtime_nsec(), data.size()))
        };
        self.files.iter().map(stamp).collect()
    }

    fn wait_until_quiet(&self, mut last: Vec<Stamp>) -> Option<Vec<Stamp>> {
        let mut since = Instant::now();
        while since.elapsed() < self.quiet {
            if self.is_stopped() {
                return None;
            }
            sleep(POLL);
            let now = self.stamps();
            if now != last {
                last = now;
                since = Instant::now();
            }
        }
        Some(last)
    }

    /// Reviews what is staged now, unless that was the last thing it did.
    fn review(&self, reviewed: &mut Option<String>) -> Result<()> {
        let mut stamps = self.stamps();
        let key = content_key(&self.repo)?;
        if reviewed.as_ref() == Some(&key) {
            return Ok(());
        }
        let count = staged_changes(&self.repo)?.len();
        *reviewed = Some(key.clone());
        if count == 0 {
            return Ok(());
        }
        let files = if count == 1 { "file" } else { "files" };
        print(&format!("\nReviewing {count} staged {files}...\n"))?;
        let mut child = Command::new(std::env::current_exe()?)
            .args(["check", "--staged", "--early"])
            .current_dir(&self.repo.root)
            .spawn()
            .context("cannot start the review")?;
        while child.try_wait()?.is_none() {
            let mut is_outdated = false;
            let now = self.stamps();
            if now != stamps {
                // `git status` also writes the index, without staging anything.
                is_outdated = content_key(&self.repo).is_ok_and(|now| now != key);
                stamps = now;
            }
            if is_outdated || self.is_stopped() {
                stop_child(&mut child)?;
                if is_outdated {
                    *reviewed = None;
                    print("Something else is staged now, so this review was stopped.\n")?;
                }
                return Ok(());
            }
            sleep(POLL);
        }
        Ok(())
    }
}

/// The same as Ctrl+C: it stops its AI program first and saves the used tokens.
fn stop_child(child: &mut Child) -> Result<()> {
    let _ = kill_process(Pid::from_child(child), Signal::INT);
    child.wait()?;
    Ok(())
}

/// Something in the folder of Git, so nothing of it can be committed.
fn open(repo: &Repo, name: &str) -> Result<File> {
    let path = repo.git_path(name)?;
    std::fs::create_dir_all(path.parent().context("the file has no folder")?)?;
    open_at(&path).with_context(|| format!("cannot open {}", path.display()))
}

fn open_at(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    options.open(path)
}

const REVIEW: &str = "odwarden/review.lock";

/// A review of `odwarden watch` that is running. The file has the key of the
/// content, and the lock ends with the program, however that ends.
pub struct Review {
    _lock: File,
}

impl Review {
    pub fn begin(repo: &Repo) -> Result<Self> {
        let key = content_key(repo)?;
        let mut lock = open(repo, REVIEW)?;
        lock.lock()?;
        lock.set_len(0)?;
        lock.write_all(key.as_bytes())?;
        Ok(Self { _lock: lock })
    }
}

/// Waits when `odwarden watch` reviews exactly this content now. Asking the AI
/// the same questions again would be slower and cost twice.
pub fn wait_for_review(repo: &Repo) -> Result<()> {
    let Ok(mut file) = File::open(repo.git_path(REVIEW)?) else {
        return Ok(());
    };
    if !matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)) {
        return Ok(());
    }
    let mut key = String::new();
    file.rewind()?;
    file.read_to_string(&mut key)?;
    if key == content_key(repo)? {
        eprintln!("OdWarden: waiting for the review that `odwarden watch` has started...");
        file.lock_shared()?;
    }
    Ok(())
}
