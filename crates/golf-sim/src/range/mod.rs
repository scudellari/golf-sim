//! The driving range: the console's stroke loop in a practice world. The range adds its
//! stations, the lie, stance, weather and target options, and the shot history with its
//! dispersion. Each option becomes ground or air in the world, never a number the stroke reads.

pub mod layout;
mod practice;
pub mod setup;
pub mod view;

use std::{collections::VecDeque, sync::Arc};

use golf_sim_base::{ClubId, Real, Seed, Surface, Vec2, Vec3, fm, trace::NoProbe};
use golf_sim_conditions::lies::BallLie;
use golf_sim_stroke::{
    bag,
    delivery::DeliveryInput,
    results::StrokeResult,
    stroke::{self, StrokeInput},
};
use golf_sim_swing::execution::Execution;

use self::{
    practice::{LIE_PATCH_M, PAD_BLEND_RADIUS_M, PAD_CELLS, Practice},
    setup::{RangeOption, RangeSetup},
    view::{Mark, OptionView, RangeSessionView, RangeView},
};
use crate::{
    console::{
        Event, EventKind, NOT_STARTED,
        address::{AddressState, Change, Setup, Situation},
        command::{Command, Input},
        same_point,
        swing::LiveSwing,
        view::{AddressView, Phase},
        watch::{REST_HOLD_S, Watch},
    },
    observe::{self, ShotReport},
    records::hole::StrokeFacts,
    setup::Profile,
};

/// The most shots the history keeps.
const HISTORY_LIMIT: usize = 60;
/// The swing style of every shot: the console plays the meter only.
const STYLE_ID: &str = "meter";
const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);
const FORWARD: Vec3 = Vec3::new(0.0, 0.0, -1.0);

/// A preview that has fallen due and waits for its physics, in the order the reference hands
/// them out: the preview of the setup in hand, the rangefinder's read, and the breakdown of the
/// stroke in play that the range's shot card coaches from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeJob {
    Preview,
    Range,
    Breakdown,
}

/// A stroke whose swing has ended and that the range has not played yet. It cannot be copied, so
/// the one handed back is the one that waits.
#[derive(Debug)]
pub struct RangeStroke {
    input: StrokeInput,
    execution: Execution,
}

#[derive(Debug)]
enum Stage {
    Address,
    Swing(LiveSwing),
    /// The swing has ended and its stroke waits in `pending_stroke`.
    Commit(LiveSwing),
    /// The playback, at the pace that was set when the flight started.
    Watch(Box<Watch>),
}

/// Shots with the same club from the same station to the same target make one series.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Series {
    club: ClubId,
    station: usize,
    target: usize,
}

/// A shot of the history and the series it belongs to.
#[derive(Clone, Debug)]
struct Shot {
    mark: Mark,
    series: Series,
}

#[derive(Debug)]
pub struct Range {
    setup: RangeSetup,
    profile: Profile,
    practice: Practice,
    /// Changes with every world the setup builds.
    revision: i64,
    attempt: i64,
    attempt_seed: Seed,
    history: VecDeque<Shot>,
    stage: Stage,
    address: AddressState,
    preview_ready: bool,
    range_ready: bool,
    breakdown_ready: bool,
    defers_previews: bool,
    defers_strokes: bool,
    stroke: Option<RangeStroke>,
    /// The last stroke's readout, which the shot card shows until the next stroke.
    report: Option<ShotReport>,
}

impl Range {
    /// A range at the first address of `setup`, with its station's club in hand, which begins at
    /// the first stamp it hears.
    pub fn new(mut setup: RangeSetup, profile: Profile) -> Self {
        let club = setup.station().default_club;
        setup.follow_club(club);
        let placeholder = Situation {
            ball: BallLie::on(setup.surface(), setup.sit(), setup.spot()),
            clock_s: 0.0,
            first_aim: FORWARD,
            target: Vec3::ZERO,
        };
        let mut range = Self {
            practice: Practice::build(&setup),
            setup,
            profile,
            revision: 1,
            attempt: 0,
            attempt_seed: Seed(0),
            history: VecDeque::new(),
            stage: Stage::Address,
            address: AddressState::new(placeholder, Setup::stock(club), true),
            preview_ready: false,
            range_ready: false,
            breakdown_ready: false,
            defers_previews: false,
            defers_strokes: false,
            stroke: None,
            report: None,
        };
        range.begin(NOT_STARTED, true);
        range
    }

    pub fn setup(&self) -> &RangeSetup {
        &self.setup
    }

    /// The profile as the range has changed it: the app saves it after `ProfileChanged`.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Off, a preview that falls due is taken back in the call that finds it due. On, it waits in
    /// `pending_previews` until `finish_preview` hands it back.
    pub fn defer_previews(&mut self, on: bool) {
        self.defers_previews = on;
    }

    /// Off, a stroke is played in the call that ends its swing. On, it waits in
    /// `pending_stroke` until `finish_stroke` hands it back.
    pub fn defer_strokes(&mut self, on: bool) {
        self.defers_strokes = on;
    }

    pub fn pending_previews(&self) -> Vec<RangeJob> {
        [
            (self.preview_ready, RangeJob::Preview),
            (self.range_ready, RangeJob::Range),
            (self.breakdown_ready, RangeJob::Breakdown),
        ]
        .into_iter()
        .filter_map(|(ready, job)| ready.then_some(job))
        .collect()
    }

    pub fn finish_preview(&mut self, job: RangeJob) {
        match job {
            RangeJob::Preview => self.preview_ready = false,
            RangeJob::Range => self.range_ready = false,
            RangeJob::Breakdown => self.breakdown_ready = false,
        }
    }

    pub fn pending_stroke(&self) -> Option<&RangeStroke> {
        self.stroke.as_ref()
    }

    pub fn take_stroke(&mut self) -> Option<RangeStroke> {
        self.stroke.take()
    }

    /// Plays a stroke whose swing has ended, puts it in the history and starts its playback.
    /// Outside the stroke's commit it plays nothing.
    pub fn finish_stroke(&mut self, job: RangeStroke) -> Vec<Event> {
        if !matches!(self.stage, Stage::Commit(_)) {
            return Vec::new();
        }
        self.stroke = None;
        let result = stroke::play(
            &job.input,
            job.execution,
            &self.practice.world,
            &mut NoProbe,
        );
        self.record(&result);
        let impact_usec = job.execution.impact_usec;
        let setup = &self.address.setup;
        let facts = StrokeFacts {
            attempt: self.attempt,
            club_id: job.input.delivery.club,
            address: job.input.delivery.address.clone(),
            slot: setup.slot,
            shape: i64::from(setup.shape),
            height: i64::from(setup.height),
            aim: job.input.aim,
            flagstick_in: job.input.flagstick_in,
            execution: job.execution,
            gust_time_s: job.input.gust_time_s,
            clock_s: 0.0,
            rest: job.input.delivery.lie.ball.spot,
            lie: job.input.delivery.lie.ball,
        };
        let report = observe::shot_report(&facts, &result, self.address.situation.target);
        // The range's shot card coaches, so the breakdown of the stroke is priced as it flies.
        self.breakdown_ready = true;
        self.stage = Stage::Watch(Box::new(Watch::new(
            result,
            impact_usec,
            self.profile.settings.pace,
        )));
        self.report = Some(report.clone());
        vec![
            Event {
                report: Some(report),
                ..Event::new(EventKind::Impact, impact_usec)
            },
            Event::phase(Phase::Watch, impact_usec),
        ]
    }

    /// Applies one command at its stamp, after whatever falls due without a command up to it.
    pub fn handle(&mut self, command: Command) -> Vec<Event> {
        let now = command.time_usec;
        let mut events = self.advance(now);
        if matches!(self.stage, Stage::Address) {
            let chosen = match command.input {
                Input::RangeStep { option, steps } => Some((
                    option,
                    RangeOption::from_index(option)
                        .map_or(0, |option| self.setup.choice(option) as i64)
                        + i64::from(steps),
                )),
                Input::RangeSelect { option, choice } => Some((option, i64::from(choice))),
                Input::RangeClearHistory => {
                    self.history.clear();
                    return events;
                }
                _ => None,
            };
            if let Some((option, choice)) = chosen {
                events.extend(self.choose(option, choice, now));
                return events;
            }
        }
        let club = self.address.setup.club;
        events.extend(self.handle_loop(command));
        let held = self.address.setup.club;
        if held != club && self.setup.follow_club(held) {
            events.extend(self.enter_setup(now));
        }
        events
    }

    /// Moves the range to `now_usec`: the meter's cap and timeout, the playback's end and the
    /// next ball, and the previews that fall due.
    pub fn advance(&mut self, now_usec: i64) -> Vec<Event> {
        let mut events = self.steps(now_usec);
        if !self.defers_previews {
            for round in 0..2 {
                for job in self.pending_previews() {
                    self.finish_preview(job);
                }
                if round == 0 {
                    events.extend(self.steps(now_usec));
                }
            }
        }
        events
    }

    pub fn view(&self, now_usec: i64) -> RangeSessionView {
        let address = &self.address;
        let setup = &address.setup;
        let lie = self.address_input().delivery.lie;
        let (meter, playback) = match &self.stage {
            Stage::Swing(live) | Stage::Commit(live) => (Some(live.view_at(now_usec)), None),
            Stage::Watch(watch) => (None, Some(watch.view_at(now_usec))),
            Stage::Address => (None, None),
        };
        RangeSessionView {
            phase: match self.stage {
                Stage::Address => Phase::Address,
                Stage::Swing(_) | Stage::Commit(_) => Phase::Swing,
                Stage::Watch(_) => Phase::Watch,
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
            aim: address.aim(),
            aim_point: address.aim_point,
            target: address.situation.target,
            ball_position: address.situation.ball.spot,
            footprint: setup.address.footprint(setup.club),
            meter,
            report: self.report.clone(),
            report_landed: playback.is_none_or(|playback| playback.landed),
            report_final: playback.is_none_or(|playback| playback.at_rest),
            playback,
            range: self.range_view(),
        }
    }

    /// Every step that falls due by `now_usec`, each carried through before the next: a swing
    /// that ends hands over its stroke, and a playback that ends puts the next ball down.
    fn steps(&mut self, now_usec: i64) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            let (more, moved) = self.step(now_usec);
            events.extend(more);
            if !moved {
                return events;
            }
        }
    }

    /// The next thing due by `now_usec`, and whether it moved the loop on so that more may be
    /// due.
    fn step(&mut self, now_usec: i64) -> (Vec<Event>, bool) {
        self.start_address(now_usec);
        match &mut self.stage {
            Stage::Address => {
                if let Some(range) = &mut self.address.range
                    && range.due_usec.is_some_and(|due| now_usec >= due)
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
                (Vec::new(), false)
            }
            Stage::Swing(live) => {
                live.advance(now_usec);
                let events = self.finish_swing();
                let moved = !matches!(self.stage, Stage::Swing(_));
                (events, moved)
            }
            Stage::Watch(watch) => {
                // The range keeps the standard hold, whatever a view asks for.
                let hold_end = watch.hold_end_usec(REST_HOLD_S);
                if now_usec >= hold_end {
                    (self.next_ball(hold_end), true)
                } else {
                    (Vec::new(), false)
                }
            }
            Stage::Commit(_) => (Vec::new(), false),
        }
    }

    /// The stroke loop's answer to a command: the address, the swing in hand, or a skip of the
    /// playback.
    fn handle_loop(&mut self, command: Command) -> Vec<Event> {
        let now = command.time_usec;
        self.start_address(now);
        match &mut self.stage {
            Stage::Address => self.handle_address(command),
            Stage::Swing(live) => {
                live.hear(&command);
                self.finish_swing()
            }
            Stage::Watch(_) if matches!(command.input, Input::Skip | Input::SwingPress) => {
                self.next_ball(now)
            }
            Stage::Watch(_) | Stage::Commit(_) => Vec::new(),
        }
    }

    fn handle_address(&mut self, command: Command) -> Vec<Event> {
        let now = command.time_usec;
        // The range tells everything at every level, so the rangefinder reads as at Easy.
        match self.address.handle(command.input, now, true) {
            Change::None => Vec::new(),
            Change::Range => {
                self.range_ready = false;
                Vec::new()
            }
            // The range has no caddie's plan, so a point picked to aim at only aims.
            Change::Setup | Change::AimedAt(_) => {
                self.refresh(now);
                Vec::new()
            }
            Change::Swing => {
                let input = self.address_input();
                let spec = self.profile.settings.meter_spec(&input);
                let seed = stroke::reticle_seed(input.delivery.attempt_seed);
                self.stage = Stage::Swing(LiveSwing::start(spec, input.delivery, now, seed));
                vec![Event::phase(Phase::Swing, now)]
            }
        }
    }

    /// Hands over the stroke of the swing in hand once the meter has judged it.
    fn finish_swing(&mut self) -> Vec<Event> {
        let Stage::Swing(live) = &self.stage else {
            return Vec::new();
        };
        let Some(execution) = live.played() else {
            return Vec::new();
        };
        let mut input = self.address_input();
        input.gust_time_s =
            ((execution.impact_usec - self.address.start_usec) as Real / 1e6).max(0.0);
        if let Stage::Swing(live) = std::mem::replace(&mut self.stage, Stage::Address) {
            self.stage = Stage::Commit(live);
        }
        let job = RangeStroke { input, execution };
        if self.defers_strokes {
            self.stroke = Some(job);
            return Vec::new();
        }
        self.finish_stroke(job)
    }

    /// The playback has ended at `now_usec`: the next ball goes down at the station.
    fn next_ball(&mut self, now_usec: i64) -> Vec<Event> {
        self.attempt += 1;
        self.begin(now_usec, false)
    }

    /// Selects a choice of an option the station offers, and starts the address again in the
    /// world it makes. A new station puts its own club in hand.
    fn choose(&mut self, index: i64, choice: i64, now_usec: i64) -> Vec<Event> {
        let Some(option) = RangeOption::from_index(index).filter(|&o| self.setup.applies(o)) else {
            return Vec::new();
        };
        let station_before = self.setup.choice(RangeOption::Station);
        self.setup.select(option, choice);
        let arrived = self.setup.choice(RangeOption::Station) != station_before;
        let station_club = self.setup.station().default_club;
        if arrived {
            self.setup.follow_club(station_club);
        } else if option == RangeOption::Lie {
            self.setup.lie_chosen(self.address.setup.club);
        }
        let events = self.enter_setup(now_usec);
        if arrived {
            self.address.select_club(station_club);
            self.refresh(now_usec);
        }
        events
    }

    /// Puts the setup's choices into the world and starts the address again in it.
    fn enter_setup(&mut self, now_usec: i64) -> Vec<Event> {
        self.profile.range_choices = self.setup.to_choices();
        self.build_world();
        let mut events = self.begin(now_usec, false);
        events.push(Event::new(EventKind::RangeChanged, now_usec));
        events.push(Event::new(EventKind::ProfileChanged, now_usec));
        events
    }

    /// Starts an address for the next ball at the station. The club and setup carry over, and
    /// the aim while the ball and the target stay where they were.
    fn begin(&mut self, now_usec: i64, first: bool) -> Vec<Event> {
        self.attempt_seed = self
            .setup
            .session_seed
            .derive(&format!("attempt/{}", self.attempt));
        let ball = self.practice.world.settle(
            self.setup.spot(),
            self.attempt_seed.derive("sit"),
            &mut NoProbe,
        );
        let situation = Situation {
            ball,
            clock_s: 0.0,
            first_aim: self.setup.line(),
            target: self.setup.target(),
        };
        let state = &mut self.address;
        if first
            || !same_point(ball.spot, state.situation.ball.spot)
            || situation.target != state.situation.target
        {
            state.aim_offset_rad = 0.0;
            state.aim_point = None;
            state.before_plan = None;
            state.range = None;
            self.range_ready = false;
        }
        state.situation = situation;
        state.start_usec = now_usec;
        state.flagstick_in = ball.surface != Surface::Green;
        self.stage = Stage::Address;
        self.stroke = None;
        self.refresh(now_usec);
        vec![Event::phase(Phase::Address, now_usec)]
    }

    /// Asks for a new preview once the change has rested, in place of any on its way.
    fn refresh(&mut self, now_usec: i64) {
        self.address.refresh(now_usec);
        self.preview_ready = false;
    }

    fn start_address(&mut self, now_usec: i64) {
        if self.address.start_usec == NOT_STARTED {
            self.address.start_usec = now_usec;
        }
    }

    /// The stroke input of the setup in hand at this ball, with the lie at address sampled again.
    fn address_input(&self) -> StrokeInput {
        let state = &self.address;
        let setup = &state.setup;
        let aim = state.aim();
        let footprint = setup.address.footprint(setup.club);
        StrokeInput {
            delivery: DeliveryInput {
                club: setup.club,
                address: setup.address.clone(),
                lie: self
                    .practice
                    .world
                    .address_lie(state.situation.ball, &footprint, aim),
                attempt_seed: self.attempt_seed,
            },
            aim,
            gust_time_s: 0.0,
            flagstick_in: state.flagstick_in,
        }
    }

    fn series(&self) -> Series {
        Series {
            club: self.address.setup.club,
            station: self.setup.choice(RangeOption::Station),
            target: self.setup.choice(RangeOption::Target),
        }
    }

    /// Puts the setup's choices into a new practice world.
    fn build_world(&mut self) {
        self.revision += 1;
        self.practice = Practice::build(&self.setup);
    }

    fn record(&mut self, result: &StrokeResult) {
        let shot = &result.playback;
        let spot = self.setup.spot();
        let forward = self.setup.line();
        let right = forward.cross(UP);
        let landing = shot
            .touchdowns
            .first()
            .map_or(shot.rest_position, |touchdown| touchdown.position);
        let along = |point: Vec3| Vec2::new((point - spot).dot(forward), (point - spot).dot(right));
        let mark = Mark {
            carry: along(landing),
            rest: along(shot.rest_position),
            landing_point: landing,
            rest_point: shot.rest_position,
            club: self.address.setup.club,
            style_id: STYLE_ID,
            quality: result.quality as i64,
            counted: false,
        };
        let series = self.series();
        self.history.push_back(Shot { mark, series });
        if self.history.len() > HISTORY_LIMIT {
            self.history.pop_front();
        }
    }

    fn range_view(&self) -> RangeView {
        let setup = &self.setup;
        let slope = self.setup.pad_slope();
        let series = self.series();
        let history: Vec<Mark> = self
            .history
            .iter()
            .map(|shot| Mark {
                counted: shot.series == series,
                ..shot.mark.clone()
            })
            .collect();
        let counted: Vec<Vec2> = history
            .iter()
            .filter(|mark| mark.counted)
            .map(|mark| mark.carry)
            .collect();
        let count = counted.len();
        let sum = |values: &mut dyn Iterator<Item = Vec2>| {
            values.fold(Vec2::ZERO, |sum, value| {
                Vec2::new(sum.x + value.x, sum.y + value.y)
            })
        };
        let mean = if count > 0 {
            sum(&mut counted.iter().copied()) / count as Real
        } else {
            Vec2::ZERO
        };
        let sd = if count > 1 {
            let squares = sum(&mut counted.iter().map(|&carry| {
                let miss = carry - mean;
                Vec2::new(miss.x * miss.x, miss.y * miss.y)
            })) / (count - 1) as Real;
            Vec2::new(fm::sqrt(squares.x), fm::sqrt(squares.y))
        } else {
            Vec2::ZERO
        };
        let target = setup.choice(RangeOption::Target);
        RangeView {
            layout: Arc::clone(setup.layout()),
            revision: self.revision,
            station: setup.choice(RangeOption::Station),
            target,
            options: RangeOption::ALL
                .into_iter()
                .map(|option| OptionView {
                    option,
                    label: option.label(),
                    choices: setup.labels(option),
                    choice: setup.choice(option),
                    applies: setup.applies(option),
                })
                .collect(),
            pad_centre: setup.spot(),
            pad_uphill: if slope == Vec3::ZERO {
                FORWARD
            } else {
                slope.normalized()
            },
            pad_grade: slope.length(),
            pad_half_m: PAD_BLEND_RADIUS_M,
            pad_cells: PAD_CELLS,
            pad_heights: self.practice.pad_heights.clone(),
            pad_surfaces: self.practice.pad_surfaces.clone(),
            lie_surface: setup.surface(),
            lie_patch_half_m: LIE_PATCH_M,
            history,
            count,
            mean_carry_m: mean.x,
            mean_offline_m: mean.y,
            sd_carry_m: sd.x,
            sd_offline_m: sd.y,
            stats_label: format!(
                "{} to {}",
                bag::label(self.address.setup.club),
                setup.station().target_labels[target]
            ),
        }
    }
}
