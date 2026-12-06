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
