//! The `stroke/plan` runner: of each recorded `stroke.plan` call it makes the plan again from
//! the recorded world, lie, aim, target, Stocks and shot slots, and compares the plan and every
//! stroke it played on the way, in order. A stroke that rests outside the bound is proven when
//! the reference's precision to its flight's first event accounts for the gap.

use std::collections::BTreeMap;

use golf_sim_base::{
    ClubId, Real, Seed, Vec3,
    trace::NoProbe,
    variant::{Array, Components, Dict, FloatWidth, Variant},
};
use golf_sim_course::course::Course;
use golf_sim_physics::{facade as sim, values::ShotEvent};
use golf_sim_stroke::{
    address::{Address, Setting},
    caddie::{Escape, ShotKind},
    delivery::DeliveryInput,
    plan::{self, Ask, ShotPlan, Try},
    stroke::{self, StrokeInput},
};

use crate::{
    corpus::{
        FixtureRun, Result,
        physics::reference_precision::{self, FirstEvent, Flight, Precision},
        projection::{Projected, rows},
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
    plan: (ShotKind, ClubId, &Address, [Real; 4], Vec3, Escape),
    tries: Vec<Variant>,
) -> Variant {
    let (kind, club, address, [target_m, finish_m, carry_m, aim_off_rad], target, escape) = plan;
    Variant::Dict(Dict::new(vec![
        ("kind".into(), kind_code(kind).into()),
        ("club_id".into(), club.name().into()),
        ("address".into(), setup(address)),
        // A lay-up plans to where its stroke rests, so its distance is its finish's and takes the
        // finish's bound; any other plan's distance is held to the default.
        (
            "target_m".into(),
            if target_m == finish_m { 0.0 } else { target_m }.into(),
        ),
        ("finish_m".into(), finish_m.into()),
        ("carry_m".into(), carry_m.into()),
        // A point, so its bounds scale with its largest component.
        (
            "target".into(),
            Variant::Vector3(Components {
                values: [target.x, target.y, target.z],
                width: FloatWidth::Double,
            }),
        ),
        ("aim_off_rad".into(), aim_off_rad.into()),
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
        aim: Vec3::ZERO,
    })
}

/// The recorded plan and the strokes it played.
pub(super) fn recorded(output: &Dict) -> read::Read<(ShotPlan, Vec<Try>)> {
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
        aim_off_rad: read::real_at(output, "aim_off_rad")?,
        escape,
    };
    Ok((plan, tries))
}

pub(super) fn made(plan: &ShotPlan, tries: &[Try]) -> Variant {
    projection(
        (
            plan.kind,
            plan.club,
            &plan.address,
            [plan.target_m, plan.finish_m, plan.carry_m, plan.aim_off_rad],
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
        && a.1.iter().zip(b.1).all(|(x, y)| same_stroke(x, y))
}

/// True when two strokes are the same club, shot type and setup.
fn same_stroke(a: &Try, b: &Try) -> bool {
    a.club == b.club && a.kind == b.kind && a.address.same_as(&b.address)
}

pub(super) fn stocks(input: &Dict) -> read::Read<BTreeMap<ClubId, Address>> {
    let mut stocks = BTreeMap::new();
    for (name, value) in read::dict_at(input, "stocks")?.entries() {
        stocks.insert(club(name)?, address(read::dict(value)?)?);
    }
    Ok(stocks)
}

pub(super) fn shots(input: &Dict) -> read::Read<BTreeMap<ShotKind, Address>> {
    let mut shots = BTreeMap::new();
    for (code, value) in read::dict_at(input, "shots")?.entries() {
        shots.insert(kind(code)?, address(read::dict(value)?)?);
    }
    Ok(shots)
}

/// How far a proven stroke may rest from the reference's: the stroke layer's bound on a rest.
const PROVEN_REST_M: Real = 0.05;
/// How far a restart at the first event may move a stroke's landing when the proof takes the
/// restarted flight as the stroke: only its roll may differ.
const RESTART_LANDING_M: Real = 1e-3;

/// Where a flight came to rest and first landed, along its aim.
struct Rest {
    finish_m: Real,
    carry_m: Real,
}

/// `made` as the planner plays it from the plan's lie along its aim.
fn stroke_input(ask: &Ask<'_, '_>, made: &Try) -> StrokeInput {
    let footprint = stroke::footprint(made.club, &made.address);
    StrokeInput {
        delivery: DeliveryInput {
            club: made.club,
            lie: ask.world.address_lie(ask.lie, &footprint, made.aim),
            address: made.address.clone(),
            attempt_seed: Seed(0),
        },
        aim: made.aim,
        gust_time_s: 0.0,
        flagstick_in: false,
    }
}

/// The first event of `input`'s flight (the apex or a trunk contact) replayed at `precision`, and
/// where the stroke rests when the core flies on from there. None when that event cannot be
/// replayed.
fn split_flight(
    ask: &Ask<'_, '_>,
    course: Option<&Course>,
    input: &StrokeInput,
    precision: Precision,
) -> Option<(FirstEvent, Rest)> {
    let launch = stroke::nominal_launch(input, ask.world);
    let air = ask.world.air_mean(input.ball_position());
    let ball = sim::standard_ball();
    let trunks = reference_precision::trunks(course);
    let t0 = ask.world.clock_s();
    let flight = Flight {
        launch: &launch,
        ball: &ball,
        air: &air,
        ground: ask.world.ground(),
        cup: None,
        trunks: &trunks,
        t0,
        step_scale: 1.0,
    };
    let event = reference_precision::first_event(&flight, precision).ok()?;
    let mut from = launch;
    from.position = event.position;
    from.velocity = event.velocity;
    from.spin = event.spin;
    let mut shot = sim::simulate_launch(
        &from,
        &ball,
        t0 + event.time_s,
        &air,
        ask.world.ground(),
        None,
        false,
        &mut NoProbe,
    );
    shot.launch = Some(launch);
    let rest = Rest {
        finish_m: shot.total_along_m(),
        carry_m: if shot.touchdowns.is_empty() {
            Real::NAN
        } else {
            shot.carry_m()
        },
    };
    Some((event, rest))
}

/// True when the core's own event is the replayed one, to the bit.
fn same_event(core: &ShotEvent, replayed: &FirstEvent) -> bool {
    core.kind == replayed.kind
        && core.time_s == replayed.time_s
        && core.position == replayed.position
        && core.velocity == replayed.velocity
        && core.spin == replayed.spin
}

/// `made`, a stroke that rests outside the bound from the reference's same stroke, with the
/// reference's rounding before its first event: its rest and landing moved by the difference
/// between its split flights in the reference's precision and in double precision. The restart
/// at the event moves both splits alike, so it cancels. Some when the moved rest lies within
/// `PROVEN_REST_M` of the reference's. The restart can move the rest of a stroke whose roll is
/// on a knife edge. When it leaves the landing within `RESTART_LANDING_M` of the stroke's, the
/// split flight in the reference's precision is the stroke, and its landing and rest must lie
/// within the bound of the reference's. The stroke is replayed along the line it was played on,
/// from the plan's lie. The double-precision replay must give the core's own first event to the
/// bit, so the replay still mirrors the core's flight.
/// `playable_rest` is not played again.
fn proven(
    ask: &Ask<'_, '_>,
    course: Option<&Course>,
    made: &Try,
    reference: &Try,
) -> Option<(Try, String)> {
    let input = stroke_input(ask, made);
    let core = stroke::nominal_rest(&input, ask.world);
    if core.total_along_m() != made.finish_m {
        return None;
    }
    let (event, double) = split_flight(ask, course, &input, Precision::Double)?;
    if !core
        .events
        .get(1)
        .is_some_and(|core| same_event(core, &event))
    {
        return None;
    }
    let (_, rounded) = split_flight(ask, course, &input, Precision::Reference)?;
    let apart = (made.finish_m - reference.finish_m).abs();
    let restart_m = (double.finish_m - made.finish_m).abs();
    let finish_m = made.finish_m + (rounded.finish_m - double.finish_m);
    let gap = (finish_m - reference.finish_m).abs();
    if gap <= PROVEN_REST_M {
        let change = format!(
            "the stroke rests {apart:.3} m from the reference's; with the reference's rounding to \
             its first event it rests {gap:.4} m from it (restarted there, the core's own flight \
             rests {restart_m:.4} m from its stroke)"
        );
        let carry_m = made.carry_m + (rounded.carry_m - double.carry_m);
        return Some((
            Try {
                finish_m,
                carry_m,
                ..made.clone()
            },
            change,
        ));
    }
    let flown_on = (rounded.finish_m - reference.finish_m).abs();
    let landed_alike = (double.carry_m - made.carry_m).abs() <= RESTART_LANDING_M
        && (rounded.carry_m - reference.carry_m).abs() <= PROVEN_REST_M;
    (landed_alike && flown_on <= PROVEN_REST_M).then(|| {
        let change = format!(
            "the stroke rests {apart:.3} m from the reference's; flown on by the core from the \
             reference's rounding at its first event it rests {flown_on:.4} m from it, and the \
             core's own flight restarted there rests {restart_m:.4} m from its stroke"
        );
        let proven = Try {
            finish_m: rounded.finish_m,
            carry_m: rounded.carry_m,
            ..made.clone()
        };
        (proven, change)
    })
}

/// Proves, with `prove`, each stroke both plans played alike, up to their first different
/// choice, that rests outside the bound, and puts the proven stroke in its place, and in the
/// plan's where the plan took it. Returns a departure for each stroke proven.
fn prove_strokes(
    id: &str,
    (plan, tries): (&mut ShotPlan, &mut [Try]),
    recorded: &[Try],
    prove: impl Fn(&Try, &Try) -> Option<(Try, String)>,
) -> Vec<FieldDeparture> {
    let mut departures = Vec::new();
    for (at, (made, reference)) in tries.iter_mut().zip(recorded).enumerate() {
        if !same_stroke(made, reference) {
            break;
        }
        if (made.finish_m - reference.finish_m).abs() <= PROVEN_REST_M {
            continue;
        }
        let Some((played, change)) = prove(made, reference) else {
            continue;
        };
        // A plan relabelled a pitch keeps the full swing's stroke, so the shot type is not compared.
        if plan.club == made.club
            && plan.address.same_as(&made.address)
            && plan.finish_m == made.finish_m
        {
            plan.finish_m = played.finish_m;
            plan.carry_m = played.carry_m;
            departures.push(FieldDeparture {
                id: id.into(),
                field: "finish_m".into(),
                change: format!("the plan took tries[{at}]"),
            });
        }
        *made = played;
        departures.push(FieldDeparture {
            id: id.into(),
            field: format!("tries[{at}]"),
            change,
        });
    }
    departures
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
    let (mut made_plan, mut tries) = plan::plan(&ask);
    let unproven = tries.clone();
    let id = read::text_at(case, "id")?;
    let mut departures = prove_strokes(
        id,
        (&mut made_plan, &mut tries),
        &recorded_tries,
        |made, reference| proven(&ask, course, made, reference),
    );
    if same_choices((&made_plan, &tries), (&recorded_plan, &recorded_tries)) {
        return Ok((
            expected,
            CaseOutcome::Compared {
                actual: made(&made_plan, &tries),
                departures,
            },
        ));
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
                .take_while(|(x, y)| same_stroke(x, y))
                .count();
            let moved = unproven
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
            departures.push(FieldDeparture {
                id: id.into(),
                field: "tries".into(),
                change: format!(
                    "the core's strokes rest up to {moved:.3} m from the reference's and the plan chose \
                     otherwise; made again from the reference's strokes it is the recorded plan"
                ),
            });
            Ok((
                expected,
                CaseOutcome::Compared {
                    actual: made(&replayed, &checked_tries),
                    departures,
                },
            ))
        }
        _ => Ok((
            expected,
            CaseOutcome::Compared {
                actual: made(&made_plan, &tries),
                departures,
            },
        )),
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

#[cfg(test)]
mod tests {
    use golf_sim_base::Surface;
    use golf_sim_conditions::{
        lies::{BallLie, Sit},
        world::World,
    };
    use golf_sim_physics::{
        facade::standard_air,
        plane::{ConstantAir, PlaneGround},
        samplers::GroundSample,
    };

    use super::*;

    fn sloped_fairway() -> World<'static> {
        let fairway = GroundSample {
            surface: Surface::Fairway,
            ..GroundSample::default()
        };
        let ground = PlaneGround::sloped(fairway, Vec3::new(1.0, 0.0, -1.0), 0.05);
        let lie = BallLie::on(Surface::Fairway, Sit::Normal, Vec3::ZERO);
        World::practice(ground, ConstantAir::new(standard_air()), lie, None, 0.0)
    }

    fn ask_along<'a, 'w>(world: &'a World<'w>, aim: Vec3) -> Ask<'a, 'w> {
        Ask {
            world,
            lie: BallLie::on(Surface::Fairway, Sit::Normal, Vec3::ZERO),
            aim,
            target: aim * 150.0,
            stocks: BTreeMap::new(),
            shots: BTreeMap::new(),
            choose_way_out: false,
        }
    }

    #[test]
    fn a_proof_holds_only_the_stroke_it_replays_and_only_to_the_recorded_rest() {
        let world = sloped_fairway();
        let aim = Vec3::new(0.0, 0.0, -1.0);
        let ask = ask_along(&world, aim);
        let (_, tries) = plan::plan(&ask);
        let made = &tries[0];
        let input = stroke_input(&ask, made);
        let (_, double) = split_flight(&ask, None, &input, Precision::Double).unwrap();
        let (_, rounded) = split_flight(&ask, None, &input, Precision::Reference).unwrap();
        assert!(
            (double.finish_m - made.finish_m).abs() < 0.005,
            "restarted at the apex, the core's flight rests near its own stroke"
        );
        let reference = Try {
            finish_m: made.finish_m + (rounded.finish_m - double.finish_m) + PROVEN_REST_M * 0.9,
            ..made.clone()
        };
        assert!(
            proven(&ask, None, made, &reference).is_some(),
            "a stroke whose rounded rest lies within the bound is proven"
        );
        let farther = Try {
            finish_m: reference.finish_m + PROVEN_REST_M * 0.2,
            ..reference.clone()
        };
        assert!(
            proven(&ask, None, made, &farther).is_none(),
            "a recorded rest past the bound is not proven"
        );
        let turned = ask_along(&world, aim.rotated(Vec3::new(0.0, 1.0, 0.0), 0.5));
        let (_, elsewhere) = plan::plan(&turned);
        assert!(same_stroke(&elsewhere[0], made));
        let recorded = Try {
            finish_m: elsewhere[0].finish_m,
            ..reference.clone()
        };
        assert!(
            proven(&ask, None, &elsewhere[0], &recorded).is_some(),
            "a stroke is proven along the line it was played on"
        );
        let misread = Try {
            aim: made.aim,
            ..elsewhere[0].clone()
        };
        assert!(
            proven(&ask, None, &misread, &recorded).is_none(),
            "a stroke replayed along another line is not proven"
        );
    }

    fn stroke(club: ClubId, kind: ShotKind, finish_m: Real) -> Try {
        Try {
            club,
            kind,
            address: Address::stock(club),
            finish_m,
            carry_m: finish_m - 10.0,
            playable_rest: false,
            aim: Vec3::new(1.0, 0.0, 0.0),
        }
    }

    #[test]
    fn strokes_are_proven_up_to_the_first_different_choice_and_the_plan_takes_its_own() {
        let full = |finish_m| stroke(ClubId::SandWedge, ShotKind::Full, finish_m);
        let mut tries = vec![
            full(60.0),
            full(50.0),
            stroke(ClubId::LobWedge, ShotKind::Full, 40.0),
            full(30.0),
        ];
        let recorded = vec![
            full(60.5),
            full(50.5),
            stroke(ClubId::GapWedge, ShotKind::Full, 41.0),
            full(31.0),
        ];
        // The plan relabels the second stroke a pitch, as a short sand wedge plan is.
        let mut plan = ShotPlan {
            kind: ShotKind::Pitch,
            club: ClubId::SandWedge,
            address: Address::stock(ClubId::SandWedge),
            target_m: 50.0,
            finish_m: 50.0,
            carry_m: 40.0,
            target: Vec3::ZERO,
            aim_off_rad: 0.0,
            escape: Escape::None,
        };
        let departures = prove_strokes(
            "case",
            (&mut plan, &mut tries),
            &recorded,
            |_, reference| Some((reference.clone(), "proven".into())),
        );
        let fields: Vec<&str> = departures.iter().map(|d| d.field.as_str()).collect();
        assert_eq!(
            fields,
            ["tries[0]", "finish_m", "tries[1]"],
            "the plan departs with its stroke, and nothing after a different choice does"
        );
        assert_eq!(
            [tries[0].finish_m, tries[1].finish_m, tries[3].finish_m],
            [60.5, 50.5, 30.0]
        );
        assert_eq!(
            [plan.finish_m, plan.carry_m],
            [50.5, 40.5],
            "the plan takes its own stroke's proof, not another of the same setup"
        );
    }
}
