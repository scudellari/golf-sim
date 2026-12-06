//! The swing styles' shared contract. Make a scheme per swing from a tape head, then:
//!
//! - `feed(stamp)` every stamp, in stamp order;
//! - `advance(usec)` once the clock has reached `usec` and no stamp before it is still to come;
//! - `is_done()` once the clock is past impact;
//! - `result(placed)` for what the stroke plays, with the tape and the checkpoints.
//!
//! Everything judged depends only on the tape. Feeds and advances may come in any frame batching,
//! and replays at 30, 60 and 144 Hz and stamp by stamp agree to the bit.
//!
//! Judging is two steps, so placing is the same code path as judging: read the stamps into one
//! measured value per direct checkpoint, then judge those values. A placement maps direct
//! checkpoint ids to signed positions, and every derived value is recomputed from them.

pub mod channels;
pub mod checkpoint;
pub mod cue;
pub mod forgiveness;
pub mod panel;
pub mod rolled_chord;
pub mod stamp;
pub mod tape;
pub mod weighted_club;

use golf_sim_base::{Real, variant::Dict};

use self::{
    channels::Channels,
    checkpoint::{Checkpoint, Window},
    stamp::Stamp,
    tape::{Calibration, Tape},
};

/// A replay advances this long past the last stamp for a scheme to finish.
pub const OVERRUN_USEC: i64 = 5_000_000;

/// Direct checkpoint ids and the signed positions to place them at, in the caller's order.
pub type Placement<'a> = [(&'a str, Real)];

/// One judgment: the channels and every checkpoint in judging order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Judged {
    pub channels: Channels,
    pub checkpoints: Vec<Checkpoint>,
}

pub trait Scheme {
    /// The head the scheme was made from, and every stamp it has been fed since.
    fn tape(&self) -> &Tape;
    fn tape_mut(&mut self) -> &mut Tape;
    /// Reads a stamp the tape has just recorded.
    fn on_stamp(&mut self, stamp: Stamp);
    /// Records the stamp on the tape, then hands it to the scheme.
    fn feed(&mut self, stamp: Stamp) {
        self.tape_mut().stamps.push(stamp);
        self.on_stamp(stamp);
    }
    fn advance(&mut self, usec: i64);
    fn is_done(&self) -> bool;
    /// The instant the club meets the ball. Valid once done.
    fn impact_usec(&self) -> i64;
    /// The top of the backswing once known, else -1.
    fn top_usec(&self) -> i64;
    fn judge_version(&self) -> &'static str;
    /// The scheme's lanes by name, in the order bindings map controls to lanes.
    fn lanes(&self) -> Vec<&'static str>;
    /// The mouse buttons the scheme reads itself.
    fn reads_buttons(&self) -> Vec<i64> {
        Vec::new()
    }
    fn wants_pointer(&self) -> bool {
        false
    }
    fn help(&self) -> String;
    /// The swing judged with `placed` applied, which holds only direct ids at finite positions.
    /// None before the swing is done, and for a practice swing.
    fn judged(&self, placed: &Placement<'_>) -> Option<Judged>;
    /// The channels with the derived checkpoint's own effect removed. The default is the swing as
    /// judged, for a scheme whose derived checkpoints have no effect of their own.
    fn judged_without(&self, _derived_id: &str) -> Option<Channels> {
        self.judged(&[]).map(|judged| judged.channels)
    }
    /// What the scheme shows at `usec` on the swing clock: its lanes, hint and pendulum. The
    /// default is an empty panel, so a host's own scheme written before panels shows none.
    fn panel_at(&self, _usec: i64) -> panel::Panel {
        panel::Panel::default()
    }
    /// When the swing's timed inputs should happen, as the scheme knows them at `usec`, for a
    /// timing aid. None while the scheme cannot say, and for a scheme with no cue. It reads the
    /// swing and changes nothing that judges it.
    fn cue_at(&self, _usec: i64) -> Option<cue::Cue> {
        None
    }
    /// True for a scheme whose `cue_at` can say when its timed inputs are due.
    fn cues(&self) -> bool {
        false
    }
    /// Once done, where the judge wanted each input.
    fn windows(&self) -> Vec<Window>;
    /// The ideal swing first, then each named miss, on this scheme's head. `last` is the player's
    /// last swing, for an ideal at their pace.
    fn demos(&self, last: Option<&Tape>) -> Vec<Tape>;
    /// Scripted tapes for the shared checks.
    fn examples(&self) -> Vec<Tape> {
        Vec::new()
    }
    /// The calibration after this swing: a practice swing returns a new one.
    fn calibrated(&self) -> Calibration {
        self.tape().calibration.clone()
    }
    /// Not empty when the swing just finished was a practice swing.
    fn practice_note(&self) -> String {
        String::new()
    }

    /// Every checkpoint the swing was judged on, with `placed` applied.
    fn checkpoints(&self, placed: &Placement<'_>) -> Result<Vec<Checkpoint>, String> {
        refuse(self.refusal(placed))?;
        Ok(self
            .judged(placed)
            .map(|j| j.checkpoints)
            .unwrap_or_default())
    }

    fn judge(&self, placed: &Placement<'_>) -> Result<Channels, String> {
        refuse(self.refusal(placed))?;
        self.judged(placed)
            .map(|j| j.channels)
            .ok_or_else(|| "the swing is not done".to_owned())
    }

    /// The channels with the derived checkpoint `derived_id`'s own effect removed and every direct
    /// one as measured: what a breakdown prices a derived checkpoint by.
    fn judge_without(&self, derived_id: &str) -> Result<Channels, String> {
        refuse(self.refusal_without(derived_id))?;
        self.judged_without(derived_id)
            .ok_or_else(|| "the swing is not done".to_owned())
    }

    /// Why `judge_without` refuses `derived_id`, or empty when it accepts it.
    fn refusal_without(&self, derived_id: &str) -> String {
        let points = self.judged(&[]).map(|j| j.checkpoints).unwrap_or_default();
        match points.iter().find(|cp| cp.id == derived_id) {
            Some(cp) if cp.is_direct() => {
                format!("{derived_id} is direct: place it with judge() instead.")
            }
            Some(_) => String::new(),
            None => format!("{} judges no checkpoint {derived_id}.", self.tape().scheme),
        }
    }

    /// Why the scheme refuses `placed`, or empty when it accepts it. It accepts direct ids at
    /// finite positions only: a derived id is refused, naming the direct ones it follows from.
    fn refusal(&self, placed: &Placement<'_>) -> String {
        if placed.is_empty() {
            return String::new();
        }
        let known = self.judged(&[]).map(|j| j.checkpoints).unwrap_or_default();
        for &(id, at) in placed {
            let Some(cp) = known.iter().find(|cp| cp.id == id) else {
                let ids: Vec<_> = known.iter().map(|cp| cp.id).collect();
                return format!(
                    "{} judges no checkpoint {id}. Its checkpoints are {}.",
                    self.tape().scheme,
                    ids.join(", ")
                );
            };
            if !cp.is_direct() {
                return format!(
                    "{id} is derived from {}. Place those instead.",
                    cp.derived_from.join(", ")
                );
            }
            if !at.is_finite() {
                return format!(
                    "{id} cannot be placed at {}. Give a finite signed position.",
                    engine_text(at)
                );
            }
        }
        String::new()
    }

    /// The finished swing, judged with `placed` applied.
    fn result(&self, placed: &Placement<'_>) -> Result<SchemeResult, String> {
        refuse(self.refusal(placed))?;
        let judged = self
            .judged(placed)
            .ok_or_else(|| "the swing is not done".to_owned())?;
        Ok(SchemeResult {
            tape: self.tape().clone(),
            judge_version: self.judge_version(),
            impact_usec: self.impact_usec(),
            channels: judged.channels,
            checkpoints: judged.checkpoints,
        })
    }
}

fn refuse(why: String) -> Result<(), String> {
    if why.is_empty() { Ok(()) } else { Err(why) }
}

/// A non-finite number as the engine writes it in text.
fn engine_text(value: Real) -> &'static str {
    if value.is_nan() {
        "nan"
    } else if value > 0.0 {
        "inf"
    } else {
        "-inf"
    }
}

/// A finished scheme swing: what the stroke plays and why.
#[derive(Clone, Debug, PartialEq)]
pub struct SchemeResult {
    pub tape: Tape,
    pub judge_version: &'static str,
    pub impact_usec: i64,
    pub channels: Channels,
    pub checkpoints: Vec<Checkpoint>,
}

impl SchemeResult {
    pub fn checkpoint(&self, id: &str) -> Option<&Checkpoint> {
        self.checkpoints.iter().find(|cp| cp.id == id)
    }
}

/// A fresh scheme for `tape`'s style fed every stamp in order, each followed by an advance to its
/// instant, then advanced past the last stamp. None for a style that is not a scheme.
pub fn replay(tape: &Tape) -> Option<Box<dyn Scheme>> {
    let mut scheme = find(&tape.scheme)?.make(tape);
    for &stamp in &tape.stamps {
        scheme.feed(stamp);
        scheme.advance(stamp.usec);
    }
    scheme.advance(tape.last_usec() + OVERRUN_USEC);
    Some(scheme)
}

/// Where a style's partial swing comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartialFrom {
    Address,
    Input,
    Both,
}

/// One scheme style. The same scheme can be two styles with different options.
pub struct Style {
    pub id: &'static str,
    pub name: &'static str,
    pub help: &'static str,
    pub options: Dict,
    /// Practice swings a first use plays before the first shot, to calibrate.
    pub practice_swings: i64,
    pub partial_from: PartialFrom,
    /// True when a partial swing plays as cleanly as a full one.
    pub partial_clean: bool,
    /// The checkpoints in the order to learn them, with one plain line each.
    pub teaching: Vec<(&'static str, &'static str)>,
    make: fn(&Tape) -> Box<dyn Scheme>,
    derived: fn(&str, &Dict) -> Vec<&'static str>,
}

impl Style {
    /// A head for this style: its id and options, with the rest given.
    pub fn head(
        &self,
        spec: tape::SchemeSpec,
        level: forgiveness::Level,
        calibration: Calibration,
        start_usec: i64,
    ) -> Tape {
        Tape::new(
            self.id,
            spec,
            level,
            calibration,
            start_usec,
            self.options.clone(),
        )
    }

    /// A fresh scheme for one swing on `head`.
    pub fn make(&self, head: &Tape) -> Box<dyn Scheme> {
        (self.make)(head)
    }

    /// The direct checkpoints the checkpoint `id` follows from in a style with `options`, empty
    /// for a direct one. Static, so a record's stored checkpoints say which are derived.
    pub fn derived_from(&self, id: &str, options: &Dict) -> Vec<&'static str> {
        (self.derived)(id, options)
    }
}

/// Every scheme style, in the reference's order.
pub fn styles() -> Vec<Style> {
    let mut out = rolled_chord::styles();
    out.push(weighted_club::style());
    out
}

pub fn find(id: &str) -> Option<Style> {
    styles().into_iter().find(|style| style.id == id)
}

/// The engine's sign: -1, 0 or 1, and 0 for NaN.
pub(crate) fn signf(x: Real) -> Real {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// The engine's `maxf` and `minf`: the first argument when it wins the comparison, else the
/// second.
pub(crate) fn maxf(a: Real, b: Real) -> Real {
    if a > b { a } else { b }
}

pub(crate) fn minf(a: Real, b: Real) -> Real {
    if a < b { a } else { b }
}
