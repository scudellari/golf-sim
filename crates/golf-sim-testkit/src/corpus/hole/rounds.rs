//! `records/rounds`: rounds the reference's scripted golfer played on exported days.
//!
//! Each case names its day in `days/exported`, beside it. The reference's round record is
//! decoded, and its header must name the case's day, tee set and pick-up rule on the course, and
//! a finished round of the course's holes in order. The core then plays the round itself, from
//! `Round::start` through each hole's end, the walk and the next hole, with the reference's
//! strokes: each from its recorded rest, with the recorded execution and gust time. The
//! comparison holds each hole's seed, tee, start on the round clock, stroke clocks and simulated
//! rests, its ending and its score, and the round's totals. A recorded lie must have the
//! simulated lie's surface and sit. A case whose course the check cannot open is refused.

use std::{collections::BTreeMap, sync::Arc};

use golf_sim::{
    records::{
        hole::{Entry, HoleRecord},
        round::{Ending, PickUpRule, RoundHole},
    },
    round::{Round, Stage},
};
use golf_sim_base::{
    Vec3,
    variant::{Array, Components, Dict, FloatWidth, Variant},
};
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
        projection::{Projected, id, rows},
        read,
    },
    records::lie_difference,
    replay_action,
};
use crate::{
    reference_records::{ReferenceEntry, ReferenceRoundRecord, decode_hole, decode_round},
    tolerance::Departures,
};

type AnalysisKey = (String, String, String);

/// The days and analyses of `days/exported`, beside a fixture of rounds, by day id and by the
/// analysis's stamps.
pub(in crate::corpus) struct ExportedDays {
    plans: BTreeMap<String, Arc<RoundPlan>>,
    analyses: BTreeMap<AnalysisKey, Arc<CourseAnalysis>>,
}

impl ExportedDays {
    pub(in crate::corpus) fn beside(run: &FixtureRun) -> Result<Self> {
        let days = run.companion("days/exported")?;
        let days = days
            .as_dict()
            .ok_or("days/exported: expected a fixture dictionary")?;
        let mut plans = BTreeMap::new();
        let mut analyses = BTreeMap::new();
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
        Ok(Self { plans, analyses })
    }

    /// The plan of the day `day` and the analysis it was generated on.
    pub(in crate::corpus) fn day(
        &self,
        day: &str,
    ) -> Result<(&Arc<RoundPlan>, &Arc<CourseAnalysis>)> {
        let plan = self
            .plans
            .get(day)
            .ok_or_else(|| format!("days/exported has no readable day {day}"))?;
        let stamps = &plan.identity().stamps;
        let analysis = self
            .analyses
            .get(&(
                stamps.course_revision.clone(),
                stamps.version.clone(),
                stamps.sim_version.clone(),
            ))
            .ok_or_else(|| format!("days/exported has no analysis for {day}"))?;
        Ok((plan, analysis))
    }
}

/// What a round case asks for: its day, its course, its tee set and its pick-up rule.
pub(in crate::corpus) struct RoundAsked {
    pub day: String,
    pub course_id: String,
    pub revision: String,
    pub tee_set: String,
    pub pick_up: PickUpRule,
}

impl RoundAsked {
    pub(in crate::corpus) fn read(case: &Dict) -> Result<Self> {
        let input = read::dict_at(case, "input").map_err(|e| e.within("input"))?;
        let day = read::dict_at(input, "day").map_err(|e| e.within("input.day"))?;
        let course = read::dict_at(day, "course").map_err(|e| e.within("input.day.course"))?;
        Ok(Self {
            day: read::text_at(day, "id")?.to_owned(),
            course_id: read::text_at(course, "id")?.to_owned(),
            revision: read::text_at(course, "revision")?.to_owned(),
            tee_set: read::text_at(input, "tee_set")?.to_owned(),
            pick_up: PickUpRule::from_variant(read::field(input, "pick_up")?, "input.pick_up")?,
        })
    }
}

pub(in crate::corpus) fn rounds(run: &mut FixtureRun, header: &Dict) -> Result<Vec<Projected>> {
    let days = ExportedDays::beside(run)?;
    let departures = Departures::load(&run.testdata)?;
    let listed = departures.listed(&run.key)?;
    let mut out = Vec::new();
    for case in rows(header) {
        let asked = match RoundAsked::read(case) {
            Ok(asked) => asked,
            Err(error) => {
                out.push(Err(error));
                continue;
            }
        };
        let course = match run.open_course(&asked.course_id, &asked.revision) {
            Ok(course) => course,
            Err(outcome) => {
                out.push(Ok((Variant::Nil, *outcome)));
                continue;
            }
        };
        out.push((|| {
            let (plan, analysis) = days.day(&asked.day)?;
            let (expected, actual) =
                round(case, &course, plan, analysis, &asked.tee_set, asked.pick_up)?;
            Ok((expected, listed.outcome(id(case), actual)))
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
    let mut round = Round::start(
        course.clone(),
        plan.clone(),
        analysis.clone(),
        &reference.tees,
        reference.pick_up,
        HoleRecord::agent_driver("corpus"),
    )?;
    let (mut expected, mut actual) = (Vec::new(), Vec::new());
    for (k, entry) in reference.holes.iter().enumerate() {
        let at = format!("holes[{k}]");
        let recorded = decode_hole(&entry.record, &course.data().id)?;
        if recorded.setup.round.as_ref().map(|terms| &terms.request) != Some(&plan.request()) {
            return Err(format!("{at}: its record is not a hole of the case's day").into());
        }
        let setup = round.hole().record().setup.clone();
        if recorded.setup.tee_id != setup.tee_id {
            return Err(format!(
                "{at}.tee_id: the record plays {}, and the round plays {}",
                recorded.setup.tee_id, setup.tee_id
            )
            .into());
        }
        let (mut recorded_rests, mut rests) = (Vec::new(), Vec::new());
        let (mut recorded_clocks, mut clocks) = (Vec::new(), Vec::new());
        for (index, step) in recorded.entries.iter().enumerate() {
            let at = format!("{at}.entries[{index}]");
            match step {
                ReferenceEntry::Stroke(facts) => {
                    let stroke = round
                        .act_recorded((**facts).clone(), facts.rest)
                        .map_err(|error| format!("{at}: {error}"))?
                        .stroke
                        .ok_or_else(|| format!("{at}: missing stroke result"))?;
                    let Some(Entry::Stroke(played)) = round.hole().record().entries.last() else {
                        return Err(format!("{at}: missing stroke").into());
                    };
                    if let Some(difference) = lie_difference(facts.lie, played.facts.lie) {
                        return Err(format!("{at}.{difference}").into());
                    }
                    recorded_rests.push(vector(facts.rest));
                    rests.push(vector(stroke.outcome.rest));
                    recorded_clocks.push(facts.clock_s);
                    clocks.push(played.facts.clock_s);
                }
                // A decision is played as recorded. Its ruling is compared only through the
                // strokes and the score after it; no reference round has one yet.
                ReferenceEntry::Decision(_) => {
                    round
                        .act(replay_action(step.clone())?)
                        .map_err(|error| format!("{at}: {error}"))?;
                }
            }
        }
        if entry.ending == Ending::PickedUp && round.stage() == Stage::Playing {
            round.pick_up();
        }
        let played = round
            .record()?
            .holes
            .get(k)
            .cloned()
            .ok_or_else(|| format!("{at}: the round has not begun it"))?;
        let card = |hole: &RoundHole, seed: i64, tee_time_s: f64, rests, clocks| {
            object([
                ("number", hole.number.into()),
                ("seed", seed.into()),
                ("tee_time_s", tee_time_s.into()),
                ("clocks", Variant::PackedFloat64Array(clocks)),
                ("rests", Variant::Array(Array::new(rests))),
                ("ending", (hole.ending as i64).into()),
                ("strokes", hole.strokes.into()),
                ("putts", hole.putts.into()),
                ("penalties", hole.penalties.into()),
                ("par", hole.par.into()),
            ])
        };
        let mine = &recorded.setup;
        expected.push(card(
            entry,
            mine.seed.0,
            mine.tee_time_s,
            recorded_rests,
            recorded_clocks,
        ));
        actual.push(card(&played, setup.seed.0, setup.tee_time_s, rests, clocks));
        if k + 1 < reference.holes.len() {
            round.leave_hole()?;
            round.arrive();
        }
    }
    let (strokes, to_par) = round.record()?.totals();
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

fn vector(point: Vec3) -> Variant {
    Variant::Vector3(Components {
        values: [point.x, point.y, point.z],
        width: FloatWidth::Double,
    })
}

/// The record's header must name the case's day, tee set and pick-up rule, on the course, and the
/// round must be finished, as the reference's oracle records only finished rounds.
fn check_header(
    reference: &ReferenceRoundRecord,
    course: &Course,
    plan: &RoundPlan,
    tee_set: &str,
    pick_up: PickUpRule,
) -> Result<()> {
    let numbers: Vec<_> = course.data().holes.iter().map(|hole| hole.number).collect();
    let finished = reference.holes.len() == numbers.len()
        && reference
            .holes
            .iter()
            .all(|hole| hole.ending != Ending::Playing);
    let problem = if reference.course_id != course.data().id {
        "course_id"
    } else if reference.course_revision != course.revision() {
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
    } else if !finished {
        "holes"
    } else {
        return Ok(());
    };
    Err(format!("record.{problem}: differs from the case's finished round on its day").into())
}
