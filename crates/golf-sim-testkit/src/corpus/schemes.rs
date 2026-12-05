//! The swing styles' reference data, `swing/schemes`: each style's row and refusals, and each tape
//! replayed and judged, placed and judged without each derived checkpoint. The output is built in
//! the reference's shape and order, so the comparer checks every field.

use golf_sim_base::{
    Real,
    digest::object,
    variant::{Array, Dict, Variant},
};
use golf_sim_swing::scheme::{
    self, PartialFrom, SchemeResult,
    channels::Channels,
    checkpoint::{Checkpoint, Window},
    tape::{Calibration, Tape},
    weighted_club::table,
};

use super::read;

/// The positions each direct checkpoint is placed at.
pub const PLACINGS: [Real; 3] = [0.0, 0.5, -2.0];

pub(super) fn run(case: &Dict) -> Result<Variant, String> {
    let id = read::text_at(case, "id").map_err(|error| error.to_string())?;
    let input = read::dict_at(case, "input").map_err(|error| error.to_string())?;
    match read::text_at(case, "call").map_err(|error| error.to_string())? {
        "swing_styles.style" => {
            let style = read::text_at(input, "style").map_err(|error| error.to_string())?;
            style_row(style).ok_or_else(|| format!("{id}: no scheme style {style:?}"))
        }
        "swing_scheme.replay" => {
            let tape = input
                .get("tape")
                .and_then(Tape::from_variant)
                .ok_or_else(|| format!("{id}: input.tape: expected a swing tape"))?;
            let texts = matches!(input.get("texts"), Some(Variant::Bool(true)));
            replayed(&tape, texts).map_err(|error| format!("{id}: {error}"))
        }
        "weighted_club.reference_table" => {
            let step = |key| read::integer_at(input, key).map_err(|error| error.to_string());
            if (step("first_step")?, step("last_step")?) != (table::FIRST_STEP, table::LAST_STEP) {
                return Err(format!("{id}: the table's reach steps differ"));
            }
            Ok(reference_table())
        }
        call => Err(format!("{id}: unknown call {call:?}")),
    }
}

/// Weighted Club's reference table as the scheme reads it.
fn reference_table() -> Variant {
    let floats = |bits: &[u64]| {
        Variant::PackedFloat64Array(bits.iter().map(|&b| Real::from_bits(b)).collect())
    };
    let clubs = table::BODIES.iter().map(|entry| {
        let levels = entry.levels.iter().map(|level| {
            object([
                (
                    "release_after_top_usec",
                    level.release_after_top_usec.into(),
                ),
                ("rows", floats(level.rows)),
            ])
        });
        object([
            ("club", entry.club.into()),
            ("body", floats(&entry.body)),
            ("tempo_s", Real::from_bits(entry.tempo_s).into()),
            ("pace_s", Real::from_bits(entry.pace_s).into()),
            ("decel_gains", floats(&entry.decel_gains)),
            ("levels", list(levels)),
        ])
    });
    object([
        ("stroke_version", table::STROKE_VERSION.into()),
        ("pendulum_version", table::PENDULUM_VERSION.into()),
        ("clubs", list(clubs)),
    ])
}

/// The style's row, its lanes and what it reads, and its refusals on its first example.
fn style_row(id: &str) -> Option<Variant> {
    let style = scheme::find(id)?;
    let head = style.head(
        Default::default(),
        Default::default(),
        Calibration::default(),
        0,
    );
    let example = style.make(&head).examples().into_iter().next()?;
    let scheme = scheme::replay(&example)?;
    let points = scheme.checkpoints(&[]).ok()?;
    let refusal = |place: String, without: String| {
        object([
            ("place", place.as_str().into()),
            ("without", without.as_str().into()),
        ])
    };
    let mut derived = Vec::new();
    let mut refusals = Vec::new();
    for cp in &points {
        derived.push((cp.id.into(), strings(&cp.derived_from)));
        refusals.push((
            cp.id.into(),
            refusal(
                scheme.refusal(&[(cp.id, 0.0)]),
                scheme.refusal_without(cp.id),
            ),
        ));
    }
    refusals.push((
        "unknown".into(),
        refusal(
            scheme.refusal(&[("unknown", 0.0)]),
            scheme.refusal_without("unknown"),
        ),
    ));
    let direct = points.iter().find(|cp| cp.is_direct())?;
    refusals.push((
        "infinite".into(),
        refusal(
            scheme.refusal(&[(direct.id, Real::INFINITY)]),
            String::new(),
        ),
    ));
    let teaching = style.teaching.iter().map(|&(id, _)| id.into()).collect();
    let partial_from = match style.partial_from {
        PartialFrom::Address => 0,
        PartialFrom::Input => 1,
        PartialFrom::Both => 2,
    };
    Some(object([
        ("name", style.name.into()),
        ("options", Variant::Dict(style.options.clone())),
        ("practice_swings", style.practice_swings.into()),
        ("partial_from", Variant::from(partial_from)),
        ("partial_clean", Variant::Bool(style.partial_clean)),
        ("teaching", Variant::Array(Array::new(teaching))),
        ("lanes", strings(&scheme.lanes())),
        (
            "buttons",
            Variant::PackedInt32Array(
                scheme
                    .reads_buttons()
                    .into_iter()
                    .map(|button| button as i32)
                    .collect(),
            ),
        ),
        ("pointer", Variant::Bool(scheme.wants_pointer())),
        ("judge_version", scheme.judge_version().into()),
        ("derived_from", Variant::Dict(Dict::new(derived))),
        ("refusals", Variant::Dict(Dict::new(refusals))),
    ]))
}

/// The tape replayed, judged as measured, placed and without each derived checkpoint, and with
/// `texts` the player's words: the help, each checkpoint's name, text and fix, and each fault's text
/// and fix.
fn replayed(tape: &Tape, texts: bool) -> Result<Variant, String> {
    let scheme = scheme::replay(tape).ok_or("not a scheme style")?;
    let mut out = vec![
        ("done", Variant::Bool(scheme.is_done())),
        ("practice_note", scheme.practice_note().as_str().into()),
    ];
    if !scheme.is_done() {
        return Ok(object(out));
    }
    out.push(("calibrated", calibration(&scheme.calibrated())));
    if !scheme.practice_note().is_empty() {
        return Ok(object(out));
    }
    let result = scheme.result(&[])?;
    let mut placed = Vec::new();
    let mut without = Vec::new();
    for cp in &result.checkpoints {
        if cp.is_direct() {
            for at in PLACINGS {
                placed.push(placed_judgment(cp.id, at, &scheme.result(&[(cp.id, at)])?));
            }
        } else {
            let channels = scheme.judge_without(cp.id)?;
            without.push(object([
                ("id", cp.id.into()),
                ("channels", numbers(&channels)),
                ("faults", faults(&channels)),
            ]));
        }
    }
    out.extend([
        ("impact_usec", scheme.impact_usec().into()),
        ("top_usec", scheme.top_usec().into()),
        ("channels", numbers(&result.channels)),
        ("faults", faults(&result.channels)),
        (
            "checkpoints",
            list(result.checkpoints.iter().map(checkpoint)),
        ),
        ("windows", list(scheme.windows().iter().map(window))),
        ("placed", Variant::Array(Array::new(placed))),
        ("without", Variant::Array(Array::new(without))),
    ]);
    if texts {
        let words = |items: &[&str]| {
            Variant::Array(Array::new(items.iter().map(|&item| item.into()).collect()))
        };
        out.push((
            "texts",
            object([
                ("help", scheme.help().as_str().into()),
                (
                    "checkpoints",
                    list(
                        result
                            .checkpoints
                            .iter()
                            .map(|cp| words(&[cp.name, &cp.text, &cp.fix])),
                    ),
                ),
                (
                    "faults",
                    list(
                        result
                            .channels
                            .faults
                            .iter()
                            .map(|fault| words(&[&fault.text, &fault.fix])),
                    ),
                ),
            ]),
        ));
    }
    Ok(object(out))
}

fn placed_judgment(id: &str, at: Real, result: &SchemeResult) -> Variant {
    let points = &result.checkpoints;
    object([
        ("id", id.into()),
        ("at", at.into()),
        ("channels", numbers(&result.channels)),
        ("faults", faults(&result.channels)),
        (
            "measured",
            Variant::PackedFloat64Array(points.iter().map(|cp| cp.measured).collect()),
        ),
        (
            "position",
            Variant::PackedFloat64Array(points.iter().map(|cp| cp.position).collect()),
        ),
        (
            "side",
            Variant::PackedStringArray(points.iter().map(|cp| cp.side.to_owned()).collect()),
        ),
    ])
}

fn calibration(calibration: &Calibration) -> Variant {
    object([
        ("px_per_unit", calibration.px_per_unit.into()),
        ("swings", calibration.swings.into()),
        ("pointer", (calibration.pointer as i64).into()),
        ("extra", Variant::Dict(calibration.extra.clone())),
    ])
}

fn numbers(channels: &Channels) -> Variant {
    Variant::PackedFloat64Array(channels.numbers().to_vec())
}

fn faults(channels: &Channels) -> Variant {
    list(channels.faults.iter().map(|fault| {
        Variant::Array(Array::new(vec![
            fault.id.into(),
            fault.checkpoint_id.into(),
            fault.size.into(),
        ]))
    }))
}

fn checkpoint(cp: &Checkpoint) -> Variant {
    object([
        ("id", cp.id.into()),
        ("measured", cp.measured.into()),
        ("unit", cp.unit.into()),
        ("centre", cp.centre.into()),
        ("half_width", cp.half_width.into()),
        ("upper_half_width", cp.upper_half_width.into()),
        ("position", cp.position.into()),
        ("side", cp.side.into()),
        ("derived_from", strings(&cp.derived_from)),
        ("pure_position", cp.pure_position.into()),
        ("inside", Variant::Bool(cp.inside())),
        ("pure", Variant::Bool(cp.pure())),
    ])
}

fn window(w: &Window) -> Variant {
    object([
        ("checkpoint_id", w.checkpoint_id.into()),
        ("lane", w.lane.into()),
        ("row", w.row.into()),
        ("edge_up", Variant::Bool(w.edge_up)),
        ("from_usec", w.from_usec.into()),
        ("to_usec", w.to_usec.into()),
        ("at_usec", w.at_usec.into()),
        ("bound", Variant::Bool(w.bound)),
        ("label", w.label.into()),
    ])
}

fn strings(items: &[&str]) -> Variant {
    Variant::PackedStringArray(items.iter().map(|&item| item.to_owned()).collect())
}

fn list(items: impl Iterator<Item = Variant>) -> Variant {
    Variant::Array(Array::new(items.collect()))
}
