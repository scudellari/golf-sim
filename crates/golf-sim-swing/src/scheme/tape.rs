//! A scheme swing's whole evidence: judging it again needs nothing else. The head (every field but
//! the stamps) is what a scheme is made from. The record form is the reference's `swing-tape/2`.

use golf_sim_base::{
    Real, Vec2,
    digest::object,
    variant::{Components, Dict, FloatWidth, Variant},
};

use super::{forgiveness::Level, stamp::Stamp};

pub const FORMAT: &str = "swing-tape/2";

/// Everything a scheme may know of the stroke, named by what the hands and the body do.
#[derive(Clone, Debug, PartialEq)]
pub struct SchemeSpec {
    /// The address mark: 1.0 is a full swing.
    pub swing_length: Real,
    /// The club's pace: Rolled Chord's gaps scale by it. 1.0 is a 7-iron.
    pub pace_scale: Real,
    /// The bag's id of the club, a key for a scheme's per-club tuning and nothing else. Empty for a
    /// spec with no club, which a scheme tunes as the 7-iron.
    pub club_id: String,
    /// The slope across the stance, radians. Positive with the ball above the feet.
    pub tilt_rad: Real,
    /// The club speed the golfer is drawn at.
    pub pose_speed_mps: Real,
    pub body: ClubBody,
}

impl Default for SchemeSpec {
    fn default() -> Self {
        Self {
            swing_length: 1.0,
            pace_scale: 1.0,
            club_id: String::new(),
            tilt_rad: 0.0,
            pose_speed_mps: 0.0,
            body: ClubBody::default(),
        }
    }
}

/// The club as a physical body, for a scheme that simulates the swing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClubBody {
    pub length_m: Real,
    pub head_mass_kg: Real,
    pub arc_radius_m: Real,
    pub plane_rad: Real,
    pub nominal_mps: Real,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pointer {
    #[default]
    Mouse,
    Trackpad,
}

/// One player's calibration for one style and one pointer kind. A value: a practice swing returns
/// a new one.
#[derive(Clone, Debug, PartialEq)]
pub struct Calibration {
    /// Pointer pixels per calibrated unit.
    pub px_per_unit: Real,
    /// How many practice swings the scheme has measured so far.
    pub swings: i64,
    pub pointer: Pointer,
    /// The scheme's own measurements, by name.
    pub extra: Dict,
}

impl Default for Calibration {
    fn default() -> Self {
        Self {
            px_per_unit: 400.0,
            swings: 0,
            pointer: Pointer::Mouse,
            extra: Dict::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tape {
    /// The style id the swing was played in.
    pub scheme: String,
    /// The style's own options, such as Rolled Chord's `two_key`.
    pub options: Dict,
    pub spec: SchemeSpec,
    pub forgiveness: Level,
    pub calibration: Calibration,
    /// The swing clock at the step-in. Stamps are on the same clock.
    pub start_usec: i64,
    pub stamps: Vec<Stamp>,
    /// A demo's or a scripted tape's name.
    pub note: String,
    /// A miss demo's checkpoint and its side. Empty for the ideal and a played swing.
    pub checkpoint_id: String,
    pub side: String,
}

impl Tape {
    pub fn new(
        scheme: &str,
        spec: SchemeSpec,
        forgiveness: Level,
        calibration: Calibration,
        start_usec: i64,
        options: Dict,
    ) -> Self {
        Self {
            scheme: scheme.to_owned(),
            options,
            spec,
            forgiveness,
            calibration,
            start_usec,
            ..Self::default()
        }
    }

    /// A copy of everything a scheme is made from, with no stamps and no demo names.
    pub fn head(&self) -> Self {
        Self::new(
            &self.scheme,
            self.spec.clone(),
            self.forgiveness,
            self.calibration.clone(),
            self.start_usec,
            self.options.clone(),
        )
    }

    /// The last stamp's instant, or the start when there is none.
    pub fn last_usec(&self) -> i64 {
        self.stamps
            .iter()
            .fold(self.start_usec, |out, stamp| out.max(stamp.usec))
    }

    /// The option `name` read as the reference's `bool()` reads it, false when absent.
    pub fn option(&self, name: &str) -> bool {
        option(&self.options, name)
    }

    pub fn to_variant(&self) -> Variant {
        let mut edges = Vec::with_capacity(self.stamps.len() * 3);
        let mut raw = Vec::with_capacity(self.stamps.len());
        for stamp in &self.stamps {
            let (kind, code, motion) = stamp.parts();
            edges.extend([stamp.usec, kind, code]);
            raw.push([motion.x, motion.y]);
        }
        let spec = &self.spec;
        let body = spec.body;
        object([
            ("format", FORMAT.into()),
            ("scheme", self.scheme.as_str().into()),
            ("options", Variant::Dict(self.options.clone())),
            (
                "spec",
                object([
                    ("swing_length", spec.swing_length.into()),
                    ("pace_scale", spec.pace_scale.into()),
                    ("club_id", spec.club_id.as_str().into()),
                    ("tilt_rad", spec.tilt_rad.into()),
                    ("pose_speed_mps", spec.pose_speed_mps.into()),
                    (
                        "body",
                        Variant::PackedFloat64Array(vec![
                            body.length_m,
                            body.head_mass_kg,
                            body.arc_radius_m,
                            body.plane_rad,
                            body.nominal_mps,
                        ]),
                    ),
                ]),
            ),
            ("forgiveness", (self.forgiveness.index() as i64).into()),
            ("calibration", self.calibration.to_variant()),
            ("start_usec", self.start_usec.into()),
            ("note", self.note.as_str().into()),
            ("checkpoint_id", self.checkpoint_id.as_str().into()),
            ("side", self.side.as_str().into()),
            ("edges", Variant::PackedInt64Array(edges)),
            (
                "raw",
                Variant::PackedVector2Array(Components {
                    values: raw,
                    width: FloatWidth::Single,
                }),
            ),
        ])
    }

    /// None when `data` is not a tape in the record form.
    pub fn from_variant(data: &Variant) -> Option<Self> {
        let data = data.as_dict()?;
        if data.get("format")?.as_str()? != FORMAT {
            return None;
        }
        let text = |key: &str| data.get(key)?.as_str().map(str::to_owned);
        let Variant::PackedInt64Array(edges) = data.get("edges")? else {
            return None;
        };
        let Variant::PackedVector2Array(raw) = data.get("raw")? else {
            return None;
        };
        if edges.len() != raw.values.len() * 3 {
            return None;
        }
        let Variant::Dict(options) = data.get("options")? else {
            return None;
        };
        let level = Level::from_index(integer(data.get("forgiveness")?)?)?;
        let (edges, _) = edges.as_chunks::<3>();
        let stamps = edges
            .iter()
            .zip(&raw.values)
            .map(|(&[usec, kind, code], &[x, y])| {
                Stamp::from_parts(usec, kind, code, Vec2::new(x, y))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            scheme: text("scheme")?,
            options: options.clone(),
            spec: spec(data.get("spec")?)?,
            forgiveness: level,
            calibration: Calibration::from_variant(data.get("calibration")?)?,
            start_usec: integer(data.get("start_usec")?)?,
            stamps,
            note: text("note")?,
            checkpoint_id: text("checkpoint_id")?,
            side: text("side")?,
        })
    }
}

/// A style's option `name` read as the reference's `bool()` reads it, false when absent.
pub fn option(options: &Dict, name: &str) -> bool {
    match options.get(name) {
        Some(Variant::Bool(value)) => *value,
        Some(Variant::Int(value)) => value.value() != 0,
        Some(Variant::Float(value)) => value.value() != 0.0,
        _ => false,
    }
}

fn integer(value: &Variant) -> Option<i64> {
    match value {
        Variant::Int(value) => Some(value.value()),
        _ => None,
    }
}

/// A number the reference stored as an int or a float.
fn number(value: &Variant) -> Option<Real> {
    match value {
        Variant::Int(value) => Some(value.value() as Real),
        Variant::Float(value) => Some(value.value()),
        _ => None,
    }
}

fn float(value: &Variant) -> Option<Real> {
    match value {
        Variant::Float(value) => Some(value.value()),
        _ => None,
    }
}

fn spec(data: &Variant) -> Option<SchemeSpec> {
    let data = data.as_dict()?;
    let Variant::PackedFloat64Array(body) = data.get("body")? else {
        return None;
    };
    let &[length_m, head_mass_kg, arc_radius_m, plane_rad, nominal_mps] = body.as_slice() else {
        return None;
    };
    // A spec written before the club joined it has no club.
    let club_id = match data.get("club_id") {
        None => String::new(),
        Some(club) => club.as_str()?.to_owned(),
    };
    Some(SchemeSpec {
        swing_length: float(data.get("swing_length")?)?,
        pace_scale: float(data.get("pace_scale")?)?,
        club_id,
        tilt_rad: float(data.get("tilt_rad")?)?,
        pose_speed_mps: float(data.get("pose_speed_mps")?)?,
        body: ClubBody {
            length_m,
            head_mass_kg,
            arc_radius_m,
            plane_rad,
            nominal_mps,
        },
    })
}

impl Calibration {
    /// The record form, as a tape stores it and the reference's `SwingCalibration.to_dict()`
    /// writes it.
    pub fn to_variant(&self) -> Variant {
        object([
            ("px_per_unit", self.px_per_unit.into()),
            ("swings", self.swings.into()),
            ("pointer", (self.pointer as i64).into()),
            ("extra", Variant::Dict(self.extra.clone())),
        ])
    }

    /// None when `data` is not a calibration in the record form. A number may be an int or a
    /// float, as the reference reads it from a tape or from its text form.
    pub fn from_variant(data: &Variant) -> Option<Self> {
        calibration(data)
    }
}

fn calibration(data: &Variant) -> Option<Calibration> {
    let data = data.as_dict()?;
    let pointer = match number(data.get("pointer")?)? as i64 {
        0 => Pointer::Mouse,
        1 => Pointer::Trackpad,
        _ => return None,
    };
    let Variant::Dict(extra) = data.get("extra")? else {
        return None;
    };
    Some(Calibration {
        px_per_unit: number(data.get("px_per_unit")?)?,
        swings: number(data.get("swings")?)? as i64,
        pointer,
        extra: extra.clone(),
    })
}
