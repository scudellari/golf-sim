use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use golf_sim_base::{
    Real, Vec3, corpus, local_data,
    variant::{self, Variant},
};
use golf_sim_conditions::{
    analysis::value::{CourseAnalysis, Refusal},
    day_file::{Exported, ExportedCase, read_case},
    layers::{Field, Scope, TABLE},
    plan::{RoundPlan, pin_sheet},
    request::RoundRequest,
    wear::{BallMark, Wear},
};
use golf_sim_course::course::Course;

const F32_STEP: Real = 1.0 / 8_388_608.0;

/// The cases of days/exported, with a consumer's real-course cases in local mode.
fn cases() -> Vec<Variant> {
    let path = local_data::workspace_testdata().join("days/exported/fixture.bin");
    let local = local_data::resolve().unwrap();
    let fixture = corpus::read_with_local(&path, local.as_deref()).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected cases");
    };
    cases.items.clone()
}

fn id(case: &Variant) -> &str {
    case.as_dict().unwrap().get("id").unwrap().as_str().unwrap()
}

fn read(case: &Variant) -> ExportedCase {
    read_case(case, id(case)).unwrap_or_else(|error| panic!("{}: {error}", id(case)))
}

fn first_day() -> (Variant, RoundPlan) {
    cases()
        .into_iter()
        .find_map(|case| match read(&case).value {
            Exported::Day(plan) => Some((case, *plan)),
            _ => None,
        })
        .unwrap()
}

/// The course bundles a test can open: the test course, and the local data root's courses.
fn courses() -> BTreeMap<String, Arc<Course>> {
    let mut roots = vec![local_data::workspace_testdata().join("courses")];
    roots.extend(local_data::courses().unwrap());
    let mut out = BTreeMap::new();
    for root in roots {
        for entry in std::fs::read_dir(&root).unwrap().flatten() {
            let dir: PathBuf = entry.path();
            if let Ok(course) = Course::open(&dir) {
                out.insert(course.revision().to_string(), course);
            }
        }
    }
    out
}

#[test]
fn every_exported_day_rebuilds_its_fingerprint_and_digest() {
    let (mut days, mut refused, mut analyses) = (0, 0, 0);
    for case in cases() {
        let read = read(&case);
        match &read.value {
            Exported::Analysis(_) => analyses += 1,
            Exported::Refused { .. } => refused += 1,
            Exported::Day(plan) => {
                let stored = case.as_dict().unwrap().get("layers").unwrap();
                assert!(
                    plan.layers() == *stored,
                    "{}: the layers encode to another value",
                    read.id
                );
                assert_eq!(plan.request().fingerprint, plan.fingerprint());
                days += 1;
            }
        }
    }
    println!("{analyses} analyses, {days} days, {refused} refused requests");
    assert!(analyses > 0 && days > 0 && refused > 0);
}

#[test]
fn the_layers_follow_the_table() {
    let (_, plan) = first_day();
    let keys = |value: &Variant| -> Vec<String> {
        value
            .as_dict()
            .unwrap()
            .entries()
            .iter()
            .map(|(key, _)| key.as_str().unwrap().to_string())
            .collect()
    };
    let layers = plan.layers();
    let layers = layers.as_dict().unwrap();
    let Some(Variant::Array(hours)) = layers.get("hours") else {
        panic!("expected hours");
    };
    for (scope, written) in [
        (Scope::Round, keys(layers.get("round").unwrap())),
        (Scope::Hour, keys(&hours.items[0])),
    ] {
        let table: Vec<_> = TABLE
            .iter()
            .filter(|(_, of)| *of == scope)
            .map(|(id, _)| id.to_string())
            .collect();
        assert_eq!(written, table, "{scope:?}");
    }
}

#[test]
fn a_changed_layer_or_identity_is_refused() {
    let (case, _) = first_day();
    let mut moved = case.clone();
    let Variant::Dict(dict) = &mut moved else {
        panic!("expected a dictionary");
    };
    let Some(Variant::Dict(layers)) = dict.get_mut("layers") else {
        panic!("expected layers");
    };
    let Some(Variant::Dict(round)) = layers.get_mut("round") else {
        panic!("expected round layers");
    };
    let Some(Variant::Dict(calendar)) = round.get_mut("calendar") else {
        panic!("expected a calendar");
    };
    let tee = Real::read(calendar.get("tee_time_s").unwrap(), "tee").unwrap();
    *calendar.get_mut("tee_time_s").unwrap() = (tee + 60.0).into();
    let error = read_case(&moved, "moved").unwrap_err().to_string();
    assert!(error.contains("fingerprint"), "{error}");

    let mut restamped = case.clone();
    let Variant::Dict(dict) = &mut restamped else {
        panic!("expected a dictionary");
    };
    let Some(Variant::Dict(identity)) = dict.get_mut("identity") else {
        panic!("expected an identity");
    };
    *identity.get_mut("generator_version").unwrap() = "9.9.9".into();
    let error = read_case(&restamped, "restamped").unwrap_err().to_string();
    assert!(error.contains("digest"), "{error}");
}

#[test]
fn a_day_refuses_an_analysis_it_was_not_made_on() {
    let all = cases();
    let analysis = all
        .iter()
        .find_map(|case| match read(case).value {
            Exported::Analysis(analysis) => Some(*analysis),
            _ => None,
        })
        .unwrap();
    let (_, plan) = all
        .iter()
        .find_map(|case| match read(case).value {
            Exported::Day(plan)
                if plan.identity().stamps.course_revision == analysis.stamps.course_revision =>
            {
                Some((case, *plan))
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(plan.check_analysis(&analysis), Ok(()));
    let mut other = analysis.clone();
    other.stamps.sim_version = "9.9.9".into();
    assert!(matches!(
        plan.check_analysis(&other),
        Err(Refusal::PhysicsVersion { .. })
    ));
}

/// The bound a reference number of the round's info is held to at `path`, given its value.
/// The reference rounds each green speed read between two hours to single precision before it
/// averages them, so a mean speed is held to one step. A pin sheet's distances are dot products
/// of single-precision plan points, so they are held to 8 steps of the course's coordinates.
/// Every other number is the same arithmetic on the same values, and is held exactly.
fn info_bound(path: &str, scale: Real) -> Real {
    if path.ends_with("green_speed_m") {
        F32_STEP * scale.max(1.0)
    } else if path.ends_with("from_front_m") || path.ends_with("from_side_m") {
        8.0 * F32_STEP * scale.max(1.0)
    } else {
        0.0
    }
}

/// The first place two snapshot values differ by more than the info bound, if any. `scale` is
/// the course's largest coordinate, for the pin sheet's distances.
fn info_difference(
    expected: &Variant,
    actual: &Variant,
    path: &str,
    scale: Real,
) -> Option<String> {
    match (expected, actual) {
        (Variant::Float(expected), Variant::Float(actual)) => {
            let (expected, actual) = (expected.value(), actual.value());
            let magnitude = if path.ends_with("_m") && path.contains("pins") {
                scale
            } else {
                expected.abs()
            };
            let differs = if expected.is_nan() || actual.is_nan() {
                expected.is_nan() != actual.is_nan()
            } else {
                (expected - actual).abs() > info_bound(path, magnitude)
            };
            differs.then(|| format!("{path}: {actual}, the reference's {expected}"))
        }
        (Variant::Dict(expected), Variant::Dict(actual)) => {
            if expected.entries().len() != actual.entries().len() {
                return Some(format!("{path}: other fields"));
            }
            expected.entries().iter().zip(actual.entries()).find_map(
                |((key, left), (other, right))| {
                    let key = key.as_str().unwrap_or("?");
                    if Some(key) != other.as_str() {
                        return Some(format!("{path}.{key}: another field"));
                    }
                    info_difference(left, right, &format!("{path}.{key}"), scale)
                },
            )
        }
        (Variant::Array(expected), Variant::Array(actual)) => {
            if expected.items.len() != actual.items.len() {
                return Some(format!("{path}: another length"));
            }
            expected
                .items
                .iter()
                .zip(&actual.items)
                .enumerate()
                .find_map(|(i, (left, right))| {
                    info_difference(left, right, &format!("{path}[{i}]"), scale)
                })
        }
        _ => (expected != actual)
            .then(|| format!("{path}: {actual:?}, the reference's {expected:?}")),
    }
}

/// The largest plan coordinate of a course's greens.
fn green_scale(course: &Course) -> Real {
    course
        .data()
        .holes
        .iter()
        .flat_map(|hole| &hole.green.outline)
        .fold(1.0, |most, p| most.max(p.x.abs()).max(p.y.abs()))
}

/// True when a hole's pin lies as far from both sides of its green, within the pin sheet's
/// bound. The reference measures in single precision, so either side is its answer there.
fn pin_on_centre_line(course: &Course, plan: &RoundPlan, hole: i64) -> bool {
    let (Some(hole), Some(pin)) = (
        course.data().holes.iter().find(|h| h.number == hole),
        plan.pin(hole),
    ) else {
        return false;
    };
    let sheet = pin_sheet(hole, pin);
    (sheet.from_left_m - sheet.from_right_m).abs() <= info_bound("from_side_m", green_scale(course))
}

#[test]
fn the_round_info_matches_the_reference() {
    let all = cases();
    let courses = courses();
    let analyses: BTreeMap<String, CourseAnalysis> = all
        .iter()
        .filter_map(|case| match read(case).value {
            Exported::Analysis(analysis) => {
                Some((analysis.stamps.course_revision.clone(), *analysis))
            }
            _ => None,
        })
        .collect();
    let (mut checked, mut reports) = (0, 0);
    for case in &all {
        let Exported::Day(plan) = read(case).value else {
            continue;
        };
        let info = case
            .as_dict()
            .unwrap()
            .get("info")
            .unwrap()
            .as_dict()
            .unwrap();
        let revision = &plan.identity().stamps.course_revision;
        let mut compared = vec![
            ("forecast", plan.forecast().write(), 1.0),
            ("summary", plan.summary().unwrap().write(), 1.0),
        ];
        if let (Some(course), Some(analysis)) = (courses.get(revision), analyses.get(revision)) {
            let mut report = plan.greens_report(course, analysis).unwrap();
            let expected = info.get("greens_report").unwrap().as_dict().unwrap();
            let Some(Variant::Array(pins)) = expected.get("pins") else {
                panic!("expected pins");
            };
            for (note, pin) in report.pins.iter_mut().zip(&pins.items) {
                let side = pin
                    .as_dict()
                    .unwrap()
                    .get("side")
                    .unwrap()
                    .as_str()
                    .unwrap();
                if note.side != side && pin_on_centre_line(course, &plan, note.hole) {
                    note.side = side.into();
                }
            }
            compared.push(("greens_report", report.write(), green_scale(course)));
            reports += 1;
        }
        for (key, actual, scale) in compared {
            if let Some(difference) = info_difference(info.get(key).unwrap(), &actual, key, scale) {
                panic!("{}: {difference}", id(case));
            }
        }
        checked += 1;
    }
    println!("{checked} days, {reports} greens reports");
    assert!(checked > 0, "no exported days");
    assert_eq!(reports, checked, "a day without its course bundle");
}

#[test]
fn a_plan_refuses_turf_frost_short_of_its_hours() {
    let (_, plan) = first_day();
    let mut round = plan.round().clone();
    round.turf_frost.truncate(plan.hours().len() - 1);
    let error = RoundPlan::new(
        plan.request(),
        plan.identity().clone(),
        plan.retries().to_vec(),
        plan.defaulted().to_vec(),
        round,
        plan.hours().to_vec(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("of turf frost"), "{error}");
}

#[test]
fn a_frost_delay_moves_the_outlook_and_the_report() {
    let (_, plan) = first_day();
    let mut round = plan.round().clone();
    round.calendar.tee_time_s = 9.0 * 3600.0 + 20.0 * 60.0;
    round.scheduled_calendar.tee_time_s = 8.0 * 3600.0;
    let delayed = RoundPlan::new(
        plan.request(),
        plan.identity().clone(),
        plan.retries().to_vec(),
        plan.defaulted().to_vec(),
        round,
        plan.hours().to_vec(),
    )
    .unwrap();
    let outlook = delayed.forecast().outlook;
    assert!(
        outlook.ends_with(". Frost delay moves the first tee time from 08:00 to 09:20"),
        "{outlook}"
    );
    assert_ne!(delayed.fingerprint(), plan.fingerprint());
    let (course, analysis) = course_and_analysis(&plan);
    assert_eq!(
        delayed
            .greens_report(&course, &analysis)
            .unwrap()
            .frost_delay,
        "Frost delay moves the first tee time from 08:00 to 09:20"
    );
}

/// The test course and its exported analysis, for a day of the test course.
fn course_and_analysis(plan: &RoundPlan) -> (Arc<Course>, CourseAnalysis) {
    let revision = &plan.identity().stamps.course_revision;
    let course = courses().remove(revision).unwrap();
    let analysis = cases()
        .iter()
        .find_map(|case| match read(case).value {
            Exported::Analysis(analysis) if analysis.stamps.course_revision == *revision => {
                Some(*analysis)
            }
            _ => None,
        })
        .unwrap();
    (course, analysis)
}

#[test]
fn a_greens_report_refuses_a_course_of_another_revision() {
    let (_, plan) = first_day();
    let (course, analysis) = course_and_analysis(&plan);
    let mut identity = plan.identity().clone();
    identity.stamps.course_revision = "another".into();
    let moved = RoundPlan::new(
        plan.request(),
        identity,
        plan.retries().to_vec(),
        plan.defaulted().to_vec(),
        plan.round().clone(),
        plan.hours().to_vec(),
    )
    .unwrap();
    assert!(matches!(
        moved.greens_report(&course, &analysis),
        Err(Refusal::CourseRevision { expected, .. }) if expected == "another"
    ));
}

#[test]
fn a_ball_mark_writes_the_reference_fields_in_order() {
    let mark = BallMark {
        hole: 3,
        position: Vec3::new(1.5, 2.25, -4.0),
        depth_m: 0.004,
        own: true,
    };
    let wear = Wear::new(Vec::new(), vec![mark]);
    let written = wear.write();
    let Some(Variant::Array(marks)) = written.as_dict().unwrap().get("ball_marks") else {
        panic!("expected ball marks");
    };
    let keys: Vec<_> = marks.items[0]
        .as_dict()
        .unwrap()
        .entries()
        .iter()
        .map(|(key, _)| key.as_str().unwrap().to_string())
        .collect();
    assert_eq!(keys, ["hole", "position", "depth_m", "own"]);
    let read = Wear::read(&written, "wear").unwrap();
    assert_eq!(read.ball_marks(), [mark]);
}

#[test]
fn a_refused_request_gives_the_reference_problem() {
    let courses = courses();
    let mut checked = 0;
    for case in cases() {
        let read = read(&case);
        let Exported::Refused { request, error } = &read.value else {
            continue;
        };
        let Some(course) = courses.get(&read.course.revision) else {
            continue;
        };
        assert_eq!(
            request.problems(course),
            std::slice::from_ref(error),
            "{}",
            read.id
        );
        checked += 1;
    }
    assert!(checked > 0);
    let course = courses.values().next().unwrap();
    assert!(
        RoundRequest::on_date(1, 2026, 7, 15, 34200.0)
            .problems(course)
            .is_empty()
    );
}

#[test]
fn a_request_reads_and_writes_its_stored_form() {
    for case in cases() {
        let Some(request) = case.as_dict().unwrap().get("request") else {
            continue;
        };
        let read = RoundRequest::from_variant(request, id(&case)).unwrap();
        assert_eq!(
            variant::encode(&read.to_variant()).unwrap(),
            variant::encode(request).unwrap(),
            "{}",
            id(&case)
        );
    }
}
