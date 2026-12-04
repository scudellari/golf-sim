//! Pass 9, the green speed: the stimpmeter reading of each green at this hour, by hole in the
//! course's order. The speed the setup cuts and rolls for at the morning cut, less what the day's
//! growth takes, and a little different from green to green. Moisture has no part in it.

use golf_sim_base::{Real, variant::single};

use crate::{
    engine::{context::Context, engine::Pass},
    layers::{Scope, Setup, Singles},
};

pub const ID: &str = "green_speed";
/// The share of its speed a green loses to growth, and the hours after the cut in which it
/// loses it.
const DAY_LOSS: Real = 0.045;
const LOSS_HOURS: Real = 9.0;
/// One standard deviation of a green's own share of the speed.
const GREEN_TO_GREEN_SD: Real = 0.015;
const SLOWEST_M: Real = 1.8;
const FASTEST_M: Real = 4.6;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Hour,
        reads: vec!["setup".into()],
        writes: vec!["green_speed".into()],
        run: Box::new(|ctx| write(ctx, true)),
        safe: Some(Box::new(|ctx| write(ctx, false))),
    }
}

/// `varied` gives each green its own share of the speed; the safe defaults make every green alike.
fn write(ctx: &mut Context<'_, '_>, varied: bool) {
    let Some(setup) = ctx.read::<Setup>("setup") else {
        return;
    };
    // Before the morning cut the greens still carry yesterday's growth.
    let since_cut = ctx.hour() - setup.greens_cut_hour;
    let worn = if since_cut >= 0 {
        (since_cut as Real / LOSS_HOURS).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let grown = 1.0 - DAY_LOSS * worn;
    let speeds = ctx
        .course
        .data()
        .holes
        .iter()
        .map(|hole| {
            // A green's own share is at most 1, so no green is faster than the setup cuts for.
            let own = if varied {
                1.0 - ctx
                    .steady_stream(&format!("hole/{}", hole.number))
                    .next_gaussian()
                    .abs()
                    * GREEN_TO_GREEN_SD
            } else {
                1.0
            };
            single((setup.green_speed_m * own * grown).clamp(SLOWEST_M, FASTEST_M))
        })
        .collect();
    ctx.write("green_speed", &Singles(speeds));
}
