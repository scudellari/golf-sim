//! The console's round: the course's holes in order on one generated day, each played on its own
//! hole console, and the stages between and around them.
//!
//! - Playing: the hole in play has the screen, in its own phases. A holed ball shows the hole's
//!   HoleDone, and the continue key there leaves the hole.
//! - Picked up: the player picked up, or the hole reached its most strokes. Continue leaves it.
//! - Walking: the walk card over the next hole. The continue key or the swing key puts the
//!   golfer on the tee, and the hole's play begins there.
//! - Done: the round is over, and the card is final. Continue leaves the round.
//!
//! Leaving a hole that is not the last begins the next one, in the record too, and starts the
//! walk. The hole walked to waits behind its briefing until the walk ends.

use std::sync::Arc;

use golf_sim_base::{ClubId, Real, Vec3, variant::Dict};
use golf_sim_conditions::{analysis::value::CourseAnalysis, plan::RoundPlan};
use golf_sim_course::course::Course;
use golf_sim_stroke::{played::SchemeSwing, results::StrokeResult};

use super::{
    Console, Event, EventKind, PreviewJob, StrokeJob,
    command::{Command, Input},
    view::{CardColumn, ConsoleView, HolePrompt, Phase, RoundView},
};
use crate::{
    hole::{Hole, prompt::ActionRefusal},
    records::{
        hole::Refusal,
        round::{Ending, PickUpMode, PickUpRule, RoundRecord},
    },
    round::{RoundState, Stage},
    setup::Profile,
};

/// The last hole of the card's front nine.
const FRONT_NINE_LAST: i64 = 9;

/// Where the console's round stands. A holed hole stays in play until the continue key leaves
/// it, so its own HoleDone answers every other key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Playing,
    PickedUp,
    Walking,
    Done,
}

#[derive(Debug)]
pub struct RoundConsole {
    state: RoundState,
    console: Console,
    /// True after the pick-up key was pressed once on this stroke.
    offered: bool,
    defers_strokes: bool,
    defers_previews: bool,
    hold_s: Real,
}

impl RoundConsole {
    /// Starts a round of `plan` from the `tees` tees for the player of `profile`, as
    /// `Round::start` does. The first hole opens on the day's briefing. Each hole judges its
    /// swings by the profile's settings as the hole begins.
    pub fn start(
        course: Arc<Course>,
        plan: Arc<RoundPlan>,
        analysis: Arc<CourseAnalysis>,
        tees: &str,
        pick_up: PickUpRule,
        profile: Profile,
        driver: Dict,
    ) -> Result<Self, Refusal> {
        let settings = profile.settings;
        let (state, hole) =
            RoundState::start(course, plan, analysis, tees, pick_up, driver, settings)?;
        Ok(Self {
            state,
            console: Console::in_round(hole, profile),
            offered: false,
            defers_strokes: false,
            defers_previews: false,
            hold_s: 0.0,
        })
    }

    /// The hole in play, or the hole walked to.
    pub fn hole(&self) -> &Hole {
        self.console.hole()
    }

    pub fn profile(&self) -> &Profile {
        self.console.profile()
    }

    /// The record so far. It is the save file.
    pub fn record(&self) -> Result<RoundRecord, Refusal> {
        self.state.record(self.console.hole())
    }

    /// The hole in play defers its previews, and so does each hole after it.
    pub fn defer_previews(&mut self, on: bool) {
        self.defers_previews = on;
        self.console.defer_previews(on);
    }

    /// The hole in play defers its strokes, and so does each hole after it.
    pub fn defer_strokes(&mut self, on: bool) {
        self.defers_strokes = on;
        self.console.defer_strokes(on);
    }

    /// The hole in play holds its ball at rest for this long, and so does each hole after it.
    pub fn hold_rest(&mut self, seconds: Real) {
        self.hold_s = seconds;
        self.console.hold_rest(seconds);
    }

    /// Continues each next drop from the given rest, in order and across the holes, as
    /// `Console::seed_drops` does.
    pub fn seed_drops(&mut self, rests: impl IntoIterator<Item = Option<Vec3>>) {
        self.console.seed_drops(rests);
    }

    pub fn take_seeded_drop(&mut self) -> Option<(Vec3, Vec3)> {
        self.console.take_seeded_drop()
    }

    pub fn pending_previews(&self) -> Vec<PreviewJob> {
        self.console.pending_previews()
    }

    pub fn finish_preview(&mut self, job: PreviewJob) {
        self.console.finish_preview(job);
    }

    pub fn pending_stroke(&self) -> Option<&StrokeJob> {
        self.console.pending_stroke()
    }

    pub fn take_stroke(&mut self) -> Option<StrokeJob> {
        self.console.take_stroke()
    }

    pub fn last_result(&self) -> Option<&StrokeResult> {
        self.console.last_result()
    }

    /// Plays a stroke whose swing has ended, as `Console::finish_stroke` does, with what the
    /// round makes of it.
    pub fn finish_stroke(&mut self, job: StrokeJob) -> Result<Vec<Event>, ActionRefusal> {
        let events = self.console.finish_stroke(job)?;
        Ok(self.follow(events))
    }

    /// Plays a stroke as `Console::finish_stroke_from` does, from `rest`.
    pub fn finish_stroke_from(
        &mut self,
        job: StrokeJob,
        rest: Vec3,
    ) -> Result<Vec<Event>, ActionRefusal> {
        let events = self.console.finish_stroke_from(job, rest)?;
        Ok(self.follow(events))
    }

    /// Plays an exact stroke from the address of the hole in play, as `Console::stroke_exact`
    /// does, with what the round makes of it. It answers a pick-up offer, as any input does.
    /// Advance the round to `time_usec` first. Refused between holes.
    pub fn stroke_exact(
        &mut self,
        time_usec: i64,
        club: ClubId,
        aim_direction: Vec3,
        power: Real,
        timing_fault: Real,
    ) -> Result<Vec<Event>, ActionRefusal> {
        if self.shown() != Shown::Playing {
            return Err(ActionRefusal::NotAtAddress);
        }
        let played =
            self.console
                .stroke_exact(time_usec, club, aim_direction, power, timing_fault)?;
        self.offered = false;
        Ok(self.follow(played))
    }

    /// Plays a scheme stroke from the address of the hole in play, as `Console::stroke_scheme`
    /// does, with what the round makes of it. Advance the round to `time_usec` first. Refused
    /// between holes.
    pub fn stroke_scheme(
        &mut self,
        time_usec: i64,
        club: ClubId,
        aim_direction: Vec3,
        swing: SchemeSwing,
    ) -> Result<Vec<Event>, ActionRefusal> {
        if self.shown() != Shown::Playing {
            return Err(ActionRefusal::NotAtAddress);
        }
        let played = self
            .console
            .stroke_scheme(time_usec, club, aim_direction, swing)?;
        self.offered = false;
        Ok(self.follow(played))
    }

    /// Applies one command at its stamp, after whatever falls due without a command up to it.
    pub fn handle(&mut self, command: Command) -> Result<Vec<Event>, ActionRefusal> {
        // The swing setup is heard in every stage, before anything falls due, and each hole's
        // console takes up the profile that holds it.
        if let Input::SwingSetup(text) = &command.input {
            self.console.set_swing(text);
            return Ok(Vec::new());
        }
        if matches!(
            command.input,
            Input::SwingDemo(_) | Input::Other(super::command::Kind::SwingReplay)
        ) {
            return Ok(vec![Event::new(EventKind::Refused, command.time_usec)]);
        }
        let mut events = self.advance(command.time_usec)?;
        events.extend(self.hear(command)?);
        Ok(events)
    }

    /// Moves the hole in play to `now_usec`. Nothing moves between holes, though a preview that
    /// has fallen due is still taken back, as it is in play.
    pub fn advance(&mut self, now_usec: i64) -> Result<Vec<Event>, ActionRefusal> {
        if self.shown() != Shown::Playing {
            if !self.defers_previews {
                for job in self.console.pending_previews() {
                    self.console.finish_preview(job);
                }
            }
            return Ok(Vec::new());
        }
        let moved = self.console.advance(now_usec)?;
        Ok(self.follow(moved))
    }

    pub fn view(&self, now_usec: i64) -> ConsoleView {
        let mut view = self.console.view(now_usec);
        let shown = self.shown();
        match shown {
            Shown::Playing => {}
            Shown::PickedUp => {
                view.stroke.phase = Phase::HoleDone;
                view.stroke.meter = None;
                view.hole.prompt = HolePrompt::HoleDone;
            }
            Shown::Walking => {
                view.stroke.phase = Phase::Walk;
                view.stroke.meter = None;
            }
            Shown::Done => {
                view.stroke.phase = Phase::RoundDone;
                view.stroke.meter = None;
                view.hole.prompt = HolePrompt::None;
            }
        }
        view.round = Some(RoundView {
            columns: self.columns(shown == Shown::Done),
            pick_up_enabled: self.state.pick_up_rule().mode == PickUpMode::Cap,
            pick_up_offer: (shown == Shown::Playing && self.offered).then(|| self.state.cap()),
            walk: self.state.walk().filter(|_| shown == Shown::Walking),
            done: shown == Shown::Done,
        });
        view
    }

    fn shown(&self) -> Shown {
        let picked_up = || {
            self.state
                .holes()
                .last()
                .is_some_and(|hole| hole.ending == Ending::PickedUp)
        };
        match self.state.stage() {
            Stage::Ended if picked_up() => Shown::PickedUp,
            Stage::Playing | Stage::Ended => Shown::Playing,
            Stage::Walking => Shown::Walking,
            Stage::Done => Shown::Done,
        }
    }

    fn hear(&mut self, command: Command) -> Result<Vec<Event>, ActionRefusal> {
        let t = command.time_usec;
        let continues = matches!(command.input, Input::Skip | Input::NextHole);
        let shown = self.shown();
        if let Input::PlaySetting { key, value } = command.input
            && shown != Shown::Playing
        {
            return Ok(self.console.strokes.change_setting(key, value, t));
        }
        match shown {
            Shown::PickedUp if continues => return self.leave_hole(t),
            Shown::Walking if continues || command.input == Input::SwingPress => {
                return self.arrive(t);
            }
            Shown::Done if continues => return Ok(vec![Event::new(EventKind::Left, t)]),
            Shown::PickedUp | Shown::Walking | Shown::Done => return Ok(Vec::new()),
            Shown::Playing => {}
        }
        let asked = std::mem::take(&mut self.offered);
        let phase = self.console.phase();
        if command.input == Input::PickUp {
            if self.state.pick_up_rule().mode == PickUpMode::Off
                || !matches!(phase, Phase::Address | Phase::Decide)
            {
                return Ok(Vec::new());
            }
            if !asked {
                self.offered = true;
                return Ok(vec![Event::new(EventKind::Message, t)]);
            }
            return Ok(if self.state.pick_up(self.console.hole()) {
                picked_up(t)
            } else {
                Vec::new()
            });
        }
        if phase == Phase::HoleDone && continues {
            return self.leave_hole(t);
        }
        let events = self.console.handle(command)?;
        Ok(self.follow(events))
    }

    /// The hole's events, with what the round makes of them after them: a stroke changes the
    /// record, a holed ball ends the hole, and a ball that comes to rest past the hole's most
    /// strokes is picked up.
    fn follow(&mut self, mut events: Vec<Event>) -> Vec<Event> {
        let mut more = Vec::new();
        for event in &events {
            match event.kind {
                EventKind::Impact => {
                    more.push(Event::new(EventKind::RecordChanged, event.time_usec));
                }
                EventKind::HoleDone => {
                    if self.state.close_if_ended(self.console.hole()).is_some() {
                        more.push(Event::new(EventKind::RecordChanged, event.time_usec));
                    }
                    break;
                }
                EventKind::PhaseChanged
                    if event.phase == Phase::Address
                        && self.state.stage() == Stage::Playing
                        && self.state.should_pick_up(self.console.hole()) =>
                {
                    self.state.close_if_ended(self.console.hole());
                    self.offered = false;
                    more.extend(picked_up(event.time_usec));
                    break;
                }
                _ => {}
            }
        }
        events.extend(more);
        events
    }

    /// Leaves an ended hole: the walk to the next tee, or the final card after the last hole.
    fn leave_hole(&mut self, t: i64) -> Result<Vec<Event>, ActionRefusal> {
        let settings = self.console.profile().settings;
        let Some(next) = self.state.leave_hole(self.console.hole(), settings)? else {
            return Ok(if self.state.stage() == Stage::Done {
                vec![Event::phase(Phase::RoundDone, t)]
            } else {
                Vec::new()
            });
        };
        let mut console = Console::in_round(next, self.console.profile().clone());
        console.defer_strokes(self.defers_strokes);
        console.defer_previews(self.defers_previews);
        console.hold_rest(self.hold_s);
        console.drop_rests = std::mem::take(&mut self.console.drop_rests);
        self.console = console;
        self.offered = false;
        Ok(vec![
            Event::phase(Phase::Walk, t),
            Event::new(EventKind::RecordChanged, t),
        ])
    }

    /// The golfer reaches the tee at `t`, and the hole's play begins there: its briefing closes.
    fn arrive(&mut self, t: i64) -> Result<Vec<Event>, ActionRefusal> {
        self.state.arrive();
        let mut events = vec![Event::new(EventKind::HoleStarted, t)];
        events.extend(self.console.handle(Command::new(t, Input::Skip))?);
        Ok(events)
    }

    /// The card: each hole with its par and yards from the round's tees and how it ended, with
    /// Out after the ninth hole, and In and Total at the end.
    fn columns(&self, done: bool) -> Vec<CardColumn> {
        let holes = &self.state.course().data().holes;
        let current = self
            .state
            .holes()
            .last()
            .map(|hole| hole.number)
            .filter(|_| !done);
        let (mut front, mut back, mut total) = Default::default();
        let mut backs = 0;
        let mut out = Vec::new();
        for (k, hole) in holes.iter().enumerate() {
            let mut column = CardColumn {
                hole: Some(hole.number),
                par: hole.par,
                yards: hole
                    .tees
                    .iter()
                    .find(|tee| tee.id == self.state.tees())
                    .map_or(0, |tee| tee.length_yd),
                current: current == Some(hole.number),
                ..CardColumn::default()
            };
            if let Some(entry) = self
                .state
                .holes()
                .iter()
                .find(|entry| entry.number == hole.number && entry.finished())
            {
                column.ended = true;
                column.strokes = entry.strokes;
                column.putts = entry.putts;
                column.penalties = entry.penalties;
                column.picked_up = entry.ending == Ending::PickedUp;
                column.to_par = Some(entry.strokes - entry.par);
            }
            let front_nine = hole.number <= FRONT_NINE_LAST;
            backs += usize::from(!front_nine);
            let nine: &mut CardColumn = if front_nine { &mut front } else { &mut back };
            for sum in [nine, &mut total] {
                add(sum, &column);
            }
            out.push(column);
            let front_ends = holes
                .get(k + 1)
                .is_none_or(|next| next.number > FRONT_NINE_LAST);
            if front_nine && front_ends {
                out.push(front.clone());
            }
        }
        if backs > 0 {
            out.push(back);
        }
        out.push(total);
        out
    }
}

/// Adds a hole's column to a sum: its par and yards, and its score once it has ended.
fn add(sum: &mut CardColumn, column: &CardColumn) {
    sum.par += column.par;
    sum.yards += column.yards;
    if column.ended {
        sum.ended = true;
        sum.strokes += column.strokes;
        sum.putts += column.putts;
        sum.penalties += column.penalties;
        *sum.to_par.get_or_insert(0) += column.strokes - column.par;
    }
}

/// A hole picked up: the record changes, and the hole shows its end.
fn picked_up(t: i64) -> Vec<Event> {
    vec![
        Event::new(EventKind::RecordChanged, t),
        Event::phase(Phase::HoleDone, t),
    ]
}
