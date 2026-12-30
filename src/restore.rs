//! Restore points: the staged, changed and new files at one moment, so that
//! `odwarden undo` can bring them back exactly.
//!
//! A point holds a copy of the Git index and of every file that differs from
//! it. All other files are in the index already. It is kept in the Git folder,
//! where no tool that works on the code sees it.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, DirBuilder, Permissions};
use std::io::{ErrorKind, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use crate::git::{self, Repo};

/// Older points are deleted.
const KEEP: usize = 10;
const INDEX: &str = "index";
const INFO: &str = "info";

pub struct Point {
    folder: PathBuf,
    info: Info,
}

#[derive(Serialize, Deserialize)]
struct Info {
    label: String,
    created_ms: u64,
    /// The last commit at that time.
    head: Option<String>,
    /// Every file that was different from the index, or not in it.
    files: BTreeMap<Bytes, State>,
    /// Files and folders that Git ignored. They are never changed or deleted.
    ignored: Vec<Bytes>,
}

/// A path; it can hold any bytes.
type Bytes = Vec<u8>;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
enum State {
    Missing,
    /// The content is in the file with this number.
    File {
        number: u32,
        mode: u32,
    },
    Link(Bytes),
}

/// What is different now.
#[derive(Default)]
pub struct Changes {
    /// Files that get their old content back, or that did not exist.
    saved: Vec<PathBuf>,
    /// The same for files that were equal to the index.
    from_index: Vec<PathBuf>,
    /// Files that are new since then.
    pub new: Vec<PathBuf>,
    pub is_index_changed: bool,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        !self.is_index_changed && self.files().next().is_none()
    }

    /// Every file on disk that is different.
    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        self.changed().chain(&self.new)
    }

    pub fn changed(&self) -> impl Iterator<Item = &PathBuf> {
        self.saved.iter().chain(&self.from_index)
    }
}

impl Point {
    pub fn save(repo: &Repo, label: &str) -> Result<Self> {
        let parent = folder(repo)?;
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&parent)?;
        // It gets its real name when it is complete.
        let folder = tempfile::Builder::new()
            .prefix(".new-")
            .tempdir_in(&parent)?;
        let index = repo.git_path("index")?;
        if index.exists() {
            fs::copy(&index, folder.path().join(INDEX)).context("cannot copy the Git index")?;
        }
        let mut paths: BTreeSet<PathBuf> = different_from_index(repo)?.into_iter().collect();
        paths.extend(new_files(repo)?);
        paths.extend(other_line_endings(repo)?);
        let mut files = BTreeMap::new();
        for (number, path) in (0..).zip(paths) {
            let state = state(&repo.root, &path, number)?;
            if let State::File { .. } = state {
                fs::copy(
                    repo.root.join(&path),
                    folder.path().join(number.to_string()),
                )
                .with_context(|| format!("cannot copy {}", path.display()))?;
            }
            files.insert(bytes(&path), state);
        }
        let ignored = repo.git([
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ])?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
        let info = Info {
            label: label.to_owned(),
            created_ms: u64::try_from(now.as_millis())?,
            head: repo.head(),
            files,
            ignored: git::paths(&ignored).map(|path| bytes(&path)).collect(),
        };
        fs::write(folder.path().join(INFO), postcard::to_stdvec(&info)?)?;
        let target = parent.join(info.created_ms.to_string());
        fs::rename(folder.path(), &target).context("cannot save the restore point")?;
        Ok(Self {
            folder: target,
            info,
        })
    }

    /// All points of this working tree, the newest first.
    pub fn list(repo: &Repo) -> Result<Vec<Self>> {
        let entries = match fs::read_dir(folder(repo)?) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut points = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            if name
                .to_str()
                .is_none_or(|name| name.parse::<u64>().is_err())
            {
                continue;
            }
            let folder = entry.path();
            let info = fs::read(folder.join(INFO))
                .map_err(anyhow::Error::from)
                .and_then(|text| Ok(postcard::from_bytes(&text)?))
                .with_context(|| format!("cannot read {}", folder.display()))?;
            points.push(Self { folder, info });
        }
        points.sort_by_key(|point| std::cmp::Reverse(point.info.created_ms));
        Ok(points)
    }

    /// Deletes the oldest points when there are too many.
    pub fn clean_up(repo: &Repo) -> Result<()> {
        let mut old = Self::list(repo)?.into_iter().skip(KEEP);
        old.try_for_each(Self::delete)
    }

    pub fn delete(self) -> Result<()> {
        fs::remove_dir_all(&self.folder)
            .with_context(|| format!("cannot delete {}", self.folder.display()))
    }

    pub fn label(&self) -> &str {
        &self.info.label
    }

    pub fn minutes_ago(&self) -> u64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_secs());
        now.saturating_sub(self.info.created_ms / 1000) / 60
    }

    /// The index of that time, in a temporary file.
    fn index(&self, repo: &Repo) -> Result<(TempDir, Repo)> {
        let folder = tempfile::Builder::new().prefix("odwarden-").tempdir()?;
        let index = folder.path().join(INDEX);
        if self.folder.join(INDEX).exists() {
            fs::copy(self.folder.join(INDEX), &index)?;
        }
        let old = repo.with_index(&index);
        // Fails when files differ, which is expected.
        let _ = old.git(["update-index", "-q", "--refresh"]);
        Ok((folder, old))
    }

    /// Compares the files of that time with those of now.
    pub fn changes(&self, repo: &Repo) -> Result<Changes> {
        let (_folder, old) = self.index(repo)?;
        let mut changes = Changes {
            is_index_changed: old.staged_state()? != repo.staged_state()?,
            ..Changes::default()
        };
        for (path, saved) in &self.info.files {
            let path = PathBuf::from(OsString::from_vec(path.clone()));
            if !self.is_same(&repo.root, &path, saved)? {
                changes.saved.push(path);
            }
        }
        let is_known = |path: &PathBuf| self.info.files.contains_key(path.as_os_str().as_bytes());
        changes.from_index = different_from_index(&old)?;
        changes.from_index.retain(|path| !is_known(path));
        changes.new = new_files(&old)?;
        changes
            .new
            .retain(|path| !is_known(path) && !self.was_ignored(path));
        Ok(changes)
    }

    fn is_same(&self, root: &Path, path: &Path, saved: &State) -> Result<bool> {
        let State::File { number, .. } = saved else {
            return Ok(state(root, path, 0)? == *saved);
        };
        if state(root, path, *number)? != *saved {
            return Ok(false);
        }
        let (now, then) = (root.join(path), self.folder.join(number.to_string()));
        let is_same_size = fs::metadata(&now)?.len() == fs::metadata(&then)?.len();
        Ok(is_same_size && fs::read(now)? == fs::read(then)?)
    }

    fn was_ignored(&self, path: &Path) -> bool {
        self.info.ignored.iter().any(|ignored| {
            let folder = ignored.strip_suffix(b"/").unwrap_or(ignored);
            path.starts_with(Path::new(&OsString::from_vec(folder.to_vec())))
        })
    }

    /// Restoring files on top of another commit would mix the two.
    pub fn check_head(&self, repo: &Repo) -> Result<()> {
        if repo.head() == self.info.head {
            return Ok(());
        }
        let target = match &self.info.head {
            Some(id) => format!("commit {}", &id[..id.len().min(10)]),
            None => "the time before the first commit".to_owned(),
        };
        bail!(
            "the last commit is another one than when this was saved, so nothing was changed. The \
             saved files belong to {target}. Go there first, for example with `git switch` or \
             `git reset --soft`"
        )
    }

    /// Brings everything back. `changes` is what the user agreed to.
    pub fn restore(&self, repo: &Repo, changes: &Changes) -> Result<()> {
        self.check_head(repo)?;
        let (folder, old) = self.index(repo)?;
        let root = &repo.root;
        // Another Git command that runs now would mix the two states.
        let index = repo.git_path("index")?;
        let lock = Lock::take(&index)?;
        for path in &changes.new {
            if matches!(state(root, path, 0)?, State::File { .. } | State::Link(_)) {
                fs::remove_file(root.join(path))
                    .with_context(|| format!("cannot delete {}", path.display()))?;
                remove_empty_folders(root, path);
            }
        }
        for path in &changes.saved {
            self.write(root, path)
                .with_context(|| format!("cannot restore {}", path.display()))?;
        }
        if !changes.from_index.is_empty() {
            checkout(&old, &changes.from_index)?;
        }
        let saved = folder.path().join(INDEX);
        if saved.exists() {
            lock.replace(&index, &fs::read(saved)?)?;
        } else if index.exists() {
            fs::remove_file(&index)?;
        }
        Ok(())
    }

    fn write(&self, root: &Path, path: &Path) -> Result<()> {
        let target = root.join(path);
        let saved = &self.info.files[path.as_os_str().as_bytes()];
        if *saved == State::Missing {
            // Behind a link there is a file of somebody else.
            if state(root, path, 0)? != State::Missing {
                fs::remove_file(&target)?;
            }
            return Ok(());
        }
        make_folders(root, path)?;
        // First next to it: the user's file is never half written.
        let mut name = OsString::from(".odwarden-restore-");
        name.push(std::process::id().to_string());
        let temporary = target.with_file_name(name);
        let result = (|| {
            match saved {
                State::File { number, mode } => {
                    fs::copy(self.folder.join(number.to_string()), &temporary)?;
                    fs::set_permissions(&temporary, Permissions::from_mode(*mode))?;
                }
                State::Link(to) => symlink(OsString::from_vec(to.clone()), &temporary)?,
                State::Missing => {}
            }
            if target.is_dir() && !target.is_symlink() {
                // Only works when it is empty.
                fs::remove_dir(&target)?;
            }
            fs::rename(&temporary, &target)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        Ok(result?)
    }
}

/// The lock that Git itself uses for its index.
struct Lock(PathBuf);

impl Lock {
    fn take(index: &Path) -> Result<Self> {
        let mut path = index.as_os_str().to_owned();
        path.push(".lock");
        let path = PathBuf::from(path);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .with_context(|| {
                format!("another Git command is running ({} exists)", path.display())
            })?;
        Ok(Self(path))
    }

    fn replace(&self, index: &Path, content: &[u8]) -> Result<()> {
        fs::write(&self.0, content)?;
        fs::rename(&self.0, index).context("cannot restore the Git index")
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn folder(repo: &Repo) -> Result<PathBuf> {
    repo.git_path("odwarden/restore")
}

fn bytes(path: &Path) -> Bytes {
    path.as_os_str().as_bytes().to_vec()
}

/// The state of a file on disk. A file behind a linked folder does not exist
/// for Git, and must not be touched.
fn state(root: &Path, path: &Path, number: u32) -> Result<State> {
    let mut parents = path.ancestors().skip(1);
    if parents.any(|folder| root.join(folder).is_symlink() && folder != Path::new("")) {
        return Ok(State::Missing);
    }
    let full = root.join(path);
    let data = match full.symlink_metadata() {
        Ok(data) => data,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(State::Missing);
        }
        Err(error) => return Err(error).with_context(|| format!("cannot read {}", path.display())),
    };
    Ok(if data.is_symlink() {
        State::Link(bytes(&fs::read_link(&full)?))
    } else if data.is_file() {
        State::File {
            number,
            mode: data.permissions().mode() & 0o7777,
        }
    } else {
        State::Missing
    })
}

/// Files in the index that are changed or deleted on disk, without submodules.
fn different_from_index(repo: &Repo) -> Result<Vec<PathBuf>> {
    let changes = git::parse_raw(&repo.git(["diff-files", "--raw", "-z", "--no-abbrev"])?)?;
    let is_file = |mode: &str| mode != "160000";
    Ok(changes
        .into_iter()
        .filter(|change| is_file(&change.old_mode) && is_file(&change.new_mode))
        .map(|change| change.path)
        .collect())
}

/// Files that are not in the index and not ignored. A folder is another repository.
fn new_files(repo: &Repo) -> Result<Vec<PathBuf>> {
    let output = repo.git(["ls-files", "-z", "--others", "--exclude-standard"])?;
    Ok(git::paths(&output)
        .filter(|path| !path.as_os_str().as_bytes().ends_with(b"/"))
        .collect())
}

/// Files that Git calls unchanged, although it would write other line endings.
fn other_line_endings(repo: &Repo) -> Result<Vec<PathBuf>> {
    let output = repo.git(["ls-files", "-z", "--eol"])?;
    let mut found = Vec::new();
    for line in output.split(|&byte| byte == 0) {
        let Some(tab) = line.iter().position(|&byte| byte == b'\t') else {
            continue;
        };
        let info = String::from_utf8_lossy(&line[..tab]);
        let mut kinds = info.split_whitespace();
        let staged = kinds.next().and_then(|kind| kind.strip_prefix("i/"));
        let on_disk = kinds.next().and_then(|kind| kind.strip_prefix("w/"));
        if staged != on_disk {
            found.push(PathBuf::from(OsString::from_vec(line[tab + 1..].to_vec())));
        }
    }
    Ok(found)
}

/// Creates the folders above a file. Whatever is in their place now is new.
fn make_folders(root: &Path, path: &Path) -> Result<()> {
    let mut folder = root.to_path_buf();
    for part in path.parent().into_iter().flat_map(Path::components) {
        folder.push(part);
        match folder.symlink_metadata() {
            Ok(data) if data.is_dir() => continue,
            Ok(_) => fs::remove_file(&folder)?,
            Err(_) => {}
        }
        fs::create_dir(&folder)?;
    }
    Ok(())
}

fn remove_empty_folders(root: &Path, path: &Path) {
    for folder in path.ancestors().skip(1) {
        if folder == Path::new("") || fs::remove_dir(root.join(folder)).is_err() {
            return;
        }
    }
}

/// Writes these files as they are in the index.
fn checkout(repo: &Repo, paths: &[PathBuf]) -> Result<()> {
    let mut child = repo
        .command()
        .args(["checkout-index", "--force", "--index", "-z", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run git")?;
    let mut input = Vec::new();
    for path in paths {
        input.extend(path.as_os_str().as_bytes());
        input.push(0);
    }
    let written = child
        .stdin
        .take()
        .context("git has no input")?
        .write_all(&input);
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "git checkout-index failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(written?)
}
