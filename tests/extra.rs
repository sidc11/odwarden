//! Commit messages, rules for released versions, `odwarden try` with a fake
//! Python, and the deep review with a fake AI program.

mod common;

use std::fs;

use common::ai::{NOTHING, answers, finding, program, reviews};
use common::{TestRepo, fake_token};

const MANIFEST: &str = "{'name': 'Shop', 'depends': ['base'], 'data': ['views.xml']}";

/// A pretended Odoo source with only the module `base`.
fn odoo(repo: &TestRepo, settings: &str) {
    for (path, content) in [
        ("odoo-bin", ""),
        (
            "odoo/release.py",
            "version_info = (20, 0, 0, FINAL, 0, '')\n",
        ),
        ("odoo/addons/base/__manifest__.py", "{'name': 'Base'}"),
        (
            "odoo/addons/base/models.py",
            "class Base(models.AbstractModel):\n    _name = 'base'\n\n    \
             def search(self, domain):\n        pass\n\n\
             class View(models.Model):\n    _name = 'ir.ui.view'\n    name = fields.Char()\n",
        ),
    ] {
        let path = repo.temp.path().join("odoo20").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let path = repo.temp.path().join("odoo20");
    let text = format!("odoo_path = {path:?}\n[ai]\nprovider = \"none\"\n{settings}");
    repo.user_settings(&text);
}

fn save(repo: &TestRepo, files: &[(&str, &str)]) {
    for (path, content) in files {
        repo.write(path, content);
    }
    repo.git(&["add", "-A"]);
}

#[test]
fn the_message_hook_is_optional_and_explains() {
    let repo = TestRepo::with_commit();
    repo.odwarden(&["hook", "install"]);
    assert!(!repo.exists(".git/hooks/commit-msg"));
    repo.write_script(".git/hooks/commit-msg", "#!/bin/sh\ntouch own-hook-ran\n");
    repo.odwarden(&["hook", "install", "--message"]);
    save(&repo, &[("shop/__manifest__.py", "{'name': 'Shop'}")]);

    let done = repo.try_git(&["commit", "-m", "Added the shop."]);
    assert_eq!(done.code, 1, "{}", done.text);
    for text in [
        "must look like `[TAG] module: summary`",
        "  [ADD] shop: Added the shop\n",
        "git commit -e -F",
    ] {
        assert!(done.text.contains(text), "{text}: {}", done.text);
    }
    assert_eq!(repo.commits(), 1);
    assert!(repo.exists("own-hook-ran"));
    let good = "[ADD] shop: add the shop\n\nThe team sells books.";
    repo.git(&["commit", "-qm", good]);
    assert_eq!(repo.commits(), 2);
    // Git deletes comments, and everything below its line with `--verbose`.
    let text = format!(
        "{good}\n# a comment\u{2014}\n# {0} >8 {0}\ndiff \u{2014}\n",
        "-".repeat(24)
    );
    repo.write("message", text);
    assert_eq!(repo.odwarden(&["message", "check", "message"]).code, 0);

    let done = repo.odwarden(&["hook", "status"]);
    assert!(done.text.contains("commit-msg"), "{}", done.text);
    repo.odwarden(&["hook", "uninstall"]);
    let kept = repo.read(".git/hooks/commit-msg");
    assert_eq!(kept, "#!/bin/sh\ntouch own-hook-ran\n");
    assert!(!repo.exists(".git/hooks/pre-commit"));
}

#[test]
fn a_message_is_suggested_from_what_is_staged() {
    let repo = TestRepo::with_commit();
    save(
        &repo,
        &[
            ("addons/shop/__manifest__.py", "{}"),
            ("addons/shop/a.py", ""),
        ],
    );
    repo.git(&["commit", "-qm", "shop"]);
    save(&repo, &[("addons/shop/a.py", "x = 1\n")]);
    let done = repo.odwarden(&["message", "suggest", "show the email"]);
    assert!(
        done.text.starts_with("[IMP] shop: show the email\n\n<why"),
        "{}",
        done.text
    );
}

const VERSION_1: &str = "class Shop(models.Model):\n    _name = 'shop'\n    name = fields.Char()\n    \
     note = fields.Text()\n    total = fields.Float()\n    moved = fields.Char()\n\n    \
     def confirm(self, force=False):\n        pass\n\n    def _own(self):\n        pass\n\n    \
     def search(self, domain):\n        pass\n\n    def gone(self):\n        pass\n";
const VERSION_2: &str = "class Shop(models.Model):\n    _name = 'shop'\n    name = fields.Text()\n    \
     total = fields.Char()\n    \
     urgent = fields.Boolean()\n    shown = fields.Boolean(compute='_own')\n\n    \
     def confirm(self, notify, force=True):\n        pass\n\n    def _own(self, x):\n        pass\n\n    \
     def new(self):\n        pass\n\n\
     class Extra(models.Model):\n    _name = 'shop.extra'\n    title = fields.Char()\n\n\
     class Wizard(models.TransientModel):\n    _name = 'shop.wizard'\n";
const VIEWS: &str = "<odoo>\n    <record id=\"view_a\" model=\"ir.ui.view\"/>\n    \
     <record id=\"view_b\" model=\"ir.ui.view\"/>\n</odoo>\n";

fn released(repo: &TestRepo) {
    save(
        repo,
        &[
            ("shop/__manifest__.py", MANIFEST),
            ("shop/__init__.py", "from . import a, b, old\n"),
            ("shop/a.py", VERSION_1),
            ("shop/b.py", "X = 1\n"),
            (
                "shop/old.py",
                "class Old(models.Model):\n    _inherit = 'shop'\n    old = fields.Char()\n",
            ),
            ("shop/views.xml", VIEWS),
        ],
    );
    repo.git(&["commit", "-qm", "released"]);
}

#[test]
fn rules_for_released_versions_are_checked_when_wanted() {
    let repo = TestRepo::with_commit();
    odoo(&repo, "");
    released(&repo);
    repo.git(&["rm", "-q", "shop/old.py"]);
    save(
        &repo,
        &[
            ("shop/__init__.py", "from . import a, b\n"),
            ("shop/a.py", VERSION_2),
            (
                "shop/b.py",
                "class B(models.Model):\n    _inherit = 'shop'\n    moved = fields.Char()\n",
            ),
            (
                "shop/views.xml",
                "<odoo>\n    <record id=\"view_a\" model=\"ir.ui.view\"/>\n</odoo>\n",
            ),
            ("shop/i18n/shop.pot", "msgid \"\"\n"),
            // A new module is free.
            (
                "new/__manifest__.py",
                "{'name': 'New', 'depends': ['base']}",
            ),
            ("new/__init__.py", "from . import a\n"),
            (
                "new/a.py",
                "class New(models.AbstractModel):\n    _name = 'new'\n    x = fields.Char()\n",
            ),
        ],
    );
    let quiet = repo.check();
    assert!(!quiet.text.contains("stable/"), "{}", quiet.text);

    repo.write("odwarden.toml", "[policy]\nstable_policy = true\n");
    let done = repo.odwarden(&["check", "--format", "json"]);
    assert_eq!(done.code, 1, "{}", done.text);
    let report: serde_json::Value = serde_json::from_str(&done.text).unwrap();
    let mut found: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"].as_str().unwrap().starts_with("stable/"))
        .map(|finding| {
            format!(
                "{}:{} {}",
                finding["file"].as_str().unwrap(),
                finding["line"],
                finding["message"].as_str().unwrap()
            )
        })
        .collect();
    found.sort();
    let expected = [
        ("shop/__init__.py:1 ", "`old` of `shop`"),
        ("shop/a.py:17 ", "`gone` of `shop`"),
        ("shop/a.py:17 ", "model `shop.extra` is new"),
        ("shop/a.py:21 ", "model `shop.wizard` is new"),
        ("shop/a.py:3 ", "`note` of `shop`"),
        ("shop/a.py:4 ", "`total` of `shop` was `Float`"),
        ("shop/a.py:5 ", "`urgent` of `shop` is new"),
        ("shop/a.py:8 ", "now has `(self, notify, force=...)`"),
        ("shop/i18n/shop.pot:1 ", ".pot"),
        ("shop/views.xml:3 ", "`shop.view_b`"),
    ];
    assert_eq!(found.len(), expected.len(), "{found:#?}");
    for (place, text) in expected {
        let is_there = |one: &String| one.starts_with(place) && one.contains(text);
        assert!(found.iter().any(is_there), "{place}{text}: {found:#?}");
    }
}

#[test]
fn harmless_changes_of_a_released_version_pass() {
    let repo = TestRepo::with_commit();
    odoo(&repo, "");
    released(&repo);
    repo.write("odwarden.toml", "[policy]\nstable_policy = true\n");
    let text = VERSION_1
        .replace("fields.Text()", "fields.Html(string='Note')")
        .replace("force=False", "force=None")
        .replace("def _own(self)", "def _own(self, x)")
        + "\n    def new(self):\n        pass\n";
    // The record and the class only move to another file.
    save(
        &repo,
        &[
            (
                "shop/__manifest__.py",
                &MANIFEST.replace("]}", ", 'more.xml']}"),
            ),
            (
                "shop/views.xml",
                "<odoo>\n    <record id=\"view_a\" model=\"ir.ui.view\"/>\n</odoo>\n",
            ),
            (
                "shop/more.xml",
                "<odoo>\n    <record id=\"view_b\" model=\"ir.ui.view\"/>\n</odoo>\n",
            ),
            ("shop/a.py", "X = 1\n"),
            ("shop/b.py", &text),
        ],
    );
    let done = repo.check();
    assert_eq!(done.code, 0, "{}", done.text);
}

/// A Python that answers for the database, and does this in place of Odoo.
fn python(repo: &TestRepo, script: &str) {
    repo.write_script(
        "../python",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = -c ]; then\n  job=$(cat); echo \"$job\" >> \"$HOME/calls\"\n  \
             case \"$job\" in *'\"create\"'*) echo created;; *'\"state\"'*) echo installed;; \
             *) echo dropped;; esac\n  exit\nfi\necho \"odoo $*\" >> \"$HOME/calls\"\n\
             for arg; do case $arg in --logfile=*) log=${{arg#--logfile=}};; esac; done\n{script}"
        ),
    );
}

fn calls(repo: &TestRepo) -> Vec<String> {
    let text = fs::read_to_string(repo.temp.path().join("calls")).unwrap();
    text.lines().map(str::to_owned).collect()
}

#[test]
fn try_uses_a_new_database_and_removes_it() {
    let repo = TestRepo::with_commit();
    let conf = repo.temp.path().join("odoo.conf");
    fs::write(
        &conf,
        "[options]\ndb_name = real\ndb_password = hidden-word\n",
    )
    .unwrap();
    let home = repo.temp.path().display();
    let settings = format!("[try]\npython = \"{home}/python\"\nodoo_conf = \"~/odoo.conf\"\n");
    odoo(&repo, &settings);
    released(&repo);
    python(
        &repo,
        "echo '2026-01-01 10:00:00,000 1 INFO x odoo.x: 0 failed, 0 error(s) of 4 tests' > $log\n",
    );
    let done = repo.odwarden(&["try", "shop", "--update"]);
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(done.text.contains("4 tests passed"), "{}", done.text);
    let calls = calls(&repo);
    let name = calls[0].split("odwarden_test_").nth(1).unwrap()[..16].to_owned();
    let name = format!("odwarden_test_{name}");
    assert!(calls.iter().all(|call| call.contains(&name)), "{calls:#?}");
    assert!(calls[0].contains("\"create\"") && calls.last().unwrap().contains("\"drop\""));
    assert!(calls.iter().all(|call| !call.contains("real")));
    let odoo: Vec<&String> = calls
        .iter()
        .filter(|call| call.starts_with("odoo "))
        .collect();
    assert!(odoo[0].contains(" -i shop") && !odoo[0].contains("--test-tags"));
    assert!(
        odoo[0].contains("/old/,") && !odoo[1].contains("/old/,"),
        "{odoo:#?}"
    );
    assert!(odoo[1].contains(" -u shop") && odoo[1].contains("--test-tags=/shop"));
    // On the command line everybody could read it.
    assert!(odoo.iter().all(|call| !call.contains("hidden-word")));
    let unknown = repo.odwarden(&["try", "nothing"]);
    assert_eq!(unknown.code, 2);
}

#[test]
fn try_shows_errors_and_removes_the_database_after_them() {
    let repo = TestRepo::with_commit();
    let home = repo.temp.path().display();
    odoo(&repo, &format!("[try]\npython = \"{home}/python\"\n"));
    released(&repo);
    python(
        &repo,
        "printf '2026-01-01 10:00:00,000 1 ERROR x odoo.x: Failed to load registry\\n\
         Traceback:\\n  File \"/a.py\", line 1, in f\\n    run()\\nParseError: no such group\\n' > $log\n\
         exit 1\n",
    );
    let done = repo.odwarden(&["try", "shop"]);
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(
        done.text.contains("- ParseError: no such group\n"),
        "{}",
        done.text
    );
    assert!(repo.read(".odwarden/try.log").contains("Traceback"));
    python(&repo, "sleep 30\n");
    let done = repo.odwarden(&["try", "shop", "--timeout", "1"]);
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(
        done.text.contains("stopped after 1 seconds"),
        "{}",
        done.text
    );
    let calls = calls(&repo);
    let count = |word: &str| calls.iter().filter(|call| call.contains(word)).count();
    assert_eq!((count("\"create\""), count("\"drop\"")), (2, 2));
}

#[test]
fn a_deep_review_can_read_a_copy_of_the_project_and_nothing_else() {
    let script = format!(
        "find . -type f > $out/files\n{}",
        reviews(&finding(), "confirmed")
    );
    let repo = common::ai::repo(&script);
    let secret = format!("token = '{}'\n", fake_token());
    save(
        &repo,
        &[
            ("shop/models/b.py", "y = 2\n"),
            ("shop/secret.py", "x = 1\n"),
        ],
    );
    repo.git(&["commit", "-qm", "more"]);
    save(&repo, &[("shop/secret.py", &secret)]);
    repo.git(&["commit", "-q", "--no-verify", "-m", "secret"]);
    save(&repo, &[("shop/models/b.py", "y = 3\n")]);
    repo.write("shop/ignored.py", "z = 1\n");
    let done = repo.odwarden(&["check", "--deep"]);
    assert!(!done.text.contains("AI review: "), "{}", done.text);
    let seen = || fs::read_dir(repo.temp.path().join("seen")).unwrap();
    let read = |name: &str| -> Vec<String> {
        let files = seen().map(|call| call.unwrap().path().join(name));
        files
            .map(|file| fs::read_to_string(file).unwrap())
            .collect()
    };
    assert!(!read("args").is_empty());
    for (args, files) in read("args").iter().zip(read("files")) {
        assert!(args.contains("--tools\nRead,Grep,Glob\n"), "{args}");
        assert!(files.contains("./shop/models/a.py") && files.contains("./base.py"));
        assert!(
            !files.contains("secret.py") && !files.contains("ignored.py"),
            "{files}"
        );
    }
    assert!(
        read("rules")
            .iter()
            .all(|rules| rules.contains("Read, Grep and Glob"))
    );
    // The same project gives the saved answer, and a changed one does not.
    let count = seen().count();
    repo.odwarden(&["check", "--deep"]);
    assert_eq!(seen().count(), count);
    program(&repo, &format!("touch $out/files\n{}", answers(NOTHING)));
    save(&repo, &[("other/new.py", "y = 2\n")]);
    repo.odwarden(&["check", "--deep"]);
    assert!(seen().count() > count);
    assert_eq!(repo.odwarden(&["check", "--deep", "--local"]).code, 2);
}
