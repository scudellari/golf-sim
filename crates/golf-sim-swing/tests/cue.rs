//! The timing cue: its moments come from the scheme's own targets, a rhythm lays every input on
//! its moment, the card's line reads the judged gaps, and polling the cue changes no swing's
//! judging.

use golf_sim_base::Real;
use golf_sim_swing::scheme::{
    self, OVERRUN_USEC, Scheme,
    checkpoint::Checkpoint,
    cue::{Cue, Step, TimingReading},
    forgiveness::Level,
    rolled_chord::{
        TWO_KEY_ID, judge,
        reading::{BODY, HANDS},
        tapes::{self, Times},
    },
    tape::{Calibration, SchemeSpec, Tape},
};

const DRIVER_PACE: Real = 1.15;

fn two_key() -> scheme::Style {
    scheme::find(TWO_KEY_ID).unwrap()
}

fn driver_head(level: Level) -> Tape {
    let spec = SchemeSpec {
        pace_scale: DRIVER_PACE,
        ..SchemeSpec::default()
    };
    two_key().head(spec, level, Calibration::default(), 0)
}

/// A two-key swing: hands down at 200 ms, body down `wind` later, body up `hold` after that, and
/// hands up `gap` after the body.
fn swing(head: &Tape, wind: Real, hold: Real, gap: Real) -> Tape {
    let body_down = 200.0 + wind;
    tapes::roll_tape(
        head,
        "probe",
        &Times::of(&[(HANDS, 200.0), (BODY, body_down)]),
        &Times::of(&[(BODY, body_down + hold), (HANDS, body_down + hold + gap)]),
        &[],
        0,
        0,
    )
}

fn replayed(tape: &Tape) -> Box<dyn Scheme> {
    scheme::replay(tape).unwrap()
}

fn checkpoint<'a>(checkpoints: &'a [Checkpoint], id: &str) -> &'a Checkpoint {
    checkpoints.iter().find(|cp| cp.id == id).unwrap()
}

const LEVELS: [Level; 3] = [Level::Casual, Level::Club, Level::Championship];

#[test]
fn the_cue_is_the_schemes_own_target_gap() {
    for level in LEVELS {
        for wind in [300.0, 800.0, 1300.0] {
            let tape = swing(&driver_head(level), wind, 700.0, 100.0);
            let s = replayed(&tape);
            let result = s.result(&[]).unwrap();
            let gap = checkpoint(&result.checkpoints, judge::GAP);
            let cue = s.cue_at(s.impact_usec()).unwrap();
            let body_down = tape.start_usec + (200.0 + wind) as i64 * 1000;
            assert_eq!(cue.steps.len(), 2);
            assert_eq!(
                cue.known_usec, body_down,
                "{level:?} at {wind} ms: the targets are known at the body press"
            );
            assert!(
                (cue.steps[1].after_usec as Real / 1000.0 - gap.centre).abs() < 0.001,
                "{level:?} at {wind} ms: the hands are due the judge's target after the body, {} against {}",
                cue.steps[1].after_usec,
                gap.centre
            );
            assert_eq!(cue.beat_usec, cue.steps[1].after_usec);
            assert_eq!(
                cue.steps[0].heard_usec, tape.stamps[2].usec,
                "each step hears its own lift"
            );
            assert_eq!(cue.steps[1].heard_usec, tape.stamps[3].usec);
            assert_eq!(cue.steps[1].checkpoint_id, judge::GAP);
            assert!(
                cue.wind
                    .iter()
                    .all(|press| !press.edge_up && press.heard_usec >= 0)
            );
            assert_eq!(
                cue.wind.iter().map(|press| press.name).collect::<Vec<_>>(),
                ["hands", "body"],
                "the wind's presses in the order they came"
            );
        }
        let short = replayed(&swing(&driver_head(level), 300.0, 700.0, 100.0));
        assert_eq!(
            short.cue_at(short.impact_usec()).unwrap().steps[1].after_usec,
            172_500,
            "{level:?}: a short wind's driver wants the hands 172.5 ms after the body"
        );
    }
    let head = driver_head(Level::Club);
    let t = swing(&head, 400.0, 700.0, 100.0);
    let mut wound = two_key().make(&head);
    wound.feed(t.stamps[0]);
    assert!(
        wound.cue_at(t.stamps[0].usec + 100_000).is_none(),
        "before the body goes down the cue is not known"
    );
    wound.feed(t.stamps[1]);
    let known = wound.cue_at(t.stamps[1].usec).unwrap();
    assert_eq!(
        known.steps[0].heard_usec, -1,
        "once it is down, nothing is lifted yet"
    );
    assert!(
        wound.cue_at(t.stamps[1].usec - 1).is_none(),
        "a press after the instant is not heard"
    );
}

#[test]
fn weighted_club_has_no_cue() {
    let style = scheme::find("weighted_club").unwrap();
    let head = style.head(
        SchemeSpec::default(),
        Level::Club,
        Calibration::default(),
        0,
    );
    let tape = &style.make(&head).demos(None)[0];
    let s = replayed(tape);
    assert!(!s.cues());
    assert!(s.cue_at(s.impact_usec()).is_none());
    assert!(two_key().make(&head).cues());
}

#[test]
fn a_rhythm_plays_every_input_on_its_moment() {
    let cue = Cue {
        known_usec: 1_000_000,
        beat_usec: 172_000,
        wind: vec![
            Step {
                lane: 1,
                edge_up: false,
                heard_usec: 600_000,
                ..Step::default()
            },
            Step {
                lane: 0,
                edge_up: false,
                heard_usec: 1_000_000,
                ..Step::default()
            },
        ],
        steps: vec![
            Step {
                lane: 0,
                heard_usec: 1_400_000,
                ..Step::default()
            },
            Step {
                lane: 1,
                after_usec: 172_000,
                ..Step::default()
            },
        ],
        rhythm: false,
    };
    assert_eq!(cue.lead_usec(), 1_688_000, "three counts and the lead beat");
    assert_eq!(cue.end_usec(), -1, "the last input has not come");
    assert_eq!(
        cue.steps[1].due_usec(&cue.steps[0]),
        1_572_000,
        "due after the real lift"
    );
    assert_eq!(cue.steps[0].due_usec(&cue.wind[0]), 600_000);
    let mut unheard = cue.steps[0].clone();
    unheard.heard_usec = -1;
    assert_eq!(
        cue.steps[1].due_usec(&unheard),
        -1,
        "nothing is due before the lift before it"
    );
    let rhythm = cue.as_rhythm(5_000_000);
    assert!(rhythm.rhythm);
    assert_eq!(
        rhythm.wind.iter().map(|w| w.heard_usec).collect::<Vec<_>>(),
        [5_000_000, 5_400_000],
        "the wind as heard, its first press at the start"
    );
    assert_eq!(rhythm.known_usec, 5_400_000);
    assert_eq!(
        rhythm
            .steps
            .iter()
            .map(|s| s.heard_usec)
            .collect::<Vec<_>>(),
        [6_088_000, 6_260_000],
        "the lead on its beat and the hands on their target"
    );
    assert_eq!(rhythm.end_usec(), 6_260_000);
}

#[test]
fn the_card_gives_the_gap_against_its_target() {
    let s = replayed(&swing(&driver_head(Level::Club), 300.0, 700.0, 82.0));
    let result = s.result(&[]).unwrap();
    let cue = s.cue_at(result.impact_usec);
    let reading = TimingReading::of(cue.as_ref(), &result.checkpoints, result.impact_usec).unwrap();
    assert_eq!(reading.line(), "body to hands 82 ms, want 172");
    assert_eq!(reading.swing_usec, result.impact_usec);
    assert!(
        (reading.gaps[0].off_ms() + 90.5).abs() < 1.0,
        "{:?}",
        reading.gaps[0]
    );
    assert!(
        TimingReading::of(None, &result.checkpoints, result.impact_usec).is_none(),
        "no cue, no reading"
    );
}

/// Every scheme style's examples and demos, judged with no cue asked for, then fed a stamp at a
/// time with the cue read between every two stamps, judge to the same bits.
#[test]
fn a_swing_judges_the_same_with_the_cue_read() {
    let mut count = 0;
    for style in scheme::styles() {
        let probe = style.make(&style.head(
            SchemeSpec::default(),
            Level::Club,
            Calibration::default(),
            0,
        ));
        let mut tapes = probe.examples();
        tapes.extend(probe.demos(None));
        for tape in tapes {
            let off = replayed(&tape).result(&[]).unwrap();
            let mut on = style.make(&tape.head());
            for &stamp in &tape.stamps {
                for at in [stamp.usec - 4000, stamp.usec - 1] {
                    on.advance(at);
                    let _ = on.cue_at(at);
                }
                on.feed(stamp);
                on.advance(stamp.usec);
                let _ = on.cue_at(stamp.usec);
            }
            on.advance(tape.last_usec() + OVERRUN_USEC);
            let on = on.result(&[]).unwrap();
            assert_eq!(
                format!("{on:?}"),
                format!("{off:?}"),
                "{} '{}' judges the same",
                style.id,
                tape.note
            );
            count += 1;
        }
    }
    assert!(count > 20, "{count} tapes judged both ways");
}
