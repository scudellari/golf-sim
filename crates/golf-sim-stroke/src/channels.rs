//! A scheme swing's delivery and its quality. The channels reach the stroke's one delivery
//! arithmetic as the swing lab tuned them: the speed scales the expected speed, a low point moved
//! adds the arc's loft on top of the channel's, the strike is the lie's toe bias plus the channel,
//! and depth is positive into the ground. A scheme swing draws no hidden noise and no spread.

use golf_sim_base::{
    Real,
    trace::{Phase, Probe},
};
use golf_sim_swing::scheme::channels::Channels;

use crate::{
    delivery::{self, BuiltDelivery, DeliveryInput, Terms},
    played::KeptCheckpoint,
};

/// The version of how recorded channels play. Bump it whenever a change here or in the delivery
/// changes how they play: in `build`, or in a branch of the arithmetic only a scheme takes (the
/// arc's loft, no scatter). A meter change bumps `tuning::VERSION` instead. A record that names
/// another mapper version is refused.
pub const MAPPER_VERSION: &str = "0.1.0";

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
