//! Pass 12, the bunker sand: each bunker's state, wet or dry from the moisture of its hole's
//! sand, and firm or fluffy from the raking standard.

use golf_sim_base::{
    Real, Surface,
    num::{clampf, inverse_lerp, lerpf, smoothstep},
    variant::single,
};

use crate::{
    engine::{context::Context, engine::Pass, support::ground},
    layers::{BunkerSand, Scope, Setup, Singles},
};

pub const ID: &str = "bunker_sand";
/// Sand at or above this moisture is called wet.
const WET_AT: Real = 0.3;
/// Firmness of dry sand raked by machine and finished by hand, and of wet sand from the
/// threshold to saturation, 0 soft and fluffy to 1 firm. Sand firms as it wets, with no step:
/// below DAMP_FROM it is as the rake left it, and from there to WET_AT it firms to the wet value.
/// The reference keeps the wet pair in a single-precision vector.
const DRY_MACHINE_RAKED: Real = 0.42;
const DRY_HAND_RAKED: Real = 0.32;
const WET: (Real, Real) = (0.65, 0.9);
const DAMP_FROM: Real = 0.15;
/// How far one bunker's sand differs from the next.
const OWN_SPREAD: Real = 0.05;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Hour,
        reads: vec!["setup".into(), "moisture".into()],
        writes: vec!["bunker_sand".into()],
        run: Box::new(run),
        safe: None,
    }
}

pub fn run(ctx: &mut Context<'_, '_>) {
    let (Some(moisture), Some(setup)) =
        (ctx.read::<Singles>("moisture"), ctx.read::<Setup>("setup"))
    else {
        return;
    };
    let (wet_low, wet_high) = (single(WET.0), single(WET.1));
    let raked = if setup.bunkers_hand_raked {
        DRY_HAND_RAKED
    } else {
        DRY_MACHINE_RAKED
    };
    let sands = ctx
        .course
        .data()
        .bunkers
        .iter()
        .map(|bunker| {
            let zone = ground::main_zone(ctx.course, ctx.analysis, bunker.hole, Surface::Bunker);
            let wetness = usize::try_from(zone)
                .ok()
                .and_then(|zone| moisture.0.get(zone).copied())
                .unwrap_or(0.0);
            let wet = wetness >= WET_AT;
            let firmness = if wet {
                lerpf(wet_low, wet_high, inverse_lerp(WET_AT, 1.0, wetness))
            } else {
                lerpf(raked, wet_low, smoothstep(DAMP_FROM, WET_AT, wetness))
            };
            let own = ctx
                .steady_stream(&bunker.id)
                .next_range(-OWN_SPREAD, OWN_SPREAD);
            BunkerSand {
                bunker_id: bunker.id.clone(),
                hole: bunker.hole,
                wet,
                firmness: clampf(firmness + own, 0.0, 1.0),
            }
        })
        .collect::<Vec<_>>();
    ctx.write("bunker_sand", &sands);
}
