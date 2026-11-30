//! The player's yardage chart: where a centred, on-time swing of each club and setup lands and
//! comes to rest, at the meter's marks, on level ground in still standard air. The caddie works
//! from it, so it tells nothing of the day's conditions.

use golf_sim_base::{ClubId, Real, Surface, Vec2, Vec3};
use golf_sim_conditions::{
    lies::{BallLie, Sit},
    world::World,
};
use golf_sim_physics::{
    plane::{ConstantAir, PlaneGround},
    samplers::GroundSample,
};

use crate::{
    address::{Address, Setting},
    delivery::DeliveryInput,
    stroke::{self, StrokeInput},
};

/// The marks a row is played at, each the first time a plan reads near it.
pub const MARKS: [Real; 13] = [
    0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0,
];
/// Standard charts put the receiving ground just beyond the stance and strike.
pub const RECEIVER_M: Real = 2.0;

/// One row of the chart: a club and its full-swing setup, struck from a level lie of `from` onto
/// level ground of `onto` that starts `receiver_m` ahead.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub club: ClubId,
    pub setup: Address,
    pub from: Surface,
    pub sit: Sit,
    pub onto: Surface,
    pub stimp_m: Real,
    pub receiver_m: Real,
}

/// Where the row's setup at `mark` comes to rest along the line and where it lands, in metres,
/// as (finish, carry). The carry is NaN for a ball that never leaves the ground.
pub fn mark(row: &Row, mark: Real) -> (Real, Real) {
    let level = |surface: Surface, green_speed_m: Real| GroundSample {
        surface,
        green_speed_m,
        ..GroundSample::default()
    };
    let base_speed = if row.from == Surface::Green {
        row.stimp_m
    } else {
        0.0
    };
    let mut ground = PlaneGround::new(level(row.from, base_speed), Vec3::ZERO);
    if row.onto != row.from {
        ground.add_patch(
            Vec2::new(-500.0, -2000.0),
            Vec2::new(500.0, -row.receiver_m),
            level(row.onto, row.stimp_m),
        );
    }
    let lie = BallLie::on(row.from, row.sit, Vec3::ZERO);
    let world = World::practice(
        ground,
        ConstantAir::new(golf_sim_physics::facade::standard_air()),
        lie,
        None,
        0.0,
    );
    let aim = Vec3::new(0.0, 0.0, -1.0);
    let address = row
        .setup
        .clone()
        .with_value(Setting::SwingLength, mark)
        .fit(row.club);
    let footprint = stroke::footprint(row.club, &address);
    let input = StrokeInput {
        delivery: DeliveryInput {
            club: row.club,
            lie: world.address_lie(lie, &footprint, aim),
            address,
            attempt_seed: golf_sim_base::Seed(0),
        },
        aim,
        gust_time_s: 0.0,
        flagstick_in: false,
    };
    let shot = stroke::nominal_shot(&input, &world);
    let carry = if shot.touchdowns.is_empty() {
        Real::NAN
    } else {
        shot.carry_m()
    };
    (shot.total_along_m(), carry)
}
