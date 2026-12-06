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

use golf_sim::{
    console::swing_styles::SwingSetup,
    records::{
        hole::{DecisionEntry, DecisionKind, Refusal, StrokeFacts, decode_envelope},
        round::{Ending, PickUpRule, RoundHole},
    },
    setup::{HoleSetup, Mode, PlaySettings},
};
use golf_sim_base::{
    Error,
    variant::{Dict, Variant},
};
use golf_sim_conditions::request::RoundRequest;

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

/// Formats 4 and 5 store the course revision in the record and take the course id from its context.
pub fn decode_hole(bytes: &[u8], course_id: &str) -> Result<ReferenceHoleRecord, Refusal> {
    let dictionary = decode_envelope(bytes)?;
    let versions = dict_field(&dictionary, "versions", "versions")?;
    let written = string_field(versions, "record", "versions.record")?;
    // Format 5 adds the swing setup text and keeps format 4's replay inputs and results.
    if !matches!(written, "4" | "5") {
        return Err(Refusal::UnsupportedFormat(written.into()));
    }
    if dictionary.get("swing_setup").is_some() {
        let text = string_field(&dictionary, "swing_setup", "swing_setup")?;
        if SwingSetup::from_text(text).is_none() {
            return Err(Refusal::Invalid(golf_sim_base::Error::Malformed {
                path: "swing_setup".into(),
                message: "the record's swing setup cannot be read".into(),
            }));
        }
    }
    for key in ["sim", "stroke", "rules"] {
        string_field(versions, key, &format!("versions.{key}"))?;
    }
    let revision = string_field(&dictionary, "course_revision", "course_revision")?;
    let recorded_settings = dict_field(&dictionary, "settings", "settings")?;
    let mut settings = PlaySettings::from_dict(recorded_settings);
    if recorded_settings.get("info_level").is_some() || recorded_settings.get("info_mode").is_some()
    {
        settings.info_mode = info_level(recorded_settings, "settings")?;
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

/// A round record of the reference's format 2: its header, and each hole begun with the hole's
/// own record bytes, in the reference's hole format, and how it ended.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceRoundRecord {
    pub versions: Dict,
    pub course_id: String,
    pub course_name: String,
    pub course_revision: String,
    pub request: RoundRequest,
    pub generator: String,
    pub tees: String,
    pub order: Vec<i64>,
    pub pick_up: PickUpRule,
    pub holes: Vec<RoundHole>,
}

const ROUND_MAGIC: &[u8; 8] = b"LLROUND1";

pub fn decode_round(bytes: &[u8]) -> Result<ReferenceRoundRecord, Refusal> {
    let rest = bytes.strip_prefix(ROUND_MAGIC).ok_or(Refusal::WrongMagic)?;
    let (size, body) = rest
        .split_first_chunk::<4>()
        .ok_or(Refusal::LengthMismatch)?;
    if body.len() != u32::from_le_bytes(*size) as usize {
        return Err(Refusal::LengthMismatch);
    }
    let Variant::Dict(dictionary) = golf_sim_base::variant::decode(body)? else {
        return Err(Refusal::WrongFormat);
    };
    if dictionary.get("format").and_then(Variant::as_str) != Some("links-lab-round-record") {
        return Err(Refusal::WrongFormat);
    }
    let versions = dict_field(&dictionary, "versions", "versions")?;
    let written = string_field(versions, "round", "versions.round")?;
    if written != "2" {
        return Err(Refusal::UnsupportedFormat(written.into()));
    }
    let text = |key: &str| string_field(&dictionary, key, key).map(str::to_owned);
    let Variant::PackedInt32Array(order) = field(&dictionary, "order", "order")? else {
        return Err(wrong_type("order", "PackedInt32Array").into());
    };
    let Variant::Array(holes) = field(&dictionary, "holes", "holes")? else {
        return Err(wrong_type("holes", "Array").into());
    };
    let holes = holes
        .items
        .iter()
        .enumerate()
        .map(|(index, hole)| round_hole(hole, &format!("holes[{index}]")))
        .collect::<Result<_, Error>>()?;
    Ok(ReferenceRoundRecord {
        versions: versions.clone(),
        course_id: text("course_id")?,
        course_name: text("course_name")?,
        course_revision: text("course_revision")?,
        request: RoundRequest::from_variant(field(&dictionary, "request", "request")?, "request")?,
        generator: text("generator")?,
        tees: text("tees")?,
        order: order.iter().map(|&number| i64::from(number)).collect(),
        pick_up: PickUpRule::from_variant(
            field(&dictionary, "pick_up_rule", "pick_up_rule")?,
            "pick_up_rule",
        )?,
        holes,
    })
}

fn round_hole(value: &Variant, path: &str) -> Result<RoundHole, Error> {
    let hole = value
        .as_dict()
        .ok_or_else(|| wrong_type(path, "Dictionary"))?;
    let integer = |key: &str| match field(hole, key, &format!("{path}.{key}"))? {
        Variant::Int(value) => Ok(value.value()),
        _ => Err(wrong_type(&format!("{path}.{key}"), "int")),
    };
    let Variant::PackedByteArray(record) = field(hole, "record", &format!("{path}.record"))? else {
        return Err(wrong_type(&format!("{path}.record"), "PackedByteArray"));
    };
    let ending = usize::try_from(integer("ending")?)
        .ok()
        .and_then(|index| Ending::ALL.get(index).copied())
        .ok_or_else(|| Error::Malformed {
            path: format!("{path}.ending"),
            message: "unknown hole ending".into(),
        })?;
    Ok(RoundHole {
        number: integer("number")?,
        record: record.clone(),
        ending,
        strokes: integer("strokes")?,
        putts: integer("putts")?,
        penalties: integer("penalties")?,
        par: integer("par")?,
    })
}

/// The level a reference record or case was played at. A record from before Easy names the
/// level `info_mode`, whose codes 0 and 1 are Caddie and Tour.
pub(crate) fn info_level(fields: &Dict, path: &str) -> Result<Mode, Error> {
    let (name, choices): (_, &[_]) = if fields.get("info_level").is_some() {
        ("info_level", &Mode::LEVELS)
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
    fn reads_supported_information_levels_and_the_legacy_modes() {
        for (field, code, mode) in [
            ("info_level", 0, Mode::Easy),
            ("info_level", 1, Mode::Caddie),
            ("info_level", 2, Mode::Tour),
            ("info_mode", 0, Mode::Caddie),
            ("info_mode", 1, Mode::Tour),
        ] {
            let input = object([(field, code.into())]);
            let level = info_level(input.as_dict().unwrap(), "input").unwrap();
            assert_eq!(level, mode, "{field} {code}");
            if field == "info_level" {
                assert_eq!(level.level(), code, "{field} {code}");
            }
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
                info_level(input.as_dict().unwrap(), "input")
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
