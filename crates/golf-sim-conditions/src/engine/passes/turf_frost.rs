//! The day timeline's radiative frost estimate for open turf, from its hourly weather.

use std::f64::consts::PI;

use golf_sim_base::{Real, fm};

use crate::{
    engine::context::Context,
    layers::{Calendar, Hour},
};

use super::calendar;

const HOUR_S: Real = 3600.0;
/// Estimates for v1a. The course analysis has no hourly shade.
const MAX_FORMATION_CLOUD: Real = 0.4;
const MAX_FORMATION_WIND_MPS: Real = 3.0;
const MAX_NIGHT_COOLING_C: Real = 3.0;
const MORNING_WARMUP_HOURS: Real = 3.0;
const MAX_SUN_WARMING_C: Real = 5.0;

/// Writes the turf frost of each hour and the calendar, whose start moves to the first hour
/// after a frosted start that is clear of frost. The gusts and the hourly passes read that start.
pub fn write(ctx: &mut Context<'_, '_>, calendar: &mut Calendar, hours: &[Hour]) {
    let sunrise_h = calendar.sunrise_s / HOUR_S;
    let sunset_h = calendar.sunset_s / HOUR_S;
    let mut frost = Vec::with_capacity(hours.len());
    let mut frozen = false;
    for weather in hours {
        let surface_c = surface_temperature(weather, sunrise_h, sunset_h);
        if frozen {
            frozen = surface_c <= 0.0;
        } else if weather.hour as Real <= sunrise_h
            && surface_c <= 0.0
            && weather.cloud <= MAX_FORMATION_CLOUD
            && weather.wind_mps < MAX_FORMATION_WIND_MPS
        {
            frozen = can_deposit(weather, surface_c);
        }
        frost.push(frozen);
    }
    if frost
        .get(calendar.first_hour as usize)
        .copied()
        .unwrap_or(false)
    {
        for h in calendar.first_hour + 1..=calendar::LAST_START_HOUR {
            if !frost.get(h as usize).copied().unwrap_or(false) {
                calendar::set_tee_time(calendar, h as Real * HOUR_S);
                break;
            }
        }
    }
    ctx.write("turf_frost", &frost);
    ctx.write("calendar", calendar);
}

fn surface_temperature(weather: &Hour, sunrise_h: Real, sunset_h: Real) -> Real {
    let clear = 1.0 - weather.cloud;
    let calm = (1.0 - weather.wind_mps / MAX_FORMATION_WIND_MPS).clamp(0.0, 1.0);
    let since_sunrise = weather.hour as Real - sunrise_h;
    let day_length = sunset_h - sunrise_h;
    let (morning, daylight) = if day_length > 0.0 {
        (
            (since_sunrise / MORNING_WARMUP_HOURS).clamp(0.0, 1.0),
            (since_sunrise / day_length).clamp(0.0, 1.0),
        )
    } else {
        (0.0, 0.0)
    };
    weather.temperature_c
        + clear
            * (MAX_SUN_WARMING_C * fm::sin(PI * daylight)
                - MAX_NIGHT_COOLING_C * calm * (1.0 - morning))
}

/// WMO Guide No. 8, chapter 4. The shared 6.112 hPa factor cancels. Humidity is relative to
/// saturation over water at air temperature. Deposition needs saturation over ice at turf
/// temperature.
fn can_deposit(weather: &Hour, surface_c: Real) -> bool {
    let air_c = weather.temperature_c;
    let vapour = weather.humidity * fm::exp(17.62 * air_c / (243.12 + air_c));
    vapour >= fm::exp(22.46 * surface_c / (272.62 + surface_c))
}
