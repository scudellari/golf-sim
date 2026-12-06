//! A scheme swing's delivery and its quality. The channels reach the stroke's one delivery
//! arithmetic as the swing lab tuned them: the speed scales the expected speed, a low point moved
//! adds the arc's loft on top of the channel's, the strike is the lie's toe bias plus the channel,
//! and depth is positive into the ground. A scheme swing draws no hidden noise and no spread.

use golf_sim_base::{
    ClubId, Real,
    num::deg_to_rad,
    trace::{Phase, Probe},
};
use golf_sim_physics::tunables::standard_club;
use golf_sim_swing::scheme::{
    channels::Channels,
    tape::{ClubBody, SchemeSpec},
};

use crate::{
    delivery::{self, BuiltDelivery, DeliveryInput, Terms},
    played::KeptCheckpoint,
    tuning as t,
};

/// The version of how recorded channels play. Bump it whenever a change here or in the delivery
/// changes how they play: in `build`, or in a branch of the arithmetic only a scheme takes (the
/// arc's loft, no scatter). A meter change bumps `tuning::VERSION` instead. A record that names
/// another mapper version is refused.
pub const MAPPER_VERSION: &str = "0.1.0";

/// Each club's pace for its swing, a 7-iron 1.0: Rolled Chord's gaps scale by it. The long clubs
/// follow club length in a straight line from the 7-iron to the swing lab's driver, rounded to
/// 0.01. A full wedge swing keeps the 7-iron's timing, and so does the putter: a putting stroke
/// takes about as long as a full swing.
pub fn pace_scale(club: ClubId) -> Real {
    match club {
        ClubId::Driver => 1.15,
        ClubId::Wood3 => 1.11,
        ClubId::Hybrid => 1.06,
        ClubId::Iron4 => 1.03,
        ClubId::Iron5 => 1.02,
        ClubId::Iron6 => 1.01,
        _ => 1.0,
    }
}

/// What a scheme may know of a stroke: the swing length, the club's pace and body, the slope across
/// the stance and the club speed the golfer is drawn at. A putt has one too: the swing setup
/// chooses whether a putt plays its style or the meter (`SwingSetup::style_putts`).
pub fn spec(input: &DeliveryInput) -> SchemeSpec {
    let club = standard_club(input.club);
    SchemeSpec {
        swing_length: input.address.swing_length,
        pace_scale: pace_scale(input.club),
        club_id: input.club.name().to_owned(),
        tilt_rad: input.stance_across_rad(),
        pose_speed_mps: input.expected_speed_mps(input.address.swing_length),
        body: ClubBody {
            length_m: club.length_m,
            head_mass_kg: club.head_mass_kg,
            arc_radius_m: club.arc_radius_m,
            plane_rad: deg_to_rad(t::club(input.club).plane_deg),
            nominal_mps: t::club_speed_mps(input.club),
        },
    }
}

/// The delivery of a scheme swing that judged `channels` on `checkpoints`. NaN power is the
/// address's swing length. Its fault is the checkpoints' (`fault`).
pub fn build<P: Probe>(
    input: &DeliveryInput,
    channels: &Channels,
    checkpoints: &[KeptCheckpoint],
    probe: &mut P,
) -> BuiltDelivery {
    if P::ENABLED {
        probe.begin_phase(Phase::Delivery);
    }
    let terms = Terms {
        power: if channels.power.is_nan() {
            input.address.swing_length
        } else {
            channels.power
        },
        speed_scale: channels.speed_scale,
        face_deg: channels.face_deg,
        path_deg: channels.path_deg,
        loft_deg: channels.loft_deg,
        loft_follows_arc: true,
        low_point_m: channels.low_point_m,
        depth_m: channels.depth_m,
        toe_m: input.expected_toe_m() + channels.toe_m,
        up_m: channels.up_m,
        fault: fault(checkpoints),
        ..Terms::default()
    };
    delivery::deliver(input, &terms, None, probe)
}

/// A scheme swing's fault: the checkpoint farthest from its centre, through the meter's soft curve,
/// 0.5 at its window's edge and signed as the checkpoint is.
pub fn fault(checkpoints: &[KeptCheckpoint]) -> Real {
    let worst = checkpoints
        .iter()
        .map(|cp| cp.position)
        .filter(|position| !position.is_nan())
        .fold(0.0, |worst: Real, position| {
            if position.abs() > worst.abs() {
                position
            } else {
                worst
            }
        });
    delivery::fault_curve(worst)
}

/// Every checkpoint inside its window, and every direct one within its pure window. A pure swing is
/// a solid one first, so a derived checkpoint outside its window keeps a swing from being pure. The
/// stroke is pure only when this holds and the physics strikes it pure.
pub fn pure(checkpoints: &[KeptCheckpoint]) -> bool {
    checkpoints
        .iter()
        .all(|cp| cp.inside() && (!cp.direct || cp.pure()))
}
