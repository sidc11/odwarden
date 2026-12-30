//! The record of every scan, in one SQLite file that only the user can read. It
//! holds prompts, and so private source code, and never leaves the computer.

use std::fs::{DirBuilder, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};

use crate::ai::Call;
use crate::checks::secrets::redact;
use crate::finding::{Finding, Severity};
use crate::rules::data_folder;

/// One entry per version of the layout. Entries are only ever added.
const MIGRATIONS: [&str; 1] = ["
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
"];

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
    pub files_checked: usize,
    pub ai_status: &'a str,
    pub ai_reason: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub model: &'a str,
    pub rule_pack: &'a str,
    pub findings: &'a [Finding],
    pub calls: &'a [Call],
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
                 files_checked, ai_status, ai_reason, provider, model, rule_pack, program_version)
             VALUES ((SELECT id FROM projects WHERE path = ?1),
                 ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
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
            ],
        )?;
        let id = transaction.last_insert_rowid();
        for finding in scan.findings {
            let severity = match finding.severity {
                Severity::Blocker => "blocker",
                Severity::Warning => "warning",
            };
            transaction.execute(
                "INSERT INTO findings (scan_id, source, rule, severity, file, line, message, fix)
                 VALUES (?1, 'fact', ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    finding.rule,
                    severity,
                    redact(&finding.file.to_string_lossy()),
                    finding.line,
                    redact(&finding.message),
                    finding.fix,
                ],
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
        transaction.commit()?;
        Ok(id)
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
            files_checked: 1,
            ai_status: "done",
            ai_reason: None,
            provider: Some("fake"),
            model: "m",
            rule_pack: "p",
            findings: &[],
            calls,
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
