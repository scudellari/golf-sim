use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use golf_sim::{conditions::generate, course::course::Course};
use serde_json::Value;

fn course() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/courses/test-course")
}

fn run(args: &[&str], extra: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_golf"))
        .args(args)
        .args(extra)
        .arg("--course")
        .arg(course())
        .output()
        .unwrap()
}

fn golf(args: &[&str]) -> String {
    let output = run(args, &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("golf-cli-day-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_day_gives_the_same_round_on_every_run() {
    let first: Value = serde_json::from_str(&golf(&["day", "--seed", "11"])).unwrap();
    let second: Value = serde_json::from_str(&golf(&["day", "--seed", "11"])).unwrap();
    assert_eq!(first, second);
    assert_eq!(first["fingerprint"].as_str().unwrap().len(), 64);
    let days = golf(&["days", "--from", "11", "--seeds", "1"]);
    let short = &first["fingerprint"].as_str().unwrap()[..16];
    assert!(days.starts_with(&format!("seed 11: {short}")), "{days}");
}

#[test]
fn a_day_reads_a_cached_analysis_and_refuses_a_stale_one() {
    let dir = Scratch::new("analysis");
    let opened = Course::open(&course()).unwrap();
    let mut analysis = generate::analyze(&opened);
    let cached = dir.0.join("analysis.bin");
    fs::write(&cached, analysis.to_bytes().unwrap()).unwrap();
    let output = run(&["day", "--seed", "11", "--analysis"], &[&cached]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        golf(&["day", "--seed", "11"])
    );
    analysis.stamps.sim_version = "0.0.1".into();
    fs::write(&cached, analysis.to_bytes().unwrap()).unwrap();
    let output = run(&["day", "--seed", "11", "--analysis"], &[&cached]);
    assert!(!output.status.success());
}

#[test]
fn digests_name_each_layer() {
    let digests = golf(&["digests", "--seeds", "2"]);
    let lines: Vec<&str> = digests.lines().collect();
    assert_eq!(lines.last(), Some(&"digests: 2 rounds"), "{digests}");
    for layer in ["calendar=", "ground_under_repair=", "tees="] {
        assert!(lines[1].contains(layer), "{digests}");
    }
}

#[test]
fn a_hole_played_on_a_generated_day_replays_from_its_record() {
    let dir = Scratch::new("batch");
    let records = dir.0.join("records");
    let output = run(
        &[
            "batch",
            "--holes",
            "1",
            "--seeds",
            "1-1",
            "--day",
            "5",
            "--records",
        ],
        &[&records],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let record = records.join("hole-1-seed-1.rec");
    let output = run(&["replay"], &[&record]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .ends_with("replayed bit for bit.\n")
    );
}
