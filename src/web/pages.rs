//! The pages. Templates escape every text; the only prepared HTML is the
//! coloured code from `highlight` and the logo.

use std::collections::HashMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use askama::Template;
use axum::Router;
use axum::extract::{Form, FromRequestParts, Path as Part, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};

use super::highlight::{Highlighter, State as CodeState};
use super::runs::{Order, Progress, Run, Runs};
use super::{access, assets, text};
use crate::ai::{Review, Status, VERIFICATION};
use crate::checks::secrets::redact;
use crate::cli;
use crate::config::{self, Config, OnAiError, ProviderKind, Storage};
use crate::diff::{self, CUT, Kind, SECRET};
use crate::explain;
use crate::finding::Finding;
use crate::report::{Format, Report, fix_prompt};
use crate::rules::Pack;
use crate::rules::mapping::Pass;
use crate::store::read::{
    CallDetails, CallRow, Filter, Ignored, Issue, PAGE, Results, SavedFile, ScanDetails, ScanRow,
};
use crate::store::{self, GroupBy, Store, Total};

/// Scans on the overview.
const RECENT: usize = 8;
/// With more code than this, files without a problem are loaded when opened.
const MAX_AT_ONCE: usize = 60_000;
const RESULTS: [&str; 4] = ["blocked", "warning", "passed", "stopped"];
const CHECKS: [&str; 4] = [
    Pass::Security.name(),
    Pass::Performance.name(),
    Pass::Guidelines.name(),
    VERIFICATION,
];

pub fn router(runs: Arc<Runs>) -> Router {
    Router::new()
        .route("/", get(overview))
        .route("/scans", get(scans))
        .route("/scans/{id}", get(scan))
        .route("/scans/{id}/export.md", get(export))
        .route("/scans/{id}/files/{file}", get(file))
        .route("/scans/{id}/wrong", post(wrong))
        .route("/calls", get(calls))
        .route("/calls/{id}", get(call))
        .route("/exceptions", get(exceptions))
        .route("/settings", get(settings))
        .route("/help", get(help))
        .route("/about", get(about))
        .route("/runs", post(start_run))
        .route("/runs/{id}", get(run))
        .route("/runs/{id}/stop", post(stop_run))
        .route("/assets/{version}/{name}", get(assets::file))
        .fallback(async |theme: Theme| not_found(theme))
        .with_state(runs)
}

/// The choice of the user, from the cookie: empty for the theme of the system.
#[derive(Clone, Copy)]
struct Theme(&'static str);

impl<S: Sync> FromRequestParts<S> for Theme {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let found = access::cookies(&parts.headers).find(|(name, _)| *name == "odwarden-theme");
        Ok(Self(match found {
            Some((_, "light")) => "light",
            Some((_, "dark")) => "dark",
            _ => "",
        }))
    }
}

/// What every page has.
struct Frame {
    title: String,
    /// The entry of the menu that is marked.
    nav: &'static str,
    theme: &'static str,
    version: &'static str,
}

impl Frame {
    fn new(theme: Theme, nav: &'static str, title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            nav,
            theme: theme.0,
            version: env!("CARGO_PKG_VERSION"),
        }
    }

    fn is_current(&self, nav: &str) -> bool {
        self.nav == nav
    }

    fn is_theme(&self, theme: &str) -> bool {
        self.theme == theme
    }

    fn logo(&self) -> &'static str {
        &assets::LOGO
    }

    fn links(&self) -> [(&'static str, &'static str); 7] {
        [
            ("/", "Overview"),
            ("/scans", "Scans"),
            ("/calls", "AI calls"),
            ("/exceptions", "Exceptions"),
            ("/settings", "Settings"),
            ("/help", "Help"),
            ("/about", "About"),
        ]
    }
}

#[derive(Template)]
#[template(path = "message.html")]
struct MessagePage {
    frame: Frame,
    text: String,
}

fn message(theme: Theme, status: StatusCode, title: &str, text: String) -> Response {
    let page = MessagePage {
        frame: Frame::new(theme, "", title),
        text,
    };
    (status, Html(page.render().unwrap_or_default())).into_response()
}

fn not_found(theme: Theme) -> Response {
    let text = "There is nothing at this address. A scan may belong to another database.";
    message(theme, StatusCode::NOT_FOUND, "Not found", text.to_owned())
}

fn failed(theme: Theme, error: &anyhow::Error) -> Response {
    let text = redact(&format!("{error:#}"));
    let status = StatusCode::INTERNAL_SERVER_ERROR;
    message(theme, status, "This did not work", text)
}

/// Makes an answer from the record, on a thread that may wait for the disk.
/// `None` means that there is no such page.
async fn answer<R: IntoResponse>(
    theme: Theme,
    work: impl FnOnce(&mut Store) -> Result<Option<R>> + Send + 'static,
) -> Response {
    let done = tokio::task::spawn_blocking(move || {
        let result = Store::open().and_then(|mut store| work(&mut store));
        match result {
            Ok(Some(answer)) => answer.into_response(),
            Ok(None) => not_found(theme),
            Err(error) => failed(theme, &error),
        }
    });
    done.await
        .unwrap_or_else(|_| failed(theme, &anyhow::anyhow!("the page could not be made")))
}

fn html(page: &impl Template) -> Result<Option<Html<String>>> {
    Ok(Some(Html(page.render()?)))
}

struct ProjectView {
    id: i64,
    name: String,
    path: String,
    exists: bool,
}

fn projects(store: &Store) -> Result<Vec<ProjectView>> {
    let projects = store.projects()?.into_iter().map(|project| ProjectView {
        id: project.id,
        name: text::project(&project.path),
        path: at_home(&project.path),
        exists: project.path.is_dir(),
    });
    Ok(projects.collect())
}

/// Projects that can be scanned.
fn runnable(store: &Store) -> Result<Vec<ProjectView>> {
    let mut projects = projects(store)?;
    projects.retain(|project| project.exists);
    Ok(projects)
}

/// With `~` for the home folder.
fn at_home(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home.and_then(|home| path.strip_prefix(home).ok().map(Path::to_owned)) {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

/// `1 blocker, 2 warnings`
fn problems(scan: &ScanRow) -> String {
    let parts: Vec<String> = [(scan.blockers, "blocker"), (scan.warnings, "warning")]
        .into_iter()
        .filter(|(number, _)| *number > 0)
        .map(|(number, name)| text::count(number, name))
        .collect();
    if parts.is_empty() {
        "No confirmed problems".to_owned()
    } else {
        parts.join(", ")
    }
}

/// Whether a filter is set to this value.
fn is<T: PartialEq>(chosen: &Option<T>, value: &T) -> bool {
    chosen.as_ref() == Some(value)
}

fn is_text(chosen: &Option<String>, value: &str) -> bool {
    chosen.as_deref() == Some(value)
}

/// The place of a rule in the help.
fn anchor(rule: &str) -> String {
    format!("rule-{}", rule.replace('/', "-"))
}

type Values = Query<HashMap<String, String>>;

#[derive(Template)]
#[template(path = "overview.html")]
struct OverviewPage {
    frame: Frame,
    days: u32,
    periods: Vec<(u32, &'static str, bool)>,
    results: Results,
    projects: Vec<ProjectView>,
    scans: Vec<ScanRow>,
    issues: Vec<Issue>,
    by_day: Vec<Total>,
    by_check: Vec<Total>,
    total: Total,
}

async fn overview(theme: Theme, Query(values): Values) -> Response {
    let days = values.get("days").and_then(|days| days.parse().ok());
    let days = days.unwrap_or(30).clamp(1, 3650);
    answer(theme, move |store| {
        let (mut scans, _) = store.scans(&Filter::default(), 1)?;
        scans.truncate(RECENT);
        let by_check = store.totals(GroupBy::Check, days)?;
        html(&OverviewPage {
            frame: Frame::new(theme, "Overview", "Overview"),
            days,
            periods: [
                (7, "7 days"),
                (30, "30 days"),
                (90, "90 days"),
                (365, "1 year"),
            ]
            .map(|(value, name)| (value, name, value == days))
            .to_vec(),
            results: store.results(days)?,
            projects: runnable(store)?,
            scans,
            issues: store.issues(days)?,
            by_day: store.totals(GroupBy::Day, days)?,
            total: Total::sum(&by_check),
            by_check,
        })
    })
    .await
}

/// Links to the pages of a long list.
struct Pager {
    text: String,
    previous: String,
    next: String,
}

impl Pager {
    fn new(address: &str, filter: &Filter, page: u32, all: u32) -> Self {
        let last = all.div_ceil(PAGE).max(1);
        let link = |page: u32| {
            let project = filter.project.map(|id| id.to_string()).unwrap_or_default();
            let text = |value: &Option<String>| value.clone().unwrap_or_default();
            let query = text::query(&[
                ("project", &project),
                ("branch", &text(&filter.branch)),
                ("from", &text(&filter.from)),
                ("to", &text(&filter.to)),
                ("result", &text(&filter.result)),
                ("check", &text(&filter.check)),
                ("page", &page.to_string()),
            ]);
            format!("{address}{query}")
        };
        Self {
            text: format!("Page {page} of {last}"),
            previous: if page > 1 {
                link(page.min(last + 1) - 1)
            } else {
                String::new()
            },
            next: if page < last {
                link(page + 1)
            } else {
                String::new()
            },
        }
    }
}

/// Values that make no sense are left out, as if they were not given.
fn filter(values: &HashMap<String, String>) -> (Filter, u32) {
    let text = |name: &str| values.get(name).filter(|value| !value.is_empty()).cloned();
    let filter = Filter {
        project: text("project").and_then(|id| id.parse().ok()),
        branch: text("branch"),
        from: text("from").filter(|day| is_day(day)),
        to: text("to").filter(|day| is_day(day)),
        result: text("result").filter(|name| RESULTS.contains(&name.as_str())),
        check: text("check").filter(|name| CHECKS.contains(&name.as_str())),
    };
    let page = text("page").and_then(|page| page.parse().ok()).unwrap_or(1);
    (filter, page.max(1))
}

/// `2026-12-31`
fn is_day(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    let number = |index: usize, length: usize| {
        let part: &str = parts[index];
        let is_number = part.len() == length && part.bytes().all(|byte| byte.is_ascii_digit());
        is_number.then(|| part.parse::<u32>().ok()).flatten()
    };
    parts.len() == 3
        && number(0, 4).is_some()
        && number(1, 2).is_some_and(|month| (1..=12).contains(&month))
        && number(2, 2).is_some_and(|day| (1..=31).contains(&day))
}

#[derive(Template)]
#[template(path = "scans.html")]
struct ScansPage {
    frame: Frame,
    filter: Filter,
    runnable: Vec<ProjectView>,
    all_projects: Vec<ProjectView>,
    branches: Vec<String>,
    scans: Vec<ScanRow>,
    all: u32,
    pager: Pager,
}

async fn scans(theme: Theme, Query(values): Values) -> Response {
    let (filter, page) = filter(&values);
    answer(theme, move |store| {
        let (scans, all) = store.scans(&filter, page)?;
        html(&ScansPage {
            frame: Frame::new(theme, "Scans", "Scans"),
            runnable: runnable(store)?,
            all_projects: projects(store)?,
            branches: store.branches(None)?,
            scans,
            all,
            pager: Pager::new("/scans", &filter, page, all),
            filter,
        })
    })
    .await
}

struct FindingView {
    /// Different for every finding on the page.
    number: usize,
    id: String,
    rule: String,
    /// The place in the help, when there is one.
    help: String,
    rule_url: Option<String>,
    severity: &'static str,
    class: &'static str,
    place: String,
    message: String,
    failure: Option<String>,
    fix: String,
    prompt: String,
}

impl FindingView {
    fn new(number: usize, finding: &Finding) -> Self {
        let class = finding.severity.name();
        Self {
            number,
            id: finding.id.clone(),
            help: explain::text(&finding.rule)
                .map(|_| anchor(&finding.rule))
                .unwrap_or_default(),
            rule: finding.rule.clone(),
            // Only a web address may become a link.
            rule_url: finding
                .rule_url
                .clone()
                .filter(|url| url.starts_with("https://")),
            severity: if class == "blocker" {
                "Blocker"
            } else {
                "Warning"
            },
            class: if class == "blocker" {
                "blocked"
            } else {
                "warning"
            },
            place: format!("{}:{}", finding.file.display(), finding.line),
            message: finding.message.clone(),
            failure: finding.failure.clone(),
            fix: finding.fix.clone(),
            prompt: fix_prompt(std::slice::from_ref(finding)),
        }
    }
}

struct FileView {
    id: i64,
    path: String,
    old_path: Option<String>,
    note: &'static str,
    parts: Vec<CodePart>,
    /// Loaded when somebody opens it.
    is_later: bool,
    size: usize,
}

/// Lines, and the findings on the last one of them.
#[derive(Default)]
struct CodePart {
    lines: Vec<LineView>,
    findings: Vec<FindingView>,
}

struct LineView {
    class: String,
    old: String,
    new: String,
    mark: &'static str,
    html: String,
}

/// The code of a file, cut after every line with a finding. Findings that are
/// shown are taken out of `findings`.
fn code_parts(file: &SavedFile, findings: &mut Vec<(usize, &Finding)>) -> Vec<CodePart> {
    let mut highlighter = Highlighter::new(&file.path);
    let mut parts = Vec::new();
    for place in diff::parse(&file.code) {
        // Both versions are read on their own, or a removed quote would change
        // the colours of everything after it.
        let mut before: Option<CodeState> = highlighter.start();
        let mut after = highlighter.start();
        let mut part = CodePart::default();
        for line in place {
            let (state, class, mark) = match line.kind {
                Kind::Same => (&mut after, "", ""),
                Kind::Added => (&mut after, "added", "+"),
                Kind::Removed => (&mut before, "removed", "-"),
            };
            let html = highlighter.line(state, &line.text);
            if line.kind == Kind::Same && before.is_some() {
                before.clone_from(&after);
            }
            let here: Vec<_> = findings
                .extract_if(.., |(_, finding)| {
                    line.new == Some(finding.line)
                        && finding.file.to_string_lossy() == file.path.as_str()
                })
                .collect();
            let number = |number: Option<u32>| number.map(|n| n.to_string()).unwrap_or_default();
            part.lines.push(LineView {
                class: format!("{class}{}", if here.is_empty() { "" } else { " found" }),
                old: number(line.old),
                new: number(line.new),
                mark,
                html,
            });
            if !here.is_empty() {
                let views = here
                    .iter()
                    .map(|(n, finding)| FindingView::new(*n, finding));
                part.findings = views.collect();
                parts.push(std::mem::take(&mut part));
            }
        }
        if !part.lines.is_empty() {
            parts.push(part);
        }
    }
    // An error at the end of a file can be on the line after the last one.
    let last = parts.last_mut().and_then(|part| {
        let line = part.lines.last()?.new.parse::<u32>().ok()?;
        Some((part, line))
    });
    if let Some((part, last)) = last {
        let after = findings.extract_if(.., |(_, finding)| {
            finding.line == last + 1 && finding.file.to_string_lossy() == file.path.as_str()
        });
        part.findings
            .extend(after.map(|(number, finding)| FindingView::new(number, finding)));
    }
    parts
}

#[derive(Template)]
#[template(path = "scan.html")]
struct ScanPage {
    frame: Frame,
    /// Why the result is as it is, and what was not checked.
    notes: Vec<String>,
    removed: String,
    prompt: String,
    elsewhere: Vec<FindingView>,
    files: Vec<FileView>,
    is_whole: bool,
    scope: &'static str,
    ai: String,
    no_calls: &'static str,
    scan: ScanDetails,
}

async fn scan(theme: Theme, Part(id): Part<i64>, Query(values): Values) -> Response {
    let removed = values.get("removed").filter(|id| is_id(id)).cloned();
    answer(theme, move |store| {
        let Some(scan) = store.scan(id)? else {
            return Ok(None);
        };
        html(&scan_page(theme, scan, removed.unwrap_or_default()))
    })
    .await
}

/// The id of a finding.
fn is_id(text: &str) -> bool {
    text.len() == 8 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn scan_page(theme: Theme, scan: ScanDetails, removed: String) -> ScanPage {
    let mut left: Vec<(usize, &Finding)> = scan.findings.iter().enumerate().collect();
    let size: usize = scan.files.iter().map(|file| file.code.len()).sum();
    let files = scan.files.iter().map(|file| {
        let has_finding = left
            .iter()
            .any(|(_, finding)| finding.file.to_string_lossy() == file.path.as_str());
        let is_later = size > MAX_AT_ONCE && !has_finding && !file.code.is_empty();
        FileView {
            id: file.id,
            path: file.path.clone(),
            old_path: file.old_path.clone(),
            note: match file.note.as_deref() {
                Some(SECRET) => "This file contains a secret, so its code is not saved.",
                Some(CUT) => {
                    "The change is large. Only the first part and the places of confirmed \
                     problems are saved."
                }
                _ => "",
            },
            parts: if is_later {
                Vec::new()
            } else {
                code_parts(file, &mut left)
            },
            is_later,
            size: file.code.lines().count(),
        }
    });
    let files: Vec<FileView> = files.collect();
    let elsewhere = left
        .iter()
        .map(|(number, finding)| FindingView::new(*number, finding));
    let title = match (scan.row.result.as_str(), scan.scope.as_str()) {
        ("blocked", "staged") => "Commit blocked".to_owned(),
        (result, _) => format!(
            "Scan {}: {}",
            scan.row.id,
            text::result(result).to_lowercase()
        ),
    };
    let status = Status::from_name(&scan.ai_status);
    ScanPage {
        frame: Frame::new(theme, "Scans", title),
        notes: report(&scan).notes(),
        removed,
        prompt: fix_prompt(&scan.findings),
        elsewhere: elsewhere.collect(),
        files,
        is_whole: matches!(scan.scope.as_str(), "files" | "module"),
        scope: match scan.scope.as_str() {
            "staged" => "What was staged",
            "working" => "All changes since the last commit",
            "files" => "Whole files",
            "module" => "A whole module",
            "base" => "The commits of the branch",
            _ => "Changes",
        },
        ai: {
            let name = match status {
                Status::Done => "done",
                Status::Off => "switched off",
                Status::NotNeeded => "not needed",
                Status::Skipped => "skipped, because local checks found a blocker",
                Status::Budget => "limit reached",
                Status::Incomplete => "incomplete",
            };
            match &scan.ai_reason {
                Some(reason) => format!("{name}: {reason}"),
                None => name.to_owned(),
            }
        },
        no_calls: if status == Status::Done {
            "All answers were known from an earlier scan of the same code. No tokens were used."
        } else {
            "The AI was not asked."
        },
        scan,
    }
}

/// The saved scan in the form of a new one, to use the same texts.
fn report(scan: &ScanDetails) -> Report {
    let status = Status::from_name(&scan.ai_status);
    Report {
        version: 2,
        scope: scan.scope.clone(),
        blocked: scan.row.result == "blocked",
        files_checked: scan.files_checked as usize,
        duration_ms: scan.row.duration_ms.into(),
        findings: scan.findings.clone(),
        exceptions: scan.exceptions.clone(),
        notices: scan.notices.clone(),
        ai: Review {
            reason: scan.ai_reason.clone(),
            from_cache: status == Status::Done && scan.calls.is_empty(),
            ..Review::without_calls(status)
        },
    }
}

async fn export(theme: Theme, Part(id): Part<i64>) -> Response {
    answer(theme, move |store| {
        let Some(scan) = store.scan(id)? else {
            return Ok(None);
        };
        let mut out = report(&scan).render(Format::Md);
        let row = &scan.row;
        let calls = scan.calls.iter();
        let cost: f64 = calls.map(|call| call.cost).sum();
        let _ = write!(
            out,
            "\n## Scan\n\n- Result: {}\n- Project: {}\n- Branch: {}\n- Time: {}, {}\n- Model: {}\n\
             - Rules: {}\n- OdWarden: {}\n- Tokens: {}\n- List-price estimate: {}\n",
            text::result(&row.result),
            text::project(&row.project),
            row.branch.as_deref().unwrap_or("none"),
            row.time,
            text::duration(row.duration_ms),
            scan.model.as_deref().unwrap_or("none"),
            scan.rule_pack,
            scan.program_version,
            text::number(row.tokens),
            text::cost(cost)
        );
        let name = format!("attachment; filename=\"odwarden-scan-{id}.md\"");
        let headers = [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8".into()),
            (header::CONTENT_DISPOSITION, name),
        ];
        Ok(Some((headers, redact(&out))))
    })
    .await
}

#[derive(Template)]
#[template(path = "lines.html")]
struct FilePart {
    scan_id: i64,
    parts: Vec<CodePart>,
}

async fn file(theme: Theme, Part((id, file)): Part<(i64, i64)>) -> Response {
    answer(theme, move |store| {
        let Some(file) = store.scan_file(id, file)? else {
            return Ok(None);
        };
        html(&FilePart {
            scan_id: id,
            parts: code_parts(&file, &mut Vec::new()),
        })
    })
    .await
}

async fn wrong(
    theme: Theme,
    Part(id): Part<i64>,
    Form(values): Form<HashMap<String, String>>,
) -> Response {
    answer(theme, move |store| {
        let Some(scan) = store.scan(id)? else {
            return Ok(None);
        };
        let finding = values.get("finding").map(String::as_str);
        let Some(finding) = finding.filter(|id| is_id(id)) else {
            return Ok(None);
        };
        let reason = values.get("reason").map(|reason| reason.trim());
        let reason = reason.filter(|reason| !reason.is_empty());
        if !store.mark_wrong(&scan.row.project, finding, reason)? {
            return Ok(None);
        }
        let address = format!("/scans/{id}?removed={finding}");
        Ok(Some(Redirect::to(&address)))
    })
    .await
}

#[derive(Template)]
#[template(path = "calls.html")]
struct CallsPage {
    frame: Frame,
    filter: Filter,
    projects: Vec<ProjectView>,
    calls: Vec<CallRow>,
    all: u32,
    pager: Pager,
}

async fn calls(theme: Theme, Query(values): Values) -> Response {
    let (filter, page) = filter(&values);
    answer(theme, move |store| {
        let (calls, all) = store.calls(&filter, page)?;
        html(&CallsPage {
            frame: Frame::new(theme, "AI calls", "AI calls"),
            projects: projects(store)?,
            calls,
            all,
            pager: Pager::new("/calls", &filter, page, all),
            filter,
        })
    })
    .await
}

#[derive(Template)]
#[template(path = "call.html")]
struct CallPage {
    frame: Frame,
    call: CallDetails,
}

async fn call(theme: Theme, Part(id): Part<i64>) -> Response {
    answer(theme, move |store| {
        let Some(call) = store.call(id)? else {
            return Ok(None);
        };
        html(&CallPage {
            frame: Frame::new(theme, "AI calls", format!("AI call {id}")),
            call,
        })
    })
    .await
}

#[derive(Template)]
#[template(path = "exceptions.html")]
struct ExceptionsPage {
    frame: Frame,
    ignored: Vec<Ignored>,
}

async fn exceptions(theme: Theme) -> Response {
    answer(theme, move |store| {
        html(&ExceptionsPage {
            frame: Frame::new(theme, "Exceptions", "Exceptions"),
            ignored: store.ignored()?,
        })
    })
    .await
}

type Rows = Vec<(&'static str, String)>;

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsPage {
    frame: Frame,
    projects: Vec<ProjectView>,
    selected: i64,
    notes: Vec<String>,
    groups: Vec<(&'static str, Rows)>,
}

async fn settings(theme: Theme, Query(values): Values) -> Response {
    let wanted: Option<i64> = values.get("project").and_then(|id| id.parse().ok());
    answer(theme, move |store| {
        let views = runnable(store)?;
        let known = |id: &i64| views.iter().any(|project| project.id == *id);
        let selected = wanted.filter(known).or(views.first().map(|first| first.id));
        let mut notes = Vec::new();
        let mut groups = Vec::new();
        let mut files = vec![(
            "For this computer",
            config::user_file().map_or_else(|| "unknown".to_owned(), |path| at_home(&path)),
        )];
        let project = store.projects()?.into_iter();
        let mut project = project.filter(|project| Some(project.id) == selected);
        if let Some(project) = project.next() {
            files.insert(
                0,
                ("Project", at_home(&project.path.join(config::FILE_NAME))),
            );
            match Config::load(&project.path) {
                Ok((config, found)) => {
                    notes.extend(found);
                    groups = setting_rows(&config);
                }
                Err(error) => notes.push(redact(&format!("{error:#}"))),
            }
        }
        match Storage::load() {
            Ok(storage) => {
                let days = format!("{} days", storage.keep_prompts_days);
                groups.push(("Storage", vec![("Prompts and code are kept", days)]));
            }
            // For a project the same error is shown already.
            Err(error) if notes.is_empty() => notes.push(redact(&format!("{error:#}"))),
            Err(_) => {}
        }
        groups.push(("Files", files));
        html(&SettingsPage {
            frame: Frame::new(theme, "Settings", "Settings"),
            projects: views,
            selected: selected.unwrap_or_default(),
            notes,
            groups,
        })
    })
    .await
}

fn setting_rows(config: &Config) -> Vec<(&'static str, Rows)> {
    let ai = &config.ai;
    let paths = config.addons_paths.iter();
    let paths: Vec<String> = paths.map(|path| path.display().to_string()).collect();
    let severities = config.policy.block_on.iter().map(|one| one.name());
    let block_on = severities.collect::<Vec<_>>().join(", ");
    vec![
        (
            "AI review",
            vec![
                (
                    "Provider",
                    match ai.provider {
                        ProviderKind::ClaudeCode => "Claude Code",
                        ProviderKind::ClaudeApi => "Claude API",
                        ProviderKind::None => "none, the AI review is off",
                    }
                    .to_owned(),
                ),
                ("Model", ai.model.clone()),
                ("Time for one question", format!("{} s", ai.timeout_sec)),
                (
                    "When the review fails",
                    match ai.on_ai_error {
                        OnAiError::Warn => "allow the commit with a note",
                        OnAiError::Block => "block the commit",
                    }
                    .to_owned(),
                ),
                (
                    "Daily token limit",
                    ai.daily_token_limit
                        .map_or_else(|| "none".to_owned(), text::number),
                ),
                (
                    "Spending limit for one check",
                    ai.max_cost_usd
                        .map_or_else(|| "none".to_owned(), |cost| format!("${cost}")),
                ),
            ],
        ),
        (
            "Odoo and policy",
            vec![
                ("Odoo version", config.odoo_version.clone()),
                (
                    "Odoo source",
                    config
                        .odoo_path
                        .as_ref()
                        .map_or_else(|| "not set".to_owned(), |path| path.display().to_string()),
                ),
                ("Folders with modules", paths.join(", ")),
                (
                    "A commit is blocked by",
                    if block_on.is_empty() {
                        "nothing".to_owned()
                    } else {
                        block_on
                    },
                ),
                (
                    "Rules for released versions",
                    if config.policy.stable_policy {
                        "on"
                    } else {
                        "off"
                    }
                    .to_owned(),
                ),
            ],
        ),
    ]
}

#[derive(Template)]
#[template(path = "help.html")]
struct HelpPage {
    frame: Frame,
    commands: Vec<(String, String)>,
    rules: Vec<(&'static str, explain::Text)>,
}

async fn help(theme: Theme) -> Response {
    let page = HelpPage {
        frame: Frame::new(theme, "Help", "Help"),
        commands: cli::commands(),
        rules: explain::all().collect(),
    };
    match page.render() {
        Ok(text) => Html(text).into_response(),
        Err(error) => failed(theme, &error.into()),
    }
}

#[derive(Template)]
#[template(path = "about.html")]
struct AboutPage {
    frame: Frame,
    rules: String,
    database: String,
    diagnostics: String,
    licences: Vec<(&'static str, String)>,
}

async fn about(theme: Theme) -> Response {
    answer(theme, move |store| {
        let (pack, _) = Pack::load()?;
        let database = store::file().context("the home folder is not known")?;
        html(&AboutPage {
            frame: Frame::new(theme, "About", "About"),
            rules: pack.version(),
            diagnostics: diagnostics(store, &pack, &database)?,
            database: at_home(&database),
            licences: vec![
                (
                    "OdWarden: Apache License 2.0",
                    include_str!("../../LICENSE").to_owned(),
                ),
                (
                    "Notices and other material",
                    include_str!("../../NOTICE").to_owned(),
                ),
                (
                    "Rust libraries: MIT, Apache 2.0 and others",
                    include_str!("../../THIRD-PARTY.txt").to_owned(),
                ),
                (
                    "Official Odoo rules: LGPLv3, Copyright Odoo S.A.",
                    pack.licence_text(),
                ),
                ("htmx: Zero-Clause BSD", assets::HTMX_LICENCE.to_owned()),
                ("uPlot: MIT", assets::UPLOT_LICENCE.to_owned()),
            ],
        })
    })
    .await
}

/// For a public report: only versions, sizes and counts. No code, no message of
/// a finding, no names of projects, files or branches.
fn diagnostics(store: &Store, pack: &Pack, database: &Path) -> Result<String> {
    let first_line = |text: String| text.lines().next().unwrap_or_default().trim().to_owned();
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let system = release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .unwrap_or("unknown")
        .trim_matches('"');
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    let git = std::process::Command::new("git").arg("--version").output();
    let git = git.map_or_else(
        |_| "not found".to_owned(),
        |output| first_line(String::from_utf8_lossy(&output.stdout).into_owned()),
    );
    let (layout, scans) = store.version_and_scans()?;
    let size = std::fs::metadata(database).map_or(0, |data| data.len());
    let results = store.results(30)?;
    let calls = store.call_results(30)?;
    let calls: Vec<String> = calls
        .iter()
        .map(|(status, number)| format!("{number} {status}"))
        .collect();
    Ok(redact(&format!(
        "OdWarden: {}\nRules: {}\nSystem: {system}, Linux {}, {}\nGit: {git}\n\
         Database: {}, layout {layout}, {} KB, {scans} scans\n\
         Scans in 30 days: {} blocked, {} with warnings, {} passed\nAI calls in 30 days: {}\n",
        env!("CARGO_PKG_VERSION"),
        pack.version(),
        first_line(kernel),
        std::env::consts::ARCH,
        at_home(database),
        size / 1024,
        results.blocked,
        results.warning,
        results.passed,
        if calls.is_empty() {
            "none".to_owned()
        } else {
            calls.join(", ")
        }
    )))
}

async fn start_run(
    theme: Theme,
    State(runs): State<Arc<Runs>>,
    Form(values): Form<HashMap<String, String>>,
) -> Response {
    answer(theme, move |store| {
        let id = values.get("project").and_then(|id| id.parse().ok());
        let mut known = store.projects()?.into_iter();
        // Only a known project: a form cannot choose any folder.
        let Some(project) = known.find(|project| Some(project.id) == id) else {
            return Ok(None);
        };
        let run = runs.start(&Order {
            project: project.path,
            working: values.get("scope").is_none_or(|scope| scope != "staged"),
            local: values.get("review").is_some_and(|review| review == "local"),
        })?;
        Ok(Some(Redirect::to(&format!("/runs/{}", run.id))))
    })
    .await
}

#[derive(Template)]
#[template(path = "run.html")]
struct RunPage {
    frame: Frame,
    id: u32,
    project: String,
    progress: Progress,
    step: String,
    seconds: u64,
}

#[derive(Template)]
#[template(path = "run_state.html")]
struct RunState {
    progress: Progress,
    step: String,
    seconds: u64,
}

/// The page asks for itself every second and only replaces the state.
async fn run(
    theme: Theme,
    State(runs): State<Arc<Runs>>,
    Part(id): Part<u32>,
    headers: HeaderMap,
) -> Response {
    let Some(run) = runs.get(id) else {
        return not_found(theme);
    };
    let progress = run.progress();
    let is_update = headers.contains_key("hx-request");
    if progress.is_finished && (is_update || progress.scan.is_some()) {
        let address = match progress.scan {
            Some(scan) => format!("/scans/{scan}"),
            None => format!("/runs/{id}"),
        };
        return if is_update {
            ([("hx-redirect", address)], "").into_response()
        } else {
            Redirect::to(&address).into_response()
        };
    }
    let step = step(&progress);
    let seconds = run.started.elapsed().as_secs();
    let page = if is_update {
        RunState {
            progress,
            step,
            seconds,
        }
        .render()
    } else {
        run_page(theme, &run, progress, step, seconds).render()
    };
    match page {
        Ok(text) => Html(text).into_response(),
        Err(error) => failed(theme, &error.into()),
    }
}

fn run_page(theme: Theme, run: &Run, progress: Progress, step: String, seconds: u64) -> RunPage {
    let title = if progress.is_finished {
        "The scan has no result"
    } else {
        "Scan is running"
    };
    RunPage {
        frame: Frame::new(theme, "Scans", title),
        id: run.id,
        project: at_home(&run.project),
        progress,
        step,
        seconds,
    }
}

fn step(progress: &Progress) -> String {
    match progress.step.as_str() {
        "" => "Starting".to_owned(),
        "local" => "Local checks".to_owned(),
        // How many reports there are is not shown: they are not confirmed.
        VERIFICATION => "AI review: last step".to_owned(),
        _ => format!("AI review: {} of {} answers", progress.done, progress.total),
    }
}

async fn stop_run(theme: Theme, State(runs): State<Arc<Runs>>, Part(id): Part<u32>) -> Response {
    let Some(run) = runs.get(id) else {
        return not_found(theme);
    };
    run.stop();
    Redirect::to(&format!("/runs/{id}")).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_days_are_accepted() {
        assert!(is_day("2026-12-31"));
        for text in [
            "",
            "2026",
            "2026-13-01",
            "2026-1-1",
            "now",
            "2026-12-31' OR 1",
        ] {
            assert!(!is_day(text), "{text}");
        }
    }

    #[test]
    fn every_part_of_the_help_that_is_linked_exists() {
        let page = HelpPage {
            frame: Frame::new(Theme(""), "Help", "Help"),
            commands: cli::commands(),
            rules: explain::all().collect(),
        };
        let help = page.render().unwrap();
        let link = regex::Regex::new(r#"href="(?:/help)?#([a-z][a-z-]*)""#).unwrap();
        for template in [
            include_str!("templates/overview.html"),
            include_str!("templates/scan.html"),
            include_str!("templates/call.html"),
            include_str!("templates/exceptions.html"),
            include_str!("templates/settings.html"),
            include_str!("templates/help.html"),
        ] {
            for found in link.captures_iter(template) {
                assert!(help.contains(&format!("id=\"{}\"", &found[1])), "{found:?}");
            }
        }
        assert!(help.contains("id=\"rule-odoo-security-dont-over-sudo\""));
    }
}
