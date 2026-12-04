//! The world/round and records/rounds runners fail a case they cannot rebuild on the exported day
//! beside it, or one that differs from its port. The public cases pass in golf-sim-conditions'
//! and golf-sim's round tests.

use std::{
    fs,
    path::{Path, PathBuf},
};

use golf_sim_base::{
    corpus,
    variant::{self, Dict, Variant},
};
use golf_sim_testkit::corpus::FixtureRun;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn public(key: &str) -> Variant {
    corpus::read_with_local(
        &workspace().join("testdata").join(key).join("fixture.bin"),
        None,
    )
    .unwrap()
}

fn cases(fixture: &mut Variant) -> &mut Vec<Variant> {
    let Variant::Dict(header) = fixture else {
        panic!("expected a fixture header");
    };
    let Some(Variant::Array(cases)) = header.get_mut("cases") else {
        panic!("expected cases");
    };
    &mut cases.items
}

fn first(fixture: &mut Variant) -> &mut Dict {
    match cases(fixture).first_mut() {
        Some(Variant::Dict(case)) => case,
        _ => panic!("expected a case"),
    }
}

fn child<'a>(dict: &'a mut Dict, key: &str) -> &'a mut Dict {
    match dict.get_mut(key) {
        Some(Variant::Dict(child)) => child,
        _ => panic!("expected {key}"),
    }
}

fn write(path: &Path, fixture: &Variant) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let payload = variant::encode(fixture).unwrap();
    let mut bytes = b"GSCORP01".to_vec();
    bytes.extend(u32::try_from(payload.len()).unwrap().to_le_bytes());
    bytes.extend(payload);
    fs::write(path, bytes).unwrap();
}

/// The check's report of `worlds` beside `days`, written to a scratch corpus, read on `courses`.
fn check(worlds: &Variant, days: &Variant, name: &str, courses: &Path) -> Result<String, String> {
    check_key("world/round", worlds, days, name, courses)
}

fn check_key(
    key: &str,
    fixture: &Variant,
    days: &Variant,
    name: &str,
    courses: &Path,
) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("golf-rounds-{}-{name}", std::process::id()));
    let path = dir.join(key).join("fixture.bin");
    write(&path, fixture);
    write(&dir.join("days/exported/fixture.bin"), days);
    let report = FixtureRun::read(&path, None, &[courses.to_path_buf()])
        .map_err(|error| error.to_string())
        .and_then(|run| run.check().map_err(|error| error.to_string()));
    fs::remove_dir_all(&dir).unwrap();
    report.map(|report| report.to_string())
}

fn courses() -> PathBuf {
    workspace().join("testdata/courses")
}

#[test]
fn a_world_without_its_course_is_refused() {
    let empty = std::env::temp_dir().join(format!("golf-rounds-{}-empty", std::process::id()));
    fs::create_dir_all(&empty).unwrap();
    let report = check(
        &public("world/round"),
        &public("days/exported"),
        "no-course",
        &empty,
    )
    .unwrap_err();
    fs::remove_dir_all(&empty).unwrap();
    assert!(report.contains("refusals exceed 1%"), "{report}");
}

#[test]
fn a_world_on_a_day_that_is_not_beside_it_fails() {
    let mut worlds = public("world/round");
    let day = child(child(first(&mut worlds), "input"), "day");
    *day.get_mut("id").unwrap() = "day/test-course/no-such-day".into();
    let report = check(&worlds, &public("days/exported"), "no-day", &courses()).unwrap_err();
    assert!(
        report.contains("no readable day day/test-course/no-such-day"),
        "{report}"
    );
}

#[test]
fn a_world_on_another_round_of_its_day_fails() {
    let mut worlds = public("world/round");
    let day = child(child(first(&mut worlds), "input"), "day");
    *day.get_mut("fingerprint").unwrap() = "another".into();
    let report = check(&worlds, &public("days/exported"), "fingerprint", &courses()).unwrap_err();
    assert!(report.contains("the case names another"), "{report}");
}

#[test]
fn a_world_whose_moment_differs_fails() {
    let mut worlds = public("world/round");
    let moment = child(child(first(&mut worlds), "output"), "moment");
    let Some(Variant::Float(blend)) = moment.get("blend") else {
        panic!("expected the moment's blend");
    };
    let moved = blend.value() + 0.01;
    *moment.get_mut("blend").unwrap() = moved.into();
    let report = check(&worlds, &public("days/exported"), "blend", &courses()).unwrap_err();
    assert!(report.contains("moment.blend"), "{report}");
}

/// The first public round record, decoded, changed by `change`, and encoded again into the case.
fn with_round(change: impl FnOnce(&mut Dict)) -> Variant {
    let mut rounds = public("records/rounds");
    let output = child(first(&mut rounds), "output");
    let Some(Variant::PackedByteArray(bytes)) = output.get("record") else {
        panic!("expected the round record");
    };
    let size = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let Variant::Dict(mut record) = variant::decode(&bytes[12..12 + size]).unwrap() else {
        panic!("expected the round record's dictionary");
    };
    change(&mut record);
    let body = variant::encode(&Variant::Dict(record)).unwrap();
    let mut changed = b"LLROUND1".to_vec();
    changed.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
    changed.extend(body);
    *output.get_mut("record").unwrap() = Variant::PackedByteArray(changed);
    rounds
}

fn first_hole(record: &mut Dict) -> &mut Dict {
    let Some(Variant::Array(holes)) = record.get_mut("holes") else {
        panic!("expected holes");
    };
    match holes.items.first_mut() {
        Some(Variant::Dict(hole)) => hole,
        _ => panic!("expected a hole"),
    }
}

#[test]
fn a_round_without_its_course_is_refused() {
    let empty = std::env::temp_dir().join(format!("golf-rounds-{}-empty-r", std::process::id()));
    fs::create_dir_all(&empty).unwrap();
    let report = check_key(
        "records/rounds",
        &public("records/rounds"),
        &public("days/exported"),
        "no-course-r",
        &empty,
    )
    .unwrap_err();
    fs::remove_dir_all(&empty).unwrap();
    assert!(report.contains("refusals exceed 1%"), "{report}");
}

#[test]
fn a_round_whose_card_differs_from_its_replay_fails() {
    let rounds = with_round(|record| {
        let hole = first_hole(record);
        let Some(Variant::Int(putts)) = hole.get("putts") else {
            panic!("expected putts");
        };
        let putts = putts.value() + 1;
        *hole.get_mut("putts").unwrap() = putts.into();
    });
    let report = check_key(
        "records/rounds",
        &rounds,
        &public("days/exported"),
        "putts",
        &courses(),
    )
    .unwrap_err();
    assert!(report.contains("holes[0].putts"), "{report}");
}

#[test]
fn a_round_under_another_rule_than_its_case_fails() {
    let rounds = with_round(|record| {
        let Some(Variant::Dict(rule)) = record.get_mut("pick_up_rule") else {
            panic!("expected the pick-up rule");
        };
        *rule.get_mut("over_par").unwrap() = 7.into();
    });
    let report = check_key(
        "records/rounds",
        &rounds,
        &public("days/exported"),
        "rule",
        &courses(),
    )
    .unwrap_err();
    assert!(report.contains("record.pick_up_rule"), "{report}");
}

/// Changes the setup of the first round's hole `k`, inside the hole's own record bytes.
fn with_hole_setup(k: usize, change: impl FnOnce(&mut Dict)) -> Variant {
    with_round(|record| {
        let Some(Variant::Array(holes)) = record.get_mut("holes") else {
            panic!("expected holes");
        };
        let Some(Variant::Dict(hole)) = holes.items.get_mut(k) else {
            panic!("expected hole {k}");
        };
        let Some(Variant::PackedByteArray(bytes)) = hole.get_mut("record") else {
            panic!("expected the hole's record");
        };
        let size = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let Variant::Dict(mut inner) = variant::decode(&bytes[12..12 + size]).unwrap() else {
            panic!("expected the hole record's dictionary");
        };
        change(child(&mut inner, "setup"));
        let body = variant::encode(&Variant::Dict(inner)).unwrap();
        let mut changed = b"LLHOLE01".to_vec();
        changed.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
        changed.extend(body);
        *bytes = changed;
    })
}

fn check_rounds(rounds: &Variant, name: &str) -> String {
    check_key(
        "records/rounds",
        rounds,
        &public("days/exported"),
        name,
        &courses(),
    )
    .unwrap_err()
}

#[test]
fn a_hole_that_starts_off_the_walk_fails() {
    let rounds = with_hole_setup(1, |setup| {
        let Some(Variant::Float(start)) = setup.get("tee_time_s") else {
            panic!("expected the tee time");
        };
        let later = start.value() + 1e-3;
        *setup.get_mut("tee_time_s").unwrap() = later.into();
    });
    let report = check_rounds(&rounds, "walk");
    assert!(report.contains("holes[1].tee_time_s"), "{report}");
}

#[test]
fn a_hole_with_another_seed_or_tee_fails() {
    let rounds = with_hole_setup(0, |setup| {
        let Some(Variant::Int(seed)) = setup.get("seed") else {
            panic!("expected the seed");
        };
        let other = seed.value() + 1;
        *setup.get_mut("seed").unwrap() = other.into();
    });
    let report = check_rounds(&rounds, "seed");
    assert!(report.contains("holes[0].seed"), "{report}");
    let rounds = with_hole_setup(0, |setup| {
        *setup.get_mut("tee_id").unwrap() = "middle".into();
    });
    let report = check_rounds(&rounds, "tee");
    assert!(report.contains("holes[0].tee_id"), "{report}");
}
