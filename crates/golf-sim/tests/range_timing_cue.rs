//! The range's timing cue: the view carries a style's cue through the swing and the listen key's
//! rhythm at address, a judged swing gives a `Timed` event and the card's line, and a hole has
//! none of it.

use golf_sim::{
    console::{
        Console, Event, EventKind,
        command::{Command, Input},
        view::Phase,
    },
    hole::Hole,
    range::{Range, setup::RangeSetup},
    setup::{HoleSetup, Mode, Profile},
    swing::scheme::cue::Cue,
};
use golf_sim_base::Seed;
use golf_sim_course::course::Course;

/// The two-key lanes in the scheme's lane order.
const BODY_LANE: i64 = 0;
const HANDS_LANE: i64 = 1;
const KEY_DOWN: i64 = 1;
const KEY_UP: i64 = 2;

fn setup_text(style: &str) -> String {
    format!(
        r#"{{"calibrations":{{}},"forgiveness":"Club","format":"swing-setup/1","guide":false,"pointer":"Mouse","style":"{style}"}}"#
    )
}

/// A range in `style` with the driver in hand.
fn range_in(style: &str) -> Range {
    let mut range = Range::new(RangeSetup::new(Seed(1)), Profile::default());
    range.handle(Command::new(0, Input::SwingSetup(setup_text(style))));
    range.handle(Command::new(1000, Input::Club(0)));
    range
}

fn key(time_usec: i64, kind: i64, lane: i64) -> Command {
    Command::new(
        time_usec,
        Input::SwingInput {
            kind,
            code: lane,
            raw: golf_sim_base::Vec2::ZERO,
        },
    )
}

/// The two-key motion from a stepped-in golfer at `t0`: the hands down, the body down `wind_ms`
/// later, a hold, the body up, and the hands up `gap_ms` after it. Then the range runs a second
/// on. Returns its events.
fn two_key_motion(range: &mut Range, t0: i64, gap_ms: f64, wind_ms: f64) -> Vec<Event> {
    let at = |ms: f64| t0 + (ms * 1000.0).round() as i64;
    let mut events = Vec::new();
    for (ms, kind, lane) in [
        (200.0, KEY_DOWN, HANDS_LANE),
        (200.0 + wind_ms, KEY_DOWN, BODY_LANE),
        (900.0 + wind_ms, KEY_UP, BODY_LANE),
        (900.0 + wind_ms + gap_ms, KEY_UP, HANDS_LANE),
    ] {
        events.extend(range.handle(key(at(ms), kind, lane)));
    }
    for k in 0..60 {
        events.extend(range.advance(at(900.0 + wind_ms + gap_ms) + k * 16_667));
    }
    events
}

fn first(events: &[Event], kind: EventKind) -> Option<&Event> {
    events.iter().find(|event| event.kind == kind)
}

fn rhythm_at(range: &Range, t: i64) -> Option<Cue> {
    range.view(t).stroke.swing_cue
}

#[test]
fn the_listen_key_plays_the_whole_two_key_pattern_at_the_target_spacing() {
    let mut range = range_in("rolled_chord_two_key");
    let t = 2_000_000;
    assert!(range.handle(Command::new(t, Input::SwingListen)).is_empty());
    let cue = rhythm_at(&range, t).expect("the listen key gives a rhythm at address");
    assert!(cue.rhythm);
    let wind: Vec<_> = cue.wind.iter().map(|w| (w.lane, w.heard_usec)).collect();
    assert_eq!(wind.len(), 2);
    assert_eq!(
        wind[0],
        (HANDS_LANE, t + 400_000),
        "the hands go down first"
    );
    assert_eq!(wind[1].0, BODY_LANE);
    assert!(
        wind[1].1 - wind[0].1 >= 250_000,
        "and the body a real wind later"
    );
    assert_eq!(cue.known_usec, wind[1].1);
    assert_eq!(
        cue.steps[0].heard_usec,
        cue.known_usec + 4 * cue.beat_usec,
        "the body lifts on the count-in's fourth beat"
    );
    assert_eq!(
        cue.steps[1].heard_usec - cue.steps[0].heard_usec,
        cue.steps[1].after_usec,
        "and the hands on their target after it"
    );
    assert_eq!(cue.beat_usec, cue.steps[1].after_usec);

    let t1 = cue.end_usec() + 2_000_000;
    range.handle(Command::new(t1, Input::Practice));
    let wind_ms = (wind[1].1 - wind[0].1) as f64 / 1000.0;
    let events = two_key_motion(&mut range, t1, 150.0, wind_ms);
    let timed = first(&events, EventKind::Timed).expect("a practice swing is timed");
    let gap = &timed.timing.as_ref().unwrap().gaps[0];
    assert!(
        (gap.target_ms - cue.steps[1].after_usec as f64 / 1000.0).abs() < 0.001,
        "the hands come the judge's own target after the body at the same wind: {gap:?}"
    );
    assert!(
        rhythm_at(&range, t1 + 100_000).is_none(),
        "a swing takes the rhythm away"
    );

    range.handle(Command::new(t1 + 5_000_000, Input::Practice));
    let t2 = t1 + 6_000_000;
    range.handle(Command::new(t2, Input::SwingListen));
    let again = rhythm_at(&range, t2).unwrap();
    let end = again.end_usec();
    range.advance(end + 800_000);
    assert!(
        rhythm_at(&range, end + 800_000).is_some(),
        "it stays a moment after its last input"
    );
    range.advance(end + 2_000_000);
    assert!(
        rhythm_at(&range, end + 2_000_000).is_none(),
        "and once it has played it is gone"
    );
}

/// The listen key plays the rhythm at the pace of the player's last swing: its wind as wound,
/// held between the style's bounds.
#[test]
fn the_listen_key_follows_the_last_swing_s_wind() {
    let wind_of = |cue: &Cue| cue.wind[1].heard_usec - cue.wind[0].heard_usec;
    let mut fresh = range_in("rolled_chord_two_key");
    fresh.handle(Command::new(2_000_000, Input::SwingListen));
    let stock = wind_of(&rhythm_at(&fresh, 2_000_000).unwrap());

    let mut range = range_in("rolled_chord_two_key");
    let t0 = 2_000_000;
    range.handle(Command::new(t0, Input::Practice));
    two_key_motion(&mut range, t0, 118.0, 650.0);
    let t1 = t0 + 8_000_000;
    range.handle(Command::new(t1, Input::Practice));
    range.handle(Command::new(t1 + 1_000_000, Input::SwingListen));
    let cue = rhythm_at(&range, t1 + 1_000_000).unwrap();
    assert_ne!(stock, 650_000);
    assert_eq!(
        wind_of(&cue),
        650_000,
        "the rhythm winds as the practice swing did, not at the stock {stock} usec"
    );
    assert_eq!(cue.known_usec, cue.wind[1].heard_usec);
}

#[test]
fn a_style_with_no_cue_and_the_meter_play_no_rhythm() {
    for style in ["weighted_club", "meter"] {
        let mut range = range_in(style);
        let events = range.handle(Command::new(2_000_000, Input::SwingListen));
        assert!(events.is_empty(), "{style}: {events:?}");
        assert!(rhythm_at(&range, 2_000_000).is_none(), "{style}");
    }
}

/// The practice key keeps every range swing a practice swing, timed with the scheme's own
/// reading. A practice swing and a swing that hits, with the same stamps, read the same gap.
#[test]
fn a_practice_swing_reads_the_same_gap_as_a_swing_that_hits() {
    let mut range = range_in("rolled_chord_two_key");
    let t0 = 2_000_000;
    range.handle(Command::new(t0, Input::Practice));
    let practice = two_key_motion(&mut range, t0, 118.0, 400.0);
    let first_timed = first(&practice, EventKind::Timed).expect("a practice swing is timed");
    assert!(
        first(&practice, EventKind::Impact).is_none(),
        "and hits nothing"
    );
    assert_eq!(
        first_timed.time_usec,
        first_timed.timing.as_ref().unwrap().swing_usec
    );

    // The hands came early, so the finished practice swing's cue stays while the next one stands
    // stepped in, and its target still sounds.
    let early_due = t0 + 1_300_000 + 300_000;
    let held = range.view(early_due).stroke.swing_cue.unwrap();
    assert_eq!(held.known_usec, t0 + 600_000);
    assert!(held.steps[1].due_usec(&held.steps[0]) > held.steps[1].heard_usec);
    let stepped = range.view(t0 + 4_000_000).stroke;
    assert!(stepped.practising && stepped.phase == Phase::Swing);
    assert_eq!(stepped.swing_listen.lanes, ["body", "hands"]);
    assert!(stepped.swing_listen.stamps && !stepped.swing_listen.capture);

    let t2 = t0 + 8_000_000;
    range.handle(Command::new(t2, Input::Practice));
    let address = range.view(t2).stroke;
    assert_eq!(
        address.phase,
        Phase::Address,
        "the practice key again leaves it"
    );
    assert!(address.swing_cue.is_none() && !address.swing_listen.stamps);

    let t3 = t2 + 1_000_000;
    let mut real = range.handle(Command::new(t3, Input::SwingPress));
    real.extend(two_key_motion(&mut range, t3, 118.0, 400.0));
    let hit = first(&real, EventKind::Timed).expect("a swing that hits is timed too");
    let impact = real
        .iter()
        .position(|event| event.kind == EventKind::Impact)
        .unwrap();
    assert!(
        real.iter().position(|event| event.kind == EventKind::Timed) < Some(impact),
        "before its impact"
    );
    let (a, b) = (
        first_timed.timing.as_ref().unwrap(),
        hit.timing.as_ref().unwrap(),
    );
    assert_eq!(
        a.gaps,
        b.gaps,
        "both read {} against {}",
        a.line(),
        b.line()
    );
    let report = real[impact].report.as_ref().unwrap();
    assert_eq!(report.timing_text, b.line(), "the card reads the gaps");
    assert!(
        report
            .timing_text
            .starts_with("body to hands 118 ms, want ")
    );
    let watching = range.view(t3 + 2_000_000).stroke;
    assert_eq!(watching.phase, Phase::Watch);
    assert_eq!(
        watching.swing_cue.map(|cue| cue.end_usec()),
        Some(hit.time_usec - 60_000),
        "the watch shows the finished swing's cue"
    );
}

#[test]
fn a_meter_swing_is_not_timed_and_sends_no_stamps() {
    let mut range = range_in("meter");
    range.handle(Command::new(1_000_000, Input::SwingPress));
    let view = range.view(1_000_000).stroke;
    assert_eq!(view.phase, Phase::Swing);
    assert!(view.swing_cue.is_none());
    assert!(!view.swing_listen.stamps && view.swing_listen.lanes.is_empty());
    assert_eq!(
        view.swing_listen.capture,
        view.meter.unwrap().has_reticle,
        "the mouse is held for a steered reticle"
    );
}

/// The timing cue is a range tool, so a hole's swing carries none, and its card no line.
#[test]
fn a_hole_has_no_timing_cue() {
    let course = Course::open(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/courses/test-course"),
    )
    .unwrap();
    let mut setup = HoleSetup::standard(&course, 1, Seed(1));
    setup.settings.info_mode = Mode::Easy;
    let profile = Profile {
        settings: setup.settings,
        starter_choice_made: true,
        ..Profile::default()
    };
    let mut console = Console::new(Hole::start(course, setup).unwrap(), profile);
    console.advance(250_000).unwrap();
    console
        .handle(Command::new(
            250_000,
            Input::SwingSetup(setup_text("rolled_chord_two_key")),
        ))
        .unwrap();
    console
        .handle(Command::new(400_000, Input::SwingListen))
        .unwrap();
    assert!(console.view(400_000).stroke.swing_cue.is_none());
    let t0 = 1_000_000;
    console.handle(Command::new(t0, Input::SwingPress)).unwrap();
    let mut events = Vec::new();
    for (ms, kind, lane) in [
        (200.0, KEY_DOWN, HANDS_LANE),
        (600.0, KEY_DOWN, BODY_LANE),
        (1300.0, KEY_UP, BODY_LANE),
    ] {
        events.extend(
            console
                .handle(key(t0 + (ms * 1000.0) as i64, kind, lane))
                .unwrap(),
        );
    }
    let stepped = console.view(t0 + 1_350_000).stroke;
    assert!(stepped.swing_cue.is_none(), "no cue through the swing");
    assert!(
        stepped.swing_listen.stamps,
        "the router still sends the stamps"
    );
    events.extend(
        console
            .handle(key(t0 + 1_418_000, KEY_UP, HANDS_LANE))
            .unwrap(),
    );
    events.extend(console.advance(t0 + 3_000_000).unwrap());
    assert!(first(&events, EventKind::Timed).is_none(), "{events:?}");
    let impact = first(&events, EventKind::Impact).expect("the swing plays its shot");
    assert!(impact.report.as_ref().unwrap().timing_text.is_empty());
}
