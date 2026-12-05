//! `golf reach`: the shot probe on a baked course. The stand-in Stock shots of `golf probe` play
//! on the baked ground in calm air. Each tee's own hitter drives from the tee down its aim. From
//! the middle tee the default golfer then plays on: on a par 4 the club that finishes nearest the
//! green's centre, on a par 5 a 3-wood along the play line and then that club, and on a par 3
//! that club from the tee. Each cup is held to the holding test at the green speed.

use golf_sim_base::{ClubId, Real, Surface, Vec3, trace::NoProbe};
use golf_sim_conditions::{analysis::greens, grounds::CourseGround};
use golf_sim_course::{
    course::{Course, Hole},
    zones::ZoneMap,
};
use golf_sim_physics::{
    facade,
    impact::sole_height_for_strike,
    plane::{ConstantAir, PlaneGround},
    samplers::{AirSample, GroundSample, GroundSampler},
    tunables::{standard_ball, standard_club},
    values::{
        BallSpec, Delivery, EndReason, Lie, ShotRequest, Zone,
        units::{MPH, YARD},
    },
};

use super::{bag, probe::snapped};

/// Farther out than this from the green, the next shot aims down the play line this far ahead.
const LAYUP_M: Real = 230.0;

/// The hitters of each tee, in mph of driver speed, before a run's own.
pub fn default_hitters() -> Vec<(String, Real)> {
    [
        ("back", 115.0),
        ("middle", bag::DRIVER_MPH),
        ("forward", 90.0),
    ]
    .into_iter()
    .map(|(tee, mph)| (tee.to_owned(), mph))
    .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReachShot {
    pub club: ClubId,
    pub carry_yd: i64,
    pub total_yd: i64,
    /// The ground material it rests on, or None off the course.
    pub rest: Option<String>,
    pub zone: Zone,
    pub end: EndReason,
    /// Where it rests, east and south, to a tenth of a metre.
    pub rest_at: [Real; 2],
    pub carry_m: Real,
    pub total_m: Real,
    pub rest_m: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TeeReach {
    pub tee: String,
    pub yd: i64,
    pub hitter_mph: Real,
    /// The tee's drive, on a par 4 or 5.
    pub driver: Option<ReachShot>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CupHold {
    /// `<pin zone>/<cup>`.
    pub cup: String,
    pub held: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HoleReach {
    pub hole: i64,
    pub par: i64,
    pub tees: Vec<TeeReach>,
    pub middle_tee_plan: Vec<ReachShot>,
    pub reached_green: bool,
    pub cups: Vec<CupHold>,
}

impl HoleReach {
    pub fn cups_not_held(&self) -> i64 {
        self.cups.iter().filter(|cup| !cup.held).count() as i64
    }
}

/// The holes of `course` whose numbers `holes` names, or every hole when it is empty. Each tee's
/// hitter is from `hitters` over [`default_hitters`], in that order with new tees last.
pub fn run(
    course: &Course,
    hitters: &[(String, Real)],
    firmness: Real,
    green_speed_m: Real,
    holes: &[i64],
) -> (Vec<(String, Real)>, Vec<HoleReach>) {
    let mut speeds = default_hitters();
    for (tee, mph) in hitters {
        match speeds.iter_mut().find(|(id, _)| id == tee) {
            Some(entry) => entry.1 = *mph,
            None => speeds.push((tee.clone(), *mph)),
        }
    }
    let probe = Probe::new(course, firmness, green_speed_m);
    let rows = course
        .data()
        .holes
        .iter()
        .filter(|hole| holes.is_empty() || holes.contains(&hole.number))
        .map(|hole| probe.hole(hole, &speeds))
        .collect();
    (speeds, rows)
}

struct Probe<'a> {
    course: &'a Course,
    ground: CourseGround<'a>,
    zones: ZoneMap<'a>,
    air: ConstantAir,
    ball: BallSpec,
    green_speed_m: Real,
    /// Each club's Stock total on level fairway for the default golfer.
    lengths: Vec<(ClubId, Real)>,
}

impl<'a> Probe<'a> {
    fn new(course: &'a Course, firmness: Real, green_speed_m: Real) -> Self {
        let altitude = course.data().climate.altitude_m.unwrap_or(0.0);
        let air = ConstantAir::new(AirSample {
            temperature_c: 13.0,
            pressure_pa: facade::pressure_at_altitude(altitude),
            relative_humidity: 0.5,
            ..AirSample::default()
        });
        let ball = standard_ball();
        let flat = PlaneGround::new(GroundSample::default(), Vec3::ZERO);
        let lengths = bag::BAG
            .iter()
            .map(|row| {
                let club = standard_club(row.club);
                let delivery = stand_in_delivery(row, &club.loft_rad, bag::DRIVER_MPH);
                let lie = Lie {
                    surface: Surface::Fairway,
                    ball_height_m: 0.005,
                    ..Lie::default()
                };
                let total = facade::simulate_shot(
                    &ShotRequest::new(club, ball, delivery, lie),
                    &air,
                    &flat,
                    true,
                    &mut NoProbe,
                )
                .total_m();
                (row.club, total)
            })
            .collect();
        Self {
            course,
            ground: CourseGround::new(course, firmness, 0.3, green_speed_m),
            zones: course.zone_map(),
            air,
            ball,
            green_speed_m,
            lengths,
        }
    }

    fn hole(&self, hole: &Hole, hitters: &[(String, Real)]) -> HoleReach {
        let tees = hole
            .tees
            .iter()
            .map(|tee| {
                let mph = hitters
                    .iter()
                    .find(|(id, _)| *id == tee.id)
                    .map_or(bag::DRIVER_MPH, |&(_, mph)| mph);
                TeeReach {
                    tee: tee.id.clone(),
                    yd: tee.length_yd,
                    hitter_mph: mph,
                    driver: (hole.par > 3)
                        .then(|| self.shot(ClubId::Driver, mph, tee.position, tee.aim, true)),
                }
            })
            .collect();
        let middle = hole
            .tees
            .iter()
            .find(|tee| tee.id == "middle")
            .expect("every hole has a middle tee");
        let mut plan: Vec<ReachShot> = Vec::new();
        let (mut at, mut aim, mut teed) = (middle.position, middle.aim, true);
        for _ in 0..hole.par - 1 {
            let left = flat(hole.green.center - at).length();
            let club = if teed && hole.par > 3 {
                ClubId::Driver
            } else if left > LAYUP_M + 30.0 {
                ClubId::Wood3
            } else {
                self.club_for(left)
            };
            let shot = self.shot(club, bag::DRIVER_MPH, at, aim, teed);
            at = shot.rest_m;
            teed = false;
            let done = shot.rest.as_deref() == Some("green") || shot.end != EndReason::Rest;
            plan.push(shot);
            if done {
                break;
            }
            aim = aim_from(hole, &middle.play_line, at);
        }
        let cups = hole
            .pin_zones
            .iter()
            .flat_map(|zone| {
                zone.cups.iter().map(move |cup| CupHold {
                    cup: format!("{}/{}", zone.id, cup.id),
                    held: greens::holds(&self.ground, cup.position, self.green_speed_m),
                })
            })
            .collect();
        HoleReach {
            hole: hole.number,
            par: hole.par,
            tees,
            reached_green: plan
                .last()
                .is_some_and(|shot| shot.rest.as_deref() == Some("green")),
            middle_tee_plan: plan,
            cups,
        }
    }

    fn shot(&self, club_id: ClubId, mph: Real, from: Vec3, aim: Vec3, teed: bool) -> ReachShot {
        let row = bag::stand_in_of(club_id).expect("the probe plays clubs of the bag");
        let club = standard_club(club_id);
        let mut delivery = stand_in_delivery(row, &club.loft_rad, mph);
        let mut lie = Lie {
            surface: self.ground.sample_ground(from.x, from.z).surface,
            ball_height_m: 0.005,
            ..Lie::default()
        };
        if teed {
            lie = Lie::tee(0.035);
            delivery.sole_height_m =
                sole_height_for_strike(&club, &self.ball, &delivery, &lie, 0.0);
        }
        let mut request = ShotRequest::new(club, self.ball, delivery, lie);
        request.position = from;
        request.aim = aim;
        let r = facade::simulate_shot(&request, &self.air, &self.ground, true, &mut NoProbe);
        let rest = r.rest_position;
        ReachShot {
            club: club_id,
            carry_yd: round_half_away(r.carry_m() / YARD),
            total_yd: round_half_away(r.total_m() / YARD),
            rest: self
                .course
                .material_at(rest)
                .map(|material| material.id.clone()),
            zone: self.zones.zone_at(rest),
            end: r.end_reason,
            rest_at: [snapped(rest.x, 0.1), snapped(rest.z, 0.1)],
            carry_m: r.carry_m(),
            total_m: r.total_m(),
            rest_m: rest,
        }
    }

    /// The club whose Stock shot on level fairway stops nearest `metres`.
    fn club_for(&self, metres: Real) -> ClubId {
        let mut best = (ClubId::SandWedge, self.length(ClubId::SandWedge));
        for &(club, length) in &self.lengths {
            if (length - metres).abs() < (best.1 - metres).abs() {
                best = (club, length);
            }
        }
        best.0
    }

    fn length(&self, club: ClubId) -> Real {
        self.lengths
            .iter()
            .find(|(id, _)| *id == club)
            .map_or(Real::INFINITY, |&(_, length)| length)
    }
}

fn stand_in_delivery(row: &bag::StandIn, loft_rad: &Real, mph: Real) -> Delivery {
    Delivery {
        club_speed_mps: row.tour_mph * mph / bag::TOUR_DRIVER_MPH * MPH,
        attack_rad: row.attack_deg.to_radians(),
        dynamic_loft_rad: loft_rad + row.loft_delta_deg.to_radians(),
        ..Delivery::default()
    }
}

/// The reference's `roundi`: halves away from zero.
fn round_half_away(value: Real) -> i64 {
    value.round() as i64
}

/// Toward the green within reach, and otherwise down the play line [`LAYUP_M`] ahead, as the hole
/// session aims.
fn aim_from(hole: &Hole, line: &[Vec3], at: Vec3) -> Vec3 {
    let mut to = hole.green.center - at;
    if flat(to).length() > LAYUP_M && !line.is_empty() {
        let mut k = 0;
        for i in 0..line.len() {
            if flat(line[i] - at).length() < flat(line[k] - at).length() {
                k = i;
            }
        }
        let mut walked = 0.0;
        while k < line.len() - 1 && walked < LAYUP_M {
            walked += line[k].distance_to(line[k + 1]);
            k += 1;
        }
        to = line[k] - at;
    }
    flat(to).normalized()
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}
