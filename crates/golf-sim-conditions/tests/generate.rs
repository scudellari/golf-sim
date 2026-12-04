//! Round generation gives the same round for the same request, refuses an analysis this build did
//! not make, and holds a request that names a round to that round.

use std::sync::Arc;

use golf_sim_base::local_data;
use golf_sim_conditions::{analysis::value::CourseAnalysis, generate, request::RoundRequest};
use golf_sim_course::course::Course;

fn course() -> Arc<Course> {
    Course::open(&local_data::workspace_testdata().join("courses/test-course")).unwrap()
}

#[test]
fn the_same_request_gives_the_same_round() {
    let course = course();
    let analysis = generate::analyze(&course);
    let again = generate::analyze(&course);
    assert_eq!(analysis.to_bytes().unwrap(), again.to_bytes().unwrap());
    for seed in [1, 7, 42] {
        let request = RoundRequest::random(seed);
        let first = generate::generate(&course, &analysis, &request);
        let second = generate::generate(&course, &again, &request);
        let (first, second) = (first.plan.unwrap(), second.plan.unwrap());
        assert_eq!(first.fingerprint(), second.fingerprint());
        assert_eq!(first.digest().unwrap(), second.digest().unwrap());
    }
}

#[test]
fn a_request_that_names_a_round_gives_that_round_or_an_error() {
    let course = course();
    let analysis = generate::analyze(&course);
    let plan = generate::generate(&course, &analysis, &RoundRequest::random(3))
        .plan
        .unwrap();
    let named = generate::generate(&course, &analysis, &plan.request());
    assert_eq!(named.plan.unwrap().fingerprint(), plan.fingerprint());
    let mut other = plan.request();
    other.fingerprint = "0".repeat(64);
    let refused = generate::generate(&course, &analysis, &other);
    assert!(refused.plan.is_none());
    assert!(
        refused
            .error
            .starts_with("this build gives another round for the request"),
        "{}",
        refused.error
    );
}

#[test]
fn an_analysis_this_build_did_not_make_is_refused() {
    let course = course();
    let analysis = generate::analyze(&course);
    let stale = |change: fn(&mut CourseAnalysis)| {
        let mut analysis = analysis.clone();
        change(&mut analysis);
        generate::generate(&course, &analysis, &RoundRequest::random(1))
    };
    let physics = stale(|a| a.stamps.sim_version = "0.0.1".into());
    assert!(physics.plan.is_none());
    assert!(
        physics
            .error
            .contains("rolled its test putts on physics version 0.0.1"),
        "{}",
        physics.error
    );
    let revision = stale(|a| a.stamps.course_revision = "other".into());
    assert_eq!(revision.error, "the analysis is of another course revision");
    let version = stale(|a| a.stamps.version = "0.1.0".into());
    assert!(version.error.starts_with("the analysis has version 0.1.0"));
}
