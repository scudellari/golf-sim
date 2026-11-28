use golf_sim::{
    observe::{Distance, Observation, ShotReport},
    stroke::results::StrokeResult,
};
use golf_sim_base::{
    Real, Surface, Vec3,
    digest::object,
    variant::{self, Components, Dict, FloatWidth, Variant},
};
use golf_sim_physics::values::units::{FOOT, YARD};
use golf_sim_rules::rulings::Status;

use super::{AddressCase, Fields, Result, id};

pub fn check_last_stroke(
    report: Option<&ShotReport>,
    result: Option<&StrokeResult>,
    id: &str,
) -> Result<()> {
    if report.is_some() != result.is_some() {
        return Err(format!("{id}: last stroke visibility differs").into());
    }
    let Some((report, result)) = report.zip(result) else {
        return Ok(());
    };
    let shot = &result.playback;
    let launch = shot.launch.ok_or("last stroke: missing launch")?;
    if report.end != result.outcome.end
        || report.quality != result.quality
        || report.fat != result.fat
        || report.contact != launch.contact
    {
        return Err(format!("{id}: last stroke classification differs").into());
    }
    if [
        report.carry.exact_m,
        report.total.exact_m,
        report.offline.exact_m,
        report.total_offline.exact_m,
        report.apex_m,
        report.hang_time_s,
        report.land_angle_rad,
        report.ball_speed_mps,
        report.launch_angle_rad,
        report.spin_rate_rad_s,
        report.club_speed_mps,
        report.dynamic_loft_rad,
    ] != [
        shot.carry_m(),
        shot.total_m(),
        shot.carry_side_m(),
        shot.total_side_m(),
        shot.apex_height_m(),
        shot.hang_time_s(),
        shot.land_angle_rad(),
        launch.readout.ball_speed_mps,
        launch.readout.launch_angle_rad,
        launch.readout.spin_rate_rad_s,
        launch.club_speed_mps,
        launch.dynamic_loft_rad,
    ] {
        return Err(format!("{id}: last stroke numbers differ").into());
    }
    Ok(())
}

struct Comparison<'a> {
    id: &'a str,
    failure: Option<String>,
    reference: Vec<(Variant, Variant)>,
    actual: Vec<(Variant, Variant)>,
}

impl Comparison<'_> {
    fn field(&mut self, name: &str, reference: Variant, actual: Variant) {
        self.reference.push((name.into(), reference));
        self.actual.push((name.into(), actual));
    }

    fn fields<const N: usize>(
        &mut self,
        from: &Fields<'_>,
        fields: [(&str, Variant); N],
    ) -> Result<()> {
        for (name, actual) in fields {
            let expected = from.read(name, "value of the expected type", |value| {
                (std::mem::discriminant(value) == std::mem::discriminant(&actual)).then_some(value)
            })?;
            self.field(name, expected.clone(), actual);
        }
        Ok(())
    }

    fn stock_carry(&mut self, hud: &Fields<'_>, actual: Option<Distance>) -> Result<()> {
        let reference = hud.number("stock_carry_m")?;
        if reference.is_infinite() {
            return Err(
                format!("{}stock_carry_m: expected finite carry or NaN", hud.prefix).into(),
            );
        }
        match (reference.is_nan(), actual) {
            (false, Some(actual)) => {
                // The GDScript HUD's _preview_text calls _distance with in_feet set to false.
                self.distance("stock_carry_m", reference, actual, false);
            }
            (true, None) => {}
            _ => {
                self.failure
                    .get_or_insert_with(|| "output.stock_carry_m: visibility differs".into());
            }
        }
        Ok(())
    }

    fn distance(&mut self, name: &str, reference: Real, actual: Distance, putting: bool) {
        // The GDScript HUD rounds putts strictly under 30 m to whole feet.
        let display_unit = |distance| {
            if putting && distance < 30.0 {
                (FOOT, "ft")
            } else {
                (YARD, "yd")
            }
        };
        let (step, unit) = display_unit(reference);
        let (_, actual_unit) = display_unit(actual.exact_m);
        if unit != actual_unit {
            self.failure.get_or_insert_with(|| {
                format!("output.{name}: distance unit {unit} -> {actual_unit}")
            });
            return;
        }
        self.rounding(name, reference, actual.exact_m, step, 0.05);
    }

    fn rounding(&mut self, name: &str, reference: Real, actual: Real, step: Real, bound: Real) {
        let expected_tick = (reference / step).round() as i64;
        let actual_tick = (actual / step).round() as i64;
        if expected_tick != actual_tick {
            let boundary = (expected_tick.min(actual_tick) as Real + 0.5) * step;
            if !same_distance_rounding(reference, actual, step, bound) {
                self.failure.get_or_insert_with(|| {
                    format!("output.{name}: rounded distance {expected_tick} -> {actual_tick}")
                });
                return;
            }
            println!(
                "{} {name}: boundary {boundary:.9} m, Rust {actual:.9} m, reference {reference:.9} m",
                self.id
            );
        }
    }
}

fn compare<'a>(case: &AddressCase<'a>, reading: &Observation) -> Result<Comparison<'a>> {
    let mut cmp = Comparison {
        id: id(case.case),
        failure: None,
        reference: Vec::new(),
        actual: Vec::new(),
    };
    let input = &case.input;
    let output = &case.output;
    let hud = output.nested("hud")?;
    let address = output.nested("address")?;
    let hole = output.nested("hole")?;
    let ground = output.nested("ground")?;
    let ball = reading.ball.ok_or("the core supplied no ball at address")?;
    let wind = reading
        .wind
        .as_ref()
        .ok_or("the core supplied no wind at address")?;
    let read = reading
        .address
        .as_ref()
        .ok_or("the core supplied no address")?;
    let stance = &read.stance;
    cmp.fields(
        output,
        [
            ("ball_position", vector(ball.spot)),
            ("cup", vector(reading.cup)),
        ],
    )?;
    let reference_spot = output.point("ball_position")?;
    let reference_aim = output.point("aim")?;
    let aim_range = hud.number("target_distance_m")?;
    let to_flag = reading
        .to_flag
        .ok_or("the core supplied no flag distance at address")?;
    // This point is reconstructed from the recorded direction. Distance is checked at HUD resolution.
    let reference_aim_point = reference_spot + reference_aim * to_flag.exact_m;
    cmp.field(
        "aim_point",
        super::super::rules::point_value(reference_aim_point),
        vector(read.aim_point),
    );
    cmp.field(
        "mode",
        (case.mode as i64).into(),
        (reading.mode as i64).into(),
    );
    let putting = hud.read("putting", "boolean", |value| match value {
        Variant::Bool(putting) => Some(*putting),
        _ => None,
    })?;
    cmp.distance("target_distance_m", aim_range, to_flag, putting);
    let range = hud.number("range_distance_m")?;
    if range.is_finite() {
        let to_cup = reading
            .to_cup
            .ok_or("output.hud.range_distance_m: the core supplied no range distance")?;
        cmp.distance("range_distance_m", range, to_cup, false);
        cmp.fields(&hud, [("range_rise_m", optional(reading.flag_rise_m))])?;
    }
    cmp.fields(
        &hud,
        [
            ("bag_index", (read.club as i64).into()),
            ("face_half_width_m", read.face_half_width_m.into()),
            ("face_height_m", read.face_height_m.into()),
            ("face_is_wood", Variant::Bool(read.face_is_wood)),
            ("putting", Variant::Bool(read.putting)),
            ("flag_wind_mps", vector(wind.flag_mps)),
            ("felt_wind_mph", wind.felt_mph.into()),
            (
                "air_temperature_c",
                optional(wind.displayed_temperature_c.map(|t| t as Real)),
            ),
        ],
    )?;
    cmp.stock_carry(&hud, read.stock_carry)?;
    cmp.fields(
        &address,
        [
            ("flagstick_in", Variant::Bool(read.flagstick_in)),
            ("club_length_m", read.club_length_m.into()),
            ("club_lie_rad", read.club_lie_rad.into()),
            ("slope_along_rad", stance.slope_along_rad.into()),
            ("slope_across_rad", stance.slope_across_rad.into()),
        ],
    )?;
    cmp.fields(
        &input.nested("ball_lie")?,
        [
            ("surface", (ball.surface as i64).into()),
            ("sit", (ball.sit as i64).into()),
            ("divot", (ball.divot as i64).into()),
            ("ball_height_m", ball.ball_height_m.into()),
            ("grass_height_m", ball.grass_height_m.into()),
            ("grass_density", ball.grass_density.into()),
            ("sand_firmness", ball.sand_firmness.into()),
        ],
    )?;
    cmp.fields(
        &input.nested("address_lie")?,
        [
            ("ball_slope_along_rad", stance.ball_slope_along_rad.into()),
            (
                "lead_foot_surface",
                (stance.lead_foot_surface as i64).into(),
            ),
            (
                "trail_foot_surface",
                (stance.trail_foot_surface as i64).into(),
            ),
            (
                "club_entry_surface",
                (stance.club_entry_surface as i64).into(),
            ),
        ],
    )?;
    cmp.fields(
        &input.nested("wind")?,
        [
            ("felt_mps", vector(wind.felt_vector_mps)),
            ("ground_mps", vector(wind.ground_mps)),
            ("under_trees", Variant::Bool(wind.under_trees)),
        ],
    )?;
    cmp.fields(
        &ground,
        [("wind_mps", vectors(wind.at_heights_mps.clone()))],
    )?;
    let score = &reading.score;
    cmp.fields(
        &hole,
        [
            ("number", score.number.into()),
            ("par", score.par.into()),
            ("length_yd", score.length_yd.into()),
            ("strokes", (score.strokes as i64).into()),
            (
                "stroke",
                (score
                    .next_stroke
                    .ok_or("output.hole.stroke: no next stroke")? as i64)
                    .into(),
            ),
            ("penalties", (score.penalties as i64).into()),
            ("prompt", (reading.prompt as i64).into()),
            ("provisional", Variant::Bool(score.provisional)),
            ("on_green", Variant::Bool(reading.green.is_some())),
            ("relief_available", Variant::Bool(reading.relief_available)),
            (
                "green_speed_m",
                optional(
                    reading
                        .green
                        .as_ref()
                        .and_then(|g| g.overlay.as_ref())
                        .map(|g| g.speed_m),
                ),
            ),
            (
                "landing",
                vector(read.landing.unwrap_or([Real::INFINITY; 3])),
            ),
        ],
    )?;
    let card = hole.read("card", "array", |value| match value {
        Variant::Array(card) => Some(card),
        _ => None,
    })?;
    let mut reference_card = card.clone();
    let mut card_distances = Vec::with_capacity(card.items.len());
    for (index, row) in reference_card.items.iter_mut().enumerate() {
        let prefix = format!("{}card[{index}].", hole.prefix);
        let Variant::Dict(dict) = row else {
            return Err(format!("{prefix} expected dictionary").into());
        };
        let fields = Fields { dict, prefix };
        let distance = fields.number("distance_m")?;
        if !distance.is_finite() || distance < 0.0 {
            return Err(format!(
                "{}distance_m: expected nonnegative finite distance",
                fields.prefix
            )
            .into());
        }
        // The oracle records cards at address and omits the ruling text.
        let near_green = fields.integer("rest_surface")? == Surface::Green as i64;
        card_distances.push((distance, near_green));
        let cell = dict.get_mut("distance_m").ok_or("card distance missing")?;
        *cell = card_distance(distance, near_green);
    }
    let actual_card = score
        .card
        .iter()
        .enumerate()
        .map(|(index, shot)| {
            let distance = shot.distance.exact_m;
            let near_green = shot.rest_surface == Surface::Green || shot.status == Status::Holed;
            let unit = card_unit(distance, near_green);
            let actual = card_distance(distance, near_green);
            let distance = match card_distances.get(index) {
                Some(&(expected, green))
                    if card_unit(expected, green) == unit
                        && same_distance_rounding(expected, distance, unit, 0.05) =>
                {
                    card_distance(expected, green)
                }
                _ => actual,
            };
            object([
                ("number", (shot.number as i64).into()),
                ("from", vector(shot.from)),
                ("rest", vector(shot.rest)),
                ("distance_m", distance),
                ("rest_surface", (shot.rest_surface as i64).into()),
                ("penalty_strokes", (shot.penalties as i64).into()),
            ])
        })
        .collect();
    cmp.field(
        "card",
        Variant::Array(reference_card),
        Variant::Array(variant::Array::new(actual_card)),
    );
    compare_preview(&mut cmp, input, &hud, read.preview.as_ref())?;
    Ok(cmp)
}

fn card_distance(distance: Real, near_green: bool) -> Variant {
    let unit = card_unit(distance, near_green);
    // Project both the displayed number and unit as numeric fields.
    Variant::Vector2(Components {
        values: [(distance / unit).round(), unit],
        width: FloatWidth::Double,
    })
}

fn card_unit(distance: Real, near_green: bool) -> Real {
    if near_green && distance < 30.0 {
        FOOT
    } else {
        YARD
    }
}

fn same_distance_rounding(reference: Real, actual: Real, step: Real, bound: Real) -> bool {
    let expected_tick = (reference / step).round() as i64;
    let actual_tick = (actual / step).round() as i64;
    let boundary = (expected_tick.min(actual_tick) as Real + 0.5) * step;
    expected_tick == actual_tick
        || (expected_tick.abs_diff(actual_tick) == 1
            && (reference - boundary).abs() <= bound
            && (actual - boundary).abs() <= bound)
}

fn compare_preview(
    cmp: &mut Comparison<'_>,
    input: &Fields<'_>,
    hud: &Fields<'_>,
    preview: Option<&golf_sim::observe::PreviewReading>,
) -> Result<()> {
    let line = hud.read(
        "putt_line",
        "PackedVector3Array with finite coordinates",
        |value| match value {
            Variant::PackedVector3Array(line)
                if line.values.iter().flatten().all(|v| v.is_finite()) =>
            {
                Some(line)
            }
            _ => None,
        },
    )?;
    let source = match input.get("preview")? {
        Variant::Nil => None,
        _ => Some(input.nested("preview")?),
    };
    if let Some((source, preview)) = source.zip(preview) {
        cmp.fields(
            &source,
            [
                ("plays_like_m", optional(preview.plays_like_m)),
                ("carry_m", optional(preview.carry.map(|d| d.exact_m))),
                ("carry_to_target_m", optional(preview.carry_to_target_m)),
                ("aloft", (preview.aloft as i64).into()),
                ("wind_aloft_mps", vector(preview.wind_aloft_mps)),
            ],
        )?;
        if let Some(yd) = preview.displayed_plays_like_yd {
            let exact = preview
                .plays_like_m
                .ok_or("output.hud.plays_like_m: missing exact distance")?;
            let step = 5.0 * YARD;
            if yd / 5 != (exact / step).round() as i64 {
                return Err(format!("{}: displayed plays-like distance differs", cmp.id).into());
            }
            cmp.rounding(
                "displayed_plays_like_m",
                source.number("plays_like_m")?,
                exact,
                step,
                0.1,
            );
        }
        let displayed = preview.displayed_plays_like_yd.map(|yd| yd as Real * YARD);
        let recorded = hud.number("plays_like_m")?;
        if recorded.is_finite() != displayed.is_some() {
            cmp.failure
                .get_or_insert_with(|| "output.hud.plays_like_m: visibility differs".into());
        }
        cmp.fields(
            hud,
            [
                (
                    "nominal_carry_m",
                    optional(preview.nominal_carry.map(|d| d.exact_m)),
                ),
                (
                    "nominal_roll_m",
                    optional(preview.nominal_roll.map(|d| d.exact_m)),
                ),
            ],
        )?;
        let reference = line;
        let actual = &preview.putt_line;
        let shared = actual.len().min(reference.values.len());
        if actual.len() != reference.values.len() {
            if shared == 0 || actual.len().abs_diff(reference.values.len()) != 1 {
                cmp.field(
                    "putt_line",
                    vectors(reference.values.clone()),
                    vectors(actual.clone()),
                );
                return Ok(());
            }
            let range = |p: [Real; 3], start: [Real; 3]| {
                let [x, y, z] = p;
                let [x0, y0, z0] = start;
                Vec3::new(x - x0, y - y0, z - z0).length()
            };
            let sample = |points: &[[Real; 3]]| -> Result<(Real, Real)> {
                let first = *points.first().ok_or("putt_line: no initial sample")?;
                let shared_sample = *points
                    .get(shared - 1)
                    .ok_or("putt_line: no common sample")?;
                let last = *points.last().ok_or("putt_line: no last sample")?;
                Ok((range(shared_sample, first), range(last, first)))
            };
            let (rust, rust_last) = sample(actual)?;
            let (oracle, oracle_last) = sample(&reference.values)?;
            if (rust - 0.9).abs() > 0.05
                || (oracle - 0.9).abs() > 0.05
                || (rust < 0.9) != (actual.len() > reference.values.len())
                || (oracle < 0.9) != (reference.values.len() > actual.len())
            {
                cmp.field(
                    "putt_line",
                    vectors(reference.values.clone()),
                    vectors(actual.clone()),
                );
                return Ok(());
            }
            println!(
                "{} putt line: cutoff 0.9 m, shared Rust {rust:.9} m and reference {oracle:.9} m, last Rust {rust_last:.9} m and reference {oracle_last:.9} m",
                cmp.id
            );
        }
        cmp.field(
            "putt_line",
            vectors(reference.values.iter().take(shared).copied().collect()),
            vectors(actual.iter().take(shared).copied().collect()),
        );
    } else if !line.values.is_empty() {
        cmp.field(
            "putt_line",
            vectors(line.values.clone()),
            vectors(Vec::new()),
        );
    }
    Ok(())
}

fn vector(values: [Real; 3]) -> Variant {
    Variant::Vector3(Components {
        values,
        width: FloatWidth::Double,
    })
}

fn vectors(values: Vec<[Real; 3]>) -> Variant {
    Variant::PackedVector3Array(Components {
        values,
        width: FloatWidth::Double,
    })
}

fn optional(value: Option<Real>) -> Variant {
    value.unwrap_or(Real::NAN).into()
}

pub(super) fn run(
    hole: &golf_sim::hole::Hole,
    case: &AddressCase<'_>,
    last_stroke: Option<&StrokeResult>,
) -> super::Result<super::Pair> {
    let bytes = hole.record().to_bytes()?;
    let reading = hole.observe(case.mode);
    if hole.record().to_bytes()? != bytes {
        return Err("observation changed the record".into());
    }
    check_last_stroke(reading.last_stroke.as_ref(), last_stroke, id(case.case))?;
    let comparison = compare(case, &reading)?;
    if let Some(error) = comparison.failure {
        return Err(error.into());
    }
    Ok((
        Variant::Dict(Dict::new(comparison.reference)),
        Variant::Dict(Dict::new(comparison.actual)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use golf_sim::observe::DistanceDisplay;

    #[test]
    fn card_distance_uses_whole_yards_or_feet_at_the_green() {
        assert_eq!(card_distance(212.15, false), card_distance(212.2166, false));
        let display = |distance, green| match card_distance(distance, green) {
            Variant::Vector2(value) => value.values,
            other => panic!("unexpected card distance {other:?}"),
        };
        assert_eq!(display(212.15, false), [232.0, YARD]);
        assert_ne!(card_distance(212.15, false), card_distance(213.0, false));
        assert_eq!(display(1.05, true), [3.0, FOOT]);
        assert_eq!(display(1.05, false), [1.0, YARD]);
        assert_eq!(display(30.0, true), [33.0, YARD]);
    }

    #[test]
    fn stock_carry_matches_the_displayed_whole_yards() {
        for (reference, actual, expected_failure) in [
            (30.0, Some(30.14), false),
            (30.0, Some(31.0), true),
            (0.8, Some(1.1), false),
            (Real::NAN, None, false),
            (30.0, None, true),
            (Real::NAN, Some(30.0), true),
        ] {
            let hud = object([("stock_carry_m", reference.into())]);
            let mut comparison = Comparison {
                id: "carry",
                failure: None,
                reference: Vec::new(),
                actual: Vec::new(),
            };
            comparison
                .stock_carry(
                    &Fields::root(hud.as_dict().unwrap()),
                    actual.map(|exact_m| Distance {
                        exact_m,
                        display: DistanceDisplay::Yards((exact_m / YARD).round() as i64),
                    }),
                )
                .unwrap();
            let difference = golf_sim_base::corpus::first_difference_with(
                &Variant::Dict(Dict::new(comparison.reference)),
                &Variant::Dict(Dict::new(comparison.actual)),
                |_| {
                    Some(golf_sim_base::corpus::Tolerance {
                        absolute: 0.05,
                        relative: 0.0,
                    })
                },
            );
            assert_eq!(
                comparison.failure.is_some() || difference.is_some(),
                expected_failure,
                "reference {reference}, computed {actual:?}"
            );
        }
    }

    #[test]
    fn distance_checks_the_reference_hud_rounding() {
        for (name, reference, actual, display, putting, expected_failure) in [
            (
                "short putt",
                1.02,
                1.06,
                DistanceDisplay::TenthsOfFeet(35),
                true,
                false,
            ),
            (
                "short non-putt",
                1.02,
                1.06,
                DistanceDisplay::TenthsOfFeet(35),
                false,
                false,
            ),
            (
                "long putt",
                20.23,
                20.33,
                DistanceDisplay::Yards(22),
                true,
                true,
            ),
            (
                "putt from feet to yards",
                29.99,
                30.0,
                DistanceDisplay::Yards(33),
                true,
                true,
            ),
            (
                "putt from yards to feet",
                30.0,
                29.99,
                DistanceDisplay::Yards(33),
                true,
                true,
            ),
            (
                "at putt feet cutoff",
                30.0,
                30.14,
                DistanceDisplay::Yards(33),
                true,
                false,
            ),
            (
                "range label",
                20.23,
                20.33,
                DistanceDisplay::Yards(22),
                false,
                false,
            ),
        ] {
            let mut comparison = Comparison {
                id: "distance",
                failure: None,
                reference: Vec::new(),
                actual: Vec::new(),
            };
            comparison.distance(
                name,
                reference,
                Distance {
                    exact_m: actual,
                    display,
                },
                putting,
            );
            let difference = golf_sim_base::corpus::first_difference_with(
                &Variant::Dict(Dict::new(comparison.reference)),
                &Variant::Dict(Dict::new(comparison.actual)),
                |_| {
                    Some(golf_sim_base::corpus::Tolerance {
                        absolute: 0.05,
                        relative: 0.0,
                    })
                },
            );
            assert_eq!(
                comparison.failure.is_some() || difference.is_some(),
                expected_failure,
                "{name}: {:?}",
                comparison.failure
            );
        }
    }
}
