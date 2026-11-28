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
use golf_sim_course::course::Course;
use golf_sim_stroke::address::Setting;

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
    dict, exact_stroke, get, id, integer, is_easy_refusal, read_record, replay_action, vector,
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
    for (index, entry) in reference.entries.into_iter().enumerate() {
        let at = format!("{id}/entries[{index}]");
        let mut change = None;
        let row = match entry {
            ReferenceEntry::Stroke(facts) => {
                let attempt = facts.attempt;
                let row = transitions.iter().copied().find(|row| {
                    get(row, "call").as_str() == Some("rules.after_stroke")
                        && integer(get(dict(row, "input"), "attempt")) == attempt
                });
                let input = row.map(|row| dict(row, "input"));
                let expected = input.map(|input| dict(input, "outcome"));
                if let Some(input) = input
                    && let Some(path) =
                        reference_difference(get(input, "rules"), &rules::rules_value(hole.rules()))
                {
                    return Err(format!("{at}.input.rules.{path}").into());
                }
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
                if facts.lie.surface != actual.facts.lie.surface {
                    return Err(format!(
                        "{at}.lie.surface {:?} -> {:?}",
                        facts.lie.surface, actual.facts.lie.surface
                    )
                    .into());
                }
                if let Some(difference) =
                    position_difference("lie_spot", facts.lie.spot, facts.rest).or_else(|| {
                        position_difference("lie_spot", facts.lie.spot, actual.facts.lie.spot)
                            .filter(|_| {
                                position_difference("rest", facts.rest, outcome.rest).is_none()
                            })
                    })
                {
                    return Err(format!("{at}.{difference}").into());
                }
                let difference = first_outcome_difference(
                    expected,
                    outcome.end as i64,
                    outcome.rest_surface as i64,
                )
                .or_else(|| position_difference("rest", facts.rest, outcome.rest));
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
                change = models.record_change(probe);
                if let Some(difference) = difference {
                    match record_departure(id, attempt, &difference, change) {
                        Ok(departure) => departures.push(departure),
                        Err(error) if !drift => return Err(error),
                        Err(_) => add(
                            format!("stroke {attempt}: {difference}"),
                            Variant::Bool(true),
                            Variant::Bool(false),
                        ),
                    }
                    stopped = true;
                    break;
                }
                row
            }
            ReferenceEntry::Decision(decision) => {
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
        let actual_rules = rules::rules_value(hole.rules());
        let expected_prompt = PROMPTS[integer(get(dict(snapshot, "prompt"), "kind")) as usize];
        let actual_prompt = hole.prompt().kind;
        let rulings = rules::items(get(expected_rules.as_dict().unwrap(), "rulings"));
        let penalties: i64 = rulings
            .iter()
            .map(|ruling| integer(get(ruling.as_dict().unwrap(), "penalty_strokes")))
            .sum();
        let expected_strokes = rulings.len() as i64 + penalties;
        let actual_strokes = hole.rules().strokes() as i64;
        let difference = if expected_prompt != actual_prompt {
            Some(format!("prompt {expected_prompt:?} -> {actual_prompt:?}"))
        } else if expected_strokes != actual_strokes {
            Some(format!("strokes {expected_strokes} -> {actual_strokes}"))
        } else {
            discrete_difference(expected_rules, &actual_rules)
                .or_else(|| reference_difference(expected_rules, &actual_rules))
                .map(|field| format!("rules.{field}"))
        };
        if let Some(difference) = difference {
            if get(row, "call").as_str() == Some("rules.after_stroke") {
                let attempt = integer(get(dict(row, "input"), "attempt"));
                match record_departure(id, attempt, &difference, change) {
                    Ok(departure) => departures.push(departure),
                    Err(error) if !drift => return Err(error),
                    Err(_) => add(
                        format!("stroke {attempt}: {difference}"),
                        Variant::Bool(true),
                        Variant::Bool(false),
                    ),
                }
                stopped = true;
                break;
            }
            if !drift {
                return Err(format!("{at}: {difference}").into());
            }
        }
        if drift {
            add(
                format!("entry_{index}_rules"),
                expected_rules.clone(),
                actual_rules,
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
    if !drift {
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
    use golf_sim_base::{
        digest::object,
        trace::{Phase, Probe, Source},
    };

    #[test]
    fn record_replay_keeps_lie_surface_strict_on_a_flagstick_stroke() {
        use golf_sim::{
            action::{Action, StrokeChoice, Swing},
            records::hole::decode_envelope,
            setup::HoleSetup,
        };
        use golf_sim_base::{ClubId, Seed, Surface, container::Manifest, variant};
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
        let mut probe = ModelProbe::default();
        hole.act_with_probe(Action::Stroke(choice), &mut probe)
            .unwrap();
        assert!(models.record_change(probe).unwrap().contains("flagstick"));

        let bytes = hole.record().to_bytes().unwrap();
        let mut record = decode_envelope(&bytes).unwrap();
        *record.get_mut("versions").unwrap() = object([
            ("record", "4".into()),
            ("sim", "0.9.1".into()),
            ("stroke", "0.1.8".into()),
            ("rules", "0.3.1".into()),
        ]);
        let case = |record: &Dict| {
            let body = variant::encode(&Variant::Dict(record.clone())).unwrap();
            let mut bytes = bytes[..8].to_vec();
            bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&body);
            object([
                ("id", "record".into()),
                (
                    "output",
                    object([
                        ("bytes", Variant::PackedByteArray(bytes)),
                        ("strokes", (hole.rules().strokes() as i64).into()),
                        ("penalties", (hole.rules().penalties() as i64).into()),
                    ]),
                ),
            ])
        };
        let replay_record =
            |record: &Dict| replay(case(record).as_dict().unwrap(), &course, &[], models, false);
        assert!(
            matches!(replay_record(&record).unwrap().1, CaseOutcome::Compared { departures, .. } if departures.is_empty())
        );
        let Variant::Array(entries) = record.get_mut("entries").unwrap() else {
            unreachable!()
        };
        let Variant::Dict(stroke) = &mut entries.items[0] else {
            unreachable!()
        };
        let Variant::Dict(lie) = stroke.get_mut("lie").unwrap() else {
            unreachable!()
        };
        assert_ne!(integer(get(lie, "surface")), Surface::Bunker as i64);
        *lie.get_mut("surface").unwrap() = (Surface::Bunker as i64).into();
        assert!(
            replay_record(&record)
                .err()
                .unwrap()
                .to_string()
                .contains(".lie.surface")
        );
    }

    #[test]
    fn a_record_mismatch_requires_evidence_of_an_applicable_response_change() {
        let version = |text: &str| {
            object([(
                "oracle",
                object([("versions", object([("tunables.VERSION", text.into())]))]),
            )])
        };
        let mut probe = ModelProbe::default();
        probe.begin_phase(Phase::Bounce);
        probe.value("iron_landing_load", 1.0, "", Source::Computed);
        probe.boundary("terrain_contact_s", 1.0);
        let models = Versions::for_fixture(version("0.9.1").as_dict().unwrap());
        let departure = record_departure(
            "record",
            2,
            "rest_surface 2 -> 3",
            models.record_change(probe),
        )
        .unwrap();
        assert_eq!(departure.field, "stroke 2: rest_surface 2 -> 3");
        assert!(departure.change.contains("green bounce"));
        assert!(
            record_departure(
                "record",
                2,
                "rest_surface 2 -> 3",
                models.record_change(ModelProbe::default())
            )
            .is_err()
        );
    }
}
