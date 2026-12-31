//! The record of every scan, in one SQLite file that only the user can read. It
//! holds prompts, and so private source code, and never leaves the computer.

pub mod read;

use std::fs::{DirBuilder, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::ai::Call;
use crate::checks::secrets::redact;
use crate::diff::FileDiff;
use crate::finding::{Finding, Severity};
use crate::policy::exceptions::Exception;
use crate::rules::data_folder;

/// One entry per version of the layout. Entries are only ever added.
const MIGRATIONS: [&str; 4] = [
    "
    CREATE TABLE projects (
        id INTEGER PRIMARY KEY,
        path TEXT NOT NULL UNIQUE
    );
    CREATE TABLE scans (
        id INTEGER PRIMARY KEY,
        project_id INTEGER NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
        started_ms INTEGER NOT NULL,
        duration_ms INTEGER NOT NULL,
        scope TEXT NOT NULL,
        branch TEXT,
        head TEXT,
        blocked INTEGER NOT NULL,
        files_checked INTEGER NOT NULL,
        ai_status TEXT NOT NULL,
        ai_reason TEXT,
        provider TEXT,
        model TEXT,
        rule_pack TEXT NOT NULL,
        program_version TEXT NOT NULL
    );
    CREATE INDEX scans_by_time ON scans (project_id, started_ms);
    CREATE TABLE findings (
        id INTEGER PRIMARY KEY,
        scan_id INTEGER NOT NULL REFERENCES scans (id) ON DELETE CASCADE,
        source TEXT NOT NULL,
        rule TEXT NOT NULL,
        severity TEXT NOT NULL,
        file TEXT NOT NULL,
        line INTEGER NOT NULL,
        message TEXT NOT NULL,
        fix TEXT NOT NULL
    );
    CREATE INDEX findings_by_scan ON findings (scan_id);
    -- The rules are the same in most calls, so they are saved once.
    CREATE TABLE system_prompts (
        id INTEGER PRIMARY KEY,
        text TEXT NOT NULL UNIQUE
    );
    CREATE TABLE ai_calls (
        id INTEGER PRIMARY KEY,
        scan_id INTEGER NOT NULL REFERENCES scans (id) ON DELETE CASCADE,
        check_type TEXT NOT NULL,
        status TEXT NOT NULL,
        error TEXT,
        system_prompt_id INTEGER NOT NULL REFERENCES system_prompts (id),
        prompt TEXT NOT NULL,
        response TEXT NOT NULL,
        input_tokens INTEGER NOT NULL,
        output_tokens INTEGER NOT NULL,
        cache_read_tokens INTEGER NOT NULL,
        cache_write_tokens INTEGER NOT NULL,
        cost_usd REAL NOT NULL,
        started_ms INTEGER NOT NULL,
        duration_ms INTEGER NOT NULL
    );
    CREATE INDEX ai_calls_by_scan ON ai_calls (scan_id);
    CREATE INDEX ai_calls_by_time ON ai_calls (started_ms);
",
    "
    ALTER TABLE findings ADD COLUMN fingerprint TEXT NOT NULL DEFAULT '';
    ALTER TABLE findings ADD COLUMN failure TEXT;
    ALTER TABLE findings ADD COLUMN rule_url TEXT;
    ALTER TABLE findings ADD COLUMN code TEXT;
    CREATE INDEX findings_by_fingerprint ON findings (fingerprint);
    -- Findings that the user marked as wrong. They are never reported again.
    CREATE TABLE wrong_findings (
        id INTEGER PRIMARY KEY,
        project_id INTEGER NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
        fingerprint TEXT NOT NULL,
        source TEXT NOT NULL,
        rule TEXT NOT NULL,
        file TEXT NOT NULL,
        line INTEGER NOT NULL,
        message TEXT NOT NULL,
        code TEXT,
        reason TEXT,
        marked_ms INTEGER NOT NULL,
        UNIQUE (project_id, fingerprint)
    );
    -- Answers of the AI, so that the same code gives the same result.
    CREATE TABLE ai_cache (
        key TEXT PRIMARY KEY,
        answer TEXT NOT NULL,
        used_ms INTEGER NOT NULL
    ) WITHOUT ROWID;
",
    "
    -- What was checked, so that the commit hook can recognize it.
    ALTER TABLE scans ADD COLUMN content_key TEXT;
",
    "
    -- For the dashboard.
    ALTER TABLE scans ADD COLUMN stopped INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE scans ADD COLUMN block_on TEXT NOT NULL DEFAULT 'blocker';
    ALTER TABLE scans ADD COLUMN notices TEXT NOT NULL DEFAULT '[]';
    CREATE INDEX scans_by_start ON scans (started_ms);
    CREATE TABLE exceptions (
        id INTEGER PRIMARY KEY,
        scan_id INTEGER NOT NULL REFERENCES scans (id) ON DELETE CASCADE,
        rule TEXT NOT NULL,
        file TEXT NOT NULL,
        line INTEGER NOT NULL,
        reason TEXT NOT NULL,
        user TEXT
    );
    CREATE INDEX exceptions_by_scan ON exceptions (scan_id);
    -- The changes, as in `git diff`.
    CREATE TABLE scan_files (
        id INTEGER PRIMARY KEY,
        scan_id INTEGER NOT NULL REFERENCES scans (id) ON DELETE CASCADE,
        path TEXT NOT NULL,
        old_path TEXT,
        note TEXT,
        code TEXT NOT NULL
    );
    CREATE INDEX scan_files_by_scan ON scan_files (scan_id);
    -- Prompt and response were deleted because they are old.
    ALTER TABLE ai_calls ADD COLUMN texts_deleted INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX ai_calls_with_texts ON ai_calls (started_ms) WHERE NOT texts_deleted;
    CREATE INDEX findings_with_code ON findings (scan_id) WHERE code IS NOT NULL;
    -- With all numbers, so that totals never read the long texts.
    DROP INDEX ai_calls_by_time;
    CREATE INDEX ai_calls_by_time ON ai_calls (started_ms, scan_id, check_type, status,
        input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, cost_usd);
    DROP INDEX ai_calls_by_scan;
    CREATE INDEX ai_calls_by_scan ON ai_calls (scan_id, input_tokens, output_tokens,
        cache_write_tokens);
",
];

/// Saved answers that nobody needed for this long are deleted.
const CACHE_DAYS: i64 = 30;

pub struct Store {
    connection: Connection,
}

/// A finished scan.
pub struct Scan<'a> {
    pub project: &'a Path,
    pub started_ms: i64,
    pub duration_ms: u128,
    pub scope: &'a str,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub blocked: bool,
    pub stopped: bool,
    /// Severities that stop a commit.
    pub block_on: &'a [Severity],
    pub files_checked: usize,
    pub ai_status: &'a str,
    pub ai_reason: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub model: &'a str,
    pub rule_pack: &'a str,
    /// Recognizes the same staged content again. Only for `odwarden commit`.
    pub content_key: Option<&'a str>,
    pub findings: &'a [Finding],
    pub exceptions: &'a [Exception],
    /// Who ran the scan. Only needed when there are exceptions.
    pub user: Option<String>,
    pub notices: &'a [String],
    pub files: &'a [FileDiff],
    pub calls: &'a [Call],
    /// Answers to keep, by key.
    pub learned: &'a [(String, Value)],
    pub keep_prompts_days: u32,
}

/// A finding that the user marked as wrong.
#[derive(Debug, PartialEq)]
pub struct Wrong {
    pub fingerprint: String,
    /// `fact` or `ai`.
    pub source: String,
    pub rule: String,
    pub file: String,
    pub line: u32,
    pub message: String,
    pub code: Option<String>,
    pub reason: Option<String>,
}

/// A finding of an earlier scan, as it was reported.
pub struct Saved {
    pub id: String,
    pub rule: String,
    pub severity: String,
    pub file: String,
    pub line: u32,
    pub message: String,
    pub failure: Option<String>,
    pub fix: String,
}

/// Token use of one day or one type of check.
#[derive(Debug, Default, PartialEq)]
pub struct Total {
    pub name: String,
    pub calls: u64,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub cost: f64,
}

impl Total {
    pub fn sum(rows: &[Self]) -> Self {
        let mut sum = Self {
            name: "Total".to_owned(),
            ..Self::default()
        };
        for row in rows {
            sum.calls += row.calls;
            sum.input += row.input;
            sum.cached += row.cached;
            sum.output += row.output;
            sum.cost += row.cost;
        }
        sum
    }
}

#[derive(Clone, Copy)]
pub enum GroupBy {
    Day,
    Check,
}

pub fn file() -> Option<PathBuf> {
    Some(data_folder()?.join("odwarden.db"))
}

impl Store {
    pub fn open() -> Result<Self> {
        Self::open_at(&file().context("the home folder is not known")?)
    }

    fn open_at(path: &Path) -> Result<Self> {
        let folder = path.parent().expect("the file is in a folder");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        // Created here, because SQLite would let other users read it. Its extra
        // files get the same rights.
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(path)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        let mut connection = Connection::open(path)?;
        // Two commits can run at the same time.
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "foreign_keys", true)?;
        // Deleted code is really overwritten.
        connection.pragma_update(None, "secure_delete", true)?;
        migrate(&mut connection)?;
        Ok(Self { connection })
    }

    pub fn save(&mut self, scan: &Scan) -> Result<i64> {
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let project = scan.project.to_string_lossy();
        transaction.execute(
            "INSERT OR IGNORE INTO projects (path) VALUES (?1)",
            [&project],
        )?;
        transaction.execute(
            "INSERT INTO scans (project_id, started_ms, duration_ms, scope, branch, head, blocked,
                 files_checked, ai_status, ai_reason, provider, model, rule_pack, program_version,
                 content_key, stopped, block_on, notices)
             VALUES ((SELECT id FROM projects WHERE path = ?1),
                 ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                project,
                scan.started_ms,
                number(scan.duration_ms),
                scan.scope,
                scan.branch,
                scan.head,
                scan.blocked,
                number(scan.files_checked),
                scan.ai_status,
                scan.ai_reason,
                scan.provider,
                scan.provider.map(|_| scan.model),
                scan.rule_pack,
                env!("CARGO_PKG_VERSION"),
                scan.content_key,
                scan.stopped,
                scan.block_on
                    .iter()
                    .map(|s| s.name())
                    .collect::<Vec<_>>()
                    .join(" "),
                redact(&serde_json::to_string(scan.notices)?),
            ],
        )?;
        let id = transaction.last_insert_rowid();
        for finding in scan.findings {
            transaction.execute(
                "INSERT INTO findings (scan_id, source, rule, severity, file, line, message, fix,
                     fingerprint, failure, rule_url, code)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    id,
                    finding.source.name(),
                    finding.rule,
                    finding.severity.name(),
                    redact(&finding.file.to_string_lossy()),
                    finding.line,
                    redact(&finding.message),
                    redact(&finding.fix),
                    finding.id,
                    finding.failure.as_deref().map(redact),
                    finding.rule_url,
                    finding.code.as_deref().map(redact),
                ],
            )?;
        }
        for exception in scan.exceptions {
            transaction.execute(
                "INSERT INTO exceptions (scan_id, rule, file, line, reason, user)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    id,
                    exception.rule,
                    redact(&exception.file.to_string_lossy()),
                    exception.line,
                    redact(&exception.reason),
                    scan.user.as_deref().map(redact),
                ],
            )?;
        }
        for file in scan.files {
            transaction.execute(
                "INSERT INTO scan_files (scan_id, path, old_path, note, code)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, file.path, file.old_path, file.note, file.code],
            )?;
        }
        for call in scan.calls {
            transaction.execute(
                "INSERT OR IGNORE INTO system_prompts (text) VALUES (?1)",
                [&call.system],
            )?;
            transaction.execute(
                "INSERT INTO ai_calls (scan_id, check_type, status, error, system_prompt_id, prompt,
                     response, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                     cost_usd, started_ms, duration_ms)
                 VALUES (?1, ?2, ?3, ?4, (SELECT id FROM system_prompts WHERE text = ?5),
                     ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    id,
                    call.check,
                    call.status,
                    call.error,
                    call.system,
                    call.prompt,
                    call.response,
                    number(call.usage.input),
                    number(call.usage.output),
                    number(call.usage.cache_read),
                    number(call.usage.cache_write),
                    call.usage.cost,
                    call.started_ms,
                    number(call.duration.as_millis()),
                ],
            )?;
        }
        for (key, answer) in scan.learned {
            transaction.execute(
                "INSERT OR REPLACE INTO ai_cache (key, answer, used_ms)
                 VALUES (?1, ?2, 1000 * unixepoch())",
                params![key, redact(&answer.to_string())],
            )?;
        }
        transaction.execute(
            "DELETE FROM ai_cache WHERE used_ms < 1000 * unixepoch('now', ?1)",
            [format!("-{CACHE_DAYS} days")],
        )?;
        delete_old_texts(&transaction, scan.keep_prompts_days)?;
        transaction.commit()?;
        Ok(id)
    }

    /// A saved answer. Problems with the database only cost another question.
    pub fn answer(&self, key: &str) -> Option<Value> {
        let answer: String = self
            .connection
            .query_row(
                "UPDATE ai_cache SET used_ms = 1000 * unixepoch() WHERE key = ?1 RETURNING answer",
                [key],
                |row| row.get(0),
            )
            .ok()?;
        serde_json::from_str(&answer).ok()
    }

    /// Whether this scan of the project passed, and was about exactly this content.
    pub fn has_passed(&self, project: &Path, scan: i64, content_key: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM scans s JOIN projects p ON p.id = s.project_id
             WHERE p.path = ?1 AND s.id = ?2 AND s.content_key = ?3 AND NOT s.blocked)",
            params![project.to_string_lossy(), scan, content_key],
            |row| row.get(0),
        )?)
    }

    /// The newest finding with this id in the project.
    pub fn finding(&self, project: &Path, id: &str) -> Result<Option<Saved>> {
        // Findings from before ids existed have an empty one.
        if id.is_empty() {
            return Ok(None);
        }
        let found = self.connection.query_row(
            "SELECT f.fingerprint, f.rule, f.severity, f.file, f.line, f.message, f.failure, f.fix
             FROM findings f JOIN scans s ON s.id = f.scan_id JOIN projects p ON p.id = s.project_id
             WHERE p.path = ?1 AND f.fingerprint = ?2 ORDER BY f.id DESC LIMIT 1",
            params![project.to_string_lossy(), id],
            |row| {
                Ok(Saved {
                    id: row.get(0)?,
                    rule: row.get(1)?,
                    severity: row.get(2)?,
                    file: row.get(3)?,
                    line: row.get(4)?,
                    message: row.get(5)?,
                    failure: row.get(6)?,
                    fix: row.get(7)?,
                })
            },
        );
        Ok(found.optional()?)
    }

    /// Everything marked as wrong in this project, the newest first.
    pub fn wrong(&self, project: &Path) -> Result<Vec<Wrong>> {
        let mut query = self.connection.prepare(
            "SELECT fingerprint, source, rule, file, line, message, code, reason
             FROM wrong_findings
             WHERE project_id = (SELECT id FROM projects WHERE path = ?1)
             ORDER BY marked_ms DESC, id DESC",
        )?;
        let rows = query.query_map([project.to_string_lossy()], |row| {
            Ok(Wrong {
                fingerprint: row.get(0)?,
                source: row.get(1)?,
                rule: row.get(2)?,
                file: row.get(3)?,
                line: row.get(4)?,
                message: row.get(5)?,
                code: row.get(6)?,
                reason: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Removes a finding from all scans of the project and remembers that it is
    /// wrong. Returns false when no scan has a finding with this id.
    pub fn mark_wrong(&mut self, project: &Path, id: &str, reason: Option<&str>) -> Result<bool> {
        // Findings from before this feature have an empty id.
        if id.is_empty() {
            return Ok(false);
        }
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let project = project.to_string_lossy();
        let added = transaction.execute(
            "INSERT OR REPLACE INTO wrong_findings (project_id, fingerprint, source, rule, file,
                 line, message, code, reason, marked_ms)
             SELECT s.project_id, f.fingerprint, f.source, f.rule, f.file, f.line, f.message,
                 f.code, ?3, 1000 * unixepoch()
             FROM findings f JOIN scans s ON s.id = f.scan_id JOIN projects p ON p.id = s.project_id
             WHERE p.path = ?1 AND f.fingerprint = ?2 ORDER BY f.id DESC LIMIT 1",
            params![project, id, reason.map(redact)],
        )?;
        let scans: Vec<i64> = transaction
            .prepare(
                "DELETE FROM findings WHERE fingerprint = ?2 AND scan_id IN (
                     SELECT s.id FROM scans s JOIN projects p ON p.id = s.project_id
                     WHERE p.path = ?1)
                 RETURNING scan_id",
            )?
            .query_map(params![project, id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // A scan that only stopped because of it did not block after all. The key
        // goes too, so that the commit hook never relies on this.
        transaction.execute(
            "UPDATE scans SET blocked = 0, content_key = NULL
             WHERE id IN (SELECT value FROM json_each(?1)) AND blocked AND NOT stopped
                 AND ai_status <> 'incomplete'
                 AND NOT EXISTS (SELECT 1 FROM findings f WHERE f.scan_id = scans.id
                     AND instr(scans.block_on, f.severity) > 0)",
            [serde_json::to_string(&scans)?],
        )?;
        transaction.commit()?;
        Ok(added > 0)
    }

    /// Deletes prompts, answers and code that are older than this. All numbers stay.
    pub fn delete_old_texts(&mut self, days: u32) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        delete_old_texts(&transaction, days)?;
        Ok(transaction.commit()?)
    }

    /// Makes a project known before its first scan.
    pub fn add_project(&self, path: &Path) -> Result<()> {
        self.connection.execute(
            "INSERT OR IGNORE INTO projects (path) VALUES (?1)",
            [path.to_string_lossy()],
        )?;
        Ok(())
    }

    /// Takes the mark away. Returns false when there was none.
    pub fn unmark_wrong(&mut self, project: &Path, id: &str) -> Result<bool> {
        let removed = self.connection.execute(
            "DELETE FROM wrong_findings WHERE fingerprint = ?2
             AND project_id = (SELECT id FROM projects WHERE path = ?1)",
            params![project.to_string_lossy(), id],
        )?;
        Ok(removed > 0)
    }

    /// Tokens since midnight that count for the daily limit.
    pub fn used_today(&self) -> Result<u64> {
        let sum: i64 = self.connection.query_row(
            "SELECT COALESCE(SUM(input_tokens + output_tokens + cache_write_tokens), 0)
             FROM ai_calls
             WHERE started_ms >= 1000 * unixepoch('now', 'localtime', 'start of day', 'utc')",
            [],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(sum).unwrap_or_default())
    }

    /// Token use of the last days, today included. Newest day first, or the
    /// most expensive check first.
    pub fn totals(&self, by: GroupBy, days: u32) -> Result<Vec<Total>> {
        let (name, order) = match by {
            GroupBy::Day => (
                "date(started_ms / 1000, 'unixepoch', 'localtime')",
                "1 DESC",
            ),
            GroupBy::Check => ("check_type", "6 DESC, 1"),
        };
        let mut query = self.connection.prepare(&format!(
            "SELECT {name}, COUNT(*), SUM(input_tokens + cache_write_tokens),
                 SUM(cache_read_tokens), SUM(output_tokens), SUM(cost_usd)
             FROM ai_calls
             WHERE started_ms >=
                 1000 * unixepoch('now', 'localtime', 'start of day', ?1, 'utc')
             GROUP BY 1 ORDER BY {order}"
        ))?;
        let since = format!("-{} days", days.saturating_sub(1));
        let rows = query.query_map([since], |row| {
            let count = |index| -> rusqlite::Result<u64> {
                Ok(u64::try_from(row.get::<_, i64>(index)?).unwrap_or_default())
            };
            Ok(Total {
                name: row.get(0)?,
                calls: count(1)?,
                input: count(2)?,
                cached: count(3)?,
                output: count(4)?,
                cost: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn delete_old_texts(connection: &Connection, days: u32) -> Result<()> {
    let since = format!("-{days} days");
    let deleted = connection.execute(
        "UPDATE ai_calls SET prompt = '', response = '', texts_deleted = 1
         WHERE started_ms < 1000 * unixepoch('now', ?1) AND NOT texts_deleted",
        [&since],
    )?;
    for sql in [
        "DELETE FROM scan_files WHERE scan_id IN (
             SELECT id FROM scans WHERE started_ms < 1000 * unixepoch('now', ?1))",
        "UPDATE findings SET code = NULL WHERE code IS NOT NULL AND scan_id IN (
             SELECT id FROM scans WHERE started_ms < 1000 * unixepoch('now', ?1))",
    ] {
        connection.execute(sql, [&since])?;
    }
    if deleted > 0 {
        // Rules that no other call used.
        connection.execute_batch(
            "INSERT OR IGNORE INTO system_prompts (text) VALUES ('');
             UPDATE ai_calls SET system_prompt_id = (SELECT id FROM system_prompts WHERE text = '')
             WHERE texts_deleted;
             DELETE FROM system_prompts WHERE text <> ''
                 AND id NOT IN (SELECT system_prompt_id FROM ai_calls);",
        )?;
    }
    Ok(())
}

fn migrate(connection: &mut Connection) -> Result<()> {
    let version = |connection: &Connection| -> Result<usize> {
        let version: Option<i64> = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .optional()?;
        Ok(usize::try_from(version.unwrap_or_default())?)
    };
    if version(connection)? == MIGRATIONS.len() {
        return Ok(());
    }
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // Another process may have done it while this one waited.
    let current = version(&transaction)?;
    if current > MIGRATIONS.len() {
        bail!("the database was made by a newer version of OdWarden");
    }
    for step in &MIGRATIONS[current..] {
        transaction.execute_batch(step)?;
    }
    transaction.pragma_update(None, "user_version", number(MIGRATIONS.len()))?;
    transaction.commit()?;
    Ok(())
}

fn number(value: impl TryInto<i64>) -> i64 {
    value.try_into().unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::ai::provider::Usage;

    fn call(check: &'static str, days_ago: i64) -> Call {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        Call {
            check,
            system: "rules".into(),
            prompt: "code".into(),
            response: "answer".into(),
            status: "ok",
            error: None,
            usage: Usage {
                input: 10,
                output: 5,
                cache_read: 1000,
                cache_write: 100,
                cost: 0.5,
            },
            started_ms: number(now.as_millis()) - days_ago * 24 * 3600 * 1000,
            duration: Duration::from_millis(1500),
        }
    }

    fn save(store: &mut Store, calls: &[Call]) -> i64 {
        let scan = Scan {
            project: Path::new("/a"),
            started_ms: 1,
            duration_ms: 2,
            scope: "staged",
            branch: None,
            head: None,
            blocked: false,
            stopped: false,
            block_on: &[Severity::Blocker],
            files_checked: 1,
            ai_status: "done",
            ai_reason: None,
            provider: Some("fake"),
            model: "m",
            rule_pack: "p",
            content_key: None,
            findings: &[],
            exceptions: &[],
            user: None,
            notices: &[],
            files: &[],
            calls,
            learned: &[],
            keep_prompts_days: 90,
        };
        store.save(&scan).unwrap()
    }

    #[test]
    fn totals_per_day_and_check_and_the_daily_use() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::open_at(&folder.path().join("a/b.db")).unwrap();
        assert_eq!(store.used_today().unwrap(), 0);
        save(&mut store, &[call("security", 0), call("performance", 0)]);
        save(&mut store, &[call("security", 2), call("security", 60)]);
        assert_eq!(store.used_today().unwrap(), 230);
        let days = store.totals(GroupBy::Day, 30).unwrap();
        assert_eq!(days.len(), 2);
        assert_eq!(
            (days[0].calls, days[0].input, days[0].cached),
            (2, 220, 2000)
        );
        assert!(days[0].name > days[1].name);
        let checks = store.totals(GroupBy::Check, 30).unwrap();
        assert_eq!((checks[0].name.as_str(), checks[0].calls), ("security", 2));
        assert_eq!(store.totals(GroupBy::Day, 1).unwrap().len(), 1);
    }

    #[test]
    fn the_same_rules_are_saved_once_and_nobody_else_can_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("data/a.db");
        let mut store = Store::open_at(&path).unwrap();
        save(&mut store, &[call("security", 0), call("security", 0)]);
        let count = |table: &str| -> i64 {
            let query = format!("SELECT COUNT(*) FROM {table}");
            store
                .connection
                .query_row(&query, [], |row| row.get(0))
                .unwrap()
        };
        assert_eq!((count("system_prompts"), count("ai_calls")), (1, 2));
        for entry in std::fs::read_dir(path.parent().unwrap()).unwrap() {
            let entry = entry.unwrap();
            let mode = entry.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{:?}", entry.path());
        }
        let mode = path
            .parent()
            .unwrap()
            .metadata()
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0);
    }

    #[test]
    fn a_database_of_the_first_version_is_updated() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(MIGRATIONS[0]).unwrap();
        old.execute_batch(
            "INSERT INTO projects (path) VALUES ('/a');
             INSERT INTO scans VALUES (1, 1, 0, 0, 'staged', '', '', 1, 1, 'off', '', '', '', '', '');
             INSERT INTO findings VALUES (1, 1, 'fact', 'r', 'blocker', 'a.py', 1, 'm', 'f');
             PRAGMA user_version = 1;",
        )
        .unwrap();
        drop(old);
        let mut store = Store::open_at(&path).unwrap();
        // Old findings have no id, so nothing can be marked by accident.
        assert!(!store.mark_wrong(Path::new("/a"), "", None).unwrap());
        assert!(!store.mark_wrong(Path::new("/a"), "0a1b2c3d", None).unwrap());
        let count = store
            .connection
            .query_row("SELECT COUNT(*) FROM findings", [], |row| row.get(0));
        assert_eq!(count, Ok(1));
    }

    #[test]
    fn answers_are_kept_while_they_are_used() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::open_at(&folder.path().join("a.db")).unwrap();
        let learned = [
            ("used".to_owned(), serde_json::json!({"a": "é"})),
            ("old".to_owned(), Value::Null),
        ];
        for (key, answer) in &learned {
            store
                .connection
                .execute(
                    "INSERT INTO ai_cache VALUES (?1, ?2, 0)",
                    [key, &answer.to_string()],
                )
                .unwrap();
        }
        assert_eq!(store.answer("used").as_ref(), Some(&learned[0].1));
        assert_eq!(store.answer("unknown"), None);
        save(&mut store, &[]);
        assert!(store.answer("used").is_some());
        assert!(store.answer("old").is_none());
    }

    #[test]
    fn old_texts_are_deleted_and_the_numbers_stay() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::open_at(&folder.path().join("a.db")).unwrap();
        let mut old = call("security", 100);
        old.system = "old rules".into();
        save(&mut store, &[old, call("security", 80)]);
        // Saving a scan has already cleaned up.
        let texts = |store: &Store| -> Vec<(String, String)> {
            let sql = "SELECT s.text, c.prompt || c.response FROM ai_calls c
                       JOIN system_prompts s ON s.id = c.system_prompt_id ORDER BY c.id";
            let mut query = store.connection.prepare(sql).unwrap();
            let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
            rows.unwrap().map(Result::unwrap).collect()
        };
        let kept = ("rules".to_owned(), "codeanswer".to_owned());
        let empty = (String::new(), String::new());
        assert_eq!(texts(&store), [empty.clone(), kept]);
        let before = store.totals(GroupBy::Check, 365).unwrap();
        store.delete_old_texts(30).unwrap();
        assert_eq!(texts(&store), [empty.clone(), empty]);
        assert_eq!(store.totals(GroupBy::Check, 365).unwrap(), before);
        assert_eq!(before[0].calls, 2);
        let count = "SELECT COUNT(*) FROM system_prompts";
        let count = store.connection.query_row(count, [], |row| row.get(0));
        assert_eq!(count, Ok(1));
    }

    #[test]
    fn a_newer_database_is_not_touched() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.db");
        let store = Store::open_at(&path).unwrap();
        store
            .connection
            .pragma_update(None, "user_version", 99)
            .unwrap();
        drop(store);
        assert!(Store::open_at(&path).is_err());
        // Opening twice works as long as the version is known.
        let path = folder.path().join("b.db");
        Store::open_at(&path).unwrap();
        Store::open_at(&path).unwrap();
    }
}
