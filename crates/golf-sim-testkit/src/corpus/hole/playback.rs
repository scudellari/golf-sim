use golf_sim_base::{
    Real, Surface, Vec3,
    corpus::{self, Tolerance},
    variant::{Array, Dict, Variant},
};
use golf_sim_physics::{
    tunables,
    values::{EndReason, EventKind, Zone},
};

const POSITION_M: Real = 0.05;
/// The most a ball's lie lifts it above or sinks it below the ground it is put on: a sit up in
/// rough, a ball down in sand or a divot, on a slope.
const LIE_SNAP_M: Real = 0.03;
const EVENT_TIME_S: Real = 1e-3;

struct PlaybackSamples<'a> {
    times: &'a [Real],
    finish: Real,
    positions: &'a golf_sim_base::variant::Components<Vec<[Real; 3]>>,
    events: &'a Array,
}

impl<'a> PlaybackSamples<'a> {
    fn read(playback: &'a Dict) -> Result<Self, String> {
        let Some(Variant::PackedFloat64Array(times)) = playback.get("times") else {
            return Err("times: expected PackedFloat64Array".into());
        };
        let increasing = "times: expected increasing finite playback times";
        let Some(&finish) = times.last() else {
            return Err(increasing.into());
        };
        if times.iter().any(|time| !time.is_finite())
            || times
                .windows(2)
                .any(|pair| matches!(pair, &[before, after] if before >= after))
        {
            return Err(increasing.into());
        }
        let Some(Variant::PackedVector3Array(positions)) = playback.get("positions") else {
            return Err("positions: expected PackedVector3Array".into());
        };
        if times.len() != positions.values.len() {
            return Err("positions: expected one position per time".into());
        }
        if positions
            .values
            .iter()
            .flatten()
            .any(|value| !value.is_finite())
        {
            return Err("positions: expected finite playback positions".into());
        }
        let Some(Variant::Array(events)) = playback.get("events") else {
            return Err("events: expected array".into());
        };
        Ok(Self {
            times,
            finish,
            positions,
            events,
        })
    }

    fn point(&self, index: usize) -> Option<Vec3> {
        let &[x, y, z] = self.positions.values.get(index)?;
        Some(Vec3::new(x, y, z))
    }

    fn event_position(&self, time: Real, kind: i64) -> Option<Vec3> {
        let i = self.times.partition_point(|&t| t < time);
        if self.times.get(i) == Some(&time) {
            return self.point(i);
        }
        // Apex is estimated inside a flight step and does not emit a playback sample.
        if kind != EventKind::Apex as i64 || i == 0 {
            return None;
        }
        let (&before, &after) = (self.times.get(i - 1)?, self.times.get(i)?);
        Some(
            self.point(i - 1)?
                .lerp(self.point(i)?, (time - before) / (after - before)),
        )
    }
}

pub(in crate::corpus) fn validate_recorded_playback(playback: &Dict) -> Result<(), String> {
    visit_fields(playback, "", |key, path, _| {
        matches!(
            key,
            "launch"
                | "times"
                | "positions"
                | "events"
                | "touchdowns"
                | "end_reason"
                | "rest_position"
                | "rest_surface"
                | "embedded"
        )
        .then_some(())
        .ok_or_else(|| unclassified(path))
    })?;
    let samples = PlaybackSamples::read(playback)?;
    let rest = point(playback, "rest_position").ok_or("rest_position: expected finite Vector3")?;
    let end = int(playback, "end_reason").ok_or("end_reason: expected integer")?;
    let finish = samples.finish;
    let final_index = samples.times.len() - 1;
    if finish > tunables::MAX_SHOT_TIME_S + EVENT_TIME_S {
        return Err(format!(
            "times[{final_index}]: exceeds the recorded shot time limit"
        ));
    }
    let missing = |index: usize| format!("positions[{index}]: missing playback position");
    let last = samples
        .point(final_index)
        .ok_or_else(|| missing(final_index))?;
    let launch = playback
        .get("launch")
        .and_then(Variant::as_dict)
        .ok_or("launch: expected dictionary")?;
    let first_sample = samples.point(0).ok_or_else(|| missing(0))?;
    let launch_position =
        point(launch, "position").ok_or("launch.position: expected finite Vector3")?;
    if samples.times.first() != Some(&0.0) || (launch_position - first_sample).length() > POSITION_M
    {
        return Err("launch.position differs from initial playback sample at times[0]".into());
    }
    // A timeout projects the rest down to the ground below the final ball centre.
    let last = if end == EndReason::Timeout as i64 {
        Vec3::new(last.x, rest.y, last.z)
    } else {
        last
    };
    if (last - rest).length() > POSITION_M {
        return Err("rest_position differs from final playback sample".into());
    }
    let Some(Variant::Array(touchdowns)) = playback.get("touchdowns") else {
        return Err("touchdowns: expected array".into());
    };
    let mut terminal = None;
    let mut launch_events = 0;
    let mut landing_events = 0;
    for (name, rows) in [("events", samples.events), ("touchdowns", touchdowns)] {
        let mut previous = 0.0;
        for (i, row) in rows.items.iter().enumerate() {
            let path = format!("{name}[{i}]");
            let row = row
                .as_dict()
                .ok_or_else(|| format!("{path}: expected dictionary"))?;
            let time = number(row, "time_s")
                .filter(|&t| t.is_finite() && t >= previous && t <= finish)
                .ok_or_else(|| format!("{path}.time_s: expected ordered finite playback time"))?;
            previous = time;
            int(row, "surface")
                .filter(|&n| (0..Surface::ALL.len() as i64).contains(&n))
                .ok_or_else(|| format!("{path}.surface: unknown surface"))?;
            let finite = |field| {
                point(row, field).ok_or_else(|| format!("{path}.{field}: expected finite Vector3"))
            };
            let position = finite("position")?;
            let velocity = finite("velocity")?;
            let fields: &[&str] = if name == "events" {
                let kind = int(row, "kind")
                    .filter(|&kind| (0..=EventKind::CupEntry as i64).contains(&kind))
                    .ok_or_else(|| format!("{path}.kind: unknown event kind"))?;
                int(row, "zone")
                    .filter(|&zone| (0..=Zone::OutOfBounds as i64).contains(&zone))
                    .ok_or_else(|| format!("{path}.zone: unknown zone"))?;
                let spin = finite("spin")?;
                if kind == EventKind::Rest as i64 {
                    for (field, value) in [("velocity", velocity), ("spin", spin)] {
                        if value != Vec3::ZERO {
                            return Err(format!("{path}.{field}: Rest must have zero {field}"));
                        }
                    }
                }
                if let Some(reason) = match kind {
                    n if n == EventKind::Rest as i64 => Some(EndReason::Rest),
                    n if n == EventKind::Holed as i64 => Some(EndReason::Holed),
                    _ => None,
                } {
                    if time != finish {
                        return Err(format!(
                            "{path}.time_s: terminal event differs from final playback time"
                        ));
                    }
                    if end != reason as i64 || terminal.replace(kind).is_some() {
                        return Err(format!(
                            "{path}.kind: terminal event disagrees with end_reason"
                        ));
                    }
                }
                let sample = samples
                    .event_position(time, kind)
                    .ok_or_else(|| format!("{path}.time_s: no matching playback sample"))?;
                if (position - sample).length() > POSITION_M {
                    return Err(format!("{path}.position differs from playback sample"));
                }
                if time == finish
                    && matches!(end, n if (0..=EndReason::Water as i64).contains(&n))
                    && (position - rest).length() > POSITION_M
                {
                    return Err(format!("{path}.position differs from rest_position"));
                }
                if kind == EventKind::Impact as i64 || kind == EventKind::Release as i64 {
                    launch_events += 1;
                    if i != 0 || launch_events > 1 {
                        return Err(format!("{path}.kind: expected one initial launch event"));
                    }
                    if time != 0.0 {
                        return Err(format!(
                            "{path}.time_s: launch event must occur at time zero"
                        ));
                    }
                    for field in ["velocity", "spin"] {
                        if row
                            .get(field)
                            .zip(launch.get(field))
                            .is_none_or(|(a, b)| corpus::first_difference(a, b).is_some())
                        {
                            return Err(format!("{path}.{field} differs from launch.{field}"));
                        }
                    }
                    if !launch_event_position_holds(launch, kind, position) {
                        return Err(format!("{path}.position differs from launch.position"));
                    }
                }
                if kind == EventKind::Landing as i64 || kind == EventKind::Bounce as i64 {
                    let landing = kind == EventKind::Landing as i64;
                    landing_events += usize::from(landing);
                    if landing_events > 1 {
                        return Err(format!("{path}.kind: duplicate first landing"));
                    }
                    let touch = if landing {
                        touchdowns.items.first().and_then(Variant::as_dict)
                    } else {
                        touchdowns
                            .items
                            .iter()
                            .filter_map(Variant::as_dict)
                            .find(|touch| number(touch, "time_s") == Some(time))
                    }
                    .ok_or_else(|| format!("{path}.time_s: no matching touchdown"))?;
                    for field in ["time_s", "position", "surface"]
                        .into_iter()
                        .chain(landing.then_some("velocity"))
                    {
                        if row
                            .get(field)
                            .zip(touch.get(field))
                            .is_none_or(|(a, b)| corpus::first_difference(a, b).is_some())
                        {
                            return Err(format!("{path}.{field} differs from its touchdown"));
                        }
                    }
                }
                &[
                    "kind", "time_s", "position", "velocity", "spin", "surface", "zone",
                ]
            } else {
                finite("contact_point")?;
                number(row, "depth_m")
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .ok_or_else(|| format!("{path}.depth_m: expected finite nonnegative number"))?;
                &[
                    "time_s",
                    "position",
                    "contact_point",
                    "velocity",
                    "depth_m",
                    "surface",
                ]
            };
            visit_fields(row, &path, |key, path, _| {
                fields
                    .contains(&key)
                    .then_some(())
                    .ok_or_else(|| unclassified(path))
            })?;
        }
    }
    if launch_events == 0 {
        return Err("events[0].kind: missing initial launch event".into());
    }
    if !touchdowns.items.is_empty() && landing_events == 0 {
        return Err("events: missing the landing event for the first touchdown".into());
    }
    if (0..=EndReason::Holed as i64).contains(&end) && terminal.is_none() {
        return Err("end_reason: missing terminal event at final playback time".into());
    }
    if !matches!(playback.get("embedded"), Some(Variant::Bool(false))) {
        return Err("embedded: the recorded integrator leaves this field false".into());
    }
    Ok(())
}

/// The launch event sits at the launch position, except that a ball which starts on the ground
/// is put on it before its strike: then only its height differs, by no more than a lie lifts or
/// sinks the ball, and the sample check holds it to the playback. A drop is never put on the
/// ground.
fn launch_event_position_holds(launch: &Dict, kind: i64, position: Vec3) -> bool {
    point(launch, "position").is_some_and(|start| {
        start == position
            || (kind == EventKind::Impact as i64
                && start.x == position.x
                && start.z == position.z
                && (start.y - position.y).abs() <= LIE_SNAP_M)
    })
}

fn point(fields: &Dict, key: &str) -> Option<Vec3> {
    let Variant::Vector3(point) = fields.get(key)? else {
        return None;
    };
    let [x, y, z] = point.values;
    let point = Vec3::new(x, y, z);
    point.is_finite().then_some(point)
}

pub(in crate::corpus) fn visit_fields(
    dict: &Dict,
    parent: &str,
    mut visit: impl FnMut(&str, &str, &Variant) -> Result<(), String>,
) -> Result<(), String> {
    for (i, (key, value)) in dict.entries().iter().enumerate() {
        let key = key
            .as_str()
            .ok_or_else(|| format!("{parent}[key {i}]: expected string key"))?;
        let path = if parent.is_empty() {
            key.to_owned()
        } else {
            format!("{parent}.{key}")
        };
        if dict
            .entries()
            .iter()
            .take(i)
            .any(|(previous, _)| previous.as_str() == Some(key))
        {
            return Err(format!("{path}: duplicate field"));
        }
        if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return Err(unclassified(&path));
        }
        visit(key, &path, value)?;
    }
    Ok(())
}

pub(in crate::corpus) fn unclassified(path: &str) -> String {
    format!("{path}: unclassified recorded field")
}

pub(in crate::corpus) fn compare_playback(
    reference: &Variant,
    actual: &Variant,
) -> Result<(), String> {
    if let Some(path) = corpus::first_difference_with(reference, actual, |path| {
        let numeric_path = path
            .rsplit_once('.')
            .filter(|(_, axis)| matches!(*axis, "x" | "y" | "z"))
            .map_or(path, |(field, _)| field);
        let (absolute, relative) = if numeric_path.starts_with("positions[")
            || matches!(
                numeric_path.rsplit('.').next(),
                Some("position" | "rest_position" | "contact_point")
            ) {
            (POSITION_M, 0.0)
        } else if path.starts_with("times[") {
            (0.01, 0.0)
        } else if path.ends_with(".time_s") {
            (EVENT_TIME_S, 0.0)
        } else if numeric_path.ends_with(".velocity") {
            (1e-3, 1e-4)
        } else if numeric_path.ends_with(".spin") {
            (
                if path.starts_with("launch.") {
                    0.01
                } else {
                    0.05
                },
                1e-4,
            )
        } else if path.ends_with(".depth_m") {
            (1e-4, 0.0)
        } else if path.starts_with("launch.") && !matches!(path, "launch.valid" | "launch.contact")
        {
            (1e-6, 1e-5)
        } else {
            return None;
        };
        Some(Tolerance { absolute, relative })
    }) {
        return Err(format!("{path}: differs from replay"));
    }
    Ok(())
}

fn int(fields: &Dict, key: &str) -> Option<i64> {
    let Variant::Int(n) = fields.get(key)? else {
        return None;
    };
    Some(n.value())
}

fn number(fields: &Dict, key: &str) -> Option<Real> {
    let Variant::Float(n) = fields.get(key)? else {
        return None;
    };
    Some(n.value())
}
