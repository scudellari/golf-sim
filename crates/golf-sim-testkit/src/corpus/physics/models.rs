use golf_sim_base::{
    Real, Surface, Vec3,
    corpus::{self, Tolerance},
    digest::object,
    trace::{Phase, Probe, Source},
    variant::{Array, Dict, Variant},
};
use golf_sim_physics::{
    cup, tunables,
    values::{Cup, EndReason, EventKind, ShotResult, Zone},
};

use crate::tolerance::CaseOutcome;

use super::{
    shot_snapshot,
    values::{Version, recorded_tunables, version},
};

const POSITION_M: Real = 0.05;
const EVENT_TIME_S: Real = 1e-3;

#[derive(Clone, Copy)]
pub(in crate::corpus) struct Versions {
    recorded: Option<Version>,
    current: Version,
}

impl Versions {
    pub(in crate::corpus) fn for_fixture(header: &Dict) -> Self {
        Self {
            recorded: recorded_tunables(header).and_then(version),
            current: version(tunables::VERSION).expect("physics model version"),
        }
    }

    fn applies(self, model: Version) -> bool {
        // These three responses are exclusive to golf-sim.
        self.recorded.is_some() && model <= self.current
    }

    pub(in crate::corpus) fn run(
        self,
        run: impl FnOnce(&mut ModelProbe) -> Result<Variant, String>,
    ) -> Result<CaseOutcome, String> {
        let mut probe = ModelProbe::default();
        let actual = run(&mut probe)?;
        Ok(self.classify(probe, actual))
    }

    fn classify(self, probe: ModelProbe, actual: Variant) -> CaseOutcome {
        if let Some(first) = self.first_change(probe) {
            let change = first.response.change();
            CaseOutcome::ModelDeparture {
                actual,
                first,
                change,
            }
        } else {
            actual.into()
        }
    }

    pub(in crate::corpus) fn first_change(self, probe: ModelProbe) -> Option<AffectedEvent> {
        [
            (probe.flagstick, (0, 9, 0), Response::Flagstick),
            (probe.slope, (0, 10, 0), Response::SlopeCapture),
            (probe.green, (0, 11, 0), Response::GreenBounce),
        ]
        .into_iter()
        .filter(|(_, version, _)| self.applies(*version))
        .filter_map(|(time, _, response)| time.map(|time| AffectedEvent { time, response }))
        .min_by(|a, b| a.time.total_cmp(&b.time))
    }
}

#[derive(Clone, Copy)]
enum Response {
    Flagstick,
    SlopeCapture,
    GreenBounce,
}

impl Response {
    fn change(self) -> &'static str {
        match self {
            Self::Flagstick => "physics 0.9.0: flagstick rim response",
            Self::SlopeCapture => "physics 0.10.0: cup capture on slopes",
            Self::GreenBounce => "physics 0.11.0: green bounce across the iron range",
        }
    }

    fn matches(self, kind: i64) -> bool {
        match self {
            Self::Flagstick => kind == EventKind::Obstacle as i64,
            Self::SlopeCapture => kind == EventKind::CupEntry as i64,
            Self::GreenBounce => {
                [EventKind::Bounce as i64, EventKind::RollStart as i64].contains(&kind)
            }
        }
    }
}

pub(crate) struct AffectedEvent {
    time: Real,
    response: Response,
}

impl AffectedEvent {
    pub(in crate::corpus) fn record_change(
        &self,
        reference: &Dict,
        actual: &ShotResult,
        cup_at: Cup,
        radius: Real,
    ) -> Result<Option<&'static str>, String> {
        let samples = PlaybackSamples::read(reference)?;
        let times = samples.times;
        let finish = times[times.len() - 1];
        if times[0] >= self.time || finish <= self.time + EVENT_TIME_S {
            return Ok(None);
        }
        let events = || samples.events.items.iter().filter_map(Variant::as_dict);
        let terminal = match int(reference, "end_reason").ok_or("end_reason: expected integer")? {
            n if n == EndReason::Rest as i64 || n == EndReason::Holed as i64 => None,
            n if n == EndReason::Water as i64 => Some(EventKind::SurfaceEntered),
            n if n == EndReason::Timeout as i64
                && finish >= tunables::MAX_SHOT_TIME_S - EVENT_TIME_S =>
            {
                None
            }
            _ => return Ok(None),
        };
        if terminal.is_some_and(|kind| {
            !events().any(|event| {
                int(event, "kind") == Some(kind as i64)
                    && number(event, "time_s") == Some(finish)
                    && (kind != EventKind::SurfaceEntered
                        || int(event, "surface") == Some(Surface::Water as i64))
            })
        }) {
            return Ok(None);
        }
        let prefix = times.partition_point(|&time| time < self.time);
        self.compare_record_prefix(reference, actual)?;
        let matches = match self.response {
            Response::Flagstick => {
                times
                    .windows(2)
                    .enumerate()
                    .skip(prefix - 1)
                    .any(|(i, pair)| {
                        let from = pair[0].max(self.time - EVENT_TIME_S);
                        let to = pair[1].min(self.time + EVENT_TIME_S);
                        if to < from {
                            return false;
                        }
                        let at = |time| {
                            samples
                                .point(i)
                                .lerp(samples.point(i + 1), (time - pair[0]) / (pair[1] - pair[0]))
                        };
                        cup::flagstick_hit(
                            at(from),
                            at(to),
                            cup_at,
                            radius + tunables::CONTACT_SLOP_M,
                        )
                        .is_some()
                    })
            }
            response => events().any(|event| {
                int(event, "kind").is_some_and(|kind| response.matches(kind))
                    && number(event, "time_s")
                        .is_some_and(|t| (t - self.time).abs() <= EVENT_TIME_S)
                    && match response {
                        Response::GreenBounce => {
                            int(event, "surface") == Some(Surface::Green as i64)
                        }
                        Response::SlopeCapture => true,
                        Response::Flagstick => unreachable!(),
                    }
            }),
        };
        Ok(matches.then(|| self.response.change()))
    }

    fn compare_record_prefix(&self, reference: &Dict, actual: &ShotResult) -> Result<(), String> {
        let prefix = |shot: &Dict| -> Option<Variant> {
            let samples = PlaybackSamples::read(shot).ok()?;
            let count = samples.times.partition_point(|&t| t < self.time);
            let Variant::Array(touchdowns) = shot.get("touchdowns")? else {
                return None;
            };
            let mut positions = samples.positions.clone();
            positions.values.truncate(count);
            Some(transform(
                shot,
                &["end_reason", "rest_position", "rest_surface", "embedded"],
                |key, value| match key {
                    "times" => Variant::PackedFloat64Array(samples.times[..count].to_vec()),
                    "positions" => Variant::PackedVector3Array(positions.clone()),
                    "events" => prefix_rows(samples.events, |event, time| {
                        self.keep_record_event(event, time)
                    }),
                    "touchdowns" => prefix_rows(touchdowns, |_, time| time <= self.time),
                    _ => value.clone(),
                },
            ))
        };
        let actual_snapshot = shot_snapshot(actual);
        let (Some(reference_prefix), Some(actual_prefix)) = (
            prefix(reference),
            actual_snapshot.as_dict().and_then(prefix),
        ) else {
            return Err("playback: missing response evidence".into());
        };
        if let Err(error) = compare_playback(&reference_prefix, &actual_prefix) {
            let translate = |key: &str, keep: &dyn Fn(&Dict, Real) -> bool| {
                let tail = error.strip_prefix(key)?.strip_prefix('[')?;
                let (index, tail) = tail.split_once(']')?;
                let index: usize = index.parse().ok()?;
                let Variant::Array(rows) = reference.get(key)? else {
                    return None;
                };
                let (index, _) = rows
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| {
                        row.as_dict().is_some_and(|row| {
                            number(row, "time_s").is_some_and(|time| keep(row, time))
                        })
                    })
                    .nth(index)?;
                Some(format!("{key}[{index}]{tail}"))
            };
            return Err(
                translate("events", &|event, time| self.keep_record_event(event, time))
                    .unwrap_or(error),
            );
        }

        let samples = PlaybackSamples::read(reference)?;
        if let Ok(index) = samples
            .times
            .binary_search_by(|time| time.total_cmp(&self.time))
            && (samples.point(index) - actual.position_at(self.time)).length() > POSITION_M
        {
            return Err(format!("positions[{index}]: differs at the response point"));
        }
        for (index, event) in samples.events.items.iter().enumerate() {
            let event = event.as_dict().ok_or("events: expected dictionaries")?;
            let kind = int(event, "kind").ok_or("events.kind: expected integer")?;
            if number(event, "time_s") != Some(self.time) || !self.response.matches(kind) {
                continue;
            }
            let Some(expected) = actual.events.iter().find(|actual| {
                self.response.matches(actual.kind as i64)
                    && (actual.time_s - self.time).abs() <= EVENT_TIME_S
            }) else {
                return Err(format!(
                    "events[{index}].kind: no corresponding replay response"
                ));
            };
            for (field, expected) in [
                ("surface", expected.surface as i64),
                ("zone", expected.zone as i64),
            ] {
                if int(event, field) != Some(expected) {
                    return Err(format!(
                        "events[{index}].{field}: differs at the response point"
                    ));
                }
            }
        }
        Ok(())
    }

    fn keep_record_event(&self, event: &Dict, time: Real) -> bool {
        time < self.time
            || (time == self.time
                && !int(event, "kind").is_some_and(|kind| self.response.matches(kind)))
    }

    pub(crate) fn unaffected(&self, output: &Variant) -> Option<Variant> {
        let output = output.as_dict()?;
        if let Some(Variant::Dict(shot)) = output.get("playback") {
            let (playback, touches, pitches) = self.shot_prefix(shot)?;
            return Some(transform(output, &[], |key, value| match key {
                "playback" => playback.clone(),
                "outcome" => {
                    let fields = value.as_dict().expect("stroke outcome");
                    let mut ignored = vec![
                        "end",
                        "rest",
                        "rest_surface",
                        "total_m",
                        "embedded",
                        "penalty_entry",
                    ];
                    if touches == 0 {
                        ignored.push("carry_m");
                    }
                    transform(fields, &ignored, |key, value| {
                        if let ("marks", Variant::Array(marks)) = (key, value) {
                            let divot_count = marks
                                .items
                                .first()
                                .and_then(Variant::as_dict)
                                .and_then(|mark| int(mark, "kind"))
                                .is_some_and(|kind| kind == 0);
                            Variant::Array(Array::new(
                                marks
                                    .items
                                    .iter()
                                    .take(usize::from(divot_count) + pitches)
                                    .cloned()
                                    .collect(),
                            ))
                        } else {
                            value.clone()
                        }
                    })
                }
                _ => value.clone(),
            }));
        }
        self.shot_prefix(output).map(|(shot, _, _)| shot)
    }

    fn shot_prefix(&self, shot: &Dict) -> Option<(Variant, usize, usize)> {
        let Variant::Array(events) = shot.get("events")? else {
            return None;
        };
        let Variant::Array(touchdowns) = shot.get("touchdowns")? else {
            return None;
        };
        let Variant::PackedFloat64Array(times) = shot.get("times")? else {
            return None;
        };
        let Variant::PackedVector3Array(positions) = shot.get("positions")? else {
            return None;
        };
        let (index, cutoff) = events
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, event)| {
                let event = event.as_dict()?;
                let time = number(event, "time_s")?;
                self.response
                    .matches(int(event, "kind")?)
                    .then_some((index, time))
            })
            .min_by(|a, b| (a.1 - self.time).abs().total_cmp(&(b.1 - self.time).abs()))?;
        if (cutoff - self.time).abs() > 1e-3 {
            return None;
        }
        let first_response = events.items[index].as_dict()?;
        let changed: &[&str] = match self.response {
            Response::Flagstick => &["velocity", "spin"],
            Response::SlopeCapture => &[],
            Response::GreenBounce => &["kind", "velocity", "spin"],
        };
        let mut prefix_events = events.items[..index].to_vec();
        prefix_events.push(transform(first_response, changed, |_, value| value.clone()));
        let prefix_contacts: Vec<_> = touchdowns
            .items
            .iter()
            .take_while(|value| {
                value
                    .as_dict()
                    .and_then(|contact| number(contact, "time_s"))
                    .is_some_and(|t| t <= cutoff)
            })
            .cloned()
            .collect();
        let pitches = prefix_contacts
            .iter()
            .filter(|v| {
                v.as_dict()
                    .and_then(|contact| number(contact, "depth_m"))
                    .is_some_and(|d| d > 0.0)
            })
            .count();
        let count = prefix_contacts.len();
        let prefix_samples = times.partition_point(|&t| t < cutoff);
        let mut positions = positions.clone();
        positions.values.truncate(prefix_samples);
        let prefix = transform(
            shot,
            &["end_reason", "rest_position", "rest_surface", "embedded"],
            |key, value| match key {
                "events" => Variant::Array(Array::new(prefix_events.clone())),
                "touchdowns" => Variant::Array(Array::new(prefix_contacts.clone())),
                "times" => Variant::PackedFloat64Array(times[..prefix_samples].to_vec()),
                "positions" => Variant::PackedVector3Array(positions.clone()),
                _ => value.clone(),
            },
        );
        Some((prefix, count, pitches))
    }
}

fn prefix_rows(rows: &Array, keep: impl Fn(&Dict, Real) -> bool) -> Variant {
    Variant::Array(Array::new(
        rows.items
            .iter()
            .filter(|row| {
                row.as_dict()
                    .is_some_and(|row| number(row, "time_s").is_some_and(|time| keep(row, time)))
            })
            .cloned()
            .collect(),
    ))
}

struct PlaybackSamples<'a> {
    times: &'a [Real],
    positions: &'a golf_sim_base::variant::Components<Vec<[Real; 3]>>,
    events: &'a Array,
}

impl<'a> PlaybackSamples<'a> {
    fn read(playback: &'a Dict) -> Result<Self, String> {
        let Some(Variant::PackedFloat64Array(times)) = playback.get("times") else {
            return Err("times: expected PackedFloat64Array".into());
        };
        if times.is_empty()
            || times.iter().any(|time| !time.is_finite())
            || times.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err("times: expected increasing finite playback times".into());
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
            positions,
            events,
        })
    }

    fn point(&self, index: usize) -> Vec3 {
        let [x, y, z] = self.positions.values[index];
        Vec3::new(x, y, z)
    }

    fn event_position(&self, time: Real, kind: i64) -> Option<Vec3> {
        let i = self.times.partition_point(|&t| t < time);
        if self.times.get(i) == Some(&time) {
            return Some(self.point(i));
        }
        // Apex is estimated inside a flight step and does not emit a playback sample.
        (kind == EventKind::Apex as i64 && i > 0 && i < self.times.len()).then(|| {
            let (before, after) = (self.times[i - 1], self.times[i]);
            self.point(i - 1)
                .lerp(self.point(i), (time - before) / (after - before))
        })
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
    let finish = samples.times[samples.times.len() - 1];
    if finish > tunables::MAX_SHOT_TIME_S + EVENT_TIME_S {
        return Err(format!(
            "times[{}]: exceeds the recorded shot time limit",
            samples.times.len() - 1
        ));
    }
    let last = samples.point(samples.times.len() - 1);
    let launch = playback
        .get("launch")
        .and_then(Variant::as_dict)
        .ok_or("launch: expected dictionary")?;
    let first_sample = samples.point(0);
    let launch_position =
        point(launch, "position").ok_or("launch.position: expected finite Vector3")?;
    if samples.times[0] != 0.0 || (launch_position - first_sample).length() > POSITION_M {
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
                .filter(|&t| {
                    t.is_finite() && t >= previous && t <= samples.times[samples.times.len() - 1]
                })
                .ok_or_else(|| format!("{path}.time_s: expected ordered finite playback time"))?;
            previous = time;
            int(row, "surface")
                .filter(|&n| (0..Surface::ALL.len() as i64).contains(&n))
                .ok_or_else(|| format!("{path}.surface: unknown surface"))?;
            for field in ["position", "velocity"] {
                point(row, field)
                    .ok_or_else(|| format!("{path}.{field}: expected finite Vector3"))?;
            }
            let fields: &[&str] = if name == "events" {
                let kind = int(row, "kind")
                    .filter(|&kind| (0..=EventKind::CupEntry as i64).contains(&kind))
                    .ok_or_else(|| format!("{path}.kind: unknown event kind"))?;
                int(row, "zone")
                    .filter(|&zone| (0..=Zone::OutOfBounds as i64).contains(&zone))
                    .ok_or_else(|| format!("{path}.zone: unknown zone"))?;
                let spin = point(row, "spin")
                    .ok_or_else(|| format!("{path}.spin: expected finite Vector3"))?;
                if kind == EventKind::Rest as i64 {
                    for (field, value) in [
                        ("velocity", point(row, "velocity").unwrap()),
                        ("spin", spin),
                    ] {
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
                if (point(row, "position").unwrap() - sample).length() > POSITION_M {
                    return Err(format!("{path}.position differs from playback sample"));
                }
                if time == samples.times[samples.times.len() - 1]
                    && matches!(end, n if (0..=EndReason::Water as i64).contains(&n))
                    && (point(row, "position").unwrap() - rest).length() > POSITION_M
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
                    for field in ["position", "velocity", "spin"] {
                        if row
                            .get(field)
                            .zip(launch.get(field))
                            .is_none_or(|(a, b)| corpus::first_difference(a, b).is_some())
                        {
                            return Err(format!("{path}.{field} differs from launch.{field}"));
                        }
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
                point(row, "contact_point")
                    .ok_or_else(|| format!("{path}.contact_point: expected finite Vector3"))?;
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
            // Check the schema even when the response permits the contents of this row to differ.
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
        if dict.entries()[..i]
            .iter()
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

fn transform(dict: &Dict, ignored: &[&str], map: impl Fn(&str, &Variant) -> Variant) -> Variant {
    object(dict.entries().iter().filter_map(|(key, value)| {
        let key = key.as_str()?;
        (!ignored.contains(&key)).then(|| (key, map(key, value)))
    }))
}

#[derive(Default)]
pub(in crate::corpus) struct ModelProbe {
    phase: Option<Phase>,
    flagstick: Option<Real>,
    slope: Option<Real>,
    green: Option<Real>,
    rim_speed: Real,
    lateral: Real,
    crossing_to_stick: bool,
    changed_capture: bool,
    loaded_green: bool,
}

impl ModelProbe {
    fn observe(&mut self, name: &str, value: Real) {
        match (self.phase, name) {
            (Some(Phase::Bounce), "iron_landing_load") => self.loaded_green = value > 0.0,
            (Some(Phase::Cup), "rim_speed") => self.rim_speed = value,
            (Some(Phase::Cup), "crossing_to_flagstick") => self.crossing_to_stick = true,
            (Some(Phase::Cup), "lateral_offset") => self.lateral = value,
            (Some(Phase::Cup), "capture_speed") if !self.crossing_to_stick => {
                let flat = cup::putt_capture_speed(self.lateral);
                self.changed_capture = (self.rim_speed <= flat) != (self.rim_speed <= value);
            }
            _ => {}
        }
    }
}

impl Probe for ModelProbe {
    const ENABLED: bool = true;

    fn begin_phase(&mut self, phase: Phase) {
        self.phase = Some(phase);
        self.crossing_to_stick = false;
        self.changed_capture = false;
        self.loaded_green = false;
    }

    fn value(&mut self, name: &str, value: Real, _: &str, _: Source) {
        self.observe(name, value);
    }

    fn boundary(&mut self, name: &'static str, time: Real) {
        match name {
            "terrain_contact_s" if self.loaded_green => {
                self.green.get_or_insert(time);
            }
            "ground_flagstick_s" => {
                self.flagstick.get_or_insert(time);
            }
            "cup_entry_s" if self.changed_capture => {
                self.slope.get_or_insert(time);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_real_ground_flagstick_contact_marks_both_reference_versions() {
        use golf_sim_base::{Surface, Vec3};
        use golf_sim_physics::{
            integrator::{self, Options},
            plane::{ConstantAir, PlaneGround},
            samplers::{AirSample, GroundSample},
            values::{Cup, Launch, LaunchReadout},
        };
        let ground = PlaneGround::new(
            GroundSample {
                surface: Surface::Green,
                ..GroundSample::default()
            },
            Vec3::ZERO,
        );
        let position = Vec3::new(0.0, 0.0, tunables::CUP_RADIUS_M + 0.001);
        let launch = Launch::from_readout(
            &tunables::BALL,
            position,
            Vec3::new(0.0, 0.0, -1.0),
            LaunchReadout {
                ball_speed_mps: 2.0,
                ..LaunchReadout::default()
            },
        );
        let run = |recorded, flagstick_in| {
            Versions {
                recorded: Some(recorded),
                current: (0, 11, 0),
            }
            .run(|probe| {
                integrator::run(
                    &launch,
                    &tunables::BALL,
                    &ConstantAir::new(AirSample::default()),
                    &ground,
                    Some(Cup {
                        position: Vec3::ZERO,
                        flagstick_in,
                    }),
                    Options::default(),
                    probe,
                );
                Ok(Variant::Nil)
            })
            .unwrap()
        };
        assert!(
            matches!(run((0, 8, 0), true), CaseOutcome::ModelDeparture { change, .. }
            if change == "physics 0.9.0: flagstick rim response")
        );
        assert!(matches!(
            run((0, 9, 1), true),
            CaseOutcome::ModelDeparture { .. }
        ));
        assert!(matches!(
            run((0, 8, 0), false),
            CaseOutcome::Compared { .. }
        ));
    }

    #[test]
    fn a_changed_bounce_keeps_apex_and_incoming_contact_strict() {
        let marker = AffectedEvent {
            time: 3.0,
            response: Response::GreenBounce,
        };
        let snapshot = |apex: Real, incoming: Real, outgoing: Real| {
            let event = |kind, time: Real, speed| {
                object([
                    ("kind", (kind as i64).into()),
                    ("time_s", time.into()),
                    ("velocity", Variant::from(speed)),
                    ("position", 2.0.into()),
                ])
            };
            object([
                (
                    "events",
                    Variant::Array(Array::new(vec![
                        event(EventKind::Apex, 1.5, apex),
                        event(EventKind::Bounce, 3.0, outgoing),
                        event(EventKind::Rest, 4.0, 0.0),
                    ])),
                ),
                (
                    "touchdowns",
                    Variant::Array(Array::new(vec![object([
                        ("time_s", 3.0.into()),
                        ("velocity", incoming.into()),
                        ("depth_m", 0.0.into()),
                    ])])),
                ),
                ("times", Variant::PackedFloat64Array(vec![])),
                (
                    "positions",
                    Variant::PackedVector3Array(golf_sim_base::variant::Components {
                        values: vec![],
                        width: golf_sim_base::variant::FloatWidth::Double,
                    }),
                ),
                ("rest_position", outgoing.into()),
            ])
        };
        let reference = marker.unaffected(&snapshot(1.0, 2.0, 3.0)).unwrap();
        assert_eq!(
            marker.unaffected(&snapshot(1.0, 2.0, 4.0)).unwrap(),
            reference
        );
        assert_ne!(
            marker.unaffected(&snapshot(1.1, 2.0, 4.0)).unwrap(),
            reference
        );
        assert_ne!(
            marker.unaffected(&snapshot(1.0, 2.1, 4.0)).unwrap(),
            reference
        );
    }

    #[test]
    fn model_departures_require_a_changed_path_and_an_older_fixture() {
        let run = |recorded, green| {
            Versions {
                recorded,
                current: (0, 11, 0),
            }
            .run(|probe| {
                probe.begin_phase(Phase::Bounce);
                probe.value("iron_landing_load", green, "", Source::Computed);
                probe.boundary("terrain_contact_s", 1.5);
                Ok(Variant::Nil)
            })
            .unwrap()
        };
        assert!(matches!(
            run(Some((0, 8, 0)), 1.0),
            CaseOutcome::ModelDeparture { change, .. } if change.contains("green bounce")
        ));
        for (recorded, load) in [(None, 1.0), (Some((0, 8, 0)), 0.0)] {
            assert!(matches!(run(recorded, load), CaseOutcome::Compared { .. }));
        }
    }
}
