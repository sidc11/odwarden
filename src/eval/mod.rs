//! Measures the AI review with prepared changes: some with a planted problem,
//! some that only look suspicious. The changes are in `evaluation/`.

pub mod score;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use crate::ai::{self, Candidate, Plan, Setup};
use crate::checks::{self, hints};
use crate::config::Config;
use crate::finding::Finding;
use crate::git::Repo;
use crate::git::snapshot::{File, Scope, Snapshot};
use crate::index::Index;
use crate::rules::Pack;

static CASES: Dir = include_dir!("$CARGO_MANIFEST_DIR/evaluation");
/// The module that every case changes.
const BASE: &str = "_base";
const DESCRIPTION: &str = "case.toml";

/// One change. In its folder, `after` has the new and changed files. The files
/// of the last commit are those in `_base`, and in `before` if there are any.
pub struct Case {
    pub name: String,
    pub about: About,
    before: Files,
    after: Files,
}

/// The content of `case.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct About {
    /// Why it is a problem, or why it is correct although it looks suspicious.
    pub about: String,
    /// The planted problems. Without any, every finding is wrong.
    #[serde(default)]
    pub problem: Vec<Expected>,
    /// Other real problems. Reporting them is not wrong, missing them neither.
    #[serde(default)]
    pub also_true: Vec<Expected>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    pub file: String,
    /// A part of the line, which must be in the file only once.
    pub code: String,
    /// The finding must contain one of these words.
    pub words: Vec<String>,
    /// A security hole, a crash, wrong data or an unlimited query in a loop.
    #[serde(default)]
    pub serious: bool,
    /// How many lines the finding can be away.
    #[serde(default = "two")]
    pub near: u32,
    /// The line of `code`.
    #[serde(skip)]
    pub line: u32,
}

fn two() -> u32 {
    2
}

pub fn cases() -> Result<Vec<Case>> {
    let base = CASES.get_dir(BASE).context("evaluation/_base is missing")?;
    let base = read(base, base.path());
    let mut cases = Vec::new();
    for folder in CASES.dirs() {
        let name = folder.path().to_string_lossy().into_owned();
        if name != BASE {
            let case = case(folder, &name, &base);
            cases.push(case.with_context(|| format!("evaluation/{name}"))?);
        }
    }
    cases.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(cases)
}

type Files = BTreeMap<PathBuf, &'static [u8]>;

/// All files in a folder, with their path inside `root`.
fn read(folder: &'static Dir, root: &Path) -> Files {
    let mut found = Files::new();
    let mut todo = vec![folder];
    while let Some(current) = todo.pop() {
        todo.extend(current.dirs());
        for file in current.files() {
            let path = file.path().strip_prefix(root).expect("it is inside");
            found.insert(path.to_path_buf(), file.contents());
        }
    }
    found
}

fn case(folder: &'static Dir, name: &str, base: &Files) -> Result<Case> {
    let about = folder
        .get_file(folder.path().join(DESCRIPTION))
        .and_then(include_dir::File::contents_utf8)
        .context("case.toml is missing")?;
    let mut about: About = toml::from_str(about)?;
    let part = |name: &str| {
        let root = folder.path().join(name);
        let part = folder.get_dir(&root);
        part.map(|part| read(part, &root)).unwrap_or_default()
    };
    let mut before = base.clone();
    before.extend(part("before"));
    let after = part("after");
    ensure!(!after.is_empty(), "nothing changes");
    for expected in about.problem.iter_mut().chain(&mut about.also_true) {
        let file = after.get(Path::new(&expected.file));
        let content = file.with_context(|| format!("{} does not change", expected.file))?;
        let text = std::str::from_utf8(content)?;
        let mut lines = (1u32..)
            .zip(text.lines())
            .filter(|(_, line)| line.contains(&expected.code));
        let (line, _) = lines
            .next()
            .with_context(|| format!("`{}` was not found", expected.code))?;
        ensure!(lines.next().is_none(), "`{}` is there twice", expected.code);
        expected.line = line;
    }
    Ok(Case {
        name: name.to_owned(),
        about,
        before,
        after,
    })
}

/// A case that is ready for the questions, as a staged change.
pub struct Prepared {
    pub plan: Plan,
    files: Vec<File>,
}

/// Makes a temporary repository. The Odoo source is not used, so that the
/// result does not depend on the computer.
pub fn prepare(case: &Case, pack: &Pack) -> Result<Prepared> {
    let folder = TempDir::new()?;
    let repo = Repo {
        root: folder.path().canonicalize()?.join("addons"),
    };
    std::fs::create_dir(&repo.root)?;
    let git = |args: &[&str]| {
        // Hooks and signatures of the user have nothing to do with this.
        let own = ["core.hooksPath=/dev/null", "commit.gpgSign=false"];
        let own = own.iter().flat_map(|setting| ["-c", setting]);
        repo.git(own.chain(args.iter().copied()))
    };
    git(&["init", "-q"])?;
    write(&repo.root, &case.before)?;
    git(&["add", "-A", "-f"])?;
    let user = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
    let commit = ["commit", "-q", "--allow-empty", "-m", "before"];
    git(&[&user[..], &commit[..]].concat())?;
    write(&repo.root, &case.after)?;
    git(&["add", "-A", "-f"])?;

    let config = Config::default();
    let snapshot = Snapshot::take(&repo, &Scope::Staged, &config.addons_paths)?;
    let index = Index::load(&repo, &config, &Scope::Staged)?;
    // With one, the AI would not be asked in a real commit.
    let facts = checks::run(&snapshot, &[], &HashSet::new()).findings;
    ensure!(facts.is_empty(), "{}: {facts:?}", case.name);
    let hints = hints::find(&snapshot, &[]);
    let plan = ai::plan(
        &repo,
        &config,
        &Scope::Staged,
        &snapshot,
        &hints,
        Some(&index),
        pack,
    );
    Index::forget(&repo);
    Ok(Prepared {
        plan,
        files: snapshot.files,
    })
}

fn write(root: &Path, files: &Files) -> Result<()> {
    for (path, content) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("it is in a folder"))?;
        std::fs::write(path, content)?;
    }
    Ok(())
}

/// Everything about one run with one model, as it is saved.
#[derive(Serialize, Deserialize)]
pub struct Run {
    pub model: String,
    pub prompt_version: String,
    pub rule_pack: String,
    pub started_ms: i64,
    pub cases: Vec<CaseResult>,
}

#[derive(Serialize, Deserialize)]
pub struct CaseResult {
    pub name: String,
    pub status: String,
    pub reason: Option<String>,
    pub duration_ms: u64,
    /// After step 1.
    pub validated: Vec<Reported>,
    /// After step 2.
    pub confirmed: Vec<Reported>,
    pub calls: Vec<CallResult>,
}

/// A finding in the result of a run. The code comes from `evaluation/`, so this
/// may be saved also when step 2 deleted the finding.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reported {
    pub rule: String,
    pub severity: String,
    pub file: String,
    pub line: u32,
    pub problem: String,
    pub failure: String,
}

#[derive(Serialize, Deserialize)]
pub struct CallResult {
    pub check: String,
    pub status: String,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub cost: f64,
    pub duration_ms: u64,
    pub response: String,
}

impl CaseResult {
    pub fn is_complete(&self) -> bool {
        self.status == ai::Status::Done.name()
    }
}

/// Asks the questions of one case.
pub fn run(name: &str, prepared: Prepared, setup: &Setup) -> CaseResult {
    let start = Instant::now();
    let done = ai::review(prepared.plan, &prepared.files, setup);
    let calls = done.calls.iter().map(|call| CallResult {
        check: call.check.to_owned(),
        status: call.status.to_owned(),
        input: call.usage.input,
        output: call.usage.output,
        cache_read: call.usage.cache_read,
        cache_write: call.usage.cache_write,
        cost: call.usage.cost,
        duration_ms: milliseconds(call.duration),
        response: call.response.clone(),
    });
    CaseResult {
        name: name.to_owned(),
        status: done.review.status.name().to_owned(),
        reason: done.review.reason,
        duration_ms: milliseconds(start.elapsed()),
        validated: done.candidates.iter().map(Reported::from).collect(),
        confirmed: done.findings.iter().map(Reported::from).collect(),
        calls: calls.collect(),
    }
}

fn milliseconds(time: std::time::Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

impl From<&Candidate> for Reported {
    fn from(candidate: &Candidate) -> Self {
        Self {
            rule: candidate.rule.id.clone(),
            severity: candidate.severity.name().to_owned(),
            file: candidate.file.to_string_lossy().into_owned(),
            line: candidate.line,
            problem: candidate.problem.clone(),
            failure: candidate.failure.clone(),
        }
    }
}

impl From<&Finding> for Reported {
    fn from(finding: &Finding) -> Self {
        Self {
            rule: finding.rule.clone(),
            severity: finding.severity.name().to_owned(),
            file: finding.file.to_string_lossy().into_owned(),
            line: finding.line,
            problem: finding.message.clone(),
            failure: finding.failure.clone().unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_case_can_be_used() {
        let pack = Pack::shipped().unwrap();
        let cases = cases().unwrap();
        assert!(cases.len() >= 30, "{}", cases.len());
        let correct = cases.iter().filter(|case| case.about.problem.is_empty());
        assert!(correct.count() >= 10);
        for case in &cases {
            let prepared = prepare(case, &pack).unwrap();
            assert!(!prepared.plan.is_empty(), "{}", case.name);
            assert!(prepared.plan.left_out().is_empty(), "{}", case.name);
        }
    }

    /// The code must not tell the AI what the right answer is.
    #[test]
    fn no_case_gives_the_answer_away() {
        for case in cases().unwrap() {
            for (path, content) in case.before.iter().chain(&case.after) {
                let text = String::from_utf8_lossy(content).to_lowercase();
                for word in [
                    "planted",
                    "evaluation",
                    "vulnerab",
                    "unsafe",
                    "false positive",
                ] {
                    assert!(!text.contains(word), "{} {path:?}: {word}", case.name);
                }
            }
        }
    }
}
