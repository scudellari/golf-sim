//! The engine runs a pass table into a round's layers and holds them to a check table: it refuses
//! a wrong table, fails a pass that strays outside its row, retries the earliest blamed pass on
//! fresh streams, and then stands in its safe defaults.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use golf_sim_base::{Seed, local_data, variant::Variant};
use golf_sim_conditions::{
    analysis::value::{CourseAnalysis, Stamps},
    engine::engine::{self, Check, Pass, Step},
    layers::{Calendar, Field, Scope, Season},
    request::RoundRequest,
};
use golf_sim_course::course::Course;

fn course() -> Arc<Course> {
    Course::open(&local_data::workspace_testdata().join("courses/test-course")).unwrap()
}

fn analysis() -> CourseAnalysis {
    CourseAnalysis {
        stamps: Stamps {
            course_revision: String::new(),
            version: String::new(),
            sim_version: String::new(),
        },
        material_count: 0,
        areas: Vec::new(),
        landing_zones: Vec::new(),
        greens: Vec::new(),
    }
}

fn calendar(last_hour: i64) -> Variant {
    Calendar {
        year: 2026,
        month: 7,
        day: 15,
        day_of_year: 196,
        season: Season::Summer,
        fall_colour: 0.0,
        tee_time_s: 36000.0,
        sunrise_s: 20000.0,
        sunset_s: 70000.0,
        first_hour: 10,
        last_hour,
    }
    .write()
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// A pass that writes Nil to each of its layers, the calendar's value to the calendar, and logs
/// its id, hour and stream seed.
fn pass(
    id: &str,
    scope: Scope,
    reads: &[&str],
    writes: &[&str],
    log: &Rc<RefCell<Vec<String>>>,
    safe: bool,
) -> Pass {
    let step = |tag: &'static str| -> Step {
        let (id, writes, log) = (id.to_owned(), names(writes), log.clone());
        Box::new(move |ctx| {
            log.borrow_mut()
                .push(format!("{id}{tag}@{} {}", ctx.hour(), ctx.stream_seed().0));
            for layer in &writes {
                let value = if layer == "calendar" {
                    calendar(12)
                } else {
                    Variant::Nil
                };
                ctx.write_value(layer, value);
            }
        })
    };
    Pass {
        id: id.into(),
        scope,
        reads: names(reads),
        writes: names(writes),
        run: step(""),
        safe: safe.then(|| step(" safe")),
    }
}

fn table(log: &Rc<RefCell<Vec<String>>>) -> Vec<Pass> {
    vec![
        pass("clock", Scope::Round, &[], &["calendar"], log, false),
        pass(
            "weather",
            Scope::Round,
            &["calendar"],
            &["timeline"],
            log,
            true,
        ),
        pass("wet", Scope::Hour, &["timeline"], &["moisture"], log, true),
        pass("firm", Scope::Hour, &["moisture"], &["firmness"], log, true),
    ]
}

/// A check that fails while `fails` says so and blames `blames`.
fn check(id: &str, scope: Scope, blames: &str, fails: impl Fn(i64) -> bool + 'static) -> Check {
    Check {
        id: id.into(),
        family: "playability".into(),
        scope,
        blames: blames.into(),
        test: Box::new(move |_, hour| {
            if fails(hour) {
                "too wet".into()
            } else {
                String::new()
            }
        }),
        blame_of: None,
    }
}

#[test]
fn passes_run_in_order_and_hourly_passes_hour_by_hour() {
    let (course, analysis, request) = (course(), analysis(), RoundRequest::random(7));
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let run = engine::run(&course, &analysis, &request, &table(&log), &[]);
    assert!(run.error.is_empty(), "{}", run.error);
    let log = log.borrow();
    assert_eq!(
        log.len(),
        2 + 2 * 13,
        "two passes once and two for each hour 0 to 12"
    );
    let first = Seed(7).derive("conditions/wet");
    assert_eq!(log[2], format!("wet@0 {}", first.derive("hour/0").0));
    assert_eq!(
        log[3],
        format!(
            "firm@0 {}",
            Seed(7).derive("conditions/firm").derive("hour/0").0
        )
    );
    assert_eq!(
        log[27],
        format!(
            "firm@12 {}",
            Seed(7).derive("conditions/firm").derive("hour/12").0
        )
    );
    let layers = run.layers.unwrap();
    assert_eq!(layers.calendar().unwrap().last_hour, 12);
    assert!(layers.at("firmness", 12).is_some() && layers.at("firmness", 13).is_none());
    assert_eq!(
        (run.usage[1].pass.as_str(), run.usage[1].writes.as_slice()),
        ("weather", ["timeline".to_owned()].as_slice())
    );
}

#[test]
fn a_failure_retries_the_blamed_pass_then_stands_in_its_safe_defaults() {
    let (course, analysis, request) = (course(), analysis(), RoundRequest::random(7));
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let seen = log.clone();
    // Fails until the weather pass has run on its safe defaults.
    let checks = [check("dry", Scope::Hour, "weather", move |hour| {
        hour == 11
            && !seen
                .borrow()
                .iter()
                .any(|line| line.starts_with("weather safe"))
    })];
    let run = engine::run(&course, &analysis, &request, &table(&log), &checks);
    assert!(run.error.is_empty(), "{}", run.error);
    assert_eq!(run.retries, [("weather".to_owned(), 4)]);
    assert_eq!(run.defaulted, ["weather"]);
    assert_eq!(run.log.len(), 5);
    assert_eq!(
        run.log[0],
        "dry at 11:00: too wet (traced to pass 'weather')"
    );
    let weather: Vec<_> = log
        .borrow()
        .iter()
        .filter(|line| line.starts_with("weather"))
        .cloned()
        .collect();
    let first = Seed(7).derive("conditions/weather");
    assert_eq!(weather[0], format!("weather@-1 {}", first.0));
    assert_eq!(
        weather[3],
        format!("weather@-1 {}", first.derive("try/3").0)
    );
    assert_eq!(
        weather[5],
        format!("weather safe@-1 {}", first.derive("try/4").0)
    );
    assert_eq!(weather.len(), 6);
    assert_eq!(
        log.borrow()
            .iter()
            .filter(|line| line.starts_with("clock"))
            .count(),
        1,
        "a pass before the blamed one runs once"
    );
}

#[test]
fn the_earliest_blamed_pass_is_retried_and_a_check_that_still_fails_ends_the_round() {
    let (course, analysis, request) = (course(), analysis(), RoundRequest::random(7));
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let checks = [
        check("firm_enough", Scope::Round, "firm", |_| true),
        check("dry", Scope::Hour, "wet", |hour| hour >= 10),
    ];
    let run = engine::run(&course, &analysis, &request, &table(&log), &checks);
    assert_eq!(run.retries, [("wet".to_owned(), 4)]);
    assert_eq!(run.defaulted, ["wet"]);
    assert_eq!(
        run.error,
        "check 'dry' still fails with the safe defaults of pass 'wet': too wet"
    );
    assert!(run.layers.is_none());
}

#[test]
fn a_wrong_table_is_refused_with_each_problem() {
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let mut passes = table(&log);
    passes.swap(0, 1);
    passes.push(pass(
        "wet",
        Scope::Round,
        &["nothing"],
        &["moisture", "gusts"],
        &log,
        false,
    ));
    let checks = [
        check("dry", Scope::Round, "clock", |_| false),
        check("odd", Scope::Round, "nobody", |_| false),
    ];
    let problems = engine::table_problems(&passes, &checks);
    assert_eq!(
        problems,
        [
            "pass 'wet' is in the table twice",
            "pass 'wet' writes layer 'moisture', which is not of its scope",
            "layer 'moisture' has two writers, 'wet' and 'wet'",
            "pass 'weather' reads layer 'calendar' before pass 'clock' writes it",
            "pass 'firm' reads layer 'moisture' before pass 'wet' writes it",
            "pass 'wet' reads unknown layer 'nothing'",
            "check 'dry' blames pass 'clock', which has no safe defaults",
            "check 'odd' blames unknown pass 'nobody'",
        ]
    );
    let (course, analysis, request) = (course(), analysis(), RoundRequest::random(7));
    let run = engine::run(&course, &analysis, &request, &passes, &checks);
    assert!(
        run.error
            .starts_with("the pass table is wrong: pass 'wet' is in the table twice"),
        "{}",
        run.error
    );
}

#[test]
fn a_pass_that_strays_outside_its_row_fails_the_generation() {
    let (course, analysis, request) = (course(), analysis(), RoundRequest::random(7));
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let cases: [(&str, Step); 4] = [
        (
            "pass 'firm' read layer 'timeline', which its row does not declare",
            Box::new(|ctx| {
                ctx.read_value("timeline");
            }),
        ),
        (
            "pass 'firm' read layer 'moisture' at hour 5, which this run has not computed",
            Box::new(|ctx| {
                ctx.read_value_at("moisture", ctx.hour() + 1);
            }),
        ),
        (
            "pass 'firm' wrote layer 'moisture', which its row does not declare",
            Box::new(|ctx| {
                ctx.write_value("moisture", Variant::Nil);
            }),
        ),
        (
            "pass 'firm' did not write layer 'firmness', which its row declares",
            Box::new(|_| {}),
        ),
    ];
    for (want, step) in cases {
        let mut passes = table(&log);
        let firm = passes.pop().unwrap();
        let writes_too = !want.contains("did not write");
        let run_firm: Step = Box::new(move |ctx| {
            if ctx.hour() == 4 || !want.contains("hour 5") {
                step(ctx);
            }
            if writes_too {
                ctx.write_value("firmness", Variant::Nil);
            }
        });
        passes.push(Pass {
            run: run_firm,
            ..firm
        });
        let run = engine::run(&course, &analysis, &request, &passes, &[]);
        assert_eq!(run.error, want);
    }
    let mut passes = table(&log);
    let firm = passes.pop().unwrap();
    let own: Step = Box::new(|ctx| {
        let before = ctx.previous_value("firmness");
        assert_eq!(
            before.is_some(),
            ctx.hour() > 0,
            "a pass reads its own layer from the hour before"
        );
        ctx.write_value("firmness", Variant::from(ctx.hour()));
    });
    passes.push(Pass { run: own, ..firm });
    let run = engine::run(&course, &analysis, &request, &passes, &[]);
    assert!(run.error.is_empty(), "{}", run.error);
}

#[test]
fn among_failures_that_blame_one_pass_the_first_check_and_hour_is_logged() {
    let (course, analysis, request) = (course(), analysis(), RoundRequest::random(7));
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let checks = [
        check("cold", Scope::Hour, "weather", |hour| hour >= 11),
        check("damp", Scope::Round, "weather", |_| true),
        check("soggy", Scope::Hour, "wet", |hour| hour == 12),
    ];
    let run = engine::run(&course, &analysis, &request, &table(&log), &checks);
    assert_eq!(
        run.log[0],
        "cold at 11:00: too wet (traced to pass 'weather')"
    );
    assert_eq!(run.retries[0].0, "weather");
}

/// The table with a pass that runs once after the hourly run, reading as `step` does.
fn with_late_pass(log: &Rc<RefCell<Vec<String>>>, reads: &[&str], step: Step) -> Vec<Pass> {
    let mut passes = table(log);
    passes.push(Pass {
        id: "late".into(),
        scope: Scope::Round,
        reads: names(reads),
        writes: names(&["pins"]),
        run: Box::new(move |ctx| {
            step(ctx);
            ctx.write_value("pins", Variant::Nil);
        }),
        safe: None,
    });
    passes
}

fn error_of(passes: &[Pass], checks: &[Check]) -> String {
    let (course, analysis, request) = (course(), analysis(), RoundRequest::random(7));
    engine::run(&course, &analysis, &request, passes, checks).error
}

#[test]
fn the_read_rules_hold_for_a_pass_that_runs_once() {
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let reads = &["firmness"];
    let ok = with_late_pass(
        &log,
        reads,
        Box::new(|ctx| {
            assert!(
                ctx.read_value_at("firmness", 12).is_some(),
                "the last hour is computed"
            );
            assert!(
                ctx.read_value_at("timeline", 3).is_none(),
                "a round layer has no hours"
            );
        }),
    );
    assert_eq!(error_of(&ok, &[]), "");
    let past = with_late_pass(
        &log,
        reads,
        Box::new(|ctx| {
            ctx.read_value_at("firmness", 13);
        }),
    );
    assert_eq!(
        error_of(&past, &[]),
        "pass 'late' read layer 'firmness' at hour 13, which this run has not computed"
    );
    let no_hour = with_late_pass(
        &log,
        reads,
        Box::new(|ctx| {
            ctx.read_value("firmness");
        }),
    );
    assert_eq!(
        error_of(&no_hour, &[]),
        "pass 'late' read hourly layer 'firmness' without naming an hour"
    );
    let undeclared = with_late_pass(
        &log,
        reads,
        Box::new(|ctx| {
            ctx.previous_value("moisture");
        }),
    );
    assert_eq!(
        error_of(&undeclared, &[]),
        "",
        "a pass that runs once has no hour before"
    );
    let typed = with_late_pass(
        &log,
        &["calendar"],
        Box::new(|ctx| {
            assert!(ctx.read::<Calendar>("calendar").is_some());
            ctx.read::<i64>("calendar");
        }),
    );
    assert!(
        error_of(&typed, &[]).starts_with("pass 'late' read layer 'calendar' as the wrong type"),
        "{}",
        error_of(&typed, &[])
    );
}

#[test]
fn an_hourly_pass_may_read_back_only_its_own_and_its_rows_layers() {
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let mut passes = table(&log);
    let firm = passes.pop().unwrap();
    passes.push(Pass {
        run: Box::new(|ctx| {
            if ctx.hour() == 3 {
                ctx.previous_value("gusts");
            }
            ctx.write_value("firmness", Variant::Nil);
        }),
        ..firm
    });
    assert_eq!(
        error_of(&passes, &[]),
        "pass 'firm' read layer 'gusts', which its row does not declare"
    );
}

#[test]
fn a_pass_draws_from_its_stream_for_the_hour_and_its_reads_are_its_usage() {
    let (course, analysis, request) = (course(), analysis(), RoundRequest::random(7));
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let mut passes = table(&log);
    let firm = passes.pop().unwrap();
    passes.push(Pass {
        run: Box::new(|ctx| {
            let want = golf_sim_base::seed::SeedStream::new(
                Seed(7)
                    .derive("conditions/firm")
                    .derive(&format!("hour/{}", ctx.hour())),
            )
            .next_int();
            assert_eq!(
                ctx.stream.next_int(),
                want,
                "the stream of hour {}",
                ctx.hour()
            );
            ctx.read_value("moisture");
            ctx.write_value("firmness", Variant::Nil);
        }),
        ..firm
    });
    let run = engine::run(&course, &analysis, &request, &passes, &[]);
    assert_eq!(run.error, "");
    let firm = run.usage.iter().find(|usage| usage.pass == "firm").unwrap();
    assert_eq!(
        (firm.reads.as_slice(), firm.writes.as_slice()),
        (
            ["moisture".to_owned()].as_slice(),
            ["firmness".to_owned()].as_slice()
        )
    );
}

#[test]
fn hourly_checks_run_from_the_first_hour_to_the_last_and_may_blame_by_the_hour() {
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let early = [check("dawn", Scope::Hour, "weather", |hour| hour < 10)];
    assert_eq!(
        error_of(&table(&log), &early),
        "",
        "the checks start at the calendar's first hour"
    );
    let (course, analysis, request) = (course(), analysis(), RoundRequest::random(7));
    let last = [check("dusk", Scope::Hour, "weather", |hour| hour == 12)];
    let run = engine::run(&course, &analysis, &request, &table(&log), &last);
    assert_eq!(
        run.log[0],
        "dusk at 12:00: too wet (traced to pass 'weather')"
    );
    let by_hour = Check {
        blame_of: Some(Box::new(|_, hour| {
            if hour == 11 {
                "wet".into()
            } else {
                "firm".into()
            }
        })),
        ..check("windy", Scope::Hour, "firm", |hour| hour >= 11)
    };
    let run = engine::run(&course, &analysis, &request, &table(&log), &[by_hour]);
    assert_eq!(
        run.log[0], "windy at 11:00: too wet (traced to pass 'wet')",
        "every failed hour is read for its cause"
    );
    let by_hour = Check {
        blame_of: Some(Box::new(|_, hour| {
            if hour == 12 {
                "wet".into()
            } else {
                "firm".into()
            }
        })),
        ..check("windy", Scope::Hour, "firm", |hour| hour >= 11)
    };
    let run = engine::run(&course, &analysis, &request, &table(&log), &[by_hour]);
    assert_eq!(
        run.log[0], "windy at 12:00: too wet (traced to pass 'wet')",
        "the earliest blamed pass wins over the earlier hour"
    );
}
