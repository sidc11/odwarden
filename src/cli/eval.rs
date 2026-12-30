use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use crate::ai::{ClaudeCode, Known, Setup, prompt};
use crate::config::AiConfig;
use crate::eval::{self, Case, Prepared, Run, score};
use crate::rules::{Pack, data_folder};

use super::check::{PROGRAM, stop_on_signals};
use super::print;

/// Rough numbers for the estimate, from earlier runs.
const BYTES_PER_TOKEN: usize = 4;
const OUTPUT_PER_QUESTION: usize = 1500;

#[derive(clap::Args)]
pub struct Args {
    /// The model to measure. Can be given several times
    #[arg(long, value_name = "NAME", default_value = "sonnet")]
    model: Vec<String>,
    /// Only these cases
    #[arg(long, value_name = "NAME")]
    case: Vec<String>,
    /// Seconds for one question
    #[arg(long, default_value_t = 180)]
    timeout: u64,
    /// Start without asking
    #[arg(long)]
    yes: bool,
    /// Finish a run that was stopped. Complete cases are not repeated
    #[arg(long, value_name = "FILE", conflicts_with_all = ["model", "score"])]
    resume: Option<PathBuf>,
    /// Ask nothing, only show the results in these files again
    #[arg(long, value_name = "FILE", num_args = 1..)]
    score: Vec<PathBuf>,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let mut cases = eval::cases()?;
    if let Some(name) = args
        .case
        .iter()
        .find(|name| cases.iter().all(|case| case.name != **name))
    {
        bail!("there is no case `{name}`");
    }
    if !args.case.is_empty() {
        cases.retain(|case| args.case.contains(&case.name));
    }
    if !args.score.is_empty() {
        for file in &args.score {
            print(&score::table(&read(file)?, &cases, true))?;
        }
        return Ok(ExitCode::SUCCESS);
    }
    let pack = Pack::load()?.0;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let folder = data_folder().context("the home folder is not known")?;
    let folder = folder.join("eval");
    let runs: Vec<(PathBuf, Run)> = if let Some(file) = args.resume {
        let run = read(&file)?;
        if run.prompt_version != prompt::VERSION || run.rule_pack != pack.version() {
            bail!("this run was made with other prompts or rules");
        }
        vec![(file, run)]
    } else {
        let new = args.model.iter().map(|model| {
            let name = model.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
            let run = Run {
                model: model.clone(),
                prompt_version: prompt::VERSION.to_owned(),
                rule_pack: pack.version(),
                started_ms: i64::try_from(now.as_millis()).unwrap_or(i64::MAX),
                cases: Vec::new(),
            };
            (folder.join(format!("{name}-{}.json", now.as_secs())), run)
        });
        new.collect()
    };

    let mut questions = 0;
    let mut bytes = 0;
    for (_, run) in &runs {
        for case in open(run, &cases) {
            let prepared = eval::prepare(case, &pack)?;
            let sizes: Vec<usize> = prepared.plan.sizes().collect();
            // Step 2 is one more question, about as large as the largest.
            questions += sizes.len() + 1;
            bytes += sizes.iter().sum::<usize>() + sizes.iter().max().unwrap_or(&0);
        }
    }
    eprintln!(
        "{} cases, models: {}. At most about {questions} questions with {} input and {} output tokens.",
        cases.len(),
        runs.iter()
            .map(|(_, run)| run.model.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        thousands(bytes / BYTES_PER_TOKEN),
        thousands(questions * OUTPUT_PER_QUESTION),
    );
    if questions > 0 && !args.yes && !agreed()? {
        eprintln!("Nothing was asked.");
        return Ok(ExitCode::SUCCESS);
    }
    std::fs::create_dir_all(&folder)?;
    let stop = Arc::new(AtomicBool::new(false));
    let finished = stop_on_signals(&stop);
    let program = std::env::var_os(PROGRAM).unwrap_or_else(|| "claude".into());
    let provider = ClaudeCode::new(program.into())?;
    for (file, mut run) in runs {
        let config = AiConfig::for_model(&run.model, args.timeout)?;
        let todo: Vec<&Case> = open(&run, &cases).collect();
        for (number, case) in todo.iter().enumerate() {
            let prepared: Prepared = eval::prepare(case, &pack)?;
            let result = eval::run(
                &case.name,
                prepared,
                &Setup {
                    provider: &provider,
                    config: &config,
                    pack: &pack,
                    known: &Known::default(),
                    // Saved answers would hide the real time and tokens.
                    memory: &|_| None,
                    used_today: 0,
                    stop: &stop,
                },
            );
            if stop.load(Ordering::Relaxed) {
                break;
            }
            eprintln!(
                "{} {}/{} {}: {}, {} s, {} validated, {} confirmed",
                run.model,
                number + 1,
                todo.len(),
                case.name,
                result.status,
                result.duration_ms / 1000,
                result.validated.len(),
                result.confirmed.len(),
            );
            run.cases.retain(|known| known.name != case.name);
            run.cases.push(result);
            // After every case, so that nothing is lost.
            std::fs::write(&file, serde_json::to_string_pretty(&run)?)?;
        }
        print(&score::table(&run, &cases, true))?;
        eprintln!("Saved in {}", file.display());
        if stop.load(Ordering::Relaxed) {
            eprintln!("Stopped. `odwarden eval --resume <file>` goes on.");
            return Ok(ExitCode::from(130));
        }
    }
    finished.store(true, Ordering::Relaxed);
    Ok(ExitCode::SUCCESS)
}

/// The cases without a complete result.
fn open<'a>(run: &Run, cases: &'a [Case]) -> impl Iterator<Item = &'a Case> {
    cases.iter().filter(|case| {
        let mut known = run.cases.iter();
        !known.any(|result| result.name == case.name && result.is_complete())
    })
}

fn read(file: &Path) -> Result<Run> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} is not a result", file.display()))
}

fn agreed() -> Result<bool> {
    if !std::io::stdin().is_terminal() {
        bail!("this uses your AI account; add `--yes` to start it without a question");
    }
    eprint!("This uses your AI account. Start? [y/N] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

fn thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}
