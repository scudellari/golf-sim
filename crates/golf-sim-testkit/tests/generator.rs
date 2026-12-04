//! The generator/engine runner plays each recorded generation again with golf-sim's engine and
//! fails a run, a stream, a retry, a safe default or an error that is not the reference's.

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
    corpus::read(&workspace().join("testdata/generator/engine/fixture.bin")).unwrap()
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

fn check(fixture: &Variant, name: &str) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("golf-generator-{}-{name}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("fixture.bin");
    let payload = variant::encode(fixture).unwrap();
    let mut bytes = b"GSCORP01".to_vec();
    bytes.extend(u32::try_from(payload.len()).unwrap().to_le_bytes());
    bytes.extend(payload);
    fs::write(&path, bytes).unwrap();
    let run = FixtureRun::read(&path, None, &[workspace().join("testdata/courses")]).unwrap();
    let report = run.check();
    fs::remove_dir_all(&dir).unwrap();
    report
        .map(|report| report.to_string())
        .map_err(|error| error.to_string())
}

fn count(fixture: &mut Variant) -> usize {
    cases(fixture).len()
}

#[test]
fn the_public_runs_pass() {
    let mut fixture = public();
    let n = count(&mut fixture);
    let report = check(&fixture, "public").unwrap();
    assert!(report.contains(&format!("checked {n} cases")), "{report}");
}

#[test]
fn a_stream_seed_that_is_not_the_reference_s_fails() {
    let mut fixture = public();
    let Some(Variant::PackedInt64Array(streams)) =
        case(&mut fixture, "engine/test-course/1").get_mut("streams")
    else {
        panic!("expected streams");
    };
    streams[40] += 1;
    let report = check(&fixture, "stream").unwrap_err();
    assert!(report.contains("output.streams[40]"), "{report}");
}

#[test]
fn a_recorded_failure_blamed_on_another_pass_changes_the_retries() {
    let mut fixture = public();
    let row = case(&mut fixture, "engine/test-course/forced/moisture");
    let Some(Variant::Array(iterations)) = row.get_mut("iterations") else {
        panic!("expected iterations");
    };
    let Variant::Dict(first) = &mut iterations.items[0] else {
        panic!("expected an iteration");
    };
    let Some(Variant::Array(failures)) = first.get_mut("failures") else {
        panic!("expected failures");
    };
    let Variant::Dict(failure) = &mut failures.items[0] else {
        panic!("expected a failure");
    };
    // The forced check blames its row's pass whatever a case records, so the blame moves only
    // through a check that names its cause by the hour. Its message moves the log.
    *failure.get_mut("message").unwrap() = "another message".into();
    let report = check(&fixture, "message").unwrap_err();
    assert!(report.contains("output.log[0]"), "{report}");
}

#[test]
fn a_pass_without_safe_defaults_in_the_table_fails_its_forced_case() {
    let mut fixture = public();
    let table = case(&mut fixture, "engine/test-course/table");
    let Some(Variant::Array(passes)) = table.get_mut("passes") else {
        panic!("expected passes");
    };
    let Variant::Dict(moisture) = passes
        .items
        .iter_mut()
        .find(|row| {
            row.as_dict()
                .and_then(|row| row.get("id"))
                .and_then(Variant::as_str)
                == Some("moisture")
        })
        .unwrap()
    else {
        panic!("expected a pass row");
    };
    *moisture.get_mut("safe").unwrap() = Variant::Bool(false);
    let report = check(&fixture, "safe").unwrap_err();
    assert!(
        report.contains("failed 1 cases") && report.contains("engine/test-course/forced/moisture"),
        "{report}"
    );
}

#[test]
fn a_table_with_a_problem_fails_its_table_case() {
    let mut fixture = public();
    let table = case(&mut fixture, "engine/test-course/table");
    let Some(Variant::Array(passes)) = table.get_mut("passes") else {
        panic!("expected passes");
    };
    let Variant::Dict(calendar) = &mut passes.items[0] else {
        panic!("expected a pass row");
    };
    *calendar.get_mut("scope").unwrap() = "hour".into();
    let report = check(&fixture, "scope").unwrap_err();
    assert!(
        report.contains("engine/test-course/table") && report.contains("output.problems"),
        "{report}"
    );
}
