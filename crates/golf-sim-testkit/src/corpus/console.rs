//! `traces/hole`: a played hole's session trace, run through the console call by call.
//!
//! Every handle, advance, preview and stroke hand-back is played on the console in the order the
//! reference received it. Their events are compared, and every view the reference drew at address
//! and in the swing is compared field by field over what the console owns: the setup, the aim,
//! the stance, the caddie's plan on its way and the meter. The hole's screens, the HUD's numbers
//! and the playback are not part of this layer yet. Each stroke continues from the rest the
//! reference's next address shows (ADR 0009), so a stroke's small drift does not move the next
//! address.

use std::sync::Arc;

use golf_sim::{
    console::{
        Console, Event, PreviewJob,
        command::Command,
        view::{ConsoleView, Phase},
    },
    hole::Hole,
    setup::{HoleSetup, PlaySettings},
};
use golf_sim_base::{
    Real, Vec3,
    variant::{Array, Components, Dict, FloatWidth, Variant},
};
use golf_sim_swing::session::SwingView;

use super::{
    FixtureRun, Result,
    projection::{Pair, Projected, compared, rows},
};

const VIEW_PHASES: [Phase; 8] = [
    Phase::Address,
    Phase::Swing,
    Phase::Watch,
    Phase::Decide,
    Phase::HoleDone,
    Phase::Briefing,
    Phase::Walk,
    Phase::RoundDone,
];

pub(super) fn traces(fixture: &mut FixtureRun, header: &Dict) -> Result<Vec<Projected>> {
    let cases: Vec<Dict> = rows(header).cloned().collect();
    Ok(cases
        .iter()
        .map(|case| run_case(fixture, case).map(compared))
        .collect())
}

fn run_case(fixture: &mut FixtureRun, case: &Dict) -> Result<Pair> {
    let input = dict(case, "input")?;
    let output = dict(case, "output")?;
    let course = fixture.require_course(case)?;
    let profile = dict(input, "profile")?;
    let settings = PlaySettings::from_dict(dict(profile, "settings")?);
    let course_id = dict(input, "course")?
        .get("id")
        .cloned()
        .ok_or("input.course.id: missing")?;
    let setup = Dict::new(
        [("course_id".into(), course_id)]
            .into_iter()
            .chain(dict(input, "setup")?.entries().iter().cloned())
            .collect(),
    );
    let setup = HoleSetup::from_dict(&setup, course.revision().into(), settings)?;
    let mut console = Console::new(Hole::start(Arc::clone(&course), setup)?);
    console.defer_strokes(true);
    let defers = matches!(input.get("defers"), Some(Variant::Bool(true)));
    let calls = match output.get("calls") {
        Some(Variant::Array(calls)) => calls.items.as_slice(),
        _ => return Err("output.calls: expected array".into()),
    };
    let seeds = rests_after_strokes(calls)?;
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    let mut phase = Phase::Address;
    let mut strokes = 0;
    for (index, call) in calls.iter().enumerate() {
        let call = call.as_dict().ok_or("calls: expected dictionary")?;
        let name = call
            .get("call")
            .and_then(Variant::as_str)
            .ok_or("call: expected name")?;
        let stamp = integer(call, "stamp")?;
        let result = call.get("result").unwrap_or(&Variant::Nil);
        let path = format!("calls[{index}]");
        let (reference, ours) = match name {
            "defer_previews" => {
                console.defer_previews(matches!(call.get("argument"), Some(Variant::Bool(true))));
                continue;
            }
            "defer_strokes" | "hold_rest" => continue,
            "handle" | "advance" | "finish_stroke" => {
                let mut events = match name {
                    "handle" => console.handle(Command::from_dict(dict(call, "argument")?)?)?,
                    "advance" => console.advance(stamp)?,
                    _ => Vec::new(),
                };
                // A stroke the reference played in this call, at once or handed back.
                let job = if name == "finish_stroke" {
                    Some(
                        console
                            .take_stroke()
                            .ok_or(format!("{path}: no stroke waits"))?,
                    )
                } else if defers {
                    None
                } else {
                    console.take_stroke()
                };
                let mut rests = None;
                if let Some(job) = job {
                    let (more, rest) = finish(&mut console, job, &seeds, &mut strokes)?;
                    events.extend(more);
                    rests = rest;
                }
                let reference = reference_events(result, &path)?;
                let ours = events_value(&events);
                match rests {
                    // The plan position of the rest: the view shows the ball on the ground, and
                    // the playback's rest is its centre.
                    Some((seed, simulated)) => (
                        object([("events", reference), ("rest", vec2(seed.x, seed.z))]),
                        object([("events", ours), ("rest", vec2(simulated.x, simulated.z))]),
                    ),
                    None => (object([("events", reference)]), object([("events", ours)])),
                }
            }
            "finish_preview" => {
                let argument = dict(call, "argument")?;
                let at = integer(argument, "index")?;
                let Ok(at) = usize::try_from(at) else {
                    continue;
                };
                let job = console.pending_previews().get(at).copied();
                if let Some(job) = job {
                    console.finish_preview(job);
                }
                (
                    argument.get("job").cloned().unwrap_or(Variant::Nil),
                    job.map_or(Variant::Nil, |job| job_name(job).into()),
                )
            }
            "view" => {
                let result = result.as_dict().ok_or(format!("{path}: expected a view"))?;
                let reference_phase = phase_of(result.get("phase"), &path)?;
                if !matches!(reference_phase, Phase::Address | Phase::Swing) {
                    (
                        phase_value(reference_phase),
                        phase_value(console.view(stamp).phase),
                    )
                } else {
                    (
                        reference_view(result, &path)?,
                        view_value(&console.view(stamp)),
                    )
                }
            }
            other => return Err(format!("{path}: unknown call {other:?}").into()),
        };
        phase = last_phase(&reference, phase);
        if phase == Phase::Decide {
            return Err(format!("{path}: rulings are not in this layer yet").into());
        }
        expected.push(step(name, stamp, reference));
        actual.push(step(name, stamp, ours));
    }
    let finished = matches!(output.get("finished"), Some(Variant::Bool(true)));
    let done = console.hole().prompt().kind == golf_sim_base::PromptKind::Done;
    Ok((
        object([
            ("calls", Variant::Array(Array::new(expected))),
            ("finished", Variant::Bool(finished)),
        ]),
        object([
            ("calls", Variant::Array(Array::new(actual))),
            ("finished", Variant::Bool(done)),
        ]),
    ))
}

/// The rest a stroke was seeded from, and the rest it reached on its own.
type SeededRest = (Vec3, Vec3);

/// Plays a stroke from the rest the reference shows at its next address, or from its own rest
/// when no address follows. With a seed it also returns the seed and the simulated rest, which
/// are compared as a whole stroke's rest.
fn finish(
    console: &mut Console,
    job: golf_sim::console::StrokeJob,
    seeds: &[Option<Vec3>],
    strokes: &mut usize,
) -> Result<(Vec<Event>, Option<SeededRest>)> {
    let seed = seeds.get(*strokes).copied().flatten();
    *strokes += 1;
    let Some(seed) = seed else {
        return Ok((console.finish_stroke(job)?, None));
    };
    let events = console.finish_stroke(job.seeded(seed))?;
    let simulated = console
        .last_result()
        .ok_or("a played stroke has a result")?
        .playback
        .rest_position;
    Ok((events, Some((seed, simulated))))
}

/// For each stroke in order, the ball's position at the address that follows it.
fn rests_after_strokes(calls: &[Variant]) -> Result<Vec<Option<Vec3>>> {
    let mut rests = Vec::new();
    let mut waiting = false;
    for call in calls {
        let Some(call) = call.as_dict() else { continue };
        let name = call
            .get("call")
            .and_then(Variant::as_str)
            .unwrap_or_default();
        let result = call.get("result").unwrap_or(&Variant::Nil);
        let impact = matches!(result, Variant::Array(events) if events.items.iter().any(|event| {
            event.as_dict().and_then(|event| event.get("kind")) == Some(&Variant::from(1_i64))
        }));
        if impact {
            if waiting {
                rests.push(None);
            }
            waiting = true;
        } else if waiting
            && name == "view"
            && let Some(view) = result.as_dict()
            && view.get("phase") == Some(&Variant::from(0_i64))
        {
            rests.push(Some(vector3(view.get("ball_position"))?));
            waiting = false;
        }
    }
    if waiting {
        rests.push(None);
    }
    Ok(rests)
}

fn last_phase(projected: &Variant, current: Phase) -> Phase {
    let mut phase = current;
    if let Some(Variant::Array(events)) = projected.as_dict().and_then(|value| value.get("events"))
    {
        for event in &events.items {
            if let Some(event) = event.as_dict()
                && event.get("kind") == Some(&Variant::from(0_i64))
                && let Some(Variant::Int(code)) = event.get("phase")
                && let Some(next) = usize::try_from(code.value())
                    .ok()
                    .and_then(|code| VIEW_PHASES.get(code))
            {
                phase = *next;
            }
        }
    }
    phase
}

fn step(call: &str, stamp: i64, value: Variant) -> Variant {
    object([
        ("call", call.into()),
        ("stamp", stamp.into()),
        ("value", value),
    ])
}

fn reference_events(result: &Variant, path: &str) -> Result<Variant> {
    let Variant::Array(events) = result else {
        return Err(format!("{path}.result: expected events").into());
    };
    let events = events
        .items
        .iter()
        .map(|event| {
            let event = event
                .as_dict()
                .ok_or(format!("{path}.result: expected an event"))?;
            Ok(object([
                ("kind", Variant::Int(integer(event, "kind")?.into())),
                (
                    "time_usec",
                    Variant::Int(integer(event, "time_usec")?.into()),
                ),
                ("phase", Variant::Int(integer(event, "phase")?.into())),
            ]))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Variant::Array(Array::new(events)))
}

fn events_value(events: &[Event]) -> Variant {
    Variant::Array(Array::new(
        events
            .iter()
            .map(|event| {
                object([
                    ("kind", (event.kind as i64).into()),
                    ("time_usec", event.time_usec.into()),
                    ("phase", (event.phase as i64).into()),
                ])
            })
            .collect(),
    ))
}

fn job_name(job: PreviewJob) -> &'static str {
    match job {
        PreviewJob::Plan => "PlanJob",
        PreviewJob::Preview | PreviewJob::Range => "PreviewJob",
    }
}

const ADDRESS_REALS: [&str; 10] = [
    "aim_offset_rad",
    "stance_open_rad",
    "ball_forward_m",
    "face_open_rad",
    "hands_forward_rad",
    "grip_down_m",
    "swing_length",
    "tee_height_m",
    "slope_along_rad",
    "slope_across_rad",
];

const METER_REALS: [&str; 14] = [
    "club_speed_mps",
    "meter",
    "meter_rate_per_s",
    "power_cap",
    "ring_max_s",
    "ring_min_s",
    "ring_s",
    "since_impact_s",
    "since_power_s",
    "target_power",
    "timeout_after_s",
    "timing_error_s",
    "window_early_s",
    "window_late_s",
];

fn reference_view(view: &Dict, path: &str) -> Result<Variant> {
    let address = dict(view, "address")?;
    let hud = dict(view, "hud")?;
    let footprint = dict(view, "footprint")?;
    let mut fields = vec![
        ("phase", view.get("phase").cloned().unwrap_or(Variant::Nil)),
        ("aim", wide(view.get("aim"))?),
        ("aim_point", point_xz(view.get("aim_point"))?),
        ("ball_position", wide(view.get("ball_position"))?),
        (
            "club_id",
            hud.get("club_id").cloned().unwrap_or(Variant::Nil),
        ),
        (
            "planning",
            hud.get("planning").cloned().unwrap_or(Variant::Nil),
        ),
    ];
    for key in ["lead_foot_m", "trail_foot_m", "club_entry_m"] {
        fields.push((key, wide(footprint.get(key))?));
    }
    for key in ADDRESS_REALS {
        fields.push((key, real(address, key, path)?.into()));
    }
    for key in ["teed", "flagstick_in"] {
        fields.push((key, address.get(key).cloned().unwrap_or(Variant::Nil)));
    }
    for key in ["shape", "height"] {
        fields.push((key, Variant::Int(integer(address, key)?.into())));
    }
    let Some(Variant::Array(slots)) = address.get("slots") else {
        return Err(format!("{path}.address.slots: expected array").into());
    };
    let selected = slots.items.iter().position(|slot| {
        slot.as_dict().and_then(|slot| slot.get("selected")) == Some(&Variant::Bool(true))
    });
    fields.push((
        "slot",
        selected.map_or(Variant::Nil, |slot| (slot as i64).into()),
    ));
    let meter = match view.get("meter") {
        Some(Variant::Dict(meter)) => {
            let mut values = vec![
                ("phase", Variant::Int(integer(meter, "phase")?.into())),
                (
                    "has_reticle",
                    meter.get("has_reticle").cloned().unwrap_or(Variant::Nil),
                ),
                (
                    "timed_out",
                    meter.get("timed_out").cloned().unwrap_or(Variant::Nil),
                ),
                ("reticle_m", wide(meter.get("reticle_m"))?),
            ];
            for key in METER_REALS {
                values.push((key, real(meter, key, path)?.into()));
            }
            Variant::Dict(object_dict(values))
        }
        _ => Variant::Nil,
    };
    fields.push(("meter", meter));
    Ok(Variant::Dict(object_dict(fields)))
}

fn view_value(view: &ConsoleView) -> Variant {
    let address = &view.address;
    let setup = &address.address;
    let footprint = &view.footprint;
    let values: [(&str, Real); 10] = [
        ("aim_offset_rad", address.aim_offset_rad),
        ("stance_open_rad", setup.stance_open_rad),
        ("ball_forward_m", setup.ball_forward_m),
        ("face_open_rad", setup.face_open_rad),
        ("hands_forward_rad", setup.hands_forward_rad),
        ("grip_down_m", setup.grip_down_m),
        ("swing_length", setup.swing_length),
        ("tee_height_m", setup.tee_height_m),
        ("slope_along_rad", address.slope_along_rad),
        ("slope_across_rad", address.slope_across_rad),
    ];
    let mut fields = vec![
        ("phase", (view.phase as i64).into()),
        ("aim", vec3(view.aim)),
        (
            "aim_point",
            view.aim_point
                .map_or(Variant::Nil, |point| vec2(point.x, point.y)),
        ),
        ("ball_position", vec3(view.ball_position)),
        ("club_id", address.club.name().into()),
        ("planning", Variant::Bool(view.planning)),
        (
            "lead_foot_m",
            vec2(footprint.lead_foot_m.x, footprint.lead_foot_m.y),
        ),
        (
            "trail_foot_m",
            vec2(footprint.trail_foot_m.x, footprint.trail_foot_m.y),
        ),
        (
            "club_entry_m",
            vec2(footprint.club_entry_m.x, footprint.club_entry_m.y),
        ),
    ];
    fields.extend(values.into_iter().map(|(key, value)| (key, value.into())));
    fields.push(("teed", Variant::Bool(address.teed)));
    fields.push(("flagstick_in", Variant::Bool(address.flagstick_in)));
    fields.push(("shape", i64::from(address.shape).into()));
    fields.push(("height", i64::from(address.height).into()));
    fields.push(("slot", address.slot.into()));
    fields.push((
        "meter",
        view.meter.as_ref().map_or(Variant::Nil, meter_value),
    ));
    Variant::Dict(object_dict(fields))
}

fn meter_value(meter: &SwingView) -> Variant {
    let values: [(&str, Real); 14] = [
        ("club_speed_mps", meter.club_speed_mps),
        ("meter", meter.meter),
        ("meter_rate_per_s", meter.meter_rate_per_s),
        ("power_cap", meter.power_cap),
        ("ring_max_s", meter.ring_max_s),
        ("ring_min_s", meter.ring_min_s),
        ("ring_s", meter.ring_s),
        ("since_impact_s", meter.since_impact_s),
        ("since_power_s", meter.since_power_s),
        ("target_power", meter.target_power),
        ("timeout_after_s", meter.timeout_after_s),
        ("timing_error_s", meter.timing_error_s),
        ("window_early_s", meter.window_early_s),
        ("window_late_s", meter.window_late_s),
    ];
    let mut fields = vec![
        ("phase", (meter.phase as i64).into()),
        ("has_reticle", Variant::Bool(meter.has_reticle)),
        ("timed_out", Variant::Bool(meter.timed_out)),
        ("reticle_m", vec2(meter.reticle_m.x, meter.reticle_m.y)),
    ];
    fields.extend(values.into_iter().map(|(key, value)| (key, value.into())));
    Variant::Dict(object_dict(fields))
}

fn phase_value(phase: Phase) -> Variant {
    object([("phase", (phase as i64).into())])
}

fn phase_of(value: Option<&Variant>, path: &str) -> Result<Phase> {
    match value {
        Some(Variant::Int(code)) => usize::try_from(code.value())
            .ok()
            .and_then(|code| VIEW_PHASES.get(code).copied())
            .ok_or_else(|| format!("{path}.phase: unknown phase").into()),
        _ => Err(format!("{path}.phase: expected an int").into()),
    }
}

fn dict<'a>(dict: &'a Dict, key: &str) -> Result<&'a Dict> {
    dict.get(key)
        .and_then(Variant::as_dict)
        .ok_or_else(|| format!("{key}: expected dictionary").into())
}

fn integer(dict: &Dict, key: &str) -> Result<i64> {
    match dict.get(key) {
        Some(Variant::Int(value)) => Ok(value.value()),
        _ => Err(format!("{key}: expected int").into()),
    }
}

fn real(dict: &Dict, key: &str, path: &str) -> Result<Real> {
    match dict.get(key) {
        Some(Variant::Float(value)) => Ok(value.value()),
        Some(Variant::Int(value)) => Ok(value.value() as Real),
        _ => Err(format!("{path}.{key}: expected a number").into()),
    }
}

fn vector3(value: Option<&Variant>) -> Result<Vec3> {
    match value {
        Some(Variant::Vector3(point)) => {
            let [x, y, z] = point.values;
            Ok(Vec3::new(x, y, z))
        }
        _ => Err("expected a Vector3".into()),
    }
}

/// A vector of the reference's at double width, so it compares with the core's by value.
fn wide(value: Option<&Variant>) -> Result<Variant> {
    Ok(match value {
        Some(Variant::Vector3(point)) => {
            let [x, y, z] = point.values;
            vec3(Vec3::new(x, y, z))
        }
        Some(Variant::Vector2(point)) => vec2(point.values[0], point.values[1]),
        _ => return Err("expected a vector".into()),
    })
}

/// The plan position (x, z) of a point the player picked, or nil for none.
fn point_xz(value: Option<&Variant>) -> Result<Variant> {
    let point = vector3(value)?;
    Ok(if point.x.is_finite() && point.z.is_finite() {
        vec2(point.x, point.z)
    } else {
        Variant::Nil
    })
}

fn vec3(point: Vec3) -> Variant {
    Variant::Vector3(Components {
        values: [point.x, point.y, point.z],
        width: FloatWidth::Double,
    })
}

fn vec2(x: Real, y: Real) -> Variant {
    Variant::Vector2(Components {
        values: [x, y],
        width: FloatWidth::Double,
    })
}

fn object<const N: usize>(fields: [(&str, Variant); N]) -> Variant {
    Variant::Dict(object_dict(fields))
}

fn object_dict<'a>(fields: impl IntoIterator<Item = (&'a str, Variant)>) -> Dict {
    Dict::new(
        fields
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}
