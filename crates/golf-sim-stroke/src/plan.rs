//! The caddie's plan for a stroke to a target: the shot type, the club, and the swing length.
//! Every distance comes from a centred, on-time swing with no noise, played to rest in the
//! world's mean air over the course's own ground, so the lie, the wind, the climb, the air and
//! the roll each count once. The plan aims the rest point at the target.
//!
//! The shot type comes first, from the lie and the ground between the ball and the target:
//! - on the green, or on the fringe with the target on the green: a putt, unless the fringe
//!   stops it;
//! - near the green, with at least as much green as ground short of it: a chip, or when even
//!   its shortest swing runs past, a softer chip or a putt;
//! - otherwise, when the sand wedge needs `NEAR_FULL` of a swing or more: a full swing;
//! - otherwise a pitch with the sand wedge.
//!
//! A full swing takes the shortest club whose full swing reaches the target, as a caddie hands
//! it over, and the swing length then trims it to the distance. The pitch and the chip play the
//! player's slot for the shot type, and the swing length fits it. When no club reaches and the
//! caddie may choose the target, he judges the full swings by where they come to rest, roll
//! included, and lays up or takes a line to the open side when the farthest one runs into
//! trouble.
//!
//! From heavy grass only a full wedge is played, never a chip or a pitch. When the target is
//! beyond its reach and the caddie may choose the target, he hacks out to the playable ground in
//! reach that leaves the shortest way to the target. With none in reach he names a drop with a
//! penalty and hacks toward the nearest playable ground.
//!
//! In a bunker, the sand wedge splashes it within `SPLASH_RANGE_M` when the splash gets there and
//! its flight from the lie gets out of the sand. When it stays in, the caddie opens the face all
//! the way, then takes the lob wedge's splash. When none gets out toward the target, he splashes
//! out along another line, within `ESCAPE_TURN_MAX_DEG` and then all the way round; a target the
//! player chose takes the splash at it. Otherwise a club is picked clean when the ball sits up or
//! level, the face of the bunker on the line is below the club's launch, and the ball has room
//! behind it for the strike. A buried lie or no such club calls for a wedge out, at the target or,
//! when the caddie may choose, to playable ground. Failing a wedge, the sand wedge's face opens and
//! splashes over the lowest lip.
//!
//! The caddie (`advise`) plans with the same rules from estimates: his read of the target and the
//! player's yardage chart in place of the stroke played to rest. He putts from the fringe by a
//! rule, because he does not play the putt to see whether it gets there.

use std::collections::BTreeMap;

use golf_sim_base::{
    ClubId, Real, Seed, Surface, Vec2, Vec3, fm,
    num::{clampf, deg_to_rad, inverse_lerp, lerpf, roundi, snappedf},
    sort::sort_custom,
};
use golf_sim_conditions::{
    lies::{BallLie, Sit},
    world::World,
};
use golf_sim_physics::{
    facade as sim,
    samplers::GroundSampler,
    values::{EndReason, ShotResult},
};

use crate::{
    address::{Address, Setting},
    bag::{self, Group},
    caddie::{
        self, CaddieRead, Escape, FRINGE_PUTT_M, SPLASH_RANGE_M, ShotKind, Term, is_equal_approx,
    },
    chart::{self, Chart, MARKS, Row},
    delivery::{DeliveryInput, speed_fraction},
    stroke::{self, StrokeInput},
    tuning as t,
};

/// A sand wedge swing at least this long is a full swing. Shorter is a pitch.
const NEAR_FULL: Real = 0.8;
/// A chip is a stroke of at most this length, from at most `CHIPPING_OFF_GREEN_M` short of the green.
const CHIPPING_M: Real = 35.0;
const CHIPPING_OFF_GREEN_M: Real = 12.0;
/// A chip with at least this many times as much green as ground short of it runs out with the
/// pitching wedge. With less green the sand wedge lands it softer.
const CHIPPING_RUN_SHARE: Real = 2.0;
/// The clubs a chip may use, from the one that runs farthest to the softest.
const CHIPPING_CLUBS: [ClubId; 3] = [ClubId::PitchingWedge, ClubId::SandWedge, ClubId::LobWedge];
/// When a chip's shortest swing runs past the target, the putter may roll the ball through at
/// most this much first cut or fringe before the green.
const PUTT_THROUGH_M: Real = 3.0;
/// A stroke from sand must clear the bunker's face within this far, read every this many metres
/// so the narrow, steep part of the lip counts, by this margin under the club's launch.
const BUNKER_FACE_M: Real = 15.0;
const BUNKER_FACE_STEP_M: Real = 0.25;
const BUNKER_MARGIN_DEG: Real = 4.0;
/// The club first enters the sand this far behind the ball. Sand that rises more than this there
/// leaves no room for the strike.
const SAND_ENTRY_BACK_M: Real = 0.35;
const SAND_BANK_RISE_M: Real = 0.05;
/// The clubs no bunker shot is played with.
const WOODS_OFF_THE_SAND: [ClubId; 3] = [ClubId::Driver, ClubId::Wood3, ClubId::Hybrid];
/// A plan is fitted when the rest point is within this share of the distance, or within
/// `FIT_CLOSE_M`, of the target.
const FIT_SHARE: Real = 0.015;
const FIT_CLOSE_M: Real = 0.25;
/// Strokes the fit plays at most for one club and setup.
const FIT_TRIES: usize = 8;
/// The meter's fine step, which the planned mark snaps to.
const MARK_STEP: Real = 0.01;
/// A putt at the cup is hit to finish this far past it.
const PUTT_PAST_M: Real = 0.3;
const NEAR_CUP_M: Real = 1.0;
/// The ground between the ball and the target is read every this many metres.
const LINE_STEP_M: Real = 0.5;
/// The clubs a full swing may use, longest first. The driver only from a peg.
const FULL_CLUBS: [ClubId; 12] = [
    ClubId::Driver,
    ClubId::Wood3,
    ClubId::Hybrid,
    ClubId::Iron4,
    ClubId::Iron5,
    ClubId::Iron6,
    ClubId::Iron7,
    ClubId::Iron8,
    ClubId::Iron9,
    ClubId::PitchingWedge,
    ClubId::GapWedge,
    ClubId::SandWedge,
];

/// The wedges a caddie hands over to hack out of heavy grass or sand.
const HACK_CLUBS: [ClubId; 2] = [ClubId::SandWedge, ClubId::LobWedge];
/// The wedges a splash may use, the most loft last.
const SPLASH_CLUBS: [ClubId; 2] = [ClubId::SandWedge, ClubId::LobWedge];
/// From heavy grass or sand a shorter swing than this does not take the club through.
const HACK_MIN_SWING: Real = 0.8;
/// The bail-out is looked for this far either side of the line to the target, in these steps.
const ESCAPE_TURN_MAX_DEG: Real = 90.0;
const ESCAPE_TURN_STEP_DEG: Real = 10.0;
const ESCAPE_STEP_M: Real = 1.0;
/// Playable ground counts where this much of it runs along the line, so a sliver does not.
const ESCAPE_PATCH_M: Real = 4.0;
/// A hack-out aims this far into the playable ground when it reaches, so one that comes up a
/// little short still gets out.
const ESCAPE_INTO_M: Real = 10.0;
/// A hack-out's rest needs this much playable ground past it, for one that runs long.
const ESCAPE_PAST_M: Real = 6.0;
/// From heavy grass, a hack-out's rest also needs playable ground this far either side of its
/// line: a wedge from heavy grass starts a few degrees off line and the wind moves it.
const ESCAPE_WIDE_M: Real = 5.0;
/// With no playable ground in reach, the caddie looks this much farther for the nearest.
const ESCAPE_LOOK_M: Real = 40.0;
/// A canopy at this height over the ground is woods, which a hack-out does not go into.
const ESCAPE_CANOPY_M: Real = 3.0;
/// A full swing that falls short of the target is judged by where it comes to rest. Its roll-out
/// is clear when playable ground runs from `LAY_UP_SHORT_M` before it lands to `LAY_UP_PAST_M`
/// past its rest, `LAY_UP_WIDE_M` either side, read every `LAY_UP_STEP_M`.
const LAY_UP_SHORT_M: Real = 5.0;
const LAY_UP_PAST_M: Real = 10.0;
const LAY_UP_WIDE_M: Real = 10.0;
const LAY_UP_STEP_M: Real = 2.5;
/// The lines tried for a lay-up, in degrees left of the aim, nearest the aim first.
const LAY_UP_TURNS_DEG: [Real; 7] = [0.0, -2.0, 2.0, -4.0, 4.0, -6.0, 6.0];
/// A crosswind moves the ball a yard per mph for each 100 yards of carry, as a caddie reckons it:
/// this many metres per metre of carry for each m/s across the line. A full swing aims off by it.
const DRIFT_PER_MPS: Real = 1.0 / 44.704;
/// A lay-up's line is clear only when it rests on short grass, not in the rough beside it.
const LAY_UP_REST: [Surface; 4] = [
    Surface::Fairway,
    Surface::FirstCut,
    Surface::Fringe,
    Surface::Green,
];
/// A lay-up takes the farthest club or one of the next few, at most this many in all.
const LAY_UP_CLUBS: usize = 4;
/// A caddie carries a ball this far onto a green past rough before it: the 5 yd his read is
/// rounded to.
const CARRY_ON_M: Real = 5.0 * caddie::YARD;
/// The mown grass round a green, and the ground before it that holds a ball landing in it.
const COLLAR: [Surface; 2] = [Surface::Fringe, Surface::FirstCut];
const HOLDS: [Surface; 3] = [Surface::Rough, Surface::DeepRough, Surface::Bunker];

const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);

/// How good a line out of heavy grass is, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// It rests deep in playable ground with room past it and either side.
    Room,
    /// It rests in playable ground, without that room.
    Narrow,
    /// It does not reach playable ground.
    Short,
}

/// How clear a lay-up's roll-out is, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clearance {
    Clear,
    Narrow,
    Trouble,
}

/// A full swing short of the target on one line: where the plan expects it to rest, and how
/// clear its roll-out is.
#[derive(Clone)]
struct LayUp {
    club: ClubId,
    played: Try,
    turn_deg: Real,
    /// Where the line reaches the distance the stroke goes, where it rests once aimed off.
    point: Vec3,
    clearance: Clearance,
    /// The flat distance the rest leaves to the target.
    left_m: Real,
}

/// A line a hack-out may take, and where it rests on it.
#[derive(Clone)]
struct WayOut {
    point: Vec3,
    surface: Surface,
    rank: Rank,
    /// Lower is better: the way left to the target for `Room`, minus the depth in playable
    /// ground for `Narrow`, the steps to playable ground for `Short`.
    score: Real,
    turn: i64,
}

impl WayOut {
    /// The reference's order of lines, best first. Lines it calls equal keep the order its sort
    /// leaves them in.
    fn better(&self, other: &Self) -> bool {
        if self.rank != other.rank {
            return self.rank < other.rank;
        }
        if self.score != other.score {
            return self.score < other.score;
        }
        self.turn < other.turn
    }
}

/// A line out of the sand and the wedge and setup that play it.
#[derive(Clone)]
struct SandExit {
    line: WayOut,
    club: ClubId,
    setup: Address,
}

/// What the lines out of a bunker read beyond the ground: the face on each line, kept as it is
/// first read, the steepest face the wedge clears, and whether lines go by their face alone.
struct SandLines<'f> {
    faces: &'f mut Faces,
    limit: Real,
    lowest_face: bool,
    /// The lines turn this far either side of the aim.
    turn_max_deg: Real,
}

/// The face of the bunker on each turn from the aim, in the order each was first read.
struct Faces(Vec<(i64, Real)>);

/// The ground a hack-out may go to.
fn playable(surface: Surface) -> bool {
    caddie::playable(surface).is_some()
}

/// Whether a stroke came to rest on playable ground, in bounds and not lost.
fn rests_in_play(world: &World<'_>, shot: &ShotResult) -> bool {
    shot.end_reason == EndReason::Rest
        && playable(shot.rest_surface)
        && world.legal().is_none_or(|legal| {
            !legal.out_of_bounds(shot.rest_position, sim::standard_ball().radius_m)
                && !legal.in_lost_ball_zone(shot.rest_position)
        })
}

/// What the plan reads: the world, the ball, the aim, the player's Stock for each club, and the
/// player's tuned shot-type slots.
pub struct Ask<'a, 'w> {
    pub world: &'a World<'w>,
    pub lie: BallLie,
    /// The horizontal unit direction to play along.
    pub aim: Vec3,
    pub target: Vec3,
    /// The player's Stock by club. A club with none plays the built-in one.
    pub stocks: BTreeMap<ClubId, Address>,
    /// The setup the player stored for a shot type. A shot type with none steps the club's Stock.
    pub shots: BTreeMap<ShotKind, Address>,
    /// True when the caddie may choose where a hack-out goes.
    pub choose_way_out: bool,
}

/// The caddie's choice for one stroke to a target.
#[derive(Clone, Debug, PartialEq)]
pub struct ShotPlan {
    pub kind: ShotKind,
    pub club: ClubId,
    /// The setup to play. Its swing length is the mark on the meter.
    pub address: Address,
    /// The flat distance from the ball to the target.
    pub target_m: Real,
    /// Where the planned stroke comes to rest, along the aim.
    pub finish_m: Real,
    /// Where it first lands, along the aim. NaN for a stroke that rolls from the start.
    pub carry_m: Real,
    /// The point planned to.
    pub target: Vec3,
    /// The turn left of the line, in radians, that a full swing is aimed for the crosswind, so the
    /// wind brings it back. The line runs to the ground the caddie chose, or along the aim asked.
    pub aim_off_rad: Real,
    pub escape: Escape,
}

/// One stroke the plan played, or the caddie read from the chart: its club, shot type and fitted
/// setup, and where it landed and came to rest along the aim.
#[derive(Clone, Debug, PartialEq)]
pub struct Try {
    pub club: ClubId,
    pub kind: ShotKind,
    pub address: Address,
    pub finish_m: Real,
    pub carry_m: Real,
    /// From sand: the stroke came to rest on playable ground, in bounds and not lost.
    pub playable_rest: bool,
    /// The flat line the stroke was played or read along. The reference does not record it, so
    /// a recorded stroke holds zero.
    pub aim: Vec3,
}

/// The plan for `ask`, and every stroke it played on the way, in order.
pub fn plan(ask: &Ask<'_, '_>) -> (ShotPlan, Vec<Try>) {
    let (plan, tries, _, _) = run(ask, None, None);
    (plan, tries)
}

/// The caddie's plan for `ask`: the same planner, but every distance comes from his read of the
/// stroke and the player's `chart`, and no stroke of the day is played. It returns the plan, every
/// stroke it read or played on the way, in order, and the read the plan carries. A stroke read
/// from the chart comes after the chart marks it played.
pub fn advise(ask: &Ask<'_, '_>, chart: &mut Chart) -> (ShotPlan, Vec<Try>, CaddieRead) {
    let read = caddie::read(ask.world, &ask.lie, ask.aim, ask.target, &Term::ALL, None);
    let caddie = Caddie {
        chart,
        read,
        shot_reads: Vec::new(),
        sand_escape: false,
    };
    let (plan, tries, _, read) = run(ask, None, Some(caddie));
    (
        plan,
        tries,
        read.expect("an advised plan carries the caddie's read"),
    )
}

/// A replay asked the planner for a stroke that `strokes` does not hold next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Diverged {
    /// The index of the first stroke asked for that differs from the given one.
    pub at: usize,
}

/// The plan for `ask` made from `strokes` in place of the strokes it would play: each stroke the
/// planner asks for, in order, must be the given stroke's club and setup, and rests where that
/// one did. It checks the planner's choices apart from the physics of the strokes it plays.
pub fn replay(ask: &Ask<'_, '_>, strokes: &[Try]) -> Result<(ShotPlan, Vec<Try>), Diverged> {
    let (plan, tries, diverged, _) = run(ask, Some(strokes), None);
    match diverged {
        Some(at) => Err(Diverged { at }),
        None if tries.len() != strokes.len() => Err(Diverged { at: tries.len() }),
        None => Ok((plan, tries)),
    }
}

/// The plan, its strokes, where a replay diverged, and the caddie's read of the plan's shot.
type Run = (ShotPlan, Vec<Try>, Option<usize>, Option<CaddieRead>);

fn run(ask: &Ask<'_, '_>, strokes: Option<&[Try]>, caddie: Option<Caddie<'_>>) -> Run {
    let mut planner = Planner {
        ask,
        aim: ask.aim,
        target: ask.target,
        strokes,
        diverged: None,
        tries: Vec::new(),
        caddie,
    };
    let mut plan = planner.plan();
    let chosen = plan.target.is_finite();
    if !chosen {
        plan.target = ask.target;
    }
    if plan.kind == ShotKind::Full {
        plan.aim_off_rad = aim_off(ask, &plan, chosen);
    }
    let read = planner
        .caddie
        .as_mut()
        .map(|caddie| caddie.read_for(ask, ask.aim, ask.target, plan.kind));
    (plan, planner.tries, planner.diverged, read)
}

/// The caddie's side of a plan: the player's chart, and his read of the stroke in play.
struct Caddie<'c> {
    chart: &'c mut Chart,
    /// The read to the target in play, made before a shot type is chosen.
    read: CaddieRead,
    /// The reads of the shot types that read their own lie, each made the first time it is needed.
    shot_reads: Vec<(ShotKind, CaddieRead)>,
    /// A wedge or splash out of the sand to a way out, which reads the sand.
    sand_escape: bool,
}

impl Caddie<'_> {
    /// The read a stroke of `kind` goes by. From the sand, and for a chip or pitch from the short
    /// rough, it is a read of that shot, or of a splash for a sand escape from a lie that is not
    /// buried; otherwise the read made before the shot was chosen.
    fn read_for(
        &mut self,
        ask: &Ask<'_, '_>,
        aim: Vec3,
        target: Vec3,
        kind: ShotKind,
    ) -> CaddieRead {
        let lie = &ask.lie;
        if lie.surface != Surface::Bunker
            && !caddie::short_grass_shot(lie.surface, self.read.measured_m, Some(kind))
        {
            return self.read.clone();
        }
        let read_kind = if self.sand_escape && lie.sit != Sit::Down {
            ShotKind::Bunker
        } else {
            kind
        };
        if let Some((_, read)) = self.shot_reads.iter().find(|(at, _)| *at == read_kind) {
            return read.clone();
        }
        let read = caddie::read(ask.world, lie, aim, target, &Term::ALL, Some(read_kind));
        self.shot_reads.push((read_kind, read.clone()));
        read
    }
}

/// The level practice ground a chart row is played on: a lie of `from` onto ground of `onto` with
/// a green speed, starting `receiver_m` ahead.
#[derive(Clone, Copy)]
struct Level {
    from: Surface,
    sit: Sit,
    onto: Surface,
    stimp_m: Real,
    receiver_m: Real,
}

struct Planner<'p, 'a, 'w, 'c> {
    ask: &'p Ask<'a, 'w>,
    /// The aim and target in play: the ask's, or a hack-out's toward the ground it goes to.
    aim: Vec3,
    target: Vec3,
    /// The strokes a replay takes in place of playing them.
    strokes: Option<&'p [Try]>,
    /// The index of the first stroke a replay asked for that was not the given one.
    diverged: Option<usize>,
    tries: Vec<Try>,
    /// The caddie's chart and read, for a plan without strokes of the day.
    caddie: Option<Caddie<'c>>,
}

impl Planner<'_, '_, '_, '_> {
    fn plan(&mut self) -> ShotPlan {
        let ask = self.ask;
        let spot = ask.lie.spot;
        let distance = flat(self.target, spot);
        let on_green = self.surface_at(self.target) == Surface::Green;
        let surface = ask.lie.surface;
        if surface == Surface::Green || (surface == Surface::Fringe && on_green) {
            let putt = self.putt(distance);
            // The fringe's longer grass can stop a putt short, and then the ball is chipped.
            // The caddie does not play the putt to see; he putts through a short enough fringe.
            let gets_there = if self.caddie.is_some() {
                self.short_of_green(distance) <= FRINGE_PUTT_M
            } else {
                putt.finish_m >= distance * (1.0 - FIT_SHARE)
            };
            if surface == Surface::Green || gets_there {
                return putt;
            }
        }
        match surface {
            Surface::Bunker => return self.bunker(distance),
            Surface::DeepRough => return self.escape(distance),
            _ => {}
        }
        let short_of_green = if on_green && distance <= CHIPPING_M {
            self.short_of_green(distance)
        } else {
            Real::INFINITY
        };
        if short_of_green <= CHIPPING_OFF_GREEN_M && distance - short_of_green >= short_of_green {
            let club = if distance - short_of_green >= CHIPPING_RUN_SHARE * short_of_green {
                ClubId::PitchingWedge
            } else {
                ClubId::SandWedge
            };
            let mut chip = self.chip(club, distance);
            if club == ClubId::PitchingWedge && chip.carry_m < short_of_green {
                // The pitching wedge would land short of the green and run through the long grass.
                chip = self.chip(ClubId::SandWedge, distance);
            }
            if chip.finish_m > distance * (1.0 + FIT_SHARE) {
                return self.softer_chip(chip, distance, short_of_green);
            }
            return chip;
        }
        let clubs: Vec<ClubId> = FULL_CLUBS
            .into_iter()
            .filter(|&club| club != ClubId::Driver || ask.lie.is_teed())
            .collect();
        match self.full_or_pitch(distance, &clubs, None) {
            Pick::Plan(plan) => plan,
            Pick::Farthest(club, full) if ask.choose_way_out => {
                self.lay_up(distance, &clubs, club, full)
            }
            Pick::Farthest(club, full) => plan_from(ShotKind::Full, club, &full, distance),
        }
    }

    /// No club's full swing gets to the target and the caddie chooses where it goes, so he judges
    /// each by where it comes to rest. He keeps the farthest club on the aim when its roll-out is
    /// clear. Otherwise he takes the first club, of the farthest and the next down the bag up to
    /// `LAY_UP_CLUBS`, with a clear line in `LAY_UP_TURNS_DEG`: the line nearest the aim, and of
    /// two as near, the one that leaves less to the target. With no clear line he keeps the
    /// farthest club on the aim, unless it rests in trouble and another line does not. A chosen
    /// line's plan targets the point of its line at the stroke's distance, which the golfer then
    /// aims at, and the wind takes the ball to its rest.
    fn lay_up(
        &mut self,
        distance: Real,
        clubs: &[ClubId],
        farthest: ClubId,
        first: Try,
    ) -> ShotPlan {
        let straight = self.lay_up_line(farthest, first.clone(), 0.0);
        if straight.clearance == Clearance::Clear {
            return plan_from(ShotKind::Full, farthest, &first, distance);
        }
        let start = clubs
            .iter()
            .position(|&club| club == farthest)
            .expect("the farthest club is one of the clubs");
        let mut fallback: Option<LayUp> = None;
        for (i, &club) in clubs
            .iter()
            .enumerate()
            .take((start + LAY_UP_CLUBS).min(clubs.len()))
            .skip(start)
        {
            let stock = self.stock(club);
            let on_aim = if i == start {
                first.clone()
            } else {
                self.play(club, &stock, ShotKind::Full)
            };
            let mut clear: Option<LayUp> = None;
            for turn in LAY_UP_TURNS_DEG {
                if clear
                    .as_ref()
                    .is_some_and(|kept| turn.abs() > kept.turn_deg.abs())
                {
                    break;
                }
                let line = if i == start && turn == 0.0 {
                    straight.clone()
                } else {
                    let played = if turn != 0.0 && self.caddie.is_none() {
                        let direction = self.aim.rotated(UP, deg_to_rad(turn));
                        let point = self.ask.lie.spot + direction * distance;
                        self.turned_to(point, |planner| planner.play(club, &stock, ShotKind::Full))
                    } else {
                        on_aim.clone()
                    };
                    self.lay_up_line(club, played, turn)
                };
                if line.clearance == Clearance::Clear {
                    if clear.as_ref().is_none_or(|kept| line.left_m < kept.left_m) {
                        clear = Some(line);
                    }
                } else if straight.clearance == Clearance::Trouble
                    && line.clearance == Clearance::Narrow
                    && fallback
                        .as_ref()
                        .is_none_or(|kept| line.left_m < kept.left_m)
                {
                    fallback = Some(line);
                }
            }
            if let Some(line) = clear {
                return lay_up_plan(&line);
            }
        }
        match fallback {
            Some(line) => lay_up_plan(&line),
            None => plan_from(ShotKind::Full, farthest, &first, distance),
        }
    }

    /// Where `played`, swung `turn_deg` left of the aim, comes to rest along its line, and how
    /// clear its roll-out is. The golfer aims it off for the crosswind, so it rests on the line.
    fn lay_up_line(&self, club: ClubId, played: Try, turn_deg: Real) -> LayUp {
        let mut line = LayUp {
            club,
            turn_deg,
            point: Vec3::ZERO,
            clearance: Clearance::Trouble,
            left_m: Real::INFINITY,
            played,
        };
        if !line.played.finish_m.is_finite() {
            return line;
        }
        let spot = self.ask.lie.spot;
        let finish = line.played.finish_m;
        let direction = self.aim.rotated(UP, deg_to_rad(turn_deg));
        let side = direction.cross(UP);
        let rest = self.on_ground(spot + direction * finish);
        line.point = rest;
        line.left_m = flat(rest, self.target);
        if !self.lies_clear(rest) {
            return line;
        }
        line.clearance = Clearance::Narrow;
        if !LAY_UP_REST.contains(&self.surface_at(rest)) {
            return line;
        }
        let landing = if line.played.carry_m.is_finite() {
            line.played.carry_m
        } else {
            line.played.finish_m
        };
        let from = (landing - LAY_UP_SHORT_M).max(0.0);
        let wide = roundi(LAY_UP_WIDE_M / LAY_UP_STEP_M);
        let steps = fm::floor((line.played.finish_m + LAY_UP_PAST_M - from) / LAY_UP_STEP_M) as i64;
        for i in 0..=steps {
            let at = spot + direction * (from + i as Real * LAY_UP_STEP_M);
            for k in -wide..=wide {
                if !self.lies_clear(at + side * (k as Real * LAY_UP_STEP_M)) {
                    return line;
                }
            }
        }
        line.clearance = Clearance::Clear;
        line
    }

    /// Whether a ball at `point` lies on playable ground, out of the woods, in bounds, and out of
    /// penalty areas and lost-ball zones.
    fn lies_clear(&self, point: Vec3) -> bool {
        let ground = self.ask.world.ground();
        let sample = ground.sample_ground(point.x, point.z);
        playable(sample.surface)
            && ground.canopy_density(Vec3::new(
                point.x,
                sample.height_m + ESCAPE_CANOPY_M,
                point.z,
            )) <= 0.0
            && self.ask.world.legal().is_none_or(|legal| {
                legal.penalty_at(point, 0.0).is_none()
                    && !legal.out_of_bounds(point, 0.0)
                    && !legal.in_lost_ball_zone(point)
            })
    }

    fn putt(&mut self, distance: Real) -> ShotPlan {
        let past = self.putt_past();
        let stock = self.stock(ClubId::Putter);
        self.fitted(
            ShotKind::Putt,
            ClubId::Putter,
            &stock,
            distance,
            distance + past,
            None,
        )
    }

    fn chip(&mut self, club: ClubId, distance: Real) -> ShotPlan {
        let setup = self.shot_setup(ShotKind::Chip, club);
        self.fitted(ShotKind::Chip, club, &setup, distance, distance, None)
    }

    /// The chip's shortest swing still runs past the target. A softer wedge chips it, or from the
    /// first cut or the fringe at the green's edge the putter rolls it through, whichever rests
    /// nearest the target.
    fn softer_chip(&mut self, chip: ShotPlan, distance: Real, short_of_green: Real) -> ShotPlan {
        let softer = CHIPPING_CLUBS
            .iter()
            .position(|&club| club == chip.club)
            .map_or(0, |at| at + 1);
        let mut options: Vec<ShotPlan> = CHIPPING_CLUBS[softer..]
            .iter()
            .map(|&club| self.chip(club, distance))
            .collect();
        if matches!(self.ask.lie.surface, Surface::FirstCut | Surface::Fringe)
            && short_of_green <= PUTT_THROUGH_M
        {
            options.push(self.putt(distance));
        }
        let mut best = chip;
        for option in options {
            if (option.finish_m - distance).abs() < (best.finish_m - distance).abs() {
                best = option;
            }
        }
        best
    }

    fn putt_past(&self) -> Real {
        let world = self.ask.world;
        match world.cup_position() {
            Some(cup) if world.has_cup() && flat(self.target, cup) < NEAR_CUP_M => PUTT_PAST_M,
            _ => 0.0,
        }
    }

    /// The shortest of `clubs`, longest first, whose full swing reaches the target, trimmed to
    /// it. When that is the sand wedge on less than `NEAR_FULL` of a swing, the stroke is a pitch.
    /// From sand, `sand_face` is the face on the line, and the lob wedge pitches only over a face
    /// it clears.
    fn full_or_pitch(&mut self, distance: Real, clubs: &[ClubId], sand_face: Option<Real>) -> Pick {
        // Each club's full swing, in the order the search played them; the longest comes first.
        let mut full: Vec<(usize, Try)> = Vec::new();
        let pick = shortest_reaching(
            clubs.len(),
            &mut |i| {
                if let Some((_, played)) = full.iter().find(|(at, _)| *at == i) {
                    return played.finish_m;
                }
                let stock = self.stock(clubs[i]);
                let played = self.play(clubs[i], &stock, ShotKind::Full);
                let finish = played.finish_m;
                full.push((i, played));
                finish
            },
            distance * (1.0 - FIT_SHARE),
        );
        let Some(pick) = pick else {
            let mut farthest = &full[0];
            for entry in &full {
                if entry.1.finish_m > farthest.1.finish_m {
                    farthest = entry;
                }
            }
            return Pick::Farthest(clubs[farthest.0], farthest.1.clone());
        };
        let first = full
            .into_iter()
            .find(|(at, _)| *at == pick)
            .map(|(_, played)| played);
        let club = clubs[pick];
        let first_address = first.as_ref().map(|played| played.address.clone());
        let stock = self.stock(club);
        let mut plan = self.fitted(ShotKind::Full, club, &stock, distance, distance, first);
        if club == ClubId::SandWedge && plan.address.swing_length < NEAR_FULL {
            let pitch = self.pitch_setup(ClubId::SandWedge);
            let charted_rough = self.caddie.is_some()
                && caddie::short_grass_shot(self.ask.lie.surface, distance, Some(ShotKind::Pitch));
            if first_address.is_none_or(|first| !pitch.same_as(&first)) || charted_rough {
                plan = self.fitted(
                    ShotKind::Pitch,
                    ClubId::SandWedge,
                    &pitch,
                    distance,
                    distance,
                    None,
                );
            }
            plan.kind = ShotKind::Pitch;
            if plan.finish_m > distance * (1.0 + FIT_SHARE)
                && sand_face.is_none_or(|face| face <= self.clears(ClubId::LobWedge))
            {
                // The sand wedge's shortest swing still flies too far, so the lob wedge pitches it.
                let setup = self.pitch_setup(ClubId::LobWedge);
                let lob = self.fitted(
                    ShotKind::Pitch,
                    ClubId::LobWedge,
                    &setup,
                    distance,
                    distance,
                    None,
                );
                if (lob.finish_m - distance).abs() < (plan.finish_m - distance).abs() {
                    return Pick::Plan(lob);
                }
            }
        }
        Pick::Plan(plan)
    }

    /// The plan of one club and setup with the swing length fitted so the stroke rests at
    /// `want_m`.
    fn fitted(
        &mut self,
        kind: ShotKind,
        club: ClubId,
        setup: &Address,
        distance: Real,
        want_m: Real,
        first: Option<Try>,
    ) -> ShotPlan {
        let fit = self.fit(kind, club, setup, want_m, first, 0.0);
        plan_from(kind, club, &fit.nearest, distance)
    }

    /// The strokes of one club and setup with the swing length fitted so the stroke rests at
    /// `want_m`, swung no shorter than `min_length`. The rest distance goes about with a power of
    /// the club's speed. The fit learns that power from the last two strokes, starting from the
    /// square. Where a bounce makes the distance jump, the guess leaves the strokes that fell
    /// either side of the target, and the fit halves them instead.
    fn fit(
        &mut self,
        kind: ShotKind,
        club: ClubId,
        setup: &Address,
        want_m: Real,
        first: Option<Try>,
        min_length: Real,
    ) -> Fit {
        let putter = bag::group(club) == Group::Putter;
        let [low, high] = Setting::SwingLength.range(club);
        let low = low.max(min_length);
        let mut last = first.unwrap_or_else(|| self.play(club, setup, kind));
        let mut before: Option<Try> = None;
        let mut nearest = last.clone();
        let mut nearest_playable: Option<Try> = None;
        let mut short: Option<Try> = None;
        let mut long: Option<Try> = None;
        let mut exponent: Real = 2.0;
        // The caddie reads a chip or pitch from the short rough off the same grass, where a short
        // swing can go nowhere. He then splits the difference with a longer swing he has read,
        // where a played fit stops.
        // A chip or pitch fit aims at the target itself, so `want_m` is its distance.
        let charted_rough = self.caddie.is_some()
            && caddie::short_grass_shot(self.ask.lie.surface, want_m, Some(kind));
        let off = |played: &Try| (played.finish_m - want_m).abs();
        for k in 0..FIT_TRIES {
            if off(&last) < off(&nearest) {
                nearest = last.clone();
            }
            // The caddie's estimates know nothing of where a ball rests, so he takes the nearest.
            if (last.playable_rest || self.caddie.is_some())
                && nearest_playable
                    .as_ref()
                    .is_none_or(|kept| off(&last) < off(kept))
            {
                nearest_playable = Some(last.clone());
            }
            let length = last.address.swing_length;
            if last.finish_m < want_m
                && short
                    .as_ref()
                    .is_none_or(|s| length > s.address.swing_length)
            {
                short = Some(last.clone());
            }
            if last.finish_m >= want_m
                && long
                    .as_ref()
                    .is_none_or(|l| length < l.address.swing_length)
            {
                long = Some(last.clone());
            }
            if close(&last, want_m)
                || (last.finish_m <= 0.0 && (!charted_rough || long.is_none()))
                || k == FIT_TRIES - 1
            {
                break;
            }
            let speed = speed_fraction(length, putter);
            if let Some(before) = before.as_ref().filter(|_| last.finish_m > 0.0) {
                let speed_before = speed_fraction(before.address.swing_length, putter);
                if before.finish_m > 0.0
                    && !is_equal_approx(speed, speed_before)
                    && !is_equal_approx(last.finish_m, before.finish_m)
                {
                    exponent = clampf(
                        fm::log(last.finish_m / before.finish_m) / fm::log(speed / speed_before),
                        0.75,
                        4.0,
                    );
                }
            }
            let mut next = length;
            if last.finish_m > 0.0 {
                let wanted = speed * fm::pow(want_m / last.finish_m, 1.0 / exponent);
                next = clampf(snappedf(power_for(wanted, putter), MARK_STEP), low, high);
            }
            if let (Some(short), Some(long)) = (&short, &long) {
                let lo = short.address.swing_length;
                let hi = long.address.swing_length;
                if hi - lo <= MARK_STEP * 1.5 {
                    break;
                }
                if next <= lo || next >= hi {
                    next = snappedf((lo + hi) * 0.5, MARK_STEP);
                }
            }
            if is_equal_approx(next, length) {
                break;
            }
            let address = setup.clone().with_value(Setting::SwingLength, next);
            before = Some(std::mem::replace(
                &mut last,
                self.play(club, &address, kind),
            ));
        }
        Fit {
            nearest,
            nearest_playable,
        }
    }

    /// A stroke from a bunker: a splash near the green, a club picked clean when the lie and the
    /// face allow one, and a wedge or a splash out otherwise.
    fn bunker(&mut self, distance: Real) -> ShotPlan {
        let face = self.sand_face(self.aim);
        let mut faces = Faces(vec![(0, face)]);
        if distance <= SPLASH_RANGE_M {
            let mut first = None;
            for (club, setup) in self.splash_options() {
                let splash = self.fitted(ShotKind::Bunker, club, &setup, distance, distance, None);
                if splash.finish_m < distance * (1.0 - FIT_SHARE) {
                    break;
                }
                if self.gets_out(club, &splash.address) {
                    return splash;
                }
                first.get_or_insert(splash);
            }
            if let Some(first) = first {
                // The player chose the target, so the splash goes at it. The caddie splashes out
                // another way.
                if !self.ask.choose_way_out {
                    return first;
                }
                if let Some(out) = self.splash_escape(&mut faces) {
                    return out;
                }
            }
        }
        if self.ask.lie.sit != Sit::Down && face.is_finite() {
            let clubs: Vec<ClubId> = FULL_CLUBS
                .into_iter()
                .filter(|club| !WOODS_OFF_THE_SAND.contains(club) && face <= self.clears(*club))
                .collect();
            if !clubs.is_empty() {
                match self.full_or_pitch(distance, &clubs, Some(face)) {
                    Pick::Plan(plan) => return plan,
                    // No club reaches. The farthest is swung in full only when it gets out.
                    Pick::Farthest(club, full) if full.playable_rest || self.caddie.is_some() => {
                        return plan_from(ShotKind::Full, club, &full, distance);
                    }
                    Pick::Farthest(..) => {}
                }
            }
        }
        self.sand_escape(distance, faces)
    }

    /// The splash setups a caddie reaches for, each higher than the last: the player's splash
    /// slot on each wedge, and the same with the face opened all the way.
    fn splash_options(&self) -> Vec<(ClubId, Address)> {
        let mut out = Vec::new();
        for club in SPLASH_CLUBS {
            let setup = self.shot_setup(ShotKind::Bunker, club);
            let [_, open] = Setting::Face.range(club);
            let opened =
                (setup.face_open_rad < open).then(|| setup.clone().with_value(Setting::Face, open));
            out.push((club, setup));
            if let Some(opened) = opened {
                out.push((club, opened));
            }
        }
        out
    }

    /// Whether the stroke's centred, on-time swing from the ball's own lie, along the aim in play,
    /// gets over the face and comes to rest on playable ground in play. The caddie sees the face
    /// and the lie, so he reads them as the Easy plan does.
    fn gets_out(&self, club: ClubId, address: &Address) -> bool {
        let world = self.ask.world;
        let footprint = stroke::footprint(club, address);
        let input = StrokeInput {
            delivery: DeliveryInput {
                club,
                lie: world.address_lie(self.ask.lie, &footprint, self.aim),
                address: address.clone(),
                attempt_seed: Seed(0),
            },
            aim: self.aim,
            gust_time_s: 0.0,
            flagstick_in: false,
        };
        rests_in_play(world, &stroke::nominal_rest(&input, world))
    }

    /// A splash out to playable ground on another line: within `ESCAPE_TURN_MAX_DEG` of the aim,
    /// then all the way round. None when no line gets out.
    fn splash_escape(&mut self, faces: &mut Faces) -> Option<ShotPlan> {
        let splash = self
            .shot_setup(ShotKind::Bunker, ClubId::SandWedge)
            .with_value(Setting::SwingLength, 1.0);
        let reach = self.sand_reach(ClubId::SandWedge, &splash, ShotKind::Bunker);
        // The splash needs speed to keep the open face's launch above the lip.
        let least = splash
            .clone()
            .with_value(Setting::SwingLength, HACK_MIN_SWING);
        let shortest = self.sand_reach(ClubId::SandWedge, &least, ShotKind::Bunker);
        let near = self.way_out(
            shortest,
            reach,
            Some(faces.splash_lines(ESCAPE_TURN_MAX_DEG)),
        );
        if let Some(plan) = self.splash_out(&near, -1) {
            return Some(plan);
        }
        let all = self.way_out(shortest, reach, Some(faces.splash_lines(180.0)));
        let seen = roundi(ESCAPE_TURN_MAX_DEG / ESCAPE_TURN_STEP_DEG);
        self.splash_out(&all, seen)
    }

    /// The first of `exits`, best first, that a full splash reaches and gets out on, with the
    /// first setup that gets out. Lines turned `seen` steps or fewer were tried already.
    fn splash_out(&mut self, exits: &[WayOut], seen: i64) -> Option<ShotPlan> {
        let spot = self.ask.lie.spot;
        for exit in exits {
            if exit.rank == Rank::Short {
                break;
            }
            if exit.turn.abs() <= seen {
                continue;
            }
            let point = exit.point;
            let distance = flat(point, spot);
            let found = self.turned_to(point, |planner| {
                if let Some(caddie) = planner.caddie.as_mut() {
                    caddie.sand_escape = true;
                }
                for (club, setup) in planner.splash_options() {
                    let setup = setup.with_value(Setting::SwingLength, 1.0);
                    if !planner.gets_out(club, &setup) {
                        continue;
                    }
                    let fit = planner.fit(
                        ShotKind::Bunker,
                        club,
                        &setup,
                        distance,
                        None,
                        HACK_MIN_SWING,
                    );
                    if let Some(played) = fit.nearest_playable
                        && planner.gets_out(club, &played.address)
                    {
                        return Some(plan_from(ShotKind::Bunker, club, &played, distance));
                    }
                }
                None
            });
            if let Some(mut plan) = found {
                plan.target = point;
                plan.escape = Escape::HackOut { to: exit.surface };
                return Some(plan);
            }
        }
        None
    }

    /// The steepest rise from the bottom of the ball to the ground within `BUNKER_FACE_M` along
    /// `direction`, in radians. Infinite when the sand behind the ball leaves no room to strike it.
    fn sand_face(&self, direction: Vec3) -> Real {
        let lie = self.ask.lie;
        let spot = lie.spot;
        if self.height_at(spot - direction * SAND_ENTRY_BACK_M) - spot.y > SAND_BANK_RISE_M {
            return Real::INFINITY;
        }
        let bottom = spot.y + lie.ball_height_m;
        let mut face = Real::NEG_INFINITY;
        for step in 1..=roundi(BUNKER_FACE_M / BUNKER_FACE_STEP_M) {
            let d = step as Real * BUNKER_FACE_STEP_M;
            let height = self.height_at(spot + direction * d);
            face = face.max(fm::atan2(height - bottom, d));
        }
        face
    }

    /// The steepest face `club`'s Stock clears: its launch from level sand of the ball's sit, less
    /// the margin.
    fn clears(&self, club: ClubId) -> Real {
        let (world, lie) = chart::level(
            Surface::Bunker,
            self.ask.lie.sit,
            Surface::Bunker,
            0.0,
            chart::RECEIVER_M,
        );
        let input = chart::level_input(&world, lie, club, self.stock(club));
        stroke::nominal_launch(&input, &world)
            .readout
            .launch_angle_rad
            - deg_to_rad(BUNKER_MARGIN_DEG)
    }

    /// Where `setup` comes to rest from level sand of the ball's sit onto level fairway, which
    /// bounds the search for a way out. The caddie reads it from the chart, and a buried wedge as
    /// a share of its fairway yardage.
    fn sand_reach(&mut self, club: ClubId, setup: &Address, kind: ShotKind) -> Real {
        let sit = self.ask.lie.sit;
        if self.caddie.is_some() {
            let onto_fairway = |from, sit| Level {
                from,
                sit,
                onto: Surface::Fairway,
                stimp_m: 0.0,
                receiver_m: chart::RECEIVER_M,
            };
            return if sit == Sit::Down && kind == ShotKind::Full {
                let level = onto_fairway(Surface::Fairway, Sit::Normal);
                self.yardage(club, setup, level).finish_m * caddie::BURIED_SAND_SHARE
            } else {
                let level = onto_fairway(Surface::Bunker, sit);
                self.yardage(club, setup, level).finish_m
            };
        }
        let (world, lie) = chart::level(
            Surface::Bunker,
            self.ask.lie.sit,
            Surface::Fairway,
            0.0,
            chart::RECEIVER_M,
        );
        self.play_on(&world, lie, chart::LEVEL_AIM, club, setup, ShotKind::Full)
            .finish_m
    }

    /// A wedge out of the sand: at the target when one clears the face and reaches or the player
    /// chose the target, to playable ground when the caddie may choose, and failing both, the sand
    /// wedge's open face over the lowest lip.
    fn sand_escape(&mut self, distance: Real, mut faces: Faces) -> ShotPlan {
        let choose = self.ask.choose_way_out;
        let face = faces.0[0].1;
        let mut exits: Vec<SandExit> = Vec::new();
        let mut direct: Option<ShotPlan> = None;
        for club in HACK_CLUBS {
            let setup = self.stock(club).with_value(Setting::SwingLength, 1.0);
            let limit = self.clears(club);
            let reach = self.sand_reach(club, &setup, ShotKind::Full);
            if face <= limit && (!choose || distance <= reach) {
                let fit = self.fit(ShotKind::Full, club, &setup, distance, None, HACK_MIN_SWING);
                let kept = if choose {
                    fit.nearest_playable
                } else {
                    Some(fit.nearest)
                };
                if let Some(option) =
                    kept.map(|played| plan_from(ShotKind::Full, club, &played, distance))
                    && (!choose || option.finish_m >= distance * (1.0 - FIT_SHARE))
                    && direct.as_ref().is_none_or(|direct| {
                        (option.finish_m - distance).abs() <= (direct.finish_m - distance).abs()
                    })
                {
                    direct = Some(option);
                }
            }
            if choose {
                let least = setup
                    .clone()
                    .with_value(Setting::SwingLength, HACK_MIN_SWING);
                let shortest = self.sand_reach(club, &least, ShotKind::Full);
                let lines = SandLines {
                    faces: &mut faces,
                    limit,
                    lowest_face: false,
                    turn_max_deg: ESCAPE_TURN_MAX_DEG,
                };
                for line in self.way_out(shortest, reach, Some(lines)) {
                    if line.rank != Rank::Short {
                        exits.push(SandExit {
                            line,
                            club,
                            setup: setup.clone(),
                        });
                    }
                }
            }
        }
        if let Some(direct) = direct {
            return direct;
        }
        sort_custom(&mut exits, |a, b| a.line.better(&b.line));
        if let Some(plan) = self.play_sand_exit(&exits, ShotKind::Full) {
            return plan;
        }
        let splash = self
            .shot_setup(ShotKind::Bunker, ClubId::SandWedge)
            .with_value(Setting::SwingLength, 1.0);
        if !choose {
            let fit = self.fit(
                ShotKind::Bunker,
                ClubId::SandWedge,
                &splash,
                distance,
                None,
                HACK_MIN_SWING,
            );
            return plan_from(ShotKind::Bunker, ClubId::SandWedge, &fit.nearest, distance);
        }
        if let Some(plan) = self.splash_escape(&mut faces) {
            return plan;
        }
        let reach = self.sand_reach(ClubId::SandWedge, &splash, ShotKind::Bunker);
        // No playable ground is in reach: the splash over the lowest face, even when it only
        // moves the ball nearer the edge.
        let mut lowest = Real::INFINITY;
        let mut turn = 0;
        for &(k, face) in &faces.0 {
            if face < lowest {
                lowest = face;
                turn = k;
            }
        }
        // The face on the aim was read along the aim itself.
        let direction = if turn == 0 { self.aim } else { self.turn(turn) };
        let point = self.on_ground(self.ask.lie.spot + direction * reach);
        let played = self.turned_to(point, |planner| {
            planner.play(ClubId::SandWedge, &splash, ShotKind::Bunker)
        });
        let mut plan = plan_from(ShotKind::Bunker, ClubId::SandWedge, &played, reach);
        plan.target = point;
        plan.escape = Escape::NoWayOut {
            toward: self.ask.lie.surface,
            in_penalty_area: false,
        };
        plan
    }

    /// The first of `exits`, best first, that a fit of its wedge and setup brings to rest on
    /// playable ground, played at the line's rest point.
    fn play_sand_exit(&mut self, exits: &[SandExit], kind: ShotKind) -> Option<ShotPlan> {
        let spot = self.ask.lie.spot;
        for exit in exits {
            if exit.line.rank == Rank::Short {
                break;
            }
            let point = exit.line.point;
            let distance = flat(point, spot);
            let fit = self.turned_to(point, |planner| {
                if let Some(caddie) = planner.caddie.as_mut() {
                    caddie.sand_escape = true;
                }
                planner.fit(kind, exit.club, &exit.setup, distance, None, HACK_MIN_SWING)
            });
            if let Some(played) = fit.nearest_playable {
                let mut plan = plan_from(kind, exit.club, &played, distance);
                plan.target = point;
                plan.escape = Escape::HackOut {
                    to: exit.line.surface,
                };
                return Some(plan);
            }
        }
        None
    }

    /// A wedge out of heavy grass: at the target when it reaches or the player chose the target,
    /// to the best playable ground in reach when the caddie may choose, and as far as it goes
    /// otherwise.
    fn escape(&mut self, distance: Real) -> ShotPlan {
        let ask = self.ask;
        let mut reach: Real = 0.0;
        let mut shortest = Real::INFINITY;
        for club in HACK_CLUBS {
            let stock = self.stock(club);
            reach = reach.max(self.play(club, &stock, ShotKind::Full).finish_m);
            if distance > reach && ask.choose_way_out {
                let least = stock
                    .clone()
                    .with_value(Setting::SwingLength, HACK_MIN_SWING);
                shortest = shortest.min(self.play(club, &least, ShotKind::Full).finish_m);
            }
        }
        let choosing = distance > reach && ask.choose_way_out;
        let exits = if choosing {
            self.way_out(shortest, reach, None)
        } else {
            Vec::new()
        };
        let legal = ask.world.legal();
        let in_penalty_area =
            legal.is_some_and(|legal| legal.penalty_at(ask.lie.spot, 0.0).is_some());
        let Some(exit) = exits.first() else {
            let mut plan = self.hack(distance);
            if choosing {
                plan.escape = Escape::NoWayOut {
                    toward: ask.lie.surface,
                    in_penalty_area,
                };
            }
            return plan;
        };
        let to_exit = flat(exit.point, ask.lie.spot);
        let mut plan = self.turned_to(exit.point, |planner| planner.hack(to_exit));
        plan.target = exit.point;
        plan.escape = if exit.rank == Rank::Short {
            Escape::NoWayOut {
                toward: exit.surface,
                in_penalty_area,
            }
        } else {
            Escape::HackOut { to: exit.surface }
        };
        plan
    }

    /// Runs `then` with the aim and target turned to `point`, as the reference's
    /// `Ask.turned_to` does.
    fn turned_to<R>(&mut self, point: Vec3, then: impl FnOnce(&mut Self) -> R) -> R {
        let (aim, target) = (self.aim, self.target);
        let to = point - self.ask.lie.spot;
        self.aim = Vec3::new(to.x, 0.0, to.z).normalized();
        self.target = point;
        let ask = self.ask;
        // The caddie reads the turned stroke afresh, as a new ask does.
        let read = self.caddie.as_mut().map(|caddie| {
            let turned = caddie::read(ask.world, &ask.lie, self.aim, point, &Term::ALL, None);
            (
                std::mem::replace(&mut caddie.read, turned),
                std::mem::take(&mut caddie.shot_reads),
                std::mem::replace(&mut caddie.sand_escape, false),
            )
        });
        let result = then(self);
        if let (Some(caddie), Some((read, shot_reads, sand_escape))) = (self.caddie.as_mut(), read)
        {
            (caddie.read, caddie.shot_reads, caddie.sand_escape) = (read, shot_reads, sand_escape);
        }
        (self.aim, self.target) = (aim, target);
        result
    }

    /// The direction `turn` steps of `ESCAPE_TURN_STEP_DEG` from the aim.
    fn turn(&self, turn: i64) -> Vec3 {
        self.aim
            .rotated(UP, deg_to_rad(turn as Real * ESCAPE_TURN_STEP_DEG))
    }

    /// Where a hack-out goes that rests from `shortest_m` (the shortest swing allowed) to
    /// `reach_m`. Each line within `ESCAPE_TURN_MAX_DEG` of the aim enters playable ground where
    /// `ESCAPE_PATCH_M` of it begins. A line ends at water, out of bounds, woods, or a penalty
    /// area other than the ball's own. A hack-out rests `ESCAPE_INTO_M` into the ground, kept
    /// within its range. Of the lines where it rests that deep, with `ESCAPE_PAST_M` of playable
    /// ground past it and, from heavy grass, `ESCAPE_WIDE_M` either side, it takes the one that
    /// leaves the shortest way to the target. Failing those, the line where it rests deepest in
    /// playable ground, along it or across it; failing any, it goes toward the nearest ground and
    /// does not get out. From sand, `sand` rules out the lines whose face is too steep or whose
    /// strike has no room, counts the playable ground before the rest back from it, and for a
    /// splash orders the lines that get out by their face. The lines come best first.
    fn way_out(
        &self,
        shortest_m: Real,
        reach_m: Real,
        mut sand: Option<SandLines<'_>>,
    ) -> Vec<WayOut> {
        let ask = self.ask;
        let spot = ask.lie.spot;
        let ground = ask.world.ground();
        let legal = ask.world.legal();
        let own_area = legal.and_then(|legal| legal.penalty_at(spot, 0.0));
        let steps = |metres: Real| metres / ESCAPE_STEP_M;
        let into = roundi(steps(ESCAPE_INTO_M));
        let reach = fm::floor(steps(reach_m)) as i64;
        let shortest = (fm::ceil(steps(shortest_m)) as i64).min(reach);
        let past = roundi(steps(ESCAPE_PAST_M));
        let patch = roundi(steps(ESCAPE_PATCH_M)) as usize;
        let wide_steps = roundi(steps(ESCAPE_WIDE_M));
        let turn_max_deg = sand
            .as_ref()
            .map_or(ESCAPE_TURN_MAX_DEG, |sand| sand.turn_max_deg);
        let turns = roundi(turn_max_deg / ESCAPE_TURN_STEP_DEG);
        let mut exits = Vec::new();
        for k in -turns..=turns {
            let direction = self.turn(k);
            let mut face = 0.0;
            if let Some(sand) = sand.as_mut() {
                face = sand.faces.read(k, || self.sand_face(direction));
                if !face.is_finite() || face > sand.limit {
                    continue;
                }
            }
            let mut kinds = vec![ask.lie.surface];
            let look = fm::floor(steps(reach_m + ESCAPE_LOOK_M)) as i64;
            for i in 1..=look {
                let mut p = spot + direction * (i as Real * ESCAPE_STEP_M);
                let sample = ground.sample_ground(p.x, p.z);
                p.y = sample.height_m;
                let area = legal.and_then(|legal| legal.penalty_at(p, 0.0));
                let other_area = area.is_some_and(|area| {
                    own_area.is_none_or(|own| !std::ptr::eq(own.outline, area.outline))
                });
                if sample.surface == Surface::Water
                    || ground.canopy_density(p + UP * ESCAPE_CANOPY_M) > 0.0
                    || other_area
                    || legal.is_some_and(|legal| legal.out_of_bounds(p, 0.0))
                {
                    break;
                }
                kinds.push(sample.surface);
            }
            let Some(entry) = (1..(kinds.len() + 1).saturating_sub(patch))
                .find(|&i| kinds[i..i + patch].iter().all(|&kind| playable(kind)))
            else {
                continue;
            };
            let entry_step = entry as i64;
            let last = kinds.len() as i64 - 1;
            let at = (entry_step + into).clamp(shortest, reach).min(last);
            // When every full swing rolls back behind the ball, the reach and so the step are
            // negative. That line is short of its entry and reads no ground at the step.
            let at = at.max(0) as usize;
            let mut run = 0;
            while at + run + 1 < kinds.len() && playable(kinds[at + run + 1]) {
                run += 1;
            }
            let line = if at >= entry && playable(kinds[at]) {
                let point = self.on_ground(spot + direction * (at as Real * ESCAPE_STEP_M));
                // Short of the line's end the ground past the rest is known; at its end it is not.
                let room = run as i64 >= past || at + run + 1 >= kinds.len();
                let (inside, depth, wide) = if sand.is_some() {
                    let mut inside = 0;
                    while at > inside && playable(kinds[at - inside - 1]) {
                        inside += 1;
                    }
                    (inside as i64, inside.min(run) as i64, true)
                } else {
                    let inside = (at - entry) as i64;
                    let across = self.across(point, direction, wide_steps);
                    (
                        inside,
                        inside.min(run as i64).min(across),
                        across >= wide_steps,
                    )
                };
                let mut rank = if inside >= into && room && wide {
                    Rank::Room
                } else {
                    Rank::Narrow
                };
                let mut score = if rank == Rank::Room {
                    flat(point, self.target)
                } else {
                    -(depth as Real)
                };
                if sand.as_ref().is_some_and(|sand| sand.lowest_face) {
                    rank = Rank::Room;
                    score = face;
                }
                WayOut {
                    point,
                    surface: kinds[at],
                    rank,
                    score,
                    turn: k,
                }
            } else {
                WayOut {
                    point: self.on_ground(spot + direction * (entry as Real * ESCAPE_STEP_M)),
                    surface: kinds[entry],
                    rank: Rank::Short,
                    score: entry as Real,
                    turn: k,
                }
            };
            exits.push(line);
        }
        sort_custom(&mut exits, WayOut::better);
        exits
    }

    /// The steps of playable ground either side of `point`, across `direction`, up to `limit`:
    /// the fewer of the two sides.
    fn across(&self, point: Vec3, direction: Vec3, limit: i64) -> i64 {
        let side = direction.cross(UP).normalized() * ESCAPE_STEP_M;
        let mut fewest = limit;
        for sign in [1.0, -1.0] {
            let mut n = 0;
            while n < fewest {
                let p = point + side * (sign * (n + 1) as Real);
                if !playable(self.surface_at(p)) {
                    break;
                }
                n += 1;
            }
            fewest = n;
        }
        fewest
    }

    /// The shorter wedge whose full swing reaches the target, trimmed to it with no less than
    /// `HACK_MIN_SWING` of a swing, or the wedge that goes farther swung in full. No chip or
    /// pitch.
    fn hack(&mut self, distance: Real) -> ShotPlan {
        let mut full: Vec<(usize, Try)> = Vec::new();
        let pick = shortest_reaching(
            HACK_CLUBS.len(),
            &mut |i| {
                if let Some((_, played)) = full.iter().find(|(at, _)| *at == i) {
                    return played.finish_m;
                }
                let stock = self.stock(HACK_CLUBS[i]);
                let played = self.play(HACK_CLUBS[i], &stock, ShotKind::Full);
                let finish = played.finish_m;
                full.push((i, played));
                finish
            },
            distance * (1.0 - FIT_SHARE),
        );
        let finish = |i: usize| {
            full.iter()
                .find(|(at, _)| *at == i)
                .map_or(Real::NAN, |(_, played)| played.finish_m)
        };
        let Some(pick) = pick else {
            let pick = if finish(0) >= finish(1) { 0 } else { 1 };
            // With two wedges, the search played both before it found that neither reaches.
            let played = full
                .iter()
                .find(|(at, _)| *at == pick)
                .map(|(_, played)| played)
                .expect("the search played both wedges");
            return plan_from(ShotKind::Full, HACK_CLUBS[pick], played, distance);
        };
        let first = full
            .into_iter()
            .find(|(at, _)| *at == pick)
            .map(|(_, played)| played);
        self.wedge(HACK_CLUBS[pick], distance, first)
    }

    fn wedge(&mut self, club: ClubId, distance: Real, first: Option<Try>) -> ShotPlan {
        let stock = self.stock(club);
        let fit = self.fit(
            ShotKind::Full,
            club,
            &stock,
            distance,
            first,
            HACK_MIN_SWING,
        );
        plan_from(ShotKind::Full, club, &fit.nearest, distance)
    }

    /// A centred, on-time swing with this setup from the ball, along the aim in play. The caddie
    /// reads it from the chart instead.
    fn play(&mut self, club: ClubId, address: &Address, kind: ShotKind) -> Try {
        if self.caddie.is_some() {
            let estimate = self.estimate(club, address, kind);
            self.tries.push(estimate.clone());
            return estimate;
        }
        let ask = self.ask;
        self.play_on(ask.world, ask.lie, self.aim, club, address, kind)
    }

    /// Where the caddie expects the stroke to rest and land: the chart's yardage for the setup,
    /// from the nearest level lie (the ball's own in mown grass) onto the target's kind of
    /// ground, shortened by his read. A full swing or a pitch at the green that lands short of it
    /// rolls out on the fairway, and keeps what is left of its roll onto the green. An iron or
    /// wedge that lands in rough before the green stops there. A target that plays 10% long is
    /// reached by the swing that goes 10% farther on the level.
    fn estimate(&mut self, club: ClubId, address: &Address, kind: ShotKind) -> Try {
        let ask = self.ask;
        let (aim, target) = (self.aim, self.target);
        let caddie = self.caddie.as_mut().expect("an estimate is the caddie's");
        let sand_escape = caddie.sand_escape;
        let read = caddie.read_for(ask, aim, target, kind);
        let lie = ask.lie;
        let putter = bag::group(club) == Group::Putter;
        let rough_shot = caddie::short_grass_shot(lie.surface, read.measured_m, Some(kind));
        let putt_through = putter && lie.surface != Surface::Green;
        let (mut from, mut sit, mut keep) = (Surface::Fairway, Sit::Normal, 1.0);
        if lie.is_teed() {
            from = Surface::Tee;
        } else if putt_through
            || (!putter
                && (kind == ShotKind::Bunker
                    || caddie::CHARTED.contains(&lie.surface)
                    || (sand_escape && lie.sit != Sit::Down)))
        {
            (from, sit) = (lie.surface, lie.sit);
        } else if putter {
            from = Surface::Green;
        } else if lie.surface == Surface::Bunker && lie.sit == Sit::Down {
            keep = caddie::BURIED_SAND_SHARE;
        }
        let at_target = ask.world.ground().sample_ground(target.x, target.z);
        let mut onto = if at_target.surface == Surface::Green {
            Surface::Green
        } else {
            Surface::Fairway
        };
        let mut receiver_m = chart::RECEIVER_M;
        if rough_shot && kind == ShotKind::Pitch {
            // A short pitch can die on its first bounce. Fit its roll on the same grass.
            onto = from;
        } else if rough_shot || putt_through {
            // A chip, or a putt from off the green, counts green roll only from the green's edge.
            receiver_m = self.short_of_green(read.measured_m);
        }
        let stimp_m = if onto == Surface::Green {
            snappedf(at_target.green_speed_m, 0.05)
        } else {
            0.0
        };
        let level = Level {
            from,
            sit,
            onto,
            stimp_m,
            receiver_m,
        };
        let mut estimate = self.yardage(club, address, level);
        let scale = if read.plays_like_m > 0.0 {
            read.measured_m / read.plays_like_m
        } else {
            1.0
        };
        estimate.kind = kind;
        estimate.finish_m *= scale * keep;
        estimate.carry_m *= scale * keep;
        if onto == Surface::Green && matches!(kind, ShotKind::Full | ShotKind::Pitch) && !rough_shot
        {
            let green_m = self.green_along();
            // A wood lands flatter and runs on through the rough.
            let band = if bag::group(club) == Group::Woods {
                green_m
            } else {
                self.rough_along(green_m)
            };
            if band < green_m && estimate.carry_m >= band && estimate.carry_m < green_m + CARRY_ON_M
            {
                // The rough holds a ball that lands in it, so the caddie carries it and the
                // collar by CARRY_ON_M. A landing on the green's first CARRY_ON_M also counts as
                // stopped: that steers the fit past the rough, and is not a prediction of where
                // the ball rests.
                estimate.finish_m = estimate.carry_m;
            } else if estimate.carry_m < green_m {
                // It lands short of the green and rolls on the fairway, as far as any rough.
                // Past the green's edge it keeps the share of its green roll that the
                // fairway left it, so the finish runs on without a gap.
                let fairway = self.yardage(
                    club,
                    address,
                    Level {
                        onto: Surface::Fairway,
                        stimp_m: 0.0,
                        ..level
                    },
                );
                let fairway_roll = (fairway.finish_m - fairway.carry_m) * scale * keep;
                let green_roll = estimate.finish_m - estimate.carry_m;
                estimate.finish_m = if band < green_m {
                    (estimate.carry_m + fairway_roll).min(band)
                } else if estimate.carry_m + fairway_roll <= green_m {
                    estimate.carry_m + fairway_roll
                } else {
                    green_m + green_roll * (1.0 - (green_m - estimate.carry_m) / fairway_roll)
                };
            }
        }
        estimate
    }

    /// Where rough, heavy grass or sand that holds a ball begins before the green's collar of
    /// fringe and first cut, along the aim in play, or `green_m` when none lies there.
    fn rough_along(&self, green_m: Real) -> Real {
        let spot = self.ask.lie.spot;
        let mut d = green_m - LINE_STEP_M;
        while d > 0.0 && COLLAR.contains(&self.surface_at(spot + self.aim * d)) {
            d -= LINE_STEP_M;
        }
        let mut band = green_m;
        while d > 0.0 && HOLDS.contains(&self.surface_at(spot + self.aim * d)) {
            band = d;
            d -= LINE_STEP_M;
        }
        band
    }

    /// Where the green begins along the aim in play, at most at the target, which is on it.
    fn green_along(&self) -> Real {
        let distance = flat(self.target, self.ask.lie.spot);
        self.short_of_green(distance).min(distance)
    }

    /// The chart's yardage for `address`, read between its two marks either side of the swing
    /// length, each played the first time it is read.
    fn yardage(&mut self, club: ClubId, address: &Address, level: Level) -> Try {
        let fitted = address.clone().fit(club);
        let row = Row {
            club,
            setup: fitted.clone().with_value(Setting::SwingLength, 1.0),
            from: level.from,
            sit: level.sit,
            onto: level.onto,
            stimp_m: level.stimp_m,
            receiver_m: level.receiver_m,
        };
        let [low, high] = Setting::SwingLength.range(club);
        let length = fitted.swing_length;
        let (mut below, mut above) = (low, high);
        for mark in MARKS {
            if mark > low && mark <= length {
                below = mark;
            }
            if mark >= length && mark < above {
                above = mark;
            }
        }
        let lo = self.chart_mark(&row, below);
        let hi = self.chart_mark(&row, above);
        let share = if above > below {
            inverse_lerp(below, above, length)
        } else {
            0.0
        };
        Try {
            club,
            kind: ShotKind::Full,
            address: fitted,
            finish_m: lerpf(lo.0, hi.0, share),
            carry_m: lerpf(lo.1, hi.1, share),
            playable_rest: false,
            aim: self.aim,
        }
    }

    /// Where `row`'s setup at `mark` rests and lands in still standard air on its level ground,
    /// played once and then kept in the chart.
    fn chart_mark(&mut self, row: &Row, mark: Real) -> (Real, Real) {
        let caddie = self.caddie.as_ref().expect("a chart mark is the caddie's");
        if let Some(kept) = caddie.chart.get(row, mark) {
            return kept;
        }
        let (world, lie) = chart::level(row.from, row.sit, row.onto, row.stimp_m, row.receiver_m);
        let setup = row.setup.clone().with_value(Setting::SwingLength, mark);
        let played = self.play_on(
            &world,
            lie,
            chart::LEVEL_AIM,
            row.club,
            &setup,
            ShotKind::Full,
        );
        let values = (played.finish_m, played.carry_m);
        let caddie = self.caddie.as_mut().expect("a chart mark is the caddie's");
        caddie.chart.insert(row, mark, values);
        values
    }

    /// A centred, on-time swing with this setup from `lie` in `world` along `aim`, played to rest
    /// with no cup, so a stroke that would drop is measured where it would have stopped.
    fn play_on(
        &mut self,
        world: &World<'_>,
        lie: BallLie,
        aim: Vec3,
        club: ClubId,
        address: &Address,
        kind: ShotKind,
    ) -> Try {
        let fitted = address.clone().fit(club);
        if let Some(strokes) = self.strokes {
            let at = self.tries.len();
            let played = match strokes.get(at) {
                Some(given)
                    if given.club == club
                        && given.kind == kind
                        && given.address.same_as(&fitted) =>
                {
                    Try {
                        aim,
                        ..given.clone()
                    }
                }
                _ => {
                    self.diverged.get_or_insert(at);
                    Try {
                        club,
                        kind,
                        address: fitted,
                        finish_m: Real::NAN,
                        carry_m: Real::NAN,
                        playable_rest: false,
                        aim,
                    }
                }
            };
            self.tries.push(played.clone());
            return played;
        }
        let footprint = stroke::footprint(club, &fitted);
        let input = StrokeInput {
            delivery: DeliveryInput {
                club,
                lie: world.address_lie(lie, &footprint, aim),
                address: fitted.clone(),
                attempt_seed: Seed(0),
            },
            aim,
            gust_time_s: 0.0,
            flagstick_in: false,
        };
        let shot = stroke::nominal_rest(&input, world);
        let playable_rest = lie.surface == Surface::Bunker && rests_in_play(world, &shot);
        let played = Try {
            club,
            kind,
            address: fitted,
            finish_m: shot.total_along_m(),
            carry_m: if shot.touchdowns.is_empty() {
                Real::NAN
            } else {
                shot.carry_m()
            },
            playable_rest,
            aim,
        };
        self.tries.push(played.clone());
        played
    }

    /// How far along the line to the target the green begins. Infinite when the line never
    /// reaches it.
    fn short_of_green(&self, distance: Real) -> Real {
        let spot = self.ask.lie.spot;
        let mut d = 0.0;
        while d <= distance {
            if self.surface_at(spot + self.aim * d) == Surface::Green {
                return d;
            }
            d += LINE_STEP_M;
        }
        Real::INFINITY
    }

    fn surface_at(&self, point: Vec3) -> Surface {
        self.ask
            .world
            .ground()
            .sample_ground(point.x, point.z)
            .surface
    }

    fn height_at(&self, point: Vec3) -> Real {
        self.ask
            .world
            .ground()
            .sample_ground(point.x, point.z)
            .height_m
    }

    fn on_ground(&self, point: Vec3) -> Vec3 {
        Vec3::new(point.x, self.height_at(point), point.z)
    }

    fn stock(&self, club: ClubId) -> Address {
        self.ask
            .stocks
            .get(&club)
            .cloned()
            .unwrap_or_else(|| stroke::stock(club))
            .fit(club)
    }

    /// The setup of the player's slot for a shot type, on the club: the one they stored, or the
    /// shot type's steps from the club's Stock.
    fn shot_setup(&self, kind: ShotKind, club: ClubId) -> Address {
        match self.ask.shots.get(&kind) {
            Some(tuned) => tuned.clone().fit(club),
            None => stepped(kind, club, self.stock(club)),
        }
    }

    /// The pitch slot's setup on a full swing of the club, from which the fit shortens it.
    fn pitch_setup(&self, club: ClubId) -> Address {
        let full = self.stock(club).swing_length;
        self.shot_setup(ShotKind::Pitch, club)
            .with_value(Setting::SwingLength, full)
    }
}

/// What a search of the bag found: the plan, or no club reaching and the one whose full swing
/// goes farthest.
enum Pick {
    Plan(ShotPlan),
    Farthest(ClubId, Try),
}

/// The strokes a fit kept: the one that rests nearest the distance wanted, and the nearest of
/// those that rest on playable ground.
struct Fit {
    nearest: Try,
    nearest_playable: Option<Try>,
}

impl Faces {
    /// The lines a splash out may take, within `turn_max_deg` of the aim, ordered by their face.
    fn splash_lines(&mut self, turn_max_deg: Real) -> SandLines<'_> {
        SandLines {
            faces: self,
            limit: Real::INFINITY,
            lowest_face: true,
            turn_max_deg,
        }
    }

    /// The face on `turn`, read the first time it is asked for.
    fn read(&mut self, turn: i64, face: impl FnOnce() -> Real) -> Real {
        if let Some(&(_, known)) = self.0.iter().find(|(k, _)| *k == turn) {
            return known;
        }
        let face = face();
        self.0.push((turn, face));
        face
    }
}

/// The shot type's own setup on `club`, as a slot the player has not tuned holds it: its steps
/// from `stock`, the player's Stock for the club.
pub fn shot_setup(kind: ShotKind, club: ClubId, stock: Address) -> Address {
    stepped(kind, club, stock.fit(club))
}

/// The shot types with a slot after Stock in a club group: the wedges keep the pitch, the chip
/// and the bunker shot.
pub fn shot_slots(group: Group) -> &'static [ShotKind] {
    if group == Group::Wedges {
        &[ShotKind::Pitch, ShotKind::Chip, ShotKind::Bunker]
    } else {
        &[]
    }
}

/// `stock` moved by the shot type's steps.
fn stepped(kind: ShotKind, club: ClubId, stock: Address) -> Address {
    shot_steps(kind)
        .iter()
        .fold(stock, |address, &(setting, steps)| {
            address.adjust(club, setting, steps)
        })
}

/// The steps from the club's Stock that make each shot type's default setup.
fn shot_steps(kind: ShotKind) -> &'static [(Setting, i32)] {
    match kind {
        ShotKind::Pitch => &[(Setting::SwingLength, -10)],
        ShotKind::Chip => &[
            (Setting::BallPosition, -3),
            (Setting::Hands, 4),
            (Setting::GripDown, 2),
            (Setting::SwingLength, -15),
        ],
        ShotKind::Bunker => &[
            (Setting::BallPosition, 5),
            (Setting::Face, 10),
            (Setting::Hands, -4),
            (Setting::SwingLength, -6),
        ],
        ShotKind::Full | ShotKind::Putt => &[],
    }
}

/// The index of the shortest club, of `count` from the longest (0) down, whose full swing comes
/// to rest at `wanted_m` or past it. `finish` gives where a club's full swing rests. Full swings
/// go farther with each longer club, so the bag is halved. When even the longest falls short and
/// the shortest goes farther, a lip or a heavy lie has stopped the long clubs where a shorter one
/// gets out, so the bag is read club by club from the shortest.
fn shortest_reaching(
    count: usize,
    finish: &mut dyn FnMut(usize) -> Real,
    wanted_m: Real,
) -> Option<usize> {
    let mut longest = 0;
    let mut shortest = count - 1;
    if finish(longest) < wanted_m {
        if finish(shortest) <= finish(longest) {
            return None;
        }
        return (1..=shortest).rev().find(|&i| finish(i) >= wanted_m);
    }
    if finish(shortest) >= wanted_m {
        return Some(shortest);
    }
    while shortest - longest > 1 {
        let middle = (longest + shortest) / 2;
        if finish(middle) >= wanted_m {
            longest = middle;
        } else {
            shortest = middle;
        }
    }
    Some(longest)
}

fn plan_from(kind: ShotKind, club: ClubId, played: &Try, distance: Real) -> ShotPlan {
    ShotPlan {
        kind,
        club,
        address: played.address.clone(),
        target_m: distance,
        finish_m: played.finish_m,
        carry_m: played.carry_m,
        target: Vec3::new(Real::INFINITY, Real::INFINITY, Real::INFINITY),
        aim_off_rad: 0.0,
        escape: Escape::None,
    }
}

fn lay_up_plan(line: &LayUp) -> ShotPlan {
    let mut plan = plan_from(
        ShotKind::Full,
        line.club,
        &line.played,
        line.played.finish_m,
    );
    plan.target = line.point;
    plan
}

fn close(played: &Try, want_m: Real) -> bool {
    (played.finish_m - want_m).abs() <= (want_m * FIT_SHARE).max(FIT_CLOSE_M)
}

/// The power press that gives this share of a full swing's club speed.
fn power_for(speed_fraction: Real, putter: bool) -> Real {
    if putter {
        speed_fraction / t::PUTT_REACH_SPEED
    } else {
        (speed_fraction - t::SPEED_AT_ZERO_POWER) / (1.0 - t::SPEED_AT_ZERO_POWER)
    }
}

/// The turn left of its line that aims a full swing off for the crosswind, so the wind brings it
/// back: the drift over its carry, seen from where it comes to rest. The line runs to the ground
/// the caddie `chosen`, or along the aim.
fn aim_off(ask: &Ask<'_, '_>, plan: &ShotPlan, chosen: bool) -> Real {
    if !plan.carry_m.is_finite()
        || plan.carry_m <= 0.0
        || !plan.finish_m.is_finite()
        || plan.finish_m <= 0.0
    {
        return 0.0;
    }
    let spot = ask.lie.spot;
    let line = if chosen {
        Vec3::new(plan.target.x - spot.x, 0.0, plan.target.z - spot.z)
    } else {
        Vec3::new(ask.aim.x, 0.0, ask.aim.z)
    }
    .normalized();
    if line.length() <= 0.0 {
        return 0.0;
    }
    let across = ask
        .world
        .wind_readout(spot, 0.0)
        .mean_mps
        .dot(line.cross(UP));
    fm::atan2(DRIFT_PER_MPS * across * plan.carry_m, plan.finish_m)
}

fn flat(a: Vec3, b: Vec3) -> Real {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}
