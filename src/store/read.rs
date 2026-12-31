//! What the dashboard shows. Only confirmed problems are in the record, and
//! only they are counted.

use std::path::PathBuf;

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};

use super::Store;
use crate::finding::{Finding, Severity, Source};
use crate::policy::exceptions::Exception;

/// Rows on one page of a list.
pub const PAGE: u32 = 50;

/// The result of a scan `s`.
const RESULT: &str = "CASE WHEN s.stopped THEN 'stopped' WHEN s.blocked THEN 'blocked'
    WHEN EXISTS (SELECT 1 FROM findings f WHERE f.scan_id = s.id) THEN 'warning'
    ELSE 'passed' END";
/// The start of this many days, today included, as in `Store::totals`.
const SINCE: &str = "1000 * unixepoch('now', 'localtime', 'start of day', ?1, 'utc')";

fn since(days: u32) -> String {
    format!("-{} days", days.saturating_sub(1))
}

/// Local time of a column with milliseconds.
fn time(column: &str) -> String {
    format!("strftime('%Y-%m-%d %H:%M', {column} / 1000, 'unixepoch', 'localtime')")
}

pub struct Project {
    pub id: i64,
    pub path: PathBuf,
}

/// What a list shows. `None` means everything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub project: Option<i64>,
    pub branch: Option<String>,
    /// The first and the last day, as `2026-12-31`.
    pub from: Option<String>,
    pub to: Option<String>,
    /// `blocked`, `warning`, `passed` or `stopped`.
    pub result: Option<String>,
    /// Kind of AI check, only for the list of AI calls.
    pub check: Option<String>,
}

pub struct ScanRow {
    pub id: i64,
    pub project: PathBuf,
    pub branch: Option<String>,
    pub time: String,
    pub result: String,
    pub blockers: u32,
    pub warnings: u32,
    pub tokens: u64,
    pub duration_ms: u64,
}

pub struct ScanDetails {
    pub row: ScanRow,
    pub head: Option<String>,
    pub scope: String,
    pub files_checked: u32,
    pub ai_status: String,
    pub ai_reason: Option<String>,
    pub model: Option<String>,
    pub rule_pack: String,
    pub program_version: String,
    pub notices: Vec<String>,
    /// The worst first.
    pub findings: Vec<Finding>,
    pub exceptions: Vec<Exception>,
    pub files: Vec<SavedFile>,
    pub calls: Vec<CallRow>,
}

pub struct SavedFile {
    pub id: i64,
    pub path: String,
    pub old_path: Option<String>,
    pub note: Option<String>,
    pub code: String,
}

pub struct CallRow {
    pub id: i64,
    pub scan: i64,
    pub project: PathBuf,
    pub check: String,
    pub status: String,
    pub time: String,
    pub duration_ms: u64,
    pub input: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub output: u64,
    pub cost: f64,
}

pub struct CallDetails {
    pub row: CallRow,
    pub model: Option<String>,
    pub error: Option<String>,
    pub system: String,
    pub prompt: String,
    pub response: String,
    pub texts_deleted: bool,
}

/// How often the scans of a period had each result.
#[derive(Debug, Default, PartialEq)]
pub struct Results {
    pub all: u32,
    pub blocked: u32,
    pub warning: u32,
    pub passed: u32,
}

pub struct Issue {
    pub rule: String,
    /// Different places, however often they were scanned.
    pub places: u32,
}

/// An accepted finding. The same one in several scans is one row.
pub struct Ignored {
    pub project: PathBuf,
    pub rule: String,
    pub file: String,
    pub line: u32,
    pub reason: String,
    /// Who ran the first scan with it.
    pub user: Option<String>,
    pub first: String,
    pub last: String,
    pub last_scan: i64,
}

fn count(row: &Row, index: usize) -> rusqlite::Result<u64> {
    Ok(u64::try_from(row.get::<_, i64>(index)?).unwrap_or_default())
}

fn path(row: &Row, index: usize) -> rusqlite::Result<PathBuf> {
    Ok(PathBuf::from(row.get::<_, String>(index)?))
}

fn scan_columns() -> String {
    format!(
        "s.id, p.path, s.branch, {}, {RESULT},
         (SELECT COUNT(*) FROM findings f WHERE f.scan_id = s.id AND f.severity = 'blocker'),
         (SELECT COUNT(*) FROM findings f WHERE f.scan_id = s.id AND f.severity = 'warning'),
         (SELECT COALESCE(SUM(input_tokens + cache_write_tokens + output_tokens), 0)
             FROM ai_calls c WHERE c.scan_id = s.id),
         s.duration_ms",
        time("s.started_ms")
    )
}

fn scan_row(row: &Row) -> rusqlite::Result<ScanRow> {
    Ok(ScanRow {
        id: row.get(0)?,
        project: path(row, 1)?,
        branch: row.get(2)?,
        time: row.get(3)?,
        result: row.get(4)?,
        blockers: row.get(5)?,
        warnings: row.get(6)?,
        tokens: count(row, 7)?,
        duration_ms: count(row, 8)?,
    })
}

fn call_columns() -> String {
    format!(
        "c.id, c.scan_id, p.path, c.check_type, c.status, {}, c.duration_ms, c.input_tokens,
         c.cache_write_tokens, c.cache_read_tokens, c.output_tokens, c.cost_usd",
        time("c.started_ms")
    )
}

fn call_row(row: &Row) -> rusqlite::Result<CallRow> {
    Ok(CallRow {
        id: row.get(0)?,
        scan: row.get(1)?,
        project: path(row, 2)?,
        check: row.get(3)?,
        status: row.get(4)?,
        time: row.get(5)?,
        duration_ms: count(row, 6)?,
        input: count(row, 7)?,
        cache_write: count(row, 8)?,
        cache_read: count(row, 9)?,
        output: count(row, 10)?,
        cost: row.get(11)?,
    })
}

const CALL_TABLES: &str =
    "ai_calls c JOIN scans s ON s.id = c.scan_id JOIN projects p ON p.id = s.project_id";

impl Store {
    pub fn projects(&self) -> Result<Vec<Project>> {
        let sql = "SELECT id, path FROM projects ORDER BY path";
        self.rows(sql, [], |row| {
            Ok(Project {
                id: row.get(0)?,
                path: path(row, 1)?,
            })
        })
    }

    /// The branches that were scanned, for one project or for all.
    pub fn branches(&self, project: Option<i64>) -> Result<Vec<String>> {
        let sql = "SELECT DISTINCT branch FROM scans
                   WHERE branch IS NOT NULL AND (?1 IS NULL OR project_id = ?1) ORDER BY branch";
        self.rows(sql, [project], |row| row.get(0))
    }

    /// One page of the list, the newest scan first, and the length of the list.
    pub fn scans(&self, filter: &Filter, page: u32) -> Result<(Vec<ScanRow>, u32)> {
        let tables = format!(
            "FROM scans s JOIN projects p ON p.id = s.project_id
             WHERE (?1 IS NULL OR s.project_id = ?1) AND (?2 IS NULL OR s.branch = ?2)
                 AND (?3 IS NULL OR s.started_ms >= 1000 * unixepoch(?3, 'utc'))
                 AND (?4 IS NULL OR s.started_ms < 1000 * unixepoch(?4, '+1 day', 'utc'))
                 AND (?5 IS NULL OR {RESULT} = ?5)"
        );
        let Filter {
            project,
            branch,
            from,
            to,
            result,
            ..
        } = filter;
        let all = self.connection.query_row(
            &format!("SELECT COUNT(*) {tables}"),
            params![project, branch, from, to, result],
            |row| row.get(0),
        )?;
        let rows = self.rows(
            &format!(
                "SELECT {} {tables} ORDER BY s.started_ms DESC, s.id DESC LIMIT {PAGE} OFFSET ?6",
                scan_columns()
            ),
            params![project, branch, from, to, result, offset(page)],
            scan_row,
        )?;
        Ok((rows, all))
    }

    pub fn scan(&self, id: i64) -> Result<Option<ScanDetails>> {
        let sql = format!(
            "SELECT {}, s.head, s.scope, s.files_checked, s.ai_status, s.ai_reason, s.model,
                 s.rule_pack, s.program_version, s.notices
             FROM scans s JOIN projects p ON p.id = s.project_id WHERE s.id = ?1",
            scan_columns()
        );
        let found = self.connection.query_row(&sql, [id], |row| {
            Ok(ScanDetails {
                row: scan_row(row)?,
                head: row.get(9)?,
                scope: row.get(10)?,
                files_checked: row.get(11)?,
                ai_status: row.get(12)?,
                ai_reason: row.get(13)?,
                model: row.get(14)?,
                rule_pack: row.get(15)?,
                program_version: row.get(16)?,
                notices: serde_json::from_str(&row.get::<_, String>(17)?).unwrap_or_default(),
                findings: Vec::new(),
                exceptions: Vec::new(),
                files: Vec::new(),
                calls: Vec::new(),
            })
        });
        let Some(mut scan) = found.optional()? else {
            return Ok(None);
        };
        scan.findings = self.rows(
            "SELECT fingerprint, rule, rule_url, severity, file, line, message, failure, fix, source
             FROM findings WHERE scan_id = ?1 ORDER BY severity, file, line, id",
            [id],
            |row| {
                Ok(Finding {
                    id: row.get(0)?,
                    rule: row.get(1)?,
                    rule_url: row.get(2)?,
                    severity: Severity::from_name(&row.get::<_, String>(3)?),
                    file: path(row, 4)?,
                    line: row.get(5)?,
                    message: row.get(6)?,
                    failure: row.get(7)?,
                    fix: row.get(8)?,
                    source: Source::from_name(&row.get::<_, String>(9)?),
                    code: None,
                })
            },
        )?;
        scan.exceptions = self.rows(
            "SELECT rule, file, line, reason FROM exceptions WHERE scan_id = ?1 ORDER BY id",
            [id],
            |row| {
                Ok(Exception {
                    rule: row.get(0)?,
                    file: path(row, 1)?,
                    line: row.get(2)?,
                    reason: row.get(3)?,
                })
            },
        )?;
        scan.files = self.rows(
            "SELECT id, path, old_path, note, code FROM scan_files WHERE scan_id = ?1 ORDER BY id",
            [id],
            saved_file,
        )?;
        scan.calls = self.rows(
            &format!(
                "SELECT {} FROM {CALL_TABLES} WHERE c.scan_id = ?1 ORDER BY c.started_ms, c.id",
                call_columns()
            ),
            [id],
            call_row,
        )?;
        Ok(Some(scan))
    }

    /// One file of a scan.
    pub fn scan_file(&self, scan: i64, file: i64) -> Result<Option<SavedFile>> {
        let sql = "SELECT id, path, old_path, note, code FROM scan_files
                   WHERE scan_id = ?1 AND id = ?2";
        let found = self.connection.query_row(sql, [scan, file], saved_file);
        Ok(found.optional()?)
    }

    /// One page of the AI calls, the newest first, and the length of the list.
    pub fn calls(&self, filter: &Filter, page: u32) -> Result<(Vec<CallRow>, u32)> {
        let tables = format!(
            "FROM {CALL_TABLES}
             WHERE (?1 IS NULL OR s.project_id = ?1) AND (?2 IS NULL OR c.check_type = ?2)
                 AND (?3 IS NULL OR c.started_ms >= 1000 * unixepoch(?3, 'utc'))
                 AND (?4 IS NULL OR c.started_ms < 1000 * unixepoch(?4, '+1 day', 'utc'))"
        );
        let Filter {
            project,
            check,
            from,
            to,
            ..
        } = filter;
        let all = self.connection.query_row(
            &format!("SELECT COUNT(*) {tables}"),
            params![project, check, from, to],
            |row| row.get(0),
        )?;
        let rows = self.rows(
            &format!(
                "SELECT {} {tables} ORDER BY c.started_ms DESC, c.id DESC LIMIT {PAGE} OFFSET ?5",
                call_columns()
            ),
            params![project, check, from, to, offset(page)],
            call_row,
        )?;
        Ok((rows, all))
    }

    pub fn call(&self, id: i64) -> Result<Option<CallDetails>> {
        let sql = format!(
            "SELECT {}, s.model, c.error, r.text, c.prompt, c.response, c.texts_deleted
             FROM {CALL_TABLES} JOIN system_prompts r ON r.id = c.system_prompt_id
             WHERE c.id = ?1",
            call_columns()
        );
        let found = self.connection.query_row(&sql, [id], |row| {
            Ok(CallDetails {
                row: call_row(row)?,
                model: row.get(12)?,
                error: row.get(13)?,
                system: row.get(14)?,
                prompt: row.get(15)?,
                response: row.get(16)?,
                texts_deleted: row.get(17)?,
            })
        });
        Ok(found.optional()?)
    }

    pub fn results(&self, days: u32) -> Result<Results> {
        let sql = format!(
            "SELECT {RESULT}, COUNT(*) FROM scans s WHERE s.started_ms >= {SINCE} GROUP BY 1"
        );
        let mut results = Results::default();
        for (name, number) in self.rows(&sql, [since(days)], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
        })? {
            results.all += number;
            match name.as_str() {
                "blocked" => results.blocked = number,
                "warning" => results.warning = number,
                "passed" => results.passed = number,
                _ => {}
            }
        }
        Ok(results)
    }

    /// The rules with the most confirmed problems.
    pub fn issues(&self, days: u32) -> Result<Vec<Issue>> {
        let sql = format!(
            "SELECT f.rule, COUNT(DISTINCT s.project_id || ' ' || f.fingerprint)
             FROM scans s JOIN findings f ON f.scan_id = s.id
             WHERE s.started_ms >= {SINCE} GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT 8"
        );
        self.rows(&sql, [since(days)], |row| {
            Ok(Issue {
                rule: row.get(0)?,
                places: row.get(1)?,
            })
        })
    }

    /// Every accepted finding, the one that was seen last first.
    pub fn ignored(&self) -> Result<Vec<Ignored>> {
        let sql = format!(
            "WITH same AS (
                 SELECT MIN(e.id) AS first, MAX(e.id) AS last FROM exceptions e
                 JOIN scans s ON s.id = e.scan_id
                 GROUP BY s.project_id, e.rule, e.file, e.reason
             )
             SELECT p.path, e.rule, e.file, e.line, e.reason, o.user, {}, {}, s.id
             FROM same JOIN exceptions e ON e.id = same.last JOIN scans s ON s.id = e.scan_id
             JOIN projects p ON p.id = s.project_id
             JOIN exceptions o ON o.id = same.first JOIN scans t ON t.id = o.scan_id
             ORDER BY e.id DESC LIMIT 500",
            time("t.started_ms"),
            time("s.started_ms")
        );
        self.rows(&sql, [], |row| {
            Ok(Ignored {
                project: path(row, 0)?,
                rule: row.get(1)?,
                file: row.get(2)?,
                line: row.get(3)?,
                reason: row.get(4)?,
                user: row.get(5)?,
                first: row.get(6)?,
                last: row.get(7)?,
                last_scan: row.get(8)?,
            })
        })
    }

    /// How the newest AI calls ended. Only names of results, never a text.
    pub fn call_results(&self, days: u32) -> Result<Vec<(String, u32)>> {
        let sql = format!(
            "SELECT status, COUNT(*) FROM ai_calls WHERE started_ms >= {SINCE}
             GROUP BY 1 ORDER BY 2 DESC, 1"
        );
        self.rows(&sql, [since(days)], |row| Ok((row.get(0)?, row.get(1)?)))
    }

    /// The version of the layout and the number of all scans.
    pub fn version_and_scans(&self) -> Result<(u32, u32)> {
        let version = self
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let scans = self
            .connection
            .query_row("SELECT COUNT(*) FROM scans", [], |row| row.get(0))?;
        Ok((version, scans))
    }

    fn rows<T>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
        read: impl FnMut(&Row) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let mut query = self.connection.prepare(sql)?;
        let rows = query.query_map(params, read)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// Pages are counted from 1.
fn offset(page: u32) -> i64 {
    i64::from(page.saturating_sub(1)) * i64::from(PAGE)
}

fn saved_file(row: &Row) -> rusqlite::Result<SavedFile> {
    Ok(SavedFile {
        id: row.get(0)?,
        path: row.get(1)?,
        old_path: row.get(2)?,
        note: row.get(3)?,
        code: row.get(4)?,
    })
}
