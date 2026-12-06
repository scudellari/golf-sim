//! `traces/hole`: a played hole's session trace, run through the console call by call.
//!
//! Every handle, advance, preview and stroke hand-back is played on the console in the order the
//! reference received it. Their events are compared, with an impact's shot report. Every view is
//! compared field by field over what the console owns. In every phase that is the ball, the
//! hole's numbers and card, the playback, the last stroke's report, and at a ruling the cursor,
//! the relief menu and the drop being placed. At address and in the
//! swing it is also the setup, the aim, the stance, the caddie's plan on its way and the meter.
//! Every view also gives the swing style's panel, the range's timing cue and what the router
//! sends, and a timed swing's event its gaps.
//! Each stroke and each drop continues from the rest the reference's next address shows (ADR
//! 0009), so a stroke's or a drop's small drift does not move the next address.

use std::sync::Arc;

use golf_sim::{
    console::{
        Console, Event, EventKind, PreviewJob, StrokeJob,
        command::Command,
        round::RoundConsole,
        view::{ConsoleView, HudView, LoopView, Phase, ReliefView, RoundView, SwingListen},
        watch::PlaybackView,
    },
    hole::{Hole, prompt::ActionRefusal},
    observe::{ShotCause, ShotReport},
    records::hole::HoleRecord,
    setup::{HoleSetup, Mode, Profile},
};
use golf_sim_base::{
    Real, Vec3,
    variant::{Array, Components, Dict, FloatWidth, Variant},
};
use golf_sim_swing::{
    scheme::{
        cue::{Cue, Step as CueStep, TimingReading},
        panel::Panel,
    },
    session::SwingView,
};

use super::{
    FixtureRun, Result,
    hole::{ExportedDays, RoundAsked},
    projection::{Pair, Projected, id, rows},
};
use crate::tolerance::Departures;

pub(super) const VIEW_PHASES: [Phase; 8] = [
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
    let departures = Departures::load(&fixture.testdata)?;
    let listed = departures.listed(&fixture.key)?;
    let cases: Vec<Dict> = rows(header).cloned().collect();
    Ok(cases
        .iter()
        .map(|case| {
            let (expected, actual) = run_case(fixture, case)?;
            Ok((expected, listed.outcome(id(case), actual)))
        })
        .collect())
}

/// `traces/round`: a played round's session trace, run through the round's console call by call
/// as `traces/hole` runs a hole's, with the round's card and stage compared in every view. Each
/// case names its day in `days/exported`, beside it, and a case whose course the check cannot
/// open is refused.
pub(super) fn round_traces(fixture: &mut FixtureRun, header: &Dict) -> Result<Vec<Projected>> {
    let days = ExportedDays::beside(fixture)?;
    let departures = Departures::load(&fixture.testdata)?;
    let listed = departures.listed(&fixture.key)?;
    let mut out = Vec::new();
    for case in rows(header) {
        let asked = match RoundAsked::read(case) {
            Ok(asked) => asked,
            Err(error) => {
                out.push(Err(error));
                continue;
            }
        };
        let course = match fixture.open_course(&asked.course_id, &asked.revision) {
            Ok(course) => course,
            Err(outcome) => {
                out.push(Ok((Variant::Nil, *outcome)));
                continue;
            }
        };
        out.push((|| {
            let (plan, analysis) = days.day(&asked.day)?;
            let input = dict(case, "input")?;
            let mut round = RoundConsole::start(
                course,
                Arc::clone(plan),
                Arc::clone(analysis),
                &asked.tee_set,
                asked.pick_up,
                Profile::from_dict(dict(input, "profile")?),
                HoleRecord::agent_driver("corpus"),
            )?;
            let (expected, actual) = play(&mut round, input, dict(case, "output")?)?;
            Ok((expected, listed.outcome(id(case), actual)))
        })());
    }
    Ok(out)
}

fn run_case(fixture: &mut FixtureRun, case: &Dict) -> Result<Pair> {
    let input = dict(case, "input")?;
    let output = dict(case, "output")?;
    let course = fixture.require_course(case)?;
    let profile = Profile::from_dict(dict(input, "profile")?);
    let settings = profile.settings;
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
    let mut console = Console::new(Hole::start(Arc::clone(&course), setup)?, profile);
    play(&mut console, input, output)
}

/// What a trace plays on, call by call: a hole's console, or a round's.
pub(super) trait Played {
    fn defer_strokes(&mut self, on: bool);
    fn defer_previews(&mut self, on: bool);
    fn hold_rest(&mut self, seconds: Real);
    fn seed_drops(&mut self, rests: Vec<Option<Vec3>>);
    fn take_seeded_drop(&mut self) -> Option<(Vec3, Vec3)>;
    fn handle(&mut self, command: Command) -> std::result::Result<Vec<Event>, ActionRefusal>;
    fn advance(&mut self, now_usec: i64) -> std::result::Result<Vec<Event>, ActionRefusal>;
    fn view(&self, now_usec: i64) -> ConsoleView;
    fn pending_previews(&self) -> Vec<PreviewJob>;
    fn finish_preview(&mut self, job: PreviewJob);
    fn take_stroke(&mut self) -> Option<StrokeJob>;
    fn finish_stroke(&mut self, job: StrokeJob) -> std::result::Result<Vec<Event>, ActionRefusal>;
    fn finish_stroke_from(
        &mut self,
        job: StrokeJob,
        rest: Vec3,
    ) -> std::result::Result<Vec<Event>, ActionRefusal>;
    fn last_rest(&self) -> Option<Vec3>;
    /// Whether the hole, or the round, has been played out.
    fn finished(&self) -> bool;
}

macro_rules! played {
    ($type:ty, $finished:expr) => {
        impl Played for $type {
            fn defer_strokes(&mut self, on: bool) {
                <$type>::defer_strokes(self, on);
            }
            fn defer_previews(&mut self, on: bool) {
                <$type>::defer_previews(self, on);
            }
            fn hold_rest(&mut self, seconds: Real) {
                <$type>::hold_rest(self, seconds);
            }
            fn seed_drops(&mut self, rests: Vec<Option<Vec3>>) {
                <$type>::seed_drops(self, rests);
            }
            fn take_seeded_drop(&mut self) -> Option<(Vec3, Vec3)> {
                <$type>::take_seeded_drop(self)
            }
            fn handle(
                &mut self,
                command: Command,
            ) -> std::result::Result<Vec<Event>, ActionRefusal> {
                <$type>::handle(self, command)
            }
            fn advance(&mut self, now_usec: i64) -> std::result::Result<Vec<Event>, ActionRefusal> {
                <$type>::advance(self, now_usec)
            }
            fn view(&self, now_usec: i64) -> ConsoleView {
                <$type>::view(self, now_usec)
            }
            fn pending_previews(&self) -> Vec<PreviewJob> {
                <$type>::pending_previews(self)
            }
            fn finish_preview(&mut self, job: PreviewJob) {
                <$type>::finish_preview(self, job);
            }
            fn take_stroke(&mut self) -> Option<StrokeJob> {
                <$type>::take_stroke(self)
            }
            fn finish_stroke(
                &mut self,
                job: StrokeJob,
            ) -> std::result::Result<Vec<Event>, ActionRefusal> {
                <$type>::finish_stroke(self, job)
            }
            fn finish_stroke_from(
                &mut self,
                job: StrokeJob,
                rest: Vec3,
            ) -> std::result::Result<Vec<Event>, ActionRefusal> {
                <$type>::finish_stroke_from(self, job, rest)
            }
            fn last_rest(&self) -> Option<Vec3> {
                <$type>::last_result(self).map(|result| result.playback.rest_position)
            }
            fn finished(&self) -> bool {
                let finished: fn(&$type) -> bool = $finished;
                finished(self)
            }
        }
    };
}

played!(Console, |console| console.hole().prompt().kind
    == golf_sim_base::PromptKind::Done);
played!(RoundConsole, |round| round
    .record()
    .is_ok_and(|record| record.finished()));

/// Plays the trace of `output` on `console`, and pairs the reference's answers with its own.
pub(super) fn play(console: &mut impl Played, input: &Dict, output: &Dict) -> Result<Pair> {
    console.defer_strokes(true);
    let defers = matches!(input.get("defers"), Some(Variant::Bool(true)));
    let calls = match output.get("calls") {
        Some(Variant::Array(calls)) => calls.items.as_slice(),
        _ => return Err("output.calls: expected array".into()),
    };
    let seeds = rests_after_strokes(calls)?;
    console.seed_drops(rests_after_drops(calls)?);
    let mut expected = Vec::new();
    let mut actual = Vec::new();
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
            "hold_rest" => {
                console.hold_rest(real(call, "argument", &path)?);
                continue;
            }
            "defer_strokes" => continue,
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
                let mut rests = console.take_seeded_drop();
                if let Some(job) = job {
                    let (more, rest) = finish(console, job, &seeds, &mut strokes)?;
                    events.extend(more);
                    rests = rest;
                }
                let reference = reference_events(result, &path)?;
                let ours = events_value(&events);
                match rests {
                    // The rest's plan position, as physics/strokes compares a whole stroke. A
                    // seeded drop compares its simulated rest the same way.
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
                let view = console.view(stamp);
                let (mut reference, mut ours) =
                    if !matches!(reference_phase, Phase::Address | Phase::Swing) {
                        (
                            reference_common_fields(result, &path)?,
                            common_fields(&view),
                        )
                    } else {
                        (reference_view(result, &path)?, view_value(&view))
                    };
                reference.push(("meter", reference_meter(result, &path)?));
                ours.push(("meter", meter_value(view.stroke.meter.as_ref())));
                reference.extend(reference_swing(result, &path)?);
                ours.extend(swing_value(&view.stroke));
                (
                    Variant::Dict(object_dict(reference)),
                    Variant::Dict(object_dict(ours)),
                )
            }
            other => return Err(format!("{path}: unknown call {other:?}").into()),
        };
        expected.push(step(name, stamp, reference));
        actual.push(step(name, stamp, ours));
    }
    let finished = matches!(output.get("finished"), Some(Variant::Bool(true)));
    let done = console.finished();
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
    console: &mut impl Played,
    job: StrokeJob,
    seeds: &[Option<Vec3>],
    strokes: &mut usize,
) -> Result<(Vec<Event>, Option<SeededRest>)> {
    let seed = seeds.get(*strokes).copied().flatten();
    *strokes += 1;
    let Some(seed) = seed else {
        return Ok((console.finish_stroke(job)?, None));
    };
    let events = console.finish_stroke_from(job, seed)?;
    let simulated = console.last_rest().ok_or("a played stroke has a result")?;
    Ok((events, Some((seed, simulated))))
}

/// For each drop in order, the ball's centre where it came to rest: from the address that follows
/// it, or none when a ruling follows, as after a drop that must be dropped again. A drop is a
/// command that changes the record while the reference shows the drop's spots.
fn rests_after_drops(calls: &[Variant]) -> Result<Vec<Option<Vec3>>> {
    let mut rests = Vec::new();
    let mut spots_shown = false;
    let mut dropped = false;
    for call in calls {
        let Some(call) = call.as_dict() else { continue };
        let name = call
            .get("call")
            .and_then(Variant::as_str)
            .unwrap_or_default();
        let result = call.get("result").unwrap_or(&Variant::Nil);
        if name == "handle" && spots_shown {
            let record_changed = Variant::from(EventKind::RecordChanged as i64);
            if matches!(result, Variant::Array(events) if events.items.iter().any(|event| {
                event.as_dict().and_then(|event| event.get("kind")) == Some(&record_changed)
            })) {
                // A second drop with no view between leaves the first one unseeded.
                if dropped {
                    rests.push(None);
                }
                dropped = true;
            }
        } else if name == "view"
            && let Some(view) = result.as_dict()
        {
            let phase = view.get("phase");
            if dropped {
                rests.push(if phase == Some(&Variant::from(0_i64)) {
                    let radius = real(view, "ball_radius_m", "view")?;
                    Some(vector3(view.get("ball_position"))? + Vec3::new(0.0, radius, 0.0))
                } else {
                    None
                });
                dropped = false;
            }
            spots_shown = phase == Some(&Variant::from(3_i64))
                && matches!(dict(view, "hole_view")?.get("relief"), Some(Variant::Dict(relief))
                    if matches!(relief.get("spots"),
                        Some(Variant::PackedVector3Array(spots)) if !spots.values.is_empty()));
        }
    }
    Ok(rests)
}

/// For each stroke in order, the ball's centre where it came to rest: from the next address, or
/// from the ruling the stroke led to, which shows the ball where the rules have it.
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
        let holed = matches!(result, Variant::Array(events) if events.items.iter().any(|event| {
            event.as_dict().and_then(|event| event.get("kind"))
                == Some(&Variant::from(EventKind::HoleDone as i64))
        }));
        if impact {
            if waiting {
                rests.push(None);
            }
            waiting = true;
        } else if waiting && holed {
            // A holed ball shows the cup, not a rest the trace goes on from.
            rests.push(None);
            waiting = false;
        } else if waiting
            && name == "view"
            && let Some(view) = result.as_dict()
        {
            let ball = vector3(view.get("ball_position"));
            let hole = dict(view, "hole_view")?;
            let flag = |key: &str| hole.get(key) == Some(&Variant::Bool(true));
            let phase = view.get("phase");
            if phase == Some(&Variant::from(0_i64))
                || (phase == Some(&Variant::from(3_i64)) && flag("relief_menu"))
            {
                // An address, and the relief menu opened there, show the ground under the ball.
                // The card's last rest is the ball's centre where the reference has it, sitting up
                // in the grass, when it is this spot.
                let radius = real(view, "ball_radius_m", "view")?;
                let foot = ball?;
                let centre = foot + Vec3::new(0.0, radius, 0.0);
                rests.push(Some(card_rest(hole, foot)?.unwrap_or(centre)));
                waiting = false;
            } else if phase == Some(&Variant::from(4_i64)) {
                // A hole picked up as the ball came to rest shows the ball where it lies.
                let radius = real(view, "ball_radius_m", "view")?;
                rests.push(Some(ball? + Vec3::new(0.0, radius, 0.0)));
                waiting = false;
            } else if phase == Some(&Variant::from(3_i64)) {
                // A ruling shows the stroke's rest itself, except after a provisional, where it
                // shows the original ball: the provisional then goes on from its own rest.
                rests.push(if flag("provisional") {
                    None
                } else {
                    Some(ball?)
                });
                waiting = false;
            }
        }
    }
    if waiting {
        rests.push(None);
    }
    Ok(rests)
}

/// The rest of the card's last stroke when it lies over `foot`, the ground point of the ball.
fn card_rest(hole: &Dict, foot: Vec3) -> Result<Option<Vec3>> {
    let Some(Variant::Array(card)) = hole.get("card") else {
        return Ok(None);
    };
    let Some(last) = card.items.last().and_then(Variant::as_dict) else {
        return Ok(None);
    };
    let rest = vector3(last.get("rest"))?;
    let over = (rest.x - foot.x).abs() < 1e-3 && (rest.z - foot.z).abs() < 1e-3;
    Ok(over.then_some(rest))
}

pub(super) fn step(call: &str, stamp: i64, value: Variant) -> Variant {
    object([
        ("call", call.into()),
        ("stamp", stamp.into()),
        ("value", value),
    ])
}

pub(super) fn reference_events(result: &Variant, path: &str) -> Result<Variant> {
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
            let report = match event.get("report") {
                Some(Variant::Dict(report)) => reference_report(report, path)?,
                _ => Variant::Nil,
            };
            Ok(object([
                ("kind", Variant::Int(integer(event, "kind")?.into())),
                (
                    "time_usec",
                    Variant::Int(integer(event, "time_usec")?.into()),
                ),
                ("phase", Variant::Int(integer(event, "phase")?.into())),
                ("report", report),
                ("timing", reference_timing(event, path)?),
            ]))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Variant::Array(Array::new(events)))
}

pub(super) fn events_value(events: &[Event]) -> Variant {
    Variant::Array(Array::new(
        events
            .iter()
            .map(|event| {
                object([
                    ("kind", (event.kind as i64).into()),
                    ("time_usec", event.time_usec.into()),
                    ("phase", (event.phase as i64).into()),
                    (
                        "report",
                        event.report.as_ref().map_or(Variant::Nil, report_value),
                    ),
                    ("timing", timing_value(event.timing.as_ref())),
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

const ADDRESS_REALS: [&str; 11] = [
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
    "ball_sits_m",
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

fn reference_view(view: &Dict, path: &str) -> Result<Vec<(&'static str, Variant)>> {
    let mut fields = reference_common_fields(view, path)?;
    fields.push(("hud", reference_hud(dict(view, "hud")?, path)?));
    fields.extend(reference_address(view, path)?);
    Ok(fields)
}

/// What the console owns at address and in the swing: the setup and its slot, the aim, the
/// stance and the caddie's plan on its way.
pub(super) fn reference_address(view: &Dict, path: &str) -> Result<Vec<(&'static str, Variant)>> {
    let address = dict(view, "address")?;
    let hud = dict(view, "hud")?;
    let footprint = dict(view, "footprint")?;
    let mut fields = vec![
        ("aim", wide(view.get("aim"))?),
        ("aim_point", point_xz(view.get("aim_point"))?),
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
    Ok(fields)
}

/// The meter, which the reference shows from the swing key until the watch of its stroke ends.
pub(super) fn reference_meter(view: &Dict, path: &str) -> Result<Variant> {
    Ok(match view.get("meter") {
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
    })
}

fn view_value(view: &ConsoleView) -> Vec<(&'static str, Variant)> {
    let mut fields = common_fields(view);
    fields.push(("hud", hud_value(&view.stroke.hud)));
    fields.extend(address_value(&view.stroke, view.planning));
    fields
}

/// The fields of `reference_address`, in its order: what the loop owns at address and in the
/// swing, and whether the caddie's plan is on its way.
pub(super) fn address_value(view: &LoopView, planning: bool) -> Vec<(&'static str, Variant)> {
    let address = &view.address;
    let setup = &address.address;
    let footprint = &view.footprint;
    let values: [(&str, Real); 11] = [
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
        ("ball_sits_m", address.ball_sits_m),
    ];
    let mut fields = vec![
        ("aim", vec3(view.aim)),
        (
            "aim_point",
            view.aim_point
                .map_or(Variant::Nil, |point| vec2(point.x, point.y)),
        ),
        ("club_id", address.club.name().into()),
        ("planning", Variant::Bool(planning)),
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
    fields
}

/// What a view shows of the swing in hand beyond the meter: the style's panel, the range's
/// timing cue and what the router sends.
pub(super) fn reference_swing(view: &Dict, path: &str) -> Result<[(&'static str, Variant); 3]> {
    Ok([
        ("swing_panel", reference_panel(view, path)?),
        ("swing_cue", reference_cue(view, path)?),
        ("swing_listen", reference_listen(view, path)?),
    ])
}

/// The fields of `reference_swing`, in its order.
pub(super) fn swing_value(view: &LoopView) -> [(&'static str, Variant); 3] {
    [
        ("swing_panel", panel_value(view.swing_panel.as_ref())),
        ("swing_cue", cue_value(view.swing_cue.as_ref())),
        ("swing_listen", listen_value(&view.swing_listen)),
    ]
}

/// The timing cue as a trace records it: the reference drops each step's name.
fn reference_cue(view: &Dict, path: &str) -> Result<Variant> {
    let Some(Variant::Dict(cue)) = view.get("swing_cue") else {
        return Ok(Variant::Nil);
    };
    let path = format!("{path}.swing_cue");
    let steps = |key: &str| -> Result<Variant> {
        let Some(Variant::Array(steps)) = cue.get(key) else {
            return Err(format!("{path}.{key}: expected array").into());
        };
        let steps = steps
            .items
            .iter()
            .map(|step| {
                let step = step
                    .as_dict()
                    .ok_or_else(|| format!("{path}.{key}: expected dictionaries"))?;
                Ok(object([
                    ("lane", integer(step, "lane")?.into()),
                    (
                        "edge_up",
                        step.get("edge_up").cloned().unwrap_or(Variant::Nil),
                    ),
                    (
                        "checkpoint_id",
                        step.get("checkpoint_id").cloned().unwrap_or(Variant::Nil),
                    ),
                    ("after_usec", integer(step, "after_usec")?.into()),
                    ("heard_usec", integer(step, "heard_usec")?.into()),
                ]))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Variant::Array(Array::new(steps)))
    };
    Ok(object([
        ("known_usec", integer(cue, "known_usec")?.into()),
        ("beat_usec", integer(cue, "beat_usec")?.into()),
        ("wind", steps("wind")?),
        ("steps", steps("steps")?),
        ("rhythm", cue.get("rhythm").cloned().unwrap_or(Variant::Nil)),
    ]))
}

/// The fields of `reference_cue`, in its order.
fn cue_value(cue: Option<&Cue>) -> Variant {
    let Some(cue) = cue else {
        return Variant::Nil;
    };
    let steps = |steps: &[CueStep]| {
        Variant::Array(Array::new(
            steps
                .iter()
                .map(|step| {
                    object([
                        ("lane", step.lane.into()),
                        ("edge_up", Variant::Bool(step.edge_up)),
                        ("checkpoint_id", step.checkpoint_id.into()),
                        ("after_usec", step.after_usec.into()),
                        ("heard_usec", step.heard_usec.into()),
                    ])
                })
                .collect(),
        ))
    };
    object([
        ("known_usec", cue.known_usec.into()),
        ("beat_usec", cue.beat_usec.into()),
        ("wind", steps(&cue.wind)),
        ("steps", steps(&cue.steps)),
        ("rhythm", Variant::Bool(cue.rhythm)),
    ])
}

/// What the router sends while the swing is in hand, as a trace records it, its lanes and buttons
/// as plain lists.
fn reference_listen(view: &Dict, path: &str) -> Result<Variant> {
    let Some(Variant::Dict(listen)) = view.get("swing_listen") else {
        return Err(format!("{path}.swing_listen: expected dictionary").into());
    };
    let path = format!("{path}.swing_listen");
    let lanes: Vec<Variant> = match listen.get("lanes") {
        Some(Variant::PackedStringArray(lanes)) => {
            lanes.iter().map(|lane| lane.as_str().into()).collect()
        }
        Some(Variant::Array(lanes)) => lanes.items.clone(),
        _ => return Err(format!("{path}.lanes: expected strings").into()),
    };
    let buttons: Vec<Variant> = match listen.get("buttons") {
        Some(Variant::PackedInt32Array(buttons)) => {
            buttons.iter().map(|&b| i64::from(b).into()).collect()
        }
        Some(Variant::PackedInt64Array(buttons)) => buttons.iter().map(|&b| b.into()).collect(),
        Some(Variant::Array(buttons)) => buttons.items.clone(),
        _ => return Err(format!("{path}.buttons: expected integers").into()),
    };
    let flag = |key: &str| listen.get(key).cloned().unwrap_or(Variant::Nil);
    Ok(object([
        ("stamps", flag("stamps")),
        ("lanes", Variant::Array(Array::new(lanes))),
        ("buttons", Variant::Array(Array::new(buttons))),
        ("pointer", flag("pointer")),
        ("capture", flag("capture")),
    ]))
}

/// The fields of `reference_listen`, in its order.
fn listen_value(listen: &SwingListen) -> Variant {
    object([
        ("stamps", Variant::Bool(listen.stamps)),
        (
            "lanes",
            Variant::Array(Array::new(
                listen.lanes.iter().map(|&lane| lane.into()).collect(),
            )),
        ),
        (
            "buttons",
            Variant::Array(Array::new(
                listen.buttons.iter().map(|&b| b.into()).collect(),
            )),
        ),
        ("pointer", Variant::Bool(listen.pointer)),
        ("capture", Variant::Bool(listen.capture)),
    ])
}

/// A TIMED event's reading, as a trace records it: the reference drops each gap's name.
fn reference_timing(event: &Dict, path: &str) -> Result<Variant> {
    let Some(Variant::Dict(timing)) = event.get("timing") else {
        return Ok(Variant::Nil);
    };
    let path = format!("{path}.timing");
    let Some(Variant::Array(gaps)) = timing.get("gaps") else {
        return Err(format!("{path}.gaps: expected array").into());
    };
    let gaps = gaps
        .items
        .iter()
        .map(|gap| {
            let gap = gap
                .as_dict()
                .ok_or_else(|| format!("{path}.gaps: expected dictionaries"))?;
            Ok(object([
                ("measured_ms", real(gap, "measured_ms", &path)?.into()),
                ("target_ms", real(gap, "target_ms", &path)?.into()),
            ]))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(object([
        ("swing_usec", integer(timing, "swing_usec")?.into()),
        ("gaps", Variant::Array(Array::new(gaps))),
    ]))
}

fn timing_value(timing: Option<&TimingReading>) -> Variant {
    let Some(timing) = timing else {
        return Variant::Nil;
    };
    let gaps = timing
        .gaps
        .iter()
        .map(|gap| {
            object([
                ("measured_ms", gap.measured_ms.into()),
                ("target_ms", gap.target_ms.into()),
            ])
        })
        .collect();
    object([
        ("swing_usec", timing.swing_usec.into()),
        ("gaps", Variant::Array(Array::new(gaps))),
    ])
}

/// A swing style's panel as a trace records it: the reference drops its text, the hint, the note
/// and each lane's label.
pub(super) fn reference_panel(view: &Dict, path: &str) -> Result<Variant> {
    let Some(Variant::Dict(panel)) = view.get("swing_panel") else {
        return Ok(Variant::Nil);
    };
    let path = format!("{path}.swing_panel");
    let field = |fields: &Dict, key: &str| fields.get(key).cloned().unwrap_or(Variant::Nil);
    let Some(Variant::Array(lanes)) = panel.get("lanes") else {
        return Err(format!("{path}.lanes: expected array").into());
    };
    let lanes = lanes
        .items
        .iter()
        .map(|lane| {
            let lane = lane
                .as_dict()
                .ok_or_else(|| format!("{path}.lanes: expected dictionaries"))?;
            let target = match lane.get("target") {
                Some(Variant::Dict(target)) => object([
                    ("from_usec", integer(target, "from_usec")?.into()),
                    ("to_usec", integer(target, "to_usec")?.into()),
                    ("at_usec", integer(target, "at_usec")?.into()),
                ]),
                _ => Variant::Nil,
            };
            Ok(object([
                ("held", field(lane, "held")),
                ("down_usec", integer(lane, "down_usec")?.into()),
                ("up_usec", integer(lane, "up_usec")?.into()),
                ("target", target),
                ("target_on_press", field(lane, "target_on_press")),
                ("checkpoint_id", field(lane, "checkpoint_id")),
            ]))
        })
        .collect::<Result<Vec<_>>>()?;
    let pendulum = match panel.get("pendulum") {
        Some(Variant::Dict(pendulum)) => {
            let trail = match pendulum.get("trail") {
                Some(Variant::PackedVector2Array(trail)) => trail
                    .values
                    .iter()
                    .map(|&[arm, club]| vec2(arm, club))
                    .collect(),
                _ => return Err(format!("{path}.pendulum.trail: expected vectors").into()),
            };
            let mut values = vec![("holding", field(pendulum, "holding"))];
            for key in PENDULUM_REALS {
                values.push((key, real(pendulum, key, &path)?.into()));
            }
            values.push(("trail", Variant::Array(Array::new(trail))));
            Variant::Dict(object_dict(values))
        }
        _ => Variant::Nil,
    };
    Ok(object([
        ("lanes", Variant::Array(Array::new(lanes))),
        ("pendulum", pendulum),
        ("guide", field(panel, "guide")),
        ("at_usec", integer(panel, "at_usec")?.into()),
    ]))
}

const PENDULUM_REALS: [&str; 5] = [
    "arm_rad",
    "club_rad",
    "top_rad",
    "target_release_rad",
    "reach_rad",
];

/// The fields of `reference_panel`, in its order.
pub(super) fn panel_value(panel: Option<&Panel>) -> Variant {
    let Some(panel) = panel else {
        return Variant::Nil;
    };
    let lanes = panel
        .lanes
        .iter()
        .map(|lane| {
            object([
                ("held", Variant::Bool(lane.held)),
                ("down_usec", lane.down_usec.into()),
                ("up_usec", lane.up_usec.into()),
                (
                    "target",
                    lane.target.map_or(Variant::Nil, |target| {
                        object([
                            ("from_usec", target.from_usec.into()),
                            ("to_usec", target.to_usec.into()),
                            ("at_usec", target.at_usec.into()),
                        ])
                    }),
                ),
                ("target_on_press", Variant::Bool(lane.target_on_press)),
                ("checkpoint_id", lane.checkpoint_id.as_str().into()),
            ])
        })
        .collect();
    let pendulum = panel.pendulum.as_ref().map_or(Variant::Nil, |pendulum| {
        let reals = [
            pendulum.arm_rad,
            pendulum.club_rad,
            pendulum.top_rad,
            pendulum.target_release_rad,
            pendulum.reach_rad,
        ];
        let mut values = vec![("holding", Variant::Bool(pendulum.holding))];
        values.extend(
            PENDULUM_REALS
                .into_iter()
                .zip(reals)
                .map(|(key, value)| (key, value.into())),
        );
        let trail = pendulum
            .trail
            .iter()
            .map(|&[arm, club]| vec2(arm, club))
            .collect();
        values.push(("trail", Variant::Array(Array::new(trail))));
        Variant::Dict(object_dict(values))
    });
    object([
        ("lanes", Variant::Array(Array::new(lanes))),
        ("pendulum", pendulum),
        ("guide", Variant::Bool(panel.guide)),
        ("at_usec", panel.at_usec.into()),
    ])
}

pub(super) fn meter_value(meter: Option<&SwingView>) -> Variant {
    let Some(meter) = meter else {
        return Variant::Nil;
    };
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

/// The report's numbers in groups that take their own bounds: the ball and the club at impact,
/// the flight's lengths, its air time and landing, the club's face, and the swing's.
const REPORT_GROUPS: [(&str, &[&str]); 5] = [
    (
        "launch",
        &[
            "ball_speed_mps",
            "launch_angle_rad",
            "launch_direction_rad",
            "spin_rate_rad_s",
            "spin_axis_rad",
            "club_speed_mps",
            "smash_factor",
            "attack_angle_rad",
            "club_path_rad",
            "face_angle_rad",
            "face_to_path_rad",
            "dynamic_loft_rad",
            "strike_toe_m",
            "strike_up_m",
        ],
    ),
    (
        "flight",
        &[
            "carry_m",
            "total_m",
            "offline_m",
            "total_offline_m",
            "apex_m",
            "proximity_m",
        ],
    ),
    ("landing", &["hang_time_s", "land_angle_rad"]),
    (
        "club",
        &[
            "best_up_m",
            "face_half_width_m",
            "face_height_m",
            "face_center_height_m",
        ],
    ),
    (
        "swing",
        &["power", "target_power", "timing_error_s", "timing_fault"],
    ),
];

const REPORT_FLAGS: [&str; 3] = ["is_wood", "timed_out", "on_time"];

const REPORT_CODES: [&str; 3] = ["quality", "end", "cause"];

const PLAYBACK_REALS: [&str; 2] = ["time_s", "rest_s"];

const PLAYBACK_FLAGS: [&str; 3] = ["landed", "at_rest", "holed"];

const HOLE_COUNTS: [&str; 11] = [
    "number",
    "par",
    "length_yd",
    "stroke",
    "strokes",
    "penalties",
    "prompt",
    "selected_option",
    "relief_available",
    "relief_menu",
    "provisional",
];

/// What every view draws, in any phase: the ball, the hole's numbers, the playback and the
/// last stroke's report.
fn reference_common_fields(view: &Dict, path: &str) -> Result<Vec<(&'static str, Variant)>> {
    let hole = dict(view, "hole_view")?;
    let mut counts = Vec::new();
    for key in HOLE_COUNTS {
        counts.push((key, hole.get(key).cloned().unwrap_or(Variant::Nil)));
    }
    for key in ["on_green", "on_tee"] {
        counts.push((key, hole.get(key).cloned().unwrap_or(Variant::Nil)));
    }
    counts.push(("pin", wide(hole.get("pin"))?));
    counts.push(("tee_offset", wide(hole.get("tee_offset"))?));
    counts.push(("landing", finite_point(hole.get("landing"))?));
    let relief = match hole.get("relief") {
        Some(Variant::Dict(relief)) => {
            let outline = match relief.get("outline") {
                Some(Variant::PackedVector2Array(outline)) => Variant::Array(Array::new(
                    outline.values.iter().map(|&[x, z]| vec2(x, z)).collect(),
                )),
                _ => return Err(format!("{path}.hole_view.relief.outline: expected points").into()),
            };
            object([
                ("reference", wide(relief.get("reference"))?),
                ("original", wide(relief.get("original"))?),
                ("hole", wide(relief.get("hole"))?),
                (
                    "on_line",
                    relief.get("on_line").cloned().unwrap_or(Variant::Nil),
                ),
                ("reach_m", real(relief, "reach_m", path)?.into()),
                ("outline", outline),
                ("spots", points(relief.get("spots"))?),
                (
                    "selected",
                    Variant::Int(integer(relief, "selected")?.into()),
                ),
            ])
        }
        _ => Variant::Nil,
    };
    counts.push(("relief", relief));
    let Some(Variant::Array(card)) = hole.get("card") else {
        return Err(format!("{path}.hole_view.card: expected array").into());
    };
    let card = card
        .items
        .iter()
        .map(|shot| {
            let shot = shot
                .as_dict()
                .ok_or(format!("{path}.hole_view.card: expected a shot"))?;
            Ok(object([
                ("number", Variant::Int(integer(shot, "number")?.into())),
                ("from", wide(shot.get("from"))?),
                ("rest", wide(shot.get("rest"))?),
                ("distance_m", real(shot, "distance_m", path)?.into()),
                (
                    "rest_surface",
                    Variant::Int(integer(shot, "rest_surface")?.into()),
                ),
                (
                    "penalty_strokes",
                    Variant::Int(integer(shot, "penalty_strokes")?.into()),
                ),
            ]))
        })
        .collect::<Result<Vec<_>>>()?;
    counts.push(("card", Variant::Array(Array::new(card))));
    let playback = reference_playback(view, path)?;
    let report = match view.get("report") {
        Some(Variant::Dict(report)) => reference_report(report, path)?,
        _ => Variant::Nil,
    };
    Ok(vec![
        ("phase", view.get("phase").cloned().unwrap_or(Variant::Nil)),
        ("round", reference_round(view, path)?),
        ("ball_position", wide(view.get("ball_position"))?),
        ("hole", Variant::Dict(object_dict(counts))),
        ("playback", playback),
        ("report", report),
        (
            "report_landed",
            view.get("report_landed").cloned().unwrap_or(Variant::Nil),
        ),
        (
            "report_final",
            view.get("report_final").cloned().unwrap_or(Variant::Nil),
        ),
    ])
}

fn common_fields(view: &ConsoleView) -> Vec<(&'static str, Variant)> {
    let hole = &view.hole;
    let card = hole
        .card
        .iter()
        .map(|shot| {
            object([
                ("number", (shot.number as i64).into()),
                ("from", vec3(point3(shot.from))),
                ("rest", vec3(point3(shot.rest))),
                ("distance_m", shot.distance.exact_m.into()),
                ("rest_surface", (shot.rest_surface as i64).into()),
                ("penalty_strokes", (shot.penalties as i64).into()),
            ])
        })
        .collect();
    let counts = vec![
        ("number", hole.number.into()),
        ("par", hole.par.into()),
        ("length_yd", hole.length_yd.into()),
        ("stroke", (hole.stroke as i64).into()),
        ("strokes", (hole.strokes as i64).into()),
        ("penalties", (hole.penalties as i64).into()),
        ("prompt", (hole.prompt as i64).into()),
        ("selected_option", (hole.selected_option as i64).into()),
        ("relief_available", Variant::Bool(hole.relief_available)),
        ("relief_menu", Variant::Bool(hole.relief_menu)),
        ("provisional", Variant::Bool(hole.provisional)),
        ("on_green", Variant::Bool(hole.on_green)),
        ("on_tee", Variant::Bool(hole.on_tee)),
        ("pin", vec3(hole.pin)),
        ("tee_offset", vec3(hole.tee_offset)),
        ("landing", hole.landing.map_or(Variant::Nil, vec3)),
        (
            "relief",
            hole.relief.as_ref().map_or(Variant::Nil, relief_value),
        ),
        ("card", Variant::Array(Array::new(card))),
    ];
    let stroke = &view.stroke;
    vec![
        ("phase", (stroke.phase as i64).into()),
        (
            "round",
            view.round.as_ref().map_or(Variant::Nil, round_value),
        ),
        ("ball_position", vec3(stroke.ball_position)),
        ("hole", Variant::Dict(object_dict(counts))),
        ("playback", playback_value(stroke.playback)),
        (
            "report",
            stroke.report.as_ref().map_or(Variant::Nil, report_value),
        ),
        ("report_landed", Variant::Bool(stroke.report_landed)),
        ("report_final", Variant::Bool(stroke.report_final)),
    ]
}

const COLUMN_COUNTS: [&str; 5] = ["par", "yards", "strokes", "putts", "penalties"];

const COLUMN_FLAGS: [&str; 4] = ["picked_up", "ended", "is_sum", "current"];

/// What a round shows beside the hole: the card's numbers, whether pick-up is on, whether the
/// walk card is up, and whether the round is over. None outside a round.
fn reference_round(view: &Dict, path: &str) -> Result<Variant> {
    let Some(Variant::Dict(round)) = view.get("round_view") else {
        return Ok(Variant::Nil);
    };
    let Some(Variant::Array(columns)) = round.get("columns") else {
        return Err(format!("{path}.round_view.columns: expected array").into());
    };
    let columns = columns
        .items
        .iter()
        .map(|column| {
            let column = column
                .as_dict()
                .ok_or(format!("{path}.round_view.columns: expected a column"))?;
            let mut fields = Vec::new();
            for key in COLUMN_COUNTS {
                fields.push((key, Variant::Int(integer(column, key)?.into())));
            }
            for key in COLUMN_FLAGS {
                fields.push((key, column.get(key).cloned().unwrap_or(Variant::Nil)));
            }
            Ok(Variant::Dict(object_dict(fields)))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(object([
        ("columns", Variant::Array(Array::new(columns))),
        (
            "pick_up_enabled",
            round
                .get("pick_up_enabled")
                .cloned()
                .unwrap_or(Variant::Nil),
        ),
        (
            "walk",
            Variant::Bool(matches!(round.get("walk"), Some(Variant::Dict(_)))),
        ),
        ("done", round.get("done").cloned().unwrap_or(Variant::Nil)),
    ]))
}

fn round_value(round: &RoundView) -> Variant {
    let columns = round
        .columns
        .iter()
        .map(|column| {
            let counts = [
                column.par,
                column.yards,
                column.strokes,
                column.putts,
                column.penalties,
            ];
            let flags = [
                column.picked_up,
                column.ended,
                column.hole.is_none(),
                column.current,
            ];
            Variant::Dict(object_dict(
                COLUMN_COUNTS
                    .into_iter()
                    .zip(counts.map(Variant::from))
                    .chain(COLUMN_FLAGS.into_iter().zip(flags.map(Variant::Bool))),
            ))
        })
        .collect();
    object([
        ("columns", Variant::Array(Array::new(columns))),
        ("pick_up_enabled", Variant::Bool(round.pick_up_enabled)),
        ("walk", Variant::Bool(round.walk.is_some())),
        ("done", Variant::Bool(round.done)),
    ])
}

pub(super) fn reference_playback(view: &Dict, path: &str) -> Result<Variant> {
    Ok(match view.get("playback") {
        Some(Variant::Dict(playback)) => {
            let mut fields = vec![("ball", wide(playback.get("ball"))?)];
            for key in PLAYBACK_REALS {
                fields.push((key, real(playback, key, path)?.into()));
            }
            // NAN where no lie is rolled at rest, as on the range.
            let sits = real(playback, "rest_sits_m", path)?;
            fields.push((
                "rest_sits_m",
                if sits.is_nan() {
                    Variant::Nil
                } else {
                    sits.into()
                },
            ));
            for key in PLAYBACK_FLAGS {
                fields.push((key, playback.get(key).cloned().unwrap_or(Variant::Nil)));
            }
            Variant::Dict(object_dict(fields))
        }
        _ => Variant::Nil,
    })
}

pub(super) fn playback_value(playback: Option<PlaybackView>) -> Variant {
    playback.map_or(Variant::Nil, |playback| {
        object([
            ("ball", vec3(playback.ball)),
            ("time_s", playback.time_s.into()),
            ("rest_s", playback.rest_s.into()),
            (
                "rest_sits_m",
                playback.rest_sits_m.map_or(Variant::Nil, Variant::from),
            ),
            ("landed", Variant::Bool(playback.landed)),
            ("at_rest", Variant::Bool(playback.at_rest)),
            ("holed", Variant::Bool(playback.holed)),
        ])
    })
}

pub(super) fn reference_report(report: &Dict, path: &str) -> Result<Variant> {
    let mut fields = Vec::new();
    for (group, keys) in REPORT_GROUPS {
        let values = keys
            .iter()
            .map(|key| Ok((*key, real(report, key, path)?.into())))
            .collect::<Result<Vec<_>>>()?;
        fields.push((group, Variant::Dict(object_dict(values))));
    }
    for key in REPORT_FLAGS {
        fields.push((key, report.get(key).cloned().unwrap_or(Variant::Nil)));
    }
    for key in REPORT_CODES {
        fields.push((key, Variant::Int(integer(report, key)?.into())));
    }
    Ok(Variant::Dict(object_dict(fields)))
}

pub(super) fn report_value(report: &ShotReport) -> Variant {
    let groups: [&[Real]; 5] = [
        &[
            report.ball_speed_mps,
            report.launch_angle_rad,
            report.launch_direction_rad,
            report.spin_rate_rad_s,
            report.spin_axis_rad,
            report.club_speed_mps,
            report.smash_factor,
            report.attack_angle_rad,
            report.club_path_rad,
            report.face_angle_rad,
            report.face_to_path_rad,
            report.dynamic_loft_rad,
            report.strike_toe_m,
            report.strike_up_m,
        ],
        &[
            report.carry.exact_m,
            report.total.exact_m,
            report.offline.exact_m,
            report.total_offline.exact_m,
            report.apex_m,
            report.proximity.exact_m,
        ],
        &[report.hang_time_s, report.land_angle_rad],
        &[
            report.best_up_m,
            report.face_half_width_m,
            report.face_height_m,
            report.face_center_height_m,
        ],
        &[
            report.power,
            report.target_power,
            report.timing_error_s,
            report.timing_fault,
        ],
    ];
    let mut fields: Vec<(&str, Variant)> = REPORT_GROUPS
        .into_iter()
        .zip(groups)
        .map(|((group, keys), values)| {
            let values = keys
                .iter()
                .zip(values)
                .map(|(key, value)| (*key, (*value).into()));
            (group, Variant::Dict(object_dict(values)))
        })
        .collect();
    fields.push(("is_wood", Variant::Bool(report.is_wood)));
    fields.push(("timed_out", Variant::Bool(report.timed_out)));
    fields.push(("on_time", Variant::Bool(report.on_time)));
    fields.push(("quality", (report.quality as i64).into()));
    fields.push(("end", (report.end as i64).into()));
    // The reference's ShotReport.Cause, in its order.
    let cause: i64 = match report.cause {
        ShotCause::None => 0,
        ShotCause::Strike => 1,
        ShotCause::Timing => 2,
        ShotCause::Power => 3,
        ShotCause::Swing => 4,
    };
    fields.push(("cause", cause.into()));
    Variant::Dict(object_dict(fields))
}

const HUD_NUMBERS: [&str; 10] = [
    "target_distance_m",
    "plays_like_m",
    "nominal_carry_m",
    "stock_carry_m",
    "aim_distance_m",
    "range_distance_m",
    "range_rise_m",
    "range_plays_like_m",
    "nominal_roll_m",
    "face_half_width_m",
];

pub(super) fn reference_hud(hud: &Dict, path: &str) -> Result<Variant> {
    let mut fields = vec![
        ("level", Variant::Int(integer(hud, "level")?.into())),
        ("bag_index", Variant::Int(integer(hud, "bag_index")?.into())),
        ("wind_mph", Variant::Int(integer(hud, "wind_mph")?.into())),
        ("face_height_m", real(hud, "face_height_m", path)?.into()),
        ("felt_wind_mps", wide(hud.get("felt_wind_mps"))?),
        ("flag_wind_mps", wide(hud.get("flag_wind_mps"))?),
        ("putt_line", points(hud.get("putt_line"))?),
    ];
    for key in ["face_is_wood", "putting"] {
        fields.push((key, hud.get(key).cloned().unwrap_or(Variant::Nil)));
    }
    for key in HUD_NUMBERS {
        fields.push((key, optional_real(hud, key, path)?));
    }
    Ok(Variant::Dict(object_dict(fields)))
}

pub(super) fn hud_value(hud: &HudView) -> Variant {
    // The reference's PlaySettings.InfoLevel, in its order.
    let level: i64 = match hud.mode {
        Mode::Easy => 0,
        Mode::Caddie => 1,
        Mode::Tour => 2,
    };
    let numbers: [Option<Real>; 10] = [
        Some(hud.target_distance_m),
        hud.plays_like_m,
        hud.nominal_carry_m,
        hud.stock_carry_m,
        hud.aim_distance_m,
        hud.range_distance_m,
        hud.range_rise_m,
        hud.range_plays_like_m,
        hud.nominal_roll_m,
        Some(hud.face_half_width_m),
    ];
    let mut fields = vec![
        ("level", level.into()),
        ("bag_index", hud.bag_index.into()),
        ("wind_mph", hud.wind_mph.into()),
        ("face_height_m", hud.face_height_m.into()),
        ("felt_wind_mps", vec3(hud.felt_wind_mps)),
        ("flag_wind_mps", vec3(hud.flag_wind_mps)),
        (
            "putt_line",
            Variant::Array(Array::new(
                hud.putt_line.iter().copied().map(vec3).collect(),
            )),
        ),
        ("face_is_wood", Variant::Bool(hud.face_is_wood)),
        ("putting", Variant::Bool(hud.putting)),
    ];
    fields.extend(
        HUD_NUMBERS
            .into_iter()
            .zip(numbers)
            .map(|(key, value)| (key, value.map_or(Variant::Nil, Variant::from))),
    );
    Variant::Dict(object_dict(fields))
}

/// A number the reference shows, or nil for one it does not (NAN, projected as null).
fn optional_real(dict: &Dict, key: &str, path: &str) -> Result<Variant> {
    match dict.get(key) {
        None | Some(Variant::Nil) => Ok(Variant::Nil),
        Some(Variant::Float(value)) if value.value().is_nan() => Ok(Variant::Nil),
        _ => Ok(real(dict, key, path)?.into()),
    }
}

/// A packed array of points, as vectors at double width.
fn points(value: Option<&Variant>) -> Result<Variant> {
    match value {
        Some(Variant::PackedVector3Array(points)) => Ok(Variant::Array(Array::new(
            points
                .values
                .iter()
                .map(|&[x, y, z]| vec3(Vec3::new(x, y, z)))
                .collect(),
        ))),
        _ => Err("expected a PackedVector3Array".into()),
    }
}

/// A point the reference may leave at infinity for none.
fn finite_point(value: Option<&Variant>) -> Result<Variant> {
    let point = vector3(value)?;
    Ok(if point.x.is_finite() {
        vec3(point)
    } else {
        Variant::Nil
    })
}

fn relief_value(relief: &ReliefView) -> Variant {
    object([
        ("reference", vec3(relief.reference)),
        ("original", vec3(relief.original)),
        ("hole", vec3(relief.hole)),
        ("on_line", Variant::Bool(relief.on_line)),
        ("reach_m", relief.reach_m.into()),
        (
            "outline",
            Variant::Array(Array::new(
                relief
                    .outline
                    .iter()
                    .map(|point| vec2(point.x, point.y))
                    .collect(),
            )),
        ),
        (
            "spots",
            Variant::Array(Array::new(relief.spots.iter().copied().map(vec3).collect())),
        ),
        ("selected", (relief.selected as i64).into()),
    ])
}

fn point3(point: [Real; 3]) -> Vec3 {
    Vec3::new(point[0], point[1], point[2])
}

pub(super) fn phase_of(value: Option<&Variant>, path: &str) -> Result<Phase> {
    match value {
        Some(Variant::Int(code)) => usize::try_from(code.value())
            .ok()
            .and_then(|code| VIEW_PHASES.get(code).copied())
            .ok_or_else(|| format!("{path}.phase: unknown phase").into()),
        _ => Err(format!("{path}.phase: expected an int").into()),
    }
}

pub(super) fn dict<'a>(dict: &'a Dict, key: &str) -> Result<&'a Dict> {
    dict.get(key)
        .and_then(Variant::as_dict)
        .ok_or_else(|| format!("{key}: expected dictionary").into())
}

pub(super) fn integer(dict: &Dict, key: &str) -> Result<i64> {
    match dict.get(key) {
        Some(Variant::Int(value)) => Ok(value.value()),
        _ => Err(format!("{key}: expected int").into()),
    }
}

pub(super) fn real(dict: &Dict, key: &str, path: &str) -> Result<Real> {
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
pub(super) fn wide(value: Option<&Variant>) -> Result<Variant> {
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

pub(super) fn vec3(point: Vec3) -> Variant {
    Variant::Vector3(Components {
        values: [point.x, point.y, point.z],
        width: FloatWidth::Double,
    })
}

pub(super) fn vec2(x: Real, y: Real) -> Variant {
    Variant::Vector2(Components {
        values: [x, y],
        width: FloatWidth::Double,
    })
}

pub(super) fn object<const N: usize>(fields: [(&str, Variant); N]) -> Variant {
    Variant::Dict(object_dict(fields))
}

pub(super) fn object_dict<'a>(fields: impl IntoIterator<Item = (&'a str, Variant)>) -> Dict {
    Dict::new(
        fields
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(phase: i64, spots: usize, ball_x: Real) -> Variant {
        let spots = Variant::PackedVector3Array(Components {
            values: vec![[0.0; 3]; spots],
            width: FloatWidth::Single,
        });
        object([
            ("call", "view".into()),
            (
                "result",
                object([
                    ("phase", phase.into()),
                    ("ball_radius_m", 0.02.into()),
                    (
                        "ball_position",
                        Variant::Vector3(Components {
                            values: [ball_x, 0.0, 0.0],
                            width: FloatWidth::Single,
                        }),
                    ),
                    (
                        "hole_view",
                        object([("relief", object([("spots", spots)]))]),
                    ),
                ]),
            ),
        ])
    }

    fn handle(record_changed: bool) -> Variant {
        let kind = if record_changed {
            EventKind::RecordChanged
        } else {
            EventKind::Message
        };
        object([
            ("call", "handle".into()),
            (
                "result",
                Variant::Array(Array::new(vec![object([("kind", (kind as i64).into())])])),
            ),
        ])
    }

    #[test]
    fn each_drop_takes_the_rest_its_next_address_shows() {
        let calls = [
            // A drop refused, then a drop that must be dropped again, then one that stays.
            view(3, 7, 0.0),
            handle(false),
            view(3, 7, 0.0),
            handle(true),
            view(3, 7, 0.0),
            handle(true),
            view(0, 0, 4.0),
            // Two drops with no view between them, and a relief choice with no spots shown.
            view(3, 0, 0.0),
            handle(true),
            view(3, 5, 0.0),
            handle(true),
            handle(true),
            view(0, 0, 9.0),
        ];
        let rests = rests_after_drops(&calls).unwrap();
        assert_eq!(
            rests,
            [
                None,
                Some(Vec3::new(4.0, 0.02, 0.0)),
                None,
                Some(Vec3::new(9.0, 0.02, 0.0)),
            ]
        );
    }
}
