//! Pass 13, the pins and tees: a pin for each green and a marker for each tee.
//!
//! A pin is one of the hole's authored cups. It is legal only if it holds at the fastest speed
//! its green reaches while the round clock runs. Among the legal cups the setup weighs the
//! difficulty, the round balances front, middle and back, and only a few pins are very hard. A
//! tee marker moves about its pad from day to day, within the tee's marker spot.

use std::collections::BTreeMap;

use golf_sim_base::{Real, Vec3};
use golf_sim_course::course::Hole;

use crate::{
    engine::{context::Context, engine::Pass, passes::wear},
    layers::{Calendar, Pin, Scope, Setup, Singles, TeeMarker},
};

pub const ID: &str = "pins_and_tees";
/// The weight of each pin zone difficulty (1 easy to 3 hard) under a setup. A difficulty that is
/// not listed weighs 0.1.
const EVERYDAY: [Real; 3] = [0.45, 0.40, 0.15];
const TOURNAMENT: [Real; 3] = [0.15, 0.40, 0.45];
const UNLISTED_WEIGHT: Real = 0.1;
const VERY_HARD: i64 = 3;
/// The most very hard pins in a round, as a share of its holes. A round has at least one.
const EVERYDAY_VERY_HARD_SHARE: Real = 1.0 / 6.0;
const TOURNAMENT_VERY_HARD_SHARE: Real = 1.0 / 3.0;
/// How strongly a depth already used loses weight.
const BALANCE: Real = 2.0;

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Round,
        reads: vec!["calendar".into(), "setup".into(), "green_speed".into()],
        writes: vec!["pins".into(), "tees".into()],
        run: Box::new(|ctx| write(ctx, true)),
        safe: Some(Box::new(|ctx| write(ctx, false))),
    }
}

/// `drawn` draws each pin and marker; the safe defaults take the easiest cup that holds on each
/// green and stand every marker at the middle of its pad.
fn write(ctx: &mut Context<'_, '_>, drawn: bool) {
    let (Some(setup), Some(calendar)) =
        (ctx.read::<Setup>("setup"), ctx.read::<Calendar>("calendar"))
    else {
        return;
    };
    let (weights, share) = if setup.id == "tournament" {
        (TOURNAMENT, TOURNAMENT_VERY_HARD_SHARE)
    } else {
        (EVERYDAY, EVERYDAY_VERY_HARD_SHARE)
    };
    let holes = &ctx.course.data().holes;
    let mut hard_left = ((holes.len() as Real * share).ceil() as i64).max(1);
    let mut used: BTreeMap<String, i64> = BTreeMap::new();
    let mut pins = Vec::new();
    let mut markers = Vec::new();
    for (index, hole) in holes.iter().enumerate() {
        let mut fastest: Real = 0.0;
        for hour in calendar.first_hour..=calendar.last_hour {
            if let Some(speeds) = ctx.read_at::<Singles>("green_speed", hour) {
                fastest = fastest.max(speeds.0.get(index).copied().unwrap_or(0.0));
            }
        }
        let draw = ctx.stream.next_float();
        let choice = Choice {
            weights,
            used: &used,
            hard_left,
        };
        if let Some(pin) = choice.pin(ctx, hole, fastest, drawn.then_some(draw)) {
            *used.entry(pin.depth.clone()).or_default() += 1;
            hard_left -= i64::from(pin.difficulty >= VERY_HARD);
            pins.push(pin);
        }
        for tee in &hole.tees {
            let along = ctx.stream.next_range(-1.0, 1.0);
            let across = ctx.stream.next_range(-1.0, 1.0);
            let position = if drawn {
                let spot = wear::marker_spot(tee, along, across);
                Vec3::new(spot.x, wear::height(ctx, spot), spot.z)
            } else {
                tee.position
            };
            markers.push(TeeMarker {
                hole: hole.number,
                tee_id: tee.id.clone(),
                position,
            });
        }
    }
    ctx.write("pins", &pins);
    ctx.write("tees", &markers);
}

/// What one hole's pin is chosen by: the setup's weights, the depths the round has used, and
/// how many very hard pins it may still have.
struct Choice<'a> {
    weights: [Real; 3],
    used: &'a BTreeMap<String, i64>,
    hard_left: i64,
}

impl Choice<'_> {
    fn weight(&self, difficulty: i64) -> Real {
        usize::try_from(difficulty - 1)
            .ok()
            .and_then(|k| self.weights.get(k).copied())
            .unwrap_or(UNLISTED_WEIGHT)
    }

    /// The pin of one hole. `draw` in [0, 1) picks among the legal cups by weight, and none takes
    /// the easiest. With no cup that holds it is the cup that holds at the fastest speed, which
    /// the validation then rejects. A hole with no cup has no pin.
    fn pin(
        &self,
        ctx: &Context<'_, '_>,
        hole: &Hole,
        fastest_m: Real,
        draw: Option<Real>,
    ) -> Option<Pin> {
        let green = ctx.analysis.green(hole.number);
        let mut holding: Vec<Pin> = Vec::new();
        let mut holds_longest: Option<Pin> = None;
        for zone in &hole.pin_zones {
            for cup in &zone.cups {
                let pin = Pin {
                    hole: hole.number,
                    zone_id: zone.id.clone(),
                    cup_id: cup.id.clone(),
                    position: cup.position,
                    depth: zone.position.clone(),
                    difficulty: zone.difficulty,
                    holding_speed_m: green
                        .and_then(|green| green.cup(&zone.id, &cup.id))
                        .map_or(0.0, |surface| surface.holding_speed_m),
                };
                if holds_longest
                    .as_ref()
                    .is_none_or(|longest| pin.holding_speed_m > longest.holding_speed_m)
                {
                    holds_longest = Some(pin.clone());
                }
                if pin.holding_speed_m >= fastest_m {
                    holding.push(pin);
                }
            }
        }
        if holding.is_empty() {
            return holds_longest;
        }
        // The cap on very hard pins gives way only when nothing else holds.
        let capped: Vec<&Pin> = holding
            .iter()
            .filter(|pin| pin.difficulty < VERY_HARD || self.hard_left > 0)
            .collect();
        let choices = if capped.is_empty() {
            holding.iter().collect()
        } else {
            capped
        };
        let Some(draw) = draw else {
            let mut easiest = choices[0];
            for pin in &choices {
                if pin.difficulty < easiest.difficulty {
                    easiest = pin;
                }
            }
            return Some(easiest.clone());
        };
        // Each depth (front, middle, back) gets the same weight before the round's balance,
        // however many zones and cups it has. Inside a depth the setup weighs the zones by
        // difficulty.
        let mut depth_weight: BTreeMap<&str, Real> = BTreeMap::new();
        for pin in &choices {
            *depth_weight.entry(&pin.depth).or_default() += self.weight(pin.difficulty);
        }
        let shares: Vec<Real> = choices
            .iter()
            .map(|pin| {
                let used = self.used.get(&pin.depth).copied().unwrap_or(0);
                self.weight(pin.difficulty)
                    / depth_weight[pin.depth.as_str()]
                    / (1.0 + BALANCE * used as Real)
            })
            .collect();
        let total: Real = shares.iter().sum();
        let mut left = draw * total;
        for (pin, share) in choices.iter().zip(&shares) {
            left -= share;
            if left < 0.0 {
                return Some((*pin).clone());
            }
        }
        choices.last().map(|pin| (*pin).clone())
    }
}
