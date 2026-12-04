//! Pass 1, the date and the scheduled start time, before the weather is known.

use golf_sim_base::Real;

use crate::{
    engine::{
        context::Context,
        engine::Pass,
        support::{climate, dates},
    },
    layers::{Calendar, Scope, Season},
};

pub const ID: &str = "calendar";
/// A drawn date falls in this year, which is not a leap year. Nothing but the leap day depends
/// on it.
pub const DRAWN_YEAR: i64 = 2026;
/// The season of a course whose climate names none.
const DEFAULT_OPEN: &str = "04-01";
const DEFAULT_CLOSE: &str = "10-31";
/// How far past the tee time the round clock can run. The hourly states cover it.
pub const ROUND_SPAN_HOURS: i64 = 6;
const ROUND_SPAN_S: Real = ROUND_SPAN_HOURS as Real * 3600.0;
pub const LAST_START_HOUR: i64 = 24 - ROUND_SPAN_HOURS;
/// A drawn tee time is a slot this long, no earlier than first light plus the margin and the
/// floor, and no later than the ceiling or the last start that ends in daylight.
const TEE_SLOT_S: Real = 600.0;
const AFTER_SUNRISE_S: Real = 1800.0;
const EARLIEST_DRAWN_S: Real = 6.5 * 3600.0;
const LATEST_DRAWN_S: Real = 15.0 * 3600.0;
const DAYLIGHT_NEEDED_S: Real = 4.5 * 3600.0;
/// Days over which fall colour builds to its peak, and fades after it.
const COLOUR_BUILD_DAYS: Real = 21.0;
const COLOUR_FADE_DAYS: Real = 14.0;
const NOON_S: Real = 12.0 * 3600.0;

/// The pass's row: it runs once and writes the scheduled calendar. No check blames it.
pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Round,
        reads: Vec::new(),
        writes: vec!["scheduled_calendar".into()],
        run: Box::new(run),
        safe: None,
    }
}

pub fn run(ctx: &mut Context<'_, '_>) {
    let season = ctx.course.data().climate.season.as_ref();
    // Both draws are made whatever the request fixes, so fixing one never moves the other.
    let date_draw = ctx.stream.next_float();
    let tee_draw = ctx.stream.next_float();
    let mut c = Calendar {
        year: DRAWN_YEAR,
        month: 7,
        day: 15,
        day_of_year: 196,
        season: Season::Summer,
        fall_colour: 0.0,
        tee_time_s: 0.0,
        sunrise_s: 0.0,
        sunset_s: 0.0,
        first_hour: 0,
        last_hour: 0,
    };
    if ctx.request.has_date() {
        c.year = ctx.request.year;
        c.month = ctx.request.month;
        c.day = ctx.request.day;
        c.day_of_year = dates::day_of_year(c.year, c.month, c.day);
    } else {
        let day = |text: Option<&str>, fallback: &str| {
            dates::day_of_text(c.year, text.unwrap_or(fallback)).unwrap_or(-1)
        };
        let open = day(season.and_then(|s| s.open.as_deref()), DEFAULT_OPEN);
        let close = day(season.and_then(|s| s.close.as_deref()), DEFAULT_CLOSE);
        c.day_of_year = open + (date_draw * (close - open + 1) as Real) as i64;
        (c.month, c.day) = dates::month_and_day(c.year, c.day_of_year);
    }
    let latitude = climate::latitude_deg(ctx.course);
    c.season = dates::season(c.day_of_year, latitude);
    c.fall_colour = fall_colour(season.and_then(|s| s.fall_colour_peak.as_ref()), &c);
    let half_day = dates::half_day_s(c.day_of_year, latitude);
    c.sunrise_s = NOON_S - half_day;
    c.sunset_s = NOON_S + half_day;
    let tee_time_s = if ctx.request.tee_time_s >= 0.0 {
        ctx.request.tee_time_s
    } else {
        drawn_tee_time(&c, tee_draw)
    };
    set_tee_time(&mut c, tee_time_s);
    ctx.write("scheduled_calendar", &c);
}

/// Sets the start and the hours of the day the round clock can reach.
pub fn set_tee_time(c: &mut Calendar, time_s: Real) {
    c.tee_time_s = time_s;
    c.first_hour = (time_s / 3600.0) as i64;
    c.last_hour = (((time_s + ROUND_SPAN_S) / 3600.0).ceil() as i64).min(24);
}

fn drawn_tee_time(c: &Calendar, draw: Real) -> Real {
    let earliest =
        ((c.sunrise_s + AFTER_SUNRISE_S).max(EARLIEST_DRAWN_S) / TEE_SLOT_S).ceil() * TEE_SLOT_S;
    let latest =
        ((c.sunset_s - DAYLIGHT_NEEDED_S).min(LATEST_DRAWN_S) / TEE_SLOT_S).floor() * TEE_SLOT_S;
    let slots = (((latest - earliest) / TEE_SLOT_S) as i64 + 1).max(1);
    earliest + TEE_SLOT_S * (draw * slots as Real) as i64 as Real
}

fn fall_colour(peak: Option<&[String; 2]>, c: &Calendar) -> Real {
    let Some([from, to]) = peak else {
        return 0.0;
    };
    let (Some(from), Some(to)) = (
        dates::day_of_text(c.year, from),
        dates::day_of_text(c.year, to),
    ) else {
        return 0.0;
    };
    if c.day_of_year < from {
        return (1.0 - (from - c.day_of_year) as Real / COLOUR_BUILD_DAYS).clamp(0.0, 1.0);
    }
    (1.0 - (c.day_of_year - to) as Real / COLOUR_FADE_DAYS).clamp(0.0, 1.0)
}
