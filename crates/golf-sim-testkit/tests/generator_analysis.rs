//! The generator/analysis runner builds each course's analysis again and rolls each recorded
//! holding probe, so a public probe whose cup cannot hold at the fastest speed checks the bisection.

use std::{fs, path::PathBuf};

use golf_sim_base::{
    corpus,
    variant::{self, Float, Variant},
};
use golf_sim_conditions::analysis::greens::SPEED_MAX_M;
use golf_sim_testkit::corpus::FixtureRun;

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn check(fixture: &Variant, name: &str) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("golf-analysis-{}-{name}", std::process::id()));
    fs::create_dir_all(dir.join("generator/analysis")).unwrap();
    let path = dir.join("generator/analysis/fixture.bin");
    let payload = variant::encode(fixture).unwrap();
    let mut bytes = b"GSCORP01".to_vec();
    bytes.extend(u32::try_from(payload.len()).unwrap().to_le_bytes());
    bytes.extend(payload);
    fs::write(&path, bytes).unwrap();
    let run = FixtureRun::read(&path, None, &[workspace().join("testdata/courses")]).unwrap();
    let report = run.check();
    fs::remove_dir_all(&dir).unwrap();
    report
        .map(|report| report.to_string())
        .map_err(|error| error.to_string())
}

/// The recorded speed of each probe, by case and probe index.
fn probes(fixture: &mut Variant) -> Vec<(usize, usize, &mut Float)> {
    let Variant::Dict(header) = fixture else {
        panic!("expected a fixture header");
    };
    let Some(Variant::Array(cases)) = header.get_mut("cases") else {
        panic!("expected cases");
    };
    let mut out = Vec::new();
    for (at, case) in cases.items.iter_mut().enumerate() {
        let Variant::Dict(case) = case else {
            continue;
        };
        let Some(Variant::Array(holding)) = case.get_mut("holding") else {
            continue;
        };
        for (index, probe) in holding.items.iter_mut().enumerate() {
            let Variant::Dict(probe) = probe else {
                continue;
            };
            if let Some(Variant::Float(speed)) = probe.get_mut("holding_speed_m") {
                out.push((at, index, speed));
            }
        }
    }
    out
}

#[test]
fn a_public_holding_probe_reaches_the_bisection_and_its_speed_is_held() {
    let mut fixture =
        corpus::read(&workspace().join("testdata/generator/analysis/fixture.bin")).unwrap();
    check(&fixture, "public").unwrap();
    let (at, index, speed) = probes(&mut fixture)
        .into_iter()
        .find(|(_, _, speed)| speed.value() > 0.0 && speed.value() < SPEED_MAX_M)
        .expect("a public probe holds only below the fastest speed searched");
    *speed = (speed.value() + 0.01).into();
    let report = check(&fixture, "moved").unwrap_err();
    assert!(
        report.contains(&format!("cases[{at}]")) && report.contains(&format!("holding[{index}]")),
        "{report}"
    );
}
