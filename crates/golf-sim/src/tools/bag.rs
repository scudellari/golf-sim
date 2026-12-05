//! `golf bag`: the default golfer's nominal Stock delivery and flight for each club, beside the
//! course brief's reference carry. The driver and 3-wood are teed, and the rest play off a level
//! fairway at the course altitude in calm 15 °C air.

use golf_sim_base::{ClubId, Real, Surface};
use golf_sim_conditions::lies::Sit;
use golf_sim_physics::{
    facade,
    samplers::AirSample,
    values::{
        Delivery,
        units::{MPH, RPM, YARD},
    },
};

use golf_sim_stroke::stroke;

use super::kit;

pub const DRIVER_MPH: Real = 105.0;
pub const TOUR_DRIVER_MPH: Real = 113.0;
pub const ALTITUDE_M: Real = 300.0;

/// A club's stand-in Stock delivery for the shot probe: its tour speed in mph, attack and loft
/// change in degrees, and the course brief's reference carry in yards.
pub struct StandIn {
    pub club: ClubId,
    pub tour_mph: Real,
    pub attack_deg: Real,
    pub loft_delta_deg: Real,
    pub reference_yd: i64,
}

const fn stand_in(
    club: ClubId,
    tour_mph: Real,
    attack_deg: Real,
    loft_delta_deg: Real,
    reference_yd: i64,
) -> StandIn {
    StandIn {
        club,
        tour_mph,
        attack_deg,
        loft_delta_deg,
        reference_yd,
    }
}

pub const BAG: [StandIn; 13] = [
    stand_in(ClubId::Driver, 113.0, 2.0, 2.5, 250),
    stand_in(ClubId::Wood3, 107.0, -1.0, 1.0, 222),
    stand_in(ClubId::Hybrid, 100.0, -2.5, -1.0, 205),
    stand_in(ClubId::Iron4, 96.0, -3.0, -3.0, 188),
    stand_in(ClubId::Iron5, 94.0, -3.2, -3.5, 178),
    stand_in(ClubId::Iron6, 92.0, -3.5, -4.0, 167),
    stand_in(ClubId::Iron7, 90.0, -4.0, -4.5, 156),
    stand_in(ClubId::Iron8, 87.0, -4.2, -5.0, 145),
    stand_in(ClubId::Iron9, 85.0, -4.5, -5.0, 134),
    stand_in(ClubId::PitchingWedge, 83.0, -5.0, -5.0, 123),
    stand_in(ClubId::GapWedge, 81.0, -5.0, -5.0, 110),
    stand_in(ClubId::SandWedge, 79.0, -5.0, -5.0, 95),
    stand_in(ClubId::LobWedge, 77.0, -5.0, -5.0, 80),
];

impl StandIn {
    /// The stand-in Stock delivery of a club of loft `loft_rad` for a golfer whose driver speed is
    /// `driver_mph`: the tour speed scaled to the golfer, the attack, and the loft changed.
    pub fn delivery(&self, loft_rad: Real, driver_mph: Real) -> Delivery {
        Delivery {
            club_speed_mps: self.tour_mph * driver_mph / TOUR_DRIVER_MPH * MPH,
            attack_rad: self.attack_deg.to_radians(),
            dynamic_loft_rad: loft_rad + self.loft_delta_deg.to_radians(),
            ..Delivery::default()
        }
    }
}

/// The stand-in of `club`, if the bag has one.
pub fn stand_in_of(club: ClubId) -> Option<&'static StandIn> {
    BAG.iter().find(|row| row.club == club)
}

pub struct BagRow {
    pub club: ClubId,
    pub club_mph: Real,
    pub attack_deg: Real,
    pub dynamic_loft_deg: Real,
    pub face_to_path_deg: Real,
    pub strike_toe_mm: Real,
    pub strike_up_mm: Real,
    pub ball_mph: Real,
    pub launch_deg: Real,
    pub spin_rpm: Real,
    pub apex_yd: Real,
    pub land_deg: Real,
    pub carry_yd: Real,
    pub total_yd: Real,
    pub reference_yd: i64,
}

/// One row a club of [`BAG`].
pub fn rows() -> Vec<BagRow> {
    let air = AirSample {
        pressure_pa: facade::pressure_at_altitude(ALTITUDE_M),
        ..facade::standard_air()
    };
    let tee = kit::world(Surface::Tee, Sit::Normal, kit::FORWARD, 0.0, Some(air));
    let fairway = kit::world(Surface::Fairway, Sit::Normal, kit::FORWARD, 0.0, Some(air));
    BAG.iter()
        .map(|row| {
            let world = if matches!(row.club, ClubId::Driver | ClubId::Wood3) {
                &tee
            } else {
                &fairway
            };
            let shot = stroke::nominal_shot(&kit::input(row.club, world, None, 1), world);
            let l = shot.launch.as_ref().expect("a nominal shot has a launch");
            BagRow {
                club: row.club,
                club_mph: l.club_speed_mps / MPH,
                attack_deg: l.attack_angle_rad.to_degrees(),
                dynamic_loft_deg: l.dynamic_loft_rad.to_degrees(),
                face_to_path_deg: l.face_to_path_rad.to_degrees(),
                strike_toe_mm: l.strike_toe_m * 1000.0,
                strike_up_mm: l.strike_up_m * 1000.0,
                ball_mph: l.readout.ball_speed_mps / MPH,
                launch_deg: l.readout.launch_angle_rad.to_degrees(),
                spin_rpm: l.readout.spin_rate_rad_s / RPM,
                apex_yd: shot.apex_height_m() / YARD,
                land_deg: shot.land_angle_rad().to_degrees(),
                carry_yd: shot.carry_m() / YARD,
                total_yd: shot.total_m() / YARD,
                reference_yd: row.reference_yd,
            }
        })
        .collect()
}
