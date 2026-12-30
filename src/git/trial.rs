//! Finds out what `git add` would stage, without staging it.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use tempfile::TempDir;

use super::{Repo, error_text, paths, run};

/// A copy of the index in which the files are already added. The real index
/// and the objects of the repository do not change.
pub struct Trial {
    pub repo: Repo,
    /// Every file in the copy that the command is about, changed or not.
    pub files: HashSet<PathBuf>,
    /// Holds the copy.
    _folder: TempDir,
}

impl Trial {
    /// `options` and `files` are those of `git add`, used in `folder`. Without
    /// `files` it is about the whole repository.
    pub fn add(folder: &Path, options: &[String], files: &[OsString]) -> Result<Self> {
        Self::run(folder, options, files, false)
    }

    /// The same for paths relative to the root, in which `*` has no meaning.
    pub fn add_exactly(repo: &Repo, files: &[OsString]) -> Result<Self> {
        Self::run(&repo.root, &["--all".to_owned()], files, true)
    }

    fn run(folder: &Path, options: &[String], files: &[OsString], exact: bool) -> Result<Self> {
        let real = Repo::at(folder)?;
        let temporary = tempfile::Builder::new().prefix("odwarden-").tempdir()?;
        let index = temporary.path().join("index");
        let own = real.git_path("index")?;
        if own.exists() {
            std::fs::copy(&own, &index).context("cannot copy the Git index")?;
        }
        let objects = temporary.path().join("objects");
        std::fs::create_dir(&objects)?;
        let mut repo = real.with_index(&index);
        // Otherwise a secret in a refused file would stay in the repository.
        let mut others = real.git_path("objects")?.canonicalize()?.into_os_string();
        if let Some(more) = std::env::var_os(ALTERNATES).filter(|more| !more.is_empty()) {
            others.push(":");
            others.push(more);
        }
        repo.environment
            .push(("GIT_OBJECT_DIRECTORY", objects.into()));
        repo.environment.push((ALTERNATES, others));
        if exact {
            let name = "GIT_LITERAL_PATHSPECS";
            repo.environment.push((name, "1".into()));
        }

        let mut add = repo.command_in(folder);
        // The settings of the repository must not start a program here.
        add.args(["-c", "core.fsmonitor=false", "add"])
            .args(options)
            .arg("--")
            .args(files);
        let output = run(&mut add)?;
        if !output.status.success() {
            bail!("git add: {}", error_text(&output));
        }
        let mut list = repo.command_in(folder);
        list.args(["ls-files", "-z", "--full-name", "--"]);
        if files.is_empty() {
            list.arg(":/");
        } else {
            list.args(files);
        }
        let output = run(&mut list)?;
        if !output.status.success() {
            bail!("git ls-files: {}", error_text(&output));
        }
        Ok(Self {
            repo,
            files: paths(&output.stdout).collect(),
            _folder: temporary,
        })
    }
}

const ALTERNATES: &str = "GIT_ALTERNATE_OBJECT_DIRECTORIES";
