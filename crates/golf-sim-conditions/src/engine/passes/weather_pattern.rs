//! Pass 2, the weather pattern: the kind of day, weighted by the season and by how often the
//! climate rains.

use golf_sim_base::Real;
use golf_sim_course::course::Course;

use crate::{
    engine::{context::Context, engine::Pass, support::climate},
    layers::{Calendar, Pattern, Scope, Season, WeatherPattern},
};

pub const ID: &str = "weather_pattern";
/// The rain chance the weights below assume. A wetter climate gets more fronts and storms.
const REFERENCE_RAIN_CHANCE: Real = 0.35;
/// On a coast the sea breeze takes this share of the calm days.
const SEA_BREEZE_SHARE: Real = 0.5;
/// The hours of the day a front can pass, a storm can break, and a sea breeze can set in.
/// The reference keeps them in a single-precision vector, which holds these values exactly.
const FRONT_HOURS: (Real, Real) = (2.0, 22.0);
const STORM_HOURS: (Real, Real) = (13.0, 19.0);
const BREEZE_HOURS: (Real, Real) = (10.5, 13.0);
pub const SAFE_STRENGTH: Real = 0.3;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Round,
        reads: vec!["scheduled_calendar".into()],
        writes: vec!["pattern".into()],
        run: Box::new(run),
        safe: Some(Box::new(safe)),
    }
}

/// The chance of each pattern in each season, before the climate adjusts them, in the order the
/// draw walks them. First guesses.
fn weights(season: Season) -> Vec<(Pattern, Real)> {
    let [calm, frontal, storms, cold] = match season {
        Season::Winter => [0.30, 0.35, 0.0, 0.35],
        Season::Spring => [0.28, 0.36, 0.10, 0.26],
        Season::Summer => [0.38, 0.22, 0.28, 0.12],
        Season::Fall => [0.32, 0.34, 0.06, 0.28],
    };
    vec![
        (Pattern::CalmHigh, calm),
        (Pattern::Frontal, frontal),
        (Pattern::HumidStorms, storms),
        (Pattern::ColdGusty, cold),
    ]
}

/// The chance of each kind of day on `course` on a date, in the order the draw walks them. The
/// chances add up to 1.
pub fn chances(course: &Course, calendar: &Calendar) -> Vec<(Pattern, Real)> {
    let normals = climate::on(course, calendar.year, calendar.day_of_year);
    let mut weights = weights(calendar.season);
    let wetter = normals.rain_chance / REFERENCE_RAIN_CHANCE;
    for (kind, weight) in &mut weights {
        if matches!(kind, Pattern::Frontal | Pattern::HumidStorms) {
            *weight *= wetter;
        }
    }
    if course.data().climate.coastal.unwrap_or(false) {
        let calm = weights[0].1;
        weights.push((Pattern::SeaBreeze, calm * SEA_BREEZE_SHARE));
        weights[0].1 *= 1.0 - SEA_BREEZE_SHARE;
    }
    let mut total = 0.0;
    for (_, weight) in &weights {
        total += weight;
    }
    for (_, weight) in &mut weights {
        *weight /= total;
    }
    weights
}

pub fn run(ctx: &mut Context<'_, '_>) {
    let Some(calendar) = ctx.read::<Calendar>("scheduled_calendar") else {
        return;
    };
    let mut draw = ctx.stream.next_float();
    let mut kind = Pattern::CalmHigh;
    for (each, weight) in chances(ctx.course, &calendar) {
        kind = each;
        draw -= weight;
        if draw < 0.0 {
            break;
        }
    }
    let strength = ctx.stream.next_float();
    let hours = match kind {
        Pattern::Frontal => FRONT_HOURS,
        Pattern::HumidStorms => STORM_HOURS,
        Pattern::SeaBreeze => BREEZE_HOURS,
        Pattern::CalmHigh | Pattern::ColdGusty => (-1.0, -1.0),
    };
    let event_hour = ctx.stream.next_range(hours.0, hours.1);
    ctx.write(
        "pattern",
        &WeatherPattern {
            kind,
            strength,
            event_hour,
        },
    );
}

/// A quiet day of high pressure.
pub fn safe(ctx: &mut Context<'_, '_>) {
    ctx.write(
        "pattern",
        &WeatherPattern {
            kind: Pattern::CalmHigh,
            strength: SAFE_STRENGTH,
            event_hour: -1.0,
        },
    );
}
