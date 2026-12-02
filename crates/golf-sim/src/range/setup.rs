//! What the player has chosen on the range, one choice for each option, and the tables those
//! choices pick from. The lies and stances become ground under the ball and the feet, and the
//! weather becomes constant air.

use std::{collections::BTreeMap, sync::Arc};

use golf_sim_base::{ClubId, Real, Seed, Surface, Vec2, Vec3, num::posmod};
use golf_sim_conditions::lies::Sit;
use golf_sim_physics::samplers::{AirSample, GroundSample};
use golf_sim_stroke::bag::{self, Group};

use super::layout::{RangeLayout, Station};

/// The reference's `Command.RangeOption`, in its order, so an option's index is its wire value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RangeOption {
    Station,
    Target,
    Lie,
    Sit,
    Stance,
    Air,
    WindSpeed,
    WindDirection,
    Ground,
    GreenSpeed,
}

impl RangeOption {
    pub const ALL: [Self; 10] = [
        Self::Station,
        Self::Target,
        Self::Lie,
        Self::Sit,
        Self::Stance,
        Self::Air,
        Self::WindSpeed,
        Self::WindDirection,
        Self::Ground,
        Self::GreenSpeed,
    ];

    pub fn from_index(index: i64) -> Option<Self> {
        usize::try_from(index)
            .ok()
            .and_then(|index| Self::ALL.get(index).copied())
    }

    /// The option's key in a stored profile.
    pub fn name(self) -> &'static str {
        [
            "station",
            "target",
            "lie",
            "sit",
            "stance",
            "air",
            "wind_speed",
            "wind_direction",
            "ground",
            "green_speed",
        ][self as usize]
    }

    pub fn label(self) -> &'static str {
        [
            "Station",
            "Target",
            "Lie",
            "Sit",
            "Stance",
            "Air",
            "Wind",
            "Wind from",
            "Ground",
            "Greens",
        ][self as usize]
    }
}

const MPH: Real = 0.44704;
const FOOT: Real = 0.3048;

pub struct Lie {
    pub label: &'static str,
    pub surface: Surface,
}

pub const LIES: [Lie; 8] = [
    Lie::new("Tee", Surface::Tee),
    Lie::new("Fairway", Surface::Fairway),
    Lie::new("First cut", Surface::FirstCut),
    Lie::new("Rough", Surface::Rough),
    Lie::new("Native fescue", Surface::DeepRough),
    Lie::new("Bunker", Surface::Bunker),
    Lie::new("Fringe", Surface::Fringe),
    Lie::new("Green", Surface::Green),
];

impl Lie {
    const fn new(label: &'static str, surface: Surface) -> Self {
        Self { label, surface }
    }
}

/// The lie a club group plays from at a station whose lie follows the club. The putter has none,
/// so it leaves the lie as it is.
fn club_surface(group: Group) -> Option<Surface> {
    match group {
        Group::Woods => Some(Surface::Tee),
        Group::Irons | Group::Wedges => Some(Surface::Fairway),
        Group::Putter => None,
    }
}

const SITS: [&str; 3] = ["Sitting up", "Normal", "Sitting down"];
/// Grades are rise over run: `along` rises toward the target and `across` toward the ball.
const STANCES: [(&str, Real, Real); 5] = [
    ("Flat", 0.0, 0.0),
    ("Uphill", 0.07, 0.0),
    ("Downhill", -0.07, 0.0),
    ("Ball above feet", 0.0, 0.09),
    ("Ball below feet", 0.0, -0.09),
];
/// The label, temperature, station pressure and humidity of each air.
const AIRS: [(&str, Real, Real, Real); 4] = [
    ("Standard, 15 °C", 15.0, 101_325.0, 0.5),
    ("Summer, 30 °C", 30.0, 101_000.0, 0.7),
    ("Cold, 4 °C", 4.0, 102_000.0, 0.8),
    ("Upland, 600 m", 12.0, 94_300.0, 0.5),
];
/// A wind direction between two of the four is normalized before use, so its components are
/// exactly a diagonal's.
const DIAGONAL: Real = std::f64::consts::FRAC_1_SQRT_2;
const WIND_SPEEDS_MPH: [Real; 6] = [0.0, 5.0, 10.0, 15.0, 20.0, 30.0];
/// Where the wind comes from, for a golfer facing down the range, and where it blows to.
const WIND_DIRECTIONS: [(&str, Vec3); 8] = [
    ("Ahead (into)", Vec3::new(0.0, 0.0, 1.0)),
    ("Ahead right", Vec3::new(-DIAGONAL, 0.0, DIAGONAL)),
    ("The right", Vec3::new(-1.0, 0.0, 0.0)),
    ("Behind right", Vec3::new(-DIAGONAL, 0.0, -DIAGONAL)),
    ("Behind (helping)", Vec3::new(0.0, 0.0, -1.0)),
    ("Behind left", Vec3::new(DIAGONAL, 0.0, -DIAGONAL)),
    ("The left", Vec3::new(1.0, 0.0, 0.0)),
    ("Ahead left", Vec3::new(DIAGONAL, 0.0, DIAGONAL)),
];
/// The label, firmness and moisture of each ground.
const GROUNDS: [(&str, Real, Real); 3] = [
    ("Normal", 0.5, 0.3),
    ("Firm and dry", 0.8, 0.1),
    ("Soft and wet", 0.25, 0.7),
];
/// Stimpmeter readings in feet.
const GREEN_SPEEDS_FT: [Real; 3] = [8.0, 10.0, 12.0];

#[derive(Clone, Debug, PartialEq)]
pub struct RangeSetup {
    layout: Arc<RangeLayout>,
    choices: [usize; 10],
    /// Every attempt's seed derives from this.
    pub session_seed: Seed,
    /// True from the player's own choice of lie until they leave the station or choose the
    /// club's lie again. While it holds, a change of club leaves the lie alone.
    pub lie_by_hand: bool,
}

impl RangeSetup {
    pub fn new(session_seed: Seed) -> Self {
        let layout = Arc::new(RangeLayout::standard());
        let mut choices = [0; 10];
        choices[RangeOption::Sit as usize] = 1;
        choices[RangeOption::GreenSpeed as usize] = 1;
        choices[RangeOption::Target as usize] = layout.stations[0].default_target;
        Self {
            layout,
            choices,
            session_seed,
            lie_by_hand: false,
        }
    }

    /// A setup with the choices a profile stored, each held to what the range offers.
    pub fn from_choices(stored: &BTreeMap<String, i64>, session_seed: Seed) -> Self {
        let mut setup = Self::new(session_seed);
        for option in RangeOption::ALL {
            if let Some(&choice) = stored.get(option.name()) {
                setup.select(option, choice);
            }
        }
        setup
    }

    pub fn to_choices(&self) -> BTreeMap<String, i64> {
        RangeOption::ALL
            .into_iter()
            .map(|option| (option.name().to_owned(), self.choice(option) as i64))
            .collect()
    }

    /// The practice ground the choices index into, which the range cannot change under them.
    pub fn layout(&self) -> &Arc<RangeLayout> {
        &self.layout
    }

    pub fn choice(&self, option: RangeOption) -> usize {
        self.choices[option as usize]
    }

    pub fn station(&self) -> &Station {
        &self.layout.stations[self.choice(RangeOption::Station)]
    }

    /// The labels of an option's choices at the current station.
    pub fn labels(&self, option: RangeOption) -> Vec<String> {
        let station = self.station();
        match option {
            RangeOption::Station => self
                .layout
                .stations
                .iter()
                .map(|station| station.name.to_owned())
                .collect(),
            RangeOption::Target => station.target_labels.clone(),
            RangeOption::Lie => station
                .lies
                .iter()
                .map(|&lie| LIES[lie].label.to_owned())
                .collect(),
            RangeOption::Sit => SITS.map(str::to_owned).to_vec(),
            RangeOption::Stance => STANCES.map(|row| row.0.to_owned()).to_vec(),
            RangeOption::Air => AIRS.map(|row| row.0.to_owned()).to_vec(),
            // The option sets the wind a weather station reads at 10 m.
            RangeOption::WindSpeed => WIND_SPEEDS_MPH
                .map(|mph| {
                    if mph == 0.0 {
                        "Calm".to_owned()
                    } else {
                        format!("{mph} mph at 10 m")
                    }
                })
                .to_vec(),
            RangeOption::WindDirection => WIND_DIRECTIONS.map(|row| row.0.to_owned()).to_vec(),
            RangeOption::Ground => GROUNDS.map(|row| row.0.to_owned()).to_vec(),
            RangeOption::GreenSpeed => GREEN_SPEEDS_FT.map(|feet| format!("Stimp {feet}")).to_vec(),
        }
    }

    fn count(&self, option: RangeOption) -> usize {
        let station = self.station();
        match option {
            RangeOption::Station => self.layout.stations.len(),
            RangeOption::Target => station.targets.len(),
            RangeOption::Lie => station.lies.len(),
            RangeOption::Sit => SITS.len(),
            RangeOption::Stance => STANCES.len(),
            RangeOption::Air => AIRS.len(),
            RangeOption::WindSpeed => WIND_SPEEDS_MPH.len(),
            RangeOption::WindDirection => WIND_DIRECTIONS.len(),
            RangeOption::Ground => GROUNDS.len(),
            RangeOption::GreenSpeed => GREEN_SPEEDS_FT.len(),
        }
    }

    /// False when the current station does not offer the option.
    pub fn applies(&self, option: RangeOption) -> bool {
        match option {
            RangeOption::Stance => self.station().stances,
            RangeOption::Sit => !matches!(self.surface(), Surface::Tee | Surface::Green),
            RangeOption::WindDirection => self.choice(RangeOption::WindSpeed) > 0,
            _ => self.count(option) > 1,
        }
    }

    /// Sets an option, wrapping past either end. A new station puts its own target and lie in,
    /// and hands the lie back to the club.
    pub fn select(&mut self, option: RangeOption, choice: i64) {
        let count = self.count(option) as i64;
        self.choices[option as usize] = if count > 0 {
            posmod(choice, count) as usize
        } else {
            0
        };
        if option == RangeOption::Station {
            self.choices[RangeOption::Target as usize] = self.station().default_target;
            self.choices[RangeOption::Lie as usize] = 0;
            self.lie_by_hand = false;
            if !self.station().stances {
                self.choices[RangeOption::Stance as usize] = 0;
            }
        }
    }

    /// The lie this station gives `club`, as a choice of the lie option. None at a station whose
    /// lie does not follow the club, and for a club whose group has no lie of its own.
    pub fn club_lie(&self, club: ClubId) -> Option<usize> {
        let station = self.station();
        let surface = club_surface(bag::group(club)).filter(|_| station.lie_follows_club)?;
        station
            .lies
            .iter()
            .position(|&lie| LIES[lie].surface == surface)
    }

    /// Puts the lie of `club` under the ball, unless the player chose the lie at this station.
    /// Returns whether the lie changed.
    pub fn follow_club(&mut self, club: ClubId) -> bool {
        match self.club_lie(club) {
            Some(own) if !self.lie_by_hand && own != self.choice(RangeOption::Lie) => {
                self.choices[RangeOption::Lie as usize] = own;
                true
            }
            _ => false,
        }
    }

    /// Notes that the player chose the lie that is now set, with `club` in hand. The lie then
    /// holds for every club. Choosing the club's own lie hands the lie back to the club.
    pub fn lie_chosen(&mut self, club: ClubId) {
        self.lie_by_hand = self.station().lie_follows_club
            && Some(self.choice(RangeOption::Lie)) != self.club_lie(club);
    }

    pub fn spot(&self) -> Vec3 {
        self.station().spots[self.choice(RangeOption::Target)]
    }

    pub fn target(&self) -> Vec3 {
        self.station().targets[self.choice(RangeOption::Target)]
    }

    pub fn surface(&self) -> Surface {
        LIES[self.station().lies[self.choice(RangeOption::Lie)]].surface
    }

    pub fn sit(&self) -> Sit {
        if self.applies(RangeOption::Sit) {
            [Sit::Up, Sit::Normal, Sit::Down][self.choice(RangeOption::Sit)]
        } else {
            Sit::Normal
        }
    }

    /// The stance pad's grades toward the target and toward the ball.
    pub fn stance_grades(&self) -> Vec2 {
        let (_, along, across) = STANCES[self.choice(RangeOption::Stance)];
        Vec2::new(along, across)
    }

    pub fn air(&self) -> AirSample {
        let (_, temperature_c, pressure_pa, relative_humidity) =
            AIRS[self.choice(RangeOption::Air)];
        let (_, to) = WIND_DIRECTIONS[self.choice(RangeOption::WindDirection)];
        let speed = WIND_SPEEDS_MPH[self.choice(RangeOption::WindSpeed)] * MPH;
        AirSample {
            temperature_c,
            pressure_pa,
            relative_humidity,
            mean_wind_mps: to.normalized() * speed,
            ..AirSample::default()
        }
    }

    pub fn firmness(&self) -> Real {
        GROUNDS[self.choice(RangeOption::Ground)].1
    }

    pub fn moisture(&self) -> Real {
        GROUNDS[self.choice(RangeOption::Ground)].2
    }

    pub fn green_speed_m(&self) -> Real {
        GREEN_SPEEDS_FT[self.choice(RangeOption::GreenSpeed)] * FOOT
    }

    /// The ground of `surface` on this setup's level range.
    pub fn ground(&self, surface: Surface) -> GroundSample {
        GroundSample {
            surface,
            firmness: self.firmness(),
            moisture: self.moisture(),
            green_speed_m: if matches!(surface, Surface::Green | Surface::Fringe) {
                self.green_speed_m()
            } else {
                0.0
            },
            ..GroundSample::default()
        }
    }

    /// The line from the station's spot to its target, as a horizontal unit vector.
    pub fn line(&self) -> Vec3 {
        let to = self.target() - self.spot();
        Vec3::new(to.x, 0.0, to.z).normalized()
    }

    /// The stance pad's slope: a horizontal vector that points uphill, as long as the grade. A
    /// right-handed golfer stands left of the line, so the ball is above the feet when the ground
    /// rises to the right of it.
    pub fn pad_slope(&self) -> Vec3 {
        let grades = self.stance_grades();
        let forward = self.line();
        forward * grades.x + forward.cross(Vec3::new(0.0, 1.0, 0.0)) * grades.y
    }
}
