//! The core's values as Godot values, and Godot's back. A float stays a double. A vector becomes
//! Godot's single-precision `Vector3` or `Vector2`, as the game draws it.

use godot::{
    global::{bytes_to_var, var_to_bytes},
    prelude::*,
};
use golf_sim::base::{
    Vec2, Vec3,
    variant::{self, Dict},
};

pub(crate) trait ToGd {
    fn gd(&self) -> Variant;
}

impl ToGd for f64 {
    fn gd(&self) -> Variant {
        self.to_variant()
    }
}

impl ToGd for i64 {
    fn gd(&self) -> Variant {
        self.to_variant()
    }
}

impl ToGd for i32 {
    fn gd(&self) -> Variant {
        i64::from(*self).to_variant()
    }
}

impl ToGd for usize {
    fn gd(&self) -> Variant {
        i64::try_from(*self).unwrap_or(i64::MAX).to_variant()
    }
}

impl ToGd for bool {
    fn gd(&self) -> Variant {
        self.to_variant()
    }
}

impl ToGd for String {
    fn gd(&self) -> Variant {
        self.to_variant()
    }
}

impl ToGd for &str {
    fn gd(&self) -> Variant {
        self.to_variant()
    }
}

impl ToGd for Vec3 {
    fn gd(&self) -> Variant {
        vector3(*self).to_variant()
    }
}

impl ToGd for Vec2 {
    fn gd(&self) -> Variant {
        vector2(*self).to_variant()
    }
}

impl ToGd for Variant {
    fn gd(&self) -> Variant {
        self.clone()
    }
}

impl<T: ToGd> ToGd for Option<T> {
    fn gd(&self) -> Variant {
        self.as_ref().map_or_else(Variant::nil, ToGd::gd)
    }
}

impl<T: ToGd> ToGd for Vec<T> {
    fn gd(&self) -> Variant {
        self.iter().map(ToGd::gd).collect::<VarArray>().to_variant()
    }
}

pub(crate) fn vector3(v: Vec3) -> Vector3 {
    Vector3::new(v.x as f32, v.y as f32, v.z as f32)
}

pub(crate) fn vector2(v: Vec2) -> Vector2 {
    Vector2::new(v.x as f32, v.y as f32)
}

pub(crate) fn vec3(v: Vector3) -> Vec3 {
    Vec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z))
}

pub(crate) fn vec2(v: Vector2) -> Vec2 {
    Vec2::new(f64::from(v.x), f64::from(v.y))
}

pub(crate) fn points3(points: &[Vec3]) -> PackedVector3Array {
    points.iter().copied().map(vector3).collect()
}

/// Points as the core's doubles, x, y and z of each in turn.
pub(crate) fn doubles3(points: &[Vec3]) -> PackedFloat64Array {
    points.iter().flat_map(|p| [p.x, p.y, p.z]).collect()
}

pub(crate) fn points2(points: &[Vec2]) -> PackedVector2Array {
    points.iter().copied().map(vector2).collect()
}

/// A value the core serializes for its protocol, such as a shot report, as Godot values: an
/// object becomes a dictionary with its keys sorted, a number an int or a float as it was
/// written, and an enum its protocol name, such as "fairway".
pub(crate) fn serialized(value: &impl serde::Serialize) -> Variant {
    serde_json::to_value(value).map_or_else(|_| Variant::nil(), |json| json_value(&json))
}

fn json_value(json: &serde_json::Value) -> Variant {
    use serde_json::Value;
    match json {
        Value::Null => Variant::nil(),
        Value::Bool(flag) => flag.to_variant(),
        Value::Number(number) => number.as_i64().map_or_else(
            || number.as_f64().unwrap_or(f64::NAN).to_variant(),
            |int| int.to_variant(),
        ),
        Value::String(text) => text.to_variant(),
        Value::Array(items) => items
            .iter()
            .map(json_value)
            .collect::<VarArray>()
            .to_variant(),
        Value::Object(fields) => {
            let mut dict = VarDictionary::new();
            for (key, value) in fields {
                dict.set(&key.to_variant(), &json_value(value));
            }
            dict.to_variant()
        }
    }
}

/// A Godot dictionary, typed or not, as the core's, through Godot's binary encoding, which the
/// core reads exactly. The value is taken as a Variant, so a typed dictionary never meets
/// gdext's conversion to an untyped one.
pub(crate) fn core_dict(value: &Variant) -> Result<Dict, String> {
    if value.get_type() != VariantType::DICTIONARY {
        return Err(format!("expected a Dictionary, got {:?}", value.get_type()));
    }
    let bytes = var_to_bytes(value);
    match variant::decode(bytes.as_slice()) {
        Ok(variant::Variant::Dict(dict)) => Ok(dict),
        Ok(_) => Err("expected a Dictionary".into()),
        Err(error) => Err(error.to_string()),
    }
}

/// An int field of a dictionary, typed or not.
pub(crate) fn dict_int(value: &Variant, key: &str) -> Option<i64> {
    match core_dict(value).ok()?.get(key) {
        Some(variant::Variant::Int(int)) => Some(int.value()),
        _ => None,
    }
}

/// The core's value as Godot's, through the same encoding.
pub(crate) fn godot_value(value: &variant::Variant) -> Variant {
    variant::encode(value).map_or_else(
        |_| Variant::nil(),
        |bytes| bytes_to_var(&PackedByteArray::from(bytes.as_slice())),
    )
}

/// A dictionary of named values, in the order given.
macro_rules! fields {
    ($($key:literal => $value:expr),* $(,)?) => {{
        let mut dict = ::godot::prelude::VarDictionary::new();
        $(
            dict.set(
                &::godot::prelude::ToGodot::to_variant(&$key),
                &$crate::convert::ToGd::gd(&$value),
            );
        )*
        dict
    }};
}
pub(crate) use fields;
