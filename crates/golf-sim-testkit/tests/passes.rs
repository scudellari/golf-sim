//! The passes runner plays each recorded run of a pass again on the layers it read, and fails
//! one whose writes are not the reference's: passes-a (the calendar, weather pattern, history and
//! timeline) and passes-b (the maintenance, rough, wear, moisture, firmness and green speed).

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
    corpus::read(&workspace().join("testdata/generator/passes-a/fixture.bin")).unwrap()
}

fn public_b() -> Variant {
    corpus::read(&workspace().join("testdata/generator/passes-b/fixture.bin")).unwrap()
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

/// The check's report of `fixture`, written in the corpus layout beside the analysis its passes
/// read.
fn check(fixture: &Variant, name: &str) -> Result<String, String> {
    let Variant::Dict(header) = fixture else {
        panic!("expected a fixture header");
    };
    let key = header.get("layer").and_then(Variant::as_str).unwrap();
    let root = std::env::temp_dir().join(format!("golf-passes-{}-{name}", std::process::id()));
    let dir = root.join(key);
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

#[test]
fn the_public_runs_of_each_pass_pass() {
    let mut fixture = public();
    let n = cases(&mut fixture).len();
    let passes: Vec<String> = cases(&mut fixture)
        .iter()
        .filter_map(|case| case.as_dict()?.get("pass")?.as_str().map(str::to_owned))
        .collect();
    for pass in ["calendar", "weather_pattern", "history", "timeline"] {
        assert!(
            passes.iter().any(|p| p == pass),
            "the public cases run {pass}"
        );
    }
    let report = check(&fixture, "public").unwrap();
    assert!(report.contains(&format!("checked {n} cases")), "{report}");
}

fn first_of<'a>(fixture: &'a mut Variant, pass: &str, safe: bool) -> &'a mut Dict {
    cases(fixture)
        .iter_mut()
        .find_map(|case| match case {
            Variant::Dict(dict)
                if dict.get("pass").and_then(Variant::as_str) == Some(pass)
                    && dict.get("safe") == Some(&Variant::Bool(safe)) =>
            {
                Some(dict)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {pass} case"))
}

#[test]
fn a_run_on_another_stream_fails() {
    let mut fixture = public();
    let case = first_of(&mut fixture, "history", false);
    let Some(Variant::Int(seed)) = case.get_mut("try_seed") else {
        panic!("expected a try seed");
    };
    *seed = (seed.value() + 1).into();
    let report = check(&fixture, "stream").unwrap_err();
    assert!(report.contains("output.writes.history"), "{report}");
}

#[test]
fn the_safe_defaults_are_not_the_run() {
    let mut fixture = public();
    let case = first_of(&mut fixture, "timeline", true);
    *case.get_mut("safe").unwrap() = Variant::Bool(false);
    let report = check(&fixture, "safe").unwrap_err();
    assert!(report.contains("output.writes"), "{report}");
}

#[test]
fn the_tables_are_the_reference_s() {
    use golf_sim_conditions::{
        engine::{checks, table},
        layers::Scope,
    };
    let mut engine =
        corpus::read(&workspace().join("testdata/generator/engine/fixture.bin")).unwrap();
    let recorded = case(&mut engine, "engine/test-course/table");
    let rows = |key: &str| -> Vec<Dict> {
        let Some(Variant::Array(rows)) = recorded.get(key) else {
            panic!("expected the table's {key}");
        };
        rows.items
            .iter()
            .filter_map(|row| row.as_dict().cloned())
            .collect()
    };
    let names = |value: Option<&Variant>| -> Vec<String> {
        match value {
            Some(Variant::Array(names)) => names
                .items
                .iter()
                .map(|n| n.as_str().unwrap().to_owned())
                .collect(),
            Some(Variant::PackedStringArray(names)) => names.clone(),
            _ => panic!("expected names"),
        }
    };
    let scope_name = |scope: Scope| {
        if scope == Scope::Round {
            "round"
        } else {
            "hour"
        }
    };
    let text = |row: &Dict, key: &str| row.get(key).and_then(Variant::as_str).map(str::to_owned);
    let passes = table::table();
    let pass_rows = rows("passes");
    assert_eq!(
        passes
            .iter()
            .map(|pass| Some(pass.id.clone()))
            .collect::<Vec<_>>(),
        pass_rows
            .iter()
            .map(|row| text(row, "id"))
            .collect::<Vec<_>>(),
        "the passes, in the reference's order"
    );
    for (pass, row) in passes.iter().zip(&pass_rows) {
        assert_eq!(
            text(row, "scope").as_deref(),
            Some(scope_name(pass.scope)),
            "{} scope",
            pass.id
        );
        assert_eq!(names(row.get("reads")), pass.reads, "{} reads", pass.id);
        assert_eq!(names(row.get("writes")), pass.writes, "{} writes", pass.id);
        assert_eq!(
            row.get("safe"),
            Some(&Variant::Bool(pass.safe.is_some())),
            "{} safe",
            pass.id
        );
    }
    let checks = checks::table();
    let check_rows = rows("checks");
    assert_eq!(
        checks
            .iter()
            .map(|check| Some(check.id.clone()))
            .collect::<Vec<_>>(),
        check_rows
            .iter()
            .map(|row| text(row, "id"))
            .collect::<Vec<_>>(),
        "the checks, in the reference's order"
    );
    for (check, row) in checks.iter().zip(&check_rows) {
        assert_eq!(
            text(row, "family"),
            Some(check.family.clone()),
            "{} family",
            check.id
        );
        assert_eq!(
            text(row, "scope").as_deref(),
            Some(scope_name(check.scope)),
            "{} scope",
            check.id
        );
        assert_eq!(
            text(row, "blames"),
            Some(check.blames.clone()),
            "{} blames",
            check.id
        );
        assert_eq!(
            row.get("blame_of"),
            Some(&Variant::Bool(check.blame_of.is_some())),
            "{} blame_of",
            check.id
        );
    }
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

#[test]
fn the_public_runs_of_each_pass_b_pass() {
    let mut fixture = public_b();
    let n = cases(&mut fixture).len();
    let passes: Vec<String> = cases(&mut fixture)
        .iter()
        .filter_map(|case| case.as_dict()?.get("pass")?.as_str().map(str::to_owned))
        .collect();
    for pass in [
        "maintenance",
        "rough",
        "wear",
        "moisture",
        "firmness",
        "green_speed",
    ] {
        assert!(
            passes.iter().any(|p| p == pass),
            "the public cases run {pass}"
        );
    }
    let report = check(&fixture, "public-b").unwrap();
    assert!(report.contains(&format!("checked {n} cases")), "{report}");
}

#[test]
fn a_wear_run_on_another_stream_fails() {
    let mut fixture = public_b();
    let case = cases(&mut fixture)
        .iter_mut()
        .find_map(|case| match case {
            Variant::Dict(dict)
                if dict.get("pass").and_then(Variant::as_str) == Some("wear")
                    && dict.get("safe") == Some(&Variant::Bool(false)) =>
            {
                Some(dict)
            }
            _ => None,
        })
        .unwrap();
    let Some(Variant::Int(seed)) = case.get_mut("try_seed") else {
        panic!("expected a try seed");
    };
    *seed = (seed.value() + 1).into();
    let report = check(&fixture, "wear").unwrap_err();
    assert!(report.contains("output.writes.wear"), "{report}");
}

#[test]
fn a_moisture_one_single_precision_step_away_fails() {
    let mut fixture = public_b();
    let case = cases(&mut fixture)
        .iter_mut()
        .find_map(|case| match case {
            Variant::Dict(dict)
                if dict.get("pass").and_then(Variant::as_str) == Some("moisture") =>
            {
                Some(dict)
            }
            _ => None,
        })
        .unwrap();
    let Some(Variant::Dict(writes)) = case.get_mut("writes") else {
        panic!("expected writes");
    };
    let Some(Variant::PackedFloat32Array(moisture)) = writes.get_mut("moisture") else {
        panic!("expected moisture");
    };
    moisture[0] = f64::from(f32::from_bits((moisture[0] as f32).to_bits() + 1));
    let report = check(&fixture, "moisture-step").unwrap_err();
    assert!(report.contains("output.writes.moisture[0]"), "{report}");
}
