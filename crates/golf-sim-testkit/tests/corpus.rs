use std::{
    convert::Infallible,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

use golf_sim_base::{
    container, corpus,
    digest::{object, sha256_hex},
    local_data,
    variant::{self, Array, Components, FloatWidth, Variant},
};
use golf_sim_testkit::tolerance::{self, Fixture};

const STEP: f64 = f32::EPSILON as f64;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn golf_binary() -> &'static Path {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("corpus-cli");
        let output = Command::new(env!("CARGO"))
            .current_dir(workspace())
            .args(["build", "--offline", "-p", "golf-sim-cli", "--bin", "golf"])
            .arg("--target-dir")
            .arg(&target)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", text(&output.stderr));
        target
            .join("debug")
            .join(format!("golf{}", std::env::consts::EXE_SUFFIX))
    })
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

#[test]
fn merged_fixtures_preserve_every_case_in_id_order() {
    let Some(local) = local_data::resolve().unwrap() else {
        return;
    };
    let fixtures = local.join("fixtures");
    if !fixtures.try_exists().unwrap() {
        return;
    }
    let ledger = fs::read_to_string(fixtures.join("LICENCES.toml")).unwrap();
    let ledger: toml::Table = toml::from_str(&ledger).unwrap();
    let Some(entries) = ledger.get("fixtures") else {
        return;
    };
    for key in entries.as_table().unwrap().keys() {
        let relative = Path::new(key).join("fixture.bin");
        let public_path = workspace().join("testdata").join(&relative);
        let public = corpus::read_with_local(&public_path, None).unwrap();
        let extra = corpus::read_with_local(&fixtures.join(relative), None).unwrap();
        let merged = corpus::read(&public_path).unwrap();

        let mut expected: Vec<_> = fixture_cases(&public)
            .iter()
            .chain(fixture_cases(&extra))
            .collect();
        expected.sort_by_key(|case| fixture_case_id(case));
        assert!(
            expected
                .windows(2)
                .all(|pair| fixture_case_id(pair[0]) < fixture_case_id(pair[1])),
            "{key}: duplicate case id"
        );
        let actual = fixture_cases(&merged);
        assert_eq!(actual.len(), expected.len(), "{key}");
        for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
            assert!(
                corpus::first_difference(expected, actual).is_none(),
                "{key}: merged case {index} differs"
            );
        }
    }
}

fn fixture_cases(fixture: &Variant) -> &[Variant] {
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected fixture cases");
    };
    &cases.items
}

fn fixture_case_id(case: &Variant) -> &str {
    case.as_dict().unwrap().get("id").unwrap().as_str().unwrap()
}

#[test]
fn local_fixture_cases_reconstruct_the_unsplit_fixture() {
    let work = TempDir::new();
    let public = work.0.join("public.bin");
    let unsplit = work.0.join("unsplit.bin");
    let local = work.0.join("local");
    let fixtures = local.join("fixtures");
    let extra = fixtures.join("variant/digests/fixture.bin");
    let ledger = fixtures.join("LICENCES.toml");
    fs::create_dir_all(extra.parent().unwrap()).unwrap();
    let write_ledger = |entries| {
        fs::write(
            &ledger,
            format!("format = 1\ntests = ['example']\n{entries}"),
        )
        .unwrap();
    };
    let listed = "[fixtures.\"variant/digests\"]\ncases = 2";
    write_ledger(listed);
    let case = |id, value| snapshot(id, value, value, false);
    write_fixture(&public, &snapshots(vec![case("z", 4.0), case("A", 1.0)]));
    let extras = snapshots(vec![case("é", 8.0), case("a", 2.0)]);
    write_fixture(&extra, &extras);
    write_fixture(
        &unsplit,
        &snapshots(vec![
            case("A", 1.0),
            case("a", 2.0),
            case("z", 4.0),
            case("é", 8.0),
        ]),
    );

    let read = || corpus::read_with_local(&public, Some(&local));
    assert_eq!(
        read().unwrap(),
        corpus::read_with_local(&unsplit, None).unwrap()
    );

    let check = |root: &Path| {
        Command::new(golf_binary())
            .env("GOLF_SIM_LOCAL_DATA", root)
            .args(["corpus", "check"])
            .arg(&public)
            .output()
            .unwrap()
    };
    for (root, expected) in [
        (local.as_path(), "checked 4 cases\n"),
        (Path::new(""), "checked 2 cases\n"),
    ] {
        let output = check(root);
        assert!(output.status.success(), "{}", text(&output.stderr));
        assert_eq!(text(&output.stdout), expected);
    }
    let output = check(&local.join("missing"));
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("GOLF_SIM_LOCAL_DATA"));

    for (field, value, expected) in [
        ("format", 2_i64.into(), "unknown corpus fixture version"),
        (
            "layer",
            "variant/other".into(),
            "fixture header differs in layer",
        ),
        (
            "oracle",
            object([
                ("versions", object([])),
                ("commit", "changed".into()),
                ("hash", "example".into()),
            ]),
            "fixture header differs in oracle",
        ),
    ] {
        let mut invalid = extras.as_dict().unwrap().clone();
        *invalid.get_mut(field).unwrap() = value;
        write_fixture(&extra, &Variant::Dict(invalid));
        let error = read().unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }

    write_fixture(&extra, &snapshots(vec![case("z", 4.0), case("a", 2.0)]));
    assert!(
        read()
            .unwrap_err()
            .to_string()
            .contains("occurs in both fixtures")
    );
    write_fixture(&extra, &extras);
    write_ledger("[fixtures.\"variant/digests\"]\ncases = 1");
    assert!(
        read()
            .unwrap_err()
            .to_string()
            .contains("fixture has 2 cases, ledger lists 1")
    );
    write_ledger("");
    assert!(
        read()
            .unwrap_err()
            .to_string()
            .contains("no fixture ledger entry")
    );
    write_ledger(listed);
    fs::remove_file(&extra).unwrap();
    assert!(
        read()
            .unwrap_err()
            .to_string()
            .contains("fixture ledger is missing")
    );
}

#[test]
fn golf_checks_corpus_tolerances_and_reports_drift_and_departures() {
    let golf = golf_binary();
    let work = TempDir::new();
    let fixture = workspace().join("testdata/variant/digests/fixture.bin");
    let invoke = |action: &str, path: &Path, layer: Option<&str>| {
        let mut command = Command::new(golf);
        command
            .env("GOLF_SIM_LOCAL_DATA", "")
            .current_dir(&work.0)
            .args(["corpus", action])
            .arg(path);
        if let Some(layer) = layer {
            command.args(["--layer", layer]);
        }
        command.output().unwrap()
    };
    let check = |path: &Path| invoke("check", path, Some("variant"));
    let passes = |output: Output, expected: &str| {
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        assert_eq!(text(&output.stdout), expected);
        print!("{expected}");
    };
    let fails = |output: Output, expected: &str| {
        assert_eq!(output.status.code(), Some(1), "{}", text(&output.stdout));
        assert_eq!(text(&output.stderr), expected);
        print!("{expected}");
    };

    let Variant::Dict(mut original) = corpus::read_with_local(&fixture, None).unwrap() else {
        panic!("expected corpus dictionary");
    };
    let Some(Variant::Array(cases)) = original.get_mut("cases") else {
        panic!("expected corpus cases");
    };
    let count = cases.items.len();
    passes(check(&fixture), &format!("checked {count} cases\n"));

    let Variant::Dict(first) = &mut cases.items[0] else {
        panic!("expected a snapshot");
    };
    *first.get_mut("digest").unwrap() = "edited".into();
    let edited = work.0.join("edited.bin");
    write_fixture(&edited, &Variant::Dict(original));
    fails(
        check(&edited),
        "golf: cases[0].output.digest (case \"null\"): discrete difference\n",
    );

    let config = work.0.join("testdata");
    fs::create_dir(&config).unwrap();
    let tolerances = config.join("tolerances.toml");
    let set_limits = |share: f64| {
        fs::write(
            &tolerances,
            format!(
                "[variant]\nabs = 0.0\nrel = 0.0\ndiscrete_share = {share:?}\n\
                 fields = {{ value = {{ abs = 0.125, rel = 0.0 }} }}\n"
            ),
        )
        .unwrap();
    };
    set_limits(0.0);
    let planted = work.0.join("planted.bin");
    let plant = |cases| write_fixture(&planted, &snapshots(cases));
    plant(vec![snapshot("numeric", 1.0625, 1.0, false)]);
    passes(check(&planted), "checked 1 case\n");

    plant(vec![snapshot("numeric", 1.25, 1.0, false)]);
    fails(
        check(&planted),
        "golf: cases[0].output.value (case \"numeric\"): abs 2.5e-1, rel 2e-1, steps 1.6777216e6\n",
    );

    plant(vec![
        snapshot("large-absolute", 8.0, 10.0, false),
        snapshot("large-relative", 1.0, 2.0, true),
    ]);
    let expected_drift = concat!(
        "value: max abs 2e0 (case \"large-absolute\"), max rel 5e-1 (case \"large-relative\"), ",
        "max steps 8.388608e6 (case \"large-relative\")\n",
        "cases[1].output.digest (case \"large-relative\"): discrete difference\n",
    );
    passes(invoke("drift", &planted, None), expected_drift);
    passes(invoke("drift", &planted, Some("variant")), expected_drift);

    plant(vec![
        snapshot("numeric", 1.0625, 1.0, false),
        snapshot("intentional", 2.0, 1.0, true),
    ]);
    fs::write(
        config.join("departures.toml"),
        "[[departure]]\nid = 'intentional'\nlayer = 'variant'\nchange = '2.0'\n",
    )
    .unwrap();
    passes(
        check(&planted),
        "skipped case \"intentional\" (variant; change 2.0)\nchecked 1 case\n",
    );
    passes(
        invoke("drift", &planted, None),
        concat!(
            "skipped case \"intentional\" (variant; change 2.0)\n",
            "value: max abs 6.25e-2 (case \"numeric\"), max rel 5.8823529411764705e-2 (case \"numeric\"), ",
            "max steps 4.934475294117647e5 (case \"numeric\")\n",
        ),
    );

    set_limits(0.5);
    plant(vec![
        snapshot("allowed", 1.0, 1.0, true),
        snapshot("match", 1.0, 1.0, false),
    ]);
    passes(
        check(&planted),
        concat!(
            "cases[0].output.digest (case \"allowed\"): discrete difference (within discrete allowance)\n",
            "checked 2 cases\n",
        ),
    );
    plant(vec![
        snapshot("allowed", 1.0, 1.0, true),
        snapshot("excess", 1.0, 1.0, true),
    ]);
    fails(
        check(&planted),
        "golf: cases[1].output.digest (case \"excess\"): discrete difference\n",
    );
    let nested = config.join("variant/fixture.bin");
    fs::create_dir(nested.parent().unwrap()).unwrap();
    fs::copy(&planted, &nested).unwrap();
    let cwd = work.0.join("other-working-directory");
    fs::create_dir(&cwd).unwrap();
    fails(
        Command::new(golf)
            .env("GOLF_SIM_LOCAL_DATA", "")
            .current_dir(cwd)
            .args(["corpus", "check"])
            .arg(nested)
            .args(["--layer", "variant"])
            .output()
            .unwrap(),
        "golf: cases[1].output.digest (case \"excess\"): discrete difference\n",
    );

    fails(
        invoke("check", &fixture, Some("unknown")),
        "golf: fixture key \"variant/digests\" belongs to layer \"variant\", requested \"unknown\"\n",
    );

    let limits = |abs, rel| {
        fs::write(
            &tolerances,
            format!(
                "[variant]\nabs = {abs:?}\nrel = {rel:?}\nf32_steps = 8\ndiscrete_share = 0.0\n"
            ),
        )
        .unwrap();
    };
    limits(0.0, 0.0);
    let at_steps = |id, steps| snapshot(id, 300.0, 300.0 + steps * STEP * 300.0, false);
    plant(vec![at_steps("seven-steps", 7.0)]);
    passes(check(&planted), "checked 1 case\n");
    plant(vec![at_steps("eight-steps", 8.0)]);
    passes(check(&planted), "checked 1 case\n");
    plant(vec![at_steps("nine-steps", 9.0)]);
    let output = check(&planted);
    assert_eq!(output.status.code(), Some(1));
    let failure = text(&output.stderr);
    assert!(
        failure.starts_with(
            "golf: cases[0].output.value (case \"nine-steps\"): abs 3.218650817871094e-4, rel "
        ),
        "{failure}"
    );
    assert!(failure.ends_with(", steps 9e0\n"), "{failure}");
    print!("{failure}");
    limits(0.0004, 0.0);
    passes(check(&planted), "checked 1 case\n");
    limits(0.0, 2e-6);
    passes(check(&planted), "checked 1 case\n");
    limits(0.0, 0.0);

    plant(vec![
        at_steps("seven-steps", 7.0),
        at_steps("nine-steps", 9.0),
    ]);
    let output = invoke("drift", &planted, None);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let drift = text(&output.stdout);
    assert!(
        drift.lines().any(
            |line| line.starts_with("value: max abs 3.218650817871094e-4")
                && line.ends_with("max steps 9e0 (case \"nine-steps\")")
        ),
        "{drift}"
    );
    print!("{drift}");
}

#[test]
fn golf_checks_and_reports_drift_for_every_fixture() {
    let root = workspace().join("testdata");
    let golf = golf_binary();
    for path in fixture_paths(&root) {
        let envelope = corpus::read(&path).unwrap();
        let header = envelope.as_dict().unwrap();
        let key = header.get("layer").and_then(Variant::as_str).unwrap();
        let layer = key.split_once('/').map_or(key, |(layer, _)| layer);
        let invoke = |action: &str, explicit_layer: bool| {
            let mut command = Command::new(golf);
            command.args(["corpus", action]).arg(&path);
            if explicit_layer {
                command.args(["--layer", layer]);
            }
            let output = command.output().unwrap();
            assert!(
                output.status.success(),
                "{action} {}: {}",
                path.display(),
                text(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        };
        let check = invoke("check", false);
        let drift = invoke("drift", true);
        let checked = check.lines().last().unwrap();
        let checked_count: usize = checked
            .strip_prefix("checked ")
            .unwrap()
            .split(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(checked_count > 0, "{}", path.display());
        let skipped = |report: &str| {
            report
                .lines()
                .filter(|line| line.starts_with("skipped case "))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let Some(Variant::Array(cases)) = header.get("cases") else {
            panic!("expected fixture cases");
        };
        let skips = skipped(&check);
        let refused = check
            .lines()
            .filter(|line| line.starts_with("refused case "))
            .count();
        assert_eq!(checked_count + skips.len() + refused, cases.items.len());
        assert_eq!(skips, skipped(&drift));
        let numeric_fields = drift
            .lines()
            .filter(|line| line.contains(": max abs "))
            .count();
        assert!(numeric_fields > 0, "{}", path.display());
        println!(
            "{}: {checked}, {} skipped, drift reported {numeric_fields} numeric fields",
            path.strip_prefix(&root).unwrap().display(),
            skips.len(),
        );
    }

    let work = TempDir::new();
    let path = work.0.join("unknown.bin");
    write_fixture(&path, &fixture("physics/unregistered", Vec::new()));
    for action in ["check", "drift"] {
        let output = Command::new(golf)
            .args(["corpus", action])
            .arg(&path)
            .args(["--layer", "physics"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            text(&output.stderr),
            "golf: no corpus runner for fixture key \"physics/unregistered\"\n",
        );
        print!("{action}: {}", text(&output.stderr));
    }
}

#[test]
fn golf_names_the_first_different_stroke_in_a_record() {
    let data = workspace().join("testdata");
    let work = TempDir::new();
    let record_path = work.0.join("records/holes/export.bin");
    let transitions_path = work.0.join("rules/transitions/export.bin");
    let course_dir = work.0.join("course");
    for path in [
        record_path.parent().unwrap(),
        transitions_path.parent().unwrap(),
        &course_dir,
    ] {
        fs::create_dir_all(path).unwrap();
    }
    for name in ["manifest.json", "course.payload"] {
        fs::copy(
            data.join("courses/test-course").join(name),
            course_dir.join(name),
        )
        .unwrap();
    }

    let Variant::Dict(mut records) =
        corpus::read_with_local(&data.join("records/holes/fixture.bin"), None).unwrap()
    else {
        panic!("expected records fixture");
    };
    let Some(Variant::Array(records_cases)) = records.get_mut("cases") else {
        panic!("expected record cases");
    };
    records_cases.items.retain(|case| {
        let id = case.as_dict().unwrap().get("id").unwrap().as_str().unwrap();
        id.ends_with("/tour")
    });
    records_cases.items.truncate(1);
    let id = records_cases.items[0]
        .as_dict()
        .unwrap()
        .get("id")
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    write_fixture(&record_path, &Variant::Dict(records));

    let Variant::Dict(mut transitions) =
        corpus::read_with_local(&data.join("rules/transitions/fixture.bin"), None).unwrap()
    else {
        panic!("expected transitions fixture");
    };
    let Some(Variant::Array(transitions_cases)) = transitions.get_mut("cases") else {
        panic!("expected transition cases");
    };
    let prefix = format!("{id}/rules.after_stroke/");
    let row = transitions_cases
        .items
        .iter_mut()
        .find_map(|case| {
            let Variant::Dict(case) = case else {
                unreachable!()
            };
            if !case
                .get("id")
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with(&prefix)
            {
                return None;
            }
            let Some(Variant::Dict(input)) = case.get_mut("input") else {
                unreachable!()
            };
            matches!(input.get("attempt"), Some(Variant::Int(attempt)) if attempt.value() == 0)
                .then_some(input)
        })
        .unwrap();
    let Some(Variant::Dict(outcome)) = row.get_mut("outcome") else {
        panic!("expected a stroke outcome");
    };
    *outcome.get_mut("end").unwrap() = 1_i64.into();
    write_fixture(&transitions_path, &Variant::Dict(transitions));

    let invoke = |action: &str| {
        Command::new(golf_binary())
            .env("GOLF_SIM_LOCAL_DATA", "")
            .current_dir(&work.0)
            .args(["corpus", action])
            .arg(&record_path)
            .arg("--course-dir")
            .arg(&course_dir)
            .output()
            .unwrap()
    };
    let check = invoke("check");
    assert_eq!(check.status.code(), Some(1));
    let drift = invoke("drift");
    assert!(drift.status.success(), "{}", text(&drift.stderr));
    for report in [text(&check.stderr), text(&drift.stdout)] {
        assert!(report.contains(&id), "{report}");
        assert!(report.contains("stroke 0: end 1 -> 0"), "{report}");
        assert!(!report.contains("stroke_1_rest"), "{report}");
        print!("{report}");
    }
}

#[test]
fn golf_relief_refuses_a_modified_revision_and_checks_the_next_case() {
    let work = TempDir::new();
    let courses = workspace().join("testdata/courses");
    let course = golf_sim_course::course::Course::open(&courses.join("test-course")).unwrap();
    let ground = |revision: &str| {
        object([
            ("id", course.data().id.as_str().into()),
            ("revision", revision.into()),
        ])
    };
    let case = |id: &str, revision: &str| {
        object([
            ("id", id.into()),
            ("call", "relief_area.flat".into()),
            (
                "input",
                object([
                    ("course", ground(revision)),
                    (
                        "point",
                        Variant::Vector3(Components {
                            values: [3.0, 9.0, 4.0],
                            width: FloatWidth::Double,
                        }),
                    ),
                ]),
            ),
            (
                "output",
                Variant::Vector2(Components {
                    values: [3.0, 4.0],
                    width: FloatWidth::Double,
                }),
            ),
        ])
    };
    let path = work.0.join("relief.bin");
    write_fixture(
        &path,
        &fixture(
            "rules/relief",
            vec![
                case("edited", "synthetic-edit"),
                case("baked", course.revision()),
            ],
        ),
    );
    let run =
        golf_sim_testkit::corpus::FixtureRun::read(&path, None, std::slice::from_ref(&courses))
            .unwrap();
    let result = run.check().unwrap();
    assert_eq!(result.checked, 1);
    assert_eq!(result.refused.len(), 1);
    assert_eq!(result.refused[0].id, "edited");
    assert!(
        result
            .to_string()
            .contains("revision \"synthetic-edit\": 1 cases")
    );
    let run = golf_sim_testkit::corpus::FixtureRun::read(&path, None, &[courses]).unwrap();
    assert_eq!(run.drift().unwrap().refused.len(), 1);
}

#[test]
fn a_relief_extent_far_from_the_origin_is_proved_at_the_reference_s_precision() {
    let work = TempDir::new();
    let single = |values: [f64; 2]| {
        Variant::Vector2(Components {
            values,
            width: FloatWidth::Single,
        })
    };
    // About 900 m from the course's origin a single-precision step is 6e-5 m, so the reference's
    // extent lies 120 steps from the core's double-precision one.
    let case = |id: &str, output: f64| {
        object([
            ("id", id.into()),
            ("call", "complete_relief.extent_limit".into()),
            (
                "input",
                object([
                    (
                        "outline",
                        Variant::PackedVector2Array(Components {
                            values: vec![
                                [901.5, 601.25],
                                [899.25, 601.75],
                                [899.5, 599.25],
                                [902.0, 599.5],
                            ],
                            width: FloatWidth::Single,
                        }),
                    ),
                    ("origin", single([900.5, 600.25])),
                    ("offset", single([0.6393920183181763, -0.0675969123840332])),
                ]),
            ),
            ("output", output.into()),
        ])
    };
    let reference = 2.455056667327881;
    let path = work.0.join("relief.bin");
    write_fixture(
        &path,
        &fixture(
            "rules/relief",
            vec![
                case("single", reference),
                case("off", reference + 20.0 * STEP),
            ],
        ),
    );
    let error = golf_sim_testkit::corpus::FixtureRun::read(&path, None, &[])
        .unwrap()
        .check()
        .unwrap_err()
        .to_string();
    assert!(error.contains("failed 1 cases"), "{error}");
    assert!(error.contains("case \"off\""), "{error}");
    assert!(!error.contains("case \"single\""), "{error}");
}

#[test]
fn golf_relief_fails_a_malformed_course_identity_and_checks_the_next_case() {
    let work = TempDir::new();
    let courses = workspace().join("testdata/courses");
    let course = golf_sim_course::course::Course::open(&courses.join("test-course")).unwrap();
    let case = |id: &str, revision: Variant| {
        object([
            ("id", id.into()),
            ("call", "relief_area.flat".into()),
            (
                "input",
                object([
                    (
                        "course",
                        object([
                            ("id", course.data().id.as_str().into()),
                            ("revision", revision),
                        ]),
                    ),
                    (
                        "point",
                        Variant::Vector3(Components {
                            values: [3.0, 9.0, 4.0],
                            width: FloatWidth::Double,
                        }),
                    ),
                ]),
            ),
            (
                "output",
                Variant::Vector2(Components {
                    values: [3.0, 4.0],
                    width: FloatWidth::Double,
                }),
            ),
        ])
    };
    let path = work.0.join("relief.bin");
    write_fixture(
        &path,
        &fixture(
            "rules/relief",
            vec![
                case("nil-revision", Variant::Nil),
                case("baked", course.revision().into()),
            ],
        ),
    );
    let run = golf_sim_testkit::corpus::FixtureRun::read(&path, None, &[courses]).unwrap();
    let error = run.check().unwrap_err().to_string();
    assert!(
        error.contains("course.revision: expected String, found Nil"),
        "{error}"
    );
    assert!(error.contains("failed 1 cases"), "{error}");
    assert!(error.contains("checked 2 cases"), "{error}");
    assert!(!error.contains("refused"), "{error}");
}

#[test]
fn golf_names_the_companion_layout_and_reports_bad_information_levels_per_case() {
    let work = TempDir::new();
    let record = work.0.join("records/holes/fixture.bin");
    let advice = work.0.join("hole/advice/fixture.bin");
    for path in [&record, &advice] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
    }
    write_fixture(&record, &fixture("records/holes", vec![]));
    let missing = Command::new(golf_binary())
        .current_dir(&work.0)
        .args(["corpus", "check"])
        .arg(&record)
        .output()
        .unwrap();
    assert!(!missing.status.success());
    let message = text(&missing.stderr);
    assert!(
        message.contains("<root>/rules/transitions/fixture.bin"),
        "{message}"
    );
    assert!(
        message.contains("<root>/records/holes/fixture.bin"),
        "{message}"
    );

    let case = |id: &str, input| {
        object([
            ("id", id.into()),
            ("call", "hole_session.advice".into()),
            ("input", input),
            ("output", Variant::Nil),
        ])
    };
    write_fixture(
        &advice,
        &fixture(
            "hole/advice",
            vec![
                case(
                    "synthetic/address/000",
                    object([("info_level", 42_i64.into())]),
                ),
                case("synthetic/address/001", object([])),
            ],
        ),
    );
    let error = golf_sim_testkit::corpus::FixtureRun::read(&advice, None, &[])
        .unwrap()
        .check()
        .unwrap_err()
        .to_string();
    assert!(error.contains("unknown information level 42"), "{error}");
    assert!(error.contains("input.info_mode"), "{error}");
    assert!(error.contains("failed 2 cases"), "{error}");
}

#[test]
fn malformed_record_cases_fail_with_their_field_names() {
    use golf_sim::{hole::Hole, records::hole::decode_envelope, setup::HoleSetup};
    use golf_sim_base::{Seed, variant::Dict};
    use golf_sim_course::course::Course;
    use golf_sim_testkit::corpus::FixtureRun;

    fn mutate(fields: &Dict, path: &str, replacement: Option<Variant>) -> Variant {
        let (name, child) = path.split_once('.').unwrap_or((path, ""));
        Variant::Dict(Dict::new(
            fields
                .entries()
                .iter()
                .filter_map(|(key, value)| {
                    if key.as_str() != Some(name) {
                        return Some((key.clone(), value.clone()));
                    }
                    let value = if child.is_empty() {
                        replacement.clone()?
                    } else {
                        mutate(value.as_dict().unwrap(), child, replacement.clone())
                    };
                    Some((key.clone(), value))
                })
                .collect(),
        ))
    }

    let work = TempDir::new();
    let bundle = workspace().join("testdata/courses/test-course");
    let course = Course::open(&bundle).unwrap();
    let hole = Hole::start(course.clone(), HoleSetup::standard(&course, 1, Seed(42))).unwrap();
    let bytes = hole.record().to_bytes().unwrap();
    let mut record = decode_envelope(&bytes).unwrap();
    *record.get_mut("versions").unwrap() = object([
        ("record", "4".into()),
        ("sim", "0.8.0".into()),
        ("stroke", "0.1.9".into()),
        ("rules", "0.3.1".into()),
    ]);
    let body = variant::encode(&Variant::Dict(record)).unwrap();
    let bytes = [&bytes[..8], &(body.len() as u32).to_le_bytes(), &body].concat();
    let transitions = work.0.join("rules/transitions/fixture.bin");
    let path = work.0.join("records/holes/fixture.bin");
    for file in [&transitions, &path] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
    }
    write_fixture(&transitions, &fixture("rules/transitions", vec![]));
    let case = object([
        ("id", "synthetic".into()),
        ("call", "hole_record.to_bytes".into()),
        (
            "input",
            object([
                (
                    "course",
                    object([
                        ("id", course.data().id.as_str().into()),
                        ("revision", course.revision().into()),
                    ]),
                ),
                ("info_mode", 0.into()),
                ("strokes", Variant::Array(Array::new(vec![]))),
            ]),
        ),
        (
            "output",
            object([
                ("bytes", Variant::PackedByteArray(bytes)),
                ("phase", 0.into()),
                ("strokes", 0.into()),
                ("penalties", 0.into()),
            ]),
        ),
    ]);
    let check = |case| {
        write_fixture(&path, &fixture("records/holes", vec![case]));
        FixtureRun::read(&path, None, std::slice::from_ref(&bundle)).and_then(FixtureRun::check)
    };
    assert_eq!(check(case.clone()).unwrap().checked, 1);
    let bad_strokes = mutate(
        case.as_dict().unwrap(),
        "output.strokes",
        Some(Variant::Nil),
    );
    assert!(
        check(bad_strokes)
            .unwrap_err()
            .to_string()
            .contains("output.strokes: expected int, found Nil")
    );
    for field in [
        "id",
        "call",
        "input",
        "input.course",
        "input.course.id",
        "input.course.revision",
        "input.strokes",
        "output",
        "output.bytes",
        "output.strokes",
        "output.penalties",
    ] {
        for replacement in [None, Some(Variant::Nil), Some(Variant::Bool(false))] {
            let error = check(mutate(case.as_dict().unwrap(), field, replacement))
                .unwrap_err()
                .to_string();
            assert!(error.contains(field), "{field}: {error}");
            if field != "id" {
                assert!(error.contains("failed 1 cases"), "{field}: {error}");
            }
        }
    }
}

#[test]
fn malformed_hole_cases_fail_with_their_field_names() {
    use golf_sim::{hole::Hole, records::hole::decode_envelope, setup::HoleSetup};
    use golf_sim_base::{Seed, variant::Dict};
    use golf_sim_course::course::Course;
    use golf_sim_testkit::corpus::FixtureRun;

    let work = TempDir::new();
    let bundle = workspace().join("testdata/courses/test-course");
    let course = Course::open(&bundle).unwrap();
    let hole = Hole::start(course.clone(), HoleSetup::standard(&course, 1, Seed(42))).unwrap();
    let advice = hole.advice().unwrap();
    let point = |point: golf_sim_base::Vec3| {
        Variant::Vector3(Components {
            values: [point.x, point.y, point.z],
            width: FloatWidth::Double,
        })
    };
    let course_id = object([
        ("id", course.data().id.as_str().into()),
        ("revision", course.revision().into()),
    ]);
    let bytes = hole.record().to_bytes().unwrap();
    let mut record = decode_envelope(&bytes).unwrap();
    *record.get_mut("versions").unwrap() = object([
        ("record", "4".into()),
        ("sim", "0.8.0".into()),
        ("stroke", "0.1.9".into()),
        ("rules", "0.3.1".into()),
    ]);
    let body = variant::encode(&Variant::Dict(record)).unwrap();
    let bytes = [&bytes[..8], &(body.len() as u32).to_le_bytes(), &body].concat();
    let records = work.0.join("records/holes/fixture.bin");
    fs::create_dir_all(records.parent().unwrap()).unwrap();
    write_fixture(
        &records,
        &fixture(
            "records/holes",
            vec![object([
                ("id", "synthetic".into()),
                ("input", object([("course", course_id.clone())])),
                (
                    "output",
                    object([("bytes", Variant::PackedByteArray(bytes))]),
                ),
            ])],
        ),
    );

    let mutate = |fields: &Dict, key: &str, replacement: Option<Variant>| {
        Variant::Dict(Dict::new(
            fields
                .entries()
                .iter()
                .filter_map(|(name, value)| {
                    if name.as_str() == Some(key) {
                        replacement
                            .clone()
                            .map(|replacement| (name.clone(), replacement))
                    } else {
                        Some((name.clone(), value.clone()))
                    }
                })
                .collect(),
        ))
    };
    for key in ["hole/advice", "hole/observe"] {
        let path = work.0.join(key).join("fixture.bin");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let input = object([
            ("course", course_id.clone()),
            ("info_mode", 0.into()),
            ("attempt", 0.into()),
            ("ball_position", point(hole.ball_lie().unwrap().spot)),
        ]);
        let (call, output) = if key == "hole/advice" {
            (
                "hole_session.advice",
                object([
                    ("club_id", advice.club.name().into()),
                    ("first_aim", point(advice.first_aim)),
                ]),
            )
        } else {
            (
                "hole_session.view",
                object([
                    ("hud", object([])),
                    ("address", object([])),
                    ("ground", object([])),
                    ("hole", object([])),
                    ("ball_position", point(hole.ball_lie().unwrap().spot)),
                    (
                        "cup",
                        point(hole.record().setup.cup(&course).unwrap().position),
                    ),
                    ("aim", point(advice.first_aim)),
                ]),
            )
        };
        let make_case = |input, output| {
            object([
                ("id", "synthetic/address/0".into()),
                ("call", call.into()),
                ("input", input),
                ("output", output),
            ])
        };
        let check = |case| {
            write_fixture(&path, &fixture(key, vec![case]));
            FixtureRun::read(&path, None, std::slice::from_ref(&bundle))
                .and_then(FixtureRun::check)
                .unwrap_err()
                .to_string()
        };
        let case = make_case(input.clone(), output.clone());
        for field in ["input", "output", "id", "call"] {
            for replacement in [None, Some(Variant::Nil)] {
                let error = check(mutate(case.as_dict().unwrap(), field, replacement));
                assert!(error.contains(field), "{key} {field}: {error}");
            }
        }
        for replacement in [None, Some(Variant::Nil)] {
            let missing_attempt = mutate(input.as_dict().unwrap(), "attempt", replacement);
            let error = check(make_case(missing_attempt, output.clone()));
            assert!(error.contains("input.attempt"), "{key}: {error}");
        }
        if key == "hole/advice" {
            let unknown = mutate(output.as_dict().unwrap(), "club_id", Some("unknown".into()));
            let error = check(make_case(input.clone(), unknown));
            assert!(error.contains("output.club_id: unknown club"), "{error}");
        } else {
            let bad_hud = mutate(output.as_dict().unwrap(), "hud", Some(Variant::Nil));
            let error = check(make_case(input.clone(), bad_hud));
            assert!(
                error.contains("output.hud: expected Dictionary, found Nil"),
                "{error}"
            );
            let error = check(make_case(input, output));
            assert!(
                error.contains("output.hud.target_distance_m: missing"),
                "{error}"
            );
        }
    }
}

#[test]
fn hole_runners_reject_an_unknown_call_on_an_otherwise_valid_case() {
    use golf_sim_base::variant::Dict;
    use golf_sim_testkit::corpus::FixtureRun;

    let work = TempDir::new();
    let testdata = workspace().join("testdata");
    let records = work.0.join("records/holes/fixture.bin");
    fs::create_dir_all(records.parent().unwrap()).unwrap();
    fs::copy(testdata.join("records/holes/fixture.bin"), records).unwrap();
    let course = testdata.join("courses/test-course");

    for key in ["hole/advice", "hole/observe"] {
        let relative = Path::new(key).join("fixture.bin");
        let source = corpus::read_with_local(&testdata.join(&relative), None).unwrap();
        let mut case = fixture_cases(&source)
            .iter()
            .map(|case| case.as_dict().unwrap())
            .find(|case| {
                let id = case.get("id").unwrap().as_str().unwrap();
                id.contains("/tour/")
            })
            .unwrap()
            .clone();
        let path = work.0.join(&relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let check = |case: &Dict| {
            write_fixture(&path, &fixture(key, vec![Variant::Dict(case.clone())]));
            FixtureRun::read(&path, None, std::slice::from_ref(&course)).and_then(FixtureRun::check)
        };

        assert_eq!(check(&case).unwrap().checked, 1, "{key}");
        *case.get_mut("call").unwrap() = "unknown.call".into();
        let error = check(&case).expect_err("unknown call passed").to_string();
        assert!(
            error.contains("unknown call \"unknown.call\""),
            "{key}: {error}"
        );
    }
}

fn fixture_paths(root: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        if root.ends_with("testdata") && entry.file_name() == "local" {
            continue;
        }
        if entry.file_type().unwrap().is_dir() {
            paths.extend(fixture_paths(&entry.path()));
        } else if entry.file_name() == "fixture.bin" {
            paths.push(entry.path());
        }
    }
    paths.sort();
    paths
}

#[test]
fn golf_resolves_course_id_and_revision_from_explicit_directories() {
    let root = workspace().join("testdata");
    let work = TempDir::new();
    let parent = work.0.join("courses");
    let bundle = parent.join("renamed");
    fs::create_dir_all(&bundle).unwrap();
    for name in ["manifest.json", "course.payload"] {
        fs::copy(
            root.join("courses/test-course").join(name),
            bundle.join(name),
        )
        .unwrap();
    }
    let Variant::Dict(mut header) =
        corpus::read_with_local(&root.join("course/grids/fixture.bin"), None).unwrap()
    else {
        panic!("expected fixture header");
    };
    let Some(Variant::Array(cases)) = header.get_mut("cases") else {
        panic!("expected fixture cases");
    };
    cases.items.truncate(1);
    let path = work.0.join("a-course.bin");
    write_fixture(&path, &Variant::Dict(header.clone()));

    let golf = golf_binary();
    for (action, dir) in [("check", &parent), ("drift", &bundle)] {
        let output = Command::new(golf)
            .env("GOLF_SIM_LOCAL_DATA", "")
            .current_dir(&work.0)
            .args(["corpus", action])
            .arg(&path)
            .arg("--course-dir")
            .arg(work.0.join("missing"))
            .arg("--course-dir")
            .arg(dir)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", text(&output.stderr));
        assert!(text(&output.stdout).contains(if action == "check" {
            "checked 1 case"
        } else {
            "max abs "
        }));
    }

    for (id, unreadable_sibling) in [
        ("test-course", None),
        ("unknown-course", None),
        ("test-course", Some("corrupt-revision")),
        #[cfg(unix)]
        ("test-course", Some("dangling-revision")),
    ] {
        if unreadable_sibling == Some("corrupt-revision") {
            let sibling = parent.join(unreadable_sibling.unwrap());
            fs::create_dir(&sibling).unwrap();
            fs::write(
                sibling.join("manifest.json"),
                br#"{"course_id":"test-course","course_revision":"missing-revision","#,
            )
            .unwrap();
        }
        #[cfg(unix)]
        if unreadable_sibling == Some("dangling-revision") {
            std::os::unix::fs::symlink(
                parent.join("absent-revision"),
                parent.join(unreadable_sibling.unwrap()),
            )
            .unwrap();
        }
        let Some(Variant::Dict(oracle)) = header.get_mut("oracle") else {
            panic!("expected oracle header");
        };
        let Some(Variant::Dict(course)) = oracle.get_mut("course") else {
            panic!("expected course identity");
        };
        *course.get_mut("id").unwrap() = id.into();
        *course.get_mut("revision").unwrap() = "missing-revision".into();
        write_fixture(&path, &Variant::Dict(header.clone()));
        for action in ["check", "drift"] {
            let output = Command::new(golf)
                .env("GOLF_SIM_LOCAL_DATA", "")
                .current_dir(&work.0)
                .args(["corpus", action])
                .arg(&path)
                .arg("--course-dir")
                .arg(&parent)
                .output()
                .unwrap();
            if id == "test-course" && unreadable_sibling.is_none() {
                assert!(output.status.success(), "{}", text(&output.stderr));
                let report = text(&output.stdout);
                assert!(report.contains("modified copy of test-course"));
                assert!(report.contains("revision \"missing-revision\": 1 cases"));
            } else {
                assert_eq!(output.status.code(), Some(1));
                let error = text(&output.stderr);
                let reason = if unreadable_sibling.is_some() {
                    "course inventory could not be read"
                } else {
                    "course \"unknown-course\" revision \"missing-revision\" was not found"
                };
                assert!(error.contains(reason), "{error}");
                if let Some(sibling) = unreadable_sibling {
                    assert!(error.contains(sibling), "{error}");
                    assert!(!error.contains("modified copy"), "{error}");
                }
                assert!(error.contains("refusals exceed 1%"));
            }
        }
        if unreadable_sibling == Some("corrupt-revision") {
            fs::remove_dir_all(parent.join(unreadable_sibling.unwrap())).unwrap();
        }
    }
}

/// Writes the test course into `dir` as a bundle of another course id, and returns its revision.
fn write_renamed_test_course(dir: &Path, id: &str) -> String {
    let source = workspace().join("testdata/courses/test-course");
    let manifest = container::Manifest::read(&source).unwrap();
    let Variant::Dict(mut payload) =
        variant::decode(&manifest.read_payload(&source).unwrap()).unwrap()
    else {
        panic!("expected a course dictionary");
    };
    let Some(Variant::Dict(course)) = payload.get_mut("course") else {
        panic!("expected the course's own fields");
    };
    *course.get_mut("id").unwrap() = id.into();
    let bytes = variant::encode(&Variant::Dict(payload)).unwrap();
    let compressed = container::encode(&bytes, 1 << 20).unwrap();
    fs::write(dir.join("course.payload"), &compressed).unwrap();
    let revision = sha256_hex(&bytes);
    let manifest = serde_json::json!({
        "format": "links-lab-course",
        "format_version": 1,
        "bake_version": manifest.bake_version,
        "course_id": id,
        "course_revision": revision,
        "files": [{"path": "course.payload", "sha256": sha256_hex(&compressed)}],
    });
    fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    revision
}

#[test]
fn golf_reads_the_local_data_roots_courses_from_any_working_directory() {
    let work = TempDir::new();
    let local = work.0.join("local");
    let bundle = local.join("courses/a-bundle");
    fs::create_dir_all(&bundle).unwrap();
    let revision = write_renamed_test_course(&bundle, "local-course");
    let Variant::Dict(mut header) =
        corpus::read_with_local(&workspace().join("testdata/course/grids/fixture.bin"), None)
            .unwrap()
    else {
        panic!("expected fixture header");
    };
    let Some(Variant::Array(cases)) = header.get_mut("cases") else {
        panic!("expected fixture cases");
    };
    cases.items.truncate(1);
    let Some(Variant::Dict(oracle)) = header.get_mut("oracle") else {
        panic!("expected oracle header");
    };
    let Some(Variant::Dict(course)) = oracle.get_mut("course") else {
        panic!("expected course identity");
    };
    *course.get_mut("id").unwrap() = "local-course".into();
    *course.get_mut("revision").unwrap() = revision.as_str().into();
    let path = work.0.join("a-course.bin");
    write_fixture(&path, &Variant::Dict(header));

    let check = |root: &Path| {
        Command::new(golf_binary())
            .env("GOLF_SIM_LOCAL_DATA", root)
            .current_dir(&work.0)
            .args(["corpus", "check"])
            .arg(&path)
            .output()
            .unwrap()
    };
    let output = check(&local);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains("checked 1 case"));
    let output = check(Path::new(""));
    assert_eq!(output.status.code(), Some(1));
    let error = text(&output.stderr);
    assert!(
        error.contains("course \"local-course\"") && error.contains("was not found"),
        "{error}"
    );
}

#[test]
fn cancelling_output_uses_its_field_rows_input_scale() {
    let work = TempDir::new();
    let config = work.0.join("testdata");
    fs::create_dir(&config).unwrap();
    let path = config.join("physics.bin");
    let output = |residual: f64| object([("result", object([("residual", residual.into())]))]);
    let input = object([
        (
            "points",
            Variant::Array(Array::new(vec![object([(
                "position",
                Variant::Vector3(double([1.0, -300.0, 0.0])),
            )])])),
        ),
        ("other", 100.0.into()),
    ]);
    write_fixture(
        &path,
        &fixture(
            "physics",
            vec![object([
                ("id", "cancellation".into()),
                ("input", input),
                ("output", output(0.0)),
            ])],
        ),
    );
    let row = |scale_from| {
        fs::write(
            config.join("tolerances.toml"),
            format!(
                "[physics]\nabs = 0.0\nrel = 0.0\nf32_steps = 1\ndiscrete_share = 0.0\n\
                 [physics.fields.result]\nf32_steps = 1\n\
                 [physics.fields.\"result.residual\"]\nf32_steps = 8\n{scale_from}"
            ),
        )
        .unwrap();
    };
    let run = |_: &variant::Dict| Ok::<_, Infallible>(output(7.0 * STEP * 300.0));
    let check = || tolerance::check(&path, "physics", run);
    let fixture = Fixture::read(&path).unwrap();
    row("");
    let error = check().unwrap_err().to_string();
    assert_eq!(
        error,
        "cases[0].output.result.residual (case \"cancellation\"): abs 2.503395080566406e-4, rel 1e0, steps 2.1e3"
    );
    println!("{error}");

    row("scale_from = ['input.points[0].position', 'input.other']\n");
    let report = check().unwrap();
    assert_eq!(report.checked, 1);
    print!("{report}");
    assert_eq!(
        fixture.drift("physics", run).unwrap().numeric["result.residual"]
            .steps
            .size,
        7.0
    );

    row("scale_from = ['input.points[1].position']\n");
    let error = tolerance::check(&path, "physics", |_| Ok::<_, Infallible>(output(0.0)))
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        "cases[0] (case \"cancellation\"): scale_from path \"input.points[1].position\" is missing"
    );
    assert_eq!(
        fixture.drift("physics", run).unwrap_err().to_string(),
        error
    );
    println!("{error}");
}

fn double<T>(values: T) -> Components<T> {
    Components {
        values,
        width: FloatWidth::Double,
    }
}

#[test]
fn vector_components_use_their_own_expected_vectors() {
    let work = TempDir::new();
    let config = work.0.join("testdata");
    fs::create_dir(&config).unwrap();
    let path = config.join("course.bin");
    let output = |small, basis_component, sample_component| {
        object([
            ("flat", Variant::Vector2(double([300.0, small]))),
            ("point", Variant::Vector3(double([0.0, small, -300.0]))),
            ("wide", Variant::Vector4(double([300.0, 0.0, 1.0, small]))),
            (
                "transform",
                Variant::Transform3D(double([
                    300.0,
                    small,
                    0.0,
                    0.0,
                    1.0,
                    basis_component,
                    0.0,
                    0.0,
                    1.0,
                    small,
                    0.0,
                    -300.0,
                ])),
            ),
            (
                "samples",
                Variant::PackedVector3Array(double(vec![
                    [300.0, small, 0.0],
                    [1.0, sample_component, 0.0],
                ])),
            ),
        ])
    };
    write_fixture(
        &path,
        &fixture(
            "course",
            vec![object([
                ("id", "vectors".into()),
                ("output", output(0.0, 0.0, 0.0)),
            ])],
        ),
    );
    let close = 7.0 * STEP * 300.0;
    let run = |_: &variant::Dict| Ok::<_, Infallible>(output(close, 0.0, 0.0));
    assert_eq!(tolerance::check(&path, "course", run).unwrap().checked, 1);
    let report = Fixture::read(&path).unwrap().drift("course", run).unwrap();
    for path in [
        "flat.y",
        "point.y",
        "wide.w",
        "transform[1]",
        "transform[9]",
        "samples[0].y",
    ] {
        assert_eq!(report.numeric[path].steps.size, 7.0, "{path}");
    }

    let error = tolerance::check(&path, "course", |_| {
        Ok::<_, Infallible>(output(close, close, 0.0))
    })
    .unwrap_err()
    .to_string();
    assert!(
        error.starts_with("cases[0].output.transform[5] "),
        "{error}"
    );
    assert!(error.ends_with(", steps 2.1e3"), "{error}");

    let error = tolerance::check(&path, "course", |_| {
        Ok::<_, Infallible>(output(close, 0.0, close))
    })
    .unwrap_err()
    .to_string();
    assert!(
        error.starts_with("cases[0].output.samples[1].y "),
        "{error}"
    );
    assert!(error.ends_with(", steps 2.1e3"), "{error}");
}

#[test]
fn full_fixture_key_overrides_the_layer_row() {
    let work = TempDir::new();
    let testdata = work.0.join("testdata");
    fs::create_dir(&testdata).unwrap();
    fs::write(
        testdata.join("tolerances.toml"),
        r#"
[physics]
abs = 0.0
rel = 0.0
discrete_share = 0.0

["physics/probe-override"]
abs = 0.125
rel = 0.0
f32_steps = 2
scale_from = ["input"]
discrete_share = 0.0
"#,
    )
    .unwrap();
    let path = testdata.join("fixture.bin");
    let write = |key| {
        write_fixture(
            &path,
            &fixture(
                key,
                vec![object([
                    ("id", "same-input".into()),
                    ("input", 8.0.into()),
                    ("output", 1.0.into()),
                ])],
            ),
        );
    };
    let run = |_: &variant::Dict| Ok::<_, Infallible>(1.125.into());
    write("physics/probe-override");
    assert_eq!(tolerance::check(&path, "physics", run).unwrap().checked, 1);
    let drift = Fixture::read(&path).unwrap().drift("physics", run).unwrap();
    assert_eq!(drift.numeric["$"].steps.size, 131_072.0);

    write("physics/probe-default");
    let error = tolerance::check(&path, "physics", run).unwrap_err();
    assert!(error.to_string().contains("abs 1.25e-1"), "{error}");
    let drift = Fixture::read(&path).unwrap().drift("physics", run).unwrap();
    assert_eq!(drift.numeric["$"].steps.size, 1_048_576.0);
}

#[test]
fn indexed_field_bounds_match_any_index_and_prefer_literals() {
    let work = TempDir::new();
    let testdata = work.0.join("testdata");
    fs::create_dir(&testdata).unwrap();
    fs::write(
        testdata.join("tolerances.toml"),
        r#"
[physics]
abs = 0.0
rel = 0.0
discrete_share = 0.0

[physics.fields]
events = { abs = 0.5 }
"events[*].time_s" = { abs = 0.25 }
"events[0].time_s" = { abs = 0.125 }
"#,
    )
    .unwrap();
    let path = testdata.join("fixture.bin");
    let output = |first, last| {
        let events = (0..=10)
            .map(|index| {
                let time = match index {
                    0 => first,
                    10 => last,
                    _ => 1.0,
                };
                object([("time_s", Variant::from(time))])
            })
            .collect();
        object([("events", Variant::Array(Array::new(events)))])
    };
    write_fixture(
        &path,
        &fixture(
            "physics",
            vec![object([
                ("id", "events".into()),
                ("output", output(1.0, 1.0)),
            ])],
        ),
    );
    let check = |first, last| {
        tolerance::check(&path, "physics", |_| {
            Ok::<_, Infallible>(output(first, last))
        })
    };
    assert_eq!(check(1.125, 1.25).unwrap().checked, 1);
    for (first, last, field) in [
        (1.25, 1.25, "events[0].time_s"),
        (1.125, 1.5, "events[10].time_s"),
    ] {
        let error = check(first, last).unwrap_err();
        assert!(
            error.to_string().contains(&format!(".output.{field} ")),
            "{error}"
        );
    }
}

#[test]
fn shared_check_uses_the_scalar_ulp_bound_from_the_math_layer() {
    let work = TempDir::new();
    let path = work.0.join("math.bin");
    let fixture = fixture(
        "math",
        vec![object([("id", "scalar".into()), ("output", 1.0.into())])],
    );
    write_fixture(&path, &fixture);
    let check = |steps| {
        tolerance::check(&path, "math", |_| {
            Ok::<_, Infallible>(f64::from_bits(1.0_f64.to_bits() + steps).into())
        })
    };
    assert_eq!(check(4).unwrap().checked, 1);
    assert!(
        check(5)
            .unwrap_err()
            .to_string()
            .starts_with("cases[0].output (case \"scalar\"): abs ")
    );
}

fn snapshot(id: &str, expected: f64, input: f64, edit_digest: bool) -> Variant {
    let bytes = variant::encode(&Variant::from(input)).unwrap();
    let digest = if edit_digest {
        "edited".into()
    } else {
        sha256_hex(&bytes)
    };
    object([
        ("id", id.into()),
        ("op", "snapshot".into()),
        ("value", expected.into()),
        ("bytes", Variant::PackedByteArray(bytes)),
        ("digest", Variant::String(digest)),
    ])
}

fn snapshots(cases: Vec<Variant>) -> Variant {
    fixture("variant/digests", cases)
}

fn fixture(layer: &str, cases: Vec<Variant>) -> Variant {
    object([
        ("format", 1_i64.into()),
        ("layer", layer.into()),
        (
            "oracle",
            object([
                ("versions", object([])),
                ("commit", "example".into()),
                ("hash", "example".into()),
            ]),
        ),
        ("cases", Variant::Array(Array::new(cases))),
    ])
}

fn write_fixture(path: &Path, fixture: &Variant) {
    let payload = variant::encode(fixture).unwrap();
    let mut bytes = b"GSCORP01".to_vec();
    bytes.extend(u32::try_from(payload.len()).unwrap().to_le_bytes());
    bytes.extend(payload);
    fs::write(path, bytes).unwrap();
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "golf-corpus-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("{}: {error}", path.display()),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_listed_trace_matches_up_to_its_listed_call_and_differs_there() {
    let work = TempDir::new();
    let testdata = work.0.join("testdata");
    let path = testdata.join("traces/hole/fixture.bin");
    let courses = workspace().join("testdata/courses");
    let Variant::Dict(mut header) =
        corpus::read_with_local(&workspace().join("testdata/traces/hole/fixture.bin"), None)
            .unwrap()
    else {
        panic!("expected a fixture header");
    };
    let Some(Variant::Array(cases)) = header.get_mut("cases") else {
        panic!("expected fixture cases");
    };
    cases.items.truncate(1);
    let Variant::Dict(case) = &mut cases.items[0] else {
        panic!("expected a case");
    };
    let id = case.get("id").unwrap().as_str().unwrap().to_owned();
    let Some(Variant::Dict(output)) = case.get_mut("output") else {
        panic!("expected an output");
    };
    let Some(Variant::Array(calls)) = output.get_mut("calls") else {
        panic!("expected calls");
    };
    let view = calls
        .items
        .iter_mut()
        .filter_map(|call| match call {
            Variant::Dict(call) if call.get("call") == Some(&Variant::from("view")) => {
                match call.get_mut("result") {
                    Some(Variant::Dict(view)) => Some(view),
                    _ => None,
                }
            }
            _ => None,
        })
        .nth(3)
        .unwrap();
    let Some(Variant::Vector3(ball)) = view.get_mut("ball_position") else {
        panic!("expected the ball's position");
    };
    ball.values[0] += 1.0;
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    write_fixture(&path, &Variant::Dict(header));

    let check = |listed: Option<usize>| {
        let departures = listed.map_or_else(String::new, |call| {
            format!(
                "[[trace_departure]]\nfixture = \"traces/hole\"\nid_sha256 = \"{}\"\ncall = {call}\nchange = \"a moved ball\"\n",
                sha256_hex(id.as_bytes())
            )
        });
        fs::write(testdata.join("departures.toml"), departures).unwrap();
        golf_sim_testkit::corpus::FixtureRun::read(&path, None, std::slice::from_ref(&courses))
            .unwrap()
            .check()
            .map(|report| report.to_string())
            .map_err(|error| error.to_string())
    };
    let unlisted = check(None).unwrap_err();
    let at = unlisted
        .split_once(".output.calls[")
        .and_then(|(_, rest)| rest.split_once(']'))
        .and_then(|(call, _)| call.parse::<usize>().ok())
        .unwrap_or_else(|| panic!("{unlisted}"));
    assert!(unlisted.contains("ball_position.x"), "{unlisted}");

    let listed = check(Some(at)).unwrap();
    assert!(listed.contains("a moved ball"), "{listed}");
    let early = check(Some(at - 1)).unwrap_err();
    assert!(
        early.contains(&format!(
            "calls[{}] (case {id:?}): the listed difference no longer differs",
            at - 1
        )),
        "{early}"
    );
    let past = check(Some(1_000_000)).unwrap_err();
    assert!(
        past.contains("listed calls[1000000] is not in the output"),
        "{past}"
    );
    let late = check(Some(at + 1)).unwrap_err();
    assert!(
        late.contains(&format!("calls[{at}].value.ball_position.x")),
        "{late}"
    );
}
