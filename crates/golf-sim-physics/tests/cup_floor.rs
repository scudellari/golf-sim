use golf_sim_base::{Real, Surface, Vec3, fm, trace::NoProbe};
use golf_sim_physics::{
    integrator::{self, Options},
    plane::{ConstantAir, PlaneGround},
    samplers::{AirSample, GroundSample},
    tunables as t,
    values::{Cup, EndReason, EventKind, Launch, LaunchReadout, ShotResult, units},
};

fn green() -> PlaneGround {
    PlaneGround::new(
        GroundSample {
            surface: Surface::Green,
            green_speed_m: units::feet(8.0),
            ..GroundSample::default()
        },
        Vec3::ZERO,
    )
}

fn run(launch: &Launch, flagstick_in: bool) -> ShotResult {
    integrator::run(
        launch,
        &t::BALL,
        &ConstantAir::new(AirSample::default()),
        &green(),
        Some(Cup {
            position: Vec3::ZERO,
            flagstick_in,
        }),
        Options::default(),
        &mut NoProbe,
    )
}

fn putt(speed: Real, flagstick_in: bool) -> ShotResult {
    let launch = Launch::from_readout(
        &t::BALL,
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.0, 0.0, -1.0),
        LaunchReadout {
            ball_speed_mps: speed,
            spin_rate_rad_s: -speed / t::BALL.radius_m,
            ..LaunchReadout::default()
        },
    );
    run(&launch, flagstick_in)
}

fn from_the_air(x: Real, flagstick_in: bool) -> ShotResult {
    let launch = Launch {
        position: Vec3::new(x, 0.08, 0.0),
        velocity: Vec3::new(0.0, -3.0, 0.0),
        ..Launch::default()
    };
    run(&launch, flagstick_in)
}

#[test]
fn every_holed_ball_comes_to_rest_on_the_cup_floor() {
    let radius = t::BALL.radius_m;
    let floor = radius - t::CUP_DEPTH_M;
    let cases = [
        ("a holed putt", putt(1.2, false), false),
        ("a putt holed with the flagstick in", putt(1.6, true), true),
        (
            "a ball holed from the air",
            from_the_air(0.04, false),
            false,
        ),
        (
            "a ball holed from the air with the flagstick in",
            from_the_air(0.04, true),
            true,
        ),
    ];
    for (label, shot, flagstick_in) in &cases {
        assert_eq!(shot.end_reason, EndReason::Holed, "{label}");
        let holed = shot.first_event(EventKind::Holed).unwrap();
        assert_eq!(shot.rest_position.y, floor, "{label} rests on the floor");
        assert_eq!(holed.position.y, floor, "{label} is holed on the floor");
        let from_axis = fm::sqrt(
            shot.rest_position.x * shot.rest_position.x
                + shot.rest_position.z * shot.rest_position.z,
        );
        println!("{label}: rests {from_axis:.5} m from the cup's axis");
        if *flagstick_in {
            assert!(
                from_axis - radius > t::FLAGSTICK_RADIUS_M,
                "{label} clears the stick"
            );
            assert!(
                from_axis + radius < t::CUP_RADIUS_M - t::CUP_LINER_WALL_M,
                "{label} clears the liner"
            );
        } else {
            assert!(from_axis < 1e-12, "{label} rests at the centre");
        }
    }
    let air = &cases[2].1;
    let entry = air.first_event(EventKind::CupEntry).unwrap();
    assert!(air.first_event(EventKind::Holed).unwrap().time_s > entry.time_s);
}

#[test]
fn a_ball_holed_from_the_air_keeps_falling_at_its_entry_speed() {
    let shot = from_the_air(0.0, false);
    assert!(shot.first_event(EventKind::LipOut).is_none());
    let entry = shot.first_event(EventKind::CupEntry).unwrap();
    let holed = shot.first_event(EventKind::Holed).unwrap();
    let fall = entry.position.y - holed.position.y;
    let speed = -entry.velocity.y;
    let free_fall = (fm::sqrt(speed * speed + 2.0 * t::GRAVITY * fall) - speed) / t::GRAVITY;
    let elapsed = holed.time_s - entry.time_s;
    println!("fell {fall:.4} m in {elapsed:.5} s from {speed:.3} m/s");
    assert!(speed > 3.0);
    assert!(
        (elapsed - free_fall).abs() < 2e-3,
        "{elapsed} against {free_fall}"
    );
}
