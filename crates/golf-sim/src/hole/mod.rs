//! Play and reproduce a single hole, on a constant day or on a generated round's day.

pub mod advice;
mod apply;
pub mod prompt;
pub mod relief_ground;

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

use golf_sim_base::{
    ClubId, Error, PromptKind, Real, Vec3,
    trace::{NoProbe, Trace},
};
use golf_sim_conditions::{
    analysis::value::CourseAnalysis,
    grounds::CourseGround,
    lies::BallLie,
    moment::RoundDay,
    plan::RoundPlan,
    wear::{Wear, WearMark},
    world::World,
};
use golf_sim_course::course::Course;
use golf_sim_rules::{rulings::HoleRules, transitions};
use golf_sim_stroke::{
    address::Address,
    caddie::{self, ShotKind},
    chart::Chart,
    delivery::DeliveryInput,
    plan::{self, Ask, ShotPlan},
    played::Played,
    results::StrokeResult,
    stroke::{self, StrokeInput},
};

use apply::Commit;
pub(crate) use apply::{PressedStroke, RELIEF_BALL_RADIUS_M};
use golf_sim_swing::hands::Swing;

use crate::{
    action::{Action, StrokeChoice},
    records::{
        hole::{Entry, HoleRecord, Refusal, StrokeEntry, StrokeFacts},
        swing_entry,
    },
    setup::{HoleSetup, Mode, PlaySettings, Profile},
};

#[derive(Debug)]
pub struct Step {
    pub stroke: Option<StrokeResult>,
    /// Where a ball dropped in this step came to rest as simulated, before any seed.
    pub dropped: Option<Vec3>,
}

#[derive(Clone, Debug)]
pub struct Hole {
    course: Arc<Course>,
    /// The generated round the hole is played in, with the wear as it stands. None on a
    /// constant day.
    round: Option<InRound>,
    record: HoleRecord,
    rules: HoleRules,
    clock_s: Real,
    attempt: usize,
    ball_lie: BallLie,
    last_lie: BallLie,
    rest_lie: BallLie,
    /// True for a hole begun here, false for one rebuilt from a record, whose swing setup is the
    /// record's own.
    begun_here: bool,
    /// How high the last stroke's ball sits in the lie it came to rest in. None when it did not
    /// come to rest on the ground, as when it was holed.
    played_sits_m: Option<Real>,
    original_lie: Option<BallLie>,
    trace_limit: usize,
    traces: VecDeque<Trace>,
    /// The Caddie level's yardage chart: the marks the caddie has read so far. Each row is a pure
    /// function of its club and setup, so the chart saves work and changes no plan.
    chart: Chart,
    /// The caddie's plan in hand, taken up as the golfer arrives.
    in_hand: Option<InHand>,
    /// What the caddie plans from.
    terms: PlanTerms,
    /// The club and setup the stock carry was last read for.
    stock: StockRead,
}

/// A generated round as a hole plays it: the plan and analysis it was generated on, and the
/// round's wear with the marks of the hole's strokes so far.
#[derive(Clone, Debug)]
pub struct InRound {
    plan: Arc<RoundPlan>,
    analysis: Arc<CourseAnalysis>,
    wear: Wear,
}

impl InRound {
    pub fn new(plan: Arc<RoundPlan>, analysis: Arc<CourseAnalysis>) -> Self {
        let wear = plan.round().wear.clone();
        Self {
            plan,
            analysis,
            wear,
        }
    }

    pub fn plan(&self) -> &RoundPlan {
        &self.plan
    }

    pub fn wear(&self) -> &Wear {
        &self.wear
    }

    /// Refuses a round other than the one `setup` names, or one that does not fit `course`.
    fn check(&self, setup: &HoleSetup, course: &Course) -> Result<(), Refusal> {
        let Some(terms) = &setup.round else {
            return Err(Refusal::Round(
                "the hole's setup names no generated round".into(),
            ));
        };
        if terms.request != self.plan.request()
            || terms.generator != self.plan.identity().generator_version
        {
            return Err(Refusal::Round(format!(
                "the hole's round is {} of generator {}, and its setup names {} of generator {}",
                self.plan.fingerprint(),
                self.plan.identity().generator_version,
                terms.request.fingerprint,
                terms.generator
            )));
        }
        let ground = CourseGround::new(course, 0.5, 0.3, 0.0);
        RoundDay::new(&self.plan, &ground, &self.analysis)
            .map(|_| ())
            .map_err(|error| {
                Refusal::Round(format!("the hole's round does not fit the course: {error}"))
            })?;
        if self.plan.tee_position(setup.hole, &setup.tee_id).is_none()
            || self.plan.pin(setup.hole).is_none()
        {
            return Err(Refusal::Round(format!(
                "the hole's round has no marker for tee {} or no pin on hole {}",
                setup.tee_id, setup.hole
            )));
        }
        Ok(())
    }
}

/// The club the reference's golfer holds before the first stroke.
pub(crate) const FIRST_CLUB: ClubId = ClubId::Iron7;
/// A picked point closer to the ball than this gives no line to plan along.
pub(crate) const MIN_AIM_POINT_M: Real = 0.5;

/// A plan taken up: the caddie's shot, the line it is played along, the point it is read to, and
/// the spot it was planned from.
#[derive(Clone, Debug)]
struct InHand {
    shot: ShotPlan,
    aim: Vec3,
    target: Vec3,
    spot: Vec3,
}

/// What the caddie plans from: the player's level, Stock by club and shot setups, which the
/// reference's `plan_to` reads from the profile. A hole played from its record alone plans at the
/// record's level with the built-in setups.
#[derive(Clone, Debug, PartialEq)]
struct PlanTerms {
    mode: Mode,
    stocks: BTreeMap<ClubId, Address>,
    shots: BTreeMap<ShotKind, Address>,
}

/// The club and setup the stock carry was last read for, and whether from a teed ball.
#[derive(Clone, Debug)]
struct StockRead {
    club: ClubId,
    address: Address,
    teed: bool,
}

fn same_point(a: Vec3, b: Vec3) -> bool {
    caddie::is_equal_approx(a.x, b.x)
        && caddie::is_equal_approx(a.y, b.y)
        && caddie::is_equal_approx(a.z, b.z)
}

impl Hole {
    pub fn start(course: Arc<Course>, setup: HoleSetup) -> Result<Self, Refusal> {
        Self::start_in(course, setup, None)
    }

    /// Starts a hole whose setup names a generated round in that round, or a constant hole when
    /// `round` is None.
    pub fn start_in(
        course: Arc<Course>,
        setup: HoleSetup,
        round: Option<InRound>,
    ) -> Result<Self, Refusal> {
        Self::from_header(
            course,
            HoleRecord::begin(setup, HoleRecord::agent_driver("library")),
            round,
        )
    }

    /// Reproduce each entry in order, refusing at the first difference.
    pub fn resume(course: Arc<Course>, bytes: &[u8]) -> Result<Self, Refusal> {
        Self::resume_in(course, bytes, None)
    }

    /// Reproduces a record whose setup names a generated round in that round.
    pub fn resume_in(
        course: Arc<Course>,
        bytes: &[u8],
        round: Option<InRound>,
    ) -> Result<Self, Refusal> {
        let mut record = HoleRecord::from_bytes(bytes)?;
        let entries = std::mem::take(&mut record.entries);
        let mut hole = Self::from_header(course, record, round)?;
        hole.begun_here = false;
        for entry in entries {
            hole.apply(entry, Commit::Replay)?;
        }
        Ok(hole)
    }

    fn from_header(
        course: Arc<Course>,
        record: HoleRecord,
        round: Option<InRound>,
    ) -> Result<Self, Refusal> {
        record.check_course(&course)?;
        match &round {
            Some(round) => round.check(&record.setup, &course)?,
            None if record.setup.round.is_some() => {
                return Err(Refusal::Round(
                    "the hole's setup names a generated round, and none was given".into(),
                ));
            }
            None => {}
        }
        let setup = &record.setup;
        let clock_s = setup.tee_time_s;
        if !clock_s.is_finite() {
            return Err(Error::Malformed {
                path: "setup.tee_time_s".into(),
                message: "expected a finite clock".into(),
            }
            .into());
        }
        let ball_lie = world_for(&course, setup, round.as_ref(), clock_s).settle(
            tee_position(&course, setup, round.as_ref()),
            setup.seed.derive("tee"),
            &mut NoProbe,
        );
        let mode = setup.settings.info_mode;
        let rules = transitions::start_hole(ball_lie.spot).rules;
        let mut hole = Self {
            course,
            round,
            record,
            rules,
            clock_s,
            attempt: 0,
            ball_lie,
            last_lie: ball_lie,
            rest_lie: ball_lie,
            begun_here: true,
            played_sits_m: None,
            original_lie: None,
            trace_limit: 0,
            traces: VecDeque::new(),
            chart: Chart::default(),
            in_hand: None,
            terms: PlanTerms {
                mode,
                stocks: BTreeMap::new(),
                shots: BTreeMap::new(),
            },
            stock: StockRead {
                club: FIRST_CLUB,
                address: Address::stock(FIRST_CLUB),
                teed: ball_lie.is_teed(),
            },
        };
        hole.arrive();
        Ok(hole)
    }

    /// The caddie's plan for the stroke at address: at Easy and Caddie, to the cup as the golfer
    /// arrives, or to the point last passed to [`Hole::plan_to`]. A stroke played again from the
    /// spot of the last one keeps the plan made there, though the golfer holds the club and setup
    /// he played. None away from address, and at Tour unless the ball is played again from a spot
    /// where a caddie level planned.
    pub fn plan(&self) -> Option<&ShotPlan> {
        self.plan_line().map(|(plan, _, _)| plan)
    }

    /// The plan whose club and setup the golfer holds, so that a swing on its mark plays it. The
    /// reference shows the caddie's shot only then. A stroke played again holds the club and
    /// setup it replays, which can differ from the plan kept there.
    pub fn held_plan(&self) -> Option<&ShotPlan> {
        let plan = self.plan()?;
        if !self.prompt().from_last_spot() {
            return Some(plan);
        }
        self.last_address()
            .filter(|facts| facts.club_id == plan.club && facts.address.same_as(&plan.address))
            .map(|_| plan)
    }

    /// The plan in hand, the line it is played along, and the point the golfer reads it to.
    pub(crate) fn plan_line(&self) -> Option<(&ShotPlan, Vec3, Vec3)> {
        (self.prompt().kind == PromptKind::Play)
            .then_some(self.in_hand.as_ref())
            .flatten()
            .map(|hand| (&hand.shot, hand.aim, hand.target))
    }

    /// Asks the caddie for the stroke that rests at `target`, along the line to it, and takes the
    /// plan up in place of the one in hand, as a player who points at the target does. The caddie
    /// does not choose a hack-out's ground then. Returns None away from address, at Tour, and for
    /// a point within `MIN_AIM_POINT_M` of the ball, and then keeps the plan in hand.
    pub fn plan_to(&mut self, target: Vec3) -> Option<&ShotPlan> {
        let to = Vec3::new(
            target.x - self.ball_lie.spot.x,
            0.0,
            target.z - self.ball_lie.spot.z,
        );
        if !target.is_finite() || !to.is_finite() || to.length() < MIN_AIM_POINT_M {
            return None;
        }
        let shot = self.caddie_plan(to.normalized(), target, false)?;
        self.take_up(shot, to.normalized(), target);
        self.plan()
    }

    /// Plans from now on with the level, Stock and shot setups of `profile`, which the reference's
    /// caddie reads at each plan. The plan in hand stays. Returns true when they changed.
    pub(crate) fn plan_from(&mut self, profile: &Profile) -> bool {
        let terms = PlanTerms {
            mode: profile.settings.info_mode,
            stocks: profile.stock.clone(),
            shots: profile.shots.clone(),
        };
        let changed = terms != self.terms;
        self.terms = terms;
        changed
    }

    /// Plans with `profile` as [`Hole::plan_from`] does, and when that changes what the caddie
    /// plans from, asks him again for the plan to the flag as the golfer arrives, as the
    /// reference asks at each address with the profile as it is then.
    pub(crate) fn arrive_with(&mut self, profile: &Profile) {
        if self.plan_from(profile) && !self.prompt().from_last_spot() {
            self.in_hand = None;
            self.arrive();
        }
    }

    /// Judges the hole's swings by `settings`, while it has no entry: a hole of a round begins
    /// behind its briefing, where the player may still change the level or the strike.
    pub(crate) fn settle_settings(&mut self, settings: PlaySettings) {
        if self.record.entries.is_empty() {
            self.record.setup.settings = settings;
        }
    }

    /// Gives up the plan in hand, as a player who changes the club, the setup or the aim before
    /// the caddie's plan comes back never takes it up.
    pub(crate) fn drop_plan(&mut self) {
        self.in_hand = None;
    }

    /// Readies the hole as the golfer arrives at address, as the reference's session does when it
    /// enters a prompt to play. A stroke played again holds the club and setup it replays, and
    /// keeps the plan in hand if the ball has not moved. Otherwise the golfer takes the putter on
    /// the green or the driver on a long hole's tee, and at Easy and Caddie takes up the caddie's
    /// plan to the cup along the first aim.
    fn arrive(&mut self) {
        if self.prompt().kind != PromptKind::Play {
            return;
        }
        let spot = self.ball_lie.spot;
        if self
            .in_hand
            .as_ref()
            .is_some_and(|hand| !same_point(hand.spot, spot))
        {
            self.in_hand = None;
        }
        if self.prompt().from_last_spot() {
            return;
        }
        let world = self.world_at(self.clock_s);
        let cup = world.cup_position().expect("checked cup");
        let handed = self.handed_club(cup);
        if handed != self.previous_club().unwrap_or(FIRST_CLUB) {
            self.read_stock(handed, Address::stock(handed));
        }
        let aim = self.first_aim(cup);
        if let Some(shot) = self.caddie_plan(aim, cup, true) {
            self.take_up(shot, aim, cup);
        }
    }

    /// Takes up `shot`, asked along `aim` to `target`. A hack-out or a lay-up is played along the
    /// line to the ground the caddie chose and read to that ground, as the reference's golfer
    /// turns and points there. A full swing is then turned off its line for the crosswind.
    fn take_up(&mut self, shot: ShotPlan, aim: Vec3, target: Vec3) {
        let spot = self.ball_lie.spot;
        let to = Vec3::new(shot.target.x - spot.x, 0.0, shot.target.z - spot.z);
        let (aim, target) = if !same_point(shot.target, target) && to.length() > 0.0 {
            (to.normalized(), shot.target)
        } else {
            (aim, target)
        };
        let aim = aim.rotated(Vec3::new(0.0, 1.0, 0.0), shot.aim_off_rad);
        self.read_stock(shot.club, shot.address.clone());
        self.in_hand = Some(InHand {
            shot,
            aim,
            target,
            spot,
        });
    }

    /// Reads the stock carry again for a club and setup the golfer did not hold, from the lie in
    /// play, as the reference keeps its stock carry until the club or the setup changes.
    pub(super) fn read_stock(&mut self, club: ClubId, address: Address) {
        if club != self.stock.club || !address.same_as(&self.stock.address) {
            self.stock = StockRead {
                club,
                address,
                teed: self.ball_lie.is_teed(),
            };
        }
    }

    /// Whether the stock carry of `club` and `address` is read from a teed ball.
    pub(crate) fn stock_teed(&self, club: ClubId, address: &Address) -> bool {
        if club == self.stock.club && address.same_as(&self.stock.address) {
            self.stock.teed
        } else {
            self.ball_lie.is_teed()
        }
    }

    fn caddie_plan(&mut self, aim: Vec3, target: Vec3, choose_way_out: bool) -> Option<ShotPlan> {
        // The caddie plans in the world the stroke is played in. The world borrows the course,
        // the setup and the round, so the chart can be borrowed mutably beside it.
        let (course, setup, round) = (
            Arc::clone(&self.course),
            self.record.setup.clone(),
            self.round.clone(),
        );
        let world = world_for(&course, &setup, round.as_ref(), self.clock_s);
        let ask = Ask {
            world: &world,
            lie: self.ball_lie,
            aim,
            target,
            stocks: self.terms.stocks.clone(),
            shots: self.terms.shots.clone(),
            choose_way_out,
        };
        match self.terms.mode {
            Mode::Tour => None,
            Mode::Easy => Some(plan::plan(&ask).0),
            Mode::Caddie => Some(plan::advise(&ask, &mut self.chart).0),
        }
    }

    pub fn act(&mut self, action: Action) -> Result<Step, prompt::ActionRefusal> {
        self.check_action_prompt(&action)?;
        let entry = self.resolve(action)?;
        Ok(self.apply(entry, Commit::Live)?)
    }

    /// Play `choice` as [`Hole::act`] does and return its result unchanged, but continue
    /// the hole from `rest`: the lie, the rules and the record's rest and lie take it in
    /// place of the simulated rest. The record keeps the seeded rests, so [`Hole::resume`]
    /// refuses it where a rest was moved.
    pub fn act_seeded(
        &mut self,
        choice: StrokeChoice,
        rest: Vec3,
    ) -> Result<Step, prompt::ActionRefusal> {
        let action = Action::Stroke(choice);
        self.check_action_prompt(&action)?;
        let entry = self.resolve(action)?;
        Ok(self.apply(entry, Commit::Seeded { rest })?)
    }

    /// Play a stroke recorded elsewhere, with its own execution and gust time, and continue the
    /// hole from `rest`. A check plays another implementation's recorded strokes this way, so a
    /// gust at the recording's impact time is the one the recording met. The hole's record still
    /// writes, but it does not resume: a replay swings the execution again and finds another
    /// impact time.
    #[doc(hidden)]
    pub fn act_recorded(&mut self, facts: StrokeFacts, rest: Vec3) -> Result<Step, Refusal> {
        let swing = match &facts.played {
            Played::Meter(execution) => StrokeEntry::swing_dict(Swing::Exact {
                power: execution.power,
                timing_fault: execution.timing_fault,
                strike_m: execution.strike_m,
            }),
            Played::Scheme(scheme) => swing_entry::to_dict(scheme),
        };
        let entry = Entry::Stroke(Box::new(StrokeEntry {
            facts,
            swing,
            address_usec: Some(0),
        }));
        self.apply(entry, Commit::Seeded { rest })
    }

    /// Drop at `spot` as [`Hole::act`] does, but continue the hole from `rest` when the dropped
    /// ball comes to rest, as [`Hole::act_seeded`] continues a stroke. The step's `dropped` keeps
    /// the simulated rest. The record keeps the seeded rest, so [`Hole::resume`] refuses it.
    pub fn drop_seeded(&mut self, spot: Vec3, rest: Vec3) -> Result<Step, prompt::ActionRefusal> {
        let action = Action::Drop(spot);
        self.check_action_prompt(&action)?;
        let entry = self.resolve(action)?;
        Ok(self.apply(entry, Commit::Seeded { rest })?)
    }

    /// Keeps the player's swing setup as the one the hole began with, on a hole begun here that
    /// has no entry yet. A hole rebuilt from a record keeps the record's own, or none.
    pub(crate) fn begin_with_swing_setup(&mut self, text: String) {
        if self.begun_here && self.record.entries.is_empty() {
            self.record.swing_setup = Some(text);
        }
    }

    pub fn record(&self) -> &HoleRecord {
        &self.record
    }

    pub fn rules(&self) -> &HoleRules {
        &self.rules
    }

    pub fn ball_lie(&self) -> Option<BallLie> {
        self.rules.ball().map(|_| self.ball_lie)
    }

    /// How high the last stroke's ball sits in the lie it came to rest in, as `BallLie::sits_m`
    /// gives it, for its playback. None before a stroke and when the ball did not come to rest on
    /// the ground, as when it was holed.
    pub fn played_sits_m(&self) -> Option<Real> {
        self.played_sits_m
    }

    pub fn clock_s(&self) -> Real {
        self.clock_s
    }

    pub fn with_traces(mut self, limit: usize) -> Self {
        self.trace_limit = limit;
        self.traces.drain(..self.traces.len().saturating_sub(limit));
        self
    }

    /// Retained stroke traces, oldest first.
    pub fn traces(&self) -> &VecDeque<Trace> {
        &self.traces
    }

    pub(crate) fn course(&self) -> &Course {
        &self.course
    }

    fn stroke_facts(&self) -> impl Iterator<Item = &StrokeFacts> {
        self.record
            .entries
            .iter()
            .rev()
            .filter_map(|entry| match entry {
                Entry::Stroke(stroke) => Some(&stroke.facts),
                Entry::Decision(_) => None,
            })
    }

    pub(crate) fn last_address(&self) -> Option<&StrokeFacts> {
        self.stroke_facts().next()
    }

    /// This hole as a golfer at `mode` stands at address, with that level's plan in hand.
    pub(crate) fn in_mode(&self, mode: Mode) -> Self {
        let mut hole = self.untraced();
        hole.record.setup.settings.info_mode = mode;
        if hole.terms.mode != mode {
            hole.terms.mode = mode;
            hole.arrive();
        }
        hole
    }

    fn untraced(&self) -> Self {
        Self {
            course: self.course.clone(),
            round: self.round.clone(),
            record: self.record.clone(),
            rules: self.rules.clone(),
            clock_s: self.clock_s,
            attempt: self.attempt,
            ball_lie: self.ball_lie,
            last_lie: self.last_lie,
            rest_lie: self.rest_lie,
            begun_here: self.begun_here,
            played_sits_m: self.played_sits_m,
            original_lie: self.original_lie,
            trace_limit: 0,
            traces: VecDeque::new(),
            chart: self.chart.clone(),
            in_hand: self.in_hand.clone(),
            terms: self.terms.clone(),
            stock: self.stock.clone(),
        }
    }

    pub(crate) fn last_stroke(&self) -> Option<(&StrokeFacts, StrokeResult)> {
        // The record keeps the resolved stroke and its rest. Rebuild its report
        // from the lie and clock the stroke originally read.
        let mut strokes = self.stroke_facts();
        let last = strokes.next()?;
        let clock_s = strokes
            .next()
            .map_or(self.record.setup.tee_time_s, |previous| previous.clock_s);
        let world = self.world_at(clock_s);
        let club = last.club_id;
        let lie = world.address_lie(self.last_lie, &last.address.footprint(club), last.aim);
        let seed = self
            .record
            .setup
            .seed
            .derive(&format!("attempt/{}", last.attempt));
        let input = StrokeInput {
            delivery: DeliveryInput {
                club,
                address: last.address.clone(),
                lie,
                attempt_seed: seed,
            },
            aim: last.aim,
            gust_time_s: last.gust_time_s,
            flagstick_in: last.flagstick_in,
        };
        Some((
            last,
            stroke::play(&input, &last.played, &world, &mut NoProbe),
        ))
    }

    pub(crate) fn world_at(&self, clock_s: Real) -> World<'_> {
        world_for(
            &self.course,
            &self.record.setup,
            self.round.as_ref(),
            clock_s,
        )
    }

    /// Where the ball is teed: the round's marker on the tee's pad, or the tee's own point on a
    /// constant day.
    pub(crate) fn tee_position(&self) -> Vec3 {
        tee_position(&self.course, &self.record.setup, self.round.as_ref())
    }

    /// The generated round the hole is played in, with its wear as it stands.
    pub fn round(&self) -> Option<&InRound> {
        self.round.as_ref()
    }

    /// The round with the marks of a stroke in its wear, or None on a constant day.
    pub(crate) fn marked(&self, marks: &[WearMark]) -> Option<InRound> {
        self.round.as_ref().map(|round| InRound {
            wear: round.wear.with_marks(marks, self.record.setup.hole),
            ..round.clone()
        })
    }

    /// The world at `clock_s` in `round`, which is this hole's round with other wear.
    pub(crate) fn world_in<'a>(&'a self, clock_s: Real, round: Option<&'a InRound>) -> World<'a> {
        world_for(&self.course, &self.record.setup, round, clock_s)
    }

    /// Adds the marks a committed stroke left to the round's wear.
    pub(crate) fn wear_marks(&mut self, marks: &[WearMark]) {
        if let Some(round) = self.marked(marks) {
            self.round = Some(round);
        }
    }
}

/// The world of `setup`'s hole at round clock `clock_s`: a moment of its generated round with the
/// wear as it stands, or its constant day. The setup and round were checked against the course.
fn world_for<'a>(
    course: &'a Course,
    setup: &HoleSetup,
    round: Option<&'a InRound>,
    clock_s: Real,
) -> World<'a> {
    let Some(round) = round else {
        return setup.world(course, clock_s).expect("checked course");
    };
    let ground = CourseGround::new(course, 0.5, 0.3, 0.0);
    let day = RoundDay::new(&round.plan, &ground, &round.analysis).expect("checked round");
    World::at(&day, setup.hole, clock_s, Some(round.wear.clone()))
}

fn tee_position(course: &Course, setup: &HoleSetup, round: Option<&InRound>) -> Vec3 {
    round
        .and_then(|round| round.plan.tee_position(setup.hole, &setup.tee_id))
        .unwrap_or_else(|| setup.tee(course).expect("checked tee").position)
}
