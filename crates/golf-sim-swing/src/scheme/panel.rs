//! What a scheme shows during its swing, as typed data. A host draws it with its own inks.

use golf_sim_base::Real;

#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    /// The next thing to do: "Hold at the top, then roll off A, S, D, F."
    pub hint: String,
    /// A status line: "Practice swing 2 of 3".
    pub note: String,
    /// The scheme's lanes, in `Scheme::lanes` order.
    pub lanes: Vec<Lane>,
    /// The pendulum, for a scheme that swings one.
    pub pendulum: Option<Pendulum>,
    /// True while the swing guide setting is on: a host then draws each lane's target as the swing
    /// runs. The targets are filled in either way, for the timeline after a swing.
    pub guide: bool,
    /// The swing-clock instant the panel shows, or -1 for a panel of no instant, as at address.
    pub at_usec: i64,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            hint: String::new(),
            note: String::new(),
            lanes: Vec::new(),
            pendulum: None,
            guide: false,
            at_usec: -1,
        }
    }
}

/// One input lane: its key or button, lit while held, and the window for its timed edge.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub label: String,
    pub held: bool,
    /// The latest down and up edges on the swing clock, or -1.
    pub down_usec: i64,
    pub up_usec: i64,
    /// Where the lane's edge should land, or None while the scheme does not know yet.
    pub target: Option<Target>,
    pub target_on_press: bool,
    pub checkpoint_id: String,
}

impl Default for Lane {
    fn default() -> Self {
        Self {
            label: String::new(),
            held: false,
            down_usec: -1,
            up_usec: -1,
            target: None,
            target_on_press: false,
            checkpoint_id: String::new(),
        }
    }
}

/// A window on the swing clock, and its ideal instant or -1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub from_usec: i64,
    pub to_usec: i64,
    pub at_usec: i64,
}

/// A two-stick pendulum: the arm from the shoulder and the club from the hands. Angles are radians
/// from straight down, positive toward the backswing.
#[derive(Clone, Debug, PartialEq)]
pub struct Pendulum {
    pub arm_rad: Real,
    pub club_rad: Real,
    /// True while the wrists hold the set.
    pub holding: bool,
    /// The arm's angle at the top, once reached, else NaN.
    pub top_rad: Real,
    /// The arm angle at which the scheme wants the let-go, or NaN.
    pub target_release_rad: Real,
    /// The arm angle the backswing should turn back to, as the address swing length marks it, or
    /// NaN.
    pub reach_rad: Real,
    /// Recent (arm_rad, club_rad) pairs, oldest first, for a fading trail.
    pub trail: Vec<[Real; 2]>,
}

impl Default for Pendulum {
    fn default() -> Self {
        Self {
            arm_rad: 0.0,
            club_rad: 0.0,
            holding: false,
            top_rad: Real::NAN,
            target_release_rad: Real::NAN,
            reach_rad: Real::NAN,
            trail: Vec::new(),
        }
    }
}
