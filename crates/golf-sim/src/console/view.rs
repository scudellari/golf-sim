//! The values a screen draws from the console: `view(now)` builds them and changes nothing.

use golf_sim_base::{ClubId, Real, Vec2, Vec3};
use golf_sim_conditions::world::World;
use golf_sim_course::legal::StanceFootprint;
use golf_sim_physics::{facade::standard_club, samplers::GroundSampler, values::units::MPH};
use golf_sim_stroke::{
    address::Address,
    bag::{self, Group},
    caddie::{self, CaddieRead, Term},
    results::Preview,
};
use golf_sim_swing::{
    scheme::{cue::Cue, panel::Panel},
    session::SwingView,
};

pub use super::watch::PlaybackView;
use super::{
    demo::LiveDemo,
    stroke_loop::{AddressWorld, StrokeLoop},
};
use crate::{
    observe::{CardStroke, ShotReport},
    setup::Mode,
};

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
    /// How far the bottom of the ball sits above the ground at address, as `BallLie::sits_m` gives
    /// it: the tee height the strike uses on a tee, 0 in a lie that holds the ball within 4 mm of
    /// the ground, the lie's sitting height elsewhere, negative in sand or a divot.
    pub ball_sits_m: Real,
}

/// What a screen draws of the stroke loop, the same in both modes.
#[derive(Clone, Debug, PartialEq)]
pub struct LoopView {
    pub phase: Phase,
    pub address: AddressView,
    pub aim: Vec3,
    /// The plan point the player clicked to aim at, on the ground.
    pub aim_point: Option<Vec2>,
    pub target: Vec3,
    pub ball_position: Vec3,
    pub footprint: StanceFootprint,
    /// The meter, at address none, and from the swing key until the watch of its stroke ends.
    pub meter: Option<SwingView>,
    /// A swing style's panel, from address through the swing, and on the range the finished
    /// swing's timing through the watch. None for the meter until the range's watch.
    pub swing_panel: Option<Panel>,
    /// On the range, when the swing's timed inputs should happen, for the timing cue, or at address
    /// the rhythm the listen key plays. None elsewhere.
    pub swing_cue: Option<Cue>,
    /// What the router sends while the swing is in hand. Its `capture` holds the mouse: the
    /// meter's steered reticle, or a style that reads the pointer.
    pub swing_listen: SwingListen,
    /// On the range, true while every swing is a practice swing.
    pub practising: bool,
    /// While the range's demo player plays at address, which demo and at what speed: "Demo 2 of
    /// 7: late release, real speed". Empty at any other time. The playback and the report are
    /// then the demo's.
    pub demo_line: String,
    pub hud: HudView,
    /// The shot being played back, and at the hole a holed ball's last frame once the hole is
    /// done.
    pub playback: Option<PlaybackView>,
    /// The last stroke's readout. None before the first stroke.
    pub report: Option<ShotReport>,
    /// How much of the report the flight has earned so far: the carry once it has landed, and
    /// all of it at rest.
    pub report_landed: bool,
    pub report_final: bool,
}

/// What the host's router must send while a swing is in hand. With `stamps` off it sends the
/// swing press and the steer. With `stamps` on, the swing's own input goes as swing input: the
/// edges of each key bound to a lane the swing reads, the mouse buttons it reads, and the pointer's
/// raw motion when it reads the pointer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwingListen {
    pub stamps: bool,
    /// The swing's key lanes by name, in its order: a key edge is sent as its lane's index here.
    pub lanes: Vec<&'static str>,
    pub buttons: Vec<i64>,
    /// True sends the pointer's raw motion.
    pub pointer: bool,
    /// True captures the mouse: the meter's steered reticle, or a scheme that reads the pointer.
    pub capture: bool,
}

/// The hole's view: the stroke loop's, the caddie's plan on its way, and the hole's numbers. In
/// a round, the round's card and stage beside them.
#[derive(Clone, Debug, PartialEq)]
pub struct ConsoleView {
    pub stroke: LoopView,
    /// Whether the caddie's plan is on its way.
    pub planning: bool,
    pub hole: HoleView,
    pub round: Option<RoundView>,
}

/// What a round shows beside the hole in play: the card, the walk to the next tee, the pick-up
/// offer, and the end of the round.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundView {
    /// The holes in order, with Out after the ninth hole and In and Total at the end.
    pub columns: Vec<CardColumn>,
    pub pick_up_enabled: bool,
    /// The cap the pick-up key offers to score, once it was pressed on this stroke.
    pub pick_up_offer: Option<i64>,
    /// The walk to the next tee, while the golfer walks it.
    pub walk: Option<crate::round::Walk>,
    /// True when the round is over, and the card is final.
    pub done: bool,
}

/// One column of the card: a hole, or the Out, In or Total sum.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardColumn {
    /// The hole's number, or None for a sum.
    pub hole: Option<i64>,
    pub par: i64,
    pub yards: i64,
    /// Strokes with penalties. Zero for a hole that has not ended, and for a sum with none.
    pub strokes: i64,
    pub putts: i64,
    pub penalties: i64,
    /// Against par. None for a column with no hole ended.
    pub to_par: Option<i64>,
    pub picked_up: bool,
    pub ended: bool,
    /// True for the hole in play.
    pub current: bool,
}

/// Easy shows no plays-like distance within this much of the distance itself.
const EXACT_PLAYS_LIKE_M: Real = 0.5;
/// The felt wind under this speed is a calm, with no speed shown.
const CALM_MPS: Real = 0.2;
/// A rangefinder point nearer the ball than this is read along the aim.
const MIN_AIM_POINT_M: Real = 0.5;
/// The target camera's landing shows only a carry this far short of the flag.
pub(super) const LANDING_SHORT_OF_FLAG_M: Real = 25.0;

/// What the HUD shows at address at the level in play. None is a number this level does not
/// show.
#[derive(Clone, Debug, PartialEq)]
pub struct HudView {
    pub mode: Mode,
    /// The club's place in the bag, from the driver.
    pub bag_index: i64,
    pub face_half_width_m: Real,
    pub face_height_m: Real,
    pub face_is_wood: bool,
    pub putting: bool,
    /// The felt wind to the mph, 0 in a calm.
    pub wind_mph: i64,
    pub felt_wind_mps: Vec3,
    /// The wind as flags and trees show it, gust included.
    pub flag_wind_mps: Vec3,
    pub target_distance_m: Real,
    /// Easy: the preview's, through the physics. Caddie: his rounded read, when it moves the
    /// distance. Tour: the read of the assists turned on, which the console does not hold yet.
    pub plays_like_m: Option<Real>,
    /// Easy's carry of a centred, on-time swing in the day's air.
    pub nominal_carry_m: Option<Real>,
    /// The setup's carry in still standard air on level ground. None for a putt.
    pub stock_carry_m: Option<Real>,
    /// The flat distance to the point the player clicked to aim at.
    pub aim_distance_m: Option<Real>,
    pub range_distance_m: Option<Real>,
    pub range_rise_m: Option<Real>,
    pub range_plays_like_m: Option<Real>,
    /// Easy's roll of a centred, on-time putt.
    pub nominal_roll_m: Option<Real>,
    /// The first metre of the preview's roll, at Easy and Caddie.
    pub putt_line: Vec<Vec3>,
}

/// A drop the player is placing: the relief area the rules give, and the spots offered in it.
#[derive(Clone, Debug, PartialEq)]
pub struct ReliefView {
    pub reference: Vec3,
    pub original: Vec3,
    pub hole: Vec3,
    pub on_line: bool,
    pub reach_m: Real,
    pub outline: Vec<Vec2>,
    pub spots: Vec<Vec3>,
    pub selected: usize,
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
    /// Where a centred, on-time swing along the aim would land, for the target camera: Easy's
    /// carry in the day's air, or the stock carry. At address only, and only short of the flag.
    pub landing: Option<Vec3>,
    pub prompt: HolePrompt,
    /// The option under the cursor at a ruling.
    pub selected_option: usize,
    /// Whether the ruling is the relief menu the player opened, which the relief key closes.
    pub relief_menu: bool,
    pub relief_available: bool,
    /// The drop being placed, while the player chooses where.
    pub relief: Option<ReliefView>,
    pub card: Vec<CardStroke>,
}

impl StrokeLoop {
    /// The loop's view at `now_usec` in its mode's world. With `held`, the last stroke's last
    /// frame shows after its watch.
    pub(crate) fn view(&self, now_usec: i64, held: bool, world: &impl AddressWorld) -> LoopView {
        let address = &self.address;
        let setup = &address.setup;
        let demo = self.demo();
        let playback = match demo {
            Some(demo) => demo.playback_at(now_usec),
            None => self.playback(now_usec, held),
        };
        LoopView {
            phase: self.phase(),
            address: self.address_view(world),
            aim: address.aim(),
            aim_point: address.aim_point,
            target: address.situation.target,
            ball_position: address.situation.ball.spot,
            footprint: setup.address.footprint(setup.club),
            meter: match demo {
                Some(demo) => demo.meter_at(now_usec),
                None => self.meter(now_usec),
            },
            swing_panel: match demo {
                Some(demo) => demo.panel_at(now_usec),
                None => self.swing_panel(now_usec, world),
            },
            swing_cue: self.swing_cue(now_usec),
            swing_listen: self.swing_listen(),
            practising: self.practising(),
            demo_line: demo.map(LiveDemo::line).unwrap_or_default(),
            hud: self.hud(now_usec, world),
            report: demo
                .and_then(|demo| demo.report_at(now_usec))
                .or(self.report())
                .cloned(),
            // At address the card is whole, a demo's too, as in the reference.
            report_landed: demo.is_some()
                || playback.as_ref().is_none_or(|playback| playback.landed),
            report_final: demo.is_some()
                || playback.as_ref().is_none_or(|playback| playback.at_rest),
            playback,
        }
    }

    /// The HUD for the address in hand, read in its mode's world and from the ball of that
    /// address.
    fn hud(&self, now_usec: i64, world: &impl AddressWorld) -> HudView {
        let mode = self.level(world);
        world.read(self.address.situation.clock_s, |at_clock| {
            self.hud_in(now_usec, mode, at_clock)
        })
    }

    fn hud_in(&self, now_usec: i64, mode: Mode, world: &World<'_>) -> HudView {
        let state = &self.address;
        let situation = &state.situation;
        let club = state.setup.club;
        let ball = situation.ball;
        let spot = ball.spot;
        let aim = state.aim();
        let gust_time_s = ((now_usec - state.start_usec) as Real / 1e6).max(0.0);
        let wind = world.wind_readout(spot, gust_time_s);
        let felt = wind.felt_mps;
        let felt_speed = Vec2::new(felt.x, felt.z).length();
        let face = standard_club(club);
        let flat = |point: Vec3| Vec2::new(point.x - spot.x, point.z - spot.z).length();
        // The caddie's rounded read, when it moves the distance. Easy reads through the physics.
        // Tour reads with the assists the player turned on, which the console does not hold yet.
        let read = |target: Vec3, along: Vec3| {
            (mode == Mode::Caddie)
                .then(|| caddie::read(world, &ball, along, target, &Term::ALL, None))
                .filter(CaddieRead::adjusts)
                .map(|read| read.plays_like_m)
        };
        let easy = mode == Mode::Easy;
        let preview = self.preview.as_ref().filter(|_| mode.has_caddie());
        let range = state.range.filter(|_| self.at_address()).map(|range| {
            let ground = world
                .ground()
                .sample_ground(range.point.x, range.point.y)
                .height_m;
            let point = Vec3::new(range.point.x, ground + range.above_ground_m, range.point.y);
            let rise = point.y - spot.y;
            let along = Vec3::new(point.x - spot.x, 0.0, point.z - spot.z);
            let plays_like = if easy {
                self.range_preview.as_ref().and_then(exact_plays_like)
            } else {
                read(
                    point,
                    if along.length() > MIN_AIM_POINT_M {
                        along.normalized()
                    } else {
                        aim
                    },
                )
            };
            (Vec2::new(flat(point), rise).length(), rise, plays_like)
        });
        HudView {
            mode,
            bag_index: bag::ids()
                .iter()
                .position(|&id| id == club)
                .map_or(-1, |index| index as i64),
            face_half_width_m: face.face_half_width_m,
            face_height_m: face.face_height_m,
            face_is_wood: bag::group(club) == Group::Woods,
            putting: club == ClubId::Putter,
            wind_mph: if felt_speed < CALM_MPS {
                0
            } else {
                (felt_speed / MPH).round() as i64
            },
            felt_wind_mps: felt,
            flag_wind_mps: wind.mean_mps + wind.gust_mps,
            target_distance_m: flat(situation.target),
            plays_like_m: if easy {
                preview.and_then(exact_plays_like)
            } else {
                read(self.preview_target(), aim)
            },
            nominal_carry_m: preview
                .filter(|_| easy)
                .and_then(|preview| finite(preview.carry_to_target_m).or(finite(preview.carry_m))),
            stock_carry_m: self.stock_carry_m(),
            aim_distance_m: state
                .aim_point
                .map(|point| flat(Vec3::new(point.x, 0.0, point.y))),
            range_distance_m: range.map(|(distance, _, _)| distance),
            range_rise_m: range
                .filter(|_| mode != Mode::Tour)
                .map(|(_, rise, _)| rise),
            range_plays_like_m: range.and_then(|(_, _, plays_like)| plays_like),
            nominal_roll_m: preview
                .filter(|_| easy)
                .and_then(|preview| finite(preview.roll_m)),
            putt_line: preview.map_or_else(Vec::new, |preview| preview.putt_line.clone()),
        }
    }
}

/// Easy's plays-like distance: the preview's, unrounded. None within half a metre of the
/// distance itself.
fn exact_plays_like(preview: &Preview) -> Option<Real> {
    finite(preview.plays_like_m)
        .filter(|plays_like| (plays_like - preview.target_distance_m).abs() >= EXACT_PLAYS_LIKE_M)
}

fn finite(value: Real) -> Option<Real> {
    value.is_finite().then_some(value)
}
