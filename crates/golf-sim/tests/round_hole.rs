//! A hole played in a generated round: its world is the round's at each clock, its strokes mark
//! the round's wear, and its record names the round and replays in it alone.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use golf_sim::{
    action::{Action, StrokeChoice},
    hole::{Hole, InRound},
    records::hole::Refusal,
    setup::HoleSetup,
};
use golf_sim_base::{ClubId, Vec3, corpus, variant::Variant};
use golf_sim_conditions::{
    analysis::value::CourseAnalysis,
    day_file::{Exported, read_case},
    plan::RoundPlan,
};
use golf_sim_course::course::Course;

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

/// The public days of the test course, and its analysis.
fn days() -> (Vec<RoundPlan>, CourseAnalysis) {
    let fixture =
        corpus::read_with_local(&testdata().join("days/exported/fixture.bin"), None).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected cases");
    };
    let (mut plans, mut analysis) = (Vec::new(), None);
    for case in &cases.items {
        let id = case.as_dict().unwrap().get("id").unwrap().as_str().unwrap();
        match read_case(case, id).unwrap().value {
            Exported::Day(plan) => plans.push(*plan),
            Exported::Analysis(value) => analysis = Some(*value),
            Exported::Refused { .. } => {}
        }
    }
    (plans, analysis.unwrap())
}

fn stroke(club: ClubId, from: Vec3, toward: Vec3) -> Action {
    let along = Vec3::new(toward.x - from.x, 0.0, toward.z - from.z).normalized();
    Action::Stroke(StrokeChoice::stock(club, from + along * 100.0).with_aim_direction(along))
}

#[test]
fn a_round_hole_marks_its_wear_and_replays_in_its_round() {
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let (plans, analysis) = days();
    let analysis = Arc::new(analysis);
    let plan = Arc::new(plans[0].clone());
    let setup = HoleSetup::in_round(&course, &plan, 1, "middle");
    let round = InRound::new(plan.clone(), analysis.clone());
    let mut hole = Hole::start_in(course.clone(), setup.clone(), Some(round.clone())).unwrap();
    let marker = plan.tee_position(1, "middle").unwrap();
    let start = hole.ball_lie().unwrap().spot;
    assert_eq!(
        (start.x, start.z),
        (marker.x, marker.z),
        "teed at the day's marker"
    );
    let wind = plan.round().timeline[(plan.round().calendar.tee_time_s / 3600.0) as usize].wind_mps;
    if wind > 1.0 {
        assert_ne!(
            hole.plan().unwrap().aim_off_rad,
            0.0,
            "the caddie plans in the round's wind"
        );
    }
    let pin = plan.pin(1).unwrap().position;
    let divots = round.wear().divots().len();
    let marks = round.wear().ball_marks().len();
    for club in [ClubId::Driver, ClubId::Iron7, ClubId::Iron9] {
        let Some(ball) = hole.ball_lie() else { break };
        hole.act(stroke(club, ball.spot, pin)).unwrap();
    }
    let wear = hole.round().unwrap().wear();
    assert!(
        wear.divots().len() + wear.ball_marks().len() > divots + marks,
        "the strokes leave their marks on the round"
    );
    assert!(
        wear.divots().iter().any(|divot| divot.own)
            || wear.ball_marks().iter().any(|mark| mark.own)
    );

    let bytes = hole.record().to_bytes().unwrap();
    assert!(setup.round.is_some());
    assert_eq!(
        hole.record().setup.round,
        setup.round,
        "the record names its round"
    );
    let replay = Hole::resume_in(course.clone(), &bytes, Some(round.clone())).unwrap();
    assert_eq!(replay.record().to_bytes().unwrap(), bytes);
    assert_eq!(
        replay.round().unwrap().wear().divots().len(),
        wear.divots().len()
    );

    assert!(matches!(
        Hole::resume(course.clone(), &bytes),
        Err(Refusal::Round(_))
    ));
    let other = InRound::new(Arc::new(plans[1].clone()), analysis);
    assert!(matches!(
        Hole::resume_in(course, &bytes, Some(other)),
        Err(Refusal::Round(_))
    ));
}
