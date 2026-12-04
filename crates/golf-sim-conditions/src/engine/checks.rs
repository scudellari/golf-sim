//! The check table of conditions stage v1a: every rule a generated round must pass before play,
//! in three families, with the pass a failure is traced to. A check reads the finished layers and
//! writes nothing.

use std::collections::BTreeSet;

use golf_sim_base::{
    Real, Surface, Vec2, Vec3, fm,
    geometry::is_point_in_polygon,
    variant::{single, single_text},
};

use crate::{
    analysis::value::ZoneKind,
    layers::{
        Calendar, Day, Field, Gusts, Hour, Pin, Puddle, RepairArea, Scope, Setup, Singles,
        TeeMarker,
    },
    wear::{DivotState, Wear},
};

use super::{
    context::Layers,
    engine::{BlameOf, Check, Test},
    support::ground,
};

const PHYSICAL: &str = "physical consistency";
const COURSE_SENSE: &str = "course sense";
const PLAYABILITY: &str = "playability";

const EPSILON: Real = 1e-4;
/// The weather is unplayable when the wind anywhere on the course passes this at the 10 m
/// reference height, mean and gust together.
const UNPLAYABLE_GUST_MPS: Real = 22.0;
const HOUR_S: Real = 3600.0;
/// An hour holds dozens of gusts, and its strongest is nearly always at least this share of the
/// hour's gustiness. A day that passes the limit with such a gust is too windy by its pattern.
const USUAL_STRONGEST_GUST: Real = 0.9;
/// Ground at or above the first moisture is no firmer than the second value, and ground at or
/// below the third moisture is no softer than the fourth.
const SOAKED: Real = 0.65;
const SOAKED_FIRMEST: Real = 0.45;
const PARCHED: Real = 0.15;
const PARCHED_SOFTEST: Real = 0.5;
/// Grass grows no faster than this, and not at all in a week colder than the second value.
const FASTEST_GROWTH_M_PER_DAY: Real = 0.005;
const NO_GROWTH_BELOW_C: Real = 6.0;
/// Standing water needs soil of one of these drainage classes, on none of these surfaces.
const HOLDS_WATER: [&str; 3] = ["poor", "moderate", "good"];
const SHEDS_WATER: [Surface; 7] = [
    Surface::Green,
    Surface::Fringe,
    Surface::Tee,
    Surface::Bunker,
    Surface::Hardpan,
    Surface::CartPath,
    Surface::Water,
];
const NO_DIVOTS: [Surface; 2] = [Surface::Green, Surface::Fringe];
/// Today's tee divots lie within this distance of the middle of the day's markers.
const TODAYS_BAND_M: Real = 3.5;
/// No marked ground on a green within this distance of the pin.
const REPAIR_CLEAR_OF_PIN_M: Real = 10.0;
/// The most very hard pins in a round, as a share of its holes. A round may always have one.
const VERY_HARD: i64 = 3;
const VERY_HARD_SHARE: Real = 1.0 / 3.0;
/// A landing zone is closed off when water and marked ground cover more than this share of its
/// fairway, measured inside each shape on a grid of this spacing.
const MOST_COVERED: Real = 0.4;
const COVER_CELL_M: Real = 1.0;
const FAIRWAY: [Surface; 2] = [Surface::Fairway, Surface::FirstCut];
/// Rain today of at least this much makes today's weather the cause of a flood, not the week's.
const FLOODING_RAIN_MM: Real = 6.0;

type Rule = fn(&Layers<'_>, i64) -> String;

fn row(
    id: &str,
    family: &str,
    scope: Scope,
    blames: &str,
    test: Rule,
    blame_of: Option<Rule>,
) -> Check {
    Check {
        id: id.into(),
        family: family.into(),
        scope,
        blames: blames.into(),
        test: Box::new(test) as Test,
        blame_of: blame_of.map(|blame| Box::new(blame) as BlameOf),
    }
}

pub fn table() -> Vec<Check> {
    let (hourly, once) = (Scope::Hour, Scope::Round);
    vec![
        row(
            "wind_is_playable",
            PLAYABILITY,
            hourly,
            "timeline",
            wind_is_playable,
            Some(cause_of_wind),
        ),
        row(
            "no_snow_on_the_course",
            PLAYABILITY,
            hourly,
            "timeline",
            no_snow_on_the_course,
            None,
        ),
        row(
            "no_frost_at_the_first_tee",
            PLAYABILITY,
            once,
            "timeline",
            no_frost_at_the_first_tee,
            None,
        ),
        row(
            "firmness_agrees_with_moisture",
            PHYSICAL,
            hourly,
            "firmness",
            firmness_agrees_with_moisture,
            None,
        ),
        row(
            "green_speed_never_rises",
            PHYSICAL,
            hourly,
            "green_speed",
            green_speed_never_rises,
            None,
        ),
        row(
            "rough_agrees_with_weather",
            PHYSICAL,
            once,
            "rough",
            rough_agrees_with_weather,
            None,
        ),
        row(
            "no_puddle_on_fast_draining_ground",
            PHYSICAL,
            hourly,
            "temporary_water",
            no_puddle_on_fast_draining_ground,
            None,
        ),
        row(
            "puddles_lie_in_low_spots",
            COURSE_SENSE,
            hourly,
            "temporary_water",
            puddles_lie_in_low_spots,
            None,
        ),
        row(
            "no_divots_on_greens",
            COURSE_SENSE,
            once,
            "wear",
            no_divots_on_greens,
            None,
        ),
        row(
            "todays_tee_divots_lie_at_the_markers",
            COURSE_SENSE,
            once,
            "wear",
            todays_tee_divots_lie_at_the_markers,
            None,
        ),
        row(
            "no_repair_near_a_pin",
            COURSE_SENSE,
            hourly,
            "ground_under_repair",
            no_repair_near_a_pin,
            None,
        ),
        row(
            "pins_hold",
            PLAYABILITY,
            hourly,
            "maintenance",
            pins_hold,
            None,
        ),
        row(
            "few_very_hard_pins",
            PLAYABILITY,
            once,
            "pins_and_tees",
            few_very_hard_pins,
            None,
        ),
        row(
            "holes_can_be_completed",
            PLAYABILITY,
            hourly,
            "history",
            holes_can_be_completed,
            Some(cause_of_closure),
        ),
    ]
}

/// A round layer read into its type, or none when it is missing or malformed.
fn round_layer<T: Field>(r: &Layers<'_>, layer: &str) -> Option<T> {
    r.of_round(layer)
        .and_then(|value| T::read(value, layer).ok())
}

/// A round layer read into its type, or its empty value.
fn of_round<T: Field + Default>(r: &Layers<'_>, layer: &str) -> T {
    round_layer(r, layer).unwrap_or_default()
}

/// An hourly layer at `hour` read into its type, or its empty value.
fn at<T: Field + Default>(r: &Layers<'_>, layer: &str, hour: i64) -> T {
    r.at(layer, hour)
        .and_then(|value| T::read(value, layer).ok())
        .unwrap_or_default()
}

fn hour_of(hours: &[Hour], hour: i64) -> Option<&Hour> {
    usize::try_from(hour).ok().and_then(|h| hours.get(h))
}

/// A plan point as the earlier implementation prints a vector.
fn point_text(p: Vec2) -> String {
    format!("({}, {})", single_text(p.x), single_text(p.y))
}

/// The distance between two plan points in single precision, as the engine's vectors measure it.
fn single_distance(a: Vec2, b: Vec2) -> Real {
    let (x, z) = (single(a.x - b.x), single(a.y - b.y));
    single(fm::sqrt(single(single(x * x) + single(z * z))))
}

/// Bounds the wind the air sampler can give in the hour that starts at `hour`: the larger of the
/// mean winds at its two ends, at the most exposed place on the course, with the strongest gust
/// on the timeline in that hour. The last hour's gusts blow on past the plan, so the last hour is
/// held to them too.
fn wind_is_playable(r: &Layers<'_>, hour: i64) -> String {
    let Some(calendar) = r.calendar() else {
        return String::new();
    };
    let Some(gusts) = round_layer::<Gusts>(r, "gusts") else {
        return String::new();
    };
    let from = (if hour >= calendar.last_hour {
        hour - 1
    } else {
        hour
    }) as Real
        * HOUR_S;
    let start = gusts.start_s.0.partition_point(|s| *s < from);
    let mut strongest: Real = 0.0;
    for (start_s, strength) in gusts.start_s.0.iter().zip(&gusts.strength.0).skip(start) {
        if *start_s >= from + HOUR_S {
            break;
        }
        strongest = strongest.max(*strength);
    }
    let peak = most_wind(r, &calendar, hour, strongest);
    if peak > UNPLAYABLE_GUST_MPS {
        format!("the wind reaches {peak:.1} m/s where the course is most exposed")
    } else {
        String::new()
    }
}

/// Too much wind is traced to the day's timeline when its usual gusts would pass, and to the
/// weather pattern when the day is too windy with them.
fn cause_of_wind(r: &Layers<'_>, hour: i64) -> String {
    let hours: Vec<Hour> = of_round(r, "timeline");
    let (Some(calendar), Some(now)) = (r.calendar(), hour_of(&hours, hour)) else {
        return "timeline".into();
    };
    if most_wind(r, &calendar, hour, USUAL_STRONGEST_GUST * now.gustiness) > UNPLAYABLE_GUST_MPS {
        "weather_pattern".into()
    } else {
        "timeline".into()
    }
}

/// The most wind in the hour that starts at `hour`, at the most exposed place on the course, with
/// a gust of `gust` of the mean. The mean between two hours is at most the larger of the two.
fn most_wind(r: &Layers<'_>, calendar: &Calendar, hour: i64, gust: Real) -> Real {
    let hours: Vec<Hour> = of_round(r, "timeline");
    let wind = |h: i64| hour_of(&hours, h).map_or(0.0, |at| at.wind_mps);
    let mean = if hour >= calendar.last_hour {
        wind(hour)
    } else {
        wind(hour).max(wind(hour + 1))
    };
    let most = r.analysis.most_wind_share();
    mean * (most + gust * fm::sqrt(most))
}

/// Snow closes the course. None may fall from midnight to an hour the round clock can reach.
fn no_snow_on_the_course(r: &Layers<'_>, hour: i64) -> String {
    let hours: Vec<Hour> = of_round(r, "timeline");
    for h in 0..=hour {
        if let Some(at) = hour_of(&hours, h).filter(|at| at.snow_mm > 0.0) {
            return format!("{:.1} mm of snow fell at {h:02}:00", at.snow_mm);
        }
    }
    String::new()
}

fn no_frost_at_the_first_tee(r: &Layers<'_>, _hour: i64) -> String {
    let frost: Vec<bool> = of_round(r, "turf_frost");
    let first = r
        .calendar()
        .and_then(|c| usize::try_from(c.first_hour).ok());
    if first.and_then(|h| frost.get(h)).copied().unwrap_or(false) {
        "turf frost does not thaw in time for the round".into()
    } else {
        String::new()
    }
}

fn firmness_agrees_with_moisture(r: &Layers<'_>, hour: i64) -> String {
    let moisture: Singles = at(r, "moisture", hour);
    let firmness: Singles = at(r, "firmness", hour);
    let materials = &r.course.data().materials;
    for zone in 0..r.analysis.zone_count() {
        let Some(material) = usize::try_from(r.analysis.zone_material(zone))
            .ok()
            .and_then(|m| materials.get(m))
        else {
            continue;
        };
        if !ground::TURF.contains(&material.kind) {
            continue;
        }
        let index = zone as usize;
        let (Some(&wet), Some(&firm)) = (moisture.0.get(index), firmness.0.get(index)) else {
            continue;
        };
        let hole = r.analysis.zone_hole(zone).unwrap_or(-1);
        if wet >= SOAKED && firm > SOAKED_FIRMEST + EPSILON {
            return format!(
                "soaked {} on hole {hole} has firmness {firm:.2}",
                material.id
            );
        }
        if wet <= PARCHED && firm < PARCHED_SOFTEST - EPSILON {
            return format!(
                "parched {} on hole {hole} has firmness {firm:.2}",
                material.id
            );
        }
    }
    String::new()
}

fn green_speed_never_rises(r: &Layers<'_>, hour: i64) -> String {
    let Some(setup) = round_layer::<Setup>(r, "setup") else {
        return String::new();
    };
    let speeds: Singles = at(r, "green_speed", hour);
    let before: Singles = if hour > setup.greens_cut_hour {
        at(r, "green_speed", hour - 1)
    } else {
        Singles::default()
    };
    let holes = &r.course.data().holes;
    for (i, speed) in speeds.0.iter().enumerate() {
        let number = holes.get(i).map_or(-1, |hole| hole.number);
        if *speed > setup.green_speed_m + EPSILON {
            return format!(
                "green {number} runs at {speed:.2} m, faster than the {:.2} m the setup cuts for",
                setup.green_speed_m
            );
        }
        if let Some(earlier) = before
            .0
            .get(i)
            .filter(|earlier| *speed > **earlier + EPSILON)
        {
            return format!(
                "green {number} sped up from {earlier:.2} m to {speed:.2} m after the morning cut"
            );
        }
    }
    String::new()
}

fn rough_agrees_with_weather(r: &Layers<'_>, _hour: i64) -> String {
    let Some(setup) = round_layer::<Setup>(r, "setup") else {
        return String::new();
    };
    let heights: Singles = of_round(r, "rough");
    let days: Vec<Day> = of_round(r, "history");
    let mut warmth = 0.0;
    for day in &days {
        warmth += 0.5 * (day.low_c + day.high_c) / days.len() as Real;
    }
    let most = if warmth >= NO_GROWTH_BELOW_C {
        FASTEST_GROWTH_M_PER_DAY * setup.days_since_rough_mown as Real
    } else {
        0.0
    };
    let materials = &r.course.data().materials;
    for (m, height) in heights.0.iter().enumerate() {
        let Some(&mown) = setup.mown_m.0.get(m) else {
            continue;
        };
        if *height < 0.0 || mown < 0.0 {
            continue;
        }
        let grown = height - mown;
        if grown < -EPSILON || grown > most + EPSILON {
            let id = materials.get(m).map_or("", |material| material.id.as_str());
            return format!(
                "{id} stands {:.0} mm over its cut after {} days at {warmth:.0} degrees",
                grown * 1000.0,
                setup.days_since_rough_mown
            );
        }
    }
    String::new()
}

fn no_puddle_on_fast_draining_ground(r: &Layers<'_>, hour: i64) -> String {
    let puddles: Vec<Puddle> = at(r, "temporary_water", hour);
    for puddle in &puddles {
        for p in reach(puddle) {
            let material = r.course.material_at(Vec3::new(p.x, 0.0, p.y));
            let holds = material.is_some_and(|m| {
                !SHEDS_WATER.contains(&m.kind) && HOLDS_WATER.contains(&m.drainage.as_str())
            });
            if !holds {
                return format!(
                    "the puddle at {} reaches {} at {}",
                    point_text(puddle.centre),
                    material.map_or("no ground", |m| m.id.as_str()),
                    point_text(p)
                );
            }
        }
    }
    String::new()
}

fn puddles_lie_in_low_spots(r: &Layers<'_>, hour: i64) -> String {
    let puddles: Vec<Puddle> = at(r, "temporary_water", hour);
    for puddle in &puddles {
        let area = r.analysis.area_at(puddle.centre);
        for p in reach(puddle) {
            let low = area.is_some_and(|area| {
                let cell = single(area.depth_m.cell_m);
                (-1..=1).any(|dz: i32| {
                    (-1..=1).any(|dx: i32| {
                        let near = Vec2::new(
                            single(p.x + single(Real::from(dx) * cell)),
                            single(p.y + single(Real::from(dz) * cell)),
                        );
                        area.depth_m.nearest(near) > 0.0
                    })
                })
            });
            if !low {
                return format!(
                    "the puddle at {} reaches {}, which is not in a low spot",
                    point_text(puddle.centre),
                    point_text(p)
                );
            }
        }
    }
    String::new()
}

/// Where a puddle reaches: its named point, each corner of its outline, and the middle of each
/// side, formed in single precision as the earlier implementation's vectors are.
fn reach(puddle: &Puddle) -> Vec<Vec2> {
    let outline = &puddle.outline.0;
    let mut out = vec![puddle.centre];
    for (k, corner) in outline.iter().enumerate() {
        let next = outline[(k + 1) % outline.len()];
        let half = |a: Real, b: Real| single(a + single(single(b - a) * 0.5));
        out.push(*corner);
        out.push(Vec2::new(half(corner.x, next.x), half(corner.y, next.y)));
    }
    out
}

fn no_divots_on_greens(r: &Layers<'_>, _hour: i64) -> String {
    let Some(wear) = round_layer::<Wear>(r, "wear") else {
        return String::new();
    };
    for divot in wear.divots() {
        if r.course
            .material_at(divot.position)
            .is_some_and(|m| NO_DIVOTS.contains(&m.kind))
        {
            return format!("a divot lies on the green of hole {}", divot.hole);
        }
    }
    String::new()
}

fn todays_tee_divots_lie_at_the_markers(r: &Layers<'_>, _hour: i64) -> String {
    let Some(wear) = round_layer::<Wear>(r, "wear") else {
        return String::new();
    };
    let markers: Vec<TeeMarker> = of_round(r, "tees");
    for divot in wear.divots() {
        let on_tee = r
            .course
            .material_at(divot.position)
            .is_some_and(|m| m.kind == Surface::Tee);
        if divot.own || divot.state != DivotState::Fresh || !on_tee {
            continue;
        }
        let at = Vec2::new(divot.position.x, divot.position.z);
        let near = markers.iter().any(|marker| {
            marker.hole == divot.hole
                && single_distance(at, Vec2::new(marker.position.x, marker.position.z))
                    <= TODAYS_BAND_M
        });
        if !near {
            return format!(
                "a fresh divot lies on a tee of hole {} away from the day's markers",
                divot.hole
            );
        }
    }
    String::new()
}

fn no_repair_near_a_pin(r: &Layers<'_>, hour: i64) -> String {
    let areas: Vec<RepairArea> = at(r, "ground_under_repair", hour);
    let pins: Vec<Pin> = of_round(r, "pins");
    for area in &areas {
        for pin in pins.iter().filter(|pin| pin.hole == area.hole) {
            let cup = Vec2::new(pin.position.x, pin.position.z);
            let on_green = r
                .course
                .hole(pin.hole)
                .is_some_and(|hole| is_point_in_polygon(area.centre, &hole.green.outline));
            if is_point_in_polygon(cup, &area.outline.0)
                || (on_green && single_distance(cup, area.centre) < REPAIR_CLEAR_OF_PIN_M)
            {
                return format!("ground under repair lies by the pin of hole {}", pin.hole);
            }
        }
    }
    String::new()
}

fn pins_hold(r: &Layers<'_>, hour: i64) -> String {
    let speeds: Singles = at(r, "green_speed", hour);
    let pins: Vec<Pin> = of_round(r, "pins");
    for (pin, speed) in pins.iter().zip(&speeds.0) {
        if *speed > pin.holding_speed_m + EPSILON {
            return format!(
                "the pin of hole {} holds to {:.2} m, and its green runs at {speed:.2} m",
                pin.hole, pin.holding_speed_m
            );
        }
    }
    String::new()
}

fn few_very_hard_pins(r: &Layers<'_>, _hour: i64) -> String {
    let pins: Vec<Pin> = of_round(r, "pins");
    let hard = pins
        .iter()
        .filter(|pin| pin.difficulty >= VERY_HARD)
        .count();
    let most = ((pins.len() as Real * VERY_HARD_SHARE).ceil() as usize).max(1);
    if hard > most {
        format!("{hard} very hard pins, and a round has {most} at most")
    } else {
        String::new()
    }
}

fn holes_can_be_completed(r: &Layers<'_>, hour: i64) -> String {
    closure(r, hour, true)
}

/// A flood is traced to today's weather when it rained hard today, and to the week's otherwise.
/// Marked ground that closes a hole by itself is traced to the pass that marked it.
fn cause_of_closure(r: &Layers<'_>, hour: i64) -> String {
    if !closure(r, hour, false).is_empty() {
        return "ground_under_repair".into();
    }
    let hours: Vec<Hour> = of_round(r, "timeline");
    let mut today = 0.0;
    for h in 0..hour {
        today += hour_of(&hours, h).map_or(0.0, |at| at.rain_mm);
    }
    if today >= FLOODING_RAIN_MM {
        "timeline".into()
    } else {
        "history".into()
    }
}

/// What closes a hole at `hour`: water or marked ground over a pin, over a tee marker, or over
/// too much of a landing zone's fairway. Empty when every hole can be played. With `water` false
/// it counts the marked ground alone.
fn closure(r: &Layers<'_>, hour: i64, water: bool) -> String {
    let areas: Vec<RepairArea> = at(r, "ground_under_repair", hour);
    let puddles: Vec<Puddle> = if water {
        at(r, "temporary_water", hour)
    } else {
        Vec::new()
    };
    let shapes: Vec<(i64, &[Vec2])> = areas
        .iter()
        .map(|area| (area.hole, area.outline.0.as_slice()))
        .chain(
            puddles
                .iter()
                .map(|puddle| (puddle.hole, puddle.outline.0.as_slice())),
        )
        .collect();
    if shapes.is_empty() {
        return String::new();
    }
    let covered = |p: Vec2, hole: i64| {
        shapes
            .iter()
            .any(|(of, shape)| *of == hole && is_point_in_polygon(p, shape))
    };
    let pins: Vec<Pin> = of_round(r, "pins");
    for pin in &pins {
        if covered(Vec2::new(pin.position.x, pin.position.z), pin.hole) {
            return format!(
                "the pin of hole {} is under water or marked ground",
                pin.hole
            );
        }
    }
    let markers: Vec<TeeMarker> = of_round(r, "tees");
    for marker in &markers {
        if covered(Vec2::new(marker.position.x, marker.position.z), marker.hole) {
            return format!(
                "the {} tee of hole {} is under water or marked ground",
                marker.tee_id, marker.hole
            );
        }
    }
    for zone in &r.analysis.landing_zones {
        if !matches!(zone.kind, ZoneKind::Drive | ZoneKind::Layup)
            || !shapes.iter().any(|(hole, _)| *hole == zone.hole)
            || zone.fairway_m2 <= 0.0
        {
            continue;
        }
        // Each grid point is counted once, however many shapes lie over it.
        let mut lost: BTreeSet<(i64, i64)> = BTreeSet::new();
        for (_, shape) in shapes.iter().filter(|(hole, _)| *hole == zone.hole) {
            let Some(first) = shape.first() else {
                continue;
            };
            let (mut low, mut high) = (*first, *first);
            for corner in *shape {
                low = Vec2::new(low.x.min(corner.x), low.y.min(corner.y));
                high = Vec2::new(high.x.max(corner.x), high.y.max(corner.y));
            }
            let span = |from: Real, to: Real| {
                (fm::floor(from / COVER_CELL_M) as i64)..=(fm::ceil(to / COVER_CELL_M) as i64)
            };
            for z in span(low.y, high.y) {
                for x in span(low.x, high.x) {
                    let p = Vec2::new(x as Real * COVER_CELL_M, z as Real * COVER_CELL_M);
                    if lost.contains(&(x, z)) || !zone.reaches(p) || !is_point_in_polygon(p, shape)
                    {
                        continue;
                    }
                    if r.course
                        .material_at(Vec3::new(p.x, 0.0, p.y))
                        .is_some_and(|m| FAIRWAY.contains(&m.kind))
                    {
                        lost.insert((x, z));
                    }
                }
            }
        }
        let share = lost.len() as Real * COVER_CELL_M * COVER_CELL_M / zone.fairway_m2;
        if share > MOST_COVERED {
            return format!(
                "{:.0}% of the fairway in the {} tee's landing zone on hole {} is under water or marked ground",
                share * 100.0,
                zone.tee_id,
                zone.hole
            );
        }
    }
    String::new()
}
