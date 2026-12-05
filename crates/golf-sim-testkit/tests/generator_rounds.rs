//! The generator/rounds runner generates each recorded round again and fails a round whose
//! outcome, or a sampled day's layers, are not the reference's.

use std::{
    fs,
    path::{Path, PathBuf},
};

use golf_sim_base::{
    corpus,
    variant::{self, Dict, Variant},
};
use golf_sim_conditions::request::RoundRequest;
use golf_sim_testkit::corpus::FixtureRun;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn public() -> Variant {
    corpus::read(&workspace().join("testdata/generator/rounds/fixture.bin")).unwrap()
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

/// The first case that holds `key`, and its index.
fn first_with<'a>(fixture: &'a mut Variant, key: &str) -> (usize, &'a mut Dict) {
    cases(fixture)
        .iter_mut()
        .enumerate()
        .find_map(|(at, case)| match case {
            Variant::Dict(dict) if dict.get(key).is_some() => Some((at, dict)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no case holds {key}"))
}

fn check(fixture: &Variant, name: &str) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("golf-rounds-{}-{name}", std::process::id()));
    fs::create_dir_all(dir.join("generator/rounds")).unwrap();
    fs::create_dir_all(dir.join("generator/analysis")).unwrap();
    fs::copy(
        workspace().join("testdata/generator/analysis/fixture.bin"),
        dir.join("generator/analysis/fixture.bin"),
    )
    .unwrap();
    let path = dir.join("generator/rounds/fixture.bin");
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
fn the_public_rounds_match() {
    let mut fixture = public();
    let n = cases(&mut fixture).len();
    let report = check(&fixture, "public").unwrap();
    assert!(report.contains(&format!("checked {n} cases")), "{report}");
}

#[test]
fn a_sampled_day_whose_layer_moved_fails() {
    let mut fixture = public();
    let (at, case) = first_with(&mut fixture, "layers");
    let Some(Variant::Dict(layers)) = case.get_mut("layers") else {
        panic!("expected layers");
    };
    let Some(Variant::Dict(round)) = layers.get_mut("round") else {
        panic!("expected round layers");
    };
    let Some(Variant::Dict(calendar)) = round.get_mut("calendar") else {
        panic!("expected a calendar");
    };
    let Some(Variant::Float(sunrise)) = calendar.get_mut("sunrise_s") else {
        panic!("expected a sunrise");
    };
    *sunrise = (sunrise.value() + 1e-6).into();
    let report = check(&fixture, "layer").unwrap_err();
    assert!(
        report.contains(&format!(
            "cases[{at}].output.layers.round.calendar.sunrise_s"
        )),
        "{report}"
    );
}

#[test]
fn a_round_whose_retries_are_not_the_reference_s_fails() {
    let mut fixture = public();
    let (at, case) = first_with(&mut fixture, "retries");
    *case.get_mut("retries").unwrap() =
        Variant::Dict(Dict::new(vec![("timeline".into(), 1.into())]));
    let report = check(&fixture, "retries").unwrap_err();
    assert!(
        report.contains(&format!("cases[{at}].output.retries")),
        "{report}"
    );
}

fn day<'a>(case: &'a mut Dict, layer: &str) -> &'a mut Variant {
    let Some(Variant::Dict(layers)) = case.get_mut("layers") else {
        panic!("expected layers");
    };
    let Some(Variant::Dict(round)) = layers.get_mut("round") else {
        panic!("expected round layers");
    };
    round.get_mut(layer).unwrap()
}

#[test]
fn a_sampled_day_whose_pin_moved_by_one_step_fails() {
    let mut fixture = public();
    let (at, case) = first_with(&mut fixture, "layers");
    let Variant::Array(pins) = day(case, "pins") else {
        panic!("expected pins");
    };
    let Variant::Dict(pin) = &mut pins.items[0] else {
        panic!("expected a pin");
    };
    let Some(Variant::Vector3(position)) = pin.get_mut("position") else {
        panic!("expected a pin position");
    };
    // One single-precision step: the vector is stored in single precision.
    position.values[0] = f64::from((position.values[0] as f32).next_up());
    let report = check(&fixture, "pin").unwrap_err();
    assert!(
        report.contains(&format!("cases[{at}].output.layers.round.pins[0].position")),
        "{report}"
    );
}

#[test]
fn a_sampled_day_with_another_marked_area_fails() {
    let mut fixture = public();
    let (at, case) = first_with(&mut fixture, "layers");
    let Some(Variant::Dict(layers)) = case.get_mut("layers") else {
        panic!("expected layers");
    };
    let Some(Variant::Array(hours)) = layers.get_mut("hours") else {
        panic!("expected hours");
    };
    let Variant::Dict(hour) = &mut hours.items[0] else {
        panic!("expected an hour");
    };
    let Some(Variant::Array(areas)) = hour.get_mut("ground_under_repair") else {
        panic!("expected marked areas");
    };
    areas.items.push(Variant::Dict(Dict::new(vec![
        ("hole".into(), 1.into()),
        ("reason".into(), "wet hollow".into()),
    ])));
    let report = check(&fixture, "area").unwrap_err();
    assert!(
        report.contains(&format!(
            "cases[{at}].output.layers.hours[0].ground_under_repair"
        )),
        "{report}"
    );
}

#[test]
fn a_request_that_gives_no_round_is_held_to_its_error_and_log() {
    let mut fixture = public();
    let template = cases(&mut fixture)[0].clone();
    let Variant::Dict(template) = template else {
        panic!("expected a case");
    };
    let mut request = RoundRequest::on_date(1, 2026, 2, 30, -1.0);
    request.fingerprint.clear();
    let refused = |error: &str| {
        Variant::Dict(Dict::new(vec![
            ("id".into(), "round/test-course/refused".into()),
            ("course".into(), template.get("course").unwrap().clone()),
            ("request".into(), request.to_variant()),
            ("error".into(), error.into()),
            ("log".into(), Variant::PackedStringArray(Vec::new())),
        ]))
    };
    *cases(&mut fixture) = vec![refused("2026-02-30 is not a date")];
    check(&fixture, "refused").unwrap();
    *cases(&mut fixture) = vec![refused("2026-02-31 is not a date")];
    let report = check(&fixture, "refused-other").unwrap_err();
    assert!(report.contains("cases[0].output.error"), "{report}");
}

#[test]
fn a_public_wet_hollow_day_whose_centre_moved_fails() {
    let mut fixture = public();
    let (at, hour, area) = cases(&mut fixture)
        .iter()
        .enumerate()
        .find_map(|(at, case)| {
            let Variant::Dict(case) = case else {
                return None;
            };
            let Some(Variant::Dict(layers)) = case.get("layers") else {
                return None;
            };
            let Some(Variant::Array(hours)) = layers.get("hours") else {
                return None;
            };
            hours.items.iter().enumerate().find_map(|(hour, layers)| {
                let Variant::Dict(layers) = layers else {
                    return None;
                };
                let Some(Variant::Array(areas)) = layers.get("ground_under_repair") else {
                    return None;
                };
                areas
                    .items
                    .iter()
                    .position(|area| {
                        matches!(area, Variant::Dict(area)
                            if area.get("reason").and_then(Variant::as_str) == Some("wet hollow"))
                    })
                    .map(|area| (at, hour, area))
            })
        })
        .expect("a public day marks a wet hollow");
    check(&fixture, "hollow").unwrap();
    let Variant::Dict(case) = &mut cases(&mut fixture)[at] else {
        unreachable!()
    };
    let Some(Variant::Dict(layers)) = case.get_mut("layers") else {
        unreachable!()
    };
    let Some(Variant::Array(hours)) = layers.get_mut("hours") else {
        unreachable!()
    };
    let Variant::Dict(layers) = &mut hours.items[hour] else {
        unreachable!()
    };
    let Some(Variant::Array(areas)) = layers.get_mut("ground_under_repair") else {
        unreachable!()
    };
    let Variant::Dict(area) = &mut areas.items[area] else {
        unreachable!()
    };
    let Some(Variant::Vector2(centre)) = area.get_mut("centre") else {
        panic!("expected a centre");
    };
    centre.values[0] += 0.01;
    let report = check(&fixture, "hollow-moved").unwrap_err();
    assert!(
        report.contains(&format!(
            "cases[{at}].output.layers.hours[{hour}].ground_under_repair"
        )),
        "{report}"
    );
}
