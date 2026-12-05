//! A scheme stroke's swing entry: the channels as numbers, each checkpoint's id, position, side and
//! pure window, and the tape as their evidence, beside the meter's `execution` entries in the same
//! format. A stroke that holds one has no `execution`.

use golf_sim_base::{
    Error,
    variant::{Dict, Variant},
};
use golf_sim_stroke::played::{KeptCheckpoint, SchemeSwing};
use golf_sim_swing::scheme::{self, channels::Channels, tape::Tape};

use super::hole::{Fields, malformed};
use crate::setup::dictionary;

pub const MODE: &str = "scheme";

/// The entry's `swing` dictionary, in the reference's key order.
pub fn to_dict(swing: &SchemeSwing) -> Dict {
    let kept = &swing.checkpoints;
    let mut fields = vec![
        ("mode", MODE.into()),
        ("scheme", swing.tape.scheme.as_str().into()),
        ("judge", swing.judge.as_str().into()),
        ("mapper", swing.mapper.as_str().into()),
        (
            "channels",
            Variant::PackedFloat64Array(swing.channels.numbers().to_vec()),
        ),
        ("impact_usec", swing.impact_usec.into()),
        (
            "checkpoint_ids",
            Variant::PackedStringArray(kept.iter().map(|cp| cp.id.clone()).collect()),
        ),
        (
            "checkpoint_positions",
            Variant::PackedFloat64Array(kept.iter().map(|cp| cp.position).collect()),
        ),
        (
            "checkpoint_sides",
            Variant::PackedStringArray(kept.iter().map(|cp| cp.side.clone()).collect()),
        ),
        (
            "checkpoint_pure_positions",
            Variant::PackedFloat64Array(kept.iter().map(|cp| cp.pure_position).collect()),
        ),
        ("tape", swing.tape.to_variant()),
    ];
    if let Some(guide) = swing.guide {
        fields.push(("guide", Variant::Bool(guide)));
    }
    dictionary(fields)
}

/// The scheme swing a `swing` dictionary holds. It refuses one whose style this build does not
/// list, whose tape is not that style's, or whose checkpoints do not line up. The tape is not
/// judged: a resumed stroke plays the stored channels and checkpoints.
pub fn read(dict: &Dict, path: &str) -> Result<SchemeSwing, Error> {
    let fields = Fields::new(dict, path);
    if fields.string("mode")? != MODE {
        return Err(malformed(&fields.key("mode"), "expected a scheme swing"));
    }
    let style_id = fields.string("scheme")?;
    let judge = fields.string("judge")?.to_owned();
    let mapper = fields.string("mapper")?.to_owned();
    let impact_usec = fields.integer("impact_usec")?;
    let guide = dict
        .get("guide")
        .map(|_| fields.boolean("guide"))
        .transpose()?;
    let style = scheme::find(style_id)
        .ok_or_else(|| malformed(&fields.key("scheme"), "this build lists no such style"))?;
    let tape = Tape::from_variant(fields.get("tape")?)
        .filter(|tape| tape.scheme == style.id)
        .ok_or_else(|| malformed(&fields.key("tape"), "expected a tape of the entry's style"))?;
    let channels = channels(numbers(&fields, "channels")?)
        .ok_or_else(|| malformed(&fields.key("channels"), "expected the channels' numbers"))?;
    let ids = strings(&fields, "checkpoint_ids")?;
    let positions = numbers(&fields, "checkpoint_positions")?;
    let sides = strings(&fields, "checkpoint_sides")?;
    let pures = numbers(&fields, "checkpoint_pure_positions")?;
    if [positions.len(), sides.len(), pures.len()] != [ids.len(); 3] {
        return Err(malformed(
            &fields.key("checkpoint_ids"),
            "expected one position, side and pure window per checkpoint",
        ));
    }
    let checkpoints = ids
        .iter()
        .zip(positions)
        .zip(sides)
        .zip(pures)
        .map(|(((id, &position), side), &pure_position)| KeptCheckpoint {
            id: id.clone(),
            position,
            side: side.clone(),
            pure_position,
            direct: style.derived_from(id, &tape.options).is_empty(),
        })
        .collect();
    Ok(SchemeSwing {
        tape,
        judge,
        mapper,
        impact_usec,
        channels,
        checkpoints,
        guide,
    })
}

fn numbers<'a>(fields: &Fields<'a>, key: &str) -> Result<&'a [f64], Error> {
    match fields.get(key)? {
        Variant::PackedFloat64Array(values) => Ok(values),
        _ => Err(Error::WrongType {
            path: fields.key(key),
            expected: "PackedFloat64Array",
        }),
    }
}

fn strings<'a>(fields: &Fields<'a>, key: &str) -> Result<&'a [String], Error> {
    match fields.get(key)? {
        Variant::PackedStringArray(values) => Ok(values),
        _ => Err(Error::WrongType {
            path: fields.key(key),
            expected: "PackedStringArray",
        }),
    }
}

/// The channels from their numbers in `NUMBERS` order, with no faults.
fn channels(numbers: &[f64]) -> Option<Channels> {
    let &[
        power,
        speed_scale,
        face_deg,
        path_deg,
        loft_deg,
        low_point_m,
        depth_m,
        toe_m,
        up_m,
    ] = numbers
    else {
        return None;
    };
    Some(Channels {
        power,
        speed_scale,
        face_deg,
        path_deg,
        loft_deg,
        low_point_m,
        depth_m,
        toe_m,
        up_m,
        faults: Vec::new(),
    })
}
