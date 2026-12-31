//! `odwarden init`, `doctor`, `watch` and `uninstall`. A fake program takes the
//! place of Claude Code.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use common::ai::{self, CODE, answers, finding, query, reviews};
use common::{BAD_PYTHON, Done, PROGRAM, TestRepo};

const OWN_HOOK: &str = "#!/bin/sh\necho own hook\n";
const OWN_AGENTS: &str = "# Our rules\n\nBe nice.\n";

fn passes(done: &Done, expected: &str) {
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(done.text.contains(expected), "{expected}\n{}", done.text);
}

/// Every file here with its content, permissions and time of the last change.
fn state(folder: &Path) -> BTreeMap<String, (Vec<u8>, u32, i64)> {
    let mut found = BTreeMap::new();
    let mut todo = vec![folder.to_path_buf()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let data = path.symlink_metadata().unwrap();
            if data.is_dir() {
                todo.push(path);
            } else {
                let time = data.mtime() * 1_000_000_000 + data.mtime_nsec();
                let content = fs::read(&path).unwrap();
                found.insert(path.display().to_string(), (content, data.mode(), time));
            }
        }
    }
    found
}

fn assert_same(before: &BTreeMap<String, (Vec<u8>, u32, i64)>, folder: &Path) {
    let now = state(folder);
    let names = before.keys().chain(now.keys());
    let changed: Vec<_> = names
        .filter(|name| before.get(*name) != now.get(*name))
        .collect();
    assert!(changed.is_empty(), "{changed:?}");
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn odoo_source(repo: &TestRepo) {
    let odoo = repo.temp.path().join("odoo");
    write(
        &odoo.join("odoo/release.py"),
        "version_info = (20, 0, 0, FINAL, 0, '')\n",
    );
    write(&odoo.join("odoo/addons/base/__manifest__.py"), "{}\n");
}

/// Odoo and Enterprise next to a repository with two folders of modules.
fn project() -> TestRepo {
    let repo = TestRepo::with_commit();
    odoo_source(&repo);
    let enterprise = repo.temp.path().join("enterprise");
    write(&enterprise.join("web_enterprise/__manifest__.py"), "{}\n");
    let manifest = "{'name': 'x', 'version': '20.0.1.0.0', 'depends': ['web_enterprise']}\n";
    repo.write("addons/shop/__manifest__.py", manifest);
    repo.write("addons/shop/tests/inner/__manifest__.py", manifest);
    repo.write("extra/stock_x/__manifest__.py", manifest);
    repo
}

#[test]
fn init_asks_changes_only_what_is_missing_and_can_be_taken_back() {
    let repo = project();
    repo.write_script(".git/hooks/pre-commit", OWN_HOOK);
    repo.write("AGENTS.md", OWN_AGENTS);
    let before = state(repo.temp.path());

    // Without an answer nothing happens.
    let asked = repo.odwarden(&["init"]);
    assert_eq!(asked.code, 1);
    for expected in [
        "Odoo 20.0: ",
        "Modules in this repository: 2, in addons, extra",
        "create odwarden.toml",
        "your existing hook still runs first",
        "change AGENTS.md",
        "Nothing was changed. Add `--yes`",
    ] {
        assert!(asked.text.contains(expected), "{expected}\n{}", asked.text);
    }
    assert_same(&before, repo.temp.path());

    passes(&repo.odwarden(&["init", "--yes"]), "Done.");
    let settings = repo.read("odwarden.toml");
    assert!(settings.contains("odoo_version = \"20.0\""), "{settings}");
    assert!(settings.contains("addons_paths = [\"addons\", \"extra\"]"));
    assert!(!settings.contains("odoo_path"), "{settings}");
    let user = repo.temp.path().join(".config/odwarden/odwarden.toml");
    let user = fs::read_to_string(user).unwrap();
    assert!(user.contains("/odoo\"\naddons_paths = [\""), "{user}");
    assert!(user.contains("/enterprise\"]\n"), "{user}");
    assert!(user.ends_with("\n[ai]\nprovider = \"none\"\n"), "{user}");
    assert!(repo.read("AGENTS.md").starts_with(OWN_AGENTS));
    assert!(repo.exists(".claude/skills/odwarden/SKILL.md"));

    // The second time changes nothing, not even the time of a file.
    let installed = state(repo.temp.path());
    for args in [&["init"][..], &["init", "--yes"]] {
        passes(&repo.odwarden(args), "Nothing was changed");
        assert_same(&installed, repo.temp.path());
    }

    // The guard needs the program in PATH.
    let doctor = repo.odwarden(&["doctor"]);
    assert_eq!(doctor.code, 1, "{}", doctor.text);
    assert!(doctor.text.contains("export PATH="), "{}", doctor.text);
    let mut doctor = repo.command(PROGRAM, &repo.root, &["doctor"]);
    let folder = Path::new(PROGRAM).parent().unwrap().display();
    doctor.env(
        "PATH",
        format!("{folder}:{}", std::env::var("PATH").unwrap()),
    );
    passes(&common::finish(doctor), "Everything works.");
    repo.write("addons/shop/bad.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    let commit = repo.try_git(&["commit", "-qm", "bad"]);
    assert_eq!(commit.code, 1, "{}", commit.text);
    assert!(commit.text.contains("own hook"), "{}", commit.text);

    // Everything of the user comes back exactly.
    let asked = repo.odwarden(&["uninstall"]);
    assert_eq!(asked.code, 1);
    assert!(repo.exists(".claude/settings.json"));
    let done = repo.odwarden(&["uninstall", "--yes"]);
    passes(&done, "no longer checked");
    assert!(done.text.contains("odwarden.toml  (settings of this"));
    assert_eq!(repo.read(".git/hooks/pre-commit"), OWN_HOOK);
    assert_eq!(repo.read("AGENTS.md"), OWN_AGENTS);
    for path in [".claude", ".odwarden"] {
        assert!(!repo.exists(path), "{path}");
    }
    assert!(repo.exists("odwarden.toml"));
    repo.git(&["commit", "-qm", "not checked"]);
    passes(&repo.odwarden(&["uninstall"]), "is not installed");
}

#[test]
fn init_respects_what_the_user_has() {
    let repo = project();
    let own = "# ours\naddons_paths = [\"addons\"]\n";
    repo.write("odwarden.toml", own);
    let shared = repo.temp.path().join("hooks");
    repo.git(&["config", "core.hooksPath", shared.to_str().unwrap()]);
    let done = repo.odwarden(&["init", "--yes", "--no-agents"]);
    passes(&done, "odwarden hook install --shared");
    assert_eq!(repo.read("odwarden.toml"), own);
    assert!(!shared.exists() && !repo.exists("AGENTS.md") && !repo.exists(".claude"));
    let wrong = repo.odwarden(&["init", "--yes", "--odoo", "addons"]);
    assert_eq!(wrong.code, 2);
    assert!(wrong.text.contains("no Odoo source"), "{}", wrong.text);

    // A shared hook is not removed for all other repositories.
    passes(&repo.odwarden(&["hook", "install", "--shared"]), "checked");
    let done = repo.odwarden(&["uninstall", "--yes"]);
    passes(&done, "stays, because other repositories may use it");
    assert!(shared.join("pre-commit").exists());
}

#[test]
fn a_copy_of_odoo_in_the_repository_is_set_for_everybody() {
    let repo = TestRepo::with_commit();
    let release = "version_info = (20, 0, 0, FINAL, 0, '')\n";
    repo.write("vendor/odoo-20/odoo/release.py", release);
    repo.write("vendor/odoo-20/odoo/addons/base/__manifest__.py", "{}\n");
    repo.write("mine/shop/__manifest__.py", "{'version': '17.0.1.0.0'}\n");
    let done = repo.odwarden(&["init", "--yes", "--odoo", "vendor/odoo-20"]);
    passes(&done, "these modules are for Odoo 17.0");
    let settings = repo.read("odwarden.toml");
    assert!(settings.contains("odoo_path = \"vendor/odoo-20\""));
    assert!(settings.contains("addons_paths = [\"mine\"]"), "{settings}");
    passes(&repo.odwarden(&["init"]), "Nothing was changed");
}

/// A program that answers what `odwarden doctor` asks.
fn claude(repo: &TestRepo, help: &str, login: &str) {
    let path = repo.temp.path().join("claude");
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in\n--version) echo '9.8.7 (Claude Code)';;\n--help) echo '{help}';;\n\
         auth) echo '{login}'; exit 1;;\nesac\n"
    );
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn doctor_says_how_to_repair_each_problem() {
    const HELP: &str = "--tools --json-schema --setting-sources --strict-mcp-config";
    let repo = project();
    repo.user_settings("");
    let problems = |expected: &[&str]| {
        let done = repo.odwarden(&["doctor"]);
        assert_eq!(done.code, 1, "{}", done.text);
        for text in expected {
            assert!(done.text.contains(text), "{text}\n{}", done.text);
        }
        let count = |text: &str| done.text.matches(text).count();
        assert_eq!(count("Fix: "), count("PROBLEM"), "{}", done.text);
        done.text
    };
    problems(&[
        "Commit hook: not installed",
        "run `odwarden hook install`",
        "was not found or cannot run",
        "install Claude Code",
        "Odoo source: not set",
        "run `odwarden init`; it uses ",
        "Missing: `web_enterprise`, needed by",
    ]);

    // Enterprise is known on this computer, but not in the settings.
    repo.odwarden(&["hook", "install"]);
    let odoo = repo.temp.path().join("odoo");
    repo.write("odwarden.toml", "addons_paths = [\"addons\"]\n");
    repo.user_settings(&format!("odoo_path = {odoo:?}\n"));
    claude(&repo, HELP, r#"{"loggedIn": false}"#);
    let text = problems(&["Claude Code 9.8.7: not logged in", "`claude auth login`"]);
    assert!(
        text.contains("add these folders to `addons_paths`"),
        "{text}"
    );
    assert!(text.contains("/enterprise\"]"), "{text}");

    claude(&repo, "--tools", r#"{"loggedIn": true}"#);
    problems(&["too old", "claude update"]);

    let enterprise = repo.temp.path().join("enterprise");
    let settings = format!("odoo_path = {odoo:?}\naddons_paths = [{enterprise:?}]\n");
    repo.user_settings(&settings);
    claude(
        &repo,
        HELP,
        r#"{"loggedIn": true, "email": "private@example.com"}"#,
    );
    let done = repo.odwarden(&["doctor"]);
    passes(&done, "Claude Code 9.8.7, logged in, model sonnet");
    assert!(!done.text.contains("private"), "{}", done.text);

    repo.user_settings("odoo_path = 3\n");
    problems(&["Settings: ", "correct this file"]);
    let outside = common::finish(repo.command(PROGRAM, repo.temp.path(), &["doctor"]));
    assert_eq!(outside.code, 1);
    assert!(outside.text.contains("git init"), "{}", outside.text);
}

struct Watch(Child);

impl Watch {
    fn start(repo: &TestRepo) -> Self {
        let log = fs::File::create(repo.temp.path().join("log")).unwrap();
        let mut command = repo.command(PROGRAM, &repo.root, &["watch", "--wait", "1"]);
        command
            .stdin(Stdio::null())
            .stderr(log.try_clone().unwrap());
        Self(command.stdout(log).spawn().unwrap())
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let pid = self.0.id().to_string();
        let _ = std::process::Command::new("kill")
            .args(["-INT", &pid])
            .status();
        let _ = self.0.wait();
    }
}

fn log(repo: &TestRepo) -> String {
    fs::read_to_string(repo.temp.path().join("log")).unwrap()
}

fn wait_for(repo: &TestRepo, text: &str, count: usize) {
    let start = Instant::now();
    while log(repo).matches(text).count() < count {
        assert!(start.elapsed() < Duration::from_secs(20), "{}", log(repo));
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn calls(repo: &TestRepo) -> usize {
    fs::read_dir(repo.temp.path().join("seen")).unwrap().count()
}

#[test]
fn a_commit_after_a_finished_review_is_fast() {
    let slow = format!("sleep 1\n{}", reviews(&finding(), "disproved"));
    let repo = ai::repo(&slow);
    repo.odwarden(&["hook", "install"]);
    let watch = Watch::start(&repo);
    wait_for(&repo, "OdWarden: passed", 1);
    let before = calls(&repo);
    assert!(before > 0);
    let second = repo.odwarden(&["watch"]);
    assert_eq!(second.code, 2);
    assert!(second.text.contains("already runs"), "{}", second.text);

    let start = Instant::now();
    repo.git(&["commit", "-qm", "reviewed"]);
    let time = start.elapsed();
    assert!(time < Duration::from_secs(1), "{time:?}");
    assert_eq!(calls(&repo), before);
    // Nothing is staged after the commit, and `git status` changes nothing.
    repo.git(&["status"]);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(log(&repo).matches("Reviewing").count(), 1, "{}", log(&repo));
    drop(watch);
    assert!(log(&repo).contains("Stopped watching"));
}

#[test]
fn an_outdated_review_is_stopped_and_its_tokens_are_kept_in_mind() {
    // Only the first version of the file takes long.
    let slow = "if grep -q vals $out/prompt; then sleep 60; fi\n";
    let repo = ai::repo(&format!("{slow}{}", answers(ai::NOTHING)));
    let _watch = Watch::start(&repo);
    wait_for(&repo, "Reviewing", 1);
    while !repo.temp.path().join("seen").exists() || calls(&repo) == 0 {
        std::thread::sleep(Duration::from_millis(20));
    }
    repo.write("shop/models/a.py", CODE.replace("vals", "values"));
    repo.git(&["add", "."]);
    wait_for(&repo, "this review was stopped", 1);
    wait_for(&repo, "OdWarden: passed", 1);
    let stopped: i64 = query(&repo, "SELECT COUNT(*) FROM scans WHERE stopped");
    assert_eq!(stopped, 1);

    // The daily limit counts here too.
    repo.user_settings("[ai]\ndaily_token_limit = 1\n");
    let before = calls(&repo);
    repo.write("shop/models/a.py", CODE.replace("vals", "data"));
    repo.git(&["add", "."]);
    wait_for(&repo, "OdWarden: passed", 2);
    assert_eq!(calls(&repo), before);
    assert!(log(&repo).contains("daily"), "{}", log(&repo));
}

#[test]
fn a_commit_waits_for_the_running_review_and_does_not_ask_again() {
    let repo = ai::repo(&format!("sleep 3\n{}", answers(ai::NOTHING)));
    repo.odwarden(&["hook", "install"]);
    let _watch = Watch::start(&repo);
    let start = Instant::now();
    while !repo.temp.path().join("seen").exists() || calls(&repo) < 3 {
        assert!(start.elapsed() < Duration::from_secs(20), "{}", log(&repo));
        std::thread::sleep(Duration::from_millis(20));
    }
    let done = repo.try_git(&["commit", "-qm", "early"]);
    passes(&done, "waiting for the review");
    assert_eq!(calls(&repo), 3);
    let asked: i64 = query(&repo, "SELECT COUNT(*) FROM ai_calls");
    assert_eq!(asked, 3);
}
