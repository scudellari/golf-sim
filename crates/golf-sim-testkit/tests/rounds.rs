//! The world/round runner checks a world on the exported day beside it, and fails a world it
//! cannot rebuild or that differs from its port.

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
    let dir = std::env::temp_dir().join(format!("golf-rounds-{}-{name}", std::process::id()));
    let path = dir.join("world/round/fixture.bin");
    write(&path, worlds);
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
fn the_public_worlds_pass_on_their_days() {
    let report = check(
        &public("world/round"),
        &public("days/exported"),
        "public",
        &courses(),
    )
    .unwrap();
    assert!(report.contains("checked "), "{report}");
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
