use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use clap::{Args, Subcommand};
use golf_sim::{
    base::Seed,
    conditions::{
        analysis::{builder, value::CourseAnalysis},
        generate::{self, RoundOutcome},
        plan::RoundPlan,
        request::RoundRequest,
    },
    course::course::Course,
    hole::InRound,
    setup::HoleSetup,
};
use serde_json::{Value, json};

use super::Outcome;

#[derive(Subcommand)]
pub enum Command {
    /// Generate one day's conditions.
    Day(DayArgs),
    /// Generate a batch of days.
    Days(DaysArgs),
}

/// A course, and the analysis to generate on.
#[derive(Args)]
pub struct CourseInput {
    /// The course bundle's folder.
    #[arg(long)]
    pub course: PathBuf,
    /// The course's cached analysis bytes. Without it the course is analysed first.
    #[arg(long)]
    pub analysis: Option<PathBuf>,
}

#[derive(Args)]
pub struct DayArgs {
    #[command(flatten)]
    input: CourseInput,
    /// The round's seed.
    #[arg(long, default_value_t = 7)]
    seed: i64,
}

#[derive(Args)]
pub struct DaysArgs {
    #[command(flatten)]
    input: CourseInput,
    /// How many seeds to generate.
    #[arg(long, default_value_t = 100)]
    seeds: i64,
    /// The first seed.
    #[arg(long, default_value_t = 1)]
    from: i64,
}

pub fn run(command: Command) -> Outcome {
    match command {
        Command::Day(args) => {
            let (course, analysis) = open(&args.input)?;
            let outcome = generate::generate(&course, &analysis, &RoundRequest::random(args.seed));
            let mut out = io::stdout().lock();
            serde_json::to_writer_pretty(&mut out, &day_json(args.seed, &outcome)?)?;
            writeln!(out)?;
            Ok(())
        }
        Command::Days(args) => {
            let (course, analysis) = open(&args.input)?;
            let mut out = io::stdout().lock();
            let mut rounds = 0;
            for seed in args.from..args.from + args.seeds {
                let outcome = generate::generate(&course, &analysis, &RoundRequest::random(seed));
                match &outcome.plan {
                    Some(plan) => {
                        rounds += 1;
                        let retries: Vec<String> = plan
                            .retries()
                            .iter()
                            .map(|(pass, count)| format!("{pass}x{count}"))
                            .collect();
                        writeln!(
                            out,
                            "seed {seed}: {} retries [{}] defaults [{}]",
                            &plan.fingerprint()[..16],
                            retries.join(" "),
                            plan.defaulted().join(" ")
                        )?;
                    }
                    None => writeln!(out, "seed {seed}: no round: {}", outcome.error)?,
                }
            }
            writeln!(out, "days: {rounds} rounds of {}", args.seeds)?;
            Ok(())
        }
    }
}

/// Which day a hole is played on: the constant day, or the generated day of a seed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayChoice {
    Constant,
    Seed(i64),
}

/// Parses `constant` or a day's seed.
pub fn day_choice(value: &str) -> Result<DayChoice, String> {
    if value == "constant" {
        return Ok(DayChoice::Constant);
    }
    value
        .parse()
        .map(DayChoice::Seed)
        .map_err(|_| format!("expected 'constant' or a day's seed, not {value:?}"))
}

/// A generated day of `course`, to play holes in.
pub struct PlayedDay {
    plan: Arc<RoundPlan>,
    analysis: Arc<CourseAnalysis>,
}

impl PlayedDay {
    /// Analyses `course` and generates the day of `seed`.
    pub fn generate(course: &Course, seed: i64) -> Result<Self, String> {
        Self::requested(course, &RoundRequest::random(seed))
            .map_err(|error| format!("day {seed} gives no round: {error}"))
    }

    /// Analyses `course` and generates the day `request` asks for.
    pub fn requested(course: &Course, request: &RoundRequest) -> Result<Self, String> {
        let analysis = generate::analyze(course);
        let outcome = generate::generate(course, &analysis, request);
        let plan = outcome.plan.ok_or(outcome.error)?;
        Ok(Self {
            plan: Arc::new(plan),
            analysis: Arc::new(analysis),
        })
    }

    /// Hole `hole` from the middle tee to the day's pin, on the day's ground and in its weather,
    /// played on `seed`.
    pub fn setup(&self, course: &Course, hole: i64, seed: i64) -> HoleSetup {
        let mut setup = HoleSetup::in_round(course, &self.plan, hole, "middle");
        setup.seed = Seed(seed);
        setup
    }

    pub fn round(&self) -> InRound {
        InRound::new(Arc::clone(&self.plan), Arc::clone(&self.analysis))
    }
}

/// Opens the course, and reads its cached analysis or analyses it.
pub fn open(
    input: &CourseInput,
) -> Result<(Arc<Course>, CourseAnalysis), Box<dyn std::error::Error>> {
    let course = Course::open(&input.course)
        .map_err(|error| format!("{}: {error}", input.course.display()))?;
    let analysis = match &input.analysis {
        Some(path) => read_analysis(path, &course)?,
        None => generate::analyze(&course),
    };
    Ok((course, analysis))
}

fn read_analysis(
    path: &Path,
    course: &Course,
) -> Result<CourseAnalysis, Box<dyn std::error::Error>> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    CourseAnalysis::from_bytes(&bytes, &builder::stamps(course))
        .map_err(|refusal| format!("{}: {refusal}", path.display()).into())
}

fn day_json(seed: i64, outcome: &RoundOutcome) -> Result<Value, Box<dyn std::error::Error>> {
    let Some(plan) = &outcome.plan else {
        return Ok(json!({"seed": seed, "error": outcome.error, "log": outcome.log}));
    };
    let retries: serde_json::Map<String, Value> = plan
        .retries()
        .iter()
        .map(|(pass, count)| (pass.clone(), json!(count)))
        .collect();
    Ok(json!({
        "seed": seed,
        "fingerprint": plan.fingerprint(),
        "digest": plan.digest()?,
        "log": outcome.log,
        "retries": retries,
        "defaulted": plan.defaulted(),
    }))
}
