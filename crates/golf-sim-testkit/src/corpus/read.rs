//! Fallible readers for recorded case values.
//!
//! Every reader returns a [`FieldError`] instead of panicking, so a malformed value fails
//! its case and the run continues. The field checks call the same readers, so a value
//! they accept is one the replay can read.

use std::fmt;

use golf_sim_base::{
    Real, Vec2, Vec3, Vec4,
    variant::{Dict, Variant},
};

pub(super) type Read<T> = Result<T, FieldError>;

/// A malformed value, named by its path from the value the reader started at.
#[derive(Debug)]
pub(super) struct FieldError {
    path: String,
    message: String,
}

impl FieldError {
    pub(super) fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }

    fn expected(expected: &str, found: &Variant) -> Self {
        Self::new("", format!("expected {expected}, found {}", kind(found)))
    }

    /// Names this error from the dictionary or array that holds the value.
    pub(super) fn within(mut self, parent: &str) -> Self {
        self.path = match (self.path.is_empty(), self.path.starts_with('[')) {
            (true, _) => parent.to_owned(),
            (false, true) => format!("{parent}{}", self.path),
            (false, false) => format!("{parent}.{}", self.path),
        };
        self
    }
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            f.write_str(&self.message)
        } else {
            write!(f, "{}: {}", self.path, self.message)
        }
    }
}

impl From<FieldError> for String {
    fn from(error: FieldError) -> Self {
        error.to_string()
    }
}

impl From<FieldError> for Box<dyn std::error::Error> {
    fn from(error: FieldError) -> Self {
        error.to_string().into()
    }
}

pub(super) fn kind(value: &Variant) -> &'static str {
    match value {
        Variant::Nil => "Nil",
        Variant::Bool(_) => "bool",
        Variant::Int(_) => "int",
        Variant::Float(_) => "float",
        Variant::String(_) => "String",
        Variant::StringName(_) => "StringName",
        Variant::Vector2(_) => "Vector2",
        Variant::Vector3(_) => "Vector3",
        Variant::Vector4(_) => "Vector4",
        Variant::Dict(_) => "Dictionary",
        Variant::Array(_) => "Array",
        Variant::PackedFloat32Array(_) => "PackedFloat32Array",
        Variant::PackedFloat64Array(_) => "PackedFloat64Array",
        Variant::PackedVector2Array(_) => "PackedVector2Array",
        Variant::PackedVector3Array(_) => "PackedVector3Array",
        _ => "another Variant type",
    }
}

/// The largest magnitude below which every integer has an exact `Real`.
const EXACT_INTEGER: i64 = 1 << 53;

pub(super) fn field<'a>(dict: &'a Dict, key: &str) -> Read<&'a Variant> {
    dict.get(key).ok_or_else(|| FieldError::new(key, "missing"))
}

/// Reads `dict[key]` and names any failure by `key`.
pub(super) fn at<'a, T>(
    dict: &'a Dict,
    key: &str,
    read: impl FnOnce(&'a Variant) -> Read<T>,
) -> Read<T> {
    read(field(dict, key)?).map_err(|error| error.within(key))
}

/// Reads `items[index]` and names any failure by its index.
pub(super) fn item<'a, T>(
    items: &'a [Variant],
    index: usize,
    read: impl FnOnce(&'a Variant) -> Read<T>,
) -> Read<T> {
    let path = format!("[{index}]");
    let value = items
        .get(index)
        .ok_or_else(|| FieldError::new(path.as_str(), "missing"))?;
    read(value).map_err(|error| error.within(&path))
}

pub(super) fn dict(value: &Variant) -> Read<&Dict> {
    value
        .as_dict()
        .ok_or_else(|| FieldError::expected("Dictionary", value))
}

pub(super) fn items(value: &Variant) -> Read<&[Variant]> {
    match value {
        Variant::Array(array) => Ok(&array.items),
        _ => Err(FieldError::expected("Array", value)),
    }
}

pub(super) fn text(value: &Variant) -> Read<&str> {
    value
        .as_str()
        .ok_or_else(|| FieldError::expected("String", value))
}

pub(super) fn boolean(value: &Variant) -> Read<bool> {
    match value {
        Variant::Bool(flag) => Ok(*flag),
        _ => Err(FieldError::expected("bool", value)),
    }
}

/// An integer code or count. A float is refused even when it is whole.
pub(super) fn integer(value: &Variant) -> Read<i64> {
    match value {
        Variant::Int(n) => Ok(n.value()),
        _ => Err(FieldError::expected("int", value)),
    }
}

pub(super) fn index(value: &Variant) -> Read<usize> {
    let n = integer(value)?;
    usize::try_from(n).map_err(|_| FieldError::new("", format!("expected an index, found {n}")))
}

/// A number. Godot writes a whole float as an integer, so an integer is accepted when its
/// value converts exactly.
pub(super) fn real(value: &Variant) -> Read<Real> {
    match value {
        Variant::Float(n) => Ok(n.value()),
        Variant::Int(n) if n.value().unsigned_abs() <= EXACT_INTEGER.unsigned_abs() => {
            Ok(n.value() as Real)
        }
        Variant::Int(n) => Err(FieldError::new(
            "",
            format!("integer {} has no exact float value", n.value()),
        )),
        _ => Err(FieldError::expected("number", value)),
    }
}

/// A number from `min` to `max`, for a value whose size sets how long a replay runs.
pub(super) fn real_within(value: &Variant, min: Real, max: Real) -> Read<Real> {
    let n = real(value)?;
    if (min..=max).contains(&n) {
        Ok(n)
    } else {
        Err(FieldError::new(
            "",
            format!("expected a number from {min} to {max}, found {n}"),
        ))
    }
}

pub(super) fn vec2(value: &Variant) -> Read<Vec2> {
    match value {
        Variant::Vector2(v) => {
            let [x, y] = v.values;
            Ok(Vec2::new(x, y))
        }
        _ => Err(FieldError::expected("Vector2", value)),
    }
}

pub(super) fn vec3(value: &Variant) -> Read<Vec3> {
    match value {
        Variant::Vector3(v) => {
            let [x, y, z] = v.values;
            Ok(Vec3::new(x, y, z))
        }
        _ => Err(FieldError::expected("Vector3", value)),
    }
}

pub(super) fn vec4(value: &Variant) -> Read<Vec4> {
    match value {
        Variant::Vector4(v) => {
            let [x, y, z, w] = v.values;
            Ok(Vec4::new(x, y, z, w))
        }
        _ => Err(FieldError::expected("Vector4", value)),
    }
}

pub(super) fn outline(value: &Variant) -> Read<Vec<Vec2>> {
    match value {
        Variant::PackedVector2Array(points) => Ok(points
            .values
            .iter()
            .map(|&[x, y]| Vec2::new(x, y))
            .collect()),
        _ => Err(FieldError::expected("PackedVector2Array", value)),
    }
}

/// Reads a value that may be Nil.
pub(super) fn nullable<'a, T>(
    value: &'a Variant,
    read: impl FnOnce(&'a Variant) -> Read<T>,
) -> Read<Option<T>> {
    match value {
        Variant::Nil => Ok(None),
        value => read(value).map(Some),
    }
}

/// Reads `input[key]` and names any failure from the case's `input`.
pub(super) fn input_at<'a, T>(
    input: &'a Dict,
    key: &str,
    read: impl FnOnce(&'a Variant) -> Read<T>,
) -> Read<T> {
    at(input, key, read).map_err(|error| error.within("input"))
}

pub(super) fn dict_at<'a>(dict: &'a Dict, key: &str) -> Read<&'a Dict> {
    at(dict, key, self::dict)
}

pub(super) fn items_at<'a>(dict: &'a Dict, key: &str) -> Read<&'a [Variant]> {
    at(dict, key, items)
}

/// Reads every item of `dict[key]` and names any failure by `key` and the item's index.
pub(super) fn list_at<'a, T>(
    dict: &'a Dict,
    key: &str,
    read: impl Fn(&'a Variant) -> Read<T>,
) -> Read<Vec<T>> {
    at(dict, key, |value| {
        let items = items(value)?;
        (0..items.len())
            .map(|index| item(items, index, &read))
            .collect()
    })
}

pub(super) fn text_at<'a>(dict: &'a Dict, key: &str) -> Read<&'a str> {
    at(dict, key, text)
}

pub(super) fn boolean_at(dict: &Dict, key: &str) -> Read<bool> {
    at(dict, key, boolean)
}

pub(super) fn integer_at(dict: &Dict, key: &str) -> Read<i64> {
    at(dict, key, integer)
}

pub(super) fn real_at(dict: &Dict, key: &str) -> Read<Real> {
    at(dict, key, real)
}

pub(super) fn real_within_at(dict: &Dict, key: &str, min: Real, max: Real) -> Read<Real> {
    at(dict, key, |value| real_within(value, min, max))
}

pub(super) fn vec2_at(dict: &Dict, key: &str) -> Read<Vec2> {
    at(dict, key, vec2)
}

pub(super) fn vec3_at(dict: &Dict, key: &str) -> Read<Vec3> {
    at(dict, key, vec3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case() -> Dict {
        Dict::new(vec![
            ("radius".into(), 1.into()),
            ("code".into(), 2.0.into()),
            (
                "ball".into(),
                Variant::Dict(Dict::new(vec![("mass".into(), "heavy".into())])),
            ),
            ("huge".into(), (EXACT_INTEGER + 1).into()),
            ("lowest".into(), i64::MIN.into()),
        ])
    }

    #[test]
    fn a_whole_integer_reads_as_a_number_and_a_float_is_not_an_integer() {
        let case = case();
        assert_eq!(real_at(&case, "radius").unwrap(), 1.0);
        assert_eq!(
            integer_at(&case, "code").unwrap_err().to_string(),
            "code: expected int, found float"
        );
        assert_eq!(
            real_at(&case, "huge").unwrap_err().to_string(),
            "huge: integer 9007199254740993 has no exact float value"
        );
        assert!(real_at(&case, "lowest").is_err());
    }

    #[test]
    fn nested_failures_name_the_full_path() {
        let case = case();
        let error = at(&case, "ball", |ball| real_at(dict(ball)?, "mass")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "ball.mass: expected number, found String"
        );
        let error = at(&case, "ball", |ball| real_at(dict(ball)?, "size")).unwrap_err();
        assert_eq!(
            error.within("input").to_string(),
            "input.ball.size: missing"
        );
        let list = [Variant::Nil];
        let error = item(&list, 0, vec3).unwrap_err().within("points");
        assert_eq!(error.to_string(), "points[0]: expected Vector3, found Nil");
    }
}
