use std::path::Path;

use golf_sim::{
    console::{
        EventKind,
        command::{Command, Input},
        view::Phase,
    },
    range::{Range, setup::RangeSetup},
    setup::Profile,
};
use golf_sim_base::{Seed, corpus, variant::Variant};
use golf_sim_stroke::played::Played;
use golf_sim_testkit::reference_records::{ReferenceEntry, decode_hole};

/// The first recorded tape of `style` in the reference's scheme holes, its stamps as commands
/// from `t0`.
fn stamps(style: &str, t0: i64) -> Vec<Command> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/records/scheme_holes/fixture.bin");
    let fixture = corpus::read(&path).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected cases");
    };
    let case = cases
        .items
        .iter()
        .map(|case| case.as_dict().unwrap())
        .find(|case| {
            case.get("id")
                .and_then(Variant::as_str)
                .is_some_and(|id| id.starts_with(&format!("{style}/")))
        })
        .unwrap();
    let Some(Variant::Dict(output)) = case.get("output") else {
        panic!("expected an output");
    };
    let Some(Variant::PackedByteArray(bytes)) = output.get("record") else {
        panic!("expected a record");
    };
    let reference = decode_hole(bytes, "test-course").unwrap();
    let ReferenceEntry::Stroke(facts) = &reference.entries[0] else {
        panic!("expected a stroke");
    };
    let Played::Scheme(swing) = &facts.played else {
        panic!("expected a scheme stroke");
    };
    swing
        .tape
        .stamps
        .iter()
        .map(|stamp| {
            let (kind, code, raw) = stamp.parts();
            Command::new(
                stamp.usec - swing.tape.start_usec + t0,
                Input::SwingInput { kind, code, raw },
            )
        })
        .collect()
}

/// A range whose session swings `style`, calibrated past its practice swings.
fn range_in(style: &str) -> Range {
    let mut range = Range::new(RangeSetup::new(Seed(1)), Profile::default());
    let text = format!(
        r#"{{"calibrations":{{"{style}/mouse":"{{\"extra\":{{}},\"pointer\":0,\"px_per_unit\":400.0,\"swings\":5}}"}},"forgiveness":"Club","format":"swing-setup/1","guide":false,"pointer":"Mouse","style":"{style}"}}"#
    );
    range.handle(Command::new(250_000, Input::SwingSetup(text)));
    range
}

/// A scheme swing plays on the range as on a hole: the swing key steps in, the lane and pointer
/// stamps swing, and the ball goes into the history under the style's name.
#[test]
fn a_scheme_swing_plays_a_ball_on_the_range() {
    for style in ["rolled_chord", "weighted_club"] {
        let mut range = range_in(style);
        range.handle(Command::new(500_000, Input::SwingPress));
        assert_eq!(
            range.view(500_000).stroke.phase,
            Phase::Swing,
            "{style}: steps in"
        );
        let mut kinds = Vec::new();
        let mut last = 0;
        for command in stamps(style, 600_000) {
            last = command.time_usec;
            kinds.extend(range.handle(command).into_iter().map(|event| event.kind));
        }
        kinds.extend(range.advance(last + 1_000_000).into_iter().map(|e| e.kind));
        assert!(kinds.contains(&EventKind::Impact), "{style}: {kinds:?}");
        let view = range.view(last + 1_000_000);
        assert_eq!(view.range.history.len(), 1, "{style}: one ball");
        let mark = &view.range.history[0];
        assert_eq!(mark.style_id, style);
        assert!(mark.carry.x > 20.0, "{style}: {mark:?}");
        // The range's card coaches: a named miss comes with its words.
        let report = view.stroke.report.as_ref().unwrap();
        assert_eq!(
            report.miss_name.is_empty(),
            report.miss_text.is_empty(),
            "{style}: {report:?}"
        );
    }
}

/// With no swing setup the range plays the meter, and its marks say so.
#[test]
fn a_meter_ball_names_the_meter() {
    let mut range = Range::new(RangeSetup::new(Seed(1)), Profile::default());
    range.handle(Command::new(1_000_000, Input::SwingPress));
    assert_eq!(range.view(1_000_000).stroke.phase, Phase::Swing);
    let meter = range.view(1_000_000).stroke.meter.unwrap();
    let top = 1_000_000 + (meter.target_power / meter.meter_rate_per_s * 1e6).round() as i64;
    range.handle(Command::new(top, Input::SwingPress));
    let ring = range.view(top).stroke.meter.unwrap().ring_s;
    let impact = top + (ring * 1e6).round() as i64;
    range.handle(Command::new(impact, Input::SwingPress));
    assert_eq!(range.view(impact).range.history[0].style_id, "meter");
}

/// Plays the style's reference tape from `t0` and returns the time the swing is surely over.
fn swing_tape(range: &mut Range, style: &str, t0: i64) -> i64 {
    let mut last = t0;
    for command in stamps(style, t0) {
        last = command.time_usec;
        range.handle(command);
    }
    let over = last + 6_000_000;
    range.advance(over);
    over
}

/// On the range the practice key stands: every swing is a practice swing that plays no ball,
/// until the key is pressed again, which steps out of a swing not yet begun. The swing key then
/// plays a ball.
#[test]
fn the_ranges_practice_key_stands_until_it_is_pressed_again() {
    let style = "weighted_club";
    let mut range = range_in(style);
    range.handle(Command::new(500_000, Input::Practice));
    let view = range.view(500_000);
    assert_eq!(view.stroke.phase, Phase::Swing);
    assert!(view.stroke.practising, "the practice key stands");
    let mut t = 600_000;
    for n in 0..2 {
        t = swing_tape(&mut range, style, t);
        let view = range.view(t);
        assert!(
            view.range.history.is_empty(),
            "practice swing {n} plays no ball"
        );
        assert_eq!(
            view.stroke.phase,
            Phase::Swing,
            "practice swing {n}: the next steps in"
        );
        assert!(
            view.stroke.practising,
            "practice swing {n}: still practising"
        );
    }
    range.handle(Command::new(t, Input::Practice));
    let view = range.view(t);
    assert_eq!(view.stroke.phase, Phase::Address, "the key again steps out");
    assert!(!view.stroke.practising);
    range.handle(Command::new(t + 100_000, Input::SwingPress));
    swing_tape(&mut range, style, t + 200_000);
    assert_eq!(
        range.view(t + 7_000_000).range.history.len(),
        1,
        "the swing key plays a ball"
    );
}

fn demo_key(range: &mut Range, time_usec: i64, key: i64) -> Vec<EventKind> {
    range
        .handle(Command::new(time_usec, Input::SwingDemo(key)))
        .into_iter()
        .map(|event| event.kind)
        .collect()
}

const IDEAL: i64 = 0;
const NEXT: i64 = 1;
const SLOW: i64 = 2;
const STOP: i64 = 3;
const ONCE: i64 = 4;

/// The range's demo player plays the style's demos at address on a clock of its own: the ideal
/// first, its ball in flight and then its card, again and again, and never a ball of the
/// player's. The next key steps through the named misses, the slow key slows the swing up to the
/// ball, and the stop key ends it.
#[test]
fn the_demo_player_plays_the_styles_demos_at_address() {
    let mut range = range_in("weighted_club");
    assert!(demo_key(&mut range, 500_000, IDEAL).is_empty());
    let line = range.view(500_000).stroke.demo_line;
    assert!(
        line.starts_with("Demo 1 of ") && line.ends_with(": ideal swing, real speed"),
        "{line}"
    );
    let mut flew = None;
    let mut carded = None;
    for n in 1..80 {
        let t = 500_000 + n * 50_000;
        range.advance(t);
        let view = range.view(t);
        assert_eq!(view.stroke.phase, Phase::Address);
        if flew.is_none() && view.stroke.playback.is_some() {
            flew = Some(t);
        }
        if carded.is_none() && view.stroke.report.is_some() {
            carded = Some(t);
        }
    }
    let (flew, carded) = (
        flew.expect("the ball flies"),
        carded.expect("the card shows"),
    );
    assert!(
        carded - flew >= 450_000,
        "the card shows after the ball: {flew} {carded}"
    );
    let view = range.view(4_500_000);
    assert!(
        view.range.history.is_empty(),
        "a demo plays no ball of the player's"
    );
    // It plays again 3 s after its ball, and its ball flies again.
    range.advance(flew + 3_100_000);
    assert!(range.view(flew + 3_100_000).stroke.playback.is_none());
    range.advance(flew + 3_000_000 + (flew - 500_000) + 100_000);
    assert!(
        range
            .view(flew + 3_000_000 + (flew - 500_000) + 100_000)
            .stroke
            .playback
            .is_some()
    );

    let t = 10_000_000;
    demo_key(&mut range, t, NEXT);
    let line = range.view(t).stroke.demo_line;
    assert!(
        line.starts_with("Demo 2 of ") && !line.contains("ideal"),
        "{line}"
    );
    demo_key(&mut range, t, SLOW);
    assert!(
        range
            .view(t)
            .stroke
            .demo_line
            .ends_with("4x slower up to the ball")
    );
    demo_key(&mut range, t, STOP);
    assert!(range.view(t).stroke.demo_line.is_empty());
}

/// The ideal key stops the ideal while it plays. The once key plays the ideal once, and the swing
/// key ends a demo.
#[test]
fn the_ideal_key_stops_the_ideal_and_the_once_key_plays_it_once() {
    let mut range = range_in("rolled_chord");
    demo_key(&mut range, 500_000, IDEAL);
    assert!(!range.view(500_000).stroke.demo_line.is_empty());
    demo_key(&mut range, 600_000, IDEAL);
    assert!(range.view(600_000).stroke.demo_line.is_empty(), "stopped");

    demo_key(&mut range, 700_000, ONCE);
    assert!(!range.view(700_000).stroke.demo_line.is_empty());
    range.advance(20_000_000);
    assert!(
        range.view(20_000_000).stroke.demo_line.is_empty(),
        "over once played"
    );

    demo_key(&mut range, 21_000_000, IDEAL);
    range.handle(Command::new(21_100_000, Input::SwingPress));
    let view = range.view(21_100_000);
    assert_eq!(view.stroke.phase, Phase::Swing);
    assert!(
        view.stroke.demo_line.is_empty(),
        "the swing key ends the demo"
    );
}

/// The meter's demos are not ported, so its demo key is refused, as on a hole.
#[test]
fn the_meters_demo_key_is_refused() {
    let mut range = Range::new(RangeSetup::new(Seed(1)), Profile::default());
    assert_eq!(
        demo_key(&mut range, 500_000, IDEAL),
        vec![EventKind::Refused]
    );
    assert!(range.view(500_000).stroke.demo_line.is_empty());
}
