use std::{path::Path, sync::Arc};

use golf_sim::{
    console::{
        Console,
        command::{Command, Input},
        view::Phase,
    },
    hole::Hole,
    range::{Range, setup::RangeSetup},
    records::hole::Entry,
    setup::{HoleSetup, Mode, Profile},
};
use golf_sim_base::{
    Seed,
    variant::{Dict, Variant},
};
use golf_sim_course::course::Course;
use golf_sim_stroke::address::Forgiveness;

fn course() -> Arc<Course> {
    Course::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/courses/test-course"))
        .unwrap()
}

fn setup_text(forgiveness: &str) -> String {
    format!(
        r#"{{"calibrations":{{}},"forgiveness":"{forgiveness}","format":"swing-setup/1","guide":false,"pointer":"Mouse","style":"meter"}}"#
    )
}

/// A console on the test course's first hole at `mode`, with the meter at `forgiveness`, or no
/// swing setup.
fn console(mode: Mode, forgiveness: Option<&str>) -> Console {
    let course = course();
    let mut setup = HoleSetup::standard(&course, 1, Seed(1));
    setup.settings.info_mode = mode;
    let profile = Profile {
        settings: setup.settings,
        starter_choice_made: true,
        ..Profile::default()
    };
    let mut console = Console::new(Hole::start(course, setup).unwrap(), profile);
    console.advance(250_000).unwrap();
    if let Some(forgiveness) = forgiveness {
        console
            .handle(Command::new(
                250_000,
                Input::SwingSetup(setup_text(forgiveness)),
            ))
            .unwrap();
    }
    console
}

/// Presses the meter on its mark and the ring 30 ms late. Returns the meter's ring half-widths.
fn swing(console: &mut Console, start: i64) -> (f64, f64) {
    console
        .handle(Command::new(start, Input::SwingPress))
        .unwrap();
    let meter = console.view(start).stroke.meter.unwrap();
    let windows = (meter.window_early_s, meter.window_late_s);
    let top = start + (meter.target_power / meter.meter_rate_per_s * 1e6).round() as i64;
    console
        .handle(Command::new(top, Input::SwingPress))
        .unwrap();
    let ring = console.view(top).stroke.meter.unwrap().ring_s;
    let impact = top + (ring * 1e6).round() as i64 + 30_000;
    console
        .handle(Command::new(impact, Input::SwingPress))
        .unwrap();
    assert_eq!(console.view(impact).stroke.phase, Phase::Watch);
    windows
}

fn first_swing(console: &Console) -> Dict {
    let Some(Entry::Stroke(stroke)) = console.hole().record().entries.first() else {
        panic!("expected a stroke");
    };
    stroke.swing.clone()
}

/// The meter is judged at the swing setup's forgiveness, and a pressed stroke at another than
/// the level's names it in its entry, so the record replays to the same execution.
#[test]
fn the_meter_plays_at_the_setups_forgiveness_and_its_record_replays() {
    let (club, _) = swing(&mut console(Mode::Easy, None), 500_000);
    for (name, forgiveness) in [
        ("Casual", Forgiveness::Casual),
        ("Championship", Forgiveness::Championship),
    ] {
        let mut console = console(Mode::Easy, Some(name));
        let (early, _) = swing(&mut console, 500_000);
        assert!(
            (early / club - forgiveness.meter_window_s() / Forgiveness::Club.meter_window_s())
                .abs()
                < 1e-9,
            "{name}: the ring's window is the setup's: {early} against Club's {club}"
        );
        let entry = first_swing(&console);
        assert_eq!(
            entry.get("forgiveness"),
            Some(&Variant::from(name)),
            "{name}: the entry keeps it"
        );
        let bytes = console.hole().record().to_bytes().unwrap();
        let resumed = Hole::resume(course(), &bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            resumed.record().entries.len(),
            1,
            "{name}: the stroke replays"
        );
    }
}

/// At the level's own forgiveness, with a setup or without one, the entry holds no key, so
/// records are written as before.
#[test]
fn a_stroke_at_the_levels_forgiveness_writes_no_key() {
    for (mode, setup) in [
        (Mode::Easy, None),
        (Mode::Easy, Some("Club")),
        (Mode::Tour, Some("Championship")),
    ] {
        let mut console = console(mode, setup);
        swing(&mut console, 500_000);
        assert!(
            first_swing(&console).get("forgiveness").is_none(),
            "{mode:?} {setup:?}"
        );
    }
}

/// The range's meter takes the setup's forgiveness too.
#[test]
fn the_ranges_meter_takes_the_setups_forgiveness() {
    let early = |forgiveness: Option<&str>| {
        let mut range = Range::new(RangeSetup::new(Seed(1)), Profile::default());
        if let Some(forgiveness) = forgiveness {
            range.handle(Command::new(
                250_000,
                Input::SwingSetup(setup_text(forgiveness)),
            ));
        }
        range.handle(Command::new(500_000, Input::SwingPress));
        range.view(500_000).stroke.meter.unwrap().window_early_s
    };
    let ratio = early(Some("Casual")) / early(None);
    let want = Forgiveness::Casual.meter_window_s() / Forgiveness::Club.meter_window_s();
    assert!((ratio - want).abs() < 1e-9, "{ratio} against {want}");
}

/// The key is per stroke: a setup changed during the hole leaves the first stroke's key and gives
/// the next none, and the record replays both.
#[test]
fn a_setup_changed_during_the_hole_keeps_each_strokes_forgiveness() {
    let mut console = console(Mode::Easy, Some("Casual"));
    swing(&mut console, 500_000);
    let rest = 60_000_000;
    console.advance(rest).unwrap();
    console
        .handle(Command::new(rest, Input::SwingSetup(setup_text("Club"))))
        .unwrap();
    let strokes = |console: &Console| -> Vec<Option<Variant>> {
        console
            .hole()
            .record()
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Stroke(stroke) => Some(stroke.swing.get("forgiveness").cloned()),
                Entry::Decision(_) => None,
            })
            .collect()
    };
    let mut t = rest + 1_000_000;
    while console.view(t).stroke.phase != Phase::Address {
        t += 1_000_000;
        console.advance(t).unwrap();
    }
    swing(&mut console, t + 100_000);
    assert_eq!(
        strokes(&console),
        vec![Some(Variant::from("Casual")), None],
        "each stroke keeps its own"
    );
    let bytes = console.hole().record().to_bytes().unwrap();
    let resumed = Hole::resume(course(), &bytes).unwrap();
    assert_eq!(
        resumed.record().entries.len(),
        console.hole().record().entries.len()
    );
}

/// A forgiveness the build does not name is refused: the record's checks, which writing and
/// reading share, name the key.
#[test]
fn an_unknown_forgiveness_is_refused() {
    let mut console = console(Mode::Easy, Some("Casual"));
    swing(&mut console, 500_000);
    let mut record = console.hole().record().clone();
    let Some(Entry::Stroke(stroke)) = record.entries.first_mut() else {
        panic!("expected a stroke");
    };
    *stroke.swing.get_mut("forgiveness").unwrap() = Variant::from("Hard");
    let error = record.to_bytes().expect_err("refused");
    assert!(
        format!("{error:?}").contains("swing.forgiveness"),
        "{error:?}"
    );
}
