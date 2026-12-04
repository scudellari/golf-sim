//! The checks runner calls each check again on the layers the reference checked, and fails a call
//! whose message or blamed pass is not the reference's.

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
    corpus::read(&workspace().join("testdata/generator/checks/fixture.bin")).unwrap()
}

fn calls(fixture: &mut Variant) -> impl Iterator<Item = &mut Dict> {
    let Variant::Dict(header) = fixture else {
        panic!("expected a fixture header");
    };
    let Some(Variant::Array(cases)) = header.get_mut("cases") else {
        panic!("expected cases");
    };
    cases.items.iter_mut().flat_map(|case| {
        let Variant::Dict(case) = case else {
            panic!("expected a case");
        };
        let Some(Variant::Array(calls)) = case.get_mut("calls") else {
            panic!("expected calls");
        };
        calls.items.iter_mut().map(|call| match call {
            Variant::Dict(call) => call,
            _ => panic!("expected a call"),
        })
    })
}

/// The check's report of `fixture`, written in the corpus layout beside the analysis its checks
/// read.
fn check(fixture: &Variant, name: &str) -> Result<String, String> {
    let root = std::env::temp_dir().join(format!("golf-checks-{}-{name}", std::process::id()));
    let dir = root.join("generator/checks");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(root.join("generator/analysis")).unwrap();
    fs::copy(
        workspace().join("testdata/generator/analysis/fixture.bin"),
        root.join("generator/analysis/fixture.bin"),
    )
    .unwrap();
    let path = dir.join("fixture.bin");
    let payload = variant::encode(fixture).unwrap();
    let mut bytes = b"GSCORP01".to_vec();
    bytes.extend(u32::try_from(payload.len()).unwrap().to_le_bytes());
    bytes.extend(payload);
    fs::write(&path, bytes).unwrap();
    let run = FixtureRun::read(&path, None, &[workspace().join("testdata/courses")]).unwrap();
    let report = run.check();
    fs::remove_dir_all(&root).unwrap();
    report
        .map(|report| report.to_string())
        .map_err(|error| error.to_string())
}

fn text<'a>(call: &'a Dict, key: &str) -> &'a str {
    call.get(key).and_then(Variant::as_str).unwrap()
}

#[test]
fn every_public_call_of_every_check_passes_and_one_fails() {
    let mut fixture = public();
    let called: Vec<(String, bool)> = calls(&mut fixture)
        .map(|call| {
            (
                text(call, "check").to_owned(),
                !text(call, "message").is_empty(),
            )
        })
        .collect();
    let table = golf_sim_conditions::engine::checks::table();
    for row in &table {
        assert!(
            called.iter().any(|(id, _)| *id == row.id),
            "the public calls run {}",
            row.id
        );
    }
    assert!(
        called.iter().any(|(_, failed)| *failed),
        "a public call fails"
    );
    let Some(Variant::Array(cases)) = fixture.as_dict().and_then(|header| header.get("cases"))
    else {
        panic!("expected cases");
    };
    let n = cases.items.len();
    let report = check(&fixture, "public").unwrap();
    assert!(report.contains(&format!("checked {n} cases")), "{report}");
}

#[test]
fn a_call_that_blames_another_pass_fails() {
    let mut fixture = public();
    let call = calls(&mut fixture)
        .find(|call| !text(call, "message").is_empty())
        .unwrap();
    *call.get_mut("blames").unwrap() = Variant::String("history".into());
    let report = check(&fixture, "blames").unwrap_err();
    assert!(report.contains("blames"), "{report}");
}

#[test]
fn a_call_that_passes_where_the_reference_failed_fails() {
    let mut fixture = public();
    let call = calls(&mut fixture)
        .find(|call| text(call, "message").is_empty() && text(call, "check") == "pins_hold")
        .unwrap();
    *call.get_mut("message").unwrap() = Variant::String("the pin of hole 1 holds to 0.00 m".into());
    let report = check(&fixture, "message").unwrap_err();
    assert!(report.contains("message"), "{report}");
}
