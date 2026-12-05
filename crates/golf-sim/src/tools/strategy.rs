//! `golf strategy`: plays the same sensible player over many generated rounds of one hole and
//! counts how often the day's conditions change the club, the line or the flight it picks.
//!
//! The player plays nominal swings only, and chooses as a careful golfer does: the tee shot by the
//! club and line that leave the least work after allowing for a miss on either side, and the
//! approach by the club and flight that leave the least work on today's ground and in today's
//! wind. The work a shot leaves is its distance from the pin, plus what its lie costs, plus a
//! penalty stroke's worth when the ball is out of play. A tee shot out of play gets no approach.

use golf_sim_base::{ClubId, Real, Seed, Surface, Vec2, Vec3, trace::NoProbe};
use golf_sim_conditions::{
    analysis::value::CourseAnalysis, generate, grounds::CourseGround, moment::RoundDay,
    request::RoundRequest, world::World,
};
use golf_sim_course::course::Course;
use golf_sim_physics::{
    facade,
    tunables::standard_ball,
    values::{EndReason, ShotRequest, ShotResult},
};
use golf_sim_stroke::{
    address::{Address, Intent},
    delivery::{self, DeliveryInput},
    stroke::{self, StrokeInput},
    tuning,
};

use crate::setup::HoleSetup;

const TEE_CLUBS: [ClubId; 3] = [ClubId::Driver, ClubId::Wood3, ClubId::Hybrid];
/// The lines a tee shot may take, in degrees right of the tee's own line, in order of preference.
const LINES_DEG: [Real; 3] = [0.0, -4.0, 4.0];
/// A miss is this far off the line on either side, and it happens a quarter of the time each way.
const MISS_DEG: Real = 4.0;
const MISS_SHARE: Real = 0.25;
/// What a ball out of bounds, lost, or in water costs, in metres of extra approach.
const PENALTY_COST_M: Real = 120.0;
/// The clubs an approach may use, from the longest.
const APPROACH_CLUBS: [ClubId; 12] = [
    ClubId::Wood3,
    ClubId::Hybrid,
    ClubId::Iron4,
    ClubId::Iron5,
    ClubId::Iron6,
    ClubId::Iron7,
    ClubId::Iron8,
    ClubId::Iron9,
    ClubId::PitchingWedge,
    ClubId::GapWedge,
    ClubId::SandWedge,
    ClubId::LobWedge,
];
/// The round clock between the tee shot and the approach.
const CLOCK_STEP_S: Real = 150.0;
const YARD: Real = 0.9144;

/// What a lie costs, in metres of extra approach.
fn lie_cost_m(surface: Surface) -> Real {
    match surface {
        Surface::FirstCut => 4.0,
        Surface::Rough => 18.0,
        Surface::DeepRough => 40.0,
        Surface::Bunker => 35.0,
        Surface::CartPath | Surface::Hardpan => 10.0,
        _ => 0.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flight {
    Stock,
    Low,
}

impl Flight {
    pub fn name(self) -> &'static str {
        match self {
            Self::Stock => "stock",
            Self::Low => "low",
        }
    }
}

/// A hole's plan: the tee shot, and the approach when the tee shot stays in play.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub tee_club: ClubId,
    pub tee_line_deg: Real,
    pub tee_total_m: Real,
    pub tee_surface: Surface,
    pub approach: Option<Approach>,
}

/// The approach, from where the tee shot rests.
#[derive(Clone, Debug, PartialEq)]
pub struct Approach {
    /// The distance it is played from, and what it plays like.
    pub from_m: Real,
    pub plays_like_m: Real,
    /// None when no club's preview carries.
    pub club: Option<ClubId>,
    pub flight: Option<Flight>,
    pub run_m: Real,
    /// How far from the pin it finishes, and the surface it finishes on.
    pub left_m: Real,
    pub surface: Surface,
}

impl Choice {
    pub fn key(&self) -> String {
        let tee = format!("{} {:+}", self.tee_club.name(), self.tee_line_deg as i64);
        match &self.approach {
            None => format!("{tee}, out of play"),
            Some(approach) => format!(
                "{tee}, {} {}",
                approach.club.map_or("", ClubId::name),
                approach.flight.map_or("", Flight::name)
            ),
        }
    }
}

/// The shot a centred, on-time swing plays from `spot` along `aim`, in the world's mean air.
fn shot(
    world: &World<'_>,
    club: ClubId,
    spot: Vec3,
    aim: Vec3,
    address: Option<Address>,
) -> ShotResult {
    let input = stroke_input(world, club, spot, aim, address);
    let built = delivery::build(
        &input.delivery,
        stroke::nominal_execution(&input),
        false,
        &mut NoProbe,
    );
    let mut request = ShotRequest::new(built.club, standard_ball(), built.delivery, built.lie);
    request.position = input.ball_position();
    request.aim = aim;
    request.time_s = world.clock_s();
    facade::simulate_shot(
        &request,
        &world.air_mean(spot),
        world.ground(),
        false,
        &mut NoProbe,
    )
}

fn stroke_input(
    world: &World<'_>,
    club: ClubId,
    spot: Vec3,
    aim: Vec3,
    address: Option<Address>,
) -> StrokeInput {
    let address = address.unwrap_or_else(|| stroke::stock(club));
    let ball = world.settle(spot, Seed(0), &mut NoProbe);
    let lie = world.address_lie(ball, &stroke::footprint(club, &address), aim);
    let mut input = StrokeInput::new(
        DeliveryInput {
            club,
            address,
            lie,
            attempt_seed: Seed(0),
        },
        aim,
    );
    input.flagstick_in = true;
    input
}

/// True when a shot finishes out of bounds, in a lost-ball zone, or in water.
fn out_of_play(world: &World<'_>, played: &ShotResult) -> bool {
    let rest = played.rest_position;
    played.end_reason == EndReason::Water
        || world.legal().is_some_and(|legal| {
            legal.out_of_bounds(rest, standard_ball().radius_m) || legal.in_lost_ball_zone(rest)
        })
}

/// What a shot leaves: the distance to the pin, its lie, and a penalty stroke's worth out of play.
fn cost(world: &World<'_>, played: &ShotResult, pin: Vec3) -> Real {
    let rest = played.rest_position;
    let cost = Vec2::new(pin.x - rest.x, pin.z - rest.z).length() + lie_cost_m(played.rest_surface);
    cost + if out_of_play(world, played) {
        PENALTY_COST_M
    } else {
        0.0
    }
}

/// Chooses the tee shot and the approach of a hole. `world_at` gives the world at a round clock,
/// `tee` is where the ball is teed, and `line` its line.
pub fn choose<'a>(
    world_at: impl Fn(Real) -> World<'a>,
    tee_time_s: Real,
    tee: Vec3,
    line: Vec3,
) -> Choice {
    let world = world_at(tee_time_s);
    let pin =
        world
            .cup_position()
            .unwrap_or(Vec3::new(Real::INFINITY, Real::INFINITY, Real::INFINITY));
    let mut best = Real::INFINITY;
    let mut choice: Option<(Choice, Vec3, bool)> = None;
    for club in TEE_CLUBS {
        let mut shots: Vec<(Real, ShotResult, Real)> = Vec::new();
        for line_deg in LINES_DEG {
            for miss in [0.0, -MISS_DEG, MISS_DEG] {
                let deg = line_deg + miss;
                if !shots.iter().any(|(d, _, _)| *d == deg) {
                    let played = shot(
                        &world,
                        club,
                        tee,
                        line.rotated(Vec3::new(0.0, 1.0, 0.0), -deg.to_radians()),
                        None,
                    );
                    let work = cost(&world, &played, pin);
                    shots.push((deg, played, work));
                }
            }
        }
        let at = |deg: Real| {
            shots
                .iter()
                .find(|(d, _, _)| *d == deg)
                .expect("every line and miss is played")
        };
        for line_deg in LINES_DEG {
            let expected = (1.0 - 2.0 * MISS_SHARE) * at(line_deg).2
                + MISS_SHARE * (at(line_deg - MISS_DEG).2 + at(line_deg + MISS_DEG).2);
            if expected < best - 1e-6 {
                best = expected;
                let played = &at(line_deg).1;
                let tee_shot = Choice {
                    tee_club: club,
                    tee_line_deg: line_deg,
                    tee_total_m: played.total_m(),
                    tee_surface: played.rest_surface,
                    approach: None,
                };
                choice = Some((tee_shot, played.rest_position, !out_of_play(&world, played)));
            }
        }
    }
    let (mut choice, rest, in_play) = choice.expect("a tee shot is chosen");
    if !in_play {
        return choice;
    }
    let next = world_at(tee_time_s + CLOCK_STEP_S);
    let to_pin = Vec3::new(pin.x - rest.x, 0.0, pin.z - rest.z);
    let from_m = to_pin.length();
    let aim = to_pin.normalized();
    // The club whose carry here is nearest the pin, then its neighbours, each played out on
    // today's ground. A low flight with one more club is tried too.
    let mut nearest = 0;
    let mut gap = Real::INFINITY;
    let mut plays_like_m = 0.0;
    for (i, &club) in APPROACH_CLUBS.iter().enumerate() {
        let preview = stroke::preview(
            &stroke_input(&next, club, rest, aim, None),
            &next,
            Some(pin),
            None,
        );
        if !preview.carry_m.is_nan() && (preview.carry_m - from_m).abs() < gap {
            gap = (preview.carry_m - from_m).abs();
            nearest = i;
            plays_like_m = preview.plays_like_m;
        }
    }
    let mut approach = Approach {
        from_m,
        plays_like_m,
        club: None,
        flight: None,
        run_m: 0.0,
        left_m: 0.0,
        surface: Surface::Green,
    };
    let mut left = Real::INFINITY;
    let first = nearest.saturating_sub(1);
    let neighbours = &APPROACH_CLUBS[first..(nearest + 2).min(APPROACH_CLUBS.len())];
    for (i, &club) in (first..).zip(neighbours) {
        for flight in [Flight::Stock, Flight::Low] {
            if flight == Flight::Low && i > nearest {
                continue;
            }
            let address = match flight {
                Flight::Stock => stroke::stock(club),
                Flight::Low => {
                    stroke::from_intent(club, Intent::new(0, -tuning::INTENT_STEPS, 1.0), None)
                }
            };
            let played = shot(&next, club, rest, aim, Some(address));
            let work = cost(&next, &played, pin);
            if work < left - 1e-6 {
                left = work;
                approach.club = Some(club);
                approach.flight = Some(flight);
                approach.run_m = played.run_m();
                approach.left_m = Vec2::new(
                    played.rest_position.x - pin.x,
                    played.rest_position.z - pin.z,
                )
                .length();
                approach.surface = played.rest_surface;
            }
        }
    }
    choice.approach = Some(approach);
    choice
}

/// One generated round of the hole, or why its seed gave none.
#[derive(Clone, Debug, PartialEq)]
pub enum Round {
    NoRound {
        seed: i64,
        error: String,
    },
    Played {
        seed: i64,
        pin_depth: String,
        pin_position: Vec3,
        marker: Vec3,
        /// In the round's weather and on its ground.
        played: Choice,
        /// From the same marker to the same pin, in constant conditions.
        held: Choice,
    },
}

/// The plans of `count` generated rounds of a hole from seed `first`, beside the standard setup's.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub hole: i64,
    pub tee: String,
    pub standard: Choice,
    pub rounds: Vec<Round>,
}

/// Plans hole `hole` from tee `tee_id` over seeds `first` to `first + count - 1`. Pass the
/// course's analysis to plan several holes without analysing it again. Err when the course has no
/// such hole and tee.
pub fn run(
    course: &Course,
    hole: i64,
    tee_id: &str,
    first: i64,
    count: i64,
    analysis: Option<&CourseAnalysis>,
) -> Result<Run, String> {
    let tee = course
        .hole(hole)
        .and_then(|h| h.tees.iter().find(|tee| tee.id == tee_id))
        .ok_or_else(|| format!("the course has no hole {hole} with a {tee_id} tee"))?;
    let owned;
    let analysis = match analysis {
        Some(analysis) => analysis,
        None => {
            owned = generate::analyze(course);
            &owned
        }
    };
    // The hole as it plays with no round: the climate's July afternoon and the everyday speed.
    let constant = HoleSetup::standard(course, hole, Seed(1));
    let constant_ground = CourseGround::new(
        course,
        constant.firmness,
        constant.moisture,
        constant.green_speed_m,
    );
    let constant_cup = constant
        .cup(course)
        .map(|cup| cup.position)
        .ok_or_else(|| format!("hole {hole} has no cup"))?;
    let held_at = |pin: Option<Vec3>| {
        let ground = &constant_ground;
        let air = constant.air();
        let turf = (constant.firmness, constant.moisture, constant.green_speed_m);
        move |clock_s: Real| {
            World::on_course(
                ground.with_turf(turf.0, turf.1, turf.2),
                air.clone(),
                pin,
                clock_s,
            )
        }
    };
    let standard = choose(
        held_at(Some(constant_cup)),
        constant.tee_time_s,
        tee.position,
        tee.aim,
    );
    let mut rounds = Vec::new();
    for seed in first..first + count {
        let outcome = generate::generate(course, analysis, &RoundRequest::random(seed));
        let Some(plan) = outcome.plan.as_ref().filter(|_| outcome.error.is_empty()) else {
            rounds.push(Round::NoRound {
                seed,
                error: outcome.error,
            });
            continue;
        };
        let day = RoundDay::new(plan, &constant_ground, analysis)
            .map_err(|error| format!("seed {seed}: {error}"))?;
        let marker = plan.tee_position(hole, tee_id).ok_or_else(|| {
            format!("seed {seed}: the round has no {tee_id} tee marker on hole {hole}")
        })?;
        let pin = plan
            .pin(hole)
            .ok_or_else(|| format!("seed {seed}: the round has no pin on hole {hole}"))?;
        let tee_time_s = plan.round().calendar.tee_time_s;
        let played = choose(
            |clock_s| World::at(&day, hole, clock_s, None),
            tee_time_s,
            marker,
            tee.aim,
        );
        let held = choose(held_at(Some(pin.position)), tee_time_s, marker, tee.aim);
        rounds.push(Round::Played {
            seed,
            pin_depth: pin.depth.clone(),
            pin_position: pin.position,
            marker,
            played,
            held,
        });
    }
    Ok(Run {
        hole,
        tee: tee_id.to_owned(),
        standard,
        rounds,
    })
}

/// A run's counts, shares and verdict. Every share is of the seeds asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub no_round: Vec<String>,
    pub plans: Counts,
    pub tee_clubs: Counts,
    pub tee_lines: Counts,
    pub approach_clubs: Counts,
    pub flights: Counts,
    pub pins: Counts,
    pub changed_parts: Counts,
    pub runs_yd: Vec<Real>,
    pub out_of_play: i64,
    pub by_conditions: i64,
    pub by_setup: i64,
    pub from_standard: i64,
    pub changed: Real,
    pub run_spread_yd: Real,
    /// The weather and the ground change the plan in at least `min_changed` of the seeds, and the
    /// approach's run spans at least `min_run_spread_yd` between its 5th and 95th percentiles.
    pub ok: bool,
}

/// Counts by key, in the order each key was first counted.
pub type Counts = Vec<(String, i64)>;

fn count(counts: &mut Counts, key: impl Into<String>) {
    let key = key.into();
    match counts.iter_mut().find(|(k, _)| *k == key) {
        Some((_, n)) => *n += 1,
        None => counts.push((key, 1)),
    }
}

/// The value at `share` of the sorted `values`, as the reference indexes it.
pub fn percentile(sorted: &[Real], share: Real) -> Real {
    sorted[((sorted.len() as Real * share) as usize).min(sorted.len() - 1)]
}

pub fn summary(run: &Run, min_changed: Real, min_run_spread_yd: Real) -> Summary {
    let mut s = Summary {
        no_round: Vec::new(),
        plans: Counts::new(),
        tee_clubs: Counts::new(),
        tee_lines: Counts::new(),
        approach_clubs: Counts::new(),
        flights: Counts::new(),
        pins: Counts::new(),
        changed_parts: Counts::new(),
        runs_yd: Vec::new(),
        out_of_play: 0,
        by_conditions: 0,
        by_setup: 0,
        from_standard: 0,
        changed: 0.0,
        run_spread_yd: 0.0,
        ok: false,
    };
    let standard_key = run.standard.key();
    for round in &run.rounds {
        let (pin_depth, played, held) = match round {
            Round::NoRound { seed, error } => {
                s.no_round.push(format!("seed {seed}: {error}"));
                continue;
            }
            Round::Played {
                pin_depth,
                played,
                held,
                ..
            } => (pin_depth, played, held),
        };
        count(&mut s.plans, played.key());
        count(&mut s.tee_clubs, played.tee_club.name());
        count(
            &mut s.tee_lines,
            format!("{:+} deg", played.tee_line_deg as i64),
        );
        let approach = played.approach.as_ref();
        count(
            &mut s.approach_clubs,
            approach.map_or("none", |a| a.club.map_or("", ClubId::name)),
        );
        count(
            &mut s.flights,
            approach.map_or("none", |a| a.flight.map_or("", Flight::name)),
        );
        count(&mut s.pins, pin_depth.as_str());
        match approach {
            Some(approach) => s.runs_yd.push(approach.run_m / YARD),
            None => s.out_of_play += 1,
        }
        if played.key() != held.key() {
            s.by_conditions += 1;
            if played.tee_club != held.tee_club || played.tee_line_deg != held.tee_line_deg {
                count(&mut s.changed_parts, "tee shot");
            }
            let club = |c: &Choice| c.approach.as_ref().and_then(|a| a.club);
            let flight = |c: &Choice| c.approach.as_ref().and_then(|a| a.flight);
            if club(played) != club(held) {
                count(&mut s.changed_parts, "approach club");
            }
            if flight(played) != flight(held) {
                count(&mut s.changed_parts, "approach flight");
            }
        }
        s.by_setup += i64::from(held.key() != standard_key);
        s.from_standard += i64::from(played.key() != standard_key);
    }
    let mut sorted = s.runs_yd.clone();
    sorted.sort_by(Real::total_cmp);
    s.run_spread_yd = if sorted.is_empty() {
        0.0
    } else {
        percentile(&sorted, 0.95) - percentile(&sorted, 0.05)
    };
    s.changed = s.by_conditions as Real / (run.rounds.len().max(1) as Real);
    s.ok = s.changed >= min_changed && s.run_spread_yd >= min_run_spread_yd;
    s
}
