use std::{collections::BTreeMap, sync::Arc};

use golf_sim::{
    action::ReliefOption,
    hole::Hole,
    records::hole::{DecisionKind, Entry},
};
use golf_sim_base::{
    PromptKind, Real, Surface, Vec3,
    corpus::{self, Tolerance},
    trace::NoProbe,
    variant::{Dict, Variant},
};
use golf_sim_conditions::lies::BallLie;
use golf_sim_course::course::Course;
use golf_sim_physics::values::{Cup, EndReason, EventKind};
use golf_sim_stroke::{
    address::Setting,
    results::{End, StrokeOutcome},
};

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

use super::{Fields, exact_stroke, id, is_easy_refusal, read_record, replay_action};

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
            let root = Fields::root(case);
            let call = root.read("call", "string", Variant::as_str)?;
            if call != "hole_record.to_bytes" {
                return Err(format!("call: unknown call {call:?}").into());
            }
            let course = root.nested("input")?.nested("course")?;
            for key in ["id", "revision"] {
                course.read(key, "string", Variant::as_str)?;
            }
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
    let root = Fields::root(case);
    let output = root.nested("output")?;
    let expected_strokes = output.integer("strokes")?;
    let expected_penalties = output.integer("penalties")?;
    let reference = read_record(case, course)?;
    let playbacks = recorded_playbacks(&root.nested("input")?)?;
    let transitions = transitions
        .iter()
        .map(|row| {
            let fields = Fields {
                dict: row,
                prefix: "transition.".into(),
            };
            Ok((fields.read("call", "string", Variant::as_str)?, fields))
        })
        .collect::<Result<Vec<_>>>()?;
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
                let mut row = None;
                for (call, fields) in &transitions {
                    if *call == "rules.after_stroke"
                        && fields.nested("input")?.integer("attempt")? == attempt
                    {
                        row = Some(fields);
                        break;
                    }
                }
                let recorded_outcome = if let Some(row) = row {
                    let input = row.nested("input")?;
                    let expected_rules = input.read("rules", "dictionary", checked_dict)?;
                    if let Some(path) =
                        reference_difference(expected_rules, &rules::rules_value(hole.rules()))
                    {
                        return Err(format!("{at}.input.rules.{path}").into());
                    }
                    Some(read_outcome(&input.nested("outcome")?)?)
                } else {
                    None
                };
                if let Some((expected, actual)) = previous_lie.zip(hole.ball_lie())
                    && let Some(difference) = lie_difference(expected, actual)
                {
                    return Err(format!("{at}.input.{difference}").into());
                }
                let playback = playbacks.get(&attempt);
                let before = (followed_recording || playback.is_some()).then(|| hole.clone());
                let mut probe = ModelProbe::default();
                let stroke = hole
                    .act_with_probe(exact_stroke(&facts), &mut probe)
                    .map_err(|error| format!("{at}: {error}"))?
                    .stroke
                    .ok_or_else(|| format!("{at}: missing stroke result"))?;
                let outcome = &stroke.outcome;
                if let Some(expected) = &recorded_outcome
                    && let Some(difference) =
                        position_difference("start", expected.start, outcome.start)
                {
                    return Err(format!("{at}.{difference}").into());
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
                let difference = first_outcome_difference(recorded_outcome.as_ref(), outcome)
                    .or_else(|| position_difference("rest", facts.rest, outcome.rest))
                    .or_else(|| lie_difference(facts.lie, lie))
                    .or(row
                        .map(|row| rules_difference(row, &hole))
                        .transpose()?
                        .flatten());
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
                    let change = playback.zip(recorded_outcome.as_ref()).and_then(
                        |(playback, reference)| {
                            let cup = hole.record().setup.cup(course)?;
                            if position_difference("rest", reference.rest, facts.rest).is_some()
                                || position_difference("rest", playback.rest, facts.rest).is_some()
                                || playback.surface != reference.rest_surface
                                || playback.end != reference.end
                            {
                                return None;
                            }
                            models.first_change(probe)?.record_change(
                                playback.fields.dict,
                                &stroke.playback,
                                Cup {
                                    position: cup.position,
                                    flagstick_in: facts.flagstick_in,
                                },
                                outcome.ball_radius_m,
                                POSITION_M,
                            )
                        },
                    );
                    if change.is_some() {
                        let setup = &hole.record().setup;
                        let world = setup
                            .world(course, facts.clock_s)
                            .ok_or_else(|| format!("{at}: missing world at recorded rest"))?;
                        let seed = setup
                            .seed
                            .derive(&format!("attempt/{attempt}"))
                            .derive("sit");
                        let settled = world.settle(facts.rest, seed, &mut NoProbe);
                        if let Some(difference) = lie_difference(facts.lie, settled) {
                            return Err(format!("{at}: {difference} at recorded rest").into());
                        }
                    }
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
                    let mut recorded_outcome = recorded_outcome.unwrap_or_else(|| outcome.clone());
                    recorded_outcome.rest = facts.rest;
                    continuation
                        .apply_recorded_stroke(actual.clone(), &recorded_outcome, facts.lie)
                        .map_err(|error| format!("{at}: recorded continuation: {error}"))?;
                    if let Some(difference) = row
                        .map(|row| rules_difference(row, &continuation))
                        .transpose()?
                        .flatten()
                    {
                        return Err(format!("{at}: recorded continuation: {difference}").into());
                    }
                    hole = continuation;
                }
                previous_lie = (!hole.prompt().from_last_spot()).then_some(facts.lie);
                row.map(|row| (row, true))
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
                let mut first = None;
                let mut matching = None;
                for (candidate_call, row) in &transitions {
                    if *candidate_call != call {
                        continue;
                    }
                    let rules = row.nested("input")?.nested("rules")?;
                    let rulings = array(&rules, "rulings")?;
                    let attempt = if let Some(last) = rulings.len().checked_sub(1) {
                        item(&rules, "rulings", rulings, last)?.integer("attempt")?
                    } else {
                        -1
                    };
                    if attempt == last_attempt {
                        first.get_or_insert(row);
                        if previous_rules.is_some_and(|previous| {
                            corpus::first_difference(previous, &Variant::Dict(rules.dict.clone()))
                                .is_none()
                        }) {
                            matching = Some(row);
                            break;
                        }
                    }
                }
                let row = matching.or(first);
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
                row.map(|row| (row, false))
            }
        };
        // The public recorder samples transitions to fit its fixture byte budget.
        // The record still carries rest, lie, decisions, and final counts for every entry.
        let Some((row, is_stroke)) = row else {
            previous_rules = None;
            continue;
        };
        let snapshot = row.nested("output")?;
        let expected_rules = snapshot.read("rules", "dictionary", checked_dict)?;
        previous_rules = Some(expected_rules);
        if !drift
            && !is_stroke
            && let Some(difference) = rules_difference(row, &hole)?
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
        let strokes = hole.rules().strokes() as i64;
        let penalties = hole.rules().penalties() as i64;
        if !drift && (strokes != expected_strokes || penalties != expected_penalties) {
            return Err(format!("{id}: final stroke or penalty count differs").into());
        }
        add("strokes".into(), expected_strokes.into(), strokes.into());
        add(
            "penalties".into(),
            expected_penalties.into(),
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

struct RecordedPlayback<'a> {
    fields: Fields<'a>,
    rest: Vec3,
    surface: Surface,
    end: End,
}

fn recorded_playbacks<'a>(input: &Fields<'a>) -> Result<BTreeMap<i64, RecordedPlayback<'a>>> {
    let strokes = array(input, "strokes")?;
    let mut playbacks = BTreeMap::new();
    for index in 0..strokes.len() {
        let stroke = item(input, "strokes", strokes, index)?;
        let attempt = stroke.integer("attempt")?;
        if stroke.dict.get("playback").is_none() {
            continue;
        }
        let fields = stroke.nested("playback")?;
        let times = fields.read(
            "times",
            "strictly increasing finite PackedFloat64Array",
            |value| match value {
                Variant::PackedFloat64Array(values)
                    if values.iter().all(|v| v.is_finite())
                        && values.windows(2).all(|pair| pair[0] < pair[1]) =>
                {
                    Some(values)
                }
                _ => None,
            },
        )?;
        let positions = fields.read(
            "positions",
            "PackedVector3Array with finite coordinates",
            |value| match value {
                Variant::PackedVector3Array(values)
                    if values.values.iter().flatten().all(|v| v.is_finite()) =>
                {
                    Some(&values.values)
                }
                _ => None,
            },
        )?;
        if times.len() != positions.len() {
            return Err(format!(
                "{}positions: expected {} playback samples, found {}",
                fields.prefix,
                times.len(),
                positions.len()
            )
            .into());
        }
        let point = |index: usize| {
            let [x, y, z] = positions[index];
            Vec3::new(x, y, z)
        };
        let events = array(&fields, "events")?;
        for index in 0..events.len() {
            let event = item(&fields, "events", events, index)?;
            let kind = event.integer("kind")?;
            let time = event.number("time_s")?;
            event.integer("surface")?;
            let position = event.point("position")?;
            let index = times.partition_point(|&sample| sample < time);
            let sample = if times.get(index) == Some(&time) {
                point(index)
            } else if kind == EventKind::Apex as i64 && index > 0 && index < times.len() {
                // The reference estimates the apex between steps without emitting a sample.
                let (before, after) = (times[index - 1], times[index]);
                point(index - 1).lerp(point(index), (time - before) / (after - before))
            } else {
                return Err(format!("{}time_s: no matching playback sample", event.prefix).into());
            };
            if let Some(error) = position_difference("position", position, sample) {
                return Err(format!("{}{error} from playback sample", event.prefix).into());
            }
        }
        let end = match fields.integer("end_reason")? {
            0 => End::AtRest,
            1 => End::Holed,
            2 => End::InWater,
            n if (EndReason::Timeout as i64..=EndReason::InvalidInput as i64).contains(&n) => {
                End::TimedOut
            }
            n => return Err(format!("{}end_reason: unknown value {n}", fields.prefix).into()),
        };
        let rest = fields.point("rest_position")?;
        let surface = choice(&fields, "rest_surface", Surface::ALL)?;
        playbacks.insert(
            attempt,
            RecordedPlayback {
                fields,
                rest,
                surface,
                end,
            },
        );
    }
    Ok(playbacks)
}

fn checked_dict(value: &Variant) -> Option<&Variant> {
    value.as_dict().map(|_| value)
}

fn array<'a>(fields: &Fields<'a>, key: &str) -> Result<&'a [Variant]> {
    fields.read(key, "array", |value| match value {
        Variant::Array(array) => Some(array.items.as_slice()),
        _ => None,
    })
}

fn item<'a>(
    fields: &Fields<'a>,
    key: &str,
    items: &'a [Variant],
    index: usize,
) -> Result<Fields<'a>> {
    let path = format!("{}{key}[{index}]", fields.prefix);
    let dict = items[index]
        .as_dict()
        .ok_or_else(|| format!("{path}: expected dictionary"))?;
    Ok(Fields {
        dict,
        prefix: format!("{path}."),
    })
}

fn choice<T: Copy>(fields: &Fields<'_>, key: &str, choices: &[T]) -> Result<T> {
    let value = fields.integer(key)?;
    usize::try_from(value)
        .ok()
        .and_then(|index| choices.get(index).copied())
        .ok_or_else(|| format!("{}{key}: unknown value {value}", fields.prefix).into())
}

fn read_outcome(fields: &Fields<'_>) -> Result<StrokeOutcome> {
    let no_point = [Real::INFINITY; 3];
    let penalty_entry = fields.read("penalty_entry", "Vector3", |value| match value {
        Variant::Vector3(point) if point.values == no_point => Some(None),
        Variant::Vector3(point) if point.values.iter().all(|v| v.is_finite()) => {
            let [x, y, z] = point.values;
            Some(Some(Vec3::new(x, y, z)))
        }
        _ => None,
    })?;
    Ok(StrokeOutcome {
        end: choice(
            fields,
            "end",
            &[End::AtRest, End::Holed, End::InWater, End::TimedOut],
        )?,
        start: fields.point("start")?,
        rest: fields.point("rest")?,
        rest_surface: choice(fields, "rest_surface", Surface::ALL)?,
        ball_radius_m: fields.number("ball_radius_m")?,
        carry_m: fields.number("carry_m")?,
        total_m: fields.number("total_m")?,
        embedded: fields.read("embedded", "boolean", |value| match value {
            Variant::Bool(value) => Some(*value),
            _ => None,
        })?,
        penalty_entry,
        marks: Vec::new(),
    })
}

fn rules_difference(row: &Fields<'_>, hole: &Hole) -> Result<Option<String>> {
    let snapshot = row.nested("output")?;
    let expected_rules = snapshot.read("rules", "dictionary", checked_dict)?;
    let expected_prompt = choice(&snapshot.nested("prompt")?, "kind", PROMPTS)?;
    let actual_prompt = hole.prompt().kind;
    if expected_prompt != actual_prompt {
        return Ok(Some(format!(
            "prompt {expected_prompt:?} -> {actual_prompt:?}"
        )));
    }
    let rules = snapshot.nested("rules")?;
    let rulings = array(&rules, "rulings")?;
    let mut expected_strokes = rulings.len() as i64;
    for index in 0..rulings.len() {
        let ruling = item(&rules, "rulings", rulings, index)?;
        let penalties = ruling.integer("penalty_strokes")?;
        expected_strokes = expected_strokes
            .checked_add(penalties)
            .ok_or_else(|| format!("{}penalty_strokes: total overflows", ruling.prefix))?;
    }
    let actual_strokes = hole.rules().strokes() as i64;
    if expected_strokes != actual_strokes {
        return Ok(Some(format!(
            "strokes {expected_strokes} -> {actual_strokes}"
        )));
    }
    let actual_rules = rules::rules_value(hole.rules());
    Ok(discrete_difference(expected_rules, &actual_rules)
        .or_else(|| reference_difference(expected_rules, &actual_rules))
        .map(|field| format!("rules.{field}")))
}

fn first_outcome_difference(
    expected: Option<&StrokeOutcome>,
    actual: &StrokeOutcome,
) -> Option<String> {
    let expected = expected?;
    [
        ("end", expected.end as i64, actual.end as i64),
        (
            "rest_surface",
            expected.rest_surface as i64,
            actual.rest_surface as i64,
        ),
    ]
    .into_iter()
    .find_map(|(field, expected, actual)| {
        (actual != expected).then(|| format!("{field} {expected} -> {actual}"))
    })
}

fn position_difference(field: &str, expected: Vec3, actual: Vec3) -> Option<String> {
    let delta = (expected - actual).length();
    (!delta.is_finite() || delta > POSITION_M).then(|| format!("{field} differs by {delta:.6} m"))
}

fn lie_difference(expected: BallLie, actual: BallLie) -> Option<String> {
    if expected.surface != actual.surface {
        return Some(format!(
            "lie.surface {:?} -> {:?}",
            expected.surface, actual.surface
        ));
    }
    if let Some(difference) = position_difference("lie_spot", expected.spot, actual.spot) {
        return Some(difference);
    }
    if expected.sit != actual.sit {
        return Some(format!("lie.sit {:?} -> {:?}", expected.sit, actual.sit));
    }
    if expected.divot != actual.divot {
        return Some(format!(
            "lie.divot {:?} -> {:?}",
            expected.divot, actual.divot
        ));
    }
    [
        (
            "ball_height_m",
            expected.ball_height_m,
            actual.ball_height_m,
        ),
        (
            "grass_height_m",
            expected.grass_height_m,
            actual.grass_height_m,
        ),
        (
            "grass_density",
            expected.grass_density,
            actual.grass_density,
        ),
        (
            "sand_firmness",
            expected.sand_firmness,
            actual.sand_firmness,
        ),
    ]
    .into_iter()
    .find_map(|(field, expected, actual)| {
        let tolerance = 8.0 * f64::from(f32::EPSILON) * expected.abs().max(actual.abs()).max(1.0);
        let delta = (expected - actual).abs();
        (!delta.is_finite() || delta > tolerance)
            .then(|| format!("lie.{field} {expected} -> {actual}"))
    })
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

    fn get<'a>(dict: &'a Dict, key: &str) -> &'a Variant {
        dict.get(key).unwrap_or_else(|| panic!("missing {key}"))
    }

    fn integer(value: &Variant) -> i64 {
        let Variant::Int(number) = value else {
            panic!("expected integer");
        };
        number.value()
    }

    fn vector(dict: &Dict, key: &str) -> Vec3 {
        let Variant::Vector3(vector) = get(dict, key) else {
            panic!("{key}: expected vector");
        };
        let [x, y, z] = vector.values;
        Vec3::new(x, y, z)
    }

    fn mutate(fields: &Dict, path: &str, replacement: Option<Variant>) -> Dict {
        let (name, child) = path.split_once('.').unwrap_or((path, ""));
        Dict::new(
            fields
                .entries()
                .iter()
                .filter_map(|(key, value)| {
                    if key.as_str() != Some(name) {
                        return Some((key.clone(), value.clone()));
                    }
                    let value = if child.is_empty() {
                        replacement.clone()?
                    } else {
                        Variant::Dict(mutate(value.as_dict().unwrap(), child, replacement.clone()))
                    };
                    Some((key.clone(), value))
                })
                .collect(),
        )
    }

    #[test]
    fn record_replay_requires_reference_evidence_for_flagstick_departure() {
        use golf_sim::{
            action::{Action, StrokeChoice, Swing},
            records::hole::decode_envelope,
            setup::HoleSetup,
        };
        use golf_sim_base::{ClubId, Seed, Surface, container::Manifest, variant};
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
        let shot = |playback: &golf_sim_physics::values::ShotResult| {
            object([
                ("attempt", 0.into()),
                ("playback", crate::corpus::physics::shot_snapshot(playback)),
            ])
        };
        let replay_with_playback = |playback| {
            let row = case(
                &record,
                vec![shot(playback)],
                hole.rules().strokes() as i64,
                hole.rules().penalties() as i64,
            );
            replay(row.as_dict().unwrap(), &course, &[], models, false)
        };
        assert!(
            matches!(replay_with_playback(&first.playback).unwrap().1, CaseOutcome::Compared { departures, .. } if departures.is_empty())
        );
        let mut displaced = first.playback.clone();
        displaced.events[0].position.x += 100.0;
        assert!(
            replay_with_playback(&displaced).is_err(),
            "displaced event passed ordinary record replay"
        );
        for (path, bad) in [
            (
                "aim",
                rules::point_value(Vec3::new(direction.x, Real::NAN, direction.z)),
            ),
            (
                "lie.spot",
                rules::point_value(Vec3::new(0.0, Real::INFINITY, 0.0)),
            ),
            (
                "execution.strike_m",
                Variant::Vector2(variant::Components {
                    values: [Real::INFINITY, 0.0],
                    width: variant::FloatWidth::Double,
                }),
            ),
        ] {
            let mut changed = record.clone();
            let Variant::Array(entries) = changed.get_mut("entries").unwrap() else {
                unreachable!()
            };
            entries.items[0] =
                Variant::Dict(mutate(entries.items[0].as_dict().unwrap(), path, Some(bad)));
            let error = replay_record(&changed)
                .err()
                .unwrap_or_else(|| panic!("entries[0].{path}: invalid vector passed"));
            assert!(
                error.to_string().contains(&format!("entries[0].{path}")),
                "{error}"
            );
        }
        let Variant::Array(entries) = record.get_mut("entries").unwrap() else {
            unreachable!()
        };
        let Variant::Dict(stroke) = &mut entries.items[0] else {
            unreachable!()
        };
        let Variant::Dict(lie) = stroke.get_mut("lie").unwrap() else {
            unreachable!()
        };
        let original_sit = integer(get(lie, "sit"));
        *lie.get_mut("sit").unwrap() = ((original_sit + 1) % 3).into();
        let changed_sit = replay_record(&record).err().map(|error| error.to_string());
        let Variant::Array(entries) = record.get_mut("entries").unwrap() else {
            unreachable!()
        };
        let Variant::Dict(stroke) = &mut entries.items[0] else {
            unreachable!()
        };
        let Variant::Dict(lie) = stroke.get_mut("lie").unwrap() else {
            unreachable!()
        };
        *lie.get_mut("sit").unwrap() = original_sit.into();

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
        let sit_seed = hole.record().setup.seed.derive("attempt/0").derive("sit");
        let lie = (1..=40)
            .flat_map(|i| {
                [
                    Vec3::new(i as Real, 0.0, 0.0),
                    Vec3::new(-(i as Real), 0.0, 0.0),
                ]
            })
            .map(|offset| world.settle(cup + offset, sit_seed, &mut NoProbe))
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
        playback.events.retain(|event| event.time_s <= contact_time);
        let apex_time = (playback.times[0] + playback.times[1]) * 0.5;
        let apex = playback
            .events
            .partition_point(|event| event.time_s < apex_time);
        playback.events.insert(
            apex,
            golf_sim_physics::values::ShotEvent {
                kind: EventKind::Apex,
                time_s: apex_time,
                position: playback.position_at(apex_time),
                velocity: Vec3::ZERO,
                spin: Vec3::ZERO,
                surface: lie.surface,
                zone: golf_sim_physics::values::Zone::InPlay,
            },
        );
        playback.events.push(golf_sim_physics::values::ShotEvent {
            kind: EventKind::PureRoll,
            time_s: playback.times[contact],
            position: playback.positions[contact],
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            surface: lie.surface,
            zone: golf_sim_physics::values::Zone::InPlay,
        });
        playback.events.push(golf_sim_physics::values::ShotEvent {
            kind: EventKind::Rest,
            time_s: contact_time + 1.0,
            position: lie.spot,
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            surface: lie.surface,
            zone: golf_sim_physics::values::Zone::InPlay,
        });
        let replay_with = |record: &Dict, shot: Dict, transition: &Dict| {
            let row = case(
                record,
                vec![Variant::Dict(shot)],
                settled.rules().strokes() as i64,
                settled.rules().penalties() as i64,
            );
            replay(
                row.as_dict().unwrap(),
                &course,
                &[transition],
                models,
                false,
            )
        };
        let transition = transition.as_dict().unwrap();
        let check = |record: &Dict, playback: &golf_sim_physics::values::ShotResult| {
            replay_with(
                record,
                shot(playback).as_dict().unwrap().clone(),
                transition,
            )
        };
        assert!(
            matches!(check(&finished, &playback).unwrap().1, CaseOutcome::Compared { departures, .. }
                if departures.len() == 1 && departures[0].change.contains("flagstick"))
        );

        for path in [
            "call",
            "input",
            "input.attempt",
            "input.rules",
            "input.rules.rulings",
            "input.outcome",
            "input.outcome.end",
            "input.outcome.start",
            "input.outcome.rest",
            "input.outcome.rest_surface",
            "input.outcome.ball_radius_m",
            "input.outcome.carry_m",
            "input.outcome.total_m",
            "input.outcome.embedded",
            "input.outcome.penalty_entry",
            "output",
            "output.rules",
            "output.rules.rulings",
            "output.prompt",
            "output.prompt.kind",
        ] {
            let wrong_type = if path == "call" {
                Variant::Bool(false)
            } else {
                "wrong type".into()
            };
            for replacement in [None, Some(Variant::Nil), Some(wrong_type)] {
                let bad = mutate(transition, path, replacement);
                let error =
                    replay_with(&finished, shot(&playback).as_dict().unwrap().clone(), &bad)
                        .err()
                        .expect("malformed fixture passed")
                        .to_string();
                assert!(error.contains(path), "{path}: {error}");
            }
        }
        for path in [
            "attempt",
            "playback.end_reason",
            "playback.rest_position",
            "playback.rest_surface",
            "playback.times",
            "playback.positions",
            "playback.events",
        ] {
            for replacement in [None, Some(Variant::Nil), Some("wrong type".into())] {
                let bad = mutate(shot(&playback).as_dict().unwrap(), path, replacement);
                let error = replay_with(&finished, bad, transition)
                    .err()
                    .expect("malformed fixture passed")
                    .to_string();
                assert!(error.contains(path), "{path}: {error}");
            }
        }

        let mut truncated = playback.clone();
        truncated.times.pop();
        truncated.positions.pop();
        let mut unsupported_rest = playback.clone();
        *unsupported_rest.positions.last_mut().unwrap() += Vec3::new(1.0, 0.0, 0.0);
        let mut no_finish_event = playback.clone();
        no_finish_event.events.pop();

        let mut wrong_sit = finished.clone();
        let Variant::Array(entries) = wrong_sit.get_mut("entries").unwrap() else {
            unreachable!()
        };
        let Variant::Dict(entry) = &mut entries.items[0] else {
            unreachable!()
        };
        let Variant::Dict(settled_lie) = entry.get_mut("lie").unwrap() else {
            unreachable!()
        };
        *settled_lie.get_mut("sit").unwrap() = ((lie.sit as i64 + 1) % 3).into();

        let mutations = [
            (
                "missing terminal sample",
                check(&finished, &truncated),
                "playback.events",
            ),
            (
                "last sample away from rest",
                check(&finished, &unsupported_rest),
                "playback.events",
            ),
            (
                "missing terminal event",
                check(&finished, &no_finish_event),
                "rest_surface",
            ),
            (
                "changed sit with evidence",
                check(&wrong_sit, &playback),
                "lie.sit",
            ),
        ];
        let mut failures = mutations
            .into_iter()
            .filter_map(|(mutation, result, expected)| match result {
                Ok(_) => Some(format!("{mutation} passed")),
                Err(error) if !error.to_string().contains(expected) => {
                    Some(format!("{mutation}: {error}"))
                }
                Err(_) => None,
            })
            .collect::<Vec<_>>();
        if !changed_sit.is_some_and(|error| error.contains("lie.sit")) {
            failures.push("sit-only mutation passed normal replay".into());
        }
        assert!(
            playback
                .events
                .iter()
                .any(|event| event.time_s < contact_time)
        );
        for (index, event) in playback.events.iter().enumerate() {
            let mut displaced = playback.clone();
            displaced.events[index].position += Vec3::new(100.0, 0.0, 0.0);
            let prefix = format!("playback.events[{index}].position");
            match check(&finished, &displaced) {
                Err(error) if error.to_string().contains(&prefix) => {}
                Err(error) => failures.push(format!("displaced {:?} event: {error}", event.kind)),
                Ok(_) => failures.push(format!("displaced {:?} event passed", event.kind)),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));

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
