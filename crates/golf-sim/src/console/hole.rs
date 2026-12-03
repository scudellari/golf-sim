//! The hole's screens: its numbers and card, and the prompt the player answers.

use std::f64::consts::TAU;

use golf_sim_base::{PromptKind, Real, Surface, Vec2, Vec3, fm, geometry};
use golf_sim_course::legal::StanceFootprint;
use golf_sim_physics::samplers::GroundSampler;
use golf_sim_rules::{
    relief::{self, AbnormalKind, ReliefArea},
    rulings::{ReliefOption, Status},
    transitions,
};

use super::{
    Console, Event, EventKind,
    command::{Command, Input},
    stroke_loop::Pause,
    view::{HolePrompt, HoleView, Phase, ReliefView},
};
use crate::{
    action::Action,
    hole::{RELIEF_BALL_RADIUS_M, prompt::ActionRefusal, relief_ground},
    observe,
};

/// A course baked without a teeing area counts this far round the tee's own point.
const TEE_REACH_M: f64 = 5.0;

impl Console {
    /// The hole's numbers in `phase`. The score and the card are those shown: during a watch,
    /// the rules before the watched stroke.
    pub(super) fn hole_view(&self, phase: Phase) -> HoleView {
        let hole = &self.hole;
        let setup = &hole.record().setup;
        let course = hole.course();
        let layout = course.hole(setup.hole).expect("checked hole");
        let tee = setup.tee(course).expect("checked tee");
        let rules = self.shown.as_ref().unwrap_or(hole.rules());
        let strokes = rules.strokes();
        let spot = self.strokes.address.situation.ball.spot;
        let decide = phase == Phase::Decide;
        let done = phase == Phase::HoleDone;
        let on_green = self.strokes.address.situation.ball.surface == Surface::Green
            && !decide
            && (!done || self.holed());
        let on_tee = !decide && !done && self.in_teeing_area(spot);
        let own = tee.position;
        HoleView {
            number: setup.hole,
            par: layout.par,
            length_yd: tee.length_yd,
            stroke: strokes + 1,
            strokes,
            penalties: rules.penalties(),
            provisional: rules
                .last()
                .is_some_and(|ruling| ruling.provisional.is_some()),
            pin: self.strokes.address.situation.target,
            on_green,
            on_tee,
            tee_offset: if on_tee {
                Vec3::new(
                    spot.x - own.x,
                    course.height_at(spot) - course.height_at(own),
                    spot.z - own.z,
                )
            } else {
                Vec3::ZERO
            },
            prompt: match phase {
                Phase::Decide if self.hole.prompt().kind == PromptKind::MaybeLost => {
                    HolePrompt::MaybeLost
                }
                Phase::Decide => HolePrompt::Relief,
                Phase::HoleDone => HolePrompt::HoleDone,
                _ => HolePrompt::None,
            },
            landing: None,
            selected_option: if decide { self.decide.selected } else { 0 },
            relief_menu: decide && self.decide.menu.is_some(),
            relief: self
                .relief_view()
                .filter(|_| decide && self.decide.menu.is_none()),
            relief_available: phase == Phase::Address
                && hole
                    .rules()
                    .last()
                    .is_some_and(|ruling| ruling.provisional.is_none()),
            card: observe::card(hole, rules),
        }
    }

    /// Whether the hole ended with the ball in the cup.
    pub(super) fn holed(&self) -> bool {
        self.hole
            .rules()
            .last()
            .is_some_and(|ruling| ruling.status == Status::Holed)
    }

    fn in_teeing_area(&self, spot: Vec3) -> bool {
        let setup = &self.hole.record().setup;
        let course = self.hole.course();
        let point = Vec2::new(spot.x, spot.z);
        let outline = relief_ground::tee_outline(setup, course);
        if !outline.is_empty() {
            return geometry::is_point_in_polygon(point, outline);
        }
        let at = setup.tee(course).expect("checked tee").position;
        let round: Vec<Vec2> = (0..12)
            .map(|k| {
                let angle = TAU * k as f64 / 12.0;
                Vec2::new(
                    at.x + fm::cos(angle) * TEE_REACH_M,
                    at.z + fm::sin(angle) * TEE_REACH_M,
                )
            })
            .collect();
        geometry::is_point_in_polygon(point, &round)
    }
}

/// A click this near an offered drop spot picks it, even outside the relief area.
const DROP_PICK_M: Real = 2.5;
const RELIEF_OUTLINE_POINTS: usize = 24;

/// A ruling the player answers: the option under the cursor, and for a drop the spots offered.
#[derive(Clone, Debug, Default)]
pub(super) struct Decide {
    pub selected: usize,
    pub drop_spots: Vec<Vec3>,
    /// Where the ball lay when the player took relief. The rules lift the ball while it waits
    /// for the drop, so it is kept from that moment.
    pub drop_from: Option<Vec3>,
    /// The relief menu the player opened at address, while it is open.
    pub menu: Option<ReliefMenu>,
}

/// The relief the player may take from where the ball lies, in the order the menu lists it, and
/// the stance it was offered for.
#[derive(Clone, Debug)]
pub(super) struct ReliefMenu {
    choices: Vec<ReliefOption>,
    footprint: Vec<Vec2>,
}

impl Console {
    /// Readies the cursor for the ruling the hole now asks about, with the drop spots its relief
    /// area offers.
    pub(super) fn enter_decide(&mut self) {
        let world = self.hole.world_at(self.hole.clock_s());
        let prompt = self.hole.prompt();
        self.decide.selected = 0;
        self.decide.menu = None;
        self.decide.drop_spots = match (
            prompt.kind,
            prompt.ruling.and_then(|ruling| ruling.relief.as_ref()),
        ) {
            (PromptKind::Drop, Some(area)) => {
                relief_ground::drop_spots(area, &world, self.hole.course())
            }
            _ => Vec::new(),
        };
    }

    /// How many options the ruling offers.
    fn options(&self) -> usize {
        if let Some(menu) = &self.decide.menu {
            return menu.choices.len();
        }
        let rules = self.hole.rules();
        match self.hole.prompt().kind {
            PromptKind::Choose => transitions::penalty_options(rules).len(),
            PromptKind::Drop => self.decide.drop_spots.len(),
            PromptKind::Place => 1,
            PromptKind::MaybeLost => 1 + usize::from(transitions::provisional_available(rules)),
            PromptKind::Play | PromptKind::Done => 0,
        }
    }

    /// Moves the cursor, picks a drop spot, or answers the ruling with the option under the
    /// cursor and goes on to what the hole asks next.
    pub(super) fn handle_decide(&mut self, command: Command) -> Result<Vec<Event>, ActionRefusal> {
        let now = command.time_usec;
        let prompt = self.hole.prompt();
        let kind = prompt.kind;
        let on_line = prompt
            .ruling
            .and_then(|ruling| ruling.relief.as_ref())
            .is_some_and(ReliefArea::on_line);
        match command.input {
            Input::AimStep { steps, big } => {
                let count = self.options() as i64;
                if count > 0 {
                    let step = if big && kind == PromptKind::Drop && on_line {
                        i64::from(steps) * 10
                    } else {
                        i64::from(steps)
                    };
                    self.decide.selected =
                        (self.decide.selected as i64 + step).rem_euclid(count) as usize;
                }
                return Ok(Vec::new());
            }
            Input::AimAt(point) => {
                self.pick_drop_spot(point);
                return Ok(Vec::new());
            }
            Input::Relief if self.decide.menu.is_some() => return Ok(self.close_relief(now)),
            Input::Skip | Input::GoForward => {}
            _ => return Ok(Vec::new()),
        }
        let rules = self.hole.rules();
        let selected = self.decide.selected;
        let relief = |option| Action::Relief {
            option,
            footprint: Vec::new(),
        };
        let action = if let Some(menu) = &self.decide.menu {
            match menu.choices.get(selected) {
                Some(ReliefOption::Cancel) | None => return Ok(self.close_relief(now)),
                Some(&option) => Action::Relief {
                    option,
                    footprint: menu.footprint.clone(),
                },
            }
        } else {
            match kind {
                PromptKind::Choose => match transitions::penalty_options(rules).get(selected) {
                    Some(&option) => relief(option),
                    None => return Ok(Vec::new()),
                },
                PromptKind::Drop => match self.decide.drop_spots.get(selected) {
                    Some(&spot) => Action::Drop(spot),
                    None => return Ok(Vec::new()),
                },
                PromptKind::Place => match rules.last().and_then(|ruling| ruling.place_at) {
                    Some(spot) => Action::Place(spot),
                    None => return Ok(Vec::new()),
                },
                PromptKind::MaybeLost if selected == 1 => relief(ReliefOption::Provisional),
                PromptKind::MaybeLost => Action::GoForward,
                PromptKind::Play | PromptKind::Done => return Ok(Vec::new()),
            }
        };
        if matches!(action, Action::Relief { .. }) {
            self.decide.drop_from = rules
                .ball()
                .filter(|ball| ball.is_finite())
                .or(rules.last().map(|ruling| ruling.rest));
        }
        // A decision the rules refuse, such as relief with no ground to drop on, is said to the
        // player and changes nothing.
        let dropping = matches!(action, Action::Drop(_));
        let seed = self
            .drop_rests
            .front()
            .copied()
            .flatten()
            .filter(|_| dropping);
        let step = match (&action, seed) {
            (&Action::Drop(spot), Some(rest)) => self.hole.drop_seeded(spot, rest),
            _ => self.hole.act(action),
        };
        let step = match step {
            Err(ActionRefusal::Rules(_)) => return Ok(vec![Event::new(EventKind::Message, now)]),
            step => step?,
        };
        if dropping {
            self.drop_rests.pop_front();
            self.seeded_drop = seed.zip(step.dropped);
        }
        self.decide.menu = None;
        self.shown = None;
        let mut events = self.begin(now, false);
        events.push(Event::new(EventKind::RecordChanged, now));
        Ok(events)
    }

    /// Opens the relief menu at address: the penalty area's options when the ball lies in one,
    /// and otherwise relief from abnormal ground, an embedded ball, and an unplayable ball, each
    /// as the rules allow it for the stance in hand.
    pub(super) fn open_relief(&mut self, now_usec: i64) -> Vec<Event> {
        let rules = self.hole.rules();
        let Some(here) = rules.ball() else {
            return Vec::new();
        };
        if rules
            .last()
            .is_none_or(|ruling| ruling.provisional.is_some())
        {
            return Vec::new();
        }
        let world = self.hole.world_at(self.hole.clock_s());
        let Some(legal) = world.legal() else {
            return Vec::new();
        };
        let state = &self.strokes.address;
        let aim = state.aim();
        let stance = state.setup.address.footprint(state.setup.club);
        let footprint: Vec<Vec2> = [stance.lead_foot_m, stance.trail_foot_m, stance.club_entry_m]
            .into_iter()
            .map(|offset| {
                let point = StanceFootprint::to_world(offset, Vec3::ZERO, aim);
                Vec2::new(point.x, point.z)
            })
            .collect();
        let in_penalty = legal.penalty_at(here, RELIEF_BALL_RADIUS_M).is_some();
        let choices = if in_penalty {
            let options = transitions::penalty_options(rules);
            if options.is_empty() {
                return Vec::new();
            }
            options
        } else {
            // The reference's order and its checks: each condition that interferes, relief
            // outside the bunker when one does there, an embedded ball, and the unplayable options.
            let mut area = self.hole.relief_area(ReliefOption::Cancel, &world);
            area.footprint = footprint.clone();
            let in_bunker = legal.bunker_at(here).is_some();
            let mut choices = vec![ReliefOption::Cancel];
            for condition in relief_ground::conditions(self.hole.course(), here, Default::default())
            {
                let option = match condition.kind {
                    AbnormalKind::TemporaryWater => ReliefOption::TemporaryWater,
                    AbnormalKind::GroundUnderRepair => ReliefOption::GroundUnderRepair,
                    AbnormalKind::ImmovableObstruction => ReliefOption::ImmovableObstruction,
                };
                if !choices.contains(&option)
                    && relief::relief_available(rules, legal, &area, &condition)
                {
                    choices.push(option);
                }
            }
            if in_bunker && choices.len() > 1 {
                choices.push(ReliefOption::BunkerAbnormalOutside);
            }
            if relief::embedded_available(rules, &area, legal) {
                choices.push(ReliefOption::Embedded);
            }
            choices.extend(relief::unplayable_options(rules, in_bunker, false));
            choices
        };
        self.decide.menu = Some(ReliefMenu { choices, footprint });
        self.decide.selected = 0;
        self.strokes.idle(Pause::Decide);
        vec![Event::phase(Phase::Decide, now_usec)]
    }

    /// Closes the relief menu, back to the address as the player left it.
    fn close_relief(&mut self, now_usec: i64) -> Vec<Event> {
        self.decide.menu = None;
        self.strokes.resume_address();
        vec![Event::phase(Phase::Address, now_usec)]
    }

    /// A click on the ground while the player chooses where to drop: it picks the offered spot
    /// nearest it, when the click is inside the relief area or near a spot.
    fn pick_drop_spot(&mut self, point: Vec2) {
        let prompt = self.hole.prompt();
        let Some(area) = prompt.ruling.and_then(|ruling| ruling.relief.as_ref()) else {
            return;
        };
        let spots = &self.decide.drop_spots;
        if prompt.kind != PromptKind::Drop
            || spots.is_empty()
            || !point.x.is_finite()
            || !point.y.is_finite()
        {
            return;
        }
        let distance = |spot: &Vec3| Vec2::new(spot.x, spot.z).distance_to(point);
        let mut nearest = 0;
        for (k, spot) in spots.iter().enumerate() {
            if distance(spot) < distance(&spots[nearest]) {
                nearest = k;
            }
        }
        let world = self.hole.world_at(self.hole.clock_s());
        let at = Vec3::new(
            point.x,
            world.ground().sample_ground(point.x, point.y).height_m,
            point.y,
        );
        let inside = world
            .legal()
            .is_some_and(|legal| area.accepts_first(at, legal));
        if inside || distance(&spots[nearest]) <= DROP_PICK_M {
            self.decide.selected = nearest;
        }
    }

    /// Where the ball lay when the player took relief, or the last stroke's rest when the rules
    /// gave it no spot.
    pub(super) fn drop_original(&self) -> Option<Vec3> {
        self.decide
            .drop_from
            .or(self.hole.rules().last().map(|ruling| ruling.rest))
    }

    /// The drop being placed, while the player chooses where.
    pub(super) fn relief_view(&self) -> Option<ReliefView> {
        let prompt = self.hole.prompt();
        let area = prompt.ruling.and_then(|ruling| ruling.relief.as_ref())?;
        let spots = &self.decide.drop_spots;
        if prompt.kind != PromptKind::Drop || spots.is_empty() {
            return None;
        }
        let on_line = area.on_line();
        let reach_m = if on_line {
            let last = spots[spots.len() - 1];
            Vec2::new(last.x, last.z).distance_to(Vec2::new(area.reference.x, area.reference.z))
        } else {
            area.reach_m()
        };
        Some(ReliefView {
            reference: area.reference,
            original: self.drop_original()?,
            hole: self.strokes.address.situation.target,
            on_line,
            reach_m,
            outline: area.outline(RELIEF_OUTLINE_POINTS),
            spots: spots.clone(),
            selected: self.decide.selected,
        })
    }
}
