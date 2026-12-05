//! The practice worlds and stroke inputs the range tables play on: a level plane of one surface
//! with the ball at the origin, aimed down -z, as the reference's stroke kit builds them.

use golf_sim_base::{ClubId, Real, Seed, Surface, Vec2, Vec3, trace::NoProbe};
use golf_sim_conditions::{
    grounds::PracticeGround,
    lies::{BallLie, Sit},
    world::World,
};
use golf_sim_physics::{
    facade,
    plane::{ConstantAir, PlaneGround},
    samplers::{AirSample, GroundSample},
    values::ShotResult,
};
use golf_sim_stroke::{
    address::Address,
    delivery::DeliveryInput,
    stroke::{self, StrokeInput},
};
use golf_sim_swing::execution::{DEFAULT_PURE_FAULT, Execution};

pub const FORWARD: Vec3 = Vec3::new(0.0, 0.0, -1.0);
/// A stimpmeter reading of 10 feet, in metres.
const STIMP_10: Real = 3.048;

/// A level plane of `surface` at the turf the range tables assume.
pub fn plane(surface: Surface) -> PlaneGround {
    PlaneGround::new(
        GroundSample {
            surface,
            green_speed_m: if surface == Surface::Green {
                STIMP_10
            } else {
                0.0
            },
            ..GroundSample::default()
        },
        Vec3::ZERO,
    )
}

/// A practice world on `surface`, its stance pad tilted at `grade` toward `uphill` when the grade
/// is not zero, in `air` or standard air.
pub fn world(
    surface: Surface,
    sit: Sit,
    uphill: Vec3,
    grade: Real,
    air: Option<AirSample>,
) -> World<'static> {
    let mut ground = PracticeGround::new(plane(surface));
    if grade != 0.0 {
        ground.tilt_pad(Vec3::ZERO, uphill, grade, 2.5, 9.0);
    }
    World::practice(
        ground,
        ConstantAir::new(air.unwrap_or_else(facade::standard_air)),
        BallLie::on(surface, sit, Vec3::ZERO),
        None,
        0.0,
    )
}

/// A stroke input for `club` at the origin of `world`, with the club's Stock or the given address.
pub fn input(
    club: ClubId,
    world: &World<'_>,
    address: Option<Address>,
    attempt_seed: i64,
) -> StrokeInput {
    let address = address.unwrap_or_else(|| stroke::stock(club));
    let ball = world.settle(Vec3::ZERO, Seed(0), &mut NoProbe);
    let lie = world.address_lie(ball, &stroke::footprint(club, &address), FORWARD);
    StrokeInput::new(
        DeliveryInput {
            club,
            address,
            lie,
            attempt_seed: Seed(attempt_seed),
        },
        FORWARD,
    )
}

/// The nominal shot of `input`: on the mark, on time, centred, with no noise, in the world's mean air.
pub fn nominal(input: &StrokeInput, world: &World<'_>) -> ShotResult {
    stroke::nominal_shot(input, world)
}

/// An execution of `input` with the given timing fault in windows, power (the mark when None),
/// and strike on the face.
pub fn execution(
    input: &StrokeInput,
    timing_fault: Real,
    power: Option<Real>,
    strike_m: Vec2,
) -> Execution {
    Execution {
        power: power.unwrap_or(input.delivery.address.swing_length),
        timing_error_s: 0.0,
        timing_fault,
        pure_fault: DEFAULT_PURE_FAULT,
        timed_out: false,
        strike_m: Some(strike_m),
        impact_usec: 0,
        backswing_s: 0.0,
        ring_s: 0.0,
    }
}
