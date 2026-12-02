use std::path::Path;

use golf_sim::{
    console::{
        Console, EventKind, PreviewJob,
        command::{Command, Input},
        view::Phase,
    },
    hole::Hole,
    records::hole::{Entry, HoleRecord},
    setup::{HoleSetup, Mode},
};
use golf_sim_base::{Seed, variant::Variant};
use golf_sim_course::course::Course;
use golf_sim_stroke::address::Setting;

fn console(mode: Mode) -> Console {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let mut setup = HoleSetup::standard(&course, 1, Seed(1));
    setup.settings.info_mode = mode;
    Console::new(Hole::start(course, setup).unwrap())
}

fn press(console: &mut Console, time_usec: i64) -> Vec<EventKind> {
    console
        .handle(Command::new(time_usec, Input::SwingPress))
        .unwrap()
        .into_iter()
        .map(|event| event.kind)
        .collect()
}

#[test]
fn a_pressed_stroke_replays_from_its_presses_and_its_address_start() {
    let mut console = console(Mode::Tour);
    console
        .handle(Command::new(
            1_000_000,
            Input::Adjust {
                setting: Setting::SwingLength,
                steps: -2,
                big: false,
            },
        ))
        .unwrap();
    assert_eq!(press(&mut console, 1_400_000), [EventKind::PhaseChanged]);
    assert_eq!(console.view(1_400_000).phase, Phase::Swing);
    press(&mut console, 2_300_000);
    let ring = console.view(2_300_000).meter.unwrap().ring_s;
    let impact = 2_300_000 + (ring * 1e6).round() as i64;
    assert_eq!(
        press(&mut console, impact),
        [EventKind::Impact, EventKind::PhaseChanged]
    );
    assert_eq!(console.view(impact).phase, Phase::Watch);

    let record = console.hole().record();
    let Some(Entry::Stroke(stroke)) = record.entries.last() else {
        panic!("expected a stroke entry");
    };
    assert_eq!(stroke.address_usec, Some(1_000_000));
    assert_eq!(
        stroke.facts.gust_time_s,
        (stroke.facts.execution.impact_usec - 1_000_000) as f64 / 1e6
    );
    assert_eq!(
        stroke.swing.get("presses"),
        Some(&Variant::Array(golf_sim_base::variant::Array::new(vec![
            1_400_000_i64.into(),
            2_300_000_i64.into(),
            impact.into(),
        ])))
    );
    let bytes = record.to_bytes().unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let resumed = Hole::resume(course, &bytes).unwrap();
    assert_eq!(resumed.record(), record);
    assert!(HoleRecord::from_bytes(&bytes).is_ok());
}

#[test]
fn the_preview_falls_due_once_a_change_has_rested() {
    let mut console = console(Mode::Tour);
    console.defer_previews(true);
    console.advance(1_000_000).unwrap();
    assert_eq!(console.pending_previews(), [PreviewJob::Preview]);
    console.finish_preview(PreviewJob::Preview);
    console
        .handle(Command::new(2_000_000, Input::AimTurn(0.01)))
        .unwrap();
    console.advance(2_149_999).unwrap();
    assert!(console.pending_previews().is_empty());
    console.advance(2_150_000).unwrap();
    assert_eq!(console.pending_previews(), [PreviewJob::Preview]);
}

#[test]
fn the_caddie_plan_is_taken_up_when_it_comes_back() {
    let mut console = console(Mode::Easy);
    console.defer_previews(true);
    let before = console.view(0);
    assert!(before.planning);
    assert_eq!(console.pending_previews()[0], PreviewJob::Plan);
    console.finish_preview(PreviewJob::Plan);
    let after = console.view(0);
    assert!(!after.planning);
    let plan = console.hole().plan().unwrap();
    assert_eq!(after.address.club, plan.club);
    assert_eq!(after.address.address, plan.address);

    let mut console = self::console(Mode::Easy);
    console.defer_previews(true);
    console
        .handle(Command::new(
            10,
            Input::Adjust {
                setting: Setting::Stance,
                steps: 1,
                big: false,
            },
        ))
        .unwrap();
    assert!(!console.view(10).planning, "the player's choice wins");
}

#[test]
fn a_command_reads_from_the_references_fields() {
    let fields = golf_sim_base::variant::Dict::new(vec![
        ("kind".into(), 3_i64.into()),
        ("time_usec".into(), 250_000_i64.into()),
        ("index".into(), 5_i64.into()),
        ("steps".into(), (-1_i64).into()),
        ("big".into(), Variant::Bool(true)),
        ("amount".into(), 0.0.into()),
    ]);
    assert_eq!(
        Command::from_dict(&fields).unwrap(),
        Command::new(
            250_000,
            Input::Adjust {
                setting: Setting::SwingLength,
                steps: -1,
                big: true,
            }
        )
    );
}
