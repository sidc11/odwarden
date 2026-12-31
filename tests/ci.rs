//! Checks in a CI service: the example files, the report formats, and the API
//! with a key. The API is a small server in this file; no test makes a real call.

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use common::ai::{CODE, RULE, finding};
use common::{BAD_PYTHON, Done, PROGRAM, TestRepo, finish};
use serde_json::{Value, json};

const KEY: &str = "sk-test-0123456789";

/// The line of an example that runs the check, without its place in the file.
fn command_of(example: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples/ci")
        .join(example);
    let text = fs::read_to_string(path).unwrap();
    let mut lines = text.lines().filter(|line| line.contains("odwarden check"));
    let line = lines.next().unwrap().trim().trim_start_matches("- ");
    assert!(lines.next().is_none());
    line.trim_start_matches("run: ").to_owned()
}

/// A clone in the state of a CI run, with this change in its only new commit.
fn clone(content: &str) -> TestRepo {
    let repo = TestRepo::with_commit();
    repo.odwarden(&["hook", "install"]);
    repo.git(&["switch", "-qc", "feature"]);
    repo.write("shop/models/a.py", content);
    repo.git(&["add", "."]);
    // The author skips the hook.
    repo.git(&["commit", "-q", "--no-verify", "-m", "change"]);
    let copy = repo.temp.path().join("ci");
    repo.git(&["clone", "-q", ".", copy.to_str().unwrap()]);
    repo
}

fn run(repo: &TestRepo, line: &str, variables: &[(&str, &str)]) -> Done {
    let program = Path::new(PROGRAM).parent().unwrap().display();
    let path = format!("{program}:{}", std::env::var("PATH").unwrap());
    let mut command = repo.command("bash", &repo.temp.path().join("ci"), &["-ec", line]);
    command.env("PATH", path).envs(variables.iter().copied());
    finish(command)
}

#[test]
fn the_github_example_stops_a_commit_that_skipped_the_hook() {
    let repo = clone(BAD_PYTHON);
    let summary = repo.temp.path().join("summary.md");
    let variables = [
        ("BASE", "main"),
        ("GITHUB_STEP_SUMMARY", summary.to_str().unwrap()),
    ];
    let line = command_of("github.yml");
    let done = run(&repo, &line, &variables);
    assert_eq!(done.code, 1, "{}", done.text);
    let mark = "\n::error file=shop/models/a.py,line=2,title=OdWarden%3A syntax/python::";
    assert!(done.text.contains(mark), "{}", done.text);
    assert!(
        fs::read_to_string(&summary)
            .unwrap()
            .contains("syntax/python")
    );

    let good = clone("x = 1\n");
    let done = run(&good, &line, &variables[..1]);
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(!done.text.contains("::error"));
}

#[test]
fn the_gitlab_example_stops_a_commit_that_skipped_the_hook() {
    let repo = clone(BAD_PYTHON);
    let base = repo.git(&["rev-parse", "main"]);
    let variables = [("CI_MERGE_REQUEST_DIFF_BASE_SHA", base.trim())];
    let done = run(&repo, &command_of("gitlab.yml"), &variables);
    assert_eq!(done.code, 1, "{}", done.text);
    // The log has the text, and the file has the list for GitLab.
    assert!(done.text.contains("BLOCKER  shop/models/a.py:2"));
    let file = fs::read_to_string(repo.temp.path().join("ci/odwarden.json")).unwrap();
    let issues: Value = serde_json::from_str(&file).unwrap();
    assert_eq!(issues[0]["location"]["path"], "shop/models/a.py");
    assert_eq!(issues[0]["severity"], "blocker");
}

/// What the server got, and what it saw of the key in the list of processes.
#[derive(Default)]
struct Seen {
    requests: Vec<(String, Value)>,
    key_in_processes: bool,
}

/// Answers every request with the next of these, and the last one again.
fn server(answers: Vec<(u16, Value)>) -> (String, Arc<Mutex<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Seen::default()));
    let shared = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let shared = Arc::clone(&shared);
            let answers = answers.clone();
            thread::spawn(move || answer(stream.unwrap(), &answers, &shared));
        }
    });
    (address, seen)
}

fn answer(mut stream: TcpStream, answers: &[(u16, Value)], seen: &Mutex<Seen>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        assert_ne!(reader.read_line(&mut head).unwrap(), 0);
    }
    let head = head.to_lowercase();
    let length = head.split("content-length: ").nth(1).unwrap();
    let mut body = vec![0; length.lines().next().unwrap().parse().unwrap()];
    reader.read_exact(&mut body).unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    let is_verify = body["system"].as_str().unwrap().contains("verdicts")
        || body["output_config"].to_string().contains("verdicts");
    let (status, mut reply) = {
        let mut seen = seen.lock().unwrap();
        seen.key_in_processes |= is_in_processes(KEY);
        seen.requests.push((head, body));
        let number = seen.requests.len().min(answers.len()) - 1;
        answers[number].clone()
    };
    if is_verify && status == 200 {
        reply["content"][1]["text"] = json!(
            json!({"verdicts": [{"report": 1, "against": "It is only used here.",
                "verdict": "confirmed", "failure": "A portal user calls mark.",
                "severity": "blocker", "same_as": 0}]})
            .to_string()
        );
    }
    let reply = reply.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
        reply.len()
    );
}

fn is_in_processes(text: &str) -> bool {
    let processes = fs::read_dir("/proc").unwrap().flatten();
    processes
        .filter_map(|process| fs::read(process.path().join("cmdline")).ok())
        .any(|line| String::from_utf8_lossy(&line).contains(text))
}

fn good(answer: &str) -> (u16, Value) {
    let reply = json!({
        "stop_reason": "end_turn",
        "content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": answer}],
        "usage": {"input_tokens": 1000, "output_tokens": 100},
    });
    (200, reply)
}

fn error(status: u16) -> (u16, Value) {
    (
        status,
        json!({"type": "error", "error": {"type": "x", "message": "details"}}),
    )
}

fn api_repo(settings: &str) -> TestRepo {
    let repo = clone(CODE);
    repo.user_settings(&format!("[ai]\nprovider = \"claude-api\"\n{settings}"));
    repo
}

const CHECK: &str = "odwarden check --base origin/main";

fn review(repo: &TestRepo, address: &str, more: &[(&str, &str)]) -> Done {
    let mut variables = vec![("ANTHROPIC_API_KEY", KEY), ("ODWARDEN_API_URL", address)];
    variables.extend(more);
    run(repo, CHECK, &variables)
}

#[test]
fn the_api_reviews_and_the_key_stays_hidden() {
    let repo = api_repo("");
    let (address, seen) = server(vec![good(&finding())]);
    let done = review(&repo, &address, &[]);
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(
        done.text
            .contains(&format!("BLOCKER  shop/models/a.py:5   {RULE}"))
    );
    let seen = seen.lock().unwrap();
    let (head, body) = &seen.requests[0];
    assert!(head.starts_with("post /v1/messages http/1.1"), "{head}");
    assert!(head.contains(&format!("x-api-key: {KEY}")) && head.contains("anthropic-version: 20"));
    assert_eq!(body["model"], "claude-sonnet-5-6");
    assert_eq!(body["output_config"]["format"]["type"], "json_schema");
    assert!(body.get("tools").is_none());
    assert!(!seen.key_in_processes);
    // Nor is it saved or shown.
    assert!(!done.text.contains(KEY));
    let database = fs::read(common::ai::database(&repo)).unwrap();
    assert!(!String::from_utf8_lossy(&database).contains(KEY));
    let cost: f64 = common::ai::query(&repo, "SELECT max(cost_usd) FROM ai_calls");
    assert!((cost - 0.003).abs() < 1e-9, "{cost}");
}

#[test]
fn the_key_is_never_used_for_a_fork() {
    let repo = api_repo("");
    let (address, seen) = server(vec![good(&finding())]);
    let event = repo.temp.path().join("event.json");
    let of_fork = json!({"pull_request": {
        "head": {"repo": {"full_name": "stranger/shop"}},
        "base": {"repo": {"full_name": "owner/shop"}},
    }});
    fs::write(&event, of_fork.to_string()).unwrap();
    let github = [
        ("GITHUB_ACTIONS", "true"),
        ("GITHUB_EVENT_NAME", "pull_request"),
        ("GITHUB_EVENT_PATH", event.to_str().unwrap()),
    ];
    let gitlab = [
        ("CI_MERGE_REQUEST_SOURCE_PROJECT_ID", "7"),
        ("CI_MERGE_REQUEST_PROJECT_ID", "3"),
    ];
    for variables in [&github[..], &gitlab[..]] {
        let done = review(&repo, &address, variables);
        assert_eq!(done.code, 0, "{}", done.text);
        assert!(
            done.text.contains("not used for code from a fork"),
            "{}",
            done.text
        );
    }
    assert_eq!(seen.lock().unwrap().requests.len(), 0);
}

#[test]
fn a_project_cannot_choose_the_api() {
    let repo = clone(CODE);
    repo.user_settings("");
    let settings = "[ai]\nprovider = \"claude-api\"\n";
    fs::write(repo.temp.path().join("ci/odwarden.toml"), settings).unwrap();
    let (address, seen) = server(vec![good(&finding())]);
    let done = review(&repo, &address, &[]);
    assert!(
        done.text
            .contains("only the settings of the user can choose"),
        "{}",
        done.text
    );
    assert_eq!(seen.lock().unwrap().requests.len(), 0);
}

#[test]
fn nothing_is_asked_that_could_cost_more_than_the_limit() {
    // One answer can cost 0.16 dollars, so the second question does not fit
    // while the first one runs, but it does afterwards.
    let repo = api_repo("max_cost_usd = 0.2\n");
    let (address, seen) = server(vec![good(&finding())]);
    let done = review(&repo, &address, &[]);
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(seen.lock().unwrap().requests.len() > 1);

    let repo = api_repo("max_cost_usd = 0.1\n");
    let (address, seen) = server(vec![good(&finding())]);
    let done = review(&repo, &address, &[]);
    assert_eq!(done.code, 0, "{}", done.text);
    assert!(done.text.contains("`max_cost_usd`"), "{}", done.text);
    assert_eq!(seen.lock().unwrap().requests.len(), 0);

    // A model without a known price has no limit that could be kept.
    let repo = api_repo("model = \"unknown-1\"\n");
    let done = review(&repo, &address, &[]);
    assert!(done.text.contains("price of the model"), "{}", done.text);
    assert_eq!(seen.lock().unwrap().requests.len(), 0);
}

#[test]
fn every_error_of_the_api_is_explained() {
    let cases = [
        (error(401), "not accepted"),
        (error(429), "usage limit"),
        (error(400), "error 400: details"),
        (
            (200, json!({"stop_reason": "refusal"})),
            "refused to answer",
        ),
        ((503, Value::Null), "error 503"),
    ];
    thread::scope(|scope| {
        for (reply, text) in cases {
            scope.spawn(move || {
                let repo = api_repo("timeout_sec = 15\n");
                let (address, _) = server(vec![reply]);
                let done = review(&repo, &address, &[]);
                assert_eq!(done.code, 0, "{}", done.text);
                assert!(done.text.contains(text), "{text}: {}", done.text);
            });
        }
    });
    let repo = api_repo("");
    let done = review(&repo, "http://127.0.0.1:1", &[]);
    assert!(done.text.contains("OdWarden: passed"), "{}", done.text);
    assert!(done.text.contains("AI review"), "{}", done.text);
    let done = run(&repo, CHECK, &[]);
    assert!(
        done.text.contains("ANTHROPIC_API_KEY is not set"),
        "{}",
        done.text
    );
    let done = review(&repo, "http://example.com", &[]);
    assert!(done.text.contains("must start with https"), "{}", done.text);
    let done = run(&repo, "odwarden check --base origin/main --deep", &[]);
    assert_eq!(done.code, 2, "{}", done.text);
}

#[test]
fn a_busy_service_is_asked_again() {
    let repo = api_repo("");
    let (address, seen) = server(vec![error(529), good(&finding())]);
    let done = review(&repo, &address, &[]);
    assert_eq!(done.code, 1, "{}", done.text);
    assert!(seen.lock().unwrap().requests.len() > 2);
    assert!(Command::new("curl").arg("--version").output().is_ok());
}
