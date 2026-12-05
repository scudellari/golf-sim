//! Rolled Chord's scripted tapes: the ideal swing and its named misses for the demos, and the fault
//! catalogue for the shared checks. Every time is in ms from the head's start, by slot.

use golf_sim_base::{Real, fm};

use super::{
    super::{
        forgiveness::Forgiveness,
        minf,
        stamp::{Input, Stamp},
        tape::Tape,
    },
    judge as j,
    reading::{self as r, ARMS, BODY, CHEST, HANDS, HIPS},
    usec_of,
};

/// How far past its window a miss demo's checkpoint lands, in that checkpoint's band widths.
const MISS_WIDTHS: Real = 2.0;
/// The demos wind over this long before the player's first swing, then at the player's own wind.
pub const EXAMPLE_WIND_MS: Real = 800.0;
const DEMO_START_MS: Real = 200.0;
const DEMO_HOLD_MS: Real = 400.0;
/// A body key that hangs back lifts this share of the hands-to-ball delay after the hands.
const HANG_SHARE: Real = 0.5;

/// Each mode's miss demos in the order the demo player steps through them: the note, the
/// checkpoint each puts outside, and its side.
const MISSES: [(&str, &str, &str); 8] = [
    ("rushed sequence", j::ROLL, "rushed"),
    ("early hands", j::FACE_GAP, "short"),
    ("late hands", j::FACE_GAP, "long"),
    ("hanging back", j::HANG, "hanging back"),
    ("fat", j::LOW_GAP, "short"),
    ("thin", j::ROLL, "slow"),
    ("toe", j::TAKEAWAY, "body first"),
    ("heel", j::TAKEAWAY, "arms first"),
];
const TWO_KEY_MISSES: [(&str, &str, &str); 4] = [
    ("two-key rushed", j::GAP, "short"),
    ("two-key late", j::GAP, "long"),
    ("two-key hands first", j::HANG, "hanging back"),
    ("two-key snatched", j::TAKEAWAY, "snatched"),
];

/// The catalogue's ideal four-key wind: hands, arms, chest, hips an even third of 800 ms apart.
const EXAMPLE_PRESS: [(usize, Real); 4] = [
    (HANDS, 200.0),
    (ARMS, 466.0),
    (CHEST, 733.0),
    (HIPS, 1000.0),
];
const EXAMPLE_TOP: Real = 1400.0;

pub fn is_two_key(head: &Tape) -> bool {
    head.option("two_key")
}

pub fn wind_max(head: &Tape) -> Real {
    if head.option("learn_pace") {
        r::LEARN_WIND_MAX_MS
    } else {
        r::WIND_MAX_MS
    }
}

/// The lane a slot's key is bound to in the mode, or -1 when the mode has no such key.
pub fn lane_of(slot: usize, two_key: bool) -> i64 {
    let slots: &[usize] = if two_key { &r::TWO_KEY } else { &r::FOUR_KEY };
    slots
        .iter()
        .position(|&k| k == slot)
        .map_or(-1, |lane| lane as i64)
}

/// Times in ms by slot, in the order they were set, as the reference's dictionaries keep them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Times(Vec<(usize, Real)>);

impl Times {
    pub fn of(pairs: &[(usize, Real)]) -> Self {
        Self(pairs.to_vec())
    }

    pub fn get(&self, slot: usize) -> Real {
        self.0
            .iter()
            .find(|(k, _)| *k == slot)
            .map_or(Real::NAN, |&(_, ms)| ms)
    }

    /// Sets a slot's time in place, or appends it when the slot has none.
    pub fn set(&mut self, slot: usize, ms: Real) {
        match self.0.iter_mut().find(|(k, _)| *k == slot) {
            Some(pair) => pair.1 = ms,
            None => self.0.push((slot, ms)),
        }
    }

    fn add(&mut self, slot: usize, ms: Real) {
        let at = self.get(slot);
        self.set(slot, at + ms);
    }
}

/// A scripted swing on `head`: each slot pressed and lifted at its time in ms (a slot not in
/// `lifts` is held), `waggles` as [down, up] taps of the hands key before the swing, and every
/// stamp moved onto the next instant of a `poll_usec` input cadence from `phase_usec` when given.
pub fn roll_tape(
    head: &Tape,
    note: &str,
    presses: &Times,
    lifts: &Times,
    waggles: &[[Real; 2]],
    poll_usec: i64,
    phase_usec: i64,
) -> Tape {
    let mut t = head.head();
    t.note = note.to_owned();
    let two = is_two_key(head);
    let mut rows: Vec<(Real, bool, usize)> = Vec::new();
    for w in waggles {
        rows.push((w[0], true, HANDS));
        rows.push((w[1], false, HANDS));
    }
    rows.extend(presses.0.iter().map(|&(k, ms)| (ms, true, k)));
    rows.extend(lifts.0.iter().map(|&(k, ms)| (ms, false, k)));
    let mut stamped: Vec<(i64, bool, usize)> = rows
        .into_iter()
        .map(|(ms, down, k)| {
            let mut usec = usec_of(ms);
            if poll_usec > 0 {
                let periods = fm::ceil((usec - phase_usec) as Real / poll_usec as Real) as i64;
                usec = phase_usec + periods * poll_usec;
            }
            (usec, down, k)
        })
        .collect();
    // The reference sorts these few rows with an insertion sort, which keeps ties in order.
    stamped.sort_by_key(|row| row.0);
    for (usec, down, k) in stamped {
        let lane = lane_of(k, two);
        let input = if down {
            Input::LaneDown(lane)
        } else {
            Input::LaneUp(lane)
        };
        t.stamps.push(Stamp::new(t.start_usec + usec, input));
    }
    t
}

/// The ideal swing at `wind_ms`: the wind's presses an even share apart, a hold, then every lift on
/// its target after the one before.
pub fn ideal(head: &Tape, wind_ms: Real) -> Tape {
    let (presses, lifts) = ideal_plan(head, wind_ms);
    let note = if is_two_key(head) {
        "ideal two-key swing"
    } else {
        "ideal swing"
    };
    roll_tape(head, note, &presses, &lifts, &[], 0, 0)
}

fn ideal_plan(head: &Tape, wind_ms: Real) -> (Times, Times) {
    let s = DEMO_START_MS;
    let presses = if is_two_key(head) {
        Times::of(&[(HANDS, s), (BODY, s + wind_ms)])
    } else {
        Times::of(&[
            (HANDS, s),
            (ARMS, s + wind_ms / 3.0),
            (CHEST, s + 2.0 * wind_ms / 3.0),
            (HIPS, s + wind_ms),
        ])
    };
    (presses, ideal_lifts(head, wind_ms))
}

fn ideal_lifts(head: &Tape, wind_ms: Real) -> Times {
    let gap = gap(head, wind_ms);
    let top = DEMO_START_MS + wind_ms + DEMO_HOLD_MS;
    if is_two_key(head) {
        Times::of(&[(BODY, top), (HANDS, top + 3.0 * gap)])
    } else {
        Times::of(&[
            (HIPS, top),
            (CHEST, top + gap),
            (ARMS, top + 2.0 * gap),
            (HANDS, top + 3.0 * gap),
        ])
    }
}

fn gap(head: &Tape, wind_ms: Real) -> Real {
    r::target_gap_ms(
        head.spec.pace_scale,
        head.spec.tilt_rad,
        Forgiveness::of(head.forgiveness).tempo,
        is_two_key(head),
        wind_ms,
        wind_max(head),
    )
}

/// The miss demo `note` of the head's mode at `wind_ms`. None when the forgiveness is too wide for
/// it: a rushed roll that far past its band would take no time.
pub fn miss(head: &Tape, note: &str, wind_ms: Real) -> Option<Tape> {
    let f = Forgiveness::of(head.forgiveness);
    let (mut presses, mut lifts) = ideal_plan(head, wind_ms);
    let past_by = MISS_WIDTHS + f.tolerance;
    let gap = gap(head, wind_ms);
    let gap_width = r::gap_width(gap, f.tolerance, f.level, is_two_key(head));
    let off_gap = past_by * gap_width;
    let off_roll = past_by * r::roll_width_of(gap, false, &f) * 3.0 * gap;
    let off_order = past_by * r::ORDER_WIDTH_MS;
    let hang = HANG_SHARE * r::IMPACT_DELAY_MS * f.tempo;
    match note {
        "rushed sequence" | "thin" => {
            let each = off_roll / 3.0;
            if note == "rushed sequence" && off_roll >= 3.0 * gap {
                return None;
            }
            let sign = if note == "rushed sequence" { -1.0 } else { 1.0 };
            for (n, k) in [CHEST, ARMS, HANDS].into_iter().enumerate() {
                lifts.add(k, sign * each * (n + 1) as Real);
            }
        }
        "early hands" | "late hands" | "fat" | "hanging back" => {
            isolate_demo_miss(&mut lifts, note, gap, gap_width * f.tolerance, hang);
        }
        "two-key rushed" => lifts.add(HANDS, -off_gap),
        "two-key late" => lifts.add(HANDS, off_gap),
        "two-key hands first" => lifts.set(BODY, lifts.get(HANDS) + hang),
        "toe" => {
            // The chest goes back first, where the hands would have, and the hands follow.
            presses.set(CHEST, DEMO_START_MS);
            presses.set(HANDS, DEMO_START_MS + off_order);
            presses.set(ARMS, super::maxf(presses.get(ARMS), presses.get(HANDS)));
        }
        "heel" => {
            presses.set(ARMS, DEMO_START_MS);
            presses.set(HANDS, DEMO_START_MS + off_order);
        }
        "two-key snatched" => {
            // The body follows the hands too soon. That shortens the wind, so the lifts follow
            // the targets of the shorter wind.
            presses.set(BODY, presses.get(HANDS) + r::LEAD_MIN_MS - off_order);
            lifts = ideal_lifts(head, presses.get(BODY) - presses.get(HANDS));
        }
        _ => {}
    }
    let misses: &[(&str, &str, &str)] = if is_two_key(head) {
        &TWO_KEY_MISSES
    } else {
        &MISSES
    };
    let &(_, checkpoint, side) = misses.iter().find(|(name, _, _)| *name == note)?;
    let mut t = roll_tape(head, note, &presses, &lifts, &[], 0, 0);
    t.checkpoint_id = checkpoint.to_owned();
    t.side = side.to_owned();
    Some(t)
}

/// Keep the whole roll inside its window so it does not obscure the named miss.
fn isolate_demo_miss(lifts: &mut Times, note: &str, gap: Real, gap_half: Real, hang: Real) {
    let miss = 1.08 * gap_half;
    match note {
        "early hands" | "late hands" => {
            let shift = if note == "early hands" { miss } else { -miss };
            lifts.add(CHEST, shift / 2.0);
            lifts.add(ARMS, shift);
        }
        "fat" => {
            lifts.add(CHEST, miss / 2.0);
            lifts.add(ARMS, -(miss / 2.0));
        }
        "hanging back" => {
            let stride = minf(1.5 * gap, gap + 0.9 * gap_half);
            let hips = lifts.get(HIPS);
            lifts.set(CHEST, hips);
            lifts.set(ARMS, hips + stride);
            lifts.set(HANDS, hips + 2.0 * stride);
            lifts.set(HIPS, lifts.get(HANDS) + hang);
        }
        _ => {}
    }
}

/// The ideal, then each miss of the head's mode the forgiveness can show, at `wind_ms`.
pub fn demos(head: &Tape, wind_ms: Real) -> Vec<Tape> {
    let misses: &[(&str, &str, &str)] = if is_two_key(head) {
        &TWO_KEY_MISSES
    } else {
        &MISSES
    };
    let mut out = vec![ideal(head, wind_ms)];
    out.extend(
        misses
            .iter()
            .filter_map(|(note, _, _)| miss(head, note, wind_ms)),
    );
    out
}

/// The fault catalogue of the head's mode, on the head's club. A four-key gap's miss keeps the roll
/// on time, so the roll does not name it instead.
pub fn catalogue(head: &Tape) -> Vec<Tape> {
    let g = 80.0;
    let t = EXAMPLE_TOP;
    let tape = |note: &str, presses: &[(usize, Real)], lifts: &[(usize, Real)]| {
        roll_tape(
            head,
            note,
            &Times::of(presses),
            &Times::of(lifts),
            &[],
            0,
            0,
        )
    };
    if is_two_key(head) {
        let two = [(HANDS, 200.0), (BODY, 1000.0)];
        return vec![
            tape("two-key clean", &two, &[(BODY, t), (HANDS, t + 3.0 * g)]),
            tape("two-key rushed", &two, &[(BODY, t), (HANDS, t + 100.0)]),
            tape(
                "two-key late",
                &two,
                &[(BODY, t), (HANDS, t + 3.0 * g + 90.0)],
            ),
            tape("two-key hands first", &two, &[(HANDS, t), (BODY, t + 40.0)]),
            tape(
                "two-key snatched",
                &[(HANDS, 200.0), (BODY, 230.0)],
                &[(BODY, 900.0), (HANDS, 1050.0)],
            ),
        ];
    }
    let p = &EXAMPLE_PRESS;
    let even = |from: Real| {
        [
            (HIPS, from),
            (CHEST, from + g),
            (ARMS, from + 2.0 * g),
            (HANDS, from + 3.0 * g),
        ]
    };
    let waggle = roll_tape(
        head,
        "waggle, then clean",
        &Times::of(&[
            (HANDS, 1200.0),
            (ARMS, 1466.0),
            (CHEST, 1733.0),
            (HIPS, 2000.0),
        ]),
        &Times::of(&[
            (HIPS, 2400.0),
            (CHEST, 2480.0),
            (ARMS, 2560.0),
            (HANDS, 2640.0),
        ]),
        &[[200.0, 320.0], [560.0, 680.0]],
        0,
        0,
    );
    vec![
        tape("clean", p, &even(t)),
        tape(
            "rushed sequence",
            p,
            &[
                (HIPS, t),
                (CHEST, t + 25.0),
                (ARMS, t + 50.0),
                (HANDS, t + 75.0),
            ],
        ),
        tape(
            "out-of-order release",
            p,
            &[
                (CHEST, t),
                (HIPS, t + 50.0),
                (ARMS, t + 2.0 * g),
                (HANDS, t + 3.0 * g),
            ],
        ),
        tape("mashed", p, &[(HIPS, t), (CHEST, t), (ARMS, t), (HANDS, t)]),
        tape(
            "early hands",
            p,
            &[
                (HIPS, t),
                (CHEST, t + 149.0),
                (ARMS, t + 298.0),
                (HANDS, t + 3.0 * g),
            ],
        ),
        tape(
            "late hands",
            p,
            &[
                (HIPS, t),
                (CHEST, t + 5.0),
                (ARMS, t + 10.0),
                (HANDS, t + 3.0 * g),
            ],
        ),
        tape(
            "hands never let go",
            p,
            &[(HIPS, t), (CHEST, t + g), (ARMS, t + 2.0 * g)],
        ),
        tape(
            "hanging back",
            p,
            &[
                (CHEST, t),
                (ARMS, t + g),
                (HANDS, t + 2.0 * g),
                (HIPS, t + 2.0 * g + 30.0),
            ],
        ),
        tape(
            "fat",
            p,
            &[
                (HIPS, t),
                (ARMS, t + 60.0),
                (CHEST, t + 180.0),
                (HANDS, t + 3.0 * g),
            ],
        ),
        tape(
            "thin",
            p,
            &[
                (HIPS, t),
                (CHEST, t + 125.0),
                (ARMS, t + 250.0),
                (HANDS, t + 375.0),
            ],
        ),
        tape(
            "toe",
            &[(HIPS, 200.0), (CHEST, 300.0), (HANDS, 550.0), (ARMS, 700.0)],
            &[
                (HIPS, 1100.0),
                (CHEST, 1150.0),
                (ARMS, 1200.0),
                (HANDS, 1250.0),
            ],
        ),
        tape(
            "heel",
            &[
                (ARMS, 200.0),
                (HANDS, 466.0),
                (CHEST, 733.0),
                (HIPS, 1000.0),
            ],
            &even(t),
        ),
        waggle,
    ]
}
