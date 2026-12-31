//! A fake program in place of Claude Code. No test makes a real AI call.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use rusqlite::Connection;

use super::TestRepo;

pub const CODE: &str = "class Order(models.Model):\n    _inherit = 'sale.order'\n\n    def mark(self, vals):\n        self.sudo().write(vals)\n";
pub const RULE: &str = "odoo-security/dont-over-sudo";
pub const NOTHING: &str = r#"{"findings":[]}"#;

/// The end of the script: a normal answer with these findings.
pub fn answers(answer: &str) -> String {
    format!(
        "cat <<'END'\n{{\"type\":\"result\",\"is_error\":false,\"structured_output\":{answer},\
         \"total_cost_usd\":0.01,\"usage\":{{\"input_tokens\":100,\"output_tokens\":20,\
         \"cache_read_input_tokens\":7,\"cache_creation_input_tokens\":3}}}}\nEND\n"
    )
}

/// Finds this in step 1, and gives this verdict to one report in step 2.
pub fn reviews(found: &str, verdict: &str) -> String {
    format!(
        "if grep -q verdicts $out/args; then\n{}else\n{}fi\n",
        answers(&format!(
            r#"{{"verdicts":[{{"report":1,"against":"UNSURE-TEXT","verdict":"{verdict}",
               "failure":"A portal user calls mark.","severity":"blocker","same_as":0}}]}}"#
        )),
        answers(found)
    )
}

pub fn finding() -> String {
    format!(
        r#"{{"findings":[{{"rule":"{RULE}","severity":"blocker","file":"shop/models/a.py","line":5,"quote":"self.sudo().write(vals)","problem":"Anyone can write.","failure":"A portal user calls mark.","fix":"Remove sudo."}}]}}"#
    )
}

/// A repository with a staged change, and a program that keeps what it gets.
pub fn repo(script: &str) -> TestRepo {
    let repo = TestRepo::with_commit();
    repo.user_settings("[ai]\ntimeout_sec = 20\n");
    program(&repo, script);
    repo.write("shop/models/a.py", CODE);
    repo.git(&["add", "."]);
    repo
}

pub fn program(repo: &TestRepo, script: &str) {
    let temp = repo.temp.path();
    let seen = temp.join("seen");
    fs::create_dir_all(&seen).unwrap();
    let path = temp.join("claude");
    let start = format!(
        "#!/bin/sh\nout=$(mktemp -d {0}/XXXXXX)\nprintf '%s\\n' \"$@\" > $out/args\npwd > $out/pwd\n\
         env > $out/env\nls -A > $out/ls\ncat > $out/prompt\n\
         while [ $# -gt 0 ]; do [ \"$1\" = --system-prompt-file ] && cp \"$2\" $out/rules; shift; done\n",
        seen.display()
    );
    fs::write(&path, start + script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

pub fn database(repo: &TestRepo) -> PathBuf {
    repo.temp.path().join(".data/odwarden/odwarden.db")
}

pub fn query<T: rusqlite::types::FromSql>(repo: &TestRepo, sql: &str) -> T {
    let connection = Connection::open(database(repo)).unwrap();
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}
