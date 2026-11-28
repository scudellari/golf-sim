use std::{collections::BTreeMap, sync::Arc};

use golf_sim::{
    action::ReliefOption,
    hole::Hole,
    records::hole::{DecisionKind, Entry},
};
use golf_sim_base::{
    PromptKind, Real, Vec3,
    corpus::{self, Tolerance},
    variant::{Dict, Variant},
};
use golf_sim_conditions::lies::BallLie;
use golf_sim_course::course::Course;
use golf_sim_physics::{
    samplers::GroundSampler,
    values::{Cup, EndReason},
};
use golf_sim_stroke::{address::Setting, results::End};

use crate::{
    corpus::{
        FixtureRun, Result,
        physics::models::{ModelProbe, Versions},
        projection::{Projected, rows},
        rules::{self, OPTIONS, PROMPTS},
    },
    reference_records::{EASY_INFO_REFUSAL, ReferenceEntry},
    tolerance::{CaseOutcome, FieldDeparture},
};

use super::{
    Fields, dict, exact_stroke, get, id, integer, is_easy_refusal, read_record, replay_action,
    vector,
};

const POSITION_M: Real = 0.05;

pub(in crate::corpus) fn project(
    fixture: &mut FixtureRun,
    header: &Dict,
    drift: bool,
) -> Result<Vec<Projected>> {
    let companion = fixture.companion("rules/transitions")?;
    let mut by_record = BTreeMap::<_, Vec<_>>::new();
    for row in rows(companion.as_dict().unwrap()) {
        if let Some((record, _)) = id(row).rsplit_once("/rules.") {
            by_record.entry(record).or_default().push(row);
        }
    }
    Ok(rows(header)
        .map(|case| {
            let course = fixture.require_course(case)?;
            let transitions = by_record.get(id(case)).map_or(&[][..], Vec::as_slice);
            match replay(case, &course, transitions, fixture.stroke_models, drift) {
                Err(error) if is_easy_refusal(error.as_ref()) => {
                    Ok((Variant::Nil, CaseOutcome::Refused(EASY_INFO_REFUSAL.into())))
                }
                result => result,
            }
        })
        .collect())
}

fn replay(
    case: &Dict,
    course: &Arc<Course>,
    transitions: &[&Dict],
    models: Versions,
    drift: bool,
) -> Projected {
    let id = id(case);
    let reference = read_record(case, course)?;
    let mut hole = Hole::start(Arc::clone(course), reference.setup)?;
    let mut expected_fields = Vec::new();
    let mut actual_fields = Vec::new();
    let mut add = |name: String, expected: Variant, actual: Variant| {
        expected_fields.push((name.clone(), expected));
        actual_fields.push((name, actual));
    };
    let mut departures = Vec::new();
    let mut previous_rules = None;
    let mut stopped = false;
    let mut followed_recording = false;
    let mut previous_lie: Option<BallLie> = None;
    for (index, entry) in reference.entries.into_iter().enumerate() {
        let at = format!("{id}/entries[{index}]");
        let row = match entry {
            ReferenceEntry::Stroke(facts) => {
                let attempt = facts.attempt;
                let row = transitions.iter().copied().find(|row| {
                    get(row, "call").as_str() == Some("rules.after_stroke")
                        && integer(get(dict(row, "input"), "attempt")) == attempt
                });
                let input = row.map(|row| dict(row, "input"));
                let recorded_outcome = input.map(|input| get(input, "outcome"));
                let expected = recorded_outcome.and_then(Variant::as_dict);
                if let Some(input) = input
                    && let Some(path) =
                        reference_difference(get(input, "rules"), &rules::rules_value(hole.rules()))
                {
                    return Err(format!("{at}.input.rules.{path}").into());
                }
                if let (Some(expected), Some(actual)) = (previous_lie, hole.ball_lie()) {
                    if expected.surface != actual.surface {
                        return Err(format!("{at}.input.lie.surface differs").into());
                    }
                    if let Some(difference) =
                        position_difference("input.lie_spot", expected.spot, actual.spot)
                    {
                        return Err(format!("{at}.{difference}").into());
                    }
                }
                let playback = recorded_playback(case, attempt);
                let before = (followed_recording || playback.is_some()).then(|| hole.clone());
                let mut probe = ModelProbe::default();
                let stroke = hole
                    .act_with_probe(exact_stroke(&facts), &mut probe)
                    .map_err(|error| format!("{at}: {error}"))?
                    .stroke
                    .ok_or_else(|| format!("{at}: missing stroke result"))?;
                let outcome = &stroke.outcome;
                if let Some(expected) = expected {
                    let start = vector(expected, "start");
                    if let Some(difference) = position_difference("start", start, outcome.start) {
                        return Err(format!("{at}.{difference}").into());
                    }
                }
                let Entry::Stroke(actual) = hole.record().entries.last().unwrap() else {
                    return Err(format!("{at}: missing stroke").into());
                };
                for setting in Setting::ALL {
                    if (facts.address.value(setting) - actual.facts.address.value(setting)).abs()
                        > 1e-6
                    {
                        return Err(format!("{at}.address.{} differs", setting.key()).into());
                    }
                }
                if facts.attempt != actual.facts.attempt {
                    return Err(format!("{at}.attempt differs").into());
                }
                if (facts.aim - actual.facts.aim).length() > 1e-6 {
                    return Err(format!("{at}.aim differs").into());
                }
                if (facts.clock_s - actual.facts.clock_s).abs() > 1e-6 {
                    return Err(format!("{at}.clock_s differs").into());
                }
                let lie = actual.facts.lie;
                let rest_spot = Vec3::new(facts.rest.x, facts.lie.spot.y, facts.rest.z);
                if let Some(difference) = position_difference("lie_spot", facts.lie.spot, rest_spot)
                {
                    return Err(format!("{at}.{difference}").into());
                }
                let difference = first_outcome_difference(
                    expected,
                    outcome.end as i64,
                    outcome.rest_surface as i64,
                )
                .or_else(|| position_difference("rest", facts.rest, outcome.rest))
                .or_else(|| {
                    (facts.lie.surface != lie.surface).then(|| {
                        format!("lie.surface {:?} -> {:?}", facts.lie.surface, lie.surface)
                    })
                })
                .or_else(|| position_difference("lie_spot", facts.lie.spot, lie.spot))
                .or_else(|| row.and_then(|row| rules_difference(row, &hole)));
                if drift {
                    for (field, expected, actual) in [
                        ("rest", facts.rest, outcome.rest),
                        ("lie_spot", facts.lie.spot, actual.facts.lie.spot),
                    ] {
                        add(
                            format!("stroke_{attempt}_{field}"),
                            rules::point_value(expected),
                            rules::point_value(actual),
                        );
                    }
                }
                if let Some(difference) = difference {
                    let change = playback
                        .zip(recorded_outcome)
                        .and_then(|(playback, recorded)| {
                            let cup = hole.record().setup.cup(course)?;
                            let reference = rules::read_outcome(recorded);
                            let fields = Fields::root(playback);
                            let end = match fields.integer("end_reason").ok()? {
                                0 => End::AtRest,
                                1 => End::Holed,
                                2 => End::InWater,
                                n if (EndReason::Timeout as i64
                                    ..=EndReason::InvalidInput as i64)
                                    .contains(&n) =>
                                {
                                    End::TimedOut
                                }
                                _ => return None,
                            };
                            if position_difference("rest", reference.rest, facts.rest).is_some()
                                || position_difference(
                                    "rest",
                                    fields.point("rest_position").ok()?,
                                    facts.rest,
                                )
                                .is_some()
                                || fields.integer("rest_surface").ok()?
                                    != reference.rest_surface as i64
                                || end != reference.end
                            {
                                return None;
                            }
                            let world = hole.record().setup.world(course, facts.clock_s)?;
                            let ground = world.ground().sample_ground(facts.rest.x, facts.rest.z);
                            if ground.surface != facts.lie.surface
                                || (ground.height_m - facts.lie.spot.y).abs() > POSITION_M
                            {
                                return None;
                            }
                            models.first_change(probe)?.record_change(
                                playback,
                                &stroke.playback,
                                Cup {
                                    position: cup.position,
                                    flagstick_in: facts.flagstick_in,
                                },
                                outcome.ball_radius_m,
                                POSITION_M,
                            )
                        });
                    match record_departure(id, attempt, &difference, change) {
                        Ok(departure) => {
                            departures.push(departure);
                            followed_recording = true;
                        }
                        Err(error) if !drift => return Err(error),
                        Err(_) => {
                            add(
                                format!("stroke {attempt}: {difference}"),
                                Variant::Bool(true),
                                Variant::Bool(false),
                            );
                            stopped = true;
                            break;
                        }
                    }
                }
                if followed_recording {
                    let mut continuation =
                        before.expect("recorded continuation has a pre-stroke state");
                    let mut recorded_outcome =
                        recorded_outcome.map_or_else(|| outcome.clone(), rules::read_outcome);
                    recorded_outcome.rest = facts.rest;
                    continuation
                        .apply_recorded_stroke(actual.clone(), &recorded_outcome, facts.lie)
                        .map_err(|error| format!("{at}: recorded continuation: {error}"))?;
                    if let Some(difference) =
                        row.and_then(|row| rules_difference(row, &continuation))
                    {
                        return Err(format!("{at}: recorded continuation: {difference}").into());
                    }
                    hole = continuation;
                }
                previous_lie = (!hole.prompt().from_last_spot()).then_some(facts.lie);
                row
            }
            ReferenceEntry::Decision(decision) => {
                previous_lie = None;
                let call = match decision.kind {
                    DecisionKind::GoForward => "rules.go_forward",
                    DecisionKind::Drop => "rules.after_drop",
                    DecisionKind::Place => "rules.place",
                    DecisionKind::Relief => match OPTIONS[decision.option as usize] {
                        ReliefOption::Provisional => "rules.declare_provisional",
                        ReliefOption::Embedded => "rules.embedded_relief",
                        ReliefOption::TemporaryWater
                        | ReliefOption::GroundUnderRepair
                        | ReliefOption::ImmovableObstruction
                        | ReliefOption::BunkerAbnormalOutside => "rules.ask_relief",
                        _ if hole.prompt().kind == PromptKind::Choose => "rules.choose_penalty",
                        _ => "rules.declare_unplayable",
                    },
                };
                let last_attempt = hole
                    .rules()
                    .last()
                    .and_then(|ruling| ruling.attempt)
                    .map_or(-1, |attempt| attempt as i64);
                let mut candidates = transitions.iter().copied().filter(|row| {
                    if get(row, "call").as_str() != Some(call) {
                        return false;
                    }
                    let input = dict(row, "input");
                    rules::items(get(dict(input, "rules"), "rulings"))
                        .last()
                        .map_or(-1, |ruling| {
                            integer(get(ruling.as_dict().unwrap(), "attempt"))
                        })
                        == last_attempt
                });
                let row = candidates.next().map(|first| {
                    std::iter::once(first)
                        .chain(candidates)
                        .find(|row| {
                            previous_rules.is_some_and(|previous| {
                                corpus::first_difference(previous, get(dict(row, "input"), "rules"))
                                    .is_none()
                            })
                        })
                        .unwrap_or(first)
                });
                let expected = Variant::Dict(decision.ruling.clone());
                hole.act(replay_action(ReferenceEntry::Decision(decision)))
                    .map_err(|error| format!("{at}: {error}"))?;
                let Entry::Decision(actual) = hole.record().entries.last().unwrap() else {
                    return Err(format!("{at}: missing decision").into());
                };
                let actual = Variant::Dict(actual.ruling.clone());
                if !drift && let Some(path) = reference_difference(&expected, &actual) {
                    return Err(format!("{at}.ruling.{path}").into());
                }
                if drift {
                    add(format!("entry_{index}_ruling"), expected, actual);
                }
                row
            }
        };
        // The public recorder samples transitions to fit its fixture byte budget.
        // The record still carries rest, lie, decisions, and final counts for every entry.
        let Some(row) = row else {
            previous_rules = None;
            continue;
        };
        let snapshot = dict(row, "output");
        let expected_rules = get(snapshot, "rules");
        previous_rules = Some(expected_rules);
        if !drift
            && get(row, "call").as_str() != Some("rules.after_stroke")
            && let Some(difference) = rules_difference(row, &hole)
        {
            return Err(format!("{at}: {difference}").into());
        }
        if drift {
            add(
                format!("entry_{index}_rules"),
                expected_rules.clone(),
                rules::rules_value(hole.rules()),
            );
        }
    }
    if !stopped {
        let output = dict(case, "output");
        let strokes = hole.rules().strokes() as i64;
        let penalties = hole.rules().penalties() as i64;
        if !drift
            && (strokes != integer(get(output, "strokes"))
                || penalties != integer(get(output, "penalties")))
        {
            return Err(format!("{id}: final stroke or penalty count differs").into());
        }
        add(
            "strokes".into(),
            get(output, "strokes").clone(),
            strokes.into(),
        );
        add(
            "penalties".into(),
            get(output, "penalties").clone(),
            penalties.into(),
        );
    }
    if !drift && !followed_recording {
        assert_replays(course, &hole);
    }
    let snapshot = |fields: Vec<(String, Variant)>| {
        Variant::Dict(Dict::new(
            fields
                .into_iter()
                .map(|(name, value)| (Variant::String(name), value))
                .collect(),
        ))
    };
    Ok((
        snapshot(expected_fields),
        CaseOutcome::Compared {
            actual: snapshot(actual_fields),
            departures,
        },
    ))
}

fn recorded_playback(case: &Dict, attempt: i64) -> Option<&Dict> {
    let input = case.get("input")?.as_dict()?;
    let Variant::Array(strokes) = input.get("strokes")? else {
        return None;
    };
    let stroke = strokes
        .items
        .iter()
        .filter_map(Variant::as_dict)
        .find(|stroke| Fields::root(stroke).integer("attempt").ok() == Some(attempt))?;
    stroke.get("playback")?.as_dict()
}

fn rules_difference(row: &Dict, hole: &Hole) -> Option<String> {
    let snapshot = dict(row, "output");
    let expected_rules = get(snapshot, "rules");
    let expected_prompt = PROMPTS[integer(get(dict(snapshot, "prompt"), "kind")) as usize];
    let actual_prompt = hole.prompt().kind;
    if expected_prompt != actual_prompt {
        return Some(format!("prompt {expected_prompt:?} -> {actual_prompt:?}"));
    }
    let rulings = rules::items(get(expected_rules.as_dict().unwrap(), "rulings"));
    let penalties: i64 = rulings
        .iter()
        .map(|ruling| integer(get(ruling.as_dict().unwrap(), "penalty_strokes")))
        .sum();
    let expected_strokes = rulings.len() as i64 + penalties;
    let actual_strokes = hole.rules().strokes() as i64;
    if expected_strokes != actual_strokes {
        return Some(format!("strokes {expected_strokes} -> {actual_strokes}"));
    }
    let actual_rules = rules::rules_value(hole.rules());
    discrete_difference(expected_rules, &actual_rules)
        .or_else(|| reference_difference(expected_rules, &actual_rules))
        .map(|field| format!("rules.{field}"))
}

fn first_outcome_difference(
    expected: Option<&Dict>,
    end: i64,
    rest_surface: i64,
) -> Option<String> {
    expected
        .into_iter()
        .flat_map(|expected| {
            [
                ("end", integer(get(expected, "end")), end),
                (
                    "rest_surface",
                    integer(get(expected, "rest_surface")),
                    rest_surface,
                ),
            ]
        })
        .find_map(|(field, expected, actual)| {
            (actual != expected).then(|| format!("{field} {expected} -> {actual}"))
        })
}

fn position_difference(field: &str, expected: Vec3, actual: Vec3) -> Option<String> {
    let delta = (expected - actual).length();
    (delta > POSITION_M).then(|| format!("{field} differs by {delta:.6} m"))
}

fn record_departure(
    id: &str,
    attempt: i64,
    difference: &str,
    change: Option<&str>,
) -> Result<FieldDeparture> {
    let field = format!("stroke {attempt}: {difference}");
    let change = change.ok_or_else(|| format!("{id}: {field}"))?;
    Ok(FieldDeparture {
        id: id.to_owned(),
        field,
        change: change.into(),
    })
}

fn discrete_difference(expected: &Variant, actual: &Variant) -> Option<String> {
    fn discrete(value: &Variant) -> Variant {
        match value {
            Variant::Float(_)
            | Variant::Vector2(_)
            | Variant::Vector3(_)
            | Variant::PackedVector2Array(_) => Variant::Nil,
            Variant::Dict(dict) => Variant::Dict(Dict::new(
                dict.entries()
                    .iter()
                    .map(|(key, value)| (key.clone(), discrete(value)))
                    .collect(),
            )),
            Variant::Array(array) => rules::array(array.items.iter().map(discrete)),
            _ => value.clone(),
        }
    }
    corpus::first_difference(&discrete(expected), &discrete(actual))
}
fn reference_difference(expected: &Variant, actual: &Variant) -> Option<String> {
    corpus::first_difference_with(expected, actual, |path| {
        let position = [".x", ".y", ".z"].iter().any(|axis| path.ends_with(axis));
        position.then_some(Tolerance {
            absolute: POSITION_M,
            relative: 0.0,
        })
    })
}

pub fn assert_replays(course: &std::sync::Arc<Course>, hole: &Hole) {
    let bytes = hole.record().to_bytes().unwrap();
    let replay = Hole::resume(course.clone(), &bytes).unwrap();
    assert_eq!(replay.record().to_bytes().unwrap(), bytes);
    assert_eq!(hole.rules(), replay.rules());
    assert_eq!(hole.ball_lie(), replay.ball_lie());
    assert_eq!(hole.clock_s().to_bits(), replay.clock_s().to_bits());
}

#[cfg(test)]
mod tests {
    use super::*;
    use golf_sim_base::digest::object;

    #[test]
    fn record_replay_requires_reference_evidence_for_flagstick_departure() {
        use golf_sim::{
            action::{Action, StrokeChoice, Swing},
            records::hole::decode_envelope,
            setup::HoleSetup,
        };
        use golf_sim_base::{ClubId, Seed, Surface, container::Manifest, trace::NoProbe, variant};
        use golf_sim_physics::values::EventKind;
        use std::path::Path;

        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/courses/test-course");
        let payload = Manifest::read(&dir).unwrap().read_payload(&dir).unwrap();
        let original = Course::parse(&payload).unwrap();
        let setup = HoleSetup::standard(&original, 1, Seed(42));
        let cup = setup.cup(&original).unwrap().position;
        let mut payload = variant::decode(&payload).unwrap();
        let Variant::Dict(root) = &mut payload else {
            unreachable!()
        };
        let Variant::Array(holes) = root.get_mut("holes").unwrap() else {
            unreachable!()
        };
        let Variant::Dict(first) = &mut holes.items[0] else {
            unreachable!()
        };
        let Variant::Array(tees) = first.get_mut("tees").unwrap() else {
            unreachable!()
        };
        let tee = tees
            .items
            .iter_mut()
            .find_map(|tee| match tee {
                Variant::Dict(tee) if get(tee, "id").as_str() == Some(&setup.tee_id) => Some(tee),
                _ => None,
            })
            .unwrap();
        *tee.get_mut("position").unwrap() = rules::point_value(cup + Vec3::new(0.0, 0.0, 0.15));
        let course = Course::parse(&variant::encode(&payload).unwrap()).unwrap();
        let setup = HoleSetup {
            wind_mps: Vec3::ZERO,
            ..HoleSetup::standard(&course, 1, Seed(42))
        };
        let mut hole = Hole::start(course.clone(), setup).unwrap();
        let models = Versions::for_fixture(
            object([(
                "oracle",
                object([("versions", object([("tunables.VERSION", "0.9.1".into())]))]),
            )])
            .as_dict()
            .unwrap(),
        );
        let direction = Vec3::new(0.0, 0.0, -1.0);
        let mut choice = StrokeChoice::stock(ClubId::Putter, direction)
            .with_aim_direction(direction)
            .with_swing(Swing::Exact {
                power: 0.5,
                timing_fault: 0.0,
                strike_m: None,
            });
        choice.flagstick_in = Some(true);
        let before = hole.clone();
        let mut probe = ModelProbe::default();
        let first = hole
            .act_with_probe(Action::Stroke(choice.clone()), &mut probe)
            .unwrap()
            .stroke
            .unwrap();
        assert!(models.first_change(probe).is_some());

        let bytes = hole.record().to_bytes().unwrap();
        let mut record = decode_envelope(&bytes).unwrap();
        *record.get_mut("versions").unwrap() = object([
            ("record", "4".into()),
            ("sim", "0.9.1".into()),
            ("stroke", "0.1.8".into()),
            ("rules", "0.3.1".into()),
        ]);
        let case = |record: &Dict, shots: Vec<Variant>, strokes: i64, penalties: i64| {
            let body = variant::encode(&Variant::Dict(record.clone())).unwrap();
            let mut bytes = bytes[..8].to_vec();
            bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&body);
            object([
                ("id", "record".into()),
                ("input", object([("strokes", rules::array(shots))])),
                (
                    "output",
                    object([
                        ("bytes", Variant::PackedByteArray(bytes)),
                        ("strokes", strokes.into()),
                        ("penalties", penalties.into()),
                    ]),
                ),
            ])
        };
        let replay_record = |record: &Dict| {
            let row = case(
                record,
                vec![],
                hole.rules().strokes() as i64,
                hole.rules().penalties() as i64,
            );
            replay(row.as_dict().unwrap(), &course, &[], models, false)
        };
        assert!(
            matches!(replay_record(&record).unwrap().1, CaseOutcome::Compared { departures, .. } if departures.is_empty())
        );
        let Variant::Array(entries) = record.get_mut("entries").unwrap() else {
            unreachable!()
        };
        let Variant::Dict(stroke) = &mut entries.items[0] else {
            unreachable!()
        };
        let original_rest = get(stroke, "rest").clone();
        let rest = vector(stroke, "rest") + Vec3::new(1.0, 0.0, 0.0);
        *stroke.get_mut("rest").unwrap() = rules::point_value(rest);
        let Variant::Dict(lie) = stroke.get_mut("lie").unwrap() else {
            unreachable!()
        };
        let original_spot = get(lie, "spot").clone();
        *lie.get_mut("spot").unwrap() = rules::point_value(rest);
        let error = replay_record(&record)
            .err()
            .expect("unproved rest difference");
        assert!(error.to_string().contains("rest differs"), "{error}");

        let Variant::Array(entries) = record.get_mut("entries").unwrap() else {
            unreachable!()
        };
        let Variant::Dict(stroke) = &mut entries.items[0] else {
            unreachable!()
        };
        *stroke.get_mut("rest").unwrap() = original_rest;
        let Variant::Dict(lie) = stroke.get_mut("lie").unwrap() else {
            unreachable!()
        };
        *lie.get_mut("spot").unwrap() = original_spot;
        assert_ne!(integer(get(lie, "surface")), Surface::Bunker as i64);
        *lie.get_mut("surface").unwrap() = (Surface::Bunker as i64).into();
        assert!(
            replay_record(&record)
                .err()
                .unwrap()
                .to_string()
                .contains("lie.surface")
        );

        let world = before
            .record()
            .setup
            .world(&course, hole.clock_s())
            .unwrap();
        let Entry::Stroke(entry) = hole.record().entries[0].clone() else {
            unreachable!()
        };
        let lie = (1..=40)
            .flat_map(|i| {
                [
                    Vec3::new(i as Real, 0.0, 0.0),
                    Vec3::new(-(i as Real), 0.0, 0.0),
                ]
            })
            .map(|offset| world.settle(cup + offset, Seed(42), &mut NoProbe))
            .find(|lie| lie.surface != entry.facts.lie.surface && lie.surface != Surface::Water)
            .expect("another playing surface near the cup");
        let mut outcome = first.outcome.clone();
        outcome.end = End::AtRest;
        outcome.rest = lie.spot;
        outcome.rest_surface = lie.surface;
        let mut settled = before.clone();
        settled.apply_recorded_stroke(entry, &outcome, lie).unwrap();
        let transition = object([
            ("call", "rules.after_stroke".into()),
            (
                "input",
                object([
                    ("attempt", 0.into()),
                    ("rules", rules::rules_value(before.rules())),
                    (
                        "outcome",
                        object([
                            ("end", (outcome.end as i64).into()),
                            ("start", rules::point_value(outcome.start)),
                            ("rest", rules::point_value(outcome.rest)),
                            ("rest_surface", (outcome.rest_surface as i64).into()),
                            ("ball_radius_m", outcome.ball_radius_m.into()),
                            ("carry_m", outcome.carry_m.into()),
                            ("total_m", outcome.total_m.into()),
                            ("embedded", Variant::Bool(outcome.embedded)),
                            (
                                "penalty_entry",
                                rules::point_value(Vec3::new(
                                    Real::INFINITY,
                                    Real::INFINITY,
                                    Real::INFINITY,
                                )),
                            ),
                        ]),
                    ),
                ]),
            ),
            (
                "output",
                object([
                    ("rules", rules::rules_value(settled.rules())),
                    (
                        "prompt",
                        object([("kind", (settled.prompt().kind as i64).into())]),
                    ),
                ]),
            ),
        ]);
        settled.act(Action::Stroke(choice)).unwrap();
        let mut finished = decode_envelope(&settled.record().to_bytes().unwrap()).unwrap();
        *finished.get_mut("versions").unwrap() = get(&record, "versions").clone();

        let mut playback = first.playback;
        let contact_time = playback.first_event(EventKind::Obstacle).unwrap().time_s;
        let contact = playback.times.partition_point(|&time| time <= contact_time);
        playback.times.truncate(contact);
        playback.positions.truncate(contact);
        playback
            .times
            .extend([contact_time + 0.001, contact_time + 1.0]);
        playback
            .positions
            .extend([cup + Vec3::new(0.0, 0.02, 0.015), lie.spot]);
        playback.rest_surface = lie.surface;
        playback.rest_position = lie.spot;
        playback.end_reason = EndReason::Rest;
        let check = |record: &Dict, playback: &golf_sim_physics::values::ShotResult| {
            let row = case(
                record,
                vec![object([
                    ("attempt", 0.into()),
                    ("playback", crate::corpus::physics::shot_snapshot(playback)),
                ])],
                settled.rules().strokes() as i64,
                settled.rules().penalties() as i64,
            );
            replay(
                row.as_dict().unwrap(),
                &course,
                &[transition.as_dict().unwrap()],
                models,
                false,
            )
        };
        assert!(
            matches!(check(&finished, &playback).unwrap().1, CaseOutcome::Compared { departures, .. }
                if departures.len() == 1 && departures[0].change.contains("flagstick"))
        );

        let mut too_late = playback.clone();
        too_late.times[contact - 1] += 0.05;
        too_late.times[contact] += 0.05;
        assert!(check(&finished, &too_late).is_err());

        let Variant::Array(entries) = finished.get_mut("entries").unwrap() else {
            unreachable!()
        };
        let Variant::Dict(second) = &mut entries.items[1] else {
            unreachable!()
        };
        *second.get_mut("rest").unwrap() = rules::point_value(lie.spot + Vec3::new(50.0, 0.0, 0.0));
        let error = check(&finished, &playback)
            .err()
            .expect("the later stroke must still be checked");
        assert!(error.to_string().contains("entries[1]"), "{error}");
    }
}
