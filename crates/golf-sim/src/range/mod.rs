//! The driving range: the console's stroke loop in a practice world. The range adds its
//! stations, the lie, stance, weather and target options, and the shot history with its
//! dispersion. Each option becomes ground or air in the world, never a number the stroke reads.

pub mod layout;
mod practice;
pub mod setup;
pub mod view;

use std::{collections::VecDeque, convert::Infallible, sync::Arc};

use golf_sim_base::{ClubId, Real, Seed, Vec2, Vec3, fm, trace::NoProbe};
use golf_sim_conditions::{lies::BallLie, world::World};
use golf_sim_stroke::{
    address::Address,
    bag,
    delivery::DeliveryInput,
    results::StrokeResult,
    stroke::{self, StrokeInput},
};

use self::{
    practice::{LIE_PATCH_M, PAD_BLEND_RADIUS_M, PAD_CELLS, Practice},
    setup::{RangeOption, RangeSetup},
    view::{Mark, OptionView, RangeSessionView, RangeView},
};
use crate::{
    console::{
        Event, EventKind, NOT_STARTED, StrokeJob,
        address::{AddressState, Situation},
        command::{Command, Input},
        stroke_loop::{AddressWorld, LoopJob, LoopMode, Step, StrokeLoop},
        view::Phase,
    },
    observe,
    records::hole::StrokeFacts,
    setup::{PlaySettings, Profile},
};

/// The most shots the history keeps.
const HISTORY_LIMIT: usize = 60;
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

impl From<LoopJob> for RangeJob {
    fn from(job: LoopJob) -> Self {
        match job {
            LoopJob::Preview => Self::Preview,
            LoopJob::Range => Self::Range,
        }
    }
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
    practice: Practice,
    /// Changes with every world the setup builds.
    revision: i64,
    attempt: i64,
    attempt_seed: Seed,
    history: VecDeque<Shot>,
    strokes: StrokeLoop,
    /// The breakdown of the stroke in play, which the shot card coaches from, priced as it flies.
    breakdown_ready: bool,
}

/// The practice world of the ball at the station, as the stroke loop reads it.
struct Station<'a> {
    practice: &'a Practice,
    attempt_seed: Seed,
}

impl<'a> Station<'a> {
    /// The station of a range whose loop is borrowed apart from it.
    fn of(practice: &'a Practice, attempt_seed: Seed) -> Self {
        Self {
            practice,
            attempt_seed,
        }
    }

    /// The stroke input of a setup at this ball, with the lie at address sampled again.
    fn stroke_input(
        &self,
        ball: BallLie,
        club: ClubId,
        address: &Address,
        aim: Vec3,
        flagstick_in: bool,
    ) -> StrokeInput {
        let footprint = address.footprint(club);
        StrokeInput {
            delivery: DeliveryInput {
                club,
                address: address.clone(),
                lie: self.practice.world.address_lie(ball, &footprint, aim),
                attempt_seed: self.attempt_seed,
            },
            aim,
            gust_time_s: 0.0,
            flagstick_in,
        }
    }
}

impl AddressWorld for Station<'_> {
    fn input(&self, address: &AddressState) -> StrokeInput {
        self.stroke_input(
            address.situation.ball,
            address.setup.club,
            &address.setup.address,
            address.aim(),
            address.flagstick_in,
        )
    }

    fn meter_settings(&self, settings: PlaySettings) -> PlaySettings {
        settings
    }

    /// The range coaches, so it tells everything at every level.
    fn coaches(&self) -> bool {
        true
    }

    fn read<R>(&self, _: Real, read: impl FnOnce(&World<'_>) -> R) -> R {
        read(&self.practice.world)
    }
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
            revision: 0,
            first_aim: FORWARD,
            target: Vec3::ZERO,
        };
        let mut range = Self {
            practice: Practice::build(&setup),
            setup,
            revision: 1,
            attempt: 0,
            attempt_seed: Seed(0),
            history: VecDeque::new(),
            strokes: StrokeLoop::new(placeholder, club, profile),
            breakdown_ready: false,
        };
        range.begin(NOT_STARTED, true);
        range
    }

    pub fn setup(&self) -> &RangeSetup {
        &self.setup
    }

    /// The profile as the range has changed it: the app saves it after `ProfileChanged`.
    pub fn profile(&self) -> &Profile {
        &self.strokes.profile
    }

    /// Off, a preview that falls due is taken back in the call that finds it due. On, it waits in
    /// `pending_previews` until `finish_preview` hands it back.
    pub fn defer_previews(&mut self, on: bool) {
        self.strokes.defer_previews(on);
    }

    /// Off, a stroke is played in the call that ends its swing. On, it waits in
    /// `pending_stroke` until `finish_stroke` hands it back.
    pub fn defer_strokes(&mut self, on: bool) {
        self.strokes.defer_strokes(on);
    }

    pub fn pending_previews(&self) -> Vec<RangeJob> {
        self.strokes
            .pending_previews()
            .map(RangeJob::from)
            .chain(self.breakdown_ready.then_some(RangeJob::Breakdown))
            .collect()
    }

    pub fn finish_preview(&mut self, job: RangeJob) {
        match job {
            RangeJob::Preview => self.strokes.finish_preview(LoopJob::Preview),
            RangeJob::Range => self.strokes.finish_preview(LoopJob::Range),
            RangeJob::Breakdown => self.breakdown_ready = false,
        }
    }

    pub fn pending_stroke(&self) -> Option<&StrokeJob> {
        self.strokes.pending_stroke()
    }

    pub fn take_stroke(&mut self) -> Option<StrokeJob> {
        self.strokes.take_stroke()
    }

    /// The last stroke played, as the physics returned it. None before the first.
    pub fn last_result(&self) -> Option<&StrokeResult> {
        self.strokes.last_result()
    }

    /// Plays a stroke whose swing has ended, puts it in the history and starts its playback.
    /// Outside the stroke's commit it plays nothing.
    pub fn finish_stroke(&mut self, job: StrokeJob) -> Vec<Event> {
        if !self.strokes.committed() {
            return Vec::new();
        }
        let stroke = job.stroke;
        let impact_usec = stroke.played.impact_usec();
        let state = &self.strokes.address;
        let target = state.situation.target;
        let mut input = self.station().stroke_input(
            state.situation.ball,
            stroke.club,
            &stroke.address,
            stroke.aim,
            stroke.flagstick_in,
        );
        input.gust_time_s = ((impact_usec - stroke.address_usec) as Real / 1e6).max(0.0);
        let result = stroke::play(&input, &stroke.played, &self.practice.world, &mut NoProbe);
        self.record(&result);
        let facts = StrokeFacts {
            attempt: self.attempt,
            club_id: stroke.club,
            address: stroke.address,
            slot: stroke.slot,
            shape: stroke.shape,
            height: stroke.height,
            aim: stroke.aim,
            flagstick_in: stroke.flagstick_in,
            played: stroke.played,
            gust_time_s: input.gust_time_s,
            clock_s: 0.0,
            rest: input.delivery.lie.ball.spot,
            lie: input.delivery.lie.ball,
        };
        let mut report = observe::shot_report(&facts, &result, target);
        // The range's card coaches: the miss with its words and its fix.
        observe::name_miss(&mut report, &facts.played, true, true);
        // The range's shot card coaches, so the breakdown of the stroke is priced as it flies.
        self.breakdown_ready = true;
        self.strokes.watch(result, impact_usec, report)
    }

    /// Applies one command at its stamp, after whatever falls due without a command up to it.
    pub fn handle(&mut self, command: Command) -> Vec<Event> {
        if let Input::SwingSetup(text) = &command.input {
            self.strokes.set_swing(text);
            return Vec::new();
        }
        let now = command.time_usec;
        let mut events = self.advance(now);
        if self.strokes.at_address() {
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
        let club = self.strokes.address.setup.club;
        if self.strokes.at_address() {
            // With no caddie's plan, a point picked to aim at only aims.
            let station = Station::of(&self.practice, self.attempt_seed);
            events.extend(self.strokes.hear_address(&command, &station).1);
        } else {
            let (step, heard) = self.strokes.hear(&command);
            events.extend(heard);
            let Ok(more) = self.after(step);
            events.extend(more);
        }
        let held = self.strokes.address.setup.club;
        if held != club && self.setup.follow_club(held) {
            events.extend(self.enter_setup(now));
        }
        events
    }

    /// Moves the range to `now_usec`: the meter's cap and timeout, the playback's end and the
    /// next ball, and the previews that fall due.
    pub fn advance(&mut self, now_usec: i64) -> Vec<Event> {
        let Ok(events) = self.advance_to(now_usec);
        events
    }

    pub fn view(&self, now_usec: i64) -> RangeSessionView {
        RangeSessionView {
            stroke: self.strokes.view(now_usec, false, &self.station()),
            range: self.range_view(),
        }
    }

    fn station(&self) -> Station<'_> {
        Station::of(&self.practice, self.attempt_seed)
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
            self.setup.lie_chosen(self.strokes.address.setup.club);
        }
        let events = self.enter_setup(now_usec);
        if arrived {
            self.strokes.select_club(station_club);
            let station = Station::of(&self.practice, self.attempt_seed);
            self.strokes.refresh(now_usec, &station);
        }
        events
    }

    /// Puts the setup's choices into the world and starts the address again in it.
    fn enter_setup(&mut self, now_usec: i64) -> Vec<Event> {
        self.strokes.profile.range_choices = self.setup.to_choices();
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
            revision: self.revision,
            first_aim: self.setup.line(),
            target: self.setup.target(),
        };
        let station = Station::of(&self.practice, self.attempt_seed);
        self.strokes.begin(situation, now_usec, first, &station);
        vec![Event::phase(Phase::Address, now_usec)]
    }

    fn series(&self) -> Series {
        Series {
            club: self.strokes.address.setup.club,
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
            club: self.strokes.address.setup.club,
            style_id: self.style_id(),
            quality: result.quality as i64,
            counted: false,
        };
        let series = self.series();
        self.history.push_back(Shot { mark, series });
        if self.history.len() > HISTORY_LIMIT {
            self.history.pop_front();
        }
    }

    /// The swing style a mark names: the session's setup's, as the reference names it, so a putt
    /// that played the meter under a scheme setup names the scheme. The meter with no setup.
    fn style_id(&self) -> &'static str {
        self.strokes
            .profile
            .swing
            .as_ref()
            .and_then(|setup| setup.style())
            .map_or("meter", |style| style.id)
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
                bag::label(self.strokes.address.setup.club),
                setup.station().target_labels[target]
            ),
        }
    }
}

impl LoopMode for Range {
    type Job = RangeJob;
    type Error = Infallible;

    fn strokes(&self) -> &StrokeLoop {
        &self.strokes
    }

    fn step(&mut self, now_usec: i64) -> Step {
        let station = Station::of(&self.practice, self.attempt_seed);
        self.strokes.step(now_usec, &station)
    }

    /// The end of the playback puts the next ball down at the station.
    fn after(&mut self, step: Step) -> Result<Vec<Event>, Infallible> {
        Ok(match step {
            Step::Still => Vec::new(),
            Step::Calibrated(time_usec) => vec![Event::new(EventKind::Calibrated, time_usec)],
            Step::Play(job) => self.finish_stroke(*job),
            Step::Timed(reading, step) => {
                let mut events = vec![Event::timed(*reading)];
                let Ok(more) = self.after(*step);
                events.extend(more);
                events
            }
            Step::Watched(time_usec) => {
                self.attempt += 1;
                self.begin(time_usec, false)
            }
        })
    }

    fn jobs(&self) -> Vec<RangeJob> {
        self.pending_previews()
    }

    fn take_back(&mut self, job: RangeJob) {
        self.finish_preview(job);
    }
}
