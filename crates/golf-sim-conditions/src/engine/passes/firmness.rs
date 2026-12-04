//! Pass 8, the firmness: one value for each zone, from its surface, its moisture and the setup.
//! A tournament setup rolls the greens. Wet ground is soft whatever the setup.

use golf_sim_base::{
    Real, Surface,
    num::{clampf, inverse_lerp, lerpf},
    variant::single,
};

use crate::{
    engine::{context::Context, engine::Pass},
    layers::{Scope, Setup, Singles},
};

pub const ID: &str = "firmness";
/// Sand runs the other way: loose when dry and packed when wet. Its firmness goes from the first
/// value to the second as its moisture goes from the third to the fourth.
/// The reference keeps both pairs in single-precision vectors.
const SAND_FIRMNESS: (Real, Real) = (0.3, 0.7);
const SAND_MOISTURE: (Real, Real) = (0.2, 0.6);
const REFERENCE_MOISTURE: Real = 0.3;
/// Firmness lost for each unit of moisture above the reference, and gained below it.
const PER_MOISTURE: Real = 0.9;
const ROLLED_GREEN: Real = 0.08;
const SOFTEST: Real = 0.05;
const FIRMEST: Real = 0.95;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Hour,
        reads: vec!["setup".into(), "moisture".into()],
        writes: vec!["firmness".into()],
        run: Box::new(run),
        safe: Some(Box::new(|ctx| write(ctx, 0.0))),
    }
}

pub fn run(ctx: &mut Context<'_, '_>) {
    if let Some(setup) = ctx.read::<Setup>("setup") {
        write(
            ctx,
            if setup.greens_rolled {
                ROLLED_GREEN
            } else {
                0.0
            },
        );
    }
}

/// The firmness of each surface at the reference moisture, 0 soft to 1 very firm. A surface that
/// is not listed is as firm as rough.
fn base(kind: Surface) -> Real {
    match kind {
        Surface::Tee => 0.55,
        Surface::Fairway => 0.5,
        Surface::FirstCut => 0.48,
        Surface::DeepRough => 0.42,
        Surface::Fringe => 0.52,
        Surface::Green => 0.55,
        _ => 0.45,
    }
}

/// The firmness of a surface that water does not soften.
fn hard(kind: Surface) -> Option<Real> {
    match kind {
        Surface::Hardpan => Some(0.9),
        Surface::CartPath => Some(0.95),
        Surface::Water => Some(0.0),
        _ => None,
    }
}

fn write(ctx: &mut Context<'_, '_>, rolled: Real) {
    let Some(moisture) = ctx.read::<Singles>("moisture") else {
        return;
    };
    let materials = &ctx.course.data().materials;
    let firmness = (0..ctx.analysis.zone_count())
        .map(|zone| {
            let kind = materials[ctx.analysis.zone_material(zone) as usize].kind;
            let wet = moisture.0.get(zone as usize).copied().unwrap_or(0.0);
            single(if let Some(firm) = hard(kind) {
                firm
            } else if kind == Surface::Bunker {
                lerpf(
                    single(SAND_FIRMNESS.0),
                    single(SAND_FIRMNESS.1),
                    clampf(
                        inverse_lerp(single(SAND_MOISTURE.0), single(SAND_MOISTURE.1), wet),
                        0.0,
                        1.0,
                    ),
                )
            } else {
                let base = base(kind) + if kind == Surface::Green { rolled } else { 0.0 };
                clampf(
                    base - PER_MOISTURE * (wet - REFERENCE_MOISTURE),
                    SOFTEST,
                    FIRMEST,
                )
            })
        })
        .collect();
    ctx.write("firmness", &Singles(firmness));
}
