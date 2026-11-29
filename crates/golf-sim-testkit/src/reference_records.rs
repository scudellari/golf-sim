//! Record decoders for fixtures from the reference implementation.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo
    )
)]

use std::fmt;

use golf_sim::{
    records::hole::{DecisionEntry, DecisionKind, Refusal, StrokeFacts, decode_envelope},
    setup::{HoleSetup, Mode, PlaySettings},
};
use golf_sim_base::{
    Error,
    variant::{Dict, Variant},
};

#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceHoleRecord {
    pub versions: Dict,
    pub setup: HoleSetup,
    pub entries: Vec<ReferenceEntry>,
    dictionary: Dict,
}

impl ReferenceHoleRecord {
    /// The source dictionary, including its Variant widths and insertion order.
    pub fn dictionary(&self) -> &Dict {
        &self.dictionary
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ReferenceEntry {
    Stroke(Box<StrokeFacts>),
    Decision(DecisionEntry),
}

/// Why a reference case played at Easy is refused: Easy plans each stroke with the reference's
/// physics shot plan, which the core has not ported.
pub const EASY_INFO_REFUSAL: &str = "Easy requires the unported physics shot plan";

#[derive(Debug)]
pub(crate) enum ReferenceHoleError {
    Record(Refusal),
    UnsupportedEasy,
}

impl fmt::Display for ReferenceHoleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Record(error) => error.fmt(f),
            Self::UnsupportedEasy => f.write_str(EASY_INFO_REFUSAL),
        }
    }
}

impl std::error::Error for ReferenceHoleError {}

impl From<Refusal> for ReferenceHoleError {
    fn from(error: Refusal) -> Self {
        Self::Record(error)
    }
}

impl From<Error> for ReferenceHoleError {
    fn from(error: Error) -> Self {
        Self::Record(error.into())
    }
}

/// Formats 4 and 5 store the course revision in the record and take the course id from its context.
pub fn decode_hole(bytes: &[u8], course_id: &str) -> Result<ReferenceHoleRecord, Refusal> {
    decode_hole_for_corpus(bytes, course_id).map_err(|error| match error {
        ReferenceHoleError::Record(error) => error,
        ReferenceHoleError::UnsupportedEasy => Error::Malformed {
            path: "settings.info_level".into(),
            message: EASY_INFO_REFUSAL.into(),
        }
        .into(),
    })
}

pub(crate) fn decode_hole_for_corpus(
    bytes: &[u8],
    course_id: &str,
) -> Result<ReferenceHoleRecord, ReferenceHoleError> {
    let dictionary = decode_envelope(bytes)?;
    let versions = dict_field(&dictionary, "versions", "versions")?;
    let written = string_field(versions, "record", "versions.record")?;
    // Format 5 adds the swing setup text and keeps format 4's replay inputs and results.
    if !matches!(written, "4" | "5") {
        return Err(Refusal::UnsupportedFormat(written.into()).into());
    }
    if dictionary.get("swing_setup").is_some() {
        string_field(&dictionary, "swing_setup", "swing_setup")?;
    }
    for key in ["sim", "stroke", "rules"] {
        string_field(versions, key, &format!("versions.{key}"))?;
    }
    let revision = string_field(&dictionary, "course_revision", "course_revision")?;
    let recorded_settings = dict_field(&dictionary, "settings", "settings")?;
    let mut settings = PlaySettings::from_dict(recorded_settings);
    if recorded_settings.get("info_level").is_some() || recorded_settings.get("info_mode").is_some()
    {
        settings.info_mode =
            info_mode(recorded_settings, "settings")?.ok_or(ReferenceHoleError::UnsupportedEasy)?;
    }
    let setup = dict_field(&dictionary, "setup", "setup")?;
    let setup = Dict::new(
        [("course_id".into(), course_id.into())]
            .into_iter()
            .chain(setup.entries().iter().cloned())
            .collect(),
    );
    let setup = HoleSetup::from_dict(&setup, revision.into(), settings)?;
    let Variant::Array(entries) = field(&dictionary, "entries", "entries")? else {
        return Err(wrong_type("entries", "Array").into());
    };
    let entries = entries
        .items
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let path = format!("entries[{index}]");
            let kind_path = format!("{path}.kind");
            let entry = entry
                .as_dict()
                .ok_or_else(|| wrong_type(&path, "Dictionary"))?;
            let kind = string_field(entry, "kind", &kind_path)?;
            if kind == "stroke" {
                let stroke = StrokeFacts::from_dict(entry, index)?;
                return Ok(ReferenceEntry::Stroke(Box::new(stroke)));
            }
            let kind = DecisionKind::from_name(kind).ok_or_else(|| Error::Malformed {
                path: kind_path,
                message: "unknown decision".into(),
            })?;
            let decision = DecisionEntry::from_dict(kind, entry, index)?;
            if decision.option > 10 {
                return Err(Error::Malformed {
                    path: format!("{path}.option"),
                    message: "unknown relief option".into(),
                });
            }
            Ok(ReferenceEntry::Decision(decision))
        })
        .collect::<Result<_, Error>>()?;
    Ok(ReferenceHoleRecord {
        versions: versions.clone(),
        setup,
        entries,
        dictionary,
    })
}

pub(crate) fn info_mode(fields: &Dict, path: &str) -> Result<Option<Mode>, Error> {
    let (name, choices): (_, &[_]) = if fields.get("info_level").is_some() {
        ("info_level", &[None, Some(Mode::Caddie), Some(Mode::Tour)])
    } else {
        ("info_mode", &[Some(Mode::Caddie), Some(Mode::Tour)])
    };
    let path = format!("{path}.{name}");
    let Variant::Int(code) = field(fields, name, &path)? else {
        return Err(wrong_type(&path, "integer"));
    };
    usize::try_from(code.value())
        .ok()
        .and_then(|index| choices.get(index).copied())
        .ok_or_else(|| Error::Malformed {
            path,
            message: format!("unknown information level {}", code.value()),
        })
}

fn field<'a>(dict: &'a Dict, key: &str, path: &str) -> Result<&'a Variant, Error> {
    dict.get(key)
        .ok_or_else(|| Error::MissingKey { path: path.into() })
}

fn dict_field<'a>(dict: &'a Dict, key: &str, path: &str) -> Result<&'a Dict, Error> {
    field(dict, key, path)?
        .as_dict()
        .ok_or_else(|| wrong_type(path, "Dictionary"))
}

fn string_field<'a>(dict: &'a Dict, key: &str, path: &str) -> Result<&'a str, Error> {
    match field(dict, key, path)? {
        Variant::String(value) => Ok(value),
        _ => Err(wrong_type(path, "String")),
    }
}

fn wrong_type(path: &str, expected: &'static str) -> Error {
    Error::WrongType {
        path: path.into(),
        expected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use golf_sim_base::digest::object;

    #[test]
    fn reads_supported_information_levels_and_the_legacy_modes() {
        for (field, code, expected) in [
            ("info_level", 0, None),
            ("info_level", 1, Some(Mode::Caddie)),
            ("info_level", 2, Some(Mode::Tour)),
            ("info_mode", 0, Some(Mode::Caddie)),
            ("info_mode", 1, Some(Mode::Tour)),
        ] {
            let input = object([(field, code.into())]);
            assert_eq!(
                info_mode(input.as_dict().unwrap(), "input").unwrap(),
                expected
            );
        }
        for (input, message) in [
            (object([]), "input.info_mode"),
            (
                object([("info_level", 3.into())]),
                "unknown information level 3",
            ),
            (object([("info_level", "bad".into())]), "input.info_level"),
        ] {
            assert!(
                info_mode(input.as_dict().unwrap(), "input")
                    .unwrap_err()
                    .to_string()
                    .contains(message)
            );
        }
    }

    #[test]
    fn reads_formats_four_and_five_and_refuses_an_unreadable_swing_setup() {
        use golf_sim_base::{corpus, variant};

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/records/holes/fixture.bin");
        let fixture = corpus::read(&path).unwrap();
        let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
            panic!("expected cases");
        };
        let case = cases
            .items
            .iter()
            .filter_map(Variant::as_dict)
            .find(|case| {
                case.get("id")
                    .and_then(Variant::as_str)
                    .is_some_and(|id| id.ends_with("/tour"))
            })
            .unwrap();
        let output = case.get("output").and_then(Variant::as_dict).unwrap();
        let Some(Variant::PackedByteArray(bytes)) = output.get("bytes") else {
            panic!("expected record bytes");
        };
        let mut record = decode_envelope(bytes).unwrap();
        assert!(matches!(
            record.get("swing_setup"),
            Some(Variant::String(_))
        ));
        let course_id = "test-course";
        let encode = |record: &Dict| {
            let body = variant::encode(&Variant::Dict(record.clone())).unwrap();
            [&bytes[..8], &(body.len() as u32).to_le_bytes(), &body].concat()
        };
        let version = |record: &mut Dict, value: &str| {
            let Some(Variant::Dict(versions)) = record.get_mut("versions") else {
                panic!("expected versions");
            };
            *versions.get_mut("record").unwrap() = value.into();
        };
        for written in ["4", "5"] {
            version(&mut record, written);
            assert!(
                decode_hole(&encode(&record), course_id).is_ok(),
                "{written}"
            );
        }
        version(&mut record, "6");
        assert_eq!(
            decode_hole(&encode(&record), course_id),
            Err(Refusal::UnsupportedFormat("6".into()))
        );
        version(&mut record, "5");
        *record.get_mut("swing_setup").unwrap() = 1.into();
        let error = decode_hole(&encode(&record), course_id).unwrap_err();
        assert!(error.to_string().contains("swing_setup"), "{error}");
    }
}
