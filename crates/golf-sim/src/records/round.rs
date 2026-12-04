//! The format 3 round record: a header that says what the round was played with, then the record
//! of each hole begun, in order, with how it ended. A hole's record is kept as its own bytes, so
//! each hole keeps its own format.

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

use golf_sim_base::{
    Error,
    variant::{self, Array, Dict, Variant},
};
use golf_sim_conditions::request::RoundRequest;

use crate::{
    records::hole::{Fields, HoleRecord, Refusal, is_agent, malformed},
    setup::dictionary,
};

const MAGIC: &[u8; 8] = b"LLROUND1";
const FORMAT: &str = "links-lab-round-record";
pub const FORMAT_VERSION: &str = "3";

/// How a hole of the round ended, in the reference's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Playing,
    Holed,
    PickedUp,
}

impl Ending {
    pub const ALL: [Self; 3] = [Self::Playing, Self::Holed, Self::PickedUp];
}

/// Whether a round caps each hole's score.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickUpMode {
    Off,
    Cap,
}

/// The scoring rule a round starts with. Automatic pick-up applies only in `Cap` mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickUpRule {
    pub mode: PickUpMode,
    /// The most strokes over par a hole scores in `Cap` mode, at least 1.
    pub over_par: i64,
    /// In `Cap` mode, the hole ends by itself when the ball comes to rest past the cap.
    pub automatic: bool,
}

impl Default for PickUpRule {
    fn default() -> Self {
        Self {
            mode: PickUpMode::Off,
            over_par: 2,
            automatic: true,
        }
    }
}

impl PickUpRule {
    pub fn cap(over_par: i64) -> Self {
        Self {
            mode: PickUpMode::Cap,
            over_par,
            automatic: true,
        }
    }

    pub fn to_variant(&self) -> Variant {
        Variant::Dict(dictionary([
            ("mode", (self.mode as i64).into()),
            ("over_par", self.over_par.into()),
            ("automatic", Variant::Bool(self.automatic)),
        ]))
    }

    pub fn from_variant(value: &Variant, path: &str) -> Result<Self, Error> {
        let dict = value.as_dict().ok_or_else(|| Error::WrongType {
            path: path.into(),
            expected: "Dictionary",
        })?;
        let fields = Fields::new(dict, path);
        let mode = match fields.integer("mode")? {
            0 => PickUpMode::Off,
            1 => PickUpMode::Cap,
            _ => return Err(malformed(&format!("{path}.mode"), "unknown pick-up mode")),
        };
        let over_par = fields.integer("over_par")?;
        if over_par < 1 {
            return Err(malformed(
                &format!("{path}.over_par"),
                "a cap is at least one over par",
            ));
        }
        Ok(Self {
            mode,
            over_par,
            automatic: fields.boolean("automatic")?,
        })
    }
}

/// One hole begun in the round.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundHole {
    pub number: i64,
    /// The hole's own record, as `HoleRecord::to_bytes` wrote it.
    pub record: Vec<u8>,
    pub ending: Ending,
    /// The hole's score as it ended, which a resume works out again and compares. Zero in play.
    pub strokes: i64,
    pub putts: i64,
    pub penalties: i64,
    pub par: i64,
}

impl RoundHole {
    pub fn finished(&self) -> bool {
        self.ending != Ending::Playing
    }

    fn to_variant(&self) -> Variant {
        Variant::Dict(dictionary([
            ("number", self.number.into()),
            ("record", Variant::PackedByteArray(self.record.clone())),
            ("ending", (self.ending as i64).into()),
            ("strokes", self.strokes.into()),
            ("putts", self.putts.into()),
            ("penalties", self.penalties.into()),
            ("par", self.par.into()),
        ]))
    }

    fn read(fields: &Fields<'_>) -> Result<Self, Error> {
        let Variant::PackedByteArray(record) = fields.get("record")? else {
            return Err(Error::WrongType {
                path: fields.key("record"),
                expected: "PackedByteArray",
            });
        };
        let ending = usize::try_from(fields.integer("ending")?)
            .ok()
            .and_then(|index| Ending::ALL.get(index).copied())
            .ok_or_else(|| malformed(&fields.key("ending"), "unknown hole ending"))?;
        Ok(Self {
            number: fields.integer("number")?,
            record: record.clone(),
            ending,
            strokes: fields.integer("strokes")?,
            putts: fields.integer("putts")?,
            penalties: fields.integer("penalties")?,
            par: fields.integer("par")?,
        })
    }
}

/// A round as it was played. It is the round's save file: `Round::resume` rebuilds the round
/// from it, its plan and its analysis alone.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundRecord {
    /// The round's format beside every version a hole record names.
    pub versions: Dict,
    /// Who played the round, as a hole record names its driver.
    pub driver: Dict,
    pub course_id: String,
    pub course_name: String,
    pub course_revision: String,
    /// The generated day, with the fingerprint of the round it gave.
    pub request: RoundRequest,
    pub generator: String,
    /// The tee set chosen at the start.
    pub tees: String,
    /// The course's hole numbers in the order the round plays them.
    pub order: Vec<i64>,
    pub pick_up: PickUpRule,
    pub holes: Vec<RoundHole>,
}

impl RoundRecord {
    /// The versions this build writes: a hole record's, with the round's format.
    pub fn build_versions() -> Dict {
        let mut entries = HoleRecord::build_versions().entries().to_vec();
        entries.push(("round".into(), FORMAT_VERSION.into()));
        Dict::new(entries)
    }

    /// True when every hole has been begun and the last one has ended.
    pub fn finished(&self) -> bool {
        self.holes.len() == self.order.len() && self.holes.last().is_some_and(RoundHole::finished)
    }

    /// Strokes and the score against par over the holes that have ended.
    pub fn totals(&self) -> (i64, i64) {
        self.holes
            .iter()
            .filter(|hole| hole.finished())
            .fold((0, 0), |(strokes, to_par), hole| {
                (strokes + hole.strokes, to_par + hole.strokes - hole.par)
            })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, Refusal> {
        is_agent(&self.driver)?;
        let dict = dictionary([
            ("format", FORMAT.into()),
            ("versions", Variant::Dict(self.versions.clone())),
            ("driver", Variant::Dict(self.driver.clone())),
            ("course_id", self.course_id.as_str().into()),
            ("course_name", self.course_name.as_str().into()),
            ("course_revision", self.course_revision.as_str().into()),
            ("request", self.request.to_variant()),
            ("generator", self.generator.as_str().into()),
            ("tees", self.tees.as_str().into()),
            ("order", Variant::PackedInt64Array(self.order.clone())),
            ("pick_up_rule", self.pick_up.to_variant()),
            (
                "holes",
                Variant::Array(Array::new(
                    self.holes.iter().map(RoundHole::to_variant).collect(),
                )),
            ),
        ]);
        let body = variant::encode(&Variant::Dict(dict))?;
        let size = u32::try_from(body.len()).map_err(|_| Refusal::LengthMismatch)?;
        let mut bytes = Vec::with_capacity(MAGIC.len() + 4 + body.len());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(&body);
        Ok(bytes)
    }

    /// Reads a save file's form. A resume checks the versions, the course and each hole.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Refusal> {
        let rest = bytes.strip_prefix(MAGIC).ok_or(Refusal::WrongMagic)?;
        let (size, body) = rest
            .split_first_chunk::<4>()
            .ok_or(Refusal::LengthMismatch)?;
        if body.len() != u32::from_le_bytes(*size) as usize {
            return Err(Refusal::LengthMismatch);
        }
        let Variant::Dict(dict) = variant::decode(body)? else {
            return Err(Refusal::WrongFormat);
        };
        if dict.get("format") != Some(&Variant::from(FORMAT)) {
            return Err(Refusal::WrongFormat);
        }
        let fields = Fields::new(&dict, "");
        let versions = fields.nested("versions")?;
        let written = versions.string("round")?;
        if written != FORMAT_VERSION {
            return Err(Refusal::UnsupportedFormat(written.into()));
        }
        let driver = fields.nested("driver")?.dict.clone();
        is_agent(&driver)?;
        let Variant::PackedInt64Array(order) = fields.get("order")? else {
            return Err(Error::WrongType {
                path: "order".into(),
                expected: "PackedInt64Array",
            }
            .into());
        };
        let holes = fields
            .array("holes")?
            .iter()
            .enumerate()
            .map(|(index, hole)| {
                let path = format!("holes[{index}]");
                let dict = hole.as_dict().ok_or_else(|| Error::WrongType {
                    path: path.clone(),
                    expected: "Dictionary",
                })?;
                RoundHole::read(&Fields::new(dict, path))
            })
            .collect::<Result<_, Error>>()?;
        Ok(Self {
            versions: versions.dict.clone(),
            driver,
            course_id: fields.string("course_id")?.into(),
            course_name: fields.string("course_name")?.into(),
            course_revision: fields.string("course_revision")?.into(),
            request: RoundRequest::from_variant(fields.get("request")?, "request")?,
            generator: fields.string("generator")?.into(),
            tees: fields.string("tees")?.into(),
            order: order.clone(),
            pick_up: PickUpRule::from_variant(fields.get("pick_up_rule")?, "pick_up_rule")?,
            holes,
        })
    }
}
