//! Runs a pass table into a round and holds it to a check table.
//!
//! The passes run in the table's order, causes before effects. A pass that runs once runs once. A
//! run of hourly passes runs hour by hour from midnight to the last hour the round clock can
//! reach, each hour through the whole run, so an hourly pass can read this hour's layers from the
//! hourly passes above it and its own layer from the hour before. A pass reads copies and its
//! writes are staged, so the round changes only by what a pass's row declares.
//!
//! Then every check runs, the hourly ones on each hour the clock can reach. A failure names the
//! pass that caused it. The engine runs again from the earliest such pass, with that pass's next
//! random stream, through every later pass and every check. After `MAX_RETRIES` streams the
//! pass's safe defaults stand in. A check that still fails then ends the generation with an error.

use golf_sim_base::{Seed, variant::Variant};
use golf_sim_course::course::Course;

use crate::{analysis::value::CourseAnalysis, layers::Scope, request::RoundRequest};

use super::context::{Context, Layers, scope_of};

pub const MAX_RETRIES: i64 = 4;

/// What a pass does: it writes every layer its row declares.
pub type Step = Box<dyn Fn(&mut Context<'_, '_>)>;
/// A check's test: empty when the round passes at the hour, else what is wrong.
pub type Test = Box<dyn Fn(&Layers<'_>, i64) -> String>;
/// The pass a failure of a check is traced to, for a check whose cause depends on the round.
pub type BlameOf = Box<dyn Fn(&Layers<'_>, i64) -> String>;

/// One row of a pass table: a step of round generation with the layers it may read and the
/// layers it writes. The engine lets the step touch nothing else.
pub struct Pass {
    pub id: String,
    /// `Round` for a pass that runs once, `Hour` for one that runs for each hour of the day.
    pub scope: Scope,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub run: Step,
    /// Plain, safe values for every layer in `writes`, for when no try of `run` gives a round
    /// that passes the checks. `None` for a pass that no check blames.
    pub safe: Option<Step>,
}

/// One row of a check table: a rule every generated round must pass, and the pass whose output
/// a failure is traced to.
pub struct Check {
    pub id: String,
    /// "physical consistency", "course sense" or "playability".
    pub family: String,
    /// `Round` for a check of the round as a whole, `Hour` for one that runs on each hour the
    /// round clock can reach.
    pub scope: Scope,
    /// The earliest pass that can cause a failure of this check.
    pub blames: String,
    pub test: Test,
    /// Set for a check whose cause depends on the round. It overrides `blames`.
    pub blame_of: Option<BlameOf>,
}

/// The layers each pass read and wrote, in the order of first use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub pass: String,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
}

/// What one generation gave.
pub struct Run<'a> {
    /// Every layer of the round. `None` when `error` is set.
    pub layers: Option<Layers<'a>>,
    pub error: String,
    /// How many fresh streams each retried pass took, in the order the passes were first retried.
    pub retries: Vec<(String, i64)>,
    /// The passes whose safe defaults stand in.
    pub defaulted: Vec<String>,
    /// Each failed check, in the order the engine met them.
    pub log: Vec<String>,
    /// The layers each pass read and wrote, in the order the passes first ran.
    pub usage: Vec<Usage>,
}

impl Run<'_> {
    fn tried(&self, pass: &str) -> i64 {
        self.retries
            .iter()
            .find_map(|(id, tried)| (id == pass).then_some(*tried))
            .unwrap_or(0)
    }
}

struct Failure {
    check: String,
    blames: String,
    hour: i64,
    message: String,
}

/// What is wrong with a pass table and its checks. Empty when the engine can run them.
pub fn table_problems(passes: &[Pass], checks: &[Check]) -> Vec<String> {
    let mut out = Vec::new();
    let mut writer: Vec<(&str, &str)> = Vec::new();
    let position = |id: &str| passes.iter().rposition(|row| row.id == id);
    let writer_of = |writer: &[(&str, &str)], layer: &str| {
        writer
            .iter()
            .rev()
            .find_map(|(written, by)| (*written == layer).then_some(by.to_string()))
    };
    for (i, row) in passes.iter().enumerate() {
        if passes[..i].iter().any(|earlier| earlier.id == row.id) {
            out.push(format!("pass '{}' is in the table twice", row.id));
        }
        for layer in &row.writes {
            match scope_of(layer) {
                None => out.push(format!("pass '{}' writes unknown layer '{layer}'", row.id)),
                Some(scope) if scope != row.scope => out.push(format!(
                    "pass '{}' writes layer '{layer}', which is not of its scope",
                    row.id
                )),
                Some(_) => {}
            }
            if let Some(earlier) = writer_of(&writer, layer) {
                out.push(format!(
                    "layer '{layer}' has two writers, '{earlier}' and '{}'",
                    row.id
                ));
            }
            writer.push((layer, &row.id));
        }
    }
    let calendar_at = writer_of(&writer, "calendar").and_then(|by| position(&by));
    for (i, row) in passes.iter().enumerate() {
        for layer in &row.reads {
            if scope_of(layer).is_none() {
                out.push(format!("pass '{}' reads unknown layer '{layer}'", row.id));
                continue;
            }
            match writer_of(&writer, layer) {
                None => out.push(format!(
                    "pass '{}' reads layer '{layer}', which no pass writes",
                    row.id
                )),
                Some(by) if position(&by).is_some_and(|at| at >= i) => out.push(format!(
                    "pass '{}' reads layer '{layer}' before pass '{by}' writes it",
                    row.id
                )),
                Some(_) => {}
            }
        }
        if row.scope == Scope::Hour && calendar_at.is_none_or(|at| at >= i) {
            out.push(format!(
                "hourly pass '{}' runs before any pass writes the calendar",
                row.id
            ));
        }
    }
    if calendar_at.is_none() {
        out.push("no pass writes the calendar, which sets the hours the checks run on".into());
    }
    for check in checks {
        match position(&check.blames) {
            None => out.push(format!(
                "check '{}' blames unknown pass '{}'",
                check.id, check.blames
            )),
            Some(at) if passes[at].safe.is_none() => out.push(format!(
                "check '{}' blames pass '{}', which has no safe defaults",
                check.id, check.blames
            )),
            Some(_) => {}
        }
    }
    out
}

/// Runs `passes` into a round of `request` on `course` and holds it to `checks`.
pub fn run<'a>(
    course: &'a Course,
    analysis: &'a CourseAnalysis,
    request: &'a RoundRequest,
    passes: &[Pass],
    checks: &[Check],
) -> Run<'a> {
    let mut out = Run {
        layers: None,
        error: String::new(),
        retries: Vec::new(),
        defaulted: Vec::new(),
        log: Vec::new(),
        usage: Vec::new(),
    };
    let problems = table_problems(passes, checks);
    if !problems.is_empty() {
        out.error = format!("the pass table is wrong: {}", problems.join("; "));
        return out;
    }
    let mut layers = Layers::new(course, analysis, request);
    let mut from = 0;
    loop {
        if let Err(broken) = run_passes(passes, from, &mut layers, &mut out) {
            out.error = broken;
            return out;
        }
        let Some(failure) = first_failure(checks, &layers, passes) else {
            break;
        };
        let at = if failure.hour < 0 {
            String::new()
        } else {
            format!(" at {:02}:00", failure.hour)
        };
        out.log.push(format!(
            "{}{at}: {} (traced to pass '{}')",
            failure.check, failure.message, failure.blames
        ));
        let blamed = passes.iter().rposition(|row| row.id == failure.blames);
        let Some(blamed) = blamed.filter(|at| passes[*at].safe.is_some()) else {
            out.error = format!(
                "check '{}' blames pass '{}', which cannot stand in safe defaults: {}",
                failure.check, failure.blames, failure.message
            );
            return out;
        };
        if out.defaulted.contains(&failure.blames) {
            out.error = format!(
                "check '{}' still fails with the safe defaults of pass '{}': {}",
                failure.check, failure.blames, failure.message
            );
            return out;
        }
        let tried = out.tried(&failure.blames);
        if tried >= MAX_RETRIES {
            out.defaulted.push(failure.blames);
        } else if let Some(entry) = out.retries.iter_mut().find(|(id, _)| *id == failure.blames) {
            entry.1 = tried + 1;
        } else {
            out.retries.push((failure.blames, tried + 1));
        }
        from = blamed;
    }
    out.layers = Some(layers);
    out
}

/// Runs the passes from position `from` to the end. Errs with what a pass did wrong.
fn run_passes(
    passes: &[Pass],
    from: usize,
    layers: &mut Layers<'_>,
    out: &mut Run<'_>,
) -> Result<(), String> {
    let mut i = from;
    while i < passes.len() {
        if passes[i].scope == Scope::Round {
            run_one(&passes[i], layers, out, -1)?;
            i += 1;
            continue;
        }
        let mut end = i;
        while end + 1 < passes.len() && passes[end + 1].scope == Scope::Hour {
            end += 1;
        }
        let last_hour = layers
            .calendar()
            .map(|calendar| calendar.last_hour)
            .ok_or_else(|| {
                format!(
                    "hourly pass '{}' runs without a calendar that the engine can read",
                    passes[i].id
                )
            })?;
        for hour in 0..=last_hour {
            for row in &passes[i..=end] {
                run_one(row, layers, out, hour)?;
            }
        }
        i = end + 1;
    }
    Ok(())
}

/// What one run of a pass staged, and what it did outside its row.
pub struct Staged {
    pub writes: Vec<(String, Variant)>,
    pub violations: Vec<String>,
}

/// Runs one pass on `layers` as the engine runs it at `hour` on the stream of `try_seed`: its
/// safe defaults when `safe` is set. For a check of a pass on the layers it read.
pub fn run_pass(row: &Pass, layers: &Layers<'_>, try_seed: Seed, hour: i64, safe: bool) -> Staged {
    let mut ctx = Context::new(row, layers, try_seed, hour);
    match (&row.safe, safe) {
        (Some(defaults), true) => defaults(&mut ctx),
        (None, true) => ctx
            .violations
            .push(format!("pass '{}' has no safe defaults to run", row.id)),
        (_, false) => (row.run)(&mut ctx),
    }
    Staged {
        writes: ctx.staged,
        violations: ctx.violations,
    }
}

fn run_one(
    row: &Pass,
    layers: &mut Layers<'_>,
    out: &mut Run<'_>,
    hour: i64,
) -> Result<(), String> {
    let mut try_seed = Seed(layers.request.seed).derive(&format!("conditions/{}", row.id));
    let tried = out.tried(&row.id);
    if tried > 0 {
        try_seed = try_seed.derive(&format!("try/{tried}"));
    }
    let (violations, staged, reads, writes) = {
        let mut ctx = Context::new(row, layers, try_seed, hour);
        match &row.safe {
            Some(safe) if out.defaulted.contains(&row.id) => safe(&mut ctx),
            _ => (row.run)(&mut ctx),
        }
        (ctx.violations, ctx.staged, ctx.used_reads, ctx.used_writes)
    };
    let usage = match out.usage.iter().position(|usage| usage.pass == row.id) {
        Some(at) => &mut out.usage[at],
        None => {
            out.usage.push(Usage {
                pass: row.id.clone(),
                ..Usage::default()
            });
            out.usage.last_mut().expect("just pushed")
        }
    };
    for (used, more) in [(&mut usage.reads, reads), (&mut usage.writes, writes)] {
        for layer in more {
            if !used.contains(&layer) {
                used.push(layer);
            }
        }
    }
    if let Some(violation) = violations.into_iter().next() {
        return Err(violation);
    }
    for layer in &row.writes {
        if !staged.iter().any(|(id, _)| id == layer) {
            return Err(format!(
                "pass '{}' did not write layer '{layer}', which its row declares",
                row.id
            ));
        }
    }
    // The pass kept to its row, so what it staged joins the round.
    for (layer, value) in staged {
        layers.store(&layer, row.scope, hour, value)?;
    }
    Ok(())
}

/// The failure whose blamed pass comes first in the table, or `None` when every check passes.
/// Among failures that blame the same pass, it is the first in the check table's order and then
/// by hour.
fn first_failure(checks: &[Check], layers: &Layers<'_>, passes: &[Pass]) -> Option<Failure> {
    let calendar = layers.calendar();
    let position = |id: &str| {
        passes
            .iter()
            .rposition(|row| row.id == id)
            .map_or(-1, |at| at as i64)
    };
    let mut first: Option<Failure> = None;
    for check in checks {
        let hours: Vec<i64> = match (check.scope, &calendar) {
            (Scope::Hour, Some(calendar)) => (calendar.first_hour..=calendar.last_hour).collect(),
            (Scope::Hour, None) => Vec::new(),
            (Scope::Round, _) => vec![-1],
        };
        for hour in hours {
            let message = (check.test)(layers, hour);
            if message.is_empty() {
                continue;
            }
            let blames = match &check.blame_of {
                Some(blame_of) => blame_of(layers, hour),
                None => check.blames.clone(),
            };
            if first
                .as_ref()
                .is_none_or(|first| position(&blames) < position(&first.blames))
            {
                first = Some(Failure {
                    check: check.id.clone(),
                    blames,
                    hour,
                    message,
                });
            }
            // A check with one cause blames the same pass at every hour, so its first failure is
            // enough. A check that names its cause by the hour is read at every failed hour.
            if check.blame_of.is_none() {
                break;
            }
        }
    }
    first
}
