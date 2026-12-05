use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

use golf_sim::{
    base::{PromptKind, Vec2, corpus, digest::sha256_hex, fm, variant::Variant},
    course::course::Course,
    hole::Hole,
    records::hole::{Entry, StrokeEntry},
};
use serde_json::Value;

fn data() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

fn batch(args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Vec<u8> {
    let scratch = Scratch::new();
    let output = Command::new(env!("CARGO_BIN_EXE_golf"))
        .arg("batch")
        .arg("--course")
        .arg(data().join("courses/test-course"))
        .arg("--repros")
        .arg(scratch.0.join("repros"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn rows(bytes: &[u8]) -> impl Iterator<Item = Value> {
    std::str::from_utf8(bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn worker_count_preserves_json_bytes_for_exact_and_profile_swings() {
    for swing in [
        &["--exact"][..],
        &["--profile", "hcp15"][..],
        &["--profile", "player_scratch"][..],
    ] {
        let run = |jobs| {
            let mut args = vec!["--holes", "1", "--seeds", "1-200", "--jobs", jobs];
            args.extend(swing);
            batch(&args)
        };
        let serial = run("1");
        let parallel = run("8");
        assert_eq!(serial, parallel, "{swing:?}");
        let results: Vec<_> = rows(&serial).collect();
        assert_eq!(results.len(), 200);
        for (index, row) in results.into_iter().enumerate() {
            assert_eq!(row["seed"], index + 1);
            assert_eq!(row["hole"], 1);
            assert!(row["holed"].is_boolean(), "{row}");
            assert!(
                row["strokes"]
                    .as_u64()
                    .is_some_and(|n| (1..=20).contains(&n)),
                "{row}"
            );
        }
        println!(
            "{}: 200 identical JSON lines, {} bytes, SHA-256 {}",
            swing.last().unwrap(),
            serial.len(),
            sha256_hex(&serial)
        );
    }
}

#[test]
fn exact_golfer_matches_most_reference_scores() {
    let fixture = corpus::read(&data().join("records/holes/fixture.bin")).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected hole cases");
    };
    let mut expected = BTreeMap::new();
    for case in cases.items.iter().map(|case| case.as_dict().unwrap()) {
        let id = case.get("id").unwrap().as_str().unwrap();
        let output = case.get("output").unwrap().as_dict().unwrap();
        let Some(Variant::Int(strokes)) = output.get("strokes") else {
            panic!("{id}: expected a stroke count");
        };
        expected.insert(id.to_string(), strokes.value());
    }

    let mut actual = BTreeMap::new();
    for mode in ["easy", "caddie", "tour"] {
        let bytes = batch(["--exact", "--seeds", "1-5", "--mode", mode, "--jobs", "4"]);
        for row in rows(&bytes) {
            let id = format!("play/test-course/{}/{}/{mode}", row["hole"], row["seed"]);
            let strokes = row["strokes"]
                .as_i64()
                .unwrap_or_else(|| panic!("{id}: {row}"));
            assert!(actual.insert(id, strokes).is_none());
        }
    }
    assert_eq!(actual.len(), 45);
    assert!(expected.keys().eq(actual.keys()));
    let mismatches: Vec<_> = actual
        .iter()
        .filter_map(|(id, played)| {
            let reference = expected[id];
            (*played != reference).then(|| format!("{id}: batch {played}, reference {reference}"))
        })
        .collect();
    let matches = actual.len() - mismatches.len();
    let report = format!(
        "{matches}/45 exact scores matched\n{}",
        mismatches.join("\n")
    );
    println!("{report}");
    // The batch policy is the core's own golfer, which follows the reference's golfer at each
    // level but not stroke for stroke. The records check replays the reference's strokes exactly.
    // At Caddie this golfer reads a putt's roll and its whole break, where the reference's paces
    // it from his last putts and reads only its start line. With exact hands he holes his first
    // putt, so no Caddie play here takes more strokes than the reference's.
    // The batch golfer swings at its own address time, so its gust differs from the reference
    // golfer's: 1.72 s against 1.47 s on the first stroke of both plays below, with the same club
    // and aim. Since every green keeps a wedge's backspin, the ball stops near the flag more
    // often, and these two Easy plays hole out a stroke sooner. They are pinned, so any further
    // difference fails.
    let easy_or_tour: Vec<_> = mismatches
        .iter()
        .filter(|line| line.contains("/easy:") || line.contains("/tour:"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        easy_or_tour,
        [
            "play/test-course/1/5/easy: batch 3, reference 4",
            "play/test-course/2/2/easy: batch 1, reference 2",
        ],
        "{report}"
    );
    let caddie_worse = actual
        .iter()
        .filter(|(id, played)| id.ends_with("/caddie") && **played > expected[*id])
        .count();
    assert_eq!(caddie_worse, 0, "{report}");
}

#[test]
fn batch_saves_replayable_records_and_continues_past_refused_plays() {
    let records = Scratch::new();
    let mut args: Vec<&OsStr> = [
        "--holes",
        "99,1",
        "--seeds",
        "-1-0",
        "--jobs",
        "2",
        "--exact",
        "--records",
    ]
    .map(OsStr::new)
    .into();
    args.push(records.0.as_os_str());
    let bytes = batch(args);
    let results: Vec<_> = rows(&bytes).collect();
    assert_eq!(results.len(), 4);
    assert_eq!(fs::read_dir(&records.0).unwrap().count(), 2);
    let course = Course::open(&data().join("courses/test-course")).unwrap();
    let (pairs, remainder) = results.as_chunks::<2>();
    assert!(remainder.is_empty());
    for (seed, [played, failed]) in [-1, 0].into_iter().zip(pairs) {
        assert_eq!(played["seed"], seed);
        assert_eq!(played["hole"], 1);
        assert_eq!(failed["seed"], seed);
        assert_eq!(failed["hole"], 99);
        assert!(failed["error"].is_string());
        let record = fs::read(records.0.join(format!("hole-1-seed-{seed}.rec"))).unwrap();
        let hole = Hole::resume(course.clone(), &record).unwrap();
        assert_eq!(hole.record().setup.seed.0, seed);
        assert_eq!(
            hole.rules().strokes(),
            played["strokes"].as_u64().unwrap() as usize
        );
        assert_eq!(hole.prompt().kind == PromptKind::Done, played["holed"]);
        for entry in &hole.record().entries {
            if let Entry::Stroke(stroke) = entry {
                let execution = stroke.facts.played.meter().expect("a meter stroke");
                assert_eq!(execution.timing_fault, 0.0);
                assert_eq!(execution.strike_m, Some(Vec2::ZERO));
            }
        }
    }
}

/// The first stroke of each play, from records of hole 1 at seeds 1 to 40 with one profile.
fn tee_shots(profile: &str) -> Vec<StrokeEntry> {
    let records = Scratch::new();
    let mut args: Vec<&OsStr> = [
        "--holes",
        "1",
        "--seeds",
        "1-40",
        "--jobs",
        "4",
        "--profile",
    ]
    .map(OsStr::new)
    .into();
    args.extend([
        OsStr::new(profile),
        OsStr::new("--records"),
        records.0.as_os_str(),
    ]);
    batch(args);
    let course = Course::open(&data().join("courses/test-course")).unwrap();
    (1..=40)
        .map(|seed| {
            let record = fs::read(records.0.join(format!("hole-1-seed-{seed}.rec"))).unwrap();
            let hole = Hole::resume(course.clone(), &record).unwrap();
            hole.record()
                .entries
                .iter()
                .find_map(|entry| match entry {
                    Entry::Stroke(stroke) => Some((**stroke).clone()),
                    _ => None,
                })
                .unwrap()
        })
        .collect()
}

#[test]
fn a_player_aims_off_the_calibration_hands_line_by_about_two_degrees() {
    let hands = tee_shots("scratch");
    let player = tee_shots("player_scratch");
    let turns: Vec<f64> = hands
        .iter()
        .zip(&player)
        .map(|(hands, player)| {
            let (a, b) = (hands.facts.aim, player.facts.aim);
            fm::atan2(a.x * b.z - a.z * b.x, a.x * b.x + a.z * b.z).to_degrees()
        })
        .collect();
    let sd = fm::sqrt(turns.iter().map(|turn| turn * turn).sum::<f64>() / turns.len() as f64);
    println!("player_scratch tee shots turn {sd:.2} deg rms off scratch's line over 40 seeds");
    assert!(turns.iter().all(|turn| *turn != 0.0), "{turns:?}");
    assert!((1.4..2.6).contains(&sd), "{sd}");
    let name = |entry: &StrokeEntry| {
        let Some(Variant::Dict(profile)) = entry.swing.get("profile") else {
            panic!("expected a skill profile");
        };
        profile.get("name").unwrap().as_str().unwrap().to_string()
    };
    assert!(hands.iter().all(|entry| name(entry) == "scratch"));
    assert!(player.iter().all(|entry| name(entry) == "player_scratch"));
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = env::temp_dir().join(format!(
            "golf-batch-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
