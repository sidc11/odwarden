//! The commands around the check: `add`, `commit`, `fix`, `undo`, `explain`, and
//! what AI agents use. A fake program takes the place of Claude Code.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Stdio;

use common::{BAD_PYTHON, Done, PROGRAM, TestRepo, fake_token, finish};
use serde_json::{Value, json};

fn passes(done: &Done, text: &str) {
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(done.text.contains(text), "{text}: {}", done.text);
}

fn blocks(done: &Done, text: &str) {
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(done.text.contains(text), "{text}: {}", done.text);
}

/// Replaces the program that OdWarden starts for AI work.
fn claude(repo: &TestRepo, script: &str) {
    let path = repo.temp.path().join("claude");
    fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Runs OdWarden in a terminal, with this input.
fn in_terminal(repo: &TestRepo, args: &str, input: &str) -> Done {
    let line = format!("'{PROGRAM}' {args}");
    let mut command = repo.command("script", &repo.root, &["-qec", &line, "/dev/null"]);
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    drop(stdin);
    Done {
        code: output.status.code().unwrap(),
        text: String::from_utf8_lossy(&output.stdout).replace('\r', ""),
    }
}

/// What the guard answers: the reason why a command is stopped.
fn guard_in(repo: &TestRepo, folder: &Path, command: &str) -> Option<String> {
    let mut program = repo.command(PROGRAM, folder, &["guard"]);
    program.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = program.spawn().unwrap();
    let call = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": folder,
                      "tool_input": {"command": command}});
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(call.to_string().as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{command}");
    if output.stdout.is_empty() {
        return None;
    }
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    let answer = &answer["hookSpecificOutput"];
    assert_eq!(answer["hookEventName"], "PreToolUse");
    assert_eq!(answer["permissionDecision"], "deny");
    Some(answer["permissionDecisionReason"].as_str().unwrap().into())
}

fn guard(repo: &TestRepo, command: &str) -> Option<String> {
    guard_in(repo, &repo.root, command)
}

fn staged(repo: &TestRepo) -> String {
    repo.git(&["diff", "--cached", "--name-only"])
}

#[test]
fn add_stages_only_files_that_pass() {
    let repo = TestRepo::with_commit();
    repo.write("bad.py", BAD_PYTHON);
    repo.write("good.py", "x = 1\n");
    let objects = repo.git(&["count-objects"]);
    blocks(
        &repo.odwarden(&["add", "bad.py", "good.py"]),
        "Nothing was staged",
    );
    assert_eq!(staged(&repo), "");
    // Nothing of the refused files stays in the repository.
    assert_eq!(repo.git(&["count-objects"]), objects);
    passes(&repo.odwarden(&["add", "good.py"]), "Staged.");
    assert_eq!(staged(&repo), "good.py\n");
    // Another bad file that is staged already is not the question here.
    repo.git(&["add", "bad.py"]);
    repo.write("sub/more.py", "x = 1\n");
    let folder = repo.root.join("sub");
    passes(
        &finish(repo.command(PROGRAM, &folder, &["add", "."])),
        "1 file checked",
    );
    assert_eq!(staged(&repo), "bad.py\ngood.py\nsub/more.py\n");
    assert_eq!(repo.odwarden(&["add", "missing.py"]).code, 2);
}

#[test]
fn commit_shows_a_summary_and_the_hook_uses_its_result() {
    let repo = TestRepo::with_commit();
    repo.user_settings("");
    // Every question is noted. The answers cannot be used, so none is saved. An
    // error would stop the questions that did not start yet: a random number.
    claude(&repo, "echo x >> \"$HOME/asked\"");
    repo.odwarden(&["hook", "install"]);
    repo.write(
        "shop/models/a.py",
        "def f(self):\n    self.sudo().unlink()\n",
    );
    repo.git(&["add", "."]);
    let asked = || {
        let text = fs::read_to_string(repo.temp.path().join("asked"));
        text.unwrap_or_default().lines().count()
    };
    let done = repo.odwarden(&["commit", "-m", "Clean up", "-m", "More text"]);
    passes(&done, "already checked by `odwarden commit`");
    for text in [
        "This commit: 1 file, 2 lines added",
        "shop: 1 new (Python code)",
        "skips the access rights: shop/models/a.py:2",
        "deleting data: shop/models/a.py:2",
    ] {
        assert!(done.text.contains(text), "{text}: {}", done.text);
    }
    assert_eq!(
        repo.git(&["log", "-1", "--format=%B"]),
        "Clean up\n\nMore text\n\n"
    );
    let once = asked();
    assert!(once > 0);
    // The same without `odwarden commit` asks as often: the hook did not ask before.
    repo.write(
        "shop/models/a.py",
        "def g(self):\n    self.sudo().unlink()\n",
    );
    repo.git(&["commit", "-qam", "x"]);
    assert_eq!(asked(), 2 * once);
}

#[test]
fn the_hook_does_not_believe_a_result_for_other_content() {
    let repo = TestRepo::with_commit();
    repo.odwarden(&["hook", "install"]);
    repo.write("bad.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    let commits = repo.commits();
    blocks(&repo.odwarden(&["commit", "-m", "x"]), "commit blocked");
    for scan in ["1", "2", "99", "x"] {
        let mut commit = repo.command("git", &repo.root, &["commit", "-m", "x"]);
        commit.env("ODWARDEN_SCAN", scan);
        blocks(&finish(commit), "commit blocked");
    }
    // An older hook of the user can stage something after the check.
    repo.write("bad.py", "x = 1\n");
    repo.git(&["add", "."]);
    repo.write_script(
        ".git/hooks/pre-commit.new",
        "#!/bin/sh\nprintf 'def f(:\\n' > late.py\ngit add late.py\n",
    );
    repo.odwarden(&["hook", "uninstall"]);
    fs::rename(
        repo.root.join(".git/hooks/pre-commit.new"),
        repo.root.join(".git/hooks/pre-commit"),
    )
    .unwrap();
    repo.odwarden(&["hook", "install"]);
    blocks(&repo.odwarden(&["commit", "-m", "x"]), "late.py:1");
    assert_eq!(repo.commits(), commits);
}

#[test]
fn the_report_has_only_confirmed_problems_and_git_ignores_it() {
    let repo = TestRepo::with_commit();
    repo.write("bad.py", BAD_PYTHON);
    repo.write("token.py", format!("t = '{}'\n", fake_token()));
    repo.git(&["add", "."]);
    blocks(&repo.check(), "2 blockers");
    let report = repo.read(".odwarden/report.md");
    assert!(report.contains("- [ ] **BLOCKER** `bad.py:2` (syntax/python"));
    assert!(!report.contains(&fake_token()) && !report.contains("AI review"));
    assert!(!repo.git(&["status", "--short"]).contains(".odwarden"));
    repo.git(&["rm", "-qf", "bad.py", "token.py"]);
    passes(&repo.check(), "passed");
    assert!(
        repo.read(".odwarden/report.md")
            .contains("No confirmed problems.")
    );
    // A link in the repository must not lead to another file.
    let other = repo.temp.path().join("other");
    fs::write(&other, "own").unwrap();
    fs::remove_file(repo.root.join(".odwarden/report.md")).unwrap();
    symlink(&other, repo.root.join(".odwarden/report.md")).unwrap();
    repo.check();
    assert_eq!(fs::read_to_string(&other).unwrap(), "own");
}

#[test]
fn a_problem_is_explained_without_ai() {
    let repo = TestRepo::with_commit();
    repo.write("bad.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    let text = repo.check().text;
    let start = text.find("   [").unwrap() + 4;
    let done = repo.odwarden(&["explain", &text[start..start + 8]]);
    for part in [
        "bad.py:2",
        "Why this is a problem",
        "What could go wrong",
        "Bad\n",
        "Good\n",
    ] {
        passes(&done, part);
    }
    passes(
        &repo.odwarden(&["explain", "odoo-security/dont-over-sudo"]),
        "https://github.com/",
    );
    assert_eq!(repo.odwarden(&["explain", "00000000"]).code, 2);
    assert_eq!(repo.odwarden(&["explain", "no/rule"]).code, 2);
}

/// Everything that `undo` promises: the index, and every file with its content,
/// rights and links.
fn everything(repo: &TestRepo) -> (String, BTreeMap<String, String>) {
    let mut files = BTreeMap::new();
    let mut todo = vec![repo.root.clone()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(&repo.root).unwrap().display().to_string();
            if name == ".git" || name == ".odwarden" {
                continue;
            }
            let data = path.symlink_metadata().unwrap();
            let state = if data.is_symlink() {
                format!("-> {}", fs::read_link(&path).unwrap().display())
            } else if data.is_dir() {
                todo.push(path);
                "folder".to_owned()
            } else {
                let mode = data.permissions().mode();
                format!("{mode:o} {:?}", fs::read(&path).unwrap())
            };
            files.insert(name, state);
        }
    }
    let index = repo.git(&["ls-files", "--stage", "--debug"]);
    // Times and numbers of files on disk are not part of the promise.
    let index: Vec<&str> = index.lines().filter(|l| !l.starts_with("  ")).collect();
    let status = repo.git(&["status", "--porcelain=v2", "--ignored"]);
    let status = status.replace("! .odwarden/\n", "");
    (index.join("\n") + &status, files)
}

/// A bad staged file, and every kind of change next to it.
fn messy_repo() -> TestRepo {
    let repo = TestRepo::with_commit();
    repo.user_settings("");
    repo.git(&["config", "core.autocrlf", "input"]);
    repo.write(".gitignore", "*.log\n");
    for name in [
        "clean",
        "gone",
        "both",
        "only_disk",
        "link",
        "mode",
        "untouched",
    ] {
        repo.write(&format!("m/{name}.py"), format!("{name} = 1\n"));
    }
    repo.write("m/deep/er/clean.py", "x = 1\n");
    repo.write("m/lines.py", "a = 1\r\nb = 2\r\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "more"]);
    repo.write("bad.py", BAD_PYTHON);
    repo.write("m/both.py", "both = 2\n");
    repo.git(&["add", "."]);
    repo.write("m/both.py", "both = 3\n");
    repo.write("m/only_disk.py", "only_disk = 2\n");
    repo.git(&["mv", "m/mode.py", "m/moved.py"]);
    fs::remove_file(repo.root.join("m/gone.py")).unwrap();
    repo.write("new file é.py", "new = 1\n");
    repo.write_script("tool.sh", "#!/bin/sh\n");
    symlink("m/clean.py", repo.root.join("own_link")).unwrap();
    repo.write("later.py", "later = 1\n");
    repo.git(&["add", "-N", "later.py"]);
    repo.write("own.log", "private\n");
    repo
}

/// Changes nearly everything in that repository.
const EDITS: &str = r#"printf 'x = 1\n' > bad.py
echo changed > m/clean.py; echo changed > m/both.py; echo back > m/gone.py
echo changed > m/only_disk.py; echo changed > 'new file é.py'; echo changed > m/lines.py
rm m/link.py; ln -s /etc/passwd m/link.py
rm -r m/deep; ln -s "$HOME" m/deep
rm own_link tool.sh; mkdir -p tool.sh; echo x > tool.sh/inside; chmod 755 m/untouched.py
mkdir -p fresh/folder; echo x > fresh/folder/a.py; echo x > fresh.py
: > .gitignore
git add -A; git rm -q --cached base.py; echo x > unstaged.py"#;

#[test]
fn undo_restores_staged_unstaged_and_new_files_exactly() {
    let repo = messy_repo();
    fs::create_dir(repo.temp.path().join("er")).unwrap();
    fs::write(repo.temp.path().join("er/clean.py"), "outside\n").unwrap();
    let before = everything(&repo);
    claude(&repo, EDITS);
    let done = in_terminal(&repo, "fix", "");
    assert!(done.text.contains("Checking again"), "{}", done.text);
    let after = everything(&repo);
    assert_ne!(after.0, before.0);
    assert_ne!(after.1, before.1);

    let list = repo.odwarden(&["undo", "--list"]);
    passes(&list, "1  before `odwarden fix`");
    // It shows what happens, and needs an answer.
    let asked = in_terminal(&repo, "undo", "n\n");
    blocks(&asked, "Nothing was changed");
    for text in [
        "restore m/clean.py",
        "delete  fresh/folder/a.py",
        "what is staged",
    ] {
        assert!(asked.text.contains(text), "{text}: {}", asked.text);
    }
    assert!(!asked.text.contains("own.log"), "{}", asked.text);
    assert_eq!(repo.odwarden(&["undo"]).code, 2);
    assert_eq!(everything(&repo), after);

    passes(&in_terminal(&repo, "undo", "y\n"), "Restored");
    assert_eq!(everything(&repo), before);
    let outside = fs::read_to_string(repo.temp.path().join("er/clean.py"));
    assert_eq!(outside.unwrap(), "outside\n");
    // And back again.
    passes(&repo.odwarden(&["undo", "--yes"]), "Restored");
    assert_eq!(everything(&repo), after);
    // The first restore point is still there.
    passes(&repo.odwarden(&["undo", "3", "--yes"]), "Restored");
    assert_eq!(everything(&repo), before);
    // Other content on top of another commit would be a mess.
    repo.git(&["commit", "-qm", "x", "--allow-empty", "--no-verify"]);
    let state = everything(&repo);
    assert_eq!(repo.odwarden(&["undo", "--yes"]).code, 2);
    assert_eq!(everything(&repo), state);
}

#[test]
fn undo_works_before_the_first_commit() {
    let repo = TestRepo::new();
    repo.user_settings("");
    repo.write("a/bad.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    let before = everything(&repo);
    claude(&repo, "echo 'x = 1' > a/bad.py; git add .; echo > b.py");
    in_terminal(&repo, "fix", "");
    passes(&repo.odwarden(&["undo", "--yes"]), "Restored");
    assert_eq!(everything(&repo), before);
}

#[test]
fn fix_repairs_checks_again_and_the_commit_works() {
    let repo = TestRepo::with_commit();
    repo.user_settings("");
    repo.odwarden(&["hook", "install"]);
    repo.write("bad.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    blocks(&repo.odwarden(&["commit", "-m", "x"]), "commit blocked");
    // Without a terminal nobody can approve the edits.
    assert_eq!(repo.odwarden(&["fix"]).code, 2);
    assert_eq!(in_terminal(&repo, "fix", "").code, 2);
    assert!(
        repo.odwarden(&["undo", "--list"])
            .text
            .contains("no restore points")
    );

    claude(&repo, "printf '%s\\n' \"$@\" > \"$HOME/args\"");
    blocks(&in_terminal(&repo, "fix", ""), "Nothing was changed");
    let args = fs::read_to_string(repo.temp.path().join("args")).unwrap();
    assert!(args.starts_with("--permission-mode\nmanual\n"), "{args}");
    assert!(args.contains(".odwarden/report.md"), "{args}");

    claude(
        &repo,
        "[ -t 0 ] && printf 'def f():\\n    pass\\n' > bad.py",
    );
    passes(&in_terminal(&repo, "fix", ""), "passed (1 file checked)");
    // Nothing is staged or committed for the user.
    assert!(repo.git(&["show", ":bad.py"]).contains("def f(:"));
    assert_eq!(repo.commits(), 1);
    repo.user_settings("[ai]\nprovider = \"none\"\n");
    passes(&repo.odwarden(&["add", "bad.py"]), "Staged.");
    passes(&repo.odwarden(&["commit", "-m", "x"]), "already checked");
    assert_eq!(repo.commits(), 2);
    assert_eq!(in_terminal(&repo, "fix", "").code, 2, "the AI is off");
}

#[test]
fn the_guard_stops_git_add_for_a_bad_file() {
    let repo = TestRepo::with_commit();
    repo.write("bad.py", BAD_PYTHON);
    repo.write("good.py", "x = 1\n");
    for command in [
        "git add bad.py",
        "git add -A",
        "git add .",
        "git add *.py",
        "git add $FILES",
        "cd .. && git -C repo add bad.py && git commit -m x",
    ] {
        let reason = guard(&repo, command).unwrap_or_else(|| panic!("{command}"));
        assert!(reason.contains("`bad.py:2`"), "{command}: {reason}");
        assert!(reason.contains("nothing was staged"), "{reason}");
    }
    assert_eq!(staged(&repo), "");
    for command in [
        "git add good.py",
        "git add missing.py",
        "git commit -m x",
        "ls",
    ] {
        assert_eq!(guard(&repo, command), None, "{command}");
    }
    // It is no scan: nothing is saved and no report is written.
    assert!(!repo.exists(".odwarden"));
    repo.write("sub/x.py", "x = 1\n");
    assert_eq!(guard_in(&repo, &repo.root.join("sub"), "git add ."), None);
    assert_eq!(guard_in(&repo, repo.temp.path(), "git add bad.py"), None);
    let reason = guard(&repo, "git commit --no-verify -m x").unwrap();
    assert!(reason.contains("--no-verify"));
}

/// Exit code 2 would stop every command of the agent.
#[test]
fn an_error_of_the_guard_does_not_stop_the_command() {
    let repo = TestRepo::with_commit();
    repo.write("odwarden.toml", "[policy]\nblock_on = 1\n");
    let call = json!({"tool_name": "Bash", "cwd": repo.root,
                      "tool_input": {"command": "git add odwarden.toml"}});
    for input in [call.to_string(), "no json".into(), String::new()] {
        let mut program = repo.command(PROGRAM, &repo.root, &["guard"]);
        program.stdin(Stdio::piped()).stderr(Stdio::piped());
        let mut child = program.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{input}");
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn agent_files_keep_everything_of_the_user() {
    let repo = TestRepo::with_commit();
    let settings = "{\n  \"permissions\": {\"allow\": [\"Bash(ls:*)\"]},\n  \"hooks\": {\n    \
                    \"PreToolUse\": [\n      {\"matcher\": \"Edit\", \"hooks\": []}\n    ]\n  },\n  \
                    \"a\": 1\n}\n";
    repo.write(".claude/settings.json", settings);
    repo.write("CLAUDE.md", "# Own rules\n");
    symlink("CLAUDE.md", repo.root.join("AGENTS.md")).unwrap();
    passes(&repo.odwarden(&["agents", "install"]), "Updated: AGENTS.md");
    let new = repo.read(".claude/settings.json");
    let value: Value = serde_json::from_str(&new).unwrap();
    assert_eq!(value["permissions"]["allow"][0], "Bash(ls:*)");
    assert_eq!(value["hooks"]["PreToolUse"][0]["matcher"], "Edit");
    assert_eq!(
        value["hooks"]["PreToolUse"][1]["hooks"][0]["command"],
        "odwarden guard"
    );
    assert!(repo.root.join("AGENTS.md").is_symlink());
    assert!(
        repo.read("CLAUDE.md")
            .starts_with("# Own rules\n\n<!-- >>> odwarden")
    );
    assert!(
        repo.read(".claude/skills/odwarden/SKILL.md")
            .starts_with("---\nname: odwarden\n")
    );
    let again = repo.odwarden(&["agents", "install"]);
    assert!(!again.text.contains("Updated"), "{}", again.text);

    passes(&repo.odwarden(&["agents", "uninstall"]), "Removed from");
    assert_eq!(repo.read(".claude/settings.json"), settings);
    assert_eq!(repo.read("CLAUDE.md"), "# Own rules\n");
    assert!(!repo.exists(".claude/skills/odwarden"));

    repo.write(".claude/skills/odwarden/SKILL.md", "mine\n");
    repo.write(".claude/settings.json", "{ broken");
    assert_eq!(repo.odwarden(&["agents", "install"]).code, 2);
    assert_eq!(repo.read("CLAUDE.md"), "# Own rules\n");
    repo.write(".claude/settings.json", "{}\n");
    passes(
        &repo.odwarden(&["agents", "install"]),
        "your own: .claude/skills",
    );
    assert_eq!(repo.read(".claude/skills/odwarden/SKILL.md"), "mine\n");
}
