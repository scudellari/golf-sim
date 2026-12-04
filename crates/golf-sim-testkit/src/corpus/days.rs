//! `days/exported`: days the reference generated, with the course analysis they were made on.
//!
//! Every case is read with the day file reader. An analysis is encoded again, and its wind shares
//! and most wind share worked out again from the decoded value. A day is read as a round plan,
//! which refuses one whose layers or identity do not give the fingerprint and digest it names, so
//! such a day fails as a read error. On the day's course and analysis its forecast, summary,
//! greens report and request problems are worked out again. A refused request is held to the
//! problem the reference gave. A day whose course the check cannot open is refused, as other
//! layers refuse a case on a missing course.

use std::collections::BTreeMap;

use golf_sim_base::{
    Real, Vec3,
    variant::{Array, Components, Dict, Variant},
};
use golf_sim_conditions::{
    analysis::value::{CourseAnalysis, Stamps},
    day_file::{Exported, read_case},
    layers::Field,
    plan::{PinNote, RoundPlan, pin_sheet},
};
use golf_sim_course::course::Course;

use super::{
    FixtureRun, Result,
    console::object,
    projection::{Projected, compared, rows},
};

/// How far apart a pin's distances to the two sides of its green may be for the pin to lie on
/// the centre line. Each distance is held to 1 mm in the tolerance table, and their difference
/// errs by at most twice the measured 0.2 mm, so 1 mm covers it.
const CENTRE_LINE_M: Real = 1e-3;

/// The stamps an analysis is found by: those a day names.
type AnalysisKey = (String, String, String);

fn key_of(stamps: &Stamps) -> AnalysisKey {
    (
        stamps.course_revision.clone(),
        stamps.version.clone(),
        stamps.sim_version.clone(),
    )
}

pub(super) fn exported(run: &mut FixtureRun, header: &Dict) -> Result<Vec<Projected>> {
    let read: Vec<_> = rows(header)
        .map(|case| {
            let id = case.get("id").and_then(Variant::as_str).unwrap_or("case");
            read_case(&Variant::Dict(case.clone()), id)
        })
        .collect();
    let analyses: BTreeMap<AnalysisKey, CourseAnalysis> = read
        .iter()
        .filter_map(|read| match read.as_ref().map(|read| &read.value) {
            Ok(Exported::Analysis(analysis)) => {
                Some((key_of(&analysis.stamps), analysis.as_ref().clone()))
            }
            _ => None,
        })
        .collect();
    Ok(rows(header)
        .zip(read)
        .map(|(case, read)| {
            let read = read?;
            match &read.value {
                Exported::Analysis(analysis) => Ok(compared(analysis_pair(case, analysis)?)),
                _ => match run.open_course(&read.course.id, &read.course.revision) {
                    Ok(course) => day(case, &read.value, &course, &analyses).map(compared),
                    Err(outcome) => Ok((Variant::Nil, *outcome)),
                },
            }
        })
        .collect())
}

fn float(value: Option<&Variant>, path: &str) -> Result<Real> {
    match value {
        Some(Variant::Float(value)) => Ok(value.value()),
        _ => Err(format!("{path}: expected a float").into()),
    }
}

fn analysis_pair(case: &Dict, value: &CourseAnalysis) -> Result<(Variant, Variant)> {
    let Some(Variant::PackedByteArray(bytes)) = case.get("bytes") else {
        return Err("bytes: expected the analysis bytes".into());
    };
    let Some(Variant::Array(samples)) = case.get("wind_shares") else {
        return Err("wind_shares: expected an array".into());
    };
    let mut expected_shares = Vec::new();
    let mut shares = Vec::new();
    for (i, sample) in samples.items.iter().enumerate() {
        let sample = sample
            .as_dict()
            .ok_or_else(|| format!("wind_shares[{i}]: expected a dictionary"))?;
        let Some(Variant::Vector3(Components {
            values: [x, y, z], ..
        })) = sample.get("position")
        else {
            return Err(format!("wind_shares[{i}].position: expected a Vector3").into());
        };
        let from_rad = float(
            sample.get("from_rad"),
            &format!("wind_shares[{i}].from_rad"),
        )?;
        expected_shares.push(Variant::from(float(
            sample.get("share"),
            &format!("wind_shares[{i}].share"),
        )?));
        shares.push(Variant::from(
            value.wind_share(Vec3::new(*x, *y, *z), from_rad),
        ));
    }
    let output = |bytes: Vec<u8>, most: Real, shares: Vec<Variant>| {
        object([
            ("bytes", Variant::PackedByteArray(bytes)),
            ("most_wind_share", most.into()),
            ("wind_shares", Variant::Array(Array::new(shares))),
        ])
    };
    Ok((
        output(
            bytes.clone(),
            float(case.get("most_wind_share"), "most_wind_share")?,
            expected_shares,
        ),
        output(value.to_bytes()?, value.most_wind_share(), shares),
    ))
}

fn day(
    case: &Dict,
    value: &Exported,
    course: &Course,
    analyses: &BTreeMap<AnalysisKey, CourseAnalysis>,
) -> Result<(Variant, Variant)> {
    let plan = match value {
        Exported::Refused { request, error } => {
            return Ok((
                object([("error", error.as_str().into())]),
                object([("error", request.problems(course).join("; ").as_str().into())]),
            ));
        }
        Exported::Day(plan) => plan,
        Exported::Analysis(_) => return Err("expected a day".into()),
    };
    let stamps = &plan.identity().stamps;
    let analysis = analyses.get(&key_of(stamps)).ok_or_else(|| {
        format!(
            "no readable analysis case for course revision {} at analysis {} and physics {}",
            stamps.course_revision, stamps.version, stamps.sim_version
        )
    })?;
    let info = case
        .get("info")
        .and_then(Variant::as_dict)
        .ok_or("info: expected a dictionary")?;
    let reference = |key: &str| info.get(key).cloned().unwrap_or(Variant::Nil);
    let mut report = plan
        .greens_report(course, analysis)
        .map_err(|refusal| refusal.to_string())?;
    let greens_report = reference("greens_report");
    take_centre_line_sides(&mut report.pins, &greens_report, course, plan);
    let stored = |key: &str| case.get(key).cloned().unwrap_or(Variant::Nil);
    Ok((
        object([
            ("fingerprint", stored("fingerprint")),
            ("digest", stored("digest")),
            ("problems", "".into()),
            ("forecast", reference("forecast")),
            ("summary", reference("summary")),
            ("greens_report", greens_report),
        ]),
        object([
            ("fingerprint", plan.fingerprint().into()),
            ("digest", plan.digest()?.as_str().into()),
            (
                "problems",
                plan.request().problems(course).join("; ").as_str().into(),
            ),
            ("forecast", plan.forecast().write()),
            ("summary", plan.summary()?.write()),
            ("greens_report", report.write()),
        ]),
    ))
}

/// Takes the reference's side for a pin on its green's centre line. The reference measures the
/// pin sheet in single precision, so either side is its answer there.
fn take_centre_line_sides(
    notes: &mut [PinNote],
    reference: &Variant,
    course: &Course,
    plan: &RoundPlan,
) {
    let Some(Variant::Array(pins)) = reference.as_dict().and_then(|report| report.get("pins"))
    else {
        return;
    };
    for pin in &pins.items {
        let Some(pin) = pin.as_dict() else {
            continue;
        };
        let (Some(Variant::Int(hole)), Some(side)) =
            (pin.get("hole"), pin.get("side").and_then(Variant::as_str))
        else {
            continue;
        };
        let hole = hole.value();
        let (Some(note), Some(course_hole), Some(layer)) = (
            notes.iter_mut().find(|note| note.hole == hole),
            course.data().holes.iter().find(|h| h.number == hole),
            plan.pin(hole),
        ) else {
            continue;
        };
        let sheet = pin_sheet(course_hole, layer);
        if note.side != side && (sheet.from_left_m - sheet.from_right_m).abs() <= CENTRE_LINE_M {
            note.side = side.into();
        }
    }
}
