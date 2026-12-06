//! The stroke loop that the hole and the range share: Address, Swing, Watch. A mode owns one loop
//! and gives it the situation of each address. When a swing ends, the loop hands the mode its
//! stroke to play, or holds it for `take_stroke` when strokes are deferred, and waits; the mode
//! plays it and starts the watch. When the watch ends, the mode says what follows: another
//! address, or a phase of its own, while the loop idles.

use golf_sim_base::{ClubId, Real, Surface, Vec3, trace::NoProbe};
use golf_sim_conditions::world::World;
use golf_sim_stroke::played::Played as PlayedSwing;
use golf_sim_stroke::{
    address::{Address, Forgiveness, Preset},
    bag,
    results::{Preview, StrokeResult},
    stroke::{self, StrokeInput},
};
use golf_sim_swing::{
    scheme::{
        cue::{Cue, TimingReading},
        panel::Panel,
        tape::Tape,
    },
    session::SwingView,
};

use super::{
    Event, EventKind, NOT_STARTED,
    address::{AddressState, Change, Setup, Situation},
    command::{Command, Input},
    demo::{DemoKey, DemoSwing, Flight, LiveDemo},
    same_point,
    swing::LiveSwing,
    swing_styles::{LiveScheme, SwingSetup},
    view::{AddressView, Phase, SwingListen},
    watch::{PlaybackView, REST_HOLD_S, Watch},
};
use crate::{
    hole::PressedStroke,
    observe::{self, ShotReport},
    records::{
        hole::{StrokeEntry, StrokeFacts},
        swing_entry,
    },
    setup::{Mode, PlaySettings, Profile, SLOTS_PER_GROUP, Slot},
};

/// The world a mode plays its addresses in, as the loop reads it.
pub(crate) trait AddressWorld {
    /// The stroke input of the address's setup, with the lie at address sampled again.
    fn input(&self, address: &AddressState) -> StrokeInput;

    /// The settings a meter swing is judged by, for a player whose settings are `settings`: its
    /// strike mode, and its forgiveness when the session has no swing setup.
    fn meter_settings(&self, settings: PlaySettings) -> PlaySettings;

    /// Whether the mode coaches, and so tells everything at every level, as the range does.
    fn coaches(&self) -> bool;

    /// Reads the world at the clock of an address: its air, its ground and its cup.
    fn read<R>(&self, clock_s: Real, read: impl FnOnce(&World<'_>) -> R) -> R;
}

/// A mode of the stroke loop: the hole or the range. The mode carries each step of its loop
/// through, and adds its own previews to the loop's.
pub(crate) trait LoopMode {
    /// A preview job the mode hands out, its own and its loop's.
    type Job: Copy;
    type Error;

    fn strokes(&self) -> &StrokeLoop;

    /// The loop's next step at `now_usec`, in the mode's world.
    fn step(&mut self, now_usec: i64) -> Step;

    /// Carries a step through: plays the stroke handed out, or moves on from the watch. After a
    /// `Step::Watched` the mode must begin an address or idle the loop.
    fn after(&mut self, step: Step) -> Result<Vec<Event>, Self::Error>;

    fn jobs(&self) -> Vec<Self::Job>;

    fn take_back(&mut self, job: Self::Job);

    /// Every step that falls due by `now_usec`, each carried through before the next.
    fn steps(&mut self, now_usec: i64) -> Result<Vec<Event>, Self::Error> {
        let mut events = Vec::new();
        loop {
            match self.step(now_usec) {
                Step::Still => return Ok(events),
                step => events.extend(self.after(step)?),
            }
        }
    }

    /// Moves the mode to `now_usec`. Unless previews are deferred, each preview that falls due is
    /// taken back in the same call.
    fn advance_to(&mut self, now_usec: i64) -> Result<Vec<Event>, Self::Error> {
        let mut events = self.steps(now_usec)?;
        if !self.strokes().defers_previews {
            // A plan that comes back changes the club and the setup, and the preview they need
            // may already be due, so it runs in the same call.
            for round in 0..2 {
                for job in self.jobs() {
                    self.take_back(job);
                }
                if round == 0 {
                    events.extend(self.steps(now_usec)?);
                }
            }
        }
        Ok(events)
    }
}

/// A preview of the loop's own that has fallen due and waits for its physics: the preview of
/// the setup in hand, or the rangefinder's read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoopJob {
    Preview,
    Range,
}

/// A stroke whose swing has ended and that its mode has not played yet. It cannot be copied, so
/// the one handed back is the one that waits.
#[derive(Debug)]
pub struct StrokeJob {
    pub(crate) stroke: PressedStroke,
}

impl StrokeJob {
    pub fn impact_usec(&self) -> i64 {
        self.stroke.played.impact_usec()
    }
}

/// The listen key's rhythm starts this long after the key, and stays this long after its last
/// input.
const LISTEN_LEAD_USEC: i64 = 400_000;
const RHYTHM_TAIL_USEC: i64 = 800_000;

/// A phase a mode shows over the idle loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pause {
    Decide,
    HoleDone,
}

#[derive(Debug)]
enum Stage {
    Address,
    Swing(Live),
    /// The swing has ended and its stroke waits to be played.
    Commit(Live),
    /// The playback of the last stroke played, with the swing that played it. An exact stroke
    /// has none.
    Watch(Option<Live>),
    Idle(Pause),
}

/// The swing in hand: the meter, or a scheme the swing key stepped into.
#[derive(Debug)]
enum Live {
    Meter(Box<LiveSwing>),
    Scheme(Box<LiveScheme>),
}

/// What the loop leaves its mode to carry through.
#[derive(Debug)]
#[must_use]
pub(crate) enum Step {
    Still,
    /// A swing has ended and its stroke is to be played now.
    Play(Box<StrokeJob>),
    /// The watch ended at this stamp: the mode begins the next address or a phase of its own.
    Watched(i64),
    /// A practice swing changed its style's calibration at this stamp: the profile's swing setup
    /// holds it.
    Calibrated(i64),
    /// On the range, a swing of a style with a timing cue was judged, with this reading, and then
    /// the step it took.
    Timed(Box<TimingReading>, Box<Step>),
}

impl Step {
    /// `step`, after a swing judged with `reading`.
    fn timed(reading: Option<TimingReading>, step: Self) -> Self {
        match reading {
            Some(reading) => Self::Timed(Box::new(reading), Box::new(step)),
            None => step,
        }
    }
}

/// The stock carry of a club and setup. It reads nothing of the world, so it changes only with
/// them.
#[derive(Debug)]
struct StockCarry {
    club: ClubId,
    address: Address,
    carry_m: Option<Real>,
}

/// The last stroke played: its playback and its report.
#[derive(Debug)]
struct Played {
    watch: Watch,
    report: ShotReport,
}

#[derive(Debug)]
pub(crate) struct StrokeLoop {
    stage: Stage,
    pub address: AddressState,
    defers_previews: bool,
    defers_strokes: bool,
    /// The caddie's preview of the setup in hand: the last one handed back, and one that has
    /// fallen due and waits to be.
    pub preview: Option<Preview>,
    preview_due: Option<Preview>,
    preview_ready: bool,
    /// The preview to the rangefinder's point, handed back and waiting.
    pub range_preview: Option<Preview>,
    range_due: Option<Preview>,
    range_ready: bool,
    stroke: Option<StrokeJob>,
    played: Option<Played>,
    /// The club and setup the stock carry was last read for, and the carry.
    stock: Option<StockCarry>,
    /// How long a ball that is not holed rests on screen before the next address.
    hold_s: Real,
    /// The player's profile, which the loop changes as the player tunes Stock, edits presets
    /// and changes play settings. Its settings pace the playback and set the level the HUD tells
    /// at, and the range judges its swings by them.
    pub profile: Profile,
    /// Whether the mode coaches, as the range does: there the practice key stands, and every
    /// swing is a practice swing until it is pressed again. Read from the mode at each address.
    coaches: bool,
    /// True while every swing is a practice swing, on the range only.
    practising: bool,
    /// The demo player at address, on the range only, while it plays.
    demo: Option<LiveDemo>,
    /// The tape of the last scheme swing that played, for a demo's ideal at its pace.
    last_tape: Option<Tape>,
    /// The tape of the last scheme swing that finished, practice or not, for the listen key's
    /// rhythm at the player's pace. None after a meter swing.
    last_done: Option<Tape>,
    /// On the range, the rhythm the listen key plays at address, until it has played.
    rhythm: Option<Cue>,
}

impl StrokeLoop {
    /// A loop at a placeholder address, with `club` and the player's Stock for it in hand. The
    /// mode's first `begin` puts the first ball down.
    pub fn new(situation: Situation, club: ClubId, profile: Profile) -> Self {
        Self {
            stage: Stage::Address,
            address: AddressState::new(situation, Setup::stock(club, &profile), true),
            defers_previews: false,
            defers_strokes: false,
            preview: None,
            preview_due: None,
            preview_ready: false,
            range_preview: None,
            range_due: None,
            range_ready: false,
            stroke: None,
            played: None,
            stock: None,
            hold_s: REST_HOLD_S,
            profile,
            coaches: false,
            practising: false,
            demo: None,
            last_tape: None,
            last_done: None,
            rhythm: None,
        }
    }

    /// True while every swing is a practice swing: on the range, from the practice key until it
    /// is pressed again or the swing steps out.
    pub fn practising(&self) -> bool {
        self.practising
    }

    /// The level the HUD tells at: Easy in a mode that coaches, and the player's otherwise.
    pub fn level(&self, world: &impl AddressWorld) -> Mode {
        if world.coaches() {
            Mode::Easy
        } else {
            self.profile.settings.info_mode
        }
    }

    /// Takes up `club` with the player's Stock for it.
    pub fn select_club(&mut self, club: ClubId) {
        self.address.select_club(club, &self.profile);
    }

    /// Takes up the setup of an exact stroke at the address: `club` with its stock address,
    /// aimed along `direction`, so the view and the next address show the stroke being played.
    pub fn address_exact(
        &mut self,
        club: ClubId,
        direction: Vec3,
        now_usec: i64,
        world: &impl AddressWorld,
    ) {
        self.address.setup = Setup {
            club,
            address: Address::stock(club),
            slot: 0,
            shape: 0,
            height: 0,
        };
        self.address.aim_offset_rad = self.address.offset_toward(direction);
        self.refresh(now_usec, world);
    }

    pub fn defer_previews(&mut self, on: bool) {
        self.defers_previews = on;
    }

    pub fn defer_strokes(&mut self, on: bool) {
        self.defers_strokes = on;
    }

    /// Never less than the standard hold. A mode that never sets it keeps the standard hold.
    pub fn hold_rest(&mut self, seconds: Real) {
        self.hold_s = seconds.max(REST_HOLD_S);
    }

    pub fn phase(&self) -> Phase {
        match self.stage {
            Stage::Address => Phase::Address,
            Stage::Swing(_) | Stage::Commit(_) => Phase::Swing,
            Stage::Watch(_) => Phase::Watch,
            Stage::Idle(Pause::Decide) => Phase::Decide,
            Stage::Idle(Pause::HoleDone) => Phase::HoleDone,
        }
    }

    pub fn at_address(&self) -> bool {
        matches!(self.stage, Stage::Address)
    }

    fn start_address(&mut self, now_usec: i64) {
        if self.address.start_usec == NOT_STARTED {
            self.address.start_usec = now_usec;
        }
    }

    /// Starts an address in `situation` at `now_usec`, and says whether the ball or the target
    /// moved. The club and setup carry over; the aim and the rangefinder only while neither moved,
    /// and the preview only while neither moved in the same world.
    pub fn begin(
        &mut self,
        situation: Situation,
        now_usec: i64,
        first: bool,
        world: &impl AddressWorld,
    ) -> bool {
        let state = &mut self.address;
        let moved = first
            || !same_point(situation.ball.spot, state.situation.ball.spot)
            || situation.target != state.situation.target;
        let new_world = situation.clock_s != state.situation.clock_s
            || situation.revision != state.situation.revision;
        if moved {
            state.aim_offset_rad = 0.0;
            state.aim_point = None;
            state.before_plan = None;
            state.range = None;
            self.clear_range();
        }
        if moved || new_world {
            self.preview = None;
        }
        let state = &mut self.address;
        state.flagstick_in = situation.ball.surface != Surface::Green;
        state.situation = situation;
        state.start_usec = now_usec;
        self.stage = Stage::Address;
        self.stroke = None;
        self.refresh(now_usec, world);
        moved
    }

    /// Leaves the loop idle while its mode shows `pause`.
    pub fn idle(&mut self, pause: Pause) {
        self.stage = Stage::Idle(pause);
    }

    /// Back to the address as the player left it, from a phase its mode opened over it.
    pub fn resume_address(&mut self) {
        self.stage = Stage::Address;
    }

    /// Asks for a new preview once the change has rested, in place of any on its way. The stock
    /// carry follows the club and the setup at once.
    pub fn refresh(&mut self, now_usec: i64, world: &impl AddressWorld) {
        self.address.refresh(now_usec);
        self.preview_ready = false;
        self.preview_due = None;
        let setup = &self.address.setup;
        let stale = self
            .stock
            .as_ref()
            .is_none_or(|stock| stock.club != setup.club || !stock.address.same_as(&setup.address));
        if stale {
            let input = world.input(&self.address);
            let teed = self.address.situation.ball.is_teed();
            self.stock = Some(StockCarry {
                club: setup.club,
                address: setup.address.clone(),
                carry_m: observe::stock_carry_reading(input, teed).map(|carry| carry.exact_m),
            });
        }
        // A demo plays on the address as it now stands, as the reference's refresh renews it.
        self.renew_demo(now_usec, world);
    }

    /// The setup's carry in still standard air on level ground. None for a putt.
    pub(super) fn stock_carry_m(&self) -> Option<Real> {
        self.stock.as_ref().and_then(|stock| stock.carry_m)
    }

    /// The caddie's preview of the setup in hand to `target`, as it reads when its job falls
    /// due. None at a level that shows none.
    fn preview_to(&self, target: Vec3, world: &impl AddressWorld) -> Option<Preview> {
        self.level(world).has_caddie().then(|| {
            let input = world.input(&self.address);
            let stock = self.profile.stock_for(self.address.setup.club);
            world.read(self.address.situation.clock_s, |at_clock| {
                stroke::preview(&input, at_clock, Some(target), Some(&stock))
            })
        })
    }

    fn clear_range(&mut self) {
        self.range_ready = false;
        self.range_due = None;
        self.range_preview = None;
    }

    /// Applies one command at address. Only Easy reads the rangefinder through the physics. The
    /// swing key starts the swing. A change to the profile asks for a new preview, as a change of
    /// setup does. The mode adds its own answer to the change.
    pub fn hear_address(
        &mut self,
        command: &Command,
        world: &impl AddressWorld,
    ) -> (Change, Vec<Event>) {
        let now = command.time_usec;
        let mut events = Vec::new();
        self.coaches = world.coaches();
        let change = match &command.input {
            Input::PlaySetting { key, value } => {
                events.extend(self.change_setting(*key, *value, now));
                Change::Setup
            }
            // The meter plays no practice swing. The reference's HUD says so, and the console has
            // no HUD line for it, as for the listen key below.
            Input::Practice => {
                if self.start_scheme(now, world, true) {
                    self.demo = None;
                    self.rhythm = None;
                    self.practising = self.coaches;
                    events.push(Event::phase(Phase::Swing, now));
                }
                Change::None
            }
            Input::SwingDemo(index) => {
                self.ask_demo(*index, now, world);
                Change::None
            }
            // A style with no cue plays none. The reference's HUD says so, and the console has no
            // HUD line for it.
            Input::SwingListen => {
                if self.coaches {
                    let input = world.input(&self.address);
                    self.rhythm = self
                        .profile
                        .swing
                        .as_ref()
                        .and_then(|setup| LiveScheme::start(setup, &input.delivery, now))
                        .and_then(|live| {
                            live.rhythm(now + LISTEN_LEAD_USEC, self.last_done.as_ref())
                        });
                }
                Change::None
            }
            Input::PresetSave(_)
            | Input::PresetUpdate
            | Input::PresetDelete(_)
            | Input::PresetRename { .. }
            | Input::StarterPresets(_) => {
                if self.edit_presets(&command.input) {
                    events.push(Event::new(EventKind::ProfileChanged, now));
                }
                Change::Setup
            }
            input => {
                let easy = self.level(world) == Mode::Easy;
                self.address.handle(input, now, easy, &self.profile)
            }
        };
        match change {
            Change::None => {}
            Change::Range => self.clear_range(),
            Change::Setup | Change::AimedAt(_) => self.refresh(now, world),
            Change::Swing => {
                self.demo = None;
                self.rhythm = None;
                // While the practice key stands, the swing key steps into a practice swing too.
                // The meter takes none, and ends it.
                self.practising = self.practising && self.start_scheme(now, world, true);
                if !self.practising && !self.start_scheme(now, world, false) {
                    let live = self.start_meter(now, world);
                    self.stage = Stage::Swing(Live::Meter(Box::new(live)));
                }
                events.push(Event::phase(Phase::Swing, now));
            }
        }
        (change, events)
    }

    /// The swing in hand hears a command, or the player skips the rest of the flight or changes
    /// a play setting while it plays. A scheme steps out on Esc until something is pressed.
    pub fn hear(&mut self, command: &Command) -> (Step, Vec<Event>) {
        match (&mut self.stage, &command.input) {
            (Stage::Swing(Live::Scheme(live)), Input::StepOut) if live.stepped_in() => {
                self.stage = Stage::Address;
                self.practising = false;
                (
                    Step::Still,
                    vec![Event::phase(Phase::Address, command.time_usec)],
                )
            }
            // The practice key again ends the standing practice, and steps out of a swing that
            // has not begun.
            (Stage::Swing(Live::Scheme(live)), Input::Practice) if self.practising => {
                self.practising = false;
                if !live.stepped_in() {
                    return (Step::Still, Vec::new());
                }
                self.stage = Stage::Address;
                (
                    Step::Still,
                    vec![Event::phase(Phase::Address, command.time_usec)],
                )
            }
            (Stage::Swing(Live::Meter(live)), _) => {
                live.hear(command);
                (self.finish_swing(), Vec::new())
            }
            (Stage::Swing(Live::Scheme(live)), _) => {
                self.practising |= self.coaches && command.input == Input::Practice;
                live.hear(command);
                (self.finish_swing(), Vec::new())
            }
            (Stage::Watch(_), Input::Skip | Input::SwingPress) => {
                (Step::Watched(command.time_usec), Vec::new())
            }
            (Stage::Watch(_), &Input::PlaySetting { key, value }) => (
                Step::Still,
                self.change_setting(key, value, command.time_usec),
            ),
            _ => (Step::Still, Vec::new()),
        }
    }

    /// Takes the swing setup for the next swing. Text that does not read changes nothing, and a
    /// style this build does not list plays the meter.
    pub fn set_swing(&mut self, text: &str) {
        if let Some(setup) = SwingSetup::from_text(text) {
            self.profile.swing = Some(setup);
        }
    }

    /// Steps into the setup's scheme at address, as a practice swing when `practice`. False for
    /// the meter, which takes no practice swing, and for a putt unless the setup plays putts in the
    /// style.
    fn start_scheme(&mut self, now: i64, world: &impl AddressWorld, practice: bool) -> bool {
        let input = world.input(&self.address);
        let Some(mut live) = self
            .profile
            .swing
            .as_ref()
            .and_then(|setup| LiveScheme::start(setup, &input.delivery, now))
        else {
            return false;
        };
        if practice {
            live.hear(&Command::new(now, Input::Practice));
        }
        self.stage = Stage::Swing(Live::Scheme(Box::new(live)));
        true
    }

    /// The meter from its first press at `now`. It is judged at the swing setup's forgiveness, or
    /// with none at the player's level now, as the reference's is. The entry keeps it when it
    /// differs from the level the record judges by.
    fn start_meter(&self, now: i64, world: &impl AddressWorld) -> LiveSwing {
        let input = world.input(&self.address);
        let settings = world.meter_settings(self.profile.settings);
        let forgiveness = self
            .profile
            .swing
            .as_ref()
            .map_or(self.profile.settings.forgiveness(), |setup| {
                Forgiveness::from(setup.forgiveness)
            });
        let spec = stroke::meter_spec(&input, forgiveness, settings.strike_mode());
        let seed = stroke::reticle_seed(input.delivery.attempt_seed);
        let kept = (forgiveness != settings.forgiveness()).then_some(forgiveness);
        LiveSwing::start(spec, input.delivery, now, seed, kept)
    }

    /// The demo keys at address, on the range only: the ideal plays or stops, the next named miss,
    /// slow motion or real speed, the ideal once, or the demo stops.
    fn ask_demo(&mut self, index: i64, now: i64, world: &impl AddressWorld) {
        let Some(key) = DemoKey::from_index(index).filter(|_| self.coaches) else {
            return;
        };
        let mut fly = flier(&self.address, world);
        self.demo = match (key, self.demo.take()) {
            (DemoKey::Stop, _) => None,
            (DemoKey::Once, _) => Some(self.new_demo(now, world, 0, false, true, &mut fly)),
            (_, None) => Some(self.new_demo(
                now,
                world,
                usize::from(key == DemoKey::Next),
                key == DemoKey::Slow,
                false,
                &mut fly,
            )),
            (_, Some(mut demo)) => demo.ask(key, now, &mut fly).then_some(demo),
        };
    }

    /// A demo of the swing the address would start, on tape `k`, from `now`: the style's, or the
    /// meter's for the meter and for a putt the style does not play.
    fn new_demo(
        &self,
        now: i64,
        world: &impl AddressWorld,
        k: usize,
        slow: bool,
        once: bool,
        fly: &mut impl FnMut(&PlayedSwing) -> Flight,
    ) -> LiveDemo {
        let input = world.input(&self.address);
        let source = match self
            .profile
            .swing
            .as_ref()
            .and_then(|setup| LiveScheme::start(setup, &input.delivery, now))
        {
            Some(scheme) => DemoSwing::Scheme(Box::new(scheme)),
            None => DemoSwing::Meter(Box::new(self.start_meter(now, world))),
        };
        LiveDemo::new(source, self.last_tape.as_ref(), now, k, slow, once, fly)
    }

    /// The demo again on the address as it now stands, at the same tape and speed.
    fn renew_demo(&mut self, now: i64, world: &impl AddressWorld) {
        if let Some(demo) = self.demo.take() {
            let mut fly = flier(&self.address, world);
            self.demo =
                Some(self.new_demo(now, world, demo.index(), demo.slow(), demo.once(), &mut fly));
        }
    }

    /// The demo player, while it plays at address.
    pub(super) fn demo(&self) -> Option<&LiveDemo> {
        self.demo
            .as_ref()
            .filter(|_| matches!(self.stage, Stage::Address))
    }

    /// Changes one play setting of the profile, and says so when it changed.
    pub fn change_setting(&mut self, key: i64, value: Real, now_usec: i64) -> Vec<Event> {
        if self.profile.settings.apply_key(key, value) {
            vec![Event::new(EventKind::ProfileChanged, now_usec)]
        } else {
            Vec::new()
        }
    }

    /// Applies a preset command to the profile, and says whether the profile changed. A shot-type
    /// slot is stored and deleted as Stock is: deleting it puts the caddie's setup back.
    fn edit_presets(&mut self, input: &Input) -> bool {
        let setup = &mut self.address.setup;
        let profile = &mut self.profile;
        let club = setup.club;
        let group = bag::group(club);
        let slots = profile.slots_for(group);
        let slot_at = |index: i64| {
            usize::try_from(index - 1)
                .ok()
                .and_then(|index| slots.get(index).copied())
        };
        match input {
            Input::PresetSave(name) => {
                let name = name.trim();
                if let Some(kind) = Profile::shot_named(group, name) {
                    profile.shots.insert(kind, setup.address.clone());
                    setup.slot = Profile::slot_of(kind, group);
                    return true;
                }
                if slots.len() >= SLOTS_PER_GROUP {
                    return false;
                }
                let name = if name.is_empty() {
                    format!("{} {}", group.label(), slots.len() + 1)
                } else {
                    name.to_owned()
                };
                profile
                    .presets
                    .push(Preset::new(name, group, setup.address.clone()));
                setup.slot = slots.len() as i64 + 1;
            }
            Input::PresetUpdate => match slot_at(setup.slot) {
                _ if setup.slot == 0 => {
                    profile.stock.insert(club, setup.address.clone());
                }
                Some(Slot::Shot(kind)) => {
                    profile.shots.insert(kind, setup.address.clone());
                }
                Some(Slot::Preset(index)) => {
                    profile.presets[index].address = setup.address.clone();
                }
                None => return false,
            },
            &Input::PresetDelete(index) => match slot_at(index) {
                _ if index == 0 => return profile.stock.remove(&club).is_some(),
                Some(Slot::Shot(kind)) => return profile.shots.remove(&kind).is_some(),
                Some(Slot::Preset(at)) => {
                    profile.presets.remove(at);
                    if setup.slot == index {
                        setup.slot = 0;
                    } else if setup.slot > index {
                        setup.slot -= 1;
                    }
                }
                None => return false,
            },
            Input::PresetRename { slot, name } => {
                let name = name.trim();
                match slot_at(*slot) {
                    Some(Slot::Preset(index)) if !name.is_empty() => {
                        profile.presets[index].name = name.to_owned();
                    }
                    _ => return false,
                }
            }
            &Input::StarterPresets(load) => {
                if profile.starter_choice_made {
                    return false;
                }
                profile.starter_choice_made = true;
                if load {
                    profile.presets.extend(Preset::starters());
                }
            }
            _ => return false,
        }
        true
    }

    /// The next thing due by `now_usec` without a command: a preview that falls due, the meter's
    /// cap and timeout, or the end of the watch's hold.
    pub fn step(&mut self, now_usec: i64, world: &impl AddressWorld) -> Step {
        self.start_address(now_usec);
        match &mut self.stage {
            Stage::Address => {
                if let Some(range) = &mut self.address.range
                    && range.due_usec.is_some_and(|due| now_usec >= due)
                {
                    range.due_usec = None;
                    let point = range.point;
                    self.range_ready = true;
                    self.range_due = self.preview_to(Vec3::new(point.x, 0.0, point.y), world);
                }
                if self
                    .address
                    .preview_due_usec
                    .is_some_and(|due| now_usec >= due)
                {
                    self.address.preview_due_usec = None;
                    self.preview_ready = true;
                    self.preview_due = self.preview_to(self.preview_target(), world);
                }
                if let Some(mut demo) = self.demo.take() {
                    demo.advance(now_usec, &mut flier(&self.address, world));
                    self.demo = (!demo.over(now_usec)).then_some(demo);
                }
                if self
                    .rhythm
                    .as_ref()
                    .is_some_and(|rhythm| now_usec > rhythm.end_usec() + RHYTHM_TAIL_USEC)
                {
                    self.rhythm = None;
                }
                Step::Still
            }
            Stage::Swing(Live::Meter(live)) => {
                live.advance(now_usec);
                self.finish_swing()
            }
            Stage::Swing(Live::Scheme(live)) => {
                live.advance(now_usec);
                self.finish_swing()
            }
            Stage::Watch(_) => {
                let hold_end = self
                    .played
                    .as_ref()
                    .expect("a watch plays the last stroke")
                    .watch
                    .hold_end_usec(self.hold_s);
                if now_usec >= hold_end {
                    Step::Watched(hold_end)
                } else {
                    Step::Still
                }
            }
            Stage::Commit(_) | Stage::Idle(_) => Step::Still,
        }
    }

    /// Commits the swing in hand once the meter has judged it. Its stroke waits for
    /// `take_stroke` when strokes are deferred, and is handed out to play now otherwise.
    fn finish_swing(&mut self) -> Step {
        let mut timed = None;
        let (played, swing) = match &self.stage {
            Stage::Swing(Live::Meter(live)) => {
                let Some(execution) = live.played() else {
                    return Step::Still;
                };
                // The next demo's ideal and the listen key's rhythm follow the last swing, and a
                // meter swing has no pace a scheme reads.
                self.last_tape = None;
                self.last_done = None;
                (
                    PlayedSwing::Meter(execution),
                    StrokeEntry::pressed_swing(live.presses().iter().copied(), live.forgiveness()),
                )
            }
            Stage::Swing(Live::Scheme(live)) if live.done() => {
                self.last_done = live.judged_tape().cloned();
                timed = live.timing().filter(|_| self.coaches);
                let Some(scheme) = live.played() else {
                    return Step::timed(timed, self.practise());
                };
                let swing = swing_entry::to_dict(&scheme);
                self.last_tape = Some(scheme.tape.clone());
                (PlayedSwing::Scheme(Box::new(scheme)), swing)
            }
            _ => return Step::Still,
        };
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
                played,
                swing,
                address_usec: state.start_usec,
            },
        };
        if let Stage::Swing(live) = std::mem::replace(&mut self.stage, Stage::Address) {
            self.stage = Stage::Commit(live);
        }
        if self.defers_strokes {
            self.stroke = Some(job);
            return Step::timed(timed, Step::Still);
        }
        Step::timed(timed, Step::Play(Box::new(job)))
    }

    /// A practice swing played no shot: the next swing steps in at its impact, with the
    /// calibration it made, which the session keeps for the swing's style and hands back.
    fn practise(&mut self) -> Step {
        let Stage::Swing(Live::Scheme(live)) = &self.stage else {
            return Step::Still;
        };
        let impact = live.impact_usec();
        let calibrated = live.calibrated().map(|calibration| {
            let style = live.style_id().to_owned();
            if let Some(setup) = &mut self.profile.swing {
                *setup = setup.with_calibration_for(&style, calibration);
            }
        });
        let Stage::Swing(Live::Scheme(live)) = std::mem::replace(&mut self.stage, Stage::Address)
        else {
            unreachable!("the stage was a scheme's swing");
        };
        let mut next = live.again(impact);
        if self.practising {
            next.hear(&Command::new(impact, Input::Practice));
        }
        self.stage = Stage::Swing(Live::Scheme(Box::new(next)));
        if calibrated.is_some() {
            Step::Calibrated(impact)
        } else {
            Step::Still
        }
    }

    /// Whether a stroke's swing has ended and its stroke waits to be played.
    pub fn committed(&self) -> bool {
        matches!(self.stage, Stage::Commit(_))
    }

    pub fn pending_stroke(&self) -> Option<&StrokeJob> {
        self.stroke.as_ref()
    }

    pub fn take_stroke(&mut self) -> Option<StrokeJob> {
        self.stroke.take()
    }

    /// Starts the playback of the stroke its mode has just played, with its report. After the
    /// apex the flight plays at the profile's pace as it stands now. The swing must have been
    /// committed.
    pub fn watch(
        &mut self,
        result: StrokeResult,
        impact: i64,
        mut report: ShotReport,
    ) -> Vec<Event> {
        let Stage::Commit(swing) = std::mem::replace(&mut self.stage, Stage::Address) else {
            panic!("a mode watches only a committed stroke");
        };
        // The range's card reads the swing's timed gaps.
        if let Live::Scheme(live) = &swing
            && self.coaches
        {
            report.timing_text = live
                .timing()
                .map(|timing| timing.line())
                .unwrap_or_default();
        }
        self.start_watch(Some(swing), result, impact, report)
    }

    /// Starts the playback of an exact stroke its mode has just played from the address, with no
    /// meter. The loop must be at the address.
    pub fn watch_exact(
        &mut self,
        result: StrokeResult,
        impact: i64,
        report: ShotReport,
    ) -> Vec<Event> {
        assert!(
            matches!(self.stage, Stage::Address),
            "an exact stroke is played from the address"
        );
        self.start_watch(None, result, impact, report)
    }

    fn start_watch(
        &mut self,
        swing: Option<Live>,
        result: StrokeResult,
        impact: i64,
        report: ShotReport,
    ) -> Vec<Event> {
        self.stroke = None;
        self.played = Some(Played {
            watch: Watch::new(result, impact, self.profile.settings.pace),
            report: report.clone(),
        });
        self.stage = Stage::Watch(swing);
        vec![
            Event {
                report: Some(report),
                ..Event::new(EventKind::Impact, impact)
            },
            Event::phase(Phase::Watch, impact),
        ]
    }

    /// The last stroke played.
    pub fn last_result(&self) -> Option<&StrokeResult> {
        self.played.as_ref().map(|played| played.watch.result())
    }

    pub fn pending_previews(&self) -> impl Iterator<Item = LoopJob> {
        [
            (self.preview_ready, LoopJob::Preview),
            (self.range_ready, LoopJob::Range),
        ]
        .into_iter()
        .filter_map(|(ready, job)| ready.then_some(job))
    }

    pub fn finish_preview(&mut self, job: LoopJob) {
        match job {
            LoopJob::Preview => {
                if std::mem::take(&mut self.preview_ready) {
                    self.preview = self.preview_due.take();
                }
            }
            LoopJob::Range => {
                if std::mem::take(&mut self.range_ready) {
                    self.range_preview = self.range_due.take();
                }
            }
        }
    }

    /// What the caddie reads the air to: the point the player clicked, or the stroke's target.
    pub fn preview_target(&self) -> Vec3 {
        self.address
            .aim_point
            .map_or(self.address.situation.target, |point| {
                Vec3::new(point.x, 0.0, point.y)
            })
    }

    /// A style's panel: at address the style's lanes at rest, through the swing the scheme's, and
    /// on the range through the watch the finished swing's timing, the meter's too. A stroke
    /// committed draws no targets. None for the meter outside the watch, and at a pause.
    pub(super) fn swing_panel(&self, now_usec: i64, world: &impl AddressWorld) -> Option<Panel> {
        match &self.stage {
            Stage::Address => self.profile.swing.as_ref().and_then(|setup| {
                LiveScheme::address_panel(setup, &world.input(&self.address).delivery)
            }),
            Stage::Swing(Live::Scheme(live)) => Some(live.panel_at(now_usec)),
            Stage::Commit(Live::Scheme(live)) => Some(Panel {
                guide: false,
                ..live.panel_at(now_usec)
            }),
            Stage::Watch(Some(Live::Scheme(live))) if self.coaches => Some(live.panel_at(now_usec)),
            Stage::Watch(Some(Live::Meter(live))) if self.coaches => live.shot_panel(),
            _ => None,
        }
    }

    /// On the range, when the swing's timed inputs should happen, from the swing key until the
    /// watch of its stroke ends, and at address the listen key's rhythm. The meter has none.
    pub(super) fn swing_cue(&self, now_usec: i64) -> Option<Cue> {
        match &self.stage {
            Stage::Address => self.rhythm.clone(),
            Stage::Swing(Live::Scheme(live))
            | Stage::Commit(Live::Scheme(live))
            | Stage::Watch(Some(Live::Scheme(live)))
                if self.coaches =>
            {
                live.cue_at(now_usec)
            }
            _ => None,
        }
    }

    /// What the router sends while the swing is in hand, and nothing else at any other time.
    pub(super) fn swing_listen(&self) -> SwingListen {
        match &self.stage {
            Stage::Swing(Live::Meter(live)) => live.listen(),
            Stage::Swing(Live::Scheme(live)) => live.listen(),
            _ => SwingListen::default(),
        }
    }

    /// The meter, from the swing key until the watch of its stroke ends.
    pub(super) fn meter(&self, now_usec: i64) -> Option<SwingView> {
        match &self.stage {
            Stage::Swing(Live::Meter(live))
            | Stage::Commit(Live::Meter(live))
            | Stage::Watch(Some(Live::Meter(live))) => Some(live.view_at(now_usec)),
            _ => None,
        }
    }

    /// The stroke being watched, or with `held` the last stroke's last frame.
    pub(super) fn playback(&self, now_usec: i64, held: bool) -> Option<PlaybackView> {
        self.played
            .as_ref()
            .filter(|_| matches!(self.stage, Stage::Watch(_)) || held)
            .map(|played| played.watch.view_at(now_usec))
    }

    /// The last stroke's report, which the shot card shows until the next stroke.
    pub(super) fn report(&self) -> Option<&ShotReport> {
        self.played.as_ref().map(|played| &played.report)
    }

    /// The address panel, with the stance's slopes in `world`.
    pub(super) fn address_view(&self, world: &impl AddressWorld) -> AddressView {
        let address = &self.address;
        let setup = &address.setup;
        let lie = world.input(address).delivery.lie;
        AddressView {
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
            ball_sits_m: lie.ball.sits_m(setup.address.tee_height_m),
        }
    }
}

/// Flies a demo's swing from the address on its world, and makes its card. Nothing of the
/// loop changes: a demo is never a stroke.
fn flier<'a>(
    address: &'a AddressState,
    world: &'a impl AddressWorld,
) -> impl FnMut(&PlayedSwing) -> Flight + 'a {
    move |played: &PlayedSwing| {
        let input = world.input(address);
        let played = played.clone();
        let result = world.read(address.situation.clock_s, |at_clock| {
            stroke::play(&input, &played, at_clock, &mut NoProbe)
        });
        let setup = &address.setup;
        let facts = StrokeFacts {
            attempt: 0,
            club_id: setup.club,
            address: setup.address.clone(),
            slot: setup.slot,
            shape: i64::from(setup.shape),
            height: i64::from(setup.height),
            aim: address.aim(),
            flagstick_in: address.flagstick_in,
            played,
            gust_time_s: 0.0,
            clock_s: address.situation.clock_s,
            rest: input.delivery.lie.ball.spot,
            lie: input.delivery.lie.ball,
        };
        let mut report = observe::shot_report(&facts, &result, address.situation.target);
        observe::name_miss(&mut report, &facts.played, world.coaches(), false);
        Flight { result, report }
    }
}
