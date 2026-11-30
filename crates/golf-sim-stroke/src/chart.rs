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
    let (world, lie) = level(row.from, row.sit, row.onto, row.stimp_m, row.receiver_m);
    let address = row
        .setup
        .clone()
        .with_value(Setting::SwingLength, mark)
        .fit(row.club);
    let shot = stroke::nominal_shot(&level_input(&world, lie, row.club, address), &world);
    let carry = if shot.touchdowns.is_empty() {
        Real::NAN
    } else {
        shot.carry_m()
    };
    (shot.total_along_m(), carry)
}

/// The line a level practice lie plays along.
pub const LEVEL_AIM: Vec3 = Vec3::new(0.0, 0.0, -1.0);

/// A practice world of level ground of `from`, in still standard air, with level ground of `onto`
/// starting `receiver_m` along `LEVEL_AIM`, and the lie at its origin.
pub fn level(
    from: Surface,
    sit: Sit,
    onto: Surface,
    stimp_m: Real,
    receiver_m: Real,
) -> (World<'static>, BallLie) {
    let sample = |surface: Surface, green_speed_m: Real| GroundSample {
        surface,
        green_speed_m,
        ..GroundSample::default()
    };
    let base_speed = if from == Surface::Green { stimp_m } else { 0.0 };
    let mut ground = PlaneGround::new(sample(from, base_speed), Vec3::ZERO);
    if onto != from {
        ground.add_patch(
            Vec2::new(-500.0, -2000.0),
            Vec2::new(500.0, -receiver_m),
            sample(onto, stimp_m),
        );
    }
    let lie = BallLie::on(from, sit, Vec3::ZERO);
    let world = World::practice(
        ground,
        ConstantAir::new(golf_sim_physics::facade::standard_air()),
        lie,
        None,
        0.0,
    );
    (world, lie)
}

/// A nominal stroke of `club` with `address` from the level lie, along `LEVEL_AIM`.
pub fn level_input(world: &World<'_>, lie: BallLie, club: ClubId, address: Address) -> StrokeInput {
    let footprint = stroke::footprint(club, &address);
    StrokeInput {
        delivery: DeliveryInput {
            club,
            lie: world.address_lie(lie, &footprint, LEVEL_AIM),
            address,
            attempt_seed: golf_sim_base::Seed(0),
        },
        aim: LEVEL_AIM,
        gust_time_s: 0.0,
        flagstick_in: false,
    }
}

/// A mark played for a row: the swing length, and where it rests and lands, as (finish, carry).
type PlayedMark = (Real, (Real, Real));

/// The player's chart as the caddie keeps it: the marks played so far, by row. A mark is played
/// once, the first time a plan reads near it, and never changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chart {
    rows: Vec<(Row, Vec<PlayedMark>)>,
}

impl Chart {
    /// The (finish, carry) kept for `row` at `mark`.
    pub fn get(&self, row: &Row, mark: Real) -> Option<(Real, Real)> {
        self.rows
            .iter()
            .find(|(kept, _)| same_row(kept, row))
            .and_then(|(_, marks)| marks.iter().find(|(at, _)| *at == mark))
            .map(|&(_, values)| values)
    }

    /// Keeps `values` for `row` at `mark`, unless the mark is already kept.
    pub fn insert(&mut self, row: &Row, mark: Real, values: (Real, Real)) {
        let at = match self.rows.iter().position(|(kept, _)| same_row(kept, row)) {
            Some(at) => at,
            None => {
                self.rows.push((row.clone(), Vec::new()));
                self.rows.len() - 1
            }
        };
        let marks = &mut self.rows[at].1;
        if !marks.iter().any(|(at, _)| *at == mark) {
            marks.push((mark, values));
        }
    }
}

/// True when two rows share a chart row. The reference keys a row by its setup's values and
/// writes the green speed to the centimetre and the receiving ground to the decimetre.
fn same_row(a: &Row, b: &Row) -> bool {
    a.club == b.club
        && a.setup.same_as(&b.setup)
        && a.from == b.from
        && a.sit == b.sit
        && a.onto == b.onto
        && format!("{:.2}", a.stimp_m) == format!("{:.2}", b.stimp_m)
        && format!("{:.1}", a.receiver_m) == format!("{:.1}", b.receiver_m)
}
