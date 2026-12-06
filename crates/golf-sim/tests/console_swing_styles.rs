use std::path::{Path, PathBuf};

use golf_sim::{
    console::{
        Console, EventKind,
        command::{Command, Input},
        view::Phase,
    },
    hole::Hole,
    observe::ShotCause,
    records::hole::Entry,
    setup::{HoleSetup, Mode, Profile},
};
use golf_sim_base::{Real, Seed, corpus, variant::Variant};
use golf_sim_course::course::Course;
use golf_sim_physics::values::Contact;
use golf_sim_stroke::played::{Played, SchemeSwing};
use golf_sim_testkit::reference_records::{ReferenceEntry, decode_hole};

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

fn cases() -> Vec<golf_sim_base::variant::Dict> {
    let fixture = corpus::read(&testdata().join("records/scheme_holes/fixture.bin")).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected cases");
    };
    cases
        .items
        .iter()
        .map(|case| case.as_dict().unwrap().clone())
        .collect()
}

fn get<'a>(dict: &'a golf_sim_base::variant::Dict, key: &str) -> &'a Variant {
    dict.get(key).unwrap_or_else(|| panic!("missing {key}"))
}

fn int(value: &Variant) -> i64 {
    let Variant::Int(value) = value else {
        panic!("expected an int");
    };
    value.value()
}

/// A console on the case's hole and seed at Easy, as the reference's golfer played it.
fn console(input: &golf_sim_base::variant::Dict) -> Console {
    console_at(input, Mode::Easy)
}

/// A console on the case's hole and seed at `mode`.
fn console_at(input: &golf_sim_base::variant::Dict, mode: Mode) -> Console {
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let hole = int(get(input, "hole"));
    let mut setup = HoleSetup::standard(&course, hole, Seed(int(get(input, "seed"))));
    setup.settings.info_mode = mode;
    let profile = Profile {
        settings: setup.settings,
        starter_choice_made: true,
        ..Profile::default()
    };
    Console::new(Hole::start(course, setup).unwrap(), profile)
}

/// The channels follow the stance's tilt, which the reference reads in single precision, so they
/// agree within a few parts in a million.
fn close(a: Real, b: Real) -> bool {
    (a.is_nan() && b.is_nan()) || (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0)
}

/// Each reference hole played in a swing style, from its own commands: the swing setup, the
/// swing key and every lane and pointer stamp, gives the reference's entries and rests.
#[test]
fn a_hole_played_in_each_style_from_its_stamps_gives_the_references_entries() {
    let cases = cases();
    assert_eq!(cases.len(), 6);
    let mut sloped = 0;
    for case in cases {
        let id = get(&case, "id").as_str().unwrap().to_owned();
        let input = get(&case, "input").as_dict().unwrap();
        let output = get(&case, "output").as_dict().unwrap();
        let mut console = console(input);
        let Variant::Array(timeline) = get(input, "timeline") else {
            panic!("{id}: expected a timeline");
        };
        // The hole before each stroke, to build the stroke's spec through the public call.
        let mut before = console.hole().clone();
        let mut specs = 0;
        for item in &timeline.items {
            let item = item.as_dict().unwrap();
            if let Some(Variant::Dict(command)) = item.get("command") {
                let command = Command::from_dict(command).unwrap();
                console
                    .handle(command)
                    .unwrap_or_else(|e| panic!("{id}: {e:?}"));
            } else {
                console
                    .advance(int(get(item, "advance_usec")))
                    .unwrap_or_else(|e| panic!("{id}: {e:?}"));
            }
            let strokes: Vec<_> = console
                .hole()
                .record()
                .entries
                .iter()
                .filter_map(|entry| match entry {
                    Entry::Stroke(stroke) => Some(&stroke.facts),
                    Entry::Decision(_) => None,
                })
                .collect();
            if strokes.len() > specs {
                let facts = strokes[specs];
                let Played::Scheme(swing) = &facts.played else {
                    panic!("{id}: expected a scheme stroke");
                };
                let spec = before.scheme_spec(facts.club_id, &facts.address, facts.aim);
                assert_eq!(
                    spec, swing.tape.spec,
                    "{id}[{specs}]: Hole::scheme_spec builds the console's spec"
                );
                specs += 1;
                sloped += usize::from(spec.tilt_rad != 0.0);
                before = console.hole().clone();
            }
        }
        assert!(specs > 0, "{id}: a stroke's spec was built");
        let Variant::PackedByteArray(bytes) = get(output, "record") else {
            panic!("{id}: expected a record");
        };
        let reference = decode_hole(bytes, "test-course").unwrap();
        let header = golf_sim::records::hole::decode_envelope(bytes).unwrap();
        assert_eq!(
            console.hole().record().swing_setup.as_deref(),
            header.get("swing_setup").and_then(Variant::as_str),
            "{id}: the record keeps the setup the hole began with, as the reference's"
        );
        let played: Vec<_> = console
            .hole()
            .record()
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Stroke(stroke) => Some(stroke.facts.clone()),
                Entry::Decision(_) => None,
            })
            .collect();
        assert_eq!(played.len(), reference.entries.len(), "{id}: strokes");
        for (n, (facts, entry)) in played.iter().zip(&reference.entries).enumerate() {
            let ReferenceEntry::Stroke(expected) = entry else {
                panic!("{id}: expected a stroke");
            };
            let (Played::Scheme(ours), Played::Scheme(theirs)) = (&facts.played, &expected.played)
            else {
                panic!("{id}[{n}]: expected scheme strokes");
            };
            assert_eq!(facts.club_id, expected.club_id, "{id}[{n}]: club");
            // The reference reads the lie's slope in single precision, so the stance's tilt and
            // the drawn speed agree within a few parts in a billion.
            let (a, b) = (&ours.tape.spec, &theirs.tape.spec);
            assert!(
                a.club_id == b.club_id
                    && a.swing_length == b.swing_length
                    && a.pace_scale == b.pace_scale
                    && a.body == b.body
                    && (a.tilt_rad - b.tilt_rad).abs() < 1e-7
                    && (a.pose_speed_mps - b.pose_speed_mps).abs() < 1e-6,
                "{id}[{n}]: the scheme's spec {a:?} against {b:?}"
            );
            assert_eq!(
                ours.tape.stamps, theirs.tape.stamps,
                "{id}[{n}]: the stamps"
            );
            assert_eq!(ours.impact_usec, theirs.impact_usec, "{id}[{n}]: impact");
            assert!(
                ours.channels
                    .numbers()
                    .iter()
                    .zip(theirs.channels.numbers())
                    .all(|(&a, b)| close(a, b)),
                "{id}[{n}]: channels {:?} against {:?}",
                ours.channels.numbers(),
                theirs.channels.numbers()
            );
            // A later address starts when the watch before it ends, which the playback's own
            // rounding moves by microseconds.
            let gust = (facts.gust_time_s - expected.gust_time_s).abs();
            assert!(
                if n == 0 { gust == 0.0 } else { gust < 1e-3 },
                "{id}[{n}]: gust time differs by {gust} s"
            );
            let delta = (facts.rest - expected.rest).length();
            assert!(delta <= 0.05, "{id}[{n}]: rest differs by {delta} m");
        }
        let bytes = console.hole().record().to_bytes().unwrap();
        let course = Course::open(&testdata().join("courses/test-course")).unwrap();
        let resumed = Hole::resume(course, &bytes).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(resumed.record().to_bytes().unwrap(), bytes, "{id}: replays");
    }
    assert!(sloped > 0, "a stroke's spec on a sloped lie");
}

fn setup_text(style: &str, swings: i64) -> String {
    format!(
        r#"{{"calibrations":{{"{style}/mouse":"{{\"extra\":{{}},\"pointer\":0,\"px_per_unit\":400.0,\"swings\":{swings}}}"}},"forgiveness":"Club","format":"swing-setup/1","guide":false,"pointer":"Mouse","style":"{style}"}}"#
    )
}

/// The first reference tape of `style`, its stamps moved to start at `t0`.
fn stamps(style: &str, t0: i64) -> Vec<Command> {
    let case = cases()
        .into_iter()
        .find(|case| {
            get(case, "id")
                .as_str()
                .unwrap()
                .starts_with(&format!("{style}/"))
        })
        .unwrap();
    let output = get(&case, "output").as_dict().unwrap();
    let Variant::PackedByteArray(bytes) = get(output, "record") else {
        panic!("expected a record");
    };
    let reference = decode_hole(bytes, "test-course").unwrap();
    let ReferenceEntry::Stroke(facts) = &reference.entries[0] else {
        panic!("expected a stroke");
    };
    let Played::Scheme(swing) = &facts.played else {
        panic!("expected a scheme stroke");
    };
    let swing: &SchemeSwing = swing;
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

fn playing(style: &str, swings: i64) -> Console {
    let input = cases()
        .into_iter()
        .find(|case| {
            get(case, "id")
                .as_str()
                .unwrap()
                .starts_with(&format!("{style}/"))
        })
        .map(|case| get(&case, "input").as_dict().unwrap().clone())
        .unwrap();
    let mut console = console(&input);
    console.advance(250_000).unwrap();
    console
        .handle(Command::new(
            250_000,
            Input::SwingSetup(setup_text(style, swings)),
        ))
        .unwrap();
    console
}

/// Plays the style's first reference tape from `t0` in the swing in hand, and returns the events
/// and the time the swing is surely over.
fn swing(console: &mut Console, style: &str, t0: i64) -> (Vec<EventKind>, i64) {
    let mut kinds = Vec::new();
    let mut last = t0;
    for command in stamps(style, t0) {
        last = command.time_usec;
        kinds.extend(console.handle(command).unwrap().iter().map(|e| e.kind));
    }
    let over = last + 6_000_000;
    kinds.extend(console.advance(over).unwrap().iter().map(|e| e.kind));
    (kinds, over)
}

#[test]
fn a_calibrating_style_plays_its_practice_swings_then_a_shot() {
    let practice = golf_sim::swing::scheme::find("weighted_club")
        .unwrap()
        .practice_swings;
    assert!(practice > 0);
    let mut console = playing("weighted_club", 0);
    console
        .handle(Command::new(500_000, Input::SwingPress))
        .unwrap();
    let mut t = 500_000;
    let mut calibrated = 0;
    for n in 0..practice {
        let (kinds, over) = swing(&mut console, "weighted_club", t + 100_000);
        t = over;
        calibrated += kinds
            .iter()
            .filter(|&&k| k == EventKind::Calibrated)
            .count();
        assert!(
            console.hole().record().entries.is_empty(),
            "practice swing {n} makes no entry"
        );
        assert_eq!(console.phase(), Phase::Swing, "the next swing steps in");
        let setup = console.profile().swing.as_ref().unwrap();
        assert_eq!(
            setup.calibration().swings,
            n + 1,
            "the session keeps each practice swing's calibration"
        );
    }
    assert_eq!(
        calibrated as i64, practice,
        "each one hands back its calibration"
    );
    swing(&mut console, "weighted_club", t + 100_000);
    assert_eq!(
        console.hole().record().entries.len(),
        1,
        "the swing after the practice swings plays its shot"
    );
}

#[test]
fn the_practice_key_steps_into_a_practice_swing_and_the_meter_takes_none() {
    let mut console = playing("rolled_chord", 0);
    let events = console
        .handle(Command::new(500_000, Input::Practice))
        .unwrap();
    assert!(events.iter().any(|e| e.kind == EventKind::PhaseChanged));
    assert_eq!(console.phase(), Phase::Swing);
    swing(&mut console, "rolled_chord", 600_000);
    assert!(
        console.hole().record().entries.is_empty(),
        "practice plays no shot"
    );
    assert_eq!(console.phase(), Phase::Swing, "the next swing steps in");

    let mut meter = playing("rolled_chord", 0);
    meter
        .handle(Command::new(
            300_000,
            Input::SwingSetup(setup_text("meter", 0)),
        ))
        .unwrap();
    let events = meter
        .handle(Command::new(500_000, Input::Practice))
        .unwrap();
    assert!(
        events.is_empty(),
        "the meter's refusal sends no event, as the reference's"
    );
    assert_eq!(
        meter.phase(),
        Phase::Address,
        "the meter takes no practice swing"
    );
}

#[test]
fn unreadable_setup_text_changes_nothing() {
    let mut console = playing("rolled_chord", 0);
    let before = console.profile().swing.clone();
    assert!(before.is_some());
    console
        .handle(Command::new(300_000, Input::SwingSetup("{".into())))
        .unwrap();
    assert_eq!(console.profile().swing, before);
}

#[test]
fn a_swing_steps_out_on_esc_and_a_hole_refuses_the_demo() {
    let mut console = playing("rolled_chord", 0);
    let events = console
        .handle(Command::new(400_000, Input::SwingDemo(0)))
        .unwrap();
    assert!(
        events.iter().any(|event| event.kind == EventKind::Refused),
        "a hole refuses the demo"
    );
    console
        .handle(Command::new(500_000, Input::SwingPress))
        .unwrap();
    assert_eq!(console.phase(), Phase::Swing);
    console
        .handle(Command::new(600_000, Input::StepOut))
        .unwrap();
    assert_eq!(
        console.phase(),
        Phase::Address,
        "Esc steps out before a press"
    );
    assert!(console.hole().record().entries.is_empty());
}

#[test]
fn a_setup_heard_as_a_practice_swing_ends_keeps_its_calibration() {
    let mut console = playing("weighted_club", 0);
    console
        .handle(Command::new(500_000, Input::SwingPress))
        .unwrap();
    let mut last = 500_000;
    for command in stamps("weighted_club", 600_000) {
        last = command.time_usec;
        console.handle(command).unwrap();
    }
    // The setup is heard before the practice swing's end falls due, so the swing's calibration
    // lands in it.
    console
        .handle(Command::new(
            last + 6_000_000,
            Input::SwingSetup(setup_text("weighted_club", 0)),
        ))
        .unwrap();
    console.advance(last + 6_000_000).unwrap();
    let setup = console.profile().swing.as_ref().unwrap();
    assert_eq!(setup.calibration().swings, 1);
}

/// A putt plays the meter unless the setup plays putts in the style, and then the swing key steps
/// into the style.
#[test]
fn a_putt_steps_into_the_style_only_when_the_setup_plays_putts_in_it() {
    let putter = golf_sim_stroke::bag::ids()
        .iter()
        .position(|&id| id == golf_sim_base::ClubId::Putter)
        .unwrap() as i64;
    for style_putts in [false, true] {
        let mut console = playing("rolled_chord", 0);
        if style_putts {
            let text = setup_text("rolled_chord", 0).replacen('{', r#"{"style_putts":true,"#, 1);
            console
                .handle(Command::new(260_000, Input::SwingSetup(text)))
                .unwrap();
        }
        console
            .handle(Command::new(300_000, Input::Club(putter)))
            .unwrap();
        console
            .handle(Command::new(400_000, Input::SwingPress))
            .unwrap();
        assert_eq!(console.phase(), Phase::Swing);
        assert_eq!(
            console.view(400_000).stroke.meter.is_none(),
            style_putts,
            "style_putts {style_putts}: the putt plays the meter only when off"
        );
    }
}

#[test]
fn the_setup_text_reads_style_putts_only_as_a_bool() {
    use golf_sim::console::swing_styles::SwingSetup;
    let off = setup_text("rolled_chord", 0);
    assert!(
        !SwingSetup::from_text(&off).unwrap().style_putts,
        "absent is off"
    );
    let on = off.replacen('{', r#"{"style_putts":true,"#, 1);
    assert!(
        SwingSetup::from_text(&on).unwrap().style_putts,
        "true is on"
    );
    let number = off.replacen('{', r#"{"style_putts":1,"#, 1);
    assert_eq!(
        SwingSetup::from_text(&number),
        None,
        "a value that is not a bool is refused"
    );
}

/// After a scheme stroke on a hole, Easy names the costliest miss with no words and no fix, as
/// the reference's card does, and the miss is the cause unless the strike was. Caddie and Tour
/// show the shot alone.
#[test]
fn easy_names_the_costliest_miss_and_the_other_levels_none() {
    let mut named = 0;
    for mode in [Mode::Easy, Mode::Caddie, Mode::Tour] {
        for case in cases() {
            let id = get(&case, "id").as_str().unwrap().to_owned();
            let input = get(&case, "input").as_dict().unwrap();
            let mut console = console_at(input, mode);
            let Variant::Array(timeline) = get(input, "timeline") else {
                panic!("{id}: expected a timeline");
            };
            let mut reports = Vec::new();
            for item in &timeline.items {
                let item = item.as_dict().unwrap();
                let events = if let Some(Variant::Dict(command)) = item.get("command") {
                    console.handle(Command::from_dict(command).unwrap())
                } else {
                    console.advance(int(get(item, "advance_usec")))
                };
                reports.extend(events.unwrap().into_iter().filter_map(|e| e.report));
            }
            let strokes: Vec<_> = console
                .hole()
                .record()
                .entries
                .iter()
                .filter_map(|entry| match entry {
                    Entry::Stroke(stroke) => Some(stroke.facts.played.clone()),
                    Entry::Decision(_) => None,
                })
                .collect();
            assert_eq!(reports.len(), strokes.len(), "{id} at {mode:?}");
            for (report, played) in reports.iter().zip(&strokes) {
                let Played::Scheme(swing) = played else {
                    panic!("{id}: a scheme stroke");
                };
                let miss = swing.channels.biggest_fault();
                assert!(
                    report.miss_text.is_empty() && report.miss_fix.is_empty(),
                    "{id}"
                );
                match (mode, miss) {
                    (Mode::Easy, Some(miss)) => {
                        assert_eq!(report.miss_name, miss.name(), "{id}");
                        let struck =
                            report.fat || !matches!(report.contact, Contact::Face | Contact::Sand);
                        let cause = if struck {
                            ShotCause::Strike
                        } else {
                            ShotCause::Swing
                        };
                        assert_eq!(report.cause, cause, "{id}");
                        named += 1;
                    }
                    _ => assert!(report.miss_name.is_empty(), "{id} at {mode:?}"),
                }
            }
            // A resumed hole names its last stroke's miss as the live one did: its record keeps
            // the tape, which is judged again.
            let bytes = console.hole().record().to_bytes().unwrap();
            let course = Course::open(&testdata().join("courses/test-course")).unwrap();
            let resumed = Hole::resume(course, &bytes).unwrap();
            let observed = resumed.observe(mode).last_stroke.unwrap();
            assert_eq!(
                observed.miss_name,
                reports.last().unwrap().miss_name,
                "{id} at {mode:?}: resumed"
            );
        }
    }
    assert!(named > 0, "a reference stroke has a miss to name");
}

/// The record keeps the swing setup the hole began with, as the reference's does: the style, the
/// forgiveness, the guide and the pointer, with no calibrations. A setup chosen later in the hole
/// leaves it, a player with none keeps the meter of their level, and a library hole keeps none.
#[test]
fn the_record_keeps_the_swing_setup_the_hole_began_with() {
    use golf_sim::{console::swing_styles::SwingSetup, records::hole::HoleRecord};
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let setup = HoleSetup::standard(&course, 1, Seed(3));
    let chosen = setup_text("rolled_chord", 5).replacen('{', r#"{"style_putts":true,"#, 1);
    let profile = Profile {
        settings: setup.settings,
        starter_choice_made: true,
        swing: SwingSetup::from_text(&chosen),
        ..Profile::default()
    };
    let mut console = Console::new(Hole::start(course.clone(), setup.clone()).unwrap(), profile);
    let kept = r#"{"calibrations":{},"forgiveness":"Club","format":"swing-setup/1","guide":false,"pointer":"Mouse","style":"rolled_chord"}"#;
    assert_eq!(console.hole().record().swing_setup.as_deref(), Some(kept));
    console.advance(250_000).unwrap();
    console
        .handle(Command::new(
            250_000,
            Input::SwingSetup(setup_text("weighted_club", 0)),
        ))
        .unwrap();
    let bytes = console.hole().record().to_bytes().unwrap();
    let read = HoleRecord::from_bytes(&bytes).unwrap();
    assert_eq!(
        read.swing_setup.as_deref(),
        Some(kept),
        "a setup chosen later leaves it"
    );

    let mut tour = setup.clone();
    tour.settings.info_mode = Mode::Tour;
    let plain = Profile {
        settings: tour.settings,
        starter_choice_made: true,
        ..Profile::default()
    };
    let console = Console::new(Hole::start(course.clone(), tour).unwrap(), plain);
    assert_eq!(
        console.hole().record().swing_setup.as_deref(),
        Some(
            r#"{"calibrations":{},"forgiveness":"Championship","format":"swing-setup/1","guide":false,"pointer":"Mouse","style":"meter"}"#
        )
    );

    let library = Hole::start(course, setup).unwrap();
    assert_eq!(library.record().swing_setup, None);
    let bytes = library.record().to_bytes().unwrap();
    assert_eq!(HoleRecord::from_bytes(&bytes).unwrap().swing_setup, None);
}

/// A hole rebuilt from its record keeps the record's swing setup, or none, whatever the player's
/// setup now, as the reference's resume does, even with no entry left.
#[test]
fn a_resumed_hole_keeps_its_records_swing_setup() {
    use golf_sim::{console::swing_styles::SwingSetup, records::hole::HoleRecord};
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let setup = HoleSetup::standard(&course, 1, Seed(3));
    let other = Profile {
        settings: setup.settings,
        starter_choice_made: true,
        swing: SwingSetup::from_text(&setup_text("weighted_club", 0)),
        ..Profile::default()
    };
    let began = Console::new(
        Hole::start(course.clone(), setup.clone()).unwrap(),
        Profile {
            settings: setup.settings,
            starter_choice_made: true,
            ..Profile::default()
        },
    );
    let kept = began.hole().record().swing_setup.clone();
    assert!(
        kept.as_deref()
            .is_some_and(|text| text.contains(r#""style":"meter""#))
    );
    let bytes = began.hole().record().to_bytes().unwrap();
    let resumed = Console::new(Hole::resume(course.clone(), &bytes).unwrap(), other.clone());
    assert_eq!(resumed.hole().record().swing_setup, kept);

    let library = Hole::start(course.clone(), setup).unwrap();
    let bytes = library.record().to_bytes().unwrap();
    let resumed = Console::new(Hole::resume(course, &bytes).unwrap(), other);
    assert_eq!(resumed.hole().record().swing_setup, None);
    assert_eq!(
        HoleRecord::from_bytes(&resumed.hole().record().to_bytes().unwrap())
            .unwrap()
            .swing_setup,
        None
    );
}

/// A record whose swing setup is not a setup's text cannot be read, as in the reference.
#[test]
fn a_record_with_an_unreadable_swing_setup_is_refused() {
    use golf_sim::records::hole::HoleRecord;
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let setup = HoleSetup::standard(&course, 1, Seed(3));
    let hole = Hole::start(course, setup).unwrap();
    let mut record = hole.record().clone();
    record.swing_setup = Some("not a setup".to_owned());
    let refusal = HoleRecord::from_bytes(&record.to_bytes().unwrap()).unwrap_err();
    assert!(refusal.to_string().contains("swing setup"), "{refusal}");
}

#[test]
fn the_panel_shows_the_style_at_address_and_a_practice_swing_while_stepped_in() {
    let mut console = playing("rolled_chord", 0);
    let at_address = console
        .view(400_000)
        .stroke
        .swing_panel
        .expect("the style's panel");
    assert_eq!(at_address.note, "Rolled Chord");
    assert_eq!(at_address.at_usec, -1);
    assert_eq!(at_address.lanes.len(), 4);
    assert!(
        at_address
            .lanes
            .iter()
            .all(|lane| !lane.held && lane.target.is_none())
    );
    console
        .handle(Command::new(500_000, Input::Practice))
        .unwrap();
    let stepped = console.view(550_000).stroke.swing_panel.unwrap();
    assert_eq!(stepped.note, "Practice swing");
    assert_eq!(stepped.at_usec, 550_000);
    let (_, over) = swing(&mut console, "rolled_chord", 600_000);
    let after = console.view(over).stroke.swing_panel.unwrap();
    assert_eq!(after.note, "Practice swing: no shot");
    assert!(
        after
            .lanes
            .iter()
            .any(|lane| lane.target.is_some() && lane.up_usec >= 0),
        "the practice swing's lifts stand against their windows while the next one stands"
    );

    let mut meter = playing("rolled_chord", 0);
    meter
        .handle(Command::new(
            300_000,
            Input::SwingSetup(setup_text("meter", 0)),
        ))
        .unwrap();
    assert_eq!(
        meter.view(400_000).stroke.swing_panel,
        None,
        "the meter has no panel"
    );
}

#[test]
fn a_calibrating_style_counts_its_practice_swings_on_the_panel() {
    let mut console = playing("weighted_club", 1);
    console
        .handle(Command::new(500_000, Input::SwingPress))
        .unwrap();
    let panel = console.view(520_000).stroke.swing_panel.unwrap();
    assert_eq!(panel.note, "Practice swing 2 of 3");
    assert!(!panel.guide, "the setup's guide is off");
    let pendulum = panel.pendulum.expect("Weighted Club swings a pendulum");
    assert!(pendulum.top_rad.is_nan() && pendulum.trail.is_empty());
}
