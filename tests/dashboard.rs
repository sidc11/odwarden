//! The dashboard, used like a browser does, but without one.

mod common;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::ai::{CODE, RULE, answers, database, finding, program, query, repo, reviews};
use common::{PROGRAM, TestRepo, fake_token};
use regex::Regex;
use rusqlite::Connection;

struct Dashboard {
    child: Child,
    port: u16,
    token: String,
}

struct Page {
    status: u16,
    head: String,
    body: String,
}

impl Drop for Dashboard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Dashboard {
    fn start(repo: &TestRepo) -> Self {
        let mut command = repo.command(PROGRAM, &repo.root, &["dashboard", "--port", "0"]);
        let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let link = output
            .lines()
            .map(Result::unwrap)
            .find(|line| line.contains("http://"))
            .unwrap();
        let (address, token) = link.trim().split_once("/?token=").unwrap();
        let port = address.strip_prefix("http://127.0.0.1:").unwrap();
        Self {
            child,
            port: port.parse().unwrap(),
            token: token.to_owned(),
        }
    }

    fn cookie(&self) -> String {
        format!("Cookie: odwarden-{}={}", self.port, self.token)
    }

    fn host(&self) -> String {
        format!("Host: 127.0.0.1:{}", self.port)
    }

    fn origin(&self) -> String {
        format!("Origin: http://127.0.0.1:{}", self.port)
    }

    /// Sends exactly these headers.
    fn send(&self, method: &str, path: &str, headers: &[&str], body: &str) -> Page {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        let headers: String = headers.iter().map(|line| format!("{line}\r\n")).collect();
        let request = format!(
            "{method} {path} HTTP/1.1\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\
             Content-Type: application/x-www-form-urlencoded\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut text = Vec::new();
        stream.read_to_end(&mut text).unwrap();
        let text = String::from_utf8(text).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        Page {
            status: head.split(' ').nth(1).unwrap().parse().unwrap(),
            head: head.to_lowercase(),
            body: body.to_owned(),
        }
    }

    fn get(&self, path: &str) -> Page {
        self.send("GET", path, &[&self.host(), &self.cookie()], "")
    }

    /// The text of a page that has to exist.
    fn page(&self, path: &str) -> String {
        let page = self.get(path);
        assert_eq!(page.status, 200, "{path}: {}", page.body);
        page.body
    }

    fn post(&self, path: &str, body: &str) -> Page {
        let headers = [self.host(), self.cookie(), self.origin()];
        self.send("POST", path, &headers.each_ref().map(String::as_str), body)
    }
}

impl Page {
    fn location(&self) -> &str {
        let line = self.head.lines().find_map(|l| l.strip_prefix("location: "));
        line.unwrap_or_else(|| panic!("no address: {}", self.head))
    }
}

/// What a person reads, without tags.
fn plain(html: &str) -> String {
    let text = Regex::new("<[^>]*>").unwrap().replace_all(html, "");
    text.replace("&#39;", "'")
        .replace("&#34;", "\"")
        .replace("&quot;", "\"")
        .replace("&#60;", "<")
        .replace("&lt;", "<")
        .replace("&#62;", ">")
        .replace("&gt;", ">")
        .replace("&#38;", "&")
        .replace("&amp;", "&")
}

#[test]
fn only_the_right_host_origin_and_token_are_accepted() {
    let repo = TestRepo::with_commit();
    let dashboard = Dashboard::start(&repo);
    let (host, cookie, origin) = (dashboard.host(), dashboard.cookie(), dashboard.origin());
    let port = dashboard.port;
    let get = |headers: &[&str]| dashboard.send("GET", "/scans", headers, "").status;
    assert_eq!(get(&[&host, &cookie]), 200);
    assert_eq!(get(&[&format!("Host: localhost:{port}"), &cookie]), 200);
    // The host: a name of another website that leads to this computer.
    for wrong in ["Host: evil.example", "Host: 127.0.0.1", "Host: 127.0.0.1:1"] {
        assert_eq!(get(&[wrong, &cookie]), 403, "{wrong}");
    }
    let evil = format!("Host: evil.example:{port}");
    assert_eq!(get(&[&evil, &cookie]), 403);
    assert_ne!(get(&[&host, &evil, &cookie]), 200);
    // The token.
    assert_eq!(get(&[&host]), 403);
    let wrong = format!("Cookie: odwarden-{port}={}", "0".repeat(64));
    assert_eq!(get(&[&host, &wrong]), 403);
    for query in ["/?token=", "/?token=abc", "/?code=", "/?code=abc", "/"] {
        assert_eq!(dashboard.send("GET", query, &[&host], "").status, 403);
        let style = dashboard.send("GET", "/assets/0/app.css", &[&host], "");
        assert_eq!(style.status, 403);
    }
    // The origin.
    let post = |headers: &[&str]| {
        dashboard
            .send("POST", "/runs", headers, "project=99")
            .status
    };
    assert_eq!(post(&[&host, &cookie, &origin]), 404);
    assert_eq!(post(&[&host, &cookie]), 403);
    for wrong in [
        "Origin: null",
        "Origin: http://evil.example",
        "Origin: http://127.0.0.1:1",
        &format!("Origin: https://127.0.0.1:{port}"),
    ] {
        assert_eq!(post(&[&host, &cookie, wrong]), 403, "{wrong}");
        assert_eq!(get(&[&host, &cookie, wrong]), 403, "{wrong}");
    }
    assert_eq!(post(&[&host, &origin]), 403);

    // The printed link gives a cookie that scripts cannot read, and hides the token.
    let link = format!("/?token={}", dashboard.token);
    let page = dashboard.send("GET", &link, &[&host], "");
    assert_eq!((page.status, page.location()), (303, "/"));
    assert!(
        page.head.contains("httponly; samesite=lax"),
        "{}",
        page.head
    );
    let page = dashboard.get("/");
    for header in [
        "content-security-policy: default-src 'none'; script-src 'self'",
        "x-content-type-options: nosniff",
        "cache-control: no-store",
    ] {
        assert!(page.head.contains(header), "{header}: {}", page.head);
    }
    assert!(!page.body.contains(&dashboard.token));
    // Only this computer can connect.
    let open = std::fs::read_to_string("/proc/net/tcp").unwrap();
    let listening: Vec<&str> = open
        .lines()
        .filter(|line| line.contains(&format!(":{port:04X} 00000000:0000 0A")))
        .collect();
    assert_eq!(listening.len(), 1);
    assert!(listening[0].contains("0100007F:"), "{listening:?}");
}

#[test]
fn a_scan_is_shown_with_its_finding_on_the_line() {
    let repo = repo(&reviews(&finding(), "confirmed"));
    assert_eq!(repo.check().code, 1);
    let dashboard = Dashboard::start(&repo);
    let scan = dashboard.page("/scans/1");
    let text = plain(&scan);
    for expected in [
        "Commit blocked",
        "self.sudo().write(vals)",
        "Anyone can write.",
        "A portal user calls mark.",
        "shop/models/a.py:5",
        "Every problem below is confirmed.",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    // The line, and right after it the finding.
    let found = Regex::new(r#"(?s)class="added found"><i data-n=""></i><i data-n="5"></i>.{0,300}?</span></pre><div class="note""#).unwrap();
    assert!(found.is_match(&scan), "{scan}");
    assert!(scan.contains("href=\"/help#rule-odoo-security-dont-over-sudo\""));
    assert!(!scan.contains("Problems without saved code"));
    assert!(dashboard.page("/").contains(RULE));
    for filter in [
        "result=blocked",
        "branch=main",
        "project=1",
        "from=2026-01-01",
    ] {
        assert!(
            dashboard
                .page(&format!("/scans?{filter}"))
                .contains("/scans/1\"")
        );
    }
    for filter in [
        "result=passed",
        "branch=other",
        "project=2",
        "to=2020-01-01",
    ] {
        let page = dashboard.page(&format!("/scans?{filter}"));
        assert!(
            page.contains("0 scans") && !page.contains("/scans/1\""),
            "{filter}"
        );
    }
    let export = dashboard.page("/scans/1/export.md");
    assert!(export.starts_with("# OdWarden: commit blocked (1 blocker, 1 file checked)"));
    assert!(
        export.contains("- List-price estimate: $0.0400"),
        "{export}"
    );
    assert_eq!(dashboard.get("/scans/2").status, 404);
    assert_eq!(dashboard.get("/nothing").status, 404);
}

#[test]
fn a_finding_marked_as_wrong_is_gone_everywhere() {
    let repo = repo(&reviews(&finding(), "confirmed"));
    repo.check();
    let dashboard = Dashboard::start(&repo);
    let id: String = query(&repo, "SELECT fingerprint FROM findings");
    let body = format!("finding={id}&reason=Only+staff");
    let done = dashboard.post("/scans/1/wrong", &body);
    let address = format!("/scans/1?removed={id}");
    assert_eq!((done.status, done.location()), (303, address.as_str()));
    let reason: String = query(&repo, "SELECT reason FROM wrong_findings");
    assert_eq!(reason, "Only staff");
    // The same command in the terminal knows it too, and nothing blocks now.
    assert!(repo.odwarden(&["wrong"]).text.contains(&id));
    assert!(dashboard.page(&address).contains(&id));
    for path in PAGES {
        let page = plain(&dashboard.page(path));
        assert!(!page.contains("Anyone can write"), "{path}");
    }
    assert!(dashboard.page("/scans").contains("tag passed"));
    assert_eq!(repo.check().code, 0);
    assert_eq!(dashboard.post("/scans/1/wrong", &body).status, 404);
}

/// Every page except the raw texts of an AI call.
const PAGES: [&str; 10] = [
    "/",
    "/?days=365",
    "/scans",
    "/scans/1",
    "/scans/1/export.md",
    "/calls",
    "/exceptions",
    "/settings",
    "/help",
    "/about",
];

#[test]
fn a_deleted_finding_is_only_in_the_raw_texts() {
    let raw = r#"(?s)<pre class="text" id="(response|prompt|system)".*?</pre>"#;
    let raw = Regex::new(raw).unwrap();
    for verdict in ["disproved", "not_certain"] {
        let repo = repo(&reviews(&finding(), verdict));
        assert_eq!(repo.check().code, 0);
        let dashboard = Dashboard::start(&repo);
        let deleted = ["Anyone can write", "portal user calls mark", "UNSURE-TEXT"];
        for path in PAGES {
            let page = plain(&dashboard.page(path));
            for text in deleted {
                assert!(!page.contains(text), "{path}: {text}");
            }
        }
        for path in ["/", "/scans/1"] {
            assert!(!dashboard.page(path).contains(RULE), "{path}");
        }
        let mut found: BTreeSet<&str> = BTreeSet::new();
        for call in 1..=4 {
            let page = dashboard.page(&format!("/calls/{call}"));
            found.extend(deleted.iter().filter(|text| plain(&page).contains(*text)));
            let rest = plain(&raw.replace_all(&page, ""));
            for text in deleted {
                assert!(!rest.contains(text), "call {call}: {text}");
            }
        }
        assert_eq!(found.len(), 3);
    }
}

#[test]
fn token_totals_are_those_of_the_record_and_of_stats() {
    let repo = repo(&reviews(&finding(), "confirmed"));
    repo.check();
    repo.write("shop/models/b.py", CODE);
    repo.git(&["add", "."]);
    repo.check();
    let dashboard = Dashboard::start(&repo);
    let overview = dashboard.page("/");
    let saved: String = query(
        &repo,
        "SELECT COUNT(*) || ' ' || SUM(input_tokens + cache_write_tokens) || ' ' ||
             SUM(cache_read_tokens) || ' ' || SUM(output_tokens) || ' $' ||
             printf('%.4f', SUM(cost_usd)) FROM ai_calls",
    );
    let stats = repo.odwarden(&["stats"]).text;
    let of_stats = stats.lines().filter(|line| line.starts_with("Total"));
    let of_stats: Vec<String> = of_stats
        .map(|line| {
            line.split_whitespace()
                .skip(1)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let sum = Regex::new(r#"<tr class="sum">.*?</tr>"#).unwrap();
    let cell = Regex::new(r#"<td class="r">([^<]*)</td>"#).unwrap();
    let of_page: Vec<String> = sum
        .find_iter(&overview)
        .map(|row| {
            let cells = cell.captures_iter(row.as_str());
            let cells: Vec<String> = cells.map(|cell| cell[1].replace(',', "")).collect();
            cells.join(" ")
        })
        .collect();
    // By day and by check.
    assert_eq!(of_stats, [saved.clone(), saved.clone()]);
    assert_eq!(of_page, of_stats);
    let numbers: Vec<&str> = saved.split(' ').collect();
    let used = numbers[1].parse::<u32>().unwrap() + numbers[3].parse::<u32>().unwrap();
    let shown = Regex::new(r#"<b id="tokens">([^<]*)</b>"#).unwrap();
    let shown = shown.captures(&overview).unwrap()[1].replace(',', "");
    assert_eq!(shown, used.to_string());
}

#[test]
fn code_and_answers_are_shown_as_text() {
    let nasty = "<script>alert(1)</script>";
    let found = finding().replace("Anyone can write.", &format!("Bad {nasty}"));
    let repo = repo(&reviews(&found, "confirmed"));
    repo.git(&["checkout", "-qb", "a<script>b"]);
    repo.write(
        "shop/models/a.py",
        format!("{CODE}\n# {nasty}\nx = '{nasty}'\n"),
    );
    repo.write("shop/<script>.xml", format!("<odoo>{nasty}</odoo>\n"));
    repo.write("shop/a.js", format!("const a = `{nasty}`;\n"));
    repo.git(&["add", "."]);
    repo.check();
    let dashboard = Dashboard::start(&repo);
    // The tags that the pages themselves have.
    let own = Regex::new(r#"<script src="/assets/[a-z0-9./]+" defer></script>"#).unwrap();
    let mut seen = 0;
    let calls: i64 = query(&repo, "SELECT COUNT(*) FROM ai_calls");
    let calls = (1..=calls).map(|call| format!("/calls/{call}"));
    for path in PAGES.map(str::to_owned).into_iter().chain(calls) {
        let page = dashboard.page(&path);
        if path.ends_with(".md") {
            continue;
        }
        let rest = own.replace_all(&page, "");
        assert!(!rest.contains("<script"), "{path}: {rest}");
        seen += plain(&rest).matches(nasty).count();
    }
    assert!(seen > 5, "{seen}");
}

#[test]
fn every_command_in_the_help_exists() {
    let repo = TestRepo::with_commit();
    let dashboard = Dashboard::start(&repo);
    let help = dashboard.page("/help");
    let known = |args: &[&str]| -> BTreeSet<String> {
        let text = repo.odwarden(&[args, &["--help"]].concat()).text;
        let commands = text.split_once("Commands:").map_or("", |(_, rest)| rest);
        let commands = commands.split("Options:").next().unwrap().lines();
        let names = commands.filter_map(|line| line.strip_prefix("  "));
        let names = names.filter(|line| !line.starts_with(' '));
        let names = names.filter_map(|line| line.split_whitespace().next());
        let options = Regex::new(r"--?[a-z][a-z-]*").unwrap();
        let options = options.find_iter(&text).map(|option| option.as_str());
        names.chain(options).map(str::to_owned).collect()
    };
    let main = known(&[]);
    assert!(
        main.contains("check") && !main.contains("guard"),
        "{main:?}"
    );
    let code = Regex::new(r"<code>odwarden ([^<]+)</code>").unwrap();
    let mut mentioned = BTreeSet::new();
    let mut missing = Vec::new();
    for found in code.captures_iter(&help) {
        let words: Vec<&str> = found[1].split(' ').collect();
        let mut of_command = known(&[words[0]]);
        if !main.contains(words[0]) {
            missing.push(found[1].to_owned());
            continue;
        }
        mentioned.insert(words[0].to_owned());
        let mut rest = &words[1..];
        if ["hook", "agents", "rules", "message"].contains(&words[0]) {
            if !of_command.contains(words[1]) {
                missing.push(found[1].to_owned());
            }
            of_command = known(&words[..2]);
            rest = &words[2..];
        }
        for option in rest.iter().filter(|word| word.starts_with('-')) {
            if !of_command.contains(*option) {
                missing.push(found[1].to_owned());
            }
        }
    }
    assert!(missing.is_empty(), "{missing:?}");
    // And nothing is forgotten.
    let all: BTreeSet<String> = main
        .into_iter()
        .filter(|name| !name.starts_with('-') && name != "help")
        .collect();
    assert_eq!(mentioned, all);
}

#[test]
fn a_scan_can_be_started_watched_and_stopped() {
    // Slow enough to see the progress.
    let slow = format!("sleep 1\n{}", answers(r#"{"findings":[]}"#));
    let repo = repo(&slow);
    let dashboard = Dashboard::start(&repo);
    let start = || {
        let run = dashboard.post("/runs", "project=1&scope=staged&review=ai");
        assert_eq!(run.status, 303);
        run.location().to_owned()
    };
    let state = |run: &str| {
        let headers = [
            dashboard.host(),
            dashboard.cookie(),
            "HX-Request: true".into(),
        ];
        dashboard.send("GET", run, &headers.each_ref().map(String::as_str), "")
    };
    let wait = |run: &str, wanted: &str| {
        let start = Instant::now();
        loop {
            let page = state(run);
            if page.body.contains(wanted) || page.head.contains(wanted) {
                return page;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{}", page.body);
            sleep(Duration::from_millis(20));
        }
    };
    let run = start();
    assert!(dashboard.page(&run).contains("Scan is running"));
    // The same project is not scanned twice at the same time.
    assert_eq!(start(), run);
    wait(&run, "0 of 3 answers");
    wait(&run, "hx-redirect: /scans/1");
    assert_eq!(dashboard.get(&run).location(), "/scans/1");
    let result: String = query(&repo, "SELECT scope || blocked || ai_status FROM scans");
    assert_eq!(result, "staged0done");
    assert_eq!(
        repo.git(&["status", "--porcelain"]),
        "A  shop/models/a.py\n"
    );

    program(&repo, "sleep 60\n");
    repo.write("shop/models/a.py", format!("{CODE}\n"));
    let run = dashboard.post("/runs", "project=1&scope=working&review=ai");
    let run = run.location().to_owned();
    wait(&run, "0 of 3 answers");
    assert_eq!(dashboard.post(&format!("{run}/stop"), "").status, 303);
    wait(&run, "hx-redirect: /scans/2");
    assert!(
        dashboard
            .page("/scans?result=stopped")
            .contains("/scans/2\"")
    );
    assert!(
        !dashboard
            .page("/scans?result=blocked")
            .contains("/scans/2\"")
    );

    // Without AI nothing is asked, and a scan that fails says why.
    let run = dashboard.post("/runs", "project=1&scope=working&review=local");
    wait(run.location(), "hx-redirect: /scans/3");
    repo.write("odwarden.toml", "addons_paths = 3\n");
    let run = dashboard.post("/runs", "project=1&scope=working&review=local");
    let run = run.location().to_owned();
    wait(&run, "hx-redirect: /runs/");
    let page = dashboard.page(&run);
    assert!(page.contains("odwarden.toml is not valid"), "{page}");
    assert!(
        dashboard
            .page("/settings")
            .contains("odwarden.toml is not valid")
    );
}

#[test]
fn ending_the_dashboard_ends_its_scans() {
    let repo = repo("echo $$ > $out/pid\nsleep 60\n");
    let mut dashboard = Dashboard::start(&repo);
    dashboard.post("/runs", "project=1&scope=staged&review=ai");
    let seen = repo.temp.path().join("seen");
    let start = Instant::now();
    let pids = loop {
        let calls = std::fs::read_dir(&seen)
            .unwrap()
            .map(|call| call.unwrap().path());
        let pids: Vec<String> = calls
            .filter_map(|call| std::fs::read_to_string(call.join("pid")).ok())
            .filter(|pid| pid.ends_with('\n'))
            .collect();
        if pids.len() == 3 {
            break pids;
        }
        assert!(start.elapsed() < Duration::from_secs(20));
        sleep(Duration::from_millis(20));
    };
    let pid = dashboard.child.id().to_string();
    let stopped = std::process::Command::new("kill")
        .args(["-TERM", &pid])
        .status();
    assert!(stopped.unwrap().success());
    assert!(dashboard.child.wait().unwrap().success());
    for pid in pids {
        let pid = pid.trim();
        let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        assert!(state.is_empty() || state.contains(") Z"), "{state}");
    }
}

#[test]
fn exceptions_and_diagnostics() {
    let repo = TestRepo::with_commit();
    let token = fake_token();
    repo.write(
        "private_name.py",
        format!("x = '{token}'  # odwarden: ignore[security/exposed-secret] a test key\n"),
    );
    repo.write("other.py", "def f(:\n");
    repo.git(&["add", "."]);
    repo.check();
    repo.check();
    let dashboard = Dashboard::start(&repo);
    let page = plain(&dashboard.page("/exceptions"));
    assert_eq!(page.matches("a test key").count(), 1, "{page}");
    assert!(page.contains("private_name.py:1") && page.contains("Test"));
    // The code of a file with a secret is not saved.
    let scan = dashboard.page("/scans/1");
    assert!(scan.contains("contains a secret, so its code is not saved"));
    assert!(!scan.contains(&token[8..]));
    let about = dashboard.page("/about");
    let start = about.find("id=\"diagnostics\"").unwrap();
    let diagnostics = &about[start..start + about[start..].find("</pre>").unwrap()];
    assert!(
        diagnostics.contains("Scans in 30 days: 2 blocked"),
        "{diagnostics}"
    );
    for private in [
        &token[8..],
        "private_name",
        "other.py",
        "a test key",
        "main",
        "syntax",
        "repo\n",
    ] {
        assert!(!diagnostics.contains(private), "{private}: {diagnostics}");
    }
    for expected in [
        "Siddharth Chaudhari",
        "odwarden.db",
        "not affiliated",
        "LESSER GENERAL PUBLIC",
    ] {
        assert!(about.contains(expected), "{expected}");
    }
}

#[test]
fn old_prompts_are_deleted_at_the_start() {
    let repo = repo(&answers(r#"{"findings":[]}"#));
    repo.check();
    let connection = Connection::open(database(&repo)).unwrap();
    let days = |days: i64| {
        let back = days * 24 * 3600 * 1000;
        for table in ["scans", "ai_calls"] {
            let sql = format!("UPDATE {table} SET started_ms = started_ms - {back}");
            connection.execute(&sql, []).unwrap();
        }
    };
    days(89);
    assert!(
        Dashboard::start(&repo)
            .page("/calls/1")
            .contains("id=\"prompt\"")
    );
    days(2);
    let dashboard = Dashboard::start(&repo);
    let call = dashboard.page("/calls/1");
    assert!(call.contains("were deleted because they are old") && call.contains("$0.0100"));
    assert!(dashboard.page("/scans/1").contains("No code is saved"));
    let left: i64 = query(
        &repo,
        "SELECT (SELECT COUNT(*) FROM scan_files) + SUM(length(prompt) + length(response))
         FROM ai_calls",
    );
    assert_eq!(left, 0);
}

/// Also a rough limit for the debug build. The numbers of the release build
/// are in PROGRESS.md.
#[test]
fn pages_are_fast_with_many_scans() {
    let repo = repo(&reviews(&finding(), "confirmed"));
    repo.check();
    fill(&repo, 5000);
    let dashboard = Dashboard::start(&repo);
    for path in [
        "/",
        "/?days=365",
        "/scans",
        "/scans?page=100",
        "/scans?result=blocked&branch=main&project=1",
        "/scans/1",
        "/calls",
        "/calls?check=security&page=50",
        "/exceptions",
        "/about",
    ] {
        dashboard.page(path);
        let start = Instant::now();
        dashboard.page(path);
        let time = start.elapsed();
        println!("{path}: {} ms", time.as_millis());
        assert!(time < Duration::from_secs(1), "{path}: {time:?}");
    }
    assert!(dashboard.page("/scans").contains("5,000 scans"));
}

/// Copies the first scan over the last year, with everything that belongs to
/// it and prompts of a realistic size.
fn fill(repo: &TestRepo, scans: u32) {
    let connection = Connection::open(database(repo)).unwrap();
    let columns = |table: &str| -> String {
        let sql = format!("SELECT group_concat(name) FROM pragma_table_info('{table}')");
        connection.query_row(&sql, [], |row| row.get(0)).unwrap()
    };
    let numbers = format!(
        "WITH RECURSIVE n(n) AS (SELECT 2 UNION ALL SELECT n + 1 FROM n WHERE n < {scans})"
    );
    let copy = |table: &str, changes: &[(&str, &str)]| {
        let mut all = columns(table);
        let mut from = all.clone();
        for (name, value) in changes {
            let pattern = Regex::new(&format!(r"\b{name}\b")).unwrap();
            from = pattern.replace(&from, regex::NoExpand(value)).into_owned();
        }
        let id = if table == "scans" { "" } else { "id," };
        all = all.replacen(id, "", 1);
        from = from.replacen(id, "", 1);
        let old = if table == "scans" { "id" } else { "scan_id" };
        let sql = format!(
            "{numbers} INSERT INTO {table} ({all}) SELECT {from} FROM n, {table} WHERE {old} = 1"
        );
        connection.execute(&sql, []).unwrap();
    };
    connection
        .execute_batch("PRAGMA synchronous = OFF; BEGIN")
        .unwrap();
    let time = ("started_ms", "started_ms - n * 6000000");
    copy("scans", &[("id", "n"), time, ("blocked", "n % 3 = 0")]);
    copy("findings", &[("scan_id", "n")]);
    copy("scan_files", &[("scan_id", "n")]);
    copy(
        "ai_calls",
        &[("scan_id", "n"), time, ("prompt", "hex(randomblob(6000))")],
    );
    let accepted = "INSERT INTO exceptions (scan_id, rule, file, line, reason)
                    SELECT id, 'r' || id % 40, 'a.py', 1, 'fine' FROM scans";
    connection.execute(accepted, []).unwrap();
    connection.execute_batch("COMMIT").unwrap();
}
