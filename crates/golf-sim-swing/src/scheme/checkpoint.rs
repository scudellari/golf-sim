//! What a swing was judged on, and where the judge wanted each input.

use golf_sim_base::Real;

use super::{maxf, minf};

/// A timed checkpoint's pure window is never narrower than this either side of its centre: half a
/// frame at 120 frames a second.
pub const PURE_FLOOR_MS: Real = 1000.0 / 120.0 / 2.0;

/// One thing a swing was judged on, with its window under the forgiveness in use. A checkpoint is
/// direct when the scheme measures it from the stamps, or derived when it follows from direct ones.
/// Placement moves direct ones only.
#[derive(Clone, Debug, PartialEq)]
pub struct Checkpoint {
    /// Stable across versions, as "rc.path_gap".
    pub id: &'static str,
    /// The player's words: "Hips to chest".
    pub name: &'static str,
    /// What the swing measured, in `unit`.
    pub measured: Real,
    pub unit: &'static str,
    /// The window's centre and half-width, in `unit`, the tolerance included.
    pub centre: Real,
    pub half_width: Real,
    /// The half-width above the centre, for a window wider on that side: then `half_width` is the
    /// one below it. NaN for a window as wide on both sides.
    pub upper_half_width: Real,
    /// Signed: 0 at the centre, 1 at the edge, past 1 outside. NaN for no window.
    pub position: Real,
    /// The miss's side in a word, as "early". Empty when inside.
    pub side: &'static str,
    /// The direct checkpoints a derived one follows from. Empty for a direct one.
    pub derived_from: Vec<&'static str>,
    /// What the input did, in its own words.
    pub text: String,
    /// The plain-words fix. Empty when inside.
    pub fix: String,
    /// The pure window's edge, as a position.
    pub pure_position: Real,
}

impl Default for Checkpoint {
    fn default() -> Self {
        Self {
            id: "",
            name: "",
            measured: 0.0,
            unit: "",
            centre: 0.0,
            half_width: 0.0,
            upper_half_width: Real::NAN,
            position: 0.0,
            side: "",
            derived_from: Vec::new(),
            text: String::new(),
            fix: String::new(),
            pure_position: 0.0,
        }
    }
}

impl Checkpoint {
    pub fn inside(&self) -> bool {
        self.position.is_nan() || self.position.abs() <= 1.0
    }

    pub fn pure(&self) -> bool {
        self.position.is_nan() || self.position.abs() <= self.pure_position
    }

    /// Sets the pure window to `share` of `club_half_width`, this checkpoint's half-width on Club,
    /// in `unit`. A timed checkpoint's pure window is at least PURE_FLOOR_MS.
    pub fn set_pure_window(&mut self, share: Real, club_half_width: Real, timed: bool) {
        let mut pure_half = share * club_half_width;
        if timed {
            pure_half = maxf(pure_half, PURE_FLOOR_MS);
        }
        self.pure_position = if self.half_width > 0.0 {
            minf(1.0, pure_half / self.half_width)
        } else {
            0.0
        };
    }

    /// Sets the pure window to `share` of the window itself, on each side in proportion to that
    /// side's half-width. A timed checkpoint's pure window is at least PURE_FLOOR_MS on its
    /// narrower side.
    pub fn set_pure_share(&mut self, share: Real, timed: bool) {
        let narrow = if self.is_asymmetric() {
            minf(self.half_width, self.upper_half_width)
        } else {
            self.half_width
        };
        self.pure_position = share;
        if timed && narrow > 0.0 {
            self.pure_position = maxf(share, PURE_FLOOR_MS / narrow);
        }
        self.pure_position = minf(1.0, self.pure_position);
    }

    pub fn is_asymmetric(&self) -> bool {
        !self.upper_half_width.is_nan()
    }

    pub fn is_direct(&self) -> bool {
        self.derived_from.is_empty()
    }

    /// The measured value that sits at `at_position` in this window.
    pub fn measured_at(&self, at_position: Real) -> Real {
        let half = if at_position > 0.0 && self.is_asymmetric() {
            self.upper_half_width
        } else {
            self.half_width
        };
        self.centre + at_position * half
    }
}

/// Where the judge wanted one input, for the timeline after the shot.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub checkpoint_id: &'static str,
    /// The input lane it sits under, or -1 for a named row.
    pub lane: i64,
    /// A row's name, as "roll", for a value of the swing that is no single lane.
    pub row: &'static str,
    /// True when the window judges the lane's up edge.
    pub edge_up: bool,
    pub from_usec: i64,
    pub to_usec: i64,
    /// The ideal instant in the window, or -1.
    pub at_usec: i64,
    /// True for a limit rather than a target.
    pub bound: bool,
    pub label: &'static str,
}
