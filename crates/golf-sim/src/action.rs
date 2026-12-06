//! Decisions submitted to a hole.

use golf_sim_base::{ClubId, Vec2, Vec3};
use golf_sim_stroke::{address::Address, played::SchemeSwing};

pub use golf_sim_rules::rulings::ReliefOption;
pub use golf_sim_swing::hands::{Profile, Swing};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Stroke(StrokeChoice),
    GoForward,
    Relief {
        option: ReliefOption,
        /// Stance offsets in the horizontal world plane.
        footprint: Vec<Vec2>,
    },
    Drop(Vec3),
    Place(Vec3),
}

#[derive(Clone, Debug, PartialEq)]
pub struct StrokeChoice {
    pub club: ClubId,
    pub address: Address,
    pub flagstick_in: Option<bool>,
    pub swing: ChosenSwing,
    pub(crate) aim: Aim,
}

/// How a chosen stroke swings: a meter swing the hole judges, or a swing that a scheme style
/// judged from its tape, which plays its channels with no meter noise.
#[derive(Clone, Debug, PartialEq)]
pub enum ChosenSwing {
    Meter(Swing),
    Scheme(Box<SchemeSwing>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Aim {
    At(Vec3),
    Along(Vec3),
}

impl StrokeChoice {
    pub fn stock(club: ClubId, aim_point: Vec3) -> Self {
        Self {
            club,
            address: Address::stock(club),
            flagstick_in: None,
            swing: ChosenSwing::Meter(Swing::Skill(Profile::SCRATCH)),
            aim: Aim::At(aim_point),
        }
    }

    pub fn with_swing(mut self, swing: Swing) -> Self {
        self.swing = ChosenSwing::Meter(swing);
        self
    }

    /// The stroke played from a scheme swing's channels. The tape's start is the step-in, which
    /// starts the swing, so the address starts the hole's settle of 0.25 s before it, as it does
    /// before an exact swing, and the gust time runs from there. The stroke plays the tape's
    /// planned swing length, whatever the address holds.
    pub fn with_scheme(mut self, swing: SchemeSwing) -> Self {
        self.swing = ChosenSwing::Scheme(Box::new(swing));
        self
    }

    pub fn with_aim_direction(mut self, direction: Vec3) -> Self {
        self.aim = Aim::Along(direction);
        self
    }
}
