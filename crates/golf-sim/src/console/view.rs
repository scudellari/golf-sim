//! The values a screen draws from the console at address and in the swing.

use golf_sim_base::{ClubId, Real, Vec2, Vec3};
use golf_sim_course::legal::StanceFootprint;
use golf_sim_stroke::address::Address;
use golf_sim_swing::session::SwingView;

pub use super::watch::PlaybackView;
use crate::observe::{CardStroke, ShotReport};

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
    pub hole: HoleView,
    /// The shot being played back, and a holed ball's last frame once the hole is done.
    pub playback: Option<PlaybackView>,
    /// The last stroke's readout. None before the first stroke.
    pub report: Option<ShotReport>,
    /// How much of the report the flight has earned so far: the carry once it has landed, and
    /// all of it at rest.
    pub report_landed: bool,
    pub report_final: bool,
}

/// What the player is asked. None while a stroke is addressed, swung or watched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HolePrompt {
    None,
    MaybeLost,
    HoleDone,
    Relief,
}

/// The hole's numbers beside the ball, the aim and the HUD. The score and the card trail the
/// playback: they change when the watched ball comes to rest, never at impact.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleView {
    pub number: i64,
    pub par: i64,
    pub length_yd: i64,
    /// The stroke the player plays next, with penalties counted.
    pub stroke: usize,
    pub strokes: usize,
    pub penalties: usize,
    pub provisional: bool,
    pub pin: Vec3,
    /// Whether the stroke being addressed, swung or watched starts on the green.
    pub on_green: bool,
    /// Whether that stroke starts in the teeing area of the tee in play.
    pub on_tee: bool,
    /// While on the tee, how far the stroke's spot lies from the tee's own point.
    pub tee_offset: Vec3,
    pub prompt: HolePrompt,
    pub relief_available: bool,
    pub card: Vec<CardStroke>,
}
