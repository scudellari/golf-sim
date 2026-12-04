//! The days/exported runner fails a day it cannot check, and a day that differs from its port.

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

fn public() -> Variant {
    corpus::read(&workspace().join("testdata/days/exported/fixture.bin")).unwrap()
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

fn case<'a>(fixture: &'a mut Variant, id: &str) -> &'a mut Dict {
    cases(fixture)
        .iter_mut()
        .find_map(|case| match case {
            Variant::Dict(dict) if dict.get("id").and_then(Variant::as_str) == Some(id) => {
                Some(dict)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no case {id}"))
}

fn child<'a>(dict: &'a mut Dict, key: &str) -> &'a mut Dict {
    match dict.get_mut(key) {
        Some(Variant::Dict(child)) => child,
        _ => panic!("expected {key}"),
    }
}

/// The check's report of `fixture`, written to a scratch file, read on `course_dir`.
fn check(fixture: &Variant, name: &str, course_dir: &Path) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("golf-days-{}-{name}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("fixture.bin");
    let payload = variant::encode(fixture).unwrap();
    let mut bytes = b"GSCORP01".to_vec();
    bytes.extend(u32::try_from(payload.len()).unwrap().to_le_bytes());
    bytes.extend(payload);
    fs::write(&path, bytes).unwrap();
    let run = FixtureRun::read(&path, None, &[course_dir.to_path_buf()]).unwrap();
    let report = run.check();
    fs::remove_dir_all(&dir).unwrap();
    report
        .map(|report| report.to_string())
        .map_err(|error| error.to_string())
}

fn courses() -> PathBuf {
    workspace().join("testdata/courses")
}

#[test]
fn the_public_days_pass() {
    let report = check(&public(), "public", &courses()).unwrap();
    assert!(report.contains("checked 17 cases"), "{report}");
}

#[test]
fn a_day_without_its_course_is_refused() {
    let empty = std::env::temp_dir().join(format!("golf-days-{}-empty", std::process::id()));
    fs::create_dir_all(&empty).unwrap();
    let report = check(&public(), "no-course", &empty).unwrap_err();
    fs::remove_dir_all(&empty).unwrap();
    assert!(report.contains("refusals exceed 1%"), "{report}");
}

#[test]
fn a_day_without_its_analysis_fails() {
    let mut fixture = public();
    cases(&mut fixture).retain(|case| {
        case.as_dict()
            .and_then(|case| case.get("id"))
            .and_then(Variant::as_str)
            .is_some_and(|id| !id.starts_with("analysis/"))
    });
    let report = check(&fixture, "no-analysis", &courses()).unwrap_err();
    assert!(report.contains("no readable analysis case"), "{report}");
}

#[test]
fn a_refused_request_with_another_problem_fails() {
    let mut fixture = public();
    *case(&mut fixture, "day/test-course/custom/3")
        .get_mut("error")
        .unwrap() = "another problem".into();
    let report = check(&fixture, "error", &courses()).unwrap_err();
    assert!(report.contains("output.error"), "{report}");
}

#[test]
fn a_pin_on_its_side_of_the_green_keeps_its_side() {
    let mut fixture = public();
    let day = case(&mut fixture, "day/test-course/1");
    let report = child(child(day, "info"), "greens_report");
    let Some(Variant::Array(pins)) = report.get_mut("pins") else {
        panic!("expected pins");
    };
    let Variant::Dict(pin) = &mut pins.items[0] else {
        panic!("expected a pin");
    };
    let side = pin.get("side").and_then(Variant::as_str).unwrap();
    let other = if side == "left" { "right" } else { "left" };
    *pin.get_mut("side").unwrap() = other.into();
    let report = check(&fixture, "side", &courses()).unwrap_err();
    assert!(report.contains("greens_report.pins[0].side"), "{report}");
}

#[test]
fn a_day_without_its_greens_report_fails() {
    let mut fixture = public();
    let day = case(&mut fixture, "day/test-course/1");
    let info = child(day, "info");
    let kept: Vec<_> = info
        .entries()
        .iter()
        .filter(|(key, _)| key.as_str() != Some("greens_report"))
        .cloned()
        .collect();
    *info = Dict::new(kept);
    let report = check(&fixture, "no-report", &courses()).unwrap_err();
    assert!(report.contains("greens_report"), "{report}");
}
