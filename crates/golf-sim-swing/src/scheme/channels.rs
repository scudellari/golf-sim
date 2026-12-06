//! What the player did in one scheme swing, as delivery errors on top of the setup, and the named
//! faults behind them. Signs are for a right-handed golfer.

use golf_sim_base::Real;

/// The record form's order of the numbers.
pub const NUMBERS: [&str; 9] = [
    "power",
    "speed_scale",
    "face_deg",
    "path_deg",
    "loft_deg",
    "low_point_m",
    "depth_m",
    "toe_m",
    "up_m",
];

/// The faults with the card's words: the name and the fix. A scheme may name others.
pub const FAULTS: [(&str, &str, &str); 10] = [
    (
        "OVER_THE_TOP",
        "Over the top",
        "Set at the top, then start down inside your backswing.",
    ),
    (
        "DROPPED_INSIDE",
        "Dropped inside",
        "Start down on your backswing's line, not under it.",
    ),
    (
        "EARLY_RELEASE",
        "Early release",
        "Hold the set longer on the way down.",
    ),
    (
        "LATE_RELEASE",
        "Late release",
        "Let go a little sooner, as the hands reach the hip.",
    ),
    (
        "RUSHED",
        "Rushed",
        "Let the backswing finish before you start down.",
    ),
    (
        "DECELERATED",
        "Decelerated",
        "Keep the club speeding up through the ball.",
    ),
    (
        "STOOD_UP",
        "Stood up",
        "Stay in your posture through the ball.",
    ),
    ("DIPPED", "Dipped", "Keep your height through the ball."),
    (
        "EARLY_EXTENSION",
        "Early extension",
        "Keep the hips back as you start down.",
    ),
    (
        "PULLED_IN",
        "Pulled in",
        "Let the arms extend through the ball.",
    ),
];

/// One named fault: what the hand or the key did, and the checkpoint it missed.
#[derive(Clone, Debug, PartialEq)]
pub struct Fault {
    pub id: &'static str,
    pub checkpoint_id: &'static str,
    /// Band widths past the band, so faults of different kinds compare.
    pub size: Real,
    pub text: String,
    /// Overrides the table's fix when not empty.
    pub fix: String,
}

impl Fault {
    /// The fault's name in the table, or its id in words: SHORT_SWING reads "Short Swing", as the
    /// engine capitalizes an id of capitals and underscores, which every scheme's ids are.
    pub fn name(&self) -> String {
        if let Some((_, name, _)) = FAULTS.iter().find(|(id, _, _)| *id == self.id) {
            return (*name).to_owned();
        }
        self.id
            .split('_')
            .filter(|word| !word.is_empty())
            .map(|word| {
                let lower = word.to_lowercase();
                let mut chars = lower.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The table's fix, unless the fault carries its own.
    pub fn fix_text(&self) -> String {
        if !self.fix.is_empty() {
            return self.fix.clone();
        }
        FAULTS
            .iter()
            .find(|(id, _, _)| *id == self.id)
            .map_or_else(String::new, |(_, _, fix)| (*fix).to_owned())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channels {
    /// The meter value the backswing reached. NaN takes the address's swing length.
    pub power: Real,
    /// Club speed over the nominal speed of `power`.
    pub speed_scale: Real,
    /// Face against the setup's face, degrees. Positive is open.
    pub face_deg: Real,
    /// Swing direction against the setup's, degrees. Positive is in-to-out.
    pub path_deg: Real,
    /// Dynamic loft added, degrees.
    pub loft_deg: Real,
    /// The arc's low point against the setup's, metres. Positive is ahead.
    pub low_point_m: Real,
    /// The arc's depth, metres. Positive is deeper into the ground.
    pub depth_m: Real,
    /// Strike across the face, metres. Positive is toward the toe.
    pub toe_m: Real,
    /// Strike up the face, metres, on a teed ball only.
    pub up_m: Real,
    pub faults: Vec<Fault>,
}

impl Default for Channels {
    /// The setup's own swing: on the mark, square, centred, at the nominal speed.
    fn default() -> Self {
        Self {
            power: Real::NAN,
            speed_scale: 1.0,
            face_deg: 0.0,
            path_deg: 0.0,
            loft_deg: 0.0,
            low_point_m: 0.0,
            depth_m: 0.0,
            toe_m: 0.0,
            up_m: 0.0,
            faults: Vec::new(),
        }
    }
}

impl Channels {
    pub fn add_fault(
        &mut self,
        id: &'static str,
        checkpoint_id: &'static str,
        size: Real,
        text: String,
        fix: String,
    ) {
        self.faults.push(Fault {
            id,
            checkpoint_id,
            size,
            text,
            fix,
        });
    }

    /// The numbers in NUMBERS order: the record form.
    pub fn numbers(&self) -> [Real; 9] {
        [
            self.power,
            self.speed_scale,
            self.face_deg,
            self.path_deg,
            self.loft_deg,
            self.low_point_m,
            self.depth_m,
            self.toe_m,
            self.up_m,
        ]
    }

    /// The fault with the largest size, or None when the swing named none.
    pub fn biggest_fault(&self) -> Option<&Fault> {
        // Only a larger size replaces the best, so a NaN never wins, as in the reference.
        let mut best: Option<&Fault> = None;
        for fault in &self.faults {
            if best.is_none_or(|best| fault.size.abs() > best.size.abs()) {
                best = Some(fault);
            }
        }
        best
    }
}
