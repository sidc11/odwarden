//! A temporary Git repository, isolated from the user's own Git settings.
#![allow(dead_code)] // Not every test file uses every helper.

pub mod ai;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub const PROGRAM: &str = env!("CARGO_BIN_EXE_odwarden");
pub const BAD_PYTHON: &str = "x = 1\ndef f(:\n    pass\n";

pub struct TestRepo {
    /// Holds the repository and everything else a test creates.
    pub temp: tempfile::TempDir,
    pub root: PathBuf,
}

pub struct Done {
    pub code: i32,
    /// Normal and error output together.
    pub text: String,
}

impl TestRepo {
    pub fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap().join("repo");
        fs::create_dir(&root).unwrap();
        let repo = Self { temp, root };
        // Two barriers against real AI calls: it is off, and the program is missing.
        repo.user_settings("[ai]\nprovider = \"none\"\n");
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.name", "Test"]);
        repo.git(&["config", "user.email", "test@example.com"]);
        // It runs in the background after a commit, and would change files meanwhile.
        repo.git(&["config", "maintenance.auto", "false"]);
        repo
    }

    /// A repository with one commit that holds `base.py`.
    pub fn with_commit() -> Self {
        let repo = Self::new();
        repo.write("base.py", "x = 1\n");
        repo.git(&["add", "."]);
        repo.git(&["commit", "-qm", "base"]);
        repo
    }

    pub fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// Replaces `~/.config/odwarden/odwarden.toml`.
    pub fn user_settings(&self, content: &str) {
        let folder = self.temp.path().join(".config/odwarden");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("odwarden.toml"), content).unwrap();
    }

    pub fn write_script(&self, path: &str, content: &str) {
        self.write(path, content);
        let path = self.root.join(path);
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap()
    }

    pub fn exists(&self, path: &str) -> bool {
        self.root.join(path).symlink_metadata().is_ok()
    }

    pub fn command(&self, program: &str, folder: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        // The tests may themselves run inside a Git hook.
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy();
            // Also inside a CI service, which must not look like the tested one.
            let of_ci = ["GIT_", "GITHUB_", "CI_", "ODWARDEN_", "ANTHROPIC_"];
            if of_ci.iter().any(|start| name.starts_with(start)) {
                command.env_remove(&*name);
            }
        }
        command
            .args(args)
            .current_dir(folder)
            .env_remove("VIRTUAL_ENV")
            .env("HOME", self.temp.path())
            .env("XDG_CONFIG_HOME", self.temp.path().join(".config"))
            .env("XDG_CACHE_HOME", self.temp.path().join(".cache"))
            .env("XDG_DATA_HOME", self.temp.path().join(".data"))
            .env("ODWARDEN_CLAUDE", self.temp.path().join("claude"))
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
    }

    /// Runs Git and expects it to work.
    pub fn git(&self, args: &[&str]) -> String {
        let done = self.try_git(args);
        assert_eq!(done.code, 0, "git {args:?}: {}", done.text);
        done.text
    }

    pub fn try_git(&self, args: &[&str]) -> Done {
        finish(self.command("git", &self.root, args))
    }

    pub fn odwarden(&self, args: &[&str]) -> Done {
        finish(self.command(PROGRAM, &self.root, args))
    }

    /// Checks the staged changes.
    pub fn check(&self) -> Done {
        self.odwarden(&["check"])
    }

    pub fn commits(&self) -> usize {
        let output = self.git(&["rev-list", "--all", "--count"]);
        output.trim().parse().unwrap()
    }
}

pub fn finish(mut command: Command) -> Done {
    let Output {
        status,
        stdout,
        stderr,
    } = command.output().unwrap();
    let text = String::from_utf8_lossy(&stdout) + String::from_utf8_lossy(&stderr);
    Done {
        code: status.code().unwrap_or(-1),
        text: text.into_owned(),
    }
}

/// Looks real, but is put together here so that this file holds no secret.
pub fn fake_token() -> String {
    ["ghp", "_", "q7Zk2Vw9Xb4Tn8Rm3Lc6", "Hd5Js1Pf0Gy7Bv2N"].concat()
}
