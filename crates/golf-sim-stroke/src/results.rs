//! Results for the rules, playback, and the golfer's preview.

use golf_sim_base::{Real, Surface, Vec2, Vec3};
use golf_sim_conditions::wear::{WearMark, WearMarkKind};
use golf_sim_physics::values::{EndReason, ShotRequest, ShotResult, Touchdown, Zone};

pub use crate::wrappers::StrikeQuality;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    AtRest,
    Holed,
    InWater,
    TimedOut,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StrokeOutcome {
    pub end: End,
    pub start: Vec3,
    pub rest: Vec3,
    pub rest_surface: Surface,
    pub ball_radius_m: Real,
    pub carry_m: Real,
    pub total_m: Real,
    pub embedded: bool,
    pub penalty_entry: Option<Vec3>,
    pub marks: Vec<WearMark>,
}

impl StrokeOutcome {
    pub(crate) fn from_shot(shot: &ShotResult, request: &ShotRequest) -> Self {
        let end = match shot.end_reason {
            EndReason::Rest => End::AtRest,
            EndReason::Holed => End::Holed,
            EndReason::Water => End::InWater,
            EndReason::Timeout | EndReason::InvalidRelease | EndReason::InvalidInput => {
                End::TimedOut
            }
        };
        let radius = request.ball.radius_m;
        let embedded = shot.embedded
            || (end == End::AtRest
                && shot.touchdowns.iter().any(|touch| {
                    let offset = touch.contact_point - shot.rest_position;
                    touch.depth_m >= radius * 0.25
                        && Vec2::new(offset.x, offset.z).length() < radius
                }));
        let mut marks = Vec::new();
        if let Some(launch) = shot.launch
            && let (Some(start), Some(end)) = (launch.turf_contact_start, launch.turf_contact_end)
            && launch.turf_contact_depth_m > 0.0
        {
            marks.push(WearMark {
                kind: WearMarkKind::Divot,
                start,
                end,
                depth_m: launch.turf_contact_depth_m,
                surface: request.lie.surface,
            });
        }
        marks.extend(pitch_marks(&shot.touchdowns));
        Self {
            end,
            start: request.position,
            rest: shot.rest_position,
            rest_surface: shot.rest_surface,
            ball_radius_m: radius,
            carry_m: shot.carry_m(),
            total_m: shot.total_m(),
            embedded,
            penalty_entry: shot
                .last_zone_entry(Zone::PenaltyArea)
                .map(|entry| entry.position),
            marks,
        }
    }
}

/// Which of a shot's touchdowns, given by their dent depths in order, leave a pitch mark. A shot
/// marks where it first dents the turf, and again only where a later touchdown lands at least as
/// hard, so dents as deep. The softer hops after a pitch leave none.
pub fn pitch_marked(depths_m: impl IntoIterator<Item = Real>) -> Vec<bool> {
    let mut first = 0.0;
    depths_m
        .into_iter()
        .map(|depth_m| {
            let marks = depth_m > 0.0 && depth_m >= first;
            if marks && first == 0.0 {
                first = depth_m;
            }
            marks
        })
        .collect()
}

fn pitch_marks(touchdowns: &[Touchdown]) -> Vec<WearMark> {
    let marked = pitch_marked(touchdowns.iter().map(|touch| touch.depth_m));
    touchdowns
        .iter()
        .zip(marked)
        .filter(|(_, marks)| *marks)
        .map(|(touch, _)| WearMark {
            kind: WearMarkKind::PitchMark,
            start: touch.contact_point,
            end: touch.contact_point,
            depth_m: touch.depth_m,
            surface: touch.surface,
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct StrokeResult {
    pub playback: ShotResult,
    pub outcome: StrokeOutcome,
    /// Timing fault after the soft curve. Positive is late, and 0.5 is the window edge.
    pub fault: Real,
    pub quality: StrikeQuality,
    pub fat: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropResult {
    pub first: Option<Vec3>,
    pub rest: Option<Vec3>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aloft {
    Same,
    More,
    Less,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub carry_m: Real,
    pub target_distance_m: Real,
    pub carry_to_target_m: Real,
    pub plays_like_m: Real,
    pub wind_aloft_mps: Vec3,
    pub wind_here_mps: Vec3,
    pub aloft: Aloft,
    pub roll_m: Real,
    pub putt_line: Vec<Vec3>,
    pub has_hint: bool,
    pub hint_carry_m: Real,
    pub hint_apex_m: Real,
    pub hint_offline_m: Real,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            carry_m: Real::NAN,
            target_distance_m: Real::NAN,
            carry_to_target_m: Real::NAN,
            plays_like_m: Real::NAN,
            wind_aloft_mps: Vec3::ZERO,
            wind_here_mps: Vec3::ZERO,
            aloft: Aloft::Same,
            roll_m: Real::NAN,
            putt_line: Vec::new(),
            has_hint: false,
            hint_carry_m: 0.0,
            hint_apex_m: 0.0,
            hint_offline_m: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(x: Real, depth_m: Real) -> Touchdown {
        Touchdown {
            time_s: x,
            position: Vec3::new(x, 0.02, 0.0),
            contact_point: Vec3::new(x, 0.0, 0.0),
            velocity: Vec3::new(5.0, -5.0, 0.0),
            depth_m,
            surface: Surface::Green,
        }
    }

    #[test]
    fn a_shot_marks_where_it_first_dents_and_again_only_as_deep() {
        let marks = pitch_marks(&[
            touch(0.0, 0.0),
            touch(1.0, 0.006),
            touch(2.0, 0.002),
            touch(3.0, 0.006),
            touch(4.0, 0.0059),
            touch(5.0, 0.008),
        ]);
        let at: Vec<Real> = marks.iter().map(|mark| mark.start.x).collect();
        assert_eq!(at, [1.0, 3.0, 5.0]);
        assert!(
            marks
                .iter()
                .all(|mark| mark.kind == WearMarkKind::PitchMark)
        );
        assert_eq!(marks[0].depth_m, 0.006);
    }

    #[test]
    fn a_later_mark_needs_only_the_first_dent_s_depth() {
        let marks = pitch_marks(&[touch(1.0, 0.004), touch(2.0, 0.008), touch(3.0, 0.005)]);
        let at: Vec<Real> = marks.iter().map(|mark| mark.start.x).collect();
        assert_eq!(at, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn a_shot_that_never_dents_leaves_no_pitch_mark() {
        assert!(pitch_marks(&[touch(0.0, 0.0), touch(1.0, 0.0)]).is_empty());
    }
}
