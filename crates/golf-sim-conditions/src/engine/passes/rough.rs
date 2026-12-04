//! Pass 6, the rough: the grass height of each long-grass material, the mowing height plus what
//! it grew since the last cut, faster in warm, wet weather. A material the setup does not mow
//! keeps its authored height. Deep rough is cut once or twice a season and not with the weekly
//! rough, so it stands at the height its setup gives.

use golf_sim_base::{
    Real, Surface,
    num::{clampf, inverse_lerp, lerpf},
    variant::single,
};

use crate::{
    engine::{context::Context, engine::Pass},
    layers::{Day, Scope, Setup, Singles},
};

pub const ID: &str = "rough";
/// Growth in a warm, wet week, in metres a day. Grass does not grow below the first temperature
/// and grows fastest from the second.
const MAX_GROWTH_M_PER_DAY: Real = 0.0035;
const NO_GROWTH_BELOW_C: Real = 6.0;
const FULL_GROWTH_FROM_C: Real = 20.0;
/// A dry week grows this share of a wet one, and a week with this much rain counts as wet.
const DRY_WEEK_SHARE: Real = 0.45;
const WET_WEEK_MM: Real = 25.0;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Round,
        reads: vec!["history".into(), "setup".into()],
        writes: vec!["rough".into()],
        run: Box::new(run),
        safe: Some(Box::new(safe)),
    }
}

pub fn run(ctx: &mut Context<'_, '_>) {
    let (Some(days), Some(setup)) = (ctx.read::<Vec<Day>>("history"), ctx.read::<Setup>("setup"))
    else {
        return;
    };
    let mut warmth = 0.0;
    let mut rain = 0.0;
    for day in &days {
        warmth += 0.5 * (day.low_c + day.high_c) / days.len() as Real;
        rain += day.rain_mm;
    }
    let growth = MAX_GROWTH_M_PER_DAY
        * clampf(
            inverse_lerp(NO_GROWTH_BELOW_C, FULL_GROWTH_FROM_C, warmth),
            0.0,
            1.0,
        )
        * lerpf(DRY_WEEK_SHARE, 1.0, clampf(rain / WET_WEEK_MM, 0.0, 1.0));
    write(ctx, &setup, growth * setup.days_since_rough_mown as Real);
}

/// Every long grass at its mowing height.
pub fn safe(ctx: &mut Context<'_, '_>) {
    if let Some(setup) = ctx.read::<Setup>("setup") {
        write(ctx, &setup, 0.0);
    }
}

fn write(ctx: &mut Context<'_, '_>, setup: &Setup, grown_m: Real) {
    let heights = ctx
        .course
        .data()
        .materials
        .iter()
        .enumerate()
        .map(|(m, material)| {
            let mown = setup.mown_m.0.get(m).copied().unwrap_or(-1.0);
            single(match material.kind {
                Surface::FirstCut | Surface::Rough | Surface::DeepRough if mown < 0.0 => {
                    material.grass_height_m
                }
                Surface::FirstCut | Surface::Rough => mown + grown_m,
                Surface::DeepRough => mown,
                _ => -1.0,
            })
        })
        .collect();
    ctx.write("rough", &Singles(heights));
}
