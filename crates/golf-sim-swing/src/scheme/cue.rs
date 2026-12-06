//! When a swing's timed inputs should happen, for a timing aid that sounds them, and how the
//! finished swing's timed gaps read against their targets. A scheme fills a cue from its own
//! targets (`Scheme::cue_at`), and nothing that judges a swing reads it.

use golf_sim_base::{Real, num::roundi};

use super::checkpoint::Checkpoint;

/// The count-in's beats before the lead input's moment.
pub const COUNT_IN: i64 = 3;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cue {
    /// The instant the targets became fixed on the swing clock, as the last key of the wind going
    /// down. A count-in starts from it.
    pub known_usec: i64,
    /// The count-in's spacing, in the scheme's own tempo.
    pub beat_usec: i64,
    /// The presses of the wind in the order they came, each heard. They fix the targets, and none
    /// is timed.
    pub wind: Vec<Step>,
    /// The timed inputs in order. The first one leads: the player picks its moment, and a
    /// count-in suggests one. Each later one is due `after_usec` after the one before it happens.
    pub steps: Vec<Step>,
    /// True for a rhythm played to listen to, with no swing: every input comes on its moment.
    pub rhythm: bool,
}

/// One input.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// An index of `Scheme::lanes`.
    pub lane: i64,
    /// The lane's name, as `Scheme::lanes` gives it.
    pub name: &'static str,
    /// True for the lane's up edge, false for its down edge.
    pub edge_up: bool,
    /// The checkpoint that judges this input against the one before it. Empty for the lead.
    pub checkpoint_id: &'static str,
    /// How long after the input before it this one should happen. 0 for the lead.
    pub after_usec: i64,
    /// When the player's edge came, on the swing clock, or -1.
    pub heard_usec: i64,
}

impl Default for Step {
    fn default() -> Self {
        Self {
            lane: -1,
            name: "",
            edge_up: true,
            checkpoint_id: "",
            after_usec: 0,
            heard_usec: -1,
        }
    }
}

impl Step {
    /// The instant this input should happen: its due time after `before`, the input before it,
    /// once that one is heard. -1 while it has not been.
    pub fn due_usec(&self, before: &Step) -> i64 {
        if before.heard_usec >= 0 {
            before.heard_usec + self.after_usec
        } else {
            -1
        }
    }
}

impl Cue {
    /// The lead input's moment: the count-in's last beat and one more.
    pub fn lead_usec(&self) -> i64 {
        self.known_usec + (COUNT_IN + 1) * self.beat_usec
    }

    /// The rhythm of a swing that makes every input on its moment, moved so its first press comes
    /// at `at_usec`: this cue's wind as heard, the lead on its beat, and each later input on its
    /// target.
    pub fn as_rhythm(&self, at_usec: i64) -> Cue {
        let shift = at_usec - self.wind.first().map_or(self.known_usec, |w| w.heard_usec);
        let mut rhythm = Cue {
            known_usec: self.known_usec + shift,
            beat_usec: self.beat_usec,
            wind: self
                .wind
                .iter()
                .map(|w| Step {
                    heard_usec: w.heard_usec + shift,
                    ..w.clone()
                })
                .collect(),
            steps: Vec::new(),
            rhythm: true,
        };
        let mut at = rhythm.lead_usec();
        for step in &self.steps {
            at += step.after_usec;
            rhythm.steps.push(Step {
                heard_usec: at,
                ..step.clone()
            });
        }
        rhythm
    }

    /// The instant the last input comes, or -1 while it has not.
    pub fn end_usec(&self) -> i64 {
        self.steps.last().map_or(-1, |step| step.heard_usec)
    }
}

/// Each timed gap of a finished swing, as the scheme's judge measured it, against its target:
/// what the range's timing cue reports after a swing or a practice swing. The judged checkpoints
/// are its only source, so a practice swing reads exactly what a swing that hits reads.
#[derive(Clone, Debug, PartialEq)]
pub struct TimingReading {
    /// The swing's impact on the swing clock, which names the swing.
    pub swing_usec: i64,
    pub gaps: Vec<Gap>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    /// The checkpoint's name, such as "Body to hands".
    pub name: &'static str,
    pub measured_ms: Real,
    pub target_ms: Real,
}

impl Gap {
    /// Positive when the input came late.
    pub fn off_ms(&self) -> Real {
        self.measured_ms - self.target_ms
    }
}

impl TimingReading {
    /// The gaps `cue` names, as the judged `checkpoints` of the swing whose impact came at
    /// `impact_usec` measured them. None with no cue or no judged gap.
    pub fn of(cue: Option<&Cue>, checkpoints: &[Checkpoint], impact_usec: i64) -> Option<Self> {
        let cue = cue?;
        let gaps: Vec<Gap> = cue
            .steps
            .iter()
            .filter(|step| !step.checkpoint_id.is_empty())
            .flat_map(|step| {
                checkpoints
                    .iter()
                    .filter(move |cp| cp.id == step.checkpoint_id && cp.unit == "ms")
            })
            .map(|cp| Gap {
                name: cp.name,
                measured_ms: cp.measured,
                target_ms: cp.centre,
            })
            .collect();
        (!gaps.is_empty()).then_some(Self {
            swing_usec: impact_usec,
            gaps,
        })
    }

    /// "body to hands 82 ms, want 172", each gap so, joined by "; ".
    pub fn line(&self) -> String {
        self.gaps
            .iter()
            .map(|g| {
                format!(
                    "{} {} ms, want {}",
                    g.name.to_lowercase(),
                    roundi(g.measured_ms),
                    roundi(g.target_ms)
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}
