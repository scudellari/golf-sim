use golf_sim::{
    hole::relief_ground::{self, ReliefOutlines},
    setup::{HoleSetup, PlaySettings},
};
use golf_sim_base::{
    Real, Vec2, Vec3,
    digest::object,
    geometry::is_point_in_polygon,
    variant::{Dict, Variant},
};
use golf_sim_conditions::{grounds::CourseGround, world::World};
use golf_sim_course::{course::Course, legal::LegalMap};
use golf_sim_rules::relief::{
    self, AbnormalCondition, AbnormalKind, ReliefArea, ReliefOption, flat,
};

use super::{
    array, double, outline_value, point_value,
    read::{self, FieldError, Read},
    read_condition, read_relief,
};

pub(super) fn replay_world(
    case: &Dict,
    start: &FixtureWorld<'_>,
    course: &Course,
    paths: &mut CartPaths,
) -> Result<(Variant, Variant), String> {
    let input = read::dict_at(case, "input")?;
    let recorded = read::field(case, "output")?;
    let id = read::text_at(case, "id")?;
    Ok(match read::text_at(case, "call")? {
        "relief_ground.tee_outline" => (
            position(recorded.clone()),
            position(outline_value(relief_ground::tee_outline(
                &start.setup,
                course,
            ))),
        ),
        "relief_ground._cart_path_outlines" => {
            let query = read::vec2_at(input, "point").map_err(|error| error.within("input"))?;
            let mut expected =
                outlines(recorded, read::outline).map_err(|error| error.within("output"))?;
            let mut actual = relief_ground::cart_path_outlines(course, query);
            if expected.len() != actual.len() {
                return Err(format!("{id}: output: cart-path outline count differs"));
            }
            for (index, (expected, actual)) in expected.iter_mut().zip(&mut actual).enumerate() {
                paths.compare(id, index, query, expected, actual)?;
            }
            (
                outline_positions(expected.iter().map(Vec::as_slice)),
                outline_positions(actual.iter().map(Vec::as_slice)),
            )
        }
        "relief_ground.conditions" => {
            let query = read::vec3_at(input, "point").map_err(|error| error.within("input"))?;
            let mut expected =
                outlines(recorded, read_condition).map_err(|error| error.within("output"))?;
            let mut actual = relief_ground::conditions(course, query, start.marked());
            if expected.len() != actual.len() {
                return Err(format!("{id}: output: condition count differs"));
            }
            for (index, (expected, actual)) in expected.iter_mut().zip(&mut actual).enumerate() {
                if expected.kind != actual.kind {
                    return Err(format!("{id}: output[{index}].kind: condition differs"));
                }
                if expected.kind == AbnormalKind::ImmovableObstruction {
                    paths.compare(
                        id,
                        index,
                        flat(query),
                        &mut expected.outline,
                        &mut actual.outline,
                    )?;
                }
            }
            let positions = |conditions: &[AbnormalCondition]| {
                outline_positions(
                    conditions
                        .iter()
                        .map(|condition| condition.outline.as_slice()),
                )
            };
            (positions(&expected), positions(&actual))
        }
        "relief_ground.drop_spots" => {
            let mut area =
                read::at(input, "area", read_relief).map_err(|error| error.within("input"))?;
            if area.option == ReliefOption::ImmovableObstruction {
                paths.substitute_area(&mut area);
            }
            let spots = relief_ground::drop_spots(&area, &start.world, course);
            (position(recorded.clone()), position(spots_value(spots)))
        }
        call => return Err(format!("{id}: unexpected relief ground call {call}")),
    })
}

/// Replays a case that reads a cart path with the computed outline in place of the recorded one,
/// or returns `None` when the case reads no recorded cart path.
pub(super) fn replay_cart_path(
    case: &Dict,
    legal: &LegalMap<'_>,
    paths: &CartPaths,
) -> Result<Option<(Variant, Variant)>, String> {
    let input = read::dict_at(case, "input")?;
    let recorded = read::field(case, "output")?;
    let call = read::text_at(case, "call")?;
    let answer =
        cart_path_answer(call, input, legal, paths).map_err(|error| error.within("input"))?;
    Ok(answer.map(|answer| match answer {
        Answer::Flag(flag) => (recorded.clone(), Variant::Bool(flag)),
        Answer::Spot(spot) => (position(recorded.clone()), position(point_value(spot))),
    }))
}

enum Answer {
    Flag(bool),
    Spot(Vec3),
}

fn cart_path_answer(
    call: &str,
    input: &Dict,
    legal: &LegalMap<'_>,
    paths: &CartPaths,
) -> Read<Option<Answer>> {
    Ok(Some(match call {
        "abnormal_condition.touches" | "abnormal_condition.interferes" => {
            let mut condition = read::at(input, "self", read_condition)?;
            if !paths.substitute(&mut condition) {
                return Ok(None);
            }
            let point = read::vec2_at(input, "point")?;
            let radius = read::real_at(input, "radius")?;
            Answer::Flag(if call == "abnormal_condition.touches" {
                condition.touches(point, radius)
            } else {
                let end = read::vec2_at(input, "line_to")?;
                let end = (end.x.is_finite() && end.y.is_finite()).then_some(end);
                let offsets = read::at(input, "offsets", read::outline)?;
                condition.interferes(point, &offsets, radius, end)
            })
        }
        "complete_relief.nearest" => {
            let mut area = read::at(input, "area", read_relief)?;
            if !paths.substitute_area(&mut area) {
                return Ok(None);
            }
            let no_point = Vec3::new(Real::INFINITY, Real::INFINITY, Real::INFINITY);
            let nearest = relief::nearest(read::vec3_at(input, "origin")?, &area, legal);
            Answer::Spot(nearest.unwrap_or(no_point))
        }
        "relief_area.allows" | "relief_area.accepts_first" | "relief_area.accepts_rest" => {
            let mut area = read::at(input, "self", read_relief)?;
            if !paths.substitute_area(&mut area) {
                return Ok(None);
            }
            let point = read::vec3_at(input, "point")?;
            Answer::Flag(match call {
                "relief_area.allows" => area.allows(point, legal),
                "relief_area.accepts_first" => area.accepts_first(point, legal),
                _ => area.accepts_rest(point, read::vec3_at(input, "first")?, legal),
            })
        }
        _ => return Ok(None),
    }))
}

fn outlines<T>(recorded: &Variant, read: impl Fn(&Variant) -> Read<T>) -> Read<Vec<T>> {
    let items = read::items(recorded)?;
    (0..items.len())
        .map(|index| read::item(items, index, &read))
        .collect()
}

pub(super) struct FixtureWorld<'a> {
    setup: HoleSetup,
    world: World<'a>,
    puddles: Vec<Vec<Vec2>>,
    repairs: Vec<Vec<Vec2>>,
}

impl<'a> FixtureWorld<'a> {
    pub(super) fn read(input: &Dict, course: &'a Course) -> Result<Self, String> {
        let world = input
            .get("world")
            .and_then(Variant::as_dict)
            .ok_or("missing world descriptor")?;
        let identity = world
            .get("course")
            .and_then(Variant::as_dict)
            .ok_or("missing world course identity")?;
        let id = read::text_at(identity, "id").map_err(|error| error.within("world.course"))?;
        let revision =
            read::text_at(identity, "revision").map_err(|error| error.within("world.course"))?;
        if id != course.data().id || revision != course.revision() {
            return Err(format!("course {id} revision {revision} is unavailable"));
        }
        let recorded_setup = world
            .get("setup")
            .and_then(Variant::as_dict)
            .ok_or("missing hole setup")?;
        // The fixture stores the course identity alongside its setup.
        let mut fields = recorded_setup.entries().to_vec();
        if recorded_setup.get("course_id").is_none() {
            fields.push(("course_id".into(), id.into()));
        }
        let setup =
            HoleSetup::from_dict(&Dict::new(fields), revision.into(), PlaySettings::default())
                .map_err(|error| error.to_string())?;
        let world_field = |error: FieldError| error.within("world");
        let clock_s = read::real_at(world, "clock_s").map_err(world_field)?;
        let layers = |key| {
            read::at(world, key, |marks| {
                outlines(marks, |mark| {
                    read::at(read::dict(mark)?, "outline", read::outline)
                })
            })
            .map_err(world_field)
        };
        let (world, puddles, repairs) = match read::text_at(world, "kind").map_err(world_field)? {
            "standard" => (
                setup
                    .world(course, clock_s)
                    .ok_or("setup does not resolve a tee and cup on the recorded course")?,
                Vec::new(),
                Vec::new(),
            ),
            "generated" => {
                // Drop spots only sample height, which the generated ground takes from the course.
                let ground =
                    CourseGround::new(course, setup.firmness, setup.moisture, setup.green_speed_m);
                let cup = read::vec3_at(world, "cup").map_err(world_field)?;
                (
                    World::on_course(ground, setup.air(), Some(cup), clock_s),
                    layers("puddles")?,
                    layers("repair_areas")?,
                )
            }
            kind => return Err(format!("unknown world kind {kind:?}")),
        };
        Ok(Self {
            setup,
            world,
            puddles,
            repairs,
        })
    }

    fn marked(&self) -> ReliefOutlines<'_> {
        ReliefOutlines {
            temporary_water: &self.puddles,
            ground_under_repair: &self.repairs,
            ..ReliefOutlines::default()
        }
    }
}

#[derive(Default)]
pub(super) struct CartPaths {
    outlines: Vec<(Vec<Vec2>, Vec<Vec2>)>,
}

impl CartPaths {
    fn compare(
        &mut self,
        id: &str,
        index: usize,
        point: Vec2,
        expected: &mut [Vec2],
        actual: &mut [Vec2],
    ) -> Result<(), String> {
        if expected != actual {
            let delta = signed_area(actual).abs() - signed_area(expected).abs();
            println!(
                "{id} outline {}: cart-path vertices differ (area difference {delta:+.6} m²)",
                index + 1
            );
        }
        if is_point_in_polygon(point, expected) != is_point_in_polygon(point, actual) {
            return Err(format!("{id}: point in cart-path outline differs"));
        }
        if !self
            .outlines
            .iter()
            .any(|(recorded, _)| recorded == expected)
        {
            self.outlines.push((expected.to_vec(), actual.to_vec()));
        }
        canonicalize(expected);
        canonicalize(actual);
        Ok(())
    }

    fn substitute_area(&self, area: &mut ReliefArea) -> bool {
        area.condition
            .as_mut()
            .is_some_and(|condition| self.substitute(condition))
    }

    fn substitute(&self, condition: &mut AbnormalCondition) -> bool {
        if condition.kind != AbnormalKind::ImmovableObstruction {
            return false;
        }
        let Some((_, computed)) = self
            .outlines
            .iter()
            .find(|(recorded, _)| *recorded == condition.outline)
        else {
            return false;
        };
        condition.outline.clone_from(computed);
        true
    }
}

fn signed_area(polygon: &[Vec2]) -> Real {
    polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .map(|(&a, &b)| a.cross(b))
        .sum::<Real>()
        * 0.5
}

fn canonicalize(polygon: &mut [Vec2]) {
    if signed_area(polygon) < 0.0 {
        polygon.reverse();
    }
    if let Some((start, _)) = polygon
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)))
    {
        polygon.rotate_left(start);
    }
}

fn outline_positions<'a>(outlines: impl Iterator<Item = &'a [Vec2]>) -> Variant {
    position(array(outlines.map(outline_value)))
}

fn spots_value(points: Vec<Vec3>) -> Variant {
    Variant::PackedVector3Array(double(
        points
            .iter()
            .map(|point| [point.x, point.y, point.z])
            .collect(),
    ))
}

fn position(value: Variant) -> Variant {
    object([("position", value)])
}
