//! The demo player at address, on the range only. It plays the style's demo tapes, the ideal and
//! each named miss, through a judge of their own on a clock of their own, and shows the ball's
//! flight and the card. The swing in hand, the attempt, the history and the record never hear of
//! it, so a demo is never a stroke.
//!
//! The demo clock runs from the start of the tape. Slow motion runs it `SLOW` times slower up to
//! the ball, then at real speed. The card shows `CARD_USEC` after the ball, and the tape plays
//! again `LOOP_USEC` after it. Every instant follows from the run's start, so the frames between
//! two stamps never change what the demo shows.

use golf_sim_base::Real;
use golf_sim_stroke::{played::Played, results::StrokeResult};
use golf_sim_swing::{
    scheme::{OVERRUN_USEC, panel::Panel, tape::Tape},
    session::SwingView,
};

use super::{
    command::{Command, Input},
    swing::LiveSwing,
    swing_styles::LiveScheme,
    watch::{PlaybackView, Watch},
};
use crate::observe::ShotReport;

const SLOW: Real = 4.0;
const CARD_USEC: i64 = 500_000;
const LOOP_USEC: i64 = 3_000_000;

/// The demo keys, in the order a command's index names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoKey {
    /// The ideal plays, or stops while it plays.
    Ideal,
    /// The next named miss.
    Next,
    /// Slow motion up to the ball, or real speed.
    Slow,
    Stop,
    /// The ideal, once.
    Once,
}

impl DemoKey {
    pub fn from_index(index: i64) -> Option<Self> {
        [Self::Ideal, Self::Next, Self::Slow, Self::Stop, Self::Once]
            .get(usize::try_from(index).ok()?)
            .copied()
    }
}

/// A demo tape's shot, flown on the address's world, and its card.
#[derive(Clone, Debug)]
pub(crate) struct Flight {
    pub result: StrokeResult,
    pub report: ShotReport,
}

/// The swing a demo plays: the meter, or a scheme. The swing the address would start makes the
/// tapes, and a fresh one judges each.
#[derive(Debug)]
pub(crate) enum DemoSwing {
    Meter(Box<LiveSwing>),
    Scheme(Box<LiveScheme>),
}

impl DemoSwing {
    fn demos(&self, last: Option<&Tape>) -> Vec<Tape> {
        match self {
            Self::Meter(meter) => meter.demos(),
            Self::Scheme(scheme) => scheme.demos(last),
        }
    }

    fn demo(&self, tape: &Tape) -> Self {
        match self {
            Self::Meter(meter) => Self::Meter(Box::new(meter.demo(tape))),
            Self::Scheme(scheme) => Self::Scheme(Box::new(scheme.demo(tape))),
        }
    }

    fn hear(&mut self, command: &Command) {
        match self {
            Self::Meter(meter) => meter.hear(command),
            Self::Scheme(scheme) => scheme.hear(command),
        }
    }

    fn advance(&mut self, now_usec: i64) {
        match self {
            Self::Meter(meter) => meter.advance(now_usec),
            Self::Scheme(scheme) => scheme.advance(now_usec),
        }
    }

    /// The impact, once the swing is judged.
    fn impact_usec(&self) -> Option<i64> {
        match self {
            Self::Meter(meter) => meter.impact_usec(),
            Self::Scheme(scheme) => scheme.done().then(|| scheme.impact_usec()),
        }
    }

    fn played(&self) -> Option<Played> {
        match self {
            Self::Meter(meter) => meter.played().map(Played::Meter),
            Self::Scheme(scheme) => scheme.played().map(|swing| Played::Scheme(Box::new(swing))),
        }
    }

    fn meter_at(&self, now_usec: i64) -> Option<SwingView> {
        match self {
            Self::Meter(meter) => Some(meter.view_at(now_usec)),
            Self::Scheme(_) => None,
        }
    }

    fn panel_at(&self, now_usec: i64) -> Option<Panel> {
        match self {
            Self::Meter(_) => None,
            Self::Scheme(scheme) => Some(scheme.panel_at(now_usec)),
        }
    }
}

/// A flight and its playback, timed from its ball at 0.
#[derive(Debug)]
struct Flown {
    watch: Watch,
    report: ShotReport,
}

#[derive(Debug)]
pub(crate) struct LiveDemo {
    /// The swing the address would start, which the tapes were made on.
    source: DemoSwing,
    tapes: Vec<Tape>,
    k: usize,
    slow: bool,
    once: bool,
    /// The session time the tape in hand began to play.
    run_usec: i64,
    /// The tape's judge, fed its stamps as the demo clock passes them, and the next stamp.
    judge: Option<DemoSwing>,
    next: usize,
    /// The tape's impact on its own clock, from the tape judged whole.
    impact_usec: i64,
    /// Each tape's shot by its index, once flown.
    flights: Vec<Option<Flown>>,
}

impl LiveDemo {
    /// A demo of `source`, the swing the address would start, on tape `k` from `now_usec`. `last`
    /// is the last swing that played, for an ideal at its pace. `fly` flies a judged tape's swing
    /// on the address's world and makes its card.
    pub fn new(
        source: DemoSwing,
        last: Option<&Tape>,
        now_usec: i64,
        k: usize,
        slow: bool,
        once: bool,
        fly: &mut impl FnMut(&Played) -> Flight,
    ) -> Self {
        let tapes = source.demos(last);
        let mut demo = Self {
            source,
            flights: tapes.iter().map(|_| None).collect(),
            k: k.min(tapes.len().saturating_sub(1)),
            tapes,
            slow,
            once,
            run_usec: now_usec,
            judge: None,
            next: 0,
            impact_usec: 0,
        };
        if !demo.tapes.is_empty() {
            demo.play(now_usec, fly);
        }
        demo
    }

    /// The tape in hand, by its index among the style's demos: 0 is the ideal.
    pub fn index(&self) -> usize {
        self.k
    }

    pub fn slow(&self) -> bool {
        self.slow
    }

    pub fn once(&self) -> bool {
        self.once
    }

    /// Answers a demo key. False when the demo stops, as the ideal key does while the ideal plays.
    pub fn ask(
        &mut self,
        key: DemoKey,
        now_usec: i64,
        fly: &mut impl FnMut(&Played) -> Flight,
    ) -> bool {
        match key {
            DemoKey::Ideal => {
                if self.k == 0 {
                    return false;
                }
                self.k = 0;
            }
            DemoKey::Next => {
                self.k = if self.tapes.len() < 2 {
                    0
                } else {
                    1 + self.k % (self.tapes.len() - 1)
                };
            }
            DemoKey::Slow => self.slow = !self.slow,
            DemoKey::Stop | DemoKey::Once => return false,
        }
        if !self.tapes.is_empty() {
            self.play(now_usec, fly);
        }
        true
    }

    /// True once a demo that plays once has played: its ball has flown and its card has shown
    /// for the loop's wait. A style with no demos is over at once.
    pub fn over(&self, now_usec: i64) -> bool {
        self.once && (self.tapes.is_empty() || now_usec >= self.ball_usec() + LOOP_USEC)
    }

    /// Moves the demo to `now_usec`: the stamps its clock has passed reach the judge, and the tape
    /// plays again once its loop is over.
    pub fn advance(&mut self, now_usec: i64, fly: &mut impl FnMut(&Played) -> Flight) {
        if self.tapes.is_empty() {
            return;
        }
        while !self.once && now_usec >= self.ball_usec() + LOOP_USEC {
            self.play(self.ball_usec() + LOOP_USEC, fly);
        }
        let at = self.tape_usec(now_usec);
        let stamps = &self.tapes[self.k].stamps;
        let Some(judge) = &mut self.judge else {
            return;
        };
        while let Some(stamp) = stamps.get(self.next).filter(|stamp| stamp.usec <= at) {
            judge.hear(&stamp_command(stamp));
            self.next += 1;
        }
        judge.advance(at);
    }

    /// The ball in flight from the demo's impact, at real speed, or None before the ball.
    pub fn playback_at(&self, now_usec: i64) -> Option<PlaybackView> {
        let flight = self.flight()?;
        let ball = self.ball_usec();
        (now_usec >= ball).then(|| flight.watch.view_at(now_usec - ball))
    }

    /// The meter of a meter demo, as its judge has it on the demo clock.
    pub fn meter_at(&self, now_usec: i64) -> Option<SwingView> {
        self.judge.as_ref()?.meter_at(self.tape_usec(now_usec))
    }

    /// A scheme demo's panel on the tape's clock. None for the meter's demos.
    pub fn panel_at(&self, now_usec: i64) -> Option<Panel> {
        self.judge.as_ref()?.panel_at(self.tape_usec(now_usec))
    }

    /// The demo's card, from `CARD_USEC` after the ball.
    pub fn report_at(&self, now_usec: i64) -> Option<&ShotReport> {
        let flight = self.flight()?;
        (now_usec >= self.ball_usec() + CARD_USEC).then_some(&flight.report)
    }

    /// One line for the HUD: which demo plays, at what speed.
    pub fn line(&self) -> String {
        let Some(tape) = self.tapes.get(self.k) else {
            return "This style has no demos yet".to_owned();
        };
        format!(
            "Demo {} of {}: {}, {}",
            self.k + 1,
            self.tapes.len(),
            tape.note,
            if self.slow {
                "4x slower up to the ball"
            } else {
                "real speed"
            }
        )
    }

    fn flight(&self) -> Option<&Flown> {
        self.flights.get(self.k)?.as_ref()
    }

    /// The session time of the ball: the tape's impact, stretched by slow motion up to it.
    fn ball_usec(&self) -> i64 {
        let tape = &self.tapes[self.k];
        self.run_usec + ((self.impact_usec - tape.start_usec) as Real * self.pace()).round() as i64
    }

    /// The demo clock at session time `now_usec`: from the tape's start, slowed up to the ball,
    /// then at real speed.
    fn tape_usec(&self, now_usec: i64) -> i64 {
        let tape = &self.tapes[self.k];
        let ball = self.ball_usec();
        if now_usec < ball {
            return tape.start_usec + ((now_usec - self.run_usec) as Real / self.pace()) as i64;
        }
        self.impact_usec + (now_usec - ball)
    }

    fn pace(&self) -> Real {
        if self.slow { SLOW } else { 1.0 }
    }

    /// The tape judged whole gives the impact and the flight, and a fresh judge plays the swing.
    fn play(&mut self, now_usec: i64, fly: &mut impl FnMut(&Played) -> Flight) {
        let tape = &self.tapes[self.k];
        let mut whole = self.source.demo(tape);
        for stamp in &tape.stamps {
            whole.hear(&stamp_command(stamp));
            whole.advance(stamp.usec);
        }
        whole.advance(tape.last_usec() + OVERRUN_USEC);
        self.impact_usec = whole.impact_usec().unwrap_or_else(|| tape.last_usec());
        if self.flights[self.k].is_none()
            && let Some(played) = whole.played()
        {
            let Flight { result, report } = fly(&played);
            self.flights[self.k] = Some(Flown {
                watch: Watch::new(result, 0, 1.0),
                report,
            });
        }
        self.judge = Some(self.source.demo(tape));
        self.next = 0;
        self.run_usec = now_usec;
    }
}

fn stamp_command(stamp: &golf_sim_swing::scheme::stamp::Stamp) -> Command {
    let (kind, code, raw) = stamp.parts();
    Command::new(stamp.usec, Input::SwingInput { kind, code, raw })
}
