//! The caddie aims a full swing off for the crosswind, as a caddie reckons the drift: a yard per
//! mph across the line for each 100 yards of carry, seen from where the stroke rests. The plan's
//! target stays the flag.

use golf_sim_base::{Real, Surface, Vec2, Vec3, fm};
use golf_sim_conditions::{
    lies::{BallLie, Sit},
    world::World,
};
use golf_sim_physics::{
    facade::standard_air,
    plane::{ConstantAir, PlaneGround},
    samplers::GroundSample,
};
use golf_sim_stroke::{
    caddie::ShotKind,
    chart::Chart,
    plan::{self, Ask, ShotPlan},
};

const CUP: Vec3 = Vec3::new(0.0, 0.0, -155.0);

/// A fairway down -z from a ball at the origin to a green round the cup, with a bunker along the
/// green's right side, in a wind of `wind`.
fn plans(wind: Vec3) -> [(&'static str, ShotPlan); 2] {
    let sample = |surface| GroundSample {
        surface,
        green_speed_m: if surface == Surface::Green { 3.0 } else { 0.0 },
        ..GroundSample::default()
    };
    let mut ground = PlaneGround::sloped(sample(Surface::Rough), Vec3::new(0.0, 0.0, -1.0), 0.0);
    for (min, max, surface) in [
        ((-20.0, -200.0), (20.0, 3.0), Surface::Fairway),
        ((-15.0, -175.0), (15.0, -140.0), Surface::Green),
        ((5.0, -175.0), (25.0, -140.0), Surface::Bunker),
    ] {
        ground.add_patch(
            Vec2::new(min.0, min.1),
            Vec2::new(max.0, max.1),
            sample(surface),
        );
    }
    let mut air = standard_air();
    air.mean_wind_mps = wind;
    let lie = BallLie::on(Surface::Fairway, Sit::Normal, Vec3::ZERO);
    let world = World::practice(ground, ConstantAir::new(air), lie, None, 0.0);
    let ask = Ask {
        world: &world,
        lie,
        aim: Vec3::new(0.0, 0.0, -1.0),
        target: CUP,
        stocks: Default::default(),
        shots: Default::default(),
        choose_way_out: true,
    };
    [
        ("Easy", plan::plan(&ask).0),
        ("Caddie", plan::advise(&ask, &mut Chart::default()).0),
    ]
}

/// The rule of thumb, in metres of drift for a crosswind in m/s and a carry in metres.
fn drift(across_mps: Real, carry_m: Real) -> Real {
    across_mps * carry_m / 44.704
}

#[test]
fn a_crosswind_approach_aims_off_into_the_wind_by_the_rule_of_thumb() {
    for (level, plan) in plans(Vec3::new(3.0, 0.0, 0.0)) {
        assert_eq!(plan.kind, ShotKind::Full, "{level}: a full swing");
        assert_eq!(plan.target, CUP, "{level}: the target stays the flag");
        let wanted = fm::atan2(drift(3.0, plan.carry_m), plan.finish_m);
        assert!(
            plan.aim_off_rad > 0.0 && (plan.aim_off_rad - wanted).abs() < 1e-9,
            "{level}: aimed {} rad left, the rule of thumb {wanted}",
            plan.aim_off_rad
        );
    }
}

#[test]
fn still_air_and_a_wind_down_the_line_aim_at_the_flag() {
    for wind in [Vec3::ZERO, Vec3::new(0.0, 0.0, 4.0)] {
        for (level, plan) in plans(wind) {
            assert_eq!(plan.target, CUP, "{level}: at the flag in {wind:?}");
            assert!(
                plan.aim_off_rad.abs() < 1e-12,
                "{level}: no turn in {wind:?}: {}",
                plan.aim_off_rad
            );
        }
    }
}
