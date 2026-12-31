//! Installs the `pre-commit` hook, and the optional `commit-msg` hook, next to whatever is already there.
//!
//! - No hook yet: a small script is written.
//! - An executable shell script: a marked block is inserted at its top. The
//!   block runs the same file again without the block, so the existing hook
//!   sees its normal name, folder and arguments.
//! - Anything else (a program, a link, a hook that is switched off): it is
//!   renamed and called by the small script.

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::{Repo, path_from_line};
use crate::files;

const BEGIN: &[u8] = b"# >>> odwarden >>>\n";
const END: &[u8] = b"# <<< odwarden <<<\n";
const SHEBANG: &[u8] = b"#!/bin/sh\n";

/// The hooks that OdWarden can install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Checks the staged content.
    Commit,
    /// Checks the commit message.
    Message,
}

impl Kind {
    fn file(self) -> &'static str {
        match self {
            Self::Commit => "pre-commit",
            Self::Message => "commit-msg",
        }
    }

    fn command(self) -> &'static [u8] {
        match self {
            Self::Commit => b"check --staged",
            Self::Message => b"message check \"$1\"",
        }
    }
}

pub struct HookFile {
    kind: Kind,
    path: PathBuf,
    /// The hooks folder is outside this repository, so others may use it.
    is_shared: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Installed {
    New,
    WithExisting,
    Refreshed,
    /// It was installed already, in exactly this form.
    Unchanged,
}

/// What [`HookFile::install`] will write.
pub struct Plan {
    pub kind: Installed,
    content: Vec<u8>,
    mode: u32,
    /// The existing hook gets another name first.
    renames: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Installed,
    NotExecutable,
    OtherHook,
    Missing,
}

/// How the block starts the hook that was there before.
#[derive(Clone, Copy)]
enum Existing {
    None,
    /// In the same file, below the block.
    Inline,
    /// In a renamed file.
    Renamed,
}

impl HookFile {
    pub fn locate(repo: &Repo, kind: Kind) -> Result<Self> {
        // `--git-path` knows about `core.hooksPath` and linked worktrees.
        let folder = path_from_line(repo.git(["rev-parse", "--git-path", "hooks"])?);
        let common = path_from_line(repo.git(["rev-parse", "--git-common-dir"])?);
        let folder = repo.root.join(folder);
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let is_shared = !real(&folder).starts_with(real(&repo.root))
            && !real(&folder).starts_with(real(&repo.root.join(common)));
        Ok(Self {
            kind,
            path: folder.join(kind.file()),
            is_shared,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn original(&self) -> PathBuf {
        self.path
            .with_file_name(format!("{}.odwarden-original", self.kind.file()))
    }

    /// The current hook, or `None` when there is none. Links are not followed.
    fn read(&self) -> Result<Option<Vec<u8>>> {
        let Ok(data) = self.path.symlink_metadata() else {
            return Ok(None);
        };
        if data.is_symlink() {
            return Ok(Some(Vec::new()));
        }
        fs::read(&self.path)
            .map(Some)
            .with_context(|| format!("cannot read {}", self.path.display()))
    }

    pub fn status(&self) -> Result<Status> {
        Ok(match self.read()? {
            None => Status::Missing,
            Some(content) if split(&content).is_none() => Status::OtherHook,
            Some(_) if !is_executable(&self.path) => Status::NotExecutable,
            Some(_) => Status::Installed,
        })
    }

    /// Whether other repositories may use the same hooks folder.
    pub fn is_shared(&self) -> bool {
        self.is_shared
    }

    /// Decides what to do, without changing anything.
    pub fn plan(&self, program: &Path) -> Result<Plan> {
        let plan = |kind, content, mode, renames| Plan {
            kind,
            content,
            mode,
            renames,
        };
        let Some(content) = self.read()? else {
            let own = script(self.kind, program, Existing::None);
            return Ok(plan(Installed::New, own, 0o755, false));
        };
        if let Some((before, after)) = split(&content) {
            let existing = if !is_only_ours(before, after) {
                Existing::Inline
            } else if self.original().symlink_metadata().is_ok() {
                Existing::Renamed
            } else {
                Existing::None
            };
            let updated = [before, &block(self.kind, program, existing), after].concat();
            let mode = self.mode()?;
            let kind = if updated == content && mode & 0o100 != 0 {
                Installed::Unchanged
            } else {
                Installed::Refreshed
            };
            return Ok(plan(kind, updated, mode | 0o100, false));
        }
        let (shebang, body) = content.split_at(first_line(&content).len());
        if is_executable(&self.path) && has_shell_shebang(&content) && !body.is_empty() {
            let updated = [shebang, &block(self.kind, program, Existing::Inline), body].concat();
            return Ok(plan(Installed::WithExisting, updated, self.mode()?, false));
        }
        let original = self.original();
        if original.symlink_metadata().is_ok() {
            bail!(
                "an older saved hook is in the way: {}\nCheck it, then move or delete it and \
                 install again",
                original.display()
            );
        }
        let own = script(self.kind, program, Existing::Renamed);
        Ok(plan(Installed::WithExisting, own, 0o755, true))
    }

    pub fn install(&self, program: &Path, allow_shared: bool) -> Result<Installed> {
        if self.is_shared && !allow_shared {
            bail!(
                "Git uses a hooks folder outside this repository (core.hooksPath): {}\nEvery \
                 repository that uses it would be checked. Run `odwarden hook install --shared` \
                 if you want that",
                self.path.parent().unwrap_or(&self.path).display()
            );
        }
        let plan = self.plan(program)?;
        if plan.kind == Installed::Unchanged {
            return Ok(plan.kind);
        }
        let folder = self.path.parent().context("the hook has no folder")?;
        fs::create_dir_all(folder)
            .with_context(|| format!("cannot create {}", folder.display()))?;
        if plan.renames {
            let original = self.original();
            fs::rename(&self.path, &original)
                .with_context(|| format!("cannot rename {}", self.path.display()))?;
            if let Err(error) = self.write(&plan.content, plan.mode) {
                // Never leave the repository without the user's own hook.
                let _ = fs::rename(&original, &self.path);
                return Err(error);
            }
        } else {
            self.write(&plan.content, plan.mode)?;
        }
        Ok(plan.kind)
    }

    /// Returns `false` when there was nothing to remove.
    pub fn uninstall(&self) -> Result<bool> {
        let Some(content) = self.read()? else {
            return Ok(false);
        };
        let Some((before, after)) = split(&content) else {
            return Ok(false);
        };
        if !is_only_ours(before, after) {
            self.write(&[before, after].concat(), self.mode()?)?;
        } else if self.original().symlink_metadata().is_ok() {
            fs::rename(self.original(), &self.path)
                .with_context(|| format!("cannot restore {}", self.path.display()))?;
        } else {
            fs::remove_file(&self.path)
                .with_context(|| format!("cannot remove {}", self.path.display()))?;
        }
        Ok(true)
    }

    fn mode(&self) -> Result<u32> {
        Ok(fs::metadata(&self.path)?.permissions().mode() & 0o7777)
    }

    /// Replaces the hook in one step: a commit never sees half a file.
    fn write(&self, content: &[u8], mode: u32) -> Result<()> {
        files::replace(&self.path, content, mode)
    }
}

/// Splits a hook into the parts before and after the block.
fn split(content: &[u8]) -> Option<(&[u8], &[u8])> {
    let begin = find(content, BEGIN)?;
    let end = begin + find(&content[begin..], END)? + END.len();
    Some((&content[..begin], &content[end..]))
}

fn find(content: &[u8], part: &[u8]) -> Option<usize> {
    content
        .windows(part.len())
        .position(|window| window == part)
}

/// Whether the file holds nothing except what [`script`] wrote.
fn is_only_ours(before: &[u8], after: &[u8]) -> bool {
    before == SHEBANG && after.is_empty()
}

fn script(kind: Kind, program: &Path, existing: Existing) -> Vec<u8> {
    [SHEBANG, &block(kind, program, existing)].concat()
}

fn block(kind: Kind, program: &Path, existing: Existing) -> Vec<u8> {
    let run_original = format!(
        "  odwarden_original=\"$(dirname \"$0\")/{}.odwarden-original\"
  if [ -x \"$odwarden_original\" ]; then \"$odwarden_original\" \"$@\" || exit $?; fi\n",
        kind.file()
    );
    let run_existing: &[u8] = match existing {
        Existing::None => b"",
        Existing::Inline => b"  ODWARDEN_HOOK=existing \"$0\" \"$@\" || exit $?\n",
        Existing::Renamed => run_original.as_bytes(),
    };
    [
        BEGIN,
        b"# Added by `odwarden hook install`. Remove it with `odwarden hook uninstall`.
if [ \"${ODWARDEN_HOOK:-}\" != existing ]; then\n",
        run_existing,
        b"  odwarden_program=",
        &shell_quote(program),
        b"
  [ -x \"$odwarden_program\" ] || odwarden_program=$(command -v odwarden) || {
    echo \"OdWarden is not installed any more, so this commit was not checked.\" >&2
    echo \"Install it again, or delete the odwarden block in: $0\" >&2
    exit 1
  }
  \"$odwarden_program\" ",
        kind.command(),
        b"
  exit $?
fi
unset ODWARDEN_HOOK\n",
        END,
    ]
    .concat()
}

fn shell_quote(path: &Path) -> Vec<u8> {
    let mut quoted = vec![b'\''];
    for &byte in path.as_os_str().as_bytes() {
        if byte == b'\'' {
            quoted.extend(b"'\\''");
        } else {
            quoted.push(byte);
        }
    }
    quoted.push(b'\'');
    quoted
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|data| data.permissions().mode() & 0o111 != 0)
}

/// The first line with its line ending; empty when the file has only one line.
fn first_line(content: &[u8]) -> &[u8] {
    let end = content.iter().position(|&byte| byte == b'\n');
    end.map_or(&[], |end| &content[..=end])
}

fn has_shell_shebang(content: &[u8]) -> bool {
    let line = String::from_utf8_lossy(first_line(content));
    let Some(command) = line.trim_end().strip_prefix("#!") else {
        return false;
    };
    let mut words = command
        .split_whitespace()
        .map(|word| word.rsplit('/').next().unwrap_or(word));
    let program = match words.next() {
        Some("env") => words.next(),
        other => other,
    };
    matches!(
        program,
        Some("sh" | "bash" | "dash" | "ash" | "ksh" | "zsh")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_scripts_are_recognised() {
        for line in ["#!/bin/sh", "#! /bin/bash -e", "#!/usr/bin/env zsh"] {
            assert!(has_shell_shebang(format!("{line}\nx").as_bytes()), "{line}");
        }
        for line in ["#!/usr/bin/env python3", "#!/usr/bin/fish", "echo", ""] {
            assert!(
                !has_shell_shebang(format!("{line}\nx").as_bytes()),
                "{line}"
            );
        }
        assert!(!has_shell_shebang(b"#!/bin/sh"));
    }

    #[test]
    fn paths_are_quoted_for_the_shell() {
        assert_eq!(shell_quote(Path::new("/a b/it's")), b"'/a b/it'\\''s'");
    }

    #[test]
    fn the_block_can_be_taken_out_again() {
        let hook = [
            b"#!/bin/bash\n".as_slice(),
            &block(Kind::Commit, Path::new("/x"), Existing::Inline),
            b"echo hi\n",
        ]
        .concat();
        let (before, after) = split(&hook).unwrap();
        assert_eq!([before, after].concat(), b"#!/bin/bash\necho hi\n");
        assert!(!is_only_ours(before, after));
    }
}
