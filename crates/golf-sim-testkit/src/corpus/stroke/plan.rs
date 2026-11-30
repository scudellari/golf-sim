//! The `stroke/plan` runner: of each recorded `stroke.plan` call it makes the plan again from
//! the recorded world, lie, aim, target, Stocks and shot slots, and compares the plan and every
//! stroke it played on the way, in order.

use std::collections::BTreeMap;

use golf_sim_base::{
    ClubId, Real, Vec3,
    variant::{Array, Dict, Variant},
};
use golf_sim_course::course::Course;
use golf_sim_stroke::{
    address::{Address, Setting},
    caddie::{Escape, ShotKind},
    plan::{self, Ask, ShotPlan, Try},
};

use crate::{
    corpus::{
        FixtureRun, Result,
        projection::{Projected, compared, rows},
        read, world,
    },
    tolerance::{CaseOutcome, FieldDeparture},
};

use super::delivery::address;

const KINDS: [ShotKind; 5] = [
    ShotKind::Full,
    ShotKind::Pitch,
    ShotKind::Chip,
    ShotKind::Bunker,
    ShotKind::Putt,
];

fn kind_code(kind: ShotKind) -> i64 {
    KINDS
        .iter()
        .position(|&known| known == kind)
        .map_or(-1, |at| at as i64)
}

fn kind(value: &Variant) -> read::Read<ShotKind> {
    let code = read::index(value)?;
    KINDS
        .get(code)
        .copied()
        .ok_or_else(|| read::FieldError::new("", format!("unknown shot kind {code}")))
}

fn club(value: &Variant) -> read::Read<ClubId> {
    let name = read::text(value)?;
    ClubId::from_name(name)
        .ok_or_else(|| read::FieldError::new("", format!("unknown club {name:?}")))
}

fn setup(address: &Address) -> Variant {
    Variant::Dict(Dict::new(
        Setting::ALL
            .into_iter()
            .map(|setting| (setting.key().into(), address.value(setting).into()))
            .collect(),
    ))
}

fn played(played: &Try) -> Variant {
    Variant::Dict(Dict::new(vec![
        ("club_id".into(), played.club.name().into()),
        ("kind".into(), kind_code(played.kind).into()),
        ("address".into(), setup(&played.address)),
        ("finish_m".into(), played.finish_m.into()),
        ("carry_m".into(), played.carry_m.into()),
        ("playable_rest".into(), Variant::Bool(played.playable_rest)),
    ]))
}

/// An escape as the core keeps it: its code, and the ground it goes to and the penalty-area
/// flag where it has them.
fn escape(escape: Escape) -> Variant {
    let (code, to, in_penalty_area) = match escape {
        Escape::None => (0, None, None),
        Escape::HackOut { to } => (1, Some(to), None),
        Escape::NoWayOut {
            toward,
            in_penalty_area,
        } => (2, Some(toward), Some(in_penalty_area)),
    };
    let mut fields = vec![("code".into(), Variant::from(code as i64))];
    if let Some(to) = to {
        fields.push(("to".into(), (to as i64).into()));
    }
    if let Some(flag) = in_penalty_area {
        fields.push(("in_penalty_area".into(), Variant::Bool(flag)));
    }
    Variant::Dict(Dict::new(fields))
}

/// A plan and its strokes, in one shape for the recorded output and the plan made again.
fn projection(
    plan: (ShotKind, ClubId, &Address, [Real; 3], Vec3, Escape),
    tries: Vec<Variant>,
) -> Variant {
    let (kind, club, address, [target_m, finish_m, carry_m], target, escape) = plan;
    Variant::Dict(Dict::new(vec![
        ("kind".into(), kind_code(kind).into()),
        ("club_id".into(), club.name().into()),
        ("address".into(), setup(address)),
        ("target_m".into(), target_m.into()),
        ("finish_m".into(), finish_m.into()),
        ("carry_m".into(), carry_m.into()),
        (
            "target".into(),
            Variant::Array(Array::new(vec![
                target.x.into(),
                target.y.into(),
                target.z.into(),
            ])),
        ),
        ("escape".into(), self::escape(escape)),
        ("tries".into(), Variant::Array(Array::new(tries))),
    ]))
}

/// A recorded stroke of the plan as the planner keeps it.
fn recorded_try(item: &Variant) -> read::Read<Try> {
    let item = read::dict(item)?;
    Ok(Try {
        club: read::at(item, "club_id", club)?,
        kind: read::at(item, "kind", kind)?,
        address: read::at(item, "address", |value| address(read::dict(value)?))?,
        finish_m: read::real_at(item, "finish_m")?,
        carry_m: read::real_at(item, "carry_m")?,
        playable_rest: read::boolean_at(item, "playable_rest")?,
    })
}

/// The recorded plan and the strokes it played.
fn recorded(output: &Dict) -> read::Read<(ShotPlan, Vec<Try>)> {
    let tries = read::items_at(output, "tries")?
        .iter()
        .enumerate()
        .map(|(at, item)| recorded_try(item).map_err(|error| error.within(&format!("tries[{at}]"))))
        .collect::<read::Read<Vec<_>>>()?;
    let escape = match read::at(output, "escape", read::index)? {
        0 => Escape::None,
        1 => Escape::HackOut {
            to: world::surface(output, "escape_to")?,
        },
        2 => Escape::NoWayOut {
            toward: world::surface(output, "escape_to")?,
            in_penalty_area: read::boolean_at(output, "in_penalty_area")?,
        },
        code => {
            return Err(read::FieldError::new(
                "escape",
                format!("unknown escape {code}"),
            ));
        }
    };
    let plan = ShotPlan {
        kind: read::at(output, "kind", kind)?,
        club: read::at(output, "club_id", club)?,
        address: read::at(output, "address", |value| address(read::dict(value)?))?,
        target_m: read::real_at(output, "target_m")?,
        finish_m: read::real_at(output, "finish_m")?,
        carry_m: read::real_at(output, "carry_m")?,
        target: read::vec3_at(output, "target")?,
        escape,
    };
    Ok((plan, tries))
}

fn made(plan: &ShotPlan, tries: &[Try]) -> Variant {
    projection(
        (
            plan.kind,
            plan.club,
            &plan.address,
            [plan.target_m, plan.finish_m, plan.carry_m],
            plan.target,
            plan.escape,
        ),
        tries.iter().map(played).collect(),
    )
}

/// True when two plans chose the same shot, club and setup through the same strokes.
fn same_choices(a: (&ShotPlan, &[Try]), b: (&ShotPlan, &[Try])) -> bool {
    a.0.kind == b.0.kind
        && a.0.club == b.0.club
        && a.0.address.same_as(&b.0.address)
        && a.1.len() == b.1.len()
        && a.1
            .iter()
            .zip(b.1)
            .all(|(x, y)| x.club == y.club && x.kind == y.kind && x.address.same_as(&y.address))
}

fn stocks(input: &Dict) -> read::Read<BTreeMap<ClubId, Address>> {
    let mut stocks = BTreeMap::new();
    for (name, value) in read::dict_at(input, "stocks")?.entries() {
        stocks.insert(club(name)?, address(read::dict(value)?)?);
    }
    Ok(stocks)
}

fn shots(input: &Dict) -> read::Read<BTreeMap<ShotKind, Address>> {
    let mut shots = BTreeMap::new();
    for (code, value) in read::dict_at(input, "shots")?.entries() {
        shots.insert(kind(code)?, address(read::dict(value)?)?);
    }
    Ok(shots)
}

fn case(
    case: &Dict,
    course: Option<&Course>,
) -> std::result::Result<(Variant, CaseOutcome), String> {
    let input = read::dict_at(case, "input")?;
    let output = read::dict_at(case, "output")?;
    let world = world::world(read::dict_at(input, "world")?, course)?;
    let lie =
        world::ball_lie(input.get("ball_lie")).map_err(|error| error.within("input.ball_lie"))?;
    // The reference flattens and normalises the aim before it plans.
    let aim = read::vec3_at(input, "aim")?;
    let ask = Ask {
        world: &world,
        lie,
        aim: Vec3::new(aim.x, 0.0, aim.z).normalized(),
        target: read::vec3_at(input, "target")?,
        stocks: stocks(input)?,
        shots: shots(input)?,
        choose_way_out: read::boolean_at(input, "choose_way_out")?,
    };
    let (recorded_plan, recorded_tries) = recorded(output)?;
    let expected = made(&recorded_plan, &recorded_tries);
    let (made_plan, tries) = plan::plan(&ask);
    if same_choices((&made_plan, &tries), (&recorded_plan, &recorded_tries)) {
        return Ok(compared((expected, made(&made_plan, &tries))));
    }
    // A different choice: the planner made again from the reference's own strokes must make the
    // recorded plan, so the choice turned on where the core's strokes rest.
    match plan::replay(&ask, &recorded_tries) {
        Ok((replayed, replayed_tries)) => {
            // The strokes both plans played alike are the core's own, held to the tolerances; the
            // rest are the reference's, which only the choices made from them are checked against.
            let shared = tries
                .iter()
                .zip(&recorded_tries)
                .take_while(|(x, y)| {
                    x.club == y.club && x.kind == y.kind && x.address.same_as(&y.address)
                })
                .count();
            let moved = tries
                .iter()
                .zip(&recorded_tries)
                .take(shared)
                .map(|(x, y)| (x.finish_m - y.finish_m).abs())
                .fold(0.0, Real::max);
            let checked_tries: Vec<Try> = tries
                .iter()
                .take(shared)
                .chain(replayed_tries.iter().skip(shared))
                .cloned()
                .collect();
            let id = read::text_at(case, "id")?;
            Ok((
                expected,
                CaseOutcome::Compared {
                    actual: made(&replayed, &checked_tries),
                    departures: vec![FieldDeparture {
                        id: id.into(),
                        field: "tries".into(),
                        change: format!(
                            "the core's strokes rest up to {moved:.3} m from the reference's and the plan chose \
                             otherwise; made again from the reference's strokes it is the recorded plan"
                        ),
                    }],
                },
            ))
        }
        _ => Ok(compared((expected, made(&made_plan, &tries)))),
    }
}

pub(in crate::corpus) fn project(
    fixture: &mut FixtureRun,
    header: &Dict,
    _drift: bool,
) -> Result<Vec<Projected>> {
    Ok(rows(header)
        .map(|row| {
            if let Some(outcome) = fixture.unsupported_sampler(row) {
                return Ok((Variant::Nil, outcome));
            }
            let call = read::text_at(row, "call")?;
            if call != "stroke.plan" {
                return Err(format!("call: unknown call {call:?}").into());
            }
            let course = fixture.resolve_course(row)?;
            Ok(case(row, course.as_deref())?)
        })
        .collect())
}
