//! Pass 10, the temporary water: the puddles in each low spot whose ground is wetter than its
//! soil can take. The wetter the ground, the deeper the water and the more of the low spot it
//! covers. A puddle's outline is the edge of the ground it covers, cell by cell of the flow grid,
//! so water never reaches a green, a bunker, or ground above its level.
//!
//! The reference forms the cells and the outline in single-precision vectors, so they are formed
//! step by step in single precision here too.

use golf_sim_base::{
    Real, Surface, Vec2, fm,
    num::{lerpf, roundf},
    variant::single,
};
use golf_sim_course::course::Course;

use crate::{
    analysis::value::{Area, LowSpot},
    engine::{
        context::Context,
        engine::Pass,
        support::ground::{self, Cell},
    },
    layers::{Outline, Puddle, Scope, Singles},
};

pub const ID: &str = "temporary_water";
/// The moisture at which water stands in a low spot, by the soil's drainage class. A class that
/// is not listed drains too fast to hold a puddle.
const STANDS_AT: [(&str, Real); 3] = [("poor", 0.66), ("moderate", 0.75), ("good", 0.85)];
/// Surfaces that are built to shed water, or that are not turf.
const NEVER: [Surface; 7] = [
    Surface::Green,
    Surface::Fringe,
    Surface::Tee,
    Surface::Bunker,
    Surface::Hardpan,
    Surface::CartPath,
    Surface::Water,
];
/// A low spot that much ground drains into floods sooner: its threshold falls by this much for
/// each tenfold of catchment above the reference.
const CATCHMENT_PULL: Real = 0.03;
const REFERENCE_CATCHMENT_M2: Real = 200.0;
/// The depth of water at the threshold, and in saturated ground.
const SHALLOWEST_M: Real = 0.01;
const DEEPEST_M: Real = 0.10;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Hour,
        reads: vec!["moisture".into()],
        writes: vec!["temporary_water".into()],
        run: Box::new(run),
        safe: Some(Box::new(|ctx| {
            ctx.write("temporary_water", &Vec::<Puddle>::new())
        })),
    }
}

pub fn run(ctx: &mut Context<'_, '_>) {
    let Some(moisture) = ctx.read::<Singles>("moisture") else {
        return;
    };
    let puddles = ctx
        .analysis
        .areas
        .iter()
        .flat_map(|area| {
            area.low_spots
                .iter()
                .flat_map(|spot| puddles(ctx, area, spot, &moisture))
        })
        .collect::<Vec<_>>();
    ctx.write("temporary_water", &puddles);
}

/// The water standing in a low spot: one puddle for each stretch of flooded ground, and none when
/// the ground takes the water. Water gathers at the floor of the low spot, so the ground there
/// decides whether it stands and how deep.
fn puddles(ctx: &Context<'_, '_>, area: &Area, spot: &LowSpot, moisture: &Singles) -> Vec<Puddle> {
    let Some(&floor) = spot.points.first() else {
        return Vec::new();
    };
    let Some((material, stands_at)) = holds_water(ctx.course, floor) else {
        return Vec::new();
    };
    let stands = stands_at
        - CATCHMENT_PULL
            * (fm::log(spot.catchment_m2 / REFERENCE_CATCHMENT_M2) / fm::log(10.0)).max(0.0);
    let wet = usize::try_from(ctx.analysis.zone(area.tile, material))
        .ok()
        .and_then(|zone| moisture.0.get(zone).copied())
        .unwrap_or(0.0);
    let over = (wet - stands) / (1.0 - stands);
    if over <= 0.0 {
        return Vec::new();
    }
    let depth = lerpf(SHALLOWEST_M, DEEPEST_M, over).min(spot.max_depth_m);
    let cell_m = single(spot.cell_m);
    // The cells under the water whose whole ground holds it, deepest first, with the water over
    // each.
    let mut under: Vec<(Cell, Real)> = Vec::new();
    for (p, depth_m) in spot.points.iter().zip(&spot.depths_m) {
        let water = depth_m - (spot.max_depth_m - depth);
        if water < 0.0 {
            break;
        }
        if cell_holds_water(ctx.course, *p, cell_m) {
            let step = |a: Real, b: Real| roundf(single(single(a - b) / cell_m)) as i32;
            under.push(((step(p.x, floor.x), step(p.y, floor.y)), water));
        }
    }
    let cells = under.iter().map(|(cell, _)| *cell).collect::<Vec<_>>();
    let water_at = |cell: Cell| under.iter().find(|(c, _)| *c == cell).map_or(0.0, |w| w.1);
    ground::groups(&cells)
        .into_iter()
        .map(|group| {
            // The first cell of a group is its deepest, and it lies in the water whatever the
            // shape.
            let first = group[0];
            let at = |base: Real, k: i32| single(base + single(k as Real * cell_m));
            Puddle {
                hole: spot.hole,
                centre: Vec2::new(at(floor.x, first.0), at(floor.y, first.1)),
                outline: Outline(ground::outline(&group, floor, cell_m)),
                depth_m: water_at(first).max(SHALLOWEST_M),
                area_m2: group.len() as Real * spot.cell_m * spot.cell_m,
            }
        })
        .collect()
}

/// True when the cell of the flow grid around `p` is ground that holds water: at its middle, at
/// its corners, and at the middle of each side.
fn cell_holds_water(course: &Course, p: Vec2, cell_m: Real) -> bool {
    let half = single(0.5 * cell_m);
    (-1..=1).all(|dz: i32| {
        (-1..=1).all(|dx: i32| {
            let at = |base: Real, k: i32| single(base + single(k as Real * half));
            holds_water(course, Vec2::new(at(p.x, dx), at(p.y, dz))).is_some()
        })
    })
}

/// The material at `p` and the moisture at which water stands on it, when it holds water.
fn holds_water(course: &Course, p: Vec2) -> Option<(i64, Real)> {
    let index = usize::from(course.material_index_at(p)?.0);
    let material = &course.data().materials[index];
    if NEVER.contains(&material.kind) {
        return None;
    }
    let (_, stands_at) = STANDS_AT
        .iter()
        .find(|(class, _)| *class == material.drainage)?;
    Some((index as i64, *stands_at))
}
