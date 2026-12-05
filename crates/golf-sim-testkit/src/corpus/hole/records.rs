use std::{collections::BTreeMap, sync::Arc};

use golf_sim::{
    action::{Action, ReliefOption},
    hole::{Hole, relief_ground},
    records::hole::{DecisionEntry, DecisionKind, Entry},
};
use golf_sim_base::{
    ClubId, PromptKind, Real, Surface, Vec3,
    corpus::{self, Tolerance},
    digest::object,
    variant::{Dict, Variant},
};
use golf_sim_conditions::{
    lies::BallLie,
    wear::{WearMark, WearMarkKind},
};
use golf_sim_course::{course::Course, legal::Area};
use golf_sim_physics::{
    facade::standard_club,
    samplers::AirSampler,
    values::{EndReason, EventKind, Zone},
};
use golf_sim_rules::{
    relief::{self, AbnormalKind},
    rulings::{Consequence, ReliefArea, Status},
};
use golf_sim_stroke::{
    address::Setting,
    results::{End, StrokeOutcome, pitch_marked},
};

use crate::{
    corpus::{
        FixtureRun, Result,
        hole::playback::{
            compare_playback, unclassified, validate_recorded_playback, visit_fields,
        },
        physics::shot_snapshot,
        projection::{Projected, rows},
        rules::{self, PROMPTS},
    },
    reference_records::ReferenceEntry,
    tolerance::{CaseOutcome, Departures},
};

use super::{Fields, exact_stroke, id, read_record, relief_option, replay_action};

const POSITION_M: Real = 0.05;
const RELIEF_BALL_RADIUS_M: Real = 0.02135;
const ADDRESS: i64 = 0;
const DECIDE: i64 = 3;
const HOLE_DONE: i64 = 4;

pub(in crate::corpus) fn project(
    fixture: &mut FixtureRun,
    header: &Dict,
    drift: bool,
) -> Result<Vec<Projected>> {
    let companion = fixture.companion("rules/transitions")?;
    let departures = Departures::load(&fixture.testdata)?;
    let listed = departures.listed(&fixture.key)?;
    let mut by_record = BTreeMap::<_, Vec<_>>::new();
    for row in rows(
        companion
            .as_dict()
            .ok_or("expected rules companion dictionary")?,
    ) {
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
            let listing = listed
                .rule(id(case))
                .map(|(attempt, change)| Listing { attempt, change });
            if fixture.is_local(case) || listing.is_some() {
                replay_from(Start::Recorded, case, &course, transitions, drift, listing)
            } else {
                replay_public(case, &course, transitions, drift)
            }
        })
        .collect())
}

#[derive(Clone, Copy, PartialEq)]
enum Start {
    Recorded,
    Chained,
}

/// A stroke that a `trace_departure` lists: it must differ, and the strokes before and after it,
/// each from its recorded rest, must match. A listed record is not replayed as one chain, which
/// carries the listed difference into every later stroke.
#[derive(Clone, Copy)]
struct Listing<'a> {
    attempt: usize,
    change: &'a str,
}

fn replay_public(
    case: &Dict,
    course: &Arc<Course>,
    transitions: &[&Dict],
    drift: bool,
) -> Projected {
    let seeded = replay_from(Start::Recorded, case, course, transitions, drift, None)?;
    if !drift {
        replay_from(Start::Chained, case, course, transitions, drift, None)
            .map_err(|error| format!("chained replay: {error}"))?;
    }
    Ok(seeded)
}

fn replay_from(
    start: Start,
    case: &Dict,
    course: &Arc<Course>,
    transitions: &[&Dict],
    drift: bool,
    listing: Option<Listing>,
) -> Projected {
    let id = id(case);
    let root = Fields::root(case);
    let call = root.read("call", "string", Variant::as_str)?;
    if call != "hole_record.to_bytes" {
        return Err(format!("call: unknown call {call:?}").into());
    }
    let output = root.nested("output")?;
    let expected_phase = output.integer("phase")?;
    let expected_strokes = output.integer("strokes")?;
    let expected_penalties = output.integer("penalties")?;
    let reference = read_record(case, course)?;
    let input = root.nested("input")?;
    let mut hole = Hole::start(Arc::clone(course), reference.setup.clone())?;
    check_record_fields(&root, reference.dictionary(), course, hole.record())?;
    let playbacks = recorded_playbacks(&input, reference.dictionary())?;
    let transitions = transitions
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let fields = Fields {
                dict: row,
                prefix: format!("transition[{index}]."),
            };
            let call = fields.read("call", "string", Variant::as_str)?;
            check_transition_fields(call, &fields)?;
            Ok((call, fields))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut stroke_rows = BTreeMap::new();
    for (call, row) in &transitions {
        if *call == "rules.start_hole" {
            let input = row.nested("input")?;
            if let Some(diff) =
                position_difference("tee_spot", input.point("tee_spot")?, hole.rules().tee)
            {
                return Err(format!("{}{diff}", input.prefix).into());
            }
            if let Some(diff) = rules_difference(row, &hole)? {
                return Err(diff.into());
            }
        }
        if *call == "rules.after_stroke" {
            let input = row.nested("input")?;
            let attempt = input.integer("attempt")?;
            if stroke_rows.insert(attempt, row).is_some() {
                return Err(format!("{}attempt: duplicate stroke transition", input.prefix).into());
            }
            if !reference.entries.iter().any(
                |entry| matches!(entry, ReferenceEntry::Stroke(facts) if facts.attempt == attempt),
            ) {
                return Err(format!("{}attempt: no matching recorded stroke", input.prefix).into());
            }
        }
    }
    let mut expected_fields = Vec::new();
    let mut actual_fields = Vec::new();
    let mut add = |name: String, expected: Variant, actual: Variant| {
        expected_fields.push((name.clone(), expected));
        actual_fields.push((name, actual));
    };
    let mut previous_rules = None;
    let mut stopped = false;
    let mut departed = false;
    let mut previous_lie: Option<BallLie> = None;
    for (index, entry) in reference.entries.iter().enumerate() {
        let at = format!("{id}/entries[{index}]");
        let row = match entry {
            ReferenceEntry::Stroke(facts) => {
                let attempt = facts.attempt;
                let row = stroke_rows.get(&attempt).copied();
                let playback = playbacks.get(&attempt);
                let recorded_outcome = if let Some(row) = row {
                    check_input_rules(row, &hole)?;
                    let input = row.nested("input")?;
                    check_stroke_context(&input, &hole, course)?;
                    let fields = input.nested("outcome")?;
                    let outcome = read_outcome(&fields)?;
                    if let Some(diff) = position_difference("rest", outcome.rest, facts.rest) {
                        return Err(
                            format!("{}{diff} from recorded stroke rest", fields.prefix).into()
                        );
                    }
                    if let Some(playback) = playback {
                        check_playback_outcome(playback, &fields, &outcome, hole.ball_lie())?;
                    }
                    Some((fields, outcome))
                } else {
                    None
                };
                if let Some((expected, actual)) = previous_lie.zip(hole.ball_lie())
                    && let Some(difference) = lie_difference(expected, actual)
                {
                    return Err(format!("{at}.input.{difference}").into());
                }
                let choice = exact_stroke(facts);
                let stroke = match start {
                    Start::Recorded => hole.act_seeded(choice, facts.rest),
                    Start::Chained => hole.act(Action::Stroke(choice)),
                }
                .map_err(|error| format!("{at}: {error}"))?
                .stroke
                .ok_or_else(|| format!("{at}: missing stroke result"))?;
                let outcome = &stroke.outcome;
                if let Some((fields, expected)) = &recorded_outcome {
                    if let Some(difference) =
                        position_difference("start", expected.start, outcome.start)
                    {
                        return Err(format!("{}{difference}", fields.prefix).into());
                    }
                    if let Some(difference) = number_difference(
                        "ball_radius_m",
                        expected.ball_radius_m,
                        outcome.ball_radius_m,
                        1e-6,
                    ) {
                        return Err(format!("{}{difference}", fields.prefix).into());
                    }
                }
                let Entry::Stroke(actual) = hole
                    .record()
                    .entries
                    .last()
                    .ok_or_else(|| format!("{at}: missing entry"))?
                else {
                    return Err(format!("{at}: missing stroke").into());
                };
                for setting in Setting::ALL {
                    let (recorded, played) = (
                        facts.address.value(setting),
                        actual.facts.address.value(setting),
                    );
                    if (recorded - played).abs() > 1e-6 {
                        return Err(format!(
                            "{at}.address.{} differs: recorded {recorded}, played {played}",
                            setting.key()
                        )
                        .into());
                    }
                }
                if facts.attempt != actual.facts.attempt {
                    return Err(format!("{at}.attempt differs").into());
                }
                if (facts.aim - actual.facts.aim).length() > 1e-6 {
                    return Err(format!("{at}.aim differs").into());
                }
                if (facts.clock_s - actual.facts.clock_s).abs() > 1e-6 {
                    return Err(format!(
                        "{at}.clock_s differs from the clock derived from setup.tee_time_s"
                    )
                    .into());
                }
                if facts.club_id != actual.facts.club_id
                    || facts.flagstick_in != actual.facts.flagstick_in
                {
                    return Err(format!("{at}.club_id or flagstick_in differs").into());
                }
                let (Some(recorded), Some(execution)) =
                    (facts.played.meter(), actual.facts.played.meter())
                else {
                    return Err(format!("{at}: only meter strokes are checked here").into());
                };
                if recorded.strike_m.is_none() {
                    let entry = raw_entry(reference.dictionary(), index)?;
                    let strike = entry
                        .get("execution")
                        .and_then(Variant::as_dict)
                        .and_then(|execution| execution.get("strike_m"));
                    if !matches!(strike, Some(Variant::Vector2(point)) if point.values == [0.0; 2])
                    {
                        return Err(format!(
                            "{at}.execution.strike_m: expected zero without a strike input"
                        )
                        .into());
                    }
                }
                if recorded.power != execution.power
                    || recorded.timing_fault != execution.timing_fault
                    || recorded.strike_m != execution.strike_m
                {
                    return Err(format!("{at}.execution differs").into());
                }
                let playback_difference = if let Some(playback) = playback {
                    if let Some(error) =
                        position_difference("rest_position", playback.rest, facts.rest)
                    {
                        return Err(format!(
                            "{}{error} from recorded stroke rest",
                            playback.fields.prefix
                        )
                        .into());
                    }
                    compare_playback(
                        &Variant::Dict(playback.fields.dict.clone()),
                        &shot_snapshot(&stroke.playback),
                    )
                    .err()
                    .map(|error| format!("{}{error}", playback.fields.prefix))
                } else {
                    None
                };
                let lie = actual.facts.lie;
                let rest_spot = Vec3::new(facts.rest.x, facts.lie.spot.y, facts.rest.z);
                if let Some(difference) = position_difference("lie.spot", facts.lie.spot, rest_spot)
                {
                    return Err(format!("{at}.{difference}").into());
                }
                let simulated = recorded_outcome
                    .as_ref()
                    .and_then(|(fields, expected)| {
                        first_outcome_difference(expected, outcome).map(
                            |(field, expected, actual)| {
                                format!("{field} {expected} -> {actual} ({}{field})", fields.prefix)
                            },
                        )
                    })
                    .or_else(|| position_difference("rest", facts.rest, outcome.rest))
                    .or(playback_difference)
                    .or_else(|| {
                        recorded_outcome.as_ref().and_then(|(fields, expected)| {
                            other_outcome_difference(fields, expected, outcome)
                        })
                    });
                // A listing excuses only the simulated result. The lie and the rulings are
                // settled at the recorded rest, so a start's rounding cannot move them.
                let is_listed = listing.is_some_and(|listing| listing.attempt as i64 == attempt);
                let mut difference = if is_listed {
                    if simulated.is_none() {
                        return Err(format!(
                            "{id}: stroke {attempt} is listed as a departure and matches"
                        )
                        .into());
                    }
                    departed = true;
                    None
                } else {
                    simulated
                }
                .or_else(|| lie_difference(facts.lie, lie));
                if difference.is_none()
                    && let Some(row) = row
                {
                    difference = rules_difference(row, &hole)?;
                }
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
                    let field = format!("stroke {attempt}: {difference}");
                    if !drift {
                        return Err(format!("{id}: {field}").into());
                    }
                    add(field, Variant::Bool(true), Variant::Bool(false));
                    stopped = true;
                    break;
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
                    DecisionKind::Relief => match relief_option(decision.option)? {
                        ReliefOption::Provisional => "rules.declare_provisional",
                        _ if is_penalty_choice(&hole, course) => "rules.choose_penalty",
                        ReliefOption::Embedded => "rules.embedded_relief",
                        ReliefOption::TemporaryWater
                        | ReliefOption::GroundUnderRepair
                        | ReliefOption::ImmovableObstruction
                        | ReliefOption::BunkerAbnormalOutside => "rules.ask_relief",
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
                if let Some(row) = row {
                    check_input_rules(row, &hole)?;
                    check_decision_input(row, decision, reference.dictionary(), &hole, course)?;
                }
                let expected = Variant::Dict(decision.ruling.clone());
                hole.act(replay_action(ReferenceEntry::Decision(decision.clone()))?)
                    .map_err(|error| format!("{at}: {error}"))?;
                let Entry::Decision(actual) = hole
                    .record()
                    .entries
                    .last()
                    .ok_or_else(|| format!("{at}: missing entry"))?
                else {
                    return Err(format!("{at}: missing decision").into());
                };
                if decision_fields_differ(raw_entry(reference.dictionary(), index)?, actual)? {
                    return Err(format!("{at}: decision fields differ from replay").into());
                }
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
        let phase = match hole.prompt().kind {
            PromptKind::Play => ADDRESS,
            PromptKind::Done => HOLE_DONE,
            _ => DECIDE,
        };
        if expected_phase == HOLE_DONE
            && !hole.rules().last().is_some_and(|ruling| {
                ruling.status == Status::Holed && ruling.consequence == Consequence::Holed
            })
        {
            let message = "output.phase: expected a final holed ruling";
            if !drift {
                return Err(format!("{id}: {message}").into());
            }
            add(
                "final_holed_ruling".into(),
                Variant::Bool(true),
                Variant::Bool(false),
            );
        }
        let strokes = hole.rules().strokes() as i64;
        let penalties = hole.rules().penalties() as i64;
        if !drift {
            for (field, expected, actual) in [
                ("phase", expected_phase, phase),
                ("strokes", expected_strokes, strokes),
                ("penalties", expected_penalties, penalties),
            ] {
                if expected != actual {
                    return Err(format!("{id}: output.{field}: {expected} -> {actual}").into());
                }
            }
        }
        add("phase".into(), expected_phase.into(), phase.into());
        add("strokes".into(), expected_strokes.into(), strokes.into());
        add(
            "penalties".into(),
            expected_penalties.into(),
            penalties.into(),
        );
    }
    if !drift && start == Start::Chained {
        check_replay(course, &hole)?;
    }
    let snapshot = |fields: Vec<(String, Variant)>| {
        Variant::Dict(Dict::new(
            fields
                .into_iter()
                .map(|(name, value)| (Variant::String(name), value))
                .collect(),
        ))
    };
    let actual = snapshot(actual_fields);
    let outcome = match listing {
        None => CaseOutcome::Compared {
            actual,
            departures: Vec::new(),
        },
        Some(listing) if departed => CaseOutcome::PrecisionDeparture {
            actual,
            change: format!(
                "{}, compared but for strokes[{}]",
                listing.change, listing.attempt
            ),
        },
        Some(_) if stopped => CaseOutcome::Compared {
            actual,
            departures: Vec::new(),
        },
        Some(listing) => {
            return Err(format!(
                "{id}: listed stroke {} is not in the record",
                listing.attempt
            )
            .into());
        }
    };
    Ok((snapshot(expected_fields), outcome))
}

const RESOLVED_COMMAND: &str = "Exact replay uses the resolved stroke or decision.";
const SESSION_CLOCK: &str = "Exact replay skips the session command clock.";
const PROFILE_ENVELOPE: &str = "The profile envelope is outside exact-stroke replay.";
const RESOLVED_ADDRESS: &str = "The recording already carries the resolved address.";
const OTHER_MODEL: &str = "The reference implementation versions this model independently.";

const IGNORED_RECORD_FIELDS: &[(&str, &str)] = &[
    ("id", "The fixture author assigns the case label."),
    ("input.profile.format", PROFILE_ENVELOPE),
    ("input.profile.version", PROFILE_ENVELOPE),
    (
        "input.profile.starter_choice_made",
        "Onboarding is outside hole replay.",
    ),
    ("input.profile.presets", RESOLVED_ADDRESS),
    (
        "input.profile.range",
        "The empty range settings are outside hole replay.",
    ),
    ("input.profile.shots", RESOLVED_ADDRESS),
    ("input.profile.stock", RESOLVED_ADDRESS),
    ("input.timeline[*].advance_usec", SESSION_CLOCK),
    ("input.timeline[*].command.amount", RESOLVED_COMMAND),
    ("input.timeline[*].command.big", RESOLVED_COMMAND),
    ("input.timeline[*].command.index", RESOLVED_COMMAND),
    ("input.timeline[*].command.kind", RESOLVED_COMMAND),
    ("input.timeline[*].command.steps", RESOLVED_COMMAND),
    ("input.timeline[*].command.text", RESOLVED_COMMAND),
    ("input.timeline[*].command.time_usec", SESSION_CLOCK),
    ("input.timeline[*].command.vector", RESOLVED_COMMAND),
    (
        "input.strokes[*].press_usec",
        "Exact replay uses execution instead of meter presses.",
    ),
    ("record.versions.sim", OTHER_MODEL),
    ("record.versions.stroke", OTHER_MODEL),
    ("record.versions.rules", OTHER_MODEL),
    (
        "record.swing_setup",
        "The reference does not replay a hole from its swing setup.",
    ),
    ("record.settings.assist_lie", RESOLVED_ADDRESS),
    ("record.settings.assist_slope", RESOLVED_ADDRESS),
    ("record.entries[*].slot", RESOLVED_ADDRESS),
    (
        "record.entries[*].shape",
        "Exact replay uses the resolved address and aim.",
    ),
    ("record.entries[*].height", RESOLVED_ADDRESS),
    ("record.entries[*].gust_time_s", SESSION_CLOCK),
    (
        "record.entries[*].execution.timing_error_s",
        "Exact replay uses the resolved timing fault.",
    ),
    (
        "record.entries[*].execution.timed_out",
        "Exact replay bypasses meter timeout.",
    ),
    ("record.entries[*].execution.impact_usec", SESSION_CLOCK),
    (
        "record.entries[*].execution.backswing_s",
        "Exact replay bypasses meter backswing.",
    ),
    (
        "record.entries[*].execution.ring_s",
        "Exact replay bypasses the meter ring.",
    ),
    (
        "record.entries[*].execution.pure_fault",
        "The pure zone only labels the strike's quality, which a hole record does not hold.",
    ),
];

fn ignored_record_field(path: &str) -> bool {
    IGNORED_RECORD_FIELDS.iter().any(|&(name, _)| name == path)
}

fn same_at(path: &str, recorded: &Variant, other: Option<&Variant>) -> Result<()> {
    let other = other.ok_or_else(|| format!("{path}: missing matching recorded field"))?;
    if let Some(difference) = corpus::first_difference(recorded, other) {
        let dot = if difference.starts_with('[') || difference == "$" {
            ""
        } else {
            "."
        };
        let difference = if difference == "$" { "" } else { &difference };
        return Err(
            format!("{path}{dot}{difference}: differs from matching recorded field").into(),
        );
    }
    Ok(())
}

fn raw_entry(record: &Dict, index: usize) -> Result<&Dict> {
    let fields = Fields {
        dict: record,
        prefix: "record.".into(),
    };
    Ok(item(&fields, "entries", array(&fields, "entries")?, index)?.dict)
}

fn decision_fields_differ(
    recorded: &Dict,
    actual: &golf_sim::records::hole::DecisionEntry,
) -> Result<bool> {
    let fields = Fields {
        dict: recorded,
        prefix: "decision.".into(),
    };
    let Variant::PackedVector2Array(footprint) = fields.get("footprint")? else {
        return Err("decision.footprint: expected PackedVector2Array".into());
    };
    let actual_footprint = actual.footprint.iter().map(|p| [p.x, p.y]);
    Ok(
        DecisionKind::from_name(fields.read("kind", "string", Variant::as_str)?)
            != Some(actual.kind)
            || fields.integer("option")? != actual.option
            || corpus::first_difference(fields.get("point")?, &rules::point_value(actual.point))
                .is_some()
            || !footprint.values.iter().copied().eq(actual_footprint),
    )
}

fn check_record_fields(
    root: &Fields<'_>,
    record: &Dict,
    course: &Course,
    replay: &golf_sim::records::hole::HoleRecord,
) -> Result<()> {
    let setup = &replay.setup;
    let input = root.nested("input")?;
    let output = root.nested("output")?;
    let recorded_settings = record
        .get("settings")
        .and_then(Variant::as_dict)
        .ok_or("record.settings: expected dictionary")?;
    let playback_setup = setup.to_dict();
    let driver = &replay.driver;
    // The reference names the level `info_level`, and a record from before Easy `info_mode`.
    let playback_settings = Dict::new(
        setup
            .settings
            .to_dict()
            .entries()
            .iter()
            .filter(|(key, _)| key.as_str() != Some("info_level"))
            .cloned()
            .chain([("info_level".into(), setup.settings.info_mode.level().into())])
            .collect(),
    );
    let settings = |path: &str, fields: &Dict| -> Result<()> {
        visit_fields(fields, path, |key, path, value| {
            (ignored_record_field(&format!("record.settings.{key}"))
                && matches!(value, Variant::Bool(_))
                || playback_settings
                    .get(key)
                    .is_some_and(|actual| corpus::first_difference(value, actual).is_none()))
            .then_some(())
            .ok_or_else(|| unclassified(path))
        })?;
        Ok(())
    };
    settings("record.settings", recorded_settings)?;
    if let Some(profile) = input.dict.get("profile") {
        let profile = profile
            .as_dict()
            .ok_or("input.profile: expected dictionary")?;
        if let Some(value) = profile.get("settings") {
            let fields = value
                .as_dict()
                .ok_or("input.profile.settings: expected dictionary")?;
            settings("input.profile.settings", fields)?;
            for (key, value) in fields.entries() {
                let key = key
                    .as_str()
                    .ok_or("record dictionary: expected string key")?;
                same_at(
                    &format!("input.profile.settings.{key}"),
                    value,
                    recorded_settings.get(key),
                )?;
            }
        }
    }
    if let Some(value) = input.dict.get("setup") {
        same_at("input.setup", value, record.get("setup"))?;
    }
    // Earlier recordings name the level `info_mode`.
    let mut levels = 0;
    for key in ["info_mode", "info_level"] {
        if let Some(value) = input.dict.get(key) {
            same_at(&format!("input.{key}"), value, recorded_settings.get(key))?;
            levels += 1;
        }
    }
    if levels == 0 {
        return Err("input.info_level: missing field".into());
    }
    if let Some(value) = input.dict.get("course") {
        let course_fields = value.as_dict().ok_or("input.course: expected dictionary")?;
        same_at(
            "input.course.id",
            course_fields
                .get("id")
                .ok_or("input.course.id: missing field")?,
            Some(&course.data().id.as_str().into()),
        )?;
        same_at(
            "input.course.revision",
            course_fields
                .get("revision")
                .ok_or("input.course.revision: missing field")?,
            Some(&course.revision().into()),
        )?;
    }
    same_at(
        "record.course_revision",
        record
            .get("course_revision")
            .ok_or("record.course_revision: missing")?,
        Some(&course.revision().into()),
    )?;
    if let Some(value) = output.dict.get("decoded") {
        same_at(
            "output.decoded",
            value,
            Some(&Variant::Dict(record.clone())),
        )?;
    }

    // Paths covered by the replay comparisons above or by the stroke and ruling checks.
    let classified = |path: &str, value: &Variant| {
        if ignored_record_field(path) {
            return true;
        }
        if let Some(key) = path.strip_prefix("record.setup.") {
            return playback_setup
                .get(key)
                .is_some_and(|actual| corpus::first_difference(value, actual).is_none());
        }
        if let Some(key) = path.strip_prefix("record.driver.") {
            return driver
                .get(key)
                .is_some_and(|actual| corpus::first_difference(value, actual).is_none());
        }
        if let Some(key) = path.strip_prefix("record.entries[*].address.") {
            return Setting::ALL.iter().any(|setting| setting.key() == key);
        }
        if let Some(key) = path
            .strip_prefix("record.entries[*].lie.")
            .or_else(|| path.strip_prefix("record.entries[*].ruling.lie."))
        {
            return matches!(
                key,
                "spot"
                    | "surface"
                    | "sit"
                    | "ball_height_m"
                    | "grass_height_m"
                    | "grass_density"
                    | "sand_firmness"
                    | "divot"
            );
        }
        if let Some(key) = path.strip_prefix("record.entries[*].ruling.") {
            return matches!(
                key,
                "first"
                    | "lie"
                    | "next"
                    | "penalty"
                    | "place_at"
                    | "reference"
                    | "rest"
                    | "spot"
                    | "status"
                    | "strokes"
            );
        }
        matches!(
            path,
            "call"
                | "input.course.id"
                | "input.course.revision"
                | "input.info_level"
                | "input.info_mode"
                | "input.strokes[*].attempt"
                | "output.phase"
                | "output.strokes"
                | "output.penalties"
                | "output.bytes"
                | "record.format"
                | "record.versions.record"
                | "record.course_revision"
                | "record.entries[*].kind"
                | "record.entries[*].attempt"
                | "record.entries[*].club_id"
                | "record.entries[*].aim"
                | "record.entries[*].flagstick_in"
                | "record.entries[*].clock_s"
                | "record.entries[*].rest"
                | "record.entries[*].execution.power"
                | "record.entries[*].execution.timing_fault"
                | "record.entries[*].execution.has_strike"
                | "record.entries[*].execution.strike_m"
                | "record.entries[*].option"
                | "record.entries[*].point"
                | "record.entries[*].footprint"
        )
    };
    audit_fields(root.dict, "", "", &classified)?;
    audit_fields(record, "record", "record", &classified)?;
    Ok(())
}

fn audit_fields(
    dict: &Dict,
    parent: &str,
    pattern: &str,
    classified: &impl Fn(&str, &Variant) -> bool,
) -> std::result::Result<(), String> {
    // These subtrees are checked separately. A matching redundant copy is only
    // accepted if the primary copy is itself audited.
    const CHECKED_TREES: &[&str] = &[
        "input.setup",
        "input.profile.settings",
        "input.strokes[*].execution",
        "input.strokes[*].playback",
        "output.decoded",
        "record.settings",
    ];
    visit_fields(dict, parent, |key, path, value| {
        let key = if pattern.is_empty() {
            key.to_owned()
        } else {
            format!("{pattern}.{key}")
        };
        if CHECKED_TREES.contains(&key.as_str()) {
            return Ok(());
        }
        let entry_kind = dict.get("kind").and_then(Variant::as_str);
        if pattern == "record.entries[*]" {
            let decision_fields = ["option", "point", "footprint", "ruling"];
            if key != "record.entries[*].kind"
                && (entry_kind == Some("stroke"))
                    == decision_fields.contains(&path.rsplit('.').next().unwrap_or_default())
            {
                return Err(unclassified(path));
            }
        }
        match value {
            Variant::Dict(fields) if !fields.entries().is_empty() => {
                audit_fields(fields, path, &key, classified)
            }
            Variant::Array(array)
                if matches!(
                    key.as_str(),
                    "input.timeline" | "input.strokes" | "record.entries"
                ) =>
            {
                for (index, value) in array.items.iter().enumerate() {
                    let path = format!("{path}[{index}]");
                    let fields = value
                        .as_dict()
                        .ok_or_else(|| format!("{path}: expected dictionary"))?;
                    audit_fields(fields, &path, &format!("{key}[*]"), classified)?;
                }
                Ok(())
            }
            Variant::Array(array) if key.starts_with("transition.") && !array.items.is_empty() => {
                for (index, value) in array.items.iter().enumerate() {
                    let path = format!("{path}[{index}]");
                    let pattern = format!("{key}[*]");
                    if let Some(fields) = value.as_dict() {
                        audit_fields(fields, &path, &pattern, classified)?;
                    } else if !classified(&pattern, value) {
                        return Err(unclassified(&path));
                    }
                }
                Ok(())
            }
            Variant::Array(array) if !array.items.is_empty() => Err(unclassified(path)),
            _ => classified(&key, value)
                .then_some(())
                .ok_or_else(|| unclassified(path)),
        }
    })
}

struct RecordedPlayback<'a> {
    fields: Fields<'a>,
    rest: Vec3,
    surface: Surface,
    end: End,
}

fn recorded_playbacks<'a>(
    input: &Fields<'a>,
    record: &Dict,
) -> Result<BTreeMap<i64, RecordedPlayback<'a>>> {
    let strokes = array(input, "strokes")?;
    let record = Fields {
        dict: record,
        prefix: "record.".into(),
    };
    let entries = array(&record, "entries")?;
    let mut recorded_strokes = entries
        .iter()
        .filter_map(Variant::as_dict)
        .filter(|entry| entry.get("kind").and_then(Variant::as_str) == Some("stroke"));
    let mut playbacks = BTreeMap::new();
    for index in 0..strokes.len() {
        let stroke = item(input, "strokes", strokes, index)?;
        let attempt = stroke.integer("attempt")?;
        let entry = recorded_strokes.next().ok_or_else(|| {
            format!(
                "{}attempt: no packed stroke for attempt {attempt}",
                stroke.prefix
            )
        })?;
        same_at(
            &format!("{}attempt", stroke.prefix),
            stroke.get("attempt")?,
            entry.get("attempt"),
        )?;
        if let Some(execution) = stroke.dict.get("execution") {
            same_at(
                &format!("{}execution", stroke.prefix),
                execution,
                entry.get("execution"),
            )?;
        }
        if stroke.dict.get("playback").is_none() {
            continue;
        }
        let fields = stroke.nested("playback")?;
        validate_recorded_playback(fields.dict)
            .map_err(|error| format!("{}{error}", fields.prefix))?;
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
    if let Some(entry) = recorded_strokes.next() {
        let attempt = Fields::root(entry).integer("attempt")?;
        return Err(format!(
            "{}strokes[{}].attempt: missing row for packed stroke attempt {attempt}",
            input.prefix,
            strokes.len()
        )
        .into());
    }
    Ok(playbacks)
}

fn check_playback_outcome(
    playback: &RecordedPlayback<'_>,
    fields: &Fields<'_>,
    outcome: &StrokeOutcome,
    start_lie: Option<BallLie>,
) -> Result<()> {
    for (field, agrees) in [
        ("end", playback.end == outcome.end),
        ("rest_surface", playback.surface == outcome.rest_surface),
    ] {
        if !agrees {
            return Err(format!("{}{field}: differs from recorded playback", fields.prefix).into());
        }
    }

    let shot = &playback.fields;
    let launch = shot.nested("launch")?;
    let launch_pos = launch.point("position")?;
    let horizontal =
        |point: Vec3| Vec3::new(point.x - launch_pos.x, 0.0, point.z - launch_pos.z).length();
    let touchdowns = array(shot, "touchdowns")?;
    let landing = if touchdowns.is_empty() {
        launch_pos
    } else {
        item(shot, "touchdowns", touchdowns, 0)?.point("position")?
    };
    for (field, expected, actual) in [
        ("carry_m", outcome.carry_m, horizontal(landing)),
        ("total_m", outcome.total_m, horizontal(playback.rest)),
    ] {
        if let Some(diff) = number_difference(field, expected, actual, POSITION_M) {
            return Err(format!("{}{diff} computed from recorded playback", fields.prefix).into());
        }
    }

    let mut penalty_entry = None;
    let events = array(shot, "events")?;
    for index in (0..events.len()).rev() {
        let event = item(shot, "events", events, index)?;
        if event.integer("kind")? == EventKind::ZoneEntered as i64
            && event.integer("zone")? == Zone::PenaltyArea as i64
        {
            penalty_entry = Some(event.point("position")?);
            break;
        }
    }
    if match (outcome.penalty_entry, penalty_entry) {
        (None, None) => false,
        (Some(a), Some(b)) => position_difference("penalty_entry", a, b).is_some(),
        _ => true,
    } {
        return Err(format!(
            "{}penalty_entry: differs from recorded zone entry",
            fields.prefix
        )
        .into());
    }

    let mut embedded = false;
    let mut marks = Vec::new();
    let mut touch_marks = Vec::new();
    if let Some(lie) = start_lie
        && let Some(start) = optional_point(&launch, "turf_contact_start")?
        && finite_number(&launch, "turf_contact_depth_m")? > 0.0
    {
        marks.push(WearMark {
            kind: WearMarkKind::Divot,
            start,
            end: launch.point("turf_contact_end")?,
            depth_m: finite_number(&launch, "turf_contact_depth_m")?,
            surface: lie.surface,
        });
    }
    for index in 0..touchdowns.len() {
        let touch = item(shot, "touchdowns", touchdowns, index)?;
        let depth_m = finite_number(&touch, "depth_m")?;
        let center = touch.point("position")?;
        let contact_point = touch.point("contact_point")?;
        if let Some(diff) = number_difference(
            "contact_point",
            (center - contact_point).length(),
            outcome.ball_radius_m,
            1e-3,
        ) {
            return Err(format!(
                "{}{diff}: distance from touchdown position differs from ball_radius_m",
                touch.prefix
            )
            .into());
        }
        let offset = contact_point - playback.rest;
        embedded |= outcome.end == End::AtRest
            && depth_m >= outcome.ball_radius_m * 0.25
            && Vec3::new(offset.x, 0.0, offset.z).length() < outcome.ball_radius_m;
        touch_marks.push(WearMark {
            kind: WearMarkKind::PitchMark,
            start: contact_point,
            end: contact_point,
            depth_m,
            surface: choice(&touch, "surface", Surface::ALL)?,
        });
    }
    let marked = pitch_marked(touch_marks.iter().map(|mark| mark.depth_m));
    marks.extend(
        touch_marks
            .into_iter()
            .zip(marked)
            .filter_map(|(mark, marked)| marked.then_some(mark)),
    );
    if outcome.embedded != embedded {
        return Err(format!(
            "{}embedded: differs from recorded touchdown evidence",
            fields.prefix
        )
        .into());
    }
    if fields.dict.get("marks").is_some()
        && let Some(diff) = marks_difference(&outcome.marks, &marks)
    {
        return Err(format!("{}{diff} from recorded playback", fields.prefix).into());
    }
    Ok(())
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
    let dict = items
        .get(index)
        .ok_or_else(|| format!("{path}: missing"))?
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

fn check_transition_fields(call: &str, row: &Fields<'_>) -> Result<()> {
    let (inputs, step): (&[&str], bool) = match call {
        "rules.start_hole" => (&["tee_spot"], true),
        "rules.after_stroke" => (
            &["rules", "outcome", "legal", "hole", "attempt", "doubtful"],
            true,
        ),
        "rules.status" => (&["outcome", "legal"], false),
        "rules.consequence" => (&["found"], false),
        "rules.provisional_available" | "rules.penalty_options" => (&["rules"], false),
        "rules.unplayable_options" => (&["rules", "in_bunker", "in_penalty"], false),
        "rules.relief_available" => (&["rules", "legal", "area", "condition"], false),
        "rules.embedded_available" => (&["rules", "legal", "area"], false),
        "rules.go_forward" | "rules.choose_penalty" | "rules.declare_provisional" => {
            (&["rules", "area", "from_area"], true)
        }
        "rules.declare_unplayable" => (&["rules", "legal", "area", "from_area"], true),
        "rules.ask_relief" | "rules.embedded_relief" => (&["rules", "legal", "area"], true),
        "rules.after_drop" => (
            &["rules", "legal", "drop", "course", "setup", "world"],
            true,
        ),
        "rules.place" => (&["rules", "spot", "course", "setup", "world"], true),
        _ => return Err(format!("{}call: unknown call {call:?}", row.prefix).into()),
    };
    audit_fields(
        row.dict,
        row.prefix.trim_end_matches('.'),
        "transition",
        &|path, value| {
            let path = path.strip_prefix("transition.").unwrap_or(path);
            if let Some(path) = path.strip_prefix("input.") {
                let key = path.split('.').next().unwrap_or_default();
                return inputs.contains(&key) && transition_input_field(path, value);
            }
            if step {
                if let Some(path) = path.strip_prefix("output.rules.") {
                    return rules_field(path, value);
                }
                if let Some(path) = path.strip_prefix("output.prompt.ruling.") {
                    return ruling_field(path, value);
                }
                if path == "output.prompt.ruling" {
                    return matches!(value, Variant::Nil);
                }
                if path == "output.prompt" {
                    return matches!(value, Variant::Dict(_));
                }
                if path == "output.prompt.kind" {
                    return matches!(value, Variant::Int(_));
                }
                if path == "output.refusal" {
                    return value.as_str().is_some();
                }
            } else {
                // These queries have no separate action in hole replay. Their schema is
                // still audited, and their behaviour belongs to the transitions runner.
                return match call {
                    "rules.status" | "rules.consequence" => {
                        path == "output" && matches!(value, Variant::Int(_))
                    }
                    "rules.unplayable_options" | "rules.penalty_options" => matches!(
                        (path, value),
                        ("output[*]", Variant::Int(_)) | ("output", Variant::Array(_))
                    ),
                    _ => path == "output" && matches!(value, Variant::Bool(_)),
                } || matches!(path, "call" | "id") && value.as_str().is_some();
            }
            matches!(path, "call" | "id") && value.as_str().is_some()
        },
    )?;
    // The audit classifies the keys that are present; a companion row must also carry each one.
    let input = row.nested("input")?;
    for key in inputs {
        if !matches!(*key, "course" | "setup" | "world") {
            input.get(key)?;
        }
    }
    if matches!(call, "rules.after_stroke" | "rules.status") {
        input.nested("outcome")?.get("marks")?;
    }
    if step {
        row.nested("output")?.get("refusal")?;
        let output = row.nested("output")?;
        let rules = output.nested("rules")?;
        let rulings = array(&rules, "rulings")?;
        let prompt = output.nested("prompt")?;
        let expected_kind = match rulings.last() {
            Some(ruling) => {
                let ruling = ruling
                    .as_dict()
                    .ok_or_else(|| format!("{}rulings: expected dictionaries", rules.prefix))?;
                match ruling.get("next") {
                    Some(Variant::Int(n)) => match n.value() {
                        0 => PromptKind::Done,
                        1 | 3 | 6 | 8 => PromptKind::Play,
                        2 => PromptKind::MaybeLost,
                        4 => PromptKind::Drop,
                        5 => PromptKind::Place,
                        7 => PromptKind::Choose,
                        _ => {
                            return Err(format!(
                                "{}rulings: unknown next consequence",
                                rules.prefix
                            )
                            .into());
                        }
                    },
                    _ => {
                        return Err(
                            format!("{}rulings: missing next consequence", rules.prefix).into()
                        );
                    }
                }
            }
            None => PromptKind::Play,
        };
        if choice(&prompt, "kind", PROMPTS)? != expected_kind {
            return Err(
                format!("{}kind: disagrees with output.rules.rulings", prompt.prefix).into(),
            );
        }
        if let Some(ruling) = prompt.dict.get("ruling") {
            same_at(
                &format!("{}ruling", prompt.prefix),
                ruling,
                Some(rulings.last().unwrap_or(&Variant::Nil)),
            )?;
        }
        if output
            .dict
            .get("refusal")
            .and_then(Variant::as_str)
            .is_some_and(|refusal| !refusal.is_empty())
            && let Some(input_rules) = input.dict.get("rules")
        {
            same_at(
                &format!("{}rules", output.prefix),
                output.get("rules")?,
                Some(input_rules),
            )
            .map_err(|error| format!("{}refusal: {error}", output.prefix))?;
        } else if call == "rules.after_stroke" {
            let before = input.nested("rules")?;
            let before = array(&before, "rulings")?;
            if rulings.len() == before.len() + 1 {
                let last = item(&rules, "rulings", rulings, before.len())?;
                let outcome = input.nested("outcome")?;
                for (key, source, field) in [
                    ("attempt", &input, "attempt"),
                    ("from", &outcome, "start"),
                    ("rest", &outcome, "rest"),
                ] {
                    same_at(
                        &format!("{}{key}", last.prefix),
                        last.get(key)?,
                        Some(source.get(field)?),
                    )
                    .map_err(|error| format!("{}{field}: {error}", source.prefix))?;
                }
            }
        }
    }
    Ok(())
}

fn transition_input_field(path: &str, value: &Variant) -> bool {
    if let Some(path) = path.strip_prefix("rules.") {
        return rules_field(path, value);
    }
    if let Some(path) = path.strip_prefix("outcome.") {
        return matches!(
            (path, value),
            (
                "end" | "rest_surface" | "marks[*].kind" | "marks[*].surface",
                Variant::Int(_)
            ) | (
                "start" | "rest" | "penalty_entry" | "marks[*].start" | "marks[*].end",
                Variant::Vector3(_),
            ) | (
                "ball_radius_m" | "carry_m" | "total_m" | "marks[*].depth_m",
                Variant::Float(_)
            ) | ("embedded", Variant::Bool(_))
                | ("marks", Variant::Array(_))
        );
    }
    if let Some(path) = path.strip_prefix("area.") {
        return area_field(path, value);
    }
    if let Some(path) = path.strip_prefix("world.") {
        return world_descriptor_field(path, value);
    }
    if let Some(path) = path.strip_prefix("setup.") {
        return setup_field(path, value);
    }
    matches!(
        (path, value),
        ("attempt" | "found" | "from_area", Variant::Int(_))
            | ("doubtful" | "in_bunker" | "in_penalty", Variant::Bool(_))
            | (
                "tee_spot" | "hole" | "spot" | "drop.first" | "drop.rest",
                Variant::Vector3(_)
            )
            | ("area", Variant::Nil)
            | (
                "legal.course.id"
                    | "legal.course.revision"
                    | "course.id"
                    | "course.revision"
                    | "condition.name",
                Variant::String(_)
            )
            | (
                "legal.in_bounds"
                    | "legal.out_of_bounds"
                    | "legal.lost_ball"
                    | "legal.bunkers"
                    | "legal.penalty_areas",
                Variant::Array(_)
            )
            | (
                "legal.in_bounds[*]"
                    | "legal.out_of_bounds[*]"
                    | "legal.lost_ball[*]"
                    | "legal.bunkers[*]"
                    | "legal.penalty_areas[*].outline"
                    | "condition.outline",
                Variant::PackedVector2Array(_)
            )
            | ("legal.penalty_areas[*].red", Variant::Bool(_))
    )
}

fn rules_field(path: &str, value: &Variant) -> bool {
    match path.strip_prefix("rulings[*].") {
        Some(path) => ruling_field(path, value),
        None => matches!(
            (path, value),
            ("tee", Variant::Vector3(_)) | ("rulings", Variant::Array(_))
        ),
    }
}

fn ruling_field(path: &str, value: &Variant) -> bool {
    if let Some(path) = path.strip_prefix("provisional.") {
        return rules_field(path, value);
    }
    if let Some(path) = path.strip_prefix("relief.") {
        return area_field(path, value);
    }
    matches!(
        (path, value),
        (
            "status" | "next" | "attempt" | "drops" | "penalty_strokes",
            Variant::Int(_)
        ) | (
            "embedded" | "playable_in_penalty_area" | "provisional_from_last" | "penalty_area.red",
            Variant::Bool(_)
        ) | (
            "from" | "rest" | "spot" | "place_at" | "penalty_entry",
            Variant::Vector3(_)
        ) | ("relief" | "penalty_area" | "provisional", Variant::Nil)
            | ("penalty_area.outline", Variant::PackedVector2Array(_))
    )
}

fn area_field(path: &str, value: &Variant) -> bool {
    matches!(
        (path, value),
        ("option" | "required_area", Variant::Int(_))
            | ("reference" | "hole", Variant::Vector3(_))
            | ("club_length_m" | "ball_radius_m", Variant::Float(_))
            | (
                "bunker"
                    | "tee"
                    | "green"
                    | "footprint"
                    | "penalty_area.outline"
                    | "condition.outline",
                Variant::PackedVector2Array(_)
            )
            | ("green_placement" | "penalty_area.red", Variant::Bool(_))
            | ("penalty_area" | "condition", Variant::Nil)
            | ("condition.name", Variant::String(_))
    )
}

fn setup_field(path: &str, value: &Variant) -> bool {
    matches!(
        (path, value),
        ("cup_id" | "pin_zone" | "tee_id", Variant::String(_))
            | ("hole" | "seed", Variant::Int(_))
            | (
                "firmness"
                    | "green_speed_m"
                    | "humidity"
                    | "moisture"
                    | "pressure_pa"
                    | "tee_time_s"
                    | "temperature_c",
                Variant::Float(_)
            )
            | ("wind_mps", Variant::Vector3(_))
    )
}

fn world_descriptor_field(path: &str, value: &Variant) -> bool {
    if let Some(path) = path.strip_prefix("setup.") {
        return setup_field(path, value);
    }
    matches!(
        (path, value),
        (
            "kind"
                | "air.kind"
                | "ground.kind"
                | "course.id"
                | "course.revision"
                | "ground.course.id"
                | "ground.course.revision",
            Variant::String(_)
        ) | (
            "cup" | "air.air.gust_mps" | "air.air.mean_wind_mps",
            Variant::Vector3(_)
        ) | (
            "clock_s"
                | "ground.firmness"
                | "ground.moisture"
                | "ground.green_speed_m"
                | "air.air.pressure_pa"
                | "air.air.relative_humidity"
                | "air.air.roughness_length_m"
                | "air.air.temperature_c"
                | "air.air.wind_reference_height_m",
            Variant::Float(_)
        ) | ("air.gusts", Variant::Array(_))
    )
}

fn check_input_rules(row: &Fields<'_>, hole: &Hole) -> Result<()> {
    let input = row.nested("input")?;
    let expected = input.read("rules", "dictionary", checked_dict)?;
    if let Some(path) = reference_difference(expected, &rules::rules_value(hole.rules())) {
        return Err(format!("{}rules.{path}: differs from replay", input.prefix).into());
    }
    Ok(())
}

fn check_stroke_context(input: &Fields<'_>, hole: &Hole, course: &Course) -> Result<()> {
    if let Some(doubtful) = input.dict.get("doubtful") {
        same_at(
            &format!("{}doubtful", input.prefix),
            doubtful,
            Some(&Variant::Bool(false)),
        )?;
    }
    if input.dict.get("hole").is_some()
        && let Some(cup) = hole.record().setup.cup(course)
    {
        let expected = input.point("hole")?;
        if let Some(diff) = position_difference("hole", expected, cup.position) {
            return Err(format!("{}{diff}", input.prefix).into());
        }
    }
    check_legal(&input.nested("legal")?, course)
}

fn check_course_copy(input: &Fields<'_>, parent: &str, course: &Course) -> Result<()> {
    let identity = if parent.is_empty() {
        input
            .dict
            .get("course")
            .map(|_| input.nested("course"))
            .transpose()?
    } else if let Some(fields) = input.dict.get(parent).and_then(Variant::as_dict)
        && fields.get("course").is_some()
    {
        Some(input.nested(parent)?.nested("course")?)
    } else {
        None
    };
    if let Some(identity) = identity {
        for (key, expected) in [
            ("id", course.data().id.as_str()),
            ("revision", course.revision()),
        ] {
            same_at(
                &format!("{}{key}", identity.prefix),
                identity.get(key)?,
                Some(&expected.into()),
            )?;
        }
    }
    Ok(())
}

fn is_penalty_choice(hole: &Hole, course: &Course) -> bool {
    if hole.prompt().kind == PromptKind::Choose {
        return true;
    }
    let rules = hole.rules();
    let current = rules
        .ball()
        .and_then(|spot| course.legal().penalty_at(spot, RELIEF_BALL_RADIUS_M));
    let previous = rules.last().and_then(|last| last.penalty_area.as_ref());
    matches!((current, previous), (Some(current), Some(previous))
        if current.outline == previous.outline && current.color == previous.color)
}

fn check_decision_input(
    row: &Fields<'_>,
    decision: &DecisionEntry,
    record: &Dict,
    hole: &Hole,
    course: &Course,
) -> Result<()> {
    let input = row.nested("input")?;
    let call = row.read("call", "string", Variant::as_str)?;
    if matches!(
        decision.kind,
        DecisionKind::GoForward | DecisionKind::Relief
    ) {
        check_decision_area(call, &input, decision, hole, course)?;
    }
    if decision.kind == DecisionKind::Place {
        same_at(
            &format!("{}spot", input.prefix),
            input.get("spot")?,
            Some(&rules::point_value(decision.point)),
        )?;
    }
    if decision.kind == DecisionKind::Drop {
        let drop = input.nested("drop")?;
        for name in ["first", "rest"] {
            same_at(
                &format!("{}{name}", drop.prefix),
                drop.get(name)?,
                decision.ruling.get(name),
            )?;
        }
    }
    if let Some(setup) = input.dict.get("setup") {
        same_at(
            &format!("{}setup", input.prefix),
            setup,
            record.get("setup"),
        )?;
    }
    if let Some(world) = input.dict.get("world").and_then(Variant::as_dict)
        && let Some(setup) = world.get("setup")
    {
        same_at(
            &format!("{}world.setup", input.prefix),
            setup,
            record.get("setup"),
        )?;
    }
    check_course_copy(&input, "", course)?;
    if matches!(
        call,
        "rules.declare_unplayable"
            | "rules.ask_relief"
            | "rules.embedded_relief"
            | "rules.after_drop"
    ) {
        check_legal(&input.nested("legal")?, course)?;
    }
    if input.dict.get("world").is_some() {
        check_decision_world(&input.nested("world")?, hole, course)?;
    }
    Ok(())
}

fn compare_argument(fields: &Fields<'_>, key: &str, expected: &Variant) -> Result<()> {
    if let Some(path) = reference_difference(expected, fields.get(key)?) {
        let field = format!("{}{key}", fields.prefix);
        let suffix = if path == "$" {
            String::new()
        } else if path.starts_with('[') {
            path
        } else {
            format!(".{path}")
        };
        return Err(format!("{field}{suffix}: differs from replay context").into());
    }
    Ok(())
}

fn check_decision_area(
    call: &str,
    input: &Fields<'_>,
    decision: &DecisionEntry,
    hole: &Hole,
    course: &Course,
) -> Result<()> {
    let option = if decision.kind == DecisionKind::GoForward {
        ReliefOption::StrokeAndDistance
    } else {
        relief_option(decision.option)?
    };
    let setup = &hole.record().setup;
    let legal = course.legal();
    let mut area = ReliefArea {
        option,
        reference: Vec3::ZERO,
        hole: setup
            .cup(course)
            .ok_or("missing cup for a decision")?
            .position,
        club_length_m: standard_club(ClubId::Driver).length_m,
        bunker: Vec::new(),
        penalty_area: None,
        tee: relief_ground::tee_outline(setup, course).to_vec(),
        green: course
            .hole(setup.hole)
            .ok_or("missing green for a decision")?
            .green
            .outline
            .clone(),
        required_area: None,
        green_placement: false,
        condition: None,
        footprint: Vec::new(),
        ball_radius_m: RELIEF_BALL_RADIUS_M,
    };
    if call == "rules.ask_relief" {
        area.footprint.clone_from(&decision.footprint);
        let kind = match option {
            ReliefOption::TemporaryWater => Some(AbnormalKind::TemporaryWater),
            ReliefOption::GroundUnderRepair => Some(AbnormalKind::GroundUnderRepair),
            ReliefOption::ImmovableObstruction => Some(AbnormalKind::ImmovableObstruction),
            _ => None,
        };
        if let Some(ball) = hole.rules().ball() {
            area.condition = relief_ground::conditions(course, ball, Default::default())
                .into_iter()
                .find(|candidate| {
                    kind.is_none_or(|kind| kind == candidate.kind)
                        && relief::relief_available(hole.rules(), &legal, &area, candidate)
                });
        }
    }
    compare_argument(input, "area", &rules::relief_value(&area))?;
    if matches!(
        call,
        "rules.go_forward"
            | "rules.choose_penalty"
            | "rules.declare_provisional"
            | "rules.declare_unplayable"
    ) {
        let from = hole.rules().last().map_or(Area::General, |last| {
            legal.area_at(last.from, &area.tee, &area.green)
        });
        compare_argument(input, "from_area", &(from as i64).into())?;
    }
    Ok(())
}

fn check_legal(fields: &Fields<'_>, course: &Course) -> Result<()> {
    let expected = rules::legal_value(course);
    let expected = expected
        .as_dict()
        .ok_or("expected computed arguments dictionary")?;
    for (key, value) in expected.entries() {
        compare_argument(
            fields,
            key.as_str().ok_or("expected computed argument name")?,
            value,
        )?;
    }
    Ok(())
}

fn check_decision_world(fields: &Fields<'_>, hole: &Hole, course: &Course) -> Result<()> {
    let setup = &hole.record().setup;
    if fields.dict.entries().is_empty() {
        return Err(format!("{}ground: missing", fields.prefix).into());
    }
    let ground = fields.nested("ground")?;
    compare_argument(&ground, "kind", &"course_ground".into())?;
    let identity = object([
        ("id", course.data().id.as_str().into()),
        ("revision", course.revision().into()),
    ]);
    compare_argument(&ground, "course", &identity)?;
    compare_argument(fields, "course", &identity)?;
    let kind = if fields.dict.get("setup").is_some() {
        "standard"
    } else {
        "course"
    };
    compare_argument(fields, "kind", &kind.into())?;
    for (key, value) in [
        ("firmness", setup.firmness),
        ("moisture", setup.moisture),
        ("green_speed_m", setup.green_speed_m),
    ] {
        compare_argument(&ground, key, &value.into())?;
    }
    let cup = setup
        .cup(course)
        .ok_or("missing cup for a decision")?
        .position;
    compare_argument(fields, "cup", &rules::point_value(cup))?;
    compare_argument(fields, "clock_s", &hole.clock_s().into())?;
    let air = fields.nested("air")?;
    compare_argument(&air, "kind", &"constant_air".into())?;
    compare_argument(&air, "gusts", &rules::array([]))?;
    let air = air.nested("air")?;
    let sample = setup.air().sample_air(hole.clock_s(), cup);
    for (key, value) in [
        ("temperature_c", sample.temperature_c),
        ("pressure_pa", sample.pressure_pa),
        ("relative_humidity", sample.relative_humidity),
        ("wind_reference_height_m", sample.wind_reference_height_m),
        ("roughness_length_m", sample.roughness_length_m),
    ] {
        compare_argument(&air, key, &value.into())?;
    }
    for (key, value) in [
        ("mean_wind_mps", sample.mean_wind_mps),
        ("gust_mps", sample.gust_mps),
    ] {
        compare_argument(&air, key, &rules::point_value(value))?;
    }
    Ok(())
}

fn read_marks(fields: &Fields<'_>) -> Result<Vec<WearMark>> {
    let marks = array(fields, "marks")?;
    (0..marks.len())
        .map(|index| {
            let mark = item(fields, "marks", marks, index)?;
            Ok(WearMark {
                kind: choice(
                    &mark,
                    "kind",
                    &[WearMarkKind::Divot, WearMarkKind::PitchMark],
                )?,
                start: mark.point("start")?,
                end: mark.point("end")?,
                depth_m: finite_number(&mark, "depth_m")?,
                surface: choice(&mark, "surface", Surface::ALL)?,
            })
        })
        .collect()
}

fn finite_number(fields: &Fields<'_>, key: &str) -> Result<Real> {
    fields.number(key).and_then(|n| {
        n.is_finite()
            .then_some(n)
            .ok_or_else(|| format!("{}{key}: expected finite number", fields.prefix).into())
    })
}

fn optional_point(fields: &Fields<'_>, key: &str) -> Result<Option<Vec3>> {
    let no_point = [Real::INFINITY; 3];
    fields.read(key, "Vector3", |value| match value {
        Variant::Vector3(point) if point.values == no_point => Some(None),
        Variant::Vector3(point) if point.values.iter().all(|v| v.is_finite()) => {
            let [x, y, z] = point.values;
            Some(Some(Vec3::new(x, y, z)))
        }
        _ => None,
    })
}

fn read_outcome(fields: &Fields<'_>) -> Result<StrokeOutcome> {
    Ok(StrokeOutcome {
        end: choice(
            fields,
            "end",
            &[End::AtRest, End::Holed, End::InWater, End::TimedOut],
        )?,
        start: fields.point("start")?,
        rest: fields.point("rest")?,
        rest_surface: choice(fields, "rest_surface", Surface::ALL)?,
        ball_radius_m: finite_number(fields, "ball_radius_m")?,
        carry_m: finite_number(fields, "carry_m")?,
        total_m: finite_number(fields, "total_m")?,
        embedded: fields.read("embedded", "boolean", |value| match value {
            Variant::Bool(value) => Some(*value),
            _ => None,
        })?,
        penalty_entry: optional_point(fields, "penalty_entry")?,
        marks: if fields.dict.get("marks").is_some() {
            read_marks(fields)?
        } else {
            Vec::new()
        },
    })
}

fn rules_difference(row: &Fields<'_>, hole: &Hole) -> Result<Option<String>> {
    let snapshot = row.nested("output")?;
    let expected_rules = snapshot.read("rules", "dictionary", checked_dict)?;
    if let Some(refusal) = snapshot.dict.get("refusal")
        && refusal.as_str() != Some("")
    {
        return Ok(Some(format!(
            "{}refusal: recorded refusal for an applied transition",
            snapshot.prefix
        )));
    }
    let actual_rules = rules::rules_value(hole.rules());
    if let Some(field) = discrete_difference(expected_rules, &actual_rules)
        .or_else(|| reference_difference(expected_rules, &actual_rules))
    {
        return Ok(Some(format!("{}rules.{field}", snapshot.prefix)));
    }
    let expected = choice(&snapshot.nested("prompt")?, "kind", PROMPTS)?;
    let actual = hole.prompt().kind;
    Ok((expected != actual)
        .then(|| format!("{}prompt.kind: {expected:?} -> {actual:?}", snapshot.prefix)))
}

fn first_outcome_difference(
    expected: &StrokeOutcome,
    actual: &StrokeOutcome,
) -> Option<(&'static str, i64, i64)> {
    [
        ("end", expected.end as i64, actual.end as i64),
        (
            "rest_surface",
            expected.rest_surface as i64,
            actual.rest_surface as i64,
        ),
    ]
    .into_iter()
    .find_map(|(field, expected, actual)| (actual != expected).then_some((field, expected, actual)))
}

fn number_difference(field: &str, expected: Real, actual: Real, tolerance: Real) -> Option<String> {
    let delta = (expected - actual).abs();
    (!delta.is_finite() || delta > tolerance).then(|| format!("{field}: {expected} -> {actual}"))
}

fn other_outcome_difference(
    fields: &Fields<'_>,
    expected: &StrokeOutcome,
    actual: &StrokeOutcome,
) -> Option<String> {
    let diff = [
        ("carry_m", expected.carry_m, actual.carry_m, 0.1),
        ("total_m", expected.total_m, actual.total_m, POSITION_M),
    ]
    .into_iter()
    .find_map(|(field, expected, actual, tolerance)| {
        number_difference(field, expected, actual, tolerance)
    })
    .or_else(|| (expected.embedded != actual.embedded).then(|| "embedded differs".into()))
    .or_else(|| match (expected.penalty_entry, actual.penalty_entry) {
        (Some(expected), Some(actual)) => position_difference("penalty_entry", expected, actual),
        (None, None) => None,
        _ => Some("penalty_entry differs".into()),
    })
    .or_else(|| {
        fields
            .dict
            .get("marks")
            .and_then(|_| marks_difference(&expected.marks, &actual.marks))
    });
    diff.map(|diff| format!("{}{diff}", fields.prefix))
}

fn marks_difference(expected: &[WearMark], actual: &[WearMark]) -> Option<String> {
    if expected.len() != actual.len() {
        return Some("marks: count differs".into());
    }
    expected
        .iter()
        .zip(actual)
        .enumerate()
        .find_map(|(index, (expected, actual))| {
            let difference = (expected.kind != actual.kind)
                .then(|| "kind differs".into())
                .or_else(|| position_difference("start", expected.start, actual.start))
                .or_else(|| position_difference("end", expected.end, actual.end))
                .or_else(|| number_difference("depth_m", expected.depth_m, actual.depth_m, 1e-4))
                .or_else(|| (expected.surface != actual.surface).then(|| "surface differs".into()));
            difference.map(|diff| format!("marks[{index}].{diff}"))
        })
}

pub(super) fn position_difference(field: &str, expected: Vec3, actual: Vec3) -> Option<String> {
    let delta = (expected - actual).length();
    (!delta.is_finite() || delta > POSITION_M).then(|| format!("{field} differs by {delta:.6} m"))
}

pub(super) fn lie_difference(expected: BallLie, actual: BallLie) -> Option<String> {
    if expected.surface != actual.surface {
        return Some(format!(
            "lie.surface {:?} -> {:?}",
            expected.surface, actual.surface
        ));
    }
    if let Some(difference) = position_difference("lie.spot", expected.spot, actual.spot) {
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

pub fn check_replay(course: &Arc<Course>, hole: &Hole) -> Result<()> {
    let bytes = hole.record().to_bytes()?;
    let replay = Hole::resume(course.clone(), &bytes)?;
    if replay.record().to_bytes()? != bytes
        || hole.rules() != replay.rules()
        || hole.ball_lie() != replay.ball_lie()
        || hole.clock_s().to_bits() != replay.clock_s().to_bits()
    {
        return Err("completed replay differs from its saved hole".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::rules::OPTIONS;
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
        let mut fields = fields.entries().to_vec();
        if let Some((key, tail)) = path.split_once('.') {
            let (_, value) = fields
                .iter_mut()
                .find(|(name, _)| name.as_str() == Some(key))
                .unwrap();
            *value = Variant::Dict(mutate(value.as_dict().unwrap(), tail, replacement));
        } else {
            let key = fields
                .iter()
                .position(|(key, _)| key.as_str() == Some(path));
            match (key, replacement) {
                (Some(index), Some(value)) => fields[index].1 = value,
                (Some(index), None) => {
                    fields.remove(index);
                }
                (None, Some(value)) => fields.push((path.into(), value)),
                (None, None) => {}
            }
        }
        Dict::new(fields)
    }

    fn mutations(path: &str, value: &Variant) -> Vec<(String, Variant)> {
        use golf_sim_base::variant::{self, Array, Components};

        let at = |suffix: &str| {
            if path.is_empty() {
                suffix.to_owned()
            } else {
                format!("{path}.{suffix}")
            }
        };
        let number = |value: Real| {
            if value.is_finite() {
                value + 100.0
            } else {
                100.0
            }
        };
        let components = |values: &[Real], indexed: &str| {
            values
                .iter()
                .enumerate()
                .map(move |(axis, &value)| {
                    (
                        format!("{path}{indexed}.{}", ["x", "y", "z"][axis]),
                        axis,
                        number(value),
                    )
                })
                .collect::<Vec<_>>()
        };
        let one = |value| vec![(path.to_owned(), value)];
        match value {
            Variant::Dict(fields) => fields
                .entries()
                .iter()
                .enumerate()
                .flat_map(|(index, (key, value))| {
                    mutations(&at(key.as_str().unwrap()), value)
                        .into_iter()
                        .map(move |(name, mutated)| {
                            let mut fields = fields.entries().to_vec();
                            fields[index].1 = mutated;
                            (name, Variant::Dict(Dict::new(fields)))
                        })
                })
                .collect(),
            Variant::Array(array) => array
                .items
                .iter()
                .enumerate()
                .flat_map(|(index, value)| {
                    mutations(&format!("{path}[{index}]"), value)
                        .into_iter()
                        .map(move |(name, mutated)| {
                            let mut items = array.items.clone();
                            items[index] = mutated;
                            (
                                name,
                                Variant::Array(Array::typed(array.element_type.clone(), items)),
                            )
                        })
                })
                .collect(),
            Variant::PackedByteArray(_) => Vec::new(),
            Variant::PackedFloat64Array(values) => values
                .iter()
                .enumerate()
                .map(|(index, &value)| {
                    let mut values = values.clone();
                    values[index] = number(value);
                    (
                        format!("{path}[{index}]"),
                        Variant::PackedFloat64Array(values),
                    )
                })
                .collect(),
            Variant::PackedInt64Array(values) => values
                .iter()
                .enumerate()
                .map(|(index, &value)| {
                    let mut values = values.clone();
                    values[index] = value + 100;
                    (
                        format!("{path}[{index}]"),
                        Variant::PackedInt64Array(values),
                    )
                })
                .collect(),
            Variant::Vector2(point) => components(&point.values, "")
                .into_iter()
                .map(|(path, axis, value)| {
                    let mut point = point.clone();
                    point.values[axis] = value;
                    (path, Variant::Vector2(point))
                })
                .collect(),
            Variant::Vector3(point) => components(&point.values, "")
                .into_iter()
                .map(|(path, axis, value)| {
                    let mut point = point.clone();
                    point.values[axis] = value;
                    (path, Variant::Vector3(point))
                })
                .collect(),
            Variant::PackedVector2Array(points) => points
                .values
                .iter()
                .enumerate()
                .flat_map(|(index, point)| {
                    components(point, &format!("[{index}]")).into_iter().map(
                        move |(path, axis, value)| {
                            let mut values = points.values.clone();
                            values[index][axis] = value;
                            (
                                path,
                                Variant::PackedVector2Array(Components {
                                    values,
                                    width: points.width,
                                }),
                            )
                        },
                    )
                })
                .collect(),
            Variant::PackedVector3Array(points) => points
                .values
                .iter()
                .enumerate()
                .flat_map(|(index, point)| {
                    components(point, &format!("[{index}]")).into_iter().map(
                        move |(path, axis, value)| {
                            let mut values = points.values.clone();
                            values[index][axis] = value;
                            (
                                path,
                                Variant::PackedVector3Array(Components {
                                    values,
                                    width: points.width,
                                }),
                            )
                        },
                    )
                })
                .collect(),
            Variant::Bool(value) => one(Variant::Bool(!value)),
            Variant::Int(value) => {
                let n = value.value();
                let field = path.rsplit('.').next().unwrap_or_default();
                let mutated = match field {
                    "kind" => {
                        if path.ends_with("prompt.kind") {
                            (n + 1) % 6
                        } else {
                            (n + 1) % 15
                        }
                    }
                    "end_reason" => {
                        if n == 0 {
                            1
                        } else {
                            0
                        }
                    }
                    "end" => (n + 1) % 4,
                    "status" => (n + 1) % 7,
                    "next" => (n + 1) % 9,
                    "surface" | "rest_surface" => (n + 1) % Surface::ALL.len() as i64,
                    "zone" | "sit" => (n + 1) % 3,
                    "option" => (n + 1) % OPTIONS.len() as i64,
                    "from_area" => (n + 1) % 5,
                    "divot" => (n + 1) % 4,
                    "strike_variant" | "info_mode" => 1 - n,
                    "info_level" => {
                        if n == 2 {
                            1
                        } else {
                            2
                        }
                    }
                    _ => n + 100,
                };
                one(mutated.into())
            }
            Variant::Float(value) => one(number(value.value()).into()),
            Variant::String(value) => {
                let changed = match value.as_str() {
                    "putter" => "7iron",
                    "stroke" => "go_forward",
                    "hole_record.to_bytes" => "rules.after_stroke",
                    "4" | "5" => "6",
                    _ => "other",
                };
                one(changed.into())
            }
            Variant::Nil => {
                let value = match path.rsplit('.').next().unwrap_or_default() {
                    "provisional" => object([
                        ("tee", rules::point_value(Vec3::ZERO)),
                        ("rulings", rules::array([])),
                    ]),
                    "penalty_area" => object([
                        (
                            "outline",
                            Variant::PackedVector2Array(Components {
                                values: vec![[0.0, 0.0], [5.0, 0.0], [5.0, 5.0]],
                                width: variant::FloatWidth::Double,
                            }),
                        ),
                        ("red", Variant::Bool(true)),
                    ]),
                    "relief" => object([
                        ("reference", rules::point_value(Vec3::ZERO)),
                        ("option", 1.into()),
                    ]),
                    _ => return Vec::new(),
                };
                one(value)
            }
            _ => panic!("{path}: add a mutation for {value:?}"),
        }
    }

    fn pattern(path: &str) -> String {
        let mut pattern = String::new();
        let mut remainder = path;
        while let Some((prefix, indexed)) = remainder.split_once('[') {
            let (_, rest) = indexed.split_once(']').unwrap();
            pattern.push_str(prefix);
            pattern.push_str("[*]");
            remainder = rest;
        }
        pattern.push_str(remainder);
        pattern
    }

    fn is_ignored_mutation(path: &str) -> bool {
        let pattern = pattern(path);
        IGNORED_RECORD_FIELDS.iter().any(|(field, _)| {
            pattern == *field
                || pattern
                    .strip_prefix(field)
                    .is_some_and(|suffix| matches!(suffix, ".x" | ".y" | ".z" | "[*]"))
        })
    }

    fn value_at<'a>(value: &'a Variant, path: &str) -> &'a Variant {
        let (key, tail) = path.split_once('.').unwrap_or((path, ""));
        let value = if let Some((key, index)) = key.split_once('[') {
            let Variant::Array(array) = get(value.as_dict().unwrap(), key) else {
                panic!("{path}: expected array");
            };
            &array.items[index.trim_end_matches(']').parse::<usize>().unwrap()]
        } else {
            get(value.as_dict().unwrap(), key)
        };
        if tail.is_empty() {
            value
        } else {
            value_at(value, tail)
        }
    }

    fn set_at(value: &mut Variant, path: &str, replacement: Variant) {
        let (key, tail) = path.split_once('.').unwrap_or((path, ""));
        let dict = match value {
            Variant::Dict(dict) => dict,
            _ => panic!("{path}: expected dictionary"),
        };
        let member = if let Some((key, index)) = key.split_once('[') {
            let Some(Variant::Array(array)) = dict.get_mut(key) else {
                panic!("{path}: expected array");
            };
            &mut array.items[index.trim_end_matches(']').parse::<usize>().unwrap()]
        } else {
            dict.get_mut(key).unwrap()
        };
        if tail.is_empty() {
            *member = replacement;
        } else {
            set_at(member, tail, replacement);
        }
    }

    fn encode_record(record: &Variant, bytes: &Variant) -> Variant {
        let Variant::PackedByteArray(bytes) = bytes else {
            unreachable!()
        };
        let body = golf_sim_base::variant::encode(record).unwrap();
        let mut bytes = bytes[..8].to_vec();
        bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&body);
        Variant::PackedByteArray(bytes)
    }

    fn mirror(source: &mut Variant, from: &str, to: &str) {
        set_at(source, to, value_at(source, from).clone());
    }

    fn last_ruling_index(source: &Variant) -> usize {
        let Variant::Array(rows) = value_at(source, "transition.output.rules.rulings") else {
            unreachable!()
        };
        rows.items.len() - 1
    }

    fn sync_record_copies(source: &mut Variant, path: &str) {
        for (from, to) in [
            ("record.setup", "case.input.setup"),
            ("record.settings", "case.input.profile.settings"),
            ("record.course_revision", "case.input.course.revision"),
            ("record.entries[0].attempt", "case.input.strokes[0].attempt"),
            ("record.entries[0].attempt", "transition.input.attempt"),
            (
                "record.entries[0].execution",
                "case.input.strokes[0].execution",
            ),
        ] {
            if path == from
                || path
                    .strip_prefix(from)
                    .is_some_and(|tail| tail.starts_with('.'))
            {
                mirror(source, from, to);
            }
        }
        let entry_copy = value_at(source, "record").clone();
        let encoded = encode_record(&entry_copy, value_at(source, "case.output.bytes"));
        set_at(source, "case.output.bytes", encoded);
        set_at(source, "case.output.decoded", entry_copy);
    }

    fn sync_transition_copies(source: &mut Variant, path: &str) {
        let last = format!(
            "transition.output.rules.rulings[{}]",
            last_ruling_index(source)
        );
        if path.starts_with("record.entries[0].attempt") {
            mirror(
                source,
                "record.entries[0].attempt",
                &format!("{last}.attempt"),
            );
        }
        if path.starts_with("transition.input.outcome.start.") {
            mirror(
                source,
                "transition.input.outcome.start",
                &format!("{last}.from"),
            );
        }
        if path.starts_with("transition.input.outcome.embedded")
            && integer(value_at(source, &format!("{last}.status"))) == 4
        {
            mirror(
                source,
                "transition.input.outcome.embedded",
                &format!("{last}.embedded"),
            );
        }
        if path.starts_with("transition.input.rules.tee.") {
            mirror(
                source,
                "transition.input.rules.tee",
                "transition.output.rules.tee",
            );
        }
        if path.starts_with("transition.output.rules.rulings[0].next") {
            let next = integer(value_at(source, &format!("{last}.next")));
            let prompt = match next {
                0 => PromptKind::Done,
                2 => PromptKind::MaybeLost,
                4 => PromptKind::Drop,
                5 => PromptKind::Place,
                7 => PromptKind::Choose,
                _ => PromptKind::Play,
            };
            set_at(
                source,
                "transition.output.prompt.kind",
                (prompt as i64).into(),
            );
        }
        mirror(source, &last, "transition.output.prompt.ruling");
    }

    const PLAYBACK: &str = "case.input.strokes[0].playback";

    fn sync_rest_copies(source: &mut Variant, path: &str) {
        let Some(index) = indexed(path, "record.entries") else {
            return;
        };
        let entry = format!("record.entries[{index}]");
        let rest_path = format!("{entry}.rest");
        if without_axis(path) != rest_path {
            return;
        }
        let rest = value_at(source, &rest_path).clone();
        let Variant::Vector3(point) = &rest else {
            unreachable!()
        };
        let [x, _, z] = point.values;
        let spot_path = format!("{entry}.lie.spot");
        let mut spot = value_at(source, &spot_path).clone();
        let Variant::Vector3(spot_values) = &mut spot else {
            unreachable!()
        };
        spot_values.values[0] = x;
        spot_values.values[2] = z;
        set_at(source, &spot_path, spot);
        if index != 0 {
            return;
        }
        set_at(source, &format!("{PLAYBACK}.rest_position"), rest.clone());
        let mut positions = value_at(source, &format!("{PLAYBACK}.positions")).clone();
        let Variant::PackedVector3Array(positions_values) = &mut positions else {
            unreachable!()
        };
        *positions_values.values.last_mut().unwrap() = point.values;
        set_at(source, &format!("{PLAYBACK}.positions"), positions);
        let events = value_at(source, &format!("{PLAYBACK}.events"));
        let Variant::Array(events) = events else {
            unreachable!()
        };
        let times = value_at(source, &format!("{PLAYBACK}.times"));
        let Variant::PackedFloat64Array(times) = times else {
            unreachable!()
        };
        let terminal = *times.last().unwrap();
        let indices: Vec<_> = events
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, event)| {
                (event.as_dict().unwrap().get("time_s") == Some(&terminal.into())).then_some(i)
            })
            .collect();
        for index in indices {
            set_at(
                source,
                &format!("{PLAYBACK}.events[{index}].position"),
                rest.clone(),
            );
        }
        mirror(source, &rest_path, "transition.input.outcome.rest");
        let last = format!(
            "transition.output.rules.rulings[{}]",
            last_ruling_index(source)
        );
        mirror(source, &rest_path, &format!("{last}.rest"));
        if integer(value_at(source, &format!("{last}.next"))) == 1 {
            mirror(source, &rest_path, &format!("{last}.spot"));
        }
        let launch = value_at(source, &format!("{PLAYBACK}.launch.position"));
        let Variant::Vector3(launch) = launch else {
            unreachable!()
        };
        let total = Vec3::new(x - launch.values[0], 0.0, z - launch.values[2]).length();
        set_at(source, "transition.input.outcome.total_m", total.into());
    }

    fn times(source: &Variant) -> &[Real] {
        let Variant::PackedFloat64Array(times) = value_at(source, &format!("{PLAYBACK}.times"))
        else {
            unreachable!()
        };
        times
    }

    fn events(source: &Variant) -> &[Variant] {
        let Variant::Array(events) = value_at(source, &format!("{PLAYBACK}.events")) else {
            unreachable!()
        };
        &events.items
    }

    fn indexed(path: &str, field: &str) -> Option<usize> {
        path.strip_prefix(field)?
            .strip_prefix('[')?
            .split_once(']')?
            .0
            .parse()
            .ok()
    }

    fn sync_playback_copies(source: &mut Variant, original: &Variant, path: &str) {
        let Some(path) = path
            .strip_prefix(PLAYBACK)
            .and_then(|path| path.strip_prefix('.'))
        else {
            return;
        };
        for field in ["position", "velocity", "spin"] {
            if path
                .strip_prefix("launch.")
                .is_some_and(|path| path.starts_with(field))
            {
                mirror(
                    source,
                    &format!("{PLAYBACK}.launch.{field}"),
                    &format!("{PLAYBACK}.events[0].{field}"),
                );
            }
        }
        let sample_position = indexed(path, "positions")
            .or_else(|| path.starts_with("launch.position.").then_some(0));
        if let Some(index) = sample_position {
            let key = format!("{PLAYBACK}.positions");
            let mut positions = value_at(source, &key).clone();
            let Variant::PackedVector3Array(points) = &mut positions else {
                unreachable!()
            };
            if index == 0 {
                let launch = value_at(source, &format!("{PLAYBACK}.launch.position"));
                let Variant::Vector3(launch) = launch else {
                    unreachable!()
                };
                points.values[0] = launch.values;
            }
            let position = rules::point_value({
                let [x, y, z] = points.values[index];
                Vec3::new(x, y, z)
            });
            set_at(source, &key, positions);
            let time = times(original)[index];
            for (index, event) in events(original).iter().enumerate() {
                if get(event.as_dict().unwrap(), "time_s") == &time.into() {
                    set_at(
                        source,
                        &format!("{PLAYBACK}.events[{index}].position"),
                        position.clone(),
                    );
                }
            }
            if index == 0 {
                let rest = vector(
                    value_at(source, PLAYBACK).as_dict().unwrap(),
                    "rest_position",
                );
                let launch = vector(
                    value_at(source, &format!("{PLAYBACK}.launch"))
                        .as_dict()
                        .unwrap(),
                    "position",
                );
                let delta = rest - launch;
                let total = Vec3::new(delta.x, 0.0, delta.z).length();
                set_at(source, "transition.input.outcome.total_m", total.into());
            }
        }
        if let Some(index) = indexed(path, "times") {
            let before = times(original)[index];
            let after = times(source)[index];
            for (index, event) in events(original).iter().enumerate() {
                if get(event.as_dict().unwrap(), "time_s") == &before.into() {
                    set_at(
                        source,
                        &format!("{PLAYBACK}.events[{index}].time_s"),
                        after.into(),
                    );
                }
            }
        }
        if path == "rest_surface" {
            mirror(
                source,
                &format!("{PLAYBACK}.rest_surface"),
                "transition.input.outcome.rest_surface",
            );
        }
        if path == "end_reason" {
            let end = integer(value_at(source, &format!("{PLAYBACK}.end_reason")));
            set_at(source, "transition.input.outcome.end", end.into());
            let last = events(source).len() - 1;
            let kind = if end == EndReason::Rest as i64 {
                EventKind::Rest
            } else {
                EventKind::Holed
            };
            set_at(
                source,
                &format!("{PLAYBACK}.events[{last}].kind"),
                (kind as i64).into(),
            );
            if kind == EventKind::Rest {
                for field in ["velocity", "spin"] {
                    set_at(
                        source,
                        &format!("{PLAYBACK}.events[{last}].{field}"),
                        rules::point_value(Vec3::ZERO),
                    );
                }
            }
        }
    }

    const UNROUTABLE_MUTATIONS: &[(&str, &str)] = &[
        (
            "record.format",
            "The format discriminator must retain the record body layout.",
        ),
        (
            "record.entries[*].kind",
            "A decision uses a different payload from a stroke.",
        ),
        (
            "record.setup.hole",
            "The synthetic tee and cup belong to the original hole.",
        ),
        (
            "record.setup.pin_zone",
            "The synthetic cup is only available in the recorded pin zone.",
        ),
        (
            "record.setup.seed",
            "A new seed is authoritative and can diverge later in launch or lie.",
        ),
        (
            "record.setup.temperature_c",
            "A new temperature is authoritative and can change launch.",
        ),
        (
            "record.setup.wind_mps",
            "The grounded putt does not sample flight wind.",
        ),
        (
            "record.setup.pressure_pa",
            "The grounded putt does not sample airborne drag.",
        ),
        (
            "record.setup.humidity",
            "The grounded putt does not sample airborne drag.",
        ),
        (
            "record.setup.firmness",
            "The grounded putt does not bounce.",
        ),
        (
            "record.setup.moisture",
            "A different moisture need not change the synthetic putt.",
        ),
        (
            "record.setup.green_speed_m",
            "A different green speed need not change this shot through the cup.",
        ),
        (
            "record.settings.strike_variant",
            "Exact replay supplies the recorded execution.",
        ),
        (
            "record.settings.info_mode",
            "Both information levels use the same exact stroke.",
        ),
        (
            "record.settings.tour_slopes",
            "This changes the HUD, outside exact replay.",
        ),
        (
            "record.settings.hole_overview",
            "This changes the HUD, outside exact replay.",
        ),
        (
            "record.entries[*].club_id",
            "Changing the club supplies a different valid replay input. Only downstream fields can diagnose it.",
        ),
        (
            "record.entries[*].flagstick_in",
            "Changing the flag supplies a different valid replay input. Only downstream fields can diagnose it.",
        ),
        (
            "record.entries[*].execution.power",
            "A different legal power reaches downstream physics. A power outside the meter range tests input validity.",
        ),
        (
            "record.entries[*].execution.timing_fault",
            "The value supplies the exact swing. Only downstream fields can diagnose a different value.",
        ),
        (
            "record.entries[*].execution.has_strike",
            "This changes the source for a lawful exact swing. Only downstream fields can diagnose a different value.",
        ),
    ];

    fn without_axis(path: &str) -> &str {
        path.rsplit_once('.')
            .filter(|(_, tail)| matches!(*tail, "x" | "y" | "z"))
            .map_or(path, |(head, _)| head)
    }

    fn is_mirror(path: &str, source: &Variant) -> bool {
        if let Some(path) = path
            .strip_prefix(PLAYBACK)
            .and_then(|path| path.strip_prefix('.'))
        {
            if indexed(path, "positions")
                .is_some_and(|index| index == 0 || index + 1 == times(source).len())
            {
                return true;
            }
            if let Some(index) = indexed(path, "events") {
                return path.ends_with(".time_s")
                    || without_axis(path).ends_with(".position")
                    || index == 0
                        && (without_axis(path).ends_with(".velocity")
                            || without_axis(path).ends_with(".spin"));
            }
        }
        let path = pattern(path);
        [
            "case.input.setup",
            "case.input.profile.settings",
            "case.input.course.revision",
            "case.input.strokes[*].attempt",
            "case.input.strokes[*].execution",
            "case.output.decoded",
            "case.output.bytes",
            "case.input.strokes[*].playback.rest_position",
            "transition.input.attempt",
            "transition.input.outcome.rest",
            "transition.input.outcome.end",
            "transition.input.outcome.rest_surface",
            "transition.output.prompt.kind",
            "transition.output.prompt.ruling",
            "transition.output.rules.tee",
            "transition.output.rules.rulings[*].attempt",
            "transition.output.rules.rulings[*].from",
            "transition.output.rules.rulings[*].rest",
        ]
        .iter()
        .any(|field| {
            path == *field
                || path
                    .strip_prefix(field)
                    .is_some_and(|tail| tail.starts_with('.') || tail.starts_with('['))
        })
    }

    fn require_mutations_to_fail(
        case: &Variant,
        record: &Dict,
        transition: &Dict,
        run: impl Fn(&Dict, &Dict) -> Projected,
        skip: impl Fn(&str) -> bool,
    ) {
        let source = object([
            ("case", case.clone()),
            ("record", Variant::Dict(record.clone())),
            ("transition", Variant::Dict(transition.clone())),
        ]);
        let mut failures = Vec::new();
        for (path, mut mutated) in mutations("", &source) {
            let record_path = path.strip_prefix("case.").unwrap_or(&path);
            if is_mirror(&path, &source)
                || record_path == "transition.id"
                || is_ignored_mutation(record_path)
                || UNROUTABLE_MUTATIONS.iter().any(|(field, reason)| {
                    assert!(!reason.is_empty());
                    *field == without_axis(&pattern(record_path))
                })
                || skip(record_path)
            {
                continue;
            }
            // Change the source and then update its copies, leaving replay as independent evidence.
            if get(transition, "call").as_str() == Some("rules.after_stroke") {
                sync_rest_copies(&mut mutated, &path);
                sync_playback_copies(&mut mutated, &source, &path);
                sync_record_copies(&mut mutated, &path);
                sync_transition_copies(&mut mutated, &path);
            }
            let case = value_at(&mutated, "case").as_dict().unwrap();
            let transition = value_at(&mutated, "transition").as_dict().unwrap();
            let diagnostic = run(case, transition)
                .err()
                .map_or_else(|| "mutation passed".into(), |err| err.to_string());
            if !names_mutation(&path, &diagnostic) {
                failures.push(format!("{path}: {diagnostic}"));
            }
        }
        assert!(
            failures.is_empty(),
            "unverified mutations:\n{}",
            failures.join("\n")
        );
    }

    fn names_mutation(path: &str, diagnostic: &str) -> bool {
        let path = path
            .strip_prefix("case.")
            .or_else(|| path.strip_prefix("record."))
            .or_else(|| path.strip_prefix("transition."))
            .unwrap_or(path);
        let path = without_axis(path);
        if diagnostic.contains(path) {
            return true;
        }
        if let Some(tail) = path.strip_prefix("input.strokes[0].playback.") {
            if tail.starts_with("times[")
                && diagnostic.contains("playback.times: expected increasing finite playback times")
            {
                return true;
            }
            if tail.starts_with("events[")
                && tail.ends_with(".kind")
                && diagnostic.contains(tail.trim_end_matches(".kind"))
            {
                return true;
            }
            if [("rest_surface", "rest_surface"), ("end_reason", "end")]
                .iter()
                .any(|(leaf, pair)| {
                    tail == *leaf && diagnostic.contains(&format!("input.outcome.{pair})"))
                })
            {
                return true;
            }
        }
        if let Some((index, field)) = path
            .strip_prefix("entries[")
            .and_then(|path| path.split_once("]."))
        {
            return (field.starts_with("lie.") && diagnostic.contains(field))
                || (field == "rest"
                    && diagnostic.contains(&format!("stroke {index}: rest differs")));
        }
        [
            ("versions.record", "unsupported hole record version"),
            ("course_revision", "the record needs course revision"),
        ]
        .iter()
        .any(|(field, message)| path == *field && diagnostic.contains(message))
    }

    #[test]
    fn all_decision_companions_check_their_recorded_arguments() {
        use golf_sim::setup::HoleSetup;
        use golf_sim_base::{Seed, Vec2};
        use std::path::Path;

        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/courses/test-course");
        let course = Course::open(&dir).unwrap();
        let setup = HoleSetup::standard(&course, 1, Seed(42));
        let hole = Hole::start(course.clone(), setup.clone()).unwrap();
        let cup = setup.cup(&course).unwrap().position;
        let setup_value = Variant::Dict(mutate(&setup.to_dict(), "course_id", None));
        let record = object([("setup", setup_value.clone())]);
        let legal = rules::legal_value(&course);
        let identity = get(legal.as_dict().unwrap(), "course");
        let rules = rules::rules_value(hole.rules());
        let air = setup.air().sample_air(hole.clock_s(), cup);
        let world = object([
            ("kind", "standard".into()),
            ("course", identity.clone()),
            ("setup", setup_value.clone()),
            ("clock_s", hole.clock_s().into()),
            ("cup", rules::point_value(cup)),
            (
                "ground",
                object([
                    ("kind", "course_ground".into()),
                    ("course", identity.clone()),
                    ("firmness", setup.firmness.into()),
                    ("moisture", setup.moisture.into()),
                    ("green_speed_m", setup.green_speed_m.into()),
                ]),
            ),
            (
                "air",
                object([
                    ("kind", "constant_air".into()),
                    ("gusts", rules::array([])),
                    (
                        "air",
                        object([
                            ("temperature_c", air.temperature_c.into()),
                            ("pressure_pa", air.pressure_pa.into()),
                            ("relative_humidity", air.relative_humidity.into()),
                            (
                                "wind_reference_height_m",
                                air.wind_reference_height_m.into(),
                            ),
                            ("roughness_length_m", air.roughness_length_m.into()),
                            ("mean_wind_mps", rules::point_value(air.mean_wind_mps)),
                            ("gust_mps", rules::point_value(air.gust_mps)),
                        ]),
                    ),
                ]),
            ),
        ]);
        let cases = [
            (
                "rules.go_forward",
                DecisionKind::GoForward,
                ReliefOption::StrokeAndDistance,
                false,
                true,
            ),
            (
                "rules.choose_penalty",
                DecisionKind::Relief,
                ReliefOption::Lateral,
                false,
                true,
            ),
            (
                "rules.declare_provisional",
                DecisionKind::Relief,
                ReliefOption::Provisional,
                false,
                true,
            ),
            (
                "rules.declare_unplayable",
                DecisionKind::Relief,
                ReliefOption::BackOnLine,
                true,
                true,
            ),
            (
                "rules.ask_relief",
                DecisionKind::Relief,
                ReliefOption::GroundUnderRepair,
                true,
                false,
            ),
            (
                "rules.embedded_relief",
                DecisionKind::Relief,
                ReliefOption::Embedded,
                true,
                false,
            ),
            (
                "rules.after_drop",
                DecisionKind::Drop,
                ReliefOption::Cancel,
                true,
                false,
            ),
            (
                "rules.place",
                DecisionKind::Place,
                ReliefOption::Cancel,
                false,
                false,
            ),
        ];
        for (call, kind, option, records_legal, records_from) in cases {
            let mut input = vec![("rules", rules.clone())];
            let mut decision = DecisionEntry {
                kind,
                option: OPTIONS.iter().position(|choice| *choice == option).unwrap() as i64,
                point: cup,
                footprint: vec![],
                ruling: Dict::default(),
            };
            if matches!(kind, DecisionKind::GoForward | DecisionKind::Relief) {
                if call == "rules.ask_relief" {
                    decision.footprint = vec![Vec2::new(0.2, 0.3)];
                }
                input.push((
                    "area",
                    rules::relief_value(&ReliefArea {
                        option,
                        reference: Vec3::ZERO,
                        hole: cup,
                        club_length_m: standard_club(ClubId::Driver).length_m,
                        bunker: vec![],
                        penalty_area: None,
                        tee: relief_ground::tee_outline(&setup, &course).to_vec(),
                        green: course.hole(setup.hole).unwrap().green.outline.clone(),
                        required_area: None,
                        green_placement: false,
                        condition: None,
                        footprint: decision.footprint.clone(),
                        ball_radius_m: RELIEF_BALL_RADIUS_M,
                    }),
                ));
            }
            if records_legal {
                input.push(("legal", legal.clone()));
            }
            if records_from {
                input.push(("from_area", (Area::General as i64).into()));
            }
            if matches!(kind, DecisionKind::Drop | DecisionKind::Place) {
                input.extend([
                    ("course", identity.clone()),
                    ("setup", setup_value.clone()),
                    ("world", world.clone()),
                ]);
                if kind == DecisionKind::Drop {
                    let drop = object([
                        ("first", rules::point_value(cup)),
                        ("rest", rules::point_value(cup + Vec3::new(0.3, 0.0, 0.0))),
                    ]);
                    decision.ruling = drop.as_dict().unwrap().clone();
                    input.push(("drop", drop));
                } else {
                    input.push(("spot", rules::point_value(cup)));
                }
            }
            let row = object([
                ("id", "synthetic-decision".into()),
                ("call", call.into()),
                ("input", object(input)),
                (
                    "output",
                    object([
                        ("rules", rules.clone()),
                        ("refusal", "".into()),
                        (
                            "prompt",
                            object([("kind", 0.into()), ("ruling", Variant::Nil)]),
                        ),
                    ]),
                ),
            ]);
            let verify = |row: &Variant| -> Result<()> {
                let fields = Fields::root(row.as_dict().unwrap());
                check_input_rules(&fields, &hole)?;
                check_decision_input(
                    &fields,
                    &decision,
                    record.as_dict().unwrap(),
                    &hole,
                    &course,
                )?;
                if let Some(field) = rules_difference(&fields, &hole)? {
                    return Err(field.into());
                }
                Ok(())
            };
            check_transition_fields(call, &Fields::root(row.as_dict().unwrap())).unwrap();
            verify(&row).unwrap();
            for (path, corrupted) in mutations("", &row) {
                if !path.starts_with("input.") && !path.starts_with("output.rules.") {
                    continue;
                }
                let diagnostic = verify(&corrupted).expect_err(&format!("{call} accepted {path}"));
                assert!(
                    names_mutation(&path, &diagnostic.to_string()),
                    "{call} {path}: {diagnostic}"
                );
            }
        }
    }

    /// A record of three putts on the test course, each recorded as resting `offsets[i]` times the
    /// position tolerance past where it stops.
    fn three_putts(offsets: [Real; 3]) -> (Arc<Course>, Dict) {
        use golf_sim::{
            action::{StrokeChoice, Swing},
            records::hole::decode_envelope,
            setup::HoleSetup,
        };
        use golf_sim_base::{Seed, variant};
        use std::path::Path;

        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/courses/test-course");
        let course = Course::open(&dir).unwrap();
        let setup = HoleSetup::standard(&course, 1, Seed(7));
        let direction = Vec3::new(1.0, 0.0, 0.0);
        let putt = StrokeChoice::stock(ClubId::Putter, direction)
            .with_aim_direction(direction)
            .with_swing(Swing::Exact {
                power: 0.4,
                timing_fault: 0.0,
                strike_m: None,
            });
        let mut hole = Hole::start(course.clone(), setup).unwrap();
        for offset in offsets {
            let mut trial = hole.clone();
            let step = trial.act(Action::Stroke(putt.clone())).unwrap();
            let rest = step.stroke.unwrap().outcome.rest + direction * (offset * POSITION_M);
            hole.act_seeded(putt.clone(), rest).unwrap();
        }

        let bytes = hole.record().to_bytes().unwrap();
        let mut record = decode_envelope(&bytes).unwrap();
        for path in ["driver", "setup.course_id"] {
            record = mutate(&record, path, None);
        }
        let Variant::Array(entries) = record.get_mut("entries").unwrap() else {
            unreachable!()
        };
        for entry in &mut entries.items {
            let fields = mutate(entry.as_dict().unwrap(), "swing", None);
            *entry = Variant::Dict(mutate(&fields, "address_usec", None));
        }
        *record.get_mut("versions").unwrap() = object([
            ("record", "4".into()),
            ("sim", "0.9.1".into()),
            ("stroke", "0.1.9".into()),
            ("rules", "0.3.1".into()),
        ]);
        let body = variant::encode(&Variant::Dict(record.clone())).unwrap();
        let mut packed = bytes[..8].to_vec();
        packed.extend_from_slice(&(body.len() as u32).to_le_bytes());
        packed.extend_from_slice(&body);
        let info_mode = get(get(&record, "settings").as_dict().unwrap(), "info_mode");
        let strokes = (0_i64..3).map(|attempt| object([("attempt", attempt.into())]));
        let case = object([
            ("id", "record".into()),
            ("call", "hole_record.to_bytes".into()),
            (
                "input",
                object([
                    ("info_mode", info_mode.clone()),
                    ("strokes", rules::array(strokes)),
                ]),
            ),
            (
                "output",
                object([
                    ("bytes", Variant::PackedByteArray(packed)),
                    ("strokes", 3.into()),
                    ("penalties", 0.into()),
                    ("phase", ADDRESS.into()),
                ]),
            ),
        ]);
        (course, case.as_dict().unwrap().clone())
    }

    #[test]
    fn records_check_each_stroke_from_its_recorded_rest() {
        use std::path::Path;

        let (course, case) = three_putts([0.8; 3]);
        let case = &case;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/courses/test-course");

        let seeded = replay_from(Start::Recorded, case, &course, &[], false, None).unwrap();
        assert!(
            matches!(seeded.1, CaseOutcome::Compared { departures, .. } if departures.is_empty())
        );
        let chained = replay_from(Start::Chained, case, &course, &[], false, None)
            .err()
            .expect("the chained replay builds up the offsets")
            .to_string();
        assert!(
            chained.starts_with("record: stroke 1: rest differs"),
            "{chained}"
        );
        let public = replay_public(case, &course, &[], false)
            .err()
            .unwrap()
            .to_string();
        assert_eq!(public, format!("chained replay: {chained}"));

        let case = mutate(
            case,
            "input.course",
            Some(object([
                ("id", "test-course".into()),
                ("revision", course.revision().into()),
            ])),
        );
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/records/holes/fixture.bin");
        let Variant::Dict(header) = corpus::read_with_local(&path, None).unwrap() else {
            unreachable!()
        };
        let run = || {
            crate::corpus::FixtureRun::from_fixture(
                &path,
                Some("records"),
                &[dir.parent().unwrap().to_path_buf()],
                crate::corpus::malformed_cases::fixture_with_cases(
                    &header,
                    vec![Variant::Dict(case.clone())],
                ),
            )
            .unwrap()
        };
        let report = |run: crate::corpus::FixtureRun| {
            crate::tolerance::CheckReport::from_result(run.check())
                .unwrap()
                .failure_count()
        };
        assert_eq!(
            report(run()),
            1,
            "a public record is also replayed as one chain"
        );
        assert_eq!(
            report(run().as_local()),
            0,
            "a fixture checked as local data replays each stroke from its recorded rest"
        );
    }

    #[test]
    fn a_rule_in_departures_lists_a_stroke_of_a_public_record() {
        use std::{fs, path::Path};

        let (course, case) = three_putts([0.0, 1.5, 0.0]);
        let case = mutate(
            &case,
            "input.course",
            Some(object([
                ("id", "test-course".into()),
                ("revision", course.revision().into()),
            ])),
        );
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let testdata = std::env::temp_dir()
            .join(format!("golf-listed-{}", std::process::id()))
            .join("testdata");
        for key in ["records/holes", "rules/transitions"] {
            fs::create_dir_all(testdata.join(key)).unwrap();
            fs::copy(
                workspace.join("testdata").join(key).join("fixture.bin"),
                testdata.join(key).join("fixture.bin"),
            )
            .unwrap();
        }
        fs::copy(
            workspace.join("testdata/tolerances.toml"),
            testdata.join("tolerances.toml"),
        )
        .unwrap();
        fs::write(
            testdata.join("departures.toml"),
            format!(
                "[[trace_departure]]\nfixture = \"records/holes\"\nid_sha256 = \"{}\"\ncall = 1\nchange = \"precision\"\n",
                golf_sim_base::digest::sha256_hex(b"record")
            ),
        )
        .unwrap();
        let path = testdata.join("records/holes/fixture.bin");
        let Variant::Dict(header) = corpus::read_with_local(&path, None).unwrap() else {
            unreachable!()
        };
        let run = crate::corpus::FixtureRun::from_fixture(
            &path,
            Some("records"),
            &[workspace.join("testdata/courses")],
            crate::corpus::malformed_cases::fixture_with_cases(&header, vec![Variant::Dict(case)]),
        )
        .unwrap();
        let report = crate::tolerance::CheckReport::from_result(run.check()).unwrap();
        fs::remove_dir_all(testdata.parent().unwrap()).unwrap();
        assert_eq!(report.failure_count(), 0, "{report}");
        assert!(
            report
                .to_string()
                .contains("change precision, compared but for strokes[1]"),
            "the listed public record is skipped at its stroke, not chained: {report}"
        );
    }

    #[test]
    fn a_listed_stroke_must_differ_and_the_others_must_match() {
        let (course, case) = three_putts([0.0, 1.5, 0.0]);
        let listed = |attempt| {
            replay_from(
                Start::Recorded,
                &case,
                &course,
                &[],
                false,
                Some(Listing {
                    attempt,
                    change: "precision",
                }),
            )
        };
        let unlisted = replay_from(Start::Recorded, &case, &course, &[], false, None)
            .err()
            .unwrap()
            .to_string();
        assert!(
            unlisted.starts_with("record: stroke 1: rest differs"),
            "{unlisted}"
        );
        assert!(matches!(
            listed(1).unwrap().1,
            CaseOutcome::PrecisionDeparture { change, .. } if change == "precision, compared but for strokes[1]"
        ));
        assert_eq!(
            listed(2).err().unwrap().to_string(),
            unlisted,
            "a stroke before the listed one is compared"
        );
        assert_eq!(
            listed(0).err().unwrap().to_string(),
            "record: stroke 0 is listed as a departure and matches"
        );
        let (matching_course, matching) = three_putts([0.0; 3]);
        let past_the_end = replay_from(
            Start::Recorded,
            &matching,
            &matching_course,
            &[],
            false,
            Some(Listing {
                attempt: 3,
                change: "precision",
            }),
        );
        assert_eq!(
            past_the_end.err().unwrap().to_string(),
            "record: listed stroke 3 is not in the record"
        );
        let (course, case) = three_putts([0.0, 1.5, 1.5]);
        let later = replay_from(
            Start::Recorded,
            &case,
            &course,
            &[],
            false,
            Some(Listing {
                attempt: 1,
                change: "precision",
            }),
        )
        .err()
        .unwrap()
        .to_string();
        assert!(
            later.starts_with("record: stroke 2: rest differs"),
            "a stroke after the listed one is compared: {later}"
        );
        let drifted = replay_from(
            Start::Recorded,
            &case,
            &course,
            &[],
            true,
            Some(Listing {
                attempt: 1,
                change: "precision",
            }),
        )
        .unwrap()
        .1;
        let CaseOutcome::PrecisionDeparture { actual, .. } = drifted else {
            panic!("drift reports a listed record as a departure");
        };
        assert!(
            actual
                .as_dict()
                .unwrap()
                .get("stroke 2: rest differs by 0.075000 m")
                .is_some(),
            "drift still reports a later stroke's difference: {actual:?}"
        );
    }

    #[test]
    fn record_replay_checks_fields_and_recording_pairs() {
        record_replay_checks_fields(false);
    }

    #[test]
    fn records_match_penalty_relief_from_a_play_prompt() {
        record_replay_checks_fields(true);
    }

    fn record_replay_checks_fields(playable_penalty: bool) {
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
        if playable_penalty {
            let Variant::Array(regions) = root.get_mut("regions").unwrap() else {
                unreachable!()
            };
            regions.items.push(object([
                ("id", "penalty".into()),
                ("legal", "penalty_area".into()),
                ("penalty_color", "red".into()),
                ("hole", 1.into()),
                (
                    "polygon",
                    Variant::PackedVector2Array(golf_sim_base::variant::Components {
                        values: vec![
                            [cup.x - 5.0, cup.z - 5.0],
                            [cup.x + 5.0, cup.z - 5.0],
                            [cup.x + 5.0, cup.z + 5.0],
                            [cup.x - 5.0, cup.z + 5.0],
                        ],
                        width: golf_sim_base::variant::FloatWidth::Double,
                    }),
                ),
            ]));
        }
        let course = Course::parse(&variant::encode(&payload).unwrap()).unwrap();
        let setup = HoleSetup {
            wind_mps: Vec3::ZERO,
            ..HoleSetup::standard(&course, 1, Seed(42))
        };
        let mut hole = Hole::start(course.clone(), setup).unwrap();
        let direction = Vec3::new(0.0, 0.0, -1.0);
        let mut choice = StrokeChoice::stock(ClubId::Putter, direction)
            .with_aim_direction(direction)
            .with_swing(Swing::Exact {
                // Half the putter's full speed, as a stroke of 0.5 gave before the putter's speed
                // rose to PUTT_REACH_SPEED times its length.
                power: 0.5 / golf_sim_stroke::tuning::PUTT_REACH_SPEED,
                timing_fault: 0.0,
                strike_m: None,
            });
        choice.flagstick_in = Some(true);
        let start_rules = rules::rules_value(hole.rules());
        let first = hole.act(Action::Stroke(choice)).unwrap().stroke.unwrap();

        let bytes = hole.record().to_bytes().unwrap();
        let as_reference = |mut record: Dict| {
            record = mutate(&record, "driver", None);
            record = mutate(&record, "setup.course_id", None);
            let Variant::Array(entries) = record.get_mut("entries").unwrap() else {
                unreachable!()
            };
            for entry in &mut entries.items {
                let fields = entry.as_dict().unwrap();
                *entry =
                    Variant::Dict(mutate(&mutate(fields, "swing", None), "address_usec", None));
            }
            record
        };
        let mut record = as_reference(decode_envelope(&bytes).unwrap());
        *record.get_mut("versions").unwrap() = object([
            ("record", "4".into()),
            ("sim", "0.9.1".into()),
            ("stroke", "0.1.9".into()),
            ("rules", "0.3.1".into()),
        ]);
        let case = |record: &Dict, shots: Vec<Variant>, hole: &Hole| {
            let body = variant::encode(&Variant::Dict(record.clone())).unwrap();
            let mut bytes = bytes[..8].to_vec();
            bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&body);
            object([
                ("id", "record".into()),
                ("call", "hole_record.to_bytes".into()),
                (
                    "input",
                    object([
                        (
                            "info_mode",
                            get(get(record, "settings").as_dict().unwrap(), "info_mode").clone(),
                        ),
                        ("strokes", rules::array(shots)),
                    ]),
                ),
                (
                    "output",
                    object([
                        ("bytes", Variant::PackedByteArray(bytes)),
                        ("strokes", (hole.rules().strokes() as i64).into()),
                        ("penalties", (hole.rules().penalties() as i64).into()),
                        (
                            "phase",
                            match hole.prompt().kind {
                                PromptKind::Play => ADDRESS,
                                PromptKind::Done => HOLE_DONE,
                                _ => DECIDE,
                            }
                            .into(),
                        ),
                    ]),
                ),
            ])
        };
        let reference_record = record.clone();
        let replay_record = |record: &Dict| {
            let row = case(record, vec![object([("attempt", 0.into())])], &hole);
            replay_public(row.as_dict().unwrap(), &course, &[], false)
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
            let row = case(&record, vec![shot(playback)], &hole);
            replay_public(row.as_dict().unwrap(), &course, &[], false)
        };
        assert!(
            matches!(replay_with_playback(&first.playback).unwrap().1, CaseOutcome::Compared { departures, .. } if departures.is_empty())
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

        let transition_case = |outcome: &StrokeOutcome, after: &Hole| {
            object([
                ("id", "record/rules.after_stroke/case".into()),
                ("call", "rules.after_stroke".into()),
                (
                    "input",
                    object([
                        ("attempt", 0.into()),
                        ("rules", start_rules.clone()),
                        ("legal", rules::legal_value(&course)),
                        ("hole", rules::point_value(cup)),
                        ("doubtful", Variant::Bool(false)),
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
                                    rules::point_value(outcome.penalty_entry.unwrap_or(Vec3::new(
                                        Real::INFINITY,
                                        Real::INFINITY,
                                        Real::INFINITY,
                                    ))),
                                ),
                                ("marks", rules::array([])),
                            ]),
                        ),
                    ]),
                ),
                (
                    "output",
                    object([
                        ("rules", rules::rules_value(after.rules())),
                        ("refusal", "".into()),
                        (
                            "prompt",
                            object([
                                (
                                    "kind",
                                    (PROMPTS
                                        .iter()
                                        .position(|kind| *kind == after.prompt().kind)
                                        .unwrap() as i64)
                                        .into(),
                                ),
                                ("ruling", {
                                    let rules = rules::rules_value(after.rules());
                                    let Variant::Array(rulings) =
                                        get(rules.as_dict().unwrap(), "rulings")
                                    else {
                                        unreachable!()
                                    };
                                    rulings.items.last().cloned().unwrap_or(Variant::Nil)
                                }),
                            ]),
                        ),
                    ]),
                ),
            ])
        };
        let ordinary_transition = transition_case(&first.outcome, &hole);
        let ordinary_transition = ordinary_transition.as_dict().unwrap();
        check_transition_fields("rules.after_stroke", &Fields::root(ordinary_transition)).unwrap();
        for (parent, key) in [
            ("input", "doubtful"),
            ("input", "hole"),
            ("input", "attempt"),
            ("outcome", "marks"),
            ("output", "refusal"),
        ] {
            let mut row = ordinary_transition.clone();
            let remove = |dict: &mut Dict| {
                *dict = Dict::new(
                    dict.entries()
                        .iter()
                        .filter(|(name, _)| name.as_str() != Some(key))
                        .cloned()
                        .collect(),
                );
            };
            let Some(Variant::Dict(fields)) = row.get_mut(if parent == "output" {
                "output"
            } else {
                "input"
            }) else {
                unreachable!()
            };
            if parent == "outcome" {
                let Some(Variant::Dict(outcome)) = fields.get_mut("outcome") else {
                    unreachable!()
                };
                remove(outcome);
            } else {
                remove(fields);
            }
            let error = check_transition_fields("rules.after_stroke", &Fields::root(&row))
                .expect_err(&format!("companion without {parent}.{key} passed"));
            assert!(error.to_string().contains(key), "{error}");
        }
        let playback = first.playback;
        let replay_with = |shot: Dict, transition: &Dict| {
            let row = case(&reference_record, vec![Variant::Dict(shot)], &hole);
            replay_public(row.as_dict().unwrap(), &course, &[transition], false)
        };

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
                let bad = mutate(ordinary_transition, path, replacement);
                let error = replay_with(shot(&playback).as_dict().unwrap().clone(), &bad)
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
                let error = replay_with(bad, ordinary_transition)
                    .err()
                    .expect("malformed fixture passed")
                    .to_string();
                assert!(error.contains(path), "{path}: {error}");
            }
        }

        let check = |playback: &golf_sim_physics::values::ShotResult| {
            replay_with(
                shot(playback).as_dict().unwrap().clone(),
                ordinary_transition,
            )
        };
        let mut unsupported_rest = playback.clone();
        *unsupported_rest.positions.last_mut().unwrap() += Vec3::new(1.0, 0.0, 0.0);
        let mut no_finish_event = playback.clone();
        no_finish_event.events.pop();
        for (result, field) in [
            (check(&unsupported_rest), "playback.rest_position"),
            (check(&no_finish_event), "end_reason"),
        ] {
            let error = result.err().expect("inconsistent playback passed");
            assert!(error.to_string().contains(field), "{error}");
        }
        for (index, event) in playback.events.iter().enumerate() {
            let mut altered = playback.clone();
            altered.events[index].position.x += 100.0;
            let error = check(&altered).err().expect("displaced event passed");
            assert!(
                error
                    .to_string()
                    .contains(&format!("events[{index}].position")),
                "{error}"
            );
            if event.kind == EventKind::Rest {
                altered = playback.clone();
                altered.events[index].velocity.x += 100.0;
                let error = check(&altered)
                    .err()
                    .expect("Rest event had nonzero velocity");
                assert!(
                    error
                        .to_string()
                        .contains(&format!("events[{index}].velocity")),
                    "{error}"
                );
            }
        }

        let full_case = |record: &Dict, playback, hole: &Hole| {
            let entry = raw_entry(record, 0).unwrap();
            let shot = shot(playback);
            let shot = object([
                ("attempt", get(shot.as_dict().unwrap(), "attempt").clone()),
                ("playback", get(shot.as_dict().unwrap(), "playback").clone()),
                ("execution", get(entry, "execution").clone()),
                ("press_usec", Variant::PackedInt64Array(vec![1, 2, 3])),
            ]);
            let mut row = case(record, vec![shot], hole);
            let Variant::Dict(fields) = &mut row else {
                unreachable!()
            };
            let strokes = get(fields.get("input").unwrap().as_dict().unwrap(), "strokes").clone();
            *fields.get_mut("input").unwrap() = object([
                (
                    "course",
                    object([
                        ("id", course.data().id.as_str().into()),
                        ("revision", course.revision().into()),
                    ]),
                ),
                ("setup", get(record, "setup").clone()),
                (
                    "profile",
                    object([("settings", get(record, "settings").clone())]),
                ),
                (
                    "info_mode",
                    get(get(record, "settings").as_dict().unwrap(), "info_mode").clone(),
                ),
                ("strokes", strokes),
            ]);
            Variant::Dict(mutate(
                fields,
                "output.decoded",
                Some(Variant::Dict(record.clone())),
            ))
        };
        let ordinary_case = full_case(&reference_record, &playback, &hole);
        let ordinary_run =
            |row: &Dict, transition: &Dict| replay_public(row, &course, &[transition], false);
        assert!(
            matches!(ordinary_run(ordinary_case.as_dict().unwrap(), ordinary_transition).unwrap().1,
            CaseOutcome::Compared { departures, .. } if departures.is_empty())
        );
        let ordinary = ordinary_case.as_dict().unwrap();
        let claimed_completion = mutate(ordinary, "output.phase", Some(HOLE_DONE.into()));
        let error = replay_public(&claimed_completion, &course, &[], false)
            .err()
            .expect("an in-play final ruling passed without a stroke companion");
        assert!(error.to_string().contains("expected a final holed ruling"));
        let stroke_row =
            array(&Fields::root(ordinary).nested("input").unwrap(), "strokes").unwrap()[0].clone();
        for (rows, index) in [(vec![stroke_row.clone(), stroke_row], 1), (vec![], 0)] {
            let changed = mutate(ordinary, "input.strokes", Some(rules::array(rows)));
            let error = ordinary_run(&changed, ordinary_transition)
                .err()
                .unwrap_or_else(|| panic!("wrong row count passed at input.strokes[{index}]"));
            assert!(
                error
                    .to_string()
                    .contains(&format!("input.strokes[{index}].attempt")),
                "{error}"
            );
        }
        for (path, value) in [
            (
                "input.outcome.rest",
                rules::point_value(first.outcome.rest + Vec3::new(100.0, 0.0, 0.0)),
            ),
            ("input.outcome.future", 100.0.into()),
            (
                "input.legal.lost_ball",
                rules::legal_value(&course)
                    .as_dict()
                    .unwrap()
                    .get("in_bounds")
                    .unwrap()
                    .clone(),
            ),
            ("output.prompt.ruling.penalty_strokes", 100.into()),
        ] {
            let bad = mutate(ordinary_transition, path, Some(value));
            let error = ordinary_run(ordinary, &bad)
                .err()
                .expect("unchecked companion field passed");
            assert!(error.to_string().contains(path), "{error}");
        }
        let auxiliary = object([
            ("id", "record/rules.consequence/case".into()),
            ("call", "rules.consequence".into()),
            (
                "input",
                object([("found", 0.into()), ("future", 100.0.into())]),
            ),
            ("output", 0.into()),
        ]);
        let error = replay_public(
            ordinary,
            &course,
            &[ordinary_transition, auxiliary.as_dict().unwrap()],
            false,
        )
        .err()
        .expect("unclassified helper field passed");
        assert!(
            error.to_string().contains("transition[1].input.future"),
            "{error}"
        );

        require_mutations_to_fail(
            &ordinary_case,
            &reference_record,
            ordinary_transition,
            ordinary_run,
            |_| false,
        );

        for path in ["input.future", "output.future"] {
            let added = mutate(ordinary, path, Some(100.0.into()));
            let error = ordinary_run(&added, ordinary_transition)
                .err()
                .expect("unclassified record field passed");
            assert!(error.to_string().contains(path), "{error}");
        }

        let future = mutate(&reference_record, "setup.future", Some(100.0.into()));
        let future_case = full_case(&future, &playback, &hole);
        let error = ordinary_run(future_case.as_dict().unwrap(), ordinary_transition)
            .err()
            .expect("matching unknown leaves passed");
        assert!(error.to_string().contains("record.setup.future"), "{error}");

        let setup = &hole.record().setup;
        let tee = relief_ground::tee_outline(setup, &course).to_vec();
        let green = &course.hole(setup.hole).unwrap().green.outline;
        let from = hole.rules().last().unwrap().from;
        let from_area = course.legal().area_at(from, &tee, green);
        let call = if playable_penalty {
            "rules.choose_penalty"
        } else {
            "rules.declare_unplayable"
        };
        let decide = |hole: &mut Hole, option| {
            let pre_decision = rules::rules_value(hole.rules());
            let area = ReliefArea {
                option,
                reference: Vec3::ZERO,
                hole: cup,
                club_length_m: standard_club(ClubId::Driver).length_m,
                bunker: vec![],
                penalty_area: None,
                tee: tee.clone(),
                green: green.clone(),
                required_area: None,
                green_placement: false,
                condition: None,
                footprint: vec![],
                ball_radius_m: RELIEF_BALL_RADIUS_M,
            };
            hole.act(Action::Relief {
                option,
                footprint: vec![],
            })
            .unwrap();
            let decided = rules::rules_value(hole.rules());
            let ruling = array(&Fields::root(decided.as_dict().unwrap()), "rulings")
                .unwrap()
                .last()
                .unwrap()
                .clone();
            let mut input = vec![
                ("rules", pre_decision),
                ("area", rules::relief_value(&area)),
                ("from_area", (from_area as i64).into()),
            ];
            if !playable_penalty {
                input.push(("legal", rules::legal_value(&course)));
            }
            object([
                ("id", Variant::String(format!("record/{call}/case"))),
                ("call", call.into()),
                ("input", object(input)),
                (
                    "output",
                    object([
                        ("rules", decided),
                        ("refusal", "".into()),
                        (
                            "prompt",
                            object([
                                (
                                    "kind",
                                    (PROMPTS
                                        .iter()
                                        .position(|kind| *kind == hole.prompt().kind)
                                        .unwrap() as i64)
                                        .into(),
                                ),
                                ("ruling", ruling),
                            ]),
                        ),
                    ]),
                ),
            ])
        };
        let cancel = if playable_penalty {
            assert_eq!(hole.prompt().kind, PromptKind::Choose);
            let row = decide(&mut hole, ReliefOption::Cancel);
            assert_eq!(hole.prompt().kind, PromptKind::Play);
            assert!(hole.rules().last().unwrap().playable_in_penalty_area);
            Some(row)
        } else {
            None
        };
        let decision_transition = decide(&mut hole, ReliefOption::StrokeAndDistance);
        let decided_record =
            as_reference(decode_envelope(&hole.record().to_bytes().unwrap()).unwrap());
        let decided_record = mutate(
            &decided_record,
            "versions",
            Some(get(&reference_record, "versions").clone()),
        );
        let decided_case = full_case(&decided_record, &playback, &hole);
        let run = |row: &Dict, transition: &Dict| {
            let transitions: Vec<_> = [ordinary_transition]
                .into_iter()
                .chain(cancel.as_ref().and_then(Variant::as_dict))
                .chain([transition])
                .collect();
            replay_public(row, &course, &transitions, false)
        };
        let decision_transition = decision_transition.as_dict().unwrap();
        let decided_case_dict = decided_case.as_dict().unwrap();
        run(decided_case_dict, decision_transition).unwrap();
        let other_area = if from_area == Area::General {
            Area::Green
        } else {
            Area::General
        };
        let undetected: Vec<_> = [
            (
                "input.area.option",
                (ReliefOption::BackOnLine as i64).into(),
            ),
            ("input.from_area", (other_area as i64).into()),
        ]
        .into_iter()
        .filter_map(|(path, value)| {
            let corrupt = mutate(decision_transition, path, Some(value));
            match run(decided_case_dict, &corrupt) {
                Ok(_) => Some(path),
                Err(error) => {
                    assert!(error.to_string().contains(path), "{error}");
                    None
                }
            }
        })
        .collect();
        assert!(
            undetected.is_empty(),
            "matched decision accepted corrupt fields {undetected:?}"
        );
        let rules = get(decision_transition, "output").as_dict().unwrap();
        let mut snapshot = Variant::Dict(decision_transition.clone());
        let rulings = array(
            &Fields::root(get(rules, "rules").as_dict().unwrap()),
            "rulings",
        )
        .unwrap();
        let path = format!(
            "output.rules.rulings[{}].penalty_strokes",
            rulings.len() - 1
        );
        set_at(&mut snapshot, &path, 100.into());
        set_at(
            &mut snapshot,
            "output.prompt.ruling.penalty_strokes",
            100.into(),
        );
        let error = run(decided_case_dict, snapshot.as_dict().unwrap())
            .err()
            .expect("companion ruling mutation passed");
        assert!(error.to_string().contains(&path), "{error}");
        require_mutations_to_fail(
            &decided_case,
            &decided_record,
            decision_transition,
            run,
            |path| {
                !(path.starts_with("transition.input.area.")
                    || path.starts_with("transition.input.legal.")
                    || path == "transition.input.from_area")
            },
        );
    }
}
