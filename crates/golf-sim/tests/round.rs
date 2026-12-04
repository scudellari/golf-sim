//! A round of the test course on an exported day: its holes in order, the walk between them, the
//! card under a pick-up cap, and a record that resumes to the same bytes.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use golf_sim::{
    action::{Action, Profile, StrokeChoice, Swing},
    records::{
        hole::{HoleRecord, Refusal},
        round::{Ending, PickUpRule, RoundRecord},
    },
    round::{CLIMB_S_PER_M, Round, Stage, WALK_MPS, hole_seed, walk_to},
};
use golf_sim_base::{ClubId, Vec3, corpus, variant::Variant};
use golf_sim_conditions::{
    analysis::value::CourseAnalysis,
    day_file::{Exported, read_case},
    plan::RoundPlan,
};
use golf_sim_course::course::Course;
use golf_sim_stroke::address::Setting;

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

fn first_day() -> (Arc<RoundPlan>, Arc<CourseAnalysis>) {
    let fixture =
        corpus::read_with_local(&testdata().join("days/exported/fixture.bin"), None).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected cases");
    };
    let (mut plan, mut analysis) = (None, None);
    for case in &cases.items {
        let id = case.as_dict().unwrap().get("id").unwrap().as_str().unwrap();
        match read_case(case, id).unwrap().value {
            Exported::Day(day) if plan.is_none() => plan = Some(*day),
            Exported::Analysis(value) => analysis = Some(*value),
            _ => {}
        }
    }
    (Arc::new(plan.unwrap()), Arc::new(analysis.unwrap()))
}

/// Plays the hole in play to its end with the caddie's plans, and returns how many actions it
/// took.
fn play_hole(round: &mut Round) -> usize {
    for actions in 1..=40 {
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
            return actions;
        }
    }
    panic!("the hole did not end in 40 strokes");
}

fn play_round(
    course: &Arc<Course>,
    plan: &Arc<RoundPlan>,
    analysis: &Arc<CourseAnalysis>,
) -> Round {
    let mut round = Round::start(
        course.clone(),
        plan.clone(),
        analysis.clone(),
        "middle",
        PickUpRule::cap(1),
        HoleRecord::agent_driver("test"),
    )
    .unwrap();
    let holes = course.data().holes.len();
    for k in 0..holes {
        let number = course.data().holes[k].number;
        let setup = round.hole().record().setup.clone();
        assert_eq!(setup.hole, number);
        assert_eq!(setup.seed, hole_seed(plan, number));
        play_hole(&mut round);
        assert_eq!(round.stage(), Stage::Ended);
        let ended_at = round.hole().clock_s();
        let stage = round.leave_hole().unwrap();
        if k + 1 == holes {
            assert_eq!(stage, Stage::Done);
        } else {
            assert_eq!(stage, Stage::Walking);
            let walk = round.walk().unwrap();
            assert!(walk.length_m > 0.0 && walk.time_s > walk.length_m / 1.25 - 1e-9);
            assert_eq!(
                round.hole().record().setup.tee_time_s,
                ended_at + walk.time_s
            );
            round.arrive();
        }
    }
    round
}

#[test]
fn reference_rounds() {
    let fixture = golf_sim_testkit::corpus::FixtureRun::read(
        &testdata().join("records/rounds/fixture.bin"),
        Some("records"),
        &[],
    )
    .unwrap();
    let case_count = fixture.cases().len();
    let report = fixture.check().unwrap();
    assert_eq!(report.checked, case_count, "{report}");
    assert!(
        report.refused.is_empty() && report.skipped.is_empty(),
        "{report}"
    );
    print!("{report}");
}

#[test]
fn a_round_is_played_hole_by_hole_and_resumes_to_the_same_bytes() {
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let (plan, analysis) = first_day();
    let round = play_round(&course, &plan, &analysis);
    let record = round.record().unwrap();
    assert!(record.finished());
    for (hole, course_hole) in record.holes.iter().zip(&course.data().holes) {
        assert_ne!(hole.ending, Ending::Playing);
        assert!(
            hole.strokes >= 1 && hole.strokes <= course_hole.par + 1,
            "{hole:?}"
        );
        assert!(hole.putts <= hole.strokes);
    }
    let (strokes, to_par) = record.totals();
    for hole in &record.holes {
        println!(
            "hole {}: {:?}, {} strokes, {} putts, par {}",
            hole.number, hole.ending, hole.strokes, hole.putts, hole.par
        );
    }
    let par: i64 = course.data().holes.iter().map(|hole| hole.par).sum();
    assert_eq!(strokes - par, to_par);

    let bytes = record.to_bytes().unwrap();
    let resumed = Round::resume(course.clone(), &bytes, plan.clone(), analysis.clone()).unwrap();
    assert_eq!(resumed.stage(), Stage::Done);
    assert_eq!(resumed.record().unwrap().to_bytes().unwrap(), bytes);
    assert_eq!(RoundRecord::from_bytes(&bytes).unwrap(), record);
}

#[test]
fn a_round_resumes_on_the_walk_and_refuses_a_score_it_does_not_replay() {
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let (plan, analysis) = first_day();
    let mut round = Round::start(
        course.clone(),
        plan.clone(),
        analysis.clone(),
        "middle",
        PickUpRule::cap(1),
        HoleRecord::agent_driver("test"),
    )
    .unwrap();
    play_hole(&mut round);
    round.leave_hole().unwrap();
    let walking = round.record().unwrap();
    let resumed = Round::resume(
        course.clone(),
        &walking.to_bytes().unwrap(),
        plan.clone(),
        analysis.clone(),
    )
    .unwrap();
    assert_eq!(resumed.stage(), Stage::Walking);
    assert_eq!(resumed.record().unwrap(), walking);

    let restamped = |key: &str, value: &str| {
        let mut record = walking.clone();
        *record.versions.get_mut(key).unwrap() = value.into();
        Round::resume(
            course.clone(),
            &record.to_bytes().unwrap(),
            plan.clone(),
            analysis.clone(),
        )
    };
    assert!(restamped("commit", "another").is_ok(), "a rebuild resumes");
    let refusal = restamped("physics", "0.0.1").unwrap_err();
    assert!(
        refusal.to_string().contains("needs physics version 0.0.1"),
        "{refusal}"
    );

    let mut other = walking.clone();
    other.generator = "another".into();
    let refusal = Round::resume(
        course.clone(),
        &other.to_bytes().unwrap(),
        plan.clone(),
        analysis.clone(),
    )
    .unwrap_err();
    assert!(
        refusal.to_string().contains("generator version another"),
        "{refusal}"
    );
    let mut early = walking.clone();
    early.holes[0].ending = Ending::Playing;
    let refusal = Round::resume(
        course.clone(),
        &early.to_bytes().unwrap(),
        plan.clone(),
        analysis.clone(),
    )
    .unwrap_err();
    assert!(
        refusal.to_string().contains("in play before a later hole"),
        "{refusal}"
    );
    let refusal = Round::start(
        course.clone(),
        plan.clone(),
        analysis.clone(),
        "middle",
        PickUpRule::cap(0),
        HoleRecord::agent_driver("test"),
    )
    .unwrap_err();
    assert!(
        refusal.to_string().contains("at least one over par"),
        "{refusal}"
    );

    let mut wrong = walking.clone();
    wrong.holes[0].strokes += 1;
    let refusal = Round::resume(
        course.clone(),
        &wrong.to_bytes().unwrap(),
        plan.clone(),
        analysis.clone(),
    )
    .unwrap_err();
    assert!(
        matches!(&refusal, Refusal::Round(why) if why.contains("scores it")),
        "{refusal}"
    );

    let mut late = walking;
    let mut setup_bytes = late.holes[1].record.clone();
    let mut second = HoleRecord::from_bytes(&setup_bytes).unwrap();
    second.setup.tee_time_s += 1.0;
    setup_bytes = second.to_bytes().unwrap();
    late.holes[1].record = setup_bytes;
    let refusal = Round::resume(course, &late.to_bytes().unwrap(), plan, analysis).unwrap_err();
    assert!(
        matches!(&refusal, Refusal::Round(why) if why.contains("round clock")),
        "{refusal}"
    );
}

#[test]
fn a_picked_up_hole_scores_the_cap_and_replays_picked_up() {
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let (plan, analysis) = first_day();
    let start = |rule| {
        Round::start(
            course.clone(),
            plan.clone(),
            analysis.clone(),
            "middle",
            rule,
            HoleRecord::agent_driver("test"),
        )
        .unwrap()
    };
    let mut off = start(PickUpRule::default());
    assert!(!off.pick_up(), "no pick-up with the rule off");
    let mut round = start(PickUpRule::cap(2));
    let plan_now = round.hole().plan().unwrap().clone();
    let mut choice = StrokeChoice::stock(plan_now.club, plan_now.target);
    choice.address = plan_now.address;
    round.act(Action::Stroke(choice)).unwrap();
    assert!(round.pick_up());
    assert_eq!(round.stage(), Stage::Ended);
    let record = round.record().unwrap();
    let par = course.data().holes[0].par;
    assert_eq!(
        (record.holes[0].ending, record.holes[0].strokes),
        (Ending::PickedUp, par + 2)
    );
    let bytes = record.to_bytes().unwrap();
    let resumed = Round::resume(course.clone(), &bytes, plan.clone(), analysis.clone()).unwrap();
    assert_eq!(resumed.stage(), Stage::Ended);
    assert_eq!(resumed.record().unwrap().to_bytes().unwrap(), bytes);
}

#[test]
fn a_ball_at_rest_past_the_cap_is_picked_up_by_itself() {
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let (plan, analysis) = first_day();
    let mut round = Round::start(
        course.clone(),
        plan,
        analysis,
        "middle",
        PickUpRule::cap(1),
        HoleRecord::agent_driver("test"),
    )
    .unwrap();
    let par = course.data().holes[0].par;
    let mut strokes = 0;
    while round.stage() == Stage::Playing {
        let ball = round.hole().ball_lie().unwrap().spot;
        let pin = round.plan().pin(1).unwrap().position;
        let along = Vec3::new(pin.x - ball.x, 0.0, pin.z - ball.z).normalized();
        let mut choice = StrokeChoice::stock(ClubId::Putter, ball + along * 5.0)
            .with_swing(Swing::Skill(Profile::SCRATCH));
        choice.address = choice.address.with_value(Setting::SwingLength, 0.2);
        round.act(Action::Stroke(choice)).unwrap();
        strokes += 1;
        assert!(strokes <= par + 1, "the cap ends the hole");
    }
    let record = round.record().unwrap();
    assert_eq!(strokes, par + 1);
    assert_eq!(
        (record.holes[0].ending, record.holes[0].strokes),
        (Ending::PickedUp, par + 1)
    );
}

#[test]
fn a_baked_walk_is_timed_along_its_path_and_its_climb() {
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let (plan, _) = first_day();
    for index in 1..course.data().holes.len() {
        let to = &course.data().holes[index];
        assert!(!to.walk.is_empty(), "the test course bakes every walk");
        let mut path = to.walk.clone();
        path.push(plan.tee_position(to.number, "middle").unwrap());
        let (mut metres, mut climb) = (0.0, 0.0);
        for pair in path.windows(2) {
            let (dx, dz) = (pair[1].x - pair[0].x, pair[1].z - pair[0].z);
            metres += golf_sim_base::fm::sqrt(dx * dx + dz * dz);
            climb += (pair[1].y - pair[0].y).max(0.0);
        }
        let walk = walk_to(&course, &plan, "middle", index);
        assert!(
            (walk.length_m - metres).abs() < 1e-9,
            "a baked walk is not wound"
        );
        assert!((walk.time_s - (metres / WALK_MPS + climb * CLIMB_S_PER_M)).abs() < 1e-9);
    }
    assert_eq!(walk_to(&course, &plan, "middle", 0).time_s, 0.0);
}
