//! A generated round on its course, and the round on one hole at one instant of the round clock.
//!
//! Numbers are read between the two hourly states around the clock. Shapes (puddles and ground
//! under repair) are those of the hour that has begun, so they change on the hour. The round is
//! served on the hours its checks ran on: a clock before the first reads the first, and a clock at
//! or after the last reads the last, its numbers and its shapes, as one state.

use std::{cell::OnceCell, fmt};

use golf_sim_base::{Real, Surface, Vec2, Vec3, geometry::is_point_in_polygon};
use golf_sim_course::course::Course;
use golf_sim_physics::samplers::{GroundSampler, is_long_grass};

use crate::{
    analysis::value::{CourseAnalysis, Refusal},
    grounds::CourseGround,
    layers::{BunkerSand, HourLayers, Pin, Puddle, RepairArea, Singles},
    lies::{BallLie, DivotLie, Sit},
    plan::{Bracket, RoundPlan},
    round_air::RoundAir,
    round_ground::RoundGround,
    wear::{DivotState, Wear},
};

/// Why a plan cannot be played on a course and analysis.
#[derive(Debug)]
pub enum DayError {
    /// The plan was generated on another course revision or another analysis.
    Refused(Refusal),
    /// A layer does not have the shape the course and analysis give it.
    Shape {
        layer: &'static str,
        expected: usize,
        found: usize,
    },
}

impl fmt::Display for DayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => refusal.fmt(f),
            Self::Shape {
                layer,
                expected,
                found,
            } => write!(f, "{layer}: {found} values where the course has {expected}"),
        }
    }
}

impl std::error::Error for DayError {}

/// A generated round with the course and analysis it was generated on, checked to fit them.
/// Every moment, ground and air of the round is read from one. A copy shares the course's
/// obstacles, zones and legal map.
#[derive(Debug)]
pub struct RoundDay<'a> {
    plan: &'a RoundPlan,
    analysis: &'a CourseAnalysis,
    ground: CourseGround<'a>,
}

impl<'a> RoundDay<'a> {
    /// The plan on the course `ground` reads and on `analysis`. Refuses a course or an analysis
    /// the plan was not generated on, and layers the course's tiles, materials, holes and
    /// bunkers do not fit.
    pub fn new(
        plan: &'a RoundPlan,
        ground: &CourseGround<'a>,
        analysis: &'a CourseAnalysis,
    ) -> Result<Self, DayError> {
        let course = ground.course();
        plan.check_course(course).map_err(DayError::Refused)?;
        plan.check_analysis(analysis).map_err(DayError::Refused)?;
        let data = course.data();
        let tiles = data.surface_tiles.len();
        let materials = data.materials.len();
        let round = plan.round();
        let gusts = &round.gusts;
        let hour = &plan.hours()[0];
        let shape = |layer, expected: usize, found: usize| {
            (expected != found).then_some(DayError::Shape {
                layer,
                expected,
                found,
            })
        };
        let problem = shape("analysis.areas", tiles, analysis.areas.len())
            .or_else(|| shape("rough", materials, round.rough.0.len()))
            .or_else(|| shape("moisture", tiles * materials, hour.moisture.0.len()))
            .or_else(|| shape("firmness", tiles * materials, hour.firmness.0.len()))
            .or_else(|| shape("green_speed", data.holes.len(), hour.green_speed.0.len()))
            .or_else(|| shape("bunker_sand", data.bunkers.len(), hour.bunker_sand.len()))
            .or_else(|| {
                shape(
                    "gusts.length_s",
                    gusts.start_s.0.len(),
                    gusts.length_s.0.len(),
                )
            })
            .or_else(|| {
                shape(
                    "gusts.strength",
                    gusts.start_s.0.len(),
                    gusts.strength.0.len(),
                )
            })
            .or_else(|| {
                shape(
                    "gusts.veer_rad",
                    gusts.start_s.0.len(),
                    gusts.veer_rad.0.len(),
                )
            });
        if let Some(problem) = problem {
            return Err(problem);
        }
        if round.timeline.len() < 2 {
            return Err(DayError::Shape {
                layer: "timeline",
                expected: 2,
                found: round.timeline.len(),
            });
        }
        Ok(Self {
            plan,
            analysis,
            ground: ground.with_turf(0.5, 0.3, 0.0),
        })
    }

    pub fn plan(&self) -> &'a RoundPlan {
        self.plan
    }

    pub fn course(&self) -> &'a Course {
        self.ground.course()
    }

    pub fn analysis(&self) -> &'a CourseAnalysis {
        self.analysis
    }

    /// The course's ground with no turf state of its own, which a round ground adds to.
    pub(crate) fn course_ground(&self) -> &CourseGround<'a> {
        &self.ground
    }

    /// The round on `hole` at round clock `clock_s`, with the wear as it stands, or the wear the
    /// round began with.
    pub fn moment(&self, hole: i64, clock_s: Real, wear: Option<Wear>) -> RoundMoment<'a> {
        RoundMoment {
            day: self.clone(),
            hole,
            clock_s,
            wear: wear.unwrap_or_else(|| self.plan.round().wear.clone()),
            bracket: self.plan.bracket(clock_s),
            turf: OnceCell::new(),
        }
    }

    /// The air of the whole round.
    pub fn air(&self) -> RoundAir<'a> {
        RoundAir::new(self.plan, self.analysis)
    }

    /// The air without its gusts, for previews and drops.
    pub fn mean_air(&self) -> RoundAir<'a> {
        RoundAir::mean(self.plan, self.analysis)
    }

    /// The day's weather with no terrain and no trees in the wind's way.
    pub fn open_air(&self) -> RoundAir<'a> {
        RoundAir::open(self.plan, self.analysis)
    }
}

impl Clone for RoundDay<'_> {
    fn clone(&self) -> Self {
        Self {
            plan: self.plan,
            analysis: self.analysis,
            ground: self.ground.with_turf(0.5, 0.3, 0.0),
        }
    }
}

/// The round on one hole at one instant of the round clock. A value.
#[derive(Debug)]
pub struct RoundMoment<'a> {
    day: RoundDay<'a>,
    hole: i64,
    clock_s: Real,
    wear: Wear,
    bracket: Bracket,
    /// The ground that dresses a lie, built on the first one.
    turf: OnceCell<RoundGround<'a>>,
}

impl<'a> RoundMoment<'a> {
    pub fn day(&self) -> &RoundDay<'a> {
        &self.day
    }

    pub fn hole(&self) -> i64 {
        self.hole
    }

    pub fn clock_s(&self) -> Real {
        self.clock_s
    }

    pub fn wear(&self) -> &Wear {
        &self.wear
    }

    /// The hour that has begun, the next one, and how far the clock is between them. At the last
    /// hour both are that hour.
    pub fn bracket(&self) -> Bracket {
        self.bracket
    }

    /// The ground the physics reads: the course with this moment's moisture, firmness, green
    /// speed, rough and standing water.
    pub fn ground(&self) -> RoundGround<'a> {
        RoundGround::new(self)
    }

    pub fn pin(&self) -> Option<&'a Pin> {
        self.day.plan.pin(self.hole)
    }

    /// The hole's green speed now, as a stimpmeter reading in metres, or 0 for a hole the course
    /// does not have.
    pub fn green_speed_m(&self) -> Real {
        let speeds = self.number(|hour| &hour.green_speed);
        self.day
            .course()
            .data()
            .holes
            .iter()
            .position(|hole| hole.number == self.hole)
            .and_then(|i| speeds.get(i).copied())
            .unwrap_or(0.0)
    }

    /// An hourly layer of numbers, read between the two hours around the clock.
    pub fn number(&self, layer: fn(&HourLayers) -> &Singles) -> Vec<Real> {
        self.day.plan.number(self.clock_s, layer)
    }

    /// The layers of the hour that has begun.
    pub(crate) fn early(&self) -> &'a HourLayers {
        let hours = self.day.plan.hours();
        let index = usize::try_from(self.bracket.early_hour).unwrap_or(0);
        &hours[index.min(hours.len() - 1)]
    }

    /// Standing water on this hole. A ball or a stance in it gets free relief.
    pub fn puddles(&self) -> Vec<&'a Puddle> {
        let hole = self.hole;
        let early = self.early();
        early
            .temporary_water
            .iter()
            .filter(|puddle| puddle.hole == hole)
            .collect()
    }

    /// Ground under repair on this hole.
    pub fn repair_areas(&self) -> Vec<&'a RepairArea> {
        let hole = self.hole;
        let early = self.early();
        early
            .ground_under_repair
            .iter()
            .filter(|area| area.hole == hole)
            .collect()
    }

    /// The sand of the bunker a spot lies in, or of the hole's first bunker when it lies in none.
    /// None on a hole with no bunker.
    pub fn bunker_at(&self, spot: Vec3) -> Option<&'a BunkerSand> {
        let bunkers = &self.day.course().data().bunkers;
        let point = Vec2::new(spot.x, spot.z);
        let mut of_hole = None;
        for (sand, bunker) in self.early().bunker_sand.iter().zip(bunkers) {
            if sand.hole != self.hole {
                continue;
            }
            of_hole.get_or_insert(sand);
            if is_point_in_polygon(point, &bunker.outline) {
                return Some(sand);
            }
        }
        of_hole
    }

    /// A lie as the round's turf makes it: the day's rough height, the bunker's sand, and a divot
    /// when the ball came to rest in one. A ball in a divot sits down in it, below the turf.
    pub fn dress(&self, lie: BallLie) -> BallLie {
        let mut out = lie;
        if lie.surface == Surface::Bunker {
            if let Some(sand) = self.bunker_at(lie.spot) {
                out.sand_firmness = sand.firmness;
            }
        } else if is_long_grass(lie.surface) {
            let stand = self
                .turf
                .get_or_init(|| self.ground())
                .sample_ground(lie.spot.x, lie.spot.z);
            if stand.grass_height_m >= 0.0 {
                out.set_grass(stand.grass_height_m, Some(stand.grass_density));
            }
        }
        if matches!(
            lie.surface,
            Surface::Fairway | Surface::FirstCut | Surface::Rough
        ) && let Some(divot) = self.wear.divot_at(lie.spot)
        {
            out.sit = Sit::Down;
            out.divot = match divot.state {
                DivotState::Fresh => DivotLie::Fresh,
                DivotState::Old => DivotLie::Old,
                DivotState::SandFilled => DivotLie::SandFilled,
            };
            out.ball_height_m = -divot.depth_m;
            out.grass_height_m = 0.0;
            out.grass_density = 0.0;
        }
        out
    }
}
