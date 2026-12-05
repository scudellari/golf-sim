use golf_sim_base::{
    Real, Vec2,
    digest::object,
    variant::{Dict, Variant, single, single_distance},
};
use golf_sim_rules::relief::{self, AbnormalCondition};

use super::{
    NO_POINT, condition_value, double, legal_course, outline_value, point_value,
    read::{self, Read},
    read_condition, read_kind, read_relief, relief_origin, replay,
};

fn run(call: &str, input: &Dict, sand: Option<&Course>) -> Read<Option<Variant>> {
    let area = || read::at(input, "self", read_relief);
    let condition = || read::at(input, "self", read_condition);
    let course = || {
        read::at(input, "legal", |legal| {
            legal_course(read::dict(legal)?, sand)
        })
    };
    let point = || read::vec3_at(input, "point");
    let plan = || read::vec2_at(input, "point");
    let radius = || read::real_at(input, "radius");
    let outline = |key| read::at(input, key, read::outline);
    let position = |value| object([("position", value)]);
    Ok(Some(match call {
        "relief_area.flat" => position(vector2(relief::flat(point()?))),
        "relief_area.back" => vector2(area()?.back()),
        "relief_area.on_line" => Variant::Bool(area()?.on_line()),
        "relief_area.penalty" => (area()?.penalty() as i64).into(),
        "relief_area.reach_m" => area()?.reach_m().into(),
        "relief_area.outline" => {
            let points = read::at(input, "points", read::index)?;
            position(outline_value(&area()?.outline(points)))
        }
        "relief_area.accepts_first" => {
            Variant::Bool(area()?.accepts_first(point()?, &course()?.legal()))
        }
        "relief_area.accepts_rest" => Variant::Bool(area()?.accepts_rest(
            point()?,
            read::vec3_at(input, "first")?,
            &course()?.legal(),
        )),
        "relief_area.allows" => Variant::Bool(area()?.allows(point()?, &course()?.legal())),
        "abnormal_condition.create" => condition_value(&AbnormalCondition::new(
            read::at(input, "label", read_kind)?,
            outline("polygon")?,
        )),
        "abnormal_condition.touches" => Variant::Bool(condition()?.touches(plan()?, radius()?)),
        "abnormal_condition.interferes" => {
            let end = read::vec2_at(input, "line_to")?;
            Variant::Bool(condition()?.interferes(
                plan()?,
                &outline("offsets")?,
                radius()?,
                (end.x.is_finite() && end.y.is_finite()).then_some(end),
            ))
        }
        "abnormal_condition.closest_edge" => {
            let closest = relief::closest_edge(plan()?, &outline("polygon")?)
                .unwrap_or(Vec2::new(Real::INFINITY, Real::INFINITY));
            position(vector2(closest))
        }
        "complete_relief.extent_limit" => relief::extent_limit(
            &outline("outline")?,
            read::vec2_at(input, "origin")?,
            read::vec2_at(input, "offset")?,
        )
        .into(),
        "complete_relief.nearest" => {
            let area = read::at(input, "area", read_relief)?;
            let spot = relief::nearest(relief_origin(input, &area)?, &area, &course()?.legal());
            position(point_value(spot.unwrap_or(NO_POINT)))
        }
        "rules.after_drop" | "rules.place" => return replay(call, input, sand),
        _ => return Ok(None),
    }))
}

fn vector2(point: Vec2) -> Variant {
    Variant::Vector2(double([point.x, point.y]))
}

use std::{collections::BTreeMap, sync::Arc};

use golf_sim_course::course::Course;

use super::ground::{CartPaths, FixtureWorld, replay_cart_path, replay_world};
use crate::corpus::{
    FixtureRun, Result,
    projection::{Pair, Projected, compared, id, rows},
    stroke,
};

pub(in crate::corpus) fn project(
    fixture: &mut FixtureRun,
    header: &Dict,
    drift: bool,
) -> Result<Vec<Projected>> {
    let mut paths = BTreeMap::<_, (Arc<Course>, CartPaths)>::new();
    let mut world_outputs = BTreeMap::new();
    let world_cases = rows(header)
        .enumerate()
        .filter(|(_, case)| call(case).starts_with("relief_ground."));
    let (drops, outlines): (Vec<_>, Vec<_>) =
        world_cases.partition(|(_, case)| call(case) == "relief_ground.drop_spots");
    for (index, case) in outlines.into_iter().chain(drops) {
        let pair = (|| -> Result<Pair> {
            super::super::case_fields::validate(super::super::Runner::RulesRelief, case)?;
            let course = fixture.require_course(case)?;
            let start = FixtureWorld::read(read::dict_at(case, "input")?, &course)
                .map_err(|error| format!("{}: input.{error}", id(case)))?;
            let (_, paths) = paths
                .entry((course.data().id.clone(), course.revision().to_owned()))
                .or_insert_with(|| (Arc::clone(&course), CartPaths::default()));
            replay_world(case, &start, &course, paths).map_err(Into::into)
        })();
        world_outputs.insert(index, pair);
    }

    let mut dependent = 0;
    let pairs = rows(header)
        .enumerate()
        .map(|(index, case)| {
            if let Some(pair) = world_outputs.remove(&index) {
                return pair;
            }

            super::super::case_fields::validate(super::super::Runner::RulesRelief, case)?;
            let output = read::field(case, "output")?;
            if matches!(call(case), "stroke.drop" | "stroke.place") {
                if uses_generated_stroke(case) {
                    return Ok((output.clone(), Variant::Nil));
                }
                super::super::precision::validate_case(super::super::Runner::StrokeFacade, case)?;
                let course = fixture.resolve_course(case)?;
                let actual = stroke::facade(case, course.as_deref(), drift)?;
                return Ok((
                    stroke_positions(output).map_err(|error| error.within("output"))?,
                    stroke_positions(&actual)?,
                ));
            }

            let input = read::dict_at(case, "input")?;
            let sand = fixture.resolve_course(case)?;
            let mut actual = run(call(case), input, sand.as_deref())
                .map_err(|error| error.within("input"))?
                .ok_or_else(|| format!("call: unexpected relief call {}", call(case)))?;
            let positional = matches!(
                call(case),
                "complete_relief.nearest"
                    | "abnormal_condition.closest_edge"
                    | "relief_area.outline"
                    | "relief_area.flat"
            );
            let mut expected = if positional {
                object([("position", output.clone())])
            } else {
                output.clone()
            };
            if call(case) == "complete_relief.extent_limit"
                && !drift
                && actual != expected
                && let Variant::Float(recorded) = &expected
                && recorded.value() == extent_at_reference_precision(input)?
            {
                // The reference's single precision, proved by replaying it (ADR 0025).
                actual = expected.clone();
            }
            if !drift && !super::integers_match(&expected, &actual) {
                return Err(format!("{}: integer output differs", id(case)).into());
            }
            let course = fixture.resolve_course(case)?;
            for (owner, paths) in paths.values().filter(|(owner, _)| {
                course
                    .as_ref()
                    .is_none_or(|course| Arc::ptr_eq(owner, course))
            }) {
                if let Some((reference, calculated)) =
                    replay_cart_path(case, &owner.legal(), paths)?
                {
                    dependent += 1;
                    let join_fields = |plain: Variant, extra: Variant| -> Read<Variant> {
                        Ok(if positional {
                            let position = |value: &Variant| {
                                read::at(read::dict(value)?, "position", |p| Ok(p.clone()))
                            };
                            object([(
                                "position",
                                super::array([position(&plain)?, position(&extra)?]),
                            )])
                        } else {
                            object([("recorded_outline", plain), ("computed_outline", extra)])
                        })
                    };
                    expected =
                        join_fields(expected, reference).map_err(|error| error.within("output"))?;
                    actual = join_fields(actual, calculated)?;
                    break;
                }
            }
            Ok((expected, actual))
        })
        .map(|pair| pair.map(compared))
        .collect();
    if dependent != 0 {
        println!("Compared {dependent} cases with computed cart-path outlines.");
    }
    Ok(pairs)
}

fn call(case: &Dict) -> &str {
    case.get("call")
        .and_then(Variant::as_str)
        .unwrap_or_default()
}

fn stroke_positions(output: &Variant) -> Read<Variant> {
    let (positions, fields): (Vec<_>, Vec<_>) = read::dict(output)?
        .entries()
        .iter()
        .cloned()
        .partition(|(key, _)| matches!(key.as_str(), Some("first" | "rest" | "spot")));
    Ok(Variant::Dict(Dict::new(
        [("position".into(), Variant::Dict(Dict::new(positions)))]
            .into_iter()
            .chain(fields)
            .collect(),
    )))
}

pub(in crate::corpus) fn uses_generated_stroke(case: &Dict) -> bool {
    matches!(call(case), "stroke.drop" | "stroke.place")
        && crate::corpus::child(case, "input")
            .and_then(|input| crate::corpus::child(input, "world"))
            .and_then(|world| world.get("kind"))
            .and_then(Variant::as_str)
            == Some("generated")
}

/// `complete_relief.extent_limit` as the reference computes it, on single-precision engine
/// vectors: each outline point moved by the offset, then its distance to the origin. Far from a
/// course's origin, the move alone rounds by up to half a single-precision step there.
fn extent_at_reference_precision(input: &Dict) -> Read<Real> {
    let outline = read::at(input, "outline", read::outline)?;
    let origin = read::vec2_at(input, "origin")?;
    let offset = read::vec2_at(input, "offset")?;
    Ok(outline
        .iter()
        .map(|point| {
            let moved = Vec2::new(single(point.x - offset.x), single(point.y - offset.y));
            single_distance(moved, origin)
        })
        .fold(0.0, Real::max))
}
