//! Holes played in the swing styles, `records/scheme_holes`: each case's record decodes, each
//! stored tape judges again to the stored channels and checkpoints, and each stroke played from
//! its recorded rest with its stored swing comes to the recorded rest.

use golf_sim::hole::Hole;
use golf_sim_base::variant::{Array, Dict, Variant};
use golf_sim_stroke::played::{Played, SchemeSwing};

use super::{
    FixtureRun,
    projection::{Projected, compared, rows},
    read,
};
use crate::reference_records::{ReferenceEntry, decode_hole};

const COURSE: &str = "test-course";

pub(super) fn run(run: &mut FixtureRun, header: &Dict) -> Vec<Projected> {
    rows(header)
        .map(|case| {
            let output = read::dict_at(case, "output")?;
            let Some(Variant::PackedByteArray(bytes)) = output.get("record") else {
                return Err("output.record: expected record bytes".into());
            };
            let record = decode_hole(bytes, COURSE).map_err(|error| error.to_string())?;
            let course = match run.open_course(COURSE, &record.setup.course_revision) {
                Ok(course) => course,
                Err(outcome) => return Ok((Variant::Nil, *outcome)),
            };
            let Some(Variant::Array(recorded)) = output.get("strokes") else {
                return Err("output.strokes: expected an array".into());
            };
            let mut hole = Hole::start(course, record.setup.clone()).map_err(|e| e.to_string())?;
            let mut expected = Vec::new();
            let mut actual = Vec::new();
            for (index, (entry, stroke)) in record.entries.iter().zip(&recorded.items).enumerate() {
                let at = format!("entries[{index}]");
                let ReferenceEntry::Stroke(facts) = entry else {
                    return Err(format!("{at}: expected a stroke").into());
                };
                let Played::Scheme(stored) = &facts.played else {
                    return Err(format!("{at}: expected a scheme stroke").into());
                };
                let again = stored
                    .judge_again()
                    .ok_or_else(|| format!("{at}: the tape does not judge again"))?;
                let again = SchemeSwing::judged(&again, stored.guide);
                let stroke = stroke
                    .as_dict()
                    .ok_or_else(|| format!("output.strokes[{index}]: expected a dictionary"))?;
                let rest = read::field(stroke, "rest")?.clone();
                let step = hole
                    .act_recorded((**facts).clone(), facts.rest)
                    .map_err(|error| format!("{at}: {error}"))?;
                let played = step
                    .stroke
                    .ok_or_else(|| format!("{at}: no stroke result"))?;
                expected.push(row(stored, facts.club_id.name(), rest));
                actual.push(row(
                    &again,
                    facts.club_id.name(),
                    vector3(played.outcome.rest),
                ));
            }
            if expected.len() != recorded.items.len() {
                return Err("output.strokes: one per stroke entry".into());
            }
            Ok(compared((strokes(expected), strokes(actual))))
        })
        .collect()
}

fn strokes(rows: Vec<Variant>) -> Variant {
    Variant::Dict(Dict::new(vec![(
        "strokes".into(),
        Variant::Array(Array::new(rows)),
    )]))
}

/// What a stroke is checked by: its club, its impact, its channels and checkpoints, and its rest.
fn row(swing: &SchemeSwing, club: &str, rest: Variant) -> Variant {
    let kept = &swing.checkpoints;
    Variant::Dict(Dict::new(vec![
        ("club_id".into(), club.into()),
        ("impact_usec".into(), swing.impact_usec.into()),
        (
            "channels".into(),
            Variant::PackedFloat64Array(swing.channels.numbers().to_vec()),
        ),
        (
            "checkpoint_ids".into(),
            Variant::PackedStringArray(kept.iter().map(|cp| cp.id.clone()).collect()),
        ),
        (
            "checkpoint_positions".into(),
            Variant::PackedFloat64Array(kept.iter().map(|cp| cp.position).collect()),
        ),
        (
            "checkpoint_sides".into(),
            Variant::PackedStringArray(kept.iter().map(|cp| cp.side.clone()).collect()),
        ),
        (
            "checkpoint_pure_positions".into(),
            Variant::PackedFloat64Array(kept.iter().map(|cp| cp.pure_position).collect()),
        ),
        ("rest".into(), rest),
    ]))
}

fn vector3(point: golf_sim_base::Vec3) -> Variant {
    Variant::Vector3(golf_sim_base::variant::Components {
        values: [point.x, point.y, point.z],
        width: golf_sim_base::variant::FloatWidth::Single,
    })
}
