//! The layers a generated round is made of. `TABLE` is the one list of them: each layer's id and
//! whether it holds one value for the round or one for each hour. The types below are the values,
//! plain data that nothing changes once a round holds them.
//!
//! Each value reads from and writes to its snapshot form: a dictionary of its fields in the order
//! they are declared, which is the form a round's fingerprint hashes. Floats keep the engine's
//! widths: a vector and a packed single-precision array hold single-precision numbers, and a
//! scalar is written in single precision when that holds it exactly.

use golf_sim_base::{
    Error, Real, Vec2, Vec3,
    variant::{Array, Components, Dict, FloatWidth, Variant},
};

use crate::wear::{BallMark, Divot, DivotState, Wear};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Round,
    Hour,
}

/// Every layer in the reference's order, with its scope. A fingerprint hashes them in this order.
pub const TABLE: [(&str, Scope); 18] = [
    ("calendar", Scope::Round),
    ("scheduled_calendar", Scope::Round),
    ("pattern", Scope::Round),
    ("history", Scope::Round),
    ("timeline", Scope::Round),
    ("gusts", Scope::Round),
    ("turf_frost", Scope::Round),
    ("setup", Scope::Round),
    ("rough", Scope::Round),
    ("wear", Scope::Round),
    ("moisture", Scope::Hour),
    ("firmness", Scope::Hour),
    ("green_speed", Scope::Hour),
    ("temporary_water", Scope::Hour),
    ("ground_under_repair", Scope::Hour),
    ("bunker_sand", Scope::Hour),
    ("pins", Scope::Round),
    ("tees", Scope::Round),
];

/// A value with a snapshot form.
pub trait Field: Sized {
    fn read(value: &Variant, path: &str) -> Result<Self, Error>;
    fn write(&self) -> Variant;
}

fn wrong(path: &str, expected: &'static str) -> Error {
    Error::WrongType {
        path: path.into(),
        expected,
    }
}

pub(crate) fn read_key<T: Field>(dict: &Dict, path: &str, key: &str) -> Result<T, Error> {
    let value = dict.get(key).ok_or_else(|| Error::MissingKey {
        path: format!("{path}.{key}"),
    })?;
    T::read(value, &format!("{path}.{key}"))
}

pub(crate) fn dict_of<'a>(value: &'a Variant, path: &str) -> Result<&'a Dict, Error> {
    value.as_dict().ok_or_else(|| wrong(path, "Dictionary"))
}

/// The dictionary at `key`, with its own path for the errors of the fields read from it.
pub(crate) fn dict_at<'a>(
    dict: &'a Dict,
    path: &str,
    key: &str,
) -> Result<(&'a Dict, String), Error> {
    let path = format!("{path}.{key}");
    let value = dict
        .get(key)
        .ok_or_else(|| Error::MissingKey { path: path.clone() })?;
    Ok((dict_of(value, &path)?, path))
}

pub(crate) fn object(fields: Vec<(&str, Variant)>) -> Variant {
    Variant::Dict(Dict::new(
        fields
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    ))
}

/// A struct whose snapshot is its fields in declaration order.
macro_rules! record {
    ($(#[$meta:meta])* pub struct $name:ident { $($(#[$field_meta:meta])* pub $field:ident: $ty:ty,)* }) => {
        $(#[$meta])*
        #[derive(Clone, Debug)]
        pub struct $name { $($(#[$field_meta])* pub $field: $ty,)* }

        impl Field for $name {
            fn read(value: &Variant, path: &str) -> Result<Self, Error> {
                let dict = dict_of(value, path)?;
                Ok(Self { $($field: read_key(dict, path, stringify!($field))?,)* })
            }

            fn write(&self) -> Variant {
                object(vec![$((stringify!($field), self.$field.write()),)*])
            }
        }
    };
}

/// An enum the snapshot holds as its index.
macro_rules! indexed {
    ($(#[$meta:meta])* pub enum $name:ident { $($variant:ident,)* }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($variant,)* }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant,)*];

            pub fn index(self) -> usize {
                self as usize
            }
        }

        impl Field for $name {
            fn read(value: &Variant, path: &str) -> Result<Self, Error> {
                let index = i64::read(value, path)?;
                usize::try_from(index)
                    .ok()
                    .and_then(|index| Self::ALL.get(index).copied())
                    .ok_or_else(|| Error::Malformed {
                        path: path.into(),
                        message: format!("{index} is not a {}", stringify!($name)),
                    })
            }

            fn write(&self) -> Variant {
                (self.index() as i64).into()
            }
        }
    };
}

pub(crate) use {indexed, record};

impl Field for i64 {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match value {
            Variant::Int(value) => Ok(value.value()),
            _ => Err(wrong(path, "int")),
        }
    }

    fn write(&self) -> Variant {
        (*self).into()
    }
}

impl Field for Real {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match value {
            Variant::Float(value) => Ok(value.value()),
            _ => Err(wrong(path, "float")),
        }
    }

    fn write(&self) -> Variant {
        (*self).into()
    }
}

impl Field for bool {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match value {
            Variant::Bool(value) => Ok(*value),
            _ => Err(wrong(path, "bool")),
        }
    }

    fn write(&self) -> Variant {
        Variant::Bool(*self)
    }
}

impl Field for String {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match value {
            Variant::String(value) => Ok(value.clone()),
            _ => Err(wrong(path, "String")),
        }
    }

    fn write(&self) -> Variant {
        self.as_str().into()
    }
}

impl Field for Vec2 {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match value {
            Variant::Vector2(Components {
                values: [x, y],
                width: FloatWidth::Single,
            }) => Ok(Vec2::new(*x, *y)),
            _ => Err(wrong(path, "Vector2")),
        }
    }

    fn write(&self) -> Variant {
        Variant::Vector2(Components {
            values: [self.x, self.y],
            width: FloatWidth::Single,
        })
    }
}

impl Field for Vec3 {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match value {
            Variant::Vector3(Components {
                values: [x, y, z],
                width: FloatWidth::Single,
            }) => Ok(Vec3::new(*x, *y, *z)),
            _ => Err(wrong(path, "Vector3")),
        }
    }

    fn write(&self) -> Variant {
        Variant::Vector3(Components {
            values: [self.x, self.y, self.z],
            width: FloatWidth::Single,
        })
    }
}

impl<T: Field> Field for Vec<T> {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        let Variant::Array(items) = value else {
            return Err(wrong(path, "Array"));
        };
        items
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| T::read(item, &format!("{path}[{i}]")))
            .collect()
    }

    fn write(&self) -> Variant {
        Variant::Array(Array::new(self.iter().map(Field::write).collect()))
    }
}

/// A packed array of single-precision numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Singles(pub Vec<Real>);

/// A packed array of double-precision numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doubles(pub Vec<Real>);

/// A packed array of plan points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline(pub Vec<Vec2>);

/// A packed array of strings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Names(pub Vec<String>);

impl Field for Singles {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match value {
            Variant::PackedFloat32Array(values) => Ok(Self(values.clone())),
            _ => Err(wrong(path, "PackedFloat32Array")),
        }
    }

    fn write(&self) -> Variant {
        Variant::PackedFloat32Array(self.0.clone())
    }
}

impl Field for Doubles {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match value {
            Variant::PackedFloat64Array(values) => Ok(Self(values.clone())),
            _ => Err(wrong(path, "PackedFloat64Array")),
        }
    }

    fn write(&self) -> Variant {
        Variant::PackedFloat64Array(self.0.clone())
    }
}

impl Field for Outline {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match value {
            Variant::PackedVector2Array(Components {
                values,
                width: FloatWidth::Single,
            }) => Ok(Self(values.iter().map(|&[x, y]| Vec2::new(x, y)).collect())),
            _ => Err(wrong(path, "PackedVector2Array")),
        }
    }

    fn write(&self) -> Variant {
        Variant::PackedVector2Array(Components {
            values: self.0.iter().map(|p| [p.x, p.y]).collect(),
            width: FloatWidth::Single,
        })
    }
}

impl Field for Names {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match value {
            Variant::PackedStringArray(values) => Ok(Self(values.clone())),
            _ => Err(wrong(path, "PackedStringArray")),
        }
    }

    fn write(&self) -> Variant {
        Variant::PackedStringArray(self.0.clone())
    }
}

indexed! {
    pub enum Season { Winter, Spring, Summer, Fall, }
}

indexed! {
    /// The kind of day.
    pub enum Pattern { CalmHigh, Frontal, SeaBreeze, HumidStorms, ColdGusty, }
}

record! {
    pub struct Calendar {
        pub year: i64,
        pub month: i64,
        pub day: i64,
        pub day_of_year: i64,
        pub season: Season,
        /// 0 before the leaves turn and after they fall, 1 at the peak of fall colour.
        pub fall_colour: Real,
        /// Seconds after midnight.
        pub tee_time_s: Real,
        pub sunrise_s: Real,
        pub sunset_s: Real,
        /// The whole hours of the day that bracket every time the round clock can reach.
        pub first_hour: i64,
        pub last_hour: i64,
    }
}

impl Calendar {
    pub fn date_text(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

record! {
    pub struct WeatherPattern {
        pub kind: Pattern,
        /// 0 is a weak example of the pattern and 1 a strong one.
        pub strength: Real,
        /// The hour the front or the storms arrive, or -1 for a pattern with neither.
        pub event_hour: Real,
    }
}

record! {
    /// One past day.
    pub struct Day {
        pub days_ago: i64,
        pub rain_mm: Real,
        pub low_c: Real,
        pub high_c: Real,
        /// The share of the daylight with sun.
        pub sun: Real,
        pub wind_mps: Real,
        /// Mean relative humidity, 0 to 1.
        pub humidity: Real,
    }
}

record! {
    /// The weather at one hour of the day, in the open.
    pub struct Hour {
        pub hour: i64,
        pub temperature_c: Real,
        pub humidity: Real,
        pub pressure_pa: Real,
        /// The share of the sky under cloud.
        pub cloud: Real,
        /// Rain that falls in the hour that starts here.
        pub rain_mm: Real,
        /// Snow in that hour, as millimetres of water. It closes the course.
        pub snow_mm: Real,
        /// The compass bearing the wind comes from, with x east and z south.
        pub wind_from_rad: Real,
        /// Mean wind at 10 m.
        pub wind_mps: Real,
        /// A strong gust as a share of the mean wind.
        pub gustiness: Real,
    }
}

record! {
    /// Gusts and lulls on the round clock, each rising and falling smoothly over its length.
    pub struct Gusts {
        pub start_s: Doubles,
        pub length_s: Singles,
        /// The peak as a share of the mean wind of that hour. Negative is a lull.
        pub strength: Singles,
        /// How far the gust turns from the mean wind's direction.
        pub veer_rad: Singles,
    }
}

record! {
    /// The maintenance setup of the day.
    pub struct Setup {
        /// "everyday" or "tournament".
        pub id: String,
        /// The reading the greens are cut and rolled for: a dry green in the morning.
        pub green_speed_m: Real,
        pub greens_rolled: bool,
        pub greens_cut_hour: i64,
        /// Mowing height by material, -1 for a material the profile does not mow.
        pub mown_m: Singles,
        pub irrigation_mm: Singles,
        pub irrigation_replaces: Real,
        pub irrigation_start_s: Real,
        pub irrigation_end_s: Real,
        pub divot_repair_every_days: i64,
        pub days_since_divot_repair: i64,
        pub days_since_rough_mown: i64,
        pub bunkers_hand_raked: bool,
    }
}

record! {
    pub struct Puddle {
        pub hole: i64,
        pub centre: Vec2,
        /// The edge of the water as a plan polygon.
        pub outline: Outline,
        pub depth_m: Real,
        pub area_m2: Real,
    }
}

record! {
    pub struct RepairArea {
        pub hole: i64,
        pub centre: Vec2,
        /// The white line as a plan polygon.
        pub outline: Outline,
        pub reason: String,
    }
}

record! {
    pub struct BunkerSand {
        pub bunker_id: String,
        pub hole: i64,
        pub wet: bool,
        /// 0 soft, fluffy sand and 1 firm, wet sand.
        pub firmness: Real,
    }
}

record! {
    pub struct Pin {
        pub hole: i64,
        pub zone_id: String,
        pub cup_id: String,
        pub position: Vec3,
        /// "front", "middle" or "back".
        pub depth: String,
        pub difficulty: i64,
        /// The fastest green speed at which this cup holds.
        pub holding_speed_m: Real,
    }
}

record! {
    pub struct TeeMarker {
        pub hole: i64,
        pub tee_id: String,
        pub position: Vec3,
    }
}

record! {
    /// The layers that hold one value for the round, in TABLE's order.
    pub struct RoundLayers {
        pub calendar: Calendar,
        pub scheduled_calendar: Calendar,
        pub pattern: WeatherPattern,
        /// The last 7 days, oldest first.
        pub history: Vec<Day>,
        /// The weather at each hour of the day, 0 to 24.
        pub timeline: Vec<Hour>,
        pub gusts: Gusts,
        /// Open-ground turf frost at each hour, 0 to 24.
        pub turf_frost: Vec<bool>,
        pub setup: Setup,
        /// Grass height in metres by material, -1 for a material that is not long grass.
        pub rough: Singles,
        pub wear: Wear,
        /// One for each hole.
        pub pins: Vec<Pin>,
        /// One for each tee of each hole.
        pub tees: Vec<TeeMarker>,
    }
}

record! {
    /// The layers that hold one value for each hour, in TABLE's order.
    pub struct HourLayers {
        /// 0 dry to 1 saturated, by zone.
        pub moisture: Singles,
        /// 0 soft to 1 very firm, by zone.
        pub firmness: Singles,
        /// Stimpmeter readings in metres, by hole in the course's order.
        pub green_speed: Singles,
        pub temporary_water: Vec<Puddle>,
        pub ground_under_repair: Vec<RepairArea>,
        /// One for each bunker in the course's order.
        pub bunker_sand: Vec<BunkerSand>,
    }
}

impl Field for DivotState {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        match i64::read(value, path)? {
            0 => Ok(Self::Fresh),
            1 => Ok(Self::Old),
            2 => Ok(Self::SandFilled),
            index => Err(Error::Malformed {
                path: path.into(),
                message: format!("{index} is not a divot state"),
            }),
        }
    }

    fn write(&self) -> Variant {
        (*self as i64).into()
    }
}

impl Field for Divot {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        let dict = dict_of(value, path)?;
        Ok(Self {
            hole: read_key(dict, path, "hole")?,
            position: read_key(dict, path, "position")?,
            bearing_rad: read_key(dict, path, "bearing_rad")?,
            length_m: read_key(dict, path, "length_m")?,
            width_m: read_key(dict, path, "width_m")?,
            depth_m: read_key(dict, path, "depth_m")?,
            state: read_key(dict, path, "state")?,
            grown_in: read_key(dict, path, "grown_in")?,
            own: read_key(dict, path, "own")?,
        })
    }

    fn write(&self) -> Variant {
        object(vec![
            ("hole", self.hole.write()),
            ("position", self.position.write()),
            ("bearing_rad", self.bearing_rad.write()),
            ("length_m", self.length_m.write()),
            ("width_m", self.width_m.write()),
            ("depth_m", self.depth_m.write()),
            ("state", self.state.write()),
            ("grown_in", self.grown_in.write()),
            ("own", self.own.write()),
        ])
    }
}

impl Field for BallMark {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        let dict = dict_of(value, path)?;
        Ok(Self {
            hole: read_key(dict, path, "hole")?,
            position: read_key(dict, path, "position")?,
            depth_m: read_key(dict, path, "depth_m")?,
            own: read_key(dict, path, "own")?,
        })
    }

    fn write(&self) -> Variant {
        object(vec![
            ("hole", self.hole.write()),
            ("position", self.position.write()),
            ("depth_m", self.depth_m.write()),
            ("own", self.own.write()),
        ])
    }
}

impl Field for Wear {
    fn read(value: &Variant, path: &str) -> Result<Self, Error> {
        let dict = dict_of(value, path)?;
        Ok(Wear::new(
            read_key(dict, path, "divots")?,
            read_key(dict, path, "ball_marks")?,
        ))
    }

    fn write(&self) -> Variant {
        object(vec![
            ("divots", self.divots().to_vec().write()),
            ("ball_marks", self.ball_marks().to_vec().write()),
        ])
    }
}
