//! Judges a Rolled Chord reading: the channels it sets, and every checkpoint it was judged on.
//!
//! - Hips to chest sets the path. Short or reversed is over the top, long is from the inside.
//! - Chest to arms sets the low point and loft. Short is a cast.
//! - Arms to hands sets the face and loft. Short is a flip, long holds it open.
//! - The whole roll sets depth and speed, against three gaps' worth.
//! - The takeaway sets the strike: body keys before the hands go off the toe, arms off the heel.
//! - The hips lifted after the hands, or held through the ball, is hanging back.
//!
//! The two-key mode's one gap carries the hips, chest and arms gaps merged, judged with the same
//! bands and every gain at once.

use golf_sim_base::{Real, num::roundi};

use super::{
    super::{
        Judged,
        checkpoint::Checkpoint,
        forgiveness::{Forgiveness, soft},
    },
    reading::{self as r, Reading},
};

pub const PATH_GAP: &str = "rc.path_gap";
pub const LOW_GAP: &str = "rc.low_gap";
pub const FACE_GAP: &str = "rc.face_gap";
pub const GAP: &str = "rc.gap";
pub const TAKEAWAY: &str = "rc.takeaway";
pub const ROLL: &str = "rc.roll";
pub const HANG: &str = "rc.hang";
/// The four-key gaps, in lift order.
pub const GAP_IDS: [&str; 3] = [PATH_GAP, LOW_GAP, FACE_GAP];

/// The roll keeps the forgiveness's own cost inside its band.
const ROLL_INSIDE_GAIN: Real = 1.0;
/// Gains past the plateau, per millisecond, or per share of the roll for depth and speed.
const PATH_DEG_PER_MS: Real = 0.11;
const FACE_FOLLOWS_PATH: Real = 0.2;
const FACE_OPEN_DEG_PER_MS: Real = 0.067;
const FACE_CLOSE_DEG_PER_MS: Real = 0.018;
const TWO_KEY_FACE_DEG_PER_MS: Real = FACE_CLOSE_DEG_PER_MS;
const LOW_POINT_M_PER_MS: Real = 0.0005;
const CAST_LOFT_DEG_PER_MS: Real = 0.09;
const FLIP_LOFT_DEG_PER_MS: Real = 0.033;
const DEPTH_M_PER_ROLL: Real = 0.018;
/// A four-key roll rushed past its window also starts the path outside, per share of the roll
/// past the band, out to in.
const RUSHED_PATH_DEG_PER_ROLL: Real = 8.0;
const TOE_M_PER_MS: Real = 0.0001;
const SPEED_LOSS_PER_ROLL_WIDTH: Real = 0.04;
const SPEED_LOSS_PER_GAP_WIDTH: Real = 0.01;
/// Hanging back, per unit: the meter's own late pattern.
const HANG_PATH_DEG: Real = 3.0;
const HANG_FACE_DEG: Real = -3.0;
const HANG_LOFT_DEG: Real = 2.5;
const HANG_LOW_POINT_M: Real = -0.03;
const HANG_SPEED_LOSS: Real = 0.04;

const GAP_NAMES: [&str; 3] = ["Hips to chest", "Chest to arms", "Arms to hands"];

/// The direct checkpoints a derived one follows from, or none for a direct one.
pub fn derived_from(id: &str, two_key: bool) -> Vec<&'static str> {
    if id == HANG {
        return if two_key { vec![GAP] } else { GAP_IDS.to_vec() };
    }
    if id == ROLL && !two_key {
        return GAP_IDS.to_vec();
    }
    Vec::new()
}

/// The gap checkpoints of a mode, in lift order.
pub fn gap_ids(two_key: bool) -> &'static [&'static str] {
    if two_key { &[GAP] } else { &GAP_IDS }
}

/// Judges `reading` with forgiveness `f` and the gaps' inside gain `g`. The derived checkpoint
/// `without`, when given, has no effect on the channels.
pub fn judged(reading: &Reading, f: &Forgiveness, g: Real, without: &str) -> Judged {
    let mut j = Judged::default();
    let width = reading.width;
    // A body that lifts after the hands never led: hanging back replaces the gaps it would have
    // set (the path, and in the two-key mode every merged channel and the tempo).
    let devs: Vec<Real> = (0..reading.gaps.len())
        .map(|n| {
            if replaced(reading, n) {
                0.0
            } else {
                reading.gaps[n] - reading.targets[n]
            }
        })
        .collect();
    let path_dev = devs[0];
    let low_dev = if reading.two_key { devs[0] } else { devs[1] };
    let face_dev = if reading.two_key { devs[0] } else { devs[2] };
    let s = f.strength;
    let hung = if without == HANG { 0.0 } else { reading.hung };
    let ch = &mut j.channels;
    if reading.hung > 0.0 {
        ch.path_deg = HANG_PATH_DEG * hung * s;
        ch.face_deg = HANG_FACE_DEG * hung * s;
        ch.loft_deg = HANG_LOFT_DEG * hung * s;
        ch.low_point_m = HANG_LOW_POINT_M * hung * s;
    } else {
        ch.path_deg = gap_error(f, reading, path_dev, PATH_DEG_PER_MS, g);
    }
    if !reading.two_key && reading.hung == 0.0 && without != ROLL && reading.roll_dev < 0.0 {
        ch.path_deg += RUSHED_PATH_DEG_PER_ROLL
            * s
            * soft(
                f.band(reading.roll_dev, reading.roll_width),
                reading.roll_width,
            );
    }
    let face_k = if reading.two_key {
        TWO_KEY_FACE_DEG_PER_MS
    } else if face_dev > 0.0 {
        FACE_OPEN_DEG_PER_MS
    } else {
        FACE_CLOSE_DEG_PER_MS
    };
    ch.face_deg += FACE_FOLLOWS_PATH * ch.path_deg + gap_error(f, reading, face_dev, face_k, g);
    ch.low_point_m += gap_error(f, reading, low_dev, LOW_POINT_M_PER_MS, g);
    if !reading.two_key {
        // The two-key gap sets no loft: a cast's loft and a held lag's deloft would fly its slice
        // high and its hook low.
        ch.loft_deg += -gap_error(f, reading, low_dev, CAST_LOFT_DEG_PER_MS, g)
            - gap_error(f, reading, face_dev, FLIP_LOFT_DEG_PER_MS, g);
    }
    let roll_dev = if (reading.hung > 0.0 && reading.two_key) || without == ROLL {
        0.0
    } else {
        reading.roll_dev
    };
    let roll_w = reading.roll_width;
    ch.depth_m = if reading.two_key {
        -error(f, roll_dev, roll_w, DEPTH_M_PER_ROLL, ROLL_INSIDE_GAIN)
    } else {
        -f.priced(
            roll_dev,
            roll_w,
            DEPTH_M_PER_ROLL,
            r::ROLL_PRICE,
            ROLL_INSIDE_GAIN,
        )
    };
    ch.toe_m = f.error(reading.toe_ms, r::ORDER_WIDTH_MS, TOE_M_PER_MS)
        - f.error(reading.heel_ms, r::ORDER_WIDTH_MS, TOE_M_PER_MS);
    let (gap_price, roll_price) = if reading.two_key {
        (0.0, 0.0)
    } else {
        (r::GAP_PRICE_MS, r::ROLL_PRICE)
    };
    let mut past_gaps = 0.0;
    for &d in &devs {
        past_gaps += widths(f, d, width, gap_price);
    }
    let past_roll = widths(f, roll_dev, roll_w, roll_price);
    ch.speed_scale = 1.0
        / (1.0
            + s * (SPEED_LOSS_PER_ROLL_WIDTH * past_roll
                + SPEED_LOSS_PER_GAP_WIDTH * past_gaps
                + HANG_SPEED_LOSS * hung));
    judge_gaps(&mut j, reading, f, &devs);
    judge_takeaway(&mut j, reading, f);
    if !reading.two_key {
        judge_roll(&mut j, reading, f);
    }
    judge_hang(&mut j, reading);
    j
}

/// A gap's error: its cost inside priced at GAP_PRICE_MS in the four-key mode, at the window's own
/// width in the two-key mode.
fn gap_error(f: &Forgiveness, reading: &Reading, dev: Real, k: Real, g: Real) -> Real {
    if reading.two_key {
        error(f, dev, reading.width, k, g)
    } else {
        f.priced(dev, reading.width, k, r::GAP_PRICE_MS, g)
    }
}

/// A deviation's error in widths for the speed it costs: past the window in the window's widths,
/// and inside it in the price's when it has one (0: the window's own).
fn widths(f: &Forgiveness, dev: Real, width: Real, price: Real) -> Real {
    if price <= 0.0 {
        return f.shaped(dev, width).abs() / width;
    }
    let past = f.band(dev, width);
    past.abs() / width + (f.priced_shaped(dev, width, price) - past).abs() / price
}

/// The forgiveness's error with the soft band's cost inside the window `inside_gain` times the
/// scheme's gain past it.
fn error(f: &Forgiveness, dev: Real, width: Real, k: Real, inside_gain: Real) -> Real {
    let past = f.band(dev, width);
    f.strength * k * soft(past + inside_gain * (f.shaped(dev, width) - past), width)
}

/// True for the gap a body that never led replaces: the path gap, or the two-key mode's one gap.
pub fn replaced(reading: &Reading, n: usize) -> bool {
    reading.hung > 0.0 && (n == 0 || reading.two_key)
}

fn judge_gaps(j: &mut Judged, reading: &Reading, f: &Forgiveness, devs: &[Real]) {
    for (n, &dev) in devs.iter().enumerate() {
        let a = r::NAMES[reading.slots[n]];
        let b = r::NAMES[reading.slots[n + 1]];
        let held = reading.hands_held && reading.slots[n + 1] == r::HANDS;
        let name = if reading.two_key {
            "Body to hands"
        } else {
            GAP_NAMES[n]
        };
        let gap = reading.gaps[n];
        let target = reading.targets[n];
        let mut cp = point(
            gap_ids(reading.two_key)[n],
            name,
            gap,
            target,
            reading.plateau_ms,
        );
        cp.set_pure_window(
            r::pure_share(reading.two_key, f.level, n),
            reading.club_plateau_ms,
            true,
        );
        cp.text = format!(
            "{a} and {b} lifted {} ms apart; they want about {}",
            roundi(gap),
            roundi(target)
        );
        if gap < 0.0 {
            cp.text = format!("{b} lifted {} ms before {a}", roundi(-gap));
        } else if held {
            cp.text = "you never let go of the hands key".to_owned();
        }
        if replaced(reading, n) {
            // The body never led, so this gap has no window: the hang names the miss.
            cp.position = Real::NAN;
            j.checkpoints.push(cp);
            continue;
        }
        cp.position = f.position(dev, reading.width);
        let past = f.band(dev, reading.width) / reading.width;
        if past == 0.0 {
            j.checkpoints.push(cp);
            continue;
        }
        let short = past < 0.0;
        let (id, fix) = match (reading.two_key, n, short) {
            (_, 0, true) => (
                "OVER_THE_TOP",
                format!("Let the {a} lead: lift the {a} key a beat before the {b} key."),
            ),
            (false, 0, false) => (
                "DROPPED_INSIDE",
                "Lift the chest key sooner after the hips key.".to_owned(),
            ),
            (true, 0, false) => (
                "DROPPED_INSIDE",
                "Let go of the hands key sooner after the body key.".to_owned(),
            ),
            (false, 1, true) => (
                "EARLY_RELEASE",
                "Hold the arms key a beat longer after the chest key: that is the lag.".to_owned(),
            ),
            (false, 1, false) => (
                "STUCK",
                "Let the arms follow the chest sooner: lift the arms key sooner after the chest key."
                    .to_owned(),
            ),
            (false, 2, true) => (
                "FLIPPED",
                "Hold the hands key a beat after the arms key.".to_owned(),
            ),
            _ => (
                "LATE_RELEASE",
                format!("Let go of the hands key sooner after the {a} key."),
            ),
        };
        fault(
            j,
            cp,
            id,
            past.abs(),
            if short { "short" } else { "long" },
            fix,
            None,
        );
    }
}

/// The takeaway: the club goes back first. Its measured value is the larger of the toe and heel
/// sides, signed toward the toe.
fn judge_takeaway(j: &mut Judged, reading: &Reading, f: &Forgiveness) {
    let toe = f.band(reading.toe_ms, r::ORDER_WIDTH_MS) / r::ORDER_WIDTH_MS;
    let heel = f.band(reading.heel_ms, r::ORDER_WIDTH_MS) / r::ORDER_WIDTH_MS;
    let measured = if reading.toe_ms >= reading.heel_ms {
        reading.toe_ms
    } else {
        -reading.heel_ms
    };
    let mut cp = point(TAKEAWAY, "Takeaway", measured, 0.0, reading.order_ms);
    cp.position = measured / reading.order_ms;
    cp.set_pure_window(
        r::pure_share(reading.two_key, f.level, r::TAKEAWAY_PURE_INDEX),
        reading.club_order_ms,
        true,
    );
    let toe_text = format!(
        "the body went back {} ms before the club: off the toe",
        roundi(reading.toe_ms)
    );
    let mut heel_text = format!(
        "the arms went back {} ms before the club: off the heel",
        roundi(reading.heel_ms)
    );
    let mut heel_fix = "Press the hands key before the arms key: the club starts back first.";
    if reading.two_key {
        heel_text = format!(
            "the body key came only {} ms after the hands key: the body went back with the club, off the heel",
            roundi(r::LEAD_MIN_MS - reading.heel_ms)
        );
        heel_fix = "Let the club lead: press the body key well after the hands key.";
    }
    cp.text = if measured > 0.0 {
        toe_text.clone()
    } else if measured < 0.0 {
        heel_text.clone()
    } else {
        "the hands went back first".to_owned()
    };
    if toe > 0.0 {
        j.channels.add_fault(
            "BODY_FIRST",
            TAKEAWAY,
            toe,
            toe_text,
            "Start the takeaway with the hands key, the club, and the body last.".to_owned(),
        );
    }
    // Both ends of a four-key takeaway can miss at once: the second is a fault of the same
    // checkpoint.
    if heel > 0.0 && !(toe > 0.0 && reading.two_key) {
        let id = if reading.two_key {
            "SNATCHED"
        } else {
            "ARMS_FIRST"
        };
        j.channels
            .add_fault(id, TAKEAWAY, heel, heel_text, heel_fix.to_owned());
    }
    if !cp.inside() {
        cp.side = if cp.position > 0.0 {
            "body first"
        } else if reading.two_key {
            "snatched"
        } else {
            "arms first"
        };
        for fault in &j.channels.faults {
            if fault.checkpoint_id == TAKEAWAY && (fault.id == "BODY_FIRST") == (cp.position > 0.0)
            {
                cp.fix = fault.fix_text();
            }
        }
    }
    j.checkpoints.push(cp);
}

/// The roll, derived from the three gaps: from the first lift to the hands.
fn judge_roll(j: &mut Judged, reading: &Reading, f: &Forgiveness) {
    let rushed = f.band(reading.roll_dev, reading.roll_width) / reading.roll_width;
    let mut cp = point(
        ROLL,
        "The roll",
        reading.roll_ms,
        reading.roll_target_ms,
        reading.roll_plateau_ms,
    );
    cp.derived_from = derived_from(ROLL, false);
    cp.position = f.position(reading.roll_dev, reading.roll_width);
    cp.text = format!(
        "the roll took {} ms; it wants about {}",
        roundi(reading.roll_ms),
        roundi(reading.roll_target_ms)
    );
    if reading.roll_ms < r::TOGETHER_MS {
        cp.text = format!(
            "every key lifted at once; the roll wants about {} ms",
            roundi(reading.roll_target_ms)
        );
    }
    if rushed == 0.0 {
        j.checkpoints.push(cp);
        return;
    }
    let (id, side, fix) = if rushed < 0.0 {
        (
            "RUSHED",
            "rushed",
            "Roll the keys off more slowly, an even beat apart.",
        )
    } else {
        ("DECELERATED", "slow", "")
    };
    fault(j, cp, id, rushed.abs(), side, fix.to_owned(), None);
}

/// Hanging back, derived from the gaps: the first body key lifted after the hands, or never.
fn judge_hang(j: &mut Judged, reading: &Reading) {
    let first = r::NAMES[reading.slots[0]];
    let after = reading.lifts[reading.slots[0]] - reading.lifts[r::HANDS];
    let name = if reading.two_key {
        "The body leads"
    } else {
        "The hips lead"
    };
    let mut cp = point(HANG, name, after, 0.0, reading.delay_ms);
    cp.derived_from = derived_from(HANG, reading.two_key);
    cp.position = if reading.hung > 0.0 {
        1.0 + reading.hung
    } else {
        0.0
    };
    cp.text = if after <= 0.0 {
        format!("{first} lifted {} ms before the hands", roundi(-after))
    } else {
        format!("{first} lifted {} ms after the hands", roundi(after))
    };
    if reading.first_held {
        cp.text = format!("you held the {first} key through the ball");
    }
    if reading.hung == 0.0 {
        j.checkpoints.push(cp);
        return;
    }
    let how = if reading.first_held {
        format!("you held the {first} key through the ball")
    } else {
        format!("the {first} lifted after the hands")
    };
    let starts = if reading.two_key {
        "body starts"
    } else {
        "hips start"
    };
    fault(
        j,
        cp,
        "HANGING_BACK",
        1.0 + reading.hung,
        "hanging back",
        format!("Lift the {first} key first: the {starts} the downswing."),
        Some(format!("{how}: the {first} never led the downswing")),
    );
}

/// A checkpoint measured at `measured` ms against a window of `half` ms either side of `centre`.
fn point(
    id: &'static str,
    name: &'static str,
    measured: Real,
    centre: Real,
    half: Real,
) -> Checkpoint {
    Checkpoint {
        id,
        name,
        measured,
        unit: "ms",
        centre,
        half_width: half,
        ..Checkpoint::default()
    }
}

/// Names the fault a checkpoint's miss makes, on the channels and as the checkpoint's side and fix,
/// and records the checkpoint.
fn fault(
    j: &mut Judged,
    mut cp: Checkpoint,
    id: &'static str,
    size: Real,
    side: &'static str,
    fix: String,
    text: Option<String>,
) {
    let text = text.unwrap_or_else(|| cp.text.clone());
    j.channels.add_fault(id, cp.id, size, text, fix);
    cp.side = side;
    cp.fix = j.channels.faults[j.channels.faults.len() - 1].fix_text();
    j.checkpoints.push(cp);
}
