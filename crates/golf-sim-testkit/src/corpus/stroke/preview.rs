use golf_sim_base::{
    ClubId, Real, Vec3,
    digest::object,
    trace::NoProbe,
    variant::{Dict, Variant},
};
use golf_sim_conditions::world::World;
use golf_sim_physics::{
    facade as sim,
    plane::{ConstantAir, PlaneGround},
    samplers::{AirSampler, GroundSample, GroundSampler},
    values::{EventKind, Launch, ShotRequest, ShotResult},
};
use golf_sim_stroke::{
    address::Address,
    stroke::{self, StrokeInput},
};

use crate::{
    corpus::{
        physics::{self, flight::carry_rounding_bound, impact, playback},
        read::{self, FieldError},
    },
    tolerance::Layer,
};

use super::delivery;
use super::facade::{
    DerivedChecks, dict_mut, horizontal, impact_request, in_computed, launch_snapshot, magnitude,
    recorded_input, slot, vector,
};

const STEP: Real = f32::EPSILON as Real;

fn in_output(error: FieldError) -> FieldError {
    error.within("output")
}

fn in_operands(error: FieldError) -> FieldError {
    error.within("output.operands")
}

struct ShotAt<'a> {
    request: &'a ShotRequest,
    air: &'a dyn AirSampler,
    ground: &'a dyn GroundSampler,
    playback: bool,
}

impl ShotAt<'_> {
    fn strike(&self) -> Launch {
        sim::strike(self.request, self.air, self.ground, &mut NoProbe)
    }

    fn fly(&self, launch: &Launch) -> ShotResult {
        sim::simulate_launch(
            launch,
            &self.request.ball,
            self.request.time_s,
            self.air,
            self.ground,
            self.request.cup,
            self.playback,
            &mut NoProbe,
        )
    }

    fn carry(&self, launch: &Launch, level: Real) -> Real {
        sim::carry_to_height(
            launch,
            &self.request.ball,
            self.request.time_s,
            self.air,
            self.ground,
            level,
        )
    }

    fn check_carry(&self, launch: &Launch, level: Real, values: [Real; 2], limits: &Layer) -> bool {
        let [reference, actual] = values;
        same_number(reference, actual)
            || limits
                .checkpoint_difference(&reference.into(), &actual.into(), "outcome.carry_m")
                .is_none()
            || (reference - actual).abs()
                <= carry_rounding_bound(
                    launch,
                    &self.request.ball,
                    self.request.time_s,
                    self.air,
                    self.ground,
                    level,
                    actual,
                )
    }

    fn check_launch(
        &self,
        case: &Dict,
        expected: &Variant,
        actual: &Variant,
        limits: &Layer,
    ) -> Result<(), String> {
        if expected == &Variant::Nil && actual == &Variant::Nil {
            return Ok(());
        }
        let reference = expected.as_dict().ok_or("missing recorded launch")?;
        let mut computed = actual.as_dict().ok_or("missing computed launch")?.clone();
        impact::compare_launch_rounding(
            case,
            reference,
            &mut computed,
            self.request,
            self.ground,
            false,
        )?;
        let mut checks = DerivedChecks {
            id: read::text_at(case, "id")?,
            drift: false,
            failure: None,
        };
        checks.launch(reference, &mut computed, true)?;
        if let Some(failure) = checks.failure {
            return Err(failure);
        }
        if let Some(path) =
            limits.checkpoint_difference(expected, &Variant::Dict(computed.clone()), "")
        {
            let detail = match (reference.get(&path), computed.get(&path)) {
                (Some(Variant::Float(a)), Some(Variant::Float(b))) => {
                    format!(" (recorded {:.6e}, computed {:.6e})", a.value(), b.value())
                }
                _ => String::new(),
            };
            return Err(format!("launch {path} exceeds its row{detail}"));
        }
        Ok(())
    }

    fn threshold(
        &self,
        reference: &Variant,
        actual: &ShotResult,
        limits: &Layer,
        matches_record: impl FnOnce(&ShotResult, Real) -> bool,
    ) -> Option<&'static str> {
        let reference = reference.as_dict()?;
        let replay = self.fly(&physics::recorded_launch(reference).ok()?);
        let recorded = physics::shot_snapshot(&replay);
        let computed = physics::shot_snapshot(actual);
        let launch = launch_snapshot(actual.launch?);
        impact::verify_strike_rounding(
            reference,
            read::dict(&launch).ok()?,
            self.request,
            self.ground,
        )
        .ok()?;
        let mut compared = computed;
        impact::compare_shot_launch(
            read::dict(&recorded).ok()?,
            dict_mut(&mut compared).ok()?,
            |expected, actual| {
                *actual = expected.clone();
                Ok(())
            },
        )
        .ok()?;
        let wrap = |shot| object([("playback", shot)]);
        let (threshold, time) =
            playback::first_response_difference(&wrap(recorded), &wrap(compared), limits)?;
        matches_record(&replay, time).then_some(threshold)
    }
}

fn same_number(a: Real, b: Real) -> bool {
    a == b || a.is_nan() && b.is_nan()
}

// Check each side's formula, then propagate the observed operand changes through it.
fn formula(fields: [Real; 2], rebuilt: [Real; 2], reference_rounding: Real) -> Result<(), String> {
    let [expected, actual] = fields;
    let [reference, computed] = rebuilt;
    let within = |a: Real, b: Real, bound: Real| {
        same_number(a, b) || a.is_finite() && b.is_finite() && (a - b).abs() <= bound
    };
    let core_rounding = 4.0 * Real::EPSILON * computed.abs().max(1.0);
    if !within(actual, computed, core_rounding) {
        return Err(format!(
            "computed {actual:.6e} disagrees with its operands ({computed:.6e})"
        ));
    }
    if !within(expected, reference, reference_rounding) {
        return Err(format!(
            "recorded {expected:.6e} disagrees with its operands ({reference:.6e})"
        ));
    }
    let propagated = (reference - computed).abs();
    if !within(
        expected,
        actual,
        propagated + reference_rounding + core_rounding,
    ) {
        return Err(format!(
            "delta {:.6e} exceeds propagated operand bound {:.6e}",
            (expected - actual).abs(),
            propagated + reference_rounding + core_rounding
        ));
    }
    Ok(())
}

/// A flight summary the club hints compare between two nominal shots.
struct Metric {
    key: &'static str,
    row: &'static str,
    derive: fn(&ShotResult) -> Real,
    /// When the shot reaches what the summary describes.
    time: fn(&ShotResult) -> Real,
}

fn end_time(shot: &ShotResult) -> Real {
    shot.events.last().map_or(0.0, |event| event.time_s)
}

const METRICS: [Metric; 3] = [
    Metric {
        key: "carry_m",
        row: "outcome.carry_m",
        derive: ShotResult::carry_m,
        time: |shot| {
            shot.touchdowns
                .first()
                .map_or(end_time(shot), |contact| contact.time_s)
        },
    },
    Metric {
        key: "apex_height_m",
        row: "playback.events[0].position",
        derive: ShotResult::apex_height_m,
        time: |shot| {
            shot.first_event(EventKind::Apex)
                .map_or(end_time(shot), |apex| apex.time_s)
        },
    },
    Metric {
        key: "total_side_m",
        row: "playback.rest_position",
        derive: ShotResult::total_side_m,
        time: end_time,
    },
];

struct PreviewChecks<'a> {
    case: &'a Dict,
    id: &'a str,
    reference: &'a Dict,
    actual: &'a mut Variant,
    limits: &'a Layer,
    failures: Vec<String>,
    recorded_operands: &'a Dict,
    operands: Vec<(&'static str, Variant)>,
}

impl PreviewChecks<'_> {
    fn check(&mut self, field: &str, result: Result<(), String>) -> bool {
        match result {
            Ok(()) => true,
            Err(reason) => {
                self.failures.push(format!("{field}: {reason}"));
                false
            }
        }
    }

    fn formula(
        &mut self,
        key: &str,
        rebuilt: [Real; 2],
        rounding: Real,
        operands_pass: bool,
    ) -> Result<(), String> {
        if !operands_pass {
            self.check(key, Err("operand exceeds its row".into()));
            return Ok(());
        }
        let actual = dict_mut(self.actual).map_err(in_computed)?;
        let values = [
            read::real_at(self.reference, key).map_err(in_output)?,
            read::real_at(actual, key).map_err(in_computed)?,
        ];
        let result = formula(values, rebuilt, rounding);
        if result.is_ok() {
            *slot(actual, key)? = read::field(self.reference, key).map_err(in_output)?.clone();
        }
        self.check(key, result);
        Ok(())
    }

    fn launch(
        &mut self,
        key: &str,
        shot: &ShotAt<'_>,
        reference: &Variant,
        actual: &Variant,
    ) -> bool {
        self.check(
            key,
            shot.check_launch(self.case, reference, actual, self.limits),
        )
    }

    fn carry(
        &mut self,
        key: &str,
        shot: &ShotAt<'_>,
        launch: &Launch,
        height: Real,
        values: [Real; 2],
    ) -> bool {
        self.check(
            key,
            if shot.check_carry(launch, height, values, self.limits) {
                Ok(())
            } else {
                Err(format!(
                    "recorded {:.6e}, computed {:.6e}",
                    values[0], values[1]
                ))
            },
        )
    }

    fn roll(&mut self, shot: &ShotAt<'_>, launch: &Launch) -> Result<(), String> {
        let roll = shot.fly(launch);
        let Some(expected) = self
            .recorded_operands
            .get("roll")
            .and_then(Variant::as_dict)
        else {
            self.check("roll_m", Err("missing recorded roll operand".into()));
            return Ok(());
        };
        let in_roll = |error: FieldError| in_operands(error.within("roll"));
        let actual_launch = roll.launch.map_or(Variant::Nil, launch_snapshot);
        let reference_launch = read::field(expected, "launch").map_err(in_roll)?;
        let launch_ok = self.launch(
            "operands.roll.launch",
            shot,
            reference_launch,
            &actual_launch,
        );
        let reference_rest = read::field(expected, "rest_position").map_err(in_roll)?;
        let rest_matches = |roll: &ShotResult| {
            self.limits
                .checkpoint_difference(
                    reference_rest,
                    &vector(roll.rest_position),
                    "playback.rest_position",
                )
                .is_none()
        };
        let within_row = rest_matches(&roll);
        let threshold = if launch_ok && !within_row {
            shot.threshold(reference_launch, &roll, self.limits, |replay, _| {
                rest_matches(replay)
            })
        } else {
            None
        };
        let rest_ok = self.check(
            "operands.roll.rest_position",
            if within_row || threshold.is_some() {
                Ok(())
            } else {
                Err("rest exceeds its stroke row".into())
            },
        );
        if let Some(threshold) = threshold {
            self.departed_operand("roll", threshold);
        }
        let b =
            read::vec3(reference_rest).map_err(|error| in_roll(error.within("rest_position")))?;
        let origin = reference_launch
            .as_dict()
            .map(|launch| read::vec3_at(launch, "position"))
            .transpose()
            .map_err(|error| in_roll(error.within("launch")))?;
        let reference_roll = origin.map_or(0.0, |a| horizontal(b - a).length());
        let computed_roll = roll.launch.map_or(0.0, |launch| {
            horizontal(roll.rest_position - launch.position).length()
        });
        let scale = origin.map_or(1.0_f64, magnitude).max(magnitude(b)).max(1.0);
        self.formula(
            "roll_m",
            [reference_roll, computed_roll],
            4.0 * STEP * scale,
            launch_ok && rest_ok,
        )?;

        self.operands.push((
            "roll",
            object([
                ("launch", actual_launch),
                ("rest_position", vector(roll.rest_position)),
            ]),
        ));
        Ok(())
    }

    fn departed_operand(&self, name: &str, threshold: &str) {
        crate::corpus::precision::diagnostic(format_args!(
            "case {}: preview operand {name} departs at {threshold}",
            self.id
        ));
    }

    fn nominal(
        &mut self,
        name: &str,
        input: &StrokeInput,
        expected: &Dict,
        standard: &ConstantAir,
        level: &PlaneGround,
    ) -> Result<Hint, String> {
        let request = impact_request(input, stroke::nominal_execution(input), false);
        let shot = ShotAt {
            request: &request,
            air: standard,
            ground: level,
            playback: false,
        };
        let flight = sim::simulate_shot(&request, standard, level, false, &mut NoProbe);
        let in_operand = |error: FieldError| in_operands(error.within(name));
        let reference_launch = read::field(expected, "launch").map_err(in_operand)?;
        let actual_launch = flight.launch.map_or(Variant::Nil, launch_snapshot);
        let launch_ok = self.launch(
            &format!("operands.{name}.launch"),
            &shot,
            reference_launch,
            &actual_launch,
        );
        let recorded = METRICS
            .iter()
            .map(|metric| {
                let value = read::field(expected, metric.key)?;
                let reference = read::real(value).map_err(|error| error.within(metric.key))?;
                Ok((metric, value, reference))
            })
            .collect::<Result<Vec<_>, FieldError>>()
            .map_err(in_operand)?;
        let limits = self.limits;
        let in_row = |metric: &Metric, recorded: &Variant, result: Real| {
            limits
                .checkpoint_difference(recorded, &result.into(), metric.row)
                .is_none()
        };
        let passed = recorded
            .iter()
            .map(|&(metric, value, _)| in_row(metric, value, (metric.derive)(&flight)))
            .collect::<Vec<_>>();
        let threshold = if launch_ok && passed.contains(&false) {
            shot.threshold(
                reference_launch,
                &flight,
                self.limits,
                |replay, response_time| {
                    // The reference launch must reproduce the recorded summaries. A response
                    // can account for a summary only if that summary includes the response.
                    recorded
                        .iter()
                        .zip(&passed)
                        .all(|(&(metric, value, _), &passed)| {
                            in_row(metric, value, (metric.derive)(replay))
                                && (passed
                                    || response_time
                                        <= (metric.time)(replay).min((metric.time)(&flight)))
                        })
                },
            )
        } else {
            None
        };
        if let Some(threshold) = threshold {
            self.departed_operand(name, threshold);
        }
        let operands = recorded
            .iter()
            .zip(passed)
            .map(|(&(metric, _, reference), in_row)| {
                let values = [reference, (metric.derive)(&flight)];
                let [a, b] = values;
                let passed = self.check(
                    &format!("operands.{name}.{}", metric.key),
                    if in_row || threshold.is_some() {
                        Ok(())
                    } else {
                        Err(format!("recorded {a:.6e}, computed {b:.6e}"))
                    },
                ) && launch_ok;
                Operand { values, passed }
            })
            .collect::<Vec<_>>();
        let mut snapshot = vec![("launch", actual_launch)];
        snapshot.extend(
            METRICS
                .iter()
                .zip(&operands)
                .map(|(metric, operand)| (metric.key, operand.values[1].into())),
        );
        Ok(Hint {
            operands,
            snapshot: object(snapshot),
        })
    }

    fn carry_and_roll(
        &mut self,
        here: &ShotAt<'_>,
        launch: &Launch,
        putt: bool,
        launch_ok: bool,
    ) -> Result<bool, String> {
        let height = here.request.position.y;
        let mut carry = [Real::NAN; 2];
        let carry_ok = if putt {
            self.recorded_operands.get("carry_m").is_none()
        } else {
            carry[0] = self
                .recorded_operands
                .get("carry_m")
                .map(read::real)
                .transpose()
                .map_err(|error| in_operands(error.within("carry_m")))?
                .unwrap_or(Real::NAN);
            carry[1] = here.carry(launch, height);
            self.operands.push(("carry_m", carry[1].into()));
            self.carry("operands.carry_m", here, launch, height, carry)
        };
        self.formula(
            "carry_m",
            carry,
            STEP * carry[0].abs().max(1.0),
            launch_ok && carry_ok,
        )?;
        if carry[1].is_nan() {
            self.roll(here, launch)?;
            Ok(false)
        } else {
            self.formula(
                "roll_m",
                [Real::NAN; 2],
                0.0,
                self.recorded_operands.get("roll").is_none(),
            )?;
            Ok(true)
        }
    }

    fn target(
        &mut self,
        target: Option<Vec3>,
        here: &ShotAt<'_>,
        still: &ShotAt<'_>,
        launch: &Launch,
        launch_ok: bool,
    ) -> Result<(), String> {
        let Some(target) = target else {
            for key in ["target_distance_m", "carry_to_target_m", "plays_like_m"] {
                self.formula(key, [Real::NAN; 2], 0.0, true)?;
            }
            return Ok(());
        };
        let start = here.request.position;
        let height = here.ground.sample_ground(target.x, target.z).height_m;
        let standard_launch = still.strike();
        let standard_snapshot = launch_snapshot(standard_launch);
        let operands = self.recorded_operands;
        let (Some(reference_launch), Some(_), Some(_)) = (
            operands.get("standard_launch"),
            operands.get("carry_to_target_m"),
            operands.get("carry_standard_m"),
        ) else {
            self.check(
                "operands",
                Err("missing recorded plays-like operands".into()),
            );
            return Ok(());
        };
        let to_target = [
            read::real_at(operands, "carry_to_target_m").map_err(in_operands)?,
            here.carry(launch, height),
        ];
        let carry_standard = [
            read::real_at(operands, "carry_standard_m").map_err(in_operands)?,
            still.carry(&standard_launch, start.y),
        ];
        let standard_ok = self.launch(
            "operands.standard_launch",
            still,
            reference_launch,
            &standard_snapshot,
        );
        let to_target_ok = self.carry(
            "operands.carry_to_target_m",
            here,
            launch,
            height,
            to_target,
        );
        let carry_standard_ok = self.carry(
            "operands.carry_standard_m",
            still,
            &standard_launch,
            start.y,
            carry_standard,
        );
        self.operands.extend([
            ("carry_to_target_m", to_target[1].into()),
            ("standard_launch", standard_snapshot),
            ("carry_standard_m", carry_standard[1].into()),
        ]);
        let distance = horizontal(target - start).length();
        let scale = magnitude(start).max(magnitude(target)).max(1.0);
        self.formula("target_distance_m", [distance; 2], 4.0 * STEP * scale, true)?;
        self.formula(
            "carry_to_target_m",
            to_target,
            STEP * to_target[0].abs().max(1.0),
            launch_ok && to_target_ok,
        )?;
        let distance = [
            read::real_at(self.reference, "target_distance_m").map_err(in_output)?,
            distance,
        ];
        let plays_like = |distance: Real, carry_standard: Real, to_target: Real| {
            if to_target > 0.0 && carry_standard.is_finite() {
                distance * carry_standard / to_target
            } else {
                Real::NAN
            }
        };
        let plays_like = [
            plays_like(distance[0], carry_standard[0], to_target[0]),
            plays_like(distance[1], carry_standard[1], to_target[1]),
        ];
        self.formula(
            "plays_like_m",
            plays_like,
            2.0 * STEP * plays_like[0].abs().max(1.0),
            launch_ok && standard_ok && to_target_ok && carry_standard_ok,
        )
    }

    fn hints(
        &mut self,
        input: &StrokeInput,
        baseline: Address,
        standard: &ConstantAir,
    ) -> Result<(), String> {
        let fields = ["hint_carry_m", "hint_apex_m", "hint_offline_m"];
        if input.delivery.address.same_as(&baseline) {
            for field in fields {
                self.formula(field, [0.0; 2], 0.0, true)?;
            }
            return Ok(());
        }
        let (Some(mine), Some(theirs)) = (
            self.recorded_operands
                .get("mine")
                .and_then(Variant::as_dict),
            self.recorded_operands
                .get("theirs")
                .and_then(Variant::as_dict),
        ) else {
            self.check("operands", Err("missing recorded hint operands".into()));
            return Ok(());
        };
        let level = PlaneGround::new(GroundSample::default(), input.ball_position());
        let mut stock = input.clone();
        stock.delivery.address = baseline;
        let mine = self.nominal("mine", input, mine, standard, &level)?;
        let theirs = self.nominal("theirs", &stock, theirs, standard, &level)?;
        for (key, (ours, others)) in fields
            .into_iter()
            .zip(mine.operands.iter().zip(&theirs.operands))
        {
            let [a, b] = ours.values;
            let [c, d] = others.values;
            let rounding = STEP * a.abs().max(c.abs()).max((a - c).abs()).max(1.0);
            self.formula(key, [a - c, b - d], rounding, ours.passed && others.passed)?;
        }
        self.operands
            .extend([("mine", mine.snapshot), ("theirs", theirs.snapshot)]);
        Ok(())
    }

    fn compare_other_fields(&mut self) -> Result<(), String> {
        for key in [
            "wind_aloft_mps",
            "wind_here_mps",
            "aloft",
            "putt_line",
            "has_hint",
        ] {
            let a = read::field(self.reference, key).map_err(in_output)?;
            let actual = read::dict(self.actual).map_err(in_computed)?;
            let b = read::field(actual, key).map_err(in_computed)?;
            let result = self
                .limits
                .checkpoint_difference(a, b, key)
                .map_or(Ok(()), |field| Err(format!("{field} exceeds its row")));
            self.check(key, result);
        }
        Ok(())
    }
}

/// One hint operand of a nominal shot: its recorded and computed values, and
/// whether it held.
struct Operand {
    values: [Real; 2],
    passed: bool,
}

struct Hint {
    operands: Vec<Operand>,
    snapshot: Variant,
}

pub(super) fn compare(
    case: &Dict,
    world: &World<'_>,
    limits: &Layer,
    actual: Variant,
    drift: bool,
) -> Result<Variant, String> {
    let reference = read::dict_at(case, "output")?;
    let expected = read::dict_at(reference, "operands").map_err(in_output)?;
    let mut projected = actual.clone();
    let mut checks = PreviewChecks {
        case,
        id: read::text_at(case, "id")?,
        reference,
        actual: &mut projected,
        limits,
        failures: Vec::new(),
        recorded_operands: expected,
        operands: Vec::new(),
    };
    let args = read::dict_at(case, "input")?;
    let input = recorded_input(args)?;
    let target = read::input_at(args, "target", read::vec3)?;
    let start = input.ball_position();
    let ground = world.ground();
    let air = world.air_mean(start);
    let standard = ConstantAir::new(sim::standard_air());
    let mut request = impact_request(&input, stroke::nominal_execution(&input), false);
    request.time_s = world.clock_s();
    request.cup = world.cup(input.flagstick_in);
    let putt = input.delivery.club == ClubId::Putter;
    let here = ShotAt {
        request: &request,
        air: &air,
        ground,
        playback: putt,
    };
    let still = ShotAt {
        air: &standard,
        ..here
    };
    let launch = here.strike();
    let launch_variant = launch_snapshot(launch);
    let launch_ok = checks.launch(
        "operands.launch",
        &here,
        read::field(expected, "launch").map_err(in_operands)?,
        &launch_variant,
    );
    checks.operands.push(("launch", launch_variant));
    let airborne = checks.carry_and_roll(&here, &launch, putt, launch_ok)?;
    checks.target(
        (airborne && target.is_finite()).then_some(target),
        &here,
        &still,
        &launch,
        launch_ok,
    )?;
    let baseline = read::input_at(args, "stock_address", |value| {
        read::nullable(value, |value| delivery::address(read::dict(value)?))
    })?
    .unwrap_or_else(|| stroke::stock(input.delivery.club));
    checks.hints(&input, baseline, &standard)?;
    checks.compare_other_fields()?;
    if !checks.failures.is_empty() {
        return Err(checks.failures.join("; "));
    }
    let operands = checks.operands;
    if expected.entries().len() != operands.len()
        || operands
            .iter()
            .any(|(name, _)| expected.get(name).is_none())
    {
        return Err("operands: preview operand shape differs".into());
    }
    let (result, operands) = if drift {
        (actual, object(operands))
    } else {
        (
            projected,
            read::field(reference, "operands")
                .map_err(in_output)?
                .clone(),
        )
    };
    let mut entries = read::dict(&result).map_err(in_computed)?.entries().to_vec();
    entries.push(("operands".into(), operands));
    Ok(Variant::Dict(Dict::new(entries)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_operand_pair_does_not_hide_an_incorrect_hint_formula() {
        let rounding = 100.0 * STEP;
        let mine = [100.0, 100.02];
        let theirs = [99.99, 100.0];
        let diff = [mine[0] - theirs[0], mine[1] - theirs[1]];
        assert!(formula(diff, diff, rounding).is_ok());
        assert!(formula([diff[0], diff[1] + 0.001], diff, rounding).is_err());
        assert!(formula([diff[0] - 0.001, diff[1]], diff, rounding).is_err());
    }
}
