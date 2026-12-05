//! Weighted Club's model around the pendulum: the scripted strokes that drive it, and the reading of
//! a swing at the ball. The scheme, its scripted tapes and the reference search all use it, so the
//! reference measures exactly what the player gets.
//!
//! The reference swing turns back to the player's reach, pauses, and unwinds on a smooth stroke
//! whose pace gives the club's nominal speed at a full turn. It lets go of the hold a fixed time
//! after its own top. A swing's derived channels are its reading minus the same turn let go then.

use golf_sim_base::{
    Real, fm,
    num::{clampf, deg_to_rad, lerpf, rad_to_deg, smoothstep},
};

use super::{
    super::maxf,
    pendulum::{Body, Pendulum, STEP_USEC},
};

/// A full backswing turns the arm this far in the swing plane: one calibrated unit of mouse travel.
pub fn full_turn_rad() -> Real {
    deg_to_rad(145.0)
}
/// The reference drive, in seconds: the hold goes on, the takeaway starts, the backswing, the pause.
pub const HOLD_S: Real = 0.05;
pub const START_S: Real = 0.1;
pub const BACK_S: Real = 0.85;
pub const PAUSE_S: Real = 0.08;
/// The reference stroke ends in the finish, this far past the ball as a share of the turn.
const FINISH: Real = -0.8;
/// The reference is read at the player's reach rounded to this step, between these turns.
pub const REACH_STEP: Real = 0.02;
const REACH_MIN: Real = 0.15;
const REACH_MAX: Real = 1.3;
/// A share of the arc's rise or fall at the ball that the body does not make up.
const DEPTH_SHARE: Real = 0.1;
/// A scripted run's let-go that never comes.
pub const NEVER: i64 = -1_000_000_000;
/// A scripted run gives up this long after its start if the club never reaches the ball.
const RUN_LIMIT_USEC: i64 = 4_000_000;
/// FADE turns the smooth downswing into STALL over this stretch of it.
const FADE_FROM: Real = 0.25;
const FADE_TO: Real = 0.45;
/// The turn from the top is timed from leaving the top to this share of the way back to address.
pub const PACE_TO: Real = 0.25;

/// A scripted downswing's shape, in the reference's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Smooth,
    Jerk,
    Stall,
    Fade,
}

impl Turn {
    pub fn from_index(index: i64) -> Option<Self> {
        [Self::Smooth, Self::Jerk, Self::Stall, Self::Fade]
            .get(usize::try_from(index).ok()?)
            .copied()
    }
}

/// What a swing did at the ball, in the terms the channels need.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub done: bool,
    pub impact_usec: i64,
    pub top_usec: i64,
    pub release_usec: i64,
    pub speed_mps: Real,
    /// The shaft's lean toward the target at the ball, in the plane, radians.
    pub lean_rad: Real,
    /// The head's attack angle at the ball against the ground, radians. Negative is down.
    pub attack_rad: Real,
    /// The head's height above the ball's level at the ball, metres.
    pub height_m: Real,
    pub wrist_rad: Real,
    pub arm_speed: Real,
    /// How long before the ball the head's speed peaked.
    pub peak_before_usec: i64,
    pub reached_rad: Real,
    /// The arm's speed at the ball over its peak on the way down.
    pub arm_hold: Real,
    /// The arm's speed once it is an eighth of the way down, rad/s.
    pub arm_early: Real,
}

/// The differences a swing made at the ball against the reference, as delivery changes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Deltas {
    pub speed_scale: Real,
    pub loft_deg: Real,
    pub face_deg: Real,
    pub low_point_m: Real,
    pub depth_m: Real,
}

/// The reach step of a turn of `reach` shares: the turn clamped and rounded to REACH_STEP.
pub fn reach_step(reach: Real) -> i64 {
    fm::floor(clampf(reach, REACH_MIN, REACH_MAX) / REACH_STEP + 0.5) as i64
}

pub fn reach_of(step: i64) -> Real {
    step as Real * REACH_STEP
}

/// The arm's target angle at `t` seconds in a scripted swing that turns back to `top` and unwinds
/// over `down_s` seconds to the finish. `amount` blends the profile's downswing with the smooth one.
pub fn target_at(t: Real, top: Real, down_s: Real, profile: Turn, amount: Real) -> Real {
    if t < START_S {
        return 0.0;
    }
    if t < START_S + BACK_S {
        let u = (t - START_S) / BACK_S;
        return top * u * u * (3.0 - 2.0 * u);
    }
    let d0 = START_S + BACK_S + PAUSE_S;
    if t < d0 {
        return top;
    }
    let u = (t - d0) / down_s;
    let fin = FINISH * top;
    let smooth = top + (fin - top) * min_jerk(u);
    if profile == Turn::Smooth {
        return smooth;
    }
    let shaped_profile = if profile == Turn::Fade {
        Turn::Stall
    } else {
        profile
    };
    let mut shaped = profiled(u, top, fin, shaped_profile);
    if profile == Turn::Fade {
        shaped = lerpf(smooth, shaped, smoothstep(FADE_FROM, FADE_TO, u));
    }
    if amount == 1.0 {
        shaped
    } else {
        lerpf(smooth, shaped, amount)
    }
}

fn profiled(u: Real, top: Real, fin: Real, profile: Turn) -> Real {
    if profile == Turn::Jerk {
        let v = clampf(u, 0.0, 1.0);
        return top + (fin - top) * (0.5 * (1.0 - fm::pow(1.0 - v, 3.0)) + 0.5 * min_jerk(v));
    }
    let stall = 0.25 * top;
    if u < 0.5 {
        return top + (stall - top) * min_jerk(u / 0.5);
    }
    stall + (fin - stall) * min_jerk((u - 0.5) / 1.5)
}

fn min_jerk(u: Real) -> Real {
    let u = clampf(u, 0.0, 1.0);
    u * u * u * (10.0 - 15.0 * u + 6.0 * u * u)
}

/// How a scripted run lets go: at an instant, never, or by the search's starting rule (the arm back
/// down to a share of its turn).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LetGo {
    At(i64),
    Never,
    Rule(Real),
}

/// Plays a scripted swing of `body` to the ball: the hold from HOLD_S, turned back to `reach` and
/// unwound over `down_s`.
pub fn run(
    body: &Body,
    reach: Real,
    profile: Turn,
    let_go: LetGo,
    down_s: Real,
    amount: Real,
) -> Pendulum {
    let mut p = Pendulum::new(body.clone());
    p.press((HOLD_S * 1e6) as i64);
    if let LetGo::At(at) = let_go {
        p.let_go(at);
    }
    let top = reach * full_turn_rad();
    let mut t = 0;
    while t < RUN_LIMIT_USEC && p.impact.is_none() {
        p.set_target(t, target_at(t as Real / 1e6, top, down_s, profile, amount));
        if let LetGo::Rule(share) = let_go
            && p.release_at < 0
            && p.thd < 0.0
            && p.theta_max > 0.2
            && p.th <= share * p.theta_max
        {
            p.let_go(t);
        }
        t += STEP_USEC;
        p.step_to(t);
    }
    p
}

/// Seconds a scripted turn takes from leaving the top to PACE_TO of the way back to address.
pub fn pace_s(down_s: Real, profile: Turn, amount: Real) -> Real {
    let d0 = START_S + BACK_S + PAUSE_S;
    let mut last = 0.0;
    let mut t = d0;
    while t < d0 + down_s {
        t += 0.0002;
        let p = 1.0 - target_at(t, 1.0, down_s, profile, amount);
        if p >= PACE_TO {
            return t - 0.0002 * (p - PACE_TO) / maxf(p - last, 1e-9) - d0;
        }
        last = p;
    }
    down_s
}

pub fn read(p: &Pendulum) -> Reading {
    let mut r = Reading {
        done: false,
        impact_usec: 0,
        top_usec: p.top_usec,
        release_usec: p.release_at,
        speed_mps: 0.0,
        lean_rad: 0.0,
        attack_rad: 0.0,
        height_m: 0.0,
        wrist_rad: 0.0,
        arm_speed: 0.0,
        peak_before_usec: 0,
        reached_rad: p.theta_max,
        arm_hold: 1.0,
        arm_early: 0.0,
    };
    let Some(m) = p.impact else {
        return r;
    };
    let incline = p.body.plane_rad;
    r.done = true;
    r.impact_usec = m.usec;
    r.speed_mps = m.speed_mps;
    r.lean_rad = m.psi;
    r.attack_rad = fm::atan2(m.velocity.y * fm::sin(incline), -m.velocity.x);
    r.height_m = (p.body.radius() - m.head.length()) * fm::sin(incline);
    r.wrist_rad = m.beta;
    r.arm_speed = -m.theta_dot;
    r.peak_before_usec = m.usec - m.peak_usec;
    let mut peak = 0.0;
    for k in 0..p.rec_usec.len() {
        if p.rec_usec[k] < p.top_usec {
            continue;
        }
        peak = maxf(peak, -p.rec_thd[k]);
        if r.arm_early == 0.0 && p.rec_th[k] <= p.theta_max * 0.875 {
            r.arm_early = -p.rec_thd[k];
        }
    }
    r.arm_hold = r.arm_speed / maxf(maxf(peak, r.arm_speed), 1e-6);
    r
}

/// The differences a swing made at the ball against the reference. Leaning the shaft forward in
/// the plane takes loft off by the plane's sine and opens the face by its cosine.
pub fn deltas(r: &Reading, reference: &Reading, body: &Body) -> Deltas {
    let incline = body.plane_rad;
    let lean = r.lean_rad - reference.lean_rad;
    let arc = body.arc_radius_m;
    Deltas {
        speed_scale: r.speed_mps / reference.speed_mps,
        loft_deg: -rad_to_deg(lean) * fm::sin(incline),
        face_deg: rad_to_deg(lean) * fm::cos(incline),
        low_point_m: -arc * (fm::sin(r.attack_rad) - fm::sin(reference.attack_rad)),
        depth_m: -(r.height_m - reference.height_m) * DEPTH_SHARE,
    }
}
