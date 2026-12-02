//! The hole's screens: its numbers and card, and the prompt the player answers.

use std::f64::consts::TAU;

use golf_sim_base::{PromptKind, Surface, Vec2, Vec3, fm, geometry};
use golf_sim_rules::rulings::Status;

use super::{
    Console,
    view::{HolePrompt, HoleView, Phase},
};
use crate::{hole::relief_ground, observe};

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
        let spot = self.address.situation.ball.spot;
        let decide = phase == Phase::Decide;
        let done = phase == Phase::HoleDone;
        let on_green = self.address.situation.ball.surface == Surface::Green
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
            pin: self.address.situation.target,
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
