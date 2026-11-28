use golf_sim_base::{
    Real, Seed, Surface, Vec2, Vec3, corpus,
    digest::object,
    fm,
    trace::{NoProbe, Trace},
    variant::{Array, Components, Dict, FloatWidth, Variant},
};
use golf_sim_conditions::{
    grounds::{CourseGround, PracticeGround},
    lies::{BallLie, DivotLie, Sit},
    wear::{BallMark, Divot, DivotState, Wear, WearMark, WearMarkKind},
    world::{WindReadout, World},
};
use golf_sim_course::{course::Course, legal::StanceFootprint};
use golf_sim_physics::{
    plane::{ConstantAir, PlaneGround},
    samplers::{AirSample, GroundSample, GroundSampler},
    values::Zone,
};

use super::{
    read::{self, FieldError, Read},
    rules::choice,
};

macro_rules! record {
    ($($key:ident: $value:expr),+ $(,)?) => {
        object([$( (stringify!($key), ($value).into()) ),+])
    };
}

fn finite2(value: &Variant) -> Read<Vec2> {
    match value {
        Variant::Vector2(Components { values: [x, y], .. }) if x.is_finite() && y.is_finite() => {
            Ok(Vec2::new(*x, *y))
        }
        _ => Err(FieldError::new("", "expected a finite Vector2")),
    }
}

fn finite3(value: &Variant) -> Read<Vec3> {
    match read::vec3(value) {
        Ok(point) if point.is_finite() => Ok(point),
        _ => Err(FieldError::new("", "expected a finite Vector3")),
    }
}

fn vector(point: Vec3) -> Variant {
    Variant::Vector3(Components {
        values: [point.x, point.y, point.z],
        width: FloatWidth::Double,
    })
}

fn array(values: impl IntoIterator<Item = Variant>) -> Variant {
    Variant::Array(Array::new(values.into_iter().collect()))
}

fn surface(input: &Dict, name: &str) -> Read<Surface> {
    read::at(input, name, |code| choice(Surface::ALL, code))
}

fn ground_sample(value: &Variant) -> Read<GroundSample> {
    let input = read::dict(value)?;
    let number = |name| read::real_at(input, name);
    Ok(GroundSample {
        surface: surface(input, "surface")?,
        height_m: number("height_m")?,
        normal: read::at(input, "normal", finite3)?,
        firmness: number("firmness")?,
        moisture: number("moisture")?,
        green_speed_m: number("green_speed_m")?,
        grass_height_m: number("grass_height_m")?,
        grass_density: number("grass_density")?,
    })
}

fn plane(value: &Variant) -> Read<PlaneGround> {
    let input = read::dict(value)?;
    let mut ground = PlaneGround::new(
        read::at(input, "base", ground_sample)?,
        read::at(input, "origin", finite3)?,
    );
    let patches = read::list_at(input, "patches", |patch| {
        let patch = read::dict(patch)?;
        Ok((
            read::at(patch, "min", finite2)?,
            read::at(patch, "max", finite2)?,
            read::at(patch, "sample", ground_sample)?,
        ))
    })?;
    for (min, max, sample) in patches {
        ground.add_patch(min, max, sample);
    }
    let trunks = read::list_at(input, "trunks", |trunk| {
        let trunk = read::dict(trunk)?;
        Ok((
            read::at(trunk, "c", finite2)?,
            read::real_at(trunk, "r")?,
            read::real_at(trunk, "h")?,
        ))
    })?;
    for (centre, radius, height) in trunks {
        ground.add_trunk(centre, radius, height);
    }
    let canopies = read::list_at(input, "canopies", |canopy| {
        let canopy = read::dict(canopy)?;
        Ok((
            read::at(canopy, "c", finite3)?,
            read::real_at(canopy, "r")?,
            read::real_at(canopy, "d")?,
        ))
    })?;
    for (centre, radius, density) in canopies {
        ground.add_canopy(centre, radius, density);
    }
    if let Some(zones) = read::field(input, "zones")?.as_dict() {
        add_zones(&mut ground, zones).map_err(|error| error.within("zones"))?;
    }
    Ok(ground)
}

fn add_zones(ground: &mut PlaneGround, zones: &Dict) -> Read<()> {
    let kinds = [Zone::InPlay, Zone::PenaltyArea, Zone::OutOfBounds];
    ground.set_outside_zone(read::at(zones, "outside", |code| choice(&kinds, code))?);
    let Variant::PackedInt32Array(codes) = read::field(zones, "kinds")? else {
        return Err(FieldError::new("kinds", "expected packed integers"));
    };
    let polygons = read::items_at(zones, "polygons")?;
    for (index, (&kind, polygon)) in codes.iter().zip(polygons).enumerate() {
        let polygon_error = |message| FieldError::new(format!("polygons[{index}]"), message);
        let Variant::PackedVector2Array(polygon) = polygon else {
            return Err(polygon_error("expected a packed polygon"));
        };
        if !polygon
            .values
            .iter()
            .flatten()
            .all(|value| value.is_finite())
        {
            return Err(polygon_error("expected finite coordinates"));
        }
        let &[[x0, z0], lower_right, [x1, z1], upper_left] = polygon.values.as_slice() else {
            return Err(polygon_error("expected a rectangular zone"));
        };
        if lower_right != [x1, z0] || upper_left != [x0, z1] {
            return Err(polygon_error("expected a rectangular zone"));
        }
        let zone = usize::try_from(kind)
            .ok()
            .and_then(|code| kinds.get(code))
            .ok_or_else(|| {
                FieldError::new(
                    format!("kinds[{index}]"),
                    format!("unknown enum value {kind}"),
                )
            })?;
        ground.add_zone(Vec2::new(x0, z0), Vec2::new(x1, z1), *zone);
    }
    Ok(())
}

fn air_sample(value: &Variant) -> Read<AirSample> {
    let sample = read::dict(value)?;
    let number = |name| read::real_at(sample, name);
    Ok(AirSample {
        temperature_c: number("temperature_c")?,
        pressure_pa: number("pressure_pa")?,
        relative_humidity: number("relative_humidity")?,
        mean_wind_mps: read::at(sample, "mean_wind_mps", finite3)?,
        gust_mps: read::at(sample, "gust_mps", finite3)?,
        wind_reference_height_m: number("wind_reference_height_m")?,
        roughness_length_m: number("roughness_length_m")?,
    })
}

fn air(value: &Variant) -> Read<ConstantAir> {
    let input = read::dict(value)?;
    let mut air = ConstantAir::new(read::at(input, "air", air_sample)?);
    let gusts = read::list_at(input, "gusts", |gust| {
        let gust = read::dict(gust)?;
        Ok((
            read::real_at(gust, "start")?,
            read::real_at(gust, "end")?,
            read::at(gust, "gust", finite3)?,
        ))
    })?;
    for (start, end, gust) in gusts {
        air.add_gust(start, end, gust);
    }
    Ok(air)
}

pub(super) fn world<'a>(input: &Dict, course: Option<&'a Course>) -> Result<World<'a>, String> {
    world_with_ground(input, course, None)
}

/// Builds the world recorded at `input.world`, the path every caller records it at.
fn world_with_ground<'a>(
    input: &Dict,
    course: Option<&'a Course>,
    shared_ground: Option<&CourseGround<'a>>,
) -> Result<World<'a>, String> {
    super::precision::validate_world(input)?;
    Ok(read_world(input, course, shared_ground)
        .map_err(|error| error.within("world").within("input"))?)
}

fn read_world<'a>(
    input: &Dict,
    course: Option<&'a Course>,
    shared_ground: Option<&CourseGround<'a>>,
) -> Read<World<'a>> {
    let ground = read::dict_at(input, "ground")?;
    let air = read::at(input, "air", air)?;
    let cup = match input.get("cup") {
        Some(Variant::Vector3(cup)) if cup.values == [Real::INFINITY; 3] => None,
        _ => Some(read::at(input, "cup", finite3)?),
    };
    let clock = read::real_at(input, "clock_s")?;
    let in_ground = |error: FieldError| error.within("ground");
    Ok(match read::text_at(ground, "kind").map_err(in_ground)? {
        "course_ground" => {
            let course = course
                .ok_or_else(|| FieldError::new("ground.course", "missing course identity"))?;
            let number = |name| read::real_at(ground, name).map_err(in_ground);
            let firmness = number("firmness")?;
            let moisture = number("moisture")?;
            let green_speed = number("green_speed_m")?;
            let ground = shared_ground.map_or_else(
                || CourseGround::new(course, firmness, moisture, green_speed),
                |ground| ground.with_turf(firmness, moisture, green_speed),
            );
            World::on_course(ground, air, cup, clock)
        }
        "practice_ground" => {
            let practice = || -> Read<PracticeGround> {
                let mut practice = PracticeGround::new(read::at(ground, "plane", plane)?);
                let gradient = read::at(ground, "pad_gradient", finite2)?;
                practice.tilt_pad(
                    read::at(ground, "pad_centre", finite3)?,
                    Vec3::new(gradient.x, 0.0, gradient.y),
                    gradient.length(),
                    read::real_at(ground, "flat_radius_m")?,
                    read::real_at(ground, "blend_radius_m")?,
                );
                Ok(practice)
            };
            World::practice(
                practice().map_err(in_ground)?,
                air,
                practice_lie(input)?,
                cup,
                clock,
            )
        }
        "plane" => World::practice(
            plane(read::field(input, "ground")?).map_err(in_ground)?,
            air,
            practice_lie(input)?,
            cup,
            clock,
        ),
        kind => return Err(FieldError::new("ground", format!("unknown ground {kind}"))),
    })
}

fn practice_lie(input: &Dict) -> Read<Option<BallLie>> {
    match input.get("lie") {
        Some(Variant::Nil) => Ok(None),
        lie => ball_lie(lie).map(Some).map_err(|error| error.within("lie")),
    }
}

fn ball_lie(value: Option<&Variant>) -> Read<BallLie> {
    let input = value
        .and_then(Variant::as_dict)
        .ok_or_else(|| FieldError::new("", "expected a lie dictionary"))?;
    let real = |name| {
        let value = read::real_at(input, name)?;
        if value.is_finite() {
            Ok(value)
        } else {
            Err(FieldError::new(name, "expected a finite number"))
        }
    };
    Ok(BallLie {
        spot: read::at(input, "spot", finite3)?,
        surface: surface(input, "surface")?,
        sit: read::at(input, "sit", |code| {
            choice(&[Sit::Up, Sit::Normal, Sit::Down], code)
        })?,
        ball_height_m: real("ball_height_m")?,
        grass_height_m: real("grass_height_m")?,
        grass_density: real("grass_density")?,
        sand_firmness: real("sand_firmness")?,
        divot: read::at(input, "divot", |code| {
            choice(
                &[
                    DivotLie::None,
                    DivotLie::Fresh,
                    DivotLie::Old,
                    DivotLie::SandFilled,
                ],
                code,
            )
        })?,
    })
}

fn ball_snapshot(ball: BallLie) -> Variant {
    record! {
        spot: vector(ball.spot),
        surface: ball.surface as i64,
        sit: ball.sit as i64,
        ball_height_m: ball.ball_height_m,
        grass_height_m: ball.grass_height_m,
        grass_density: ball.grass_density,
        sand_firmness: ball.sand_firmness,
        divot: ball.divot as i64,
    }
}

fn divot(value: &Variant) -> Read<Divot> {
    let divot = read::dict(value)?;
    let number = |name| read::real_at(divot, name);
    Ok(Divot {
        hole: read::integer_at(divot, "hole")?,
        position: read::at(divot, "position", finite3)?,
        bearing_rad: number("bearing_rad")?,
        length_m: number("length_m")?,
        width_m: number("width_m")?,
        depth_m: number("depth_m")?,
        state: read::at(divot, "state", |code| {
            choice(
                &[DivotState::Fresh, DivotState::Old, DivotState::SandFilled],
                code,
            )
        })?,
        own: read::boolean_at(divot, "own")?,
    })
}

fn ball_mark(value: &Variant) -> Read<BallMark> {
    let mark = read::dict(value)?;
    Ok(BallMark {
        hole: read::integer_at(mark, "hole")?,
        position: read::at(mark, "position", finite3)?,
        depth_m: read::real_at(mark, "depth_m")?,
        own: read::boolean_at(mark, "own")?,
    })
}

fn wear(value: &Variant) -> Read<Wear> {
    let input = read::dict(value)?;
    Ok(Wear::new(
        read::list_at(input, "divots", divot)?,
        read::list_at(input, "ball_marks", ball_mark)?,
    ))
}

fn wear_mark(value: &Variant) -> Read<WearMark> {
    let mark = read::dict(value)?;
    Ok(WearMark {
        kind: read::at(mark, "kind", |code| {
            choice(&[WearMarkKind::Divot, WearMarkKind::PitchMark], code)
        })?,
        start: read::at(mark, "start", finite3)?,
        end: read::at(mark, "end", finite3)?,
        depth_m: read::real_at(mark, "depth_m")?,
        surface: surface(mark, "surface")?,
    })
}

fn divot_snapshot(divot: &Divot) -> Variant {
    record! {
        hole: divot.hole,
        position: vector(divot.position),
        bearing_rad: divot.bearing_rad,
        length_m: divot.length_m,
        width_m: divot.width_m,
        depth_m: divot.depth_m,
        state: divot.state as i64,
        own: Variant::Bool(divot.own),
    }
}

const SINGLE_STEP: Real = f32::EPSILON as Real;

fn round_vector(point: Vec3) -> Vec3 {
    Vec3::new(
        Real::from(point.x as f32),
        Real::from(point.y as f32),
        Real::from(point.z as f32),
    )
}

fn rounded_stance_point(ball: Vec3, aim: Vec3, offset: Vec2) -> Vec3 {
    let forward = round_vector(Vec3::new(aim.x, 0.0, aim.z).normalized());
    let right = forward.cross(Vec3::new(0.0, 1.0, 0.0));
    let first = round_vector(ball + round_vector(forward * offset.x));
    round_vector(first + round_vector(right * offset.y))
}

fn stance_height_error(course: &Course, ball: Vec3, aim: Vec3, offset: Vec2) -> Real {
    let rounded = rounded_stance_point(ball, aim, offset);
    let precise = StanceFootprint::to_world(offset, ball, aim);
    let split = |p: Vec3| course.ground_split_at(Vec2::new(p.x, p.z));
    let packed = split(rounded);
    let exact = split(precise).height();
    // The reference passes both the interpolation nodes and the split height
    // through packed vectors. The stencil's weights have L1 norm at most
    // 1.25 per axis. The offset carries the rounding of the weighted sums.
    let height_error =
        SINGLE_STEP * (1.25 * 1.25 * packed.datum_m.abs().max(1.0) + 8.0 * packed.offset_m.abs());
    (packed.height() - exact).abs() + height_error
}

fn slope_rounding_bound(height_error_m: Real, span_m: Real, angle: Real) -> Real {
    let grade = fm::tan(angle);
    let error = height_error_m / span_m.abs() + 4.0 * SINGLE_STEP * grade.abs();
    (fm::atan(grade + error) - angle).max(angle - fm::atan(grade - error))
}

fn exact_stance_slope(
    ball: Vec3,
    aim: Vec3,
    [a, b]: [Vec2; 2],
    span: Real,
    height_at: impl Fn(Vec2) -> Real,
) -> Real {
    if span.abs() <= 0.05 {
        return 0.0;
    }
    let forward = Vec2::new(aim.x, aim.z).normalized();
    let right = Vec2::new(-forward.y, forward.x);
    let [high, low] = [a, b].map(|offset| {
        height_at(Vec2::new(
            ball.x + forward.x * offset.x + right.x * offset.y,
            ball.z + forward.y * offset.x + right.y * offset.y,
        ))
    });
    fm::atan((high - low) / span)
}

fn matches_stance_slope(computed: Real, exact: Real) -> bool {
    (computed - exact).abs() <= 1e-11
}

fn compare_stance(
    case: &Dict,
    course: &Course,
    ball: Vec3,
    aim: Vec3,
    footprint: &StanceFootprint,
    output: &mut Variant,
    drift_report: bool,
) -> Result<(), String> {
    let expected = read::dict_at(case, "output")?;
    let Variant::Dict(actual) = output else {
        return Err("expected computed address lie dictionary".into());
    };
    let centre = footprint.centre_m();
    for (key, a, b, span) in [
        (
            "slope_along_rad",
            footprint.lead_foot_m,
            footprint.trail_foot_m,
            footprint.lead_foot_m.x - footprint.trail_foot_m.x,
        ),
        (
            "slope_across_rad",
            Vec2::new(centre.x, 0.0),
            centre,
            -centre.y,
        ),
    ] {
        let recorded = read::real_at(expected, key).map_err(|error| error.within("output"))?;
        let computed = read::real_at(actual, key)?;
        let exact = exact_stance_slope(ball, aim, [a, b], span, |point| {
            course.ground_split_at(point).height()
        });
        if !matches_stance_slope(computed, exact) {
            return Err(format!(
                "{key}: core {computed:.e} differs from sampled grade {exact:.e}"
            ));
        }
        let error = (recorded - computed).abs();
        if error <= 1e-6_f64.max(1e-5 * recorded.abs().max(computed.abs())) || span.abs() <= 0.05 {
            continue;
        }
        let heights =
            stance_height_error(course, ball, aim, a) + stance_height_error(course, ball, aim, b);
        let bound = slope_rounding_bound(heights, span, exact);
        let id = read::text_at(case, "id")?;
        println!(
            "case {id}: {key} drift {error:.3e} rad, stance placement and height rounding bound {bound:.3e} rad"
        );
        if !drift_report && error <= bound {
            let recorded = read::field(expected, key)?.clone();
            *actual
                .get_mut(key)
                .ok_or_else(|| format!("{key}: missing from the computed address lie"))? = recorded;
        }
    }
    Ok(())
}

fn wind_readout_snapshot(wind: WindReadout, records_treetop: bool) -> Variant {
    let mut fields = vec![
        ("mean_mps", vector(wind.mean_mps)),
        ("gust_mps", vector(wind.gust_mps)),
        ("ground_mps", vector(wind.ground_mps)),
        ("felt_mps", vector(wind.felt_mps)),
        ("under_trees", Variant::Bool(wind.under_trees)),
    ];
    if records_treetop {
        // Constant air returns the same mean wind at every height.
        fields.push(("treetop_mps", vector(wind.mean_mps)));
    }
    fields.extend([
        ("temperature_c", wind.temperature_c.into()),
        ("pressure_pa", wind.pressure_pa.into()),
        ("relative_humidity", wind.relative_humidity.into()),
    ]);
    object(fields)
}

pub(super) fn replay(
    case: &Dict,
    course: Option<&Course>,
    shared_ground: Option<&CourseGround<'_>>,
    drift_report: bool,
) -> Result<Variant, String> {
    let in_input = |error: FieldError| error.within("input");
    let input = read::dict_at(case, "input")?;
    let world_input = read::dict_at(input, "world").map_err(in_input)?;
    let world = world_with_ground(world_input, course, shared_ground)?;
    let spot = |name| read::at(input, name, finite3).map_err(in_input);
    let number = |name| read::real_at(input, name).map_err(in_input);
    Ok(match read::text_at(case, "call")? {
        "course_ground.sample_ground" | "practice_ground.sample_ground" => {
            let position = spot("position")?;
            let sample = world.ground().sample_ground(position.x, position.z);
            record! {
                surface: sample.surface as i64,
                height_m: sample.height_m,
                normal: vector(sample.normal),
                firmness: sample.firmness,
                moisture: sample.moisture,
                green_speed_m: sample.green_speed_m,
                grass_height_m: sample.grass_height_m,
                grass_density: sample.grass_density,
            }
        }
        "world.settle" => {
            let seed = Seed(read::integer_at(input, "seed_value").map_err(in_input)?);
            let spot = spot("spot")?;
            let without_trace = ball_snapshot(world.settle(spot, seed, &mut NoProbe));
            let traced = ball_snapshot(world.settle(spot, seed, &mut Trace::default()));
            if let Some(field) = corpus::first_difference(&without_trace, &traced) {
                return Err(format!("world.settle trace differs at {field}"));
            }
            without_trace
        }
        "world.address_lie" => {
            let footprint = read::at(input, "footprint", |footprint| {
                let footprint = read::dict(footprint)?;
                let offset = |name| read::at(footprint, name, finite2);
                Ok(StanceFootprint {
                    lead_foot_m: offset("lead_foot_m")?,
                    trail_foot_m: offset("trail_foot_m")?,
                    club_entry_m: offset("club_entry_m")?,
                })
            })
            .map_err(in_input)?;
            let ball = ball_lie(input.get("ball_lie"))
                .map_err(|error| in_input(error.within("ball_lie")))?;
            let aim = spot("aim")?;
            let address = world.address_lie(ball, &footprint, aim);
            let on_course = read::at(world_input, "ground", |ground| {
                read::text_at(read::dict(ground)?, "kind")
            })
            .map_err(|error| in_input(error.within("world")))?
                == "course_ground";
            let course = course.filter(|_| on_course);
            let mut fields = vec![
                ("ball", ball_snapshot(address.ball)),
                ("slope_along_rad", address.slope_along_rad.into()),
                ("slope_across_rad", address.slope_across_rad.into()),
                ("ball_slope_along_rad", address.ball_slope_along_rad.into()),
                (
                    "lead_foot_surface",
                    (address.lead_foot_surface as i64).into(),
                ),
                (
                    "trail_foot_surface",
                    (address.trail_foot_surface as i64).into(),
                ),
                (
                    "club_entry_surface",
                    (address.club_entry_surface as i64).into(),
                ),
            ];
            if case
                .get("output")
                .and_then(Variant::as_dict)
                .is_some_and(|expected| expected.get("ball_ground_name").is_some())
            {
                let name = course.and_then(|course| course.material_name_at(ball.spot));
                fields.push(("ball_ground_name", name.unwrap_or_default().into()));
            }
            let mut output = object(fields);
            if let Some(course) = course {
                compare_stance(
                    case,
                    course,
                    ball.spot,
                    aim,
                    &footprint,
                    &mut output,
                    drift_report,
                )?;
            }
            output
        }
        "world.wind_readout" => {
            let wind = world.wind_readout(spot("spot")?, number("gust_time_s")?);
            let records_treetop = read::dict_at(case, "output")?.get("treetop_mps").is_some();
            wind_readout_snapshot(wind, records_treetop)
        }
        "world.wind_at_heights" => {
            let Variant::PackedFloat32Array(heights) =
                read::field(input, "heights_m").map_err(in_input)?
            else {
                return Err("input.heights_m: expected packed heights".into());
            };
            let wind = world.wind_at_heights(spot("spot")?, number("gust_time_s")?, heights);
            Variant::PackedVector3Array(Components {
                values: wind.iter().map(|v| [v.x, v.y, v.z]).collect(),
                width: FloatWidth::Double,
            })
        }
        "wear.divot_at" => read::at(input, "wear", wear)
            .map_err(in_input)?
            .divot_at(spot("spot")?)
            .map_or(Variant::Nil, divot_snapshot),
        "wear.with_marks" => {
            let marks = read::list_at(input, "marks", wear_mark).map_err(in_input)?;
            let next = read::at(input, "wear", wear)
                .map_err(in_input)?
                .with_marks(&marks, read::integer_at(input, "hole").map_err(in_input)?);
            record! {
                divots: array(next.divots().iter().map(divot_snapshot)),
                ball_marks: array(next.ball_marks().iter().map(|mark| record! {
                    hole: mark.hole,
                    position: vector(mark.position),
                    depth_m: mark.depth_m,
                    own: Variant::Bool(mark.own),
                })),
            }
        }
        call => return Err(format!("call: unknown world call {call}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(value: &Variant) -> &Dict {
        read::dict(value).unwrap()
    }

    fn field<'a>(dict: &'a Dict, key: &str) -> &'a Variant {
        read::field(dict, key).unwrap()
    }

    #[test]
    fn a_nil_world_lie_rolls_a_sit_from_the_sampled_surface() {
        let world = object([("lie", Variant::Nil)]);
        let ground = PlaneGround::new(
            GroundSample {
                surface: Surface::Rough,
                ..GroundSample::default()
            },
            Vec3::ZERO,
        );
        let world = World::practice(
            ground,
            ConstantAir::new(AirSample::default()),
            practice_lie(dict(&world)).unwrap(),
            None,
            0.0,
        );
        let seed = Seed(80);
        let draw = golf_sim_base::seed::SeedStream::new(seed).next_float();
        let sit = if draw < 0.20 {
            Sit::Up
        } else if draw >= 0.65 {
            Sit::Down
        } else {
            Sit::Normal
        };
        assert_eq!(
            world.settle(Vec3::new(1.0, 2.0, 3.0), seed, &mut NoProbe),
            BallLie::on(Surface::Rough, sit, Vec3::new(1.0, 0.0, 3.0)),
        );
        for invalid in [object([]), object([("lie", Variant::Bool(false))])] {
            assert_eq!(
                practice_lie(dict(&invalid))
                    .unwrap_err()
                    .within("world")
                    .within("input")
                    .to_string(),
                "input.world.lie: expected a lie dictionary"
            );
        }
    }

    #[test]
    fn settle_rejects_invalid_fields_even_when_it_replaces_the_recorded_position() {
        let spot = Vec3::new(1.0, 2.0, 3.0);
        let lie = BallLie::on(Surface::Fairway, Sit::Normal, spot);
        let sample = GroundSample::default();
        let air = AirSample::default();
        let case = record! {
            call: "world.settle",
            input: record! {
                seed_value: 80,
                spot: vector(spot),
                world: record! {
                    cup: vector(Vec3::new(Real::INFINITY, Real::INFINITY, Real::INFINITY)),
                    clock_s: 0.0,
                    lie: ball_snapshot(lie),
                    ground: record! {
                        kind: "plane",
                        origin: vector(Vec3::ZERO),
                        base: record! {
                            surface: sample.surface as i64,
                            height_m: sample.height_m,
                            normal: vector(sample.normal),
                            firmness: sample.firmness,
                            moisture: sample.moisture,
                            green_speed_m: sample.green_speed_m,
                            grass_height_m: sample.grass_height_m,
                            grass_density: sample.grass_density,
                        },
                        patches: array([]),
                        trunks: array([]),
                        canopies: array([]),
                        zones: Variant::Nil,
                    },
                    air: record! {
                        kind: "constant_air",
                        gusts: array([]),
                        air: record! {
                            temperature_c: air.temperature_c,
                            pressure_pa: air.pressure_pa,
                            relative_humidity: air.relative_humidity,
                            mean_wind_mps: vector(air.mean_wind_mps),
                            gust_mps: vector(air.gust_mps),
                            wind_reference_height_m: air.wind_reference_height_m,
                            roughness_length_m: air.roughness_length_m,
                        },
                    },
                },
            },
        };
        let replay_case = |case: &Variant| replay(dict(case), None, None, false);
        assert_eq!(
            replay_case(&case).unwrap(),
            ball_snapshot(BallLie {
                spot: Vec3::new(spot.x, 0.0, spot.z),
                ..lie
            }),
        );
        let mut failures = Vec::new();
        for (path, bad) in [
            (
                "input.world.lie.spot",
                vector(Vec3::new(Real::INFINITY, spot.y, spot.z)),
            ),
            ("input.world.lie.surface", 99.into()),
            ("input.world.lie.sit", 99.into()),
            ("input.world.lie.ball_height_m", Real::INFINITY.into()),
            ("input.world.lie.grass_height_m", Real::NAN.into()),
            ("input.world.lie.grass_density", Real::NEG_INFINITY.into()),
            ("input.world.lie.sand_firmness", Real::NAN.into()),
            ("input.world.lie.divot", (-1).into()),
            (
                "input.world.cup",
                vector(Vec3::new(0.0, Real::INFINITY, 0.0)),
            ),
            (
                "input.spot",
                vector(Vec3::new(spot.x, Real::INFINITY, spot.z)),
            ),
        ] {
            let mut changed = case.clone();
            let mut field = &mut changed;
            for key in path.split('.') {
                let Variant::Dict(dict) = field else {
                    unreachable!();
                };
                field = dict.get_mut(key).unwrap();
            }
            *field = bad;
            match replay_case(&changed) {
                Err(error) if error.starts_with(path) => {}
                Err(error) => failures.push(format!("{path}: {error}")),
                Ok(_) => failures.push(format!("{path}: invalid value passed")),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn a_constant_world_reports_treetop_mean_when_the_fixture_records_it() {
        let mean = Vec3::new(2.0, 0.0, 1.0);
        let air = ConstantAir::new(AirSample {
            mean_wind_mps: mean,
            gust_mps: Vec3::new(1.0, 0.0, 0.0),
            ..AirSample::default()
        });
        let spot = Vec3::ZERO;
        let world = World::practice(
            PlaneGround::new(GroundSample::default(), spot),
            air,
            BallLie::on(Surface::Fairway, Sit::Normal, spot),
            None,
            0.0,
        );
        let wind = world.wind_readout(spot, 0.0);
        let modern = wind_readout_snapshot(wind, true);
        assert_eq!(dict(&modern).get("treetop_mps"), Some(&vector(mean)));
        assert_eq!(dict(&modern).entries()[5].0.as_str(), Some("treetop_mps"));
        let legacy = wind_readout_snapshot(wind, false);
        assert!(dict(&legacy).get("treetop_mps").is_none());
    }

    #[test]
    fn address_replays_the_material_display_name_at_the_ball() {
        use golf_sim_base::{container::Manifest, variant};
        use std::path::Path;

        let testdata = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        let dir = testdata.join("courses/test-course");
        let payload = Manifest::read(&dir).unwrap().read_payload(&dir).unwrap();
        let legacy = Course::parse(&payload).unwrap();
        let fixture =
            corpus::read_with_local(&testdata.join("world/constant/fixture.bin"), None).unwrap();
        let (mut case, index) = super::super::projection::rows(fixture.as_dict().unwrap())
            .filter(|case| field(case, "call").as_str() == Some("world.address_lie"))
            .find_map(|case| {
                let input = dict(field(case, "input"));
                let ground = dict(field(dict(field(input, "world")), "ground"));
                if field(ground, "kind").as_str() != Some("course_ground") {
                    return None;
                }
                let ball = ball_lie(input.get("ball_lie")).unwrap();
                let index = legacy.material_index_at(Vec2::new(ball.spot.x, ball.spot.z))?;
                Some((case.clone(), usize::from(index.0)))
            })
            .unwrap();
        let Variant::Dict(mut payload) = variant::decode(&payload).unwrap() else {
            unreachable!()
        };
        let Variant::Array(materials) = payload.get_mut("materials").unwrap() else {
            unreachable!()
        };
        let name = "Named turf";
        let mut material = dict(&materials.items[index]).entries().to_vec();
        material.push(("name".into(), name.into()));
        materials.items[index] = Variant::Dict(Dict::new(material));
        let course = Course::parse(&variant::encode(&Variant::Dict(payload)).unwrap()).unwrap();

        let field_name = "ball_ground_name";
        let output = replay(&case, Some(&course), None, false).unwrap();
        assert!(dict(&output).get(field_name).is_none());
        let mut expected = dict(field(&case, "output")).entries().to_vec();
        expected.push((field_name.into(), name.into()));
        *case.get_mut("output").unwrap() = Variant::Dict(Dict::new(expected));
        let output = replay(&case, Some(&course), None, false).unwrap();
        assert_eq!(
            dict(&output).get(field_name).and_then(Variant::as_str),
            Some(name)
        );
        let output = replay(&case, Some(&legacy), None, false).unwrap();
        assert_eq!(
            dict(&output).get(field_name).and_then(Variant::as_str),
            Some("")
        );
    }

    #[test]
    fn a_rounding_envelope_cannot_hide_an_incorrect_grade() {
        let exact = exact_stance_slope(
            Vec3::new(100.0, 12.0, 200.0),
            Vec3::new(1.0, 0.0, 0.0),
            [Vec2::new(0.4, 0.0), Vec2::new(-0.4, 0.0)],
            0.8,
            |p| 0.25 * p.x + 0.1 * p.y,
        );
        assert!(matches_stance_slope(fm::atan(0.25), exact));
        let biased = exact + 1e-5;
        assert!((biased - exact).abs() < slope_rounding_bound(1e-4, 0.8, exact));
        assert!(!matches_stance_slope(biased, exact));
    }

    #[test]
    fn stance_height_rounding_scales_with_position_and_span() {
        let ball = Vec3::new(2048.0, 0.0, 0.0);
        let aim = Vec3::new(1.0, 0.0, 0.0);
        let lead = Vec2::new(0.17, 0.0);
        let trail = Vec2::new(-0.17, 0.0);
        let height = |point: Vec3| (point.x - ball.x) * 0.1;
        let mut height_error = 0.0;
        let mut gap = 0.0;
        for (offset, sign) in [(lead, 1.0), (trail, -1.0)] {
            let exact = height(StanceFootprint::to_world(offset, ball, aim));
            let rounded = height(rounded_stance_point(ball, aim, offset));
            height_error += (exact - rounded).abs();
            gap += sign * rounded;
        }
        let span = lead.x - trail.x;
        let exact_angle = fm::atan(0.1);
        let drift = (fm::atan(gap / span) - exact_angle).abs();
        assert!(drift > 1e-6);
        let bound = slope_rounding_bound(height_error, span, exact_angle);
        assert!(drift <= bound);
        assert!(bound < 1e-4);
    }
}
