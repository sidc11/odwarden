//! Access to the repository through the `git` program, so that every Git
//! setting and every kind of repository behaves exactly as the user expects.

pub mod hooks;
pub mod snapshot;
pub mod trial;

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use anyhow::{Context, Result, bail};

#[derive(Clone)]
pub struct Repo {
    /// Top folder of the working tree.
    pub root: PathBuf,
    /// Extra settings for every Git command, see `trial`.
    environment: Vec<(&'static str, OsString)>,
}

/// One changed file, as listed by `git diff-index --raw` and `git diff-tree --raw`.
#[derive(Debug, PartialEq, Eq)]
pub struct RawChange {
    pub old_mode: String,
    pub new_mode: String,
    pub old_id: String,
    pub new_id: String,
    pub status: u8,
    pub old_path: PathBuf,
    pub path: PathBuf,
}

impl Repo {
    pub fn discover() -> Result<Self> {
        Self::at(Path::new("."))
    }

    /// The repository that this folder is in.
    pub fn at(folder: &Path) -> Result<Self> {
        let output = run(command(folder).args(["rev-parse", "--show-toplevel"]))?;
        if !output.status.success() {
            bail!(
                "not inside the working tree of a Git repository ({})",
                error_text(&output)
            );
        }
        Ok(Self::with_root(path_from_line(output.stdout)))
    }

    /// For a folder that is known to be the top of a repository.
    pub fn with_root(root: PathBuf) -> Self {
        Self {
            root,
            environment: Vec::new(),
        }
    }

    pub fn command(&self) -> Command {
        self.command_in(&self.root)
    }

    fn command_in(&self, folder: &Path) -> Command {
        let mut command = command(folder);
        command.envs(self.environment.iter().map(|(name, value)| (name, value)));
        command
    }

    /// The same repository, but Git uses this file in place of the index.
    pub fn with_index(&self, index: &Path) -> Self {
        Self {
            root: self.root.clone(),
            environment: vec![("GIT_INDEX_FILE", index.into())],
        }
    }

    /// Where Git keeps something of this working tree, such as `index`.
    pub fn git_path(&self, name: &str) -> Result<PathBuf> {
        let path = path_from_line(self.git(["rev-parse", "--git-path", name])?);
        Ok(self.root.join(path))
    }

    /// The content of all staged files, as one text.
    pub fn staged_state(&self) -> Result<Vec<u8>> {
        self.git(["ls-files", "--stage", "-z", "--full-name"])
    }

    /// Runs Git and returns its output, or an error when Git fails.
    pub fn git<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Result<Vec<u8>> {
        let mut command = self.command();
        command.args(args);
        let output = run(&mut command)?;
        if !output.status.success() {
            bail!("git failed: {}", error_text(&output));
        }
        Ok(output.stdout)
    }

    pub fn commit_id(&self, revision: &str) -> Result<Option<String>> {
        let output = run(self
            .command()
            .args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
            .arg(format!("{revision}^{{commit}}")))?;
        Ok(output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
    }

    /// The current branch; `None` when a commit is checked out directly.
    pub fn branch(&self) -> Option<String> {
        let name = self.git(["symbolic-ref", "--quiet", "--short", "HEAD"]);
        Some(String::from_utf8_lossy(&name.ok()?).trim().to_owned())
    }

    /// The last commit; `None` when there is none yet.
    pub fn head(&self) -> Option<String> {
        self.commit_id("HEAD").ok().flatten()
    }

    /// The name that Git writes into commits here.
    pub fn user(&self) -> Option<String> {
        let name = self.git(["config", "user.name"]).ok()?;
        let name = String::from_utf8_lossy(&name).trim().to_owned();
        (!name.is_empty()).then_some(name)
    }

    /// What staged and working files are compared with: the last commit, or
    /// an empty tree when there is none yet.
    fn head_or_empty(&self) -> Result<String> {
        if let Some(id) = self.commit_id("HEAD")? {
            return Ok(id);
        }
        let id = self.git(["hash-object", "-t", "tree", "/dev/null"])?;
        Ok(String::from_utf8_lossy(&id).trim().to_owned())
    }

    /// Reads objects by id. Objects over the size limit are left out.
    pub fn read_blobs(&self, ids: &[&str], max_size: u64) -> Result<HashMap<String, Vec<u8>>> {
        let mut wanted = Vec::new();
        let sizes = self.cat_file("--batch-check", ids)?;
        for line in String::from_utf8_lossy(&sizes).lines() {
            let (id, _, size) = split_object_header(line)?;
            if size <= max_size {
                wanted.push(id.to_owned());
            }
        }
        let wanted: Vec<&str> = wanted.iter().map(String::as_str).collect();
        let data = self.cat_file("--batch", &wanted)?;
        let mut rest = data.as_slice();
        let mut blobs = HashMap::new();
        while !rest.is_empty() {
            let end = rest
                .iter()
                .position(|&byte| byte == b'\n')
                .context("unexpected output of git cat-file")?;
            let header = String::from_utf8_lossy(&rest[..end]).into_owned();
            let (id, _, size) = split_object_header(&header)?;
            let start = end + 1;
            let stop = start + usize::try_from(size)?;
            let content = rest
                .get(start..stop)
                .context("git cat-file stopped too early")?;
            blobs.insert(id.to_owned(), content.to_vec());
            rest = rest.get(stop + 1..).unwrap_or_default();
        }
        Ok(blobs)
    }

    fn cat_file(&self, mode: &str, ids: &[&str]) -> Result<Vec<u8>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut child = self
            .command()
            .args(["cat-file", mode])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("cannot run git")?;
        let mut stdin = child.stdin.take().context("git has no input")?;
        let request = ids.join("\n") + "\n";
        // Written from another thread: Git answers while it is still reading.
        let output = std::thread::scope(|scope| {
            scope.spawn(move || stdin.write_all(request.as_bytes()));
            child.wait_with_output()
        })?;
        if !output.status.success() {
            bail!("git cat-file failed: {}", error_text(&output));
        }
        Ok(output.stdout)
    }
}

fn command(folder: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(folder)
        // Never take a lock that could disturb the user's own Git command.
        .env("GIT_OPTIONAL_LOCKS", "0")
        // Local checks never use the network, not even in a partial clone.
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("LC_ALL", "C");
    command
}

fn run(command: &mut Command) -> Result<Output> {
    command
        .stdin(Stdio::null())
        .output()
        .context("cannot run git; is it installed?")
}

fn error_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_owned()
}

/// Git prints one path and a line feed; the path itself may hold any bytes.
fn path_from_line(mut line: Vec<u8>) -> PathBuf {
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    PathBuf::from(OsString::from_vec(line))
}

/// Paths that Git printed with `-z`.
pub fn paths(output: &[u8]) -> impl Iterator<Item = PathBuf> {
    output
        .split(|&byte| byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| PathBuf::from(OsString::from_vec(path.to_vec())))
}

/// Parses `<id> <type> <size>`.
fn split_object_header(line: &str) -> Result<(&str, &str, u64)> {
    let mut parts = line.split(' ');
    if let (Some(id), Some(kind), Some(size)) = (parts.next(), parts.next(), parts.next()) {
        return Ok((id, kind, size.parse()?));
    }
    bail!(
        "Git object is not available locally ({line}). In a shallow or partial clone, fetch the \
         full history first"
    )
}

pub fn parse_raw(output: &[u8]) -> Result<Vec<RawChange>> {
    let mut fields = output.split(|&byte| byte == 0);
    let mut changes = Vec::new();
    while let Some(header) = fields.next().filter(|header| !header.is_empty()) {
        let header = std::str::from_utf8(header)?;
        let parts: Vec<&str> = header.trim_start_matches(':').split(' ').collect();
        let [old_mode, new_mode, old_id, new_id, status] = parts[..] else {
            bail!("unexpected output of git diff: {header}");
        };
        let status = status.bytes().next().context("missing file status")?;
        let mut path = || -> Result<PathBuf> {
            let bytes = fields.next().context("missing file name")?;
            Ok(PathBuf::from(OsString::from_vec(bytes.to_vec())))
        };
        let old_path = path()?;
        let path = match status {
            b'R' | b'C' => path()?,
            _ => old_path.clone(),
        };
        changes.push(RawChange {
            old_mode: old_mode.to_owned(),
            new_mode: new_mode.to_owned(),
            old_id: old_id.to_owned(),
            new_id: new_id.to_owned(),
            status,
            old_path,
            path,
        });
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_output_with_a_rename_and_a_space() {
        let raw =
            b":100644 100644 aa bb R090\0old name.py\0new name.py\0:000000 100644 00 cc A\0x\0";
        let changes = parse_raw(raw).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].old_path, Path::new("old name.py"));
        assert_eq!(changes[0].path, Path::new("new name.py"));
        assert_eq!(changes[1].status, b'A');
        assert_eq!(changes[1].path, Path::new("x"));
    }

    #[test]
    fn missing_objects_are_an_error() {
        assert!(split_object_header("aa missing").is_err());
        assert_eq!(
            split_object_header("aa blob 12").unwrap(),
            ("aa", "blob", 12)
        );
    }
}
