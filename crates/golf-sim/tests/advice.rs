use std::path::Path;

use golf_sim::{
    action::{StrokeChoice, Swing},
    hole::Hole,
    setup::{HoleSetup, Mode},
};
use golf_sim_base::{ClubId, Seed, Vec3, variant::Variant};
use golf_sim_course::course::Course;
use golf_sim_stroke::{address::Setting, plan::ShotPlan};
use golf_sim_testkit::corpus::FixtureRun;

#[test]
fn preview_uses_the_address_and_target() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let setup = HoleSetup::standard(&course, 1, Seed(1));
    let hole = Hole::start(course, setup).unwrap();
    let ball = hole.ball_lie().unwrap();
    let record = hole.record().to_bytes().unwrap();
    let target = ball.spot + Vec3::new(40.0, 0.0, -30.0);
    let choice = StrokeChoice::stock(ClubId::Iron7, target);
    let preview = hole.preview(&choice).unwrap();
    assert!(preview.carry_m.is_finite());
    assert_eq!(preview.target_distance_m, 50.0);

    let mut choice = choice.with_swing(Swing::Exact {
        power: 0.4,
        timing_fault: 0.7,
        strike_m: None,
    });
    let same_preview = hole.preview(&choice).unwrap();
    assert_eq!(preview.carry_m, same_preview.carry_m);
    assert_eq!(preview.carry_to_target_m, same_preview.carry_to_target_m);

    choice.address = choice.address.with_value(Setting::SwingLength, 0.6);
    let shorter = hole.preview(&choice).unwrap();
    assert!(shorter.carry_m < preview.carry_m);
    assert!(shorter.has_hint);
    assert_eq!(hole.ball_lie(), Some(ball));
    assert_eq!(hole.record().to_bytes().unwrap(), record);
}

#[test]
fn reference_advice_and_actions() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/hole/advice/fixture.bin");
    let fixture = FixtureRun::read(&path, Some("hole"), &[]).unwrap();
    // The plays at every information level are recorded, so the check compares the caddie's plans.
    for level in ["/easy/", "/caddie/", "/tour/"] {
        assert!(
            fixture.cases().any(|case| case
                .get("id")
                .and_then(Variant::as_str)
                .is_some_and(|id| id.contains(level))),
            "{level}"
        );
    }
    let case_count = fixture.cases().len();
    let report = fixture.check().unwrap();
    assert_eq!(report.checked, case_count, "{report}");
    assert!(report.refused.is_empty(), "{report}");
    assert!(report.skipped.is_empty(), "{report}");
    assert!(report.discrete.is_empty(), "{report}");
    print!("{report}");
}

#[test]
fn the_caddie_levels_take_up_a_plan_on_arrival_and_to_a_picked_point() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    for mode in [Mode::Easy, Mode::Caddie, Mode::Tour] {
        let mut setup = HoleSetup::standard(&course, 1, Seed(1));
        setup.settings.info_mode = mode;
        let mut hole = Hole::start(course.clone(), setup).unwrap();
        let ball = hole.ball_lie().unwrap();
        let advice = hole.advice().unwrap();
        if mode == Mode::Tour {
            assert!(hole.plan().is_none());
            assert_eq!(advice.club, ClubId::Driver);
            assert!(
                hole.plan_to(ball.spot + Vec3::new(0.0, 0.0, -80.0))
                    .is_none()
            );
            continue;
        }
        let plan = hole.plan().unwrap().clone();
        assert_eq!(advice.club, plan.club, "{mode:?}");
        let cup = hole.observe(mode).cup;
        let to_cup = Vec3::new(cup[0] - ball.spot.x, 0.0, cup[2] - ball.spot.z).length();
        assert!((plan.target_m - to_cup).abs() < 1e-9, "{mode:?}");

        let record = hole.record().to_bytes().unwrap();
        let point = ball.spot + advice.first_aim * 80.0;
        let short = hole.plan_to(point).unwrap().clone();
        assert!((short.target_m - 80.0).abs() < 1e-9, "{mode:?}");
        assert_ne!(short.club, plan.club, "{mode:?}");
        assert_eq!(hole.advice().unwrap().club, short.club, "{mode:?}");
        assert_eq!(hole.record().to_bytes().unwrap(), record, "{mode:?}");

        let drive = StrokeChoice::stock(plan.club, point)
            .with_aim_direction(advice.first_aim)
            .with_swing(Swing::Exact {
                power: 1.0,
                timing_fault: 0.0,
                strike_m: None,
            });
        hole.act(golf_sim::action::Action::Stroke(drive)).unwrap();
        let next = hole.plan().unwrap();
        let rest = hole.ball_lie().unwrap().spot;
        let from_rest = Vec3::new(cup[0] - rest.x, 0.0, cup[2] - rest.z).length();
        assert!((next.target_m - from_rest).abs() < 1e-9, "{mode:?}");
    }
}

#[test]
fn a_picked_point_is_previewed_and_read_along_the_line_to_it() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    for mode in [Mode::Easy, Mode::Caddie] {
        let mut setup = HoleSetup::standard(&course, 1, Seed(1));
        setup.settings.info_mode = mode;
        let mut hole = Hole::start(course.clone(), setup).unwrap();
        let ball = hole.ball_lie().unwrap().spot;
        let aim = hole.advice().unwrap().first_aim;
        let side = Vec3::new(-aim.z, 0.0, aim.x);
        let point = ball + aim * 120.0 + side * 30.0;
        assert!(hole.plan_to(ball + aim * 0.2).is_none(), "{mode:?}");
        hole.plan_to(point).unwrap();
        let address = hole.observe(mode).address.unwrap();
        let to_point = Vec3::new(point.x - ball.x, 0.0, point.z - ball.z);
        let along = Vec3::new(address.aim[0], 0.0, address.aim[2]);
        // The golfer aims off the line to the point by the plan's turn for the crosswind.
        let turn = hole.plan().unwrap().aim_off_rad;
        let aimed = to_point
            .normalized()
            .rotated(Vec3::new(0.0, 1.0, 0.0), turn);
        assert!((along - aimed).length() < 1e-12, "{mode:?}");
        let preview = address.preview.unwrap();
        let carry = preview.carry_to_target_m.unwrap();
        if mode == Mode::Easy {
            // Easy's carry runs to the picked point's height, so it is the carry to the point.
            assert_eq!(preview.nominal_carry.unwrap().exact_m, carry, "{mode:?}");
        } else {
            assert!(preview.nominal_carry.is_none(), "{mode:?}");
        }
    }
}

/// What the golfer holds for the stroke that leaves the course.
#[derive(Clone, Copy)]
enum Held {
    StockHybrid,
    PlanClubShorter,
    Plan,
}

/// Plays the first stroke of hole 1 at Easy far left out of bounds with `held`, and returns the
/// hole at the stroke played again and the plan made on the tee.
fn played_again(held: Held) -> (Hole, ShotPlan) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let mut setup = HoleSetup::standard(&course, 1, Seed(1));
    setup.settings.info_mode = Mode::Easy;
    let mut hole = Hole::start(course, setup).unwrap();
    let tee = hole.ball_lie().unwrap().spot;
    let plan = hole.plan().unwrap().clone();
    assert_eq!(hole.held_plan(), Some(&plan));
    let advice = hole.advice().unwrap();
    let left = Vec3::new(advice.first_aim.z, 0.0, -advice.first_aim.x);
    let wild = match held {
        Held::StockHybrid => StrokeChoice::stock(ClubId::Hybrid, tee),
        Held::PlanClubShorter => {
            let mut choice = StrokeChoice::stock(plan.club, tee);
            choice.address = plan.address.clone();
            choice.address.swing_length -= Setting::SwingLength.step_size();
            choice
        }
        Held::Plan => {
            let mut choice = StrokeChoice::stock(plan.club, tee);
            choice.address = plan.address.clone();
            choice
        }
    };
    // A drive struck far left leaves the course, and the stroke is played again from the tee.
    let wild = wild.with_aim_direction(left).with_swing(Swing::Exact {
        power: 1.0,
        timing_fault: 0.0,
        strike_m: None,
    });
    hole.act(golf_sim::action::Action::Stroke(wild)).unwrap();
    for _ in 0..4 {
        if hole.prompt().kind == golf_sim_base::PromptKind::Play {
            break;
        }
        let action = hole.legal().into_iter().next().unwrap();
        hole.act(action).unwrap();
    }
    assert!(hole.prompt().from_last_spot(), "{:?}", hole.prompt().kind);
    assert_eq!(hole.ball_lie().unwrap().spot, tee);
    (hole, plan)
}

#[test]
fn a_stroke_played_again_holds_its_club_and_keeps_the_plan_made_there() {
    let (hole, plan) = played_again(Held::StockHybrid);
    assert_ne!(plan.club, ClubId::Hybrid);
    assert_eq!(hole.advice().unwrap().club, ClubId::Hybrid);
    assert_eq!(hole.plan(), Some(&plan));
    // The golfer holds the hybrid he played, not the plan's club, so no swing on its mark plays it.
    assert_eq!(hole.held_plan(), None);

    // The plan's club with a shorter swing than the plan's mark is not the plan either.
    let (hole, plan) = played_again(Held::PlanClubShorter);
    assert_eq!(hole.advice().unwrap().club, plan.club);
    assert_eq!(hole.held_plan(), None);

    let (hole, plan) = played_again(Held::Plan);
    assert_eq!(hole.advice().unwrap().club, plan.club);
    assert_eq!(hole.held_plan(), Some(&plan));
}
