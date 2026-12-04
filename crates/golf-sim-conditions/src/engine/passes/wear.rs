//! Pass 14, the wear, in its v1a form: divots at one density for each landing zone, and no worn
//! patches. Divots lie where shots are played from, cut down by how often the course fills them,
//! as a mix of fresh, old and sand-filled. A tee's divots lie in bands where its markers stood:
//! today's, and those of the last days, whose sand-filled scars fade as the seed in them grows
//! in. The course is well kept, so it leaves no ball marks on the greens.
//!
//! The reference forms its points in single-precision vectors, so the points here are formed
//! step by step in single precision too.

use std::f64::consts::TAU;

use golf_sim_base::{
    Real, Surface, Vec2, Vec3, fm,
    num::{clampf, fposmod, roundi},
    seed::SeedStream,
    variant::single,
};
use golf_sim_course::course::Tee;

use crate::{
    analysis::value::{LandingZone, ZoneKind},
    engine::{context::Context, engine::Pass},
    layers::{Scope, Setup, TeeMarker},
    wear::{Divot, DivotState, Wear},
};

pub const ID: &str = "wear";
const ROUNDS_PER_DAY: Real = 140.0;
/// The share of shots played from a zone that leave a divot the next player notices.
const DIVOT_PER_SHOT: Real = 0.12;
/// Players tee up between the day's two markers, up to two club lengths behind them, most within
/// a stride of the line. A divot starts at the ball and runs forward.
const ACROSS_SD_M: Real = 1.0;
const BEHIND_SD_M: Real = 0.6;
const BEHIND_MOST_M: Real = 2.0;
const TEE_BEARING_SD_RAD: Real = 0.08;
/// The days a tee divot's sand fill still reads from the tee, and the share of fills that do.
const FILL_SHOWS_DAYS: i64 = 2;
const FILLS_THAT_SHOW: Real = 0.5;
/// The part of today already played, in days, and how many days a sand-filled divot still shows.
const TODAY_SO_FAR_DAYS: Real = 0.3;
const SAND_SHOWS_DAYS: Real = 10.0;
const SAND_SHARE: Real = 0.6;
/// A sand-filled divot is nearly level, and an old one has begun to close.
const SAND_DEPTH_SHARE: Real = 0.15;
const OLD_DEPTH_SHARE: Real = 0.6;
const DIVOT_BEARING_SD_RAD: Real = 0.2;
const PLACE_TRIES: usize = 6;
/// Above this mean a count is drawn from the normal curve.
const POISSON_EXACT_BELOW: Real = 30.0;
/// The gap between a tee's two markers, and how far inside the pad's ends and sides the point
/// between them stands.
const MARKER_GAP_M: Real = 4.6;
const MARKER_EDGE_M: (Real, Real) = (1.0, 1.5);

/// A size drawn from a range the reference keeps in a single-precision vector.
fn range(s: &mut SeedStream, (low, high): (Real, Real)) -> Real {
    s.next_range(single(low), single(high))
}

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Round,
        reads: vec!["setup".into(), "tees".into()],
        writes: vec!["wear".into()],
        run: Box::new(run),
        safe: Some(Box::new(|ctx| {
            ctx.write("wear", &Wear::new(Vec::new(), Vec::new()))
        })),
    }
}

/// Single-precision arithmetic as the reference's vectors do it: each product and sum rounded to
/// single precision, with no fused multiply-add.
fn mul(a: Real, b: Real) -> Real {
    single(a * b)
}

fn add(a: Real, b: Real) -> Real {
    single(a + b)
}

/// A plan direction normalized in single precision.
fn normalized(x: Real, z: Real) -> Vec2 {
    let (x, z) = (single(x), single(z));
    let length = single(fm::sqrt(add(mul(x, x), mul(z, z))));
    if length == 0.0 {
        Vec2::new(x, z)
    } else {
        Vec2::new(single(x / length), single(z / length))
    }
}

/// The zone's point `offset` standard deviations from its centre, as the reference's
/// single-precision `LandingZone.point` forms it from a single-precision offset.
fn zone_point(zone: &LandingZone, offset: Vec2) -> Vec2 {
    let a = single(single(offset.x) * zone.sd_along_m);
    let b = single(single(offset.y) * zone.sd_across_m);
    let (cx, cy) = (single(zone.centre.x), single(zone.centre.y));
    let (ax, ay) = (single(zone.along.x), single(zone.along.y));
    Vec2::new(
        add(add(cx, mul(ax, a)), mul(-ay, b)),
        add(add(cy, mul(ay, a)), mul(ax, b)),
    )
}

/// The ground's height as the reference's course reads it: its datum and offset in single
/// precision, summed in single precision.
pub(crate) fn height(ctx: &Context<'_, '_>, spot: Vec3) -> Real {
    let split = ctx.course.ground_split_at(Vec2::new(spot.x, spot.z));
    add(single(split.datum_m), single(split.offset_m))
}

fn unplaced() -> Vec3 {
    Vec3::new(Real::INFINITY, Real::INFINITY, Real::INFINITY)
}

pub fn run(ctx: &mut Context<'_, '_>) {
    let Some(setup) = ctx.read::<Setup>("setup") else {
        return;
    };
    let mut divots = Vec::new();
    let since_repair = setup.days_since_divot_repair as Real + TODAY_SO_FAR_DAYS;
    for zone in &ctx.analysis.landing_zones {
        if !matches!(zone.kind, ZoneKind::Drive | ZoneKind::Layup) {
            continue;
        }
        let per_day = ROUNDS_PER_DAY * zone.share * DIVOT_PER_SHOT;
        let s = &mut ctx.stream;
        let open = count(per_day * since_repair, s);
        let filled = count(per_day * SAND_SHOWS_DAYS * SAND_SHARE, s);
        for n in 0..open + filled {
            let spot = place(ctx, zone);
            let s = &mut ctx.stream;
            // One draw ages an open divot since the last fill, and grows in a filled one over the
            // days its sand shows.
            let age = s.next_float();
            let age_days = age * since_repair;
            let bearing_rad = fposmod(
                fm::atan2(zone.along.x, -zone.along.y) + s.next_gaussian() * DIVOT_BEARING_SD_RAD,
                TAU,
            );
            let length_m = range(s, (0.11, 0.19));
            let width_m = range(s, (0.08, 0.11));
            let mut depth_m = range(s, (0.006, 0.016));
            let mut state = DivotState::Fresh;
            let mut grown_in = 0.0;
            if n >= open {
                state = DivotState::SandFilled;
                depth_m *= SAND_DEPTH_SHARE;
                grown_in = age;
            } else if age_days >= 1.0 {
                state = DivotState::Old;
                depth_m *= OLD_DEPTH_SHARE;
            }
            if spot.is_finite() {
                divots.push(Divot {
                    hole: zone.hole,
                    position: spot,
                    bearing_rad,
                    length_m,
                    width_m,
                    depth_m,
                    state,
                    grown_in,
                    own: false,
                });
            }
        }
    }
    tee_bands(ctx, &mut divots);
    ctx.write("wear", &Wear::new(divots, Vec::new()));
}

/// The divots of each tee, in a band at each day's markers back to the oldest fill that still
/// shows. Today's are fresh and each earlier day's are sand-filled, grown in by the days since. A
/// stream of their own keeps the tee draws apart from the zones'.
fn tee_bands(ctx: &mut Context<'_, '_>, divots: &mut Vec<Divot>) {
    let mut s = ctx.steady_stream("tee_bands");
    let Some(markers) = ctx.read::<Vec<TeeMarker>>("tees") else {
        return;
    };
    for marker in &markers {
        let Some(zone) = first_zone(&ctx.analysis.landing_zones, marker) else {
            continue;
        };
        let Some(tee) = ctx
            .course
            .hole(marker.hole)
            .and_then(|hole| hole.tees.iter().find(|tee| tee.id == marker.tee_id))
        else {
            continue;
        };
        let per_shot = if zone.kind == ZoneKind::Tee {
            0.12
        } else {
            0.02
        };
        let per_day = ROUNDS_PER_DAY * zone.share * per_shot;
        let line = normalized(tee.aim.x, tee.aim.z);
        for day in 0..=FILL_SHOWS_DAYS {
            let mut at = Vec2::new(marker.position.x, marker.position.z);
            if day > 0 {
                let along = s.next_range(-1.0, 1.0);
                let across = s.next_range(-1.0, 1.0);
                let spot = marker_spot(tee, along, across);
                at = Vec2::new(spot.x, spot.z);
            }
            let share = if day == 0 {
                TODAY_SO_FAR_DAYS
            } else {
                FILLS_THAT_SHOW
            };
            for _ in 0..count(per_day * share, &mut s) {
                let mut divot = tee_divot(ctx, marker.hole, at, line, &mut s);
                if day > 0 {
                    divot.state = DivotState::SandFilled;
                    divot.depth_m *= SAND_DEPTH_SHARE;
                    divot.grown_in = (day - 1) as Real / FILL_SHOWS_DAYS as Real;
                }
                if divot.position.is_finite() {
                    divots.push(divot);
                }
            }
        }
    }
}

/// The zone of the first shot from the marker's tee: a teeing area where an iron is played, else
/// a drive.
fn first_zone<'a>(zones: &'a [LandingZone], marker: &TeeMarker) -> Option<&'a LandingZone> {
    zones.iter().find(|zone| {
        zone.hole == marker.hole
            && zone.tee_id == marker.tee_id
            && matches!(zone.kind, ZoneKind::Tee | ZoneKind::Drive)
    })
}

/// Where the day's markers may stand: `along` the aim and `across` it to the right, each from -1
/// to 1 of the room the pad leaves them, at the height of the tee's own point.
pub(crate) fn marker_spot(tee: &Tee, along: Real, across: Real) -> Vec3 {
    let line = normalized(tee.aim.x, tee.aim.z);
    let room = (
        add(mul(single(tee.pad_m.x), 0.5), -single(MARKER_EDGE_M.0)).max(0.0),
        add(mul(single(tee.pad_m.y), 0.5), -single(MARKER_EDGE_M.1)).max(0.0),
    );
    let (k1, k2) = (single(along * room.0), single(across * room.1));
    // The line crossed with up points to the right of the aim: (-z, x) in plan.
    let x = add(
        add(single(tee.position.x), mul(line.x, k1)),
        mul(-line.y, k2),
    );
    let z = add(
        add(single(tee.position.z), mul(line.y, k1)),
        mul(line.x, k2),
    );
    Vec3::new(x, single(tee.position.y), z)
}

/// One divot of the band at the markers' midpoint `at`, at an infinite position when it falls
/// off the tee. It makes the same number of draws either way.
fn tee_divot(ctx: &Context<'_, '_>, hole: i64, at: Vec2, line: Vec2, s: &mut SeedStream) -> Divot {
    let half_gap = MARKER_GAP_M * 0.5;
    let across = clampf(s.next_gaussian() * ACROSS_SD_M, -half_gap, half_gap);
    let behind = (s.next_gaussian().abs() * BEHIND_SD_M).min(BEHIND_MOST_M);
    let bearing_rad = fposmod(
        fm::atan2(line.x, -line.y) + s.next_gaussian() * TEE_BEARING_SD_RAD,
        TAU,
    );
    let length_m = range(s, (0.14, 0.24));
    let width_m = range(s, (0.045, 0.065));
    let depth_m = range(s, (0.004, 0.012));
    let cut = Vec2::new(single(fm::sin(bearing_rad)), single(-fm::cos(bearing_rad)));
    let (behind, across, length) = (single(behind), single(across), single(length_m));
    let p = Vec2::new(
        add(
            add(
                add(single(at.x), -mul(line.x, behind)),
                mul(-line.y, across),
            ),
            mul(mul(cut.x, length), 0.5),
        ),
        add(
            add(add(single(at.y), -mul(line.y, behind)), mul(line.x, across)),
            mul(mul(cut.y, length), 0.5),
        ),
    );
    let spot = Vec3::new(p.x, 0.0, p.y);
    let on_tee = ctx
        .course
        .material_at(spot)
        .is_some_and(|m| m.kind == Surface::Tee);
    Divot {
        hole,
        position: if on_tee {
            Vec3::new(p.x, height(ctx, spot), p.y)
        } else {
            unplaced()
        },
        bearing_rad,
        length_m,
        width_m,
        depth_m,
        state: DivotState::Fresh,
        grown_in: 0.0,
        own: false,
    }
}

/// A point of the zone's spread that lies on fairway or first cut, or an infinite one when the
/// tries found none. It makes the same number of draws either way.
fn place(ctx: &mut Context<'_, '_>, zone: &LandingZone) -> Vec3 {
    let mut found = unplaced();
    for _ in 0..PLACE_TRIES {
        let offset = Vec2::new(ctx.stream.next_gaussian(), ctx.stream.next_gaussian());
        let p = zone_point(zone, offset);
        let spot = Vec3::new(p.x, 0.0, p.y);
        let fairway = ctx
            .course
            .material_at(spot)
            .is_some_and(|m| matches!(m.kind, Surface::Fairway | Surface::FirstCut));
        if !found.is_finite() && fairway {
            found = Vec3::new(p.x, height(ctx, spot), p.y);
        }
    }
    found
}

/// A Poisson count with the given mean.
fn count(mean: Real, s: &mut SeedStream) -> i64 {
    if mean >= POISSON_EXACT_BELOW {
        return roundi(mean + fm::sqrt(mean) * s.next_gaussian()).max(0);
    }
    let limit = fm::exp(-mean);
    let mut product = s.next_float();
    let mut n = 0;
    while product > limit {
        product *= s.next_float();
        n += 1;
    }
    n
}
