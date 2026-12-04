use golf_sim_base::variant::{Array, Variant};
use golf_sim_conditions::{generate, request::RoundRequest};
use golf_sim_course::course::Course;

use crate::determinism::{Item, fixture_dir};

pub fn items() -> Vec<Item> {
    vec![
        Item::new("analysis.test_course", analysis),
        Item::new("rounds.test_course", rounds),
    ]
}

fn test_course() -> std::sync::Arc<Course> {
    Course::open(&fixture_dir().join("../courses/test-course")).unwrap()
}

/// The test course's analysis bytes.
fn analysis() -> Variant {
    Variant::PackedByteArray(generate::analyze(&test_course()).to_bytes().unwrap())
}

/// Each golden seed's round on the test course: its fingerprint and digest, or its error.
fn rounds() -> Variant {
    let course = test_course();
    let analysis = generate::analyze(&course);
    Variant::Array(Array::new(
        generate::GOLDEN_SEEDS
            .iter()
            .map(|&seed| {
                let outcome = generate::generate(&course, &analysis, &RoundRequest::random(seed));
                match outcome.plan {
                    Some(plan) => Variant::Array(Array::new(vec![
                        Variant::String(plan.fingerprint().into()),
                        Variant::String(plan.digest().unwrap()),
                    ])),
                    None => Variant::String(outcome.error),
                }
            })
            .collect(),
    ))
}
