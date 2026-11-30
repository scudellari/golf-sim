use golf_sim::{
    action::{Action, StrokeChoice},
    hole::{Hole, prompt::ActionRefusal},
    setup::Mode,
};
use golf_sim_base::{ClubId, PromptKind, Real, Refusal, Vec3, digest::object};
use golf_sim_course::course::{Course, Tee};

use super::{AddressCase, Pair, id};
use crate::corpus::rules::point_value;

const HOLE_POSITION_STEPS: Real = 8.0 * f32::EPSILON as Real;
const STROKE_POSITION_M: Real = 0.05;
const STROKE_CARRY_M: Real = 0.1;

fn same_option(offered: &Action, played: &Action) -> bool {
    match (offered, played) {
        (Action::Stroke(_), Action::Stroke(_)) | (Action::Drop(_), Action::Drop(_)) => true,
        (Action::Relief { option: left, .. }, Action::Relief { option: right, .. }) => {
            left == right
        }
        _ => offered == played,
    }
}

fn check_address(
    hole: &Hole,
    case: &AddressCase<'_>,
    reference_spot: Vec3,
    cup: Vec3,
    tee: &Tee,
    drift: bool,
) -> super::Result<Pair> {
    let id = id(case.case);
    let result = hole
        .advice()
        .ok_or("the core offered no advice at address")?;
    let name = case
        .output
        .read("club_id", "club id", |value| value.as_str())?;
    let club =
        ClubId::from_name(name).ok_or_else(|| format!("output.club_id: unknown club {name:?}"))?;
    let reference_aim = case.output.point("first_aim")?;
    let (reference_aim, actual_aim) = first_aim(
        hole,
        reference_spot,
        reference_aim,
        result.first_aim,
        cup,
        tee,
        id,
    )?;
    if !drift {
        check_position(actual_aim, reference_aim)?;
    }
    let snapshot = |club: ClubId, aim| {
        object([
            ("club_id", club.name().into()),
            ("first_aim", point_value(aim)),
        ])
    };
    let choice = |club| StrokeChoice::stock(club, cup).with_aim_direction(result.first_aim);
    if case.mode == Mode::Tour {
        if hole.preview(&choice(result.club)).err() != Some(ActionRefusal::PreviewUnavailable) {
            return Err(format!("{id}: unexpected Tour preview").into());
        }
        return Ok((
            snapshot(club, reference_aim),
            snapshot(result.club, actual_aim),
        ));
    }
    let preview = hole.preview(&choice(result.club))?;
    if !preview.carry_m.is_finite() && !preview.roll_m.is_finite() {
        return Err(format!("{id}: preview must report finite carry or roll").into());
    }

    let needed = 0.95 * flat(cup - hole.ball_lie().ok_or("missing address ball")?.spot).length();
    let clubs = ClubId::ALL
        .get(ClubId::Wood3 as usize..=ClubId::LobWedge as usize)
        .ok_or("club bag has no woods through wedges")?;
    let carry = |club| {
        hole.preview(&choice(club))
            .map(|preview| preview.carry_to_target_m)
    };
    let mut neighbouring_club = false;
    if !hole.prompt().from_last_spot() && needed >= 0.95 * 35.0 && clubs.contains(&result.club) {
        for (index, &threshold_club) in clubs.iter().enumerate() {
            let threshold_carry = carry(threshold_club)?;
            if (threshold_carry - needed).abs() <= STROKE_CARRY_M {
                let neighbour_index = if index == 0 { 1 } else { index - 1 };
                let &neighbour = clubs
                    .get(neighbour_index)
                    .ok_or("missing neighbouring club")?;
                let neighbour_carry = carry(neighbour)?;
                println!(
                    "{id}: wanted {needed:.6} m, {} {threshold_carry:.6} m, {} {neighbour_carry:.6} m",
                    threshold_club.name(),
                    neighbour.name()
                );
                let pair = [threshold_club, neighbour];
                neighbouring_club |= index > 0
                    && neighbour_carry >= needed - STROKE_CARRY_M
                    && pair.contains(&club)
                    && pair.contains(&result.club);
            }
        }
    }
    let actual_club = if neighbouring_club && !drift {
        club
    } else {
        result.club
    };
    Ok((
        snapshot(club, reference_aim),
        snapshot(actual_club, actual_aim),
    ))
}

fn first_aim(
    hole: &Hole,
    reference_spot: Vec3,
    reference: Vec3,
    actual: Vec3,
    cup: Vec3,
    tee: &Tee,
    id: &str,
) -> super::Result<(Vec3, Vec3)> {
    let ball = hole.ball_lie().ok_or("missing address ball")?;
    if (actual.length() - 1.0).abs() > HOLE_POSITION_STEPS || actual.y != 0.0 {
        return Err(format!("{id}: aim must be a horizontal unit vector").into());
    }
    if ball.is_teed() && (ball.spot - tee.position).length() < 5.0 {
        return Ok((reference, actual));
    }

    // Replay can move the origin by the stroke tolerance. Compare where each
    // bearing points at the target's range, from its own ball position.
    let mut target = cup;
    if flat(cup - reference_spot).length() > 230.0 {
        let direction_error =
            |point| (flat(point - reference_spot).normalized() - reference).length_squared();
        if let Some(&point) = tee
            .play_line
            .iter()
            .min_by(|&&left, &&right| direction_error(left).total_cmp(&direction_error(right)))
        {
            target = point;
        }
    }
    let aim_point = |spot, direction| flat(spot) + direction * flat(target - spot).length();
    Ok((
        aim_point(reference_spot, reference),
        aim_point(ball.spot, actual),
    ))
}

fn check_position(actual: Vec3, reference: Vec3) -> super::Result<()> {
    let magnitude = |vector: Vec3| vector.x.abs().max(vector.y.abs()).max(vector.z.abs());
    let tolerance = HOLE_POSITION_STEPS * magnitude(actual).max(magnitude(reference)).max(1.0);
    if magnitude(actual - reference) > tolerance {
        return Err(format!(
            "output.first_aim: core {actual:?}, reference {reference:?}, tolerance {tolerance:.9}"
        )
        .into());
    }
    Ok(())
}

fn flat(point: Vec3) -> Vec3 {
    Vec3::new(point.x, 0.0, point.z)
}

pub(super) fn run(
    hole: &Hole,
    course: &Course,
    case: &AddressCase<'_>,
    drift: bool,
) -> super::Result<Pair> {
    let setup = &hole.record().setup;
    let cup = setup.cup(course).ok_or("missing cup")?.position;
    let tee = setup.tee(course).ok_or("missing tee")?;
    let bytes = hole.record().to_bytes()?;
    let reference_spot = case.input.point("ball_position")?;
    let delta = hole.ball_lie().ok_or("missing address ball")?.spot - reference_spot;
    if !drift && delta.length() > STROKE_POSITION_M {
        return Err(format!("input.ball_position differs by {delta:?}").into());
    }
    let pair = check_address(hole, case, reference_spot, cup, tee, drift)?;
    if hole.record().to_bytes()? != bytes {
        return Err(format!("{}: advice changed the record", id(case.case)).into());
    }
    Ok(pair)
}

pub(super) fn check_actions(
    hole: &mut Hole,
    action: Option<&Action>,
    at: &str,
) -> super::Result<()> {
    let actions = hole.legal();
    let bytes = hole.record().to_bytes()?;
    if hole.prompt() != hole.rules().prompt()
        || (hole.prompt().kind == PromptKind::Done) != actions.is_empty()
    {
        return Err(format!("{at}: inconsistent prompt and legal actions").into());
    }
    for action in &actions {
        // A seeded record does not resume exactly, so each trial plays on a copy.
        let mut trial = hole.clone();
        trial
            .act(action.clone())
            .map_err(|error| format!("{at}: offered {action:?}: {error}"))?;
    }
    let outside = if hole.prompt().kind == PromptKind::MaybeLost {
        Action::Place(Vec3::ZERO)
    } else {
        Action::GoForward
    };
    if actions.contains(&outside)
        || hole.act(outside).err()
            != Some(ActionRefusal::Rules(Refusal::NotNow {
                prompt: hole.prompt().kind,
            }))
        || hole.record().to_bytes()? != bytes
    {
        return Err(format!("{at}: unavailable action changed play").into());
    }
    if hole.prompt().kind != PromptKind::Play && hole.advice().is_some() {
        return Err(format!("{at}: advice available outside play").into());
    }
    if let Some(action) = action
        && !actions.iter().any(|offered| same_option(offered, action))
    {
        return Err(format!("{at}: recorded action {action:?} missing from {actions:?}").into());
    }
    Ok(())
}
