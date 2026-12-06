//! `GolfSession`: a hole, a round or the range, driven by stamped commands, as the game's console.

use std::sync::Arc;

use godot::prelude::*;
use golf_sim::{
    base::{ClubId, Seed, variant::Variant as Variant_},
    conditions::{
        analysis::value::CourseAnalysis, generate, plan::RoundPlan, request::RoundRequest,
    },
    console::{
        Console, Event, EventKind, command::Command, round::RoundConsole, swing_styles::SwingSetup,
    },
    hole::{Hole, InRound, prompt::ActionRefusal},
    range::{Range, setup::RangeSetup},
    records::{
        hole::{Entry, HoleRecord},
        round::PickUpRule,
    },
    setup::{HoleSetup, Profile},
    stroke::played::SchemeSwing,
    swing::scheme::tape::Tape,
};

use crate::{GolfCourse, convert, log, view};

enum Play {
    Hole(Box<Console>),
    Round(Box<RoundConsole>),
    Range(Box<Range>),
}

/// One session of play. Each call runs on Godot's main thread and returns when the core is done.
#[derive(GodotClass)]
#[class(no_init, base = RefCounted)]
pub struct GolfSession {
    play: Play,
}

#[godot_api]
impl GolfSession {
    /// Hole `hole` of `course` from the `tees` tees. `day` is null for the constant day, a seed
    /// for a random generated day, or a round request's dictionary (seed, year, month, day,
    /// tee_time_s). `seed` seeds the hole's strokes. `profile` is the profile file's dictionary,
    /// or empty for the default player, with the session's swing setup text under `swing_setup`
    /// when the host has one, which the hole's record keeps. The hole keeps the last `traces` strokes' traces. Null
    /// with a warning in the log when the hole or its day does not open.
    #[func]
    fn open_hole(
        course: Gd<GolfCourse>,
        hole: i64,
        tees: GString,
        day: Variant,
        seed: i64,
        profile: Variant,
        traces: i64,
    ) -> Option<Gd<Self>> {
        opened("open_hole", || {
            let course = course.bind();
            let profile = profile_of(&profile)?;
            let (mut setup, round) = if day.is_nil() {
                let mut setup = HoleSetup::standard(course.course(), hole, Seed(seed));
                setup.tee_id = tees.to_string();
                (setup, None)
            } else {
                let day = Day::generate(&course, &request_of(&day)?)?;
                let mut setup =
                    HoleSetup::in_round(course.course(), &day.plan, hole, &tees.to_string());
                setup.seed = Seed(seed);
                (setup, Some(day.in_round()))
            };
            setup.settings = profile.settings;
            let hole = Hole::start_in(Arc::clone(course.course()), setup, round)
                .map_err(|error| error.to_string())?;
            Ok(Play::Hole(Box::new(Console::new(
                hole.with_traces(count(traces)),
                profile,
            ))))
        })
    }

    /// A round of `course` on the generated day `day` (a seed or a round request's dictionary)
    /// from the `tees` tees, opening on the day's briefing. A round keeps no traces yet.
    #[func]
    fn open_round(
        course: Gd<GolfCourse>,
        day: Variant,
        tees: GString,
        profile: Variant,
    ) -> Option<Gd<Self>> {
        opened("open_round", || {
            let course = course.bind();
            let profile = profile_of(&profile)?;
            let day = Day::generate(&course, &request_of(&day)?)?;
            let console = RoundConsole::start(
                Arc::clone(course.course()),
                day.plan,
                day.analysis,
                &tees.to_string(),
                PickUpRule::default(),
                profile,
                HoleRecord::console_driver(),
            )
            .map_err(|error| error.to_string())?;
            Ok(Play::Round(Box::new(console)))
        })
    }

    /// The practice range, with the profile's stored choices and attempts seeded from `seed`.
    #[func]
    fn open_range(seed: i64, profile: Variant) -> Option<Gd<Self>> {
        opened("open_range", || {
            let profile = profile_of(&profile)?;
            let setup = RangeSetup::from_choices(&profile.range_choices, Seed(seed));
            Ok(Play::Range(Box::new(Range::new(setup, profile))))
        })
    }

    /// A hole record applied again on `course`. With `before_swing` of 1 or more, it stops
    /// before that swing, counted as the record's stroke entries (penalty strokes are not
    /// swings), so a feedback bundle's moment opens at its address. A hole of a generated round
    /// generates its day again from the record's request.
    #[func]
    fn resume(
        course: Gd<GolfCourse>,
        record: PackedByteArray,
        before_swing: i64,
        profile: Variant,
        traces: i64,
    ) -> Option<Gd<Self>> {
        opened("resume", || {
            let course = course.bind();
            let profile = profile_of(&profile)?;
            let mut record =
                HoleRecord::from_bytes(record.as_slice()).map_err(|error| error.to_string())?;
            if before_swing >= 1 && !truncate_before(&mut record, count(before_swing)) {
                log::refused(&format!(
                    "GolfSession.resume: the record has fewer than {before_swing} swings, so all of it applies"
                ));
            }
            let round = match &record.setup.round {
                Some(terms) => Some(Day::generate(&course, &terms.request)?.in_round()),
                None => None,
            };
            let bytes = record.to_bytes().map_err(|error| error.to_string())?;
            let hole = Hole::resume_in(Arc::clone(course.course()), &bytes, round)
                .map_err(|error| error.to_string())?;
            Ok(Play::Hole(Box::new(Console::new(
                hole.with_traces(count(traces)),
                profile,
            ))))
        })
    }

    /// The build's versions: the record format, the release, the golf-sim commit and each
    /// model's version, as a record stores them.
    #[func]
    fn versions() -> Variant {
        convert::godot_value(&Variant_::Dict(HoleRecord::build_versions()))
    }

    /// Applies a stamped input, as the game's `Command` snapshot writes it, typed or not. Returns
    /// the events it caused. An input the core refuses, or cannot read, gives one `Refused`
    /// event whose `text` says why.
    #[func]
    fn handle(&mut self, command: Variant) -> VarArray {
        let command = match convert::core_dict(&command)
            .and_then(|dict| Command::from_dict(&dict).map_err(|error| error.to_string()))
        {
            Ok(command) => command,
            Err(error) => {
                let time_usec = convert::dict_int(&command, "time_usec").unwrap_or(0);
                return self.refused(time_usec, &format!("unreadable command: {error}"));
            }
        };
        let time_usec = command.time_usec;
        let result = match &mut self.play {
            Play::Hole(console) => console.handle(command),
            Play::Round(console) => console.handle(command),
            Play::Range(range) => Ok(range.handle(command)),
        };
        self.events(result, time_usec)
    }

    /// Plays `club`, by its name such as "7iron", from the address at `time_usec` with an exact
    /// swing of `power` and `timing_fault`, along `aim` with the club's stock address, as the
    /// core's `Hole::act` plays that choice, and starts its playback. The record keeps the swing,
    /// so it replays. Away from an address, on the range, or for an unknown club, one `Refused`
    /// event says why.
    #[func]
    fn stroke_exact(
        &mut self,
        time_usec: i64,
        club: GString,
        aim: Vector3,
        power: f64,
        timing_fault: f64,
    ) -> VarArray {
        let Some(club) = ClubId::from_name(&club.to_string()) else {
            return self.refused(time_usec, &format!("unknown club {club}"));
        };
        if matches!(self.play, Play::Range(_)) {
            return self.refused(time_usec, "the range plays no exact stroke");
        }
        let aim = convert::vec3(aim);
        // What falls due before the stroke reaches the caller even when the stroke is refused.
        let mut events = self.advance(time_usec);
        let result = match &mut self.play {
            Play::Hole(console) => console.stroke_exact(time_usec, club, aim, power, timing_fault),
            Play::Round(console) => console.stroke_exact(time_usec, club, aim, power, timing_fault),
            Play::Range(_) => unreachable!("refused above"),
        };
        events.extend_array(&self.events(result, time_usec));
        events
    }

    /// Plays `club` from the address at `time_usec` with the scheme swing `tape` judges to, along
    /// `aim` with the club's stock address at the tape's planned swing length, as the core's
    /// `Hole::act` plays that choice, and starts its playback. `tape` is a swing tape in its record form, `SwingTape.to_dict()`,
    /// stamped in the session's clock. The core judges the tape, and the stroke plays its
    /// channels with no meter noise. `guide` is null, or whether the guide was drawn. The record
    /// keeps the swing and its tape, so it replays. A tape that does not judge to a shot, a club
    /// the core does not know, or a call away from an address or on the range gives one `Refused`
    /// event that says why.
    #[func]
    fn stroke_scheme(
        &mut self,
        time_usec: i64,
        club: GString,
        aim: Vector3,
        tape: Variant,
        guide: Variant,
    ) -> VarArray {
        let Some(club) = ClubId::from_name(&club.to_string()) else {
            return self.refused(time_usec, &format!("unknown club {club}"));
        };
        if matches!(self.play, Play::Range(_)) {
            return self.refused(time_usec, "the range plays no scheme stroke");
        }
        let guide = match guide.get_type() {
            VariantType::NIL => None,
            VariantType::BOOL => Some(guide.to::<bool>()),
            other => {
                return self.refused(time_usec, &format!("guide: expected a bool, got {other:?}"));
            }
        };
        let swing = convert::core_dict(&tape)
            .and_then(|dict| {
                Tape::from_variant(&Variant_::Dict(dict))
                    .ok_or_else(|| "expected a swing tape in its record form".to_owned())
            })
            .and_then(|tape| SchemeSwing::from_tape(&tape, guide));
        let swing = match swing {
            Ok(swing) => swing,
            Err(why) => return self.refused(time_usec, &format!("unplayable tape: {why}")),
        };
        let aim = convert::vec3(aim);
        let mut events = self.advance(time_usec);
        let result = match &mut self.play {
            Play::Hole(console) => console.stroke_scheme(time_usec, club, aim, swing),
            Play::Round(console) => console.stroke_scheme(time_usec, club, aim, swing),
            Play::Range(_) => unreachable!("refused above"),
        };
        events.extend_array(&self.events(result, time_usec));
        events
    }

    /// Moves the session's clock to `usec`: a swing that times out, a watch that ends.
    #[func]
    fn advance(&mut self, usec: i64) -> VarArray {
        let result = match &mut self.play {
            Play::Hole(console) => console.advance(usec),
            Play::Round(console) => console.advance(usec),
            Play::Range(range) => Ok(range.advance(usec)),
        };
        self.events(result, usec)
    }

    /// What a screen draws at `usec`. It changes nothing.
    #[func]
    fn view(&self, usec: i64) -> VarDictionary {
        match &self.play {
            Play::Hole(console) => view::console(&console.view(usec)),
            Play::Round(console) => view::console(&console.view(usec)),
            Play::Range(range) => view::range(&range.view(usec)),
        }
    }

    /// The last stroke's flight and roll: its samples, events, touchdowns and rest, from which
    /// a view draws the ball at any time of its playback. Null before the first stroke.
    #[func]
    fn last_result(&self) -> Variant {
        let result = match &self.play {
            Play::Hole(console) => console.last_result(),
            Play::Round(console) => console.last_result(),
            Play::Range(range) => range.last_result(),
        };
        result.map_or_else(Variant::nil, |result| {
            view::shot(&result.playback).to_variant()
        })
    }

    /// What the player at the hole's caddie level is told about the hole in play: the lie, the
    /// green's reading, the ruling's options. Null on the range.
    #[func]
    fn observe(&self) -> Variant {
        let hole = match &self.play {
            Play::Hole(console) => console.hole(),
            Play::Round(console) => console.hole(),
            Play::Range(_) => return Variant::nil(),
        };
        convert::serialized(&hole.observe(hole.record().setup.settings.info_mode))
    }

    /// The range's ground, stations and targets, which stay fixed for the session. Empty
    /// outside the range.
    #[func]
    fn layout(&self) -> VarDictionary {
        match &self.play {
            Play::Range(range) => view::layout(range.setup().layout()),
            _ => VarDictionary::new(),
        }
    }

    /// The record so far, as its file holds it: a hole's record, or a round's. Empty on the
    /// range.
    #[func]
    fn record(&self) -> PackedByteArray {
        let bytes = match &self.play {
            Play::Hole(console) => console.hole().record().to_bytes(),
            Play::Round(console) => console.record().and_then(|record| record.to_bytes()),
            Play::Range(_) => return PackedByteArray::new(),
        };
        match bytes {
            Ok(bytes) => PackedByteArray::from(bytes.as_slice()),
            Err(error) => {
                log::refused(&format!("GolfSession.record: {error}"));
                PackedByteArray::new()
            }
        }
    }

    /// The last `n` kept strokes' traces of the hole in play, oldest first, each as a dictionary
    /// of the trace's own fields.
    #[func]
    fn traces(&self, n: i64) -> VarArray {
        let hole = match &self.play {
            Play::Hole(console) => console.hole(),
            Play::Round(console) => console.hole(),
            Play::Range(_) => return VarArray::new(),
        };
        let traces = hole.traces();
        traces
            .iter()
            .skip(traces.len().saturating_sub(count(n)))
            .map(convert::serialized)
            .collect()
    }

    /// The last `n` lines of the core's log, oldest first.
    #[func]
    fn log_tail(n: i64) -> PackedStringArray {
        log::tail(count(n))
    }
}

impl GolfSession {
    fn events(&self, result: Result<Vec<Event>, ActionRefusal>, time_usec: i64) -> VarArray {
        match result {
            Ok(events) => {
                for event in &events {
                    tracing::debug!(target: "golf_sim_godot", kind = ?event.kind, time_usec = event.time_usec);
                }
                view::events(&events)
            }
            Err(refusal) => self.refused(time_usec, &refusal.to_string()),
        }
    }

    fn refused(&self, time_usec: i64, text: &str) -> VarArray {
        log::refused(&format!("GolfSession refused at {time_usec}: {text}"));
        let phase = match &self.play {
            Play::Hole(console) => console.phase(),
            Play::Round(console) => console.view(time_usec).stroke.phase,
            Play::Range(range) => range.view(time_usec).stroke.phase,
        };
        let mut event = view::event(&Event {
            kind: EventKind::Refused,
            time_usec,
            phase,
            report: None,
            timing: None,
        });
        event.set(&"text".to_variant(), &text.to_variant());
        VarArray::from(&[event.to_variant()])
    }
}

/// A generated day of a course: its round plan and the course analysis it was made from.
struct Day {
    plan: Arc<RoundPlan>,
    analysis: Arc<CourseAnalysis>,
}

impl Day {
    fn generate(course: &GolfCourse, request: &RoundRequest) -> Result<Self, String> {
        let analysis = course.analysis();
        let outcome = generate::generate(course.course(), &analysis, request);
        let plan = outcome.plan.ok_or(outcome.error)?;
        Ok(Self {
            plan: Arc::new(plan),
            analysis,
        })
    }

    fn in_round(&self) -> InRound {
        InRound::new(Arc::clone(&self.plan), Arc::clone(&self.analysis))
    }
}

fn opened(call: &str, open: impl FnOnce() -> Result<Play, String>) -> Option<Gd<GolfSession>> {
    log::install();
    match open() {
        Ok(play) => Some(Gd::from_object(GolfSession { play })),
        Err(error) => {
            log::refused(&format!("GolfSession.{call}: {error}"));
            None
        }
    }
}

/// The game's profile file as a dictionary, or the default profile when it is empty. Each
/// problem the core finds reading it is a warning, and a dictionary that is no profile file is
/// refused.
fn profile_of(profile: &Variant) -> Result<Profile, String> {
    let dict = convert::core_dict(profile)?;
    if dict.entries().is_empty() {
        return Ok(Profile::default());
    }
    let mut profile = Profile::from_dict(&dict);
    // The profile file does not keep the session's swing setup. A host that has one adds its
    // text under `swing_setup`, so the hole's record begins with it, as the reference's does.
    match dict.get("swing_setup") {
        None => {}
        Some(text) => match text.as_str().and_then(SwingSetup::from_text) {
            Some(setup) => profile.swing = Some(setup),
            None => log::refused("profile: the swing setup cannot be read"),
        },
    }
    for problem in &profile.problems {
        log::refused(&format!("profile: {problem}"));
    }
    if profile
        .problems
        .iter()
        .any(|problem| problem == "not a profile file")
    {
        return Err("not a profile file".into());
    }
    Ok(profile)
}

/// A generated day: a seed for a random request, or a request's dictionary.
fn request_of(day: &Variant) -> Result<RoundRequest, String> {
    if let Ok(seed) = day.try_to::<i64>() {
        return Ok(RoundRequest::random(seed));
    }
    let dict = convert::core_dict(day).map_err(|_| "the day is a seed or a request".to_owned())?;
    RoundRequest::from_variant(&Variant_::Dict(dict), "day").map_err(|error| error.to_string())
}

fn count(n: i64) -> usize {
    usize::try_from(n).unwrap_or(0)
}

/// Drops every entry from the `swing`th stroke entry on: the decisions after the swing before
/// it stay, so the ball lies where that swing's rulings left it. False when the record has
/// fewer swings, and then it keeps every entry.
fn truncate_before(record: &mut HoleRecord, swing: usize) -> bool {
    let at = record
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches!(entry, Entry::Stroke(_)))
        .nth(swing - 1)
        .map(|(index, _)| index);
    if let Some(at) = at {
        record.entries.truncate(at);
    }
    at.is_some()
}
