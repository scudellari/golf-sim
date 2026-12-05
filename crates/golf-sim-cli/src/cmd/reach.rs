use std::path::PathBuf;

use clap::{Args, Subcommand};
use golf_sim::{
    base::Real,
    course::course::Course,
    physics::{
        tunables::VERSION as SIM_VERSION,
        values::{EndReason, Zone},
    },
    tools::reach,
};
use serde::Serialize;
use serde_json::{Value, json, ser::PrettyFormatter};

use super::Outcome;

#[derive(Subcommand)]
pub enum Command {
    /// Drive each tee, play on from the middle tee, and test each cup; exits 1 when a cup does
    /// not hold a ball.
    Reach(ReachArgs),
}

#[derive(Args)]
pub struct ReachArgs {
    /// The course bundle's folder.
    #[arg(long)]
    bundle: PathBuf,
    /// Each tee's hitter in mph of driver speed, as tee:mph pairs.
    #[arg(long, value_delimiter = ',')]
    hitters: Vec<String>,
    #[arg(long, default_value_t = 0.5)]
    firmness: Real,
    #[arg(long, default_value_t = 3.4)]
    green_speed: Real,
    /// The hole numbers to probe. Every hole when none is given.
    #[arg(long, value_delimiter = ',')]
    holes: Vec<i64>,
}

pub fn run(command: Command) -> Outcome {
    match command {
        Command::Reach(args) => {
            let course = Course::open(&args.bundle).map_err(|error| {
                format!("cannot read a bundle at {}: {error}", args.bundle.display())
            })?;
            let hitters = args
                .hitters
                .iter()
                .map(|pair| {
                    let (tee, mph) = pair
                        .split_once(':')
                        .ok_or_else(|| format!("--hitters: {pair:?} is not tee:mph"))?;
                    Ok((
                        tee.to_owned(),
                        mph.parse::<Real>()
                            .map_err(|error| format!("--hitters: {pair:?}: {error}"))?,
                    ))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let (hitters, holes) = reach::run(
                &course,
                &hitters,
                args.firmness,
                args.green_speed,
                &args.holes,
            );
            let unheld: i64 = holes.iter().map(reach::HoleReach::cups_not_held).sum();
            let out = json!({
                "tool": "reach_probe.gd",
                "golfsim": SIM_VERSION,
                "course_revision": course.revision(),
                "hitters": hitters.iter().map(|(tee, mph)| (tee.clone(), json!(mph))).collect::<serde_json::Map<_, _>>(),
                "holes": holes.iter().map(hole_json).collect::<Vec<_>>(),
            });
            println!("{}", tabbed(&out)?);
            if unheld > 0 {
                return Err(format!("{unheld} cups do not hold a ball").into());
            }
            Ok(())
        }
    }
}

/// JSON indented with tabs, as the reference tools print it, with each real number written to
/// the 15 significant digits the reference prints.
pub(super) fn tabbed(value: &Value) -> Result<String, Box<dyn std::error::Error>> {
    fn printed(value: &mut Value) {
        match value {
            Value::Number(number) if number.is_f64() => {
                let real = number.as_f64().unwrap_or_default();
                let shown = format!("{real:.14e}").parse().unwrap_or(real);
                *value = json!(shown);
            }
            Value::Array(items) => items.iter_mut().for_each(printed),
            Value::Object(fields) => fields.values_mut().for_each(printed),
            _ => {}
        }
    }
    let mut value = value.clone();
    printed(&mut value);
    let mut bytes = Vec::new();
    let mut serializer =
        serde_json::Serializer::with_formatter(&mut bytes, PrettyFormatter::with_indent(b"\t"));
    value.serialize(&mut serializer)?;
    Ok(String::from_utf8(bytes)?)
}

fn hole_json(hole: &reach::HoleReach) -> Value {
    let tees: Vec<Value> = hole
        .tees
        .iter()
        .map(|tee| {
            let mut out = json!({"tee": tee.tee, "yd": tee.yd, "hitter_mph": tee.hitter_mph});
            if let Some(drive) = &tee.driver {
                out["driver"] = shot_json(drive);
            }
            out
        })
        .collect();
    json!({
        "hole": hole.hole,
        "par": hole.par,
        "tees": tees,
        "middle_tee_plan": hole.middle_tee_plan.iter().map(shot_json).collect::<Vec<_>>(),
        "strokes_to_green": hole.middle_tee_plan.len(),
        "reached_green": hole.reached_green,
        "cups": hole.cups.iter().map(|cup| json!({"cup": cup.cup, "held": cup.held})).collect::<Vec<_>>(),
        "cups_not_held": hole.cups_not_held(),
    })
}

fn shot_json(shot: &reach::ReachShot) -> Value {
    let zone = match shot.zone {
        Zone::InPlay => "IN_PLAY",
        Zone::PenaltyArea => "PENALTY_AREA",
        Zone::OutOfBounds => "OUT_OF_BOUNDS",
    };
    let end = match shot.end {
        EndReason::Rest => "REST",
        EndReason::Holed => "HOLED",
        EndReason::Water => "WATER",
        EndReason::Timeout => "TIMEOUT",
        EndReason::InvalidRelease => "INVALID_RELEASE",
        EndReason::InvalidInput => "INVALID_INPUT",
    };
    json!({
        "club": shot.club.name(),
        "carry_yd": shot.carry_yd,
        "total_yd": shot.total_yd,
        "rest": shot.rest.as_deref().unwrap_or("off the course"),
        "zone": zone,
        "end": end,
        "rest_at": shot.rest_at,
        "carry_m": shot.carry_m,
        "total_m": shot.total_m,
        "rest_m": [shot.rest_m.x, shot.rest_m.y, shot.rest_m.z],
    })
}
