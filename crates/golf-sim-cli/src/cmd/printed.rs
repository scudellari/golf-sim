//! Numbers written as the reference tools write them.

use serde::Serialize;
use serde_json::{Value, json, ser::PrettyFormatter};

/// `value` to the 15 significant digits the reference prints.
fn shown(value: f64) -> f64 {
    format!("{value:.14e}").parse().unwrap_or(value)
}

/// A real as the reference's `str()` writes it: 15 significant digits, and a whole number with
/// its `.0`.
pub fn real(value: f64) -> String {
    if !value.is_finite() {
        return if value.is_nan() {
            "nan".into()
        } else if value > 0.0 {
            "inf".into()
        } else {
            "-inf".into()
        };
    }
    let value = shown(value);
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

/// JSON indented with tabs, as the reference tools print it, with each real number written to
/// the 15 significant digits the reference prints.
pub fn tabbed(value: &Value) -> Result<String, Box<dyn std::error::Error>> {
    fn printed(value: &mut Value) {
        match value {
            Value::Number(number) if number.is_f64() => {
                *value = json!(shown(number.as_f64().unwrap_or_default()));
            }
            Value::Array(items) => items.iter_mut().for_each(printed),
            Value::Object(fields) => fields.values_mut().for_each(printed),
            _ => {}
        }
    }
    let mut value = value.clone();
    printed(&mut value);
    let mut bytes = Vec::new();
    let mut serializer =
        serde_json::Serializer::with_formatter(&mut bytes, PrettyFormatter::with_indent(b"\t"));
    value.serialize(&mut serializer)?;
    Ok(String::from_utf8(bytes)?)
}
