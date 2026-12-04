//! Pass 3, the recent history: the last 7 days of rain, temperature, sun and wind, oldest first.
//! Wet and dry days follow the climate's rain chance and tend to come in runs, and the last day
//! or two lead into today's pattern.

use golf_sim_base::{
    Real, fm,
    num::{clampf, lerpf, posmod},
};

use crate::{
    engine::{
        context::Context,
        engine::Pass,
        support::climate::{self, Normals},
    },
    layers::{Calendar, Day, Pattern, Scope, WeatherPattern},
};

pub const ID: &str = "history";
const DAYS: i64 = 7;
/// How much more likely a wet day is after a wet one: 0 is no memory, 1 never changes.
const PERSISTENCE: Real = 0.3;
const MIN_RAIN_MM: Real = 0.5;
const MAX_RAIN_MM: Real = 60.0;
/// One standard deviation of a day's temperature from the normal, and how much of it carries over.
const TEMPERATURE_SD_C: Real = 2.5;
const TEMPERATURE_CARRY: Real = 0.6;
/// A wet day's high is this much lower.
const WET_DAY_COOLER_C: Real = 3.0;
/// A wet day's air is this much more humid than the normal, and a dry day's this much less.
const WET_DAY_HUMIDITY: Real = 0.10;
const DRY_DAY_HUMIDITY: Real = -0.05;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Round,
        reads: vec!["scheduled_calendar".into(), "pattern".into()],
        writes: vec!["history".into()],
        run: Box::new(run),
        safe: Some(Box::new(safe)),
    }
}

/// How today's pattern scales the chance that yesterday was wet: high pressure builds over dry
/// days, and cold, gusty air follows a front's rain.
fn yesterday_wet(kind: Pattern) -> Real {
    match kind {
        Pattern::CalmHigh => 0.45,
        Pattern::Frontal => 0.85,
        Pattern::HumidStorms => 1.3,
        Pattern::ColdGusty => 2.1,
        Pattern::SeaBreeze => 1.0,
    }
}

/// Yesterday's high against the normal, by today's pattern.
fn yesterday_warmer_c(kind: Pattern) -> Real {
    match kind {
        Pattern::Frontal => 2.0,
        Pattern::HumidStorms => 2.5,
        Pattern::CalmHigh | Pattern::SeaBreeze | Pattern::ColdGusty => 0.0,
    }
}

pub fn run(ctx: &mut Context<'_, '_>) {
    let (Some(calendar), Some(pattern)) = (
        ctx.read::<Calendar>("scheduled_calendar"),
        ctx.read::<WeatherPattern>("pattern"),
    ) else {
        return;
    };
    let course = ctx.course;
    let s = &mut ctx.stream;
    let mut days = Vec::new();
    let mut wet = s.next_float() < normals(course, &calendar, DAYS).rain_chance;
    let mut anomaly = s.next_gaussian() * TEMPERATURE_SD_C;
    for k in 0..DAYS {
        let ago = DAYS - k;
        let normals = normals(course, &calendar, ago);
        let mut chance = if wet {
            normals.rain_chance + PERSISTENCE * (1.0 - normals.rain_chance)
        } else {
            normals.rain_chance * (1.0 - PERSISTENCE)
        };
        if ago == 1 {
            chance = (chance * yesterday_wet(pattern.kind)).min(0.95);
        }
        wet = s.next_float() < chance;
        anomaly = anomaly * TEMPERATURE_CARRY
            + s.next_gaussian()
                * TEMPERATURE_SD_C
                * fm::sqrt(1.0 - TEMPERATURE_CARRY * TEMPERATURE_CARRY);
        // The draws are made on a dry day too, so one day's weather never shifts the next day's.
        let amount = clampf(
            -normals.rain_mm * fm::log(1.0 - s.next_float()),
            MIN_RAIN_MM,
            MAX_RAIN_MM,
        );
        let sun = s.next_float();
        let warmer = anomaly
            + if ago == 1 {
                yesterday_warmer_c(pattern.kind)
            } else {
                0.0
            };
        days.push(Day {
            days_ago: ago,
            rain_mm: if wet { amount } else { 0.0 },
            low_c: normals.low_c + warmer,
            high_c: normals.high_c + warmer - if wet { WET_DAY_COOLER_C } else { 0.0 },
            sun: if wet {
                lerpf(0.1, 0.4, sun)
            } else {
                lerpf(0.5, 0.95, sun)
            },
            wind_mps: normals.wind_mps * lerpf(0.6, 1.6, s.next_float()),
            humidity: clampf(
                normals.humidity
                    + if wet {
                        WET_DAY_HUMIDITY
                    } else {
                        DRY_DAY_HUMIDITY
                    },
                0.2,
                1.0,
            ),
        });
    }
    ctx.write("history", &days);
}

/// A normal week with no rain.
pub fn safe(ctx: &mut Context<'_, '_>) {
    let Some(calendar) = ctx.read::<Calendar>("scheduled_calendar") else {
        return;
    };
    let days: Vec<Day> = (0..DAYS)
        .map(|k| {
            let normals = normals(ctx.course, &calendar, DAYS - k);
            Day {
                days_ago: DAYS - k,
                rain_mm: 0.0,
                low_c: normals.low_c,
                high_c: normals.high_c,
                sun: 0.7,
                wind_mps: normals.wind_mps,
                humidity: normals.humidity,
            }
        })
        .collect();
    ctx.write("history", &days);
}

fn normals(
    course: &golf_sim_course::course::Course,
    calendar: &Calendar,
    days_ago: i64,
) -> Normals {
    climate::on(
        course,
        calendar.year,
        posmod(calendar.day_of_year - days_ago - 1, 365) + 1,
    )
}
