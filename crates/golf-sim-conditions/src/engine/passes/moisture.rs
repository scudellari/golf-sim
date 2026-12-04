//! Pass 7, the moisture, in its v1a form: one value for each zone (a material on a hole's tile),
//! from rain, irrigation, drying and the soil's drainage class. The first hour carries a bucket
//! through the 7 days of history, a day at a time. Each later hour carries it through the hour
//! that just passed.

use std::f64::consts::PI;

use golf_sim_base::{
    Real, fm,
    num::{clampf, inverse_lerp, lerpf},
    variant::single,
};
use golf_sim_course::course::GroundMaterial;
use golf_sim_physics::facade::pressure_at_altitude;

use crate::{
    engine::{
        context::Context,
        engine::Pass,
        support::{climate, ground},
    },
    layers::{Calendar, Day, Hour, Scope, Setup, Singles},
};

pub const ID: &str = "moisture";
/// Millimetres of water that take the root zone from dry to saturated.
const SATURATION_MM: Real = 45.0;
const DRIEST: Real = 0.05;
/// Net radiation less the soil's heat flux at clear noon in midsummer, in MJ/m2 an hour, and the
/// share of it that full cloud takes away (FAO-56, equation 53, the hourly form).
const NOON_RADIATION_MJ: Real = 2.0;
const CLOUD_CUT: Real = 0.7;
/// The 2 m wind the equation takes, as a share of the 10 m wind (FAO-56 equation 47).
const WIND_AT_2M: Real = 0.748;
/// The equation's wind coefficient by day and by night.
const WIND_BY_DAY: Real = 0.24;
const WIND_BY_NIGHT: Real = 0.96;
/// Frozen ground gives up no water.
const NO_DRYING_AT_C: Real = 0.0;
/// Where a past day's drying is read: this far from its low to its high by day and by night, with
/// the night's air this much more humid and its wind this share of the day's.
const DAY_WARMTH: Real = 0.75;
const NIGHT_WARMTH: Real = 0.25;
const NIGHT_MORE_HUMID: Real = 0.15;
const NIGHT_WIND: Real = 0.7;
/// Dry ground gives up its water more slowly: at its driest it dries at this share of the rate.
const DRY_SOIL_SHARE: Real = 0.15;
/// The sprinklers stay off after this much rain in a day.
const NO_IRRIGATION_AFTER_MM: Real = 5.0;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Hour,
        reads: vec![
            "calendar".into(),
            "history".into(),
            "timeline".into(),
            "setup".into(),
        ],
        writes: vec!["moisture".into()],
        run: Box::new(run),
        safe: Some(Box::new(safe)),
    }
}

pub fn run(ctx: &mut Context<'_, '_>) {
    let (Some(setup), Some(calendar), Some(days)) = (
        ctx.read::<Setup>("setup"),
        ctx.read::<Calendar>("calendar"),
        ctx.read::<Vec<Day>>("history"),
    ) else {
        return;
    };
    let materials = &ctx.course.data().materials;
    let daylight_h = (calendar.sunset_s - calendar.sunrise_s) / 3600.0;
    let zones = 0..ctx.analysis.zone_count();
    if ctx.hour() == 0 {
        let station = pressure_at_altitude(climate::altitude_m(ctx.course));
        let dried: Vec<Real> = days
            .iter()
            .map(|day| day_drying_mm(day, daylight_h, station))
            .collect();
        let moisture = zones
            .map(|zone| {
                let m = ctx.analysis.zone_material(zone) as usize;
                let mut wet = ground::holds(&materials[m]);
                for k in 0..days.len() {
                    // The sprinklers run before dawn and answer the day before. The day before the
                    // first is taken to be like the first.
                    let before = k.saturating_sub(1);
                    let water = days[k].rain_mm
                        + irrigation_mm(&setup, m, days[before].rain_mm, dried[before]);
                    wet = advance(wet, water, dried[k], 24.0, &materials[m]);
                }
                single(wet)
            })
            .collect();
        ctx.write("moisture", &Singles(moisture));
        return;
    }
    let (Some(hours), Some(before)) = (
        ctx.read::<Vec<Hour>>("timeline"),
        ctx.previous::<Singles>("moisture"),
    ) else {
        return;
    };
    let past = &hours[(ctx.hour() - 1) as usize];
    let drying = drying_mm_per_h(
        past.temperature_c,
        past.humidity,
        past.pressure_pa,
        sun_height(ctx.hour() as Real - 0.5, &calendar),
        past.cloud,
        past.wind_mps,
    );
    // Last night's irrigation answers yesterday's weather.
    let Some(yesterday) = days.last() else {
        return;
    };
    let dried_yesterday = day_drying_mm(yesterday, daylight_h, past.pressure_pa);
    let watering = watering_share(ctx.hour(), &setup);
    let moisture = zones
        .map(|zone| {
            let m = ctx.analysis.zone_material(zone) as usize;
            let water = past.rain_mm
                + irrigation_mm(&setup, m, yesterday.rain_mm, dried_yesterday) * watering;
            single(advance(
                before.0[zone as usize],
                water,
                drying,
                1.0,
                &materials[m],
            ))
        })
        .collect();
    ctx.write("moisture", &Singles(moisture));
}

/// Every zone at what its soil holds: the ground a day after gentle rain.
pub fn safe(ctx: &mut Context<'_, '_>) {
    let materials = &ctx.course.data().materials;
    let moisture = (0..ctx.analysis.zone_count())
        .map(|zone| {
            single(ground::holds(
                &materials[ctx.analysis.zone_material(zone) as usize],
            ))
        })
        .collect();
    ctx.write("moisture", &Singles(moisture));
}

/// The moisture after `hours` in which `water_mm` fell and `drying_mm` could dry.
pub fn advance(
    moisture: Real,
    water_mm: Real,
    drying_mm: Real,
    hours: Real,
    material: &GroundMaterial,
) -> Real {
    let holds = ground::holds(material);
    let free = clampf(inverse_lerp(DRIEST, holds, moisture), DRY_SOIL_SHARE, 1.0);
    // Water the soil has no room for runs off at once. What it holds above its capacity drains.
    let mut m = (moisture + (water_mm - drying_mm * free) / SATURATION_MM).min(1.0);
    if m > holds {
        m = holds + (m - holds) * fm::pow(0.5, hours / ground::half_life_h(material));
    }
    clampf(m, DRIEST, 1.0)
}

/// Millimetres a past day could dry at station pressure `pressure_pa`.
fn day_drying_mm(day: &Day, daylight_h: Real, pressure_pa: Real) -> Real {
    let by_day = lerpf(day.low_c, day.high_c, DAY_WARMTH);
    let by_night = lerpf(day.low_c, day.high_c, NIGHT_WARMTH);
    // A day's sun is a half sine over the daylight, which averages 2 / PI of its noon height.
    drying_mm_per_h(
        by_day,
        day.humidity,
        pressure_pa,
        2.0 / PI,
        1.0 - day.sun,
        day.wind_mps,
    ) * daylight_h
        + drying_mm_per_h(
            by_night,
            (day.humidity + NIGHT_MORE_HUMID).min(1.0),
            pressure_pa,
            0.0,
            0.0,
            day.wind_mps * NIGHT_WIND,
        ) * (24.0 - daylight_h)
}

/// The water one night's irrigation gives a material after a day with `rain_mm` of rain that
/// could dry `dried_mm`: a share of what the day dried, up to the zone's most, and none after rain.
fn irrigation_mm(setup: &Setup, material: usize, rain_mm: Real, dried_mm: Real) -> Real {
    if rain_mm >= NO_IRRIGATION_AFTER_MM {
        return 0.0;
    }
    let most = setup.irrigation_mm.0.get(material).copied().unwrap_or(0.0);
    most.min(setup.irrigation_replaces * dried_mm)
}

/// Millimetres of water an hour dries from turf: FAO-56 equation 53. `humidity` is relative, 0 to
/// 1. `sun` is the sun's height as a share of noon, 0 in the dark. `wind_mps` is the 10 m wind.
pub fn drying_mm_per_h(
    temperature_c: Real,
    humidity: Real,
    pressure_pa: Real,
    sun: Real,
    cloud: Real,
    wind_mps: Real,
) -> Real {
    if temperature_c <= NO_DRYING_AT_C {
        return 0.0;
    }
    // Saturation vapour pressure in kPa, its slope in kPa a degree, and the psychrometric constant.
    let saturation = 0.6108 * fm::exp(17.27 * temperature_c / (temperature_c + 237.3));
    let slope = 4098.0 * saturation / fm::pow(temperature_c + 237.3, 2.0);
    let psychrometric = 0.000665 * pressure_pa / 1000.0;
    let wind = WIND_AT_2M * wind_mps;
    let radiation = NOON_RADIATION_MJ * sun * (1.0 - CLOUD_CUT * cloud);
    let deficit = saturation * (1.0 - clampf(humidity, 0.0, 1.0));
    let coefficient = if sun > 0.0 {
        WIND_BY_DAY
    } else {
        WIND_BY_NIGHT
    };
    (0.408 * slope * radiation + psychrometric * 37.0 / (temperature_c + 273.0) * wind * deficit)
        / (slope + psychrometric * (1.0 + coefficient * wind))
}

/// The height of the sun at an hour of the day, as a share of noon. 0 in the dark.
pub fn sun_height(hour: Real, calendar: &Calendar) -> Real {
    let sunrise_h = calendar.sunrise_s / 3600.0;
    let sunset_h = calendar.sunset_s / 3600.0;
    if hour > sunrise_h && hour < sunset_h {
        fm::sin(PI * (hour - sunrise_h) / (sunset_h - sunrise_h))
    } else {
        0.0
    }
}

/// The share of a night's irrigation that falls in the hour that ends at `hour`.
fn watering_share(hour: i64, setup: &Setup) -> Real {
    let window = setup.irrigation_end_s - setup.irrigation_start_s;
    if window <= 0.0 {
        return 0.0;
    }
    let overlap = (hour as Real * 3600.0).min(setup.irrigation_end_s)
        - ((hour - 1) as Real * 3600.0).max(setup.irrigation_start_s);
    overlap.max(0.0) / window
}
