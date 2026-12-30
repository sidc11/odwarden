//! Compares the results of a run with what is known about the cases.

use std::fmt::Write;

use super::{Case, CaseResult, Expected, Reported, Run};
use crate::ai::VERIFICATION;

/// What is reported with one step or with both.
#[derive(Debug, Default, PartialEq)]
pub struct Score {
    pub reported: usize,
    pub wrong: usize,
    /// Another report of a problem that was already found.
    pub repeated: usize,
    pub serious: usize,
    pub serious_found: usize,
    pub smaller: usize,
    pub smaller_found: usize,
    /// Correct changes, and those with at least one report.
    pub correct: usize,
    pub correct_disturbed: usize,
    /// One line for each wrong or missed one.
    pub details: Vec<String>,
}

impl Score {
    fn add(&mut self, case: &Case, reports: &[Reported]) {
        let mut found = vec![false; case.about.problem.len()];
        for report in reports {
            self.reported += 1;
            let mut hits = (0..found.len())
                .filter(|index| matches(&case.about.problem[*index], report))
                .peekable();
            if hits.peek().is_some() {
                // One report can only stand for one problem.
                match hits.find(|index| !found[*index]) {
                    Some(index) => found[index] = true,
                    None => self.repeated += 1,
                }
            } else if !case
                .about
                .also_true
                .iter()
                .any(|real| matches(real, report))
            {
                self.wrong += 1;
                self.details.push(format!(
                    "wrong   {} {}:{} {}: {} | Known: {}",
                    case.name,
                    report.file,
                    report.line,
                    report.rule,
                    report.problem,
                    case.about.about
                ));
            }
        }
        for (problem, found) in case.about.problem.iter().zip(found) {
            let (all, caught) = if problem.serious {
                (&mut self.serious, &mut self.serious_found)
            } else {
                (&mut self.smaller, &mut self.smaller_found)
            };
            *all += 1;
            *caught += usize::from(found);
            if !found {
                self.details.push(format!(
                    "missed  {} {}:{} {}",
                    case.name,
                    problem.file,
                    problem.line,
                    if problem.serious { "(serious)" } else { "" }
                ));
            }
        }
        if case.about.problem.is_empty() {
            self.correct += 1;
            self.correct_disturbed += usize::from(!reports.is_empty());
        }
    }
}

fn matches(expected: &Expected, report: &Reported) -> bool {
    let text = format!("{} {} {}", report.rule, report.problem, report.failure).to_lowercase();
    report.file == expected.file
        && report.line.abs_diff(expected.line) <= expected.near
        && expected
            .words
            .iter()
            .any(|word| text.contains(&word.to_lowercase()))
}

/// Tokens, cost and time per case.
#[derive(Default)]
struct Use {
    input: u64,
    cached: u64,
    output: u64,
    cost: f64,
    /// Milliseconds of every case, sorted.
    times: Vec<u64>,
}

impl Use {
    fn of(results: &[&CaseResult], with_confirmation: bool) -> Self {
        let mut sum = Self::default();
        for result in results {
            let mut time = result.duration_ms;
            for call in &result.calls {
                if call.check == VERIFICATION && !with_confirmation {
                    time = time.saturating_sub(call.duration_ms);
                    continue;
                }
                sum.input += call.input + call.cache_write;
                sum.cached += call.cache_read;
                sum.output += call.output;
                sum.cost += call.cost;
            }
            sum.times.push(time);
        }
        sum.times.sort_unstable();
        sum
    }

    #[allow(clippy::cast_precision_loss)]
    fn seconds(&self, part: usize) -> f64 {
        let last = self.times.len().saturating_sub(1);
        self.times.get(last * part / 100).copied().unwrap_or(0) as f64 / 1000.0
    }
}

/// The table for one run, and the wrong and missed ones when `details` is set.
pub fn table(run: &Run, cases: &[Case], details: bool) -> String {
    let mut results = Vec::new();
    let mut scores = [Score::default(), Score::default()];
    for case in cases {
        let result = run.cases.iter().find(|result| result.name == case.name);
        if let Some(result) = result.filter(|result| result.is_complete()) {
            scores[0].add(case, &result.validated);
            scores[1].add(case, &result.confirmed);
            results.push(result);
        }
    }
    let uses = [Use::of(&results, false), Use::of(&results, true)];
    let count = results.len().max(1);
    let mut out = format!(
        "\nModel {}, prompt {}, rules {}: {} of {} cases complete\n{:<34} {:>16} {:>16}\n",
        run.model,
        run.prompt_version,
        run.rule_pack,
        results.len(),
        cases.len(),
        "",
        "without step 2",
        "with step 2"
    );
    let mut row = |name: &str, value: &dyn Fn(usize) -> String| {
        let _ = writeln!(out, "{name:<34} {:>16} {:>16}", value(0), value(1));
    };
    let part = |some: usize, all: usize| format!("{some} of {all} ({:.0}%)", percent(some, all));
    row("Wrong findings", &|i| {
        part(scores[i].wrong, scores[i].reported)
    });
    row("Repeated findings", &|i| scores[i].repeated.to_string());
    row("Serious problems found", &|i| {
        part(scores[i].serious_found, scores[i].serious)
    });
    row("Smaller problems found", &|i| {
        part(scores[i].smaller_found, scores[i].smaller)
    });
    row("Correct changes with a finding", &|i| {
        part(scores[i].correct_disturbed, scores[i].correct)
    });
    row("Input tokens per change", &|i| {
        (uses[i].input / count as u64).to_string()
    });
    row("  from the provider's cache", &|i| {
        (uses[i].cached / count as u64).to_string()
    });
    row("Output tokens per change", &|i| {
        (uses[i].output / count as u64).to_string()
    });
    #[allow(clippy::cast_precision_loss)]
    row("Cost per change (list price)", &|i| {
        format!("${:.3}", uses[i].cost / count as f64)
    });
    row("Time, median", &|i| format!("{:.1} s", uses[i].seconds(50)));
    row("Time, 90% are faster than", &|i| {
        format!("{:.1} s", uses[i].seconds(90))
    });
    for result in &run.cases {
        if !result.is_complete() {
            let reason = result.reason.as_deref().unwrap_or(&result.status);
            let _ = writeln!(out, "not complete: {} ({reason})", result.name);
        }
    }
    if details {
        for (score, name) in scores.iter().zip(["Without step 2", "With step 2"]) {
            let _ = writeln!(out, "\n{name}:");
            for line in &score.details {
                let _ = writeln!(out, "  {}", crate::report::printable(line));
            }
        }
    }
    out
}

#[allow(clippy::cast_precision_loss)]
fn percent(some: usize, all: usize) -> f64 {
    if all == 0 {
        0.0
    } else {
        100.0 * some as f64 / all as f64
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::About;
    use super::*;

    fn expected(line: u32, word: &str, serious: bool) -> Expected {
        Expected {
            file: "a.py".into(),
            code: String::new(),
            words: vec![word.into()],
            serious,
            near: 1,
            line,
        }
    }

    fn report(line: u32, problem: &str) -> Reported {
        Reported {
            rule: "r".into(),
            severity: "blocker".into(),
            file: "a.py".into(),
            line,
            problem: problem.into(),
            failure: String::new(),
        }
    }

    fn case(problem: Vec<Expected>, also_true: Vec<Expected>) -> Case {
        Case {
            name: "case".into(),
            about: About {
                about: String::new(),
                problem,
                also_true,
            },
            before: BTreeMap::new(),
            after: BTreeMap::new(),
        }
    }

    #[test]
    fn found_missed_wrong_and_repeated() {
        let mut score = Score::default();
        let problems = vec![
            expected(5, "SQL", true),
            expected(9, "loop", true),
            expected(20, "index", false),
        ];
        score.add(
            &case(problems, vec![expected(30, "commit", false)]),
            &[
                report(6, "An sql injection"),
                report(5, "SQL again"),
                // The right line with another problem is wrong.
                report(9, "Bad name"),
                report(30, "It commits"),
            ],
        );
        score.add(&case(Vec::new(), Vec::new()), &[report(1, "x")]);
        score.add(&case(Vec::new(), Vec::new()), &[]);
        assert_eq!((score.reported, score.wrong, score.repeated), (5, 2, 1));
        assert_eq!((score.serious_found, score.serious), (1, 2));
        assert_eq!((score.smaller_found, score.smaller), (0, 1));
        assert_eq!((score.correct_disturbed, score.correct), (1, 2));
        assert_eq!(score.details.len(), 4);
    }
}
