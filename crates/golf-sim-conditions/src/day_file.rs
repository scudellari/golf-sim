//! Exported days: rounds the reference generated, read as plans, until golf-sim generates its
//! own. A file holds cases of two kinds, each naming its course: a course's analysis, and a day
//! made on that analysis. A day is the plan of a request, or the request and the error it gave.
//!
//! A day is read only if its layers give the fingerprint it names and its identity gives the
//! digest it names, so a plan read from a file is the round the reference generated. A caller
//! that plays a day checks the course it opens and the analysis against the day, with
//! `RoundPlan::check_course` and `RoundPlan::check_analysis`.

use golf_sim_base::{
    Error,
    variant::{Dict, Variant},
};

use crate::{
    analysis::value::{CourseAnalysis, Stamps},
    layers::{Field, Names, dict_at, dict_of, read_key},
    plan::{Identity, RoundPlan},
    request::RoundRequest,
};

/// The course a case is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CourseId {
    pub id: String,
    pub revision: String,
}

#[derive(Clone, Debug)]
pub enum Exported {
    Analysis(Box<CourseAnalysis>),
    Day(Box<RoundPlan>),
    /// A request that gave no round, with the reference's reason.
    Refused {
        request: RoundRequest,
        error: String,
    },
}

#[derive(Clone, Debug)]
pub struct ExportedCase {
    pub id: String,
    pub course: CourseId,
    pub value: Exported,
}

fn malformed(path: &str, message: impl Into<String>) -> Error {
    Error::Malformed {
        path: path.into(),
        message: message.into(),
    }
}

/// Reads one case of an exported day file. An analysis is read against the stamps beside it and
/// its course's revision.
pub fn read_case(case: &Variant, path: &str) -> Result<ExportedCase, Error> {
    let dict = dict_of(case, path)?;
    let id: String = read_key(dict, path, "id")?;
    let (course, course_path) = dict_at(dict, path, "course")?;
    let course = CourseId {
        id: read_key(course, &course_path, "id")?,
        revision: read_key(course, &course_path, "revision")?,
    };
    let value = match dict.get("bytes") {
        Some(Variant::PackedByteArray(bytes)) => {
            let (stamps, stamps_path) = dict_at(dict, path, "stamps")?;
            let expected = Stamps {
                course_revision: course.revision.clone(),
                version: read_key(stamps, &stamps_path, "version")?,
                sim_version: read_key(stamps, &stamps_path, "sim_version")?,
            };
            let analysis = CourseAnalysis::from_bytes(bytes, &expected)
                .map_err(|refusal| malformed(path, refusal.to_string()))?;
            Exported::Analysis(Box::new(analysis))
        }
        Some(_) => return Err(malformed(path, "the analysis bytes are not bytes")),
        None => read_day(dict, path, &course)?,
    };
    Ok(ExportedCase { id, course, value })
}

fn read_day(dict: &Dict, path: &str, course: &CourseId) -> Result<Exported, Error> {
    let request_path = format!("{path}.request");
    let request = RoundRequest::from_variant(
        dict.get("request").ok_or_else(|| Error::MissingKey {
            path: request_path.clone(),
        })?,
        &request_path,
    )?;
    if let Some(error) = dict.get("error") {
        if !request.fingerprint.is_empty() {
            return Err(malformed(&request_path, "a refused request names a round"));
        }
        return Ok(Exported::Refused {
            request,
            error: String::read(error, &format!("{path}.error"))?,
        });
    }
    let identity_path = format!("{path}.identity");
    let identity = Identity::read(
        dict.get("identity").ok_or_else(|| Error::MissingKey {
            path: identity_path.clone(),
        })?,
        &identity_path,
    )?;
    if identity.stamps.course_revision != course.revision {
        return Err(malformed(path, "the day is of another course revision"));
    }
    let (retries, retries_path) = dict_at(dict, path, "retries")?;
    let retries = retries
        .entries()
        .iter()
        .map(|(pass, count)| {
            let pass = pass
                .as_str()
                .ok_or_else(|| malformed(&retries_path, "a pass id is not a string"))?;
            Ok((
                pass.to_string(),
                i64::read(count, &format!("{retries_path}.{pass}"))?,
            ))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let defaulted: Names = read_key(dict, path, "defaulted")?;
    let (layers, layers_path) = dict_at(dict, path, "layers")?;
    let named = request.fingerprint.clone();
    let plan = RoundPlan::new(
        request,
        identity,
        retries,
        defaulted.0,
        read_key(layers, &layers_path, "round")?,
        read_key(layers, &layers_path, "hours")?,
    )?;
    let fingerprint: String = read_key(dict, path, "fingerprint")?;
    if plan.fingerprint() != fingerprint {
        return Err(malformed(
            path,
            format!(
                "the layers give fingerprint {}, and the day names {fingerprint}",
                plan.fingerprint()
            ),
        ));
    }
    if named != fingerprint {
        return Err(malformed(
            path,
            format!("the request names fingerprint {named}, and the day names {fingerprint}"),
        ));
    }
    let digest: String = read_key(dict, path, "digest")?;
    let rebuilt = plan.digest()?;
    if rebuilt != digest {
        return Err(malformed(
            path,
            format!("the day gives digest {rebuilt}, and it names {digest}"),
        ));
    }
    Ok(Exported::Day(Box::new(plan)))
}
