//! The person's console: stamped inputs in, actions to the hole out, and the values a screen draws.
//!
//! The console owns what belongs to a screen: the address being built, the meter in progress, the
//! caddie's plan and preview on their way, and when the address began. It holds no rule, and it
//! plays every stroke through the hole's one `apply`.

pub mod address;
pub mod command;
pub mod hole;
pub mod round;
pub mod swing;
pub mod view;
pub mod watch;

use golf_sim_base::{ClubId, PromptKind, Surface, Vec2, Vec3, num::wrapf};
use golf_sim_stroke::{
    bag::{self, Group},
    caddie::{self, ShotKind},
    stroke,
};

use self::{
    address::{AddressState, Change, Setup, Situation},
    command::{Command, Input},
    swing::LiveSwing,
    view::{AddressView, ConsoleView, Phase},
};
use crate::{
    hole::{Hole, PressedStroke, prompt::ActionRefusal},
    setup::Mode,
};

/// The start of an address that has not heard a time yet.
pub const NOT_STARTED: i64 = -1;
/// The club the reference's golfer holds before the first stroke.
const FIRST_CLUB: ClubId = ClubId::Iron7;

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
}

/// Something that happened at a stamp. A phase change names the new phase; every other event
/// carries the address phase, as the reference's events do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: EventKind,
    pub time_usec: i64,
    pub phase: Phase,
}

impl Event {
    fn new(kind: EventKind, time_usec: i64) -> Self {
        Self {
            kind,
            time_usec,
            phase: Phase::Address,
        }
    }

    fn phase(phase: Phase, time_usec: i64) -> Self {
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

/// A stroke whose swing has ended and that the hole has not played yet.
#[derive(Clone, Debug)]
pub struct StrokeJob {
    stroke: PressedStroke,
    rest: Option<Vec3>,
}

impl StrokeJob {
    /// Continues the hole from `rest` in place of the simulated rest, as a check of recorded
    /// play does from each recorded rest (ADR 0009).
    pub fn seeded(mut self, rest: Vec3) -> Self {
        self.rest = Some(rest);
        self
    }

    pub fn impact_usec(&self) -> i64 {
        self.stroke.execution.impact_usec
    }
}

#[derive(Debug)]
enum Stage {
    Address,
    Swing(LiveSwing),
    /// The swing has ended and its stroke waits in `pending_stroke`.
    Commit(LiveSwing),
    Watch,
    /// The prompt is not to play: a ruling waits, or the hole is done.
    Other(Phase),
}

/// The caddie's plan on its way: when it was asked for, and the point it was asked to.
#[derive(Clone, Copy, Debug)]
struct PlanAsked {
    usec: i64,
    target: Vec3,
}

#[derive(Debug)]
pub struct Console {
    hole: Hole,
    stage: Stage,
    address: AddressState,
    plan: Option<PlanAsked>,
    preview_ready: bool,
    range_ready: bool,
    defers_previews: bool,
    defers_strokes: bool,
    stroke: Option<StrokeJob>,
}

impl Console {
    /// A console at the first address of `hole`, which begins at the first stamp it hears.
    pub fn new(hole: Hole) -> Self {
        let placeholder = Situation {
            spot: Vec3::ZERO,
            first_aim: Vec3::new(0.0, 0.0, -1.0),
            target: Vec3::ZERO,
        };
        let mut console = Self {
            hole,
            stage: Stage::Address,
            address: AddressState::new(placeholder, Setup::stock(FIRST_CLUB), true),
            plan: None,
            preview_ready: false,
            range_ready: false,
            defers_previews: false,
            defers_strokes: false,
            stroke: None,
        };
        console.begin(NOT_STARTED, true);
        console
    }

    pub fn hole(&self) -> &Hole {
        &self.hole
    }

    /// Off, a preview that falls due is taken back in the call that finds it due. On, it waits in
    /// `pending_previews` until `finish_preview` hands it back.
    pub fn defer_previews(&mut self, on: bool) {
        self.defers_previews = on;
    }

    /// Off, a stroke is played in the call that ends its swing. On, it waits in
    /// `pending_stroke` until `finish_stroke` hands it back, and the console stays in the swing.
    pub fn defer_strokes(&mut self, on: bool) {
        self.defers_strokes = on;
    }

    pub fn pending_previews(&self) -> Vec<PreviewJob> {
        let mut jobs = Vec::new();
        if self.plan.is_some() {
            jobs.push(PreviewJob::Plan);
        }
        if self.preview_ready {
            jobs.push(PreviewJob::Preview);
        }
        if self.range_ready {
            jobs.push(PreviewJob::Range);
        }
        jobs
    }

    /// Takes back a preview that has run. The caddie's plan is taken up then.
    pub fn finish_preview(&mut self, job: PreviewJob) {
        match job {
            PreviewJob::Plan => {
                if let Some(asked) = self.plan.take() {
                    self.take_up(asked);
                }
            }
            PreviewJob::Preview => self.preview_ready = false,
            PreviewJob::Range => self.range_ready = false,
        }
    }

    pub fn pending_stroke(&self) -> Option<&StrokeJob> {
        self.stroke.as_ref()
    }

    pub fn take_stroke(&mut self) -> Option<StrokeJob> {
        self.stroke.take()
    }

    /// Plays a stroke whose swing has ended and starts its playback.
    pub fn finish_stroke(&mut self, job: StrokeJob) -> Result<Vec<Event>, ActionRefusal> {
        let impact = job.impact_usec();
        match job.rest {
            Some(rest) => self.hole.act_pressed_seeded(job.stroke, rest)?,
            None => self.hole.act_pressed(job.stroke)?,
        };
        self.stage = Stage::Watch;
        Ok(vec![
            Event::new(EventKind::Impact, impact),
            Event::phase(Phase::Watch, impact),
        ])
    }

    /// Applies one command at its stamp, after whatever falls due without a command up to it.
    pub fn handle(&mut self, command: Command) -> Result<Vec<Event>, ActionRefusal> {
        let now = command.time_usec;
        let mut events = self.advance(now)?;
        self.start_address(now);
        match &mut self.stage {
            Stage::Address => events.extend(self.handle_address(command)),
            Stage::Swing(live) => {
                live.hear(&command);
                events.extend(self.finish_swing()?);
            }
            Stage::Watch => {
                if matches!(command.input, Input::Skip | Input::SwingPress) {
                    events.extend(self.end_watch(now));
                }
            }
            Stage::Commit(_) | Stage::Other(_) => {}
        }
        Ok(events)
    }

    /// Moves the console to `now_usec`: a preview that falls due, and the meter's cap and timeout.
    pub fn advance(&mut self, now_usec: i64) -> Result<Vec<Event>, ActionRefusal> {
        let mut events = self.step(now_usec)?;
        if !self.defers_previews {
            // A plan that comes back changes the club and the setup, and the preview they need
            // may already be due, so it runs in the same call.
            for round in 0..2 {
                for job in self.pending_previews() {
                    self.finish_preview(job);
                }
                if round == 0 {
                    events.extend(self.step(now_usec)?);
                }
            }
        }
        Ok(events)
    }

    fn step(&mut self, now_usec: i64) -> Result<Vec<Event>, ActionRefusal> {
        self.start_address(now_usec);
        match &mut self.stage {
            Stage::Address => {
                let easy = self.mode() == Mode::Easy;
                if let Some(range) = &mut self.address.range
                    && range.due_usec.is_some_and(|due| now_usec >= due)
                    && easy
                {
                    range.due_usec = None;
                    self.range_ready = true;
                }
                if self
                    .address
                    .preview_due_usec
                    .is_some_and(|due| now_usec >= due)
                {
                    self.address.preview_due_usec = None;
                    self.preview_ready = true;
                }
                Ok(Vec::new())
            }
            Stage::Swing(live) => {
                live.advance(now_usec);
                self.finish_swing()
            }
            Stage::Commit(_) | Stage::Watch | Stage::Other(_) => Ok(Vec::new()),
        }
    }

    pub fn view(&self, now_usec: i64) -> ConsoleView {
        let address = &self.address;
        let setup = &address.setup;
        let aim = address.aim();
        let (input, _) = self.address_input();
        let lie = input.delivery.lie;
        let meter = match &self.stage {
            Stage::Swing(live) | Stage::Commit(live) => Some(live.view_at(now_usec)),
            _ => None,
        };
        ConsoleView {
            phase: match self.stage {
                Stage::Address => Phase::Address,
                Stage::Swing(_) | Stage::Commit(_) => Phase::Swing,
                Stage::Watch => Phase::Watch,
                Stage::Other(phase) => phase,
            },
            address: AddressView {
                club: setup.club,
                address: setup.address.clone(),
                slot: setup.slot,
                shape: setup.shape,
                height: setup.height,
                aim_offset_rad: address.aim_offset_rad,
                teed: lie.ball.is_teed(),
                flagstick_in: address.flagstick_in,
                slope_along_rad: lie.slope_along_rad,
                slope_across_rad: lie.slope_across_rad,
            },
            aim,
            aim_point: address.aim_point,
            target: address.situation.target,
            ball_position: address.situation.spot,
            footprint: setup.address.footprint(setup.club),
            planning: self.plan.is_some(),
            meter,
        }
    }

    fn mode(&self) -> Mode {
        self.hole.record().setup.settings.info_mode
    }

    fn address_input(
        &self,
    ) -> (
        golf_sim_stroke::stroke::StrokeInput,
        golf_sim_swing::spec::SwingSpec,
    ) {
        let setup = &self.address.setup;
        self.hole.address_input(
            setup.club,
            &setup.address,
            self.address.aim(),
            self.address.flagstick_in,
        )
    }

    fn start_address(&mut self, now_usec: i64) {
        if self.address.start_usec == Some(NOT_STARTED) {
            self.address.start_usec = Some(now_usec);
        }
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
                self.stage = Stage::Other(Phase::HoleDone);
                return vec![
                    Event::new(EventKind::HoleDone, now_usec),
                    Event::phase(Phase::HoleDone, now_usec),
                ];
            }
            PromptKind::MaybeLost | PromptKind::Choose | PromptKind::Drop | PromptKind::Place => {
                self.stage = Stage::Other(Phase::Decide);
                return vec![
                    Event::new(EventKind::Ruling, now_usec),
                    Event::phase(Phase::Decide, now_usec),
                ];
            }
        }
        let Some(ball) = self.hole.ball_lie() else {
            return Vec::new();
        };
        let world = self.hole.world_at(self.hole.clock_s());
        let Some(cup) = world.cup_position() else {
            return Vec::new();
        };
        let situation = Situation {
            spot: ball.spot,
            first_aim: self.hole.first_aim(cup),
            target: cup,
        };
        let moved = first
            || !same_point(situation.spot, self.address.situation.spot)
            || situation.target != self.address.situation.target;
        let state = &mut self.address;
        if moved {
            state.aim_offset_rad = 0.0;
            state.aim_point = None;
            state.before_plan = None;
            state.range = None;
            self.range_ready = false;
            self.plan = None;
        }
        // Every stroke moves the clock, so the world the last preview read is gone.
        self.preview_ready = false;
        state.situation = situation;
        state.start_usec = Some(now_usec);
        state.refresh(now_usec);
        state.flagstick_in = ball.surface != Surface::Green;
        self.stage = Stage::Address;
        self.stroke = None;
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
        if handed != self.address.setup.club {
            self.address.select_club(handed);
            self.address.refresh(now_usec);
        }
        self.plan_to(cup, now_usec);
    }

    fn plan_to(&mut self, target: Vec3, now_usec: i64) {
        if self.mode() == Mode::Tour {
            return;
        }
        self.address.aim_as_before_plan();
        self.plan = Some(PlanAsked {
            usec: now_usec,
            target,
        });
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
        let offset = self.address.offset_toward(facts.aim);
        self.address.setup = setup;
        self.address.aim_offset_rad = offset;
        self.address.before_plan = None;
        let start = self.address.start_usec.unwrap_or(NOT_STARTED);
        self.address.refresh(start);
    }

    /// Takes up the caddie's plan that the hole holds: its club and setup, in the slot of its
    /// shot type, aimed as he aims it.
    fn take_up(&mut self, asked: PlanAsked) {
        if !matches!(self.stage, Stage::Address) {
            return;
        }
        let Some((plan, _, _)) = self.hole.plan_line() else {
            return;
        };
        let plan = plan.clone();
        let state = &mut self.address;
        let spot = state.situation.spot;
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
            slot: slot_of(plan.kind, bag::group(plan.club)),
            shape: 0,
            height: 0,
        };
        state.refresh(asked.usec);
    }

    fn handle_address(&mut self, command: Command) -> Vec<Event> {
        let now = command.time_usec;
        if is_player_choice(command.input) {
            // The player's own choice wins over a plan still on its way.
            self.plan = None;
        }
        let easy = self.mode() == Mode::Easy;
        match self.address.handle(command.input, now, easy) {
            Change::None => Vec::new(),
            Change::Range => {
                self.range_ready = false;
                Vec::new()
            }
            Change::Setup => {
                self.address.refresh(now);
                self.preview_ready = false;
                Vec::new()
            }
            Change::AimedAt(point) => {
                if self.mode() != Mode::Tour
                    && self
                        .hole
                        .plan_to(Vec3::new(point.x, 0.0, point.y))
                        .is_some()
                {
                    self.plan_to(Vec3::new(point.x, 0.0, point.y), now);
                }
                self.address.refresh(now);
                self.preview_ready = false;
                Vec::new()
            }
            Change::Swing => {
                let (input, spec) = self.address_input();
                let seed = stroke::reticle_seed(input.delivery.attempt_seed);
                self.stage = Stage::Swing(LiveSwing::start(spec, input.delivery, now, seed));
                vec![Event::phase(Phase::Swing, now)]
            }
        }
    }

    /// Commits the swing in hand once the meter has judged it.
    fn finish_swing(&mut self) -> Result<Vec<Event>, ActionRefusal> {
        let Stage::Swing(live) = &self.stage else {
            return Ok(Vec::new());
        };
        let Some(execution) = live.played() else {
            return Ok(Vec::new());
        };
        let presses = live.presses().to_vec();
        let state = &self.address;
        let setup = &state.setup;
        let job = StrokeJob {
            stroke: PressedStroke {
                club: setup.club,
                address: setup.address.clone(),
                slot: setup.slot,
                shape: i64::from(setup.shape),
                height: i64::from(setup.height),
                aim: state.aim(),
                flagstick_in: state.flagstick_in,
                execution,
                presses,
                address_usec: state.start_usec.unwrap_or(NOT_STARTED),
            },
            rest: None,
        };
        if let Stage::Swing(live) = std::mem::replace(&mut self.stage, Stage::Watch) {
            self.stage = Stage::Commit(live);
        }
        if self.defers_strokes {
            self.stroke = Some(job);
            return Ok(Vec::new());
        }
        self.finish_stroke(job)
    }

    /// The player skips the rest of the flight: the next address begins, or the hole's phase.
    fn end_watch(&mut self, now_usec: i64) -> Vec<Event> {
        self.begin(now_usec, false)
    }
}

fn is_player_choice(input: Input) -> bool {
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
            | Input::SwingPress
    )
}

/// The preset slot of a shot type: the wedges keep a slot for the pitch, the chip and the
/// bunker shot after Stock. Every other shot is Stock.
fn slot_of(kind: ShotKind, group: Group) -> i64 {
    if group != Group::Wedges {
        return 0;
    }
    match kind {
        ShotKind::Pitch => 1,
        ShotKind::Chip => 2,
        ShotKind::Bunker => 3,
        ShotKind::Full | ShotKind::Putt => 0,
    }
}

fn same_point(a: Vec3, b: Vec3) -> bool {
    [(a.x, b.x), (a.y, b.y), (a.z, b.z)]
        .into_iter()
        .all(|(a, b)| caddie::is_equal_approx(a, b))
}
