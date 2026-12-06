//! The meter swing in hand: the stamped presses and steers a person makes, judged as they come.

use golf_sim_base::{Real, Seed, Vec2, num::roundi};
use golf_sim_stroke::{address::Forgiveness, delivery::DeliveryInput};
use golf_sim_swing::{
    execution::Execution,
    scheme::{
        panel::{Lane, Panel, Target},
        stamp::{Input as StampInput, Stamp},
        tape::Tape,
    },
    session::{SwingSession, SwingView},
    spec::{StrikeMode, SwingSpec},
};

use super::{
    command::{Command, Input},
    view::SwingListen,
};
use crate::records::hole::SwingPress;

/// The meter's style id, which its demo tapes carry.
const STYLE_ID: &str = "meter";
/// A meter tape's presses are key-down stamps of this lane, after the press that began the swing.
const PRESS_LANE: i64 = 0;
/// The early and late demos press the ring this many windows from its close.
const DEMO_MISS_WINDOWS: Real = 2.0;
/// The short demo presses the power this far short of the mark, on the meter's scale.
const DEMO_SHORT: Real = 0.1;

/// A meter swing from its first press. It keeps every input it heard, so the stroke's entry can
/// judge the meter again on replay.
#[derive(Debug)]
pub struct LiveSwing {
    spec: SwingSpec,
    reticle_seed: Seed,
    start_usec: i64,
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
            spec,
            reticle_seed,
            start_usec,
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

    /// The swing press, or a key-down stamp of a meter tape, which plays as one, and the steering
    /// of the reticle. Every other command leaves it alone.
    pub fn hear(&mut self, command: &Command) {
        match command.input {
            Input::SwingPress => self.press(command.time_usec),
            Input::SwingInput { kind, code, raw }
                if Stamp::from_parts(command.time_usec, kind, code, raw)
                    .is_some_and(|stamp| stamp.input == StampInput::LaneDown(PRESS_LANE)) =>
            {
                self.press(command.time_usec);
            }
            Input::Steer(delta_m) => self.steer(command.time_usec, delta_m),
            _ => {}
        }
    }

    fn press(&mut self, time_usec: i64) {
        self.session.press(time_usec);
        self.presses.push(SwingPress::Press(time_usec));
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

    /// The presses a player makes for the ideal swing (the power on the mark and the ring at its
    /// close), and for the named misses: the ring two windows early and two late, and the power
    /// short of the mark. Each is a tape of key-down stamps after the press that began the swing.
    pub fn demos(&self) -> Vec<Tape> {
        let mark = self.spec.target_power;
        vec![
            self.demo_tape("ideal swing", "", "", mark, 0.0),
            self.demo_tape(
                "early ring",
                "meter.ring",
                "early",
                mark,
                -DEMO_MISS_WINDOWS,
            ),
            self.demo_tape("late ring", "meter.ring", "late", mark, DEMO_MISS_WINDOWS),
            self.demo_tape(
                "short of the mark",
                "meter.power",
                "short",
                (mark - DEMO_SHORT).max(0.0),
                0.0,
            ),
        ]
    }

    /// A fresh meter for `tape`, one of this swing's demos. A demo swings with no reticle, so its
    /// strike follows from the setup and not from a drift no one steers.
    pub fn demo(&self, tape: &Tape) -> Self {
        let spec = SwingSpec {
            strike_mode: StrikeMode::None,
            ..self.spec
        };
        Self::start(
            spec,
            self.delivery.clone(),
            tape.start_usec,
            self.reticle_seed,
            self.forgiveness,
        )
    }

    /// The power pressed at `power` and the ring `windows` windows from its close, where the
    /// meter itself puts the close.
    fn demo_tape(
        &self,
        note: &str,
        checkpoint: &str,
        side: &str,
        power: Real,
        windows: Real,
    ) -> Tape {
        let mut tape = Tape::new(
            STYLE_ID,
            Default::default(),
            Default::default(),
            Default::default(),
            self.start_usec,
            Default::default(),
        );
        note.clone_into(&mut tape.note);
        checkpoint.clone_into(&mut tape.checkpoint_id);
        side.clone_into(&mut tape.side);
        let power_usec = self.start_usec + (power / self.spec.meter_rate_per_s * 1e6).ceil() as i64;
        let mut meter = SwingSession::new(self.spec, self.start_usec, Seed(0));
        meter.press(power_usec);
        let window_s = if windows > 0.0 {
            self.spec.window_late_s
        } else {
            self.spec.window_early_s
        };
        let ring_usec = meter.close_usec() + (windows * window_s * 1e6).round() as i64;
        for usec in [power_usec, ring_usec] {
            tape.stamps
                .push(Stamp::new(usec, StampInput::LaneDown(PRESS_LANE)));
        }
        tape
    }

    /// The instant the meter judged the strike, once it has.
    pub fn impact_usec(&self) -> Option<i64> {
        self.played().map(|execution| execution.impact_usec)
    }

    /// The meter at `now_usec`, with the club speed its fill would give.
    pub fn view_at(&self, now_usec: i64) -> SwingView {
        let mut view = self.session.view_at(now_usec);
        view.club_speed_mps = self.delivery.expected_speed_mps(view.meter);
        view
    }

    /// What the router sends while the meter is in hand: the press and the steer, and the mouse
    /// held for a steered reticle.
    pub fn listen(&self) -> SwingListen {
        SwingListen {
            capture: self.session.view_at(0).has_reticle,
            ..SwingListen::default()
        }
    }

    /// The finished swing's ring against its window, for the range's timeline: one lane, pressed
    /// at the impact, its target the ring's close. None before the swing is judged.
    pub fn shot_panel(&self) -> Option<Panel> {
        let execution = self.session.execution()?;
        let close = self.session.close_usec();
        let ring = Lane {
            label: "swing".to_owned(),
            target_on_press: true,
            down_usec: if execution.timed_out {
                -1
            } else {
                execution.impact_usec
            },
            target: Some(Target {
                from_usec: close - roundi(self.spec.window_early_s * 1e6),
                to_usec: close + roundi(self.spec.window_late_s * 1e6),
                at_usec: close,
            }),
            ..Lane::default()
        };
        Some(Panel {
            lanes: vec![ring],
            ..Panel::default()
        })
    }
}
