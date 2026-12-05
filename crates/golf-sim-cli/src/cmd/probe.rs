use std::{fs, path::PathBuf};

use clap::{Args, Subcommand};
use golf_sim::{
    physics::tunables::VERSION as SIM_VERSION,
    tools::{bag, probe},
};
use serde_json::{Map, Value, json};

use super::Outcome;

#[derive(Subcommand)]
pub enum Command {
    /// Play the default golfer's stand-in Stock shots on a tilted plane, for routing checks.
    Probe(ProbeArgs),
}

#[derive(Args)]
pub struct ProbeArgs {
    /// A JSON object with the air, an optional hitter, and a cases list, as `golf probe` documents.
    #[arg(long)]
    cases: PathBuf,
}

pub fn run(command: Command) -> Outcome {
    match command {
        Command::Probe(args) => {
            let text = fs::read_to_string(&args.cases)
                .map_err(|error| format!("cannot read {}: {error}", args.cases.display()))?;
            let file: Value = serde_json::from_str(&text)?;
            let spec = spec(&file).ok_or("give --cases a JSON object with a cases list")?;
            let out = json!({
                "tool": "shot_probe.gd",
                "golfsim": SIM_VERSION,
                "driver_mph": bag::DRIVER_MPH,
                "altitude_m": spec.altitude_m,
                "temperature_c": spec.temperature_c,
                "cases": probe::run(&spec).iter().map(case_json).collect::<Vec<_>>(),
            });
            println!("{}", super::printed::tabbed(&out)?);
            Ok(())
        }
    }
}

fn spec(file: &Value) -> Option<probe::Spec> {
    let number = |value: &Value, key: &str| value.get(key).and_then(Value::as_f64);
    let cases = file.get("cases")?.as_array()?;
    let cases = cases
        .iter()
        .map(|case| {
            let mut out =
                probe::Case::new(case.get("id").and_then(Value::as_str).unwrap_or_default());
            out.clubs = case.get("clubs").and_then(Value::as_array).map(|clubs| {
                clubs
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            });
            out.grade_pct = number(case, "grade_pct").unwrap_or(0.0);
            out.cross_pct = number(case, "cross_pct");
            out.wind_mps = number(case, "wind_mps").unwrap_or(0.0);
            out.wind_from_deg = number(case, "wind_from_deg").unwrap_or(0.0);
            out.firmness = number(case, "firmness").unwrap_or(0.5);
            out.moisture = number(case, "moisture").unwrap_or(0.3);
            out.surface = case
                .get("surface")
                .and_then(Value::as_str)
                .map(str::to_owned);
            out.green_speed_m = number(case, "green_speed_m").unwrap_or(0.0);
            out.green_from_yd = number(case, "green_from_yd");
            out.green_firmness = number(case, "green_firmness");
            out.driver_mph = number(case, "driver_mph");
            out.target_yd = number(case, "target_yd");
            out.carry_target_yd = number(case, "carry_target_yd");
            out.roll_pace_m = number(case, "roll_pace_m");
            out
        })
        .collect();
    Some(probe::Spec {
        altitude_m: number(file, "altitude_m").unwrap_or(0.0),
        temperature_c: number(file, "temperature_c").unwrap_or(15.0),
        driver_mph: number(file, "driver_mph"),
        cases,
    })
}

fn case_json(result: &probe::CaseResult) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), json!(result.id));
    match &result.outcome {
        probe::Outcome::Roll {
            roll_pace_m,
            green_speed_m,
            roll_m,
            stops,
        } => {
            out.insert("roll_pace_m".into(), json!(roll_pace_m));
            out.insert("green_speed_m".into(), json!(green_speed_m));
            out.insert("roll_m".into(), json!(roll_m));
            out.insert("stops".into(), json!(stops));
        }
        probe::Outcome::Shots {
            shots,
            length_yd,
            driver_mph,
            target,
            carry_target,
        } => {
            out.insert("shots".into(), shots.iter().map(shot_json).collect());
            out.insert("length_yd".into(), json!(length_yd));
            if let Some(mph) = driver_mph {
                out.insert("driver_mph".into(), json!(mph));
            }
            if let Some((target, margin)) = target {
                out.insert("target_yd".into(), json!(target));
                out.insert("margin_yd".into(), json!(margin));
            }
            if let Some((target, margin)) = carry_target {
                out.insert("carry_target_yd".into(), json!(target));
                out.insert("carry_margin_yd".into(), json!(margin));
            }
        }
    }
    Value::Object(out)
}

fn shot_json(shot: &probe::Shot) -> Value {
    match shot {
        probe::Shot::NoStandIn { club } => json!({"club": club, "error": "no stand-in delivery"}),
        probe::Shot::Played {
            club,
            carry_yd,
            total_yd,
            apex_m,
            side_yd,
            run,
        } => {
            let mut out = Map::new();
            out.insert("club".into(), json!(club.name()));
            out.insert("carry_yd".into(), json!(carry_yd));
            out.insert("total_yd".into(), json!(total_yd));
            out.insert("apex_m".into(), json!(apex_m));
            if let Some(side) = side_yd {
                out.insert("side_yd".into(), json!(side));
            }
            if let Some((run_yd, rest)) = run {
                out.insert("run_yd".into(), json!(run_yd));
                out.insert("rest".into(), json!(rest));
            }
            Value::Object(out)
        }
    }
}
