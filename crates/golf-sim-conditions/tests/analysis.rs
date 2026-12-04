use golf_sim_base::{
    Real, Vec3, corpus, local_data,
    variant::{self, Components, Variant},
};
use golf_sim_conditions::analysis::value::{CourseAnalysis, Refusal, Stamps};

/// The bound on a wind share, in single-precision steps of the largest operand: the reference
/// samples at single-precision positions with single-precision rasters.
const WIND_F32_STEPS: Real = 8.0;
/// One single-precision step, 2^-23.
const F32_STEP: Real = 1.0 / 8_388_608.0;

struct Exported {
    id: String,
    stamps: Stamps,
    bytes: Vec<u8>,
    most_wind_share: Real,
    wind_shares: Vec<(Vec3, Real, Real)>,
}

fn text(value: &Variant) -> String {
    value.as_str().unwrap().to_string()
}

fn real(value: &Variant) -> Real {
    let Variant::Float(value) = value else {
        panic!("expected a float, got {value:?}");
    };
    value.value()
}

/// The analysis cases of days/exported, with a consumer's real-course cases in local mode.
fn exported() -> Vec<Exported> {
    let path = local_data::workspace_testdata().join("days/exported/fixture.bin");
    let local = local_data::resolve().unwrap();
    let fixture = corpus::read_with_local(&path, local.as_deref()).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected cases");
    };
    let out: Vec<_> = cases
        .items
        .iter()
        .map(|case| case.as_dict().unwrap())
        .filter(|case| text(case.get("id").unwrap()).starts_with("analysis/"))
        .map(|case| {
            let stamps = case.get("stamps").unwrap().as_dict().unwrap();
            let Some(Variant::PackedByteArray(bytes)) = case.get("bytes") else {
                panic!("expected the analysis bytes");
            };
            let Some(Variant::Array(samples)) = case.get("wind_shares") else {
                panic!("expected wind shares");
            };
            let wind_shares = samples
                .items
                .iter()
                .map(|sample| {
                    let sample = sample.as_dict().unwrap();
                    let Some(Variant::Vector3(Components {
                        values: [x, y, z], ..
                    })) = sample.get("position")
                    else {
                        panic!("expected a position");
                    };
                    (
                        Vec3::new(*x, *y, *z),
                        real(sample.get("from_rad").unwrap()),
                        real(sample.get("share").unwrap()),
                    )
                })
                .collect();
            Exported {
                id: text(case.get("id").unwrap()),
                stamps: Stamps {
                    course_revision: text(stamps.get("course_revision").unwrap()),
                    version: text(stamps.get("version").unwrap()),
                    sim_version: text(stamps.get("sim_version").unwrap()),
                },
                bytes: bytes.clone(),
                most_wind_share: real(case.get("most_wind_share").unwrap()),
                wind_shares,
            }
        })
        .collect();
    assert!(!out.is_empty(), "days/exported holds no analysis");
    out
}

#[test]
fn every_exported_analysis_decodes_and_encodes_to_the_same_bytes() {
    for case in exported() {
        let analysis = CourseAnalysis::from_bytes(&case.bytes, &case.stamps)
            .unwrap_or_else(|refusal| panic!("{}: {refusal}", case.id));
        assert_eq!(analysis.stamps, case.stamps, "{}", case.id);
        assert!(
            analysis.to_bytes().unwrap() == case.bytes,
            "{}: the analysis encodes to other bytes",
            case.id
        );
    }
}

#[test]
fn a_stale_stamp_is_refused() {
    let case = exported().remove(0);
    let stale = |change: fn(&mut Stamps)| {
        let mut expected = case.stamps.clone();
        change(&mut expected);
        CourseAnalysis::from_bytes(&case.bytes, &expected).unwrap_err()
    };
    assert!(matches!(
        stale(|stamps| stamps.version = "9.9.9".into()),
        Refusal::Version { recorded, expected } if recorded == case.stamps.version && expected == "9.9.9"
    ));
    assert!(matches!(
        stale(|stamps| stamps.sim_version = "9.9.9".into()),
        Refusal::PhysicsVersion { expected, .. } if expected == "9.9.9"
    ));
    assert!(matches!(
        stale(|stamps| stamps.course_revision = "another".into()),
        Refusal::CourseRevision { expected, .. } if expected == "another"
    ));

    // Bytes stamped by another build are refused by a reader that expects this one's stamps.
    let mut data = variant::decode(&case.bytes).unwrap();
    let Variant::Dict(dict) = &mut data else {
        panic!("expected a dictionary");
    };
    *dict.get_mut("sim_version").unwrap() = "0.0.1".into();
    let restamped = variant::encode(&data).unwrap();
    assert!(matches!(
        CourseAnalysis::from_bytes(&restamped, &case.stamps).unwrap_err(),
        Refusal::PhysicsVersion { recorded, .. } if recorded == "0.0.1"
    ));
}

#[test]
fn a_tile_without_a_raster_for_each_direction_is_refused() {
    let case = exported().remove(0);
    let mut data = variant::decode(&case.bytes).unwrap();
    let Variant::Dict(dict) = &mut data else {
        panic!("expected a dictionary");
    };
    let Some(Variant::Array(areas)) = dict.get_mut("areas") else {
        panic!("expected areas");
    };
    let Variant::Dict(area) = &mut areas.items[0] else {
        panic!("expected an area");
    };
    let tile = match area.get("tile") {
        Some(Variant::Int(tile)) => tile.value(),
        other => panic!("expected a tile, got {other:?}"),
    };
    let Some(Variant::Array(open)) = area.get_mut("open") else {
        panic!("expected open rasters");
    };
    open.items.pop();
    let damaged = variant::encode(&data).unwrap();
    assert_eq!(
        CourseAnalysis::from_bytes(&damaged, &case.stamps).unwrap_err(),
        Refusal::DamagedTile(tile)
    );
}

#[test]
fn wind_shares_match_the_reference() {
    for case in exported() {
        let analysis = CourseAnalysis::from_bytes(&case.bytes, &case.stamps).unwrap();
        assert_eq!(
            analysis.most_wind_share(),
            case.most_wind_share,
            "{}",
            case.id
        );
        assert!(!case.wind_shares.is_empty(), "{}: no wind samples", case.id);
        let mut worst: (Real, usize) = (0.0, 0);
        for (i, &(position, from_rad, expected)) in case.wind_shares.iter().enumerate() {
            let share = analysis.wind_share(position, from_rad);
            let scale = [
                1.0,
                position.x.abs(),
                position.y.abs(),
                position.z.abs(),
                expected.abs(),
            ]
            .into_iter()
            .fold(1.0, Real::max);
            let bound = WIND_F32_STEPS * F32_STEP * scale;
            assert!(
                (share - expected).abs() <= bound,
                "{} sample {i}: share {share}, the reference's {expected}, bound {bound}",
                case.id
            );
            if (share - expected).abs() > worst.0 {
                worst = ((share - expected).abs(), i);
            }
        }
        println!(
            "{}: worst wind share difference {} at sample {}",
            case.id, worst.0, worst.1
        );
    }
}

#[test]
fn an_analysis_without_materials_is_refused() {
    let case = exported().remove(0);
    let mut data = variant::decode(&case.bytes).unwrap();
    let Variant::Dict(dict) = &mut data else {
        panic!("expected a dictionary");
    };
    *dict.get_mut("material_count").unwrap() = 0_i64.into();
    let refusal =
        CourseAnalysis::from_bytes(&variant::encode(&data).unwrap(), &case.stamps).unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("expected at least one material"),
        "{refusal}"
    );
}
