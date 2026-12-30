use std::fmt::Write;
use std::process::ExitCode;

use anyhow::Result;

use crate::store::{GroupBy, Store, Total};

use super::print;

#[derive(clap::Args)]
pub struct Args {
    /// How many days to show, today included
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=3650))]
    days: u32,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let store = Store::open()?;
    let days = store.totals(GroupBy::Day, args.days)?;
    if days.is_empty() {
        print(&format!("No AI calls in the last {} days.\n", args.days))?;
        return Ok(ExitCode::SUCCESS);
    }
    let checks = store.totals(GroupBy::Check, args.days)?;
    let mut out = format!(
        "AI use in the last {} days, all projects. The cost is an estimate from list prices;\n\
         with a subscription it is not a separate charge.\n",
        args.days
    );
    table("Day", &days, &mut out);
    table("Check", &checks, &mut out);
    print(&out)?;
    Ok(ExitCode::SUCCESS)
}

fn table(title: &str, rows: &[Total], out: &mut String) {
    let _ = writeln!(
        out,
        "\n{title:<12} {:>6} {:>12} {:>12} {:>12} {:>10}",
        "Calls", "Input", "From cache", "Output", "Cost"
    );
    let mut sum = Total {
        name: "Total".to_owned(),
        ..Total::default()
    };
    for row in rows {
        line(row, out);
        sum.calls += row.calls;
        sum.input += row.input;
        sum.cached += row.cached;
        sum.output += row.output;
        sum.cost += row.cost;
    }
    line(&sum, out);
}

fn line(row: &Total, out: &mut String) {
    let _ = writeln!(
        out,
        "{:<12} {:>6} {:>12} {:>12} {:>12} {:>10}",
        row.name,
        row.calls,
        row.input,
        row.cached,
        row.output,
        format!("${:.4}", row.cost)
    );
}
