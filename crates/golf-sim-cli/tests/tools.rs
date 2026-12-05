use std::{
    env, fs,
    path::PathBuf,
    process::{Command, Output},
};

use serde_json::Value;

fn data() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

fn golf(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_golf"))
        .args(args)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn reach_fails_when_a_cup_does_not_hold_a_ball() {
    let coast = data().join("courses/test-coast");
    let output = golf(&[
        "reach",
        "--bundle",
        coast.to_str().unwrap(),
        "--green-speed",
        "4.6",
    ]);
    assert!(
        !output.status.success(),
        "a cup on the steep green does not hold at 4.6 m"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("cups do not hold a ball"));
    let printed: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let unheld: i64 = printed["holes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hole| hole["cups_not_held"].as_i64().unwrap())
        .sum();
    assert!(
        unheld > 0,
        "the printed holes name the cups that do not hold"
    );

    let course = data().join("courses/test-course");
    let output = golf(&[
        "reach",
        "--bundle",
        course.to_str().unwrap(),
        "--holes",
        "2",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(
        printed["holes"].as_array().unwrap().len(),
        1,
        "--holes keeps the named hole"
    );
    assert_eq!(printed["hitters"]["middle"], 105.0);
}

#[test]
fn probe_rolls_a_putt_and_names_a_club_with_no_stand_in() {
    let cases = env::temp_dir().join(format!("golf-probe-cases-{}.json", std::process::id()));
    fs::write(
        &cases,
        r#"{"cases": [{"id": "putt", "roll_pace_m": 3.0, "green_speed_m": 3.0, "surface": "green"},
            {"id": "bag", "clubs": ["putter", "7iron"], "target_yd": 150}]}"#,
    )
    .unwrap();
    let output = golf(&["probe", "--cases", cases.to_str().unwrap()]);
    fs::remove_file(&cases).unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed: Value = serde_json::from_str(&stdout(&output)).unwrap();
    let putt = &printed["cases"][0];
    assert_eq!(
        putt["stops"], true,
        "a putt at its own pace on a level green stops"
    );
    let roll = putt["roll_m"].as_f64().unwrap();
    assert!(
        (roll - 3.0).abs() < 0.5,
        "it rolls about the pace's distance: {roll}"
    );
    let bag = &printed["cases"][1];
    assert_eq!(bag["shots"][0]["error"], "no stand-in delivery");
    assert!(bag["shots"][1]["carry_yd"].as_f64().unwrap() > 100.0);
    assert!(bag["margin_yd"].is_number(), "a target gives a margin");
}

#[test]
fn the_range_tables_print_a_row_for_each_club_height_and_sole() {
    let bag = golf(&["bag"]);
    assert!(bag.status.success());
    assert_eq!(
        stdout(&bag).lines().count(),
        2 + 13,
        "a header, the columns, and a row a club"
    );

    let fat = golf(&["fat-table", "--lie", "Bunker", "--attack", "-6"]);
    assert!(
        fat.status.success(),
        "{}",
        String::from_utf8_lossy(&fat.stderr)
    );
    assert_eq!(
        stdout(&fat).lines().count(),
        2 + 21,
        "a header, the columns, and a row a sole height"
    );

    let tee = golf(&["tee-table", "--clubs", "driver,3wood"]);
    assert!(tee.status.success());
    assert_eq!(
        stdout(&tee).lines().count(),
        2 * (1 + 23),
        "each club's columns and a row a tee height"
    );

    let unknown = golf(&["lie-table", "--clubs", "spoon"]);
    assert!(!unknown.status.success(), "an unknown club is refused");
}

#[test]
fn sweep_swing_writes_a_csv_row_a_stroke_and_refuses_the_putter() {
    let csv = env::temp_dir().join(format!("golf-sweep-{}.csv", std::process::id()));
    let output = golf(&[
        "sweep-swing",
        "--club",
        "7iron",
        "--variant",
        "b",
        "--seeds",
        "1",
        "--csv",
        csv.to_str().unwrap(),
    ]);
    let written = fs::read_to_string(&csv).unwrap();
    fs::remove_file(&csv).unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = stdout(&output);
    let cells = text
        .lines()
        .filter(|line| {
            line.starts_with("| ") && !line.starts_with("| Cell") && !line.starts_with("| --")
        })
        .count();
    let strokes = written.lines().count() - 1;
    assert!(
        strokes > cells,
        "the CSV holds the grids' strokes as well as the tables' rows"
    );
    assert!(
        written
            .lines()
            .nth(1)
            .unwrap()
            .starts_with("stock,perfect,1,"),
        "the perfect swing's cell comes first"
    );
    assert!(text.contains("## Cliffs"));

    let putter = golf(&["sweep-swing", "--club", "putter"]);
    assert!(
        !putter.status.success(),
        "the putter has no full swing to sweep"
    );
    let no_seeds = golf(&["lie-table", "--seeds", "0"]);
    assert!(!no_seeds.status.success(), "a lie table needs a seed");
}

#[test]
fn play_course_plays_out_every_hole_of_the_test_course() {
    let course = data().join("courses/test-course");
    let output = golf(&["play-course", "--course", course.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<String> = stdout(&output).lines().map(str::to_owned).collect();
    assert_eq!(lines.len(), 3, "a line a hole: {lines:?}");
    for (number, line) in (1..).zip(&lines) {
        assert!(
            line.starts_with(&format!("hole {number}: "))
                && line.ends_with(" strokes, 0 unplayable"),
            "{line}"
        );
    }
}

#[test]
fn strategy_reports_its_verdict_and_fails_below_the_thresholds() {
    let course = data().join("courses/test-course");
    let course = course.to_str().unwrap();
    let ok = golf(&[
        "strategy",
        "--course",
        course,
        "--hole",
        "1",
        "--seeds",
        "2",
        "--min-changed",
        "0.0",
        "--min-run-spread-yd",
        "0.0",
    ]);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let text = stdout(&ok);
    assert!(text.starts_with("standard setup, constant conditions: "));
    assert!(text.contains("seeds    2 asked, 2 gave a round, 0 gave none"));
    assert!(text.ends_with("strategy: ok\n"));

    let failed = golf(&[
        "strategy",
        "--course",
        course,
        "--hole",
        "1",
        "--seeds",
        "2",
        "--min-changed",
        "1.01",
    ]);
    assert!(
        !failed.status.success(),
        "no run changes more than every seed"
    );
    assert!(stdout(&failed).ends_with("strategy: FAILED\n"));

    let no_tee = golf(&["strategy", "--course", course, "--tee", "championship"]);
    assert!(
        String::from_utf8_lossy(&no_tee.stderr)
            .contains("strategy: FAILED, the course has no hole 9 with a championship tee")
    );
}
