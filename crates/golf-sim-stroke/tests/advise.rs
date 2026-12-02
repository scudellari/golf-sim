use std::path::Path;

use golf_sim_testkit::corpus::FixtureRun;

#[test]
fn every_recorded_read_line_and_chart_mark_matches() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/stroke/advise/fixture.bin");
    let fixture = FixtureRun::read(&path, None, &[]).unwrap();
    let case_count = fixture.cases().len();
    let report = fixture.check().unwrap();
    // Suite strokes struck in a reference test's own ground samplers.
    assert_eq!(report.refused.len(), 3, "{report}");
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
    print!("{report}");
}
