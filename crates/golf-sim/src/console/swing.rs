//! The meter swing in hand: the stamped presses and steers a person makes, judged as they come.

use golf_sim_base::{Seed, Vec2};
use golf_sim_stroke::{address::Forgiveness, delivery::DeliveryInput};
use golf_sim_swing::{
    execution::Execution,
    session::{SwingSession, SwingView},
    spec::SwingSpec,
};

use super::command::{Command, Input};
use crate::records::hole::SwingPress;

/// A meter swing from its first press. It keeps every input it heard, so the stroke's entry can
/// judge the meter again on replay.
#[derive(Debug)]
pub struct LiveSwing {
    session: SwingSession,
    delivery: DeliveryInput,
    presses: Vec<SwingPress>,
    /// The forgiveness it is judged at, when it differs from the level's: the entry keeps it.
    forgiveness: Option<Forgiveness>,
}

impl LiveSwing {
    pub fn start(
        spec: SwingSpec,
        delivery: DeliveryInput,
        start_usec: i64,
        reticle_seed: Seed,
        forgiveness: Option<Forgiveness>,
    ) -> Self {
        Self {
            session: SwingSession::new(spec, start_usec, reticle_seed),
            delivery,
            presses: vec![SwingPress::Press(start_usec)],
            forgiveness,
        }
    }

    /// The forgiveness the swing is judged at, when it differs from the level's.
    pub fn forgiveness(&self) -> Option<Forgiveness> {
        self.forgiveness
    }

    /// The swing press and the steering of the reticle. Every other command leaves it alone.
    pub fn hear(&mut self, command: &Command) {
        match command.input {
            Input::SwingPress => {
                self.session.press(command.time_usec);
                self.presses.push(SwingPress::Press(command.time_usec));
            }
            Input::Steer(delta_m) => self.steer(command.time_usec, delta_m),
            _ => {}
        }
    }

    fn steer(&mut self, time_usec: i64, delta_m: Vec2) {
        self.session.steer(time_usec, delta_m);
        self.presses.push(SwingPress::Steer {
            usec: time_usec,
            delta_m,
        });
    }

    pub fn advance(&mut self, now_usec: i64) {
        self.session.advance(now_usec);
    }

    /// The judged swing once the ring has closed or the meter has timed out.
    pub fn played(&self) -> Option<Execution> {
        self.session
            .is_done()
            .then(|| self.session.execution())
            .flatten()
    }

    pub fn presses(&self) -> &[SwingPress] {
        &self.presses
    }

    /// The meter at `now_usec`, with the club speed its fill would give.
    pub fn view_at(&self, now_usec: i64) -> SwingView {
        let mut view = self.session.view_at(now_usec);
        view.club_speed_mps = self.delivery.expected_speed_mps(view.meter);
        view
    }
}
