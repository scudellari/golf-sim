//! The watch: a played stroke's flight on the console's clock, from impact to its rest and hold.

use golf_sim_base::{Real, Vec3};
use golf_sim_physics::values::EventKind;
use golf_sim_stroke::results::{End, StrokeResult};

/// How long the ball stays on screen at rest before the next address.
pub const REST_HOLD_S: Real = 1.6;

/// The shot being played back, as a screen draws it at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaybackView {
    /// Seconds of the shot's own time that have played.
    pub time_s: Real,
    pub ball: Vec3,
    pub landed: bool,
    pub at_rest: bool,
    /// Seconds since the shot played out. Zero until then.
    pub rest_s: Real,
    pub holed: bool,
    /// How far the bottom of the ball sits above the ground in the lie it comes to rest in, as
    /// `BallLie::sits_m` gives it. The samples keep a ball on the ground one radius above it, so a
    /// game that draws them eases the ball to this height once it stops. Negative for a ball that sits down in sand. None unless
    /// the stroke ends at rest on a hole: on the range, and for a ball holed, in water or timed out.
    pub rest_sits_m: Option<Real>,
}

/// A stroke's playback. After the apex the flight plays `pace` times faster, which changes the
/// playback only.
#[derive(Clone, Debug)]
pub struct Watch {
    result: StrokeResult,
    impact_usec: i64,
    pace: Real,
}

impl Watch {
    pub fn new(result: StrokeResult, impact_usec: i64, pace: Real) -> Self {
        Self {
            result,
            impact_usec,
            pace,
        }
    }

    pub fn result(&self) -> &StrokeResult {
        &self.result
    }

    /// The first instant at which the shot has played out and rested for `hold_s`. A holed ball
    /// always rests for the standard hold.
    pub fn hold_end_usec(&self, hold_s: Real) -> i64 {
        let hold = if self.result.outcome.end == End::Holed {
            REST_HOLD_S
        } else {
            hold_s
        };
        self.impact_usec
            .saturating_add(((self.rest_wall_s() + hold) * 1e6).ceil() as i64)
    }

    pub fn view_at(&self, now_usec: i64) -> PlaybackView {
        let shot = &self.result.playback;
        let end_s = self.end_s();
        let time_s = self.played_s(now_usec).min(end_s);
        let at_rest = time_s >= end_s;
        PlaybackView {
            time_s,
            ball: shot.position_at(time_s),
            landed: shot
                .touchdowns
                .first()
                .is_none_or(|touchdown| time_s >= touchdown.time_s),
            at_rest,
            rest_s: (self.wall_s(now_usec) - self.rest_wall_s()).max(0.0),
            holed: at_rest && self.result.outcome.end == End::Holed,
            rest_sits_m: None,
        }
    }

    fn wall_s(&self, now_usec: i64) -> Real {
        ((now_usec - self.impact_usec) as Real / 1e6).max(0.0)
    }

    fn apex_s(&self) -> Real {
        self.result
            .playback
            .first_event(EventKind::Apex)
            .map_or(0.0, |apex| apex.time_s)
    }

    fn end_s(&self) -> Real {
        self.result.playback.times.last().copied().unwrap_or(0.0)
    }

    fn played_s(&self, now_usec: i64) -> Real {
        let wall = self.wall_s(now_usec);
        let apex = self.apex_s();
        if wall <= apex {
            wall
        } else {
            apex + (wall - apex) * self.pace
        }
    }

    /// Seconds on the wall from the impact until the shot has played out.
    fn rest_wall_s(&self) -> Real {
        let apex = self.apex_s();
        apex + (self.end_s() - apex) / self.pace
    }
}
