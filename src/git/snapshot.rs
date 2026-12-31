//! The content under review: which files, their text and their changed lines.
//! Checks only ever see a [`Snapshot`], never the disk or the index.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use imara_diff::{Algorithm, Diff, Hunk, InternedInput};

use super::{RawChange, Repo, parse_raw};

/// Larger files are generated or data; they are listed as not checked.
const MAX_SIZE: u64 = 10 * 1024 * 1024;

/// What to review.
#[derive(Debug)]
pub enum Scope {
    /// Content in the index, compared with the last commit.
    Staged,
    /// Files on disk, compared with the last commit, plus new files.
    Working,
    /// The whole content of these files and folders on disk.
    Files(Vec<PathBuf>),
    /// The whole content of one module on disk.
    Module(String),
    /// Commits on this branch that are not in the given one.
    Base(String),
}

impl Scope {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Staged => "staged",
            Self::Working => "working",
            Self::Files(_) => "files",
            Self::Module(_) => "module",
            Self::Base(_) => "base",
        }
    }
}

pub struct Snapshot {
    /// Text files under review, sorted by path.
    pub files: Vec<File>,
    /// Files that were too large to check.
    pub too_large: Vec<PathBuf>,
    /// The last version of text files that the change deletes.
    pub deleted: Vec<Previous>,
}

pub struct File {
    pub path: PathBuf,
    pub content: Vec<u8>,
    /// The version before the change. `None`: every line is under review.
    pub previous: Option<Previous>,
    changed: OnceCell<HashSet<u32>>,
}

pub struct Previous {
    pub path: PathBuf,
    pub content: Vec<u8>,
}

impl File {
    pub fn new(path: PathBuf, content: Vec<u8>, previous: Option<Previous>) -> Self {
        Self {
            path,
            content,
            previous,
            changed: OnceCell::new(),
        }
    }

    /// The places that differ from the previous version, or the whole file.
    /// Lines are counted from 0 here.
    pub fn hunks(&self) -> Vec<Hunk> {
        let old = self.previous.as_ref().map_or(&[][..], |old| &old.content);
        hunks(old, &self.content)
    }

    /// Whether this line (first line is 1) was added or changed.
    pub fn is_changed(&self, line: u32) -> bool {
        self.previous.as_ref().is_none_or(|previous| {
            self.changed
                .get_or_init(|| changed_lines(&previous.content, &self.content))
                .contains(&line)
        })
    }
}

/// Lines without their ending, so that CRLF and LF versions compare as equal.
pub fn lines(content: &[u8]) -> impl Iterator<Item = &[u8]> {
    content
        .split_inclusive(|&byte| byte == b'\n')
        .map(|line| line.strip_suffix(b"\n").unwrap_or(line))
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

fn changed_lines(old: &[u8], new: &[u8]) -> HashSet<u32> {
    hunks(old, new)
        .into_iter()
        .flat_map(|hunk| hunk.after)
        .map(|index| index + 1)
        .collect()
}

/// The places that differ. Lines are counted from 0 here.
fn hunks(old: &[u8], new: &[u8]) -> Vec<Hunk> {
    let mut input = InternedInput::default();
    input.update_before(lines(old));
    input.update_after(lines(new));
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    // Moves a change to where a person would expect it.
    diff.postprocess_lines(&input);
    diff.hunks().collect()
}

/// Every staged change, also deleted and binary files.
pub fn staged_changes(repo: &Repo) -> Result<Vec<RawChange>> {
    let base = repo.head_or_empty()?;
    let mut args = vec!["diff-index", "--cached"];
    args.extend(RAW_FORMAT);
    args.extend([&base, "--"]);
    parse_raw(&repo.git(args)?)
}

impl Snapshot {
    pub fn take(repo: &Repo, scope: &Scope, addons_paths: &[PathBuf]) -> Result<Self> {
        let mut snapshot = match scope {
            Scope::Staged => Self::from_changes(repo, staged_changes(repo)?)?,
            Scope::Base(revision) => {
                let base = merge_base(repo, revision)?;
                let mut args = vec!["diff-tree", "-r"];
                args.extend(RAW_FORMAT);
                args.extend([&base, "HEAD", "--"]);
                Self::from_changes(repo, parse_raw(&repo.git(args)?)?)?
            }
            Scope::Working => {
                let base = repo.head_or_empty()?;
                let mut args = vec!["diff-index"];
                args.extend(RAW_FORMAT);
                args.extend([&base, "--"]);
                let mut changes = parse_raw(&repo.git(args)?)?;
                // The content comes from the disk, also for files that match the index.
                for change in &mut changes {
                    change.new_id.clear();
                }
                let mut snapshot = Self::from_changes(repo, changes)?;
                let new_files = list_files(repo, &["--others"], &[])?;
                snapshot.add_from_disk(repo, new_files)?;
                snapshot
            }
            Scope::Files(paths) => Self::whole_files(repo, &inside_repo(repo, paths)?)?,
            Scope::Module(name) => {
                Self::whole_files(repo, &[find_module(repo, name, addons_paths)?])?
            }
        };
        snapshot.files.sort_by(|a, b| a.path.cmp(&b.path));
        snapshot.files.dedup_by(|a, b| a.path == b.path);
        Ok(snapshot)
    }

    fn empty() -> Self {
        Self {
            files: Vec::new(),
            too_large: Vec::new(),
            deleted: Vec::new(),
        }
    }

    /// Builds the snapshot from a Git comparison. A change without a new id is
    /// read from the disk.
    fn from_changes(repo: &Repo, changes: Vec<RawChange>) -> Result<Self> {
        let changes: Vec<RawChange> = changes
            .into_iter()
            .filter(|change| change.status == b'D' || is_regular(&change.new_mode))
            .collect();
        let mut ids = BTreeSet::new();
        for change in &changes {
            if change.status != b'D' && !change.new_id.is_empty() && !is_null(&change.new_id) {
                ids.insert(change.new_id.as_str());
            }
            if has_previous(change) {
                ids.insert(change.old_id.as_str());
            }
        }
        let ids: Vec<&str> = ids.into_iter().collect();
        let blobs = repo.read_blobs(&ids, MAX_SIZE)?;

        let mut snapshot = Self::empty();
        for change in changes {
            let previous = has_previous(&change)
                .then(|| blobs.get(&change.old_id))
                .flatten()
                .map(|content| Previous {
                    path: change.old_path,
                    content: content.clone(),
                });
            if change.status == b'D' {
                let previous = previous.filter(|old| is_text(&old.content));
                snapshot.deleted.extend(previous);
            } else if change.new_id.is_empty() {
                snapshot.add_file_from_disk(repo, change.path, previous)?;
            } else if is_null(&change.new_id) {
                // Unmerged or only announced with `git add -N`: nothing is staged.
            } else if let Some(content) = blobs.get(&change.new_id) {
                snapshot.add(change.path, content.clone(), previous);
            } else {
                snapshot.too_large.push(change.path);
            }
        }
        Ok(snapshot)
    }

    fn whole_files(repo: &Repo, paths: &[PathBuf]) -> Result<Self> {
        let mut snapshot = Self::empty();
        let (folders, files): (Vec<_>, Vec<_>) = paths
            .iter()
            .cloned()
            .partition(|path| repo.root.join(path).is_dir());
        // A file named by the user is checked even when Git ignores it.
        snapshot.add_from_disk(repo, files)?;
        if !folders.is_empty() {
            let found = list_files(repo, &["--cached", "--others"], &folders)?;
            snapshot.add_from_disk(repo, found)?;
        }
        Ok(snapshot)
    }

    fn add_from_disk(&mut self, repo: &Repo, paths: Vec<PathBuf>) -> Result<()> {
        paths
            .into_iter()
            .try_for_each(|path| self.add_file_from_disk(repo, path, None))
    }

    fn add_file_from_disk(
        &mut self,
        repo: &Repo,
        path: PathBuf,
        previous: Option<Previous>,
    ) -> Result<()> {
        let full = repo.root.join(&path);
        // Links are not followed, and files deleted from disk are not an error.
        let Ok(data) = full.symlink_metadata() else {
            return Ok(());
        };
        if !data.is_file() {
            return Ok(());
        }
        if data.len() > MAX_SIZE {
            self.too_large.push(path);
            return Ok(());
        }
        let content =
            std::fs::read(&full).with_context(|| format!("cannot read {}", path.display()))?;
        self.add(path, content, previous);
        Ok(())
    }

    fn add(&mut self, path: PathBuf, content: Vec<u8>, previous: Option<Previous>) {
        if is_text(&content) {
            self.files.push(File::new(path, content, previous));
        }
    }
}

/// `-M` finds renames, so that old code in a renamed file does not look new.
const RAW_FORMAT: [&str; 4] = ["--raw", "-z", "--no-abbrev", "-M"];

/// Regular files only: no symbolic links and no submodules.
fn is_regular(mode: &str) -> bool {
    mode.starts_with("100")
}

fn is_null(id: &str) -> bool {
    id.bytes().all(|byte| byte == b'0')
}

fn has_previous(change: &RawChange) -> bool {
    is_regular(&change.old_mode) && !is_null(&change.old_id)
}

/// The same test as Git uses. Git LFS pointers stand for a binary file.
pub fn is_text(content: &[u8]) -> bool {
    let start = &content[..content.len().min(8000)];
    !start.contains(&0) && !content.starts_with(b"version https://git-lfs.github.com/spec/")
}

fn merge_base(repo: &Repo, revision: &str) -> Result<String> {
    let Some(base) = repo.commit_id(revision)? else {
        bail!("`{revision}` is not a known branch or commit; is it fetched?");
    };
    let output = super::run(repo.command().args(["merge-base", &base, "HEAD"]))?;
    if !output.status.success() {
        bail!(
            "`{revision}` and HEAD have no common commit. In a shallow clone, fetch the full \
             history first"
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Files Git knows (`--cached`) or would add (`--others`), without ignored ones.
fn list_files(repo: &Repo, kinds: &[&str], folders: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut command = repo.command();
    command
        .args([
            "--literal-pathspecs",
            "ls-files",
            "-z",
            "--exclude-standard",
        ])
        .args(kinds)
        .arg("--")
        .args(folders);
    let output = super::run(&mut command)?;
    if !output.status.success() {
        bail!("git ls-files failed: {}", super::error_text(&output));
    }
    Ok(super::paths(&output.stdout).collect())
}

/// A file of the repository, in the version that belongs to the scope.
pub struct Listed {
    pub path: PathBuf,
    /// The Git object with the content; `None`: it is read from disk.
    pub object: Option<String>,
}

/// All files of the repository, also those that did not change.
pub fn list_versions(repo: &Repo, scope: &Scope) -> Result<Vec<Listed>> {
    let output = match scope {
        Scope::Staged => repo.git(["ls-files", "--stage", "-z", "--full-name"])?,
        Scope::Base(_) => return tree(repo, "HEAD"),
        Scope::Working | Scope::Files(_) | Scope::Module(_) => {
            let files = list_files(repo, &["--cached", "--others"], &[])?;
            return Ok(files
                .into_iter()
                .map(|path| Listed { path, object: None })
                .collect());
        }
    };
    parse_list(&output)
}

/// All files of a commit.
pub fn tree(repo: &Repo, revision: &str) -> Result<Vec<Listed>> {
    let Some(commit) = repo.commit_id(revision)? else {
        bail!("`{revision}` is not a known branch or commit; is it fetched?");
    };
    parse_list(&repo.git(["ls-tree", "-r", "-z", "--full-tree", &commit])?)
}

fn parse_list(output: &[u8]) -> Result<Vec<Listed>> {
    let mut files = Vec::new();
    for line in output
        .split(|&byte| byte == 0)
        .filter(|line| !line.is_empty())
    {
        let tab = line.iter().position(|&byte| byte == b'\t');
        let tab = tab.context("unexpected list of files from git")?;
        let head = String::from_utf8_lossy(&line[..tab]);
        // `mode id stage` in the index, `mode type id` in a commit.
        let id = head.split(' ').find(|part| part.len() >= 40);
        if is_regular(&head) {
            files.push(Listed {
                path: PathBuf::from(OsString::from_vec(line[tab + 1..].to_vec())),
                object: Some(id.context("unexpected list of files from git")?.to_owned()),
            });
        }
    }
    Ok(files)
}

/// Turns paths typed by the user into paths relative to the repository root.
fn inside_repo(repo: &Repo, paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let root = repo.root.canonicalize()?;
    paths
        .iter()
        .map(|path| {
            let full = path
                .canonicalize()
                .with_context(|| format!("cannot open {}", path.display()))?;
            let relative = full
                .strip_prefix(&root)
                .with_context(|| format!("{} is outside this repository", path.display()))?;
            Ok(or_dot(relative))
        })
        .collect()
}

/// Git does not accept an empty path for the root folder.
fn or_dot(path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        path.to_path_buf()
    }
}

pub fn find_module(repo: &Repo, name: &str, addons_paths: &[PathBuf]) -> Result<PathBuf> {
    let mut parts = Path::new(name).components();
    if !matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) {
        bail!("`{name}` is not a module name; use --files for a path");
    }
    for folder in addons_paths {
        let module = repo.root.join(folder).join(name);
        if module.join("__manifest__.py").is_file() {
            return Ok(inside_repo(repo, &[module])?.remove(0));
        }
    }
    let searched: Vec<_> = addons_paths
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    bail!(
        "module `{name}` not found in: {}. Set `addons_paths` in {}",
        searched.join(", "),
        crate::config::FILE_NAME
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(old: &str, new: &str) -> File {
        let previous = Previous {
            path: "a".into(),
            content: old.into(),
        };
        File::new("a".into(), new.into(), Some(previous))
    }

    #[test]
    fn only_added_and_edited_lines_are_changed() {
        let file = file("one\ntwo\nthree\n", "one\nTWO\nthree\nfour\n");
        let changed: Vec<u32> = (1..=4).filter(|&line| file.is_changed(line)).collect();
        assert_eq!(changed, [2, 4]);
    }

    #[test]
    fn line_endings_are_not_changes() {
        let file = file("one\ntwo\n", "one\r\ntwo");
        assert!(!file.is_changed(1) && !file.is_changed(2));
    }

    #[test]
    fn every_line_of_a_new_file_is_changed() {
        assert!(File::new("a".into(), b"x".to_vec(), None).is_changed(1));
    }

    #[test]
    fn binary_files_and_lfs_pointers_are_not_text() {
        assert!(!is_text(b"\x89PNG\0\0"));
        assert!(!is_text(
            b"version https://git-lfs.github.com/spec/v1\noid sha256:1\n"
        ));
        assert!(is_text(b"") && is_text("é".as_bytes()));
    }
}
