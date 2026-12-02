//! The caddie's plan past a band of rough before the green: an iron that lands in the band stays
//! there, so he carries it onto the green. A wood lands flatter and runs on through it.

use golf_sim_base::{Real, Surface, Vec2, Vec3};
use golf_sim_conditions::{
    lies::{BallLie, Sit},
    world::World,
};
use golf_sim_physics::{
    plane::{ConstantAir, PlaneGround},
    samplers::GroundSample,
};
use golf_sim_stroke::{
    bag::{self, Group},
    chart::Chart,
    plan::{self, Ask, ShotPlan},
};

/// A fairway down -z from a ball at the origin, rough from `band_m` to the green's front at
/// `front_m`, and a green 30 m deep with the cup `cup_on_m` onto it.
fn advise(band_m: Real, front_m: Real, cup_on_m: Real) -> ShotPlan {
    let sample = |surface| GroundSample {
        surface,
        green_speed_m: if surface == Surface::Green { 3.0 } else { 0.0 },
        ..GroundSample::default()
    };
    let mut ground = PlaneGround::sloped(sample(Surface::Rough), Vec3::new(0.0, 0.0, -1.0), 0.0);
    for (min, max, surface) in [
        ((-25.0, -(front_m + 60.0)), (25.0, 3.0), Surface::Fairway),
        ((-25.0, -front_m), (25.0, -band_m), Surface::Rough),
        ((-15.0, -(front_m + 30.0)), (15.0, -front_m), Surface::Green),
    ] {
        ground.add_patch(
            Vec2::new(min.0, min.1),
            Vec2::new(max.0, max.1),
            sample(surface),
        );
    }
    let lie = BallLie::on(Surface::Fairway, Sit::Normal, Vec3::ZERO);
    let world = World::practice(ground, ConstantAir::default(), lie, None, 0.0);
    let ask = Ask {
        world: &world,
        lie,
        aim: Vec3::new(0.0, 0.0, -1.0),
        target: Vec3::new(0.0, 0.0, -(front_m + cup_on_m)),
        stocks: Default::default(),
        shots: Default::default(),
        choose_way_out: true,
    };
    plan::advise(&ask, &mut Chart::default()).0
}

#[test]
fn an_iron_carries_the_band_onto_the_green() {
    let (band, front) = (145.0, 160.0);
    let plan = advise(band, front, 10.0);
    assert_ne!(bag::group(plan.club), Group::Woods, "{:?}", plan.club);
    assert!(
        plan.carry_m >= front,
        "{:?} lands at {:.1} m, in the rough from {band} m to the green at {front} m",
        plan.club,
        plan.carry_m
    );
}

#[test]
fn a_wood_lands_in_the_band_and_runs_on_to_the_green() {
    let (band, front) = (190.0, 215.0);
    let plan = advise(band, front, 12.0);
    assert_eq!(bag::group(plan.club), Group::Woods, "{:?}", plan.club);
    assert!(
        (band..front).contains(&plan.carry_m) && plan.finish_m > front,
        "{:?} lands at {:.1} m and rests at {:.1} m, the rough runs from {band} m to {front} m",
        plan.club,
        plan.carry_m,
        plan.finish_m
    );
}
