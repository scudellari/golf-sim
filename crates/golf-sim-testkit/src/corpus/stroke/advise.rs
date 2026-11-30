//! The `stroke/advise` runner: of each recorded `stroke.advise` call it makes the caddie's plan
//! again from the recorded world, lie, aim, target, shot slots and chart, and compares the plan
//! and every stroke it read or played on the way, in order. It also makes again the read and
//! line of advice for the plan's recorded shot, and plays every yardage chart mark the call
//! added.

use golf_sim_base::{
    ClubId, Real, Surface, Vec3,
    num::rad_to_deg,
    variant::{Array, Dict, Variant},
};
use golf_sim_conditions::lies::Sit;
use golf_sim_course::course::Course;
use golf_sim_stroke::{
    address::{Address, Setting},
    caddie::{self, CaddieRead, Escape, PlanLine, STANCE_SHARE_PER_DEG, ShotKind, Term},
    chart::{self, Chart, Row},
    plan::{self as planner, Ask},
};

use crate::corpus::{
    FixtureRun, Result,
    projection::{Projected, compared, rows},
    read, world,
};

const KINDS: [ShotKind; 5] = [
    ShotKind::Full,
    ShotKind::Pitch,
    ShotKind::Chip,
    ShotKind::Bunker,
    ShotKind::Putt,
];

/// The plan's line as its recorded output gives it.
fn plan_line(output: &Dict, kind: ShotKind) -> read::Read<PlanLine> {
    let club = read::at(output, "club_id", |value| {
        let name = read::text(value)?;
        ClubId::from_name(name)
            .ok_or_else(|| read::FieldError::new("", format!("unknown club {name:?}")))
    })?;
    let to = world::surface(output, "escape_to")?;
    let escape = match read::at(output, "escape", read::index)? {
        0 => Escape::None,
        1 => Escape::HackOut { to },
        2 => Escape::NoWayOut {
            toward: to,
            in_penalty_area: read::boolean_at(output, "in_penalty_area")?,
        },
        code => {
            return Err(read::FieldError::new(
                "escape",
                format!("unknown escape {code}"),
            ));
        }
    };
    Ok(PlanLine { kind, club, escape })
}

/// The recorded output projected to what the runner compares, beside the same made again.
fn pair(
    case: &Dict,
    course: Option<&Course>,
    drift: bool,
) -> std::result::Result<(Variant, Variant), String> {
    let input = read::dict_at(case, "input")?;
    let output = read::dict_at(case, "output")?;
    let world = world::world(read::dict_at(input, "world")?, course)?;
    let lie =
        world::ball_lie(input.get("ball_lie")).map_err(|error| error.within("input.ball_lie"))?;
    // The reference flattens and normalises the aim before it reads.
    let aim = read::vec3_at(input, "aim")?;
    let aim = Vec3::new(aim.x, 0.0, aim.z).normalized();
    let target = read::vec3_at(input, "target")?;
    let kind = read::at(output, "kind", read::index)?;
    let kind = *KINDS
        .get(kind)
        .ok_or_else(|| format!("output.kind: unknown shot kind {kind}"))?;
    let chart_input = read::dict_at(input, "chart")?;
    let ask = Ask {
        world: &world,
        lie,
        aim,
        target,
        stocks: super::plan::stocks(chart_input)?,
        shots: super::plan::shots(input)?,
        choose_way_out: read::boolean_at(input, "choose_way_out")?,
    };
    // The plan carries the read of its own shot, so the read checks the planner's too.
    let (made_plan, made_tries, mut made) = planner::advise(&ask, &mut chart_before(chart_input)?);
    accept_stance_rounding(
        &mut made,
        read::field(output, "read")?,
        &lie,
        aim,
        course,
        drift,
    )
    .map_err(|error| format!("{}: {error}", read::text_at(case, "id").unwrap_or("?")))?;
    let line = caddie::advice(&made, &plan_line(output, kind)?, &lie);
    let (recorded_marks, played_marks) = added_marks(input, output)?;
    let (recorded_plan, recorded_tries) = super::plan::recorded(output)?;
    let projection = |advice: Variant, chart: Vec<Variant>, plan: Variant, read: Variant| {
        Variant::Dict(Dict::new(vec![
            ("advice".into(), advice),
            ("chart".into(), Variant::Array(Array::new(chart))),
            ("plan".into(), plan),
            ("read".into(), read),
        ]))
    };
    Ok((
        projection(
            read::field(output, "advice")?.clone(),
            recorded_marks,
            super::plan::made(&recorded_plan, &recorded_tries),
            keyed_parts(read::field(output, "read")?)?,
        ),
        projection(
            line.as_str().into(),
            played_marks,
            super::plan::made(&made_plan, &made_tries),
            keyed_parts(&snapshot(&made))?,
        ),
    ))
}

/// The reference reads the stance slope from two ground heights at the feet, at foot positions,
/// all rounded to single precision. Its stance part may differ from the core's by what that
/// rounding can move the slope, and is taken as recorded when it does, outside a drift report.
fn accept_stance_rounding(
    made: &mut CaddieRead,
    recorded: &Variant,
    lie: &golf_sim_conditions::lies::BallLie,
    aim: Vec3,
    course: Option<&Course>,
    drift: bool,
) -> std::result::Result<(), String> {
    let Some(course) = course else {
        return Ok(());
    };
    let recorded = read::dict_at(&keyed_parts_dict(recorded)?, "parts")?.clone();
    let Some(recorded) = recorded.get("stance").and_then(Variant::as_dict) else {
        return Ok(());
    };
    let recorded = read::real_at(recorded, "metres")?;
    let measured = made.measured_m;
    let Some(part) = made.parts.iter_mut().find(|part| part.term == Term::Stance) else {
        return Ok(());
    };
    let seven = ClubId::Iron7;
    let footprint =
        golf_sim_stroke::stroke::footprint(seven, &golf_sim_stroke::stroke::stock(seven));
    let metres_per_rad = STANCE_SHARE_PER_DEG * measured * rad_to_deg(1.0);
    let angle = part.metres / metres_per_rad;
    let bound = metres_per_rad
        * world::along_slope_rounding_bound(course, lie.spot, aim, &footprint, angle);
    let difference = (part.metres - recorded).abs();
    if difference > 1e-6_f64.max(1e-5 * recorded.abs()) && difference <= bound {
        println!("stance drift {difference:.3e} m within the height rounding bound {bound:.3e} m");
        if !drift {
            part.metres = recorded;
        }
    }
    Ok(())
}

const TERM_NAMES: [&str; 5] = ["climb", "wind", "lie", "stance", "air"];

fn keyed_parts_dict(read: &Variant) -> std::result::Result<Dict, String> {
    match keyed_parts(read)? {
        Variant::Dict(dict) => Ok(dict),
        _ => Err("read: expected a dictionary".into()),
    }
}

/// A read with its parts keyed by rule, so each rule's bounds can name it. A rule that adds two
/// parts, as the air does for cold and thin air, keys the second with a suffix.
fn keyed_parts(read: &Variant) -> std::result::Result<Variant, String> {
    let read = read::dict(read)?;
    let mut keyed: Vec<(Variant, Variant)> = Vec::new();
    for part in read::items_at(read, "parts")? {
        let part = read::dict(part)?;
        let term = read::at(part, "term", read::index)?;
        let name = *TERM_NAMES
            .get(term)
            .ok_or_else(|| format!("read.parts: unknown rule {term}"))?;
        let mut key = name.to_owned();
        while keyed.iter().any(|(old, _)| old.as_str() == Some(&key)) {
            key.push_str("_again");
        }
        let fields = part
            .entries()
            .iter()
            .filter(|(field, _)| field.as_str() != Some("term"))
            .cloned()
            .collect();
        keyed.push((key.as_str().into(), Variant::Dict(Dict::new(fields))));
    }
    let entries = read
        .entries()
        .iter()
        .map(|(field, value)| match field.as_str() {
            Some("parts") => (field.clone(), Variant::Dict(Dict::new(keyed.clone()))),
            _ => (field.clone(), value.clone()),
        })
        .collect();
    Ok(Variant::Dict(Dict::new(entries)))
}

/// The read in the reference's field order, which the comparison follows.
fn snapshot(read: &CaddieRead) -> Variant {
    let parts = read
        .parts
        .iter()
        .map(|part| {
            Variant::Dict(Dict::new(vec![
                ("term".into(), (part.term as i64).into()),
                ("metres".into(), part.metres.into()),
                ("reason".into(), part.reason.as_str().into()),
                ("then".into(), part.then.into()),
            ]))
        })
        .collect();
    Variant::Dict(Dict::new(vec![
        ("measured_m".into(), read.measured_m.into()),
        ("parts".into(), Variant::Array(Array::new(parts))),
        ("step_m".into(), read.step_m.into()),
        ("plays_like_m".into(), read.plays_like_m.into()),
        ("drift".into(), read.drift.into()),
        ("summary".into(), read.summary.as_str().into()),
    ]))
}

/// A chart row's key: "club|setup JSON|from|sit|onto|stimp|receiver".
fn chart_row(key: &str) -> std::result::Result<Row, String> {
    let fail = || format!("chart row {key:?}: malformed key");
    let parts: Vec<&str> = key.split('|').collect();
    let [club, setup, from, sit, onto, stimp, receiver] = parts[..] else {
        return Err(fail());
    };
    let setup: serde_json::Value = serde_json::from_str(setup).map_err(|_| fail())?;
    let mut address = Address::default();
    for setting in Setting::ALL {
        let value = setup
            .get(setting.key())
            .and_then(serde_json::Value::as_f64)
            .ok_or_else(fail)?;
        address = address.with_value(setting, value);
    }
    let code = |text: &str| text.parse::<usize>().map_err(|_| fail());
    let surface = |text: &str| Surface::ALL.get(code(text)?).copied().ok_or_else(fail);
    Ok(Row {
        club: ClubId::from_name(club).ok_or_else(fail)?,
        setup: address,
        from: surface(from)?,
        sit: *[Sit::Up, Sit::Normal, Sit::Down]
            .get(code(sit)?)
            .ok_or_else(fail)?,
        onto: surface(onto)?,
        stimp_m: stimp.parse().map_err(|_| fail())?,
        receiver_m: receiver.parse().map_err(|_| fail())?,
    })
}

/// The chart as the call found it: every mark of every row.
fn chart_before(chart: &Dict) -> std::result::Result<Chart, String> {
    let mut kept = Chart::default();
    for (key, marks) in read::dict_at(chart, "rows")?.entries() {
        let name = key.as_str().ok_or("chart row key: expected a string")?;
        let row = chart_row(name)?;
        for (mark, values) in read::dict(marks)?.entries() {
            let Variant::PackedFloat64Array(values) = values else {
                return Err(format!("chart row {name:?}: expected a finish and a carry"));
            };
            let [finish, carry] = values[..] else {
                return Err(format!("chart row {name:?}: expected a finish and a carry"));
            };
            kept.insert(&row, read::real(mark)?, (finish, carry));
        }
    }
    Ok(kept)
}

/// The chart marks the call added, as recorded and as played again, each a row, a mark, a finish
/// and a carry.
fn added_marks(
    input: &Dict,
    output: &Dict,
) -> std::result::Result<(Vec<Variant>, Vec<Variant>), String> {
    let rows_of = |chart: &Variant| -> std::result::Result<Dict, String> {
        Ok(read::dict_at(read::dict(chart)?, "rows")?.clone())
    };
    let before = rows_of(read::field(input, "chart")?)?;
    let after = rows_of(read::field(output, "chart_after")?)?;
    let entry = |row: &str, mark: Real, finish: Real, carry: Real| {
        Variant::Dict(Dict::new(vec![
            ("carry_m".into(), carry.into()),
            ("finish_m".into(), finish.into()),
            ("mark".into(), mark.into()),
            ("row".into(), row.into()),
        ]))
    };
    let mut recorded = Vec::new();
    let mut played = Vec::new();
    for (key, marks) in after.entries() {
        let name = key.as_str().ok_or("chart row key: expected a string")?;
        let row = chart_row(name)?;
        let known = before.get(name).and_then(Variant::as_dict);
        for (mark, values) in read::dict(marks)?.entries() {
            let at = read::real(mark)?;
            if known.is_some_and(|known| {
                known
                    .entries()
                    .iter()
                    .any(|(old, _)| read::real(old).ok() == Some(at))
            }) {
                continue;
            }
            let Variant::PackedFloat64Array(values) = values else {
                return Err(format!("chart row {name:?}: expected a finish and a carry"));
            };
            let [finish, carry] = values[..] else {
                return Err(format!("chart row {name:?}: expected a finish and a carry"));
            };
            recorded.push(entry(name, at, finish, carry));
            let (finish, carry) = chart::mark(&row, at);
            played.push(entry(name, at, finish, carry));
        }
    }
    Ok((recorded, played))
}

pub(in crate::corpus) fn project(
    fixture: &mut FixtureRun,
    header: &Dict,
    drift: bool,
) -> Result<Vec<Projected>> {
    Ok(rows(header)
        .map(|case| {
            if let Some(outcome) = fixture.unsupported_sampler(case) {
                return Ok((Variant::Nil, outcome));
            }
            let call = read::text_at(case, "call")?;
            if call != "stroke.advise" {
                return Err(format!("call: unknown call {call:?}").into());
            }
            let course = fixture.resolve_course(case)?;
            Ok(compared(pair(case, course.as_deref(), drift)?))
        })
        .collect())
}
