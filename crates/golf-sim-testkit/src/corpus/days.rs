//! `days/exported`: days the reference generated, with the course analysis they were made on.
//!
//! An analysis case is decoded and encoded again, and its wind shares and most wind share are
//! worked out again from the decoded value. A day case is held to its own hashes: its layers
//! encode to the fingerprint it names, and its request, identity and fingerprint to the digest
//! it names. A refused request is compared as it is stored.

use golf_sim_base::{
    Real, Vec3, digest,
    variant::{Array, Components, Dict, Variant},
};
use golf_sim_conditions::analysis::value::{CourseAnalysis, Stamps};

use super::{
    Result,
    console::{dict, object},
    projection::{Pair, Projected, compared, rows},
};

pub(super) fn exported(header: &Dict) -> Result<Vec<Projected>> {
    Ok(rows(header)
        .map(|case| run_case(case).map(compared))
        .collect())
}

fn text<'a>(case: &'a Dict, key: &str) -> Result<&'a str> {
    case.get(key)
        .and_then(Variant::as_str)
        .ok_or_else(|| format!("{key}: expected a string").into())
}

fn float(value: Option<&Variant>, path: &str) -> Result<Real> {
    match value {
        Some(Variant::Float(value)) => Ok(value.value()),
        _ => Err(format!("{path}: expected a float").into()),
    }
}

fn run_case(case: &Dict) -> Result<Pair> {
    if case.get("bytes").is_some() {
        analysis(case)
    } else if case.get("error").is_some() {
        let expected = object([("error", case.get("error").cloned().unwrap_or(Variant::Nil))]);
        Ok((expected.clone(), expected))
    } else {
        day(case)
    }
}

fn analysis(case: &Dict) -> Result<Pair> {
    let Some(Variant::PackedByteArray(bytes)) = case.get("bytes") else {
        return Err("bytes: expected the analysis bytes".into());
    };
    let course = dict(case, "course")?;
    let stamps = dict(case, "stamps")?;
    let expected_stamps = Stamps {
        course_revision: text(course, "revision")?.into(),
        version: text(stamps, "version")?.into(),
        sim_version: text(stamps, "sim_version")?.into(),
    };
    let value = CourseAnalysis::from_bytes(bytes, &expected_stamps).map_err(|r| r.to_string())?;
    let Some(Variant::Array(samples)) = case.get("wind_shares") else {
        return Err("wind_shares: expected an array".into());
    };
    let mut expected_shares = Vec::new();
    let mut shares = Vec::new();
    for (i, sample) in samples.items.iter().enumerate() {
        let sample = sample
            .as_dict()
            .ok_or_else(|| format!("wind_shares[{i}]: expected a dictionary"))?;
        let Some(Variant::Vector3(Components {
            values: [x, y, z], ..
        })) = sample.get("position")
        else {
            return Err(format!("wind_shares[{i}].position: expected a Vector3").into());
        };
        let from_rad = float(sample.get("from_rad"), "from_rad")?;
        expected_shares.push(Variant::from(float(sample.get("share"), "share")?));
        shares.push(Variant::from(
            value.wind_share(Vec3::new(*x, *y, *z), from_rad),
        ));
    }
    let output = |bytes: Vec<u8>, most: Real, shares: Vec<Variant>| {
        object([
            ("bytes", Variant::PackedByteArray(bytes)),
            ("most_wind_share", most.into()),
            ("wind_shares", Variant::Array(Array::new(shares))),
        ])
    };
    Ok((
        output(
            bytes.clone(),
            float(case.get("most_wind_share"), "most_wind_share")?,
            expected_shares,
        ),
        output(value.to_bytes()?, value.most_wind_share(), shares),
    ))
}

fn day(case: &Dict) -> Result<Pair> {
    let layers = case.get("layers").ok_or("layers: missing")?;
    let identity = dict(case, "identity")?;
    let Some(Variant::Dict(request)) = case.get("request") else {
        return Err("request: expected a dictionary".into());
    };
    let asks = Dict::new(
        request
            .entries()
            .iter()
            .filter(|(key, _)| key.as_str() != Some("fingerprint"))
            .cloned()
            .collect(),
    );
    let fingerprint = digest::digest(layers)?;
    let field = |key: &str| identity.get(key).cloned().unwrap_or(Variant::Nil);
    let digest = digest::digest(&object([
        ("request", Variant::Dict(asks)),
        ("generator_version", field("generator_version")),
        ("course_revision", field("course_revision")),
        ("analysis_version", field("analysis_version")),
        ("sim_version", field("sim_version")),
        ("fingerprint", fingerprint.as_str().into()),
    ]))?;
    let stored = |key: &str| case.get(key).cloned().unwrap_or(Variant::Nil);
    Ok((
        object([
            ("fingerprint", stored("fingerprint")),
            ("digest", stored("digest")),
        ]),
        object([
            ("fingerprint", fingerprint.as_str().into()),
            ("digest", digest.as_str().into()),
        ]),
    ))
}
