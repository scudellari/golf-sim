//! Pass 11, the ground under repair: a small number of marked areas on each hole, chosen from its
//! low, wet drainage spots: low spots in the turf, and seeps on drainage lines. The greenkeeper
//! marks them in the morning. An area stays marked for the day, and ground that floods later is
//! marked then.

use std::cmp::Ordering;

use golf_sim_base::{Real, Surface, Vec2, fm, geometry::is_point_in_polygon, variant::single};
use golf_sim_course::course::Hole;

use crate::{
    analysis::value::Area,
    engine::{context::Context, engine::Pass, support::ground},
    layers::{Outline, RepairArea, Scope, Singles},
};

pub const ID: &str = "ground_under_repair";
const MARKING_HOUR: i64 = 6;
const MOST_PER_HOLE: usize = 2;
/// A spot is marked when its wetness score reaches the first value in the morning, and the first
/// plus the second later in the day. The score is the moisture of its zone, plus a gain for each
/// tenfold of catchment above the reference, plus the spot's own share, which is the same all
/// day.
const MARK_AT: Real = 0.72;
const FLOODED_EXTRA: Real = 0.12;
const CATCHMENT_GAIN: Real = 0.04;
const REFERENCE_CATCHMENT_M2: Real = 100.0;
const OWN_SPREAD: Real = 0.08;
/// Turf a greenkeeper ropes off. Soil that drains fastest never needs it.
const TURF: [Surface; 3] = [Surface::Fairway, Surface::FirstCut, Surface::Rough];
const TOO_FAST_DRAINING: &str = "excessive";
/// The smallest and the largest low spot worth marking, and how far from the play line one is
/// still marked.
const LOW_SPOT_AREA_M2: (Real, Real) = (8.0, 500.0);
const PLAY_CORRIDOR_M: Real = 45.0;
/// The line is drawn this far outside a low spot, and a seep gets a circle of a radius in this
/// range. The reference keeps the range in a single-precision vector.
const MARGIN_M: Real = 1.5;
const SEEP_RADIUS_M: (Real, Real) = (2.5, 5.0);
/// No area is marked this close to a green's edge.
const KEEP_OFF_GREEN_M: Real = 6.0;
const OUTLINE_POINTS: usize = 16;
/// Two marked centres closer than this are the same spot.
const SAME_SPOT_M: Real = 0.01;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Hour,
        reads: vec!["moisture".into()],
        writes: vec!["ground_under_repair".into()],
        run: Box::new(run),
        safe: Some(Box::new(|ctx| {
            ctx.write("ground_under_repair", &Vec::<RepairArea>::new())
        })),
    }
}

/// A spot of the course that could be marked.
struct Candidate {
    hole: i64,
    zone: i64,
    catchment_m2: Real,
    key: String,
    centre: Vec2,
    radii: Vec2,
    turn_rad: Real,
    reason: &'static str,
}

pub fn run(ctx: &mut Context<'_, '_>) {
    let Some(moisture) = ctx.read::<Singles>("moisture") else {
        return;
    };
    if ctx.hour() < MARKING_HOUR {
        ctx.write("ground_under_repair", &Vec::<RepairArea>::new());
        return;
    }
    let mut marked = ctx
        .previous::<Vec<RepairArea>>("ground_under_repair")
        .unwrap_or_default();
    let threshold = if ctx.hour() == MARKING_HOUR {
        MARK_AT
    } else {
        MARK_AT + FLOODED_EXTRA
    };
    let mut ranked: Vec<(Real, Candidate)> = candidates(ctx)
        .into_iter()
        .filter_map(|candidate| {
            let wet = usize::try_from(candidate.zone)
                .ok()
                .and_then(|zone| moisture.0.get(zone).copied())
                .unwrap_or(0.0);
            let score = wet
                + CATCHMENT_GAIN * tenfolds(candidate.catchment_m2)
                + ctx
                    .steady_stream(&candidate.key)
                    .next_range(-OWN_SPREAD, OWN_SPREAD);
            (score >= threshold).then_some((score, candidate))
        })
        .collect();
    ranked.sort_by(|(a, x), (b, y)| {
        b.partial_cmp(a)
            .unwrap_or(Ordering::Equal)
            .then_with(|| x.key.cmp(&y.key))
    });
    for (_, candidate) in ranked {
        let on_hole = marked
            .iter()
            .filter(|area| area.hole == candidate.hole)
            .count();
        // The reference compares centres exactly. A centre here is summed in double precision
        // (ADR 0020), so an area the reference marked earlier is found within a centimetre; distinct
        // spots lie at least a cell apart.
        let already = marked
            .iter()
            .any(|area| area.centre.distance_to(candidate.centre) < SAME_SPOT_M);
        if already || on_hole >= MOST_PER_HOLE {
            continue;
        }
        marked.push(RepairArea {
            hole: candidate.hole,
            centre: candidate.centre,
            outline: Outline(ground::ellipse(
                candidate.centre,
                candidate.radii,
                candidate.turn_rad,
                OUTLINE_POINTS,
            )),
            reason: candidate.reason.into(),
        });
    }
    ctx.write("ground_under_repair", &marked);
}

/// How many tenfolds of catchment lie above the reference, and none below it.
fn tenfolds(catchment_m2: Real) -> Real {
    (fm::log(catchment_m2 / REFERENCE_CATCHMENT_M2) / fm::log(10.0)).max(0.0)
}

/// Every spot of the course that could be marked, in the course's own order.
fn candidates(ctx: &Context<'_, '_>) -> Vec<Candidate> {
    let materials = &ctx.course.data().materials;
    let mut out = Vec::new();
    for area in &ctx.analysis.areas {
        let Some(hole) = ctx.course.hole(area.hole) else {
            continue;
        };
        for (i, spot) in area.low_spots.iter().enumerate() {
            let Some(material) = usize::try_from(spot.material)
                .ok()
                .and_then(|m| materials.get(m))
            else {
                continue;
            };
            if !TURF.contains(&material.kind)
                || material.drainage == TOO_FAST_DRAINING
                || spot.play_distance_m > PLAY_CORRIDOR_M
                || spot.area_m2 < LOW_SPOT_AREA_M2.0
                || spot.area_m2 > LOW_SPOT_AREA_M2.1
            {
                continue;
            }
            let (centre, radii, turn_rad) = ground::covering_ellipse(&spot.points, spot.cell_m);
            let pad = |r: Real| single(single(r) + MARGIN_M);
            let c = Candidate {
                radii: Vec2::new(pad(radii.x), pad(radii.y)),
                turn_rad,
                ..candidate(
                    ctx,
                    area,
                    spot.material,
                    spot.catchment_m2,
                    format!("low/{}/{i}", area.tile),
                    centre,
                    "wet hollow",
                )
            };
            if clear_of_green(hole, &c) {
                out.push(c);
            }
        }
        for (i, seep) in area.seeps.iter().enumerate() {
            let drains_fast = usize::try_from(seep.material)
                .ok()
                .and_then(|m| materials.get(m))
                .is_some_and(|m| m.drainage == TOO_FAST_DRAINING);
            if drains_fast {
                continue;
            }
            let mut c = candidate(
                ctx,
                area,
                seep.material,
                seep.catchment_m2,
                format!("seep/{}/{i}", area.tile),
                seep.centre,
                "drainage line",
            );
            let radius = single(
                ctx.steady_stream(&format!("{}/size", c.key))
                    .next_range(single(SEEP_RADIUS_M.0), single(SEEP_RADIUS_M.1)),
            );
            c.radii = Vec2::new(radius, radius);
            if clear_of_green(hole, &c) {
                out.push(c);
            }
        }
    }
    out
}

fn candidate(
    ctx: &Context<'_, '_>,
    area: &Area,
    material: i64,
    catchment_m2: Real,
    key: String,
    centre: Vec2,
    reason: &'static str,
) -> Candidate {
    Candidate {
        hole: area.hole,
        zone: ctx.analysis.zone(area.tile, material),
        catchment_m2,
        key,
        centre: Vec2::new(single(centre.x), single(centre.y)),
        radii: Vec2::default(),
        turn_rad: 0.0,
        reason,
    }
}

fn clear_of_green(hole: &Hole, c: &Candidate) -> bool {
    let outline = &hole.green.outline;
    if is_point_in_polygon(c.centre, outline) {
        return false;
    }
    let reach = c.radii.x.max(c.radii.y) + KEEP_OFF_GREEN_M;
    // The reference measures in single precision. Its polygon test does too, and golf-sim's
    // differs from it only for a centre within rounding of the green's edge.
    let distance = |p: &Vec2| {
        let (x, z) = (single(p.x - c.centre.x), single(p.y - c.centre.y));
        single(fm::sqrt(single(single(x * x) + single(z * z))))
    };
    outline.iter().all(|p| distance(p) >= reach)
}
