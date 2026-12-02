use golf_sim_base::{ClubId, Real, Seed, Surface, Vec3, trace::NoProbe};
use golf_sim_conditions::{
    lies::{BallLie, Sit},
    world::World,
};
use golf_sim_physics::{
    plane::{ConstantAir, PlaneGround},
    samplers::GroundSample,
};
use golf_sim_stroke::{
    address::Forgiveness,
    delivery::DeliveryInput,
    stroke::{self, StrokeInput},
};
use golf_sim_swing::spec::StrikeMode;

fn level(surface: Surface) -> World<'static> {
    let sample = GroundSample {
        surface,
        ..GroundSample::default()
    };
    World::practice(
        PlaneGround::new(sample, Vec3::ZERO),
        ConstantAir::default(),
        BallLie::on(surface, Sit::Normal, Vec3::ZERO),
        None,
        0.0,
    )
}

fn input(world: &World<'_>, club: ClubId, swing_length: Real) -> StrokeInput {
    let mut address = stroke::stock(club);
    address.swing_length = swing_length;
    let aim = Vec3::new(0.0, 0.0, -1.0);
    let ball = stroke::place(Vec3::ZERO, world, Seed(7), &mut NoProbe);
    let lie = world.address_lie(ball, &stroke::footprint(club, &address), aim);
    StrokeInput::new(
        DeliveryInput {
            club,
            address,
            lie,
            attempt_seed: Seed(11),
        },
        aim,
    )
}

/// Each side of the full-swing meter's window and its pure zone, as the reference's `meter_spec`
/// gives them on level ground at Casual, Club and Championship.
#[test]
fn a_full_swing_meter_matches_the_references_window_and_pure_zone() {
    let cases: [(ClubId, Surface, Real, [Real; 3]); 3] = [
        (
            ClubId::Iron7,
            Surface::Fairway,
            1.0,
            [0.0116, 0.0066, 0.00372],
        ),
        (
            ClubId::Driver,
            Surface::Tee,
            1.0,
            [
                0.01074074074074074,
                0.006111111111111111,
                0.003444444444444444,
            ],
        ),
        (
            ClubId::SandWedge,
            Surface::Rough,
            0.5,
            [
                0.01378490790255496,
                0.00784313725490196,
                0.00442067736185383,
            ],
        ),
    ];
    let levels = [
        Forgiveness::Casual,
        Forgiveness::Club,
        Forgiveness::Championship,
    ];
    for (club, surface, length, halves) in cases {
        let world = level(surface);
        let input = input(&world, club, length);
        for (forgiveness, half_s) in levels.into_iter().zip(halves) {
            let spec = stroke::meter_spec(&input, forgiveness, StrikeMode::Reticle);
            for side in [spec.window_early_s, spec.window_late_s] {
                assert!(
                    (side - half_s).abs() < 1e-15,
                    "{club:?} on {surface:?} at {forgiveness:?}: {side} s against {half_s} s"
                );
            }
            assert_eq!(spec.pure_fault, 0.10, "{club:?} at {forgiveness:?}");
        }
    }
}
