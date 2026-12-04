//! `generator/rounds`: each seed's and each custom request's round generated again on the
//! reference's analysis of its course, and held to whether it generates, its error, the checks
//! that failed on the way, its retries and its safe defaults, exactly.
//!
//! A fingerprint hashes every bit of every layer, and golf-sim's maths library moves a weather
//! value in its last place, so golf-sim's fingerprints are its own. The reference records the
//! layers of a sample of rounds and of every round that marks a wet hollow, and those are held
//! to the generator's tolerance field by field: a marked area's centre and outline by ADR 0020's
//! rule.

use golf_sim_base::variant::{Array, Dict, Variant};
use golf_sim_conditions::{generate, request::RoundRequest};
use golf_sim_physics::tunables;

use super::{
    super::{
        FixtureRun, Result,
        console::object,
        projection::{Projected, compared, rows},
    },
    analyses, as_dict, field, repair_shapes, text,
};

pub(in crate::corpus) fn round_runs(run: &mut FixtureRun, header: &Dict) -> Result<Vec<Projected>> {
    let analyses = analyses(&run.companion("generator/analysis")?)?;
    Ok(rows(header)
        .map(|case| {
            let course = as_dict(field(case, "course")?, "course")?;
            let (id, revision) = (text(course, "id")?, text(course, "revision")?);
            let mut analysis = analyses
                .get(&(id.clone(), revision.clone()))
                .ok_or_else(|| format!("generator/analysis has no analysis of {id} at {revision}"))?
                .clone();
            // The reference's analysis, stamped as this build's, so that each round runs on the
            // analysis the reference's ran on.
            analysis.stamps.sim_version = tunables::VERSION.into();
            let course = match run.open_course(&id, &revision) {
                Ok(course) => course,
                Err(outcome) => return Ok((Variant::Nil, *outcome)),
            };
            let mut request = RoundRequest::from_variant(field(case, "request")?, "request")?;
            // The recorded request names the reference's round, whose fingerprint is not
            // golf-sim's.
            request.fingerprint.clear();
            // The request read back, so that a field the port does not read fails.
            let asked = (unnamed(field(case, "request")?)?, request.to_variant());
            let outcome = generate::generate(&course, &analysis, &request);
            let log = Variant::PackedStringArray(outcome.log);
            let error = Variant::String(outcome.error);
            if let Some(recorded) = case.get("error") {
                return Ok(compared((
                    object([
                        ("request", asked.0),
                        ("error", recorded.clone()),
                        ("log", field(case, "log")?.clone()),
                    ]),
                    object([("request", asked.1), ("error", error), ("log", log)]),
                )));
            }
            let mut expected = vec![
                ("request", asked.0),
                ("error", Variant::String(String::new())),
                ("log", field(case, "log")?.clone()),
                ("retries", field(case, "retries")?.clone()),
                ("defaulted", field(case, "defaulted")?.clone()),
            ];
            let mut actual = vec![("request", asked.1), ("error", error), ("log", log)];
            if let Some(plan) = &outcome.plan {
                actual.push(("retries", retries(plan.retries())));
                actual.push((
                    "defaulted",
                    Variant::PackedStringArray(plan.defaulted().to_vec()),
                ));
                if let Some(layers) = case.get("layers") {
                    let (recorded, built) = shaped_days(layers, &plan.layers())?;
                    expected.push(("layers", recorded));
                    actual.push(("layers", built));
                }
            }
            Ok(compared((fields(expected), fields(actual))))
        })
        .collect())
}

fn fields(entries: Vec<(&str, Variant)>) -> Variant {
    Variant::Dict(Dict::new(
        entries
            .into_iter()
            .map(|(key, value)| (Variant::from(key), value))
            .collect(),
    ))
}

/// A recorded request without the fingerprint of the reference's round.
fn unnamed(request: &Variant) -> Result<Variant> {
    let request = as_dict(request, "request")?;
    Ok(Variant::Dict(Dict::new(
        request
            .entries()
            .iter()
            .filter(|(key, _)| key.as_str() != Some("fingerprint"))
            .cloned()
            .collect(),
    )))
}

/// Retries as the reference's snapshot holds them: a dictionary of counts by pass id.
fn retries(retries: &[(String, i64)]) -> Variant {
    Variant::Dict(Dict::new(
        retries
            .iter()
            .map(|(pass, count)| (Variant::String(pass.clone()), Variant::from(*count)))
            .collect(),
    ))
}

/// Both days' layers, with each hour's marked areas replaced by their shapes.
fn shaped_days(expected: &Variant, actual: &Variant) -> Result<(Variant, Variant)> {
    let parts = |day: &Variant, path: &str| -> Result<(Variant, Vec<Variant>)> {
        let day = as_dict(day, path)?;
        let round = day.get("round").cloned().unwrap_or(Variant::Nil);
        match day.get("hours") {
            Some(Variant::Array(hours)) => Ok((round, hours.items.clone())),
            _ => Err(format!("{path}.hours: expected an array").into()),
        }
    };
    let (recorded_round, recorded) = parts(expected, "layers")?;
    let (built_round, built) = parts(actual, "plan")?;
    let mut hours = (Vec::new(), Vec::new());
    for k in 0..recorded.len().max(built.len()) {
        let (e, a) = match (recorded.get(k), built.get(k)) {
            (Some(e), Some(a)) => repair_shapes(e, a),
            (e, a) => (
                e.cloned().unwrap_or(Variant::Nil),
                a.cloned().unwrap_or(Variant::Nil),
            ),
        };
        hours.0.push(e);
        hours.1.push(a);
    }
    let day = |round: Variant, hours: Vec<Variant>| {
        object([
            ("round", round),
            ("hours", Variant::Array(Array::new(hours))),
        ])
    };
    Ok((day(recorded_round, hours.0), day(built_round, hours.1)))
}
