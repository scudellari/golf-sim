//! The person's console: stamped inputs in, actions to the hole out, and the values a screen draws.
//!
//! The console is the hole's mode of the stroke loop. It owns what belongs to the hole's screen:
//! the caddie's plan on its way, the stock carry, the hole's numbers and its rulings. It holds no
//! rule, and it plays every stroke through the hole's one `apply`.

pub mod address;
pub mod command;
pub mod demo;
pub mod hole;
pub mod round;
pub(crate) mod stroke_loop;
pub mod swing;
pub mod swing_styles;
pub mod view;
pub mod watch;

use std::collections::VecDeque;

use golf_sim_base::{ClubId, PromptKind, Real, Surface, Vec2, Vec3, num::wrapf};
use golf_sim_conditions::{
    lies::{BallLie, Sit},
    world::World,
};
use golf_sim_stroke::{
    bag, caddie, played::SchemeSwing, results::StrokeResult, stroke::StrokeInput,
};
use golf_sim_swing::scheme::cue::TimingReading;

pub use self::stroke_loop::StrokeJob;
use self::{
    address::{AddressState, Change, Setup, Situation},
    command::{Command, Input},
    stroke_loop::{AddressWorld, LoopJob, LoopMode, Pause, Step, StrokeLoop},
    swing_styles::SwingSetup,
    view::{ConsoleView, HudView, Phase},
};
use crate::{
    action::{Action, ChosenSwing, StrokeChoice, Swing},
    hole::{FIRST_CLUB, Hole, prompt::ActionRefusal},
    observe,
    setup::{Mode, PlaySetting, PlaySettings, Profile},
};

/// The start of an address that has not heard a time yet.
pub const NOT_STARTED: i64 = -1;

/// The reference's `SessionEvent.Kind`, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    PhaseChanged,
    Impact,
    ProfileChanged,
    RangeChanged,
    Message,
    HoleStarted,
    Ruling,
    HoleDone,
    RecordChanged,
    Left,
    Calibrated,
    Refused,
    /// On the range, a swing or a practice swing of a style with a timing cue was judged. `timing`
    /// holds its timed gaps against their targets.
    Timed,
}

/// Something that happened at a stamp. A phase change names the new phase; every other event
/// carries the address phase, as the reference's events do. An impact carries the stroke's report.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub kind: EventKind,
    pub time_usec: i64,
    pub phase: Phase,
    pub report: Option<observe::ShotReport>,
    /// On `Timed`, the swing's timed gaps.
    pub timing: Option<TimingReading>,
}

impl Event {
    pub(crate) fn new(kind: EventKind, time_usec: i64) -> Self {
        Self {
            kind,
            time_usec,
            phase: Phase::Address,
            report: None,
            timing: None,
        }
    }

    pub(crate) fn timed(reading: TimingReading) -> Self {
        let mut event = Self::new(EventKind::Timed, reading.swing_usec);
        event.timing = Some(reading);
        event
    }

    pub(crate) fn phase(phase: Phase, time_usec: i64) -> Self {
        Self {
            phase,
            ..Self::new(EventKind::PhaseChanged, time_usec)
        }
    }
}

/// A preview that has fallen due and waits for its physics, in the order the reference hands
/// them out: the caddie's plan, the preview of the setup in hand, and the rangefinder's read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewJob {
    Plan,
    Preview,
    Range,
}

impl From<LoopJob> for PreviewJob {
    fn from(job: LoopJob) -> Self {
        match job {
            LoopJob::Preview => Self::Preview,
            LoopJob::Range => Self::Range,
        }
    }
}

/// The caddie's plan on its way: when it was asked for, and the point it was asked to.
#[derive(Clone, Copy, Debug)]
struct PlanAsked {
    usec: i64,
    target: Vec3,
    /// The plan to the flag as the golfer arrives, which the hole has already taken up.
    arriving: bool,
}

#[derive(Debug)]
pub struct Console {
    hole: Hole,
    strokes: StrokeLoop,
    plan: Option<PlanAsked>,
    /// The rules the hole's numbers show while a stroke is watched: those before it.
    shown: Option<golf_sim_rules::rulings::HoleRules>,
    decide: hole::Decide,
    /// Where each next drop's ball comes to rest, in order, when a check seeds it (ADR 0017).
    drop_rests: VecDeque<Option<Vec3>>,
    /// The last seeded drop's seed and its simulated rest, until a check takes them.
    seeded_drop: Option<(Vec3, Vec3)>,
    /// True while the hole of a generated round shows the day's briefing, before its play
    /// begins. Nothing moves then, and the caddie is not asked yet.
    briefing: bool,
}

impl AddressWorld for Hole {
    fn input(&self, address: &AddressState) -> StrokeInput {
        let setup = &address.setup;
        self.address_input(
            setup.club,
            &setup.address,
            address.aim(),
            address.flagstick_in,
        )
    }

    /// The hole judges every swing by the settings its record began with, as a resumed record
    /// replays it.
    fn meter_settings(&self, _: PlaySettings) -> PlaySettings {
        self.record().setup.settings
    }

    fn coaches(&self) -> bool {
        false
    }

    fn read<R>(&self, clock_s: Real, read: impl FnOnce(&World<'_>) -> R) -> R {
        read(&self.world_at(clock_s))
    }
}

impl Console {
    /// A console at the first address of `hole`, which begins at the first stamp it hears, for
    /// the player of `profile`. The hole judges its swings by its own setup's settings. The
    /// profile's settings pace the playback, set the HUD's level and decide whether the caddie is
    /// asked, and the caddie plans from the profile's level, Stock and shot setups.
    pub fn new(hole: Hole, profile: Profile) -> Self {
        Self::opening(hole, profile, false)
    }

    /// A console at the first address of a hole of a generated round, which opens on the day's
    /// briefing. The continue key closes it, and play begins at its stamp: the first address
    /// starts then, and the caddie is asked then, because the wind chooses his plan and the
    /// player may yet change the level.
    pub fn in_round(hole: Hole, profile: Profile) -> Self {
        Self::opening(hole, profile, true)
    }

    fn opening(mut hole: Hole, profile: Profile, briefing: bool) -> Self {
        let swing = profile
            .swing
            .clone()
            .unwrap_or_else(|| SwingSetup::for_mode(profile.settings.info_mode));
        hole.begin_with_swing_setup(swing.record_text());
        let placeholder = Situation {
            ball: BallLie::on(Surface::Tee, Sit::Normal, Vec3::ZERO),
            clock_s: 0.0,
            revision: 0,
            first_aim: Vec3::new(0.0, 0.0, -1.0),
            target: Vec3::ZERO,
        };
        let mut console = Self {
            hole,
            strokes: StrokeLoop::new(placeholder, FIRST_CLUB, profile),
            plan: None,
            shown: None,
            decide: hole::Decide::default(),
            drop_rests: VecDeque::new(),
            seeded_drop: None,
            briefing,
        };
        console.begin(NOT_STARTED, true);
        console
    }

    pub fn hole(&self) -> &Hole {
        &self.hole
    }

    /// The profile as the console has changed it: the app saves it after `ProfileChanged`.
    pub fn profile(&self) -> &Profile {
        &self.strokes.profile
    }

    /// Off, a preview that falls due is taken back in the call that finds it due. On, it waits in
    /// `pending_previews` until `finish_preview` hands it back.
    pub fn defer_previews(&mut self, on: bool) {
        self.strokes.defer_previews(on);
    }

    /// Off, a stroke is played in the call that ends its swing. On, it waits in
    /// `pending_stroke` until `finish_stroke` or `finish_stroke_from` hands it back, and the
    /// console stays in the swing.
    pub fn defer_strokes(&mut self, on: bool) {
        self.strokes.defer_strokes(on);
    }

    /// Continues the hole after each next drop from the given rest, in order, as
    /// `finish_stroke_from` does after a stroke. A `None` leaves that drop where it comes to rest.
    pub fn seed_drops(&mut self, rests: impl IntoIterator<Item = Option<Vec3>>) {
        self.drop_rests = rests.into_iter().collect();
    }

    /// The seed and the simulated rest of a seeded drop since the last call, which a check
    /// compares as `finish_stroke_from`'s caller compares a stroke's.
    pub fn take_seeded_drop(&mut self) -> Option<(Vec3, Vec3)> {
        self.seeded_drop.take()
    }

    /// How long a ball that is not holed rests on screen before the next address. Never less than
    /// the standard hold.
    pub fn hold_rest(&mut self, seconds: Real) {
        self.strokes.hold_rest(seconds);
    }

    pub fn pending_previews(&self) -> Vec<PreviewJob> {
        self.plan
            .map(|_| PreviewJob::Plan)
            .into_iter()
            .chain(self.strokes.pending_previews().map(PreviewJob::from))
            .collect()
    }

    /// Takes back a preview that has run. The caddie's plan is taken up then.
    pub fn finish_preview(&mut self, job: PreviewJob) {
        match job {
            PreviewJob::Plan => {
                if let Some(asked) = self.plan.take() {
                    self.take_up(asked);
                }
            }
            PreviewJob::Preview => self.strokes.finish_preview(LoopJob::Preview),
            PreviewJob::Range => self.strokes.finish_preview(LoopJob::Range),
        }
    }

    pub fn pending_stroke(&self) -> Option<&StrokeJob> {
        self.strokes.pending_stroke()
    }

    pub fn take_stroke(&mut self) -> Option<StrokeJob> {
        self.strokes.take_stroke()
    }

    /// The last stroke the hole played. A seeded stroke's is the simulated result, before the
    /// hole moved on from the given rest.
    pub fn last_result(&self) -> Option<&StrokeResult> {
        self.strokes.last_result()
    }

    /// Plays a stroke whose swing has ended and starts its playback. Outside the stroke's commit
    /// it plays nothing.
    pub fn finish_stroke(&mut self, job: StrokeJob) -> Result<Vec<Event>, ActionRefusal> {
        self.play(job, None)
    }

    /// Plays a stroke as `finish_stroke` does, and continues the hole from `rest` in place of the
    /// simulated rest, as a check of recorded play does from each recorded rest (ADR 0009).
    pub fn finish_stroke_from(
        &mut self,
        job: StrokeJob,
        rest: Vec3,
    ) -> Result<Vec<Event>, ActionRefusal> {
        self.play(job, Some(rest))
    }

    fn play(&mut self, job: StrokeJob, rest: Option<Vec3>) -> Result<Vec<Event>, ActionRefusal> {
        if !self.strokes.committed() {
            return Ok(Vec::new());
        }
        let impact = job.impact_usec();
        let shown = self.hole.rules().clone();
        let step = match rest {
            Some(rest) => self.hole.act_pressed_seeded(job.stroke, rest)?,
            None => self.hole.act_pressed(job.stroke)?,
        };
        let result = step.stroke.expect("a played stroke has a result");
        let facts = self
            .hole
            .last_address()
            .expect("a played stroke has an entry");
        let mut report =
            observe::shot_report(facts, &result, self.strokes.address.situation.target);
        let easy = self.strokes.level(&self.hole) == Mode::Easy;
        observe::name_miss(&mut report, &facts.played, false, easy);
        self.shown = Some(shown);
        Ok(self.strokes.watch(result, impact, report))
    }

    /// Plays `club` from the address at `time_usec` with an exact swing, along `aim_direction`
    /// with the club's stock address, as [`Hole::act`] plays that choice, and starts its
    /// playback. The stock address is the club's own, not the player's tuned Stock, and the gust
    /// it meets is timed as `Hole::act` times it, whatever time the golfer spent at address.
    /// The swing has no meter. The address takes up the club and the aim, and the player's
    /// choice gives up a caddie plan still on its way. The record keeps the exact swing, so the
    /// stroke replays.
    ///
    /// Advance the console to `time_usec` first, so the caller sees what fell due before the
    /// stroke. Refused away from the address, with the console unchanged.
    pub fn stroke_exact(
        &mut self,
        time_usec: i64,
        club: ClubId,
        aim_direction: Vec3,
        power: Real,
        timing_fault: Real,
    ) -> Result<Vec<Event>, ActionRefusal> {
        let swing = ChosenSwing::Meter(Swing::Exact {
            power,
            timing_fault,
            strike_m: None,
        });
        self.stroke_chosen(time_usec, club, aim_direction, swing)
    }

    /// Plays `club` as [`Console::stroke_exact`] does, with a swing a scheme style judged: the
    /// stroke plays its channels with no meter noise, and the record keeps the swing whole, with
    /// its tape, so the stroke replays. The address takes the tape's planned swing length. Its
    /// gust is timed as `Hole::act` times it: from 0.25 s before the tape's start, the step-in.
    pub fn stroke_scheme(
        &mut self,
        time_usec: i64,
        club: ClubId,
        aim_direction: Vec3,
        swing: SchemeSwing,
    ) -> Result<Vec<Event>, ActionRefusal> {
        let swing = ChosenSwing::Scheme(Box::new(swing));
        self.stroke_chosen(time_usec, club, aim_direction, swing)
    }

    fn stroke_chosen(
        &mut self,
        time_usec: i64,
        club: ClubId,
        aim_direction: Vec3,
        swing: ChosenSwing,
    ) -> Result<Vec<Event>, ActionRefusal> {
        if self.briefing || !self.strokes.at_address() {
            return Err(ActionRefusal::NotAtAddress);
        }
        if self.plan.take().is_some_and(|asked| asked.arriving) {
            self.hole.drop_plan();
        }
        self.strokes
            .address_exact(club, aim_direction, time_usec, &self.hole);
        let mut choice = StrokeChoice::stock(club, Vec3::ZERO).with_aim_direction(aim_direction);
        choice.swing = swing;
        let shown = self.hole.rules().clone();
        let step = self.hole.act(Action::Stroke(choice))?;
        let result = step.stroke.expect("a played stroke has a result");
        let facts = self
            .hole
            .last_address()
            .expect("a played stroke has an entry");
        let mut report =
            observe::shot_report(facts, &result, self.strokes.address.situation.target);
        let easy = self.strokes.level(&self.hole) == Mode::Easy;
        observe::name_miss(&mut report, &facts.played, false, easy);
        self.shown = Some(shown);
        Ok(self.strokes.watch_exact(result, time_usec, report))
    }

    /// Takes a swing setup command's text for this session.
    pub(crate) fn set_swing(&mut self, text: &str) {
        self.strokes.set_swing(text);
    }

    /// Applies one command at its stamp, after whatever falls due without a command up to it.
    pub fn handle(&mut self, command: Command) -> Result<Vec<Event>, ActionRefusal> {
        // The swing setup is heard in every phase, the briefing included, before anything falls
        // due, and changes nothing else.
        if let Input::SwingSetup(text) = &command.input {
            self.strokes.set_swing(text);
            return Ok(Vec::new());
        }
        // The demo plays on the range: a hole refuses its keys in every phase.
        if matches!(
            command.input,
            Input::SwingDemo(_) | Input::Other(command::Kind::SwingReplay)
        ) {
            return Ok(vec![Event::new(EventKind::Refused, command.time_usec)]);
        }
        if self.briefing {
            return self.handle_briefing(command);
        }
        let now = command.time_usec;
        let mut events = self.advance(now)?;
        if self.strokes.at_address() {
            if command.input == Input::Relief {
                events.extend(self.open_relief(now));
            } else {
                events.extend(self.handle_address(command));
            }
        } else if let (Phase::Decide | Phase::HoleDone, &Input::PlaySetting { key, value }) =
            (self.strokes.phase(), &command.input)
        {
            // The loop is idle in these phases, and a setting must still change.
            events.extend(self.strokes.change_setting(key, value, now));
        } else if self.strokes.phase() == Phase::Decide {
            events.extend(self.handle_decide(command)?);
        } else {
            let (step, heard) = self.strokes.hear(&command);
            events.extend(heard);
            events.extend(self.after(step)?);
        }
        Ok(events)
    }

    /// Moves the console to `now_usec`: a preview that falls due, the meter's cap and timeout, a
    /// swing that ends and its stroke, and a watch that ends at its hold, with whatever the next
    /// address has due by then.
    pub fn advance(&mut self, now_usec: i64) -> Result<Vec<Event>, ActionRefusal> {
        if self.briefing {
            return Ok(Vec::new());
        }
        self.advance_to(now_usec)
    }

    /// The phase the console shows: the loop's, or the briefing before play begins.
    pub fn phase(&self) -> Phase {
        if self.briefing {
            Phase::Briefing
        } else {
            self.strokes.phase()
        }
    }

    /// At the briefing a play setting still changes, and the continue key begins play at its
    /// stamp.
    fn handle_briefing(&mut self, command: Command) -> Result<Vec<Event>, ActionRefusal> {
        let now = command.time_usec;
        match command.input {
            Input::PlaySetting { key, value } => Ok(self.strokes.change_setting(key, value, now)),
            Input::Skip => {
                self.briefing = false;
                self.hole.settle_settings(self.strokes.profile.settings);
                self.hole.arrive_with(&self.strokes.profile);
                let cup = self.strokes.address.situation.target;
                self.hand_club(cup, now.max(0));
                let mut events = vec![Event::phase(Phase::Address, now)];
                events.extend(self.advance(now)?);
                Ok(events)
            }
            _ => Ok(Vec::new()),
        }
    }

    pub fn view(&self, now_usec: i64) -> ConsoleView {
        let phase = self.strokes.phase();
        // A holed hole ends on the last frame of the stroke that holed it, with the ball in the
        // cup. A ruling, or a hole done otherwise, shows the ball where the rules left it.
        let held = phase == Phase::HoleDone && self.holed();
        let mut stroke = self.strokes.view(now_usec, held, &self.hole);
        let last_rest = self.hole.rules().last().map(|ruling| ruling.rest);
        if let Some(position) = match phase {
            // The relief menu opens at address, where the ball lies at its spot.
            Phase::Decide if self.decide.menu.is_some() => None,
            Phase::Decide if self.hole.prompt().kind == PromptKind::Drop => self.drop_original(),
            Phase::Decide | Phase::HoleDone if !held => last_rest,
            _ => None,
        } {
            stroke.ball_position = position;
        }
        if let Some(playback) = stroke.playback.as_mut() {
            playback.rest_sits_m = self.hole.played_sits_m();
        }
        let mut hole = self.hole_view(phase);
        if phase == Phase::Address {
            hole.landing = self.landing(&stroke.hud, stroke.ball_position);
        }
        if self.briefing {
            stroke.phase = Phase::Briefing;
            stroke.meter = None;
        }
        ConsoleView {
            stroke,
            planning: self.plan.is_some(),
            hole,
            round: None,
        }
    }

    /// Where a centred, on-time swing along the aim lands: at Easy's carry in the day's air, or
    /// else at the stock carry. None for a carry that reaches within 25 m of the flag.
    fn landing(&self, hud: &HudView, ball: Vec3) -> Option<Vec3> {
        let carry = hud.nominal_carry_m.or(hud.stock_carry_m)?;
        let address = &self.strokes.address;
        let cup = address.situation.target;
        let to_cup = Vec2::new(cup.x - ball.x, cup.z - ball.z).length();
        (carry < to_cup - view::LANDING_SHORT_OF_FLAG_M).then(|| {
            let landing = ball + address.aim() * carry;
            let ground = self.hole.course().height_at(landing);
            Vec3::new(landing.x, ground, landing.z)
        })
    }

    /// The player's level, which decides whether the caddie plans.
    fn mode(&self) -> Mode {
        self.strokes.profile.settings.info_mode
    }

    /// Starts an address for the ball in play, or shows the hole's own phase when the prompt is
    /// not to play. The club and setup carry over; the aim only while the ball stays put.
    fn begin(&mut self, now_usec: i64, first: bool) -> Vec<Event> {
        let prompt = self.hole.prompt();
        let kind = prompt.kind;
        let again = prompt.from_last_spot();
        match kind {
            PromptKind::Play => {}
            PromptKind::Done => {
                self.strokes.idle(Pause::HoleDone);
                return vec![
                    Event::new(EventKind::HoleDone, now_usec),
                    Event::phase(Phase::HoleDone, now_usec),
                ];
            }
            PromptKind::MaybeLost | PromptKind::Choose | PromptKind::Drop | PromptKind::Place => {
                self.enter_decide();
                self.strokes.idle(Pause::Decide);
                return vec![
                    Event::new(EventKind::Ruling, now_usec),
                    Event::phase(Phase::Decide, now_usec),
                ];
            }
        }
        let ball = self
            .hole
            .ball_lie()
            .expect("a ball in play at a prompt to play");
        let cup = self
            .hole
            .world_at(self.hole.clock_s())
            .cup_position()
            .expect("checked cup");
        let situation = Situation {
            ball,
            clock_s: self.hole.clock_s(),
            revision: 0,
            first_aim: self.hole.first_aim(cup),
            target: cup,
        };
        if self.strokes.begin(situation, now_usec, first, &self.hole) {
            self.plan = None;
        }
        // The caddie plans the stroke at this address from the profile as it is now.
        self.hole.arrive_with(&self.strokes.profile);
        let mut events = vec![Event::phase(Phase::Address, now_usec)];
        if again {
            self.restore();
            // The reference says which ball is played again: a provisional, or the next stroke.
            events.push(Event::new(EventKind::Message, now_usec));
        } else {
            self.hand_club(cup, now_usec.max(0));
        }
        events
    }

    /// Hands the golfer a club for the lie, and at Easy and Caddie asks the caddie for his plan
    /// to the flag.
    fn hand_club(&mut self, cup: Vec3, now_usec: i64) {
        let handed = self.hole.handed_club(cup);
        if handed != self.strokes.address.setup.club {
            self.strokes.select_club(handed);
            self.refresh(now_usec);
        }
        if !self.briefing {
            self.plan_to(cup, now_usec, true);
        }
    }

    /// Asks for the caddie's plan to `target`, from the profile as it is now. The hole takes it up
    /// only when it comes back.
    fn plan_to(&mut self, target: Vec3, now_usec: i64, arriving: bool) {
        self.hole.plan_from(&self.strokes.profile);
        if self.mode() == Mode::Tour {
            return;
        }
        self.strokes.address.aim_as_before_plan();
        self.plan = Some(PlanAsked {
            usec: now_usec,
            target,
            arriving,
        });
    }

    fn refresh(&mut self, now_usec: i64) {
        self.strokes.refresh(now_usec, &self.hole);
    }

    /// Puts back the club, setup and aim of the stroke played again from this spot.
    fn restore(&mut self) {
        let Some(facts) = self.hole.last_address() else {
            return;
        };
        let setup = Setup {
            club: facts.club_id,
            address: facts.address.clone(),
            slot: facts.slot,
            shape: facts.shape as i32,
            height: facts.height as i32,
        };
        let state = &mut self.strokes.address;
        let offset = state.offset_toward(facts.aim);
        state.setup = setup;
        state.aim_offset_rad = offset;
        state.before_plan = None;
        self.refresh(self.strokes.address.start_usec);
    }

    /// Takes up the caddie's plan that the hole holds: its club and setup, in the slot of its
    /// shot type, aimed as he aims it.
    fn take_up(&mut self, asked: PlanAsked) {
        if !self.strokes.at_address() {
            return;
        }
        // The hole took up the plan to the flag as the golfer arrived. A plan to a point the
        // player picked is taken up now, as the reference takes it up when its job comes back.
        let plan = if asked.arriving {
            self.hole.plan()
        } else {
            self.hole.plan_to(asked.target)
        };
        let Some(plan) = plan.cloned() else {
            return;
        };
        let state = &mut self.strokes.address;
        let spot = state.situation.ball.spot;
        let to = Vec2::new(plan.target.x - spot.x, plan.target.z - spot.z);
        let chosen = !same_point(plan.target, asked.target) && to.length() > 0.0;
        if (chosen || plan.aim_off_rad != 0.0) && state.before_plan.is_none() {
            state.before_plan = Some((state.aim_offset_rad, state.aim_point));
        }
        if chosen {
            state.aim_offset_rad = state.offset_toward(Vec3::new(to.x, 0.0, to.y).normalized());
            state.aim_point = Some(Vec2::new(plan.target.x, plan.target.z));
        }
        state.aim_offset_rad = wrapf(
            state.aim_offset_rad - plan.aim_off_rad,
            -std::f64::consts::PI,
            std::f64::consts::PI,
        );
        state.setup = Setup {
            club: plan.club,
            address: plan.address.clone(),
            slot: Profile::slot_of(plan.kind, bag::group(plan.club)),
            shape: 0,
            height: 0,
        };
        self.refresh(asked.usec);
    }

    fn handle_address(&mut self, command: Command) -> Vec<Event> {
        let now = command.time_usec;
        if is_player_choice(&command.input) {
            // The player's own choice wins over a plan still on its way. The hole took up the
            // plan to the flag as the golfer arrived, and gives it up too.
            if self.plan.take().is_some_and(|asked| asked.arriving) {
                self.hole.drop_plan();
            }
        }
        let (change, events) = self.strokes.hear_address(&command, &self.hole);
        if let Change::AimedAt(point) = change {
            self.plan_to(Vec3::new(point.x, 0.0, point.y), now, false);
        }
        if let Input::PlaySetting { key, .. } = command.input
            && PlaySetting::from_key(key) == Some(PlaySetting::InfoMode)
            && !events.is_empty()
        {
            // A new level asks its caddie for the stroke in hand at once, from the aim before
            // the last one's plan turned it, and drops that plan.
            self.plan = None;
            self.hole.drop_plan();
            self.plan_to(self.strokes.preview_target(), now, false);
        }
        events
    }
}

impl LoopMode for Console {
    type Job = PreviewJob;
    type Error = ActionRefusal;

    fn strokes(&self) -> &StrokeLoop {
        &self.strokes
    }

    fn step(&mut self, now_usec: i64) -> Step {
        self.strokes.step(now_usec, &self.hole)
    }

    /// The end of the watch moves on to what the hole asks next.
    fn after(&mut self, step: Step) -> Result<Vec<Event>, ActionRefusal> {
        match step {
            Step::Still => Ok(Vec::new()),
            Step::Calibrated(time_usec) => Ok(vec![Event::new(EventKind::Calibrated, time_usec)]),
            Step::Play(job) => self.finish_stroke(*job),
            Step::Timed(reading, step) => {
                let mut events = vec![Event::timed(*reading)];
                events.extend(self.after(*step)?);
                Ok(events)
            }
            Step::Watched(time_usec) => {
                self.shown = None;
                Ok(self.begin(time_usec, false))
            }
        }
    }

    fn jobs(&self) -> Vec<PreviewJob> {
        self.pending_previews()
    }

    fn take_back(&mut self, job: PreviewJob) {
        self.finish_preview(job);
    }
}

fn is_player_choice(input: &Input) -> bool {
    matches!(
        input,
        Input::Club(_)
            | Input::ClubStep(_)
            | Input::IntentStep { .. }
            | Input::Adjust { .. }
            | Input::AimStep { .. }
            | Input::AimTurn(_)
            | Input::SwingLength { .. }
            | Input::ResetAddress
            | Input::PresetSelect(_)
            | Input::SwingPress
    )
}

pub(crate) fn same_point(a: Vec3, b: Vec3) -> bool {
    [(a.x, b.x), (a.y, b.y), (a.z, b.z)]
        .into_iter()
        .all(|(a, b)| caddie::is_equal_approx(a, b))
}
