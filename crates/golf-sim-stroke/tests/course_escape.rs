//! Hack-outs from heavy grass on the public test course, against the reference planner's plans and
//! strokes for the same lies, for the branches a plane has no rules for: a lie in a penalty area,
//! and lines that end at another penalty area or out of bounds. The course has no heavy grass, so
//! each lie is heavy grass laid on its rough or its penalty area. Each stroke must make the same
//! choice, and rest within the stroke layer's 0.05 m and land within its 0.1 m. The target lies on
//! the aim, so two lines mirrored about it can leave the same way to it; the reference breaks that
//! tie by its single-precision rounding, so no spot here has one.

use std::path::Path;

use golf_sim_base::{ClubId, Real, Surface, Vec3};
use golf_sim_conditions::{
    grounds::CourseGround,
    lies::{BallLie, Sit},
    world::World,
};
use golf_sim_course::course::Course;
use golf_sim_physics::{facade::standard_air, plane::ConstantAir};
use golf_sim_stroke::{
    caddie::{Escape, ShotKind},
    plan::{self, Ask},
};

const REST_M: Real = 0.05;
const CARRY_M: Real = 0.1;

struct Spot {
    name: &'static str,
    hole: u32,
    /// The ball, on the course's ground.
    spot: [Real; 3],
    /// The hole's green centre, which is the target and the cup.
    green: [Real; 3],
    sit: Sit,
    kind: ShotKind,
    club: ClubId,
    swing_length: Real,
    finish_m: Real,
    planned_to: [Real; 3],
    escape: Escape,
    /// Each stroke played: club, shot type, swing length, face, and rest and landing along the aim.
    tries: &'static [(ClubId, ShotKind, Real, Real, Real, Real)],
}

/// The reference planner's plans toward the green with the caddie choosing the way out, on turf
/// of middling firmness and moisture with a 3 m green, in standard air.
#[rustfmt::skip]
const SPOTS: &[Spot] = &[
    Spot {
        name: "hole1_132_-14_normal",
        hole: 1,
        spot: [132.25767517089844, 22.035276412963867, -14.084732055664062],
        green: [414.0, 25.83562469482422, 74.0],
        sit: Sit::Normal,
        kind: ShotKind::Full,
        club: ClubId::SandWedge,
        swing_length: 1.0,
        finish_m: 68.1976089477539,
        planned_to: [414.0, 25.8356246948242, 74.0],
        escape: Escape::NoWayOut { toward: Surface::DeepRough, in_penalty_area: false },
        tries: &[
            (ClubId::SandWedge, ShotKind::Full, 1.0, 0.0, 68.1976089477539, 67.3761596679688),
            (ClubId::SandWedge, ShotKind::Full, 0.8, 0.0, 50.4557571411133, 49.374267578125),
            (ClubId::LobWedge, ShotKind::Full, 1.0, 0.0, 56.4871978759766, 55.6459274291992),
            (ClubId::LobWedge, ShotKind::Full, 0.8, 0.0, 42.0984764099121, 41.050106048584),
            (ClubId::SandWedge, ShotKind::Full, 1.0, 0.0, 68.1976089477539, 67.3761596679688),
            (ClubId::LobWedge, ShotKind::Full, 1.0, 0.0, 56.4871978759766, 55.6459274291992),
        ],
    },
    Spot {
        name: "hole2_479_96_normal",
        hole: 2,
        spot: [479.0, 26.734375, 96.0],
        green: [455.0, 25.60124969482422, 186.0],
        sit: Sit::Normal,
        kind: ShotKind::Full,
        club: ClubId::LobWedge,
        swing_length: 0.8,
        finish_m: 50.7297668457031,
        planned_to: [460.874084472656, 26.1465244293213, 134.992950439453],
        escape: Escape::HackOut { to: Surface::Fairway },
        tries: &[
            (ClubId::SandWedge, ShotKind::Full, 1.0, 0.0, 80.1421508789062, 69.351921081543),
            (ClubId::SandWedge, ShotKind::Full, 0.8, 0.0, 50.9590530395508, 49.6851005554199),
            (ClubId::LobWedge, ShotKind::Full, 1.0, 0.0, 60.9086608886719, 57.3546943664551),
            (ClubId::LobWedge, ShotKind::Full, 0.8, 0.0, 42.6889266967773, 41.4516143798828),
            (ClubId::SandWedge, ShotKind::Full, 1.0, 0.0, 78.7138061523438, 69.5193481445312),
            (ClubId::LobWedge, ShotKind::Full, 1.0, 0.0, 66.1550521850586, 57.4903450012207),
            (ClubId::LobWedge, ShotKind::Full, 0.8, 0.0, 50.7297668457031, 41.5422477722168),
        ],
    },
    Spot {
        name: "hole2_483_120_down",
        hole: 2,
        spot: [483.0, 25.646875381469727, 120.0],
        green: [455.0, 25.60124969482422, 186.0],
        sit: Sit::Down,
        kind: ShotKind::Full,
        club: ClubId::SandWedge,
        swing_length: 1.0,
        finish_m: 70.4200592041016,
        planned_to: [455.0, 25.6012496948242, 186.0],
        escape: Escape::NoWayOut { toward: Surface::DeepRough, in_penalty_area: true },
        tries: &[
            (ClubId::SandWedge, ShotKind::Full, 1.0, 0.0, 70.4200592041016, 60.7379150390625),
            (ClubId::SandWedge, ShotKind::Full, 0.8, 0.0, 48.5497741699219, 44.5605926513672),
            (ClubId::LobWedge, ShotKind::Full, 1.0, 0.0, 60.0917053222656, 49.3147125244141),
            (ClubId::LobWedge, ShotKind::Full, 0.8, 0.0, 37.8733711242676, 36.6353569030762),
            (ClubId::SandWedge, ShotKind::Full, 1.0, 0.0, 70.4200592041016, 60.7379150390625),
            (ClubId::LobWedge, ShotKind::Full, 1.0, 0.0, 60.0917053222656, 49.3147125244141),
        ],
    },
];

fn near(a: Real, b: Real, within: Real) -> bool {
    (a.is_nan() && b.is_nan()) || (a - b).abs() <= within
}

#[test]
fn hack_outs_on_the_test_course_make_the_reference_choices_through_its_strokes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/courses/test-course");
    let course = Course::open(&dir).unwrap();
    let mut failures = Vec::new();
    for s in SPOTS {
        let [x, y, z] = s.spot;
        let spot = Vec3::new(x, y, z);
        let [x, y, z] = s.green;
        let green = Vec3::new(x, y, z);
        let ground = CourseGround::new(&course, 0.5, 0.5, 3.0);
        let world = World::on_course(ground, ConstantAir::new(standard_air()), Some(green), 0.0);
        let to = green - spot;
        let ask = Ask {
            world: &world,
            lie: BallLie::on(Surface::DeepRough, s.sit, spot),
            aim: Vec3::new(to.x, 0.0, to.z).normalized(),
            target: green,
            stocks: Default::default(),
            shots: Default::default(),
            choose_way_out: true,
        };
        let (made, tries) = plan::plan(&ask);
        let mut fail =
            |what: String| failures.push(format!("{} (hole {}): {what}", s.name, s.hole));
        if tries.len() != s.tries.len() {
            fail(format!(
                "{} tries, the reference {}",
                tries.len(),
                s.tries.len()
            ));
        }
        for (at, (made, &(club, kind, length, face, finish, carry))) in
            tries.iter().zip(s.tries).enumerate()
        {
            if made.club != club
                || made.kind != kind
                || !near(made.address.swing_length, length, 1e-9)
                || !near(made.address.face_open_rad, face, 1e-9)
            {
                fail(format!(
                    "try {at} is {:?} {:?} at {}, the reference {club:?} {kind:?} at {length}",
                    made.club, made.kind, made.address.swing_length
                ));
                break;
            }
            if !near(made.finish_m, finish, REST_M) || !near(made.carry_m, carry, CARRY_M) {
                fail(format!(
                    "try {at} rests at {} and lands at {}, the reference {finish}, {carry}",
                    made.finish_m, made.carry_m
                ));
            }
        }
        let [x, y, z] = s.planned_to;
        let planned_to = Vec3::new(x, y, z);
        if made.kind != s.kind
            || made.club != s.club
            || !near(made.address.swing_length, s.swing_length, 1e-9)
            || made.escape != s.escape
            || !near(made.finish_m, s.finish_m, REST_M)
            || (made.target - planned_to).length().is_nan()
            || (made.target - planned_to).length() > REST_M
        {
            fail(format!(
                "plan {:?} {:?} at {} to {:?} ({:?}) resting at {}, the reference {:?} {:?} at {} to {planned_to:?} ({:?}) at {}",
                made.kind,
                made.club,
                made.address.swing_length,
                made.target,
                made.escape,
                made.finish_m,
                s.kind,
                s.club,
                s.swing_length,
                s.escape,
                s.finish_m
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
