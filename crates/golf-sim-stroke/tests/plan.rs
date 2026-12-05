use std::path::Path;

use golf_sim_testkit::corpus::FixtureRun;

#[test]
fn every_recorded_plan_and_its_strokes_match() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/stroke/plan/fixture.bin");
    let fixture = FixtureRun::read(&path, None, &[]).unwrap();
    let case_count = fixture.cases().len();
    let report = fixture.check().unwrap();
    // Suite plans made in a reference test's own ground samplers.
    assert_eq!(report.refused.len(), 2, "{report}");
    assert!(
        report
            .refused
            .iter()
            .all(|refusal| refusal.reason.contains("\"test_sampler\"")),
        "{report}"
    );
    assert_eq!(report.checked + report.refused.len(), case_count);
    assert!(report.skipped.is_empty(), "{report}");
    assert!(report.discrete.is_empty(), "{report}");
    // Every stroke matches within its rows. The two suite plans' 6-iron needed a replay from the
    // reference's rounding at the apex on earlier recordings, and matches on this one.
    assert!(report.field_departures.is_empty(), "{report}");
    print!("{report}");
}
