//! The green surfaces: the slope over each green, and for each authored cup the fastest green
//! speed at which it still holds. The test putts roll through the physics here, once for a course
//! revision, so a round checks a pin by comparing two speeds.

use std::f64::consts::TAU;

use golf_sim_base::{
    Real, Surface, Vec2, Vec3, fm,
    trace::NoProbe,
    variant::{single, single_length, single_sin_cos},
};
use golf_sim_course::course::{Course, Hole};
use golf_sim_physics::{
    facade::{simulate_launch, standard_air, standard_ball},
    plane::ConstantAir,
    samplers::GroundSampler,
    values::{EndReason, Launch, LaunchReadout},
};

use super::{
    raster::Raster,
    value::{CupSurface, GreenSurface},
};
use crate::grounds::CourseGround;

const CELL_M: Real = 0.5;
const MARGIN_M: Real = 1.0;
/// The speed a stimpmeter releases the ball at. A reading is how far that ball rolls on the level,
/// so a ball that starts at speed v rolls about reading * (v / release)^2.
const STIMPMETER_RELEASE_MPS: Real = 1.83;
/// A test putt leaves the hole at the pace that dies this far beyond it on a level green.
const DYING_ROLL_M: Real = 0.45;
/// A cup holds when every test putt stops within this distance of it. On a 3% slope at a 3.96 m
/// (13 ft) reading the downhill putt stops 0.9 m away, which is the practitioners' limit.
const HOLD_RADIUS_M: Real = 0.9;
const BEARINGS: usize = 8;
/// A putt that slides by the hole on its way downhill passes this far to either side.
const MISS_BESIDE_M: Real = 0.3;
/// "A player above the hole should be able to stop the ball at the hole" (USGA Green Section,
/// Gilhuly 2013). A ball barely set rolling from these distances above the hole, on the fall line
/// and to either side of it, must not finish more than HOLD_RADIUS_M beyond the hole. The pace is
/// the one that rolls TAP_ROLL_M on a level green, so on gentle ground the ball stops at once.
const ABOVE_M: [Real; 2] = [1.0, 3.0];
#[expect(
    clippy::approx_constant,
    reason = "the reference's literal, a little short of a quarter turn"
)]
const ABOVE_TURNS_RAD: [Real; 3] = [0.0, -0.785_398_2, 0.785_398_2];
const TAP_ROLL_M: Real = 0.1;
/// The range of green speeds searched, and the halvings of it. A cup that holds at the fastest
/// speed gets that speed.
pub const SPEED_MIN_M: Real = 2.0;
pub const SPEED_MAX_M: Real = 4.6;
const SPEED_HALVINGS: usize = 5;
const GRADE_RING_M: [Real; 3] = [0.0, 0.5, 1.0];

/// The green surface of `hole`. `ground` is a sampler of `course`, made once and turned to each
/// tested speed.
pub fn surface(course: &Course, ground: &CourseGround<'_>, hole: &Hole) -> GreenSurface {
    let outline = &hole.green.outline;
    // The reference grows a single-precision Rect2 around the outline.
    let mut begin = outline.first().copied().unwrap_or_default();
    let mut size = Vec2::ZERO;
    for &p in outline {
        let end = Vec2::new(single(begin.x + size.x), single(begin.y + size.y));
        begin = Vec2::new(begin.x.min(p.x), begin.y.min(p.y));
        let end = Vec2::new(end.x.max(p.x), end.y.max(p.y));
        size = Vec2::new(single(end.x - begin.x), single(end.y - begin.y));
    }
    let origin = Vec2::new(single(begin.x - MARGIN_M), single(begin.y - MARGIN_M));
    let size = Vec2::new(
        single(size.x + 2.0 * MARGIN_M),
        single(size.y + 2.0 * MARGIN_M),
    );
    let nodes = [
        (size.x / CELL_M).ceil() as i32 + 1,
        (size.y / CELL_M).ceil() as i32 + 1,
    ];
    let mut slope = Raster {
        origin,
        cell_m: CELL_M,
        size: nodes,
        values: Vec::with_capacity((nodes[0] * nodes[1]) as usize),
    };
    for j in 0..nodes[1] {
        for i in 0..nodes[0] {
            let p = Vec2::new(
                single(origin.x + Real::from(i) * CELL_M),
                single(origin.y + Real::from(j) * CELL_M),
            );
            slope.values.push(grade(course, p));
        }
    }
    let cups = hole
        .pin_zones
        .iter()
        .flat_map(|zone| {
            zone.cups.iter().map(|cup| CupSurface {
                zone_id: zone.id.clone(),
                cup_id: cup.id.clone(),
                position: cup.position,
                grade: steepest_near(course, cup.position),
                holding_speed_m: holding_speed(ground, cup.position),
            })
        })
        .collect();
    GreenSurface {
        hole: hole.number,
        slope,
        cups,
    }
}

/// The steepest slope at a point and on rings 0.5 m and 1 m around it.
pub fn steepest_near(course: &Course, position: Vec3) -> Real {
    let centre = Vec2::new(position.x, position.z);
    let mut steepest: Real = 0.0;
    for radius in GRADE_RING_M {
        for b in 0..BEARINGS {
            let (sine, cosine) = single_sin_cos(TAU * b as Real / BEARINGS as Real);
            let p = Vec2::new(
                single(centre.x + single(cosine * radius)),
                single(centre.y + single(sine * radius)),
            );
            steepest = steepest.max(grade(course, p));
            if radius == 0.0 {
                break;
            }
        }
    }
    steepest
}

/// The fastest speed in the searched range at which a cup at `position` holds, or 0 for none.
pub fn holding_speed(ground: &CourseGround<'_>, position: Vec3) -> Real {
    if holds(ground, position, SPEED_MAX_M) {
        return SPEED_MAX_M;
    }
    if !holds(ground, position, SPEED_MIN_M) {
        return 0.0;
    }
    let (mut slow, mut fast) = (SPEED_MIN_M, SPEED_MAX_M);
    for _ in 0..SPEED_HALVINGS {
        let middle = 0.5 * (slow + fast);
        if holds(ground, position, middle) {
            slow = middle;
        } else {
            fast = middle;
        }
    }
    slow
}

/// True when a hole cut at `position` holds on a green of speed `green_speed_m`. `ground` is a
/// sampler of the course; its turf is set here.
pub fn holds(ground: &CourseGround<'_>, position: Vec3, green_speed_m: Real) -> bool {
    let course = ground.course();
    let fall = course.ground_at(Vec2::new(position.x, position.z));
    let spot = Vec3::new(position.x, single(course.height_at(position)), position.z);
    let downhill_rad = fm::atan2(-single(fall.z), -single(fall.y));
    putts_stop(
        &ground.with_turf(0.5, 0.3, green_speed_m),
        spot,
        downhill_rad,
        green_speed_m,
    )
}

/// True when a hole at `spot` holds on `ground`, a green that reports `green_speed_m`. Every test
/// putt must come to rest on the green, near the hole:
/// - a putt that dies at the hole, leaving it on each of 8 bearings. The first is `downhill_rad`,
///   the one most likely to run away.
/// - the same putt sliding by on either side of the hole.
/// - a ball barely set rolling from above the hole, which shows a slope on the way in that a ball
///   cannot stop on.
pub fn putts_stop(
    ground: &dyn GroundSampler,
    spot: Vec3,
    downhill_rad: Real,
    green_speed_m: Real,
) -> bool {
    let dying = STIMPMETER_RELEASE_MPS * fm::sqrt(DYING_ROLL_M / green_speed_m);
    let tap = STIMPMETER_RELEASE_MPS * fm::sqrt(TAP_ROLL_M / green_speed_m);
    // The reference forms the putts' points and directions in single-precision vectors.
    let down = Vec3::new(
        single(fm::cos(downhill_rad)),
        0.0,
        single(fm::sin(downhill_rad)),
    );
    for b in 0..BEARINGS {
        let direction = turned(down, -TAU * b as Real / BEARINGS as Real);
        if runs_away(ground, spot, direction, dying, HOLD_RADIUS_M) {
            return false;
        }
    }
    for side in [-1.0, 1.0] {
        let offset = single(side * MISS_BESIDE_M);
        let beside = on(
            ground,
            Vec3::new(
                single(spot.x + single(-down.z * offset)),
                spot.y,
                single(spot.z + single(down.x * offset)),
            ),
        );
        if runs_away(ground, beside, down, dying, HOLD_RADIUS_M) {
            return false;
        }
    }
    for distance in ABOVE_M {
        for turn in ABOVE_TURNS_RAD {
            let uphill = turned(down * -1.0, turn);
            let above = on(
                ground,
                Vec3::new(
                    single(spot.x + single(uphill.x * distance)),
                    spot.y,
                    single(spot.z + single(uphill.z * distance)),
                ),
            );
            // No putt is played from off the green.
            if ground.sample_ground(above.x, above.z).surface == Surface::Green
                && runs_away(ground, above, uphill * -1.0, tap, distance + HOLD_RADIUS_M)
            {
                return false;
            }
        }
    }
    true
}

/// True when a ball rolled from `from` along `direction` at `pace` does not come to rest on the
/// green within `reach_m` of where it started.
fn runs_away(
    ground: &dyn GroundSampler,
    from: Vec3,
    direction: Vec3,
    pace: Real,
    reach_m: Real,
) -> bool {
    let ball = standard_ball();
    let putt = Launch::from_readout(
        &ball,
        from,
        direction,
        LaunchReadout {
            ball_speed_mps: pace,
            launch_angle_rad: 0.0,
            launch_direction_rad: 0.0,
            spin_rate_rad_s: -pace / ball.radius_m,
            spin_axis_rad: 0.0,
        },
    );
    let air = ConstantAir::new(standard_air());
    let roll = simulate_launch(&putt, &ball, 0.0, &air, ground, None, false, &mut NoProbe);
    roll.end_reason != EndReason::Rest
        || roll.rest_surface != Surface::Green
        || single_length(
            single(single(roll.rest_position.x) - from.x),
            single(single(roll.rest_position.z) - from.z),
        ) > reach_m
}

/// `v` turned about the vertical by `angle`, as `Vector3.rotated(Vector3.UP, angle)` turns it: a
/// single-precision basis of the angle's single-precision sine and cosine.
fn turned(v: Vec3, angle: Real) -> Vec3 {
    let (sine, cosine) = single_sin_cos(angle);
    Vec3::new(
        single(single(cosine * v.x) + single(sine * v.z)),
        v.y,
        single(single(-sine * v.x) + single(cosine * v.z)),
    )
}

/// `p` on the ground.
fn on(ground: &dyn GroundSampler, p: Vec3) -> Vec3 {
    Vec3::new(p.x, single(ground.sample_ground(p.x, p.z).height_m), p.z)
}

/// The steepness of the ground at `p` as rise over run, from the single-precision slopes the
/// reference's course gives.
fn grade(course: &Course, p: Vec2) -> Real {
    let s = course.ground_at(p);
    single_length(single(s.y), single(s.z))
}
