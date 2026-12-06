//! Compare chronological shot checkpoints and verify response thresholds.

use golf_sim_base::{
    Real, Surface, Vec3, fm,
    variant::{Dict, Variant},
};
use golf_sim_physics::{
    integrator::Checkpoint as IntegrationCheckpoint, tunables as t, values::EventKind,
};

use super::reference_precision::{
    FirstEvent, FlightStart, Precision, ReplayedRest, ReplayedTouchdown, Rest, RollStart,
};
use crate::tolerance::Layer;

const STEP: Real = f32::EPSILON as Real;
const CLOCK_EPSILON: Real = 1e-9;
const TIME_BOUND: Real = 1e-6;

fn code(fields: &Dict, key: &str) -> Option<i64> {
    let Variant::Int(value) = fields.get(key)? else {
        return None;
    };
    Some(value.value())
}

fn time(event: &Dict) -> Option<Real> {
    let Variant::Float(value) = event.get("time_s")? else {
        return None;
    };
    Some(value.value()).filter(|time| time.is_finite())
}

fn array<'a>(fields: &'a Dict, key: &str) -> Option<&'a [Variant]> {
    let Variant::Array(value) = fields.get(key)? else {
        return None;
    };
    Some(&value.items)
}

struct Playback<'a> {
    shot: &'a Dict,
    times: &'a [Real],
    events: &'a [Variant],
}

impl<'a> Playback<'a> {
    fn read(shot: &'a Variant) -> Option<Self> {
        let shot = shot.as_dict()?;
        let Variant::PackedFloat64Array(times) = shot.get("times")? else {
            return None;
        };
        let Variant::PackedVector3Array(positions) = shot.get("positions")? else {
            return None;
        };
        if times.len() != positions.values.len() || times.len() < 3 {
            return None;
        }
        Some(Self {
            shot,
            times,
            events: array(shot, "events")?,
        })
    }

    fn roll_tail(&self) -> Option<(Real, Real)> {
        let rest = self.events.last()?.as_dict()?;
        let roll = self.events.iter().rev().nth(1)?.as_dict()?;
        let stop = time(rest)?;
        let start = time(roll)?;
        if code(rest, "kind")? != EventKind::Rest as i64
            || code(roll, "kind")? != EventKind::PureRoll as i64
            || code(rest, "surface")? != code(roll, "surface")?
            || code(rest, "surface")? != code(self.shot, "rest_surface")?
            || *self.times.last()? != stop
            || stop <= start
        {
            return None;
        }
        Some((start, stop))
    }
}

fn align_tick(
    expected: &Variant,
    actual: &Variant,
    step_scale: Real,
) -> Result<(Variant, Variant, Real), String> {
    let reference = Playback::read(expected).ok_or("reference playback is incomplete")?;
    let computed = Playback::read(actual).ok_or("core playback is incomplete")?;
    let (short, long, remove_expected) = match reference.times.len().cmp(&computed.times.len()) {
        std::cmp::Ordering::Less => (&reference, &computed, false),
        std::cmp::Ordering::Greater => (&computed, &reference, true),
        std::cmp::Ordering::Equal => return Err("no extra playback sample at rest".into()),
    };
    let fail = || "terminal updates do not bracket one extra playback tick".to_owned();
    if long.times.len() != short.times.len() + 1 {
        return Err(fail());
    }
    let (start_short, rest_short) = short.roll_tail().ok_or_else(fail)?;
    let (start_long, rest_long) = long.roll_tail().ok_or_else(fail)?;
    let surface = code(short.shot, "rest_surface").ok_or_else(fail)?;
    if code(long.shot, "rest_surface") != Some(surface) {
        return Err(fail());
    }
    let dt = step_scale
        * if [Surface::Green as i64, Surface::Fringe as i64].contains(&surface) {
            t::PUTTING_GROUND_DT
        } else {
            t::GROUND_DT
        };
    let period = t::SAMPLE_INTERVAL_S;
    let index = long.times.len() - 2;
    let (Some(&extra), Some(&preceding), Some(&preceding_long)) = (
        long.times.get(index),
        short.times.get(short.times.len() - 2),
        long.times.get(index - 1),
    ) else {
        return Err(fail());
    };
    let before = rest_short - dt;
    let tick = fm::floor((extra + CLOCK_EPSILON) / period) * period;
    let on_roll_grid = |stamp: Real, start: Real| {
        let steps = (stamp - start) / dt;
        steps >= 0.0 && (stamp - (start + steps.round() * dt)).abs() <= CLOCK_EPSILON
    };
    if !(dt > 0.0
        && (rest_long - extra - dt).abs() <= CLOCK_EPSILON
        && on_roll_grid(preceding, start_short)
        && on_roll_grid(rest_short, start_short)
        && on_roll_grid(preceding_long, start_long)
        && on_roll_grid(rest_long, start_long)
        && (tick - period..tick - period + dt).contains(&(preceding + CLOCK_EPSILON))
        && (tick - period..tick - period + dt).contains(&(preceding_long + CLOCK_EPSILON))
        && before + CLOCK_EPSILON < tick
        && tick <= extra + CLOCK_EPSILON
        && tick <= rest_short + CLOCK_EPSILON
        && extra < tick + dt
        && (rest_short - rest_long).abs() <= 1e-3)
    {
        return Err(fail());
    }
    let mut shorter = if remove_expected { expected } else { actual }.clone();
    let Variant::Dict(shot) = &mut shorter else {
        return Err("playback is not a Dictionary".into());
    };
    if let Some(Variant::PackedFloat64Array(times)) = shot.get_mut("times") {
        times.remove(index);
    }
    if let Some(Variant::PackedVector3Array(positions)) = shot.get_mut("positions") {
        positions.values.remove(index);
    }
    let (expected, actual) = if remove_expected {
        (shorter, actual.clone())
    } else {
        (expected.clone(), shorter)
    };
    Ok((expected, actual, tick))
}

fn response(kind: i64) -> Option<&'static str> {
    Some(match kind {
        k if k == EventKind::Landing as i64 => "contact",
        k if k == EventKind::Bounce as i64 => "bounce",
        k if k == EventKind::RollStart as i64 => "roll start",
        k if k == EventKind::PureRoll as i64 => "pure roll",
        k if k == EventKind::Obstacle as i64 => "obstacle contact",
        k if k == EventKind::Canopy as i64 => "canopy entry",
        k if k == EventKind::SurfaceEntered as i64 => "surface entry",
        k if k == EventKind::ZoneEntered as i64 => "zone entry",
        k if k == EventKind::CupEntry as i64 => "cup entry",
        k if k == EventKind::LipOut as i64 => "lip out",
        k if k == EventKind::Holed as i64 => "cup stop",
        k if k == EventKind::Rest as i64 => "stop",
        _ => return None,
    })
}

struct Checkpoint {
    path: String,
    a: Variant,
    b: Variant,
    time: Real,
    response: Option<&'static str>,
}

impl Checkpoint {
    fn field(&self, local: &str) -> String {
        if local == "$" {
            self.path.clone()
        } else {
            format!("{}.{local}", self.path)
        }
    }

    fn first_difference(&self) -> Option<String> {
        let local = golf_sim_base::corpus::first_difference(&self.a, &self.b)?;
        let detail = if let Some((a, b, bound)) = self.numeric(&local) {
            format!(" (delta {:.6e}, rounding bound {bound:.6e})", (a - b).abs())
        } else {
            " (discrete difference)".into()
        };
        Some(format!(
            "{} at {:.9} s{detail}",
            self.field(&local),
            self.time
        ))
    }

    fn numeric(&self, path: &str) -> Option<(Real, Real, Real)> {
        let (field, axis) = if matches!(self.a, Variant::Vector3(_)) {
            ("$", path)
        } else {
            path.split_once('.').unwrap_or((path, ""))
        };
        let get = |value: &Variant| -> Option<(Real, Real)> {
            let value = if field == "$" {
                value
            } else {
                value.as_dict()?.get(field)?
            };
            match value {
                Variant::Float(value) => Some((value.value(), value.value().abs())),
                Variant::Vector3(value) => {
                    let index = ["x", "y", "z"].iter().position(|key| *key == axis)?;
                    let scale = value
                        .values
                        .iter()
                        .copied()
                        .map(Real::abs)
                        .fold(1.0, Real::max);
                    Some((*value.values.get(index)?, scale))
                }
                _ => None,
            }
        };
        let (a, scale_a) = get(&self.a)?;
        let (b, scale_b) = get(&self.b)?;
        let bound = if self.path.starts_with("times[") || field == "time_s" {
            TIME_BOUND
        } else {
            4.0 * STEP * scale_a.max(scale_b).max(1.0)
        };
        Some((a, b, bound))
    }

    fn rounding_difference(&self) -> Option<String> {
        golf_sim_base::corpus::first_difference_with(&self.a, &self.b, |path| {
            self.numeric(path)
                .map(|(_, _, bound)| golf_sim_base::corpus::Tolerance {
                    absolute: bound,
                    relative: 0.0,
                })
        })
    }

    fn replay_failure(&self, prefix: &str, field: &str, shot: &Dict, reason: &str) -> String {
        let phase = if let Some(response) = self.response {
            response
        } else if self.time > 0.0 && in_flight(shot, self.time) {
            "free flight"
        } else {
            "away from a response"
        };
        format!(
            "{prefix}{} at {:.9} s ({phase}; {reason})",
            self.field(field),
            self.time
        )
    }
}

fn in_flight(shot: &Dict, stamp: Real) -> bool {
    array(shot, "events")
        .unwrap_or_default()
        .iter()
        .filter_map(|event| {
            let event = event.as_dict()?;
            let time = time(event)?;
            let kind = code(event, "kind")?;
            let flying = match kind {
                k if [EventKind::Impact, EventKind::Release, EventKind::Bounce]
                    .iter()
                    .any(|event| *event as i64 == k) =>
                {
                    true
                }
                k if [
                    EventKind::Landing,
                    EventKind::RollStart,
                    EventKind::PureRoll,
                    EventKind::CupEntry,
                    EventKind::Holed,
                    EventKind::Rest,
                ]
                .iter()
                .any(|event| *event as i64 == k) =>
                {
                    false
                }
                _ => return None,
            };
            (time <= stamp).then_some((time, flying))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .is_some_and(|(_, flying)| flying)
}

fn vector_variant(values: [Real; 3]) -> Variant {
    use golf_sim_base::variant::{Components, FloatWidth};
    Variant::Vector3(Components {
        values,
        width: FloatWidth::Double,
    })
}

fn state(shot: &Dict) -> Variant {
    let Some(launch) = shot.get("launch").and_then(Variant::as_dict) else {
        return Variant::Nil;
    };
    golf_sim_base::digest::object(
        ["position", "velocity", "spin", "aim", "valid", "contact"]
            .into_iter()
            .filter_map(|key| Some((key, launch.get(key)?.clone()))),
    )
}

fn checkpoints(a: &Dict, b: &Dict) -> Vec<Checkpoint> {
    let mut result = vec![Checkpoint {
        path: "launch".into(),
        a: state(a),
        b: state(b),
        time: 0.0,
        response: None,
    }];
    let mut responses = [Vec::new(), Vec::new()];
    for key in ["touchdowns", "events"] {
        let reference = array(a, key).unwrap_or_default();
        let computed = array(b, key).unwrap_or_default();
        for i in 0..reference.len().max(computed.len()) {
            let pair = [reference.get(i), computed.get(i)];
            let stamps = pair.map(|event| {
                let fields = event?.as_dict()?;
                let stamp = time(fields)?;
                let kind = if key == "touchdowns" {
                    Some("contact")
                } else {
                    code(fields, "kind").and_then(response)
                };
                Some((stamp, kind))
            });
            for (timeline, stamp) in responses.iter_mut().zip(stamps) {
                if let Some((stamp, Some(kind))) = stamp {
                    timeline.push((stamp, kind));
                }
            }
            // At equal clocks, either side may have emitted the response.
            let Some((time, direct)) = stamps.into_iter().flatten().min_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then_with(|| b.1.is_some().cmp(&a.1.is_some()))
            }) else {
                continue;
            };
            let [a, b] = pair.map(|value| value.cloned().unwrap_or(Variant::Nil));
            result.push(Checkpoint {
                path: format!("{key}[{i}]"),
                a,
                b,
                time,
                response: direct,
            });
        }
    }
    let history = |stamp: Real, window: Real| {
        responses
            .iter()
            .flatten()
            .filter(|(when, _)| stamp - *when >= 0.0 && stamp - *when <= window + CLOCK_EPSILON)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, kind)| *kind)
    };
    for checkpoint in result.iter_mut().skip(1) {
        let is_apex = [&checkpoint.a, &checkpoint.b].iter().any(|event| {
            event.as_dict().and_then(|fields| code(fields, "kind")) == Some(EventKind::Apex as i64)
        });
        if !is_apex {
            checkpoint.response = checkpoint
                .response
                .or_else(|| history(checkpoint.time, t::FLIGHT_DT));
        }
    }
    let samples = |shot: &Dict| -> Vec<(Real, [Real; 3])> {
        match (shot.get("times"), shot.get("positions")) {
            (
                Some(Variant::PackedFloat64Array(times)),
                Some(Variant::PackedVector3Array(positions)),
            ) => times
                .iter()
                .copied()
                .zip(positions.values.iter().copied())
                .collect(),
            _ => Vec::new(),
        }
    };
    let reference = samples(a);
    let computed = samples(b);
    for i in 0..reference.len().max(computed.len()) {
        let pair = [reference.get(i), computed.get(i)];
        let time = pair
            .into_iter()
            .flatten()
            .map(|(time, _)| *time)
            .fold(Real::INFINITY, Real::min);
        let response = history(time, t::SAMPLE_INTERVAL_S);
        let [a, b] = pair.map(|value| value.map_or(Variant::Nil, |(time, _)| (*time).into()));
        result.push(Checkpoint {
            path: format!("times[{i}]"),
            a,
            b,
            time,
            response,
        });
        let [a, b] =
            pair.map(|value| value.map_or(Variant::Nil, |(_, point)| vector_variant(*point)));
        result.push(Checkpoint {
            path: format!("positions[{i}]"),
            a,
            b,
            time,
            response,
        });
    }
    result.sort_by(|a, b| a.time.total_cmp(&b.time));
    result
}

/// Checks every checkpoint up to the first that differs against single-precision rounding. The
/// first event after launch may instead be reproduced: `replay` plays the flight to it with the
/// core's operations, which in double precision must give the core's event exactly and at the
/// reference's precision the reference's: vectors to the bit, and a time to the bit or to its
/// single-precision rounding. The event's other fields must equal the core's.
pub(crate) fn check_initial_rounding(
    expected: &Variant,
    raw: &Variant,
    replay: impl Fn(Precision) -> Result<FirstEvent, String>,
) -> Result<String, String> {
    let points = checkpoints(shot_fields(expected)?, shot_fields(raw)?);
    let Some((first, detail)) = points
        .iter()
        .find_map(|point| Some((point, point.first_difference()?)))
    else {
        return Err("no differing trajectory checkpoint".into());
    };
    let mut reproduced = false;
    for point in points.iter().take_while(|point| point.time <= first.time) {
        let Some(field) = point.rounding_difference() else {
            continue;
        };
        let detail = point
            .numeric(&field)
            .map_or(String::new(), |(a, b, bound)| {
                format!(" (delta {:.6e}, rounding bound {bound:.6e})", (a - b).abs())
            });
        let failure = format!(
            "first checkpoint exceeds float rounding at {} at {:.9} s{detail}",
            point.field(&field),
            point.time
        );
        if point.path != "events[1]" {
            return Err(failure);
        }
        reproduce_first_event(&point.a, &point.b, &replay)
            .map_err(|why| format!("{failure}; {why}"))?;
        reproduced = true;
    }
    Ok(if reproduced {
        format!("{detail}; events[1] reproduced at the reference's precision")
    } else {
        detail
    })
}

fn reproduce_first_event(
    reference: &Variant,
    core: &Variant,
    replay: &impl Fn(Precision) -> Result<FirstEvent, String>,
) -> Result<(), String> {
    let (Some(reference_fields), Some(core_fields)) = (reference.as_dict(), core.as_dict()) else {
        return Err("events[1] is not a Dictionary".into());
    };
    for (key, value) in reference_fields.entries() {
        let compared = ["kind", "time_s", "position", "velocity", "spin"];
        if let Variant::String(name) = key
            && !compared.contains(&name.as_str())
            && core_fields.get(name) != Some(value)
        {
            return Err(format!("events[1].{name} differs from the core"));
        }
    }
    for (precision, recorded, name) in [
        (Precision::Double, core, "the core"),
        (Precision::Reference, reference, "the reference"),
    ] {
        let event = replay(precision).map_err(|why| format!("no replay of events[1]: {why}"))?;
        if let Some(field) = event_difference(recorded, &event, precision) {
            return Err(format!(
                "the replay at {precision:?} precision differs from {name} at events[1].{field}"
            ));
        }
    }
    Ok(())
}

/// The first field where a recorded event and a replayed one differ. At the reference's precision
/// a recorded number may also be the single-precision rounding of the replayed one.
fn event_difference(
    recorded: &Variant,
    event: &FirstEvent,
    precision: Precision,
) -> Option<String> {
    let Some(fields) = recorded.as_dict() else {
        return Some("$".into());
    };
    let same = |recorded: Real, replayed: Real| {
        recorded == replayed
            || (precision == Precision::Reference && recorded == Real::from(replayed as f32))
    };
    if code(fields, "kind") != Some(event.kind as i64) {
        return Some("kind".into());
    }
    if !time(fields).is_some_and(|time| same(time, event.time_s)) {
        return Some("time_s".into());
    }
    for (key, value) in [
        ("position", event.position),
        ("velocity", event.velocity),
        ("spin", event.spin),
    ] {
        let Some(Variant::Vector3(recorded)) = fields.get(key) else {
            return Some(key.into());
        };
        for (axis, (recorded, replayed)) in ["x", "y", "z"]
            .iter()
            .zip(recorded.values.iter().zip([value.x, value.y, value.z]))
        {
            if !same(*recorded, replayed) {
                return Some(format!("{key}.{axis}"));
            }
        }
    }
    None
}

#[derive(Debug)]
pub(crate) struct VerifiedResponse {
    pub threshold: &'static str,
    pub first_over_bound: String,
}

pub(crate) fn verify_response(
    expected: &Variant,
    computed: &Variant,
    limits: &Layer,
    step_scale: Real,
    replay: impl Fn(IntegrationCheckpoint) -> Result<Variant, String>,
) -> Result<Option<VerifiedResponse>, String> {
    verify_resumed(
        expected,
        computed,
        limits,
        step_scale,
        replay,
        Restart::Incoming,
    )
}

/// Where a shot that leaves a row is replayed from.
enum Restart<'a> {
    /// The last recorded checkpoint before the failure.
    Incoming,
    /// The recorded first event, when the failure is that obstacle contact and the check proves
    /// the contact itself.
    FirstContact(&'a dyn Fn() -> Result<(), String>),
}

/// Proves an obstacle contact at the first event whose outgoing state leaves its row. The flight
/// to the contact and the contact's response, replayed with the core's operations, must give the
/// core's first event exactly in double precision and the recorded one at the reference's
/// precision (ADR 0011). The shot is then replayed on from the recorded contact, and every
/// checkpoint must lie within its row.
pub(crate) fn verify_first_contact(
    expected: &Variant,
    computed: &Variant,
    raw: &Variant,
    limits: &Layer,
    step_scale: Real,
    replay_first: impl Fn(Precision) -> Result<FirstEvent, String>,
    replay: impl Fn(IntegrationCheckpoint) -> Result<Variant, String>,
) -> Result<VerifiedResponse, String> {
    let events_1 = |value: &Variant| -> Result<Variant, String> {
        let events = array(shot_fields(value)?, "events").unwrap_or_default();
        events
            .get(1)
            .cloned()
            .ok_or_else(|| "no events[1]".to_owned())
    };
    let reproduced = || reproduce_first_event(&events_1(expected)?, &events_1(raw)?, &replay_first);
    let restart = Restart::FirstContact(&reproduced);
    let proof = verify_resumed(expected, computed, limits, step_scale, replay, restart)?
        .ok_or_else(|| "no checkpoint leaves its row".to_owned())?;
    Ok(VerifiedResponse {
        threshold: "first contact",
        ..proof
    })
}

fn verify_resumed(
    expected: &Variant,
    computed: &Variant,
    limits: &Layer,
    step_scale: Real,
    replay: impl Fn(IntegrationCheckpoint) -> Result<Variant, String>,
    restart: Restart<'_>,
) -> Result<Option<VerifiedResponse>, String> {
    let reference = shot_fields(expected)?;
    let actual = shot_fields(computed)?;
    let prefix = if expected
        .as_dict()
        .is_some_and(|fields| fields.get("playback").is_some())
    {
        "playback."
    } else {
        ""
    };
    let aligned = align_outputs(expected, computed, limits, prefix, step_scale);
    let (a, b) = aligned
        .as_ref()
        .map_or((expected, computed), |(a, b)| (a, b));
    let Some(failure) = first_failure(a, b, prefix, limits) else {
        return Ok(aligned.as_ref().and_then(|_| {
            Some(VerifiedResponse {
                threshold: "stop playback tick",
                first_over_bound: first_failure(expected, computed, prefix, limits)?.message,
            })
        }));
    };
    if let Some(field) = limits.checkpoint_discrete_difference(a, b) {
        return Err(format!(
            "{}; discrete difference at {field}",
            failure.message
        ));
    }
    let Some(threshold) = failure.response else {
        return Err(failure.message);
    };
    let checkpoint = match restart {
        Restart::Incoming => incoming_checkpoint(reference, actual, prefix, limits, &failure)
            .ok_or_else(|| failure.message.clone())?,
        Restart::FirstContact(reproduced) => {
            let checkpoint = first_contact(reference, &failure)
                .ok_or_else(|| format!("{}; not a first obstacle contact", failure.message))?;
            reproduced().map_err(|why| format!("{}; {why}", failure.message))?;
            checkpoint
        }
    };
    let resumed = replay(checkpoint).map_err(|error| {
        format!(
            "{}; restarting at {:?}: {error}",
            failure.message, checkpoint.kind
        )
    })?;
    let aligned = align_outputs(expected, &resumed, limits, prefix, step_scale);
    let (a, b) = aligned
        .as_ref()
        .map_or((expected, &resumed), |(a, b)| (a, b));
    if let Some(after) = first_failure(a, b, prefix, limits) {
        let restart = if failure.message == after.message {
            String::new()
        } else {
            format!("; restarting at {:?}: {}", checkpoint.kind, after.message)
        };
        return Err(format!("{}{restart}", failure.message));
    }
    Ok(Some(VerifiedResponse {
        threshold,
        first_over_bound: failure.message,
    }))
}

/// Proves a stop that differs only in when the roll ends. Both shots end in a pure roll and its
/// rest, and agree within their rows when cut at the earlier rest. `roll` replays the pure roll to
/// rest with the core's operations: from the reference's pure roll at the reference's precision it
/// must give the recorded rest time, and from the core's unadjusted (`raw`) pure roll in double
/// precision the core's rest exactly. `reference_from` is where the reference's pure roll began in
/// its own double precision, when the case records it. The event's position is that point rounded
/// to single precision.
pub(crate) fn verify_stop(
    expected: &Variant,
    computed: &Variant,
    raw: &Variant,
    reference_from: Option<Vec3>,
    limits: &Layer,
    roll: impl Fn(RollStart, Precision) -> Result<ReplayedRest, String>,
) -> Result<(), String> {
    let prefix = if expected
        .as_dict()
        .is_some_and(|fields| fields.get("playback").is_some())
    {
        "playback."
    } else {
        ""
    };
    let (mut reference_start, reference_rest) = roll_to_rest_of(shot_fields(expected)?)?;
    if let Some(from) = reference_from {
        let single = |x: Real| Real::from(x as f32);
        if Vec3::new(single(from.x), single(from.y), single(from.z)) != reference_start.position {
            return Err(
                "the recorded pure roll start does not round to the pure roll event".into(),
            );
        }
        reference_start.position = from;
    }
    let (core_start, core_rest) = roll_to_rest_of(shot_fields(raw)?)?;
    let reference = roll(reference_start, Precision::Reference)
        .map_err(|why| format!("no replay of the roll at the reference's precision: {why}"))?;
    let replayed = reference.rest;
    if (replayed.time_s - reference_rest.time_s).abs() > CLOCK_EPSILON {
        return Err(format!(
            "the roll replayed at the reference's precision rests at {:.9} s, the reference at {:.9} s",
            replayed.time_s, reference_rest.time_s
        ));
    }
    let scale = [reference_rest.position, replayed.position]
        .iter()
        .flat_map(|point| [point.x, point.y, point.z])
        .fold(1.0, |largest: Real, value| largest.max(value.abs()));
    let off = replayed.position - reference_rest.position;
    if [off.x, off.y, off.z]
        .iter()
        .any(|delta| delta.abs() > 4.0 * STEP * scale)
    {
        return Err("the roll replayed at the reference's precision rests elsewhere".into());
    }
    let own = roll(core_start, Precision::Double)
        .map_err(|why| format!("no replay of the core's roll: {why}"))?;
    if own.rest != core_rest {
        return Err("the roll replayed in double precision differs from the core's".into());
    }
    if reference.by != own.by {
        return Err(format!(
            "the replays end differently: {:?} at the reference's precision, {:?} in double",
            reference.by, own.by
        ));
    }
    // A playback sample as far before the earlier rest as the two rests lie apart can be the
    // other shot's rest sample.
    let (earlier, later) = (
        reference_rest.time_s.min(core_rest.time_s),
        reference_rest.time_s.max(core_rest.time_s),
    );
    let until = earlier - (later - earlier) - CLOCK_EPSILON;
    let (a, b) = (before_rest(expected, until)?, before_rest(computed, until)?);
    if let Some(failure) = first_failure(&a, &b, prefix, limits) {
        return Err(format!("before the rest: {}", failure.message));
    }
    Ok(())
}

/// Proves a shot whose playback samples part at a touchdown that the two shots put on opposite
/// sides of a flight step's end. Each whole flight step records a sample, so the shot whose step
/// ends before its touchdown records one sample more there. The other shot's samples lag one
/// sample interval behind until its next ground phase, where its shorter steps record one sample
/// more. A flight that starts at a bounce needs the two shots' bounces within rounding of each
/// other. `touchdown` replays the flight to the touchdown with the core's operations: from the
/// reference's start at the reference's precision it must give the recorded touchdown, and from
/// the core's unadjusted (`raw`) start in double precision the core's exactly. The two replays'
/// whole steps must differ by one. Without those two samples, every checkpoint must lie within its
/// row.
pub(crate) fn verify_touchdown_tick(
    expected: &Variant,
    computed: &Variant,
    raw: &Variant,
    limits: &Layer,
    step_scale: Real,
    touchdown: impl Fn(FlightStart, Precision) -> Result<ReplayedTouchdown, String>,
) -> Result<VerifiedResponse, String> {
    let prefix = if expected
        .as_dict()
        .is_some_and(|fields| fields.get("playback").is_some())
    {
        "playback."
    } else {
        ""
    };
    let failure =
        first_failure(expected, computed, prefix, limits).ok_or("no checkpoint leaves its row")?;
    let refuse = |why: String| format!("{}; {why}", failure.message);
    if !["times[", "positions["]
        .iter()
        .any(|sample| failure.path.starts_with(sample))
    {
        return Err(refuse("not a playback sample".into()));
    }
    let (reference, core) = (shot_fields(expected)?, shot_fields(raw)?);
    let touchdowns = |shot| array(shot, "touchdowns").unwrap_or_default();
    let index = touchdowns(reference)
        .iter()
        .zip(touchdowns(core))
        .map_while(|(a, b)| Some(time(a.as_dict()?)?.min(time(b.as_dict()?)?)))
        .take_while(|&stamp| stamp <= failure.time)
        .count()
        .checked_sub(1)
        .ok_or_else(|| refuse("no touchdown before it".into()))?;
    let reference_start = flight_start(reference, index)
        .map_err(|why| refuse(format!("no replay of touchdowns[{index}]: {why}")))?;
    let core_start = flight_start(core, index).map_err(|why| {
        refuse(format!(
            "no replay of the core's touchdowns[{index}]: {why}"
        ))
    })?;
    if let (
        FlightStart::Bounce {
            time_s: a_time,
            position: a_position,
            velocity: a_velocity,
            ..
        },
        FlightStart::Bounce {
            time_s: b_time,
            position: b_position,
            velocity: b_velocity,
            ..
        },
    ) = (reference_start, core_start)
        && ((a_time - b_time).abs() > TIME_BOUND
            || beyond_rounding(a_position, b_position)
            || beyond_rounding(a_velocity, b_velocity))
    {
        return Err(refuse(format!(
            "the bounces before touchdowns[{index}] differ by more than rounding"
        )));
    }
    let replayed = touchdown(reference_start, Precision::Reference)
        .map_err(|why| refuse(format!("no replay of touchdowns[{index}]: {why}")))?;
    let own = touchdown(core_start, Precision::Double).map_err(|why| {
        refuse(format!(
            "no replay of the core's touchdowns[{index}]: {why}"
        ))
    })?;
    let recorded = |shot| -> Result<(Real, Vec3, Vec3), String> {
        let fields = touchdowns(shot)
            .get(index)
            .and_then(Variant::as_dict)
            .ok_or("missing touchdown")?;
        let vector = |key| match fields.get(key) {
            Some(Variant::Vector3(point)) => {
                let [x, y, z] = point.values;
                Ok(Vec3::new(x, y, z))
            }
            _ => Err(format!("touchdowns[{index}] has no {key}")),
        };
        Ok((
            time(fields).ok_or("missing touchdown time")?,
            vector("position")?,
            vector("velocity")?,
        ))
    };
    if recorded(core)? != (own.time_s, own.position, own.velocity) {
        return Err(refuse(format!(
            "the flight replayed in double precision differs from the core's touchdowns[{index}]"
        )));
    }
    let (time_s, position, velocity) = recorded(reference)?;
    if (replayed.time_s - time_s).abs() > CLOCK_EPSILON {
        return Err(refuse(format!(
            "the flight replayed at the reference's precision touches down at {:.9} s, the \
             reference at {time_s:.9} s",
            replayed.time_s
        )));
    }
    if beyond_rounding(replayed.position, position) {
        return Err(refuse(
            "the flight replayed at the reference's precision touches down elsewhere".into(),
        ));
    }
    if beyond_rounding(replayed.velocity, velocity) {
        return Err(refuse(
            "the flight replayed at the reference's precision touches down at another velocity"
                .into(),
        ));
    }
    // The shot with the extra whole step records its end; the other catches up on the ground.
    let reference_long = if replayed.steps == own.steps + 1 {
        true
    } else if own.steps == replayed.steps + 1 {
        false
    } else {
        return Err(refuse(format!(
            "the touchdowns take {} and {} whole flight steps",
            replayed.steps, own.steps
        )));
    };
    let (long, short, step_end) = if reference_long {
        (expected, computed, replayed.step_end_s)
    } else {
        (computed, expected, own.step_end_s)
    };
    let sample_times = |output| match shot_fields(output)?.get("times") {
        Some(Variant::PackedFloat64Array(times)) => Ok(times.clone()),
        _ => Err("missing playback times".to_owned()),
    };
    let mut long_times = sample_times(long)?;
    let extra = long_times
        .iter()
        .position(|&stamp| (stamp - step_end).abs() <= CLOCK_EPSILON)
        .ok_or_else(|| {
            refuse(format!(
                "no playback sample at the step's end, {step_end:.9} s"
            ))
        })?;
    long_times.remove(extra);
    let short_fields = shot_fields(short)?;
    let half_step = 0.5 * t::PUTTING_GROUND_DT * step_scale;
    let catch_up = sample_times(short)?
        .iter()
        .zip(&long_times)
        .enumerate()
        .skip(extra)
        .find(|(_, (a, b))| (*a - *b).abs() > half_step)
        .filter(|(_, (a, b))| a < b && !in_flight(short_fields, **a))
        .map(|(index, _)| index);
    let long = without_sample(long, extra)?;
    let short = match catch_up {
        Some(index) => without_sample(short, index)?,
        None => short.clone(),
    };
    let (a, b) = if reference_long {
        (long, short)
    } else {
        (short, long)
    };
    if let Some(after) = first_failure(&a, &b, prefix, limits) {
        return Err(refuse(format!(
            "aligned at touchdowns[{index}]: {}",
            after.message
        )));
    }
    Ok(VerifiedResponse {
        threshold: "touchdown tick",
        first_over_bound: failure.message,
    })
}

/// Where the flight to a shot's touchdown `index` starts: the launch, or the bounce at the
/// touchdown before it. Any event on the way but the launch flight's apex is refused.
fn flight_start(shot: &Dict, index: usize) -> Result<FlightStart, String> {
    let touchdowns = array(shot, "touchdowns").unwrap_or_default();
    let stamp = |i: usize| {
        touchdowns
            .get(i)
            .and_then(Variant::as_dict)
            .and_then(time)
            .ok_or_else(|| format!("missing touchdowns[{i}]"))
    };
    let end = stamp(index)?;
    let begin = index.checked_sub(1).map(stamp).transpose()?;
    let events = array(shot, "events").unwrap_or_default();
    let mut start = None;
    for event in events.iter().filter_map(Variant::as_dict) {
        let (Some(stamp), Some(kind)) = (time(event), code(event, "kind")) else {
            return Err("an event without a time or a kind".into());
        };
        if stamp >= end {
            break;
        }
        let at_begin = begin == Some(stamp);
        if begin.is_some_and(|begin| stamp < begin)
            || (at_begin && kind != EventKind::Bounce as i64)
        {
            continue;
        }
        if at_begin {
            let vector = |key| match event.get(key) {
                Some(Variant::Vector3(point)) => {
                    let [x, y, z] = point.values;
                    Ok(Vec3::new(x, y, z))
                }
                _ => Err(format!("the bounce has no {key}")),
            };
            start = Some(FlightStart::Bounce {
                time_s: stamp,
                position: vector("position")?,
                velocity: vector("velocity")?,
                spin: vector("spin")?,
            });
        } else if begin.is_some()
            || ![EventKind::Impact as i64, EventKind::Apex as i64].contains(&kind)
        {
            return Err(format!(
                "an event of kind {kind} before touchdowns[{index}]"
            ));
        }
    }
    match begin {
        None => Ok(FlightStart::Launch),
        Some(_) => start.ok_or_else(|| format!("touchdowns[{}] does not bounce", index - 1)),
    }
}

/// Whether `a` and `b` differ in a component by more than 4 single-precision steps at the larger
/// of their scales.
fn beyond_rounding(a: Vec3, b: Vec3) -> bool {
    let scale = [a, b]
        .iter()
        .flat_map(|point| [point.x, point.y, point.z])
        .fold(1.0, |largest: Real, value| largest.max(value.abs()));
    let off = a - b;
    [off.x, off.y, off.z]
        .iter()
        .any(|delta| delta.abs() > 4.0 * STEP * scale)
}

/// The output without its playback sample `index`.
fn without_sample(output: &Variant, index: usize) -> Result<Variant, String> {
    let mut output = output.clone();
    let fields = match &mut output {
        Variant::Dict(fields) if fields.get("playback").is_some() => fields.get_mut("playback"),
        shot => Some(shot),
    };
    let Some(Variant::Dict(shot)) = fields else {
        return Err("missing shot checkpoints".into());
    };
    match shot.get_mut("times") {
        Some(Variant::PackedFloat64Array(times)) if index < times.len() => {
            times.remove(index);
        }
        _ => return Err(format!("no playback sample {index}")),
    }
    if let Some(Variant::PackedVector3Array(positions)) = shot.get_mut("positions")
        && index < positions.values.len()
    {
        positions.values.remove(index);
    } else {
        return Err(format!("no playback position {index}"));
    }
    Ok(output)
}

/// Where a recorded case's last pure roll began, in the reference's double precision.
pub(crate) fn recorded_roll_from(case: &Dict) -> Result<Option<Vec3>, String> {
    match case.get("pure_roll_from") {
        None => Ok(None),
        Some(Variant::PackedFloat64Array(point)) => match point[..] {
            [x, y, z] => Ok(Some(Vec3::new(x, y, z))),
            _ => Err("pure_roll_from holds three numbers".into()),
        },
        Some(_) => Err("pure_roll_from is not a PackedFloat64Array".into()),
    }
}

/// The pure roll and the rest that end a shot.
fn roll_to_rest_of(shot: &Dict) -> Result<(RollStart, Rest), String> {
    let events = array(shot, "events").unwrap_or_default();
    let tail = || "the shot does not end in a pure roll and its rest".to_owned();
    let [.., roll, rest] = events else {
        return Err(tail());
    };
    let (Some(roll), Some(rest)) = (roll.as_dict(), rest.as_dict()) else {
        return Err(tail());
    };
    if code(roll, "kind") != Some(EventKind::PureRoll as i64)
        || code(rest, "kind") != Some(EventKind::Rest as i64)
    {
        return Err(tail());
    }
    let vector = |fields: &Dict, key| match fields.get(key) {
        Some(Variant::Vector3(point)) => {
            let [x, y, z] = point.values;
            Ok(Vec3::new(x, y, z))
        }
        _ => Err(format!("missing {key}")),
    };
    Ok((
        RollStart {
            time_s: time(roll).ok_or_else(tail)?,
            position: vector(roll, "position")?,
            velocity: vector(roll, "velocity")?,
            spin: vector(roll, "spin")?,
        },
        Rest {
            time_s: time(rest).ok_or_else(tail)?,
            position: vector(rest, "position")?,
        },
    ))
}

/// The output without its rest event and without the playback samples from `until` on.
fn before_rest(output: &Variant, until: Real) -> Result<Variant, String> {
    let mut output = output.clone();
    let fields = match &mut output {
        Variant::Dict(fields) if fields.get("playback").is_some() => fields.get_mut("playback"),
        shot => Some(shot),
    };
    let Some(Variant::Dict(shot)) = fields else {
        return Err("missing shot checkpoints".into());
    };
    if let Some(Variant::Array(events)) = shot.get_mut("events")
        && events
            .items
            .last()
            .and_then(Variant::as_dict)
            .is_some_and(|rest| code(rest, "kind") == Some(EventKind::Rest as i64))
    {
        events.items.pop();
    } else {
        return Err("the shot does not end in a rest".into());
    }
    let kept = match shot.get("times") {
        Some(Variant::PackedFloat64Array(times)) => times.partition_point(|&stamp| stamp < until),
        _ => return Err("missing playback times".into()),
    };
    if let Some(Variant::PackedFloat64Array(times)) = shot.get_mut("times") {
        times.truncate(kept);
    }
    if let Some(Variant::PackedVector3Array(positions)) = shot.get_mut("positions") {
        positions.values.truncate(kept);
    }
    Ok(output)
}

pub(crate) fn first_response_difference(
    expected: &Variant,
    computed: &Variant,
    limits: &Layer,
) -> Option<(&'static str, Real)> {
    let failure = first_failure(expected, computed, "playback.", limits)?;
    Some((failure.response?, failure.time))
}

struct Failure {
    message: String,
    time: Real,
    path: String,
    response: Option<&'static str>,
}

fn first_failure(
    expected: &Variant,
    computed: &Variant,
    prefix: &str,
    limits: &Layer,
) -> Option<Failure> {
    let field = limits
        .checkpoint_difference(expected, computed, "")
        .or_else(|| limits.checkpoint_discrete_difference(expected, computed))?;
    let reference = shot_fields(expected).ok()?;
    let actual = shot_fields(computed).ok()?;
    let mut points = checkpoints(reference, actual);
    include_launch_readouts(&mut points, reference, actual);
    for point in &points {
        let path = format!("{prefix}{}", point.path);
        if let Some(field) = limits.checkpoint_difference(&point.a, &point.b, &path) {
            return Some(Failure {
                message: point.replay_failure(prefix, &field, reference, "exceeds output row"),
                time: point.time,
                path: point.path.clone(),
                response: point.response,
            });
        }
    }
    let terminal = ["rest_position", "outcome.rest", "outcome.total_m"]
        .into_iter()
        .any(|key| {
            let bare = field.strip_prefix(prefix).unwrap_or(&field);
            bare == key
                || bare
                    .strip_prefix(key)
                    .is_some_and(|tail| tail.starts_with('.'))
        });
    let time = points.last().map_or(0.0, |point| point.time);
    Some(Failure {
        message: format!("{field} at {time:.9} s (whole-shot output)"),
        time,
        path: field,
        response: terminal
            .then(|| {
                let last = array(reference, "events")?.last()?.as_dict()?;
                response(code(last, "kind")?)
            })
            .flatten(),
    })
}

fn incoming_checkpoint(
    reference: &Dict,
    actual: &Dict,
    prefix: &str,
    limits: &Layer,
    failure: &Failure,
) -> Option<IntegrationCheckpoint> {
    let reference = array(reference, "events")?;
    let actual = array(actual, "events")?;
    reference
        .iter()
        .zip(actual)
        .enumerate()
        .rev()
        .find_map(|(event_index, (a, b))| {
            let fields = a.as_dict()?;
            let time_s = time(fields)?;
            let path = format!("events[{event_index}]");
            let kind = [
                EventKind::Landing,
                EventKind::Bounce,
                EventKind::RollStart,
                EventKind::PureRoll,
                EventKind::Obstacle,
                EventKind::CupEntry,
                EventKind::LipOut,
            ]
            .into_iter()
            .find(|kind| code(fields, "kind") == Some(*kind as i64))?;
            if time_s > failure.time
                || path == failure.path
                || (time_s == failure.time && failure.path.starts_with("touchdowns["))
                || limits
                    .checkpoint_difference(a, b, &format!("{prefix}{path}"))
                    .is_some()
            {
                return None;
            }
            recorded_checkpoint(fields, event_index, kind)
        })
}

/// The recorded first event as a checkpoint, when it is an obstacle contact and the failure.
fn first_contact(reference: &Dict, failure: &Failure) -> Option<IntegrationCheckpoint> {
    if failure.path != "events[1]" {
        return None;
    }
    let fields = array(reference, "events")?.get(1)?.as_dict()?;
    if code(fields, "kind") != Some(EventKind::Obstacle as i64) {
        return None;
    }
    recorded_checkpoint(fields, 1, EventKind::Obstacle)
}

fn recorded_checkpoint(
    fields: &Dict,
    event_index: usize,
    kind: EventKind,
) -> Option<IntegrationCheckpoint> {
    let vector = |key| {
        let Variant::Vector3(point) = fields.get(key)? else {
            return None;
        };
        let [x, y, z] = point.values;
        Some(Vec3::new(x, y, z))
    };
    Some(IntegrationCheckpoint {
        event_index,
        kind,
        time_s: time(fields)?,
        position: vector("position")?,
        velocity: vector("velocity")?,
        spin: vector("spin")?,
    })
}

fn align_outputs(
    expected: &Variant,
    computed: &Variant,
    limits: &Layer,
    prefix: &str,
    step_scale: Real,
) -> Option<(Variant, Variant)> {
    let (a, b, _) = align_tick(playback(expected)?, playback(computed)?, step_scale).ok()?;
    let (a_shot, b_shot) = (a.as_dict()?, b.as_dict()?);
    let a_before = shot_fields(expected).ok()?;
    let b_before = shot_fields(computed).ok()?;
    let positions = |dict: &Dict| match dict.get("positions") {
        Some(Variant::PackedVector3Array(points)) => Some(points.values.clone()),
        _ => None,
    };
    let (long, short) = if positions(a_before)?.len() > positions(b_before)?.len() {
        (positions(a_before)?, positions(b_shot)?)
    } else {
        (positions(b_before)?, positions(a_shot)?)
    };
    let index = long.len().checked_sub(2)?;
    let [x0, y0, z0] = *short.get(index.checked_sub(1)?)?;
    let [x1, y1, z1] = *short.get(index)?;
    let midpoint = [(x0 + x1) * 0.5, (y0 + y1) * 0.5, (z0 + z1) * 0.5];
    if limits
        .checkpoint_difference(
            &vector_variant(*long.get(index)?),
            &vector_variant(midpoint),
            &format!("{prefix}positions[{index}]"),
        )
        .is_some()
    {
        return None;
    }
    let with_playback = |result: &Variant, shot: Variant| {
        if prefix.is_empty() {
            return Some(shot);
        }
        let mut output = result.clone();
        if let Variant::Dict(fields) = &mut output {
            *fields.get_mut("playback")? = shot;
        }
        Some(output)
    };
    Some((with_playback(expected, a)?, with_playback(computed, b)?))
}

fn include_launch_readouts(points: &mut [Checkpoint], expected: &Dict, actual: &Dict) {
    for launch in points.iter_mut().filter(|point| point.path == "launch") {
        launch.a = expected.get("launch").cloned().unwrap_or(Variant::Nil);
        launch.b = actual.get("launch").cloned().unwrap_or(Variant::Nil);
    }
}

pub(crate) fn playback(value: &Variant) -> Option<&Variant> {
    let fields = value.as_dict()?;
    Some(fields.get("playback").unwrap_or(value))
}

fn shot_fields(value: &Variant) -> Result<&Dict, &'static str> {
    playback(value)
        .and_then(Variant::as_dict)
        .ok_or("missing shot checkpoints")
}

#[cfg(test)]
mod tests {
    use super::*;
    use golf_sim_base::{
        digest::object,
        variant::{Array, Components, FloatWidth},
    };

    fn shot(extra_tick: bool, first_height: Real) -> Variant {
        let period = t::SAMPLE_INTERVAL_S;
        let dt = t::GROUND_DT;
        let phase = if extra_tick { 2e-5 } else { -2e-5 };
        let pure_roll = 2.0 * period + phase;
        let tick = 4.0 * period;
        let rest = tick + dt + phase;
        let preceding = tick - period + phase + if extra_tick { 0.0 } else { dt };
        let surface = Surface::Fairway as i64;
        let point = || {
            Variant::Vector3(Components {
                values: [0.0; 3],
                width: FloatWidth::Double,
            })
        };
        let event = |kind, time_s: Real| {
            object([
                ("kind", (kind as i64).into()),
                ("time_s", time_s.into()),
                ("position", point()),
                ("velocity", point()),
                ("spin", point()),
                ("zone", 0_i64.into()),
                ("surface", surface.into()),
            ])
        };
        let mut times = vec![0.0, period, pure_roll, preceding];
        if extra_tick {
            times.push(tick + phase);
        }
        times.push(rest);
        let mut positions = vec![[0.0; 3]; times.len()];
        positions[1][1] = first_height;
        object([
            ("launch", event(EventKind::Impact, 0.0)),
            (
                "events",
                Variant::Array(Array::new(vec![
                    event(EventKind::Impact, 0.0),
                    event(EventKind::PureRoll, pure_roll),
                    event(EventKind::Rest, rest),
                ])),
            ),
            (
                "touchdowns",
                Variant::Array(Array::new(vec![object([("time_s", (0.025).into())])])),
            ),
            ("times", Variant::PackedFloat64Array(times)),
            (
                "positions",
                Variant::PackedVector3Array(Components {
                    values: positions,
                    width: FloatWidth::Double,
                }),
            ),
            ("rest_surface", surface.into()),
        ])
    }

    #[test]
    fn extra_sample_requires_both_small_early_drift_and_bracketed_rest_tick() {
        let reference = shot(false, 0.0);
        let core = shot(true, STEP);
        let (_, aligned, tick) = align_tick(&reference, &core, 1.0).unwrap();
        assert_eq!(
            Playback::read(&aligned).unwrap().times.len(),
            Playback::read(&reference).unwrap().times.len()
        );
        assert_eq!(
            Playback::read(&aligned).unwrap().times.last(),
            Playback::read(&core).unwrap().times.last()
        );
        assert_eq!(tick, 4.0 * t::SAMPLE_INTERVAL_S);
        let expected = checkpoints(reference.as_dict().unwrap(), core.as_dict().unwrap());
        let first = expected
            .iter()
            .find(|point| point.first_difference().is_some())
            .unwrap();
        assert!(first.rounding_difference().is_none());
        let wrong = shot(true, 5.0 * STEP);
        let expected = checkpoints(reference.as_dict().unwrap(), wrong.as_dict().unwrap());
        let first = expected
            .iter()
            .find(|point| point.first_difference().is_some())
            .unwrap();
        assert!(first.rounding_difference().is_some());
        assert!(align_tick(&reference, &core, 0.5).is_err());
    }

    /// A shot whose first event is an obstacle contact leaving at `speed`, then a rest.
    fn contact_shot(speed: Real, later: Real) -> Variant {
        let vector = |x: Real| vector_variant([x, 0.0, 0.0]);
        let event = |kind: EventKind, time_s: Real, velocity: Real| {
            object([
                ("kind", (kind as i64).into()),
                ("time_s", time_s.into()),
                ("position", vector(time_s)),
                ("velocity", vector(velocity)),
                ("spin", vector(0.0)),
                ("zone", 0_i64.into()),
                ("surface", (Surface::Fairway as i64).into()),
            ])
        };
        object([
            ("launch", event(EventKind::Impact, 0.0, 30.0)),
            (
                "events",
                Variant::Array(Array::new(vec![
                    event(EventKind::Impact, 0.0, 30.0),
                    event(EventKind::Obstacle, 0.5, speed),
                    event(EventKind::Rest, 2.0, 0.0),
                ])),
            ),
            ("touchdowns", Variant::Array(Array::new(Vec::new()))),
            ("times", Variant::PackedFloat64Array(vec![0.0, 0.5, 2.0])),
            (
                "positions",
                Variant::PackedVector3Array(Components {
                    values: vec![[0.0; 3], [0.5, 0.0, 0.0], [later, 0.0, 0.0]],
                    width: FloatWidth::Double,
                }),
            ),
            ("rest_surface", (Surface::Fairway as i64).into()),
        ])
    }

    #[test]
    fn a_first_contact_is_proved_by_its_replay_and_the_shot_from_it() {
        let limits = Layer::for_fixture(std::path::Path::new(""), "physics/strokes").unwrap();
        let (reference, core) = (contact_shot(4.49, 2.0), contact_shot(4.48, 2.0));
        assert!(verify_response(&reference, &core, &limits, 1.0, |_| Err("none".into())).is_err());
        let contact = |speed: Real| FirstEvent {
            kind: EventKind::Obstacle,
            time_s: 0.5,
            position: Vec3::new(0.5, 0.0, 0.0),
            velocity: Vec3::new(speed, 0.0, 0.0),
            spin: Vec3::ZERO,
        };
        let replays = |reference_speed: Real| {
            move |precision| {
                Ok(contact(match precision {
                    Precision::Double => 4.48,
                    Precision::Reference => reference_speed,
                }))
            }
        };
        let resumed = |checkpoint: IntegrationCheckpoint| {
            assert_eq!((checkpoint.event_index, checkpoint.velocity.x), (1, 4.49));
            Ok(contact_shot(4.49, 2.0))
        };
        let proof = verify_first_contact(
            &reference,
            &core,
            &core,
            &limits,
            1.0,
            replays(4.49),
            resumed,
        )
        .unwrap();
        assert_eq!(proof.threshold, "first contact");
        let error = verify_first_contact(
            &reference,
            &core,
            &core,
            &limits,
            1.0,
            replays(4.5),
            resumed,
        )
        .unwrap_err();
        assert!(error.contains("differs from the reference"), "{error}");
        let error = verify_first_contact(
            &reference,
            &core,
            &core,
            &limits,
            1.0,
            replays(4.49),
            |_| Ok(contact_shot(4.49, 2.5)),
        )
        .unwrap_err();
        assert!(error.contains("positions"), "{error}");
        let error = verify_first_contact(
            &reference,
            &core,
            &core,
            &limits,
            1.0,
            |precision| {
                Ok(contact(match precision {
                    Precision::Double => 4.47,
                    Precision::Reference => 4.49,
                }))
            },
            resumed,
        )
        .unwrap_err();
        assert!(error.contains("differs from the core"), "{error}");
        let later = contact_shot(4.49, 2.5);
        let error = verify_first_contact(
            &reference,
            &later,
            &later,
            &limits,
            1.0,
            replays(4.49),
            |_| panic!("a failure after the first contact is not restarted from it"),
        )
        .unwrap_err();
        assert!(error.contains("not a first obstacle contact"), "{error}");
    }

    #[test]
    fn extra_tick_position_still_has_a_row() {
        let reference = shot(false, 0.0);
        let core = shot(true, STEP);
        let limits = Layer::for_fixture(std::path::Path::new(""), "physics/strokes").unwrap();
        let replay = |_| panic!("the aligned trajectory should be checked directly");
        let proof = verify_response(&reference, &core, &limits, 1.0, replay)
            .unwrap()
            .unwrap();
        assert_eq!(proof.threshold, "stop playback tick");
        let mut core = core;
        let Variant::Dict(fields) = &mut core else {
            unreachable!()
        };
        let Some(Variant::PackedVector3Array(positions)) = fields.get_mut("positions") else {
            unreachable!()
        };
        let extra = positions.values.len() - 2;
        positions.values[extra][0] = 100.0;
        assert!(verify_response(&reference, &core, &limits, 1.0, replay).is_err());
    }

    #[test]
    fn stop_replay_checks_rest_and_end_reason() {
        use golf_sim_base::trace::NoProbe;
        use golf_sim_physics::{
            integrator::{self, Options},
            plane::{ConstantAir, PlaneGround},
            values::Launch,
        };

        let ground = PlaneGround::default();
        let air = ConstantAir::new(golf_sim_physics::facade::standard_air());
        let radius = t::BALL.radius_m;
        let speed = t::ROLL_STOP_SPEED - 0.01 * STEP;
        let launch = Launch {
            position: Vec3::new(0.0, radius, 0.0),
            velocity: Vec3::new(speed, 0.0, 0.0),
            spin: Vec3::new(0.0, 0.0, -speed / radius),
            ..Launch::default()
        };
        let options = Options::default();
        let computed = integrator::run(
            &launch,
            &t::BALL,
            &air,
            &ground,
            None,
            options,
            &mut NoProbe,
        );
        let (event_index, roll) = computed
            .events
            .iter()
            .enumerate()
            .find(|(_, event)| event.kind == EventKind::PureRoll)
            .unwrap();
        let replay = |state| {
            let shot = integrator::run_with_checkpoint(
                &launch,
                &t::BALL,
                &air,
                &ground,
                None,
                options,
                state,
            )
            .ok_or("missing roll checkpoint")?;
            Ok(super::super::shot_snapshot(&shot))
        };
        let speed = t::ROLL_STOP_SPEED + 0.01 * STEP;
        let state = IntegrationCheckpoint {
            event_index,
            kind: EventKind::PureRoll,
            time_s: roll.time_s,
            position: roll.position,
            velocity: Vec3::new(speed, 0.0, 0.0),
            spin: Vec3::new(0.0, 0.0, -speed / radius),
        };
        let expected = replay(state).unwrap();
        let computed = super::super::shot_snapshot(&computed);
        let limits = Layer::for_fixture(std::path::Path::new(""), "physics/strokes").unwrap();
        assert!(check_initial_rounding(&expected, &computed, |_| Err("unused".into())).is_ok());
        let proof = verify_response(&expected, &computed, &limits, 1.0, replay)
            .unwrap()
            .unwrap();
        assert_eq!(proof.threshold, "stop");

        for (key, wrong) in [
            ("rest_position", vector_variant([100.0, radius, 0.0])),
            ("end_reason", 99_i64.into()),
        ] {
            let mut mutated = expected.clone();
            let Variant::Dict(fields) = &mut mutated else {
                unreachable!()
            };
            *fields.get_mut(key).unwrap() = wrong;
            let error = verify_response(&mutated, &computed, &limits, 1.0, replay).unwrap_err();
            assert!(error.contains(key), "{error}");
        }
    }

    #[test]
    fn a_slow_hop_a_few_steps_off_on_high_ground_is_not_proved() {
        use golf_sim_base::trace::NoProbe;
        use golf_sim_physics::{
            integrator::{self, Options},
            plane::{ConstantAir, PlaneGround},
            samplers::GroundSample,
            values::Launch,
        };

        let height = 330.0;
        let ground = PlaneGround::new(GroundSample::default(), Vec3::new(0.0, height, 0.0));
        let air = ConstantAir::new(golf_sim_physics::facade::standard_air());
        let launch = Launch {
            position: Vec3::new(0.0, height + t::BALL.radius_m, 0.0),
            velocity: Vec3::new(4.0, 2.0, 0.0),
            ..Launch::default()
        };
        let options = Options::default();
        let replay = |state| {
            let shot = integrator::run_with_checkpoint(
                &launch,
                &t::BALL,
                &air,
                &ground,
                None,
                options,
                state,
            )
            .ok_or("missing checkpoint")?;
            Ok(super::super::shot_snapshot(&shot))
        };
        let core = integrator::run(
            &launch,
            &t::BALL,
            &air,
            &ground,
            None,
            options,
            &mut NoProbe,
        );
        let computed = super::super::shot_snapshot(&core);
        let limits = Layer::for_fixture(std::path::Path::new(""), "physics/strokes").unwrap();
        // A reference that left bounce `index` `steps` single-precision steps higher, with
        // `scale_up` times its upward speed, and recorded the bounce as the core plays it, as a
        // rounded record would. It also returns whether a plain restart misses it.
        let reference = |index: usize, steps: Real, scale_up: Real| {
            let event = &core.events[index];
            let mut state = IntegrationCheckpoint {
                event_index: index,
                kind: EventKind::Bounce,
                time_s: event.time_s,
                position: event.position,
                velocity: event.velocity,
                spin: event.spin,
            };
            state.position.y += steps * STEP * height;
            state.velocity.y *= scale_up;
            let mut expected = replay(state).unwrap();
            let Variant::Dict(fields) = &mut expected else {
                unreachable!()
            };
            let Some(Variant::Array(events)) = fields.get_mut("events") else {
                unreachable!()
            };
            let Some(Variant::Dict(bounce)) = events.items.get_mut(index) else {
                unreachable!()
            };
            *bounce.get_mut("position").unwrap() =
                vector_variant([event.position.x, event.position.y, event.position.z]);
            *bounce.get_mut("velocity").unwrap() =
                vector_variant([event.velocity.x, event.velocity.y, event.velocity.z]);
            let restarted = replay(IntegrationCheckpoint {
                position: event.position,
                velocity: event.velocity,
                ..state
            })
            .unwrap();
            let misses = first_failure(&expected, &restarted, "", &limits).is_some();
            (expected, misses)
        };
        let index = (0..core.events.len())
            .find(|&index| {
                core.events[index].kind == EventKind::Bounce && reference(index, 6.0, 1.0).1
            })
            .expect("a bounce whose plain restart misses a 6-step reference");

        // The reference keeps the ball's height in double precision, so a hop that a restart
        // misses by a few single-precision steps of the course height is a real difference.
        let (off, misses) = reference(index, 6.0, 1.0);
        assert!(misses);
        let restarts = std::cell::Cell::new(0);
        let counted = |state| {
            restarts.set(restarts.get() + 1);
            replay(state)
        };
        let error = verify_response(&off, &computed, &limits, 1.0, counted).unwrap_err();
        assert_eq!(
            restarts.get(),
            1,
            "one plain restart and no search of heights"
        );
        assert!(error.starts_with("touchdowns["), "{error}");
        assert!(!error.contains("discrete difference"), "{error}");
    }

    #[test]
    fn a_free_flight_failure_stays_free_flight_before_a_later_stop() {
        let reference = shot(false, 0.0);
        let core = shot(true, 0.1);
        let limits =
            crate::tolerance::Layer::for_fixture(std::path::Path::new(""), "physics/strokes")
                .unwrap();
        let failure = verify_response(&reference, &core, &limits, 1.0, |_| {
            panic!("a free flight failure cannot use a later response")
        })
        .unwrap_err();
        assert!(failure.starts_with("positions[1].y"));
        assert!(failure.contains("free flight"));
    }

    #[test]
    fn the_first_event_is_proved_by_its_replay_at_the_reference_precision() {
        use golf_sim_base::trace::NoProbe;
        use golf_sim_physics::{
            integrator::{self, Options},
            plane::{ConstantAir, PlaneGround},
            samplers::GroundSample,
            values::{Launch, LaunchReadout},
        };

        use super::super::reference_precision::{Flight, first_event};

        let height = 330.0;
        let ground = PlaneGround::new(GroundSample::default(), Vec3::new(0.0, height, 0.0));
        let air = ConstantAir::new(golf_sim_physics::facade::standard_air());
        let at = Vec3::new(950.0, height + 0.03, 550.0);
        let launch = Launch::from_readout(
            &t::BALL,
            at,
            Vec3::new(0.0, 0.0, 1.0),
            LaunchReadout {
                ball_speed_mps: 62.0,
                launch_angle_rad: 0.22,
                spin_rate_rad_s: 400.0,
                ..LaunchReadout::default()
            },
        );
        let options = Options::default();
        let (air, ground) = (&air, &ground);
        let replay_of = |launch: Launch| {
            move |precision| {
                first_event(
                    &Flight {
                        launch: &launch,
                        ball: &t::BALL,
                        air,
                        ground,
                        cup: None,
                        trunks: &[],
                        t0: options.time_s,
                        step_scale: options.step_scale,
                    },
                    precision,
                )
            }
        };
        let core = integrator::run(&launch, &t::BALL, air, ground, None, options, &mut NoProbe);
        assert_eq!(core.events[1].kind, EventKind::Apex);
        let computed = &super::super::shot_snapshot(&core);
        // A reference whose first event is the replay of `launch` at its precision.
        let recorded = |launch: Launch| {
            let event = replay_of(launch)(Precision::Reference).unwrap();
            let mut shot = computed.clone();
            let Variant::Dict(fields) = &mut shot else {
                unreachable!()
            };
            let Some(Variant::Array(events)) = fields.get_mut("events") else {
                unreachable!()
            };
            let Variant::Dict(apex) = &mut events.items[1] else {
                unreachable!()
            };
            let single = |v: Vec3| vector_variant([v.x, v.y, v.z].map(|x| Real::from(x as f32)));
            *apex.get_mut("time_s").unwrap() = event.time_s.into();
            *apex.get_mut("position").unwrap() = single(event.position);
            *apex.get_mut("velocity").unwrap() = single(event.velocity);
            *apex.get_mut("spin").unwrap() = single(event.spin);
            shot
        };
        let expected = recorded(launch);
        let replay = replay_of(launch);
        let failure =
            check_initial_rounding(&expected, computed, |_| Err("no replay".into())).unwrap_err();
        assert!(failure.contains("events[1]"), "{failure}");
        let proof = check_initial_rounding(&expected, computed, replay).unwrap();
        assert!(
            proof.contains("reproduced at the reference's precision"),
            "{proof}"
        );

        let mut faster = launch;
        faster.velocity.y *= 1.0 + 1e-4;
        let mut higher = launch;
        higher.position.y += 8.0 * STEP * higher.position.y;
        for wrong in [faster, higher] {
            let failure = check_initial_rounding(&recorded(wrong), computed, replay).unwrap_err();
            assert!(failure.contains("differs from the reference"), "{failure}");
        }
        let wrong_core = replay_of(faster);
        let failure = check_initial_rounding(&expected, computed, |precision| match precision {
            Precision::Double => wrong_core(precision),
            Precision::Reference => replay(precision),
        })
        .unwrap_err();
        assert!(failure.contains("differs from the core"), "{failure}");
    }

    #[test]
    fn a_stop_a_step_off_is_proved_by_the_roll_at_the_reference_precision() {
        use golf_sim_base::{Surface, trace::NoProbe};
        use golf_sim_physics::{
            facade::standard_air,
            integrator::{self, Options},
            plane::{ConstantAir, PlaneGround},
            samplers::GroundSample,
            values::Launch,
        };

        use super::super::reference_precision::{Grounds, Roll, roll_to_rest};

        let green = GroundSample {
            surface: Surface::Green,
            green_speed_m: 3.048,
            ..GroundSample::default()
        };
        let ground = PlaneGround::new(green, Vec3::ZERO);
        let air = ConstantAir::new(standard_air());
        let limits = Layer::for_fixture(std::path::Path::new(""), "physics/strokes").unwrap();
        let radius = t::BALL.radius_m;
        let roll = |start, precision| {
            roll_to_rest(
                &Roll {
                    ball: &t::BALL,
                    ground: Grounds {
                        reference: &ground,
                        double: &ground,
                    },
                    cup: None,
                    density: golf_sim_physics::air::density(&standard_air()),
                    viscosity: golf_sim_physics::air::viscosity(&standard_air()),
                    step_scale: 1.0,
                    start,
                },
                precision,
            )
        };
        let tail = |shot: &Variant| roll_to_rest_of(shot_fields(shot).unwrap()).unwrap();
        // On a sloped green, with drive along the slope, the double-precision replay is the core's.
        let slope = 0.03_f64;
        let sloped = PlaneGround::new(
            GroundSample {
                normal: Vec3::new(0.0, fm::cos(slope), fm::sin(slope)),
                ..green
            },
            Vec3::ZERO,
        );
        for speed in [-2.5, -1.0, 1.0, 2.5] {
            let launch = Launch {
                position: Vec3::new(0.0, radius / fm::cos(slope), 0.0),
                velocity: Vec3::new(0.0, 0.0, speed),
                spin: Vec3::new(speed / radius, 0.0, 0.0),
                ..Launch::default()
            };
            let shot = integrator::run(
                &launch,
                &t::BALL,
                &air,
                &sloped,
                None,
                Options::default(),
                &mut NoProbe,
            );
            let (start, rest) = tail(&super::super::shot_snapshot(&shot));
            let replayed = roll_to_rest(
                &Roll {
                    ball: &t::BALL,
                    ground: Grounds {
                        reference: &sloped,
                        double: &sloped,
                    },
                    cup: None,
                    density: golf_sim_physics::air::density(&standard_air()),
                    viscosity: golf_sim_physics::air::viscosity(&standard_air()),
                    step_scale: 1.0,
                    start,
                },
                Precision::Double,
            )
            .unwrap();
            assert_eq!(replayed.rest, rest, "speed {speed}");
        }
        // A putt whose roll, replayed at the reference's precision, stops a step from the core's.
        let (computed, reference_rest) = (0..400)
            .find_map(|i| {
                let speed = 2.0 + 0.005 * Real::from(i);
                let launch = Launch {
                    position: Vec3::new(0.0, radius, 0.0),
                    velocity: Vec3::new(0.0, 0.0, -speed),
                    spin: Vec3::new(-speed / radius, 0.0, 0.0),
                    ..Launch::default()
                };
                let shot = integrator::run(
                    &launch,
                    &t::BALL,
                    &air,
                    &ground,
                    None,
                    Options::default(),
                    &mut NoProbe,
                );
                let computed = super::super::shot_snapshot(&shot);
                let (start, rest) = tail(&computed);
                assert_eq!(roll(start, Precision::Double).unwrap().rest, rest);
                let replayed = roll(start, Precision::Reference).unwrap().rest;
                (replayed.time_s != rest.time_s).then_some((computed, replayed))
            })
            .expect("a putt whose stop the reference's rounding moves");
        let recorded = |time_s: Real| {
            let mut shot = computed.clone();
            let Variant::Dict(fields) = &mut shot else {
                unreachable!()
            };
            let Some(Variant::Array(events)) = fields.get_mut("events") else {
                unreachable!()
            };
            let Some(Variant::Dict(rest)) = events.items.last_mut() else {
                unreachable!()
            };
            let point = reference_rest.position;
            *rest.get_mut("time_s").unwrap() = time_s.into();
            *rest.get_mut("position").unwrap() =
                vector_variant([point.x, point.y, point.z].map(|x| Real::from(x as f32)));
            if let Some(Variant::PackedFloat64Array(times)) = fields.get_mut("times") {
                *times.last_mut().unwrap() = time_s;
            }
            shot
        };
        let expected = recorded(reference_rest.time_s);
        let failure = verify_response(&expected, &computed, &limits, 1.0, |_| {
            Err("no restart".into())
        })
        .unwrap_err();
        assert!(failure.contains("stop"), "{failure}");
        verify_stop(&expected, &computed, &computed, None, &limits, roll).unwrap();

        let dt = t::PUTTING_GROUND_DT;
        let late = recorded(reference_rest.time_s + dt);
        let failure = verify_stop(&late, &computed, &computed, None, &limits, roll).unwrap_err();
        assert!(failure.contains("the reference at"), "{failure}");

        let faster = |start: RollStart, precision| {
            roll(
                RollStart {
                    velocity: start.velocity * (1.0 + 1e-4),
                    ..start
                },
                precision,
            )
        };
        let failure = verify_stop(
            &expected,
            &computed,
            &computed,
            None,
            &limits,
            |start, precision| match precision {
                Precision::Double => faster(start, precision),
                Precision::Reference => roll(start, precision),
            },
        )
        .unwrap_err();
        assert!(failure.contains("double precision"), "{failure}");

        let mut moved = expected.clone();
        if let Variant::Dict(fields) = &mut moved
            && let Some(Variant::PackedVector3Array(points)) = fields.get_mut("positions")
        {
            points.values[2][2] += 0.1;
        }
        let failure = verify_stop(&moved, &computed, &computed, None, &limits, roll).unwrap_err();
        assert!(failure.contains("before the rest"), "{failure}");

        // A recorded double start replaces the event's single-precision position as the start of
        // the replay at the reference's precision, and must round to that position.
        let (start, _) = tail(&expected);
        let single = |x: Real| Real::from(x as f32);
        let rounded_start = Vec3::new(
            single(start.position.x),
            single(start.position.y),
            single(start.position.z),
        );
        assert_ne!(rounded_start, start.position, "the start needs rounding");
        let mut rounded = expected.clone();
        if let Variant::Dict(fields) = &mut rounded
            && let Some(Variant::Array(events)) = fields.get_mut("events")
            && let Some(Variant::Dict(pure_roll)) = events.items.iter_mut().rev().nth(1)
        {
            *pure_roll.get_mut("position").unwrap() =
                vector_variant([rounded_start.x, rounded_start.y, rounded_start.z]);
        }
        let from_recorded_start = |from: RollStart, precision| {
            if precision == Precision::Reference && from.position != start.position {
                return Err("not the recorded start".to_owned());
            }
            roll(from, precision)
        };
        let failure = verify_stop(
            &rounded,
            &computed,
            &computed,
            None,
            &limits,
            from_recorded_start,
        )
        .unwrap_err();
        assert!(failure.contains("not the recorded start"), "{failure}");
        verify_stop(
            &rounded,
            &computed,
            &computed,
            Some(start.position),
            &limits,
            from_recorded_start,
        )
        .unwrap();
        let elsewhere = start.position + Vec3::new(1e-3, 0.0, 0.0);
        let failure = verify_stop(
            &rounded,
            &computed,
            &computed,
            Some(elsewhere),
            &limits,
            roll,
        )
        .unwrap_err();
        assert!(failure.contains("does not round"), "{failure}");
    }

    #[test]
    fn a_recorded_pure_roll_start_reads_as_three_numbers() {
        let case = |value: Variant| Dict::new(vec![("pure_roll_from".into(), value)]);
        assert_eq!(recorded_roll_from(&Dict::default()), Ok(None));
        assert_eq!(
            recorded_roll_from(&case(Variant::PackedFloat64Array(vec![1.0, 2.0, 3.0]))),
            Ok(Some(Vec3::new(1.0, 2.0, 3.0)))
        );
        assert!(recorded_roll_from(&case(Variant::PackedFloat64Array(vec![1.0]))).is_err());
        assert!(recorded_roll_from(&case(Variant::Nil)).is_err());
    }

    mod touchdown_tick {
        use golf_sim_base::{Vec2, trace::NoProbe};
        use golf_sim_physics::{
            facade::standard_air,
            integrator::{self, Options},
            plane::{ConstantAir, PlaneGround},
            samplers::{GroundSample, GroundSampler},
            values::{Launch, ShotResult, Zone},
        };

        use super::super::super::reference_precision::{Flight, touchdown};
        use super::*;

        fn launch(up: Real) -> Launch {
            Launch {
                position: Vec3::new(0.0, t::BALL.radius_m, 0.0),
                velocity: Vec3::new(4.0, up, 3.0),
                spin: Vec3::new(-30.0, 0.0, 40.0),
                ..Launch::default()
            }
        }

        fn flat() -> PlaneGround {
            PlaneGround::new(GroundSample::default(), Vec3::ZERO)
        }

        fn shot(launch: &Launch, ground: &PlaneGround) -> ShotResult {
            let air = ConstantAir::new(standard_air());
            integrator::run(
                launch,
                &t::BALL,
                &air,
                ground,
                None,
                Options::default(),
                &mut NoProbe,
            )
        }

        fn replay(
            launch: &Launch,
            ground: &dyn GroundSampler,
            start: FlightStart,
        ) -> Result<ReplayedTouchdown, String> {
            let air = ConstantAir::new(standard_air());
            let flight = Flight {
                launch,
                ball: &t::BALL,
                air: &air,
                ground,
                cup: None,
                trunks: &[],
                t0: 0.0,
                step_scale: 1.0,
            };
            touchdown(&flight, start, Precision::Double)
        }

        fn bounce(shot: &ShotResult, index: usize) -> FlightStart {
            let bounce = shot
                .events
                .iter()
                .find(|event| {
                    event.kind == EventKind::Bounce && event.time_s == shot.touchdowns[index].time_s
                })
                .expect("the touchdown bounces");
            FlightStart::Bounce {
                time_s: bounce.time_s,
                position: bounce.position,
                velocity: bounce.velocity,
                spin: bounce.spin,
            }
        }

        /// The flight to touchdown `index` of the launch `up` over a flat ground, replayed in
        /// double precision from its own start.
        fn landing(up: Real, index: usize) -> ReplayedTouchdown {
            let launch = launch(up);
            let start = match index {
                0 => FlightStart::Launch,
                _ => bounce(&shot(&launch, &flat()), index - 1),
            };
            replay(&launch, &flat(), start).unwrap()
        }

        /// Two upward launch speeds whose touchdown `index` lies on either side of the end of one
        /// flight step, less than `gap` seconds apart.
        fn straddling(index: usize, gap: Real) -> (Real, Real) {
            let (mut low, mut high) = (9.0, 9.5);
            loop {
                let (early, late) = (landing(low, index), landing(high, index));
                assert!(early.steps < late.steps);
                if early.steps + 1 == late.steps && late.time_s - early.time_s < gap {
                    return (low, high);
                }
                let middle = 0.5 * (low + high);
                if landing(middle, index).steps == early.steps {
                    low = middle;
                } else {
                    high = middle;
                }
            }
        }

        /// The recorded shots of two launches, the first standing for the reference.
        struct Pair {
            reference: Launch,
            core: Launch,
            expected: Variant,
            computed: Variant,
        }

        impl Pair {
            fn new(reference: Real, core: Real, ground: &PlaneGround) -> Self {
                let (reference, core) = (launch(reference), launch(core));
                Self {
                    reference,
                    core,
                    expected: super::super::super::shot_snapshot(&shot(&reference, ground)),
                    computed: super::super::super::shot_snapshot(&shot(&core, ground)),
                }
            }

            fn replays(
                &self,
            ) -> impl Fn(FlightStart, Precision) -> Result<ReplayedTouchdown, String> + '_
            {
                move |start, precision| match precision {
                    Precision::Reference => replay(&self.reference, &flat(), start),
                    Precision::Double => replay(&self.core, &flat(), start),
                }
            }

            fn verify(&self, expected: &Variant) -> Result<VerifiedResponse, String> {
                self.verify_with(expected, self.replays())
            }

            fn verify_with(
                &self,
                expected: &Variant,
                replays: impl Fn(FlightStart, Precision) -> Result<ReplayedTouchdown, String>,
            ) -> Result<VerifiedResponse, String> {
                verify_touchdown_tick(
                    expected,
                    &self.computed,
                    &self.computed,
                    &limits(),
                    1.0,
                    replays,
                )
            }
        }

        fn limits() -> Layer {
            Layer::for_fixture(std::path::Path::new(""), "physics/strokes").unwrap()
        }

        /// A change to a replayed touchdown.
        type Change = fn(ReplayedTouchdown) -> ReplayedTouchdown;

        /// `value` moved `count` single-precision steps at its scale along x.
        fn steps(count: Real) -> impl Fn(Vec3) -> Vec3 {
            move |value| {
                let scale = [value.x, value.y, value.z]
                    .iter()
                    .fold(1.0, |largest: Real, component| largest.max(component.abs()));
                value + Vec3::new(count * STEP * scale, 0.0, 0.0)
            }
        }

        fn samples(shot: &Variant) -> Vec<Real> {
            Playback::read(shot).unwrap().times.to_vec()
        }

        /// `shot` with a playback sample at `time` and `position` inserted as sample `index`.
        fn with_sample(shot: &Variant, index: usize, time: Real, position: [Real; 3]) -> Variant {
            let mut shot = shot.clone();
            let Variant::Dict(fields) = &mut shot else {
                panic!("a shot is a dictionary");
            };
            if let Some(Variant::PackedFloat64Array(times)) = fields.get_mut("times") {
                times.insert(index, time);
            }
            if let Some(Variant::PackedVector3Array(points)) = fields.get_mut("positions") {
                points.values.insert(index, position);
            }
            shot
        }

        #[test]
        fn the_double_replay_is_the_cores_touchdown_from_a_launch_and_from_a_bounce() {
            let sloped =
                PlaneGround::sloped(GroundSample::default(), Vec3::new(1.0, 0.0, 2.0), 0.08);
            let mut bounces = 0;
            for ground in [&flat(), &sloped] {
                for up in [6.0, 9.5, 14.0, 21.0] {
                    let launch = launch(up);
                    let shot = shot(&launch, ground);
                    let first = replay(&launch, ground, FlightStart::Launch).unwrap();
                    let recorded = shot.touchdowns[0];
                    assert_eq!(
                        (first.time_s, first.position, first.velocity),
                        (recorded.time_s, recorded.position, recorded.velocity),
                        "launch up {up}"
                    );
                    for index in 1..shot.touchdowns.len() {
                        let next = replay(&launch, ground, bounce(&shot, index - 1)).unwrap();
                        let recorded = shot.touchdowns[index];
                        assert_eq!(
                            (next.time_s, next.position, next.velocity),
                            (recorded.time_s, recorded.position, recorded.velocity),
                            "launch up {up}, touchdowns[{index}]"
                        );
                        bounces += 1;
                    }
                }
            }
            assert!(bounces > 4, "the launches bounce");
        }

        #[test]
        fn a_flight_starts_at_the_launch_or_at_the_bounce_before_its_touchdown() {
            let launch = launch(9.25);
            let result = shot(&launch, &flat());
            assert!(result.touchdowns.len() > 3, "three bounces");
            let snapshot = super::super::super::shot_snapshot(&result);
            let fields = shot_fields(&snapshot).unwrap();
            assert_eq!(flight_start(fields, 0), Ok(FlightStart::Launch));
            for index in 1..=3 {
                assert_eq!(
                    flight_start(fields, index),
                    Ok(bounce(&result, index - 1)),
                    "touchdowns[{index}]"
                );
            }

            // A boundary crossed between the first bounce and the next touchdown.
            let (from, to) = (result.touchdowns[0].position, result.touchdowns[1].position);
            let mut zoned = flat();
            zoned.add_zone(
                Vec2::new(0.5 * (from.x + to.x), -100.0),
                Vec2::new(100.0, 100.0),
                Zone::PenaltyArea,
            );
            let snapshot = super::super::super::shot_snapshot(&shot(&launch, &zoned));
            let fields = shot_fields(&snapshot).unwrap();
            assert_eq!(flight_start(fields, 0), Ok(FlightStart::Launch));
            let refusal = flight_start(fields, 1).unwrap_err();
            assert!(refusal.contains("an event of kind"), "{refusal}");
        }

        #[test]
        fn the_replay_refuses_a_ground_it_cannot_mirror() {
            struct Bowl(PlaneGround);
            impl GroundSampler for Bowl {
                fn sample_ground(&self, x: Real, z: Real) -> GroundSample {
                    GroundSample {
                        height_m: 0.002 * x * x,
                        normal: Vec3::new(-0.004 * x, 1.0, 0.0).normalized(),
                        ..self.0.sample_ground(x, z)
                    }
                }
            }
            let launch = launch(9.25);
            let refusal = replay(&launch, &Bowl(flat()), FlightStart::Launch).unwrap_err();
            assert!(refusal.contains("not planar"), "{refusal}");

            let landing = replay(&launch, &flat(), FlightStart::Launch)
                .unwrap()
                .position;
            let mut trunked = flat();
            trunked.add_trunk(Vec2::new(0.5 * landing.x, 0.5 * landing.z), 0.3, 30.0);
            let refusal = replay(&launch, &trunked, FlightStart::Launch).unwrap_err();
            assert!(refusal.contains("an obstacle"), "{refusal}");
        }

        #[test]
        fn a_landing_either_side_of_a_step_end_is_proved_by_its_replays_and_aligned_samples() {
            let (early, late) = straddling(0, 2e-6);
            // The shot that lands just before a step's end stands for the reference.
            let pair = Pair::new(early, late, &flat());
            let failure = verify_response(&pair.expected, &pair.computed, &limits(), 1.0, |_| {
                Err("no restart".into())
            })
            .unwrap_err();
            assert!(failure.contains("times["), "{failure}");
            let proof = pair.verify(&pair.expected).unwrap();
            assert_eq!(proof.threshold, "touchdown tick");
            assert!(failure.starts_with(&proof.first_over_bound), "{failure}");
            // The core's shot leaves the step's end recorded; the reference's catches up later.
            assert_eq!(samples(&pair.expected).len(), samples(&pair.computed).len());

            let altered = |change: Change| {
                let replays = pair.replays();
                move |start, precision| {
                    let touchdown = replays(start, precision)?;
                    Ok(match precision {
                        Precision::Reference => change(touchdown),
                        Precision::Double => touchdown,
                    })
                }
            };
            let changes: [(Change, Option<&str>); 6] = [
                (
                    |touchdown| ReplayedTouchdown {
                        time_s: touchdown.time_s + t::FLIGHT_DT,
                        steps: touchdown.steps + 1,
                        step_end_s: touchdown.step_end_s + t::FLIGHT_DT,
                        ..touchdown
                    },
                    Some("touches down at"),
                ),
                (
                    |touchdown| ReplayedTouchdown {
                        steps: touchdown.steps + 1,
                        ..touchdown
                    },
                    Some("whole flight steps"),
                ),
                (
                    |touchdown| ReplayedTouchdown {
                        position: steps(5.0)(touchdown.position),
                        ..touchdown
                    },
                    Some("touches down elsewhere"),
                ),
                (
                    |touchdown| ReplayedTouchdown {
                        velocity: steps(5.0)(touchdown.velocity),
                        ..touchdown
                    },
                    Some("at another velocity"),
                ),
                (
                    |touchdown| ReplayedTouchdown {
                        position: steps(3.0)(touchdown.position),
                        ..touchdown
                    },
                    None,
                ),
                (
                    |touchdown| ReplayedTouchdown {
                        velocity: steps(3.0)(touchdown.velocity),
                        ..touchdown
                    },
                    None,
                ),
            ];
            for (change, refusal) in changes {
                let result = pair.verify_with(&pair.expected, altered(change));
                match refusal {
                    Some(refusal) => {
                        let error = result.unwrap_err();
                        assert!(error.contains(refusal), "{error}");
                    }
                    None => assert!(result.is_ok(), "{result:?}"),
                }
            }
            let one = |up: Real| move |start, _| replay(&launch(up), &flat(), start);
            for (replays, refusal) in [
                (one(late), "touches down at"),
                (one(early), "differs from the core's"),
            ] {
                let error = pair.verify_with(&pair.expected, replays).unwrap_err();
                assert!(error.contains(refusal), "{error}");
            }

            let mut moved = pair.expected.clone();
            if let Variant::Dict(fields) = &mut moved
                && let Some(Variant::PackedVector3Array(points)) = fields.get_mut("positions")
            {
                let late_sample = points.values.len() - 3;
                points.values[late_sample][0] += 0.1;
            }
            let error = pair.verify(&moved).unwrap_err();
            assert!(error.contains("aligned at touchdowns[0]"), "{error}");
        }

        #[test]
        fn a_landing_the_reference_carries_past_a_step_end_is_proved_too() {
            let (early, late) = straddling(0, 2e-6);
            let pair = Pair::new(late, early, &flat());
            let proof = pair.verify(&pair.expected).unwrap();
            assert_eq!(proof.threshold, "touchdown tick");
        }

        #[test]
        fn a_sample_that_cannot_be_the_catch_up_is_refused() {
            let (early, late) = straddling(0, 2e-6);
            let pair = Pair::new(early, late, &flat());
            // The reference's shot without its catch-up sample: the one sample of its own that
            // lies a ground step from every sample of the core's, where the rest lie microseconds
            // from one.
            let core = samples(&pair.computed);
            let unmatched: Vec<usize> = samples(&pair.expected)
                .iter()
                .enumerate()
                .filter(|(_, a)| core.iter().all(|b| (*a - b).abs() > 1e-4))
                .map(|(index, _)| index)
                .collect();
            let [catch_up] = unmatched[..] else {
                panic!("one catch-up sample, not {unmatched:?}");
            };
            let lagging = without_sample(&pair.expected, catch_up).unwrap();
            let times = samples(&lagging);
            let positions = |index: usize| match shot_fields(&lagging).unwrap().get("positions") {
                Some(Variant::PackedVector3Array(points)) => points.values[index],
                _ => panic!("a shot has positions"),
            };
            let result = shot(&launch(early), &flat());
            let after = |time: Real| times.iter().position(|&stamp| stamp > time).unwrap();

            // A sample in the flight after the first bounce, half an interval before its
            // neighbour.
            let (bounced, next) = (result.touchdowns[0].time_s, result.touchdowns[1].time_s);
            let flying = after(bounced + 2.0 * t::SAMPLE_INTERVAL_S);
            assert!(times[flying] < next, "the sample is in flight");
            let midpoint =
                |a: [Real; 3], b: [Real; 3]| std::array::from_fn(|i| 0.5 * (a[i] + b[i]));
            let in_flight = with_sample(
                &lagging,
                flying,
                0.5 * (times[flying - 1] + times[flying]),
                midpoint(positions(flying - 1), positions(flying)),
            );

            // A sample on the ground, half an interval after the one it comes before.
            let rolling = result
                .events
                .iter()
                .find(|event| event.kind == EventKind::PureRoll)
                .unwrap()
                .time_s;
            let grounded = after(rolling + t::SAMPLE_INTERVAL_S);
            assert!(grounded + 1 < times.len(), "the sample is before the rest");
            let backward = with_sample(
                &lagging,
                grounded,
                times[grounded] + 0.5 * t::SAMPLE_INTERVAL_S,
                positions(grounded),
            );

            for shot in [in_flight, backward] {
                let error = pair.verify(&shot).unwrap_err();
                assert!(error.contains("aligned at touchdowns[0]"), "{error}");
            }
        }

        #[test]
        fn a_first_failure_away_from_the_playback_samples_is_refused() {
            let (early, late) = straddling(0, 2e-6);
            let pair = Pair::new(early, late, &flat());
            let mut moved = pair.expected.clone();
            if let Variant::Dict(fields) = &mut moved
                && let Some(Variant::Array(events)) = fields.get_mut("events")
                && let Some(Variant::Dict(apex)) = events.items.iter_mut().find(|event| {
                    event.as_dict().and_then(|fields| code(fields, "kind"))
                        == Some(EventKind::Apex as i64)
                })
                && let Some(Variant::Vector3(position)) = apex.get_mut("position")
            {
                position.values[0] += 0.1;
            }
            let error = pair.verify(&moved).unwrap_err();
            assert!(error.contains("not a playback sample"), "{error}");
        }

        #[test]
        fn a_boundary_crossed_on_the_flight_refuses_the_proof() {
            let (early, late) = straddling(0, 2e-6);
            let mut zoned = flat();
            zoned.add_zone(
                Vec2::new(2.0, -100.0),
                Vec2::new(3.0, 100.0),
                Zone::PenaltyArea,
            );
            let pair = Pair::new(early, late, &zoned);
            let error = pair.verify(&pair.expected).unwrap_err();
            assert!(error.contains("an event of kind"), "{error}");
        }

        #[test]
        fn a_bounce_either_side_of_a_step_end_is_proved_when_the_bounces_before_agree() {
            let (early, late) = straddling(1, 4e-7);
            let pair = Pair::new(early, late, &flat());
            let proof = pair.verify(&pair.expected).unwrap();
            assert_eq!(proof.threshold, "touchdown tick");

            // The reference's bounce moved in one field past rounding of the core's, its time with
            // its touchdown's.
            let bounced = landing(early, 0).time_s;
            let moved = |field: &str| {
                let mut shot = pair.expected.clone();
                let Variant::Dict(fields) = &mut shot else {
                    panic!("a shot is a dictionary");
                };
                for key in ["events", "touchdowns"] {
                    let Some(Variant::Array(items)) = fields.get_mut(key) else {
                        panic!("a shot has {key}");
                    };
                    for item in &mut items.items {
                        let Variant::Dict(item) = item else { continue };
                        let bounce = key == "touchdowns"
                            || code(item, "kind") == Some(EventKind::Bounce as i64);
                        if !bounce || time(item) != Some(bounced) {
                            continue;
                        }
                        match item.get_mut(field).unwrap() {
                            Variant::Vector3(point) if key == "events" => {
                                let [x, y, z] = point.values;
                                let moved = steps(10.0)(Vec3::new(x, y, z));
                                point.values = [moved.x, moved.y, moved.z];
                            }
                            Variant::Float(_) => {
                                *item.get_mut(field).unwrap() = Variant::from(bounced + 2e-6);
                            }
                            _ => {}
                        }
                    }
                }
                shot
            };
            for field in ["time_s", "position", "velocity"] {
                let error = pair.verify(&moved(field)).unwrap_err();
                assert!(
                    error.contains("differ by more than rounding"),
                    "{field}: {error}"
                );
            }

            // Launches that part further keep the straddle, but bounce more than a rounding
            // apart before it.
            let margin = 5e-5;
            let (early, late) = (early - margin, late + margin);
            assert_eq!(landing(early, 1).steps + 1, landing(late, 1).steps);
            let apart = landing(late, 0).time_s - landing(early, 0).time_s;
            assert!(apart > TIME_BOUND, "{apart}");
            let pair = Pair::new(early, late, &flat());
            let error = pair.verify(&pair.expected).unwrap_err();
            assert!(error.contains("differ by more than rounding"), "{error}");
        }
    }
}
