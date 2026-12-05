//! Constant-day hole setup and the player's saved settings.

use std::collections::BTreeMap;

use golf_sim_base::{
    ClubId, Error, Real, Seed, Vec3, fm,
    num::{deg_to_rad, lerpf},
    variant::{Array, Components, Dict, FloatWidth, Variant},
};
use golf_sim_conditions::{
    grounds::CourseGround, plan::RoundPlan, request::RoundRequest, world::World,
};
use golf_sim_course::course::{Course, Cup, Tee};
use golf_sim_physics::{plane::ConstantAir, samplers::AirSample};
use golf_sim_stroke::{
    address::{Address, Forgiveness, Preset},
    bag::Group,
    caddie::ShotKind,
    plan,
    stroke::{self, StrokeInput},
};
use golf_sim_swing::spec::{StrikeMode, SwingSpec};

use crate::records::hole::Fields;

/// The caddie level: how much the player is told. The discriminant is the code of
/// `PlaySetting::InfoMode`, so Caddie and Tour keep the codes they had before Easy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    /// A caddie's advice from his read and the player's yardage chart.
    #[default]
    Caddie,
    /// No caddie.
    Tour,
    /// The caddie plans each stroke through the physics.
    Easy,
}

impl Mode {
    /// In the order of the core's codes, as `PlaySetting::InfoMode` and `info_mode` number them.
    pub const CODES: [Self; 3] = [Self::Caddie, Self::Tour, Self::Easy];
    /// In the reference's order of `info_level`, which numbers the levels by how much they tell.
    pub const LEVELS: [Self; 3] = [Self::Easy, Self::Caddie, Self::Tour];

    /// The reference's `info_level` code.
    pub fn level(self) -> i64 {
        match self {
            Self::Easy => 0,
            Self::Caddie => 1,
            Self::Tour => 2,
        }
    }

    /// True at the levels with a caddie, who plans each stroke: Easy and Caddie.
    pub fn has_caddie(self) -> bool {
        self != Self::Tour
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum StrikeVariant {
    A,
    B,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaySetting {
    StrikeVariant,
    InfoMode,
    Pace,
    TourSlopes,
    HoleOverview,
    AssistSlope,
    AssistLie,
}

impl PlaySetting {
    /// In the order of the reference's `PlaySettings.Key`, which a command names a setting by.
    const KEYS: [Self; 7] = [
        Self::StrikeVariant,
        Self::InfoMode,
        Self::Pace,
        Self::TourSlopes,
        Self::HoleOverview,
        Self::AssistSlope,
        Self::AssistLie,
    ];

    /// The setting a command names by its reference key.
    pub fn from_key(key: i64) -> Option<Self> {
        usize::try_from(key)
            .ok()
            .and_then(|key| Self::KEYS.get(key).copied())
    }

    const FIELDS: [(Self, &'static str); 7] = [
        (Self::StrikeVariant, "strike_variant"),
        (Self::InfoMode, "info_mode"),
        (Self::Pace, "pace"),
        (Self::TourSlopes, "tour_slopes"),
        (Self::HoleOverview, "hole_overview"),
        (Self::AssistSlope, "assist_slope"),
        (Self::AssistLie, "assist_lie"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaySettings {
    pub strike_variant: StrikeVariant,
    pub info_mode: Mode,
    pub pace: Real,
    pub tour_slopes: bool,
    pub hole_overview: bool,
    /// Tour's plays-like assists, which the core keeps for the player's profile but does not
    /// apply yet. A dictionary holds each only while it is on, so records and files written
    /// before them keep their bytes.
    pub assist_slope: bool,
    pub assist_lie: bool,
}

impl Default for PlaySettings {
    fn default() -> Self {
        Self {
            strike_variant: StrikeVariant::A,
            info_mode: Mode::Caddie,
            pace: 1.5,
            tour_slopes: false,
            hole_overview: true,
            assist_slope: false,
            assist_lie: false,
        }
    }
}

impl PlaySettings {
    /// The core has no forgiveness setting of its own, so the information mode stands for one.
    pub fn forgiveness(self) -> Forgiveness {
        match self.info_mode {
            Mode::Easy | Mode::Caddie => Forgiveness::Club,
            Mode::Tour => Forgiveness::Championship,
        }
    }

    pub fn strike_mode(self) -> StrikeMode {
        match self.strike_variant {
            StrikeVariant::A => StrikeMode::Reticle,
            StrikeVariant::B => StrikeMode::None,
        }
    }

    /// The swing spec of the meter a hole plays with these settings.
    pub fn meter_spec(self, input: &StrokeInput) -> SwingSpec {
        stroke::meter_spec(input, self.forgiveness(), self.strike_mode())
    }

    pub fn shows_slopes(self) -> bool {
        self.info_mode != Mode::Tour || self.tour_slopes
    }

    pub fn apply(&mut self, setting: PlaySetting, value: Real) -> bool {
        if !value.is_finite() {
            return false;
        }
        match setting {
            PlaySetting::StrikeVariant => {
                let Some(variant) = enum_choice(value, [StrikeVariant::A, StrikeVariant::B]) else {
                    return false;
                };
                self.strike_variant = variant;
            }
            PlaySetting::InfoMode => {
                let Some(mode) = enum_choice(value, Mode::CODES) else {
                    return false;
                };
                self.info_mode = mode;
            }
            PlaySetting::Pace => self.pace = value.clamp(1.0, 2.0),
            PlaySetting::TourSlopes => self.tour_slopes = value >= 0.5,
            PlaySetting::HoleOverview => self.hole_overview = value >= 0.5,
            PlaySetting::AssistSlope => self.assist_slope = value >= 0.5,
            PlaySetting::AssistLie => self.assist_lie = value >= 0.5,
        }
        true
    }

    /// Sets one setting from a command, which names it by the reference's `PlaySettings.Key`
    /// and a level by its `info_level` code. A key or value it does not know changes nothing.
    pub fn apply_key(&mut self, key: i64, value: Real) -> bool {
        let Some(setting) = PlaySetting::from_key(key) else {
            return false;
        };
        if setting != PlaySetting::InfoMode {
            return self.apply(setting, value);
        }
        // `NaN as i64` is 0, so a level is read only from a finite value.
        match enum_choice(value, Mode::LEVELS) {
            Some(mode) if value.is_finite() => self.apply(setting, Real::from(mode as u8)),
            _ => false,
        }
    }

    /// Caddie and Tour are written as `info_mode`, which every earlier reader reads. Easy is
    /// written as the reference's `info_level`, because the reference reads an `info_mode` it does
    /// not know as Caddie.
    pub fn to_dict(self) -> Dict {
        let level = match self.info_mode {
            Mode::Easy => ("info_level", self.info_mode.level().into()),
            mode => ("info_mode", (mode as i64).into()),
        };
        let assists = [
            ("assist_slope", self.assist_slope),
            ("assist_lie", self.assist_lie),
        ];
        dictionary(
            [
                ("strike_variant", (self.strike_variant as i64).into()),
                level,
                ("pace", self.pace.into()),
                ("tour_slopes", Variant::Bool(self.tour_slopes)),
                ("hole_overview", Variant::Bool(self.hole_overview)),
            ]
            .into_iter()
            .chain(
                assists
                    .into_iter()
                    .filter(|&(_, on)| on)
                    .map(|(key, on)| (key, Variant::Bool(on))),
            ),
        )
    }

    pub fn from_dict(dict: &Dict) -> Self {
        let mut settings = Self::default();
        for (setting, key) in PlaySetting::FIELDS {
            let value = match dict.get(key) {
                Some(Variant::Bool(value)) => Some(Real::from(u8::from(*value))),
                Some(value) => number(value),
                None => None,
            };
            if let Some(value) = value {
                settings.apply(setting, value);
            }
        }
        // The reference's own files name the level `info_level`, in its order of levels.
        if let Some(mode) = dict
            .get("info_level")
            .and_then(number)
            .and_then(|code| enum_choice(code, Mode::LEVELS))
        {
            settings.info_mode = mode;
        }
        settings
    }
}

fn enum_choice<T: Copy, const N: usize>(value: Real, choices: [T; N]) -> Option<T> {
    usize::try_from(value as i64)
        .ok()
        .and_then(|index| choices.get(index).copied())
}

const PROFILE_FORMAT: &str = "links-lab-profile";
const PROFILE_VERSION: i64 = 1;
/// Slots 1 to 8 of each club group: the group's shot-type slots, then the player's own presets.
/// Slot 0 is Stock.
pub const SLOTS_PER_GROUP: usize = 8;

/// A slot after Stock: the slot of a shot type the caddie plays (ADR 0050 of the reference), or
/// one of the player's own presets, by its place in `Profile::presets`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Shot(ShotKind),
    Preset(usize),
}

/// The player's profile: saved presets, the player's own Stock for each club, the shot-type slots
/// they tuned, the play settings, and where the range was left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub presets: Vec<Preset>,
    /// A club with no entry uses the built-in Stock.
    pub stock: BTreeMap<ClubId, Address>,
    /// The setup the player stored in a shot type's slot. A slot with no entry holds the caddie's
    /// own setup on the club's Stock.
    pub shots: BTreeMap<ShotKind, Address>,
    pub settings: PlaySettings,
    pub starter_choice_made: bool,
    pub range_choices: BTreeMap<String, i64>,
    pub problems: Vec<String>,
    /// The swing setup a session took with its command, for that session only: the profile file
    /// does not keep it. None until one is sent, which plays the meter.
    pub swing: Option<crate::console::swing_styles::SwingSetup>,
}

impl Profile {
    /// Slots 1 and on of a club group, in order: its shot-type slots, then the player's own
    /// presets.
    pub fn slots_for(&self, group: Group) -> Vec<Slot> {
        let mut slots: Vec<Slot> = plan::shot_slots(group)
            .iter()
            .map(|&kind| Slot::Shot(kind))
            .collect();
        for (index, preset) in self.presets.iter().enumerate() {
            if preset.group == group && slots.len() < SLOTS_PER_GROUP {
                slots.push(Slot::Preset(index));
            }
        }
        slots
    }

    /// The address a slot gives the club.
    pub fn slot_address(&self, club: ClubId, slot: Slot) -> Address {
        match slot {
            Slot::Shot(kind) => self.shot_for(kind, club),
            Slot::Preset(index) => Address::from_preset(club, &self.presets[index]),
        }
    }

    /// The setup in the shot type's slot for the club: the player's own if they tuned it, else
    /// the caddie's on the club's Stock.
    pub fn shot_for(&self, kind: ShotKind, club: ClubId) -> Address {
        self.shots.get(&kind).map_or_else(
            || plan::shot_setup(kind, club, self.stock_for(club)),
            |address| address.clone().fit(club),
        )
    }

    /// The slot of a club group that holds the shot type, or 0, Stock, which holds the full swing
    /// and the putt.
    pub fn slot_of(kind: ShotKind, group: Group) -> i64 {
        plan::shot_slots(group)
            .iter()
            .position(|&slot| slot == kind)
            .map_or(0, |index| index as i64 + 1)
    }

    /// The shot type whose slot in the group a preset of this name belongs in. The match ignores
    /// case and the spaces around the name.
    pub fn shot_named(group: Group, name: &str) -> Option<ShotKind> {
        let name = name.trim().to_lowercase();
        plan::shot_slots(group)
            .iter()
            .copied()
            .find(|kind| kind.label().to_lowercase() == name)
    }

    pub fn stock_for(&self, club: ClubId) -> Address {
        self.stock
            .get(&club)
            .map_or_else(|| Address::stock(club), |address| address.clone().fit(club))
    }

    pub fn to_dict(&self) -> Dict {
        let stock = self
            .stock
            .iter()
            .map(|(club, address)| (club.name().into(), Variant::Dict(address.to_dict())));
        let shots = self
            .shots
            .iter()
            .map(|(kind, address)| (kind.label().into(), Variant::Dict(address.to_dict())));
        let range = self
            .range_choices
            .iter()
            .map(|(name, &choice)| (name.as_str().into(), choice.into()));
        dictionary([
            ("format", PROFILE_FORMAT.into()),
            ("version", PROFILE_VERSION.into()),
            (
                "presets",
                Variant::Array(Array::new(
                    self.presets
                        .iter()
                        .map(|preset| Variant::Dict(preset.to_dict()))
                        .collect(),
                )),
            ),
            ("stock", Variant::Dict(Dict::new(stock.collect()))),
            ("shots", Variant::Dict(Dict::new(shots.collect()))),
            ("settings", Variant::Dict(self.settings.to_dict())),
            (
                "starter_choice_made",
                Variant::Bool(self.starter_choice_made),
            ),
            ("range", Variant::Dict(Dict::new(range.collect()))),
        ])
    }

    pub fn from_dict(dict: &Dict) -> Self {
        let mut profile = Self::default();
        if dict.get("format").and_then(Variant::as_str) != Some(PROFILE_FORMAT) {
            profile.problems.push("not a profile file".into());
            return profile;
        }
        let version = dict.get("version").and_then(number);
        if !version.is_some_and(|version| version == PROFILE_VERSION as Real) {
            profile
                .problems
                .push(format!("unsupported profile version {version:?}"));
            return profile;
        }

        match dict.get("presets") {
            Some(Variant::Array(presets)) => {
                for entry in &presets.items {
                    if let Some(preset) = entry.as_dict().and_then(Preset::from_dict) {
                        profile.presets.push(preset);
                    } else {
                        profile.problems.push("skipped an unreadable preset".into());
                    }
                }
            }
            Some(_) => profile.problems.push("presets: expected Array".into()),
            None => {}
        }
        if let Some(stock) = profile_section(dict, "stock", &mut profile.problems) {
            for (club, address) in stock.entries() {
                match (club.as_str().and_then(ClubId::from_name), address.as_dict()) {
                    (Some(club), Some(address)) => {
                        profile.stock.insert(club, Address::from_dict(address));
                    }
                    _ => profile
                        .problems
                        .push(format!("invalid Stock entry for {club:?}")),
                }
            }
        }
        if let Some(shots) = profile_section(dict, "shots", &mut profile.problems) {
            for (label, address) in shots.entries() {
                let kind = ShotKind::ALL
                    .into_iter()
                    .find(|kind| label.as_str() == Some(kind.label()))
                    .filter(|&kind| has_slot(kind));
                match (kind, address.as_dict()) {
                    (Some(kind), Some(address)) => {
                        profile.shots.insert(kind, Address::from_dict(address));
                    }
                    _ => profile
                        .problems
                        .push(format!("skipped the slot of unknown shot type {label:?}")),
                }
            }
        }
        profile.fill_shot_slots_by_name();
        if let Some(settings) = profile_section(dict, "settings", &mut profile.problems) {
            profile.settings = PlaySettings::from_dict(settings);
        }
        profile.starter_choice_made =
            matches!(dict.get("starter_choice_made"), Some(Variant::Bool(true)));
        if let Some(range) = profile_section(dict, "range", &mut profile.problems) {
            for (key, value) in range.entries() {
                if let (Some(key), Some(choice)) = (key.as_str(), choice_index(value)) {
                    profile.range_choices.insert(key.into(), choice);
                }
            }
        }
        profile
    }
}

impl Profile {
    /// A preset of the player's own named as a shot type fills that shot type's slot in its
    /// group, when the file stores none for it. Profiles from before the slots kept the short game
    /// as presets named so. A slot already stored keeps its setup, and the preset stays one of the
    /// player's own.
    fn fill_shot_slots_by_name(&mut self) {
        let mut kept = Vec::with_capacity(self.presets.len());
        for preset in std::mem::take(&mut self.presets) {
            match Self::shot_named(preset.group, &preset.name) {
                Some(kind) if !self.shots.contains_key(&kind) => {
                    self.shots.insert(kind, preset.address);
                }
                _ => kept.push(preset),
            }
        }
        self.presets = kept;
    }
}

fn has_slot(kind: ShotKind) -> bool {
    Group::ALL
        .into_iter()
        .any(|group| plan::shot_slots(group).contains(&kind))
}

fn profile_section<'a>(dict: &'a Dict, key: &str, problems: &mut Vec<String>) -> Option<&'a Dict> {
    let value = dict.get(key)?;
    let section = value.as_dict();
    if section.is_none() {
        problems.push(format!("{key}: expected Dictionary"));
    }
    section
}

fn choice_index(value: &Variant) -> Option<i64> {
    match value {
        Variant::Int(value) => Some(value.value()),
        Variant::Float(value) if value.value().is_finite() => Some(value.value() as i64),
        _ => None,
    }
}

fn number(value: &Variant) -> Option<Real> {
    match value {
        Variant::Int(value) => Some(value.value() as Real),
        Variant::Float(value) => Some(value.value()),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HoleSetup {
    pub course_id: String,
    pub course_revision: String,
    pub hole: i64,
    pub tee_id: String,
    pub pin_zone: String,
    pub cup_id: String,
    pub seed: Seed,
    pub wind_mps: Vec3,
    pub tee_time_s: Real,
    pub temperature_c: Real,
    pub pressure_pa: Real,
    pub humidity: Real,
    pub firmness: Real,
    pub moisture: Real,
    pub green_speed_m: Real,
    pub settings: PlaySettings,
    /// The generated round the hole is played in. None plays the constant conditions above.
    pub round: Option<RoundTerms>,
}

/// What a hole's generated round is: the request that gives its day, with the fingerprint of the
/// round it gave, and the generator version that made it. A record stores both, and the same
/// request, generator and course give the round again.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundTerms {
    pub request: RoundRequest,
    pub generator: String,
}

impl HoleSetup {
    /// A hole of a generated round: from `tee_id` to the round's pin, at the round's tee time, in
    /// the round's weather and on its ground. The round's seed is the hole's seed. The constant
    /// conditions keep their defaults, which a round's hole does not read.
    pub fn in_round(course: &Course, plan: &RoundPlan, hole: i64, tee_id: &str) -> Self {
        let request = plan.request();
        let pin = plan.pin(hole);
        Self {
            course_id: course.data().id.clone(),
            course_revision: course.revision().into(),
            hole,
            tee_id: tee_id.into(),
            pin_zone: pin.map_or_else(String::new, |pin| pin.zone_id.clone()),
            cup_id: pin.map_or_else(String::new, |pin| pin.cup_id.clone()),
            seed: Seed(request.seed),
            wind_mps: Vec3::ZERO,
            tee_time_s: plan.round().calendar.tee_time_s,
            temperature_c: 15.0,
            pressure_pa: 101_325.0,
            humidity: 0.5,
            firmness: 0.5,
            moisture: 0.3,
            green_speed_m: 3.05,
            settings: PlaySettings::default(),
            round: Some(RoundTerms {
                request,
                generator: plan.identity().generator_version.clone(),
            }),
        }
    }

    pub fn standard(course: &Course, hole: i64, seed: Seed) -> Self {
        let data = course.data();
        let zones = course.hole(hole).map_or(&[][..], |hole| &hole.pin_zones);
        let zone = zones
            .iter()
            .find(|zone| zone.position == "middle")
            .or_else(|| zones.first());
        let mut setup = Self {
            course_id: data.id.clone(),
            course_revision: course.revision().into(),
            hole,
            tee_id: "middle".into(),
            pin_zone: zone.map_or_else(String::new, |zone| zone.id.clone()),
            cup_id: zone
                .and_then(|zone| zone.cups.first())
                .map_or_else(String::new, |cup| cup.id.clone()),
            seed,
            wind_mps: Vec3::ZERO,
            tee_time_s: 9.0 * 3600.0,
            temperature_c: 15.0,
            pressure_pa: World::station_pressure_pa(data.climate.altitude_m.unwrap_or_default()),
            humidity: 0.5,
            firmness: 0.5,
            moisture: 0.3,
            green_speed_m: 3.05,
            settings: PlaySettings::default(),
            round: None,
        };
        for month in &data.climate.monthly {
            if month.month.is_some_and(|number| number as i64 == 7) {
                let [low, high] = month.temp_c.unwrap_or([15.0; 2]);
                setup.temperature_c = lerpf(low, high, 0.7);
                setup.humidity = month.humidity.unwrap_or(0.5);
                let from = deg_to_rad(month.wind_from_deg.unwrap_or_default());
                setup.wind_mps = Vec3::new(-fm::sin(from), 0.0, fm::cos(from))
                    * month.wind_mps.unwrap_or_default();
            }
        }
        if let Some([low, high]) = data
            .maintenance
            .everyday
            .as_ref()
            .and_then(|maintenance| maintenance.green_speed_m)
        {
            setup.green_speed_m = 0.5 * (low + high);
        }
        setup
    }

    pub fn tee<'a>(&self, course: &'a Course) -> Option<&'a Tee> {
        course
            .hole(self.hole)?
            .tees
            .iter()
            .find(|tee| tee.id == self.tee_id)
    }

    pub fn cup<'a>(&self, course: &'a Course) -> Option<&'a Cup> {
        course
            .hole(self.hole)?
            .pin_zones
            .iter()
            .find(|zone| zone.id == self.pin_zone)?
            .cups
            .iter()
            .find(|cup| cup.id == self.cup_id)
    }

    pub fn air(&self) -> ConstantAir {
        ConstantAir::new(AirSample {
            temperature_c: self.temperature_c,
            pressure_pa: self.pressure_pa,
            relative_humidity: self.humidity,
            mean_wind_mps: self.wind_mps,
            ..AirSample::default()
        })
    }

    pub fn world<'a>(&self, course: &'a Course, clock_s: Real) -> Option<World<'a>> {
        if course.revision() != self.course_revision || course.data().id != self.course_id {
            return None;
        }
        self.tee(course)?;
        let cup = self.cup(course)?.position;
        let ground = CourseGround::new(course, self.firmness, self.moisture, self.green_speed_m);
        Some(World::on_course(ground, self.air(), Some(cup), clock_s))
    }

    /// The setup dictionary in the record. Its enclosing record stores the revision and settings.
    pub fn to_dict(&self) -> Dict {
        let mut fields = vec![
            ("course_id", self.course_id.as_str().into()),
            ("hole", self.hole.into()),
            ("tee_id", self.tee_id.as_str().into()),
            ("pin_zone", self.pin_zone.as_str().into()),
            ("cup_id", self.cup_id.as_str().into()),
            ("seed", self.seed.0.into()),
            ("wind_mps", vector3(self.wind_mps)),
            ("tee_time_s", self.tee_time_s.into()),
            ("temperature_c", self.temperature_c.into()),
            ("pressure_pa", self.pressure_pa.into()),
            ("humidity", self.humidity.into()),
            ("firmness", self.firmness.into()),
            ("moisture", self.moisture.into()),
            ("green_speed_m", self.green_speed_m.into()),
        ];
        if let Some(round) = &self.round {
            fields.push(("round", round.request.to_variant()));
            fields.push(("generator", round.generator.as_str().into()));
        }
        dictionary(fields)
    }

    pub fn from_dict(
        dict: &Dict,
        course_revision: String,
        settings: PlaySettings,
    ) -> Result<Self, Error> {
        let fields = Fields::new(dict, "setup");
        Ok(Self {
            course_id: fields.string("course_id")?.into(),
            course_revision,
            hole: fields.integer("hole")?,
            tee_id: fields.string("tee_id")?.into(),
            pin_zone: fields.string("pin_zone")?.into(),
            cup_id: fields.string("cup_id")?.into(),
            seed: Seed(fields.integer("seed")?),
            wind_mps: fields.vector3("wind_mps")?,
            tee_time_s: fields.real("tee_time_s")?,
            temperature_c: fields.real("temperature_c")?,
            pressure_pa: fields.real("pressure_pa")?,
            humidity: fields.real("humidity")?,
            firmness: fields.real("firmness")?,
            moisture: fields.real("moisture")?,
            green_speed_m: fields.real("green_speed_m")?,
            settings,
            round: match dict.get("round") {
                None => None,
                Some(request) => Some(RoundTerms {
                    request: RoundRequest::from_variant(request, "setup.round")?,
                    generator: fields.string("generator")?.into(),
                }),
            },
        })
    }
}

pub(crate) fn dictionary<'a>(fields: impl IntoIterator<Item = (&'a str, Variant)>) -> Dict {
    Dict::new(
        fields
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}

pub(crate) fn vector3(point: Vec3) -> Variant {
    Variant::Vector3(Components {
        values: [point.x, point.y, point.z],
        width: FloatWidth::Double,
    })
}
