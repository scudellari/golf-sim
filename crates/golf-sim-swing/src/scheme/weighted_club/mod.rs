//! Weighted Club: the mouse turns the body, the club hangs from the hands as a simulated double
//! pendulum, and the hold lane is the wrist hinge. Hold it from address, move the mouse left to turn
//! back and right to unwind, and let go on the way down.
//!
//! The swing is judged at direct checkpoints, each a measurement of what the player did, and at
//! derived ones, read off the pendulum at the ball. Direct: the reach, the let-go (against the
//! reference's instant after each swing's own top), the start down (path), the turn from the top
//! (rush), the turn into the ball (decel), and the hips (strike). Derived: the club's speed, loft,
//! low point, depth and the face the shaft's lean gives, each the swing's reading at the ball
//! against the same turn let go on time, so they follow from the let-go alone. Placing the let-go
//! runs the pendulum again with it moved.
//!
//! The reference reads the pointer in the engine's single-precision vectors, so this port does too.

pub mod club_mapping;
pub mod pendulum;
pub mod reference;
pub mod table;
pub mod tapes;

use std::cell::OnceCell;

use golf_sim_base::{
    Real,
    num::{clampf, roundi, snappedf},
    variant::{Array, Dict, Variant},
};

use self::{
    club_mapping::{self as m, Deltas, Reading},
    pendulum::{Body, Pendulum, Vector2},
    reference::Reference,
};
use super::{
    Judged, PartialFrom, Placement, Scheme, Style,
    channels::Channels,
    checkpoint::{Checkpoint, Window},
    forgiveness::{Forgiveness, Level, soft},
    maxf, minf,
    panel::{self, Lane, Panel, Target},
    stamp::{Input, Stamp},
    tape::{Calibration, SchemeSpec, Tape, option},
};

/// The pendulum's trail on the panel: this many samples, this far apart.
const TRAIL_SAMPLES: i64 = 12;
const TRAIL_STEP_USEC: i64 = 12_000;

pub const ID: &str = "weighted_club";
pub const JUDGE_VERSION: &str = "weighted_club/5";
pub const HOLD_LANE: i64 = 0;
/// The mouse button the reference reads itself, beside the hold lane.
pub const LEFT_BUTTON: i64 = 1;
/// Practice swings before the first shot: they size one calibrated unit to the player's own turn.
pub const PRACTICE: i64 = 3;
/// A practice turn sizes a unit to at least this many pixels.
const MIN_PX_PER_UNIT: Real = 40.0;
/// The mouse may turn the arm this far past a full turn, and this far past the ball.
pub const TURN_LIMIT: Real = 1.3;
const FINISH_LIMIT: Real = -1.2;
/// The option that lets a bare click set the hinge, for a player who cannot hold the button through
/// a swing. Off by default: the reference reads a click as a let-go at once.
pub const CLICK_HINGE: &str = "click_hinge";
/// A press let go within this long is a bare click, when the arm has not yet turned back this far.
const CLICK_MAX_USEC: i64 = 250_000;
const CLICK_BEFORE_TURN_RAD: Real = 0.2;
/// A mouse moves at least this many screen pixels across a pointer band on Club.
const POINTER_FLOOR_PX: Real = 24.0;

pub const REACH: &str = "wc.reach";
pub const RELEASE: &str = "wc.release";
pub const TRANSITION: &str = "wc.transition";
pub const RUSH: &str = "wc.rush";
pub const DECEL: &str = "wc.decel";
pub const HIPS: &str = "wc.hips";
/// The direct checkpoints, in judging order.
const DIRECT: [&str; 6] = [REACH, RELEASE, TRANSITION, RUSH, DECEL, HIPS];
/// The derived checkpoints, each with its channel. Every one follows from the let-go.
const DERIVED: [(&str, Channel); 5] = [
    ("wc.speed", Channel::Speed),
    ("wc.loft", Channel::Loft),
    ("wc.low_point", Channel::LowPoint),
    ("wc.depth", Channel::Depth),
    ("wc.face", Channel::Face),
];

/// The reach's half width before tolerance, by level, in reach units (`WeightedClub::reach_unit`).
const REACH_BAND: [Real; 3] = [0.13, 0.234, 0.34];
const OVERSWING_FACE_DEG: Real = 20.0;
/// The cost inside every window against the forgiveness's own, by club.
const INSIDE_GAIN: [(&str, Real); 13] = [
    ("driver", 0.9),
    ("3wood", 0.93),
    ("hybrid", 0.96),
    ("4iron", 0.98),
    ("5iron", 0.99),
    ("6iron", 0.99),
    ("7iron", 1.0),
    ("8iron", 0.88),
    ("9iron", 0.73),
    ("pw", 0.67),
    ("gw", 0.61),
    ("sw", 0.55),
    ("lw", 0.49),
];
/// Power lost or gained per share of a full turn short of or past the target reach.
const REACH_POWER: Real = 2.5;
/// Path: the downswing's first stretch against the backswing at the same turn.
const TRANSITION_TO: Real = 0.3;
pub const IDEAL_DROP: Real = -0.06;
const PATH_BAND: [Real; 3] = [0.34, 0.59, 0.89];
const PATH_DEG_PER_UNIT: Real = -90.0;
/// The let-go's window, early and late, in ms of each swing's own top.
const RELEASE_MS_BAND: [[Real; 2]; 3] = [[23.125, 40.625], [33.0, 80.0], [62.5, 62.5]];
/// Never letting go reads this many widths late.
const NEVER_WIDTHS: Real = 4.0;
const RUSH_BAND: [Real; 3] = [0.147, 0.455, 0.917];
const RUSH_PATH_DEG: Real = -10.0;
const DECEL_BAND: [Real; 3] = [0.0406, 0.115, 0.208];
const HIP_BAND: [Real; 3] = [0.27, 0.50, 0.75];
const HIP_M_PER_UNIT: Real = 0.10;
/// The derived channels' window floors.
const SPEED_BAND: Real = 0.03;
const LOFT_BAND: Real = 1.5;
const LEAN_FACE_BAND: Real = 1.0;
const LOW_POINT_BAND: Real = 0.015;
const DEPTH_BAND: Real = 0.004;
const IMAGE_MARGIN: Real = 1.1;
/// The let-go's pure window as a share of its window, by level.
const PURE_SHARE: [Real; 3] = [0.08, 0.0, 0.0];
/// Faster than the reference adds a quarter as much speed.
const OVERSPEED_SHARE: Real = 0.25;
/// The face follows the path by this share.
const FACE_FOLLOWS_PATH: Real = 0.7;

/// A derived channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Speed,
    Loft,
    LowPoint,
    Depth,
    Face,
}

impl Channel {
    const ALL: [Self; 5] = [
        Self::Speed,
        Self::Loft,
        Self::LowPoint,
        Self::Depth,
        Self::Face,
    ];

    /// The let-go's delta of this channel.
    fn of(self, d: &Deltas) -> Real {
        match self {
            Self::Speed => d.speed_scale,
            Self::Loft => d.loft_deg,
            Self::LowPoint => d.low_point_m,
            Self::Depth => d.depth_m,
            Self::Face => d.face_deg,
        }
    }

    fn floor(self) -> Real {
        match self {
            Self::Speed => SPEED_BAND,
            Self::Loft => LOFT_BAND,
            Self::LowPoint => LOW_POINT_BAND,
            Self::Depth => DEPTH_BAND,
            Self::Face => LEAN_FACE_BAND,
        }
    }
}

/// The cost inside each window is priced at this width, by direct checkpoint or derived channel.
fn price(id: Priced) -> Real {
    match id {
        Priced::Direct(REACH) => 0.05,
        Priced::Direct(RELEASE) => 26.0,
        Priced::Direct(TRANSITION) => 0.065,
        Priced::Direct(RUSH) => 0.12,
        Priced::Direct(DECEL) => 0.025,
        Priced::Direct(HIPS) => 0.069,
        // Only the direct checkpoints above are priced.
        Priced::Direct(_) => Real::NAN,
        Priced::Derived(Channel::Speed) => 0.03,
        Priced::Derived(Channel::Loft) => 2.5,
        Priced::Derived(Channel::LowPoint) => 0.035,
        Priced::Derived(Channel::Depth) => 0.004,
        Priced::Derived(Channel::Face) => 1.5,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Priced {
    Direct(&'static str),
    Derived(Channel),
}

/// The reach's unit for `spec`, in shares of a full turn: a full turn, but a putt's own stroke
/// (`WeightedClub::reach_unit`).
fn reach_unit(spec: &SchemeSpec) -> Real {
    if spec.club_id == "putter" {
        spec.swing_length
    } else {
        1.0
    }
}

/// The inside gain of the club `club_id`. A spec with no club takes the 7-iron's.
pub fn inside_gain(club_id: &str) -> Real {
    let gain = |id: &str| {
        INSIDE_GAIN
            .iter()
            .find(|(club, _)| *club == id)
            .map(|&(_, gain)| gain)
    };
    gain(club_id).or_else(|| gain("7iron")).unwrap_or(1.0)
}

/// The let-go window's edges as [early, late] offsets from the reference's instant, microseconds.
pub fn release_edges_usec(level: Level) -> [i64; 2] {
    let f = Forgiveness::of(level);
    let band = RELEASE_MS_BAND[level.index()];
    [
        roundi(band[0] * f.tempo * f.tolerance * 1000.0),
        roundi(band[1] * f.tempo * f.tolerance * 1000.0),
    ]
}

fn overspeed(speed: Real) -> Real {
    if speed > 1.0 {
        1.0 + OVERSPEED_SHARE * (speed - 1.0)
    } else {
        speed
    }
}

/// The style's row.
pub fn style() -> Style {
    Style {
        id: ID,
        name: "Weighted Club",
        help: "Mouse and a hinge: turn back with the mouse while you hold, and let the club go on the way down.",
        options: Dict::default(),
        practice_swings: PRACTICE,
        partial_from: PartialFrom::Input,
        partial_clean: false,
        teaching: vec![
            (
                REACH,
                "Turn back to the mark on the pendulum, no further: the mark is your swing length.",
            ),
            (
                RELEASE,
                "Let go of the hinge on the way down, as the hands reach the hip.",
            ),
            (
                TRANSITION,
                "Start down a little below the line you turned back on.",
            ),
            (RUSH, "Ease out of the top: do not throw the turn."),
            (DECEL, "Keep turning through the ball."),
            (HIPS, "Keep the mouse level through the ball."),
        ],
        make: |head| Box::new(WeightedClub::new(head)),
        derived: |id, _| derived_from(id),
    }
}

/// Every derived checkpoint follows from the let-go.
pub fn derived_from(id: &str) -> Vec<&'static str> {
    if DERIVED.iter().any(|(derived, _)| *derived == id) {
        vec![RELEASE]
    } else {
        Vec::new()
    }
}

/// A clicked hinge's state: set by a bare click and waiting for the click that lets go, or let go
/// by a click whose release is still to come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Click {
    latched: bool,
    spent: bool,
}

/// What a pendulum was told, in order, to run it again with the let-go moved.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Told {
    Target(i64, Real),
    Hold(i64),
}

/// The swing's measurements, worked out once it is done.
struct Measured {
    reading: Reading,
    /// The rest, not worked out for a practice swing.
    judged: Option<Measures>,
}

struct Measures {
    on_time_reading: Reading,
    /// The let-go window's image on this swing's own turn, by derived channel: below and above.
    image: Option<[Vector2; 5]>,
    rush_raw: Real,
    decel_raw: Real,
    /// Each direct checkpoint's measured value, in DIRECT order.
    m: [Real; 6],
}

pub struct WeightedClub {
    tape: Tape,
    forgiveness: Forgiveness,
    reference: Reference,
    p: Pendulum,
    start: i64,
    practice: bool,
    /// Every instant below is on the pendulum's clock: microseconds from the tape's start.
    heard: i64,
    at: Vector2,
    trace_usec: Vec<i64>,
    trace: Vec<Vector2>,
    min_raw_x: Real,
    raw_x: Real,
    down: bool,
    pressed_at: i64,
    let_go_at: i64,
    /// The style's option click_hinge: a bare click sets the hinge, and the next click lets go.
    click_hinge: bool,
    click: Click,
    told: Vec<Told>,
    measured: OnceCell<Measured>,
}

impl WeightedClub {
    pub fn new(head: &Tape) -> Self {
        let tape = head.head();
        let forgiveness = Forgiveness::of(tape.forgiveness);
        let reference = Reference::for_spec(&tape.spec, tape.forgiveness);
        let p = Pendulum::new(Body::of(&reference.body, forgiveness.tolerance));
        Self {
            start: tape.start_usec,
            practice: tape.calibration.swings < PRACTICE,
            tape,
            forgiveness,
            reference,
            p,
            heard: 0,
            at: Vector2::default(),
            trace_usec: Vec::new(),
            trace: Vec::new(),
            min_raw_x: 0.0,
            raw_x: 0.0,
            down: false,
            pressed_at: -1,
            let_go_at: -1,
            click_hinge: option(&head.options, CLICK_HINGE),
            click: Click::default(),
            told: Vec::new(),
            measured: OnceCell::new(),
        }
    }

    /// A direct checkpoint's value as the swing measured it, before any placement. NaN for a
    /// let-go that never came, and for a practice swing or one not done.
    pub fn measured(&self, id: &str) -> Real {
        let Some(measures) = self.measure().and_then(|m| m.judged.as_ref()) else {
            return Real::NAN;
        };
        DIRECT
            .iter()
            .position(|&direct| direct == id)
            .map_or(Real::NAN, |k| measures.m[k])
    }

    fn let_go(&mut self, t: i64) {
        self.down = false;
        if self.let_go_at < 0 {
            self.let_go_at = t;
        }
        self.p.let_go(t);
    }

    /// The pointer band of half-width `width_units` before the tolerance, widened to at least
    /// POINTER_FLOOR_PX screen pixels at the tape's calibration.
    fn pointer_band(&self, width_units: Real) -> Real {
        maxf(
            width_units,
            POINTER_FLOOR_PX / self.tape.calibration.px_per_unit,
        )
    }

    fn impact(&self) -> Option<pendulum::Impact> {
        self.p.impact
    }

    fn measure(&self) -> Option<&Measured> {
        if !self.is_done() {
            return None;
        }
        Some(self.measured.get_or_init(|| {
            let reading = m::read(&self.p);
            let step = m::reach_step(self.reach());
            if self.practice {
                return Measured {
                    reading,
                    judged: None,
                };
            }
            let on_time_reading = m::read(&self.run_again(self.on_time_usec()));
            let image = self.own_image(&on_time_reading);
            let rush_raw = self.rush();
            let decel_raw = self.reference.arm_hold(step) - on_time_reading.arm_hold;
            let release = if self.p.release_at < 0 {
                Real::NAN
            } else {
                self.release_offset_ms()
            };
            let m = [
                self.reach(),
                release,
                self.transition(),
                maxf(rush_raw, 0.0),
                maxf(decel_raw, 0.0),
                self.height_at(self.impact().map_or(0, |i| i.usec)),
            ];
            Measured {
                reading,
                judged: Some(Measures {
                    on_time_reading,
                    image,
                    rush_raw,
                    decel_raw,
                    m,
                }),
            }
        }))
    }

    fn centre(&self, id: &str) -> Real {
        match id {
            REACH => self.target(),
            TRANSITION => IDEAL_DROP,
            _ => 0.0,
        }
    }

    /// The half window of `id` on the side of `dev`, in its unit.
    fn half(&self, id: &str, dev: Real) -> Real {
        self.side_width(&self.widths(), id, dev) * self.forgiveness.tolerance
    }

    /// The width before tolerance of `id` on the side of `dev`: the let-go's is wider late.
    fn side_width(&self, w: &[Real; 6], id: &str, dev: Real) -> Real {
        if id == RELEASE && dev > 0.0 {
            self.release_late_width()
        } else {
            direct_index(id).map_or(Real::NAN, |k| w[k])
        }
    }

    /// Each direct checkpoint's half width before tolerance, in DIRECT order.
    fn widths(&self) -> [Real; 6] {
        let f = &self.forgiveness;
        let l = f.level.index();
        [
            self.pointer_band(REACH_BAND[l] * self.reach_unit()),
            RELEASE_MS_BAND[l][0] * f.tempo,
            self.pointer_band(PATH_BAND[l]),
            RUSH_BAND[l] * f.tempo,
            DECEL_BAND[l] * f.tempo,
            self.pointer_band(HIP_BAND[l]),
        ]
    }

    fn release_late_width(&self) -> Real {
        RELEASE_MS_BAND[self.forgiveness.level.index()][1] * self.forgiveness.tempo
    }

    /// The forgiveness's error for the window of `id`, its cost inside priced and scaled by the
    /// club's inside gain.
    fn error(&self, id: Priced, value: Real, width: Real, k: Real) -> Real {
        self.forgiveness.priced(
            value,
            width,
            k,
            self.price(id),
            inside_gain(&self.tape.spec.club_id),
        )
    }

    /// The width that prices the cost inside the window of `id`, in its unit: the reach's in reach
    /// units.
    fn price(&self, id: Priced) -> Real {
        let unit = if id == Priced::Direct(REACH) {
            self.reach_unit()
        } else {
            1.0
        };
        price(id) * unit
    }

    /// The reach's window and price are in this unit, in shares of a full turn: a full turn, but a
    /// putt's own stroke. A putter's distance error grows with its stroke, so a putt past its
    /// window is long or short by a share of its mark, as a full swing is.
    fn reach_unit(&self) -> Real {
        reach_unit(&self.tape.spec)
    }

    /// Each derived channel's half widths before tolerance, below and above its centre: the let-go
    /// window's image on this swing's turn, widened by IMAGE_MARGIN, and never under its floor.
    fn derived_widths(&self, image: Option<&[Vector2; 5]>) -> [Vector2; 5] {
        let tw = self.forgiveness.tempo;
        let t_img = self.forgiveness.tolerance / IMAGE_MARGIN;
        Channel::ALL.map(|c| {
            let image = image.map_or(Vector2::default(), |image| image[c as usize]);
            Vector2::new(
                maxf(c.floor() * tw, image.x / t_img),
                maxf(c.floor() * tw, image.y / t_img),
            )
        })
    }

    fn derived_error(&self, dw: &[Vector2; 5], c: Channel, value: Real) -> Real {
        let w = dw[c as usize];
        self.error(
            Priced::Derived(c),
            value,
            if value > 0.0 { w.y } else { w.x },
            1.0,
        )
    }

    /// What letting go at either edge of the let-go window does to each derived channel on this
    /// swing's own turn, against the same turn let go on time. None for a swing with no top.
    fn own_image(&self, on_time_reading: &Reading) -> Option<[Vector2; 5]> {
        let on_time = self.on_time_usec();
        if on_time < 0 {
            return None;
        }
        let edges = release_edges_usec(self.forgiveness.level);
        let mut image = [Vector2::default(); 5];
        for edge in [-edges[0], edges[1]] {
            let mut d = m::deltas(
                &m::read(&self.run_again(on_time + edge)),
                on_time_reading,
                &self.p.body,
            );
            d.speed_scale = 1.0 - overspeed(d.speed_scale);
            for c in Channel::ALL {
                let v = image[c as usize];
                image[c as usize] = Vector2::new(maxf(v.x, -c.of(&d)), maxf(v.y, c.of(&d)));
            }
        }
        Some(image)
    }

    fn reach(&self) -> Real {
        self.p.theta_max / m::full_turn_rad()
    }

    /// The let-go's window once the top is known: from, to and at, on the swing clock.
    fn release_window(&self) -> [i64; 3] {
        let at = self.start + self.p.top_usec + self.reference.release_after_top_usec;
        let edges = release_edges_usec(self.forgiveness.level);
        [at - edges[0], at + edges[1], at]
    }

    /// The target reach: the address swing length.
    fn target(&self) -> Real {
        self.tape.spec.swing_length
    }

    /// The instant the reference lets go after this swing's own top, or -1.
    fn on_time_usec(&self) -> i64 {
        if self.p.top_usec < 0 {
            return -1;
        }
        self.p.top_usec + self.reference.release_after_top_usec
    }

    /// The pendulum run again from the same targets and hold, let go at `let_go_usec` (-1 never).
    fn run_again(&self, let_go_usec: i64) -> Pendulum {
        let mut p = Pendulum::new(self.p.body.clone());
        if let_go_usec >= 0 && self.p.hold_from >= 0 {
            p.let_go(let_go_usec);
        }
        let mut last = 0;
        for &told in &self.told {
            let at = match told {
                Told::Target(at, angle) => {
                    p.step_to(at);
                    p.set_target(at, angle);
                    at
                }
                Told::Hold(at) => {
                    p.step_to(at);
                    p.press(at);
                    at
                }
            };
            last = at;
        }
        let mut t = last;
        while p.impact.is_none() && t < last + 5_000_000 {
            t += 100_000;
            p.step_to(t);
        }
        p
    }

    /// Milliseconds the hold was let go after the reference's, counted from each swing's own top.
    fn release_offset_ms(&self) -> Real {
        if self.p.release_at < 0 {
            return 0.0;
        }
        ((self.p.release_at - self.p.top_usec) - self.reference.release_after_top_usec) as Real
            / 1000.0
    }

    /// The turn from the top against the reference stroke's. Positive is faster.
    fn rush(&self) -> Real {
        let own = self.pace_usec();
        if own > 0 {
            self.reference.pace_s * 1e6 / own as Real - 1.0
        } else {
            0.0
        }
    }

    /// Microseconds the mouse took from its first move down from the top to PACE_TO of the way
    /// back to address.
    fn pace_usec(&self) -> i64 {
        let Some(top_k) = self.top_index() else {
            return -1;
        };
        if self.trace[top_k].x >= 0.0 {
            return -1;
        }
        let x_top = self.trace[top_k].x;
        let mut from = -1;
        let mut last = 0.0;
        for k in top_k + 1..self.trace.len() {
            let p = (self.trace[k].x - x_top) / -x_top;
            if from < 0 && p > 0.0 {
                from = self.trace_usec[k];
            }
            if p >= m::PACE_TO {
                let span = (self.trace_usec[k] - self.trace_usec[k - 1]) as Real;
                return golf_sim_base::fm::round(
                    self.trace_usec[k - 1] as Real
                        + span * (m::PACE_TO - last) / maxf(p - last, 1e-9),
                ) as i64
                    - from;
            }
            last = p;
        }
        -1
    }

    /// The mean height of the downswing's first stretch above the backswing at the same turn.
    fn transition(&self) -> Real {
        let Some(top_k) = self.top_index() else {
            return 0.0;
        };
        if top_k == 0 {
            return 0.0;
        }
        let x_top = self.trace[top_k].x;
        let impact = self.impact().map_or(i64::MAX, |i| i.usec);
        let mut sum = 0.0;
        let mut n = 0;
        for k in top_k + 1..self.trace.len() {
            if self.trace_usec[k] > impact {
                break;
            }
            let progress = (self.trace[k].x - x_top) / maxf(-x_top, 1e-6);
            if progress > TRANSITION_TO {
                break;
            }
            if progress <= 0.0 {
                continue;
            }
            sum += -self.trace[k].y - -self.backswing_y(self.trace[k].x, top_k);
            n += 1;
        }
        if n > 0 { sum / n as Real } else { 0.0 }
    }

    /// The trace point of the furthest turn before the ball.
    fn top_index(&self) -> Option<usize> {
        let impact = self.impact().map_or(1 << 62, |i| i.usec);
        let mut best: Option<usize> = None;
        for k in 0..self.trace.len() {
            if self.trace_usec[k] > impact {
                break;
            }
            if best.is_none_or(|best| self.trace[k].x < self.trace[best].x) {
                best = Some(k);
            }
        }
        best
    }

    fn backswing_y(&self, x: Real, top_k: usize) -> Real {
        let mut best = 0.0;
        let mut gap = Real::INFINITY;
        for k in 0..=top_k {
            let g = (self.trace[k].x - x).abs();
            if g < gap {
                gap = g;
                best = self.trace[k].y;
            }
        }
        best
    }

    /// The mouse's height at `usec` against address, positive toward the ball.
    fn height_at(&self, usec: i64) -> Real {
        let k = self.trace_usec.partition_point(|&at| at <= usec);
        if k > 0 { -self.trace[k - 1].y } else { 0.0 }
    }

    /// The channels of the direct measurements `m`, with each checkpoint appended to `out` in
    /// judging order. `placed` names the measurements a caller placed. `without` names a derived
    /// channel to leave at the on-time reading.
    fn channels_of(
        &self,
        measured: &Measured,
        measures: &Measures,
        m_in: [Real; 6],
        placed: &[&str],
        out: &mut Vec<Checkpoint>,
        without: Option<Channel>,
    ) -> Channels {
        let f = &self.forgiveness;
        let mut mv = m_in;
        let mut ch = Channels::default();
        let w = self.widths();
        let target = self.target();
        let mut dev = [0.0; 6];
        for (k, id) in DIRECT.iter().enumerate() {
            dev[k] = mv[k] - self.centre(id);
        }
        let [reach_k, release_k, transition_k, rush_k, decel_k, hips_k] = [0, 1, 2, 3, 4, 5];

        let reach_past =
            f.strength * REACH_POWER * soft(f.band(dev[reach_k], w[reach_k]), w[reach_k]);
        let reach_inside =
            self.error(Priced::Direct(REACH), dev[reach_k], w[reach_k], REACH_POWER) - reach_past;
        ch.power = clampf(target + reach_past, 0.0, 1.1);
        let overswing_face =
            (reach_inside + maxf(reach_past, 0.0)) / REACH_POWER * OVERSWING_FACE_DEG;
        let reach = self.direct(
            out,
            REACH,
            "Reach",
            "share of a full turn",
            &mv,
            dev[reach_k],
            &w,
            format!(
                "{}% of a full turn; the window is {} to {}%",
                roundi(mv[reach_k] * 100.0),
                roundi((target - w[reach_k] * f.tolerance) * 100.0),
                roundi((target + w[reach_k] * f.tolerance) * 100.0)
            ),
        );
        if reach.1 > 0.0 {
            fault(
                &mut ch,
                out,
                reach,
                "OVERSWING",
                format!(
                    "you turned back {}% past your swing length: the club came down late and open",
                    roundi(dev[reach_k] / self.reach_unit() * 100.0)
                ),
                "long",
                "Stop the turn at the mark on the pendulum.",
            );
        } else if reach.1 < 0.0 {
            fault(
                &mut ch,
                out,
                reach,
                "SHORT_SWING",
                format!(
                    "you turned back {}% short of your swing length",
                    roundi(-dev[reach_k] / self.reach_unit() * 100.0)
                ),
                "short",
                "Turn back to the mark on the pendulum.",
            );
        }

        // The let-go: placed at the centre, the pendulum reads as the same turn let go on time.
        let never = mv[release_k].is_nan();
        let release_placed = placed.contains(&RELEASE);
        let mut reading = measured.reading;
        let mut d: Option<Deltas> = None;
        if release_placed && dev[release_k] != 0.0 {
            reading =
                m::read(&self.run_again(self.on_time_usec() + roundi(dev[release_k] * 1000.0)));
        }
        if !release_placed || dev[release_k] != 0.0 {
            d = Some(m::deltas(&reading, &measures.on_time_reading, &self.p.body));
        }
        let delta = |c: Channel, default: Real| {
            if Some(c) == without {
                return default;
            }
            d.map_or(default, |d| c.of(&d))
        };
        let dw = self.derived_widths(measures.image.as_ref());
        if never {
            mv[release_k] = (f.tolerance + NEVER_WIDTHS) * self.release_late_width();
            dev[release_k] = mv[release_k];
        }
        let offset_ms = self.reference.release_after_top_usec / 1000;
        let release_words = if never {
            "never".to_owned()
        } else {
            format!("{:+}", roundi(dev[release_k]))
        };
        let mut release = self.direct(
            out,
            RELEASE,
            "Let-go",
            "ms against the reference",
            &mv,
            dev[release_k],
            &w,
            format!(
                "{}{}; the window is {} ms early to {} ms late of {} ms after the top",
                release_words,
                if never { "" } else { " ms" },
                roundi(w[release_k] * f.tolerance),
                roundi(self.release_late_width() * f.tolerance),
                offset_ms
            ),
        );
        if never {
            release.1 = NEVER_WIDTHS;
            fault(
                &mut ch,
                out,
                release,
                "LATE_RELEASE",
                "you never let go of the button: the club arrived behind your hands".to_owned(),
                "late",
                "",
            );
        } else if release.1 < 0.0 {
            fault(
                &mut ch,
                out,
                release,
                "EARLY_RELEASE",
                format!(
                    "you let go {} ms early: club speed peaked {} ms before the ball",
                    roundi(-dev[release_k]),
                    reading.peak_before_usec / 1000
                ),
                "early",
                "",
            );
        } else if release.1 > 0.0 {
            fault(
                &mut ch,
                out,
                release,
                "LATE_RELEASE",
                format!(
                    "you let go {} ms late: the club arrived behind your hands",
                    roundi(dev[release_k])
                ),
                "late",
                "",
            );
        }

        let speed = overspeed(delta(Channel::Speed, 1.0));
        ch.speed_scale = 1.0 - self.derived_error(&dw, Channel::Speed, 1.0 - speed);
        ch.loft_deg = self.derived_error(&dw, Channel::Loft, delta(Channel::Loft, 0.0));
        ch.low_point_m = self.derived_error(&dw, Channel::LowPoint, delta(Channel::LowPoint, 0.0));
        ch.depth_m = self.derived_error(&dw, Channel::Depth, delta(Channel::Depth, 0.0));
        let lean_face = self.derived_error(&dw, Channel::Face, delta(Channel::Face, 0.0));

        let transition = self.direct(
            out,
            TRANSITION,
            "Start down",
            "units up the screen",
            &mv,
            dev[transition_k],
            &w,
            format!(
                "{}; the window is {} ± {}",
                signed2(mv[transition_k]),
                signed2(IDEAL_DROP),
                fixed(w[transition_k] * f.tolerance, 2)
            ),
        );
        ch.path_deg = self.error(
            Priced::Direct(TRANSITION),
            dev[transition_k],
            w[transition_k],
            PATH_DEG_PER_UNIT,
        );
        if transition.1 > 0.0 {
            fault(
                &mut ch,
                out,
                transition,
                "OVER_THE_TOP",
                format!(
                    "you started down {} up the screen of your backswing",
                    fixed(dev[transition_k] + IDEAL_DROP, 2)
                ),
                "outside",
                "",
            );
        } else if transition.1 < 0.0 {
            fault(
                &mut ch,
                out,
                transition,
                "DROPPED_INSIDE",
                format!(
                    "you started down {} below your backswing",
                    fixed(-(dev[transition_k] + IDEAL_DROP), 2)
                ),
                "inside",
                "",
            );
        }

        // The turn: thrown from the top it starts the path outside. Slowing into the ball, the
        // club flips past the hands as the pendulum does.
        let rush_dev = maxf(dev[rush_k], 0.0);
        let decel_dev = maxf(dev[decel_k], 0.0);
        ch.path_deg += self.error(Priced::Direct(RUSH), rush_dev, w[rush_k], RUSH_PATH_DEG);
        let slowed = self.error(Priced::Direct(DECEL), decel_dev, w[decel_k], 1.0);
        let g = self.reference.decel_gains;
        ch.speed_scale += slowed * g[0];
        ch.loft_deg += slowed * g[1];
        ch.low_point_m += slowed * g[3];
        let turn_face = slowed * g[2];
        let rush_raw = measures.rush_raw;
        let rush_words = format!(
            "{}% {}",
            roundi(rush_raw * 100.0).abs(),
            if rush_raw >= 0.0 { "faster" } else { "slower" }
        );
        let rush = self.direct(
            out,
            RUSH,
            "Turn from the top",
            "share faster than smooth",
            &mv,
            rush_dev,
            &w,
            format!(
                "{rush_words} than a smooth start; the window is up to {}% faster",
                roundi(w[rush_k] * f.tolerance * 100.0)
            ),
        );
        if rush.1 > 0.0 {
            fault(
                &mut ch,
                out,
                rush,
                "RUSHED",
                format!(
                    "you threw the turn from the top, {}% faster than a smooth start",
                    roundi(dev[rush_k] * 100.0)
                ),
                "rushed",
                "",
            );
        }
        let decel_raw = measures.decel_raw;
        let decel_words = if decel_raw > 0.0 {
            format!("slowed {}%", roundi(decel_raw * 100.0))
        } else {
            "kept its speed".to_owned()
        };
        let decel = self.direct(
            out,
            DECEL,
            "Turn into the ball",
            "share slower than smooth",
            &mv,
            decel_dev,
            &w,
            format!(
                "{decel_words}; the window is a slowing under {}%",
                roundi(w[decel_k] * f.tolerance * 100.0)
            ),
        );
        if decel.1 > 0.0 {
            fault(
                &mut ch,
                out,
                decel,
                "DECELERATED",
                format!(
                    "your turn slowed {}% more than a smooth one before the ball",
                    roundi(dev[decel_k] * 100.0)
                ),
                "slowed",
                "",
            );
        }

        ch.face_deg = FACE_FOLLOWS_PATH * ch.path_deg + lean_face + turn_face + overswing_face;

        let hips = self.direct(
            out,
            HIPS,
            "Hips at the ball",
            "units up the screen",
            &mv,
            dev[hips_k],
            &w,
            format!(
                "{}; the window is within {}",
                signed2(mv[hips_k]),
                fixed(w[hips_k] * f.tolerance, 2)
            ),
        );
        let hands = self.error(Priced::Direct(HIPS), dev[hips_k], w[hips_k], HIP_M_PER_UNIT);
        ch.toe_m = -hands;
        ch.depth_m -= hands;
        if hips.1 > 0.0 {
            fault(
                &mut ch,
                out,
                hips,
                "EARLY_EXTENSION",
                format!(
                    "your hips moved {} toward the ball (up the screen) through impact",
                    fixed(mv[hips_k], 2)
                ),
                "toward the ball",
                "",
            );
        } else if hips.1 < 0.0 {
            fault(
                &mut ch,
                out,
                hips,
                "DIPPED",
                format!(
                    "your hips backed {} away from the ball (down the screen) through impact",
                    fixed(-mv[hips_k], 2)
                ),
                "away",
                "Keep the mouse level through the ball.",
            );
        }

        let t = f.tolerance;
        let lost = 1.0 - speed;
        let ws = dw[Channel::Speed as usize];
        self.derived(
            out,
            "wc.speed",
            "Club speed",
            "share lost",
            lost,
            ws,
            ["slow", "fast"],
            format!(
                "{}% of on time; the window is {}% fast to {}% slow",
                roundi(speed * 100.0),
                fixed(ws.x * t * 100.0, 1),
                fixed(ws.y * t * 100.0, 1)
            ),
        );
        let loft = delta(Channel::Loft, 0.0);
        let wl = dw[Channel::Loft as usize];
        self.derived(
            out,
            "wc.loft",
            "Loft",
            "degrees",
            loft,
            wl,
            ["added", "taken off"],
            format!(
                "{}°; the window is {}° to {}°",
                signed(loft, 1),
                signed(-wl.x * t, 1),
                signed(wl.y * t, 1)
            ),
        );
        let low = delta(Channel::LowPoint, 0.0);
        let wp = dw[Channel::LowPoint as usize];
        self.derived(
            out,
            "wc.low_point",
            "Low point",
            "metres",
            low,
            wp,
            ["ahead", "behind"],
            format!(
                "{} cm; the window is {} to {} cm",
                signed(low * 100.0, 1),
                signed(-wp.x * t * 100.0, 1),
                signed(wp.y * t * 100.0, 1)
            ),
        );
        let depth = delta(Channel::Depth, 0.0);
        let wd = dw[Channel::Depth as usize];
        self.derived(
            out,
            "wc.depth",
            "Depth",
            "metres",
            depth,
            wd,
            ["fat", "thin"],
            format!(
                "{} mm; the window is {} to {} mm",
                signed(depth * 1000.0, 0),
                signed(-wd.x * t * 1000.0, 0),
                signed(wd.y * t * 1000.0, 0)
            ),
        );
        let face = delta(Channel::Face, 0.0);
        let wf = dw[Channel::Face as usize];
        self.derived(
            out,
            "wc.face",
            "Face from the shaft",
            "degrees",
            face,
            wf,
            ["open", "closed"],
            format!(
                "{}°; the window is {}° to {}°",
                signed(face, 1),
                signed(-wf.x * t, 1),
                signed(wf.y * t, 1)
            ),
        );
        ch
    }

    /// A direct checkpoint, appended to `out`: its index there and its signed widths past its
    /// window, on the side of `dev`.
    #[allow(clippy::too_many_arguments)]
    fn direct(
        &self,
        out: &mut Vec<Checkpoint>,
        id: &'static str,
        name: &'static str,
        unit: &'static str,
        mv: &[Real; 6],
        dev: Real,
        w: &[Real; 6],
        text: String,
    ) -> (usize, Real) {
        let f = &self.forgiveness;
        let k = direct_index(id).unwrap_or(0);
        let width = self.side_width(w, id, dev);
        let mut cp = Checkpoint {
            id,
            name,
            unit,
            measured: mv[k],
            centre: self.centre(id),
            half_width: w[k] * f.tolerance,
            text,
            ..Checkpoint::default()
        };
        if id == RELEASE {
            cp.upper_half_width = self.release_late_width() * f.tolerance;
        }
        cp.position = f.position(mv[k] - cp.centre, width);
        if id == RELEASE {
            cp.set_pure_share(PURE_SHARE[f.level.index()], true);
        } else {
            cp.pure_position = 1.0;
        }
        if cp.position < -1.0 && (id == RUSH || id == DECEL) {
            cp.side = "slower";
        }
        out.push(cp);
        (out.len() - 1, soft(f.band(dev, width), width) / width)
    }

    #[allow(clippy::too_many_arguments)]
    fn derived(
        &self,
        out: &mut Vec<Checkpoint>,
        id: &'static str,
        name: &'static str,
        unit: &'static str,
        value: Real,
        widths: Vector2,
        sides: [&'static str; 2],
        text: String,
    ) {
        let f = &self.forgiveness;
        let mut cp = Checkpoint {
            id,
            name,
            unit,
            measured: value,
            half_width: widths.x * f.tolerance,
            upper_half_width: widths.y * f.tolerance,
            position: f.position(value, if value > 0.0 { widths.y } else { widths.x }),
            derived_from: derived_from(id),
            text,
            ..Checkpoint::default()
        };
        if !cp.inside() {
            cp.side = if cp.position > 0.0 {
                sides[0]
            } else {
                sides[1]
            };
            cp.fix = "This follows from the let-go: let go on time.".to_owned();
        }
        out.push(cp);
    }

    fn judged_with(&self, placed: &Placement<'_>, without: Option<Channel>) -> Option<Judged> {
        let measured = self.measure()?;
        let mut j = Judged::default();
        let Some(measures) = &measured.judged else {
            return Some(j);
        };
        let mut mv = measures.m;
        let mut ids = Vec::new();
        for &(id, at) in placed {
            // A scheme refuses an unknown id first; the reference ignores one it is handed.
            let Some(k) = direct_index(id) else {
                continue;
            };
            mv[k] = self.centre(id) + at * self.half(id, at);
            ids.push(id);
        }
        j.channels = self.channels_of(measured, measures, mv, &ids, &mut j.checkpoints, without);
        Some(j)
    }
}

fn direct_index(id: &str) -> Option<usize> {
    DIRECT.iter().position(|&direct| direct == id)
}

/// Names the fault a direct checkpoint's miss makes, on the channels and as the checkpoint's side
/// and fix.
fn fault(
    ch: &mut Channels,
    out: &mut [Checkpoint],
    cp: (usize, Real),
    id: &'static str,
    text: String,
    side: &'static str,
    fix: &str,
) {
    let checkpoint = &mut out[cp.0];
    ch.add_fault(id, checkpoint.id, cp.1.abs(), text, fix.to_owned());
    checkpoint.side = side;
    checkpoint.fix = ch.faults[ch.faults.len() - 1].fix_text();
}

/// A number as the engine writes "%.Nf".
fn fixed(value: Real, decimals: usize) -> String {
    format!("{value:.decimals$}")
}

/// A number as the engine writes "%+.Nf".
fn signed(value: Real, decimals: usize) -> String {
    format!("{value:+.decimals$}")
}

fn signed2(value: Real) -> String {
    signed(value, 2)
}

impl Scheme for WeightedClub {
    fn tape(&self) -> &Tape {
        &self.tape
    }

    fn tape_mut(&mut self) -> &mut Tape {
        &mut self.tape
    }

    /// A stamp after the impact moves only the clock: the swing is judged on what came before the
    /// ball, however late the host feeds the rest.
    fn on_stamp(&mut self, stamp: Stamp) {
        let t = stamp.usec - self.start;
        self.p.step_to(t);
        if self.p.impact.is_some_and(|impact| t > impact.usec) {
            self.advance(stamp.usec);
            return;
        }
        match stamp.input {
            Input::Motion(raw) => {
                let raw = Vector2::new(raw.x, raw.y);
                self.at = self.at.plus(raw.over(self.tape.calibration.px_per_unit));
                self.raw_x += raw.x;
                self.min_raw_x = minf(self.min_raw_x, self.raw_x);
                self.trace_usec.push(t);
                self.trace.push(self.at);
                let angle = clampf(-self.at.x, FINISH_LIMIT, TURN_LIMIT) * m::full_turn_rad();
                self.p.set_target(t, angle);
                self.told.push(Told::Target(t, angle));
            }
            Input::ButtonDown(LEFT_BUTTON) | Input::LaneDown(HOLD_LANE) if self.click.latched => {
                // The second click of a clicked hinge lets go, and its release is no let-go.
                self.click = Click {
                    latched: false,
                    spent: true,
                };
                self.let_go(t);
            }
            Input::ButtonUp(LEFT_BUTTON) | Input::LaneUp(HOLD_LANE) if self.click.spent => {
                self.click.spent = false;
            }
            Input::ButtonUp(LEFT_BUTTON) | Input::LaneUp(HOLD_LANE)
                if self.down
                    && self.click_hinge
                    && self.let_go_at < 0
                    && t - self.pressed_at <= CLICK_MAX_USEC
                    && self.p.theta_max < CLICK_BEFORE_TURN_RAD =>
            {
                // A bare click at address sets the hinge, and it holds until the next click.
                self.click.latched = true;
            }
            Input::ButtonDown(LEFT_BUTTON) | Input::LaneDown(HOLD_LANE) if !self.down => {
                self.down = true;
                if self.pressed_at < 0 {
                    self.pressed_at = t;
                }
                self.p.press(t);
                self.told.push(Told::Hold(t));
            }
            Input::ButtonUp(LEFT_BUTTON) | Input::LaneUp(HOLD_LANE) if self.down => self.let_go(t),
            _ => {}
        }
        self.advance(stamp.usec);
    }

    fn advance(&mut self, usec: i64) {
        self.heard = self.heard.max(usec - self.start);
        self.p.step_to(self.heard);
    }

    fn is_done(&self) -> bool {
        self.p.impact.is_some_and(|impact| self.heard > impact.usec)
    }

    fn impact_usec(&self) -> i64 {
        self.p.impact.map_or(-1, |impact| self.start + impact.usec)
    }

    /// The top is the arm's highest turn, known once the arm has turned down from it.
    fn top_usec(&self) -> i64 {
        if self.p.theta_max < 0.2 {
            return -1;
        }
        if self.p.impact.is_none() && (self.p.thd >= 0.0 || self.p.th > self.p.theta_max - 0.02) {
            return -1;
        }
        self.start + self.p.top_usec
    }

    fn judge_version(&self) -> &'static str {
        JUDGE_VERSION
    }

    fn lanes(&self) -> Vec<&'static str> {
        vec!["hold"]
    }

    /// The left button is the hinge beside the hold lane, so a binding leaves it to the scheme.
    fn reads_buttons(&self) -> Vec<i64> {
        vec![LEFT_BUTTON]
    }

    fn wants_pointer(&self) -> bool {
        true
    }

    fn help(&self) -> String {
        if self.click_hinge {
            return "Click the left button or the hold key to set the hinge, move the mouse left to turn back and right to unwind, and click again on the way down to let go. Up the screen is toward the ball.".to_owned();
        }
        "Hold the left button or the hold key, move the mouse left to turn back and right to unwind, and let go on the way down. Up the screen is toward the ball.".to_owned()
    }

    fn judged(&self, placed: &Placement<'_>) -> Option<Judged> {
        self.judged_with(placed, None)
    }

    fn judged_without(&self, derived_id: &str) -> Option<Channels> {
        let channel = DERIVED
            .iter()
            .find(|(id, _)| *id == derived_id)
            .map(|&(_, c)| c);
        let measured = self.measure()?;
        let Some(measures) = &measured.judged else {
            return Some(Channels::default());
        };
        let mut unused = Vec::new();
        Some(self.channels_of(measured, measures, measures.m, &[], &mut unused, channel))
    }

    fn panel_at(&self, usec: i64) -> Panel {
        let t = usec - self.start;
        let pressed = self.pressed_at >= 0 && t >= self.pressed_at;
        let let_go = self.let_go_at >= 0 && t >= self.let_go_at;
        let top = self.top_usec();
        let topped = top >= 0 && usec >= top;
        let hint = if !pressed {
            "Hold the left button or the hold key, then turn back with the mouse to the mark."
        } else if !topped {
            "Turn back to the mark, then unwind."
        } else if !let_go {
            "Let go on the way down."
        } else {
            ""
        };
        let note = if self.practice {
            format!(
                "Practice swing {} of {PRACTICE}",
                self.tape.calibration.swings + 1
            )
        } else {
            String::new()
        };
        let lane = Lane {
            label: self.lanes()[HOLD_LANE as usize].to_owned(),
            held: pressed && !let_go,
            down_usec: if pressed {
                self.start + self.pressed_at
            } else {
                -1
            },
            up_usec: if let_go {
                self.start + self.let_go_at
            } else {
                -1
            },
            target: topped.then(|| {
                let [from_usec, to_usec, at_usec] = self.release_window();
                Target {
                    from_usec,
                    to_usec,
                    at_usec,
                }
            }),
            target_on_press: false,
            checkpoint_id: RELEASE.to_owned(),
        };
        let mut pendulum = panel::Pendulum {
            reach_rad: self.target() * m::full_turn_rad(),
            holding: lane.held,
            ..panel::Pendulum::default()
        };
        let p = &self.p;
        if !p.rec_usec.is_empty() {
            let k = p.row_at(t);
            pendulum.arm_rad = p.rec_th[k];
            pendulum.club_rad = p.rec_th[k] + p.rec_be[k];
            for n in (1..=TRAIL_SAMPLES).rev() {
                let at = t - n * TRAIL_STEP_USEC;
                let back = p.row_at(at);
                if p.rec_usec[back] <= at {
                    pendulum
                        .trail
                        .push([p.rec_th[back], p.rec_th[back] + p.rec_be[back]]);
                }
            }
        }
        if topped {
            pendulum.top_rad = p.theta_max;
            pendulum.target_release_rad =
                self.reference.release_share(m::reach_step(self.reach())) * p.theta_max;
        }
        Panel {
            hint: hint.to_owned(),
            note,
            lanes: vec![lane],
            pendulum: Some(pendulum),
            ..Panel::default()
        }
    }

    fn windows(&self) -> Vec<Window> {
        if !self.is_done() || self.practice {
            return Vec::new();
        }
        let [from_usec, to_usec, at_usec] = self.release_window();
        vec![Window {
            checkpoint_id: RELEASE,
            lane: HOLD_LANE,
            row: "",
            edge_up: true,
            from_usec,
            to_usec,
            at_usec,
            bound: false,
            label: "let go: lag, speed",
        }]
    }

    fn demos(&self, _last: Option<&Tape>) -> Vec<Tape> {
        tapes::demos(&self.tape)
    }

    fn examples(&self) -> Vec<Tape> {
        tapes::examples(&self.tape)
    }

    /// A practice swing's turn, in raw pointer pixels, sizes one calibrated unit to the median
    /// turn of the practice swings so far.
    fn calibrated(&self) -> Calibration {
        if !(self.practice && self.is_done()) {
            return self.tape.calibration.clone();
        }
        let mut c = self.tape.calibration.clone();
        let mut turns: Vec<Variant> = if c.swings == 0 {
            Vec::new()
        } else {
            match c.extra.get("turns_px") {
                Some(Variant::Array(turns)) => turns.items.clone(),
                _ => Vec::new(),
            }
        };
        turns.push(snappedf(-self.min_raw_x, 0.01).into());
        let mut sorted: Vec<Real> = turns.iter().filter_map(number).collect();
        sorted.sort_by(Real::total_cmp);
        let turns = Variant::Array(Array::new(turns));
        let mut entries = c.extra.entries().to_vec();
        match entries
            .iter_mut()
            .find(|(key, _)| key.as_str() == Some("turns_px"))
        {
            Some(entry) => entry.1 = turns,
            None => entries.push(("turns_px".into(), turns)),
        }
        c.extra = Dict::new(entries);
        c.swings += 1;
        c.px_per_unit = maxf(sorted[sorted.len() / 2], MIN_PX_PER_UNIT);
        c
    }

    fn practice_note(&self) -> String {
        if !(self.practice && self.is_done()) {
            return String::new();
        }
        let c = self.calibrated();
        let line = format!(
            "Practice swing {} of {}: a full turn is {} px.",
            c.swings,
            PRACTICE,
            roundi(c.px_per_unit)
        );
        if c.swings >= PRACTICE {
            line + " The next swing plays."
        } else {
            line
        }
    }
}

fn number(value: &Variant) -> Option<Real> {
    match value {
        Variant::Float(value) => Some(value.value()),
        Variant::Int(value) => Some(value.value() as Real),
        _ => None,
    }
}
