//! First aim, club advice and a nominal preview of a chosen address.

use golf_sim_base::{ClubId, Error, PromptKind, Real, Seed, Surface, Vec3};
use golf_sim_conditions::{lies::BallLie, world::World};
use golf_sim_stroke::{
    address::{Address, Setting},
    delivery::DeliveryInput,
    results::Preview,
    stroke::{self, StrokeInput},
};

use super::{Hole, prompt::ActionRefusal};
use crate::{
    action::{Aim, StrokeChoice},
    records::hole::Entry,
};

const REACH_M: Real = 230.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Advice {
    pub club: ClubId,
    /// Horizontal unit direction before any player adjustment or restored aim.
    pub first_aim: Vec3,
}

impl Hole {
    pub fn advice(&self) -> Option<Advice> {
        if self.prompt().kind != PromptKind::Play {
            return None;
        }
        let world = self.world_at(self.clock_s);
        let cup = world.cup_position().expect("checked cup");
        let club = self
            .plan()
            .filter(|_| !self.prompt().from_last_spot())
            .map_or_else(|| self.handed_club(cup), |plan| plan.club);
        Some(Advice {
            club,
            first_aim: self.first_aim(cup),
        })
    }

    /// The club in the golfer's hand at address before any plan: the last one, or the putter on
    /// the green and the driver on the tee of a long hole. A stroke played again keeps the last.
    pub(crate) fn handed_club(&self, cup: Vec3) -> ClubId {
        let ball = self.ball_lie;
        let previous = || self.previous_club().unwrap_or(super::FIRST_CLUB);
        if self.prompt().from_last_spot() {
            previous()
        } else if ball.surface == Surface::Green {
            ClubId::Putter
        } else if ball.is_teed() && flat(cup - ball.spot).length() > REACH_M {
            ClubId::Driver
        } else {
            previous()
        }
    }

    /// Preview the fitted address in mean air, using a nominal swing. An aim
    /// point sets the target height. With an aim direction the target is the cup.
    pub fn preview(&self, choice: &StrokeChoice) -> Result<Preview, ActionRefusal> {
        if !self.record.setup.settings.info_mode.has_caddie() {
            return Err(ActionRefusal::PreviewUnavailable);
        }
        let prompt = self.prompt().kind;
        if prompt != PromptKind::Play {
            return Err(ActionRefusal::Rules(golf_sim_base::Refusal::NotNow {
                prompt,
            }));
        }
        for setting in Setting::ALL {
            if !choice.address.value(setting).is_finite() {
                return Err(invalid(setting.key(), "expected a finite setting"));
            }
        }
        let ball = self.ball_lie;
        let world = self.world_at(self.clock_s);
        let (direction, target) = match choice.aim {
            Aim::At(point) => (point - ball.spot, Some(point)),
            Aim::Along(direction) => (direction, world.cup_position()),
        };
        let aim = flat(direction).normalized();
        if !direction.is_finite() || !aim.is_finite() || aim == Vec3::ZERO {
            return Err(invalid("aim", "expected a finite horizontal direction"));
        }
        let club = choice.club;
        let mut input = nominal_input(&world, ball, club, choice.address.clone().fit(club), aim);
        if let Some(flagstick_in) = choice.flagstick_in {
            input.flagstick_in = flagstick_in;
        }
        Ok(stroke::preview(&input, &world, target, None))
    }

    pub(crate) fn first_aim(&self, cup: Vec3) -> Vec3 {
        let ball = self.ball_lie;
        let tee = self.record.setup.tee(&self.course).expect("checked tee");
        let to_cup = flat(cup - ball.spot);
        let direction = if ball.is_teed() && (ball.spot - self.tee_position()).length() < 5.0 {
            flat(tee.aim)
        } else if to_cup.length() > REACH_M {
            play_line_aim(&tee.play_line, ball.spot).unwrap_or(to_cup)
        } else {
            to_cup
        };
        aim_direction(direction)
    }

    pub(super) fn previous_club(&self) -> Option<ClubId> {
        self.record
            .entries
            .iter()
            .rev()
            .find_map(|entry| match entry {
                Entry::Stroke(stroke) => Some(stroke.facts.club_id),
                Entry::Decision(_) => None,
            })
    }
}

fn flat(vector: Vec3) -> Vec3 {
    Vec3::new(vector.x, 0.0, vector.z)
}

fn aim_direction(direction: Vec3) -> Vec3 {
    if direction.length() > 1e-6 {
        direction.normalized()
    } else {
        Vec3::new(0.0, 0.0, -1.0)
    }
}

fn play_line_aim(line: &[Vec3], spot: Vec3) -> Option<Vec3> {
    let (mut index, _) = line.iter().enumerate().min_by(|(_, left), (_, right)| {
        flat(**left - spot)
            .length_squared()
            .total_cmp(&flat(**right - spot).length_squared())
    })?;
    let mut walked = 0.0;
    while index + 1 < line.len() && walked < REACH_M {
        walked += (line[index + 1] - line[index]).length();
        index += 1;
    }
    Some(flat(line[index] - spot))
}

fn nominal_input(
    world: &World<'_>,
    ball: BallLie,
    club: ClubId,
    address: Address,
    aim: Vec3,
) -> StrokeInput {
    let lie = world.address_lie(ball, &address.footprint(club), aim);
    StrokeInput::new(
        DeliveryInput {
            club,
            address,
            lie,
            attempt_seed: Seed(0),
        },
        aim,
    )
}

fn invalid(path: &str, message: &str) -> ActionRefusal {
    ActionRefusal::Invalid(
        Error::Malformed {
            path: path.into(),
            message: message.into(),
        }
        .into(),
    )
}
