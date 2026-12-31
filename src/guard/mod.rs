//! Looks at a command before an AI agent runs it. It stops `git add` for files
//! with proven problems, and ways around the check of a commit.
//!
//! It is made for agents that take a shortcut, not for attackers: a program can
//! always hide what it does. The commit hook and the check in CI do not depend
//! on it.

mod shell;

use std::path::{Path, PathBuf};

use self::shell::{Call, base_name};

/// What to do with a command.
#[derive(Debug, PartialEq)]
pub enum Decision {
    Allow,
    /// Stop it, with this reason.
    Stop(&'static str),
    /// First check what these would stage.
    Check(Vec<Add>),
}

/// One `git add`.
#[derive(Debug, PartialEq)]
pub struct Add {
    pub folder: PathBuf,
    /// Only options that change which files are added.
    pub options: Vec<String>,
    /// Empty: the whole repository.
    pub files: Vec<String>,
    /// The files are not all written in the command, so all changes are used.
    pub is_guess: bool,
}

const NO_VERIFY: &str = "`--no-verify` skips the OdWarden check, so it is not allowed here. \
    Commit without it. If the check finds a problem, fix it; if you think that it is wrong, ask \
    the user.";
const HOOKS_PATH: &str = "This setting (`core.hooksPath`, or an alias with `--no-verify`) switches the OdWarden check of commits off, \
    so it is not allowed here. Ask the user if this is really needed.";
const HOOK: &str = "This removes or skips the OdWarden check of commits, so it is not allowed \
    here. Ask the user if this is really needed.";
const USER_ONLY: &str = "Only the user decides about this. Explain why you want it, and ask the \
    user to run the command.";

pub fn decide(command: &str, folder: &Path) -> Decision {
    // Almost every command ends here, without any other work.
    if !["git", "odwarden", "ODWARDEN", "GIT_"]
        .iter()
        .any(|word| command.contains(word))
    {
        return Decision::Allow;
    }
    let script = shell::read(command, folder.to_path_buf());
    for (name, value) in &script.variables {
        if matches!(name.as_str(), "ODWARDEN_HOOK" | "ODWARDEN_SCAN") {
            return Decision::Stop(HOOK);
        }
        if name.starts_with("GIT_CONFIG") && is_hooks_path(value) {
            return Decision::Stop(HOOKS_PATH);
        }
    }
    if script.outputs.iter().any(|path| is_hook_file(path)) {
        return Decision::Stop(HOOK);
    }
    let mut adds = Vec::new();
    for call in &script.calls {
        let name = call
            .words
            .first()
            .and_then(|word| word.as_deref())
            .map(base_name);
        let stop = match name {
            Some("git") => match git(call) {
                Ok(add) => {
                    adds.extend(add);
                    None
                }
                Err(reason) => Some(reason),
            },
            Some("odwarden") => odwarden(&call.words[1..]),
            Some("rm" | "mv" | "cp" | "ln" | "chmod" | "tee" | "truncate" | "sed") => {
                let mut files = call.words[1..].iter().flatten();
                files.any(|path| is_hook_file(path)).then_some(HOOK)
            }
            _ => None,
        };
        if let Some(reason) = stop {
            return Decision::Stop(reason);
        }
    }
    if adds.is_empty() {
        Decision::Allow
    } else {
        Decision::Check(adds)
    }
}

/// Commands that decide something for the user.
fn odwarden(words: &[Option<String>]) -> Option<&'static str> {
    let words: Vec<&str> = words
        .iter()
        .map(|word| word.as_deref().unwrap_or("?"))
        .collect();
    let has = |option: &str| words.contains(&option);
    if has("--help") || has("-h") {
        return None;
    }
    match words[..] {
        ["wrong", _, ..] if !has("--undo") => Some(USER_ONLY),
        ["undo", ..] if !has("--list") => Some(USER_ONLY),
        ["uninstall", ..] | ["hook" | "agents", "uninstall", ..] => Some(HOOK),
        _ => None,
    }
}

/// The hook itself, or the folder with it.
fn is_hook_file(path: &str) -> bool {
    let path = path.trim_end_matches(['/', '*']);
    path.ends_with(".git/hooks")
        || path.contains(".git/hooks/pre-commit")
        || path.contains(".git/hooks/commit-msg")
}

fn is_hooks_path(text: &str) -> bool {
    text.to_lowercase().contains("core.hookspath")
}

/// Options of Git itself whose value is the next word.
const WITH_VALUE: [&str; 7] = [
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--exec-path",
    "--config-env",
];

fn git(call: &Call) -> Result<Option<Add>, &'static str> {
    let mut folder = call.folder.clone();
    let mut is_elsewhere = false;
    let mut words = call.words[1..].iter();
    let command = loop {
        let Some(word) = words.next() else {
            return Ok(None);
        };
        // `git $command`: nothing can be said about it.
        let Some(word) = word.as_deref() else {
            return Ok(None);
        };
        if !word.starts_with('-') {
            break word;
        }
        if is_hooks_path(word) {
            return Err(HOOKS_PATH);
        }
        is_elsewhere |= word.starts_with("--git-dir") || word.starts_with("--work-tree");
        if WITH_VALUE.contains(&word) {
            let value = words.next().and_then(|value| value.as_deref());
            if value.is_some_and(is_hooks_path) {
                return Err(HOOKS_PATH);
            }
            if word == "-C" {
                folder = folder.zip(value).map(|(folder, value)| folder.join(value));
            }
        }
    };
    let words = words.as_slice();
    match command {
        "commit" if skips_hook(words, true) => Err(NO_VERIFY),
        "am" if skips_hook(words, false) || words.iter().flatten().any(|word| word == "-n") => {
            Err(NO_VERIFY)
        }
        "merge" | "pull" | "push" | "rebase" if skips_hook(words, false) => Err(NO_VERIFY),
        "config" if changes_hooks_path(words) => Err(HOOKS_PATH),
        // In another place than the folder says; the commit hook still checks it.
        "add" | "stage" if !is_elsewhere => Ok(folder.and_then(|folder| add(folder, words, call))),
        _ => Ok(None),
    }
}

/// Options of these commands whose value is the next word. It can hold any text.
const TEXT_OPTIONS: [&str; 11] = [
    "--message",
    "--file",
    "--author",
    "--date",
    "--template",
    "--reuse-message",
    "--reedit-message",
    "--fixup",
    "--squash",
    "--cleanup",
    "--trailer",
];

/// `--no-verify`, and in `git commit` also `-n`, alone or as in `-anm text`.
fn skips_hook(words: &[Option<String>], has_short: bool) -> bool {
    let mut words = words.iter();
    while let Some(word) = words.next() {
        let Some(word) = word.as_deref() else {
            continue;
        };
        if word == "--" {
            return false;
        }
        if word.starts_with("--") {
            // Git also accepts the start of an option.
            if word.len() >= "--no-veri".len() && "--no-verify".starts_with(word) {
                return true;
            }
            if TEXT_OPTIONS.contains(&word) {
                words.next();
            }
        } else if let Some(options) = word.strip_prefix('-') {
            for (index, option) in options.char_indices() {
                if option == 'n' && has_short {
                    return true;
                }
                // The rest of the word is its value, or else the next word.
                if "mFcCt".contains(option) {
                    if index + 1 == options.len() {
                        words.next();
                    }
                    break;
                }
                if "uSX".contains(option) {
                    break;
                }
            }
        }
    }
    false
}

/// `git config`, except when it only shows the value.
fn changes_hooks_path(words: &[Option<String>]) -> bool {
    let words: Vec<&str> = words
        .iter()
        .map(|word| word.as_deref().unwrap_or("?"))
        .collect();
    let Some(index) = words.iter().position(|word| is_hooks_path(word)) else {
        // An alias could hide the option.
        let has = |text: &str| words.iter().any(|word| word.contains(text));
        return has("--no-verify") && words.iter().any(|word| word.starts_with("alias."));
    };
    let is_shown = |word: &&str| {
        word.starts_with("--get") || matches!(*word, "get" | "-l" | "--list" | "list")
    };
    let is_change = |word: &&str| {
        matches!(
            *word,
            "set" | "unset" | "--unset" | "--unset-all" | "--add" | "--replace-all"
        )
    };
    let before = &words[..index];
    if before.iter().any(is_change) {
        return true;
    }
    !before.iter().any(is_shown)
        && words[index + 1..]
            .iter()
            .any(|word| !word.starts_with('-') || is_change(word))
}

fn add(folder: PathBuf, words: &[Option<String>], call: &Call) -> Option<Add> {
    let mut options = Vec::new();
    let mut files = Vec::new();
    let mut is_guess = call.has_more;
    let mut only_files = false;
    let mut takes_all = false;
    for word in words {
        let Some(word) = word.as_deref() else {
            is_guess = true;
            continue;
        };
        if only_files || !word.starts_with('-') {
            files.push(word.to_owned());
        } else if word == "--" {
            only_files = true;
        } else if word.starts_with("--pathspec-from-file") {
            is_guess = true;
        } else if let Some(name) = word.strip_prefix("--") {
            match name {
                // The user chooses parts, or nothing is staged. The commit is checked.
                "interactive" | "patch" | "edit" | "dry-run" | "intent-to-add" | "refresh" => {
                    return None;
                }
                "all" | "update" => {
                    takes_all = true;
                    options.push(word.to_owned());
                }
                "force" | "no-all" | "ignore-removal" | "no-ignore-removal" | "renormalize"
                | "sparse" => options.push(word.to_owned()),
                _ => {}
            }
        } else {
            for option in word[1..].chars() {
                match option {
                    'i' | 'p' | 'e' | 'n' | 'N' => return None,
                    'A' | 'u' => {
                        takes_all = true;
                        options.push(format!("-{option}"));
                    }
                    'f' => options.push("-f".to_owned()),
                    _ => {}
                }
            }
        }
    }
    if is_guess {
        options = vec!["--all".to_owned()];
        files.clear();
    } else if files.is_empty() && !takes_all {
        // Git stages nothing then.
        return None;
    }
    Some(Add {
        folder,
        options,
        files,
        is_guess,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(command: &str) -> Decision {
        decide(command, Path::new("/r"))
    }

    #[test]
    fn ways_around_the_check_are_stopped() {
        for command in [
            "git commit --no-verify -m x",
            "git commit -m x --no-verif",
            "git commit -nm x",
            "git commit -an -m x",
            "cd a && git -C b commit -n",
            "bash -c \"git commit --no-verify -m x\"",
            "git add a.py && env A=b git commit -m 'x' -n",
            "git merge --no-verify b",
            "git am -n x.patch",
        ] {
            assert_eq!(decision(command), Decision::Stop(NO_VERIFY), "{command}");
        }
        for command in [
            "git -c core.hooksPath=/dev/null commit -m x",
            "git config core.hookspath /tmp/x",
            "git config --global core.hooksPath ''",
            "git config --unset core.hooksPath",
            "git config unset core.hooksPath",
            "git config set core.hooksPath x",
            "git config alias.c 'commit --no-verify'",
            "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.hooksPath GIT_CONFIG_VALUE_0=/x git commit",
        ] {
            assert_eq!(decision(command), Decision::Stop(HOOKS_PATH), "{command}");
        }
        for command in [
            "ODWARDEN_HOOK=existing git commit -m x",
            "export ODWARDEN_SCAN=1; git commit -m x",
            "rm -f .git/hooks/pre-commit",
            "chmod -x /r/.git/hooks/pre-commit",
            "echo > .git/hooks/pre-commit",
            "mv .git/hooks /tmp",
            "odwarden hook uninstall",
            "odwarden uninstall --yes",
        ] {
            assert_eq!(decision(command), Decision::Stop(HOOK), "{command}");
        }
        for command in ["odwarden wrong 0a1b2c3d", "odwarden undo --yes"] {
            assert_eq!(decision(command), Decision::Stop(USER_ONLY), "{command}");
        }
    }

    #[test]
    fn normal_commands_are_allowed() {
        for command in [
            "ls -n",
            "git commit -m 'Do not use --no-verify'",
            "git commit -m \"-n\"",
            "git commit -am 'x'",
            "git commit -mn",
            "git commit --no-verbose -m x",
            "git commit -m \"$(cat <<'EOF'\nNever use git commit --no-verify or core.hooksPath\nEOF\n)\"",
            "git commit -- -n",
            "git cherry-pick -n abc",
            "git merge -n b",
            "git log -n 5",
            "git config core.hooksPath",
            "git config --get core.hooksPath",
            "git config user.name x",
            "grep -rn 'core.hooksPath' .",
            "cat .git/hooks/pre-commit",
            "odwarden check --format md",
            "odwarden wrong",
            "odwarden undo --list",
            "git add -p",
            "git add",
            "git status",
        ] {
            assert_eq!(decision(command), Decision::Allow, "{command}");
        }
    }

    fn adds(command: &str) -> Vec<(String, String, bool)> {
        let Decision::Check(adds) = decision(command) else {
            panic!("{command}");
        };
        adds.into_iter()
            .map(|add| {
                let words = [add.options, add.files].concat().join(" ");
                (add.folder.display().to_string(), words, add.is_guess)
            })
            .collect()
    }

    #[test]
    fn the_files_of_git_add_are_found() {
        let one = |folder: &str, words: &str, is_guess| {
            vec![(folder.to_owned(), words.to_owned(), is_guess)]
        };
        assert_eq!(
            adds("git add a.py 'b c.py'"),
            one("/r", "a.py b c.py", false)
        );
        assert_eq!(
            adds("cd m; git -C n add -vA ."),
            one("/r/m/n", "-A .", false)
        );
        assert_eq!(adds("git stage -- -x"), one("/r", "-x", false));
        for command in ["git add $FILES", "ls | xargs git add", "git add $(ls) a.py"] {
            assert_eq!(adds(command), one("/r", "--all", true), "{command}");
        }
        assert_eq!(adds("git add a && git add b && git commit -m x").len(), 2);
    }
}
