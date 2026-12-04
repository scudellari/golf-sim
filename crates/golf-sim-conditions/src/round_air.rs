//! The air of a generated round, as the physics reads it at any time and place: the weather
//! between the hourly states around the time, the wind cut or raised by the terrain and the trees
//! upwind of the place, and the gust blowing at that second. The same time and place always give
//! the same air.
//!
//! The mean weather is served on the hours the round's checks ran on, as the ground is. A time
//! before the first of them reads the first, and a time after the last reads the last. Past the
//! last hour its gusts blow again, back and forth, so the air never falls still.

use std::f64::consts::PI;

use golf_sim_base::{
    Real, Vec3, fm,
    num::{clampf, lerpf},
};
use golf_sim_physics::samplers::{AirSample, AirSampler};

use crate::{analysis::value::CourseAnalysis, layers::Gusts, plan::RoundPlan};

const HOUR_S: Real = 3600.0;
/// No gust lasts longer than this.
pub const GUST_REACH_S: Real = 60.0;
const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);

#[derive(Clone, Debug)]
pub struct RoundAir<'a> {
    first_hour: i64,
    last_hour: i64,
    analysis: &'a CourseAnalysis,
    gusts: &'a Gusts,
    with_gusts: bool,
    /// False for the open air of the day: the weather with no terrain and no trees in its way.
    sheltered: bool,
    temperature_c: Vec<Real>,
    humidity: Vec<Real>,
    pressure_pa: Vec<Real>,
    /// The open wind at 10 m at each hour, as a vector that points where the air is going.
    wind: Vec<Vec3>,
}

impl<'a> RoundAir<'a> {
    /// The air of the whole round: the weather by the clock, the wind by place and height, and
    /// the gusts by the second.
    pub fn new(plan: &'a RoundPlan, analysis: &'a CourseAnalysis) -> Self {
        Self::with(plan, analysis, true, true)
    }

    /// The same air without the gusts, for previews and drops.
    pub fn mean(plan: &'a RoundPlan, analysis: &'a CourseAnalysis) -> Self {
        Self::with(plan, analysis, false, true)
    }

    /// The day's weather away from the course: the same air and gusts with no terrain and no
    /// trees in the wind's way.
    pub fn open(plan: &'a RoundPlan, analysis: &'a CourseAnalysis) -> Self {
        Self::with(plan, analysis, true, false)
    }

    fn with(
        plan: &'a RoundPlan,
        analysis: &'a CourseAnalysis,
        with_gusts: bool,
        sheltered: bool,
    ) -> Self {
        let round = plan.round();
        let timeline = &round.timeline;
        Self {
            first_hour: round.calendar.first_hour,
            last_hour: round.calendar.last_hour,
            analysis,
            gusts: &round.gusts,
            with_gusts,
            sheltered,
            temperature_c: timeline.iter().map(|hour| hour.temperature_c).collect(),
            humidity: timeline.iter().map(|hour| hour.humidity).collect(),
            pressure_pa: timeline.iter().map(|hour| hour.pressure_pa).collect(),
            wind: timeline
                .iter()
                .map(|hour| {
                    Vec3::new(
                        -fm::sin(hour.wind_from_rad),
                        0.0,
                        fm::cos(hour.wind_from_rad),
                    ) * hour.wind_mps
                })
                .collect(),
        }
    }

    /// This air with its mean weather held at `clock_s`. Only the gust follows the time it is
    /// sampled at. A world serves its strokes this air, so time at address moves the gust and
    /// nothing else.
    pub fn at_clock(self, clock_s: Real) -> ClockedAir<'a> {
        ClockedAir { air: self, clock_s }
    }

    /// The air with the mean weather of `mean_time_s` and the gust of `gust_time_s`.
    pub fn sample_split(&self, mean_time_s: Real, gust_time_s: Real, position: Vec3) -> AirSample {
        let (early, t) = self.hours(mean_time_s);
        let late = early + 1;
        let mut sample = AirSample {
            temperature_c: lerpf(self.temperature_c[early], self.temperature_c[late], t),
            relative_humidity: lerpf(self.humidity[early], self.humidity[late], t),
            pressure_pa: lerpf(self.pressure_pa[early], self.pressure_pa[late], t),
            ..AirSample::default()
        };
        let open = self.wind[early].lerp(self.wind[late], t);
        if open == Vec3::ZERO {
            return sample;
        }
        let share = if self.sheltered {
            self.analysis
                .wind_share(position, fm::atan2(-open.x, open.z))
        } else {
            1.0
        };
        sample.mean_wind_mps = open * share;
        if self.with_gusts {
            // A gust loses the square root of what the mean wind loses, so sheltered air is
            // calmer but gustier for its speed.
            sample.gust_mps = self.gust(self.gust_clock(gust_time_s), open) * fm::sqrt(share);
        }
        sample
    }

    /// The open wind at a time, with no terrain and no gust: what a weather station reads.
    pub fn open_wind(&self, time_s: Real) -> Vec3 {
        let (early, t) = self.hours(time_s);
        self.wind[early].lerp(self.wind[early + 1], t)
    }

    /// The timeline hour before `time_s`, held to the round's hours and to one before the last,
    /// and how far past it `time_s` lies. A plan's timeline runs past its last hour, so the hour
    /// after it is there.
    fn hours(&self, time_s: Real) -> (usize, Real) {
        let hours = clampf(
            time_s / HOUR_S,
            self.first_hour as Real,
            self.last_hour as Real,
        );
        let early = (hours as i64).min(self.last_hour - 1).max(0);
        let index = usize::try_from(early)
            .unwrap_or(0)
            .min(self.wind.len().saturating_sub(2));
        (index, hours - index as Real)
    }

    /// The time on the gust timeline that plays at `time_s`. Past the last hour the last hour of
    /// gusts plays backward and then forward again, which has no jump in it.
    fn gust_clock(&self, time_s: Real) -> Real {
        let end = self.last_hour as Real * HOUR_S;
        if time_s <= end {
            return time_s;
        }
        let past = (time_s - end) % (2.0 * HOUR_S);
        end - if past <= HOUR_S {
            past
        } else {
            2.0 * HOUR_S - past
        }
    }

    /// The gust blowing at `time_s`, as a vector to add to the open wind. Each gust rises and
    /// falls smoothly, and gusts that overlap add up. The sum is held to the strongest of them,
    /// so the wind has no step where one begins and never exceeds a single gust.
    fn gust(&self, time_s: Real, open: Vec3) -> Vec3 {
        let gusts = self.gusts;
        let mut sum = Vec3::ZERO;
        let mut strongest: Real = 0.0;
        let begun = gusts.start_s.0.partition_point(|&start| start <= time_s);
        // A gust lasts at most GUST_REACH_S, so no earlier one is still blowing.
        for i in (0..begun).rev() {
            let into = time_s - gusts.start_s.0[i];
            if into >= GUST_REACH_S {
                break;
            }
            let (length, strength) = (gusts.length_s.0[i], gusts.strength.0[i]);
            if into < length {
                let swell = fm::sin(PI * into / length);
                sum = sum + open.rotated(UP, -gusts.veer_rad.0[i]) * (strength * swell * swell);
                strongest = strongest.max(strength.abs());
            }
        }
        sum.limit_length(strongest * open.length())
    }
}

impl AirSampler for RoundAir<'_> {
    fn sample_air(&self, time_s: Real, position: Vec3) -> AirSample {
        self.sample_split(time_s, time_s, position)
    }
}

/// A round's air with its mean weather held at one round clock.
#[derive(Clone, Debug)]
pub struct ClockedAir<'a> {
    air: RoundAir<'a>,
    clock_s: Real,
}

impl ClockedAir<'_> {
    pub fn clock_s(&self) -> Real {
        self.clock_s
    }
}

impl AirSampler for ClockedAir<'_> {
    fn sample_air(&self, time_s: Real, position: Vec3) -> AirSample {
        self.air.sample_split(self.clock_s, time_s, position)
    }
}
