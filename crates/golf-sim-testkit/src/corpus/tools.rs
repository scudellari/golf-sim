//! `tools/probe`: each recorded call of a course or tuning tool, made again with its recorded
//! arguments and input, and compared with the values the reference tool returned before it
//! printed them.

use golf_sim::{
    range::setup::{RangeOption, RangeSetup},
    setup::StrikeVariant,
    tools::{self, bag, probe, reach, strategy, sweep, tables},
};
use golf_sim_base::ClubId;
use golf_sim_base::variant::{Array, ContainerType, Dict, Variant};
use golf_sim_conditions::lies::Sit;
use golf_sim_physics::values::Contact;
use golf_sim_stroke::wrappers::StrikeQuality;

use golf_sim_course::course::Course;

use super::{
    FixtureRun, Result,
    console::{object, object_dict, vec2},
    projection::{self, Projected, compared, rows},
    read,
};

pub(super) fn probe(run: &mut FixtureRun, header: &Dict) -> Vec<Projected> {
    rows(header)
        .map(|case| {
            let expected = read::field(case, "output")?.clone();
            let actual = if read::text_at(case, "tool")? == "reach_probe" {
                // The case id names the course: probe/reach_probe/<course>/<n>.
                let course = projection::id(case).split('/').nth(2).unwrap_or_default();
                let revision = read::text_at(read::dict_at(case, "output")?, "course_revision")?;
                match run.open_course(course, revision) {
                    Ok(course) => reach_probe(&course, read::dict_at(case, "args")?)?,
                    Err(outcome) => return Ok((Variant::Nil, *outcome)),
                }
            } else {
                call(case)?
            };
            Ok(compared((
                expected.clone(),
                with_version(actual, &expected),
            )))
        })
        .collect()
}

/// The reference's version names the reference, not a value a port computes, so the output
/// takes it from the recording.
fn with_version(actual: Variant, expected: &Variant) -> Variant {
    let (Variant::Dict(actual), Some(version)) = (
        &actual,
        expected.as_dict().and_then(|output| output.get("golfsim")),
    ) else {
        return actual;
    };
    let mut entries = actual.entries().to_vec();
    entries.insert(1.min(entries.len()), ("golfsim".into(), version.clone()));
    Variant::Dict(Dict::new(entries))
}

fn call(case: &Dict) -> Result<Variant> {
    let tool = read::text_at(case, "tool")?;
    Ok(match tool {
        "shot_probe" => shot_probe(read::dict_at(case, "input")?)?,
        "bag_yardages" => table(bag::rows().iter().map(bag_row)),
        "fat_table" => {
            let args = read::dict_at(case, "args")?;
            let label = read::text_at(args, "lie")?;
            let surface =
                tables::lie(label).ok_or_else(|| format!("args.lie: no lie {label:?}"))?;
            let rows = tables::fat_rows(
                club(read::text_at(args, "club")?)?,
                surface,
                read::real_at(args, "speed")?,
                read::real_at(args, "attack")?,
                read::real_at(args, "loft")?,
            );
            table(rows.iter().map(fat_row))
        }
        "tee_table" => {
            let args = read::dict_at(case, "args")?;
            let clubs = read::items_at(args, "clubs")?
                .iter()
                .map(|name| club(read::text(name)?))
                .collect::<Result<Vec<_>>>()?;
            table(tables::tee_rows(&clubs).iter().map(tee_row))
        }
        "lie_table" => {
            let args = read::dict_at(case, "args")?;
            let names = |key| -> Result<Vec<&str>> {
                Ok(read::items_at(args, key)?
                    .iter()
                    .map(read::text)
                    .collect::<read::Read<Vec<_>>>()?)
            };
            let preset = read::text_at(args, "preset")?;
            let setup = tables::LieSetup::new(read::real_at(args, "grade")?, preset)
                .ok_or_else(|| format!("args.preset: no starter preset or shot type {preset:?}"))?;
            let rows = tables::lie_rows(
                &names("clubs")?,
                &names("lies")?,
                read::integer_at(args, "seeds")?,
                &setup,
            );
            table(rows.iter().map(lie_row))
        }
        "sweep_swing" => {
            let args = read::dict_at(case, "args")?;
            let label = read::text_at(args, "lie")?;
            let lie = match label {
                "opening" => None,
                label => Some(
                    RangeSetup::new(golf_sim_base::Seed(0))
                        .labels(RangeOption::Lie)
                        .iter()
                        .position(|name| name == label)
                        .ok_or_else(|| format!("args.lie: the range tee has no lie {label:?}"))?,
                ),
            };
            let variant = if read::text_at(args, "variant")?.eq_ignore_ascii_case("b") {
                StrikeVariant::B
            } else {
                StrikeVariant::A
            };
            let strokes = sweep::rows(
                club(read::text_at(args, "club")?)?,
                lie,
                variant,
                read::integer_at(args, "seeds")?,
            );
            table(strokes.iter().map(sweep_stroke))
        }
        _ => return Err(format!("{tool}: no port of this tool").into()),
    })
}

/// The reference's row functions return `Array[Dictionary]`.
const DICTIONARY: u32 = 27;

fn table(rows: impl Iterator<Item = Variant>) -> Variant {
    let rows = Array::typed(ContainerType::Builtin(DICTIONARY), rows.collect());
    object([("rows", Variant::Array(rows))])
}

fn bag_row(row: &bag::BagRow) -> Variant {
    object([
        ("club", row.club.name().into()),
        ("club_mph", row.club_mph.into()),
        ("attack_deg", row.attack_deg.into()),
        ("dynamic_loft_deg", row.dynamic_loft_deg.into()),
        ("face_to_path_deg", row.face_to_path_deg.into()),
        ("strike_toe_mm", row.strike_toe_mm.into()),
        ("strike_up_mm", row.strike_up_mm.into()),
        ("ball_mph", row.ball_mph.into()),
        ("launch_deg", row.launch_deg.into()),
        ("spin_rpm", row.spin_rpm.into()),
        ("apex_yd", row.apex_yd.into()),
        ("land_deg", row.land_deg.into()),
        ("carry_yd", row.carry_yd.into()),
        ("total_yd", row.total_yd.into()),
        ("reference_yd", row.reference_yd.into()),
    ])
}

fn club(name: &str) -> Result<ClubId> {
    ClubId::from_name(name).ok_or_else(|| format!("no club {name:?}").into())
}

fn contact(contact: Contact) -> Variant {
    tools::contact_key(contact).into()
}

fn fat_row(row: &tables::FatRow) -> Variant {
    object([
        ("sole_mm", row.sole_mm.into()),
        ("behind_cm", row.behind_cm.into()),
        ("speed_left_pct", row.speed_left_pct.into()),
        ("soil_alone_pct", row.soil_alone_pct.into()),
        ("face_blocked", row.face_blocked.into()),
        ("contact", contact(row.contact)),
        ("fat", Variant::Bool(row.fat)),
    ])
}

fn tee_row(row: &tables::TeeRow) -> Variant {
    object([
        ("club", row.club.name().into()),
        ("tee_in", row.tee_in.into()),
        ("attack_deg", row.attack_deg.into()),
        ("dynamic_loft_deg", row.dynamic_loft_deg.into()),
        ("sole_mm", row.sole_mm.into()),
        ("launch_deg", row.launch_deg.into()),
        ("strike_up_mm", row.strike_up_mm.into()),
        ("spin_rpm", row.spin_rpm.into()),
        ("carry_yd", row.carry_yd.into()),
        ("drift_up_mm", row.drift_up_mm.into()),
        ("contact", contact(row.contact)),
    ])
}

fn lie_row(row: &tables::LieRow) -> Variant {
    let sit = match row.sit {
        Sit::Up => "up",
        Sit::Normal => "normal",
        Sit::Down => "down",
    };
    let quality = match row.quality {
        StrikeQuality::Pure => "PURE",
        StrikeQuality::Solid => "SOLID",
        StrikeQuality::Mishit => "MISHIT",
    };
    object([
        ("club", row.club.name().into()),
        ("lie", row.lie.into()),
        ("sit", sit.into()),
        ("carry_yd", row.carry_yd.into()),
        ("carry_pct", row.carry_pct.into()),
        ("launch_deg", row.launch_deg.into()),
        ("strike_up_mm", row.strike_up_mm.into()),
        ("contact", contact(row.contact)),
        ("speed_at_ball_pct", row.speed_at_ball_pct.into()),
        ("ground_behind_cm", row.ground_behind_cm.into()),
        ("ground_depth_mm", row.ground_depth_mm.into()),
        ("quality", quality.into()),
        ("fat", Variant::Bool(row.fat)),
        ("near_good_median_pct", row.near_good_median_pct.into()),
        ("near_good_worst_pct", row.near_good_worst_pct.into()),
        ("near_good_fat", row.near_good_fat.into()),
        ("near_good_mishit", row.near_good_mishit.into()),
        ("near_good_swings", row.near_good_swings.into()),
    ])
}

fn optional_real(dict: &Dict, key: &str) -> Result<Option<f64>> {
    dict.get(key)
        .map(read::real)
        .transpose()
        .map_err(Into::into)
}

fn shot_probe(input: &Dict) -> Result<Variant> {
    let cases = read::items_at(input, "cases")?
        .iter()
        .map(|case| -> Result<probe::Case> {
            let case = read::dict(case)?;
            let real =
                |key, default| -> Result<f64> { Ok(optional_real(case, key)?.unwrap_or(default)) };
            let clubs = case
                .get("clubs")
                .map(|clubs| -> Result<Vec<String>> {
                    Ok(read::items(clubs)?
                        .iter()
                        .map(|name| read::text(name).map(str::to_owned))
                        .collect::<read::Read<_>>()?)
                })
                .transpose()?;
            Ok(probe::Case {
                id: case
                    .get("id")
                    .map(read::text)
                    .transpose()?
                    .unwrap_or_default()
                    .to_owned(),
                clubs,
                grade_pct: real("grade_pct", 0.0)?,
                cross_pct: optional_real(case, "cross_pct")?,
                wind_mps: real("wind_mps", 0.0)?,
                wind_from_deg: real("wind_from_deg", 0.0)?,
                firmness: real("firmness", 0.5)?,
                moisture: real("moisture", 0.3)?,
                surface: case
                    .get("surface")
                    .map(read::text)
                    .transpose()?
                    .map(str::to_owned),
                green_speed_m: real("green_speed_m", 0.0)?,
                green_from_yd: optional_real(case, "green_from_yd")?,
                green_firmness: optional_real(case, "green_firmness")?,
                driver_mph: optional_real(case, "driver_mph")?,
                target_yd: optional_real(case, "target_yd")?,
                carry_target_yd: optional_real(case, "carry_target_yd")?,
                roll_pace_m: optional_real(case, "roll_pace_m")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let altitude = input
        .get("altitude_m")
        .cloned()
        .unwrap_or(Variant::from(0.0));
    let temperature = input
        .get("temperature_c")
        .cloned()
        .unwrap_or(Variant::from(15.0));
    let spec = probe::Spec {
        altitude_m: optional_real(input, "altitude_m")?.unwrap_or(0.0),
        temperature_c: optional_real(input, "temperature_c")?.unwrap_or(15.0),
        driver_mph: optional_real(input, "driver_mph")?,
        cases,
    };
    let rows = probe::run(&spec).iter().map(probe_case).collect();
    Ok(Variant::Dict(object_dict([
        ("tool", "shot_probe.gd".into()),
        ("driver_mph", bag::DRIVER_MPH.into()),
        ("altitude_m", altitude),
        ("temperature_c", temperature),
        ("cases", Variant::Array(Array::new(rows))),
    ])))
}

fn probe_case(result: &probe::CaseResult) -> Variant {
    let mut fields: Vec<(&str, Variant)> = vec![("id", result.id.as_str().into())];
    match &result.outcome {
        probe::Outcome::Roll {
            roll_pace_m,
            green_speed_m,
            roll_m,
            stops,
        } => {
            fields.extend([
                ("roll_pace_m", (*roll_pace_m).into()),
                ("green_speed_m", (*green_speed_m).into()),
                ("roll_m", (*roll_m).into()),
                ("stops", Variant::Bool(*stops)),
            ]);
        }
        probe::Outcome::Shots {
            shots,
            length_yd,
            driver_mph,
            target,
            carry_target,
        } => {
            fields.push((
                "shots",
                Variant::Array(Array::new(shots.iter().map(probe_shot).collect())),
            ));
            fields.push(("length_yd", (*length_yd).into()));
            if let Some(mph) = driver_mph {
                fields.push(("driver_mph", (*mph).into()));
            }
            if let Some((target, margin)) = target {
                fields.push(("target_yd", (*target).into()));
                fields.push(("margin_yd", (*margin).into()));
            }
            if let Some((target, margin)) = carry_target {
                fields.push(("carry_target_yd", (*target).into()));
                fields.push(("carry_margin_yd", (*margin).into()));
            }
        }
    }
    Variant::Dict(object_dict(fields))
}

fn probe_shot(shot: &probe::Shot) -> Variant {
    match shot {
        probe::Shot::NoStandIn { club } => object([
            ("club", club.as_str().into()),
            ("error", "no stand-in delivery".into()),
        ]),
        probe::Shot::Played {
            club,
            carry_yd,
            total_yd,
            apex_m,
            side_yd,
            run,
        } => {
            let mut fields: Vec<(&str, Variant)> = vec![
                ("club", club.name().into()),
                ("carry_yd", (*carry_yd).into()),
                ("total_yd", (*total_yd).into()),
                ("apex_m", (*apex_m).into()),
            ];
            if let Some(side) = side_yd {
                fields.push(("side_yd", (*side).into()));
            }
            if let Some((run_yd, rest)) = run {
                fields.push(("run_yd", (*run_yd).into()));
                fields.push(("rest", rest.map_or(Variant::Nil, Variant::from)));
            }
            Variant::Dict(object_dict(fields))
        }
    }
}

fn reach_probe(course: &Course, args: &Dict) -> Result<Variant> {
    let hitters = read::dict_at(args, "hitters")?
        .entries()
        .iter()
        .map(|(tee, mph)| -> Result<(String, f64)> {
            Ok((read::text(tee)?.to_owned(), read::real(mph)?))
        })
        .collect::<Result<Vec<_>>>()?;
    let holes = read::items_at(args, "holes")?
        .iter()
        .map(read::integer)
        .collect::<read::Read<Vec<_>>>()?;
    let (hitters, rows) = reach::run(
        course,
        &hitters,
        read::real_at(args, "firmness")?,
        read::real_at(args, "green-speed")?,
        &holes,
    );
    let unheld: i64 = rows.iter().map(reach::HoleReach::cups_not_held).sum();
    let hitters = hitters
        .iter()
        .map(|(tee, mph)| (tee.as_str(), Variant::from(*mph)));
    Ok(Variant::Dict(object_dict([
        ("tool", "reach_probe.gd".into()),
        ("course_revision", course.revision().into()),
        ("hitters", Variant::Dict(object_dict(hitters))),
        (
            "holes",
            Variant::Array(Array::new(rows.iter().map(reach_hole).collect())),
        ),
        ("exit", i64::from(unheld > 0).into()),
    ])))
}

fn reach_hole(hole: &reach::HoleReach) -> Variant {
    let tees = hole.tees.iter().map(|tee| {
        let mut fields: Vec<(&str, Variant)> = vec![
            ("tee", tee.tee.as_str().into()),
            ("yd", tee.yd.into()),
            ("hitter_mph", tee.hitter_mph.into()),
        ];
        if let Some(drive) = &tee.driver {
            fields.push(("driver", reach_shot(drive)));
        }
        Variant::Dict(object_dict(fields))
    });
    let cups = hole.cups.iter().map(|cup| {
        object([
            ("cup", cup.cup.as_str().into()),
            ("held", Variant::Bool(cup.held)),
        ])
    });
    object([
        ("hole", hole.hole.into()),
        ("par", hole.par.into()),
        ("tees", Variant::Array(Array::new(tees.collect()))),
        (
            "middle_tee_plan",
            Variant::Array(Array::new(
                hole.middle_tee_plan.iter().map(reach_shot).collect(),
            )),
        ),
        (
            "strokes_to_green",
            (hole.middle_tee_plan.len() as i64).into(),
        ),
        ("reached_green", Variant::Bool(hole.reached_green)),
        ("cups", Variant::Array(Array::new(cups.collect()))),
        ("cups_not_held", hole.cups_not_held().into()),
    ])
}

fn reach_shot(shot: &reach::ReachShot) -> Variant {
    let zone = tools::zone_key(shot.zone);
    let end = tools::end_key(shot.end);
    let reals = |values: &[f64]| {
        Variant::Array(Array::new(
            values.iter().map(|&v| Variant::from(v)).collect(),
        ))
    };
    object([
        ("club", shot.club.name().into()),
        ("carry_yd", shot.carry_yd.into()),
        ("total_yd", shot.total_yd.into()),
        (
            "rest",
            shot.rest.as_deref().unwrap_or("off the course").into(),
        ),
        ("zone", zone.into()),
        ("end", end.into()),
        ("rest_at", reals(&shot.rest_at)),
        ("carry_m", shot.carry_m.into()),
        ("total_m", shot.total_m.into()),
        (
            "rest_m",
            reals(&[shot.rest_m.x, shot.rest_m.y, shot.rest_m.z]),
        ),
    ])
}

fn sweep_stroke(stroke: &sweep::Stroke) -> Variant {
    let n = stroke.numbers();
    let r = &stroke.report;
    let cell = &stroke.cell;
    object([
        ("seed", stroke.seed.into()),
        ("teed", Variant::Bool(stroke.teed)),
        ("power", r.power.into()),
        ("target_power", r.target_power.into()),
        ("timing_ms", n.timing_ms.into()),
        ("timed_out", Variant::Bool(r.timed_out)),
        ("carry_yd", n.carry_yd.into()),
        ("total_yd", n.total_yd.into()),
        ("offline_yd", n.offline_yd.into()),
        ("apex_ft", n.apex_ft.into()),
        ("ball_mph", n.ball_mph.into()),
        ("club_mph", n.club_mph.into()),
        ("attack_deg", n.attack_deg.into()),
        ("loft_deg", n.loft_deg.into()),
        ("low_point_cm", stroke.low_point_cm.into()),
        ("turf_behind_cm", stroke.turf_behind_cm.into()),
        ("toe_mm", n.toe_mm.into()),
        ("up_mm", n.up_mm.into()),
        ("face_deg", n.face_deg.into()),
        ("path_deg", n.path_deg.into()),
        ("launch_deg", n.launch_deg.into()),
        ("spin_rpm", n.spin_rpm.into()),
        ("quality", n.quality.into()),
        ("shape", n.shape.as_str().into()),
        ("cause", n.cause.as_str().into()),
        ("strike", n.strike.as_str().into()),
        ("fault", n.fault.as_str().into()),
        ("power_words", n.power_words.as_str().into()),
        ("sweep", stroke.sweep.into()),
        ("cell", cell.label.as_str().into()),
        (
            "input",
            object([
                ("power_points", cell.power_points.into()),
                ("ring_windows", cell.ring_windows.into()),
                ("steer_m", vec2(cell.steer_m.x, cell.steer_m.y)),
                ("hand_px", vec2(cell.hand_px.x, cell.hand_px.y)),
            ]),
        ),
    ])
}

/// `tools/strategy`: each recorded hole and seed range planned again on its course, the
/// standard setup's plan and each seed's beside the counts, shares and verdict.
pub(super) fn strategy_cases(run: &mut FixtureRun, header: &Dict) -> Vec<Projected> {
    rows(header)
        .map(|case| {
            let expected = read::field(case, "output")?.clone();
            let args = read::dict_at(case, "args")?;
            let recorded = read::dict_at(read::dict_at(case, "output")?, "run")?;
            // The case id names the course: strategy/<course>/<hole>/<seeds>.
            let course = projection::id(case).split('/').nth(1).unwrap_or_default();
            let course = match run.open_course(course, read::text_at(recorded, "course_revision")?)
            {
                Ok(course) => course,
                Err(outcome) => return Ok((Variant::Nil, *outcome)),
            };
            let planned = strategy::run(
                &course,
                read::integer_at(args, "hole")?,
                read::text_at(args, "tee")?,
                read::integer_at(args, "from")?,
                read::integer_at(args, "seeds")?,
                None,
            )?;
            let summary = strategy::summary(
                &planned,
                read::real_at(args, "min-changed")?,
                read::real_at(args, "min-run-spread-yd")?,
            );
            let actual = object([
                ("run", strategy_run(&planned, course.revision())),
                ("summary", strategy_summary(&summary)),
            ]);
            Ok(compared((expected, actual)))
        })
        .collect()
}

fn vec3(v: golf_sim_base::Vec3) -> Variant {
    Variant::Vector3(golf_sim_base::variant::Components {
        values: [v.x, v.y, v.z],
        width: golf_sim_base::variant::FloatWidth::Single,
    })
}

fn strategy_run(run: &strategy::Run, revision: &str) -> Variant {
    let rounds = run.rounds.iter().map(|round| match round {
        strategy::Round::NoRound { seed, error } => {
            object([("seed", (*seed).into()), ("error", error.as_str().into())])
        }
        strategy::Round::Played {
            seed,
            pin_depth,
            pin_position,
            marker,
            played,
            held,
        } => object([
            ("seed", (*seed).into()),
            ("pin", pin_depth.as_str().into()),
            ("pin_position", vec3(*pin_position)),
            ("marker", vec3(*marker)),
            ("played", choice(played)),
            ("held", choice(held)),
        ]),
    });
    object([
        ("course_revision", revision.into()),
        ("hole", run.hole.into()),
        ("tee", run.tee.as_str().into()),
        ("standard", choice(&run.standard)),
        ("rounds", Variant::Array(Array::new(rounds.collect()))),
    ])
}

fn choice(c: &strategy::Choice) -> Variant {
    let a = c.approach.as_ref();
    object([
        ("key", c.key().as_str().into()),
        ("tee_club", c.tee_club.name().into()),
        ("tee_line_deg", c.tee_line_deg.into()),
        ("tee_total_m", c.tee_total_m.into()),
        ("tee_surface", c.tee_surface.name().into()),
        ("tee_in_play", Variant::Bool(a.is_some())),
        ("approach_m", a.map_or(0.0, |a| a.from_m).into()),
        (
            "approach_plays_like_m",
            a.map_or(0.0, |a| a.plays_like_m).into(),
        ),
        (
            "approach_club",
            a.and_then(|a| a.club).map_or("", ClubId::name).into(),
        ),
        (
            "approach_flight",
            a.and_then(|a| a.flight)
                .map_or("", strategy::Flight::name)
                .into(),
        ),
        ("approach_run_m", a.map_or(0.0, |a| a.run_m).into()),
        ("approach_left_m", a.map_or(0.0, |a| a.left_m).into()),
        (
            "approach_surface",
            a.map_or(golf_sim_base::Surface::Green, |a| a.surface)
                .name()
                .into(),
        ),
    ])
}

fn counts(counts: &strategy::Counts) -> Variant {
    Variant::Dict(object_dict(
        counts
            .iter()
            .map(|(key, n)| (key.as_str(), Variant::from(*n))),
    ))
}

fn strategy_summary(s: &strategy::Summary) -> Variant {
    object([
        (
            "no_round",
            Variant::Array(Array::new(
                s.no_round.iter().map(|line| line.as_str().into()).collect(),
            )),
        ),
        ("plans", counts(&s.plans)),
        ("tee_clubs", counts(&s.tee_clubs)),
        ("tee_lines", counts(&s.tee_lines)),
        ("approach_clubs", counts(&s.approach_clubs)),
        ("flights", counts(&s.flights)),
        ("pins", counts(&s.pins)),
        ("changed_parts", counts(&s.changed_parts)),
        ("runs_yd", Variant::PackedFloat64Array(s.runs_yd.clone())),
        ("out_of_play", s.out_of_play.into()),
        ("by_conditions", s.by_conditions.into()),
        ("by_setup", s.by_setup.into()),
        ("from_standard", s.from_standard.into()),
        ("changed", s.changed.into()),
        ("run_spread_yd", s.run_spread_yd.into()),
        ("ok", Variant::Bool(s.ok)),
    ])
}
