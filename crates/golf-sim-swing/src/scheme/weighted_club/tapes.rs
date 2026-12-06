//! Weighted Club's scripted tapes: a scripted swing on any head, the demos (the reference swing,
//! then the named misses) and the examples (the swing lab's fault catalogue).

use golf_sim_base::{
    Real, fm,
    num::{clampf, smoothstep},
};

use super::{
    super::{
        Scheme,
        forgiveness::Forgiveness,
        maxf, minf,
        stamp::{Input, Stamp},
        tape::Tape,
    },
    DECEL, HIPS, IDEAL_DROP, LEFT_BUTTON, PRACTICE, Priced, REACH, RELEASE, RUSH, TRANSITION,
    TURN_LIMIT, WeightedClub,
    club_mapping::{self as m, LetGo, Turn},
    pendulum::{Body, Vector2},
    price, reach_unit,
    reference::Reference,
    release_edges_usec,
};

/// How far past its band a miss demo's fault lands, in prices, and how close a solve stops.
const MISS_PRICES: Real = 1.0;
const MISS_CLOSE: Real = 0.05;
const MISS_STEPS: usize = 16;

/// A script option a miss demo moves, and its two first guesses and bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Option_ {
    Transition,
    Jerk,
    Fade,
    Hip,
    Reach,
}

struct Miss {
    note: &'static str,
    fault: &'static str,
    checkpoint: &'static str,
    side: &'static str,
    /// The option, its two first guesses, and its bounds. A reach's guesses are offsets from the
    /// address swing length in reach units.
    moves: Option<(Option_, Real, Real, Real, Real)>,
}

const NO_BOUND: (Real, Real) = (Real::NEG_INFINITY, Real::INFINITY);

/// The miss demos, in the order the demo player steps through them.
const MISSES: [Miss; 10] = [
    Miss {
        note: "cast",
        fault: "EARLY_RELEASE",
        checkpoint: RELEASE,
        side: "early",
        moves: None,
    },
    Miss {
        note: "late release",
        fault: "LATE_RELEASE",
        checkpoint: RELEASE,
        side: "late",
        moves: None,
    },
    Miss {
        note: "over the top",
        fault: "OVER_THE_TOP",
        checkpoint: TRANSITION,
        side: "outside",
        moves: Some((Option_::Transition, 0.12, 0.2, NO_BOUND.0, NO_BOUND.1)),
    },
    Miss {
        note: "dropped inside",
        fault: "DROPPED_INSIDE",
        checkpoint: TRANSITION,
        side: "inside",
        moves: Some((Option_::Transition, -0.2, -0.3, NO_BOUND.0, NO_BOUND.1)),
    },
    Miss {
        note: "jerk from the top",
        fault: "RUSHED",
        checkpoint: RUSH,
        side: "rushed",
        moves: Some((Option_::Jerk, 0.1, 0.3, 0.0, 3.0)),
    },
    Miss {
        note: "decelerated",
        fault: "DECELERATED",
        checkpoint: DECEL,
        side: "slowed",
        moves: Some((Option_::Fade, 0.2, 0.4, 0.0, 3.0)),
    },
    Miss {
        note: "hips toward the ball",
        fault: "EARLY_EXTENSION",
        checkpoint: HIPS,
        side: "toward the ball",
        moves: Some((Option_::Hip, 0.2, 0.3, NO_BOUND.0, NO_BOUND.1)),
    },
    Miss {
        note: "hips away",
        fault: "DIPPED",
        checkpoint: HIPS,
        side: "away",
        moves: Some((Option_::Hip, -0.2, -0.3, NO_BOUND.0, NO_BOUND.1)),
    },
    Miss {
        note: "overswing",
        fault: "OVERSWING",
        checkpoint: REACH,
        side: "long",
        moves: Some((Option_::Reach, 0.1, 0.2, 0.0, Real::INFINITY)),
    },
    Miss {
        note: "short backswing",
        fault: "SHORT_SWING",
        checkpoint: REACH,
        side: "short",
        moves: Some((Option_::Reach, -0.1, -0.2, Real::NEG_INFINITY, 0.0)),
    },
];

/// When a scripted swing lets go, against the reference's let-go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Release {
    Ms(Real),
    Never,
}

/// A scripted swing's options.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Script {
    /// Share of a full turn; None is the address swing length.
    pub reach: Option<Real>,
    /// The downswing's length over the reference's.
    pub tempo: Real,
    pub release: Release,
    pub profile: Turn,
    /// How much of the profile, blended into the smooth downswing.
    pub amount: Real,
    /// Height of the downswing's first stretch, toward the ball positive.
    pub transition: Real,
    /// Height at the ball.
    pub hip: Real,
    /// False never presses.
    pub hold: bool,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            reach: None,
            tempo: 1.0,
            release: Release::Ms(0.0),
            profile: Turn::Smooth,
            amount: 1.0,
            transition: IDEAL_DROP,
            hip: 0.0,
            hold: true,
        }
    }
}

/// The no-release turn's top, by [reach, profile, down_s, amount]: the same for every probe that
/// moves only the mouse's height or the let-go.
type Tops = Vec<((u64, Turn, u64, u64), i64)>;

/// A fresh scheme fed the whole tape, as the reference replays one.
fn replay(tape: &Tape) -> WeightedClub {
    let mut s = WeightedClub::new(tape);
    for &stamp in &tape.stamps {
        s.feed(stamp);
        s.advance(stamp.usec);
    }
    s.advance(tape.last_usec() + super::super::OVERRUN_USEC);
    s
}

/// A scripted Weighted Club swing on `head`, its stamps in time order from the head's start. The
/// tape's calibration is the head's, past practice.
pub fn script_tape(head: &Tape, note: &str, o: &Script) -> Tape {
    script_tape_with(head, note, o, &mut Vec::new())
}

fn script_tape_with(head: &Tape, note: &str, o: &Script, tops: &mut Tops) -> Tape {
    let mut t = head.head();
    t.note = note.to_owned();
    t.calibration.swings = t.calibration.swings.max(PRACTICE);
    let f = Forgiveness::of(t.forgiveness);
    let reference = Reference::for_spec(&t.spec, t.forgiveness);
    let length = t.spec.swing_length;
    let reach = o.reach.unwrap_or(length);
    let down_s = reference.tempo_s * o.tempo;
    let mut release_usec = -1;
    if o.hold
        && let Release::Ms(release) = o.release
    {
        let turn = (
            reach.to_bits(),
            o.profile,
            down_s.to_bits(),
            o.amount.to_bits(),
        );
        let top_usec = match tops.iter().find(|(key, _)| *key == turn) {
            Some(&(_, top)) => top,
            None => {
                let body = Body::of(&reference.body, f.tolerance);
                let top = m::run(&body, reach, o.profile, LetGo::Never, down_s, o.amount).top_usec;
                tops.push((turn, top));
                top
            }
        };
        if top_usec >= 0 {
            release_usec =
                top_usec + reference.release_after_top_usec + fm::round(release * 1000.0) as i64;
        }
    }
    let hold_usec = (m::HOLD_S * 1e6) as i64;
    let top = reach * m::full_turn_rad();
    let top_s = m::START_S + m::BACK_S;
    let end_s = top_s + m::PAUSE_S + down_s * 1.1;
    let px = t.calibration.px_per_unit;
    let mut last = Vector2::default();
    let mut usec = 1000;
    let end = (end_s * 1e6) as i64;
    while usec <= end {
        let t_s = usec as Real / 1e6;
        let x = -m::target_at(t_s, top, down_s, o.profile, o.amount) / m::full_turn_rad();
        let mut y = 0.0;
        if t_s > top_s {
            y = -down_height((x + reach) / reach, o.transition, o.hip);
        }
        let at = Vector2::new(x, y);
        if o.hold && usec == hold_usec {
            t.stamps.push(Stamp::new(
                t.start_usec + hold_usec,
                Input::ButtonDown(LEFT_BUTTON),
            ));
        }
        if release_usec >= 0 && release_usec <= usec && release_usec > usec - 1000 {
            t.stamps.push(Stamp::new(
                t.start_usec + release_usec,
                Input::ButtonUp(LEFT_BUTTON),
            ));
        }
        if at != last {
            let moved = Vector2::new(at.x - last.x, at.y - last.y).scaled(px);
            t.stamps.push(Stamp::new(
                t.start_usec + usec,
                Input::Motion(golf_sim_base::Vec2::new(moved.x, moved.y)),
            ));
            last = at;
        }
        usec += 1000;
    }
    t
}

/// The scripted mouse height on the way down, toward the ball positive, by turn progress: the
/// transition held through the first stretch, then the hips.
pub fn down_height(progress: Real, transition: Real, hip: Real) -> Real {
    let on = clampf(progress / 0.08, 0.0, 1.0);
    let off = 1.0 - smoothstep(0.35, 0.7, progress);
    transition * on * off + hip * smoothstep(0.3, 0.9, progress)
}

/// The ideal swing's script options on `head`. The judge averages the mouse's height over the
/// downswing's first stretch by time, while the script eases into its height there. The ideal's is
/// set to read as IDEAL_DROP: the reading is linear in it.
fn ideal_options(head: &Tape, tops: &mut Tops) -> Script {
    let tape = script_tape_with(head, "probe", &Script::default(), tops);
    let read = replay(&tape).measured(TRANSITION);
    Script {
        transition: IDEAL_DROP * IDEAL_DROP / read,
        ..Script::default()
    }
}

fn moved(o: &Script, option: Option_, value: Real) -> Script {
    let mut out = *o;
    match option {
        Option_::Jerk => {
            out.profile = Turn::Jerk;
            out.amount = value;
        }
        Option_::Fade => {
            out.profile = Turn::Fade;
            out.amount = value;
        }
        Option_::Transition => out.transition = value,
        Option_::Hip => out.hip = value,
        Option_::Reach => out.reach = Some(value),
    }
    out
}

/// The script options of `miss`: the ideal's, with its one input moved. None when no value moves
/// its fault as far as MISS_PRICES.
fn miss_options(
    head: &Tape,
    miss: &Miss,
    ideal: &Script,
    tops: &mut Tops,
    on_head: &WeightedClub,
) -> Option<Script> {
    let f = Forgiveness::of(head.forgiveness);
    let Some((option, a, b, lo, hi)) = miss.moves else {
        let edges = release_edges_usec(head.forgiveness);
        let past = MISS_PRICES * price(Priced::Direct(RELEASE));
        let release = if miss.fault == "EARLY_RELEASE" {
            -(edges[0] as Real / 1000.0 + past)
        } else {
            edges[1] as Real / 1000.0 + past
        };
        return Some(Script {
            release: Release::Ms(release),
            ..*ideal
        });
    };
    let sign = if ["short", "inside", "away"].contains(&miss.side) {
        -1.0
    } else {
        1.0
    };
    let target = MISS_PRICES * on_head.price(Priced::Direct(miss.checkpoint)) * f.tolerance
        / on_head.half(miss.checkpoint, sign);
    let base = if option == Option_::Reach {
        head.spec.swing_length
    } else {
        0.0
    };
    let mut readings: Vec<(u64, Real)> = Vec::new();
    let mut size_at = |v: Real| {
        let tape = script_tape_with(head, miss.note, &moved(ideal, option, base + v), tops);
        let s = replay(&tape);
        readings.push((v.to_bits(), s.measured(TRANSITION)));
        s.judge(&[])
            .ok()
            .and_then(|channels| {
                channels
                    .faults
                    .iter()
                    .find(|fault| fault.id == miss.fault)
                    .map(|fault| fault.size)
            })
            .unwrap_or(0.0)
    };
    let (mut lo, mut hi) = (lo, hi);
    let unit = if option == Option_::Reach {
        on_head.reach_unit()
    } else {
        1.0
    };
    if option == Option_::Reach {
        lo = maxf(lo, 0.3 * unit - base);
        hi = minf(hi, TURN_LIMIT - base);
    }
    let value = solve(&mut size_at, a * unit, b * unit, target, lo, hi);
    if value.is_nan() {
        return None;
    }
    let mut o = moved(ideal, option, base + value);
    if option != Option_::Transition {
        // A profile changes how long the hand spends on each stretch of the turn, and so how the
        // scripted height reads. Scale it back to the ideal's reading.
        let read = readings
            .iter()
            .rev()
            .find(|(v, _)| *v == value.to_bits())
            .map_or(Real::NAN, |&(_, read)| read);
        o.transition *= IDEAL_DROP / read;
    }
    Some(o)
}

/// The value at which `size_at(value)`, a fault's size, reaches `target`, by the secant from `a`
/// and `b`, with `b` the further from the ideal. While both guesses read the same, `b` steps on away
/// from `a`, twice as far each time. Every guess is held inside [lo, hi]. NaN when none reaches it.
fn solve(
    size_at: &mut impl FnMut(Real) -> Real,
    a: Real,
    b: Real,
    target: Real,
    lo: Real,
    hi: Real,
) -> Real {
    let (mut a, mut b) = (a, b);
    let mut fa = size_at(a) - target;
    let mut fb = size_at(b) - target;
    let mut reach = b - a;
    for _ in 0..MISS_STEPS {
        if reached(fb, target) {
            return b;
        }
        let c = if fa == fb {
            clampf(b + reach, lo, hi)
        } else {
            clampf(b - fb * (b - a) / (fb - fa), lo, hi)
        };
        reach *= 2.0;
        if c == b {
            break;
        }
        a = b;
        fa = fb;
        b = c;
        fb = size_at(b) - target;
    }
    if reached(fb, target) { b } else { Real::NAN }
}

/// True when a guess `off` from the target size, a size that names the fault, is close enough. A
/// guess inside the window names none, however small the target.
fn reached(off: Real, target: Real) -> bool {
    off.abs() < MISS_CLOSE && off + target > 0.0
}

/// The reference swing on `head`, then each miss that its forgiveness lets show, each naming its
/// checkpoint and side.
pub fn demos(head: &Tape) -> Vec<Tape> {
    let mut tops = Vec::new();
    let ideal = ideal_options(head, &mut tops);
    let first = script_tape_with(head, "ideal swing", &ideal, &mut tops);
    let on_head = replay(&first);
    let mut out = vec![first];
    for miss in &MISSES {
        let Some(o) = miss_options(head, miss, &ideal, &mut tops, &on_head) else {
            continue;
        };
        let mut t = script_tape_with(head, miss.note, &o, &mut tops);
        t.checkpoint_id = miss.checkpoint.to_owned();
        t.side = miss.side.to_owned();
        out.push(t);
    }
    out
}

/// The swing lab's fault catalogue on `head`, each a scripted swing whose note names what it shows.
pub fn examples(head: &Tape) -> Vec<Tape> {
    let ideal = ideal_options(head, &mut Vec::new());
    let unit = reach_unit(&head.spec);
    let mut half = head.head();
    half.spec.swing_length = 0.5 * unit;
    let with = |change: fn(&mut Script)| {
        let mut o = ideal;
        change(&mut o);
        o
    };
    vec![
        script_tape(head, "clean", &ideal),
        script_tape(head, "cast", &with(|o| o.release = Release::Ms(-110.0))),
        script_tape(
            head,
            "release at the top",
            &with(|o| o.release = Release::Ms(-250.0)),
        ),
        script_tape(head, "late release", &with(|o| o.release = Release::Never)),
        script_tape(head, "over the top", &with(|o| o.transition = 1.4)),
        script_tape(head, "dropped inside", &with(|o| o.transition = -1.3)),
        script_tape(head, "jerk from the top", &with(|o| o.profile = Turn::Jerk)),
        script_tape(head, "decelerated", &with(|o| o.profile = Turn::Stall)),
        script_tape(head, "hips toward the ball", &with(|o| o.hip = 0.6)),
        script_tape(head, "hips away", &with(|o| o.hip = -0.6)),
        script_tape(&half, "half swing", &ideal),
        script_tape(
            head,
            "overswing",
            &Script {
                reach: Some(1.28 * unit),
                ..ideal
            },
        ),
    ]
}
