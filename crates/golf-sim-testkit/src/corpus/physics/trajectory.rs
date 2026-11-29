//! Comparison bounds at selected integration events.

use golf_sim_base::{
    Real, Vec3, fm,
    variant::{Dict, Variant},
};
use golf_sim_physics::{
    air::Atmosphere,
    flight,
    samplers::{AirSampler, GroundSampler},
    tunables as t,
    values::{BallSpec, EventKind},
};

use crate::corpus::read::{self, FieldError, Read};

const STEP: Real = f32::EPSILON as Real;

/// A recorded or computed shot snapshot, named by the root of its failure paths.
#[derive(Clone, Copy)]
struct Shot<'a> {
    name: &'static str,
    fields: &'a Dict,
}

/// One event of a shot, named by its path from the case.
struct Event<'a> {
    path: String,
    fields: &'a Dict,
}

impl<'a> Shot<'a> {
    fn events(self, key: &str) -> Read<Vec<Event<'a>>> {
        let items = read::items_at(self.fields, key).map_err(|error| error.within(self.name))?;
        items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let path = format!("{}.{key}[{index}]", self.name);
                let fields = read::dict(item).map_err(|error| error.within(&path))?;
                Ok(Event { path, fields })
            })
            .collect()
    }
}

impl Event<'_> {
    fn time(&self) -> Read<Real> {
        read::real_at(self.fields, "time_s").map_err(|error| error.within(&self.path))
    }

    fn kind(&self) -> Read<i64> {
        read::integer_at(self.fields, "kind").map_err(|error| error.within(&self.path))
    }

    fn vector(&self, key: &str) -> Read<Vec3> {
        read::vec3_at(self.fields, key).map_err(|error| error.within(&self.path))
    }
}

fn with_cup_drop(shot: Shot<'_>, end: &Event<'_>, dt: Real) -> Read<Option<(Real, Real)>> {
    let time = end.time()?;
    let events = shot.events("events")?;
    let Some(start) = last_cup_entry(&events, time)? else {
        return Ok(None);
    };
    let elapsed = time - start.time()?;
    if elapsed <= 0.0 || elapsed > 0.25 {
        return Ok(None);
    }
    let previous = (fm::ceil(elapsed / dt) - 1.0) * dt;
    let latest_y = end.vector("position")?.y;
    let earlier_y = start.vector("position")?.y - 0.5 * t::GRAVITY * previous * previous;
    let exact = -0.5 * t::GRAVITY * (previous + elapsed);
    let bound = 0.5 * STEP * (latest_y.abs() + earlier_y.abs()) / (elapsed - previous);
    Ok(Some((exact, bound)))
}

fn last_cup_entry<'e, 'a>(events: &'e [Event<'a>], time: Real) -> Read<Option<&'e Event<'a>>> {
    let mut entry = None;
    for event in events {
        if event.time()? >= time {
            break;
        }
        match event.kind()? {
            k if k == EventKind::CupEntry as i64 => entry = Some(event),
            k if [EventKind::Obstacle as i64, EventKind::LipOut as i64].contains(&k) => {
                entry = None;
            }
            _ => {}
        }
    }
    Ok(entry)
}

fn first_holed<'e, 'a>(events: &'e [Event<'a>]) -> Read<Option<(usize, &'e Event<'a>)>> {
    for (index, event) in events.iter().enumerate() {
        if event.kind()? == EventKind::Holed as i64 {
            return Ok(Some((index, event)));
        }
    }
    Ok(None)
}

fn correct_cup_speed(
    recorded: Shot<'_>,
    computed: Shot<'_>,
    dt: Real,
) -> Read<Option<(usize, Real, Real)>> {
    let computed_events = computed.events("events")?;
    let Some((i, actual)) = first_holed(&computed_events)? else {
        return Ok(None);
    };
    let recorded_events = recorded.events("events")?;
    let Some((j, expected)) = first_holed(&recorded_events)? else {
        return Ok(None);
    };
    if i != j {
        return Ok(None);
    }
    let ay = actual.vector("velocity")?.y;
    let ry = expected.vector("velocity")?.y;
    let error = (ry - ay).abs();
    if error <= 0.001 || !error.is_finite() {
        return Ok(None);
    }
    let Some((exact, _)) = with_cup_drop(computed, actual, dt)? else {
        return Ok(None);
    };
    let Some((recorded_secant, bound)) = with_cup_drop(recorded, expected, dt)? else {
        return Ok(None);
    };
    let from_same_drop = (exact - recorded_secant).abs() < 0.001;
    Ok(
        (from_same_drop && (ay - exact).abs() < 1e-8 && (ry - recorded_secant).abs() <= bound)
            .then_some((i, ry, bound + (exact - recorded_secant).abs())),
    )
}

#[derive(Clone, Copy)]
pub(super) struct FlightContext<'a> {
    pub ball: &'a BallSpec,
    pub air: &'a dyn AirSampler,
    pub ground: &'a dyn GroundSampler,
    pub t0: Real,
    pub dt: Real,
}

impl FlightContext<'_> {
    fn check_hop(
        &self,
        bounce: &Event<'_>,
        touchdown: &Event<'_>,
        rounded: bool,
    ) -> Read<Option<Real>> {
        let start_time = bounce.time()?;
        let contact_time = touchdown.time()? - start_time;
        if contact_time <= 0.0 || contact_time > 0.5 || self.dt <= 0.0 {
            return Ok(None);
        }
        let start = bounce.vector("position")?;
        let ground = self.ground.sample_ground(start.x, start.z);
        if !self.ground.is_uniform_flat() || ground.normal != Vec3::new(0.0, 1.0, 0.0) {
            return Ok(None);
        }
        let level = ground.height_m + self.ball.radius_m;
        let mut position = start + ground.normal * t::CONTACT_SLOP_M;
        let mut velocity = bounce.vector("velocity")?;
        let mut spin = bounce.vector("spin")?;
        let mut atmosphere = Atmosphere::default();
        let mut time = 0.0;
        let mut height_error = STEP * position.y.abs();
        let mut velocity_error = 0.0;
        while time < contact_time {
            let sample = self.air.sample_air(self.t0 + start_time + time, position);
            let Some(air) = atmosphere.sample(&sample, position.y - ground.height_m, 0.0) else {
                return Ok(None);
            };
            let step = flight::step(velocity, spin, &air, self.ball, self.dt);
            let next = position + step.travel;
            let finish = time + self.dt;
            let abs_velocity = velocity.x.abs().max(velocity.y.abs()).max(velocity.z.abs());
            // A step forms four stage velocities and the weighted update. Keep the
            // vector arithmetic budget separate from the world-height accumulation.
            velocity_error += 16.0 * STEP * abs_velocity;
            height_error += 0.5 * STEP * next.y.abs() + self.dt * velocity_error;
            let last = finish >= contact_time;
            let allowed_height = if rounded { height_error } else { 1e-8 };
            if !last && next.y < level - allowed_height {
                return Ok(None);
            }
            if last {
                let fraction = (contact_time - time) / self.dt;
                let at_hit = position + step.travel * fraction;
                let at_speed = velocity.lerp(step.velocity, fraction).y;
                let recorded = touchdown.vector("velocity")?.y;
                let allowed_velocity = if rounded { velocity_error } else { 1e-8 };
                return Ok((step.travel.y < 0.0
                    && (at_hit.y - level).abs() <= allowed_height
                    && (recorded - at_speed).abs() <= allowed_velocity)
                    .then_some(allowed_height));
            }
            spin = flight::decay_spin(spin, velocity, step.velocity, &air, self.ball, self.dt);
            velocity = step.velocity;
            position = next;
            time = finish;
        }
        Ok(None)
    }
}

fn preceding_bounce<'e, 'a>(
    events: &'e [Event<'a>],
    touchdown: &Event<'_>,
) -> Read<Option<&'e Event<'a>>> {
    let touch = touchdown.time()?;
    let mut previous = None;
    for event in events {
        if event.time()? >= touch {
            break;
        }
        match event.kind()? {
            k if k == EventKind::Bounce as i64 => previous = Some(event),
            k if [
                EventKind::Obstacle as i64,
                EventKind::Canopy as i64,
                EventKind::CupEntry as i64,
                EventKind::LipOut as i64,
                EventKind::RollStart as i64,
            ]
            .contains(&k) =>
            {
                previous = None;
            }
            _ => {}
        }
    }
    Ok(previous)
}

pub(super) fn compare(
    case: &Dict,
    actual: &mut Dict,
    context: FlightContext<'_>,
    drift: bool,
) -> Read<()> {
    let recorded = Shot {
        name: "output",
        fields: read::dict_at(case, "output")?,
    };
    let id = read::text_at(case, "id")?;
    let computed = Shot {
        name: "computed",
        fields: actual,
    };
    if let Some((index, value, bound)) = correct_cup_speed(recorded, computed, context.dt)? {
        crate::corpus::precision::diagnostic(format_args!(
            "case {id}: holed vertical velocity within {bound:.3e} m/s from rounded drop heights"
        ));
        if !drift {
            replace_y(actual, "events", index, value)?;
        }
    }

    if !context.ground.is_uniform_flat() {
        return Ok(());
    }
    let computed = Shot {
        name: "computed",
        fields: actual,
    };
    let mut adjusted = Vec::new();
    let touchdowns = recorded
        .events("touchdowns")?
        .into_iter()
        .zip(computed.events("touchdowns")?);
    for (i, (a, b)) in touchdowns.enumerate() {
        let y = a.vector("velocity")?.y;
        let diff = (y - b.vector("velocity")?.y).abs();
        if diff <= 0.001 || (a.time()? - b.time()?).abs() > 0.001 {
            continue;
        }
        let recorded_events = recorded.events("events")?;
        let Some(ref_bounce) = preceding_bounce(&recorded_events, &a)? else {
            continue;
        };
        let computed_events = computed.events("events")?;
        let Some(core_bounce) = preceding_bounce(&computed_events, &b)? else {
            continue;
        };
        let Some(exact) = context.check_hop(core_bounce, &b, false)? else {
            continue;
        };
        let Some(rounded) = context.check_hop(ref_bounce, &a, true)? else {
            continue;
        };
        crate::corpus::precision::diagnostic(format_args!(
            "case {id}: touchdown {i} vertical velocity passed the descending hop check (height uncertainty {rounded:.3e} m)"
        ));
        if exact.is_finite() && rounded.is_finite() {
            adjusted.push((i, y));
        }
    }
    if !drift {
        for (index, value) in adjusted {
            replace_y(actual, "touchdowns", index, value)?;
        }
    }
    Ok(())
}

/// Sets the vertical velocity of `output[key][index]` in a computed snapshot.
fn replace_y(output: &mut Dict, key: &str, index: usize, y: Real) -> Read<()> {
    let path = format!("computed.{key}[{index}].velocity");
    let Some(Variant::Array(events)) = output.get_mut(key) else {
        return Err(FieldError::new(path, "expected an event Array"));
    };
    let Some(Variant::Dict(event)) = events.items.get_mut(index) else {
        return Err(FieldError::new(path, "expected an event Dictionary"));
    };
    let Some(Variant::Vector3(velocity)) = event.get_mut("velocity") else {
        return Err(FieldError::new(path, "expected Vector3"));
    };
    velocity.values[1] = y;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use golf_sim_base::{
        digest::object,
        variant::{Array, Components, FloatWidth},
    };

    #[test]
    fn cup_drop_rounding_requires_the_core_secant() {
        let vector = |y| {
            Variant::Vector3(Components {
                values: [0.0, y, 0.0],
                width: FloatWidth::Double,
            })
        };
        let dt = t::FLIGHT_DT;
        let duration = dt * 4.25;
        let start = 512.0;
        let secant = -0.5 * t::GRAVITY * (4.0 * dt + duration);
        let point = start - 0.5 * t::GRAVITY * duration * duration;
        let shot = |y, speed| {
            object([(
                "events",
                Variant::Array(Array::new(vec![
                    object([
                        ("kind", (EventKind::CupEntry as i64).into()),
                        ("time_s", 0.0.into()),
                        ("position", vector(start)),
                    ]),
                    object([
                        ("kind", (EventKind::Holed as i64).into()),
                        ("time_s", duration.into()),
                        ("position", vector(y)),
                        ("velocity", vector(speed)),
                    ]),
                ])),
            )])
        };
        let recorded = shot(point, secant + 0.002);
        let exact = shot(point, secant);
        let wrong = shot(point, secant - 0.001);
        fn snapshot<'a>(name: &'static str, value: &'a Variant) -> Shot<'a> {
            Shot {
                name,
                fields: value.as_dict().unwrap(),
            }
        }
        let corrected = |computed| {
            correct_cup_speed(
                snapshot("output", &recorded),
                snapshot("computed", computed),
                dt,
            )
        };
        assert!(corrected(&exact).unwrap().is_some());
        assert!(corrected(&wrong).unwrap().is_none());
    }
}
