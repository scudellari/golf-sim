//! The address a person builds before the swing: the club, its setup, the aim and the flagstick.

use golf_sim_base::{
    ClubId, Real, Vec2, Vec3,
    num::{snappedf, wrapf},
};
use golf_sim_conditions::lies::BallLie;
use golf_sim_stroke::{
    address::{Address, Intent, Setting},
    bag::{self, Group},
    caddie::ShotKind,
    plan,
    tuning::INTENT_STEPS,
};

use super::{
    NOT_STARTED,
    command::{Input, IntentField},
};
use crate::hole::MIN_AIM_POINT_M;

/// A turn of the aim by one step, and the steps a big turn takes.
const AIM_STEP_RAD: Real = 0.5 * std::f64::consts::PI / 180.0;
const AIM_BIG_STEPS: i32 = 10;
/// The finer step of a swing-length mark set by hand, on the meter's scale.
const MARK_FINE_STEP: Real = 0.01;
/// A putt's mark is set to a fine step, a few inches of roll on a short putt.
const PUTT_MARK_STEP: Real = 0.002;
/// A change of club, address or aim must rest this long before the caddie's preview runs.
pub const PREVIEW_SETTLE_USEC: i64 = 150_000;

const UP: Vec3 = Vec3 {
    x: 0.0,
    y: 1.0,
    z: 0.0,
};

/// What one address is played from: the ball's spot and the line the golfer first faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Situation {
    /// The ball in play. Its spot is where the golfer addresses it.
    pub ball: BallLie,
    /// The round's clock at this address: the world the HUD and the previews read.
    pub clock_s: Real,
    /// Changes with every world a mode builds at the same clock, as the range does for its
    /// options. The hole's world follows its clock alone; a mode that builds a new world at the
    /// same clock, such as a hole played again, wear or a range's day, must change it.
    pub revision: i64,
    pub first_aim: Vec3,
    pub target: Vec3,
}

/// The club and setup in hand, and what the player has done to them at this address.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub club: ClubId,
    pub address: Address,
    /// The preset slot of the club's group. Slot 0 is Stock.
    pub slot: i64,
    pub shape: i32,
    pub height: i32,
}

impl Setup {
    pub fn stock(club: ClubId) -> Self {
        Self {
            club,
            address: Address::stock(club),
            slot: 0,
            shape: 0,
            height: 0,
        }
    }
}

/// What an address command changed, so the console knows whether to sample the stance again
/// and wait for the preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// The command did nothing at address.
    None,
    /// The club, the setup or the aim changed: the preview waits for it to rest.
    Setup,
    /// The player pointed at a point to plan to, with the caddie's plan asked along the new aim.
    AimedAt(Vec2),
    /// The rangefinder moved. Only Easy reads its point through the physics.
    Range,
    /// The swing key: the swing starts.
    Swing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AddressState {
    pub situation: Situation,
    pub setup: Setup,
    /// The turn of the aim to the left of the first aim.
    pub aim_offset_rad: Real,
    /// The plan point the player clicked to aim at.
    pub aim_point: Option<Vec2>,
    /// The aim as it stood before the plan taken up turned it, as offset and point.
    pub before_plan: Option<(Real, Option<Vec2>)>,
    pub flagstick_in: bool,
    /// The stamp the address began at, or `NOT_STARTED` until the console first hears a time.
    pub start_usec: i64,
    /// When the caddie's preview of the setup in hand falls due.
    pub preview_due_usec: Option<i64>,
    /// The rangefinder's point, how far above the ground it is, and when Easy's read of it falls due.
    pub range: Option<RangePoint>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangePoint {
    pub point: Vec2,
    pub above_ground_m: Real,
    pub due_usec: Option<i64>,
}

impl AddressState {
    pub fn new(situation: Situation, setup: Setup, flagstick_in: bool) -> Self {
        Self {
            situation,
            setup,
            aim_offset_rad: 0.0,
            aim_point: None,
            before_plan: None,
            flagstick_in,
            start_usec: NOT_STARTED,
            preview_due_usec: None,
            range: None,
        }
    }

    pub fn aim(&self) -> Vec3 {
        self.situation
            .first_aim
            .rotated(UP, -self.aim_offset_rad)
            .normalized()
    }

    /// The offset that turns the first aim along `direction`.
    pub fn offset_toward(&self, direction: Vec3) -> Real {
        -self.situation.first_aim.signed_angle_to(direction, UP)
    }

    pub fn select_club(&mut self, club: ClubId) {
        self.setup = Setup::stock(club);
    }

    /// Puts every setting back to the selected slot's: Stock, or a wedge's shot type.
    fn reset_to_slot(&mut self) {
        let club = self.setup.club;
        let slots = slots(club);
        let slot = self.setup.slot.clamp(0, slots.len() as i64);
        let address = usize::try_from(slot - 1)
            .ok()
            .and_then(|index| slots.get(index))
            .map_or_else(
                || Address::stock(club),
                |&kind| plan::shot_address(kind, club),
            );
        self.setup = Setup {
            club,
            address,
            slot,
            shape: 0,
            height: 0,
        };
    }

    /// Asks for a new preview once the change has rested.
    pub(crate) fn refresh(&mut self, now_usec: i64) {
        self.preview_due_usec = Some(now_usec + PREVIEW_SETTLE_USEC);
    }

    /// Applies one command at address. The caller samples the stance again for a setup change.
    pub fn handle(&mut self, input: Input, now_usec: i64, easy: bool) -> Change {
        let club = self.setup.club;
        match input {
            Input::Club(index) => {
                // An index off the bag changes no club, but the preview still waits as for a change.
                if let Some(club) = usize::try_from(index)
                    .ok()
                    .and_then(|index| bag::ids().get(index))
                {
                    self.select_club(*club);
                }
            }
            Input::ClubStep(steps) => self.select_club(bag::step(club, steps)),
            Input::IntentStep { field, steps } => self.step_intent(field, steps),
            Input::Adjust {
                setting,
                steps,
                big,
            } => {
                let steps = steps * if big { setting.big_step() } else { 1 };
                self.setup.address = self.setup.address.clone().adjust(club, setting, steps);
            }
            Input::AimStep { steps, big } => {
                let steps = steps * if big { AIM_BIG_STEPS } else { 1 };
                self.turn(Real::from(steps) * AIM_STEP_RAD);
            }
            Input::AimTurn(radians) => self.turn(radians),
            Input::RangeAt {
                point,
                above_ground_m,
            } => {
                if !point.x.is_finite() || !point.y.is_finite() {
                    return Change::None;
                }
                self.range = Some(RangePoint {
                    point,
                    above_ground_m: above_ground_m.max(0.0),
                    due_usec: easy.then_some(now_usec + PREVIEW_SETTLE_USEC),
                });
                return Change::Range;
            }
            Input::AimAt(point) => {
                let spot = self.situation.ball.spot;
                let to = Vec3::new(point.x - spot.x, 0.0, point.y - spot.z);
                if !point.x.is_finite() || !point.y.is_finite() || to.length() < MIN_AIM_POINT_M {
                    return Change::None;
                }
                self.aim_offset_rad = self.offset_toward(to.normalized());
                self.aim_point = Some(point);
                self.before_plan = None;
                return Change::AimedAt(point);
            }
            Input::SwingLength { power, fine } => {
                if !power.is_finite() {
                    return Change::None;
                }
                let snap = if bag::group(club) == Group::Putter {
                    PUTT_MARK_STEP
                } else if fine {
                    MARK_FINE_STEP
                } else {
                    Setting::SwingLength.step_size()
                };
                self.setup.address = self
                    .setup
                    .address
                    .clone()
                    .with_value(Setting::SwingLength, snappedf(power, snap))
                    .fit(club);
            }
            Input::ResetAddress => self.reset_to_slot(),
            Input::PresetSelect(slot) => {
                // A slot the group lacks selects nothing, but the preview still waits as for a
                // change.
                if (0..=slots(club).len() as i64).contains(&slot) {
                    self.setup.slot = slot;
                    self.reset_to_slot();
                }
            }
            Input::Flagstick(flagstick_in) => self.flagstick_in = flagstick_in,
            Input::SwingPress => return Change::Swing,
            _ => return Change::None,
        }
        Change::Setup
    }

    fn turn(&mut self, radians: Real) {
        self.aim_offset_rad = wrapf(
            self.aim_offset_rad + radians,
            -std::f64::consts::PI,
            std::f64::consts::PI,
        );
        self.aim_point = None;
        self.before_plan = None;
    }

    /// One intent step is a fixed move of the address, so intents and raw settings add up. A
    /// step that the club's range would cut short is refused whole.
    fn step_intent(&mut self, field: IntentField, steps: i32) {
        let club = self.setup.club;
        if field == IntentField::SwingLength {
            self.setup.address =
                self.setup
                    .address
                    .clone()
                    .adjust(club, Setting::SwingLength, steps);
            return;
        }
        if bag::group(club) == Group::Putter {
            return;
        }
        for _ in 0..steps.unsigned_abs() {
            let one = steps.signum();
            let shape = if field == IntentField::Shape { one } else { 0 };
            let height = if field == IntentField::Height { one } else { 0 };
            let (next_shape, next_height) = (self.setup.shape + shape, self.setup.height + height);
            if next_shape.abs() > INTENT_STEPS || next_height.abs() > INTENT_STEPS {
                return;
            }
            let moved = Address::from_intent(
                club,
                Intent::new(shape, height, self.setup.address.swing_length),
                Some(&self.setup.address),
            );
            if !moved.clamped.is_empty() {
                return;
            }
            self.setup.shape = next_shape;
            self.setup.height = next_height;
            self.setup.address = moved;
        }
    }

    /// Puts back the aim from before the plan taken up turned it, so the next plan is asked
    /// from the aim the player chose.
    pub fn aim_as_before_plan(&mut self) {
        if let Some((offset, point)) = self.before_plan.take() {
            self.aim_offset_rad = offset;
            self.aim_point = point;
        }
    }
}

/// The shot types with a slot after Stock in `club`'s group: the wedges keep the pitch, the chip
/// and the bunker shot. The player's own presets come with the profile, which the console does
/// not hold yet.
pub fn slots(club: ClubId) -> &'static [ShotKind] {
    if bag::group(club) == Group::Wedges {
        &[ShotKind::Pitch, ShotKind::Chip, ShotKind::Bunker]
    } else {
        &[]
    }
}
