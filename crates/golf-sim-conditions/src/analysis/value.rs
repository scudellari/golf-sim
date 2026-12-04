//! The course analysis: what a course says about water, wind, shots and greens before any
//! weather. A value, read-only once built. Its bytes are the cache form: the Variant bytes of the
//! dictionary `to_variant` writes, which decode and encode again to the same bytes.
//!
//! An analysis holds for one course revision, one analysis version and one physics version,
//! because its test putts roll through the physics. It carries all three as its stamps, and a
//! reader refuses one whose stamps are not the ones it expects.

use std::fmt;

use golf_sim_base::{
    Error, Real, Vec2, Vec3,
    num::{fposmod, lerpf, smoothstep},
    variant::{self, Array, Components, Dict, FloatWidth, Variant},
};

use super::raster::{Raster, vector2};

/// The format name the bytes carry.
pub const FORMAT: &str = "links-lab-course-analysis";
/// Wind exposure is stored for this many compass directions.
pub const DIRECTIONS: usize = 16;
/// A sheltered wind holds up to the first height above the ground, and the open wind from the
/// second. Between them the two blend.
pub const SHELTER_FULL_BELOW_M: Real = 8.0;
pub const SHELTER_NONE_ABOVE_M: Real = 35.0;
/// Beyond a tile's edge its wind share fades to the next tile's, or to the open wind, over this
/// distance, so a ball that crosses an edge meets no step in the wind.
pub const EDGE_BLEND_M: Real = 50.0;

/// What an analysis was made for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamps {
    pub course_revision: String,
    /// The analysis version of the build that made it.
    pub version: String,
    /// The physics version its test putts rolled on.
    pub sim_version: String,
}

/// Why bytes are not an analysis the reader can use.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refusal {
    /// The bytes do not decode, or are not an analysis.
    Malformed(Error),
    Version {
        recorded: String,
        expected: String,
    },
    PhysicsVersion {
        recorded: String,
        expected: String,
    },
    CourseRevision {
        recorded: String,
        expected: String,
    },
    /// A tile without a raster for each of the DIRECTIONS.
    DamagedTile(i64),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(error) => write!(f, "the bytes are not a course analysis: {error}"),
            Self::Version { recorded, expected } => write!(
                f,
                "the analysis has version {recorded}, and the reader expects {expected}"
            ),
            Self::PhysicsVersion { recorded, expected } => write!(
                f,
                "the analysis rolled its test putts on physics version {recorded}, and the reader expects {expected}"
            ),
            Self::CourseRevision { recorded, expected } => write!(
                f,
                "the analysis is of course revision {recorded}, not {expected}"
            ),
            Self::DamagedTile(tile) => write!(f, "the analysis of tile {tile} is damaged"),
        }
    }
}

impl std::error::Error for Refusal {}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Self::Malformed(error)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CourseAnalysis {
    pub stamps: Stamps,
    /// The course's material count. A zone is one material on one tile.
    pub material_count: i64,
    /// One for each terrain tile of the course, in the course's order.
    pub areas: Vec<Area>,
    pub landing_zones: Vec<LandingZone>,
    pub greens: Vec<GreenSurface>,
}

/// The terrain layers of one baked tile.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub tile: i64,
    /// The hole the tile was baked for.
    pub hole: i64,
    /// The tile's plan rectangle: position and size.
    pub span: [Real; 4],
    /// Square metres of each material on the tile, by material index.
    pub material_area_m2: Vec<Real>,
    /// The ground that drains through each node, how far each node lies below its depression's
    /// rim, and the wetness index of both.
    pub flow_area_m2: Raster,
    pub depth_m: Raster,
    pub wetness: Raster,
    pub low_spots: Vec<LowSpot>,
    pub seeps: Vec<Seep>,
    /// Ground heights, and the share of the open wind for each of the DIRECTIONS.
    pub ground_m: Raster,
    pub open: Box<[Raster; DIRECTIONS]>,
    pub sheltered: Box<[Raster; DIRECTIONS]>,
}

/// A closed depression, where a puddle can form.
#[derive(Clone, Debug, PartialEq)]
pub struct LowSpot {
    pub hole: i64,
    /// The course material most of it lies on.
    pub material: i64,
    pub centre: Vec2,
    pub max_depth_m: Real,
    pub area_m2: Real,
    pub catchment_m2: Real,
    /// Its ground as plan points, deepest first, with each point's depth below the rim.
    pub points: Vec<Vec2>,
    pub depths_m: Vec<Real>,
    pub cell_m: Real,
    /// How far its centre lies from the hole's play line. Infinite on a tile with no hole.
    pub play_distance_m: Real,
}

/// A spot on a drainage line where much ground drains across a gentle slope.
#[derive(Clone, Debug, PartialEq)]
pub struct Seep {
    pub hole: i64,
    pub material: i64,
    pub centre: Vec2,
    pub wetness: Real,
    pub catchment_m2: Real,
}

/// Where shots from one tee come down, or are played from. The bytes hold it as its index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneKind {
    /// The teeing area of a hole whose tee shot is an iron, which takes a divot there.
    Tee = 0,
    Drive = 1,
    Layup = 2,
    Approach = 3,
}

impl ZoneKind {
    const ALL: [Self; 4] = [Self::Tee, Self::Drive, Self::Layup, Self::Approach];
}

/// Shots from one tee as a spread around a centre.
#[derive(Clone, Debug, PartialEq)]
pub struct LandingZone {
    pub hole: i64,
    pub tee_id: String,
    pub kind: ZoneKind,
    pub centre: Vec2,
    /// Unit vector of the play line at the centre.
    pub along: Vec2,
    /// One standard deviation of the spread along the line and across it.
    pub sd_along_m: Real,
    pub sd_across_m: Real,
    /// The share of the hole's play that uses this tee.
    pub share: Real,
    /// Square metres of fairway and first cut within the zone's reach.
    pub fairway_m2: Real,
}

impl LandingZone {
    /// How many standard deviations from its centre a zone reaches, along the line and across it.
    pub const REACH_SD: Real = 1.5;

    fn across(&self) -> Vec2 {
        Vec2::new(-self.along.y, self.along.x)
    }

    /// True when a plan point lies within the zone's reach.
    pub fn reaches(&self, p: Vec2) -> bool {
        let d = p - self.centre;
        d.dot(self.along).abs() <= Self::REACH_SD * self.sd_along_m
            && d.dot(self.across()).abs() <= Self::REACH_SD * self.sd_across_m
    }

    /// The plan point `offset` standard deviations from the centre: x along the line, y across.
    pub fn point(&self, offset: Vec2) -> Vec2 {
        let along = self.along * (offset.x * self.sd_along_m);
        let across = self.across() * (offset.y * self.sd_across_m);
        Vec2::new(
            self.centre.x + along.x + across.x,
            self.centre.y + along.y + across.y,
        )
    }

    /// How many standard deviations a plan point lies from the centre.
    pub fn distance(&self, p: Vec2) -> Real {
        let d = p - self.centre;
        Vec2::new(
            d.dot(self.along) / self.sd_along_m,
            d.dot(self.across()) / self.sd_across_m,
        )
        .length()
    }
}

/// The slope of a green, and what each authored cup can take.
#[derive(Clone, Debug, PartialEq)]
pub struct GreenSurface {
    pub hole: i64,
    /// Rise over run at each node.
    pub slope: Raster,
    pub cups: Vec<CupSurface>,
}

impl GreenSurface {
    pub fn cup(&self, zone_id: &str, cup_id: &str) -> Option<&CupSurface> {
        self.cups
            .iter()
            .find(|cup| cup.zone_id == zone_id && cup.cup_id == cup_id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CupSurface {
    pub zone_id: String,
    pub cup_id: String,
    pub position: Vec3,
    /// The steepest slope within a metre of the cup, as rise over run.
    pub grade: Real,
    /// The fastest stimpmeter reading in metres at which a putt that dies at the hole still
    /// stops near it. 0 when no speed holds.
    pub holding_speed_m: Real,
}

impl CourseAnalysis {
    /// Parses bytes that `to_bytes` or the reference wrote, and refuses them unless their stamps
    /// are `expected`.
    pub fn from_bytes(bytes: &[u8], expected: &Stamps) -> Result<Self, Refusal> {
        Self::from_variant(&variant::decode(bytes)?, expected)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        variant::encode(&self.to_variant())
    }

    pub fn from_variant(value: &Variant, expected: &Stamps) -> Result<Self, Refusal> {
        let data = Fields::of(value, "analysis")?;
        if data.string("format")? != FORMAT {
            return Err(data.invalid("format", "not a course analysis").into());
        }
        let stamps = Stamps {
            course_revision: data.string("course_revision")?.into(),
            version: data.string("version")?.into(),
            sim_version: data.string("sim_version")?.into(),
        };
        stamps.check(expected)?;
        let material_count = data.int("material_count")?;
        if material_count < 1 {
            return Err(data
                .invalid("material_count", "expected at least one material")
                .into());
        }
        let areas = data
            .list("areas")?
            .iter()
            .map(Area::read)
            .collect::<Result<_, _>>()?;
        Ok(Self {
            stamps,
            material_count,
            areas,
            landing_zones: read_all(&data, "landing_zones", LandingZone::read)?,
            greens: read_all(&data, "greens", GreenSurface::read)?,
        })
    }

    pub fn to_variant(&self) -> Variant {
        dict(vec![
            ("format", FORMAT.into()),
            ("version", self.stamps.version.as_str().into()),
            ("sim_version", self.stamps.sim_version.as_str().into()),
            (
                "course_revision",
                self.stamps.course_revision.as_str().into(),
            ),
            ("material_count", self.material_count.into()),
            ("areas", list(self.areas.iter().map(Area::to_variant))),
            (
                "landing_zones",
                list(self.landing_zones.iter().map(LandingZone::to_variant)),
            ),
            (
                "greens",
                list(self.greens.iter().map(GreenSurface::to_variant)),
            ),
        ])
    }

    /// The area whose tile holds `p`.
    pub fn area_at(&self, p: Vec2) -> Option<&Area> {
        self.areas.iter().find(|area| area.has_point(p))
    }

    pub fn zone_count(&self) -> i64 {
        self.areas.len() as i64 * self.material_count
    }

    /// The zone of a material on a tile. Moisture and firmness hold one value for each zone.
    pub fn zone(&self, tile: i64, material: i64) -> i64 {
        tile * self.material_count + material
    }

    pub fn zone_material(&self, zone: i64) -> i64 {
        zone.rem_euclid(self.material_count)
    }

    fn zone_area(&self, zone: i64) -> Option<&Area> {
        self.areas
            .get(usize::try_from(zone.div_euclid(self.material_count)).ok()?)
    }

    pub fn zone_hole(&self, zone: i64) -> Option<i64> {
        self.zone_area(zone).map(|area| area.hole)
    }

    pub fn zone_area_m2(&self, zone: i64) -> Option<Real> {
        let material = usize::try_from(self.zone_material(zone)).ok()?;
        self.zone_area(zone)?
            .material_area_m2
            .get(material)
            .copied()
    }

    pub fn green(&self, hole: i64) -> Option<&GreenSurface> {
        self.greens.iter().find(|green| green.hole == hole)
    }

    pub fn landing_zones_of(&self, hole: i64) -> impl Iterator<Item = &LandingZone> {
        self.landing_zones
            .iter()
            .filter(move |zone| zone.hole == hole)
    }

    /// The share of the open wind at a world position, for wind from compass bearing `from_rad`.
    /// Near the ground the trees upwind count; high above them only the terrain does. Each tile's
    /// share holds on the tile and fades over EDGE_BLEND_M beyond its edge, into the share of the
    /// tile there, or into the open wind where no ground is analysed.
    pub fn wind_share(&self, position: Vec3, from_rad: Real) -> Real {
        let p = Vec2::new(position.x, position.z);
        let directions = DIRECTIONS as Real;
        let sector = fposmod(from_rad / std::f64::consts::TAU * directions, directions);
        // fposmod gives exactly DIRECTIONS for a tiny negative bearing, where t = 1 makes the
        // clamped sector and the next one, sector 0, the same direction.
        let k = (sector as usize).min(DIRECTIONS - 1);
        let next = (k + 1) % DIRECTIONS;
        let t = sector - k as Real;
        let mut weights = 0.0;
        let mut shares = 0.0;
        for area in &self.areas {
            let [x, y, width, height] = area.span;
            let beyond = Vec2::new(
                (x - p.x).max(p.x - (x + width)).max(0.0),
                (y - p.y).max(p.y - (y + height)).max(0.0),
            )
            .length();
            if beyond >= EDGE_BLEND_M {
                continue;
            }
            let weight = 1.0 - smoothstep(0.0, EDGE_BLEND_M, beyond);
            let mut share = lerpf(area.open[k].sample(p), area.open[next].sample(p), t);
            let above = position.y - area.ground_m.sample(p);
            if above < SHELTER_NONE_ABOVE_M {
                let under = lerpf(
                    area.sheltered[k].sample(p),
                    area.sheltered[next].sample(p),
                    t,
                );
                share = lerpf(
                    under,
                    share,
                    smoothstep(SHELTER_FULL_BELOW_M, SHELTER_NONE_ABOVE_M, above),
                );
            }
            weights += weight;
            shares += weight * share;
        }
        // Where the tiles' weights do not add up to 1, the open wind takes the rest.
        (shares + (1.0 - weights).max(0.0)) / weights.max(1.0)
    }

    /// The largest share of the open wind anywhere on the analysed ground, in any wind: 1 on
    /// level land, and more where a crest speeds the wind up.
    pub fn most_wind_share(&self) -> Real {
        self.areas
            .iter()
            .flat_map(|area| area.open.iter())
            .flat_map(|raster| &raster.values)
            .fold(1.0, |most, &value| Real::max(most, value))
    }
}

impl Stamps {
    /// Refuses stamps that are not `expected`, naming the first that differs.
    pub fn check(&self, expected: &Stamps) -> Result<(), Refusal> {
        let differs = |recorded: &String, wanted: &String| {
            (recorded != wanted).then(|| (recorded.clone(), wanted.clone()))
        };
        if let Some((recorded, expected)) = differs(&self.version, &expected.version) {
            return Err(Refusal::Version { recorded, expected });
        }
        if let Some((recorded, expected)) = differs(&self.sim_version, &expected.sim_version) {
            return Err(Refusal::PhysicsVersion { recorded, expected });
        }
        if let Some((recorded, expected)) =
            differs(&self.course_revision, &expected.course_revision)
        {
            return Err(Refusal::CourseRevision { recorded, expected });
        }
        Ok(())
    }
}

impl Area {
    /// The engine's half-open rectangle test, on the tile's span.
    fn has_point(&self, p: Vec2) -> bool {
        let [x, y, width, height] = self.span;
        p.x >= x && p.y >= y && p.x < x + width && p.y < y + height
    }

    fn read(data: &Fields<'_>) -> Result<Self, Refusal> {
        let tile = data.int("tile")?;
        let directions = |key: &str| -> Result<Box<[Raster; DIRECTIONS]>, Refusal> {
            data.rasters(key)?
                .into_boxed_slice()
                .try_into()
                .map_err(|_| Refusal::DamagedTile(tile))
        };
        Ok(Self {
            tile,
            hole: data.int("hole")?,
            span: data.rect("span")?,
            material_area_m2: data.singles("material_area_m2")?,
            flow_area_m2: data.raster("flow_area_m2")?,
            depth_m: data.raster("depth_m")?,
            wetness: data.raster("wetness")?,
            low_spots: read_all(data, "low_spots", LowSpot::read)?,
            seeps: read_all(data, "seeps", Seep::read)?,
            ground_m: data.raster("ground_m")?,
            open: directions("open")?,
            sheltered: directions("sheltered")?,
        })
    }

    fn to_variant(&self) -> Variant {
        dict(vec![
            ("tile", self.tile.into()),
            ("hole", self.hole.into()),
            (
                "span",
                Variant::Rect2(Components {
                    values: self.span,
                    width: FloatWidth::Single,
                }),
            ),
            (
                "material_area_m2",
                Variant::PackedFloat32Array(self.material_area_m2.clone()),
            ),
            ("flow_area_m2", self.flow_area_m2.to_variant()),
            ("depth_m", self.depth_m.to_variant()),
            ("wetness", self.wetness.to_variant()),
            (
                "low_spots",
                list(self.low_spots.iter().map(LowSpot::to_variant)),
            ),
            ("seeps", list(self.seeps.iter().map(Seep::to_variant))),
            ("ground_m", self.ground_m.to_variant()),
            ("open", list(self.open.iter().map(Raster::to_variant))),
            (
                "sheltered",
                list(self.sheltered.iter().map(Raster::to_variant)),
            ),
        ])
    }
}

impl LowSpot {
    fn read(data: &Fields<'_>) -> Result<Self, Error> {
        Ok(Self {
            hole: data.int("hole")?,
            material: data.int("material")?,
            centre: data.vec2("centre")?,
            max_depth_m: data.real("max_depth_m")?,
            area_m2: data.real("area_m2")?,
            catchment_m2: data.real("catchment_m2")?,
            points: data.points("points")?,
            depths_m: data.singles("depths_m")?,
            cell_m: data.real("cell_m")?,
            play_distance_m: data.real("play_distance_m")?,
        })
    }

    fn to_variant(&self) -> Variant {
        dict(vec![
            ("hole", self.hole.into()),
            ("material", self.material.into()),
            ("centre", vector2(self.centre)),
            ("max_depth_m", self.max_depth_m.into()),
            ("area_m2", self.area_m2.into()),
            ("catchment_m2", self.catchment_m2.into()),
            (
                "points",
                Variant::PackedVector2Array(Components {
                    values: self.points.iter().map(|p| [p.x, p.y]).collect(),
                    width: FloatWidth::Single,
                }),
            ),
            (
                "depths_m",
                Variant::PackedFloat32Array(self.depths_m.clone()),
            ),
            ("cell_m", self.cell_m.into()),
            ("play_distance_m", self.play_distance_m.into()),
        ])
    }
}

impl Seep {
    fn read(data: &Fields<'_>) -> Result<Self, Error> {
        Ok(Self {
            hole: data.int("hole")?,
            material: data.int("material")?,
            centre: data.vec2("centre")?,
            wetness: data.real("wetness")?,
            catchment_m2: data.real("catchment_m2")?,
        })
    }

    fn to_variant(&self) -> Variant {
        dict(vec![
            ("hole", self.hole.into()),
            ("material", self.material.into()),
            ("centre", vector2(self.centre)),
            ("wetness", self.wetness.into()),
            ("catchment_m2", self.catchment_m2.into()),
        ])
    }
}

impl LandingZone {
    fn read(data: &Fields<'_>) -> Result<Self, Error> {
        let index = data.int("kind")?;
        let kind = usize::try_from(index)
            .ok()
            .and_then(|index| ZoneKind::ALL.get(index).copied())
            .ok_or_else(|| data.invalid("kind", "not a landing zone kind"))?;
        Ok(Self {
            hole: data.int("hole")?,
            tee_id: data.string("tee_id")?.into(),
            kind,
            centre: data.vec2("centre")?,
            along: data.vec2("along")?,
            sd_along_m: data.real("sd_along_m")?,
            sd_across_m: data.real("sd_across_m")?,
            share: data.real("share")?,
            fairway_m2: data.real("fairway_m2")?,
        })
    }

    fn to_variant(&self) -> Variant {
        let kind = self.kind as i64;
        dict(vec![
            ("hole", self.hole.into()),
            ("tee_id", self.tee_id.as_str().into()),
            ("kind", kind.into()),
            ("centre", vector2(self.centre)),
            ("along", vector2(self.along)),
            ("sd_along_m", self.sd_along_m.into()),
            ("sd_across_m", self.sd_across_m.into()),
            ("share", self.share.into()),
            ("fairway_m2", self.fairway_m2.into()),
        ])
    }
}

impl GreenSurface {
    fn read(data: &Fields<'_>) -> Result<Self, Error> {
        Ok(Self {
            hole: data.int("hole")?,
            slope: data.raster("slope")?,
            cups: read_all(data, "cups", CupSurface::read)?,
        })
    }

    fn to_variant(&self) -> Variant {
        dict(vec![
            ("hole", self.hole.into()),
            ("slope", self.slope.to_variant()),
            ("cups", list(self.cups.iter().map(CupSurface::to_variant))),
        ])
    }
}

impl CupSurface {
    fn read(data: &Fields<'_>) -> Result<Self, Error> {
        Ok(Self {
            zone_id: data.string("zone_id")?.into(),
            cup_id: data.string("cup_id")?.into(),
            position: data.vec3("position")?,
            grade: data.real("grade")?,
            holding_speed_m: data.real("holding_speed_m")?,
        })
    }

    fn to_variant(&self) -> Variant {
        let p = self.position;
        dict(vec![
            ("zone_id", self.zone_id.as_str().into()),
            ("cup_id", self.cup_id.as_str().into()),
            (
                "position",
                Variant::Vector3(Components {
                    values: [p.x, p.y, p.z],
                    width: FloatWidth::Single,
                }),
            ),
            ("grade", self.grade.into()),
            ("holding_speed_m", self.holding_speed_m.into()),
        ])
    }
}

fn dict(entries: Vec<(&str, Variant)>) -> Variant {
    Variant::Dict(Dict::new(
        entries
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    ))
}

fn list(items: impl Iterator<Item = Variant>) -> Variant {
    Variant::Array(Array::new(items.collect()))
}

fn read_all<T>(
    data: &Fields<'_>,
    key: &str,
    read: fn(&Fields<'_>) -> Result<T, Error>,
) -> Result<Vec<T>, Error> {
    data.list(key)?.iter().map(read).collect()
}

/// A dictionary of the bytes, with the path of each value it hands out for errors.
struct Fields<'a> {
    dict: &'a Dict,
    path: String,
}

impl<'a> Fields<'a> {
    fn of(value: &'a Variant, path: &str) -> Result<Self, Error> {
        let dict = value.as_dict().ok_or_else(|| Error::WrongType {
            path: path.into(),
            expected: "Dictionary",
        })?;
        Ok(Self {
            dict,
            path: path.into(),
        })
    }

    fn path_to(&self, key: &str) -> String {
        format!("{}.{key}", self.path)
    }

    fn invalid(&self, key: &str, message: &str) -> Error {
        Error::Malformed {
            path: self.path_to(key),
            message: message.into(),
        }
    }

    fn get(&self, key: &str) -> Result<&'a Variant, Error> {
        self.dict.get(key).ok_or_else(|| Error::MissingKey {
            path: self.path_to(key),
        })
    }

    fn wrong(&self, key: &str, expected: &'static str) -> Error {
        Error::WrongType {
            path: self.path_to(key),
            expected,
        }
    }

    fn int(&self, key: &str) -> Result<i64, Error> {
        match self.get(key)? {
            Variant::Int(value) => Ok(value.value()),
            _ => Err(self.wrong(key, "int")),
        }
    }

    fn real(&self, key: &str) -> Result<Real, Error> {
        match self.get(key)? {
            Variant::Float(value) => Ok(value.value()),
            _ => Err(self.wrong(key, "float")),
        }
    }

    fn string(&self, key: &str) -> Result<&'a str, Error> {
        match self.get(key)? {
            Variant::String(value) => Ok(value),
            _ => Err(self.wrong(key, "String")),
        }
    }

    fn vec2(&self, key: &str) -> Result<Vec2, Error> {
        match self.get(key)? {
            Variant::Vector2(Components {
                values: [x, y],
                width: FloatWidth::Single,
            }) => Ok(Vec2::new(*x, *y)),
            _ => Err(self.wrong(key, "Vector2")),
        }
    }

    fn vec3(&self, key: &str) -> Result<Vec3, Error> {
        match self.get(key)? {
            Variant::Vector3(Components {
                values: [x, y, z],
                width: FloatWidth::Single,
            }) => Ok(Vec3::new(*x, *y, *z)),
            _ => Err(self.wrong(key, "Vector3")),
        }
    }

    fn rect(&self, key: &str) -> Result<[Real; 4], Error> {
        match self.get(key)? {
            Variant::Rect2(Components {
                values,
                width: FloatWidth::Single,
            }) => Ok(*values),
            _ => Err(self.wrong(key, "Rect2")),
        }
    }

    fn singles(&self, key: &str) -> Result<Vec<Real>, Error> {
        match self.get(key)? {
            Variant::PackedFloat32Array(values) => Ok(values.clone()),
            _ => Err(self.wrong(key, "PackedFloat32Array")),
        }
    }

    fn points(&self, key: &str) -> Result<Vec<Vec2>, Error> {
        match self.get(key)? {
            Variant::PackedVector2Array(Components {
                values,
                width: FloatWidth::Single,
            }) => Ok(values.iter().map(|&[x, y]| Vec2::new(x, y)).collect()),
            _ => Err(self.wrong(key, "PackedVector2Array")),
        }
    }

    fn raster(&self, key: &str) -> Result<Raster, Error> {
        Raster::from_variant(self.get(key)?, &self.path_to(key))
    }

    fn rasters(&self, key: &str) -> Result<Vec<Raster>, Error> {
        let Variant::Array(items) = self.get(key)? else {
            return Err(self.wrong(key, "Array"));
        };
        items
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| Raster::from_variant(item, &format!("{}[{i}]", self.path_to(key))))
            .collect()
    }

    fn list(&self, key: &str) -> Result<Vec<Fields<'a>>, Error> {
        let Variant::Array(items) = self.get(key)? else {
            return Err(self.wrong(key, "Array"));
        };
        items
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| Fields::of(item, &format!("{}[{i}]", self.path_to(key))))
            .collect()
    }
}
