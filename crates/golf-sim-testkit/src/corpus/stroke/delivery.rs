use golf_sim_base::{
    ClubId, Seed, Surface,
    digest::object,
    trace::NoProbe,
    variant::{Dict, Variant},
};
use golf_sim_conditions::lies::{AddressLie, BallLie, DivotLie, Sit};
use golf_sim_stroke::{
    address::{Address, Setting},
    delivery::{self, BuiltDelivery, DeliveryInput},
};
use golf_sim_swing::execution::Execution;

use crate::corpus::{
    read::{self, FieldError, Read},
    rules::choice,
    swing,
};

fn surface(record: &Dict, name: &str) -> Read<Surface> {
    read::at(record, name, |code| choice(Surface::ALL, code))
}

fn ball_lie(ball: &Dict) -> Read<BallLie> {
    let number = |name| read::real_at(ball, name);
    Ok(BallLie {
        spot: read::vec3_at(ball, "spot")?,
        surface: surface(ball, "surface")?,
        sit: read::at(ball, "sit", |code| {
            choice(&[Sit::Up, Sit::Normal, Sit::Down], code)
        })?,
        ball_height_m: number("ball_height_m")?,
        grass_height_m: number("grass_height_m")?,
        grass_density: number("grass_density")?,
        sand_firmness: number("sand_firmness")?,
        divot: read::at(ball, "divot", |code| {
            choice(
                &[
                    DivotLie::None,
                    DivotLie::Fresh,
                    DivotLie::Old,
                    DivotLie::SandFilled,
                ],
                code,
            )
        })?,
    })
}

/// An address as the core reads it, once its swing length is known to be a share of the meter,
/// which keeps the swing it sets inside the swing clock.
pub(in crate::corpus) fn address(dict: &Dict) -> Read<Address> {
    let key = Setting::SwingLength.key();
    if dict.get(key).is_some() {
        read::real_within_at(dict, key, 0.0, swing::MAX_POWER)?;
    }
    Ok(Address::from_dict(dict))
}

fn address_lie(lie: &Dict) -> Read<AddressLie> {
    let number = |name| read::real_at(lie, name);
    Ok(AddressLie {
        ball: read::at(lie, "ball", |ball| ball_lie(read::dict(ball)?))?,
        slope_along_rad: number("slope_along_rad")?,
        slope_across_rad: number("slope_across_rad")?,
        ball_slope_along_rad: number("ball_slope_along_rad")?,
        lead_foot_surface: surface(lie, "lead_foot_surface")?,
        trail_foot_surface: surface(lie, "trail_foot_surface")?,
        club_entry_surface: surface(lie, "club_entry_surface")?,
    })
}

pub(super) fn delivery_input(input: &Dict) -> Read<DeliveryInput> {
    Ok(DeliveryInput {
        club: read::at(input, "club_id", |name| {
            let name = read::text(name)?;
            ClubId::from_name(name)
                .ok_or_else(|| FieldError::new("", format!("unknown club {name:?}")))
        })?,
        address: read::at(input, "address", |value| address(read::dict(value)?))?,
        lie: read::at(input, "lie", |lie| address_lie(read::dict(lie)?))?,
        attempt_seed: Seed(read::integer_at(input, "attempt_seed")?),
    })
}

fn execution(execution: &Dict) -> Read<Execution> {
    let number = |name| read::real_at(execution, name);
    let strike = read::vec2_at(execution, "strike_m")?;
    Ok(Execution {
        power: number("power")?,
        timing_fault: number("timing_fault")?,
        pure_fault: swing::pure_fault(execution)?,
        timed_out: read::boolean_at(execution, "timed_out")?,
        strike_m: read::boolean_at(execution, "has_strike")?.then_some(strike),
        timing_error_s: 0.0,
        impact_usec: 0,
        backswing_s: 0.0,
        ring_s: 0.0,
    })
}

fn arguments(args: &Dict) -> Read<(DeliveryInput, Execution, bool)> {
    Ok((
        read::at(args, "input", |input| delivery_input(read::dict(input)?))?,
        read::at(args, "execution", |value| execution(read::dict(value)?))?,
        read::boolean_at(args, "with_noise")?,
    ))
}

pub fn read_case(case: &Dict) -> Result<(DeliveryInput, Execution, bool), String> {
    crate::corpus::case_fields::validate(crate::corpus::Runner::StrokeDelivery, case)?;
    Ok(read::at(case, "input", |args| {
        arguments(read::dict(args)?)
    })?)
}

macro_rules! record {
    ($($key:ident: $value:expr),+ $(,)?) => {
        object([$( (stringify!($key), ($value).into()) ),+])
    };
}

pub(super) fn output(built: &BuiltDelivery) -> Variant {
    let BuiltDelivery {
        club,
        delivery,
        lie,
        fault,
        // The meter's recorded deliveries leave the would-be shank out.
        would_shank: _,
    } = built;
    record! {
        club: record! {
            id: club.id.as_str(),
            category: club.category as i64,
            loft_rad: club.loft_rad,
            length_m: club.length_m,
            head_mass_kg: club.head_mass_kg,
            cor: club.cor,
            cor_speed_slope_delta: club.cor_speed_slope_delta,
            cor_falloff_toe: club.cor_falloff_toe,
            cor_falloff_up: club.cor_falloff_up,
            cg_depth_m: club.cg_depth_m,
            cg_up_m: club.cg_up_m,
            cg_toe_m: club.cg_toe_m,
            moi_vertical: club.moi_vertical,
            moi_heel_toe: club.moi_heel_toe,
            moi_forward: club.moi_forward,
            bulge_radius_m: club.bulge_radius_m,
            roll_radius_m: club.roll_radius_m,
            face_center_height_m: club.face_center_height_m,
            face_height_m: club.face_height_m,
            face_half_width_m: club.face_half_width_m,
            face_friction: club.face_friction,
            tangential_restitution_up: club.tangential_restitution_up,
            tangential_restitution_toe: club.tangential_restitution_toe,
            tangential_restitution_speed_slope: club.tangential_restitution_speed_slope,
            arc_radius_m: club.arc_radius_m,
            sole_width_m: club.sole_width_m,
            sole_bounce_rad: club.sole_bounce_rad,
        },
        delivery: record! {
            club_speed_mps: delivery.club_speed_mps,
            path_rad: delivery.path_rad,
            attack_rad: delivery.attack_rad,
            face_rad: delivery.face_rad,
            dynamic_loft_rad: delivery.dynamic_loft_rad,
            dynamic_lie_rad: delivery.dynamic_lie_rad,
            strike_toe_m: delivery.strike_toe_m,
            sole_height_m: delivery.sole_height_m,
        },
        lie: record! {
            surface: lie.surface as i64,
            ball_height_m: lie.ball_height_m,
            grass_height_m: lie.grass_height_m,
            grass_density: lie.grass_density,
            sand_firmness: lie.sand_firmness,
        },
        fault: *fault,
    }
}

pub(in crate::corpus) fn run(case: &Dict) -> Result<Variant, String> {
    let (input, execution, noise) = read_case(case)?;
    Ok(output(&delivery::build(
        &input,
        execution,
        noise,
        &mut NoProbe,
    )))
}
