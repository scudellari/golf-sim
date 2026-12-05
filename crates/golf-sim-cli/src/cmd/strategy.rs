use std::{fmt::Write as _, path::PathBuf, time::Instant};

use clap::{Args, Subcommand};
use golf_sim::{
    base::Real,
    course::course::Course,
    tools::strategy::{self, Counts, Summary},
};

use super::Outcome;

#[derive(Subcommand)]
pub enum Command {
    /// Play a sensible player over many generated rounds of one hole and count how often the
    /// day's conditions change the club, the line or the flight it picks; exits 1 when they
    /// change too little.
    Strategy(StrategyArgs),
}

#[derive(Args)]
pub struct StrategyArgs {
    /// The course bundle's folder.
    #[arg(long)]
    course: PathBuf,
    #[arg(long, default_value_t = 9)]
    hole: i64,
    #[arg(long, default_value = "middle")]
    tee: String,
    #[arg(long, default_value_t = 200)]
    seeds: i64,
    /// The first seed.
    #[arg(long, default_value_t = 1)]
    from: i64,
    /// The least share of seeds whose plan the weather and the ground must change.
    #[arg(long, default_value_t = 0.2)]
    min_changed: Real,
    /// The least spread of the approach's run between its 5th and 95th percentiles, in yards.
    #[arg(long, default_value_t = 5.0)]
    min_run_spread_yd: Real,
}

pub fn run(command: Command) -> Outcome {
    match command {
        Command::Strategy(args) => {
            let course = Course::open(&args.course)
                .map_err(|error| format!("strategy: FAILED, the course did not load: {error}"))?;
            let started = Instant::now();
            let run = strategy::run(&course, args.hole, &args.tee, args.from, args.seeds, None)
                .map_err(|error| format!("strategy: FAILED, {error}"))?;
            let summary = strategy::summary(&run, args.min_changed, args.min_run_spread_yd);
            print!(
                "{}",
                text(&run, &summary, args.seeds, started.elapsed().as_secs_f64())
            );
            if !summary.ok {
                return Err("the weather and the ground change the plan too little".into());
            }
            Ok(())
        }
    }
}

fn text(run: &strategy::Run, s: &Summary, count: i64, seconds: Real) -> String {
    let share = |n: i64| 100.0 * n as Real / count.max(1) as Real;
    let standard = &run.standard;
    let approach = standard.approach.as_ref();
    let mut out = format!(
        "standard setup, constant conditions: {}; tee shot {:.0} m to {}, approach {:.0} m, runs {:.1} m, leaves {:.1} m\n",
        standard.key(),
        standard.tee_total_m,
        standard.tee_surface.name(),
        approach.map_or(0.0, |a| a.from_m),
        approach.map_or(0.0, |a| a.run_m),
        approach.map_or(0.0, |a| a.left_m),
    );
    let none = s.no_round.len() as i64;
    let _ = writeln!(
        out,
        "seeds    {count} asked, {} gave a round, {none} gave none, {seconds:.0} s",
        count - none
    );
    for line in &s.no_round {
        let _ = writeln!(out, "  {line}");
    }
    let _ = writeln!(out, "plans    {}", shares(&s.plans, count));
    let _ = writeln!(out, "tee club {}", shares(&s.tee_clubs, count));
    let _ = writeln!(out, "tee line {}", shares(&s.tee_lines, count));
    let _ = writeln!(out, "approach club {}", shares(&s.approach_clubs, count));
    let _ = writeln!(out, "approach flight {}", shares(&s.flights, count));
    let _ = writeln!(out, "pins     {}", shares(&s.pins, count));
    let _ = writeln!(
        out,
        "tee shot out of play on its chosen line in {:.1}% of seeds",
        share(s.out_of_play)
    );
    let _ = writeln!(out, "approach run {} yd", spread(&s.runs_yd));
    let parts = if s.changed_parts.is_empty() {
        "nothing".to_owned()
    } else {
        shares(&s.changed_parts, count)
    };
    let _ = writeln!(
        out,
        "changed by the weather and the ground, tee and pin held: {:.1}% of seeds ({parts})",
        share(s.by_conditions)
    );
    let _ = writeln!(
        out,
        "changed by the pin and the tee marker, conditions held:  {:.1}% of seeds",
        share(s.by_setup)
    );
    let _ = writeln!(
        out,
        "differs from the standard setup's plan, all together:    {:.1}% of seeds",
        share(s.from_standard)
    );
    let _ = writeln!(
        out,
        "result   the weather and the ground change the plan in {:.1}% of seeds; the approach's run spans {:.1} yd from its 5th to its 95th percentile",
        100.0 * s.changed,
        s.run_spread_yd
    );
    let _ = writeln!(out, "strategy: {}", if s.ok { "ok" } else { "FAILED" });
    out
}

/// Each key with its share of `of`, largest first, then by key.
fn shares(counts: &Counts, of: i64) -> String {
    let mut sorted: Vec<&(String, i64)> = counts.iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    sorted
        .iter()
        .map(|(key, n)| format!("{key} {:.1}%", 100.0 * *n as Real / of.max(1) as Real))
        .collect::<Vec<_>>()
        .join("; ")
}

fn spread(values: &[Real]) -> String {
    if values.is_empty() {
        return "-".into();
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(Real::total_cmp);
    format!(
        "{:.1} / {:.1} / {:.1} / {:.1} / {:.1} (least / 5th / median / 95th / most)",
        sorted[0],
        strategy::percentile(&sorted, 0.05),
        sorted[sorted.len() / 2],
        strategy::percentile(&sorted, 0.95),
        sorted[sorted.len() - 1]
    )
}
