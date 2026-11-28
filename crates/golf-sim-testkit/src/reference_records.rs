//! Record decoders for fixtures from the reference implementation.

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

/// Format 4 stores the course revision in the record and takes the course id from its context.
pub fn decode_hole(bytes: &[u8], course_id: &str) -> Result<ReferenceHoleRecord, Refusal> {
    let dictionary = decode_envelope(bytes)?;
    let versions = dict_field(&dictionary, "versions", "versions")?;
    let written = string_field(versions, "record", "versions.record")?;
    if written != "4" {
        return Err(Refusal::UnsupportedFormat(written.into()));
    }
    for key in ["sim", "stroke", "rules"] {
        string_field(versions, key, &format!("versions.{key}"))?;
    }
    let revision = string_field(&dictionary, "course_revision", "course_revision")?;
    let recorded_settings = dict_field(&dictionary, "settings", "settings")?;
    let mut settings = PlaySettings::from_dict(recorded_settings);
    if recorded_settings.get("info_level").is_some() {
        settings.info_mode = info_mode(recorded_settings, "settings")?;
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

pub(crate) fn info_mode(fields: &Dict, path: &str) -> Result<Mode, Error> {
    let (name, choices): (_, &[_]) = if fields.get("info_level").is_some() {
        ("info_level", &[Mode::Caddie, Mode::Caddie, Mode::Tour])
    } else {
        ("info_mode", &[Mode::Caddie, Mode::Tour])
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
    fn reads_three_information_levels_and_the_legacy_modes() {
        for (field, code, expected) in [
            ("info_level", 0, Mode::Caddie),
            ("info_level", 1, Mode::Caddie),
            ("info_level", 2, Mode::Tour),
            ("info_mode", 0, Mode::Caddie),
            ("info_mode", 1, Mode::Tour),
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
}
