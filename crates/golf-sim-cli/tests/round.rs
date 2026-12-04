//! `golf replay` and `golf explain` read a round record, a round bundle, and a hole record of a
//! round, on the round's exported day.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use golf_sim::records::hole::HoleRecord;
use golf_sim_testkit::items::round::caddie_round;

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

fn golf(args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_golf"))
        .env("GOLF_SIM_LOCAL_DATA", "")
        .args(args)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_round_record_replays_and_explains_on_its_day() {
    let dir = std::env::temp_dir().join(format!("golf-cli-round-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let record = caddie_round().record().unwrap();
    let round = dir.join("round.bin");
    fs::write(&round, record.to_bytes().unwrap()).unwrap();
    let hole = dir.join("hole.bin");
    fs::write(&hole, &record.holes[1].record).unwrap();
    let days = testdata().join("days/exported/fixture.bin");
    let course = testdata().join("courses/test-course");
    let (replay, explain) = (Path::new("replay"), Path::new("explain"));
    let (day, at) = (Path::new("--day"), Path::new("--course"));
    let (hole_flag, stroke_flag) = (Path::new("--hole"), Path::new("--stroke"));

    let output = golf(&[replay, &round, day, &days, at, &course]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "All 3 holes replayed bit for bit.\n");

    let output = golf(&[replay, &round, at, &course]);
    assert!(!output.status.success());
    assert!(
        text(&output.stderr).contains("supply --day"),
        "{}",
        text(&output.stderr)
    );

    let output = golf(&[replay, &hole, day, &days, at, &course]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let entries = HoleRecord::from_bytes(&record.holes[1].record)
        .unwrap()
        .entries
        .len();
    assert_eq!(
        text(&output.stdout),
        format!("All {entries} entries replayed bit for bit.\n")
    );

    let output = golf(&[
        explain,
        &round,
        day,
        &days,
        at,
        &course,
        hole_flag,
        Path::new("2"),
        stroke_flag,
        Path::new("1"),
    ]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(
        text(&output.stdout).contains("\"phases\""),
        "{}",
        text(&output.stdout)
    );

    let bundle = dir.join("bundle");
    caddie_round()
        .bundle("a round", Some(2), 1)
        .unwrap()
        .write(&bundle)
        .unwrap();
    let output = golf(&[replay, &bundle, day, &days, at, &course]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "All 3 holes replayed bit for bit.\n");
    let output = golf(&[explain, &bundle, day, &days, at, &course]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains("\"phases\""));
    fs::remove_dir_all(&dir).unwrap();
}
