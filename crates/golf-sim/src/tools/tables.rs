//! The range tables: what the ground costs one delivery against its sole height (`golf
//! fat-table`), a club's Stock swing against the tee height (`golf tee-table`), and each club's
//! Stock swing from each lie and sit (`golf lie-table`).

use golf_sim_base::{ClubId, Real, Surface, Vec2, Vec3, trace::NoProbe};
use golf_sim_conditions::{
    lies::{BallLie, Sit},
    world::World,
};
use golf_sim_physics::{
    facade,
    plane::ConstantAir,
    tunables::{standard_ball, standard_club},
    values::{
        Contact, Delivery, Lie, ShotRequest,
        units::{INCH, RPM, YARD},
    },
};
use golf_sim_stroke::{
    address::{Address, Assists, Preset, Setting},
    bag::Group,
    caddie::ShotKind,
    delivery, plan, stroke, tuning,
    wrappers::{self, MownGround, StrikeQuality},
};
use golf_sim_swing::spec::StrikeMode;

use super::kit;

/// The lies the tables name, by their labels.
pub const LIES: [(&str, Surface); 9] = [
    ("Tee", Surface::Tee),
    ("Fairway", Surface::Fairway),
    ("First cut", Surface::FirstCut),
    ("Rough", Surface::Rough),
    ("Deep rough", Surface::DeepRough),
    ("Fringe", Surface::Fringe),
    ("Green", Surface::Green),
    ("Bunker", Surface::Bunker),
    ("Hardpan", Surface::Hardpan),
];

/// The surface a lie label names.
pub fn lie(label: &str) -> Option<Surface> {
    LIES.iter()
        .find(|(name, _)| *name == label)
        .map(|&(_, surface)| surface)
}

/// The sole heights of the fat table, in millimetres above the soil under the ball.
pub const SOLES_MM: [Real; 21] = [
    30.0, 20.0, 15.0, 12.0, 10.0, 8.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0, 0.5, 0.0, -0.5, -1.0, -1.4,
    -1.5, -2.0, -2.5, -4.0,
];

pub struct FatRow {
    pub sole_mm: Real,
    pub behind_cm: Real,
    pub speed_left_pct: Real,
    pub soil_alone_pct: Real,
    pub face_blocked: Real,
    pub contact: Contact,
    pub fat: bool,
}

/// What the ground costs one delivery of `club` from `surface` at each sole height of
/// [`SOLES_MM`]. `attack_deg` and `loft_deg` are in degrees.
pub fn fat_rows(
    club: ClubId,
    surface: Surface,
    speed_mps: Real,
    attack_deg: Real,
    loft_deg: Real,
) -> Vec<FatRow> {
    let ground = kit::plane(surface);
    let air = ConstantAir::new(facade::standard_air());
    let ball = BallLie::on(surface, Sit::Normal, Vec3::ZERO);
    let lie = Lie {
        surface,
        ball_height_m: ball.ball_height_m,
        grass_height_m: ball.grass_height_m,
        grass_density: ball.grass_density,
        ..Lie::default()
    };
    SOLES_MM
        .iter()
        .map(|&sole_mm| {
            let delivery = Delivery {
                club_speed_mps: speed_mps,
                attack_rad: attack_deg.to_radians(),
                dynamic_loft_rad: loft_deg.to_radians(),
                sole_height_m: sole_mm / 1000.0,
                ..Delivery::default()
            };
            let request = ShotRequest::new(standard_club(club), standard_ball(), delivery, lie);
            let launch = facade::strike(&request, &air, &ground, &mut NoProbe);
            let on_soil = facade::strike(&request, &air, &MownGround(&ground), &mut NoProbe);
            FatRow {
                sole_mm,
                behind_cm: launch.turf_entry_behind_m * 100.0,
                speed_left_pct: 100.0 * launch.club_speed_at_ball_mps / launch.club_speed_mps,
                soil_alone_pct: 100.0 * on_soil.club_speed_at_ball_mps / on_soil.club_speed_mps,
                face_blocked: launch.interference,
                contact: launch.contact,
                fat: wrappers::fat(&request, &launch, &air, &ground),
            }
        })
        .collect()
}

pub struct TeeRow {
    pub club: ClubId,
    pub tee_in: Real,
    pub attack_deg: Real,
    pub dynamic_loft_deg: Real,
    pub sole_mm: Real,
    pub launch_deg: Real,
    pub strike_up_mm: Real,
    pub spin_rpm: Real,
    pub carry_yd: Real,
    pub drift_up_mm: Real,
    pub contact: Contact,
}

/// The tee heights of the tee table: the ground, a peg a hundredth of a millimetre high, one a
/// millimetre high, then up by an eighth of an inch to 2.5 inches.
pub fn tee_heights_m() -> Vec<Real> {
    let mut heights = vec![0.0, 0.00001, 0.001];
    heights.extend((1..=20).map(|k| Real::from(k) * 0.125 * INCH));
    heights
}

/// Each club's Stock delivery and perfect shot at each tee height.
pub fn tee_rows(clubs: &[ClubId]) -> Vec<TeeRow> {
    let world = kit::world(Surface::Tee, Sit::Normal, kit::FORWARD, 0.0, None);
    let assists = Assists {
        window_scale: 1.0,
        strike_mode: StrikeMode::Reticle,
    };
    let mut rows = Vec::new();
    for &club in clubs {
        for height in tee_heights_m() {
            let address = stroke::stock(club).with_value(Setting::TeeHeight, height);
            let input = kit::input(club, &world, Some(address), 1);
            let built = delivery::build(
                &input.delivery,
                stroke::nominal_execution(&input),
                false,
                &mut NoProbe,
            );
            let shot = stroke::nominal_shot(&input, &world);
            let launch = shot.launch.as_ref().expect("a nominal shot has a launch");
            let spec = stroke::swing_spec(&input, assists);
            rows.push(TeeRow {
                club,
                tee_in: height / INCH,
                attack_deg: built.delivery.attack_rad.to_degrees(),
                dynamic_loft_deg: built.delivery.dynamic_loft_rad.to_degrees(),
                sole_mm: built.delivery.sole_height_m * 1000.0,
                launch_deg: launch.readout.launch_angle_rad.to_degrees(),
                strike_up_mm: launch.strike_up_m * 1000.0,
                spin_rpm: launch.readout.spin_rate_rad_s / RPM,
                carry_yd: shot.carry_m() / YARD,
                drift_up_mm: spec.drift_start_sd_m.y * 1000.0,
                contact: launch.contact,
            });
        }
    }
    rows
}

/// The stance grade and the address every swing of the lie table is made with.
pub struct LieSetup {
    pub grade: Real,
    preset: Option<Preset>,
    shot: Option<ShotKind>,
}

impl LieSetup {
    /// `named` is a starter preset's name, a wedge shot type's label, or empty for Stock. None
    /// when it names neither.
    pub fn new(grade: Real, named: &str) -> Option<Self> {
        let preset = Preset::starters()
            .into_iter()
            .rev()
            .find(|preset| preset.name == named);
        let shot = ShotKind::ALL
            .into_iter()
            .find(|kind| kind.label() == named && plan::shot_slots(Group::Wedges).contains(kind));
        (named.is_empty() || preset.is_some() || shot.is_some()).then_some(Self {
            grade,
            preset,
            shot,
        })
    }

    fn world(&self, surface: Surface, sit: Sit) -> World<'static> {
        kit::world(surface, sit, kit::FORWARD, self.grade, None)
    }

    fn address(&self, club: ClubId) -> Option<Address> {
        if let Some(kind) = self.shot {
            return Some(plan::shot_setup(kind, club, stroke::stock(club)));
        }
        self.preset
            .as_ref()
            .map(|preset| Address::from_preset(club, preset))
    }
}

pub struct LieRow {
    pub club: ClubId,
    pub lie: &'static str,
    pub sit: Sit,
    pub carry_yd: Real,
    pub carry_pct: Real,
    pub launch_deg: Real,
    pub strike_up_mm: Real,
    pub contact: Contact,
    pub speed_at_ball_pct: Real,
    pub ground_behind_cm: Real,
    pub ground_depth_mm: Real,
    pub quality: StrikeQuality,
    pub fat: bool,
    pub near_good_median_pct: Real,
    pub near_good_worst_pct: Real,
    pub near_good_fat: i64,
    pub near_good_mishit: i64,
    pub near_good_swings: i64,
}

/// How each club fares from each lie and sit: the perfect swing with no noise, and near-good
/// swings with the game's hidden noise, 8 a seed. Carry shares are percentages of the club's
/// reference carry: from a tee for the driver, and from a normal fairway lie for the rest.
/// Clubs and lies the tables do not know are left out.
pub fn lie_rows(clubs: &[&str], lies: &[&str], seeds: i64, setup: &LieSetup) -> Vec<LieRow> {
    let mut rows = Vec::new();
    for club in clubs.iter().filter_map(|name| ClubId::from_name(name)) {
        let reference_surface = if club == ClubId::Driver {
            Surface::Tee
        } else {
            Surface::Fairway
        };
        let reference_world = setup.world(reference_surface, Sit::Normal);
        let reference = stroke::nominal_shot(
            &kit::input(club, &reference_world, setup.address(club), 1),
            &reference_world,
        )
        .carry_m();
        for &(label, surface) in lies
            .iter()
            .filter_map(|name| LIES.iter().find(|(label, _)| label == name))
        {
            let sits: &[Sit] =
                if matches!(surface, Surface::Tee | Surface::Green | Surface::Hardpan) {
                    &[Sit::Normal]
                } else {
                    &[Sit::Up, Sit::Normal, Sit::Down]
                };
            for &sit in sits {
                rows.push(lie_row(club, label, surface, sit, reference, seeds, setup));
            }
        }
    }
    rows
}

fn lie_row(
    club: ClubId,
    label: &'static str,
    surface: Surface,
    sit: Sit,
    reference: Real,
    seeds: i64,
    setup: &LieSetup,
) -> LieRow {
    let world = setup.world(surface, sit);
    let perfect_input = kit::input(club, &world, setup.address(club), 1);
    let perfect = stroke::play(
        &perfect_input,
        &kit::execution(&perfect_input, 0.0, None, Vec2::ZERO).into(),
        &world,
        &mut NoProbe,
    );
    let nominal = stroke::nominal_shot(&perfect_input, &world);
    let launch = nominal
        .launch
        .as_ref()
        .expect("a nominal shot has a launch");
    let best_up = tuning::club(club).strike_up_mm / 1000.0;
    let mut carries = Vec::new();
    let (mut fat, mut mishit) = (0, 0);
    for seed in 1..=seeds {
        let input = kit::input(club, &world, setup.address(club), seed);
        for power in [0.97, 1.03] {
            for fault in [-0.5, 0.5] {
                for toe in [-0.005, 0.005] {
                    let played = stroke::play(
                        &input,
                        &kit::execution(&input, fault, Some(power), Vec2::new(toe, 0.0)).into(),
                        &world,
                        &mut NoProbe,
                    );
                    carries.push(played.outcome.carry_m);
                    fat += i64::from(played.fat);
                    mishit += i64::from(played.quality == StrikeQuality::Mishit);
                }
            }
        }
    }
    carries.sort_by(Real::total_cmp);
    let swings = carries.len();
    LieRow {
        club,
        lie: label,
        sit,
        carry_yd: nominal.carry_m() / YARD,
        carry_pct: 100.0 * nominal.carry_m() / reference,
        launch_deg: launch.readout.launch_angle_rad.to_degrees(),
        strike_up_mm: (launch.strike_up_m - best_up) * 1000.0,
        contact: launch.contact,
        speed_at_ball_pct: 100.0 * launch.club_speed_at_ball_mps / launch.club_speed_mps.max(0.001),
        ground_behind_cm: launch.turf_entry_behind_m * 100.0,
        ground_depth_mm: launch.turf_contact_depth_m * 1000.0,
        quality: perfect.quality,
        fat: perfect.fat,
        near_good_median_pct: 100.0 * carries[swings / 2] / reference,
        near_good_worst_pct: 100.0 * carries[0] / reference,
        near_good_fat: fat,
        near_good_mishit: mishit,
        near_good_swings: swings as i64,
    }
}
