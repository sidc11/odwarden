//! `odwarden hook` with real `git commit` runs.

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use common::{BAD_PYTHON, PROGRAM, TestRepo, finish};

const HOOK: &str = ".git/hooks/pre-commit";

fn installed() -> TestRepo {
    let repo = TestRepo::with_commit();
    install(&repo);
    repo
}

fn install(repo: &TestRepo) {
    let done = repo.odwarden(&["hook", "install"]);
    assert_eq!(done.code, 0, "{}", done.text);
    assert_eq!(repo.odwarden(&["hook", "status"]).code, 0);
}

fn uninstall(repo: &TestRepo) {
    let done = repo.odwarden(&["hook", "uninstall"]);
    assert_eq!(done.code, 0, "{}", done.text);
    assert_eq!(repo.odwarden(&["hook", "status"]).code, 1);
}

fn stage_bad_file(repo: &TestRepo) {
    repo.write("bad.py", BAD_PYTHON);
    repo.git(&["add", "bad.py"]);
}

/// Commits a bad file (blocked), repairs it and commits again (allowed).
fn assert_guards_commits(repo: &TestRepo) {
    let before = repo.commits();
    stage_bad_file(repo);
    let done = repo.try_git(&["commit", "-qm", "bad"]);
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(done.text.contains("commit blocked"), "{}", done.text);
    assert_eq!(repo.commits(), before);
    repo.write("bad.py", format!("fixed = {before}\n"));
    repo.git(&["add", "bad.py"]);
    repo.git(&["commit", "-qm", "good"]);
    assert_eq!(repo.commits(), before + 1);
}

#[test]
fn a_bad_commit_is_blocked_until_it_is_fixed() {
    let repo = installed();
    assert_guards_commits(&repo);
    uninstall(&repo);
    assert!(!repo.exists(HOOK));
    stage_bad_file(&repo);
    repo.git(&["commit", "-qm", "not checked"]);
}

#[test]
fn unstaged_problems_do_not_block() {
    let repo = installed();
    repo.write("base.py", "x = 2\n");
    repo.git(&["add", "."]);
    repo.write("base.py", BAD_PYTHON);
    repo.git(&["commit", "-qm", "good part"]);
}

#[test]
fn commit_all_and_commit_path_check_what_they_commit() {
    let repo = installed();
    repo.write("other.py", "x = 1\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "other"]);
    repo.write("base.py", BAD_PYTHON);
    assert_eq!(repo.try_git(&["commit", "-qam", "bad"]).code, 1);
    // The bad file stays on disk, only the good one is committed.
    repo.write("other.py", "x = 2\n");
    repo.git(&["commit", "-qm", "good", "--", "other.py"]);
    assert_eq!(
        repo.try_git(&["commit", "-qm", "b", "--", "base.py"]).code,
        1
    );
}

#[test]
fn first_commit_and_commit_from_a_subfolder() {
    let repo = TestRepo::new();
    install(&repo);
    repo.write("sub/bad.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    let commit = || {
        let folder = repo.root.join("sub");
        finish(repo.command("git", &folder, &["commit", "-qm", "first"]))
    };
    assert_eq!(commit().code, 1);
    repo.write("sub/bad.py", "x = 1\n");
    repo.git(&["add", "."]);
    assert_eq!(commit().code, 0);
}

#[test]
fn linked_worktrees_are_guarded_too() {
    let repo = installed();
    let tree = repo.temp.path().join("tree");
    repo.git(&["worktree", "add", "-q", tree.to_str().unwrap()]);
    let run = |program: &str, args: &[&str]| finish(repo.command(program, &tree, args));
    assert_eq!(run(PROGRAM, &["hook", "status"]).code, 0);
    fs::write(tree.join("bad.py"), BAD_PYTHON).unwrap();
    run("git", &["add", "."]);
    let done = run("git", &["commit", "-qm", "bad"]);
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(done.text.contains("bad.py:2"), "{}", done.text);
    // The main working tree has nothing staged and is not affected.
    assert_eq!(repo.check().code, 0);
}

/// The existing hook sees its own name, and its exit code is respected.
#[test]
fn an_existing_shell_hook_keeps_working_and_is_restored() {
    let repo = TestRepo::with_commit();
    let hook = "#!/bin/bash\nset -eu\n\
                [[ \"${BASH_SOURCE[0]}\" == \"$0\" ]] && echo \"ran $(basename \"$0\") $#\" >> log\n\
                [ ! -e stop ] || exit 7\n";
    repo.write_script(HOOK, hook);
    repo.write(".git/info/exclude", "log\nstop\n");
    install(&repo);
    assert_guards_commits(&repo);
    assert_eq!(repo.read("log"), "ran pre-commit 0\n".repeat(2));

    // A second install changes nothing.
    let once = repo.read(HOOK);
    install(&repo);
    assert_eq!(repo.read(HOOK), once);

    repo.write("stop", "");
    repo.write("base.py", "x = 5\n");
    let done = repo.try_git(&["commit", "-qam", "stopped"]);
    assert_ne!(done.code, 0);
    assert!(!done.text.contains("OdWarden"), "{}", done.text);

    uninstall(&repo);
    assert_eq!(repo.read(HOOK), hook);
}

/// A hook that formats files and stages them: the result is what counts.
#[test]
fn changes_staged_by_the_existing_hook_are_checked() {
    let repo = TestRepo::with_commit();
    repo.write_script(HOOK, "#!/bin/sh\necho 'def (' > base.py\ngit add base.py\n");
    install(&repo);
    repo.write("base.py", "x = 2\n");
    repo.git(&["add", "."]);
    assert_eq!(repo.try_git(&["commit", "-qm", "bad"]).code, 1);
}

#[test]
fn other_kinds_of_hooks_are_kept_too() {
    // A program that is not a shell script.
    let repo = TestRepo::with_commit();
    let hook = "#!/usr/bin/env python3\nopen('log', 'a').write('ran\\n')\n";
    repo.write_script(HOOK, hook);
    repo.write(".git/info/exclude", "log\n");
    install(&repo);
    install(&repo);
    assert_guards_commits(&repo);
    assert_eq!(repo.read("log"), "ran\nran\n");
    uninstall(&repo);
    assert_eq!(repo.read(HOOK), hook);
    assert!(!repo.exists(".git/hooks/pre-commit.odwarden-original"));

    // A link to a script in the repository: the script itself is not changed.
    let repo = TestRepo::with_commit();
    repo.write_script("tools/hook", "#!/bin/sh\necho linked hook\n");
    fs::create_dir_all(repo.root.join(".git/hooks")).unwrap();
    symlink("../../tools/hook", repo.root.join(HOOK)).unwrap();
    install(&repo);
    let done = repo.try_git(&["commit", "-m", "x", "--allow-empty"]);
    assert!(done.text.contains("linked hook"), "{}", done.text);
    assert_eq!(repo.read("tools/hook"), "#!/bin/sh\necho linked hook\n");
    uninstall(&repo);
    let link = fs::read_link(repo.root.join(HOOK)).unwrap();
    assert_eq!(link.to_str(), Some("../../tools/hook"));

    // A hook that is switched off stays off.
    let repo = TestRepo::with_commit();
    repo.write(HOOK, "#!/bin/sh\nexit 1\n");
    install(&repo);
    assert_guards_commits(&repo);
    uninstall(&repo);
    let mode = fs::metadata(repo.root.join(HOOK)).unwrap().permissions();
    assert_eq!(mode.mode() & 0o111, 0);
}

#[test]
fn a_hooks_folder_inside_the_repository_is_used() {
    let repo = TestRepo::with_commit();
    repo.git(&["config", "core.hooksPath", ".githooks"]);
    install(&repo);
    assert!(repo.exists(".githooks/pre-commit") && !repo.exists(HOOK));
    assert_guards_commits(&repo);
}

#[test]
fn a_shared_hooks_folder_needs_permission() {
    let repo = TestRepo::with_commit();
    let folder = repo.temp.path().join("shared hooks");
    repo.git(&["config", "core.hooksPath", folder.to_str().unwrap()]);
    let done = repo.odwarden(&["hook", "install"]);
    assert_eq!(done.code, 2);
    assert!(done.text.contains("--shared"), "{}", done.text);
    assert!(!folder.exists());
    assert_eq!(repo.odwarden(&["hook", "install", "--shared"]).code, 0);
    assert_guards_commits(&repo);
}

#[test]
fn text_added_to_the_hook_later_survives_uninstall() {
    let repo = installed();
    let extended = repo.read(HOOK) + "echo mine\n";
    repo.write(HOOK, extended);
    uninstall(&repo);
    assert_eq!(repo.read(HOOK), "#!/bin/sh\necho mine\n");
}

#[test]
fn a_missing_program_is_explained() {
    let repo = installed();
    let hook = repo.read(HOOK).replace(PROGRAM, "/nowhere/odwarden");
    repo.write(HOOK, hook);
    let mut commit = repo.command("git", &repo.root, &["commit", "--allow-empty", "-m", "x"]);
    commit.env("PATH", "/usr/bin:/bin");
    let done = finish(commit);
    assert_eq!(done.code, 1);
    assert!(
        done.text.contains("not installed any more"),
        "{}",
        done.text
    );
}
