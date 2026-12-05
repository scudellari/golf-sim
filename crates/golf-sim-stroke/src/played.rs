//! A finished swing as the stroke plays it: a meter swing's execution, or a scheme swing's channels
//! and checkpoints as its scheme judged them.

use golf_sim_base::Real;
use golf_sim_swing::{
    execution::Execution,
    scheme::{self, SchemeResult, channels::Channels, tape::Tape},
};

use crate::channels::MAPPER_VERSION;

#[derive(Clone, Debug, PartialEq)]
pub enum Played {
    Meter(Execution),
    Scheme(Box<SchemeSwing>),
}

impl From<Execution> for Played {
    fn from(execution: Execution) -> Self {
        Self::Meter(execution)
    }
}

impl Played {
    /// The stamp of the impact, or of the meter's timeout.
    pub fn impact_usec(&self) -> i64 {
        match self {
            Self::Meter(execution) => execution.impact_usec,
            Self::Scheme(swing) => swing.impact_usec,
        }
    }

    /// The meter's execution, or None for a scheme swing.
    pub fn meter(&self) -> Option<&Execution> {
        match self {
            Self::Meter(execution) => Some(execution),
            Self::Scheme(_) => None,
        }
    }

    /// True when the swing never struck on its own, as a ring left to time out. A scheme swing
    /// always strikes: only the physics makes it mishit.
    pub fn blocked(&self) -> bool {
        matches!(self, Self::Meter(execution) if execution.timed_out)
    }

    /// True when the swing itself was clean enough for a pure strike.
    pub fn pure_swing(&self) -> bool {
        match self {
            Self::Meter(execution) => execution.timing_fault.abs() <= execution.pure_fault,
            Self::Scheme(swing) => crate::channels::pure(&swing.checkpoints),
        }
    }
}

/// A finished scheme swing: its channels and checkpoints, with its tape as their evidence. A record
/// keeps it whole, so a resumed hole plays the stored channels and never judges the tape again.
#[derive(Clone, Debug, PartialEq)]
pub struct SchemeSwing {
    pub tape: Tape,
    /// The judge version of the scheme that judged the tape.
    pub judge: String,
    /// The mapper version the channels play through: this build's, or the one a record names.
    pub mapper: String,
    pub impact_usec: i64,
    /// The channels as judged. A record keeps their numbers only, so one read back has no faults.
    pub channels: Channels,
    pub checkpoints: Vec<KeptCheckpoint>,
    /// Whether the guide was drawn. The tape holds the style, the forgiveness and the pointer.
    pub guide: Option<bool>,
}

impl SchemeSwing {
    /// The swing a scheme judged, played through this build's mapper.
    pub fn judged(result: &SchemeResult, guide: Option<bool>) -> Self {
        Self {
            tape: result.tape.clone(),
            judge: result.judge_version.to_owned(),
            mapper: MAPPER_VERSION.to_owned(),
            impact_usec: result.impact_usec,
            channels: result.channels.clone(),
            checkpoints: result
                .checkpoints
                .iter()
                .map(|cp| KeptCheckpoint {
                    id: cp.id.to_owned(),
                    position: cp.position,
                    side: cp.side.to_owned(),
                    pure_position: cp.pure_position,
                    direct: cp.is_direct(),
                })
                .collect(),
            guide,
        }
    }

    /// The swing `tape` judges to, replayed stamp by stamp: what a host that records its player's
    /// stamps hands the core. Refused, with the reason, for a tape whose style is not a scheme,
    /// a swing that does not finish, and a practice swing, which plays no shot.
    pub fn from_tape(tape: &Tape, guide: Option<bool>) -> Result<Self, String> {
        let scheme =
            scheme::replay(tape).ok_or_else(|| format!("{} is not a scheme style", tape.scheme))?;
        if !scheme.practice_note().is_empty() {
            return Err("a practice swing plays no shot".to_owned());
        }
        Ok(Self::judged(&scheme.result(&[])?, guide))
    }

    /// Why this build cannot play the swing, or None when it can.
    pub fn refusal(&self) -> Option<String> {
        (self.mapper != MAPPER_VERSION).then(|| {
            format!(
                "the record needs swing mapper version {}, and this build has {MAPPER_VERSION}",
                self.mapper
            )
        })
    }

    /// The tape judged again: None when its style is not a scheme or the swing does not finish.
    pub fn judge_again(&self) -> Option<SchemeResult> {
        scheme::replay(&self.tape)?.result(&[]).ok()
    }
}

/// A checkpoint as a record keeps it: what play and its grading read, and its id and side.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptCheckpoint {
    pub id: String,
    /// Signed: 0 at the centre, 1 at the edge, past 1 outside. NaN for no window.
    pub position: Real,
    pub side: String,
    /// The pure window's edge, as a position.
    pub pure_position: Real,
    /// False for a checkpoint derived from direct ones, which its style says from its id.
    pub direct: bool,
}

impl KeptCheckpoint {
    pub fn inside(&self) -> bool {
        self.position.is_nan() || self.position.abs() <= 1.0
    }

    pub fn pure(&self) -> bool {
        self.position.is_nan() || self.position.abs() <= self.pure_position
    }
}
