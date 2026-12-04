//! A generated round: every layer of its conditions, for the round and for each hour up to the
//! last the round clock can reach. A value: nothing changes it once made. Its identity is what it
//! was generated from: the request, the generator version, the course revision, and the analysis
//! and physics versions of the course analysis. Its fingerprint is what it holds.

use std::f64::consts::TAU;

use golf_sim_base::{
    Error, Real, Surface, Vec2, Vec3, digest,
    num::{clampf, lerpf, posmod, roundf, roundi, snappedf},
    variant::Variant,
};
use golf_sim_course::course::{Course, Hole};

use crate::{
    analysis::value::{CourseAnalysis, Refusal, Stamps},
    layers::{
        Day, Field, HourLayers, Names, Pattern, Pin, RoundLayers, Season, Singles, dict_of, object,
        read_key, record,
    },
    request::RoundRequest,
};

const COMPASS: [&str; 16] = [
    "N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW", "NW",
    "NNW",
];
/// Firmness words, from the softest. Each covers an equal share of 0 to 1.
const FIRMNESS_WORDS: [&str; 5] = ["soft", "receptive", "medium", "firm", "very firm"];
/// A forecast rounds the wind to this many metres a second and the rain to this many millimetres.
const WIND_STEP_MPS: Real = 0.5;
const RAIN_STEP_MM: Real = 0.5;
/// A pin sheet reads the line of the approach over this many points before the green.
const APPROACH_POINTS: usize = 12;

/// What a round was generated on, beside its request: the generator, and the stamps of the
/// course analysis it was generated on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub generator_version: String,
    pub stamps: Stamps,
}

/// The two hours around an instant of the round clock, held to the hours the plan has, and how
/// far the instant lies from the first to the second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bracket {
    pub early_hour: i64,
    pub late_hour: i64,
    pub blend: Real,
}

#[derive(Clone, Debug)]
pub struct RoundPlan {
    request: RoundRequest,
    identity: Identity,
    retries: Vec<(String, i64)>,
    defaulted: Names,
    round: RoundLayers,
    hours: Vec<HourLayers>,
    fingerprint: String,
}

impl RoundPlan {
    /// A plan of these layers, with an hour of layers for each hour 0 to the calendar's last,
    /// each the same shape, and the weather and turf frost of each of those hours. `request`'s
    /// fingerprint is not kept: the plan's request carries its own.
    pub fn new(
        mut request: RoundRequest,
        identity: Identity,
        retries: Vec<(String, i64)>,
        defaulted: Vec<String>,
        round: RoundLayers,
        hours: Vec<HourLayers>,
    ) -> Result<Self, Error> {
        let calendar = &round.calendar;
        let malformed = |message: String| Error::Malformed {
            path: "hours".into(),
            message,
        };
        if calendar
            .last_hour
            .checked_add(1)
            .and_then(|count| usize::try_from(count).ok())
            != Some(hours.len())
            || calendar.first_hour < 0
            || calendar.first_hour > calendar.last_hour
            || round.timeline.len() < hours.len()
            || round.turf_frost.len() < hours.len()
        {
            return Err(malformed(format!(
                "{} hours of layers, {} of weather and {} of turf frost for a calendar from {} \
                 to {}",
                hours.len(),
                round.timeline.len(),
                round.turf_frost.len(),
                calendar.first_hour,
                calendar.last_hour
            )));
        }
        let shape = |hour: &HourLayers| {
            [
                hour.moisture.0.len(),
                hour.firmness.0.len(),
                hour.green_speed.0.len(),
                hour.bunker_sand.len(),
            ]
        };
        if hours.iter().any(|hour| shape(hour) != shape(&hours[0])) {
            return Err(malformed("the hours hold layers of other sizes".into()));
        }
        request.fingerprint.clear();
        let fingerprint = digest::digest(&layers_variant(&round, &hours))?;
        Ok(Self {
            request,
            identity,
            retries,
            defaulted: Names(defaulted),
            round,
            hours,
            fingerprint,
        })
    }

    /// What the round was generated from, with the fingerprint of the round it gave.
    pub fn request(&self) -> RoundRequest {
        RoundRequest {
            fingerprint: self.fingerprint.clone(),
            ..self.request.clone()
        }
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// Refuses a course of another revision than the one the round was generated on.
    pub fn check_course(&self, course: &Course) -> Result<(), Refusal> {
        let expected = &self.identity.stamps.course_revision;
        if course.revision() == expected {
            Ok(())
        } else {
            Err(Refusal::CourseRevision {
                recorded: course.revision().into(),
                expected: expected.clone(),
            })
        }
    }

    /// Refuses an analysis that is not the one the round was generated on.
    pub fn check_analysis(&self, analysis: &CourseAnalysis) -> Result<(), Refusal> {
        analysis.stamps.check(&self.identity.stamps)
    }

    /// How many fresh random streams each retried pass took, by pass id.
    pub fn retries(&self) -> &[(String, i64)] {
        &self.retries
    }

    /// The passes whose safe defaults stand in.
    pub fn defaulted(&self) -> &[String] {
        &self.defaulted.0
    }

    pub fn round(&self) -> &RoundLayers {
        &self.round
    }

    /// The hourly layers, one for each hour 0 to the calendar's last.
    pub fn hours(&self) -> &[HourLayers] {
        &self.hours
    }

    /// The hourly layers at an hour of the day, or None for an hour the plan does not hold.
    pub fn at(&self, hour: i64) -> Option<&HourLayers> {
        self.hours.get(usize::try_from(hour).ok()?)
    }

    /// The pin of a hole, or None for a hole the course does not have.
    pub fn pin(&self, hole: i64) -> Option<&Pin> {
        self.round.pins.iter().find(|pin| pin.hole == hole)
    }

    /// Where a tee's markers stand today, or None for a tee the hole does not have.
    pub fn tee_position(&self, hole: i64, tee_id: &str) -> Option<Vec3> {
        self.round
            .tees
            .iter()
            .find(|marker| marker.hole == hole && marker.tee_id == tee_id)
            .map(|marker| marker.position)
    }

    /// The hours around `clock_s`, seconds after midnight, held to the hours the round clock can
    /// reach.
    pub fn bracket(&self, clock_s: Real) -> Bracket {
        let calendar = &self.round.calendar;
        let hours = clampf(
            clock_s / 3600.0,
            calendar.first_hour as Real,
            calendar.last_hour as Real,
        );
        let early_hour = (hours as i64).min(calendar.last_hour);
        Bracket {
            early_hour,
            late_hour: (early_hour + 1).min(calendar.last_hour),
            blend: hours - early_hour as Real,
        }
    }

    /// An hourly number layer at `clock_s`, read between the hours around it. It reads in double
    /// precision; the reference rounds each read to single precision, so a comparison holds it to
    /// one single-precision step.
    pub fn number(&self, clock_s: Real, layer: fn(&HourLayers) -> &Singles) -> Vec<Real> {
        let bracket = self.bracket(clock_s);
        let (Some(early), Some(late)) = (self.at(bracket.early_hour), self.at(bracket.late_hour))
        else {
            return Vec::new();
        };
        layer(early)
            .0
            .iter()
            .zip(&layer(late).0)
            .map(|(&early, &late)| lerpf(early, late, bracket.blend))
            .collect()
    }

    /// Every layer in snapshot form, as the fingerprint hashes them.
    pub fn layers(&self) -> Variant {
        layers_variant(&self.round, &self.hours)
    }

    /// A hash of every layer and of nothing else. Two plans with the same fingerprint hold the
    /// same conditions bit for bit, whatever they were generated from.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// A hash of the identity and of the fingerprint. Two plans with the same digest are the same
    /// round, generated from the same request on the same versions.
    pub fn digest(&self) -> Result<String, Error> {
        let stamps = &self.identity.stamps;
        digest::digest(&object(vec![
            ("request", self.request.asks()),
            ("generator_version", self.identity.generator_version.write()),
            ("course_revision", stamps.course_revision.write()),
            ("analysis_version", stamps.version.write()),
            ("sim_version", stamps.sim_version.write()),
            ("fingerprint", self.fingerprint.write()),
        ]))
    }

    /// The forecast before the round.
    pub fn forecast(&self) -> Forecast {
        let calendar = &self.round.calendar;
        let mut outlook = pattern_name(self.round.pattern.kind).to_string();
        let frost_delay = self.frost_delay();
        if !frost_delay.is_empty() {
            outlook = format!("{outlook}. {frost_delay}");
        }
        let hours = self
            .clock_hours()
            .map(|weather| ForecastHour {
                hour: weather.hour,
                temperature_c: roundf(weather.temperature_c),
                cloud: snappedf(weather.cloud, 0.25),
                rain_mm: snappedf(weather.rain_mm, RAIN_STEP_MM),
                wind_from: COMPASS[direction_index(weather.wind_from_rad)].into(),
                wind_mps: snappedf(weather.wind_mps, WIND_STEP_MPS),
                gust_mps: snappedf(weather.wind_mps * (1.0 + weather.gustiness), WIND_STEP_MPS),
            })
            .collect();
        Forecast {
            date: calendar.date_text(),
            season: season_name(calendar.season).into(),
            fall_colour: calendar.fall_colour,
            outlook,
            tee_time_s: calendar.tee_time_s,
            sunrise_s: calendar.sunrise_s,
            sunset_s: calendar.sunset_s,
            hours,
            past_days: self.round.history.clone(),
            past_rain_mm: self.past_rain_mm(),
        }
    }

    /// The greens report before the round, of the course and the analysis the round was made on.
    pub fn greens_report(
        &self,
        course: &Course,
        analysis: &CourseAnalysis,
    ) -> Result<GreensReport, Refusal> {
        self.check_course(course)?;
        self.check_analysis(analysis)?;
        let calendar = &self.round.calendar;
        let setup = &self.round.setup;
        let data = course.data();
        let bracket = self.bracket(calendar.tee_time_s);
        let late = self
            .at(calendar.last_hour)
            .map(|hour| hour.green_speed.0.clone())
            .unwrap_or_default();
        let firmness = self.number(calendar.tee_time_s, |hour| &hour.firmness);
        let mut rough_m = 0.0;
        let mut most = 0.0;
        for (m, material) in data.materials.iter().enumerate() {
            let area: Real = analysis
                .areas
                .iter()
                .filter_map(|area| area.material_area_m2.get(m))
                .sum();
            let mown = setup.mown_m.0.get(m).copied().unwrap_or(-1.0);
            if material.kind == Surface::Rough && mown >= 0.0 && area > most {
                most = area;
                rough_m = self.round.rough.0.get(m).copied().unwrap_or(0.0);
            }
        }
        let early_hour = self.at(bracket.early_hour);
        let sands = early_hour
            .map(|hour| hour.bunker_sand.as_slice())
            .unwrap_or_default();
        let wet = sands.iter().filter(|sand| sand.wet).count();
        let raked = if setup.bunkers_hand_raked {
            "hand raked"
        } else {
            "machine raked"
        };
        let bunkers = if sands.is_empty() {
            "no bunkers".into()
        } else if wet * 2 > sands.len() {
            "wet and firm".into()
        } else {
            format!("dry, {raked}")
        };
        Ok(GreensReport {
            setup: setup.id.clone(),
            frost_delay: self.frost_delay(),
            green_speed_m: self.green_speed_at_tee(),
            green_speed_late_m: late.iter().map(|&speed| speed / late.len() as Real).sum(),
            greens: firmness_word(course, analysis, &firmness, Surface::Green).into(),
            fairways: firmness_word(course, analysis, &firmness, Surface::Fairway).into(),
            rough_m,
            bunkers,
            pins: data
                .holes
                .iter()
                .filter_map(|hole| Some(pin_note(hole, self.pin(hole.number)?)))
                .collect(),
            repair_areas: early_hour.map_or(0, |hour| hour.ground_under_repair.len() as i64),
        })
    }

    /// The summary that names the round.
    pub fn summary(&self) -> Result<Summary, Error> {
        let calendar = &self.round.calendar;
        let stamps = &self.identity.stamps;
        let mut out = Summary {
            seed: self.request.seed,
            generator_version: self.identity.generator_version.clone(),
            course_revision: stamps.course_revision.clone(),
            analysis_version: stamps.version.clone(),
            sim_version: stamps.sim_version.clone(),
            digest: self.digest()?,
            date: calendar.date_text(),
            season: season_name(calendar.season).into(),
            tee_time_s: calendar.tee_time_s,
            outlook: pattern_name(self.round.pattern.kind).into(),
            setup: self.round.setup.id.clone(),
            coolest_c: Real::INFINITY,
            warmest_c: Real::NEG_INFINITY,
            lightest_wind_mps: Real::INFINITY,
            strongest_wind_mps: 0.0,
            rain_mm: 0.0,
            past_rain_mm: self.past_rain_mm(),
            green_speed_m: self.green_speed_at_tee(),
            retried: Names(self.retries.iter().map(|(id, _)| id.clone()).collect()),
            defaulted: self.defaulted.clone(),
        };
        for weather in self.clock_hours() {
            out.coolest_c = out.coolest_c.min(weather.temperature_c);
            out.warmest_c = out.warmest_c.max(weather.temperature_c);
            out.lightest_wind_mps = out.lightest_wind_mps.min(weather.wind_mps);
            out.strongest_wind_mps = out.strongest_wind_mps.max(weather.wind_mps);
            // The hour the round starts in counts for the share of it after the tee time.
            if weather.hour < calendar.last_hour {
                let before = clampf(
                    calendar.tee_time_s / 3600.0 - weather.hour as Real,
                    0.0,
                    1.0,
                );
                out.rain_mm += weather.rain_mm * (1.0 - before);
            }
        }
        Ok(out)
    }

    /// The mean green speed at the tee time, read between the hours around it.
    fn green_speed_at_tee(&self) -> Real {
        let speeds = self.number(self.round.calendar.tee_time_s, |hour| &hour.green_speed);
        let count = speeds.len() as Real;
        speeds.iter().map(|speed| speed / count).sum()
    }

    fn clock_hours(&self) -> impl Iterator<Item = &crate::layers::Hour> {
        let calendar = &self.round.calendar;
        let first = usize::try_from(calendar.first_hour).unwrap_or(0);
        let last = usize::try_from(calendar.last_hour).unwrap_or(0);
        self.round
            .timeline
            .iter()
            .skip(first)
            .take(last.saturating_sub(first) + 1)
    }

    fn past_rain_mm(&self) -> Real {
        self.round.history.iter().map(|day| day.rain_mm).sum()
    }

    fn frost_delay(&self) -> String {
        let actual = self.round.calendar.tee_time_s;
        let scheduled = self.round.scheduled_calendar.tee_time_s;
        if actual > scheduled {
            format!(
                "Frost delay moves the first tee time from {} to {}",
                clock(scheduled),
                clock(actual)
            )
        } else {
            String::new()
        }
    }
}

impl Identity {
    pub(crate) fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        let dict = dict_of(value, path)?;
        Ok(Self {
            generator_version: read_key(dict, path, "generator_version")?,
            stamps: Stamps {
                course_revision: read_key(dict, path, "course_revision")?,
                version: read_key(dict, path, "analysis_version")?,
                sim_version: read_key(dict, path, "sim_version")?,
            },
        })
    }
}

fn layers_variant(round: &RoundLayers, hours: &[HourLayers]) -> Variant {
    object(vec![
        ("round", round.write()),
        ("hours", hours.to_vec().write()),
    ])
}

fn pattern_name(pattern: Pattern) -> &'static str {
    match pattern {
        Pattern::CalmHigh => "Calm, high pressure",
        Pattern::Frontal => "A front passing",
        Pattern::SeaBreeze => "Sea breeze",
        Pattern::HumidStorms => "Humid, with storms about",
        Pattern::ColdGusty => "Cold and gusty",
    }
}

fn season_name(season: Season) -> &'static str {
    match season {
        Season::Winter => "Winter",
        Season::Spring => "Spring",
        Season::Summer => "Summer",
        Season::Fall => "Fall",
    }
}

/// The 16-point compass sector a wind from `from_rad` comes from.
fn direction_index(from_rad: Real) -> usize {
    let sectors = COMPASS.len() as i64;
    usize::try_from(posmod(roundi(from_rad / TAU * sectors as Real), sectors)).unwrap_or(0)
}

fn clock(seconds: Real) -> String {
    let minutes = (seconds / 60.0) as i64;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// The firmness word of the surface of `kind` that covers the most ground.
fn firmness_word(
    course: &Course,
    analysis: &CourseAnalysis,
    firmness: &[Real],
    kind: Surface,
) -> &'static str {
    let materials = &course.data().materials;
    let mut most = 0.0;
    let mut value = 0.5;
    for zone in 0..analysis.zone_count() {
        let material = usize::try_from(analysis.zone_material(zone)).unwrap_or(usize::MAX);
        let area = analysis.zone_area_m2(zone).unwrap_or(0.0);
        if materials.get(material).is_some_and(|m| m.kind == kind) && area > most {
            most = area;
            value = usize::try_from(zone)
                .ok()
                .and_then(|zone| firmness.get(zone))
                .copied()
                .unwrap_or(value);
        }
    }
    let words = FIRMNESS_WORDS.len();
    let index = ((value * words as Real) as i64).clamp(0, words as i64 - 1);
    FIRMNESS_WORDS[index as usize]
}

/// Where a pin stands on its green, as a pin sheet measures it: from the front edge along the
/// line of the approach, and from each side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinSheet {
    pub from_front_m: Real,
    pub from_left_m: Real,
    pub from_right_m: Real,
}

pub fn pin_sheet(hole: &Hole, pin: &Pin) -> PinSheet {
    let line = hole
        .tees
        .first()
        .map(|tee| tee.play_line.as_slice())
        .unwrap_or_default();
    let last = line.last().copied().unwrap_or_default();
    let from = line
        .get(line.len().saturating_sub(APPROACH_POINTS))
        .copied()
        .unwrap_or_default();
    let along = Vec2::new(last.x - from.x, last.z - from.z).normalized();
    let right = Vec2::new(-along.y, along.x);
    let cup = Vec2::new(pin.position.x, pin.position.z);
    let mut front = Real::INFINITY;
    let mut leftmost = Real::INFINITY;
    let mut rightmost = Real::NEG_INFINITY;
    for &p in &hole.green.outline {
        front = front.min(p.dot(along));
        leftmost = leftmost.min(p.dot(right));
        rightmost = rightmost.max(p.dot(right));
    }
    PinSheet {
        from_front_m: cup.dot(along) - front,
        from_left_m: cup.dot(right) - leftmost,
        from_right_m: rightmost - cup.dot(right),
    }
}

fn pin_note(hole: &Hole, pin: &Pin) -> PinNote {
    let sheet = pin_sheet(hole, pin);
    PinNote {
        hole: hole.number,
        depth: pin.depth.clone(),
        difficulty: pin.difficulty,
        from_front_m: sheet.from_front_m,
        from_side_m: sheet.from_left_m.min(sheet.from_right_m),
        side: if sheet.from_left_m <= sheet.from_right_m {
            "left"
        } else {
            "right"
        }
        .into(),
    }
}

record! {
    /// What a forecast says of one hour, rounded as a forecast reads.
    pub struct ForecastHour {
        pub hour: i64,
        pub temperature_c: Real,
        /// The share of the sky under cloud.
        pub cloud: Real,
        pub rain_mm: Real,
        /// A 16-point compass name of where the wind comes from.
        pub wind_from: String,
        pub wind_mps: Real,
        pub gust_mps: Real,
    }
}

record! {
    pub struct Forecast {
        pub date: String,
        pub season: String,
        /// 0 to 1: how far the leaves have turned.
        pub fall_colour: Real,
        pub outlook: String,
        pub tee_time_s: Real,
        pub sunrise_s: Real,
        pub sunset_s: Real,
        /// The hours the round clock can reach, in order.
        pub hours: Vec<ForecastHour>,
        /// The last 7 days, oldest first.
        pub past_days: Vec<Day>,
        pub past_rain_mm: Real,
    }
}

record! {
    pub struct PinNote {
        pub hole: i64,
        /// "front", "middle" or "back".
        pub depth: String,
        pub difficulty: i64,
        /// Metres from the front edge of the green, along the line of the approach.
        pub from_front_m: Real,
        /// Metres from the nearer side edge, and which side that is: "left" or "right".
        pub from_side_m: Real,
        pub side: String,
    }
}

record! {
    pub struct GreensReport {
        /// "everyday" or "tournament".
        pub setup: String,
        /// Empty when the round starts as scheduled.
        pub frost_delay: String,
        /// The speed at the tee time, read between the hours around it, and at the last hour of
        /// the round, as stimpmeter readings.
        pub green_speed_m: Real,
        pub green_speed_late_m: Real,
        pub greens: String,
        pub fairways: String,
        /// The height of the main rough.
        pub rough_m: Real,
        pub bunkers: String,
        pub pins: Vec<PinNote>,
        /// How many areas of ground under repair are marked at the tee time. Not where.
        pub repair_areas: i64,
    }
}

record! {
    pub struct Summary {
        pub seed: i64,
        pub generator_version: String,
        pub course_revision: String,
        /// The versions the course analysis was made on.
        pub analysis_version: String,
        pub sim_version: String,
        pub digest: String,
        pub date: String,
        pub season: String,
        pub tee_time_s: Real,
        pub outlook: String,
        pub setup: String,
        /// Over the hours the round clock can reach.
        pub coolest_c: Real,
        pub warmest_c: Real,
        pub lightest_wind_mps: Real,
        pub strongest_wind_mps: Real,
        /// Rain from the tee time to the last hour the round clock can reach.
        pub rain_mm: Real,
        pub past_rain_mm: Real,
        pub green_speed_m: Real,
        /// Passes that needed another random stream, and passes whose safe defaults stand in.
        pub retried: Names,
        pub defaulted: Names,
    }
}
