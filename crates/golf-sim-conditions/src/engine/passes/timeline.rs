//! Pass 4, the day timeline: the hourly weather and turf frost, the actual tee time, and the
//! gusts and lulls for every hour the round clock can reach.

use std::f64::consts::{PI, TAU};

use golf_sim_base::{
    Real, fm,
    num::{deg_to_rad, fposmod, lerp_angle, lerpf, rad_to_deg},
    seed::SeedStream,
    variant::single,
};
use golf_sim_course::course::Course;
use golf_sim_physics::facade::pressure_at_altitude;

use crate::{
    engine::{
        context::Context,
        engine::Pass,
        support::climate::{self, Normals},
    },
    layers::{Calendar, Doubles, Gusts, Hour, Pattern, Scope, Singles, WeatherPattern},
};

use super::{turf_frost, weather_pattern};

pub const ID: &str = "timeline";

/// What a pattern does to a normal day, as (a weak example, a strong one): the shift of the
/// day's high and low, of the humidity, and of the pressure in hectopascals, the wind as a share
/// of the normal wind, the gustiness, and the cloud. First guesses.
struct Shape {
    high_c: (Real, Real),
    low_c: (Real, Real),
    humidity: (Real, Real),
    hpa: (Real, Real),
    wind: (Real, Real),
    gust: (Real, Real),
    cloud: (Real, Real),
    wander: Real,
}

fn shape(kind: Pattern) -> Shape {
    match kind {
        Pattern::CalmHigh => Shape {
            high_c: (1.0, 2.0),
            low_c: (-0.5, -2.0),
            humidity: (-0.03, -0.08),
            hpa: (5.0, 14.0),
            wind: (0.65, 0.3),
            gust: (0.22, 0.12),
            cloud: (0.3, 0.05),
            wander: 0.2,
        },
        Pattern::Frontal => Shape {
            high_c: (1.0, 2.5),
            low_c: (1.0, 2.0),
            humidity: (0.04, 0.08),
            hpa: (-4.0, -12.0),
            wind: (1.2, 1.9),
            gust: (0.35, 0.55),
            cloud: (0.55, 0.75),
            wander: 0.06,
        },
        Pattern::SeaBreeze => Shape {
            high_c: (0.5, 1.5),
            low_c: (0.0, 0.0),
            humidity: (0.02, 0.06),
            hpa: (3.0, 6.0),
            wind: (0.5, 0.6),
            gust: (0.2, 0.28),
            cloud: (0.2, 0.15),
            wander: 0.1,
        },
        Pattern::HumidStorms => Shape {
            high_c: (2.0, 4.0),
            low_c: (2.0, 3.5),
            humidity: (0.08, 0.14),
            hpa: (-2.0, -5.0),
            wind: (0.6, 0.8),
            gust: (0.25, 0.35),
            cloud: (0.35, 0.5),
            wander: 0.12,
        },
        Pattern::ColdGusty => Shape {
            high_c: (-3.0, -7.0),
            low_c: (-2.0, -5.0),
            humidity: (-0.08, -0.14),
            hpa: (0.0, 4.0),
            wind: (1.5, 2.6),
            gust: (0.45, 0.7),
            cloud: (0.35, 0.6),
            wander: 0.06,
        },
    }
}

const WARMEST_HOUR: Real = 15.0;
/// One standard deviation of the day's own temperature shift.
const DAY_SD_C: Real = 1.5;
/// Humidity gained for each degree an hour is cooler than the day's mean.
const HUMIDITY_PER_C: Real = 0.022;
const RAINING_HUMIDITY: Real = 0.92;
/// The wind at night and at its afternoon peak, as shares of the day's wind.
const WIND_NIGHT: Real = 0.7;
const WIND_PEAK: Real = 1.25;
/// How much of one hour's departure of the wind from its mean carries to the next, and its size.
const WIND_CARRY: Real = 0.75;
const WIND_NOISE: Real = 0.08;
const MIN_RAIN_MM: Real = 0.5;
const MAX_RAIN_MM: Real = 60.0;
/// Precipitation in air at or below this is snow (the rain-snow line near the ground).
const SNOW_AT_C: Real = 0.5;
/// Ahead of a cold front in the middle latitudes the wind comes from the equatorward side, and
/// behind it from the poleward west. These are the northern bearings, and a southern course
/// mirrors them. Each front draws its own pair around them.
const FRONT_AHEAD_NORTHERN_RAD: Real = 3.577925;
const FRONT_BEHIND_NORTHERN_RAD: Real = 5.235988;
const FRONT_SECTOR_SD_RAD: Real = 0.15;
const FRONT_COOLING_C: (Real, Real) = (3.0, 8.0);
const FRONT_HPA_PER_HOUR: Real = 0.9;
const FRONT_HPA_RISE_CAP: Real = 8.0;
const FRONT_RAIN_HOURS: (Real, Real) = (1.5, 3.0);
const FRONT_WIND_BEHIND: Real = 1.25;
/// A storm that breaks on a storm day: its rain falls in the hour it breaks and the next.
const STORM_NEXT_HOUR: Real = 0.4;
const STORM_WIND: Real = 2.2;
const STORM_GUST: Real = 0.9;
const STORM_COOLING_C: Real = 4.0;
/// On a cold, gusty day with rain, a shower falls in this share of the daylight hours.
const SHOWER_HOURS: Real = 0.2;
const SHOWER_MM: (Real, Real) = (0.3, 1.8);
/// Behind a cold front the wind comes from the poleward west.
const COLD_FROM_NORTHERN_RAD: Real = 5.497787;
const COLD_FROM_SOUTHERN_RAD: Real = 3.926991;
const COLD_PULL: Real = 0.7;
/// A sea breeze blows from the sea at this share of the normal wind once it sets in.
const BREEZE_WIND: (Real, Real) = (1.2, 1.8);
/// Seconds between gusts on a calm day and on the gustiest, the length of one, the share that
/// are lulls and how deep a lull is against a gust, and how far a gust veers.
const GUST_GAP_CALM_S: Real = 55.0;
const GUST_GAP_GUSTY_S: Real = 16.0;
const GUSTIEST: Real = 0.7;
const GUST_LENGTH_S: (Real, Real) = (4.0, 14.0);
const LULL_SHARE: Real = 0.2;
const LULL_DEPTH: Real = 0.5;
const GUST_VEER_SD_RAD: Real = 0.14;
const HPA: Real = 100.0;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Round,
        reads: vec!["scheduled_calendar".into(), "pattern".into()],
        writes: vec![
            "timeline".into(),
            "turf_frost".into(),
            "calendar".into(),
            "gusts".into(),
        ],
        run: Box::new(run),
        safe: Some(Box::new(safe)),
    }
}

/// How readily each kind of day rains, and how heavily, against the others. Only their ratios
/// matter.
fn rains(kind: Pattern) -> Option<(Real, Real)> {
    match kind {
        Pattern::Frontal => Some((1.0, 1.0)),
        Pattern::HumidStorms => Some((0.7, 1.6)),
        Pattern::ColdGusty => Some((0.5, 0.3)),
        Pattern::CalmHigh | Pattern::SeaBreeze => None,
    }
}

pub fn run(ctx: &mut Context<'_, '_>) {
    if let Some(pattern) = ctx.read::<WeatherPattern>("pattern") {
        write(ctx, &pattern, true);
    }
}

/// A quiet, dry day on the climate's normals, with the same clock and the same hours.
pub fn safe(ctx: &mut Context<'_, '_>) {
    let quiet = WeatherPattern {
        kind: Pattern::CalmHigh,
        strength: 0.3,
        event_hour: -1.0,
    };
    write(ctx, &quiet, false);
}

fn write(ctx: &mut Context<'_, '_>, pattern: &WeatherPattern, lively: bool) {
    let Some(mut calendar) = ctx.read::<Calendar>("scheduled_calendar") else {
        return;
    };
    let course = ctx.course;
    let normals = climate::on(course, calendar.year, calendar.day_of_year);
    let shape = shape(pattern.kind);
    let strength = pattern.strength;
    let northern = climate::latitude_deg(course) >= 0.0;
    let s = &mut ctx.stream;
    // Every draw is made whatever the pattern, so one kind of day never shifts another's draws.
    let day_draw = s.next_gaussian();
    let wet_draw = s.next_float();
    let amount_draw = s.next_float();
    let ahead_draw = s.next_gaussian();
    let behind_draw = s.next_gaussian();
    let mut turns = [0.0; 25];
    let mut noises = [0.0; 25];
    let mut showers = [0.0; 25];
    let mut shower_sizes = [0.0; 25];
    for h in 0..25 {
        turns[h] = s.next_gaussian() * shape.wander;
        noises[h] = s.next_gaussian() * WIND_NOISE;
        showers[h] = s.next_float();
        shower_sizes[h] = s.next_range(SHOWER_MM.0, SHOWER_MM.1);
    }
    let of = |pair: (Real, Real)| lerpf(pair.0, pair.1, strength);
    let day_shift = if lively { day_draw * DAY_SD_C } else { 0.0 };
    let low = normals.low_c + of(shape.low_c) + day_shift;
    let high = (normals.high_c + of(shape.high_c) + day_shift).max(low + 2.0);
    let sunrise_h = calendar.sunrise_s / 3600.0;
    let sunset_h = calendar.sunset_s / 3600.0;
    let event = pattern.event_hour;
    let day = Daylight {
        sunrise_h,
        sunset_h,
    };
    let rain = rain(
        course,
        &calendar,
        &normals,
        pattern,
        lively,
        (wet_draw, amount_draw),
        (&showers, &shower_sizes),
        &day,
        of(FRONT_RAIN_HOURS),
    );
    let storm = pattern.kind == Pattern::HumidStorms && rain[25] > 0.0;
    let station = pressure_at_altitude(climate::altitude_m(course));
    let mut prevailing = normals.wind_from_rad;
    if pattern.kind == Pattern::ColdGusty {
        let cold = if northern {
            COLD_FROM_NORTHERN_RAD
        } else {
            COLD_FROM_SOUTHERN_RAD
        };
        prevailing = lerp_angle(prevailing, cold, COLD_PULL);
    }
    let front_ahead =
        hemisphere(FRONT_AHEAD_NORTHERN_RAD, northern) + ahead_draw * FRONT_SECTOR_SD_RAD;
    let front_behind =
        hemisphere(FRONT_BEHIND_NORTHERN_RAD, northern) + behind_draw * FRONT_SECTOR_SD_RAD;
    let sea_bearing_deg = course.data().climate.sea_bearing_deg;
    let mut wander = 0.0;
    let mut gain = 1.0;
    let mut hours = Vec::with_capacity(25);
    for h in 0..25_usize {
        let hf = h as Real;
        let sun = day.sun(hf);
        if lively {
            wander += turns[h];
            gain = 1.0 + (gain - 1.0) * WIND_CARRY + noises[h];
        }
        let mut temperature_c = lerpf(low, high, warmth(hf, sunrise_h));
        let mut cloud = of(shape.cloud)
            + if pattern.kind == Pattern::CalmHigh {
                0.1 * sun
            } else {
                0.0
            };
        let mut hpa = of(shape.hpa);
        let mut wind = normals.wind_mps * of(shape.wind) * lerpf(WIND_NIGHT, WIND_PEAK, sun) * gain;
        let mut from = prevailing + wander;
        let mut gustiness = of(shape.gust);
        match pattern.kind {
            Pattern::Frontal => {
                let behind = ((hf - event) / 2.0).clamp(0.0, 1.0);
                temperature_c -= of(FRONT_COOLING_C) * behind;
                from = lerp_angle(
                    front_ahead,
                    front_behind,
                    (hf - event + 0.5).clamp(0.0, 1.0),
                ) + wander;
                hpa += ((hf - event).abs() * FRONT_HPA_PER_HOUR).min(FRONT_HPA_RISE_CAP);
                cloud = lerpf(cloud, 1.0, (1.0 - (hf - event).abs() / 4.0).max(0.0));
                wind *= lerpf(1.0, FRONT_WIND_BEHIND, behind);
                gustiness += 0.1 * behind;
            }
            Pattern::HumidStorms => {
                let building = if hf <= event {
                    (1.0 - (event - hf) / 4.0).clamp(0.0, 1.0)
                } else {
                    (1.0 - (hf - event) / 3.0).max(0.3)
                };
                cloud = lerpf(cloud, if storm { 0.95 } else { 0.65 }, building);
                let breaks = event as i64;
                if storm && h as i64 >= breaks && h as i64 <= breaks + 1 {
                    wind *= STORM_WIND;
                    gustiness = STORM_GUST;
                    temperature_c -= STORM_COOLING_C;
                }
            }
            Pattern::SeaBreeze => {
                if hf >= event {
                    from = deg_to_rad(sea_bearing_deg.unwrap_or_else(|| rad_to_deg(prevailing)));
                    wind = normals.wind_mps * of(BREEZE_WIND) * lerpf(WIND_NIGHT, WIND_PEAK, sun);
                }
            }
            Pattern::CalmHigh | Pattern::ColdGusty => {}
        }
        // The same water falls as rain, or as snow in freezing air.
        let (rain_mm, snow_mm) = if temperature_c <= SNOW_AT_C {
            (0.0, rain[h])
        } else {
            (rain[h], 0.0)
        };
        let mut humidity = (normals.humidity
            + of(shape.humidity)
            + HUMIDITY_PER_C * (0.5 * (low + high) - temperature_c))
            .clamp(0.2, 1.0);
        if rain[h] > 0.0 {
            humidity = humidity.max(RAINING_HUMIDITY);
        }
        hours.push(Hour {
            hour: h as i64,
            temperature_c,
            humidity,
            pressure_pa: station * (1.0 + hpa * HPA / 101325.0),
            cloud: cloud.clamp(0.0, 1.0),
            rain_mm,
            snow_mm,
            wind_from_rad: fposmod(from, TAU),
            wind_mps: wind.max(0.0),
            gustiness,
        });
    }
    ctx.write("timeline", &hours);
    turf_frost::write(ctx, &mut calendar, &hours);
    let gusts = gusts(&calendar, &hours, &mut ctx.stream);
    ctx.write("gusts", &gusts);
}

/// The hours of daylight, for the sun's height in an hour.
struct Daylight {
    sunrise_h: Real,
    sunset_h: Real,
}

impl Daylight {
    /// The height of the sun in the hour that starts at `h`, as a share of noon. 0 in the dark.
    fn sun(&self, h: Real) -> Real {
        if h + 0.5 > self.sunrise_h && h + 0.5 < self.sunset_h {
            fm::sin(PI * (h + 0.5 - self.sunrise_h) / (self.sunset_h - self.sunrise_h)).max(0.0)
        } else {
            0.0
        }
    }
}

/// The precipitation of each hour of the day, 0 to 24, as millimetres of water, with the day's
/// total after them. Whether the day is wet, and how much falls, follow the month's normals: over
/// the kinds of day the climate brings, the share of wet days is its rain chance and the mean wet
/// day is its mean. The pattern then places the water in the day.
#[allow(clippy::too_many_arguments)]
fn rain(
    course: &Course,
    calendar: &Calendar,
    normals: &Normals,
    pattern: &WeatherPattern,
    lively: bool,
    (wet_draw, amount_draw): (Real, Real),
    (showers, shower_sizes): (&[Real; 25], &[Real; 25]),
    day: &Daylight,
    front_hours: Real,
) -> [Real; 26] {
    let mut out = [0.0; 26];
    let Some((readily, heavily)) = rains(pattern.kind).filter(|_| lively) else {
        return out;
    };
    // How often the climate's days rain before the scale, and how heavy its wet days are.
    let mut readiness = 0.0;
    let mut heaviness = 0.0;
    for (kind, chance) in weather_pattern::chances(course, calendar) {
        let (r, a) = rains(kind).unwrap_or((0.0, 0.0));
        readiness += chance * r;
        heaviness += chance * r * a;
    }
    if readiness <= 0.0 || wet_draw >= readily * normals.rain_chance / readiness {
        return out;
    }
    let mean_mm = normals.rain_mm * heavily * readiness / heaviness;
    let total = (-mean_mm * fm::log(1.0 - amount_draw)).clamp(MIN_RAIN_MM, MAX_RAIN_MM);
    let event = pattern.event_hour;
    let mut shares = [0.0; 25];
    let mut sum = 0.0;
    for h in 0..24_usize {
        let hf = h as Real;
        shares[h] = match pattern.kind {
            Pattern::Frontal => (1.0 - (hf + 0.5 - event).abs() / front_hours).max(0.0),
            Pattern::HumidStorms => {
                let breaks = event as i64;
                if h as i64 == breaks {
                    1.0
                } else if h as i64 == breaks + 1 {
                    STORM_NEXT_HOUR
                } else {
                    0.0
                }
            }
            Pattern::ColdGusty if day.sun(hf) > 0.0 && showers[h] < SHOWER_HOURS => shower_sizes[h],
            _ => 0.0,
        };
        sum += shares[h];
    }
    if sum <= 0.0 {
        // No hour drew a shower, so the day's one shower falls in the daylight hour that came
        // nearest.
        let mut nearest: Option<usize> = None;
        for h in 0..24_usize {
            if day.sun(h as Real) > 0.0 && nearest.is_none_or(|n| showers[h] < showers[n]) {
                nearest = Some(h);
            }
        }
        shares[nearest.unwrap_or(0)] = 1.0;
        sum = 1.0;
    }
    for h in 0..24 {
        out[h] = total * shares[h] / sum;
    }
    out[25] = total;
    out
}

/// A northern bearing as it is, or mirrored about the east-west line for a southern course.
fn hemisphere(northern_rad: Real, northern: bool) -> Real {
    if northern {
        northern_rad
    } else {
        PI - northern_rad
    }
}

fn gusts(calendar: &Calendar, hours: &[Hour], s: &mut SeedStream) -> Gusts {
    let mut start_s = Vec::new();
    let mut length_s = Vec::new();
    let mut strength = Vec::new();
    let mut veer_rad = Vec::new();
    let mut t = calendar.first_hour as Real * 3600.0;
    let end = calendar.last_hour as Real * 3600.0;
    loop {
        let hour = &hours[((t / 3600.0) as usize).min(24)];
        let busy = (hour.gustiness / GUSTIEST).clamp(0.0, 1.0);
        t += lerpf(GUST_GAP_CALM_S, GUST_GAP_GUSTY_S, busy) * -fm::log(1.0 - s.next_float());
        if t >= end {
            break;
        }
        let length = s.next_range(GUST_LENGTH_S.0, GUST_LENGTH_S.1);
        let size = hour.gustiness * s.next_range(0.4, 1.0);
        let lull = s.next_float() < LULL_SHARE;
        start_s.push(t);
        // The reference keeps all but the start in single-precision arrays.
        length_s.push(single(length));
        strength.push(single(if lull { -size * LULL_DEPTH } else { size }));
        veer_rad.push(single(s.next_gaussian() * GUST_VEER_SD_RAD));
        t += length * 0.5;
    }
    Gusts {
        start_s: Doubles(start_s),
        length_s: Singles(length_s),
        strength: Singles(strength),
        veer_rad: Singles(veer_rad),
    }
}

/// How warm an hour is between the day's low (0, at sunrise) and its high (1, in mid afternoon).
fn warmth(h: Real, sunrise_h: Real) -> Real {
    if h >= sunrise_h && h <= WARMEST_HOUR {
        return 0.5 - 0.5 * fm::cos(PI * (h - sunrise_h) / (WARMEST_HOUR - sunrise_h));
    }
    let since = if h > WARMEST_HOUR {
        h - WARMEST_HOUR
    } else {
        h + 24.0 - WARMEST_HOUR
    };
    0.5 + 0.5 * fm::cos(PI * since / (24.0 - WARMEST_HOUR + sunrise_h))
}
