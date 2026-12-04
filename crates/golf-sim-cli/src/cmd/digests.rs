use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::PathBuf,
};

use clap::{Args, Subcommand};
use golf_sim::{
    base::{
        digest::digest,
        variant::{Array, Variant},
    },
    conditions::{
        analysis::builder,
        generate,
        layers::{Scope, TABLE},
        plan::RoundPlan,
        request::RoundRequest,
    },
};
use serde_json::json;

use super::{
    Outcome,
    day::{CourseInput, open},
};

/// A layer's hash is printed to this many characters.
const SHORT: usize = 8;

#[derive(Subcommand)]
pub enum Command {
    /// Print the digests of seeded rounds.
    Digests(DigestsArgs),
    /// Write the golden rounds.
    Golden(GoldenArgs),
}

/// Prints one line for each generated round: its digest, and a short hash of each of its layers.
/// Two builds give the same lines when they generate the same rounds, and a line that differs
/// names the layers that moved.
#[derive(Args)]
pub struct DigestsArgs {
    #[command(flatten)]
    input: CourseInput,
    /// How many seeds to generate.
    #[arg(long, default_value_t = 40)]
    seeds: i64,
    /// The first seed.
    #[arg(long, default_value_t = 1)]
    from: i64,
}

/// Writes the fingerprints of the golden seeds' rounds, with the course revision and the versions
/// they hold for.
#[derive(Args)]
pub struct GoldenArgs {
    #[command(flatten)]
    input: CourseInput,
    /// The JSON file to write.
    #[arg(long)]
    out: PathBuf,
}

pub fn run(command: Command) -> Outcome {
    match command {
        Command::Digests(args) => {
            let (course, analysis) = open(&args.input)?;
            let mut out = io::stdout().lock();
            writeln!(
                out,
                "course {}, analysis {}, generator {}",
                course.revision().get(..12).unwrap_or(course.revision()),
                &digest(&Variant::PackedByteArray(analysis.to_bytes()?))?[..12],
                generate::GENERATOR_VERSION
            )?;
            let mut rounds = 0;
            for seed in args.from..args.from + args.seeds {
                let outcome = generate::generate(&course, &analysis, &RoundRequest::random(seed));
                let Some(plan) = outcome.plan else {
                    writeln!(out, "seed {seed}: no round: {}", outcome.error)?;
                    continue;
                };
                rounds += 1;
                writeln!(
                    out,
                    "seed {seed}: {} {}",
                    &plan.digest()?[..16],
                    layer_hashes(&plan)?.join(" ")
                )?;
            }
            writeln!(out, "digests: {rounds} rounds")?;
            Ok(())
        }
        Command::Golden(args) => {
            let (course, analysis) = open(&args.input)?;
            let mut fingerprints = BTreeMap::new();
            for seed in generate::GOLDEN_SEEDS {
                let outcome = generate::generate(&course, &analysis, &RoundRequest::random(seed));
                let plan = outcome
                    .plan
                    .ok_or_else(|| format!("seed {seed}: no round: {}", outcome.error))?;
                fingerprints.insert(seed.to_string(), plan.fingerprint().to_owned());
            }
            let golden = json!({
                "note": "Golden rounds of the conditions generator. Write them again with `golf golden` after a change that the generator version records.",
                "course_revision": course.revision(),
                "generator_version": generate::GENERATOR_VERSION,
                "analysis_version": builder::VERSION,
                "fingerprints": fingerprints,
            });
            let mut text = serde_json::to_string_pretty(&golden)?;
            text.push('\n');
            fs::write(&args.out, text)
                .map_err(|error| format!("{}: {error}", args.out.display()))?;
            writeln!(
                io::stdout().lock(),
                "stored {} fingerprints in {}",
                fingerprints.len(),
                args.out.display()
            )?;
            Ok(())
        }
    }
}

/// `id=hash` for each layer: a round layer's value, or an hourly layer's values at every hour.
fn layer_hashes(plan: &RoundPlan) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let layers = plan.layers();
    let dict = layers
        .as_dict()
        .ok_or("the plan's layers are not a dictionary")?;
    let (Some(round), Some(Variant::Array(hours))) = (dict.get("round"), dict.get("hours")) else {
        return Err("the plan's layers have no round or hours".into());
    };
    let round = round
        .as_dict()
        .ok_or("the round layers are not a dictionary")?;
    TABLE
        .iter()
        .map(|(id, scope)| {
            let value = match scope {
                Scope::Round => round.get(id).cloned().unwrap_or(Variant::Nil),
                Scope::Hour => Variant::Array(Array::new(
                    hours
                        .items
                        .iter()
                        .map(|hour| {
                            hour.as_dict()
                                .and_then(|hour| hour.get(id))
                                .cloned()
                                .unwrap_or(Variant::Nil)
                        })
                        .collect(),
                )),
            };
            Ok(format!("{id}={}", &digest(&value)?[..SHORT]))
        })
        .collect()
}
