use std::{collections::BTreeMap, sync::Arc};

use golf_sim::{
    action::{Action, StrokeChoice, Swing},
    hole::Hole,
    records::hole::{DecisionKind, StrokeFacts},
    setup::Mode,
};
use golf_sim_base::{
    PromptKind, Real, Vec3,
    variant::{Dict, Variant},
};
use golf_sim_course::course::Course;

use crate::{
    reference_records::{
        EASY_INFO_REFUSAL, ReferenceEntry, ReferenceHoleError, ReferenceHoleRecord,
        decode_hole_for_corpus, info_mode,
    },
    tolerance::CaseOutcome,
};

use super::{
    FixtureRun, Result, Runner,
    projection::{Pair, Projected, compared, id, rows},
    rules::OPTIONS,
};

mod advice;
mod observe;
mod records;

pub use observe::assert_last_stroke;
pub use records::assert_replays;
pub(super) use records::project as records;

struct AddressCase<'a> {
    index: usize,
    case: &'a Dict,
    input: Fields<'a>,
    output: Fields<'a>,
    mode: Mode,
    attempt: i64,
}

type Addresses<'a> = BTreeMap<usize, Vec<AddressCase<'a>>>;

pub(super) fn addresses(
    fixture: &mut FixtureRun,
    header: &Dict,
    drift: bool,
) -> Result<Vec<Projected>> {
    let companion = fixture.companion("records/holes")?;
    let records: BTreeMap<_, _> = rows(companion.as_dict().unwrap())
        .map(|record| (id(record), record))
        .collect();
    let expected_call = match fixture.runner {
        Runner::HoleAdvice => "hole_session.advice",
        Runner::HoleObserve => "hole_session.view",
        _ => unreachable!("not an address runner"),
    };
    let mut by_record = BTreeMap::<_, Addresses<'_>>::new();
    let mut outputs = BTreeMap::new();
    for (index, case) in rows(header).enumerate() {
        let parse = || -> Result<_> {
            let (record, address) = id(case)
                .rsplit_once("/address/")
                .ok_or("expected a record id and address index")?;
            let root = Fields::root(case);
            let call = root.read("call", "string", Variant::as_str)?;
            if call != expected_call {
                return Err(
                    format!("call: unknown call {call:?}, expected {expected_call:?}").into(),
                );
            }
            let input = root.nested("input")?;
            if input.dict.get("course").is_some() {
                input.nested("course")?;
            }
            let mode = info_mode(input.dict, "input")?;
            let attempt = input.integer("attempt")?;
            let output = root.nested("output")?;
            Ok((
                record,
                address.parse::<usize>()?,
                mode.map(|mode| AddressCase {
                    index,
                    case,
                    input,
                    output,
                    mode,
                    attempt,
                }),
            ))
        };
        match parse() {
            Ok((record, address, Some(case))) => {
                by_record
                    .entry(record)
                    .or_default()
                    .entry(address)
                    .or_default()
                    .push(case);
            }
            Ok((_, _, None)) => {
                outputs.insert(
                    index,
                    Ok((Variant::Nil, CaseOutcome::Refused(EASY_INFO_REFUSAL.into()))),
                );
            }
            Err(error) => {
                outputs.insert(index, Err(error));
            }
        }
    }
    for (record, mut addresses) in by_record {
        let result = records
            .get(record)
            .ok_or_else(|| format!("missing record {record:?}").into())
            .and_then(|source| {
                replay_addresses(fixture, source, drift, &mut addresses, &mut outputs)
            });
        for case in addresses.into_values().flatten() {
            let outcome = match &result {
                Err(error) if is_easy_refusal(error.as_ref()) => {
                    Ok((Variant::Nil, CaseOutcome::Refused(EASY_INFO_REFUSAL.into())))
                }
                Err(error) => Err(error.to_string().into()),
                Ok(()) => Err("reference address has no matching core address".into()),
            };
            outputs.insert(case.index, outcome);
        }
    }
    Ok(outputs.into_values().collect())
}

fn replay_addresses(
    fixture: &mut FixtureRun,
    source: &Dict,
    drift: bool,
    addresses: &mut Addresses<'_>,
    outputs: &mut BTreeMap<usize, Projected>,
) -> Result<()> {
    let course = fixture.require_course(source)?;
    let reference = read_record(source, &course)?;
    let mode = reference.setup.settings.info_mode;
    let mut hole = Hole::start(Arc::clone(&course), reference.setup)?;
    let mut attempt = 0;
    let mut address = 0;
    let mut last_stroke = None;
    for (index, entry) in reference
        .entries
        .into_iter()
        .map(Some)
        .chain([None])
        .enumerate()
    {
        let prefix = format!("{}/prefix/{index}", id(source));
        let action = entry.map(replay_action);
        if fixture.runner == Runner::HoleAdvice && !drift {
            advice::check_actions(&mut hole, &course, action.as_ref(), &prefix)?;
        }
        if hole.prompt().kind == PromptKind::Play {
            for case in addresses.remove(&address).into_iter().flatten() {
                let mut check = || -> Result<Pair> {
                    let case_course = fixture.require_course(case.case)?;
                    if !Arc::ptr_eq(&case_course, &course) {
                        return Err("course differs from its record".into());
                    }
                    let recorded_attempt = case.attempt;
                    if recorded_attempt != attempt {
                        return Err(format!(
                            "input.attempt: recorded {recorded_attempt}, replayed {attempt}"
                        )
                        .into());
                    }
                    if case.mode != mode {
                        return Err(format!(
                            "information mode {:?} differs from record {mode:?}",
                            case.mode
                        )
                        .into());
                    }
                    if fixture.runner == Runner::HoleAdvice {
                        advice::run(&hole, &course, &case, drift)
                    } else {
                        observe::run(&hole, &case, last_stroke.as_ref())
                    }
                };
                outputs.insert(case.index, check().map(compared));
            }
            address += 1;
        }
        if let Some(action) = action {
            attempt += i64::from(matches!(action, Action::Stroke(_)));
            let step = hole
                .act(action)
                .map_err(|error| format!("{prefix}: {error}"))?;
            if let Some(stroke) = step.stroke {
                last_stroke = Some(stroke);
            }
        }
    }
    Ok(())
}

fn read_record(case: &Dict, course: &Course) -> Result<ReferenceHoleRecord> {
    let output = Fields::root(case).nested("output")?;
    let bytes = output.read("bytes", "record bytes", |value| match value {
        Variant::PackedByteArray(bytes) => Some(bytes.as_slice()),
        _ => None,
    })?;
    Ok(decode_hole_for_corpus(bytes, &course.data().id)?)
}

fn is_easy_refusal(error: &(dyn std::error::Error + 'static)) -> bool {
    matches!(
        error.downcast_ref::<ReferenceHoleError>(),
        Some(ReferenceHoleError::UnsupportedEasy)
    )
}

fn exact_stroke(facts: &StrokeFacts) -> Action {
    let mut choice = StrokeChoice::stock(facts.club_id, facts.aim)
        .with_aim_direction(facts.aim)
        .with_swing(Swing::Exact {
            power: facts.execution.power,
            timing_fault: facts.execution.timing_fault,
            strike_m: facts.execution.strike_m,
        });
    choice.address = facts.address.clone();
    choice.flagstick_in = Some(facts.flagstick_in);
    Action::Stroke(choice)
}

fn replay_action(entry: ReferenceEntry) -> Action {
    match entry {
        ReferenceEntry::Stroke(facts) => exact_stroke(&facts),
        ReferenceEntry::Decision(decision) => match decision.kind {
            DecisionKind::GoForward => Action::GoForward,
            DecisionKind::Drop => Action::Drop(decision.point),
            DecisionKind::Place => Action::Place(decision.point),
            DecisionKind::Relief => Action::Relief {
                option: OPTIONS[decision.option as usize],
                footprint: decision.footprint,
            },
        },
    }
}

fn get<'a>(dict: &'a Dict, key: &str) -> &'a Variant {
    dict.get(key).unwrap_or_else(|| panic!("missing {key}"))
}

fn dict<'a>(fields: &'a Dict, key: &str) -> &'a Dict {
    get(fields, key).as_dict().unwrap()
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

struct Fields<'a> {
    dict: &'a Dict,
    prefix: String,
}

impl<'a> Fields<'a> {
    fn root(dict: &'a Dict) -> Self {
        Self {
            dict,
            prefix: String::new(),
        }
    }

    fn get(&self, key: &str) -> Result<&'a Variant> {
        self.dict
            .get(key)
            .ok_or_else(|| format!("{}{key}: missing", self.prefix).into())
    }

    fn read<T>(
        &self,
        key: &str,
        expected: &str,
        read: impl FnOnce(&'a Variant) -> Option<T>,
    ) -> Result<T> {
        read(self.get(key)?)
            .ok_or_else(|| format!("{}{key}: expected {expected}", self.prefix).into())
    }

    fn nested(&self, key: &str) -> Result<Self> {
        Ok(Self {
            dict: self.read(key, "dictionary", Variant::as_dict)?,
            prefix: format!("{}{key}.", self.prefix),
        })
    }

    fn integer(&self, key: &str) -> Result<i64> {
        self.read(key, "integer", |value| match value {
            Variant::Int(n) => Some(n.value()),
            _ => None,
        })
    }

    fn number(&self, key: &str) -> Result<Real> {
        self.read(key, "float", |value| match value {
            Variant::Float(n) => Some(n.value()),
            _ => None,
        })
    }

    fn point(&self, key: &str) -> Result<Vec3> {
        self.read(key, "Vector3", |value| match value {
            Variant::Vector3(point) if point.values.iter().all(|v| v.is_finite()) => {
                let [x, y, z] = point.values;
                Some(Vec3::new(x, y, z))
            }
            _ => None,
        })
    }
}
