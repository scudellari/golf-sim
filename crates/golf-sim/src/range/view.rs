//! What a screen draws of the range around the stroke loop: the station, the chosen options, the
//! stance pad, and the shot history with its dispersion.

use std::sync::Arc;

use golf_sim_base::{ClubId, Real, Surface, Vec2, Vec3};
use golf_sim_course::legal::StanceFootprint;
use golf_sim_swing::session::SwingView;

use super::{layout::RangeLayout, setup::RangeOption};
use crate::{
    console::{
        view::{AddressView, HudView, Phase},
        watch::PlaybackView,
    },
    observe::ShotReport,
};

/// The stroke loop's values a screen draws on the range, with the range around them. The range
/// has no caddie's plan.
#[derive(Clone, Debug, PartialEq)]
pub struct RangeSessionView {
    pub phase: Phase,
    pub address: AddressView,
    pub aim: Vec3,
    /// The plan point the player clicked to aim at, on the ground.
    pub aim_point: Option<Vec2>,
    pub target: Vec3,
    pub ball_position: Vec3,
    pub footprint: StanceFootprint,
    /// The meter, from the swing key until the watch of its stroke ends.
    pub meter: Option<SwingView>,
    /// What the HUD shows at address. The range tells it as at Easy.
    pub hud: HudView,
    /// The shot being played back.
    pub playback: Option<PlaybackView>,
    /// The last stroke's readout. None before the first stroke.
    pub report: Option<ShotReport>,
    /// How much of the report the flight has earned so far: the carry once it has landed, and
    /// all of it at rest.
    pub report_landed: bool,
    pub report_final: bool,
    pub range: RangeView,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OptionView {
    pub option: RangeOption,
    pub label: &'static str,
    pub choices: Vec<String>,
    pub choice: usize,
    /// False when the station does not offer the option, such as a stance on the putting green.
    pub applies: bool,
}

/// One shot of the history.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// The first landing and the rest point, in metres along and right of the line to the target.
    pub carry: Vec2,
    pub rest: Vec2,
    /// The same two points in the world.
    pub landing_point: Vec3,
    pub rest_point: Vec3,
    pub club: ClubId,
    /// The swing style the shot was played in.
    pub style_id: &'static str,
    /// The stroke's strike quality, as the reference's `ShotReport.Quality` numbers it.
    pub quality: i64,
    /// True for a shot with the club and target the statistics describe.
    pub counted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RangeView {
    pub layout: Arc<RangeLayout>,
    /// Changes whenever the station, the lie, the stance or the target changes what the range
    /// shows.
    pub revision: i64,
    pub station: usize,
    pub target: usize,
    pub options: Vec<OptionView>,
    /// The tilted pad under the stance: its centre, the uphill direction and the grade. Zero
    /// grade is flat.
    pub pad_centre: Vec3,
    pub pad_uphill: Vec3,
    pub pad_grade: Real,
    /// The pad's ground on a square grid of `pad_cells` cells a side spanning `pad_half_m` either
    /// way from the centre: heights at the cell corners, row by row from low z and low x, and
    /// surfaces at the cell centres. Empty when the pad is flat.
    pub pad_half_m: Real,
    pub pad_cells: usize,
    pub pad_heights: Vec<Real>,
    pub pad_surfaces: Vec<Surface>,
    /// The surface of the lie patch under the ball, and half its side.
    pub lie_surface: Surface,
    pub lie_patch_half_m: Real,
    pub history: Vec<Mark>,
    /// The dispersion of the counted shots: how many, and the mean and deviation of carry and
    /// offline.
    pub count: usize,
    pub mean_carry_m: Real,
    pub mean_offline_m: Real,
    pub sd_carry_m: Real,
    pub sd_offline_m: Real,
    pub stats_label: String,
}
