//! `records/rounds`: rounds the reference's scripted golfer played on exported days.
//!
//! Each case names its day in `days/exported`, beside it. The reference's round record is
//! decoded, and its header must name the case's day, tee set and pick-up rule, and the course's
//! holes in order. Each hole's record is decoded as a reference hole record and played again in
//! the core on the round's day, stroke by stroke from each recorded rest, as `records/holes`
//! plays a hole: its rests and lies must agree with the recording. Each hole must be the round's:
//! its seed, its tee, and its start on the round clock, which is where the core's walk from the
//! last hole brings the golfer. The core then scores each hole again. A case whose course the
//! check cannot open is refused.

use std::{collections::BTreeMap, sync::Arc};

use golf_sim::{
    hole::{Hole, InRound},
    records::{
        hole::Entry,
        round::{Ending, PickUpRule},
    },
    round::{hole_score, hole_seed, tee_on, walk_to},
};
use golf_sim_base::variant::{Array, Dict, Variant};
use golf_sim_conditions::{
    analysis::value::CourseAnalysis,
    day_file::{Exported, read_case},
    plan::RoundPlan,
};
use golf_sim_course::course::Course;

use super::{
    super::{
        FixtureRun, Result,
        console::object,
        projection::{Projected, compared, id, rows},
        read,
    },
    records::{lie_difference, position_difference},
    replay_action,
};
use crate::reference_records::{ReferenceEntry, ReferenceRoundRecord, decode_hole, decode_round};

type AnalysisKey = (String, String, String);

pub(in crate::corpus) fn rounds(run: &mut FixtureRun, header: &Dict) -> Result<Vec<Projected>> {
    let days = run.companion("days/exported")?;
    let days = days
        .as_dict()
        .ok_or("days/exported: expected a fixture dictionary")?;
    let mut plans = BTreeMap::<String, Arc<RoundPlan>>::new();
    let mut analyses = BTreeMap::<AnalysisKey, Arc<CourseAnalysis>>::new();
    for case in rows(days) {
        let Ok(read) = read_case(&Variant::Dict(case.clone()), id(case)) else {
            continue;
        };
        match read.value {
            Exported::Day(plan) => {
                plans.insert(read.id, Arc::new(*plan));
            }
            Exported::Analysis(analysis) => {
                let stamps = &analysis.stamps;
                let key = (
                    stamps.course_revision.clone(),
                    stamps.version.clone(),
                    stamps.sim_version.clone(),
                );
                analyses.insert(key, Arc::new(*analysis));
            }
            Exported::Refused { .. } => {}
        }
    }
    let mut out = Vec::new();
    for case in rows(header) {
        let asked = || -> Result<_> {
            let input = read::dict_at(case, "input").map_err(|e| e.within("input"))?;
            let day = read::dict_at(input, "day").map_err(|e| e.within("input.day"))?;
            let course = read::dict_at(day, "course").map_err(|e| e.within("input.day.course"))?;
            Ok((
                read::text_at(day, "id")?.to_owned(),
                read::text_at(course, "id")?.to_owned(),
                read::text_at(course, "revision")?.to_owned(),
                read::text_at(input, "tee_set")?.to_owned(),
                PickUpRule::from_variant(read::field(input, "pick_up")?, "input.pick_up")?,
            ))
        };
        let (day, course_id, revision, tee_set, pick_up) = match asked() {
            Ok(asked) => asked,
            Err(error) => {
                out.push(Err(error));
                continue;
            }
        };
        let course = match run.open_course(&course_id, &revision) {
            Ok(course) => course,
            Err(outcome) => {
                out.push(Ok((Variant::Nil, *outcome)));
                continue;
            }
        };
        out.push((|| {
            let plan = plans
                .get(&day)
                .ok_or_else(|| format!("days/exported has no readable day {day}"))?;
            let stamps = &plan.identity().stamps;
            let analysis = analyses
                .get(&(
                    stamps.course_revision.clone(),
                    stamps.version.clone(),
                    stamps.sim_version.clone(),
                ))
                .ok_or_else(|| format!("days/exported has no analysis for {day}"))?;
            round(case, &course, plan, analysis, &tee_set, pick_up).map(compared)
        })());
    }
    Ok(out)
}

fn round(
    case: &Dict,
    course: &Arc<Course>,
    plan: &Arc<RoundPlan>,
    analysis: &Arc<CourseAnalysis>,
    tee_set: &str,
    pick_up: PickUpRule,
) -> Result<(Variant, Variant)> {
    let output = read::dict_at(case, "output").map_err(|e| e.within("output"))?;
    let Variant::PackedByteArray(bytes) = read::field(output, "record")? else {
        return Err("output.record: expected the round record's bytes".into());
    };
    let reference = decode_round(bytes)?;
    check_header(&reference, course, plan, tee_set, pick_up)?;
    let mut clock_s = plan.round().calendar.tee_time_s;
    let (mut expected, mut actual) = (Vec::new(), Vec::new());
    let (mut strokes, mut to_par) = (0, 0);
    for (k, entry) in reference.holes.iter().enumerate() {
        let at = format!("holes[{k}]");
        let hole = replay(course, plan, analysis, &reference, k)
            .map_err(|error| format!("{at}: {error}"))?;
        let holed = hole.rules().holed();
        let ending = match entry.ending {
            Ending::Playing => Ending::Playing,
            _ if holed => Ending::Holed,
            _ => Ending::PickedUp,
        };
        let (hole_strokes, putts, penalties) = if ending == Ending::Playing {
            (0, 0, 0)
        } else {
            hole_score(course, &hole, reference.pick_up, ending)
        };
        let par = course.hole(entry.number).map_or(0, |hole| hole.par);
        let card = |ending: Ending, strokes: i64, putts: i64, penalties: i64, par: i64, tee_s| {
            object([
                ("number", entry.number.into()),
                ("ending", (ending as i64).into()),
                ("strokes", strokes.into()),
                ("putts", putts.into()),
                ("penalties", penalties.into()),
                ("par", par.into()),
                ("tee_time_s", Variant::from(tee_s)),
            ])
        };
        let recorded = decode_hole(&entry.record, &course.data().id)?;
        expected.push(card(
            entry.ending,
            entry.strokes,
            entry.putts,
            entry.penalties,
            entry.par,
            recorded.setup.tee_time_s,
        ));
        actual.push(card(ending, hole_strokes, putts, penalties, par, clock_s));
        if ending != Ending::Playing {
            strokes += hole_strokes;
            to_par += hole_strokes - par;
        }
        clock_s = hole.clock_s() + walk_to(course, plan, &reference.tees, k + 1).time_s;
    }
    let card = |strokes: i64, to_par: i64, holes: Vec<Variant>| {
        object([
            ("strokes", strokes.into()),
            ("to_par", to_par.into()),
            ("holes", Variant::Array(Array::new(holes))),
        ])
    };
    Ok((
        card(
            read::integer_at(output, "strokes")?,
            read::integer_at(output, "to_par")?,
            expected,
        ),
        card(strokes, to_par, actual),
    ))
}

fn check_header(
    reference: &ReferenceRoundRecord,
    course: &Course,
    plan: &RoundPlan,
    tee_set: &str,
    pick_up: PickUpRule,
) -> Result<()> {
    let numbers: Vec<_> = course.data().holes.iter().map(|hole| hole.number).collect();
    let problem = if reference.course_revision != course.revision() {
        "course_revision"
    } else if reference.request != plan.request() {
        "request"
    } else if reference.generator != plan.identity().generator_version {
        "generator"
    } else if reference.tees != tee_set {
        "tees"
    } else if reference.pick_up != pick_up {
        "pick_up_rule"
    } else if reference.order != numbers {
        "order"
    } else {
        return Ok(());
    };
    Err(format!("record.{problem}: differs from the case's day, tee set and course").into())
}

/// Plays the reference round's hole `k` again in the core, from its recorded rests, and checks
/// that it is a hole of the round. Returns the core's hole.
fn replay(
    course: &Arc<Course>,
    plan: &Arc<RoundPlan>,
    analysis: &Arc<CourseAnalysis>,
    reference: &ReferenceRoundRecord,
    k: usize,
) -> Result<Hole> {
    let entry = reference.holes.get(k).ok_or("no such hole")?;
    let course_hole = course
        .data()
        .holes
        .get(k)
        .ok_or("the course has no hole there")?;
    let recorded = decode_hole(&entry.record, &course.data().id)?;
    let setup = &recorded.setup;
    if entry.number != course_hole.number || setup.hole != entry.number {
        return Err(format!(
            "hole {} is not the course's hole {}",
            setup.hole, course_hole.number
        )
        .into());
    }
    if setup.tee_id != tee_on(course_hole, &reference.tees) {
        return Err(format!("setup.tee_id {} is not the round's tee", setup.tee_id).into());
    }
    if setup.seed != hole_seed(plan, entry.number) {
        return Err("setup.seed is not the round's seed for the hole".into());
    }
    let mut hole = Hole::start_in(
        course.clone(),
        setup.clone(),
        Some(InRound::new(plan.clone(), analysis.clone())),
    )?;
    for (index, entry) in recorded.entries.iter().enumerate() {
        let at = format!("entries[{index}]");
        match entry {
            ReferenceEntry::Stroke(facts) => {
                let stroke = hole
                    .act_recorded((**facts).clone(), facts.rest)
                    .map_err(|error| format!("{at}: {error}"))?
                    .stroke
                    .ok_or_else(|| format!("{at}: missing stroke result"))?;
                if let Some(difference) =
                    position_difference("rest", facts.rest, stroke.outcome.rest)
                {
                    return Err(format!("{at}.{difference}").into());
                }
                let Some(Entry::Stroke(played)) = hole.record().entries.last() else {
                    return Err(format!("{at}: missing stroke").into());
                };
                if let Some(difference) = lie_difference(facts.lie, played.facts.lie) {
                    return Err(format!("{at}.{difference}").into());
                }
            }
            ReferenceEntry::Decision(_) => {
                hole.act(replay_action(entry.clone())?)
                    .map_err(|error| format!("{at}: {error}"))?;
            }
        }
    }
    Ok(hole)
}
