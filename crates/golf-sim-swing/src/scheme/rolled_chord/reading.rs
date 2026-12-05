//! What a Rolled Chord swing's stamps say, in milliseconds from the tape's start, and the rules that
//! set its targets and bands. The judging reads only this, so placing a checkpoint is a change to a
//! Reading, never to the tape.
//!
//! Each gap's target is GAP_SHARE of the player's own wind (the first press to the last), so the
//! targets follow the player's rhythm, the club's pace and the slope.

use golf_sim_base::{Real, num::clampf};

use super::super::{
    forgiveness::{Forgiveness, Level},
    maxf, minf,
};

/// Slots: the four keys under the left hand, and the two-key mode's body key.
pub const HIPS: usize = 0;
pub const CHEST: usize = 1;
pub const ARMS: usize = 2;
pub const HANDS: usize = 3;
pub const BODY: usize = 4;
pub const SLOTS: usize = 5;
pub const NAMES: [&str; SLOTS] = ["hips", "chest", "arms", "hands", "body"];
pub const FOUR_KEY: [usize; 4] = [HIPS, CHEST, ARMS, HANDS];
pub const TWO_KEY: [usize; 2] = [BODY, HANDS];

/// Each gap is this share of the wind, the wind held between these bounds first.
pub const GAP_SHARE: Real = 0.10;
pub const WIND_MIN_MS: Real = 500.0;
pub const WIND_MAX_MS: Real = 1100.0;
/// The Learn pace holds the wind under this instead, and grows the roll's timeout in proportion.
pub const LEARN_WIND_MAX_MS: Real = 2000.0;
/// The gaps grow by this share per radian of slope across the stance.
pub const SLOPE_SCALE: Real = 0.5;
pub const IMPACT_DELAY_MS: Real = 60.0;
/// A four-key gap's window reaches at most this share of the impact delay short of a zero gap.
const FLIP_REACH: Real = 0.6;
/// The hands must lift this long after the downswing starts, or they never released.
pub const ROLL_TIMEOUT_MS: Real = 700.0;

/// In forgiveness order. The two-key band is measured against one third of its gap target, which is
/// Club's on every level. The four-key gaps are wide: the roll decides a solid four-key swing, and a
/// gap names its miss only when it is well off.
const FOUR_KEY_GAP_BAND: [Real; 3] = [0.55, 1.55, 2.80];
const TWO_KEY_GAP_BAND: [Real; 3] = [0.256, 0.285, 0.268];
const GAP_FLOORS_MS: [Real; 3] = [16.0, 15.0, 9.0];
pub const TOGETHER_MS: Real = 15.0;
/// The roll's band decides a solid four-key swing. A uniform rush or slowdown leaves it well before
/// the gap bands.
const FOUR_KEY_ROLL_BAND: [Real; 3] = [0.0537, 0.0995, 0.125];
/// The takeaway: how far ahead of the hands the body may go back, before the tolerance.
pub const ORDER_WIDTH_MS: Real = 60.0;
/// In the two-key mode the body must follow the hands by this much, or it moved with the club.
pub const LEAD_MIN_MS: Real = 250.0;
/// Shares of the Club widths, in gap order and then takeaway. Infinity is the whole window. A pure
/// four-key swing is a release at the stamp floor on every level, inside every window, with the
/// first two gaps near their marks on Club and nearer on Championship. Two-key stays at the stamp
/// floor.
const PURE_SHARES: [[Real; 4]; 3] = [
    [Real::INFINITY, Real::INFINITY, 0.0, Real::INFINITY],
    [0.345, 0.345, 0.0, Real::INFINITY],
    [0.26, 0.26, 0.0, Real::INFINITY],
];
pub const TAKEAWAY_PURE_INDEX: usize = 3;
/// The soft band's cost inside each gap's window, against the forgiveness's own, by club, so each
/// club's edge costs stay under caps that scale with its carry.
const INSIDE_GAIN: [(&str, Real); 13] = [
    ("driver", 1.25),
    ("3wood", 1.53),
    ("hybrid", 2.13),
    ("4iron", 2.78),
    ("5iron", 3.09),
    ("6iron", 3.49),
    ("7iron", 4.0),
    ("8iron", 3.31),
    ("9iron", 2.68),
    ("pw", 2.47),
    ("gw", 2.29),
    ("sw", 2.125),
    ("lw", 1.45),
];
/// A four-key gap's cost inside its window is priced at this width in ms, whatever the window's
/// own: the Club band's width on a 7-iron's 80 ms gap. The roll's is priced at this share of its
/// target. The two-key mode keeps the window's own width.
pub const GAP_PRICE_MS: Real = 32.0;
pub const ROLL_PRICE: Real = 0.175;

/// One swing as measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub two_key: bool,
    pub wind_ms: Real,
    /// Each gap's target and the gap played: three in the four-key mode, one in the two-key mode.
    pub targets: Vec<Real>,
    pub gaps: Vec<Real>,
    /// When each slot lifted, by slot (the impact for one held through the ball).
    pub lifts: [Real; SLOTS],
    /// The slots in play, in lift order.
    pub slots: &'static [usize],
    pub impact_ms: Real,
    pub start_ms: Real,
    /// Hanging back: 0, or 1 when the first body key lifts with the hands, rising to 2.
    pub hung: Real,
    /// The first body key was held through the ball, and the hands never let go.
    pub first_held: bool,
    pub hands_held: bool,
    pub delay_ms: Real,
    /// How long the body went back before the club (the toe), and the arms or a body too close
    /// after the club (the heel).
    pub toe_ms: Real,
    pub heel_ms: Real,
    pub roll_ms: Real,
    pub roll_target_ms: Real,
    /// The roll against its target, as a share of it.
    pub roll_dev: Real,
    /// A gap's band width before the tolerance, in ms, and the roll's, as a share of its target.
    pub width: Real,
    pub roll_width: Real,
    /// Each gap's half window, and the roll's, in ms.
    pub plateau_ms: Real,
    pub roll_plateau_ms: Real,
    /// The takeaway's half window, in ms.
    pub order_ms: Real,
    /// A gap's half window and the takeaway's on Club for this swing, in ms.
    pub club_plateau_ms: Real,
    pub club_order_ms: Real,
}

/// The pure windows' share of their windows on Club, in the mode played.
pub fn pure_share(two_key: bool, level: Level, index: usize) -> Real {
    if two_key {
        0.0
    } else {
        PURE_SHARES[level.index()][index]
    }
}

/// Each gap's target in ms for a wind of `wind` ms held under `wind_max`. A four-key gap stretches
/// with the level's tempo. The two-key gap is Club's on every level.
pub fn target_gap_ms(
    pace: Real,
    tilt_rad: Real,
    tempo: Real,
    two_key: bool,
    wind: Real,
    wind_max: Real,
) -> Real {
    let tempo = if two_key { 1.0 } else { tempo };
    GAP_SHARE * clampf(wind, WIND_MIN_MS, wind_max) * pace * (1.0 + SLOPE_SCALE * tilt_rad) * tempo
}

/// A gap's band width before the tolerance, in ms. A four-key gap's window reaches no further
/// short than FLIP_REACH of the impact delay past a zero gap, so a flip stays a lift the player can
/// make.
pub fn gap_width(gap_ms: Real, tolerance: Real, level: Level, two_key: bool) -> Real {
    let share = if two_key {
        TWO_KEY_GAP_BAND[level.index()]
    } else {
        FOUR_KEY_GAP_BAND[level.index()]
    };
    let width = maxf(share * gap_ms, GAP_FLOORS_MS[level.index()] / tolerance);
    if two_key {
        return width;
    }
    let tempo = Forgiveness::of(level).tempo;
    minf(
        width,
        (gap_ms + FLIP_REACH * IMPACT_DELAY_MS * tempo) / tolerance,
    )
}

/// The roll's band width before the tolerance, as a share of its target of three gaps.
pub fn roll_width_of(gap_ms: Real, two_key: bool, f: &Forgiveness) -> Real {
    if two_key {
        gap_width(gap_ms, f.tolerance, f.level, true) / gap_ms * (1.0 / 3.0)
    } else {
        FOUR_KEY_ROLL_BAND[f.level.index()]
    }
}

/// The gaps' inside gain for the club `club_id`. A spec with no club takes the 7-iron's.
pub fn inside_gain(club_id: &str) -> Real {
    let gain = |id: &str| {
        INSIDE_GAIN
            .iter()
            .find(|(club, _)| *club == id)
            .map(|&(_, gain)| gain)
    };
    gain(club_id).or_else(|| gain("7iron")).unwrap_or(4.0)
}

/// Works out the gaps, the roll and the hang from the lifts.
pub fn derive(r: &mut Reading) {
    r.gaps = r
        .slots
        .windows(2)
        .map(|pair| r.lifts[pair[1]] - r.lifts[pair[0]])
        .collect();
    r.start_ms = r
        .slots
        .iter()
        .fold(Real::INFINITY, |start, &k| minf(start, r.lifts[k]));
    let after_hands = r.lifts[r.slots[0]] - r.lifts[HANDS];
    r.hung = 0.0;
    if after_hands > 0.0 || r.first_held {
        r.hung = 1.0 + clampf(after_hands / r.delay_ms, 0.0, 1.0);
    }
    r.roll_ms = r.lifts[HANDS] - r.start_ms;
    if r.hands_held {
        // The body's roll still sets the tempo; the hands that never let go are the face's fault.
        let before_hands = r.slots[r.slots.len() - 2];
        r.roll_ms = r.lifts[before_hands] + r.targets[r.targets.len() - 1] - r.start_ms;
    }
    r.roll_dev = (r.roll_ms - r.roll_target_ms) / r.roll_target_ms;
}

/// A copy of `r` with the gaps in `gap_at` ([gap index, signed position], in gap order) and the
/// takeaway at `takeaway_at` (NaN when not placed) moved. A gap moves its later lift and every lift
/// after it, so the other gaps stay as played, and a key placed is no longer held. Every gap ends
/// at exactly its measured or its placed value.
pub fn placed(r: &Reading, gap_at: &[(usize, Real)], takeaway_at: Real) -> Reading {
    let mut p = r.clone();
    for &(n, at) in gap_at {
        let moved =
            r.targets[n] + at * r.plateau_ms - (p.lifts[p.slots[n + 1]] - p.lifts[p.slots[n]]);
        for k in n + 1..p.slots.len() {
            p.lifts[p.slots[k]] += moved;
        }
        if n == 0 {
            p.first_held = false;
        }
        if n == r.gaps.len() - 1 {
            p.hands_held = false;
        }
    }
    if !takeaway_at.is_nan() {
        let at = takeaway_at * r.order_ms;
        p.toe_ms = maxf(at, 0.0);
        p.heel_ms = maxf(-at, 0.0);
    }
    derive(&mut p);
    for n in 0..r.gaps.len() {
        p.gaps[n] = match gap_at.iter().find(|(gap, _)| *gap == n) {
            Some(&(_, at)) => r.targets[n] + at * r.plateau_ms,
            None => r.gaps[n],
        };
    }
    p
}
