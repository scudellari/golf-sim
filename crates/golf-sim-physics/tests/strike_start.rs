use golf_sim_base::{Surface, Vec3, trace::NoProbe};
use golf_sim_physics::{
    integrator::{self, Options},
    plane::{ConstantAir, PlaneGround},
    samplers::{AirSample, GroundSample},
    tunables as t,
    values::{EventKind, Launch, LaunchReadout, units},
};

#[test]
fn a_putt_from_up_in_the_grass_strikes_where_its_roll_starts() {
    let green = PlaneGround::new(
        GroundSample {
            surface: Surface::Green,
            green_speed_m: units::feet(10.0),
            ..GroundSample::default()
        },
        Vec3::ZERO,
    );
    for sits_m in [0.0, 0.002, 0.0039] {
        let mut launch = Launch::from_readout(
            &t::BALL,
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, -1.0),
            LaunchReadout {
                ball_speed_mps: 1.5,
                launch_angle_rad: 0.02,
                spin_rate_rad_s: -1.5 / t::BALL.radius_m,
                ..LaunchReadout::default()
            },
        );
        launch.position.y += sits_m;
        let shot = integrator::run(
            &launch,
            &t::BALL,
            &ConstantAir::new(AirSample::default()),
            &green,
            None,
            Options::default(),
            &mut NoProbe,
        );
        let impact = shot.first_event(EventKind::Impact).unwrap();
        let start = shot.first_event(EventKind::RollStart).unwrap();
        assert_eq!(
            (impact.time_s, start.time_s, shot.times[0]),
            (0.0, 0.0, 0.0),
            "from {sits_m} m"
        );
        assert_eq!(impact.position, start.position, "from {sits_m} m");
        assert_eq!(impact.position, shot.positions[0], "from {sits_m} m");
        assert_eq!(impact.velocity, launch.velocity, "from {sits_m} m");
    }
}

fn plane(surface: Surface) -> PlaneGround {
    PlaneGround::new(
        GroundSample {
            surface,
            ..GroundSample::default()
        },
        Vec3::ZERO,
    )
}

fn readout(ball_speed_mps: f64, launch_angle_rad: f64) -> LaunchReadout {
    LaunchReadout {
        ball_speed_mps,
        launch_angle_rad,
        spin_rate_rad_s: units::rpm(2000.0),
        ..LaunchReadout::default()
    }
}

#[test]
fn a_ball_struck_into_the_ground_strikes_where_it_lands() {
    for lift_m in [0.0, 0.00005] {
        let launch = Launch::from_readout(
            &t::BALL,
            Vec3::new(0.0, lift_m, 0.0),
            Vec3::new(0.0, 0.0, -1.0),
            readout(20.0, (-5.0_f64).to_radians()),
        );
        let shot = integrator::run(
            &launch,
            &t::BALL,
            &ConstantAir::new(AirSample::default()),
            &plane(Surface::Fairway),
            None,
            Options::default(),
            &mut NoProbe,
        );
        let impact = shot.first_event(EventKind::Impact).unwrap();
        let landing = shot.first_event(EventKind::Landing).unwrap();
        assert_eq!(shot.touchdowns[0].time_s, 0.0, "{lift_m} m up");
        assert_eq!(impact.position, landing.position, "{lift_m} m up");
        assert_eq!(
            impact.position, shot.touchdowns[0].position,
            "{lift_m} m up"
        );
        assert_eq!(impact.position, shot.positions[0], "{lift_m} m up");
        assert_eq!(impact.position.y, t::BALL.radius_m, "{lift_m} m up");
        assert_eq!(impact.velocity, launch.velocity, "{lift_m} m up");
    }
}

#[test]
fn a_lofted_shot_strikes_from_the_lie_it_sits_in() {
    let mut launch = Launch::from_readout(
        &t::BALL,
        Vec3::ZERO,
        Vec3::new(0.0, 0.0, -1.0),
        readout(50.0, 16.0_f64.to_radians()),
    );
    launch.position.y += 0.005;
    let shot = integrator::run(
        &launch,
        &t::BALL,
        &ConstantAir::new(AirSample::default()),
        &plane(Surface::Fairway),
        None,
        Options::default(),
        &mut NoProbe,
    );
    let impact = shot.first_event(EventKind::Impact).unwrap();
    assert_eq!(impact.position, launch.position);
    assert_eq!(impact.velocity, launch.velocity);
}

#[test]
fn a_drop_starts_from_where_it_is_released() {
    let mut launch = Launch::from_readout(
        &t::BALL,
        Vec3::ZERO,
        Vec3::new(0.0, 0.0, -1.0),
        readout(0.0, 0.0),
    );
    launch.position.y += 0.003;
    let shot = integrator::run(
        &launch,
        &t::BALL,
        &ConstantAir::new(AirSample::default()),
        &plane(Surface::Fairway),
        None,
        Options {
            release: true,
            ..Options::default()
        },
        &mut NoProbe,
    );
    let release = shot.first_event(EventKind::Release).unwrap();
    assert_eq!(release.position, launch.position);
    assert_eq!(shot.positions[0], launch.position);
}
