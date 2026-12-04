//! The fixed ground, air and cup a stroke reads.

use golf_sim_base::{
    Real, Seed, Vec3,
    trace::{Phase, Probe, Source},
};
use golf_sim_course::legal::{LegalMap, StanceFootprint};
use golf_sim_physics::{
    facade::{pressure_at_altitude, wind_at_height},
    plane::ConstantAir,
    samplers::{AirSample, AirSampler, GroundSampler, is_long_grass},
    values::Cup,
};

use crate::{
    grounds::{CourseGround, Ground},
    lies::{AddressLie, BallLie},
    moment::{RoundDay, RoundMoment},
    round_air::ClockedAir,
    wear::Wear,
};

const GROUND_WIND_HEIGHT_M: Real = 1.0;
const FELT_WIND_HEIGHT_M: Real = 1.7;
const TREE_SHELTER_RATIO: Real = 1.15;
const SHELTER_NONE_ABOVE_M: Real = 35.0;

/// The air a world serves: one constant state, or a generated round's air with its mean weather
/// held at the world's clock.
#[derive(Clone, Debug)]
pub enum Air<'a> {
    Constant(ConstantAir),
    Round(ClockedAir<'a>),
}

impl AirSampler for Air<'_> {
    fn sample_air(&self, time_s: Real, position: Vec3) -> AirSample {
        match self {
            Self::Constant(air) => air.sample_air(time_s, position),
            Self::Round(air) => air.sample_air(time_s, position),
        }
    }
}

#[derive(Debug)]
pub struct World<'a> {
    ground: Ground<'a>,
    air: Air<'a>,
    cup_position: Option<Vec3>,
    clock_s: Real,
    practice_lie: Option<BallLie>,
    /// The moment of a generated round this world was built from, with the round's air without
    /// gusts at the world's clock. None for a world of constant conditions.
    round: Option<(RoundMoment<'a>, ClockedAir<'a>)>,
}

impl<'a> World<'a> {
    pub fn on_course(
        ground: CourseGround<'a>,
        air: ConstantAir,
        cup_position: Option<Vec3>,
        clock_s: Real,
    ) -> Self {
        Self {
            ground: Ground::Course(Box::new(ground)),
            air: Air::Constant(air),
            cup_position: cup_position.filter(|point| point.is_finite()),
            clock_s,
            practice_lie: None,
            round: None,
        }
    }

    /// The world of `hole` in a generated round at round clock `clock_s`: the round's ground and
    /// air at that moment, and the hole's pin. `wear` is the wear as it stands, with the player's
    /// own marks, or None for the wear the round began with.
    pub fn at(day: &'a RoundDay<'a>, hole: i64, clock_s: Real, wear: Option<Wear>) -> Self {
        let moment = day.moment(hole, clock_s, wear);
        Self {
            ground: Ground::Round(Box::new(moment.ground())),
            air: Air::Round(day.air().at_clock(clock_s)),
            cup_position: moment
                .pin()
                .map(|pin| pin.position)
                .filter(|point| point.is_finite()),
            clock_s,
            practice_lie: None,
            round: Some((moment, day.mean_air().at_clock(clock_s))),
        }
    }

    pub fn practice(
        ground: impl Into<Ground<'a>>,
        air: ConstantAir,
        lie: impl Into<Option<BallLie>>,
        cup_position: Option<Vec3>,
        clock_s: Real,
    ) -> Self {
        Self {
            ground: ground.into(),
            air: Air::Constant(air),
            cup_position: cup_position.filter(|point| point.is_finite()),
            clock_s,
            practice_lie: lie.into(),
            round: None,
        }
    }

    pub fn ground(&self) -> &Ground<'a> {
        &self.ground
    }

    pub fn legal(&self) -> Option<&LegalMap<'a>> {
        match (&self.ground, self.practice_lie) {
            (Ground::Course(ground), None) => Some(ground.legal()),
            (Ground::Round(ground), None) => Some(ground.legal()),
            _ => None,
        }
    }

    /// The moment of the generated round behind this world: its standing water, its ground under
    /// repair, its green speed and its wear. None for a world of constant conditions.
    pub fn moment(&self) -> Option<&RoundMoment<'a>> {
        self.round.as_ref().map(|(moment, _)| moment)
    }

    pub fn cup(&self, flagstick_in: bool) -> Option<Cup> {
        self.cup_position.map(|position| Cup {
            position,
            flagstick_in,
        })
    }

    pub fn has_cup(&self) -> bool {
        self.cup_position.is_some()
    }

    pub fn cup_position(&self) -> Option<Vec3> {
        self.cup_position
    }

    pub fn clock_s(&self) -> Real {
        self.clock_s
    }

    pub fn station_pressure_pa(altitude_m: Real) -> Real {
        pressure_at_altitude(altitude_m)
    }

    /// Physics samples this air at the round clock plus the address and flight times. In a
    /// generated round that time picks the gust, and the mean weather is the weather of the
    /// world's clock.
    pub fn air_at_impact(&self, _gust_time_s: Real) -> &Air<'a> {
        &self.air
    }

    /// The air without gusts, for previews and drops. A generated round gives its mean air by
    /// place and height, so a preview flies through the wind the stroke will meet. Any other
    /// world gives the air at `spot`.
    pub fn air_mean(&self, spot: Vec3) -> Air<'a> {
        if let Some((_, mean)) = &self.round {
            return Air::Round(mean.clone());
        }
        let mut air = self.air.sample_air(self.clock_s, spot);
        air.gust_mps = Vec3::ZERO;
        Air::Constant(ConstantAir::new(air))
    }

    pub fn wind_readout(&self, spot: Vec3, gust_time_s: Real) -> WindReadout {
        let time_s = self.clock_s + gust_time_s;
        let air = self.air.sample_air(time_s, spot);
        let mut mean = air;
        mean.gust_mps = Vec3::ZERO;
        let clear = self
            .air
            .sample_air(time_s, spot + Vec3::new(0.0, SHELTER_NONE_ABOVE_M, 0.0));
        WindReadout {
            mean_mps: air.mean_wind_mps,
            gust_mps: air.gust_mps,
            ground_mps: wind_at_height(&mean, GROUND_WIND_HEIGHT_M),
            felt_mps: wind_at_height(&air, FELT_WIND_HEIGHT_M),
            under_trees: clear.mean_wind_mps.length()
                > TREE_SHELTER_RATIO * air.mean_wind_mps.length(),
            temperature_c: air.temperature_c,
            pressure_pa: air.pressure_pa,
            relative_humidity: air.relative_humidity,
        }
    }

    pub fn wind_at_heights(&self, spot: Vec3, gust_time_s: Real, heights_m: &[Real]) -> Vec<Vec3> {
        let air = self.air.sample_air(self.clock_s + gust_time_s, spot);
        heights_m
            .iter()
            .map(|&height| wind_at_height(&air, height))
            .collect()
    }

    pub fn settle<P: Probe>(&self, spot: Vec3, seed: Seed, probe: &mut P) -> BallLie {
        let ground = self.ground.sample_ground(spot.x, spot.z);
        let spot = Vec3::new(spot.x, ground.height_m, spot.z);
        let (lie, draw, sampled_grass) = if let Some(lie) = self.practice_lie {
            (BallLie { spot, ..lie }, None, false)
        } else {
            let (sit, draw) = BallLie::roll_sit(ground.surface, seed);
            let mut lie = BallLie::on(ground.surface, sit, spot);
            if let Some(moment) = self.moment() {
                // A generated round adds its turf: the day's rough, the bunker's sand, and a
                // divot under the ball.
                (moment.dress(lie), draw, false)
            } else {
                let sampled_grass = is_long_grass(ground.surface) && ground.grass_height_m >= 0.0;
                if sampled_grass {
                    lie.set_grass(ground.grass_height_m, Some(ground.grass_density));
                }
                (lie, draw, sampled_grass)
            }
        };

        if P::ENABLED {
            probe.begin_phase(Phase::Lie);
            if let Some(draw) = draw {
                probe.value(
                    "sit_draw",
                    draw,
                    "",
                    Source::SeedDraw { name: "lie".into() },
                );
            }
            let (turf, surface_origin, height_source) = if self.practice_lie.is_some() {
                ("practice_lie", "practice_lie", Source::Computed)
            } else {
                (
                    if self.round.is_some() {
                        "moment.dress"
                    } else {
                        "surface_lie"
                    },
                    "ground.surface",
                    Source::Course {
                        name: "ground.height_m".into(),
                    },
                )
            };
            for (name, value, unit, origin) in [
                ("surface", lie.surface as u8 as Real, "", surface_origin),
                ("ball_height_m", lie.ball_height_m, "m", turf),
                (
                    "grass_height_m",
                    lie.grass_height_m,
                    "m",
                    if sampled_grass {
                        "ground.grass_height_m"
                    } else {
                        turf
                    },
                ),
                (
                    "grass_density",
                    lie.grass_density,
                    "",
                    if sampled_grass && ground.grass_density >= 0.0 {
                        "ground.grass_density"
                    } else {
                        turf
                    },
                ),
                ("sand_firmness", lie.sand_firmness, "", turf),
            ] {
                probe.value(
                    name,
                    value,
                    unit,
                    Source::Turf {
                        name: origin.into(),
                    },
                );
            }
            probe.value("sit", lie.sit as u8 as Real, "", Source::Computed);
            probe.value("ground_height_m", ground.height_m, "m", height_source);
        }

        lie
    }

    pub fn address_lie(&self, ball: BallLie, footprint: &StanceFootprint, aim: Vec3) -> AddressLie {
        AddressLie::sample(&self.ground, ball, footprint, aim)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindReadout {
    pub mean_mps: Vec3,
    pub gust_mps: Vec3,
    pub ground_mps: Vec3,
    pub felt_mps: Vec3,
    pub under_trees: bool,
    pub temperature_c: Real,
    pub pressure_pa: Real,
    pub relative_humidity: Real,
}
