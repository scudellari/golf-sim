//! `traces/range`: a played range session's trace, run through the range call by call.
//!
//! Every handle, advance, preview and stroke hand-back is played on the range in the order the
//! reference received it, and their events are compared. Every view is compared over the range
//! it draws: the layout, the options, the stance pad and the shot history with its dispersion. A
//! view at address or in the swing is also compared over what the console owns, as `traces/hole`
//! compares it. Each ball is played from the station, so a stroke's drift reaches only its own
//! mark in the history and the dispersion.

use golf_sim::{
    console::{command::Command, view::Phase},
    range::{
        Range, RangeJob,
        layout::RangeLayout,
        setup::{RangeOption, RangeSetup},
        view::{RangeSessionView, RangeView},
    },
    setup::Profile,
};
use golf_sim_base::{
    Real, Seed, Vec3,
    variant::{Array, Components, Dict, FloatWidth, Variant},
};

use super::{
    Result,
    console::{
        dict, events_value, integer, meter_value, object, object_dict, phase_of, playback_value,
        reference_address, reference_events, reference_playback, reference_report, report_value,
        step, vec2, vec3, wide,
    },
    projection::{Pair, Projected, compared, rows},
};

pub(super) fn traces(header: &Dict) -> Result<Vec<Projected>> {
    Ok(rows(header)
        .map(|case| run_case(case).map(compared))
        .collect())
}

fn run_case(case: &Dict) -> Result<Pair> {
    let input = dict(case, "input")?;
    let output = dict(case, "output")?;
    let recorded = dict(input, "setup")?;
    let profile = Profile::from_dict(dict(input, "profile")?);
    // The reference's trace keeps the setup's own choice array, which the session went on to
    // change, so the recorded choices are where the session left them. The session starts from a
    // new setup, as the reference's did, and its last choices are compared with the recorded ones.
    let setup = RangeSetup::new(Seed(integer(recorded, "session_seed")?));
    let mut range = Range::new(setup, profile);
    range.defer_strokes(true);
    let defers = matches!(input.get("defers"), Some(Variant::Bool(true)));
    let calls = match output.get("calls") {
        Some(Variant::Array(calls)) => calls.items.as_slice(),
        _ => return Err("output.calls: expected array".into()),
    };
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    for (index, call) in calls.iter().enumerate() {
        let call = call.as_dict().ok_or("calls: expected dictionary")?;
        let name = call
            .get("call")
            .and_then(Variant::as_str)
            .ok_or("call: expected name")?;
        let stamp = integer(call, "stamp")?;
        let result = call.get("result").unwrap_or(&Variant::Nil);
        let path = format!("calls[{index}]");
        let (reference, ours) = match name {
            "defer_previews" => {
                range.defer_previews(matches!(call.get("argument"), Some(Variant::Bool(true))));
                continue;
            }
            // The range keeps its own hold, whatever a view asks for.
            "defer_strokes" | "hold_rest" => continue,
            "handle" | "advance" | "finish_stroke" => {
                let mut events = match name {
                    "handle" => range.handle(Command::from_dict(dict(call, "argument")?)?),
                    "advance" => range.advance(stamp),
                    _ => Vec::new(),
                };
                let job = if name == "finish_stroke" {
                    Some(
                        range
                            .take_stroke()
                            .ok_or(format!("{path}: no stroke waits"))?,
                    )
                } else if defers {
                    None
                } else {
                    range.take_stroke()
                };
                if let Some(job) = job {
                    events.extend(range.finish_stroke(job));
                }
                (
                    object([("events", reference_events(result, &path)?)]),
                    object([("events", events_value(&events))]),
                )
            }
            "finish_preview" => {
                let argument = dict(call, "argument")?;
                // A job of the demo, which the console does not play, or one a later change
                // replaced: handing it back changed nothing.
                let Ok(at) = usize::try_from(integer(argument, "index")?) else {
                    continue;
                };
                let job = range.pending_previews().get(at).copied();
                if let Some(job) = job {
                    range.finish_preview(job);
                }
                (
                    argument.get("job").cloned().unwrap_or(Variant::Nil),
                    job.map_or(Variant::Nil, |job| job_name(job).into()),
                )
            }
            "view" => {
                let result = result.as_dict().ok_or(format!("{path}: expected a view"))?;
                let view = range.view(stamp);
                let mut reference = vec![
                    (
                        "phase",
                        result.get("phase").cloned().unwrap_or(Variant::Nil),
                    ),
                    ("ball_position", wide(result.get("ball_position"))?),
                    ("playback", reference_playback(result, &path)?),
                    (
                        "report",
                        match result.get("report") {
                            Some(Variant::Dict(report)) => reference_report(report, &path)?,
                            _ => Variant::Nil,
                        },
                    ),
                    ("report_landed", field(result, "report_landed")?.clone()),
                    ("report_final", field(result, "report_final")?.clone()),
                ];
                let mut ours = vec![
                    ("phase", (view.phase as i64).into()),
                    ("ball_position", vec3(view.ball_position)),
                    ("playback", playback_value(view.playback)),
                    (
                        "report",
                        view.report.as_ref().map_or(Variant::Nil, report_value),
                    ),
                    ("report_landed", Variant::Bool(view.report_landed)),
                    ("report_final", Variant::Bool(view.report_final)),
                ];
                if matches!(
                    phase_of(result.get("phase"), &path)?,
                    Phase::Address | Phase::Swing
                ) {
                    reference.extend(reference_address(result, &path)?);
                    ours.extend(address_fields(&view));
                }
                reference.push(("range", reference_range(dict(result, "range_view")?)?));
                ours.push(("range", range_value(&view.range)));
                (
                    Variant::Dict(object_dict(reference)),
                    Variant::Dict(object_dict(ours)),
                )
            }
            other => return Err(format!("{path}: unknown call {other:?}").into()),
        };
        expected.push(step(name, stamp, reference));
        actual.push(step(name, stamp, ours));
    }
    Ok((
        object([
            ("calls", Variant::Array(Array::new(expected))),
            ("choices", canonical(field(recorded, "choices")?)),
        ]),
        object([
            ("calls", Variant::Array(Array::new(actual))),
            ("choices", choices_value(range.setup())),
        ]),
    ))
}

/// The range's values in the order `reference_address` reads the reference's.
fn address_fields(view: &RangeSessionView) -> Vec<(&'static str, Variant)> {
    let address = &view.address;
    let setup = &address.address;
    let footprint = &view.footprint;
    let mut fields = vec![
        ("aim", vec3(view.aim)),
        (
            "aim_point",
            view.aim_point
                .map_or(Variant::Nil, |point| vec2(point.x, point.y)),
        ),
        ("club_id", address.club.name().into()),
        ("planning", Variant::Bool(false)),
    ];
    for (key, point) in [
        ("lead_foot_m", footprint.lead_foot_m),
        ("trail_foot_m", footprint.trail_foot_m),
        ("club_entry_m", footprint.club_entry_m),
    ] {
        fields.push((key, vec2(point.x, point.y)));
    }
    let reals: [(&str, Real); 10] = [
        ("aim_offset_rad", address.aim_offset_rad),
        ("stance_open_rad", setup.stance_open_rad),
        ("ball_forward_m", setup.ball_forward_m),
        ("face_open_rad", setup.face_open_rad),
        ("hands_forward_rad", setup.hands_forward_rad),
        ("grip_down_m", setup.grip_down_m),
        ("swing_length", setup.swing_length),
        ("tee_height_m", setup.tee_height_m),
        ("slope_along_rad", address.slope_along_rad),
        ("slope_across_rad", address.slope_across_rad),
    ];
    fields.extend(reals.into_iter().map(|(key, value)| (key, value.into())));
    fields.extend([
        ("teed", Variant::Bool(address.teed)),
        ("flagstick_in", Variant::Bool(address.flagstick_in)),
        ("shape", i64::from(address.shape).into()),
        ("height", i64::from(address.height).into()),
        ("slot", address.slot.into()),
        (
            "meter",
            view.meter.as_ref().map_or(Variant::Nil, meter_value),
        ),
    ]);
    fields
}

fn job_name(job: RangeJob) -> &'static str {
    match job {
        RangeJob::Preview | RangeJob::Range => "PreviewJob",
        RangeJob::Breakdown => "BreakdownJob",
    }
}

const RANGE_KEYS: [&str; 17] = [
    "revision",
    "station",
    "target",
    "pad_centre",
    "pad_uphill",
    "pad_grade",
    "pad_half_m",
    "pad_cells",
    "pad_heights",
    "pad_surfaces",
    "lie_surface",
    "lie_patch_half_m",
    "count",
    "mean_carry_m",
    "mean_offline_m",
    "sd_carry_m",
    "sd_offline_m",
];
const OPTION_KEYS: [&str; 3] = ["option", "choice", "applies"];
const MARK_KEYS: [&str; 7] = [
    "carry",
    "rest",
    "landing_point",
    "rest_point",
    "style_id",
    "quality",
    "counted",
];
const LAYOUT_KEYS: [&str; 4] = ["field", "cup", "marker_positions", "marker_yards"];
const AREA_KEYS: [&str; 2] = ["surface", "rect"];
const STATION_KEYS: [&str; 8] = [
    "spots",
    "targets",
    "default_target",
    "lies",
    "lie_follows_club",
    "stances",
    "default_club",
    "plays_to_cup",
];

/// The reference's range view over the fields the range owns, in the order `range_value` writes
/// them. Its text is not in the trace.
fn reference_range(view: &Dict) -> Result<Variant> {
    let mut fields = entries(view, &RANGE_KEYS)?;
    fields.push(("options".into(), rows_of(view, "options", &OPTION_KEYS)?));
    fields.push(("history".into(), rows_of(view, "history", &MARK_KEYS)?));
    let layout = dict(view, "layout")?;
    let mut layout_fields = entries(layout, &LAYOUT_KEYS)?;
    layout_fields.push(("areas".into(), rows_of(layout, "areas", &AREA_KEYS)?));
    layout_fields.push((
        "stations".into(),
        rows_of(layout, "stations", &STATION_KEYS)?,
    ));
    fields.push(("layout".into(), Variant::Dict(Dict::new(layout_fields))));
    Ok(Variant::Dict(Dict::new(fields)))
}

fn range_value(view: &RangeView) -> Variant {
    let mut fields: Vec<(&str, Variant)> = vec![
        ("revision", view.revision.into()),
        ("station", (view.station as i64).into()),
        ("target", (view.target as i64).into()),
        ("pad_centre", vec3(view.pad_centre)),
        ("pad_uphill", vec3(view.pad_uphill)),
        ("pad_grade", view.pad_grade.into()),
        ("pad_half_m", view.pad_half_m.into()),
        ("pad_cells", (view.pad_cells as i64).into()),
        (
            "pad_heights",
            Variant::PackedFloat64Array(view.pad_heights.clone()),
        ),
        (
            "pad_surfaces",
            Variant::PackedInt32Array(view.pad_surfaces.iter().map(|&s| s as i32).collect()),
        ),
        ("lie_surface", (view.lie_surface as i64).into()),
        ("lie_patch_half_m", view.lie_patch_half_m.into()),
        ("count", (view.count as i64).into()),
        ("mean_carry_m", view.mean_carry_m.into()),
        ("mean_offline_m", view.mean_offline_m.into()),
        ("sd_carry_m", view.sd_carry_m.into()),
        ("sd_offline_m", view.sd_offline_m.into()),
    ];
    fields.push((
        "options",
        array(view.options.iter().map(|option| {
            object([
                ("option", (option.option as i64).into()),
                ("choice", (option.choice as i64).into()),
                ("applies", Variant::Bool(option.applies)),
            ])
        })),
    ));
    fields.push((
        "history",
        array(view.history.iter().map(|mark| {
            object([
                ("carry", vec2(mark.carry.x, mark.carry.y)),
                ("rest", vec2(mark.rest.x, mark.rest.y)),
                ("landing_point", vec3(mark.landing_point)),
                ("rest_point", vec3(mark.rest_point)),
                ("style_id", mark.style_id.into()),
                ("quality", mark.quality.into()),
                ("counted", Variant::Bool(mark.counted)),
            ])
        })),
    ));
    fields.push(("layout", layout_value(&view.layout)));
    Variant::Dict(object_dict(fields))
}

fn layout_value(layout: &RangeLayout) -> Variant {
    let rect = |rect: golf_sim::range::layout::Rect| {
        Variant::Rect2(Components {
            values: [rect.position.x, rect.position.y, rect.size.x, rect.size.y],
            width: FloatWidth::Double,
        })
    };
    let points = |points: &[Vec3]| array(points.iter().map(|&point| vec3(point)));
    object([
        ("field", rect(layout.field)),
        ("cup", vec3(layout.cup)),
        ("marker_positions", points(&layout.marker_positions)),
        (
            "marker_yards",
            Variant::PackedInt32Array(layout.marker_yards.iter().map(|&y| y as i32).collect()),
        ),
        (
            "areas",
            array(layout.areas.iter().map(|area| {
                object([
                    ("surface", (area.surface as i64).into()),
                    ("rect", rect(area.rect)),
                ])
            })),
        ),
        (
            "stations",
            array(layout.stations.iter().map(|station| {
                object([
                    ("spots", points(&station.spots)),
                    ("targets", points(&station.targets)),
                    ("default_target", (station.default_target as i64).into()),
                    (
                        "lies",
                        array(station.lies.iter().map(|&lie| (lie as i64).into())),
                    ),
                    ("lie_follows_club", Variant::Bool(station.lie_follows_club)),
                    ("stances", Variant::Bool(station.stances)),
                    ("default_club", station.default_club.name().into()),
                    ("plays_to_cup", Variant::Bool(station.plays_to_cup)),
                ])
            })),
        ),
    ])
}

fn choices_value(setup: &RangeSetup) -> Variant {
    Variant::PackedInt32Array(
        RangeOption::ALL
            .iter()
            .map(|&option| setup.choice(option) as i32)
            .collect(),
    )
}

fn pick(dict: &Dict, keys: &[&str]) -> Result<Variant> {
    Ok(Variant::Dict(Dict::new(entries(dict, keys)?)))
}

fn entries(dict: &Dict, keys: &[&str]) -> Result<Vec<(Variant, Variant)>> {
    keys.iter()
        .map(|&key| Ok((key.into(), canonical(field(dict, key)?))))
        .collect()
}

fn rows_of(dict: &Dict, key: &str, keys: &[&str]) -> Result<Variant> {
    let Variant::Array(rows) = field(dict, key)? else {
        return Err(format!("{key}: expected array").into());
    };
    Ok(Variant::Array(Array::new(
        rows.items
            .iter()
            .map(|row| pick(row.as_dict().ok_or(format!("{key}: expected rows"))?, keys))
            .collect::<Result<_>>()?,
    )))
}

fn field<'a>(dict: &'a Dict, key: &str) -> Result<&'a Variant> {
    dict.get(key)
        .ok_or_else(|| format!("{key}: missing").into())
}

/// A reference value in the form the range's own is written in: vectors and rectangles at double
/// width, and packed floats as doubles.
fn canonical(value: &Variant) -> Variant {
    let double = |values: &[Real]| values.to_vec();
    match value {
        Variant::Vector2(point) => {
            let [x, y] = point.values;
            vec2(x, y)
        }
        Variant::Vector3(point) => {
            let [x, y, z] = point.values;
            vec3(Vec3::new(x, y, z))
        }
        Variant::Rect2(rect) => Variant::Rect2(Components {
            values: rect.values,
            width: FloatWidth::Double,
        }),
        Variant::PackedFloat32Array(values) => Variant::PackedFloat64Array(double(values)),
        Variant::Array(items) => array(items.items.iter().map(canonical)),
        other => other.clone(),
    }
}

fn array(items: impl Iterator<Item = Variant>) -> Variant {
    Variant::Array(Array::new(items.collect()))
}
