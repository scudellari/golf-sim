//! The values a screen draws from the console at address and in the swing.

use golf_sim_base::{ClubId, Real, Vec2, Vec3};
use golf_sim_course::legal::StanceFootprint;
use golf_sim_stroke::address::Address;
use golf_sim_swing::session::SwingView;

/// The reference's `SessionView.Phase`, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Address,
    Swing,
    Watch,
    Decide,
    HoleDone,
    Briefing,
    Walk,
    RoundDone,
}

/// The address panel: the setup in hand, the aim's turn, and the stance's slopes.
#[derive(Clone, Debug, PartialEq)]
pub struct AddressView {
    pub club: ClubId,
    pub address: Address,
    pub slot: i64,
    pub shape: i32,
    pub height: i32,
    pub aim_offset_rad: Real,
    pub teed: bool,
    pub flagstick_in: bool,
    pub slope_along_rad: Real,
    pub slope_across_rad: Real,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConsoleView {
    pub phase: Phase,
    pub address: AddressView,
    pub aim: Vec3,
    /// The plan point the player clicked to aim at, on the ground.
    pub aim_point: Option<Vec2>,
    pub target: Vec3,
    pub ball_position: Vec3,
    pub footprint: StanceFootprint,
    /// Whether the caddie's plan is on its way.
    pub planning: bool,
    /// The meter, at address none, and from the swing key on the swing in hand.
    pub meter: Option<SwingView>,
}
