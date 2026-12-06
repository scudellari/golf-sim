//! Rolled Chord: the keyboard-only swing.
//!
//! Four keys under the left hand, the lanes hips, chest, arms and hands. Press hands, arms, chest,
//! hips in turn to wind the backswing, hold at the top as long as you like, then lift hips, chest,
//! arms, hands in order like a rolled chord. The hands' lift is the release, and the club meets the
//! ball 60 ms later. The gaps between the lifts set the delivery, and each gap's target follows the
//! player's own wind.
//!
//! The swing's length is the address's alone: the presses set the pace of the targets, never how
//! far back the club goes.
//!
//! The two-key style (option `two_key`) is the lanes body and hands. Its one gap carries the hips,
//! chest and arms gaps merged. The Learn pace (option `learn_pace`) follows a wind of up to 2 s.

pub mod judge;
pub mod reading;
pub mod tapes;

use golf_sim_base::{
    Real,
    num::{clampf, roundi},
    variant::{Dict, Variant},
};

use self::reading::{self as r, Reading};
use super::{
    Judged, PartialFrom, Placement, Scheme, Style,
    channels::Channels,
    checkpoint::Window,
    cue::{Cue, Step},
    forgiveness::{Forgiveness, Level},
    maxf,
    panel::{Lane, Panel, Target},
    stamp::{Input, Stamp},
    tape::Tape,
};

pub const ID: &str = "rolled_chord";
pub const TWO_KEY_ID: &str = "rolled_chord_two_key";
pub const JUDGE_VERSION: &str = "rolled_chord/3";
const GAP_LABELS: [&str; 3] = ["path", "low point, loft", "face"];
const TWO_KEY_LABEL: &str = "path, low point, loft, face";

/// The two styles' rows.
pub fn styles() -> Vec<Style> {
    let row = |id, name, help, options, teaching| Style {
        id,
        name,
        help,
        options,
        practice_swings: 0,
        partial_from: PartialFrom::Address,
        partial_clean: true,
        teaching,
        make: make_scheme,
        derived: derived_from,
    };
    vec![
        row(
            ID,
            "Rolled Chord",
            "Keys only: wind with four keys, then roll them off like a chord. The gaps between the lifts shape the shot.",
            Dict::default(),
            vec![
                (
                    judge::TAKEAWAY,
                    "Wind from the club: press the hands key first, then the arms, chest and hips.",
                ),
                (
                    judge::PATH_GAP,
                    "Lead the roll with the hips, and let the chest follow a beat later.",
                ),
                (
                    judge::LOW_GAP,
                    "Hold the arms a beat after the chest: that is the lag.",
                ),
                (
                    judge::FACE_GAP,
                    "Let go of the hands a beat after the arms, no sooner and no later.",
                ),
            ],
        ),
        row(
            TWO_KEY_ID,
            "Rolled Chord, two keys",
            "Keys only, with two keys: wind with the hands and then the body, lift the body and then the hands.",
            Dict::new(vec![("two_key".into(), Variant::Bool(true))]),
            vec![
                (
                    judge::TAKEAWAY,
                    "Wind from the club: press the hands key, then the body key well after it.",
                ),
                (
                    judge::GAP,
                    "Lift the body key first, then the hands key about three beats later.",
                ),
            ],
        ),
    ]
}

fn make_scheme(head: &Tape) -> Box<dyn Scheme> {
    Box::new(RolledChord::new(head))
}

fn derived_from(id: &str, options: &Dict) -> Vec<&'static str> {
    judge::derived_from(id, super::tape::option(options, "two_key"))
}

pub struct RolledChord {
    tape: Tape,
    forgiveness: Forgiveness,
    two_key: bool,
    heard: i64,
    press: [i64; r::SLOTS],
    lift: [i64; r::SLOTS],
    first_press: i64,
    first_lift: i64,
    impact: i64,
    hands_held: bool,
}

impl RolledChord {
    pub fn new(head: &Tape) -> Self {
        let tape = head.head();
        Self {
            forgiveness: Forgiveness::of(tape.forgiveness),
            two_key: tapes::is_two_key(&tape),
            heard: tape.start_usec,
            tape,
            press: [-1; r::SLOTS],
            lift: [-1; r::SLOTS],
            first_press: -1,
            first_lift: -1,
            impact: -1,
            hands_held: false,
        }
    }

    fn slots(&self) -> &'static [usize] {
        if self.two_key {
            &r::TWO_KEY
        } else {
            &r::FOUR_KEY
        }
    }

    fn wind_max(&self) -> Real {
        tapes::wind_max(&self.tape)
    }

    /// Each gap's target in ms for a wind of `wind_ms`, on this swing's club, slope, level and mode.
    fn target_gap(&self, wind_ms: Real) -> Real {
        let spec = &self.tape.spec;
        r::target_gap_ms(
            spec.pace_scale,
            spec.tilt_rad,
            self.forgiveness.tempo,
            self.two_key,
            wind_ms,
            self.wind_max(),
        )
    }

    /// The wind's length so far: from the first press to the latest.
    fn wind_ms_so_far(&self) -> Real {
        let last = self
            .slots()
            .iter()
            .fold(self.first_press, |last, &k| last.max(self.press[k]));
        (last - self.first_press) as Real / 1000.0
    }

    fn on_press(&mut self, slot: usize, usec: i64) {
        if self.first_lift >= 0 || self.press[slot] >= 0 {
            return;
        }
        self.press[slot] = usec;
        self.first_press = -1;
        for k in 0..r::SLOTS {
            if self.press[k] >= 0 && (self.first_press < 0 || self.press[k] < self.first_press) {
                self.first_press = self.press[k];
            }
        }
    }

    fn on_lift(&mut self, slot: usize, usec: i64) {
        if self.press[slot] < 0 || self.lift[slot] >= 0 {
            return;
        }
        if self.first_lift < 0 && self.pressed() == 1 {
            // One key pressed and let go: a waggle at address, not a swing.
            self.press[slot] = -1;
            self.first_press = -1;
            return;
        }
        self.lift[slot] = usec;
        if self.first_lift < 0 {
            self.first_lift = usec;
        }
        if slot == r::HANDS && self.impact < 0 {
            self.impact = usec + usec_of(r::IMPACT_DELAY_MS * self.forgiveness.tempo);
        }
    }

    fn pressed(&self) -> usize {
        self.press.iter().filter(|&&at| at >= 0).count()
    }

    /// The hands' deadline passes at its own instant, whatever frame notices it.
    fn settle(&mut self, usec: i64) {
        if self.impact < 0 && self.first_lift >= 0 {
            let deadline = self.first_lift
                + usec_of(
                    r::ROLL_TIMEOUT_MS * self.wind_max() / r::WIND_MAX_MS * self.forgiveness.tempo,
                );
            if usec > deadline {
                self.impact = deadline;
                self.hands_held = true;
            }
        }
    }

    /// The swing as measured once done, else None.
    pub fn reading(&self) -> Option<Reading> {
        if !self.is_done() {
            return None;
        }
        let f = &self.forgiveness;
        let slots = self.slots();
        let mut reading = Reading {
            two_key: self.two_key,
            impact_ms: self.ms(self.impact),
            hands_held: self.hands_held,
            slots,
            first_held: self.press[slots[0]] >= 0 && self.lift[slots[0]] < 0,
            delay_ms: r::IMPACT_DELAY_MS * f.tempo,
            ..Reading::default()
        };
        let last_press = slots
            .iter()
            .fold(self.first_press, |last, &k| last.max(self.press[k]));
        reading.wind_ms = (last_press - self.first_press) as Real / 1000.0;
        reading.lifts = [Real::NAN; r::SLOTS];
        for &k in slots {
            reading.lifts[k] = if self.press[k] < 0 {
                // A body key never pressed moves with the downswing's start; unpressed hands never
                // release.
                if k == r::HANDS {
                    reading.impact_ms
                } else {
                    self.ms(self.first_lift)
                }
            } else if self.lift[k] < 0 {
                reading.impact_ms
            } else {
                self.ms(self.lift[k])
            };
        }
        let spec = &self.tape.spec;
        let gap = self.target_gap(reading.wind_ms);
        reading.targets = if self.two_key {
            vec![3.0 * gap]
        } else {
            vec![gap, gap, gap]
        };
        reading.roll_target_ms = 3.0 * gap;
        reading.width = r::gap_width(gap, f.tolerance, f.level, self.two_key);
        reading.plateau_ms = reading.width * f.tolerance;
        reading.roll_width = r::roll_width_of(gap, self.two_key, f);
        reading.roll_plateau_ms = reading.roll_width * f.tolerance * reading.roll_target_ms;
        reading.order_ms = r::ORDER_WIDTH_MS * f.tolerance;
        let club = Forgiveness::of(Level::Club);
        let club_gap = r::target_gap_ms(
            spec.pace_scale,
            spec.tilt_rad,
            club.tempo,
            self.two_key,
            reading.wind_ms,
            self.wind_max(),
        );
        reading.club_plateau_ms =
            r::gap_width(club_gap, club.tolerance, club.level, self.two_key) * club.tolerance;
        reading.club_order_ms = r::ORDER_WIDTH_MS * club.tolerance;
        if self.two_key {
            reading.toe_ms = ms_between(self.press[r::BODY], self.press[r::HANDS]);
            if self.press[r::BODY] >= self.press[r::HANDS] && self.press[r::HANDS] >= 0 {
                reading.heel_ms = maxf(
                    0.0,
                    r::LEAD_MIN_MS - (self.press[r::BODY] - self.press[r::HANDS]) as Real / 1000.0,
                );
            }
        } else {
            reading.toe_ms = ms_between(
                self.earliest(&[r::HIPS, r::CHEST]),
                self.earliest(&[r::ARMS, r::HANDS]),
            );
            reading.heel_ms = ms_between(self.press[r::ARMS], self.press[r::HANDS]);
        }
        r::derive(&mut reading);
        Some(reading)
    }

    /// The reading with `placed` applied: each gap at its signed position, the takeaway at its own.
    fn placed_reading(&self, placed: &Placement<'_>) -> Option<Reading> {
        let reading = self.reading()?;
        if placed.is_empty() {
            return Some(reading);
        }
        let at = |id: &str| {
            placed
                .iter()
                .rev()
                .find(|(placed_id, _)| *placed_id == id)
                .map(|&(_, at)| at)
        };
        let gap_at: Vec<(usize, Real)> = judge::gap_ids(self.two_key)
            .iter()
            .enumerate()
            .filter_map(|(n, id)| at(id).map(|at| (n, at)))
            .collect();
        Some(r::placed(
            &reading,
            &gap_at,
            at(judge::TAKEAWAY).unwrap_or(Real::NAN),
        ))
    }

    fn judged_with(&self, placed: &Placement<'_>, without: &str) -> Option<Judged> {
        let reading = self.placed_reading(placed)?;
        Some(judge::judged(
            &reading,
            &self.forgiveness,
            r::inside_gain(&self.tape.spec.club_id),
            without,
        ))
    }

    fn earliest(&self, slots: &[usize]) -> i64 {
        slots.iter().fold(-1, |out, &k| {
            if self.press[k] >= 0 && (out < 0 || self.press[k] < out) {
                self.press[k]
            } else {
                out
            }
        })
    }

    /// An instant on the swing clock, in ms from the tape's start.
    fn ms(&self, usec: i64) -> Real {
        (usec - self.tape.start_usec) as Real / 1000.0
    }

    /// A time in ms from the tape's start, on the swing clock.
    fn at(&self, ms: Real) -> i64 {
        self.tape.start_usec + usec_of(ms)
    }

    #[allow(clippy::too_many_arguments)]
    fn window(
        &self,
        checkpoint_id: &'static str,
        slot: Option<usize>,
        edge_up: bool,
        from_usec: i64,
        to_usec: i64,
        at_usec: i64,
        label: &'static str,
        bound: bool,
    ) -> Window {
        Window {
            checkpoint_id,
            lane: slot.map_or(-1, |slot| tapes::lane_of(slot, self.two_key)),
            row: "",
            edge_up,
            from_usec,
            to_usec,
            at_usec,
            bound,
            label,
        }
    }
}

impl Scheme for RolledChord {
    fn tape(&self) -> &Tape {
        &self.tape
    }

    fn tape_mut(&mut self) -> &mut Tape {
        &mut self.tape
    }

    fn on_stamp(&mut self, stamp: Stamp) {
        self.settle(stamp.usec);
        let slots = self.slots();
        let edge = match stamp.input {
            Input::LaneDown(lane) => Some((lane, true)),
            Input::LaneUp(lane) => Some((lane, false)),
            _ => None,
        };
        let late = self.impact >= 0 && stamp.usec > self.impact;
        if let Some((lane, down)) = edge
            && let Some(&slot) = usize::try_from(lane).ok().and_then(|lane| slots.get(lane))
            && !late
        {
            if down {
                self.on_press(slot, stamp.usec);
            } else {
                self.on_lift(slot, stamp.usec);
            }
        }
        self.advance(stamp.usec);
    }

    fn advance(&mut self, usec: i64) {
        self.heard = self.heard.max(usec);
        self.settle(usec);
    }

    fn is_done(&self) -> bool {
        self.impact >= 0 && self.heard > self.impact
    }

    fn impact_usec(&self) -> i64 {
        self.impact
    }

    /// The top is the first lift, where the pose turns down.
    fn top_usec(&self) -> i64 {
        self.first_lift
    }

    fn judge_version(&self) -> &'static str {
        JUDGE_VERSION
    }

    fn lanes(&self) -> Vec<&'static str> {
        self.slots().iter().map(|&k| r::NAMES[k]).collect()
    }

    fn help(&self) -> String {
        if self.two_key {
            format!(
                "Press the hands key, then the body key, hold at the top, then lift the body key, and the hands key {} ms later (longer after a slow wind).",
                roundi(3.0 * self.target_gap(0.0))
            )
        } else {
            "Press hands, arms, chest, hips to wind, hold at the top, then lift hips, chest, arms, hands like a rolled chord, about 80 ms apart.".to_owned()
        }
    }

    fn judged(&self, placed: &Placement<'_>) -> Option<Judged> {
        self.judged_with(placed, "")
    }

    fn judged_without(&self, derived_id: &str) -> Option<Channels> {
        self.judged_with(&[], derived_id).map(|j| j.channels)
    }

    /// The lanes, each lit while held, with the window its lift should land in once the lift before
    /// it is in: its target after that lift, the band either side. The first lane leads and has none.
    fn panel_at(&self, usec: i64) -> Panel {
        let mut panel = Panel::default();
        if self.first_press < 0 || usec < self.first_press {
            panel.hint = self.help();
        } else if self.first_lift < 0 || usec < self.first_lift {
            panel.hint = if self.two_key {
                format!(
                    "Hold at the top as long as you like, then lift the body key, and the hands key {} ms later.",
                    roundi(3.0 * self.target_gap(self.wind_ms_so_far()))
                )
            } else {
                "Hold at the top as long as you like, then roll the keys off: hips, chest, arms, hands.".to_owned()
            };
        }
        let slots = self.slots();
        let gap = self.target_gap(self.wind_ms_so_far());
        let f = &self.forgiveness;
        let plateau = r::gap_width(gap, f.tolerance, f.level, self.two_key) * f.tolerance;
        let ids = judge::gap_ids(self.two_key);
        let seen = |at: i64| if at >= 0 && at <= usec { at } else { -1 };
        for (n, &k) in slots.iter().enumerate() {
            let down_usec = seen(self.press[k]);
            let up_usec = seen(self.lift[k]);
            let before = if n > 0 { self.lift[slots[n - 1]] } else { -1 };
            let target = (before >= 0 && before <= usec).then(|| {
                let at = before + usec_of(if self.two_key { 3.0 } else { 1.0 } * gap);
                Target {
                    from_usec: at - usec_of(plateau),
                    to_usec: at + usec_of(plateau),
                    at_usec: at,
                }
            });
            panel.lanes.push(Lane {
                label: r::NAMES[k].to_owned(),
                held: down_usec >= 0 && up_usec < 0,
                down_usec,
                up_usec,
                target,
                target_on_press: false,
                checkpoint_id: if n == 0 { judge::HANG } else { ids[n - 1] }.to_owned(),
            });
        }
        panel
    }

    fn cues(&self) -> bool {
        true
    }

    /// Once the wind is in, its presses as they came, then each lift in roll order, due its gap
    /// target after the lift before it. The count-in beats at the whole roll's target. The last
    /// press of the wind fixes the targets.
    fn cue_at(&self, usec: i64) -> Option<Cue> {
        let slots = self.slots();
        let mut last_press = -1;
        for &k in slots {
            if self.press[k] < 0 || self.press[k] > usec {
                return None;
            }
            last_press = last_press.max(self.press[k]);
        }
        let gap = self.target_gap(self.wind_ms_so_far());
        let ids = judge::gap_ids(self.two_key);
        let mut pressed: Vec<usize> = (0..slots.len()).collect();
        // The reference sorts these few presses with an insertion sort, which keeps ties in order.
        pressed.sort_by_key(|&n| self.press[slots[n]]);
        let wind = pressed
            .into_iter()
            .map(|n| Step {
                lane: n as i64,
                name: r::NAMES[slots[n]],
                edge_up: false,
                heard_usec: self.press[slots[n]],
                ..Step::default()
            })
            .collect();
        let steps = slots
            .iter()
            .enumerate()
            .map(|(n, &k)| Step {
                lane: n as i64,
                name: r::NAMES[k],
                checkpoint_id: if n > 0 { ids[n - 1] } else { "" },
                after_usec: if n > 0 {
                    usec_of(if self.two_key { 3.0 } else { 1.0 } * gap)
                } else {
                    0
                },
                heard_usec: if self.lift[k] >= 0 && self.lift[k] <= usec {
                    self.lift[k]
                } else {
                    -1
                },
                ..Step::default()
            })
            .collect();
        Some(Cue {
            known_usec: last_press,
            beat_usec: usec_of(3.0 * gap),
            wind,
            steps,
            rhythm: false,
        })
    }

    /// Each lift's window: its target after the lift before it, the band either side. The roll's
    /// row is the whole roll against three gaps' worth. A body that never led has no path window.
    fn windows(&self) -> Vec<Window> {
        let Some(reading) = self.reading() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let first = reading.slots[0];
        out.push(self.window(
            judge::HANG,
            Some(first),
            true,
            self.at(reading.start_ms),
            self.at(reading.lifts[r::HANDS]),
            -1,
            "leads",
            true,
        ));
        let order = usec_of(reading.order_ms);
        let top = self.first_lift;
        if self.two_key {
            if self.press[r::HANDS] >= 0 {
                out.push(self.window(
                    judge::TAKEAWAY,
                    Some(r::BODY),
                    false,
                    self.press[r::HANDS] + usec_of(r::LEAD_MIN_MS - reading.order_ms),
                    top,
                    -1,
                    "strike",
                    true,
                ));
            }
        } else {
            let club = self.earliest(&[r::ARMS, r::HANDS]);
            for k in [r::HIPS, r::CHEST] {
                if self.press[k] >= 0 && club >= 0 {
                    out.push(self.window(
                        judge::TAKEAWAY,
                        Some(k),
                        false,
                        club - order,
                        top,
                        -1,
                        "strike",
                        true,
                    ));
                }
            }
            if self.press[r::ARMS] >= 0 && self.press[r::HANDS] >= 0 {
                out.push(self.window(
                    judge::TAKEAWAY,
                    Some(r::ARMS),
                    false,
                    self.press[r::HANDS] - order,
                    top,
                    -1,
                    "strike",
                    true,
                ));
            }
        }
        let ids = judge::gap_ids(self.two_key);
        for n in 0..reading.gaps.len() {
            if judge::replaced(&reading, n) {
                continue;
            }
            let at = reading.lifts[reading.slots[n]] + reading.targets[n];
            out.push(self.window(
                ids[n],
                Some(reading.slots[n + 1]),
                true,
                self.at(at - reading.plateau_ms),
                self.at(at + reading.plateau_ms),
                self.at(at),
                if self.two_key {
                    TWO_KEY_LABEL
                } else {
                    GAP_LABELS[n]
                },
                false,
            ));
        }
        if !self.two_key {
            // The two-key mode's one gap is its roll, so the roll has a row only in four keys.
            let roll_at = reading.start_ms + reading.roll_target_ms;
            let mut roll = self.window(
                judge::ROLL,
                None,
                true,
                self.at(roll_at - reading.roll_plateau_ms),
                self.at(roll_at + reading.roll_plateau_ms),
                self.at(roll_at),
                "depth, speed",
                false,
            );
            roll.row = "roll";
            out.push(roll);
        }
        out
    }

    /// The ideal, then each named miss, all wound at the player's last wind (held between the
    /// bounds), or over 800 ms before a first swing of this scheme.
    fn demos(&self, last: Option<&Tape>) -> Vec<Tape> {
        let mut wind = tapes::EXAMPLE_WIND_MS;
        if let Some(last) = last
            && [ID, TWO_KEY_ID].contains(&last.scheme.as_str())
            && let Some(played) = replay_reading(last)
        {
            wind = clampf(played.wind_ms, r::WIND_MIN_MS, self.wind_max());
        }
        tapes::demos(&self.tape, wind)
    }

    fn examples(&self) -> Vec<Tape> {
        tapes::catalogue(&self.tape)
    }
}

/// The reading of a Rolled Chord tape replayed through a fresh scheme.
fn replay_reading(tape: &Tape) -> Option<Reading> {
    let mut scheme = RolledChord::new(tape);
    for &stamp in &tape.stamps {
        scheme.feed(stamp);
        scheme.advance(stamp.usec);
    }
    scheme.advance(tape.last_usec() + super::OVERRUN_USEC);
    scheme.reading()
}

/// How long `early` came before `late`, in ms, or 0 when it did not or either is missing.
fn ms_between(early: i64, late: i64) -> Real {
    if early < 0 || late < 0 {
        return 0.0;
    }
    maxf(0.0, (late - early) as Real / 1000.0)
}

pub(crate) fn usec_of(ms: Real) -> i64 {
    roundi(ms * 1000.0)
}
