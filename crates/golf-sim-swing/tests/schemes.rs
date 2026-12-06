use std::path::{Path, PathBuf};

use golf_sim_base::{
    Real, corpus,
    num::roundi,
    variant::{Dict, Variant},
};
use golf_sim_swing::scheme::{
    self, OVERRUN_USEC, Scheme,
    rolled_chord::{self, reading::HANDS, tapes},
    stamp::{BindingError, Bindings, Control, Input, Stamp},
    tape::Tape,
};
use golf_sim_testkit::corpus::FixtureRun;

/// Frames fall this far into their period, so a tape's round-numbered stamps never line up with a
/// frame instant by luck.
const FRAME_PHASE: Real = 0.37;
const RATES: [Real; 3] = [30.0, 60.0, 144.0];

fn fixture() -> PathBuf {
    testdata("schemes")
}

fn testdata(key: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../testdata/swing/{key}/fixture.bin"))
}

/// Every recorded case of both keys: its id and its tape, for the replay cases.
fn tapes() -> Vec<(String, Tape)> {
    ["schemes", "weighted_club"]
        .into_iter()
        .flat_map(|key| tapes_of(&testdata(key)))
        .collect()
}

fn tapes_of(path: &Path) -> Vec<(String, Tape)> {
    let fixture = corpus::read(path).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected cases");
    };
    cases
        .items
        .iter()
        .map(|case| case.as_dict().unwrap())
        .filter(|case| text(case, "call") == "swing_scheme.replay")
        .map(|case| {
            let input = case.get("input").and_then(Variant::as_dict).unwrap();
            let tape = Tape::from_variant(input.get("tape").unwrap()).unwrap();
            (text(case, "id").to_owned(), tape)
        })
        .collect()
}

fn text<'a>(case: &'a Dict, key: &str) -> &'a str {
    case.get(key).and_then(Variant::as_str).unwrap()
}

#[test]
fn every_rolled_chord_case_matches_the_reference() {
    let fixture = FixtureRun::read(&fixture(), Some("swing"), &[]).unwrap();
    let case_count = fixture.cases().len();
    let report = fixture.check().unwrap();
    assert_eq!(report.checked, case_count);
    assert!(
        report.skipped.is_empty() && report.discrete.is_empty(),
        "{report}"
    );
    let styles: Vec<_> = tapes_of(&testdata("schemes"))
        .iter()
        .map(|(_, tape)| tape.scheme.clone())
        .collect();
    assert!(styles.iter().any(|id| id == rolled_chord::ID));
    assert!(styles.iter().any(|id| id == rolled_chord::TWO_KEY_ID));
    print!("{report}");
}

/// The judgment's every bit: the impact, the channels with their faults, and the checkpoints.
fn bits(scheme: &dyn Scheme) -> String {
    let result = scheme.result(&[]).unwrap();
    format!(
        "{} {:?} {:?}",
        result.impact_usec, result.channels, result.checkpoints
    )
}

/// The tape's stamps in time order, ties in the order recorded.
fn ordered(tape: &Tape) -> Vec<Stamp> {
    let mut stamps = tape.stamps.clone();
    stamps.sort_by_key(|stamp| stamp.usec);
    stamps
}

/// Each stamp alone at its own instant, then the clock a millisecond at a time.
fn stamp_by_stamp(tape: &Tape) -> Box<dyn Scheme> {
    let mut scheme = scheme::find(&tape.scheme).unwrap().make(&tape.head());
    for stamp in ordered(tape) {
        scheme.feed(stamp);
        scheme.advance(stamp.usec);
    }
    let stop = tape.last_usec() + OVERRUN_USEC;
    let mut now = tape.last_usec();
    while !scheme.is_done() && now < stop {
        now += 1000;
        scheme.advance(now);
    }
    scheme
}

/// The stamps handed over in frame batches, as a window at `hz` hands them over.
fn at_rate(tape: &Tape, hz: Real) -> Box<dyn Scheme> {
    let mut scheme = scheme::find(&tape.scheme).unwrap().make(&tape.head());
    let stamps = ordered(tape);
    let stop = tape.last_usec() + OVERRUN_USEC;
    let mut next = 0;
    let mut frame = 0;
    while !scheme.is_done() || next < stamps.len() {
        frame += 1;
        let now = tape.start_usec + roundi((frame as Real + FRAME_PHASE) * 1e6 / hz);
        while next < stamps.len() && stamps[next].usec <= now {
            scheme.feed(stamps[next]);
            next += 1;
        }
        scheme.advance(now);
        if now > stop {
            break;
        }
    }
    scheme
}

#[test]
fn each_tape_replays_to_the_same_bits_at_every_rate_and_stamp_by_stamp() {
    let tapes = tapes();
    assert!(!tapes.is_empty());
    for (id, tape) in tapes
        .iter()
        .filter(|(_, tape)| scheme::find(&tape.scheme).is_some())
    {
        let expected = bits(&*scheme::replay(tape).unwrap());
        let alone = stamp_by_stamp(tape);
        assert!(alone.is_done(), "{id}: not done stamp by stamp");
        assert_eq!(bits(&*alone), expected, "{id}: stamp by stamp");
        for hz in RATES {
            let framed = at_rate(tape, hz);
            assert!(framed.is_done(), "{id}: not done at {hz} Hz");
            assert_eq!(bits(&*framed), expected, "{id}: at {hz} Hz");
        }
    }
}

#[test]
fn the_demos_and_the_catalogue_rebuild_the_recorded_tapes() {
    let mut rebuilt = 0;
    for (id, tape) in tapes() {
        let Some(style) = scheme::find(&tape.scheme) else {
            continue;
        };
        let parts: Vec<&str> = id.rsplitn(3, '/').collect();
        let n: usize = parts[0].parse().unwrap();
        let scheme = style.make(&tape.head());
        let made = match parts[1] {
            "demo" => scheme.demos(None),
            "example" => scheme.examples(),
            "learn-example" => scheme.examples(),
            _ => continue,
        };
        assert_eq!(made[n], tape, "{id}");
        rebuilt += 1;
    }
    assert!(rebuilt > 130, "{rebuilt} tapes rebuilt");
}

#[test]
fn the_demos_follow_the_players_last_wind_held_between_the_bounds() {
    let style = scheme::find(rolled_chord::ID).unwrap();
    let head = style.head(
        Default::default(),
        Default::default(),
        Default::default(),
        0,
    );
    let quick = tapes::ideal(&head, 300.0);
    let slow = tapes::ideal(&head, 1000.0);
    let scheme = style.make(&head);
    assert_eq!(scheme.demos(Some(&quick))[0], tapes::ideal(&head, 500.0));
    assert_eq!(scheme.demos(Some(&slow))[0], tapes::ideal(&head, 1000.0));
    assert_eq!(scheme.demos(None)[0], tapes::ideal(&head, 800.0));
}

#[test]
fn a_derived_checkpoint_is_refused_naming_its_sources() {
    let style = scheme::find(rolled_chord::ID).unwrap();
    let head = style.head(
        Default::default(),
        Default::default(),
        Default::default(),
        0,
    );
    let scheme = scheme::replay(&style.make(&head).examples()[0]).unwrap();
    assert_eq!(
        scheme.result(&[("rc.roll", 0.0)]).unwrap_err(),
        "rc.roll is derived from rc.path_gap, rc.low_gap, rc.face_gap. Place those instead."
    );
    assert!(scheme.judge_without("rc.path_gap").is_err());
    assert!(scheme.judge_without("rc.hang").is_ok());
}

#[test]
fn the_default_bindings_give_each_lane_its_own_controls() {
    for style in scheme::styles() {
        let head = style.head(
            Default::default(),
            Default::default(),
            Default::default(),
            0,
        );
        let scheme = style.make(&head);
        let bindings = Bindings::defaults(&*scheme);
        for (n, lane) in scheme.lanes().iter().enumerate() {
            let controls = bindings.controls(lane);
            assert!(!controls.is_empty(), "{}: {lane} has no control", style.id);
            for &control in controls {
                assert_eq!(bindings.lane_of(control), Some(n), "{}: {lane}", style.id);
            }
        }
    }
    let four = Bindings::defaults(&*rolled_chord_scheme(rolled_chord::ID));
    assert_eq!(four.controls("hips"), &[Control::KEY_A]);
    assert_eq!(four.controls("hands"), &[Control::KEY_F]);
    let two = Bindings::defaults(&*rolled_chord_scheme(rolled_chord::TWO_KEY_ID));
    assert_eq!(two.controls("body"), &[Control::KEY_SPACE]);
}

fn rolled_chord_scheme(id: &str) -> Box<dyn Scheme> {
    let style = scheme::find(id).unwrap();
    style.make(&style.head(
        Default::default(),
        Default::default(),
        Default::default(),
        0,
    ))
}

#[test]
fn a_control_already_on_one_lane_is_refused_on_another() {
    let mut bindings = Bindings::defaults(&*rolled_chord_scheme(rolled_chord::ID));
    let taken = bindings.bind("chest", Control::KEY_A);
    assert_eq!(
        taken,
        Err(BindingError::Taken {
            control: Control::KEY_A,
            lane: "hips".to_owned()
        })
    );
    assert_eq!(
        taken.unwrap_err().to_string(),
        "The key 65 already drives the hips lane. Unbind it there first."
    );
    assert_eq!(bindings.controls("chest"), &[Control::KEY_S]);
    assert_eq!(bindings.bind("hips", Control::KEY_A), Ok(()));
    assert_eq!(bindings.controls("hips"), &[Control::KEY_A]);
    bindings.unbind(Control::KEY_A);
    assert_eq!(bindings.bind("chest", Control::KEY_A), Ok(()));
    assert_eq!(bindings.lane_of(Control::KEY_A), Some(1));
    assert_eq!(
        bindings.bind("feet", Control::KEY_D),
        Err(BindingError::UnknownLane("feet".to_owned()))
    );
}

#[test]
fn a_mouse_button_on_a_lane_plays_that_lanes_edges() {
    let style = scheme::find(rolled_chord::ID).unwrap();
    let head = style.head(
        Default::default(),
        Default::default(),
        Default::default(),
        0,
    );
    let scheme = style.make(&head);
    let lanes = scheme.lanes();
    let keys = Bindings::defaults(&*scheme);
    let mut mouse = Bindings::defaults(&*scheme);
    mouse.unbind(Control::KEY_F);
    mouse.bind("hands", Control::MOUSE_LEFT).unwrap();
    let hands = tapes::lane_of(HANDS, false);
    assert_eq!(
        mouse.stamp(Control::MOUSE_LEFT, true, 7),
        Some(Stamp::new(7, Input::LaneDown(hands)))
    );
    assert_eq!(mouse.stamp(Control::KEY_F, true, 7), None);
    // The catalogue's clean swing, played with the hands on the mouse, judges to the same bits.
    let clean = &scheme.examples()[0];
    let mut played = head.clone();
    for stamp in &clean.stamps {
        let (lane, down) = match stamp.input {
            Input::LaneDown(lane) => (lane, true),
            Input::LaneUp(lane) => (lane, false),
            _ => unreachable!("the catalogue plays only lanes"),
        };
        let key = keys.controls(lanes[lane as usize])[0];
        let control = if key == Control::KEY_F {
            Control::MOUSE_LEFT
        } else {
            key
        };
        played
            .stamps
            .push(mouse.stamp(control, down, stamp.usec).unwrap());
    }
    assert_eq!(played.stamps, clean.stamps);
    assert_eq!(
        bits(&*scheme::replay(&played).unwrap()),
        bits(&*scheme::replay(clean).unwrap())
    );
}

#[test]
fn live_pointer_motion_keeps_the_precision_its_record_keeps() {
    let mut tape = Tape::default();
    tape.stamps
        .push(Stamp::motion(5, golf_sim_base::Vec2::new(0.1, -2.3)));
    let back = Tape::from_variant(&tape.to_variant()).unwrap();
    assert_eq!(back.stamps, tape.stamps);
}

#[test]
fn a_calibration_round_trips_through_its_record_form_as_its_tape_stores_it() {
    let input = |case: &Dict| -> Variant {
        let input = case.get("input").and_then(Variant::as_dict).unwrap();
        input.get("tape").unwrap().clone()
    };
    let mut styles = std::collections::BTreeSet::new();
    for key in ["schemes", "weighted_club"] {
        let fixture = corpus::read(&testdata(key)).unwrap();
        let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
            panic!("expected cases");
        };
        for case in cases.items.iter().map(|case| case.as_dict().unwrap()) {
            if text(case, "call") != "swing_scheme.replay" || !text(case, "id").contains("/demo/") {
                continue;
            }
            let recorded = input(case);
            let tape = Tape::from_variant(&recorded).unwrap();
            let stored = recorded.as_dict().unwrap().get("calibration").unwrap();
            let form = tape.calibration.to_variant();
            assert_eq!(
                golf_sim_base::variant::encode(&form).unwrap(),
                golf_sim_base::variant::encode(stored).unwrap(),
                "{}: the record form is the tape's bytes",
                text(case, "id")
            );
            let back = golf_sim_swing::scheme::tape::Calibration::from_variant(&form).unwrap();
            assert_eq!(
                back,
                tape.calibration,
                "{}: and reads back",
                text(case, "id")
            );
            styles.insert(tape.scheme.clone());
        }
    }
    assert_eq!(
        styles.len(),
        scheme::styles().len(),
        "every style's demo tape"
    );
}

/// The panel lights each lane while held, and shows each lift's window once the lift before it is
/// in: before the hands lift, the face window on the hands lane.
#[test]
fn the_panel_follows_the_lifts() {
    let style = scheme::find(rolled_chord::ID).unwrap();
    let head = style.head(
        Default::default(),
        Default::default(),
        Default::default(),
        0,
    );
    let ideal = style.make(&head).demos(None).remove(0);
    let s = scheme::replay(&ideal).unwrap();
    let face = s.windows().into_iter().find(|w| w.label == "face").unwrap();
    let hands_lift = ideal.stamps.last().unwrap().usec;
    let at_top = s.panel_at(hands_lift - 1);
    let lane = &at_top.lanes[HANDS];
    let target = lane.target.expect("the hands lane shows the face window");
    assert!(lane.held, "the hands are held before they lift");
    assert!(
        (target.from_usec - face.from_usec).abs() <= 1
            && (target.to_usec - face.to_usec).abs() <= 1
    );
    let before = s.panel_at(ideal.stamps[0].usec - 1);
    assert_eq!(before.hint, s.help());
    assert_eq!(before.lanes.len(), 4);
    assert!(
        before
            .lanes
            .iter()
            .all(|lane| !lane.held && lane.target.is_none())
    );
    let done = s.panel_at(s.impact_usec() + 1);
    assert!(done.hint.is_empty() && done.lanes.iter().all(|lane| lane.up_usec >= 0));
}
