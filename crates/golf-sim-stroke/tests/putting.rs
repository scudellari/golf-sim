use golf_sim_base::{ClubId, Real, Seed, Surface, Vec3, trace::NoProbe};
use golf_sim_conditions::{
    lies::{BallLie, Sit},
    world::World,
};
use golf_sim_physics::{
    plane::{ConstantAir, PlaneGround},
    samplers::GroundSample,
    values::units::FOOT,
};
use golf_sim_stroke::{
    address::{Address, Forgiveness, Setting},
    delivery::DeliveryInput,
    stroke::{self, StrokeInput},
    tuning as t,
};
use golf_sim_swing::spec::StrikeMode;

fn level_green(stimp_ft: Real) -> World<'static> {
    let sample = GroundSample {
        surface: Surface::Green,
        green_speed_m: stimp_ft * FOOT,
        ..GroundSample::default()
    };
    World::practice(
        PlaneGround::new(sample, Vec3::ZERO),
        ConstantAir::default(),
        BallLie::on(Surface::Green, Sit::Normal, Vec3::ZERO),
        None,
        0.0,
    )
}

fn putt(world: &World<'_>, length: Real) -> StrokeInput {
    let mut address = stroke::stock(ClubId::Putter);
    address.swing_length = length;
    let address = address.fit(ClubId::Putter);
    let aim = Vec3::new(0.0, 0.0, -1.0);
    let ball = stroke::place(Vec3::ZERO, world, Seed(7), &mut NoProbe);
    let lie = world.address_lie(ball, &stroke::footprint(ClubId::Putter, &address), aim);
    StrokeInput::new(
        DeliveryInput {
            club: ClubId::Putter,
            address,
            lie,
            attempt_seed: Seed(11),
        },
        aim,
    )
}

fn rolled_ft(world: &World<'_>, input: &StrokeInput) -> Real {
    let rest = stroke::nominal_shot(input, world).rest_position;
    Vec3::new(rest.x, 0.0, rest.z).length() / FOOT
}

#[test]
fn a_full_putter_stroke_rolls_about_100_feet_at_stimp_10() {
    let world = level_green(10.0);
    let rolled = rolled_ft(&world, &putt(&world, 1.0));
    assert!((95.0..105.0).contains(&rolled), "rolled {rolled:.1} ft");
    let half = rolled_ft(&world, &putt(&world, 0.5));
    assert!(
        (25.0..35.0).contains(&half),
        "half stroke rolled {half:.1} ft"
    );
}

#[test]
fn the_needle_reaches_any_mark_in_one_tempo() {
    let world = level_green(10.0);
    for length in [0.08, 0.3, 1.0] {
        let spec = stroke::swing_spec(&putt(&world, length), Default::default());
        let reach_s = spec.target_power / spec.meter_rate_per_s;
        assert!(
            (reach_s - t::PUTT_TEMPO_S).abs() < 1e-12,
            "{length}: {reach_s} s"
        );
        let cap_share = spec.power_cap / spec.target_power;
        assert!(
            (cap_share - t::PUTT_CAP_SHARE).abs() < 1e-12,
            "{length}: cap {cap_share}"
        );
    }
}

#[test]
fn the_putters_ring_on_a_level_green_is_its_own_at_any_length() {
    let world = level_green(10.0);
    for (forgiveness, half_s) in [
        (Forgiveness::Casual, 0.0064),
        (Forgiveness::Club, 0.0040),
        (Forgiveness::Championship, 0.0028),
    ] {
        for length in [0.08, 1.0] {
            let input = putt(&world, length);
            let spec = stroke::meter_spec(&input, forgiveness, StrikeMode::Reticle);
            for side in [spec.window_early_s, spec.window_late_s] {
                assert!(
                    (side - half_s).abs() < 1e-12,
                    "{forgiveness:?} at {length}: {side} s"
                );
            }
            assert_eq!(
                spec.pure_fault,
                golf_sim_swing::execution::DEFAULT_PURE_FAULT
            );
        }
    }
}

#[test]
fn a_full_swing_meter_keeps_the_stock_window_scaled_by_forgiveness() {
    let world = level_green(10.0);
    let mut input = putt(&world, 1.0);
    input.delivery.club = ClubId::Iron7;
    input.delivery.address = stroke::stock(ClubId::Iron7);
    for forgiveness in [
        Forgiveness::Casual,
        Forgiveness::Club,
        Forgiveness::Championship,
    ] {
        let assists = golf_sim_stroke::address::Assists {
            window_scale: forgiveness.window_scale(),
            strike_mode: StrikeMode::Reticle,
        };
        assert_eq!(
            stroke::meter_spec(&input, forgiveness, StrikeMode::Reticle),
            stroke::swing_spec(&input, assists)
        );
    }
}

#[test]
fn a_putts_length_steps_by_a_share() {
    for length in [0.1, 0.6] {
        let mut address = stroke::stock(ClubId::Putter);
        address.swing_length = length;
        let longer = address.adjust(ClubId::Putter, Setting::SwingLength, 2);
        let share = longer.swing_length / length;
        assert!(
            (share - t::PUTT_LENGTH_STEP_SHARE * t::PUTT_LENGTH_STEP_SHARE).abs() < 1e-12,
            "{share}"
        );
    }
    let iron = Address {
        swing_length: 0.6,
        ..stroke::stock(ClubId::Iron7)
    };
    let longer = iron.adjust(ClubId::Iron7, Setting::SwingLength, 1);
    assert!((longer.swing_length - 0.6 - Setting::SwingLength.step_size()).abs() < 1e-12);
}
