//! `golf probe`: the default golfer's stand-in Stock shots on a tilted plane, for routing checks
//! before a hole has baked ground. Each case names the clubs played in turn, the grade along the
//! line, the wind and the turf. The first club is hit from a tee when it is the driver, and every
//! later club from a fairway lie. A case's length is the sum of the shots' totals.

use golf_sim_base::{ClubId, Real, Surface, Vec2, Vec3, fm, trace::NoProbe};
use golf_sim_physics::{
    facade,
    impact::sole_height_for_strike,
    plane::{ConstantAir, PlaneGround},
    samplers::{AirSample, GroundSample},
    tunables::{standard_ball, standard_club},
    values::{
        BallSpec, Delivery, EndReason, Launch, LaunchReadout, Lie, ShotRequest,
        units::{MPH, YARD},
    },
};

use super::{bag, kit::FORWARD};

/// A ball that leaves a stimpmeter rolls the green's speed on the level, so pace scales with the
/// root of the distance.
const STIMP_RELEASE_MPS: Real = 1.83;
const ROLL_LIMIT_M: Real = 60.0;
const RIGHT: Vec3 = Vec3::new(1.0, 0.0, 0.0);

/// The turf a case names, by the reference's names.
pub const SURFACES: [(&str, Surface); 5] = [
    ("fairway", Surface::Fairway),
    ("first_cut", Surface::FirstCut),
    ("rough", Surface::Rough),
    ("fringe", Surface::Fringe),
    ("green", Surface::Green),
];

/// A cases file: the air of every case, a hitter for the cases that name none, and the cases.
#[derive(Clone, Debug, Default)]
pub struct Spec {
    pub altitude_m: Real,
    pub temperature_c: Real,
    pub driver_mph: Option<Real>,
    pub cases: Vec<Case>,
}

/// One case. The optional keys each add their own output keys, as the module documents.
#[derive(Clone, Debug, Default)]
pub struct Case {
    pub id: String,
    /// Club names. None plays the driver.
    pub clubs: Option<Vec<String>>,
    pub grade_pct: Real,
    pub cross_pct: Option<Real>,
    pub wind_mps: Real,
    /// 0 is a wind from ahead, 90 from the right, 180 from behind.
    pub wind_from_deg: Real,
    pub firmness: Real,
    pub moisture: Real,
    pub surface: Option<String>,
    pub green_speed_m: Real,
    pub green_from_yd: Option<Real>,
    pub green_firmness: Option<Real>,
    pub driver_mph: Option<Real>,
    pub target_yd: Option<Real>,
    pub carry_target_yd: Option<Real>,
    pub roll_pace_m: Option<Real>,
}

impl Case {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            firmness: 0.5,
            moisture: 0.3,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shot {
    /// A club with no stand-in delivery.
    NoStandIn { club: String },
    Played {
        club: ClubId,
        carry_yd: Real,
        total_yd: Real,
        apex_m: Real,
        /// Where it rests off the line, positive right, when the case has a cross slope.
        side_yd: Option<Real>,
        /// The roll after landing and the surface it stops on, by its name when the case names
        /// one, when the case has a green.
        run: Option<(Real, Option<&'static str>)>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Shots {
        shots: Vec<Shot>,
        length_yd: Real,
        driver_mph: Option<Real>,
        /// The target and the margin past it.
        target: Option<(Real, Real)>,
        /// The carry target and the first shot's carry past it.
        carry_target: Option<(Real, Real)>,
    },
    Roll {
        roll_pace_m: Real,
        green_speed_m: Real,
        roll_m: Real,
        stops: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaseResult {
    pub id: String,
    pub outcome: Outcome,
}

/// Each case of `spec` played, in order.
pub fn run(spec: &Spec) -> Vec<CaseResult> {
    let ball = standard_ball();
    let pressure_pa = facade::pressure_at_altitude(spec.altitude_m);
    spec.cases
        .iter()
        .map(|case| {
            let mut case = case.clone();
            if case.driver_mph.is_none() {
                case.driver_mph = spec.driver_mph;
            }
            play(&case, &ball, spec.temperature_c, pressure_pa)
        })
        .collect()
}

/// The reference's `snappedf`: the nearest multiple of `step`, halves away from below.
pub fn snapped(value: Real, step: Real) -> Real {
    (value / step + 0.5).floor() * step
}

fn play(case: &Case, ball: &BallSpec, temperature_c: Real, pressure_pa: Real) -> CaseResult {
    let from = case.wind_from_deg.to_radians();
    let wind = -(FORWARD * fm::cos(from) + RIGHT * fm::sin(from)) * case.wind_mps;
    let air = ConstantAir::new(AirSample {
        temperature_c,
        pressure_pa,
        relative_humidity: 0.5,
        mean_wind_mps: wind,
        ..AirSample::default()
    });
    let surface = case
        .surface
        .as_deref()
        .and_then(|name| SURFACES.iter().find(|(label, _)| *label == name))
        .map_or(Surface::Fairway, |&(_, surface)| surface);
    let turf = GroundSample {
        surface,
        firmness: case.firmness,
        moisture: case.moisture,
        green_speed_m: case.green_speed_m,
        ..GroundSample::default()
    };
    let grade = case.grade_pct / 100.0;
    let mut ground = match case.cross_pct {
        Some(cross) => {
            let climb = FORWARD * grade + RIGHT * (cross / 100.0);
            PlaneGround::sloped(turf, climb, climb.length())
        }
        None => PlaneGround::sloped(turf, FORWARD, grade),
    };
    if let Some(green_from_yd) = case.green_from_yd {
        let start_m = green_from_yd * YARD;
        let green = GroundSample {
            surface: Surface::Green,
            firmness: case.green_firmness.unwrap_or(case.firmness),
            moisture: case.moisture,
            green_speed_m: case.green_speed_m,
            ..GroundSample::default()
        };
        ground.add_patch(
            Vec2::new(-1000.0, -start_m - 1000.0),
            Vec2::new(1000.0, -start_m),
            green,
        );
    }
    if let Some(roll_pace_m) = case.roll_pace_m {
        return CaseResult {
            id: case.id.clone(),
            outcome: roll(roll_pace_m, case.green_speed_m, ball, &air, &ground),
        };
    }
    let hitter_mph = case.driver_mph.unwrap_or(bag::DRIVER_MPH);
    let mut shots = Vec::new();
    let mut length_m = 0.0;
    let mut first = true;
    let default_clubs = vec!["driver".to_owned()];
    for name in case.clubs.as_ref().unwrap_or(&default_clubs) {
        let Some((club_id, row)) =
            ClubId::from_name(name).and_then(|id| Some((id, bag::stand_in_of(id)?)))
        else {
            shots.push(Shot::NoStandIn { club: name.clone() });
            continue;
        };
        let club = standard_club(club_id);
        let mut delivery = Delivery {
            club_speed_mps: row.tour_mph * hitter_mph / bag::TOUR_DRIVER_MPH * MPH,
            attack_rad: row.attack_deg.to_radians(),
            dynamic_loft_rad: club.loft_rad + row.loft_delta_deg.to_radians(),
            ..Delivery::default()
        };
        let mut lie = Lie {
            surface: Surface::Fairway,
            ball_height_m: 0.005,
            ..Lie::default()
        };
        if first && club_id == ClubId::Driver {
            lie = Lie::tee(0.035);
            delivery.sole_height_m = sole_height_for_strike(&club, ball, &delivery, &lie, 0.0);
        }
        let result = facade::simulate_shot(
            &ShotRequest::new(club, *ball, delivery, lie),
            &air,
            &ground,
            true,
            &mut NoProbe,
        );
        shots.push(Shot::Played {
            club: club_id,
            carry_yd: snapped(result.carry_m() / YARD, 0.1),
            total_yd: snapped(result.total_m() / YARD, 0.1),
            apex_m: snapped(result.apex_height_m(), 0.1),
            side_yd: case
                .cross_pct
                .map(|_| snapped(result.total_side_m() / YARD, 0.1)),
            run: case.green_from_yd.map(|_| {
                let rest = SURFACES
                    .iter()
                    .find(|(_, surface)| *surface == result.rest_surface)
                    .map(|&(name, _)| name);
                (snapped(result.run_m() / YARD, 0.1), rest)
            }),
        });
        length_m += result.total_m();
        first = false;
    }
    let length_yd = length_m / YARD;
    let carry_target = case.carry_target_yd.and_then(|target| match shots.first() {
        Some(Shot::Played { carry_yd, .. }) => Some((target, snapped(carry_yd - target, 0.1))),
        _ => None,
    });
    CaseResult {
        id: case.id.clone(),
        outcome: Outcome::Shots {
            shots,
            length_yd: snapped(length_yd, 0.1),
            driver_mph: case.driver_mph,
            target: case
                .target_yd
                .map(|target| (target, snapped(length_yd - target, 0.1))),
            carry_target,
        },
    }
}

/// A ball rolled at the pace that runs `roll_pace_m` on a level green of `green_speed_m`.
fn roll(
    roll_pace_m: Real,
    green_speed_m: Real,
    ball: &BallSpec,
    air: &ConstantAir,
    ground: &PlaneGround,
) -> Outcome {
    let pace = STIMP_RELEASE_MPS * fm::sqrt(roll_pace_m / green_speed_m.max(0.1));
    let launch = Launch::from_readout(
        ball,
        Vec3::ZERO,
        FORWARD,
        LaunchReadout {
            ball_speed_mps: pace,
            launch_angle_rad: 0.0,
            spin_rate_rad_s: -pace / ball.radius_m,
            ..LaunchReadout::default()
        },
    );
    let result = facade::simulate_launch(&launch, ball, 0.0, air, ground, None, true, &mut NoProbe);
    let ran = result.total_m();
    Outcome::Roll {
        roll_pace_m,
        green_speed_m,
        roll_m: snapped(ran.min(ROLL_LIMIT_M), 0.01),
        stops: result.end_reason == EndReason::Rest && ran < ROLL_LIMIT_M,
    }
}
