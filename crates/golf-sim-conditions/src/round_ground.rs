//! The ground of a baked course at one moment of a generated round, as the physics reads it: the
//! course's heights, materials, obstacles and boundaries, with the moment's moisture and firmness
//! by zone, the hole's green speed, the day's rough, and its standing water.

use golf_sim_base::{Real, Surface, Vec2, Vec3, geometry::is_point_in_polygon};
use golf_sim_course::{course::Course, legal::LegalMap};
use golf_sim_physics::{
    samplers::{GroundSample, GroundSampler, ZoneCrossing, is_long_grass},
    values::{ObstacleHit, Zone},
};

use crate::{grounds::CourseGround, moment::RoundMoment};

/// Ground under standing water is saturated and soft, so a ball that lands in it stops.
pub const PUDDLE_MOISTURE: Real = 1.0;
pub const PUDDLE_FIRMNESS: Real = 0.1;
/// The turf off every tile, which the conditions do not reach.
const OFF_TILES_FIRMNESS: Real = 0.5;
const OFF_TILES_MOISTURE: Real = 0.3;

/// A puddle's outline relative to the corner of its bounds, as the reference tests it.
#[derive(Debug)]
struct Water {
    low: Vec2,
    high: Vec2,
    outline: Vec<Vec2>,
}

#[derive(Debug)]
pub struct RoundGround<'a> {
    ground: CourseGround<'a>,
    zone_moisture: Vec<Real>,
    zone_firmness: Vec<Real>,
    /// The green speed on each tile: that of the hole the tile was baked for.
    tile_speed_m: Vec<Real>,
    rough_m: Vec<Real>,
    water: Vec<Water>,
}

impl<'a> RoundGround<'a> {
    pub fn new(moment: &RoundMoment<'a>) -> Self {
        let day = moment.day();
        let course = day.course();
        let speeds = moment.number(|hour| &hour.green_speed);
        let tile_speed_m = day
            .analysis()
            .areas
            .iter()
            .map(|area| {
                course
                    .data()
                    .holes
                    .iter()
                    .zip(&speeds)
                    .filter(|(hole, _)| hole.number == area.hole)
                    .map(|(_, &speed)| speed)
                    .last()
                    .unwrap_or(0.0)
            })
            .collect();
        // Water on any hole acts on a ball, whichever hole the moment is on.
        let water = moment
            .early()
            .temporary_water
            .iter()
            .filter_map(|puddle| {
                let first = *puddle.outline.0.first()?;
                let (low, high) = puddle
                    .outline
                    .0
                    .iter()
                    .fold((first, first), |(low, high), p| {
                        (
                            Vec2::new(low.x.min(p.x), low.y.min(p.y)),
                            Vec2::new(high.x.max(p.x), high.y.max(p.y)),
                        )
                    });
                Some(Water {
                    low,
                    high,
                    outline: puddle.outline.0.iter().map(|&p| p - low).collect(),
                })
            })
            .collect();
        Self {
            ground: day.course_ground().with_turf(0.5, 0.3, 0.0),
            zone_moisture: moment.number(|hour| &hour.moisture),
            zone_firmness: moment.number(|hour| &hour.firmness),
            tile_speed_m,
            rough_m: day.plan().round().rough.0.clone(),
            water,
        }
    }

    pub fn course(&self) -> &'a Course {
        self.ground.course()
    }

    pub fn legal(&self) -> &LegalMap<'a> {
        self.ground.legal()
    }

    fn in_water(&self, x: Real, z: Real) -> bool {
        self.water.iter().any(|water| {
            x >= water.low.x
                && x < water.high.x
                && z >= water.low.y
                && z < water.high.y
                && is_point_in_polygon(Vec2::new(x - water.low.x, z - water.low.y), &water.outline)
        })
    }
}

impl GroundSampler for RoundGround<'_> {
    fn sample_ground(&self, x: Real, z: Real) -> GroundSample {
        let point = Vec2::new(x, z);
        let course = self.ground.course();
        let height = course.ground_split_at(point);
        let mut sample = GroundSample {
            surface: Surface::Rough,
            height_m: height.height(),
            normal: Vec3::new(-height.slope.x, 1.0, -height.slope.y).normalized(),
            firmness: OFF_TILES_FIRMNESS,
            moisture: OFF_TILES_MOISTURE,
            grass_height_m: -1.0,
            grass_density: -1.0,
            green_speed_m: 0.0,
        };
        let data = course.data();
        let Some((tile, grid)) = data
            .surface_tiles
            .iter()
            .enumerate()
            .find(|(_, grid)| grid.frame().contains(point))
        else {
            return sample;
        };
        let m = usize::from(grid.material_at(point).0);
        let zone = tile * data.materials.len() + m;
        let material = &data.materials[m];
        sample.surface = material.kind;
        sample.firmness = self.zone_firmness[zone];
        sample.moisture = self.zone_moisture[zone];
        let rough = self.rough_m[m];
        if rough >= 0.0 {
            sample.grass_height_m = rough * grid.stand_at(point);
        }
        if is_long_grass(material.kind) {
            sample.grass_density = material.grass_density;
        }
        if matches!(material.kind, Surface::Green | Surface::Fringe) {
            sample.green_speed_m = self.tile_speed_m[tile];
        }
        if self.in_water(x, z) {
            sample.moisture = PUDDLE_MOISTURE;
            sample.firmness = PUDDLE_FIRMNESS;
        }
        sample
    }

    fn sample_strike_ground(&self, x: Real, z: Real, lie_surface: Surface) -> GroundSample {
        let mut sample = self.sample_ground(x, z);
        // A short-grass lie can still meet long grass near a mowing edge.
        if !is_long_grass(lie_surface) {
            sample.grass_density = -1.0;
        }
        sample
    }

    fn obstacle_hit(&self, from: Vec3, to: Vec3, radius_m: Real) -> Option<ObstacleHit> {
        self.ground.obstacle_hit(from, to, radius_m)
    }

    fn canopy_density(&self, position: Vec3) -> Real {
        self.ground.canopy_density(position)
    }

    fn has_zones(&self) -> bool {
        self.ground.has_zones()
    }

    fn zone_at(&self, position: Vec3) -> Zone {
        self.ground.zone_at(position)
    }

    fn crossings(&self, from: Vec3, to: Vec3, from_zone: Zone, out: &mut Vec<ZoneCrossing>) {
        self.ground.crossings(from, to, from_zone, out);
    }

    fn maximum_grade(&self) -> Real {
        self.ground.maximum_grade()
    }
}
