//! Terrain analysis over height grids: slope, where water flows and pools, the wetness index, the
//! closed low spots, and how much of the wind reaches each node from each direction.
//!
//! The rasters keep the single-precision values the reference stores in its packed arrays, so a
//! flood, a sort or a threshold that reads them sees the numbers the reference sees.

use std::f64::consts::TAU;

use golf_sim_base::{
    Real, Vec2, fm,
    num::{posmod, rad_to_deg, roundi},
    variant::single,
};

use super::{heap::MinHeap, raster::Raster};

pub const DIRECTIONS: usize = 16;
/// A low spot is a closed depression at least this deep at its deepest node.
pub const LOW_SPOT_MIN_DEPTH_M: Real = 0.05;
/// The wind's share falls by this much for each degree a sight line climbs upwind, to the floor.
const SHELTER_PER_DEG: Real = 0.045;
pub const SHELTER_FLOOR: Real = 0.3;
/// And rises by this much for each degree it falls away, to the cap, as over a crest.
const CREST_PER_DEG: Real = 0.02;
const CREST_CAP: Real = 1.25;
/// A node under cover at least this tall is inside a wood, where the wind is at its floor.
pub const INSIDE_COVER_M: Real = 3.0;
const MIN_SLOPE: Real = 0.005;
const NEIGHBOURS: [(i32, i32); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// A height grid: node (i, j) at `origin + (i, j) * cell_m`, heights row by row. A NaN height is
/// ground nobody knows.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub origin: Vec2,
    pub cell_m: Real,
    pub size: [i32; 2],
    pub heights: Vec<Real>,
}

impl Grid {
    /// A grid of `cell_m` nodes over the rectangle (x, z, width, depth), read from `height_at`, a
    /// function of a plan point.
    pub fn from(height_at: impl Fn(Vec2) -> Real, rect: [Real; 4], cell_m: Real) -> Self {
        // The reference reads the rectangle as a single-precision Rect2, and multiplies vectors by
        // a single-precision cell.
        let rect = rect.map(single);
        let cell = single(cell_m);
        let count = |extent: Real| ((extent / cell_m).floor() as i32 + 1).max(4);
        let size = [count(rect[2]), count(rect[3])];
        let mut heights = Vec::with_capacity((size[0] * size[1]) as usize);
        for j in 0..size[1] {
            for i in 0..size[0] {
                // The reference forms the point in a single-precision vector.
                let x = single(rect[0] + single(Real::from(i) * cell));
                let z = single(rect[1] + single(Real::from(j) * cell));
                heights.push(single(height_at(Vec2::new(x, z))));
            }
        }
        Self {
            origin: Vec2::new(rect[0], rect[1]),
            cell_m,
            size,
            heights,
        }
    }

    fn raster(&self, values: Vec<Real>) -> Raster {
        Raster {
            origin: self.origin,
            cell_m: self.cell_m,
            size: self.size,
            values,
        }
    }

    fn width(&self) -> usize {
        self.size[0] as usize
    }

    fn height(&self) -> usize {
        self.size[1] as usize
    }
}

/// Where the water goes on a grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Flow {
    /// The ground that drains through each node, itself included.
    pub area_m2: Raster,
    /// How far each node lies below the rim of the depression it sits in. 0 where water runs off.
    pub depth_m: Raster,
    /// The node each node drains to, or -1 at the grid's edge.
    pub receiver: Vec<i32>,
}

/// One closed depression: the ground water would cover before it spills.
#[derive(Clone, Debug, PartialEq)]
pub struct LowSpot {
    /// Nodes of the flow grid, deepest first, and the depth of each below the rim.
    pub nodes: Vec<i32>,
    pub depths_m: Vec<Real>,
    pub centre: Vec2,
    pub max_depth_m: Real,
    pub area_m2: Real,
    /// The ground that drains into the depression.
    pub catchment_m2: Real,
}

/// The share of the open wind that reaches each node, for each of `DIRECTIONS` directions the
/// wind comes from. Index k is the wind from bearing k * 22.5 degrees.
#[derive(Clone, Debug, PartialEq)]
pub struct Exposure {
    /// Ground height at each node, for the height of a point above the ground.
    pub ground_m: Raster,
    /// Over bare terrain. It holds at any height above the ground.
    pub open: Vec<Raster>,
    /// Under the cover as well (trees). It holds near the ground and fades above the cover.
    pub sheltered: Vec<Raster>,
}

/// The steepness at each node as rise over run, from its neighbours on either side.
pub fn slope(grid: &Grid) -> Raster {
    let (w, h, z) = (grid.width(), grid.height(), &grid.heights);
    let mut values = vec![0.0; w * h];
    for j in 0..h {
        let (up, down) = (j.saturating_sub(1), (j + 1).min(h - 1));
        for i in 0..w {
            let (left, right) = (i.saturating_sub(1), (i + 1).min(w - 1));
            let dx = (z[j * w + right] - z[j * w + left]) / ((right - left) as Real * grid.cell_m);
            let dz = (z[down * w + i] - z[up * w + i]) / ((down - up) as Real * grid.cell_m);
            values[j * w + i] = single(fm::sqrt(dx * dx + dz * dz));
        }
    }
    grid.raster(values)
}

/// Fills every depression to its rim from the grid's edge inward (priority flood), and sends each
/// node's water to the node the flood reached it from. The edge is where water leaves the grid.
pub fn flow(grid: &Grid) -> Flow {
    let (w, h, z) = (grid.width(), grid.height(), &grid.heights);
    let n = w * h;
    let mut level = vec![0.0; n];
    let mut seen = vec![false; n];
    let mut receiver = vec![-1; n];
    let mut order = Vec::with_capacity(n);
    let mut heap = MinHeap::with_capacity(2 * (w + h));
    for j in 0..h {
        for i in 0..w {
            if j == 0 || j == h - 1 || i == 0 || i == w - 1 {
                let at = j * w + i;
                seen[at] = true;
                level[at] = z[at];
                heap.push(z[at], at as i32);
            }
        }
    }
    while let Some((at, here)) = heap.pop() {
        order.push(at);
        let (i, j) = (at as usize % w, at as usize / w);
        for (di, dj) in NEIGHBOURS {
            let (a, b) = (i as i32 + di, j as i32 + dj);
            if a < 0 || b < 0 || a >= w as i32 || b >= h as i32 {
                continue;
            }
            let next = b as usize * w + a as usize;
            if seen[next] {
                continue;
            }
            seen[next] = true;
            let filled = single(maxf(z[next], here));
            level[next] = filled;
            receiver[next] = at;
            heap.push(filled, next as i32);
        }
    }
    let mut area = vec![single(grid.cell_m * grid.cell_m); n];
    for &at in order.iter().rev() {
        let to = receiver[at as usize];
        if to >= 0 {
            area[to as usize] = single(area[to as usize] + area[at as usize]);
        }
    }
    let depth = (0..n).map(|at| single(level[at] - z[at])).collect();
    Flow {
        area_m2: grid.raster(area),
        depth_m: grid.raster(depth),
        receiver,
    }
}

/// The topographic wetness index at each node: high where much ground drains through flat ground.
pub fn wetness(grid: &Grid, water: &Flow) -> Raster {
    let mut out = slope(grid);
    for (value, area) in out.values.iter_mut().zip(&water.area_m2.values) {
        *value = single(fm::log(area / grid.cell_m / value.max(MIN_SLOPE)));
    }
    out
}

/// The closed depressions of a flow, each at least `min_depth_m` deep at its deepest node and
/// `min_nodes` nodes in extent. They come in the order of their deepest nodes on the grid.
pub fn low_spots(water: &Flow, min_depth_m: Real, min_nodes: usize) -> Vec<LowSpot> {
    let depth = &water.depth_m;
    let (w, h) = (depth.size[0] as usize, depth.size[1] as usize);
    let mut taken = vec![false; w * h];
    let mut found = Vec::new();
    for start in 0..w * h {
        if taken[start] || depth.values[start] < min_depth_m {
            continue;
        }
        let mut members = vec![start];
        taken[start] = true;
        let mut head = 0;
        while head < members.len() {
            let at = members[head];
            head += 1;
            for (di, dj) in NEIGHBOURS {
                let (a, b) = ((at % w) as i32 + di, (at / w) as i32 + dj);
                if a < 0 || b < 0 || a >= w as i32 || b >= h as i32 {
                    continue;
                }
                let next = b as usize * w + a as usize;
                // The shallow rim joins the spot, so a puddle that fills it has ground to grow over.
                if !taken[next] && depth.values[next] > 0.0 {
                    taken[next] = true;
                    members.push(next);
                }
            }
        }
        if members.len() >= min_nodes {
            found.push(low_spot(water, &members));
        }
    }
    found
}

fn low_spot(water: &Flow, members: &[usize]) -> LowSpot {
    let depth = &water.depth_m;
    let mut ranked: Vec<(Real, usize)> = members.iter().map(|&at| (depth.values[at], at)).collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let w = depth.size[0] as usize;
    let mut centre = Vec2::default();
    let mut weight = 0.0;
    let mut catchment_m2: Real = 0.0;
    let cell = single(depth.cell_m);
    for &(d, at) in &ranked {
        // The reference sums the centre in a single-precision vector.
        let x = single(depth.origin.x + single((at % w) as Real * cell));
        let z = single(depth.origin.y + single((at / w) as Real * cell));
        centre = Vec2::new(
            single(centre.x + single(x * d)),
            single(centre.y + single(z * d)),
        );
        weight += d;
        catchment_m2 = catchment_m2.max(water.area_m2.values[at]);
    }
    LowSpot {
        nodes: ranked.iter().map(|&(_, at)| at as i32).collect(),
        depths_m: ranked.iter().map(|&(d, _)| d).collect(),
        // Dividing a single-precision vector narrows the divisor first.
        centre: Vec2::new(
            single(centre.x / single(weight)),
            single(centre.y / single(weight)),
        ),
        max_depth_m: ranked[0].0,
        area_m2: members.len() as Real * depth.cell_m * depth.cell_m,
        catchment_m2,
    }
}

/// The share of the open wind at each node of `grid`, for each direction the wind comes from.
/// `cover_m` is the height of the cover (trees) above the ground at each node, or empty for bare
/// land. Each node looks upwind for `reach_m` and takes the steepest sight line to the ground,
/// and to the top of the cover, that it finds there.
///
/// `window` is the rectangle of nodes (i, j, width, depth) to work out, or `None` for all of
/// them. The layers cover the window, and the sight lines run over the whole grid, so a tile sees
/// the ridge on the next one. A sight line stops at a node whose height is NaN.
pub fn wind_exposure(
    grid: &Grid,
    cover_m: &[Real],
    reach_m: Real,
    window: Option<[i32; 4]>,
) -> Exposure {
    let (w, h, z) = (grid.width(), grid.height(), &grid.heights);
    let covered = cover_m.len() == w * h;
    let steps = ((reach_m / grid.cell_m) as i32).max(1);
    let [x0, y0, nw, nh] = window
        .filter(|window| window[2] > 0 && window[3] > 0)
        .unwrap_or([0, 0, grid.size[0], grid.size[1]]);
    let cell = single(grid.cell_m);
    let origin = Vec2::new(
        single(grid.origin.x + single(Real::from(x0) * cell)),
        single(grid.origin.y + single(Real::from(y0) * cell)),
    );
    let raster = |values: Vec<Real>| Raster {
        origin,
        cell_m: grid.cell_m,
        size: [nw, nh],
        values,
    };
    let mut ground = Vec::with_capacity((nw * nh) as usize);
    for j in 0..nh {
        for i in 0..nw {
            ground.push(z[((y0 + j) as usize) * w + (x0 + i) as usize]);
        }
    }
    let mut open_layers = Vec::with_capacity(DIRECTIONS);
    let mut sheltered_layers = Vec::with_capacity(DIRECTIONS);
    for k in 0..DIRECTIONS {
        let from = TAU * k as Real / DIRECTIONS as Real;
        // The reference keeps the upwind direction in a single-precision vector.
        let upwind = (single(fm::sin(from)), single(-fm::cos(from)));
        let mut open = vec![0.0; (nw * nh) as usize];
        let mut sheltered = vec![0.0; (nw * nh) as usize];
        for j in y0..y0 + nh {
            for i in x0..x0 + nw {
                let at = j as usize * w + i as usize;
                let to = ((j - y0) * nw + i - x0) as usize;
                let here = z[at];
                let mut steepest_open = Real::NEG_INFINITY;
                let mut steepest_cover = Real::NEG_INFINITY;
                for s in 1..=steps {
                    let a = roundi(Real::from(i) + upwind.0 * Real::from(s));
                    let b = roundi(Real::from(j) + upwind.1 * Real::from(s));
                    if a < 0 || b < 0 || a >= w as i64 || b >= h as i64 {
                        break;
                    }
                    let there = b as usize * w + a as usize;
                    if z[there].is_nan() {
                        break;
                    }
                    let run = Real::from(s) * grid.cell_m;
                    let rise = (z[there] - here) / run;
                    steepest_open = maxf(steepest_open, rise);
                    if covered {
                        steepest_cover = maxf(steepest_cover, rise + cover_m[there] / run);
                    }
                }
                open[to] = single(wind_share(steepest_open));
                sheltered[to] = if covered && cover_m[at] >= INSIDE_COVER_M {
                    single(SHELTER_FLOOR)
                } else if covered {
                    single(minf(open[to], wind_share(steepest_cover)))
                } else {
                    open[to]
                };
            }
        }
        open_layers.push(raster(open));
        sheltered_layers.push(raster(sheltered));
    }
    Exposure {
        ground_m: raster(ground),
        open: open_layers,
        sheltered: sheltered_layers,
    }
}

/// The index of the direction nearest a compass bearing the wind comes from, in radians.
pub fn direction_index(from_rad: Real) -> usize {
    posmod(
        roundi(from_rad / TAU * DIRECTIONS as Real),
        DIRECTIONS as i64,
    ) as usize
}

/// The share of the open wind behind a sight line of slope `steepest`. No ground upwind (the
/// grid's edge) leaves the wind as it is.
fn wind_share(steepest: Real) -> Real {
    if steepest == Real::NEG_INFINITY {
        return 1.0;
    }
    let deg = rad_to_deg(fm::atan(steepest));
    if deg >= 0.0 {
        maxf(SHELTER_FLOOR, 1.0 - SHELTER_PER_DEG * deg)
    } else {
        minf(CREST_CAP, 1.0 - CREST_PER_DEG * deg)
    }
}

/// The engine's `maxf` and `minf`, which give the second value when the comparison fails, so a
/// NaN in it carries through as the reference's does.
fn maxf(a: Real, b: Real) -> Real {
    if a > b { a } else { b }
}

fn minf(a: Real, b: Real) -> Real {
    if a < b { a } else { b }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::{DIRECTIONS, Grid, INSIDE_COVER_M, direction_index, maxf, minf, wind_exposure};
    use golf_sim_base::{Real, Vec2};

    #[test]
    fn a_bearing_takes_the_nearest_of_the_sixteen_directions() {
        let step = TAU / DIRECTIONS as Real;
        assert_eq!(direction_index(0.0), 0);
        assert_eq!(direction_index(step * 0.49), 0);
        assert_eq!(direction_index(step * 0.51), 1);
        assert_eq!(direction_index(-step), 15);
        assert_eq!(direction_index(TAU), 0);
    }

    #[test]
    fn a_nan_carries_through_as_in_the_engine() {
        assert!(maxf(Real::NEG_INFINITY, Real::NAN).is_nan());
        assert!(minf(1.25, Real::NAN).is_nan());
        assert_eq!(maxf(Real::NAN, 1.0), 1.0);
    }

    #[test]
    fn cover_of_exactly_the_wood_height_shelters_to_the_floor() {
        let grid = Grid {
            origin: Vec2::default(),
            cell_m: 10.0,
            size: [4, 4],
            heights: vec![0.0; 16],
        };
        let mut cover = vec![0.0; 16];
        cover[5] = INSIDE_COVER_M;
        cover[6] = INSIDE_COVER_M - 0.01;
        let exposure = wind_exposure(&grid, &cover, 30.0, None);
        assert_eq!(
            exposure.sheltered[0].values[5],
            golf_sim_base::variant::single(super::SHELTER_FLOOR)
        );
        assert!(exposure.sheltered[0].values[6] > super::SHELTER_FLOOR);
    }
}
