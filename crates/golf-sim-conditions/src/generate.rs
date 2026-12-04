//! The conditions engine's two entry points: the course analysis, which runs once for a course
//! revision, and round generation, which runs at the start of each round.

use golf_sim_base::variant::{Dict, Variant};
use golf_sim_course::course::Course;
use golf_sim_physics::tunables;

use crate::{
    analysis::{
        builder,
        value::{CourseAnalysis, Stamps},
    },
    engine::{
        checks,
        context::Layers,
        engine::{self, Check, Pass, Usage},
        table,
    },
    layers::{Field, HourLayers, RoundLayers, Scope, TABLE},
    plan::{Identity, RoundPlan},
    request::RoundRequest,
};

/// It changes whenever a request would give another round on an unchanged course.
pub const GENERATOR_VERSION: &str = "0.4.0";

/// What `generate` gives: a plan, or the reason there is none.
#[derive(Debug)]
pub struct RoundOutcome {
    /// The generated round. `None` when `error` is set.
    pub plan: Option<RoundPlan>,
    /// Empty for a round that passed every check. Otherwise it names the request's problem, or the
    /// check that still failed with safe defaults standing in.
    pub error: String,
    /// Each check that failed on the way, in the order the engine met them.
    pub log: Vec<String>,
    /// The layers each pass read and wrote, in the order the passes first ran.
    pub usage: Vec<Usage>,
}

/// Analyses `course`: flow and low spots, wind exposure, landing zones, and green surfaces. It
/// rolls test putts on every authored cup, so run it once for a course revision and keep the
/// result; `CourseAnalysis::to_bytes` is the cached form.
pub fn analyze(course: &Course) -> CourseAnalysis {
    builder::build(course)
}

/// The reference generator's golden seeds.
pub const GOLDEN_SEEDS: [i64; 6] = [1, 2, 3, 4, 5, 6];

/// Generates the conditions of one round. The same request, generator version, course revision,
/// analysis version and physics version give the same round bit for bit. `analysis` must be this
/// build's analysis of `course`. A request that carries a fingerprint, as a record's does, gives
/// the round with that fingerprint or an error.
pub fn generate(
    course: &Course,
    analysis: &CourseAnalysis,
    request: &RoundRequest,
) -> RoundOutcome {
    let mut problems = request.problems(course);
    problems.extend(stamp_problems(&analysis.stamps, course));
    if !problems.is_empty() {
        return RoundOutcome {
            plan: None,
            error: problems.join("; "),
            log: Vec::new(),
            usage: Vec::new(),
        };
    }
    from_tables(course, analysis, request, &table::table(), &checks::table())
}

/// What stops this build from generating on an analysis with these stamps of `course`.
fn stamp_problems(stamps: &Stamps, course: &Course) -> Vec<String> {
    let mut out = Vec::new();
    if stamps.version != builder::VERSION {
        out.push(format!(
            "the analysis has version {}, and this build makes {}",
            stamps.version,
            builder::VERSION
        ));
    }
    if stamps.sim_version != tunables::VERSION {
        out.push(format!(
            "the analysis rolled its test putts on physics version {}, and this build has {}",
            stamps.sim_version,
            tunables::VERSION
        ));
    }
    if stamps.course_revision != course.revision() {
        out.push("the analysis is of another course revision".into());
    }
    out
}

/// Runs a pass table and a check table into an outcome.
fn from_tables(
    course: &Course,
    analysis: &CourseAnalysis,
    request: &RoundRequest,
    passes: &[Pass],
    checks: &[Check],
) -> RoundOutcome {
    // The round keeps its own copy of the request, so a caller that changes its request
    // afterwards changes no round.
    let asked = request.clone();
    let run = engine::run(course, analysis, &asked, passes, checks);
    let mut out = RoundOutcome {
        plan: None,
        error: run.error,
        log: run.log,
        usage: run.usage,
    };
    let Some(layers) = run.layers else {
        return out;
    };
    let identity = Identity {
        generator_version: GENERATOR_VERSION.into(),
        stamps: analysis.stamps.clone(),
    };
    let plan = plan_of(&layers).and_then(|(round, hours)| {
        RoundPlan::new(
            asked.clone(),
            identity,
            run.retries,
            run.defaulted,
            round,
            hours,
        )
        .map_err(|error| error.to_string())
    });
    let plan = match plan {
        Ok(plan) => plan,
        Err(error) => {
            out.error = format!("the generated layers do not make a round: {error}");
            return out;
        }
    };
    if !asked.fingerprint.is_empty() && asked.fingerprint != plan.fingerprint() {
        out.error = format!(
            "this build gives another round for the request than the one it carries (fingerprint \
             {}, and the request has {}): the generator, the course analysis, or the physics is \
             not the one that made it",
            left(plan.fingerprint(), 12),
            left(&asked.fingerprint, 12)
        );
        return out;
    }
    out.plan = Some(plan);
    out
}

/// The round's layers and each hour's, read from the engine's snapshot form.
fn plan_of(layers: &Layers<'_>) -> Result<(RoundLayers, Vec<HourLayers>), String> {
    let missing = |id: &str| format!("no pass wrote layer '{id}'");
    let of_round = TABLE
        .iter()
        .filter(|(_, scope)| *scope == Scope::Round)
        .map(|(id, _)| {
            let value = layers.of_round(id).ok_or_else(|| missing(id))?;
            Ok((Variant::from(*id), value.clone()))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let round = RoundLayers::read(&Variant::Dict(Dict::new(of_round)), "round")
        .map_err(|error| error.to_string())?;
    let hours = (0..=round.calendar.last_hour)
        .map(|hour| {
            let at_hour = TABLE
                .iter()
                .filter(|(_, scope)| *scope == Scope::Hour)
                .map(|(id, _)| {
                    let value = layers.at(id, hour).ok_or_else(|| missing(id))?;
                    Ok((Variant::from(*id), value.clone()))
                })
                .collect::<Result<Vec<_>, String>>()?;
            HourLayers::read(&Variant::Dict(Dict::new(at_hour)), "hours")
                .map_err(|error| error.to_string())
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((round, hours))
}

/// The first `count` characters of `text`, as the engine's `String.left` gives them.
fn left(text: &str, count: usize) -> &str {
    text.char_indices()
        .nth(count)
        .map_or(text, |(at, _)| &text[..at])
}
