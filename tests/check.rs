//! `odwarden check` on real temporary repositories.

mod common;

use std::os::unix::fs::symlink;
use std::time::{Duration, Instant};

use common::{BAD_PYTHON, PROGRAM, TestRepo, fake_token, finish};

#[test]
fn nothing_staged_passes() {
    let repo = TestRepo::with_commit();
    let done = repo.check();
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(done.text.contains("passed (0 files checked)"));
}

#[test]
fn staged_problems_block() {
    let repo = TestRepo::with_commit();
    repo.write("bad.py", BAD_PYTHON);
    repo.write("bad.xml", "<odoo>\n<record>\n</odoo>\n");
    repo.write("a.js", "<<<<<<< HEAD\na\n=======\nb\n>>>>>>> x\n");
    repo.write("key.txt", format!("token {}\n", fake_token()));
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 1, "{}", done.text);
    for expected in [
        "commit blocked (4 blockers, 4 files checked)",
        "bad.py:2   syntax/python",
        "bad.xml:3   syntax/xml",
        "a.js:1   git/merge-marker",
        "key.txt:1   security/exposed-secret",
    ] {
        assert!(done.text.contains(expected), "{expected}\n{}", done.text);
    }
}

#[test]
fn only_the_staged_part_of_a_file_counts() {
    let repo = TestRepo::with_commit();
    repo.write("base.py", "x = 1\ny = 2\n");
    repo.git(&["add", "."]);
    repo.write("base.py", BAD_PYTHON);
    assert_eq!(repo.check().code, 0);

    // The other way round: repaired on disk, still broken in the index.
    repo.git(&["add", "."]);
    repo.write("base.py", "x = 1\n");
    assert_eq!(repo.check().code, 1);
}

#[test]
fn secrets_are_masked_in_every_format() {
    let repo = TestRepo::with_commit();
    let token = fake_token();
    repo.write("a.py", format!("t = '{token}'\n"));
    repo.write(&format!("{token}.py"), BAD_PYTHON);
    repo.git(&["add", "."]);
    for format in ["text", "json", "md"] {
        let done = repo.odwarden(&["check", "--format", format]);
        assert_eq!(done.code, 1);
        assert!(done.text.contains("********"), "{}", done.text);
        assert!(!done.text.contains(&token[6..]), "{}", done.text);
    }
    let done = repo.odwarden(&["check", "--files", &format!("{token}.missing")]);
    assert_eq!(done.code, 2);
    assert!(!done.text.contains(&token[6..]), "{}", done.text);
}

#[test]
fn old_problems_are_not_reported() {
    let repo = TestRepo::new();
    let old = format!("{BAD_PYTHON}t = '{}'\n", fake_token());
    repo.write("old.py", &old);
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "old"]);
    repo.write("old.py", format!("{old}z = 3\n"));
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(done.text.contains("1 file checked"));

    // Renaming the file does not make its old lines new.
    repo.git(&["mv", "old.py", "new name.py"]);
    let done = repo.check();
    assert_eq!(done.code, 0, "{}", done.text);
}

#[test]
fn renamed_deleted_and_unusual_files() {
    let repo = TestRepo::with_commit();
    repo.write("gone.py", "x = 1\n");
    repo.write("moved.py", "a = 1\nb = 2\nc = 3\nd = 4\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "more"]);

    repo.git(&["rm", "-q", "gone.py"]);
    repo.git(&["mv", "moved.py", "to here.py"]);
    repo.write("to here.py", "a = 1\nb = 2\nc = 3\nd = (\n");
    repo.write("image.xml", b"\x89PNG\0\x01\x02");
    repo.write("mod é/new file.py", BAD_PYTHON);
    symlink("missing-target", repo.root.join("link.py")).unwrap();
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(done.text.contains("2 blockers, 2 files"), "{}", done.text);
    assert!(done.text.contains("to here.py:"), "{}", done.text);
    assert!(done.text.contains("mod é/new file.py:2"), "{}", done.text);
}

#[test]
fn first_commit_of_an_empty_repository() {
    let repo = TestRepo::new();
    assert_eq!(repo.check().code, 0);
    repo.write("a.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    assert_eq!(repo.check().code, 1);
    assert_eq!(repo.odwarden(&["check", "--working"]).code, 1);
}

#[test]
fn working_scope_sees_unstaged_and_new_files() {
    let repo = TestRepo::with_commit();
    repo.write(".gitignore", "ignored.py\n");
    repo.write("ignored.py", BAD_PYTHON);
    assert_eq!(repo.odwarden(&["check", "--working"]).code, 0);
    repo.write("base.py", BAD_PYTHON);
    repo.write("sub/new.py", BAD_PYTHON);
    let done = repo.odwarden(&["check", "--working"]);
    assert_eq!(done.code, 1);
    assert!(done.text.contains("2 blockers"), "{}", done.text);
    assert!(done.text.contains("OdWarden: blocked"), "{}", done.text);
}

#[test]
fn files_scope_checks_whole_files_from_any_folder() {
    let repo = TestRepo::new();
    repo.write("sub/old.py", BAD_PYTHON);
    repo.write("sub/fine.py", "x = 1\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "old"]);
    let run = |args: &[&str]| finish(repo.command(PROGRAM, &repo.root.join("sub"), args));
    assert_eq!(run(&["check", "--files", "fine.py"]).code, 0);
    let done = run(&["check", "--files", "fine.py", "old.py"]);
    assert_eq!(done.code, 1);
    assert!(done.text.contains("sub/old.py:2"), "{}", done.text);
    assert_eq!(run(&["check", "--files", "."]).code, 1);
    assert_eq!(run(&["check", "--files", ".."]).code, 1);
    assert_eq!(run(&["check", "--files", "missing.py"]).code, 2);
    assert_eq!(run(&["check", "--files", "/etc/hostname"]).code, 2);
}

#[test]
fn module_scope_uses_the_configured_folders() {
    let repo = TestRepo::with_commit();
    repo.write("addons/shop/__manifest__.py", "{'name': 'Shop'}\n");
    repo.write("addons/shop/models/a.py", BAD_PYTHON);
    repo.write("addons/other/__manifest__.py", "{\n");
    let done = repo.odwarden(&["check", "--module", "shop"]);
    assert_eq!(done.code, 2);
    assert!(done.text.contains("addons_paths"), "{}", done.text);

    repo.write("odwarden.toml", "addons_paths = [\"addons\"]\n");
    let done = repo.odwarden(&["check", "--module", "shop"]);
    assert_eq!(done.code, 1);
    assert!(done.text.contains("1 blocker, 2 files"), "{}", done.text);
    assert_eq!(repo.odwarden(&["check", "--module", "../x"]).code, 2);
}

#[test]
fn base_scope_checks_only_the_commits_of_this_branch() {
    let repo = TestRepo::with_commit();
    repo.git(&["checkout", "-qb", "topic"]);
    repo.write("topic.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "topic"]);
    repo.write("topic.py", "x = 1\n");
    repo.git(&["checkout", "-q", "main", "--force"]);
    repo.write("main.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "main"]);
    repo.git(&["checkout", "-q", "topic"]);
    let done = repo.odwarden(&["check", "--base", "main"]);
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(done.text.contains("topic.py:2"), "{}", done.text);
    assert!(!done.text.contains("main.py"), "{}", done.text);
    assert_eq!(repo.odwarden(&["check", "--base", "nope"]).code, 2);
}

#[test]
fn settings_can_be_wrong_or_change_the_policy() {
    let repo = TestRepo::with_commit();
    repo.write("a.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    repo.write("odwarden.toml", "[policy]\nblock_on = []\n");
    let done = repo.check();
    assert_eq!(done.code, 0);
    assert!(done.text.contains("BLOCKER"), "{}", done.text);
    repo.write("odwarden.toml", "[policy\n");
    let done = repo.check();
    assert_eq!(done.code, 2);
    assert!(done.text.contains("odwarden.toml"), "{}", done.text);
}

#[test]
fn personal_git_settings_do_not_change_the_result() {
    let repo = TestRepo::with_commit();
    for (name, value) in [
        ("diff.noprefix", "true"),
        ("diff.external", "false"),
        ("color.ui", "always"),
        ("diff.renames", "false"),
        ("diff.relative", "true"),
        ("core.quotePath", "true"),
    ] {
        repo.git(&["config", name, value]);
    }
    repo.write("é.py", BAD_PYTHON);
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(done.text.contains("é.py:2"), "{}", done.text);
}

#[test]
fn files_over_the_size_limit_are_mentioned() {
    let repo = TestRepo::with_commit();
    repo.write("big.xml", vec![b' '; 10 * 1024 * 1024 + 1]);
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 0);
    assert!(done.text.contains("big.xml: too large"), "{}", done.text);
}

#[test]
fn problems_of_the_tool_have_their_own_exit_code() {
    let repo = TestRepo::new();
    let done = finish(repo.command(PROGRAM, repo.temp.path(), &["check"]));
    assert_eq!(done.code, 2);
    assert!(done.text.contains("Git repository"), "{}", done.text);
    assert_eq!(repo.odwarden(&["check", "--staged", "--working"]).code, 2);
}

#[test]
fn deeply_nested_code_does_not_crash() {
    let repo = TestRepo::with_commit();
    repo.write("deep.py", "(".repeat(20_000));
    repo.write("deep.xml", "<a>".repeat(20_000));
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(done.text.contains("2 blockers"), "{}", done.text);
}

#[test]
fn a_commit_of_twenty_files_is_checked_in_under_a_second() {
    let repo = TestRepo::with_commit();
    for index in 0..10 {
        let code = "def method(self):\n    return self.search([('a', '=', 1)])\n\n\n".repeat(150);
        repo.write(&format!("m/models/f{index}.py"), code);
        let record = "<record id=\"a\" model=\"b\"><field name=\"c\">d</field></record>\n";
        let xml = format!("<odoo>\n{}</odoo>\n", record.repeat(300));
        repo.write(&format!("m/views/f{index}.xml"), xml);
    }
    repo.git(&["add", "."]);
    let start = Instant::now();
    let done = repo.check();
    let time = start.elapsed();
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(done.text.contains("20 files"));
    assert!(time < Duration::from_secs(1), "took {time:?}");

    // The AI review will need the hints as well.
    let start = Instant::now();
    let done = repo.odwarden(&["debug", "hints"]);
    let time = start.elapsed();
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(time < Duration::from_secs(1), "took {time:?}");
}

#[test]
fn leftover_debugger_and_t_raw_block() {
    let repo = TestRepo::with_commit();
    repo.write("m/models/a.py", "import pdb\n\npdb.set_trace()\n");
    repo.write("m/static/src/a.js", "function f() {\n    debugger;\n}\n");
    repo.write(
        "m/views/a.xml",
        "<odoo>\n<t t-name=\"a\"><t t-raw=\"b\"/></t>\n</odoo>\n",
    );
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 1, "{}", done.text);
    for expected in [
        "3 blockers, 3 files checked",
        "m/models/a.py:3   correctness/debugger",
        "m/static/src/a.js:2   correctness/debugger",
        "m/views/a.xml:2   template/t-raw",
    ] {
        assert!(done.text.contains(expected), "{expected}\n{}", done.text);
    }

    // Once committed, they are old code.
    repo.git(&["commit", "-qm", "old"]);
    repo.write(
        "m/static/src/a.js",
        "function f() {\n    debugger;\n}\nf();\n",
    );
    repo.git(&["add", "."]);
    assert_eq!(repo.check().code, 0);
}

#[test]
fn an_exception_needs_a_reason() {
    let repo = TestRepo::with_commit();
    let token = fake_token();
    let key = |comment: &str| format!("# odwarden: {comment}\nkey = '{token}'\n");
    let ignore = "ignore[security/exposed-secret]";

    repo.write("a.py", key(ignore));
    repo.git(&["add", "."]);
    let done = repo.check();
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(done.text.contains("needs a reason"), "{}", done.text);

    // The reason is reviewed content too, so secrets in it are masked.
    repo.write("a.py", key(&format!("{ignore} test key, not {token}")));
    assert_eq!(repo.check().code, 1, "only the staged comment counts");
    repo.git(&["add", "."]);
    for format in ["text", "json", "md"] {
        let done = repo.odwarden(&["check", "--format", format]);
        assert_eq!(done.code, 0, "{}", done.text);
        assert!(done.text.contains("test key, not gh*"), "{}", done.text);
        assert!(!done.text.contains(&token[6..]), "{}", done.text);
    }
}

/// One line for every kind of hint, and one real problem.
const SUSPICIOUS: &str = "import pickle

class Book(models.Model):
    def pay(self, lines=[]):
        for line in lines:
            line.sudo().write(self.pay(eval(line)))
        self.env.cr.execute(f'SELECT a FROM {lines}')
        self.env.cr.commit()
        pickle.loads(open(lines))
        try:
            return Markup(lines) if lines.token == self else len(self.loan_ids)
        except Exception:
            return getattr(self, lines)

    @route(csrf=False)
    def _a(self, password='hunter2-prod'):
        if self.debug:
            breakpoint()
";

#[test]
fn hints_never_reach_a_report() {
    let repo = TestRepo::with_commit();
    repo.write("m/models/a.py", SUSPICIOUS);
    repo.write("m/static/src/a.js", "a.innerHTML = b;\n");
    repo.git(&["add", "."]);

    let debug = repo.odwarden(&["debug", "hints"]);
    assert_eq!(debug.code, 0, "{}", debug.text);
    assert!(!debug.text.contains("hunter2"), "{}", debug.text);
    let rules = [
        "correctness/broad-except",
        "correctness/commit",
        "correctness/debug-mode",
        "correctness/mutable-default",
        "performance/large-x2many",
        "performance/query-in-loop",
        "security/csrf",
        "security/eval",
        "security/getattr",
        "security/hardcoded-password",
        "security/markup",
        "security/open",
        "security/pickle",
        "security/public-method",
        "security/sql",
        "security/sudo",
        "security/timing",
    ];
    for rule in rules {
        assert!(debug.text.contains(rule), "{rule}\n{}", debug.text);
    }

    // First alone, then next to a real problem.
    for (extra, code) in [("", 0), ("breakpoint()\n", 1)] {
        repo.write("m/models/a.py", format!("{SUSPICIOUS}{extra}"));
        repo.git(&["add", "."]);
        for format in ["text", "json", "md"] {
            let done = repo.odwarden(&["check", "--format", format]);
            assert_eq!(done.code, code, "{}", done.text);
            for word in rules.iter().chain(&["hint", "hunter2", "innerHTML"]) {
                assert!(!done.text.contains(word), "{word}\n{}", done.text);
            }
        }
    }
    let help = repo.odwarden(&["--help"]);
    assert!(!help.text.contains("debug"), "{}", help.text);
}
