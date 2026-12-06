//! Plays hole 1 of the test course in a headless Godot through the binding. It needs a Godot
//! 4.7 binary, so it is ignored by default: `GODOT=<path> cargo test -p golf-sim-godot -- --ignored`.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const PROJECT: &str = "config_version=5\n\n[application]\n\nconfig/name=\"golf-sim-godot test\"\n";

/// The library, built offline in this test's own profile beside it, under the platform's name
/// for it. A test build makes only the rlib, so the test builds the cdylib itself. The profile
/// is the name of the folder the test runs from: `debug` is cargo's `dev`.
fn library() -> PathBuf {
    let deps = env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let folder = deps.parent().unwrap();
    let profile = match folder.file_name().unwrap().to_str().unwrap() {
        "debug" => "dev",
        name => name,
    };
    let status = Command::new(env!("CARGO"))
        .args([
            "build",
            "--offline",
            "-p",
            "golf-sim-godot",
            "--profile",
            profile,
        ])
        .status()
        .unwrap();
    assert!(status.success(), "the library builds");
    let name = format!(
        "{}golf_sim_godot{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    );
    let built = deps.parent().unwrap().join(&name);
    assert!(built.is_file(), "no library at {}", built.display());
    built
}

fn godot(project: &Path, args: &[&str]) -> (bool, String) {
    let binary = env::var("GODOT").expect("set GODOT to a Godot 4.7 binary");
    let output = Command::new(binary)
        .args(["--headless", "--no-header", "--path"])
        .arg(project)
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    (output.status.success(), text)
}

#[test]
#[ignore = "needs GODOT, a Godot 4.7 binary"]
fn a_headless_godot_plays_hole_one_to_the_cup() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let course = manifest
        .join("../../testdata/courses/test-course")
        .canonicalize()
        .unwrap();
    let project = env::temp_dir().join(format!("golf-sim-godot-{}", std::process::id()));
    fs::create_dir_all(project.join("bin")).unwrap();
    let library = library();
    let file = library.file_name().unwrap().to_str().unwrap().to_owned();
    fs::copy(&library, project.join("bin").join(&file)).unwrap();
    fs::write(project.join("project.godot"), PROJECT).unwrap();
    let platform = match env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    };
    fs::write(
        project.join("golf_sim.gdextension"),
        format!(
            "[configuration]\nentry_symbol = \"gdext_rust_init\"\ncompatibility_minimum = 4.7\n\n\
             [libraries]\n{platform}.debug = \"res://bin/{file}\"\n{platform}.release = \"res://bin/{file}\"\n"
        ),
    )
    .unwrap();
    fs::copy(manifest.join("tests/play.gd"), project.join("play.gd")).unwrap();

    let (_, import) = godot(&project, &["--import"]);
    let (ok, output) = godot(
        &project,
        &["-s", "res://play.gd", "--", course.to_str().unwrap()],
    );
    let _ = fs::remove_dir_all(&project);
    assert!(ok, "the play failed:\n{import}\n{output}");
    let line = output
        .lines()
        .find_map(|line| line.strip_prefix("result "))
        .unwrap_or_else(|| panic!("no result line:\n{output}"));
    let result: serde_json::Value = serde_json::from_str(line).unwrap();
    println!("{result:#}");
    let number = |key: &str| result[key].as_f64().unwrap();
    assert_eq!(
        result["strokes"], result["bare_strokes"],
        "the traces change no stroke"
    );
    assert!(
        number("strokes") > 2.0,
        "the hole takes more strokes than it keeps traces"
    );
    assert_eq!(
        number("traces"),
        2.0,
        "traces(3) gives the two strokes the hole keeps"
    );
    assert_eq!(
        number("bare_traces"),
        0.0,
        "a hole that keeps none has none"
    );
    assert!(number("trace_phases") > 0.0, "a trace holds its phases");
    assert_eq!(
        result["impact_logged"], true,
        "log_tail(20) holds the impacts"
    );
    assert!(number("view_usec") < 1000.0, "view() costs under 1 ms");
    let doubles = &result["doubles"];
    assert_eq!(
        doubles["narrows"], true,
        "the playback's doubles narrow to its points"
    );
    assert_eq!(doubles["finer"], true, "and carry more than a float");
    // JSON.stringify prints 15 significant digits.
    let interval = doubles["interval"].as_f64().unwrap();
    assert!(
        (interval - 1.0 / 60.0).abs() < 1e-14,
        "samples 1/60 s apart"
    );
    let exact = &result["exact"];
    assert_eq!(
        exact["kinds"],
        serde_json::json!([1, 0]),
        "an exact stroke impacts and starts its watch"
    );
    assert_eq!(exact["strokes"].as_f64(), Some(1.0), "it is one stroke");
    assert!(
        exact["samples"].as_f64().unwrap() > 0.0,
        "it has a playback"
    );
    assert!(
        exact["again"]
            .as_str()
            .unwrap()
            .contains("from the address"),
        "a second one is refused during the watch"
    );
    assert!(
        exact["unknown"].as_str().unwrap().contains("unknown club"),
        "an unknown club is refused"
    );
    assert_eq!(exact["replays"], true, "its record replays");
    assert_eq!(
        result["swing_setup"].as_str(),
        Some(
            r#"{"calibrations":{},"forgiveness":"Club","format":"swing-setup/1","guide":false,"pointer":"Mouse","style":"rolled_chord"}"#
        ),
        "a hole opened with the host's swing setup keeps it in its record, with no calibrations"
    );
    let scheme = &result["scheme"];
    assert_eq!(
        scheme["kinds"],
        serde_json::json!([1, 0]),
        "a scheme stroke from a recorded tape impacts and starts its watch"
    );
    assert_eq!(scheme["strokes"].as_f64(), Some(1.0), "it is one stroke");
    assert!(
        scheme["refused"]
            .as_str()
            .unwrap()
            .contains("unplayable tape"),
        "a dictionary that is not a tape is refused"
    );
    assert_eq!(scheme["replays"], true, "its record replays");
    assert_eq!(
        scheme["partial_slower"], true,
        "a tape planned at a partial swing length plays that length"
    );
    assert!(number("record_bytes") > 0.0, "the record holds the strokes");
    assert_eq!(
        number("resumed_strokes"),
        1.0,
        "a resume before swing 2 has played one"
    );
    assert_eq!(
        number("refused_kind"),
        11.0,
        "an unreadable command is refused"
    );
    assert!(
        result["refused_text"]
            .as_str()
            .unwrap()
            .contains("unknown command kind"),
        "the refusal says why"
    );
    assert!(
        number("result_samples") > 1.0,
        "the last result holds the flight"
    );
    assert_eq!(result["observed"], true, "the hole is observed");
    assert!(
        !result["commit"].as_str().unwrap().is_empty(),
        "versions() names the commit"
    );
    assert!(number("round_columns") > 0.0, "a round opens on its card");
    assert!(
        number("range_stations") > 0.0,
        "the range lays out its stations"
    );
    assert_eq!(number("hud_mode"), 0.0, "Easy reads back as info_level 0");
    assert!(
        number("payload_bytes") > 0.0,
        "the course hands over its payload"
    );
    assert_eq!(number("zone_at_pin"), 0.0, "the pin is in play");
}
