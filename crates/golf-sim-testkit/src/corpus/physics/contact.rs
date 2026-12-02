use golf_sim_base::{
    Real, Surface, Vec2, Vec3, fm,
    trace::NoProbe,
    variant::{Components, Dict, FloatWidth, Variant},
};
use golf_sim_physics::{
    bounce, cup,
    roll::{self, Motion},
    samplers::GroundSample,
    sweep, tunables as t,
    values::{BallSpec, ObstacleHit, ObstacleKind},
};

use crate::corpus::{
    read::{self, Read},
    rules::choice,
};

fn vector(value: Vec3) -> Variant {
    Variant::Vector3(Components {
        values: [value.x, value.y, value.z],
        width: FloatWidth::Double,
    })
}

macro_rules! record {
    ($($key:ident: $value:expr),+ $(,)?) => {
        Variant::Dict(Dict::new(vec![$((stringify!($key).into(), ($value).into())),+]))
    };
}

fn ground(input: &Dict) -> Read<GroundSample> {
    read::at(input, "ground", |value| {
        let d = read::dict(value)?;
        let number = |key| read::real_at(d, key);
        Ok(GroundSample {
            surface: read::at(d, "surface", |code| choice(Surface::ALL, code))?,
            height_m: number("height_m")?,
            normal: read::vec3_at(d, "normal")?,
            firmness: number("firmness")?,
            moisture: number("moisture")?,
            green_speed_m: number("green_speed_m")?,
            grass_height_m: number("grass_height_m")?,
            grass_density: number("grass_density")?,
        })
    })
}

fn ball(input: &Dict) -> Read<BallSpec> {
    let ball = read::dict_at(input, "ball")?;
    let number = |key| read::real_at(ball, key).map_err(|error| error.within("ball"));
    Ok(BallSpec {
        mass_kg: number("mass_kg")?,
        radius_m: number("radius_m")?,
        inertia_factor: number("inertia_factor")?,
    })
}

fn air(input: &Dict) -> Read<roll::Air> {
    let air = read::dict_at(input, "air")?;
    let number = |key| read::real_at(air, key).map_err(|error| error.within("air"));
    Ok(roll::Air {
        density: number("density")?,
        viscosity: number("viscosity")?,
        half_area_per_mass: number("half_area_per_mass")?,
    })
}

fn hit_output(hit: ObstacleHit) -> Variant {
    record! {
        kind: hit.kind as i64,
        point: vector(hit.point),
        normal: vector(hit.normal),
        fraction: hit.fraction,
    }
}

const OBSTACLES: [ObstacleKind; 7] = [
    ObstacleKind::Trunk,
    ObstacleKind::Branch,
    ObstacleKind::Rock,
    ObstacleKind::Wall,
    ObstacleKind::BunkerFace,
    ObstacleKind::Flagstick,
    ObstacleKind::CupRim,
];

fn run_case(case: &Dict) -> Result<Variant, String> {
    let call = read::text_at(case, "call")?;
    let input = read::dict_at(case, "input")?;
    replay(call, input)
        .map_err(|error| error.within("input"))?
        .ok_or_else(|| format!("unknown contact call {call:?}"))
}

fn replay(call: &str, input: &Dict) -> Read<Option<Variant>> {
    let real = |key| read::real_at(input, key);
    let point = |key| read::vec3_at(input, key);
    let result = match call {
        "turf_bounce.pitch_depth" => {
            bounce::pitch_depth(real("normal_speed")?, &ground(input)?).into()
        }
        "turf_bounce.crater_angle" => bounce::crater_angle(
            real("speed")?,
            real("normal_speed")?,
            real("incidence_rad")?,
            &ground(input)?,
        )
        .into(),
        "turf_bounce.restitution" => {
            bounce::restitution(real("normal_speed")?, &ground(input)?).into()
        }
        "turf_bounce.impact" => {
            let hit = bounce::impact_with_slipping(
                point("velocity")?,
                point("spin")?,
                &ground(input)?,
                &ball(input)?,
                real("slipping")?,
                &mut NoProbe,
            );
            record! { velocity: vector(hit.velocity), spin: vector(hit.spin) }
        }
        "ground_roll.resistance" => roll::resistance(&ground(input)?, real("speed")?).into(),
        "ground_roll.air_drag" => roll::air_drag(
            point("velocity")?,
            point("spin")?,
            &air(input)?,
            &ball(input)?,
        )
        .into(),
        "ground_roll.gravity_along" => vector(roll::gravity_along(point("n")?)),
        "ground_roll.step" => {
            let mut state = read::at(input, "s", |state| {
                let state = read::dict(state)?;
                Ok(roll::State {
                    velocity: read::vec3_at(state, "velocity")?,
                    spin: read::vec3_at(state, "spin")?,
                    motion: read::at(state, "motion", |code| {
                        choice(&[Motion::Skid, Motion::Roll, Motion::Rest], code)
                    })?,
                })
            })?;
            roll::step(
                &mut state,
                &ground(input)?,
                &ball(input)?,
                &air(input)?,
                real("dt")?,
                &mut NoProbe,
            );
            record! { velocity: vector(state.velocity), spin: vector(state.spin), motion: state.motion as i64 }
        }
        "cup_contact.within" => {
            Variant::Bool(cup::within(point("p")?, point("cup")?, real("radius")?))
        }
        "cup_contact.rim_crossing" => {
            cup::rim_crossing(point("from")?, point("to")?, point("cup")?).into()
        }
        "cup_contact.crosses_rim_height" => cup::crosses_rim_height(
            point("from")?,
            point("to")?,
            point("cup")?,
            real("centre_height")?,
        )
        .into(),
        "cup_contact.rim_hit" => {
            cup::rim_hit(point("from")?, point("to")?, point("cup")?, real("radius")?)
                .map_or(Variant::Nil, hit_output)
        }
        "cup_contact.putt_capture_speed" => cup::putt_capture_speed(real("lateral")?).into(),
        "solid_sweep.cylinder" => sweep::cylinder(
            point("from")?,
            point("to")?,
            point("base")?,
            real("height")?,
            real("radius")?,
            real("ball_radius")?,
            read::at(input, "kind", |code| choice(&OBSTACLES, code))?,
        )
        .map_or(Variant::Nil, hit_output),
        _ => return Ok(None),
    };
    Ok(Some(result))
}

const SINGLE_PRECISION_STEP: Real = f32::EPSILON as Real;

fn exact_rim_crossing(from: Vec3, to: Vec3, center: Vec3) -> Real {
    let offset = Vec2::new(from.x - center.x, from.z - center.z);
    let delta = Vec2::new(to.x - from.x, to.z - from.z);
    let length = delta.length();
    let radius = t::CUP_RADIUS_M;
    if length == 0.0 {
        return Real::INFINITY;
    }
    if offset.length_squared() < radius * radius {
        return 0.0;
    }
    let direction = delta / length;
    let perpendicular = offset.cross(direction).abs();
    if perpendicular > radius {
        return Real::INFINITY;
    }
    let half_chord = fm::sqrt((radius - perpendicular) * (radius + perpendicular));
    let fraction = (-offset.dot(direction) - half_chord) / length;
    if (0.0..=1.0).contains(&fraction) {
        fraction
    } else {
        Real::INFINITY
    }
}

fn matches_rim_crossing(from: Vec3, to: Vec3, center: Vec3, computed: Real) -> bool {
    let exact = exact_rim_crossing(from, to, center);
    computed == exact || (computed - exact).abs() <= 1e-11
}

fn grazing_rim(from: Vec3, to: Vec3, cup: Vec3, fraction: Real) -> Option<(Real, Real, Real)> {
    let plan = |point: Vec3| Vec3::new(point.x, 0.0, point.z);
    let offset = plan(from) - plan(cup);
    let delta = plan(to) - plan(from);
    let length_squared = delta.length_squared();
    if !(0.0..=1.0).contains(&fraction) || length_squared == 0.0 {
        return None;
    }
    let nearest = -offset.dot(delta) / length_squared;
    if !(0.0..=1.0).contains(&nearest) {
        return None;
    }
    let gap = |t| (offset + delta * t).length() - t::CUP_RADIUS_M;
    // The quadratic starts with local vectors, rounded after translation. Its
    // dot products can move a near-zero discriminant to either side of zero.
    let bound =
        8.0 * SINGLE_PRECISION_STEP * offset.length().max(delta.length()).max(t::CUP_RADIUS_M);
    let nearest_gap = gap(nearest);
    let crossing_gap = gap(fraction);
    (nearest_gap.abs() <= bound && crossing_gap.abs() <= bound).then_some((
        nearest_gap,
        crossing_gap,
        bound,
    ))
}

pub(in crate::corpus) fn run(case: &Dict, drift_report: bool) -> Result<Variant, String> {
    let mut actual = run_case(case)?;
    let id = read::text_at(case, "id")?;
    let input = read::dict_at(case, "input")?;
    let expected = read::field(case, "output")?;
    let point = |key| read::vec3_at(input, key).map_err(|error| error.within("input"));
    match read::text_at(case, "call")? {
        "cup_contact.rim_crossing" => {
            let (Variant::Float(recorded), Variant::Float(computed)) = (expected, &actual) else {
                return Err("expected rim crossing fractions".into());
            };
            let recorded = recorded.value();
            let computed = computed.value();
            let (from, to, center) = (point("from")?, point("to")?, point("cup")?);
            if !matches_rim_crossing(from, to, center, computed) {
                return Err("core rim crossing differs from the first planar root".into());
            }
            let finite = match (recorded, computed) {
                (recorded, computed) if computed == Real::INFINITY => recorded,
                (recorded, computed) if recorded == Real::INFINITY => computed,
                _ => return Ok(actual),
            };
            if let Some((nearest, crossing, bound)) = grazing_rim(from, to, center, finite) {
                println!(
                    "case {id}: cup-edge threshold, nearest gap {nearest:+.3e} m, crossing gap {crossing:+.3e} m (bound {bound:.3e} m)"
                );
                if !drift_report {
                    actual = expected.clone();
                }
            }
        }
        "turf_bounce.impact" => {
            let Variant::Dict(output) = &mut actual else {
                return Err("expected turf contact output".into());
            };
            // Each outgoing vector is the incoming one plus the impulse's change, scaled by the
            // speed kept, so a small component can carry the rounding of the larger operands;
            // the scale is why the operand is the whole change, outgoing minus incoming.
            for (key, unit) in [("velocity", "m/s"), ("spin", "rad/s")] {
                let Some(Variant::Vector3(vector)) = output.get_mut(key) else {
                    return Err(format!("expected outgoing {key}"));
                };
                let incoming = point(key)?;
                let recorded = read::at(case, "output", |output| {
                    read::vec3_at(read::dict(output)?, key)
                })?;
                let [x, y, z] = vector.values;
                let outgoing = Vec3::new(x, y, z);
                let scale = |v: Vec3| v.x.abs().max(v.y.abs()).max(v.z.abs()).max(1.0);
                let operand = scale(incoming).max(scale(outgoing - incoming));
                for ((actual, expected), axis) in vector
                    .values
                    .iter_mut()
                    .zip([recorded.x, recorded.y, recorded.z])
                    .zip(["x", "y", "z"])
                {
                    let drift = (*actual - expected).abs();
                    let normal = 1e-6_f64
                        .max(1e-5 * actual.abs().max(expected.abs()))
                        .max(8.0 * SINGLE_PRECISION_STEP * scale(recorded));
                    let bound = 8.0 * SINGLE_PRECISION_STEP * operand;
                    if drift > normal && drift <= bound {
                        println!(
                            "case {id}: {key}.{axis} drift {drift:.3e} {unit} after adding the impulse (bound {bound:.3e} {unit})"
                        );
                        if !drift_report {
                            *actual = expected;
                        }
                    }
                }
            }
        }
        _ => {}
    }
    Ok(actual)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_near_tangent_hit_requires_the_first_root() {
        let r = t::CUP_RADIUS_M;
        let from = Vec3::new(-r, 0.0, r - 1e-9);
        let to = Vec3::new(r, 0.0, from.z);
        let first = cup::rim_crossing(from, to, Vec3::ZERO);
        assert!(matches_rim_crossing(from, to, Vec3::ZERO, first));
        assert!(!matches_rim_crossing(from, to, Vec3::ZERO, Real::INFINITY));
        assert!(!matches_rim_crossing(from, to, Vec3::ZERO, 1.0 - first));
    }

    #[test]
    fn a_rounded_tangent_can_disagree_about_a_rim_crossing() {
        let radius = t::CUP_RADIUS_M;
        let from = Vec3::new(-radius, 0.0, radius + 1e-9);
        let to = Vec3::new(radius, 0.0, from.z);
        assert_eq!(cup::rim_crossing(from, to, Vec3::ZERO), Real::INFINITY);
        assert!(grazing_rim(from, to, Vec3::ZERO, 0.5).is_some());

        let miss = Vec3::new(0.0, 0.0, 1e-4);
        assert!(grazing_rim(from + miss, to + miss, Vec3::ZERO, 0.5).is_none());
        assert!(grazing_rim(from, to, Vec3::ZERO, 0.2).is_none());
    }
}
