use std::path::{Path, PathBuf};

use golf_sim_base::{
    Real, corpus,
    variant::{Dict, Variant},
};
use golf_sim_stroke::{channels, delivery::fault_curve};
use golf_sim_swing::scheme::checkpoint::Checkpoint;
use golf_sim_testkit::corpus::FixtureRun;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/stroke/channels/fixture.bin")
}

#[test]
fn every_recorded_channel_delivery_matches() {
    let fixture = FixtureRun::read(&fixture(), Some("stroke"), &[]).unwrap();
    let case_count = fixture.cases().len();
    let report = fixture.check().unwrap();
    assert_eq!(report.checked, case_count);
    assert!(
        report.skipped.is_empty() && report.discrete.is_empty(),
        "{report}"
    );
    print!("{report}");
}

#[test]
fn the_reference_data_holds_shanks_and_every_channel_alone() {
    let fixture = corpus::read(&fixture()).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected cases");
    };
    let dict = |value: &Variant| value.as_dict().unwrap().clone();
    let outputs: Vec<Dict> = cases
        .items
        .iter()
        .map(|case| dict(case.as_dict().unwrap().get("output").unwrap()))
        .collect();
    let shanks = outputs
        .iter()
        .filter(|output| output.get("would_shank") == Some(&Variant::Bool(true)))
        .count();
    assert!(shanks > 0, "no recorded delivery would shank");
    assert!(shanks < outputs.len());
    let ids: Vec<&str> = cases
        .items
        .iter()
        .map(|case| case.as_dict().unwrap().get("id").unwrap().as_str().unwrap())
        .collect();
    for club in [
        "driver", "3wood", "hybrid", "4iron", "5iron", "6iron", "7iron", "8iron", "9iron", "pw",
        "gw", "sw", "lw",
    ] {
        let probes = ids
            .iter()
            .filter(|id| id.starts_with(&format!("probe/{club}/")))
            .count();
        assert_eq!(probes, 12, "{club}: every channel alone");
    }
}

fn checkpoint(position: Real, pure_position: Real, derived: bool) -> Checkpoint {
    Checkpoint {
        position,
        pure_position,
        derived_from: if derived { vec!["a"] } else { Vec::new() },
        ..Checkpoint::default()
    }
}

#[test]
fn the_fault_is_the_farthest_checkpoint_through_the_meters_curve() {
    let points = [
        checkpoint(0.4, 0.5, false),
        checkpoint(-1.6, 0.5, false),
        checkpoint(Real::NAN, 0.5, false),
        checkpoint(1.2, 0.5, true),
    ];
    assert_eq!(channels::fault(&points), fault_curve(-1.6));
    assert_eq!(channels::fault(&[]), 0.0);
    assert_eq!(channels::fault(&[checkpoint(1.0, 0.5, false)]), 0.5);
}

#[test]
fn a_pure_swing_is_solid_with_every_direct_checkpoint_in_its_pure_window() {
    let pure = [checkpoint(0.2, 0.3, false), checkpoint(0.9, 0.1, true)];
    assert!(channels::pure(&pure));
    assert!(!channels::pure(&[checkpoint(0.4, 0.3, false)]));
    assert!(!channels::pure(&[checkpoint(1.1, 0.3, true)]));
    assert!(channels::pure(&[checkpoint(Real::NAN, 0.0, false)]));
}
