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

use golf_sim_base::{ClubId, PromptKind, Real, Surface, Vec2, Vec3, num::wrapf};
use golf_sim_conditions::lies::{BallLie, Sit};
use golf_sim_rules::rulings::HoleRules;
use golf_sim_stroke::{
    address::Address,
    caddie,
    results::{Preview, StrokeResult},
    stroke,
};

use self::{
    address::{AddressState, Change, Setup, Situation},
    command::{Command, Input},
    swing::LiveSwing,
    view::{AddressView, ConsoleView, HudView, Phase},
    watch::{REST_HOLD_S, Watch},
};
use crate::{
    hole::{FIRST_CLUB, Hole, PressedStroke, prompt::ActionRefusal},
    observe::{self, ShotReport},
    setup::Mode,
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
}

/// Something that happened at a stamp. A phase change names the new phase; every other event
/// carries the address phase, as the reference's events do. An impact carries the stroke's report.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub kind: EventKind,
    pub time_usec: i64,
    pub phase: Phase,
    pub report: Option<ShotReport>,
}

impl Event {
    pub(crate) fn new(kind: EventKind, time_usec: i64) -> Self {
        Self {
            kind,
            time_usec,
            phase: Phase::Address,
            report: None,
        }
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
    /// The plan to the flag as the golfer arrives, which the hole has already taken up.
    arriving: bool,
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
    /// The last stroke the hole played, as the playback shows it. A holed ball's stays for the
    /// hole's last frame.
    watch: Option<Watch>,
    report: Option<ShotReport>,
    /// The rules the hole's numbers show while a stroke is watched: those before it.
    shown: Option<HoleRules>,
    /// How long a ball that is not holed rests on screen before the next address.
    hold_s: Real,
    /// The caddie's preview of the setup in hand: the last one handed back, and one that has
    /// fallen due and waits to be. Easy and Caddie only.
    preview: Option<Preview>,
    preview_due: Option<Preview>,
    /// Easy's preview to the rangefinder's point, handed back and waiting.
    range_preview: Option<Preview>,
    range_due: Option<Preview>,
    /// The club and setup the stock carry was last read for, and the carry.
    stock: Option<StockCarry>,
    decide: hole::Decide,
}

/// The stock carry of a club and setup. It reads nothing of the world, so it changes only with
/// them.
#[derive(Clone, Debug)]
struct StockCarry {
    club: ClubId,
    address: Address,
    carry_m: Option<Real>,
}

impl Console {
    /// A console at the first address of `hole`, which begins at the first stamp it hears.
    pub fn new(hole: Hole) -> Self {
        let placeholder = Situation {
            ball: BallLie::on(Surface::Tee, Sit::Normal, Vec3::ZERO),
            clock_s: 0.0,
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
            watch: None,
            report: None,
            shown: None,
            hold_s: REST_HOLD_S,
            preview: None,
            preview_due: None,
            range_preview: None,
            range_due: None,
            stock: None,
            decide: hole::Decide::default(),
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

    /// How long a ball that is not holed rests on screen before the next address. Never less than
    /// the standard hold.
    pub fn hold_rest(&mut self, seconds: Real) {
        self.hold_s = seconds.max(REST_HOLD_S);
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
            PreviewJob::Preview => {
                if std::mem::take(&mut self.preview_ready) {
                    self.preview = self.preview_due.take();
                }
            }
            PreviewJob::Range => {
                if std::mem::take(&mut self.range_ready) {
                    self.range_preview = self.range_due.take();
                }
            }
        }
    }

    pub fn pending_stroke(&self) -> Option<&StrokeJob> {
        self.stroke.as_ref()
    }

    pub fn take_stroke(&mut self) -> Option<StrokeJob> {
        self.stroke.take()
    }

    /// The last stroke the hole played. A seeded stroke's is the simulated result, before the
    /// hole moved on from the given rest.
    pub fn last_result(&self) -> Option<&StrokeResult> {
        self.watch.as_ref().map(Watch::result)
    }

    /// Plays a stroke whose swing has ended and starts its playback. Outside the stroke's commit
    /// it plays nothing.
    pub fn finish_stroke(&mut self, job: StrokeJob) -> Result<Vec<Event>, ActionRefusal> {
        if !matches!(self.stage, Stage::Commit(_)) {
            return Ok(Vec::new());
        }
        let impact = job.impact_usec();
        let shown = self.hole.rules().clone();
        let step = match job.rest {
            Some(rest) => self.hole.act_pressed_seeded(job.stroke, rest)?,
            None => self.hole.act_pressed(job.stroke)?,
        };
        let result = step.stroke.expect("a played stroke has a result");
        let facts = self
            .hole
            .last_address()
            .expect("a played stroke has an entry");
        let report = observe::shot_report(facts, &result, self.address.situation.target);
        let pace = self.hole.record().setup.settings.pace;
        self.watch = Some(Watch::new(result, impact, pace));
        self.report = Some(report.clone());
        self.shown = Some(shown);
        self.stage = Stage::Watch;
        Ok(vec![
            Event {
                report: Some(report),
                ..Event::new(EventKind::Impact, impact)
            },
            Event::phase(Phase::Watch, impact),
        ])
    }

    /// Ends the playback at `time_usec` and moves on to what the hole asks next.
    fn end_watch(&mut self, time_usec: i64) -> Vec<Event> {
        self.shown = None;
        self.begin(time_usec, false)
    }

    /// Applies one command at its stamp, after whatever falls due without a command up to it.
    pub fn handle(&mut self, command: Command) -> Result<Vec<Event>, ActionRefusal> {
        let now = command.time_usec;
        let mut events = self.advance(now)?;
        self.start_address(now);
        match &mut self.stage {
            Stage::Address if command.input == Input::Relief => {
                events.extend(self.open_relief(now));
            }
            Stage::Address => events.extend(self.handle_address(command)),
            Stage::Swing(live) => {
                live.hear(&command);
                events.extend(self.finish_swing()?);
            }
            Stage::Watch => {
                // The player skips the rest of the flight.
                if matches!(command.input, Input::Skip | Input::SwingPress) {
                    events.extend(self.end_watch(now));
                }
            }
            Stage::Other(Phase::Decide) => events.extend(self.handle_decide(command)?),
            Stage::Commit(_) | Stage::Other(_) => {}
        }
        Ok(events)
    }

    /// Moves the console to `now_usec`: a preview that falls due, the meter's cap and timeout, a
    /// swing that ends and its stroke, and a watch that ends at its hold, with whatever the next
    /// address has due by then.
    pub fn advance(&mut self, now_usec: i64) -> Result<Vec<Event>, ActionRefusal> {
        // A step that ends a swing or a watch moves the console on, and what the next stage has
        // due by now falls due in the same call.
        let mut events = Vec::new();
        loop {
            let more = self.step(now_usec)?;
            if more.is_empty() {
                break;
            }
            events.extend(more);
        }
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
                if let Some(range) = &mut self.address.range
                    && range.due_usec.is_some_and(|due| now_usec >= due)
                {
                    range.due_usec = None;
                    let point = range.point;
                    self.range_ready = true;
                    self.range_due = self.read_preview(Vec3::new(point.x, 0.0, point.y));
                }
                if self
                    .address
                    .preview_due_usec
                    .is_some_and(|due| now_usec >= due)
                {
                    self.address.preview_due_usec = None;
                    self.preview_ready = true;
                    self.preview_due = self.read_preview(self.preview_target());
                }
                Ok(Vec::new())
            }
            Stage::Swing(live) => {
                live.advance(now_usec);
                self.finish_swing()
            }
            Stage::Watch => {
                let hold_end = self
                    .watch
                    .as_ref()
                    .map_or(now_usec, |watch| watch.hold_end_usec(self.hold_s));
                Ok(if now_usec >= hold_end {
                    self.end_watch(hold_end)
                } else {
                    Vec::new()
                })
            }
            Stage::Commit(_) | Stage::Other(_) => Ok(Vec::new()),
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
        let phase = match self.stage {
            Stage::Address => Phase::Address,
            Stage::Swing(_) | Stage::Commit(_) => Phase::Swing,
            Stage::Watch => Phase::Watch,
            Stage::Other(phase) => phase,
        };
        // A holed hole ends on the last frame of the stroke that holed it, with the ball in the
        // cup. A ruling, or a hole done otherwise, shows the ball where the rules left it.
        let held = phase == Phase::HoleDone && self.holed();
        let playback = self
            .watch
            .as_ref()
            .filter(|_| phase == Phase::Watch || held)
            .map(|watch| watch.view_at(now_usec));
        let last_rest = self.hole.rules().last().map(|ruling| ruling.rest);
        let ball_position = match phase {
            // The relief menu opens at address, where the ball lies at its spot.
            Phase::Decide if self.decide.menu.is_some() => None,
            Phase::Decide if self.hole.prompt().kind == PromptKind::Drop => self.drop_original(),
            Phase::Decide | Phase::HoleDone if !held => last_rest,
            _ => None,
        }
        .unwrap_or(address.situation.ball.spot);
        let hud = self.hud(now_usec);
        let mut hole = self.hole_view(phase);
        if phase == Phase::Address {
            hole.landing = self.landing(&hud, ball_position);
        }
        ConsoleView {
            phase,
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
            ball_position,
            footprint: setup.address.footprint(setup.club),
            planning: self.plan.is_some(),
            meter,
            hud,
            hole,
            report: self.report.clone(),
            report_landed: playback.is_none_or(|playback| playback.landed),
            report_final: playback.is_none_or(|playback| playback.at_rest),
            playback,
        }
    }

    /// Where a centred, on-time swing along the aim lands: at Easy's carry in the day's air, or
    /// else at the stock carry. None for a carry that reaches within 25 m of the flag.
    fn landing(&self, hud: &HudView, ball: Vec3) -> Option<Vec3> {
        let carry = hud.nominal_carry_m.or(hud.stock_carry_m)?;
        let cup = self.address.situation.target;
        let to_cup = Vec2::new(cup.x - ball.x, cup.z - ball.z).length();
        (carry < to_cup - view::LANDING_SHORT_OF_FLAG_M).then(|| {
            let landing = ball + self.address.aim() * carry;
            let ground = self.hole.course().height_at(landing);
            Vec3::new(landing.x, ground, landing.z)
        })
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
        if self.address.start_usec == NOT_STARTED {
            self.address.start_usec = now_usec;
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
                self.enter_decide();
                self.stage = Stage::Other(Phase::Decide);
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
            first_aim: self.hole.first_aim(cup),
            target: cup,
        };
        let moved = first
            || !same_point(situation.ball.spot, self.address.situation.ball.spot)
            || situation.target != self.address.situation.target;
        let state = &mut self.address;
        if moved {
            state.aim_offset_rad = 0.0;
            state.aim_point = None;
            state.before_plan = None;
            state.range = None;
            self.range_ready = false;
            self.range_preview = None;
            self.range_due = None;
            self.plan = None;
        }
        // Every stroke moves the clock, so the world the last preview read is gone.
        self.preview = None;
        state.situation = situation;
        state.start_usec = now_usec;
        state.flagstick_in = ball.surface != Surface::Green;
        self.stage = Stage::Address;
        self.stroke = None;
        self.refresh(now_usec);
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
            self.refresh(now_usec);
        }
        self.plan_to(cup, now_usec, true);
    }

    /// Asks the caddie for his plan to `target`. The hole takes it up only when it comes back.
    fn plan_to(&mut self, target: Vec3, now_usec: i64, arriving: bool) {
        if self.mode() == Mode::Tour {
            return;
        }
        self.address.aim_as_before_plan();
        self.plan = Some(PlanAsked {
            usec: now_usec,
            target,
            arriving,
        });
    }

    /// Asks for a new preview once the change has rested, in place of any on its way. The stock
    /// carry follows the club and the setup at once.
    fn refresh(&mut self, now_usec: i64) {
        self.address.refresh(now_usec);
        self.preview_ready = false;
        self.preview_due = None;
        let setup = &self.address.setup;
        let stale = self
            .stock
            .as_ref()
            .is_none_or(|stock| stock.club != setup.club || !stock.address.same_as(&setup.address));
        if stale {
            let (input, _) = self.address_input();
            let teed = self.address.situation.ball.is_teed();
            self.stock = Some(StockCarry {
                club: setup.club,
                address: setup.address.clone(),
                carry_m: observe::stock_carry_reading(input, teed).map(|carry| carry.exact_m),
            });
        }
    }

    /// The caddie's preview of the setup in hand to `target`, as it reads when its job falls due.
    /// None at Tour, which shows none.
    fn read_preview(&self, target: Vec3) -> Option<Preview> {
        if !self.mode().has_caddie() {
            return None;
        }
        let (input, _) = self.address_input();
        let world = self.hole.world_at(self.address.situation.clock_s);
        Some(stroke::preview(&input, &world, Some(target), None))
    }

    /// What the caddie reads the air to: the point the player clicked, or the stroke's target.
    fn preview_target(&self) -> Vec3 {
        self.address
            .aim_point
            .map_or(self.address.situation.target, |point| {
                Vec3::new(point.x, 0.0, point.y)
            })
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
        self.refresh(self.address.start_usec);
    }

    /// Takes up the caddie's plan that the hole holds: its club and setup, in the slot of its
    /// shot type, aimed as he aims it.
    fn take_up(&mut self, asked: PlanAsked) {
        if !matches!(self.stage, Stage::Address) {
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
        let state = &mut self.address;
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
            slot: address::slots(plan.club)
                .iter()
                .position(|&kind| kind == plan.kind)
                .map_or(0, |index| index as i64 + 1),
            shape: 0,
            height: 0,
        };
        self.refresh(asked.usec);
    }

    fn handle_address(&mut self, command: Command) -> Vec<Event> {
        let now = command.time_usec;
        if is_player_choice(command.input) {
            // The player's own choice wins over a plan still on its way. The hole took up the
            // plan to the flag as the golfer arrived, and gives it up too.
            if self.plan.take().is_some_and(|asked| asked.arriving) {
                self.hole.drop_plan();
            }
        }
        let easy = self.mode() == Mode::Easy;
        match self.address.handle(command.input, now, easy) {
            Change::None => Vec::new(),
            Change::Range => {
                self.range_ready = false;
                self.range_due = None;
                self.range_preview = None;
                Vec::new()
            }
            Change::Setup => {
                self.refresh(now);
                Vec::new()
            }
            Change::AimedAt(point) => {
                self.plan_to(Vec3::new(point.x, 0.0, point.y), now, false);
                self.refresh(now);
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
                address_usec: state.start_usec,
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
            | Input::PresetSelect(_)
            | Input::SwingPress
    )
}

pub(crate) fn same_point(a: Vec3, b: Vec3) -> bool {
    [(a.x, b.x), (a.y, b.y), (a.z, b.z)]
        .into_iter()
        .all(|(a, b)| caddie::is_equal_approx(a, b))
}
