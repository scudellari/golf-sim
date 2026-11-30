use std::path::Path;

use golf_sim::{
    action::{Action, ReliefOption, StrokeChoice, Swing},
    hole::Hole,
    observe::stock_carry_reading,
    setup::{HoleSetup, Mode},
};
use golf_sim_base::{ClubId, Seed, Surface, Vec3};
use golf_sim_conditions::lies::{AddressLie, BallLie, Sit};
use golf_sim_course::course::Course;
use golf_sim_stroke::{address::Address, delivery::DeliveryInput, stroke::StrokeInput};
use golf_sim_testkit::{
    corpus::{FixtureRun, hole::check_last_stroke},
    reference_records::{CADDIE_INFO_REFUSAL, EASY_INFO_REFUSAL},
};

#[test]
fn reference_observation() {
    // The Caddie plays' addresses, refused until the caddie read and yardage chart are ported.
    const CADDIE_VIEWS: usize = 61;
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/hole/observe/fixture.bin");
    let fixture = FixtureRun::read(&path, Some("hole"), &[]).unwrap();
    let case_count = fixture.cases().len();
    let report = fixture.check().unwrap();
    assert_eq!(
        report.checked + report.skipped.len() + report.refused.len(),
        case_count
    );
    let unported = |reason| {
        report
            .refused
            .iter()
            .filter(|refusal| refusal.is_unported() && refusal.reason == reason)
            .count()
    };
    assert_eq!(report.refused.len(), 51 + CADDIE_VIEWS, "{report}");
    assert_eq!(unported(EASY_INFO_REFUSAL), 51, "{report}");
    assert_eq!(unported(CADDIE_INFO_REFUSAL), CADDIE_VIEWS, "{report}");
    assert!(report.skipped.is_empty(), "{report}");
    assert!(report.discrete.is_empty(), "{report}");
    print!("{report}");
}

#[test]
fn stock_carry_reads_nothing_of_the_stance() {
    let spot = Vec3::new(1200.0, 50.0, 1400.0);
    let input = |ball: Surface, feet: Surface| {
        let lie = AddressLie {
            ball: BallLie::on(ball, Sit::Down, spot),
            slope_along_rad: 0.1,
            slope_across_rad: -0.1,
            ball_slope_along_rad: 0.1,
            lead_foot_surface: feet,
            trail_foot_surface: feet,
            club_entry_surface: feet,
        };
        let delivery = DeliveryInput {
            club: ClubId::Hybrid,
            address: Address::stock(ClubId::Hybrid),
            lie,
            attempt_seed: Seed(0),
        };
        StrokeInput::new(delivery, Vec3::new(0.0, 0.0, 1.0))
    };
    for teed in [false, true] {
        let level = stock_carry_reading(input(Surface::Fairway, Surface::Fairway), teed).unwrap();
        for (ball, feet) in [
            (Surface::Bunker, Surface::Bunker),
            (Surface::Fairway, Surface::Bunker),
        ] {
            let reading = stock_carry_reading(input(ball, feet), teed).unwrap();
            assert_eq!(reading, level, "{ball:?} lie, {feet:?} stance, teed {teed}");
        }
    }
}

#[test]
fn requested_mode_changes_the_readings_and_leaves_the_hole_replayable() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let mut setup = HoleSetup::standard(&course, 1, Seed(1));
    setup.settings.info_mode = Mode::Tour;
    let mut hole = Hole::start(course.clone(), setup).unwrap();
    let tee = hole.observe(Mode::Caddie);
    let address = tee.address.unwrap();
    assert!(address.preview.is_some());
    assert!(hole.observe(Mode::Tour).address.unwrap().preview.is_none());
    assert!(tee.last_stroke.is_none());

    let aim = Vec3::new(address.aim[0], address.aim[1], address.aim[2]);
    let choice = StrokeChoice::stock(ClubId::Driver, aim)
        .with_aim_direction(aim)
        .with_swing(Swing::Exact {
            power: 1.0,
            timing_fault: 0.0,
            strike_m: None,
        });
    let step = hole.act(Action::Stroke(choice)).unwrap();
    let bytes = hole.record().to_bytes().unwrap();
    let tour = hole.observe(Mode::Tour);
    let caddie = hole.observe(Mode::Caddie);
    check_last_stroke(tour.last_stroke.as_ref(), step.stroke.as_ref(), "drive").unwrap();
    assert_eq!(caddie.last_stroke, tour.last_stroke);
    assert_eq!(tour.score.strokes, 1);
    assert_eq!(tour.to_flag, caddie.to_flag);
    assert!(tour.relief_offers.is_empty());
    assert!(caddie.relief_offers.iter().any(|offer| {
        offer.option == ReliefOption::StrokeAndDistance && offer.penalty_strokes == 1
    }));
    assert_eq!(hole.record().to_bytes().unwrap(), bytes);
    assert_eq!(
        Hole::resume(course, &bytes).unwrap().observe(Mode::Tour),
        tour
    );
}
