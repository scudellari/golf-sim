//! Builds a course's analysis: each terrain tile's water and wind layers, its low spots and seeps,
//! the landing zones of each tee, and the green surfaces.
//!
//! The reference forms its points, rectangles and plan distances in single-precision vectors, and
//! a threshold, a ranking or a grid node reads them, so the builder rounds the same steps through
//! `variant::single`.

use golf_sim_base::{
    Real, Surface, Vec2,
    num::lerpf,
    variant::{single, single_distance},
};
use golf_sim_course::{
    course::{Course, Hole, Tee},
    grid::GridFrame,
};
use golf_sim_physics::tunables;

use super::{
    raster::Raster,
    terrain::{self, Grid},
    value::{Area, CourseAnalysis, LandingZone, LowSpot, Seep, Stamps, ZoneKind},
};
use crate::grounds::CourseGround;

/// The analysis version this builder makes. It changes whenever the analysis of an unchanged
/// course would give other values.
pub const VERSION: &str = "0.2.0";
const FLOW_CELL_M: Real = 2.0;
const EXPOSURE_CELL_M: Real = 10.0;
const EXPOSURE_REACH_M: Real = 300.0;
/// A tree's cover counts for this share of its height at no foliage, rising to all of it at full
/// density, because a thin crown lets wind through.
const COVER_OPEN_SHARE: Real = 0.6;
/// A seep is the wettest ground on a drainage line: this much ground drains across it, the slope
/// is this gentle, it is on mown turf, and it lies this close to the hole's play line.
const SEEP_MIN_CATCHMENT_M2: Real = 400.0;
const SEEP_MAX_SLOPE: Real = 0.08;
const SEEP_CORRIDOR_M: Real = 45.0;
const SEEP_SPACING_M: Real = 30.0;
const SEEPS_PER_TILE: usize = 8;
const SEEP_KINDS: [Surface; 3] = [Surface::Fairway, Surface::FirstCut, Surface::Rough];
/// The share of the hole's play that uses this tee.
const LAYUP_SHARE_OF_DRIVE: Real = 0.9;
/// One standard deviation of a full shot's spread, as a share of its length.
const SPREAD_ALONG: Real = 0.09;
const SPREAD_ACROSS: Real = 0.075;
/// The least spread of an approach around the green's centre.
const APPROACH_MIN_SPREAD_M: Real = 5.0;
/// Tee markers are used over this share of the pad's size, as one standard deviation.
const TEE_SPREAD_SHARE: Real = 0.2;
/// The fairway of a landing zone is measured on a grid of this spacing.
const FAIRWAY_CELL_M: Real = 1.0;
const FAIRWAY: [Surface; 2] = [Surface::Fairway, Surface::FirstCut];

/// How a typical player from a tee of `difficulty` (1 forward, 2 middle, 3 back) plays: the length
/// of a tee shot, the longest approach, and the share of the hole's play. First guesses.
fn player(difficulty: i64) -> (Real, Real, Real) {
    match difficulty {
        1 => (170.0, 150.0, 0.3),
        2 => (205.0, 170.0, 0.5),
        3 => (235.0, 190.0, 0.2),
        _ => (205.0, 170.0, 0.3),
    }
}

/// The analysis of `course`, stamped with its revision, this builder's version and the physics
/// version its test putts rolled on.
pub fn build(course: &Course) -> CourseAnalysis {
    let data = course.data();
    let ground = CourseGround::new(course, 0.5, 0.3, 0.0);
    let mut landing_zones = Vec::new();
    for hole in &data.holes {
        for mut zone in zones(hole) {
            zone.fairway_m2 = fairway_m2(course, &zone);
            landing_zones.push(zone);
        }
    }
    CourseAnalysis {
        stamps: stamps(course),
        material_count: data.materials.len() as i64,
        areas: (0..data.terrain_tiles.len())
            .map(|tile| area(course, tile))
            .collect(),
        landing_zones,
        greens: data
            .holes
            .iter()
            .map(|hole| super::greens::surface(course, &ground, hole))
            .collect(),
    }
}

/// The stamps an analysis of `course` made by this build carries: the course revision, this
/// builder's version, and the physics version its test putts roll on.
pub fn stamps(course: &Course) -> Stamps {
    Stamps {
        course_revision: course.revision().into(),
        version: VERSION.into(),
        sim_version: tunables::VERSION.into(),
    }
}

/// A tile's plan rectangle (x, z, width, depth), as the reference's single-precision Rect2 holds
/// it.
fn span(frame: &GridFrame) -> [Real; 4] {
    let cell = single(frame.cell_m);
    let extent = |nodes: usize| single((nodes - 1) as Real * cell);
    [
        frame.origin.x,
        frame.origin.y,
        extent(frame.size[0]),
        extent(frame.size[1]),
    ]
}

/// `rect` grown by `amount` on every side, in single precision.
fn grow(rect: [Real; 4], amount: Real) -> [Real; 4] {
    let amount = single(amount);
    [
        single(rect[0] - amount),
        single(rect[1] - amount),
        single(rect[2] + 2.0 * amount),
        single(rect[3] + 2.0 * amount),
    ]
}

/// True when `rect` holds `p`, its far edges excluded, as a single-precision Rect2 tests it.
fn has_point(rect: [Real; 4], p: Vec2) -> bool {
    p.x >= rect[0]
        && p.y >= rect[1]
        && p.x < single(rect[0] + rect[2])
        && p.y < single(rect[1] + rect[3])
}

/// Node `at` of a grid with this origin, cell and width, as a single-precision plan point.
fn node(origin: Vec2, cell_m: Real, width: i32, at: usize) -> Vec2 {
    let cell = single(cell_m);
    let (i, j) = (at as i32 % width, at as i32 / width);
    Vec2::new(
        single(origin.x + single(Real::from(i) * cell)),
        single(origin.y + single(Real::from(j) * cell)),
    )
}

fn area(course: &Course, tile: usize) -> Area {
    let data = course.data();
    let frame = data.terrain_tiles[tile].frame();
    let span = span(frame);
    let hole = hole_of(course, span, tile);
    let mut material_area_m2 = vec![0.0; data.materials.len()];
    if let Some(surface) = data.surface_tiles.get(tile) {
        let cell_m = surface.frame().cell_m;
        for &m in surface.materials() {
            if let Some(slot) = material_area_m2.get_mut(usize::from(m)) {
                *slot += 1.0;
            }
        }
        for value in &mut material_area_m2 {
            *value = single(*value * cell_m * cell_m);
        }
    }
    let grids = tile_grids(course, tile);
    let water = terrain::flow(&grids.flow);
    let wetness = terrain::wetness(&grids.flow, &water);
    let spots = terrain::low_spots(&water, terrain::LOW_SPOT_MIN_DEPTH_M, 2);
    let low_spots = spots
        .iter()
        .map(|spot| low_spot(course, hole, &water.depth_m, spot))
        .collect();
    let seeps = seeps(course, hole, &grids.flow, &water, &wetness);
    let exposure = terrain::wind_exposure(
        &grids.exposure,
        &grids.cover,
        EXPOSURE_REACH_M,
        Some(grids.inner),
    );
    Area {
        tile: tile as i64,
        hole,
        span,
        material_area_m2,
        flow_area_m2: water.area_m2,
        depth_m: water.depth_m,
        wetness,
        low_spots,
        seeps,
        ground_m: exposure.ground_m,
        open: rasters(exposure.open),
        sheltered: rasters(exposure.sheltered),
    }
}

/// The grids the analysis of one tile reads.
#[derive(Clone, Debug, PartialEq)]
pub struct TileGrids {
    /// The tile's own ground, inside its outermost cell, at `FLOW_CELL_M`.
    pub flow: Grid,
    /// The ground for the wind's sight lines at `EXPOSURE_CELL_M`: the tile and `EXPOSURE_REACH_M`
    /// around it, NaN beyond every tile.
    pub exposure: Grid,
    /// The height of the tree cover above the ground at each node of `exposure`.
    pub cover: Vec<Real>,
    /// The tile's own nodes in `exposure`: (i, j, width, depth).
    pub inner: [i32; 4],
}

/// The grids the analysis of terrain tile `tile` reads from `course`.
pub fn tile_grids(course: &Course, tile: usize) -> TileGrids {
    let tiles = &course.data().terrain_tiles;
    let frame = tiles[tile].frame();
    // The outermost cell of a tile is where the course hands over to the next tile.
    let rect = grow(span(frame), -frame.cell_m);
    let height_at = |p: Vec2| course.ground_at(p).x;
    // The sight lines of the wind run on over the course's other tiles, for as far as they reach.
    // Beyond every tile the ground is unknown, and a sight line stops there.
    let known_height = |p: Vec2| {
        if tiles.iter().any(|g| g.frame().contains(p)) {
            course.ground_at(p).x
        } else {
            Real::NAN
        }
    };
    let pad = (EXPOSURE_REACH_M / EXPOSURE_CELL_M).ceil() as i32;
    let own = Grid::from(height_at, rect, EXPOSURE_CELL_M);
    let margin = Real::from(pad) * EXPOSURE_CELL_M;
    let exposure = Grid::from(
        known_height,
        [
            single(rect[0] - margin),
            single(rect[1] - margin),
            Real::from(own.size[0] - 1 + 2 * pad) * EXPOSURE_CELL_M,
            Real::from(own.size[1] - 1 + 2 * pad) * EXPOSURE_CELL_M,
        ],
        EXPOSURE_CELL_M,
    );
    TileGrids {
        flow: Grid::from(height_at, rect, FLOW_CELL_M),
        cover: cover(course, &exposure),
        exposure,
        inner: [pad, pad, own.size[0], own.size[1]],
    }
}

fn rasters(layers: Vec<Raster>) -> Box<[Raster; terrain::DIRECTIONS]> {
    layers
        .into_boxed_slice()
        .try_into()
        .expect("wind_exposure gives a layer for each direction")
}

/// The hole a tile was baked for: the hole of the same index when its green is on the tile, or
/// the first hole whose green is. 0 for a tile with no green.
fn hole_of(course: &Course, span: [Real; 4], tile: usize) -> i64 {
    let holes = &course.data().holes;
    let green_on =
        |hole: &Hole| has_point(span, Vec2::new(hole.green.center.x, hole.green.center.z));
    if let Some(hole) = holes.get(tile).filter(|hole| green_on(hole)) {
        return hole.number;
    }
    holes
        .iter()
        .find(|hole| green_on(hole))
        .map_or(0, |hole| hole.number)
}

fn low_spot(course: &Course, hole: i64, depth_m: &Raster, spot: &terrain::LowSpot) -> LowSpot {
    let mut counts = vec![0_usize; course.data().materials.len()];
    let points: Vec<Vec2> = spot
        .nodes
        .iter()
        .map(|&at| node(depth_m.origin, depth_m.cell_m, depth_m.size[0], at as usize))
        .collect();
    for &p in &points {
        if let Some(m) = course.material_index_at(p) {
            counts[usize::from(m.0)] += 1;
        }
    }
    let mut material = 0;
    for m in 0..counts.len() {
        if counts[m] > counts[material] {
            material = m;
        }
    }
    LowSpot {
        hole,
        material: material as i64,
        centre: spot.centre,
        max_depth_m: spot.max_depth_m,
        area_m2: spot.area_m2,
        catchment_m2: spot.catchment_m2,
        points,
        depths_m: spot.depths_m.clone(),
        cell_m: depth_m.cell_m,
        play_distance_m: course
            .hole(hole)
            .map_or(Real::INFINITY, |hole| play_distance(hole, spot.centre)),
    }
}

fn seeps(
    course: &Course,
    hole: i64,
    grid: &Grid,
    water: &terrain::Flow,
    wetness: &Raster,
) -> Vec<Seep> {
    let mut out: Vec<Seep> = Vec::new();
    let Some(play) = course.hole(hole) else {
        return out;
    };
    let slope = terrain::slope(grid);
    // The reference ranks (wetness, node) pairs held in a single-precision vector.
    let mut ranked: Vec<(Real, usize)> = (0..slope.values.len())
        .filter(|&at| {
            water.area_m2.values[at] >= SEEP_MIN_CATCHMENT_M2
                && slope.values[at] <= SEEP_MAX_SLOPE
                && water.depth_m.values[at] == 0.0
        })
        .map(|at| (wetness.values[at], at))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    for (value, at) in ranked {
        if out.len() >= SEEPS_PER_TILE {
            break;
        }
        let p = node(slope.origin, slope.cell_m, slope.size[0], at);
        let Some(m) = course.material_index_at(p) else {
            continue;
        };
        let kind = course.data().materials[usize::from(m.0)].kind;
        if !SEEP_KINDS.contains(&kind) || play_distance(play, p) > SEEP_CORRIDOR_M {
            continue;
        }
        if out
            .iter()
            .any(|other| single_distance(other.centre, p) < SEEP_SPACING_M)
        {
            continue;
        }
        out.push(Seep {
            hole,
            material: i64::from(m.0),
            centre: p,
            wetness: value,
            catchment_m2: water.area_m2.values[at],
        });
    }
    out
}

/// How far a plan point lies from the nearest point of the hole's play lines.
fn play_distance(hole: &Hole, p: Vec2) -> Real {
    hole.tees
        .iter()
        .flat_map(|tee| &tee.play_line)
        .map(|q| single_distance(Vec2::new(q.x, q.z), p))
        .fold(Real::INFINITY, Real::min)
}

/// The height of the tree cover above the ground at each node of `grid`.
fn cover(course: &Course, grid: &Grid) -> Vec<Real> {
    let [w, h] = grid.size;
    let mut cover = vec![0.0; (w * h) as usize];
    let cell = single(grid.cell_m);
    let span = [
        grid.origin.x,
        grid.origin.y,
        single(Real::from(w - 1) * cell),
        single(Real::from(h - 1) * cell),
    ];
    for tree in &course.data().trees.instances {
        let base = Vec2::new(tree.base.x, tree.base.z);
        let reach = tree.crown_radius_m.max(grid.cell_m * 0.75);
        if !has_point(grow(span, reach), base) {
            continue;
        }
        let top = single(tree.height_m * lerpf(COVER_OPEN_SHARE, 1.0, tree.density));
        let r = single(reach);
        let index = |b: Real, o: Real| single(single(single(b) - o) / cell);
        let low = [
            index(base.x - r, grid.origin.x).ceil() as i32,
            index(base.y - r, grid.origin.y).ceil() as i32,
        ];
        let high = [
            index(base.x + r, grid.origin.x).floor() as i32,
            index(base.y + r, grid.origin.y).floor() as i32,
        ];
        for j in low[1].max(0)..=high[1].min(h - 1) {
            for i in low[0].max(0)..=high[0].min(w - 1) {
                let at = (j * w + i) as usize;
                if single_distance(node(grid.origin, grid.cell_m, w, at), base) <= reach {
                    cover[at] = Real::max(cover[at], top);
                }
            }
        }
    }
    cover
}

/// Walks each tee's play line by the shots a typical player from that tee hits.
fn zones(hole: &Hole) -> Vec<LandingZone> {
    let mut out = Vec::new();
    let shares: Real = hole.tees.iter().map(|tee| player(tee.difficulty).2).sum();
    for tee in &hole.tees {
        let line = &tee.play_line;
        let length = length(line);
        let (drive, reach, share) = player(tee.difficulty);
        let share = share / shares;
        let mut played = 0.0;
        if hole.par <= 3 || length <= reach {
            let mut pad = zone(hole, tee, ZoneKind::Tee, 0.0, share);
            // A pad's x runs along the aim and its y across it.
            pad.sd_along_m = tee.pad_m.x * TEE_SPREAD_SHARE;
            pad.sd_across_m = tee.pad_m.y * TEE_SPREAD_SHARE;
            out.push(pad);
        } else {
            played = drive.min(length - 1.0);
            out.push(spread(
                zone(hole, tee, ZoneKind::Drive, played, share),
                played,
            ));
            while length - played > reach {
                let shot = drive * LAYUP_SHARE_OF_DRIVE;
                played += shot;
                out.push(spread(
                    zone(hole, tee, ZoneKind::Layup, played, share),
                    shot,
                ));
            }
        }
        let mut approach = zone(hole, tee, ZoneKind::Approach, length, share);
        approach.centre = Vec2::new(hole.green.center.x, hole.green.center.z);
        approach.sd_along_m = ((length - played) * SPREAD_ALONG * 0.6).max(APPROACH_MIN_SPREAD_M);
        approach.sd_across_m = ((length - played) * SPREAD_ACROSS * 0.6).max(APPROACH_MIN_SPREAD_M);
        out.push(approach);
    }
    out
}

/// The zone `station_m` along a tee's play line, facing along the line there.
fn zone(hole: &Hole, tee: &Tee, kind: ZoneKind, station_m: Real, share: Real) -> LandingZone {
    let mut z = LandingZone {
        hole: hole.number,
        tee_id: tee.id.clone(),
        kind,
        centre: Vec2::ZERO,
        along: Vec2::ZERO,
        sd_along_m: 0.0,
        sd_across_m: 0.0,
        share,
        fairway_m2: 0.0,
    };
    let line = &tee.play_line;
    let mut walked = 0.0;
    for k in 0..line.len().saturating_sub(1) {
        let a = Vec2::new(line[k].x, line[k].z);
        let b = Vec2::new(line[k + 1].x, line[k + 1].z);
        let step = single_distance(b, a);
        if step > 0.0 && (walked + step >= station_m || k == line.len() - 2) {
            z.along = Vec2::new(
                single(single(b.x - a.x) / step),
                single(single(b.y - a.y) / step),
            );
            let t = single((station_m - walked).clamp(0.0, step));
            z.centre = Vec2::new(
                single(a.x + single(z.along.x * t)),
                single(a.y + single(z.along.y * t)),
            );
            break;
        }
        walked += step;
    }
    z
}

/// The fairway and first cut within a zone's reach, in square metres.
fn fairway_m2(course: &Course, z: &LandingZone) -> Real {
    let reach = Vec2::new(
        single(single(z.sd_along_m) * LandingZone::REACH_SD),
        single(single(z.sd_across_m) * LandingZone::REACH_SD),
    );
    let steps = [
        ((reach.x * 2.0 / FAIRWAY_CELL_M).ceil() as i32).max(1),
        ((reach.y * 2.0 / FAIRWAY_CELL_M).ceil() as i32).max(1),
    ];
    let cell = Vec2::new(
        single(reach.x * 2.0 / Real::from(steps[0])),
        single(reach.y * 2.0 / Real::from(steps[1])),
    );
    let across = Vec2::new(-z.along.y, z.along.x);
    let mut mown = 0_i64;
    for j in 0..steps[1] {
        for i in 0..steps[0] {
            let s = single(-reach.x + (Real::from(i) + 0.5) * cell.x);
            let t = single(-reach.y + (Real::from(j) + 0.5) * cell.y);
            let x = single(single(z.centre.x + single(z.along.x * s)) + single(across.x * t));
            let y = single(single(z.centre.y + single(z.along.y * s)) + single(across.y * t));
            let mowed = course
                .material_index_at(Vec2::new(x, y))
                .is_some_and(|m| FAIRWAY.contains(&course.data().materials[usize::from(m.0)].kind));
            mown += i64::from(mowed);
        }
    }
    mown as Real * cell.x * cell.y
}

fn spread(mut z: LandingZone, shot_m: Real) -> LandingZone {
    z.sd_along_m = shot_m * SPREAD_ALONG;
    z.sd_across_m = shot_m * SPREAD_ACROSS;
    z
}

fn length(line: &[golf_sim_base::Vec3]) -> Real {
    line.windows(2)
        .map(|pair| {
            single_distance(
                Vec2::new(pair[1].x, pair[1].z),
                Vec2::new(pair[0].x, pair[0].z),
            )
        })
        .sum()
}
