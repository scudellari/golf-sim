use golf_sim_base::{Vec3, corpus, local_data, variant::Variant};
use golf_sim_conditions::{
    analysis::value::CourseAnalysis,
    day_file::{Exported, read_case},
    grounds::CourseGround,
    layers::{Doubles, Gusts, Singles},
    moment::{DayError, RoundDay},
    plan::RoundPlan,
    world::World,
};
use golf_sim_course::course::Course;
use golf_sim_physics::samplers::AirSampler;
use golf_sim_testkit::corpus::FixtureRun;

#[test]
fn matches_the_round_worlds() {
    let path = local_data::workspace_testdata().join("world/round/fixture.bin");
    let fixture = FixtureRun::read(&path, None, &[]).unwrap();
    let case_count = fixture.cases().len();
    let report = fixture.check().unwrap();
    print!("{report}");
    assert_eq!(report.checked, case_count, "{report}");
    assert!(report.refused.is_empty() && report.skipped.is_empty());
}

/// The first public day of the test course, with its analysis and course.
fn test_course_day() -> (RoundPlan, CourseAnalysis, std::sync::Arc<Course>) {
    let path = local_data::workspace_testdata().join("days/exported/fixture.bin");
    let fixture = corpus::read_with_local(&path, None).unwrap();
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
    let course =
        Course::open(&local_data::workspace_testdata().join("courses/test-course")).unwrap();
    (plan.unwrap(), analysis.unwrap(), course)
}

#[test]
fn a_day_refuses_an_analysis_or_layers_that_do_not_fit_its_course() {
    let (plan, analysis, course) = test_course_day();
    let ground = CourseGround::new(&course, 0.5, 0.3, 0.0);
    assert!(RoundDay::new(&plan, &ground, &analysis).is_ok());

    let mut other = analysis.clone();
    other.stamps.version = "another".into();
    assert!(matches!(
        RoundDay::new(&plan, &ground, &other),
        Err(DayError::Refused(_))
    ));

    let mut short = analysis.clone();
    short.areas.pop();
    assert!(matches!(
        RoundDay::new(&plan, &ground, &short),
        Err(DayError::Shape {
            layer: "analysis.areas",
            ..
        })
    ));
}

#[test]
fn past_the_last_hour_the_gusts_play_the_last_hour_backward() {
    let (plan, analysis, course) = test_course_day();
    let ground = CourseGround::new(&course, 0.5, 0.3, 0.0);
    let day = RoundDay::new(&plan, &ground, &analysis).unwrap();
    let end_s = plan.round().calendar.last_hour as f64 * 3600.0;
    let world = World::at(&day, 1, end_s, None);
    let air = world.air_at_impact(0.0);
    let spot = Vec3::new(0.0, 12.0, 0.0);
    let mut blowing = 0;
    for offset_s in [7.5, 600.0, 1200.0, 2400.0, 3599.0] {
        let before = air.sample_air(end_s - offset_s, spot);
        let after = air.sample_air(end_s + offset_s, spot);
        let again = air.sample_air(end_s + 2.0 * 3600.0 - offset_s, spot);
        assert_eq!(after.gust_mps, before.gust_mps, "{offset_s} s past the end");
        assert_eq!(
            again.gust_mps, before.gust_mps,
            "{offset_s} s into the replay"
        );
        assert_eq!(after.mean_wind_mps, before.mean_wind_mps);
        blowing += usize::from(before.gust_mps != Vec3::ZERO);
    }
    assert!(blowing > 0, "no gust blows near the last hour");
}

#[test]
fn a_round_world_serves_its_pin_legal_areas_and_calm_mean_air() {
    let (plan, analysis, course) = test_course_day();
    let ground = CourseGround::new(&course, 0.5, 0.3, 0.0);
    let day = RoundDay::new(&plan, &ground, &analysis).unwrap();
    let clock_s = plan.round().calendar.tee_time_s;
    let world = World::at(&day, 2, clock_s, None);
    assert_eq!(world.cup_position(), Some(plan.pin(2).unwrap().position));
    assert!(world.legal().is_some());
    let moment = world.moment().unwrap();
    assert_eq!((moment.hole(), moment.clock_s()), (2, clock_s));
    // The mean air of a round varies by place and height, as the air a stroke meets does.
    let wind = |spot| {
        world
            .air_at_impact(0.0)
            .sample_air(clock_s, spot)
            .mean_wind_mps
    };
    let [x0, z0, width, depth] = analysis.areas[0].span;
    let (low, high) = (0..64)
        .map(|i| {
            let (x, z) = (
                x0 + width * (i % 8) as f64 / 8.0,
                z0 + depth * (i / 8) as f64 / 8.0,
            );
            (Vec3::new(x, 2.0, z), Vec3::new(x, 60.0, z))
        })
        .find(|&(low, high)| wind(low) != wind(high))
        .expect("a sheltered spot on the first tile");
    for time_s in [clock_s, clock_s + 30.0, clock_s + 5000.0] {
        for spot in [low, high] {
            let mean = world.air_mean(low).sample_air(time_s, spot);
            assert_eq!(mean.gust_mps, Vec3::ZERO);
            assert_eq!(
                mean.mean_wind_mps,
                world
                    .air_at_impact(0.0)
                    .sample_air(time_s, spot)
                    .mean_wind_mps,
                "the mean weather is held at the world's clock"
            );
        }
    }
}

/// The first test day with these gusts in place of its own.
fn with_gusts(plan: &RoundPlan, gusts: Gusts) -> RoundPlan {
    let mut round = plan.round().clone();
    round.gusts = gusts;
    RoundPlan::new(
        plan.request(),
        plan.identity().clone(),
        plan.retries().to_vec(),
        plan.defaulted().to_vec(),
        round,
        plan.hours().to_vec(),
    )
    .unwrap()
}

#[test]
fn overlapping_gusts_never_blow_harder_than_the_strongest() {
    let (plan, analysis, course) = test_course_day();
    let ground = CourseGround::new(&course, 0.5, 0.3, 0.0);
    let start_s = plan.round().calendar.tee_time_s + 600.0;
    let gusts = |starts: Vec<f64>| Gusts {
        length_s: Singles(vec![20.0; starts.len()]),
        strength: Singles(vec![0.6; starts.len()]),
        veer_rad: Singles(vec![0.0; starts.len()]),
        start_s: Doubles(starts),
    };
    let one = with_gusts(&plan, gusts(vec![start_s]));
    let two = with_gusts(&plan, gusts(vec![start_s, start_s + 2.0]));
    let at_s = start_s + 11.0;
    let spot = Vec3::new(0.0, 30.0, 0.0);
    let gust = |plan: &RoundPlan| {
        let day = RoundDay::new(plan, &ground, &analysis).unwrap();
        let air = day.open_air();
        (
            air.sample_air(at_s, spot).gust_mps.length(),
            air.open_wind(at_s).length(),
        )
    };
    let ((alone, open), (together, _)) = (gust(&one), gust(&two));
    assert!(open > 0.0, "the day has a wind to gust");
    assert!(together > alone, "{together} against {alone}");
    assert!(
        (together - 0.6 * open).abs() <= 1e-9 * open,
        "two gusts sum to {together}, held to {}",
        0.6 * open
    );
}
