//! The generator/terrain runner works out each tile's terrain analysis again from its recorded
//! grids and fails a raster, a flow direction or a low spot that is not the reference's.

use std::{
    fs,
    path::{Path, PathBuf},
};

use golf_sim_base::{
    corpus,
    variant::{self, Dict, Variant},
};
use golf_sim_testkit::corpus::FixtureRun;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn public() -> Variant {
    corpus::read(&workspace().join("testdata/generator/terrain/fixture.bin")).unwrap()
}

fn cases(fixture: &mut Variant) -> &mut Vec<Variant> {
    let Variant::Dict(header) = fixture else {
        panic!("expected a fixture header");
    };
    let Some(Variant::Array(cases)) = header.get_mut("cases") else {
        panic!("expected cases");
    };
    &mut cases.items
}

fn case<'a>(fixture: &'a mut Variant, id: &str) -> &'a mut Dict {
    cases(fixture)
        .iter_mut()
        .find_map(|case| match case {
            Variant::Dict(dict) if dict.get("id").and_then(Variant::as_str) == Some(id) => {
                Some(dict)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no case {id}"))
}

fn check(fixture: &Variant, name: &str) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("golf-terrain-{}-{name}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("fixture.bin");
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

#[test]
fn the_public_tiles_match_exactly() {
    let mut fixture = public();
    let n = cases(&mut fixture).len();
    let report = check(&fixture, "public").unwrap();
    assert!(report.contains(&format!("checked {n} cases")), "{report}");
}

fn flow_of(fixture: &mut Variant) -> &mut Dict {
    let tile = case(fixture, "terrain/test-course/0");
    let Some(Variant::Dict(flow)) = tile.get_mut("flow") else {
        panic!("expected flow");
    };
    flow
}

#[test]
fn a_flow_direction_that_is_not_the_reference_s_fails() {
    let mut fixture = public();
    let Some(Variant::Dict(recorded)) = flow_of(&mut fixture).get_mut("flow") else {
        panic!("expected the recorded flow");
    };
    let Some(Variant::PackedInt32Array(receiver)) = recorded.get_mut("receiver") else {
        panic!("expected receivers");
    };
    let inner = receiver.iter().position(|to| *to >= 0).unwrap();
    receiver[inner] += 1;
    let report = check(&fixture, "receiver").unwrap_err();
    assert!(
        report.contains(&format!("output.receiver[{inner}]")),
        "{report}"
    );
}

#[test]
fn a_wind_share_that_is_not_the_reference_s_fails() {
    let mut fixture = public();
    let tile = case(&mut fixture, "terrain/test-course/0");
    let Some(Variant::Dict(exposure)) = tile.get_mut("exposure") else {
        panic!("expected exposure");
    };
    let Some(Variant::Array(open)) = exposure.get_mut("open") else {
        panic!("expected open layers");
    };
    let Variant::Dict(layer) = &mut open.items[5] else {
        panic!("expected a raster");
    };
    let Some(Variant::PackedFloat32Array(values)) = layer.get_mut("values") else {
        panic!("expected values");
    };
    values[3] = (values[3] * 0.999).max(0.31);
    let report = check(&fixture, "open").unwrap_err();
    assert!(report.contains("output.open[5].values[3]"), "{report}");
}
