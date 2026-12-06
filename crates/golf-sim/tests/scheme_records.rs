use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use golf_sim::{
    action::{Action, StrokeChoice, Swing},
    console::{Console, EventKind, view::Phase},
    hole::{Hole, prompt::ActionRefusal},
    records::hole::{Entry, HoleRecord},
    setup::{HoleSetup, Profile},
};
use golf_sim_base::{
    ClubId, Real, Seed, Vec3, corpus,
    variant::{Dict, Variant},
};
use golf_sim_course::course::Course;
use golf_sim_stroke::played::{KeptCheckpoint, Played, SchemeSwing};
use golf_sim_swing::scheme::tape::Tape;
use golf_sim_testkit::reference_records::{ReferenceEntry, ReferenceHoleRecord, decode_hole};

/// A stroke played from its recorded rest comes to the reference's rest within this, as the
/// records/scheme_holes check holds it.
const REST_M: Real = 1e-3;

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

fn course() -> Arc<Course> {
    Course::open(&testdata().join("courses/test-course")).unwrap()
}

/// The reference's holes played in each swing style: each case's id, decoded record and the
/// recorded rest of each stroke.
fn reference() -> Vec<(String, ReferenceHoleRecord, Vec<Vec3>)> {
    let fixture = corpus::read(&testdata().join("records/scheme_holes/fixture.bin")).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected cases");
    };
    let cases: Vec<_> = cases
        .items
        .iter()
        .map(|case| {
            let case = case.as_dict().unwrap();
            let id = case.get("id").and_then(Variant::as_str).unwrap().to_owned();
            let output = case.get("output").and_then(Variant::as_dict).unwrap();
            let Some(Variant::PackedByteArray(bytes)) = output.get("record") else {
                panic!("{id}: expected record bytes");
            };
            let record = decode_hole(bytes, "test-course").unwrap_or_else(|e| panic!("{id}: {e}"));
            let Some(Variant::Array(strokes)) = output.get("strokes") else {
                panic!("{id}: expected strokes");
            };
            let rests = strokes
                .items
                .iter()
                .map(
                    |stroke| match stroke.as_dict().and_then(|s| s.get("rest")) {
                        Some(Variant::Vector3(rest)) => {
                            let [x, y, z] = rest.values;
                            Vec3::new(x, y, z)
                        }
                        _ => panic!("{id}: expected a rest"),
                    },
                )
                .collect();
            (id, record, rests)
        })
        .collect();
    assert_eq!(cases.len(), 6, "two holes in each of the three styles");
    cases
}

fn schemes(record: &ReferenceHoleRecord) -> Vec<&SchemeSwing> {
    record
        .entries
        .iter()
        .map(|entry| match entry {
            ReferenceEntry::Stroke(facts) => match &facts.played {
                Played::Scheme(swing) => &**swing,
                Played::Meter(_) => panic!("expected a scheme stroke"),
            },
            ReferenceEntry::Decision(_) => panic!("expected a stroke"),
        })
        .collect()
}

/// The scheme fixtures' tolerance: Weighted Club's judge agrees with the reference's within a few
/// units in the last place.
const JUDGED: Real = 1e-12;

fn close(a: Real, b: Real) -> bool {
    a.to_bits() == b.to_bits()
        || (a.is_nan() && b.is_nan())
        || (a - b).abs() <= JUDGED * a.abs().max(b.abs()).max(1.0)
}

fn same_checkpoints(a: &[KeptCheckpoint], b: &[KeptCheckpoint]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.id == b.id
                && a.side == b.side
                && a.direct == b.direct
                && close(a.position, b.position)
                && close(a.pure_position, b.pure_position)
        })
}

#[test]
fn a_reference_record_with_scheme_strokes_decodes_and_its_tapes_judge_again() {
    let mut strokes = 0;
    for (id, record, rests) in reference() {
        let swings = schemes(&record);
        assert_eq!(swings.len(), rests.len(), "{id}: one entry per stroke");
        for (n, swing) in swings.into_iter().enumerate() {
            assert!(swing.refusal().is_none(), "{id}[{n}]: this build's mapper");
            assert!(
                swing.channels.faults.is_empty(),
                "{id}[{n}]: a record keeps no faults"
            );
            let again = swing
                .judge_again()
                .unwrap_or_else(|| panic!("{id}[{n}]: the tape judges again"));
            let again = SchemeSwing::judged(&again, swing.guide);
            assert_eq!(again.impact_usec, swing.impact_usec, "{id}[{n}]: impact");
            assert_eq!(again.judge, swing.judge, "{id}[{n}]: judge version");
            assert!(
                again
                    .channels
                    .numbers()
                    .iter()
                    .zip(swing.channels.numbers())
                    .all(|(&a, b)| close(a, b)),
                "{id}[{n}]: the channels judge again to the stored ones: {:?} != {:?}",
                again.channels.numbers(),
                swing.channels.numbers()
            );
            assert!(
                same_checkpoints(&again.checkpoints, &swing.checkpoints),
                "{id}[{n}]: the checkpoints judge again to the stored ones: {:?} != {:?}",
                again.checkpoints,
                swing.checkpoints
            );
            strokes += 1;
        }
    }
    assert!(strokes >= 9, "{strokes} scheme strokes");
}

#[test]
fn the_reference_scheme_strokes_play_to_their_rests() {
    let course = course();
    for (id, record, rests) in reference() {
        let mut hole = Hole::start(course.clone(), record.setup.clone()).unwrap();
        for (n, (entry, rest)) in record.entries.iter().zip(rests).enumerate() {
            let ReferenceEntry::Stroke(facts) = entry else {
                panic!("{id}: expected a stroke");
            };
            assert_eq!(
                facts.rest, rest,
                "{id}[{n}]: the entry's rest is the stroke's"
            );
            let step = hole
                .act_recorded((**facts).clone(), rest)
                .unwrap_or_else(|e| panic!("{id}[{n}]: {e}"));
            let played = step.stroke.unwrap().outcome.rest;
            let delta = (played - rest).length();
            assert!(delta <= REST_M, "{id}[{n}]: rest differs by {delta} m");
        }
    }
}

/// Plays each reference hole's scheme strokes again through `Hole::act`, from the stored swings.
fn replayed(course: &Arc<Course>, record: &ReferenceHoleRecord) -> Hole {
    let mut hole = Hole::start(course.clone(), record.setup.clone()).unwrap();
    for entry in &record.entries {
        let ReferenceEntry::Stroke(facts) = entry else {
            panic!("expected a stroke");
        };
        let Played::Scheme(swing) = &facts.played else {
            panic!("expected a scheme stroke");
        };
        let mut choice = StrokeChoice::stock(facts.club_id, Vec3::ZERO)
            .with_aim_direction(facts.aim)
            .with_scheme((**swing).clone());
        choice.address = facts.address.clone();
        choice.flagstick_in = Some(facts.flagstick_in);
        hole.act(Action::Stroke(choice)).unwrap();
    }
    hole
}

#[test]
fn a_record_with_scheme_strokes_round_trips_and_resumes_to_the_same_rests() {
    let course = course();
    for (id, reference, _) in reference() {
        let hole = replayed(&course, &reference);
        let bytes = hole.record().to_bytes().unwrap();
        let read = HoleRecord::from_bytes(&bytes).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(read.to_bytes().unwrap(), bytes, "{id}: the same bytes");
        let resumed = Hole::resume(course.clone(), &bytes).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(resumed.record().to_bytes().unwrap(), bytes, "{id}: resumes");
        let rests = |hole: &Hole| -> Vec<Vec3> {
            hole.record()
                .entries
                .iter()
                .filter_map(|entry| match entry {
                    Entry::Stroke(stroke) => Some(stroke.facts.rest),
                    Entry::Decision(_) => None,
                })
                .collect()
        };
        assert_eq!(rests(&resumed), rests(&hole), "{id}: to the same rests");
        for (n, entry) in read.entries.iter().enumerate() {
            let Entry::Stroke(stroke) = entry else {
                continue;
            };
            assert!(
                stroke.facts.played.meter().is_none() && stroke.swing.get("execution").is_none(),
                "{id}[{n}]: a scheme stroke has no execution"
            );
        }
    }
}

#[test]
fn a_record_whose_scheme_stroke_needs_another_mapper_is_refused() {
    let course = course();
    let (_, reference, _) = reference().remove(0);
    let hole = replayed(&course, &reference);
    let mut record = hole.record().clone();
    let Entry::Stroke(stroke) = &mut record.entries[0] else {
        panic!("expected a stroke");
    };
    let Played::Scheme(swing) = &mut stroke.facts.played else {
        panic!("expected a scheme stroke");
    };
    swing.mapper = "0.0.9".into();
    let error = Hole::resume(course, &record.to_bytes().unwrap())
        .err()
        .unwrap();
    assert!(
        error.to_string().contains("swing mapper version 0.0.9"),
        "{error}"
    );
}

#[test]
fn a_scheme_entry_refuses_a_style_this_build_does_not_list() {
    let (_, reference, _) = reference().remove(0);
    let mut entry: Dict = golf_sim::records::swing_entry::to_dict(schemes(&reference)[0]);
    *entry.get_mut("scheme").unwrap() = "stub".into();
    let error = golf_sim::records::swing_entry::read(&entry, "swing").unwrap_err();
    assert!(error.to_string().contains("swing.scheme"), "{error}");
}

/// The first stroke of the first reference hole: its club, its aim and its swing.
fn first_stroke() -> (ClubId, Vec3, SchemeSwing) {
    let (_, reference, _) = reference().remove(0);
    let ReferenceEntry::Stroke(facts) = &reference.entries[0] else {
        panic!("expected a stroke");
    };
    let Played::Scheme(swing) = &facts.played else {
        panic!("expected a scheme stroke");
    };
    (facts.club_id, facts.aim, (**swing).clone())
}

/// The launch of `choice` played from the tee of hole 1 on a hole seeded `seed`.
fn launch_at(seed: i64, choice: StrokeChoice) -> golf_sim::physics::values::Launch {
    let course = course();
    let setup = HoleSetup::standard(&course, 1, Seed(seed));
    let mut hole = Hole::start(course, setup).unwrap();
    let step = hole.act(Action::Stroke(choice)).unwrap();
    step.stroke.unwrap().playback.launch.unwrap()
}

#[test]
fn a_scheme_stroke_draws_no_meter_noise() {
    let (club, aim, swing) = first_stroke();
    let choice = StrokeChoice::stock(club, Vec3::ZERO).with_aim_direction(aim);
    let exact = choice.clone().with_swing(Swing::Exact {
        power: 0.9,
        timing_fault: 0.0,
        strike_m: None,
    });
    assert_ne!(
        launch_at(1, exact.clone()),
        launch_at(2, exact),
        "an exact swing draws the meter's hidden noise from the hole's seed"
    );
    let scheme = choice.with_scheme(swing);
    assert_eq!(
        launch_at(1, scheme.clone()),
        launch_at(2, scheme),
        "a scheme swing plays its channels alone"
    );
}

#[test]
fn a_console_plays_a_scheme_stroke_as_the_hole_plays_it_and_replays() {
    let (club, aim, swing) = first_stroke();
    let course = course();
    let setup = HoleSetup::standard(&course, 1, Seed(1));
    let profile = Profile {
        settings: setup.settings,
        ..Profile::default()
    };
    let mut console = Console::new(Hole::start(course.clone(), setup).unwrap(), profile);
    let mut hole = console.hole().clone();
    let now = swing.tape.start_usec;
    console.advance(now).unwrap();
    let events = console
        .stroke_scheme(now, club, aim, swing.clone())
        .unwrap();
    assert_eq!(
        events.iter().map(|event| event.kind).collect::<Vec<_>>(),
        [EventKind::Impact, EventKind::PhaseChanged]
    );
    assert_eq!(console.view(now).stroke.phase, Phase::Watch);
    assert_eq!(
        console.stroke_scheme(now, club, aim, swing.clone()),
        Err(ActionRefusal::NotAtAddress),
        "a second is refused during the watch"
    );
    let choice = StrokeChoice::stock(club, Vec3::ZERO)
        .with_aim_direction(aim)
        .with_scheme(swing);
    let step = hole.act(Action::Stroke(choice)).unwrap();
    assert_eq!(console.last_result(), step.stroke.as_ref());
    // A scheme swing's power is NaN when it takes the address's length, so records compare as bytes.
    let bytes = console.hole().record().to_bytes().unwrap();
    assert_eq!(hole.record().to_bytes().unwrap(), bytes);
    let resumed = Hole::resume(course, &bytes).unwrap();
    assert_eq!(resumed.record().to_bytes().unwrap(), bytes);
}

/// Each style's recorded putter tape, the first demo of its putt head.
fn putter_tapes() -> Vec<Tape> {
    ["swing/schemes", "swing/weighted_club"]
        .into_iter()
        .flat_map(|key| {
            let fixture = corpus::read(&testdata().join(key).join("fixture.bin")).unwrap();
            let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases").cloned()
            else {
                panic!("{key}: expected cases");
            };
            cases.items
        })
        .filter_map(|case| {
            let case = case.as_dict()?;
            let id = case.get("id")?.as_str()?;
            let parts: Vec<&str> = id.split('/').collect();
            (parts.get(1) == Some(&"putter") && id.ends_with("/demo/0"))
                .then(|| Tape::from_variant(case.get("input")?.as_dict()?.get("tape")?))
                .flatten()
        })
        .collect()
}

#[test]
fn a_hole_plays_a_putt_in_each_style_from_its_tape_and_its_record_replays() {
    let tapes = putter_tapes();
    let styles: Vec<&str> = tapes.iter().map(|tape| tape.scheme.as_str()).collect();
    assert_eq!(
        styles,
        ["rolled_chord", "rolled_chord_two_key", "weighted_club"],
        "one putt in each style"
    );
    let course = course();
    for mut tape in tapes {
        assert_eq!(tape.spec.club_id, "putter", "{}", tape.scheme);
        // The hole takes a step-in after its settle, so the recorded tape moves to start at 1 s.
        let shift = 1_000_000 - tape.start_usec;
        tape.start_usec += shift;
        for stamp in &mut tape.stamps {
            stamp.usec += shift;
        }
        let swing = SchemeSwing::from_tape(&tape, None).unwrap();
        let setup = HoleSetup::standard(&course, 1, Seed(1));
        let mut hole = Hole::start(course.clone(), setup).unwrap();
        let mut putt = StrokeChoice::stock(ClubId::Putter, Vec3::ZERO).with_scheme(swing);
        putt.address.swing_length = tape.spec.swing_length;
        let step = hole.act(Action::Stroke(putt)).unwrap();
        assert!(
            step.stroke.is_some(),
            "{}: the putt plays from its channels",
            tape.scheme
        );
        let Entry::Stroke(entry) = &hole.record().entries[0] else {
            panic!("{}: expected a stroke", tape.scheme);
        };
        assert!(
            matches!(&entry.facts.played, Played::Scheme(kept)
                if kept.tape.scheme == tape.scheme && kept.tape.stamps == tape.stamps && kept.tape.spec.club_id == "putter"),
            "{}: the record keeps the scheme swing with its tape",
            tape.scheme
        );
        let bytes = hole.record().to_bytes().unwrap();
        let resumed = Hole::resume(course.clone(), &bytes).unwrap();
        assert_eq!(
            resumed.record().to_bytes().unwrap(),
            bytes,
            "{}",
            tape.scheme
        );
    }
}

#[test]
fn a_first_scheme_stroke_through_the_hole_meets_the_reference_gust() {
    let course = course();
    for (id, reference, _) in reference() {
        let ReferenceEntry::Stroke(facts) = &reference.entries[0] else {
            panic!("{id}: expected a stroke");
        };
        let hole = replayed(&course, &reference);
        let Entry::Stroke(stroke) = &hole.record().entries[0] else {
            panic!("{id}: expected a stroke");
        };
        assert_eq!(
            stroke.facts.gust_time_s.to_bits(),
            facts.gust_time_s.to_bits(),
            "{id}: the recorder stepped in 0.25 s after the address, as Hole::act takes it"
        );
    }
}

#[test]
fn a_scheme_stroke_that_steps_in_before_the_settle_is_refused() {
    let (club, aim, mut swing) = first_stroke();
    let shift = swing.tape.start_usec;
    swing.tape.start_usec -= shift;
    for stamp in &mut swing.tape.stamps {
        stamp.usec -= shift;
    }
    swing.impact_usec -= shift;
    let course = course();
    let mut hole = Hole::start(course.clone(), HoleSetup::standard(&course, 1, Seed(1))).unwrap();
    let choice = StrokeChoice::stock(club, Vec3::ZERO)
        .with_aim_direction(aim)
        .with_scheme(swing);
    let error = hole.act(Action::Stroke(choice)).unwrap_err();
    assert!(error.to_string().contains("start_usec"), "{error}");
}

#[test]
fn a_stroke_with_an_execution_and_a_scheme_swing_is_refused() {
    let course = course();
    let (_, reference, _) = reference().remove(0);
    let bytes = replayed(&course, &reference).record().to_bytes().unwrap();
    let mut record = golf_sim::records::hole::decode_envelope(&bytes).unwrap();
    let Some(Variant::Array(entries)) = record.get_mut("entries") else {
        panic!("expected entries");
    };
    let Variant::Dict(entry) = &mut entries.items[0] else {
        panic!("expected an entry");
    };
    let execution = Dict::new(vec![("power".into(), 0.8.into())]);
    let mut fields = entry.entries().to_vec();
    fields.push(("execution".into(), Variant::Dict(execution)));
    *entry = Dict::new(fields);
    let body = golf_sim_base::variant::encode(&Variant::Dict(record)).unwrap();
    let mut mixed = b"LLHOLE01".to_vec();
    mixed.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
    mixed.extend_from_slice(&body);
    let error = Hole::resume(course, &mixed).err().unwrap();
    assert!(error.to_string().contains("execution"), "{error}");
}

/// A partial Rolled Chord tape plays its planned swing length at the console, as it does through
/// `Hole::act` with the address at that length: its power channel takes the address's length.
#[test]
fn a_partial_scheme_tape_plays_its_planned_length_at_the_console() {
    let (club, aim, swing) = first_stroke();
    assert!(
        swing.tape.scheme.starts_with("rolled_chord"),
        "{}",
        swing.tape.scheme
    );
    let mut tape = swing.tape.clone();
    tape.spec.swing_length = 0.6;
    let partial = SchemeSwing::from_tape(&tape, None).unwrap();
    assert!(
        partial.channels.power.is_nan(),
        "Rolled Chord's power is the address's length"
    );

    let course = course();
    let setup = HoleSetup::standard(&course, 1, Seed(1));
    let profile = Profile {
        settings: setup.settings,
        ..Profile::default()
    };
    let mut console = Console::new(Hole::start(course.clone(), setup).unwrap(), profile);
    let mut hole = console.hole().clone();
    let now = partial.tape.start_usec;
    console.advance(now).unwrap();
    console
        .stroke_scheme(now, club, aim, partial.clone())
        .unwrap();
    let at_console = console.last_result().unwrap().playback.launch.unwrap();

    let mut choice = StrokeChoice::stock(club, Vec3::ZERO)
        .with_aim_direction(aim)
        .with_scheme(partial);
    choice.address.swing_length = 0.6;
    let step = hole.act(Action::Stroke(choice)).unwrap();
    let through_hole = step.stroke.unwrap().playback.launch.unwrap();
    assert_eq!(
        at_console, through_hole,
        "the console plays the tape at its planned length: {:?} against {:?}",
        at_console.velocity, through_hole.velocity
    );
}

/// `Hole::act` plays a scheme tape at its planned swing length with a stock address, as the
/// console does: a Rolled Chord tape planned at 0.75 or 0.5 launches as it does at the console,
/// and slower than the full tape.
#[test]
fn a_partial_scheme_tape_plays_its_planned_length_through_the_hole() {
    let (club, aim, swing) = first_stroke();
    let course = course();
    let setup = HoleSetup::standard(&course, 1, Seed(1));
    let profile = Profile {
        settings: setup.settings,
        ..Profile::default()
    };
    let full_speed = {
        let mut hole = Hole::start(course.clone(), setup.clone()).unwrap();
        let choice = StrokeChoice::stock(club, Vec3::ZERO)
            .with_aim_direction(aim)
            .with_scheme(swing.clone());
        let step = hole.act(Action::Stroke(choice)).unwrap();
        step.stroke
            .unwrap()
            .playback
            .launch
            .unwrap()
            .velocity
            .length()
    };
    for length in [0.75, 0.5] {
        let mut tape = swing.tape.clone();
        tape.spec.swing_length = length;
        let partial = SchemeSwing::from_tape(&tape, None).unwrap();
        let mut console = Console::new(
            Hole::start(course.clone(), setup.clone()).unwrap(),
            profile.clone(),
        );
        let mut hole = console.hole().clone();
        let now = partial.tape.start_usec;
        console.advance(now).unwrap();
        console
            .stroke_scheme(now, club, aim, partial.clone())
            .unwrap();
        let at_console = console.last_result().unwrap().playback.launch.unwrap();
        let choice = StrokeChoice::stock(club, Vec3::ZERO)
            .with_aim_direction(aim)
            .with_scheme(partial);
        let step = hole.act(Action::Stroke(choice)).unwrap();
        let through_hole = step.stroke.unwrap().playback.launch.unwrap();
        assert_eq!(
            at_console, through_hole,
            "{length}: the hole plays the tape at its planned length: {:?} against {:?}",
            at_console.velocity, through_hole.velocity
        );
        assert!(
            through_hole.velocity.length() < full_speed,
            "{length}: {} m/s against the full tape's {full_speed}",
            through_hole.velocity.length()
        );
    }
}
