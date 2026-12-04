use std::sync::Arc;

use golf_sim::{
    action::{Action, Profile, StrokeChoice, Swing},
    records::{
        hole::HoleRecord,
        round::{PickUpRule, RoundRecord},
    },
    round::{Round, Stage},
};
use golf_sim_base::{
    corpus,
    variant::{Dict, Variant},
};
use golf_sim_conditions::{
    analysis::value::CourseAnalysis,
    day_file::{Exported, read_case},
    plan::RoundPlan,
};
use golf_sim_course::course::Course;

use crate::{
    determinism::{Item, fixture_dir},
    items::hole::masked_record_bytes,
};

pub fn items() -> Vec<Item> {
    vec![Item::new("record.played_round", played_round)]
}

/// The first exported day of the test course, with its analysis.
pub fn first_test_course_day() -> (Arc<RoundPlan>, Arc<CourseAnalysis>) {
    let fixture =
        corpus::read_with_local(&fixture_dir().join("../days/exported/fixture.bin"), None).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected day cases");
    };
    let (mut plan, mut analyses) = (None::<RoundPlan>, Vec::new());
    for case in &cases.items {
        let id = case.as_dict().unwrap().get("id").unwrap().as_str().unwrap();
        match read_case(case, id).unwrap().value {
            Exported::Day(day) if plan.is_none() => plan = Some(*day),
            Exported::Analysis(value) => analyses.push(*value),
            _ => {}
        }
    }
    let plan = plan.unwrap();
    let analysis = analyses
        .into_iter()
        .find(|analysis| plan.check_analysis(analysis).is_ok())
        .unwrap();
    (Arc::new(plan), Arc::new(analysis))
}

/// Plays the hole in play to its end, each stroke the caddie's plan with a scratch golfer's
/// hands, and returns how many strokes it took. Panics past `most` strokes.
pub fn play_hole_with_caddie(round: &mut Round, most: usize) -> usize {
    for strokes in 1..=most {
        let plan = round
            .hole()
            .plan()
            .expect("the caddie plans at address")
            .clone();
        let mut choice =
            StrokeChoice::stock(plan.club, plan.target).with_swing(Swing::Skill(Profile::SCRATCH));
        choice.address = plan.address;
        round.act(Action::Stroke(choice)).unwrap();
        if round.stage() != Stage::Playing {
            return strokes;
        }
    }
    panic!("the hole did not end in {most} strokes");
}

/// A whole round of the test course's first exported day under a cap of one over par, played
/// with the caddie's plans.
pub fn caddie_round() -> Round {
    let course = Course::open(&fixture_dir().join("../courses/test-course")).unwrap();
    let (plan, analysis) = first_test_course_day();
    let mut round = Round::start(
        course,
        plan,
        analysis,
        "middle",
        PickUpRule::cap(1),
        HoleRecord::agent_driver("testkit"),
    )
    .unwrap();
    while round.stage() != Stage::Done {
        play_hole_with_caddie(&mut round, 40);
        round.leave_hole().unwrap();
        round.arrive();
    }
    round
}

/// A round record with its build stamps, and those of each hole's record, masked.
pub fn masked_round(mut record: RoundRecord) -> Vec<u8> {
    record.versions = Dict::new(
        record
            .versions
            .entries()
            .iter()
            .map(|(key, value)| match key.as_str() {
                Some("release" | "commit") => (key.clone(), "determinism".into()),
                _ => (key.clone(), value.clone()),
            })
            .collect(),
    );
    for hole in &mut record.holes {
        hole.record = masked_record_bytes(&hole.record);
    }
    record.to_bytes().unwrap()
}

fn played_round() -> Variant {
    Variant::PackedByteArray(masked_round(caddie_round().record().unwrap()))
}
