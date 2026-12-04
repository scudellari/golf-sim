//! `world/round`: the world of a hole at a moment of an exported day.
//!
//! Each case names its day in `days/exported`, beside it, and a hole and a round clock. The day
//! is read with the day file reader and played on its course and analysis, and the world at that
//! moment is sampled again at the case's places and times: the moment's hours and numbers, its
//! pin, puddles and repair areas, the ground, the bunker sand and the settled lie at each spot,
//! and the round's air, clocked air, mean air and open air at each time and height. A case whose
//! course the check cannot open is refused, as other layers refuse a case on a missing course.

use std::{collections::BTreeMap, sync::Arc};

use golf_sim_base::{
    Seed, Vec3,
    trace::NoProbe,
    variant::{Array, Components, Dict, FloatWidth, Variant},
};
use golf_sim_conditions::{
    analysis::value::{CourseAnalysis, Stamps},
    day_file::{Exported, read_case},
    grounds::CourseGround,
    layers::{Field, Singles},
    moment::RoundDay,
    plan::RoundPlan,
    world::World,
};
use golf_sim_course::course::Course;
use golf_sim_physics::samplers::{AirSample, AirSampler, GroundSample, GroundSampler};

use super::{
    FixtureRun, Result,
    console::object,
    projection::{Projected, compared, id, rows},
    read,
    world::ball_snapshot,
};

type AnalysisKey = (String, String, String);

fn key_of(stamps: &Stamps) -> AnalysisKey {
    (
        stamps.course_revision.clone(),
        stamps.version.clone(),
        stamps.sim_version.clone(),
    )
}

/// What a case names: its day, the day's course and fingerprint, the hole and the clock.
struct Asked {
    day: String,
    course: (String, String),
    fingerprint: String,
    hole: i64,
    clock_s: f64,
}

fn asked(case: &Dict) -> Result<Asked> {
    let input = read::dict_at(case, "input").map_err(|e| e.within("input"))?;
    let day = read::dict_at(input, "day").map_err(|e| e.within("input.day"))?;
    let course = read::dict_at(day, "course").map_err(|e| e.within("input.day.course"))?;
    Ok(Asked {
        day: read::text_at(day, "id")?.into(),
        course: (
            read::text_at(course, "id")?.into(),
            read::text_at(course, "revision")?.into(),
        ),
        fingerprint: read::text_at(day, "fingerprint")?.into(),
        hole: read::integer_at(input, "hole")?,
        clock_s: read::real_at(input, "clock_s")?,
    })
}

pub(super) fn worlds(run: &mut FixtureRun, header: &Dict) -> Result<Vec<Projected>> {
    let days = run.companion("days/exported")?;
    let days = days
        .as_dict()
        .ok_or("days/exported: expected a fixture dictionary")?;
    let mut plans = BTreeMap::<String, RoundPlan>::new();
    let mut analyses = BTreeMap::<AnalysisKey, CourseAnalysis>::new();
    for case in rows(days) {
        // A day the reader refuses fails in days/exported's own check; here it is only absent.
        let Ok(read) = read_case(&Variant::Dict(case.clone()), id(case)) else {
            continue;
        };
        match read.value {
            Exported::Day(plan) => {
                plans.insert(read.id, *plan);
            }
            Exported::Analysis(analysis) => {
                analyses.insert(key_of(&analysis.stamps), *analysis);
            }
            Exported::Refused { .. } => {}
        }
    }
    let asked: Vec<_> = rows(header).map(asked).collect();
    let mut courses = BTreeMap::new();
    for asked in asked.iter().flatten() {
        let (course, revision) = &asked.course;
        if !courses.contains_key(&asked.course) {
            let opened = run.open_course(course, revision).ok();
            courses.insert(asked.course.clone(), opened);
        }
    }
    let grounds: BTreeMap<_, _> = courses
        .iter()
        .filter_map(|(key, course)| Some((key.clone(), course.as_ref()?)))
        .map(|(key, course): (_, &Arc<Course>)| (key, CourseGround::new(course, 0.5, 0.3, 0.0)))
        .collect();
    let mut played = BTreeMap::<String, std::result::Result<RoundDay<'_>, String>>::new();
    let mut out = Vec::new();
    for (case, asked) in rows(header).zip(asked) {
        let asked = match asked {
            Ok(asked) => asked,
            Err(error) => {
                out.push(Err(error));
                continue;
            }
        };
        let Some(ground) = grounds.get(&asked.course) else {
            let (course, revision) = &asked.course;
            out.push(match run.open_course(course, revision) {
                Err(outcome) => Ok((Variant::Nil, *outcome)),
                Ok(_) => Err(format!("course {course:?} opened only on a second try").into()),
            });
            continue;
        };
        let day = played.entry(asked.day.clone()).or_insert_with(|| {
            let plan = plans
                .get(&asked.day)
                .ok_or_else(|| format!("days/exported has no readable day {}", asked.day))?;
            let analysis = analyses
                .get(&key_of(&plan.identity().stamps))
                .ok_or_else(|| format!("days/exported has no analysis for {}", asked.day))?;
            RoundDay::new(plan, ground, analysis).map_err(|error| error.to_string())
        });
        out.push(match day {
            Ok(day) => world(case, &asked, day).map(compared),
            Err(error) => Err(error.clone().into()),
        });
    }
    Ok(out)
}

fn vector(point: Vec3) -> Variant {
    Variant::Vector3(Components {
        values: [point.x, point.y, point.z],
        width: FloatWidth::Double,
    })
}

fn list(values: impl IntoIterator<Item = Variant>) -> Variant {
    Variant::Array(Array::new(values.into_iter().collect()))
}

fn ground_snapshot(sample: GroundSample) -> Variant {
    object([
        ("surface", (sample.surface as i64).into()),
        ("height_m", sample.height_m.into()),
        ("normal", vector(sample.normal)),
        ("firmness", sample.firmness.into()),
        ("moisture", sample.moisture.into()),
        ("green_speed_m", sample.green_speed_m.into()),
        ("grass_height_m", sample.grass_height_m.into()),
        ("grass_density", sample.grass_density.into()),
    ])
}

fn air_snapshot(sample: AirSample) -> Variant {
    object([
        ("temperature_c", sample.temperature_c.into()),
        ("pressure_pa", sample.pressure_pa.into()),
        ("relative_humidity", sample.relative_humidity.into()),
        ("mean_wind_mps", vector(sample.mean_wind_mps)),
        ("gust_mps", vector(sample.gust_mps)),
        (
            "wind_reference_height_m",
            sample.wind_reference_height_m.into(),
        ),
        ("roughness_length_m", sample.roughness_length_m.into()),
    ])
}

fn world(case: &Dict, asked: &Asked, day: &RoundDay<'_>) -> Result<(Variant, Variant)> {
    if day.plan().fingerprint() != asked.fingerprint {
        return Err(format!(
            "{} holds fingerprint {}, the case names {}",
            asked.day,
            day.plan().fingerprint(),
            asked.fingerprint
        )
        .into());
    }
    let expected = read::field(case, "output")?.clone();
    let output = read::dict(&expected).map_err(|e| e.within("output"))?;
    let world = World::at(day, asked.hole, asked.clock_s, None);
    let moment = world.moment().ok_or("a round world has its moment")?;
    let bracket = moment.bracket();
    let singles = |values: Vec<f64>| Singles(values).write();
    let moment_snapshot = object([
        ("early_hour", bracket.early_hour.into()),
        ("late_hour", bracket.late_hour.into()),
        ("blend", bracket.blend.into()),
        ("last_hour", day.plan().round().calendar.last_hour.into()),
        ("green_speed_m", moment.green_speed_m().into()),
        ("pin", moment.pin().map_or(Variant::Nil, Field::write)),
        (
            "numbers",
            object([
                ("moisture", singles(moment.number(|hour| &hour.moisture))),
                ("firmness", singles(moment.number(|hour| &hour.firmness))),
                (
                    "green_speed",
                    singles(moment.number(|hour| &hour.green_speed)),
                ),
            ]),
        ),
        (
            "puddles",
            list(moment.puddles().into_iter().map(Field::write)),
        ),
        (
            "repair_areas",
            list(moment.repair_areas().into_iter().map(Field::write)),
        ),
    ]);
    let ground = world.ground();
    let spots = read::list_at(output, "ground", |spot| {
        let spot = read::dict(spot)?;
        let position = read::vec3_at(spot, "position")?;
        let seed = Seed(read::integer_at(spot, "seed")?);
        Ok(object([
            ("position", vector(position)),
            ("seed", seed.0.into()),
            (
                "sample",
                ground_snapshot(ground.sample_ground(position.x, position.z)),
            ),
            (
                "bunker",
                moment
                    .bunker_at(position)
                    .map_or(Variant::Nil, Field::write),
            ),
            (
                "lie",
                ball_snapshot(world.settle(position, seed, &mut NoProbe)),
            ),
        ]))
    })
    .map_err(|e| e.within("output"))?;
    let clocked = world.air_at_impact(0.0);
    let open = day.open_air();
    let air = day.air();
    let times = read::list_at(output, "air", |time| {
        let time = read::dict(time)?;
        let time_s = read::real_at(time, "time_s")?;
        let at = read::list_at(time, "at", |at| {
            let position = read::vec3_at(read::dict(at)?, "position")?;
            Ok(object([
                ("position", vector(position)),
                ("air", air_snapshot(air.sample_air(time_s, position))),
                (
                    "clocked",
                    air_snapshot(clocked.sample_air(time_s, position)),
                ),
                (
                    "mean",
                    air_snapshot(world.air_mean(position).sample_air(time_s, position)),
                ),
            ]))
        })?;
        let first = read::items_at(time, "at")?
            .first()
            .map(|at| read::vec3_at(read::dict(at)?, "position"))
            .transpose()?
            .unwrap_or(Vec3::ZERO);
        Ok(object([
            ("time_s", time_s.into()),
            ("open", air_snapshot(open.sample_air(time_s, first))),
            ("open_wind", vector(air.open_wind(time_s))),
            ("at", list(at)),
        ]))
    })
    .map_err(|e| e.within("output"))?;
    let actual = object([
        ("moment", moment_snapshot),
        ("ground", list(spots)),
        ("air", list(times)),
    ]);
    Ok((expected, actual))
}
