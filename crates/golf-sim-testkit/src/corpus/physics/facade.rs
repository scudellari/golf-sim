use golf_sim_base::{
    ClubId, Real, Surface, Vec2, Vec3,
    digest::object,
    fm,
    geometry::is_point_in_polygon,
    trace::{NoProbe, Probe},
    variant::{Array, Components, Dict, FloatWidth, Variant},
};
use golf_sim_course::course::{Course, LegalKind, Tree, Wall};
use golf_sim_physics::{
    facade as sim,
    plane::{ConstantAir, PlaneGround},
    samplers::{AirSample, GroundSample, GroundSampler, ZoneCrossing, is_long_grass},
    values::{
        BallSpec, ClubCategory, ClubSpec, Contact, Cup, Delivery, Launch, LaunchReadout, Lie,
        ObstacleHit, ObstacleKind, ShotRequest, ShotResult, Zone,
    },
};

const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);

fn vector(point: Vec3) -> Variant {
    Variant::Vector3(Components {
        values: [point.x, point.y, point.z],
        width: FloatWidth::Double,
    })
}

fn array(items: impl IntoIterator<Item = Variant>) -> Variant {
    Variant::Array(Array::new(items.into_iter().collect()))
}

macro_rules! record {
    ($($key:ident: $value:expr),+ $(,)?) => {
        object([$( (stringify!($key), ($value).into()) ),+])
    };
}

pub fn shot_snapshot(result: &ShotResult) -> Variant {
    record! {
        launch: result.launch.map_or(Variant::Nil, launch_snapshot),
        times: Variant::PackedFloat64Array(result.times.clone()),
        positions: Variant::PackedVector3Array(Components {
            values: result.positions.iter().map(|p| [p.x, p.y, p.z]).collect(),
            width: FloatWidth::Double,
        }),
        events: array(result.events.iter().map(|event| record! {
            kind: event.kind as i64,
            time_s: event.time_s,
            position: vector(event.position),
            velocity: vector(event.velocity),
            spin: vector(event.spin),
            surface: event.surface as i64,
            zone: event.zone as i64,
        })),
        touchdowns: array(result.touchdowns.iter().map(|touchdown| record! {
            time_s: touchdown.time_s,
            position: vector(touchdown.position),
            contact_point: vector(touchdown.contact_point),
            velocity: vector(touchdown.velocity),
            depth_m: touchdown.depth_m,
            surface: touchdown.surface as i64,
        })),
        end_reason: result.end_reason as i64,
        rest_position: vector(result.rest_position),
        rest_surface: result.rest_surface as i64,
        embedded: Variant::Bool(result.embedded),
    }
}

fn launch_snapshot(launch: Launch) -> Variant {
    let readout = launch.readout;
    let absent = Vec3::new(Real::INFINITY, Real::INFINITY, Real::INFINITY);
    record! {
        position: vector(launch.position),
        velocity: vector(launch.velocity),
        spin: vector(launch.spin),
        aim: vector(launch.aim),
        ball_speed_mps: readout.ball_speed_mps,
        launch_angle_rad: readout.launch_angle_rad,
        launch_direction_rad: readout.launch_direction_rad,
        spin_rate_rad_s: readout.spin_rate_rad_s,
        spin_axis_rad: readout.spin_axis_rad,
        club_speed_mps: launch.club_speed_mps,
        club_speed_at_ball_mps: launch.club_speed_at_ball_mps,
        smash_factor: launch.smash_factor,
        club_path_rad: launch.club_path_rad,
        attack_angle_rad: launch.attack_angle_rad,
        face_angle_rad: launch.face_angle_rad,
        dynamic_loft_rad: launch.dynamic_loft_rad,
        face_to_path_rad: launch.face_to_path_rad,
        spin_loft_rad: launch.spin_loft_rad,
        valid: Variant::Bool(launch.valid),
        contact: launch.contact as i64,
        strike_toe_m: launch.strike_toe_m,
        strike_up_m: launch.strike_up_m,
        low_point_ahead_m: launch.low_point_ahead_m,
        low_point_height_m: launch.low_point_height_m,
        turf_entry_behind_m: launch.turf_entry_behind_m,
        turf_contact_start: vector(launch.turf_contact_start.unwrap_or(absent)),
        turf_contact_end: vector(launch.turf_contact_end.unwrap_or(absent)),
        turf_contact_depth_m: launch.turf_contact_depth_m,
        interference: launch.interference,
        ball_temperature_c: launch.ball_temperature_c,
    }
}

// Keep the sampler used to port these fixtures so its zones and solids remain comparable.
struct CourseGround<'a> {
    course: &'a Course,
    firmness: Real,
    moisture: Real,
    green_speed_m: Real,
    zones: Vec<(Zone, Vec<Vec2>)>,
}

impl<'a> CourseGround<'a> {
    fn new(course: &'a Course, firmness: Real, moisture: Real, green_speed_m: Real) -> Self {
        let data = course.data();
        let grids = data
            .surface_tiles
            .iter()
            .chain(data.property.iter().map(|p| &p.surface));
        let mut zones = grids
            .map(|grid| {
                let frame = grid.frame();
                let min = frame.origin;
                let max = frame.span_end();
                (
                    Zone::InPlay,
                    vec![min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)],
                )
            })
            .collect::<Vec<_>>();
        for (legal, zone) in [
            (LegalKind::PenaltyArea, Zone::PenaltyArea),
            (LegalKind::OutOfBounds, Zone::OutOfBounds),
        ] {
            zones.extend(
                data.regions
                    .iter()
                    .filter(|region| region.legal == legal)
                    .map(|region| (zone, region.polygon.clone())),
            );
        }
        Self {
            course,
            firmness,
            moisture,
            green_speed_m,
            zones,
        }
    }
}

impl GroundSampler for CourseGround<'_> {
    fn sample_ground(&self, x: Real, z: Real) -> GroundSample {
        let point = Vec2::new(x, z);
        let split = self.course.ground_split_at(point);
        let mut sample = GroundSample {
            height_m: split.height(),
            normal: Vec3::new(-split.slope.x, 1.0, -split.slope.y).normalized(),
            surface: Surface::Rough,
            firmness: self.firmness,
            moisture: self.moisture,
            ..GroundSample::default()
        };
        if let Some((_, grid)) = self.course.surface_at(point) {
            #[allow(
                clippy::indexing_slicing,
                reason = "preflight bounds the recorded enum codes and checks the row shape"
            )]
            let material = &self.course.data().materials[usize::from(grid.material_at(point).0)];
            sample.surface = material.kind;
            if is_long_grass(material.kind) {
                sample.grass_height_m = material.grass_height_m * grid.stand_at(point);
                sample.grass_density = material.grass_density;
            }
            if matches!(material.kind, Surface::Green | Surface::Fringe) {
                sample.green_speed_m = self.green_speed_m;
            }
        }
        sample
    }

    fn sample_strike_ground(&self, x: Real, z: Real, lie_surface: Surface) -> GroundSample {
        let mut sample = self.sample_ground(x, z);
        if !is_long_grass(lie_surface) {
            sample.grass_density = -1.0;
        }
        sample
    }

    fn maximum_grade(&self) -> Real {
        self.course.maximum_grade()
    }

    fn obstacle_hit(&self, from: Vec3, to: Vec3, radius: Real) -> Option<ObstacleHit> {
        let course = self.course.data();
        course
            .trees
            .instances
            .iter()
            .filter_map(|tree| hit_tree(tree, from, to, radius))
            .chain(course.walls.iter().flat_map(|wall| {
                wall.base.windows(2).filter_map(move |segment| {
                    #[allow(
                        clippy::indexing_slicing,
                        reason = "preflight bounds the recorded enum codes and checks the row shape"
                    )]
                    hit_wall(wall, segment[0], segment[1], from, to, radius)
                })
            }))
            .min_by(|a, b| a.fraction.total_cmp(&b.fraction))
    }

    fn canopy_density(&self, at: Vec3) -> Real {
        self.course
            .data()
            .trees
            .instances
            .iter()
            .filter(|tree| {
                let offset = at - tree.base;
                if !(tree.crown_base_m..=tree.height_m).contains(&offset.y) {
                    return false;
                }
                let height = tree.height_m - tree.crown_base_m;
                let horizontal = horizontal(offset).length() / tree.crown_radius_m;
                if tree.cone {
                    horizontal <= (tree.height_m - offset.y) / height
                } else {
                    let vertical = 2.0 * (offset.y - tree.crown_base_m) / height - 1.0;
                    horizontal * horizontal + vertical * vertical <= 1.0
                }
            })
            .fold(0.0, |density, tree| density.max(tree.density))
    }

    fn has_zones(&self) -> bool {
        true
    }

    fn zone_at(&self, at: Vec3) -> Zone {
        self.zones
            .iter()
            .rev()
            .find(|(_, polygon)| is_point_in_polygon(horizontal(at), polygon))
            .map_or(Zone::OutOfBounds, |(zone, _)| *zone)
    }

    fn crossings(&self, from: Vec3, to: Vec3, from_zone: Zone, out: &mut Vec<ZoneCrossing>) {
        out.clear();
        let start = horizontal(from);
        let delta = horizontal(to) - start;
        let length = delta.length();
        if length == 0.0 {
            return;
        }
        let mut hits = Vec::new();
        for (_, polygon) in &self.zones {
            for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
                let edge = b - a;
                let denominator = delta.cross(edge);
                if denominator == 0.0 {
                    continue;
                }
                let offset = a - start;
                let fraction = offset.cross(edge) / denominator;
                let along_edge = offset.cross(delta) / denominator;
                if fraction > 0.0 && fraction <= 1.0 && (-1e-9..=1.0 + 1e-9).contains(&along_edge) {
                    hits.push(fraction);
                }
            }
        }
        hits.sort_unstable_by(Real::total_cmp);
        let merge = 1e-6 / length;
        let mut zone = from_zone;
        let mut remaining = hits.as_slice();
        while let Some(&at) = remaining.first() {
            let next = remaining.partition_point(|&f| f - at < merge);
            #[allow(
                clippy::indexing_slicing,
                reason = "preflight bounds the recorded enum codes and checks the row shape"
            )]
            let () = remaining = &remaining[next..];
            let distance = (remaining.first().copied().unwrap_or(1.0) - at) * 0.5;
            let point = start.lerp(
                horizontal(to),
                at + if distance * 2.0 < merge {
                    merge
                } else {
                    distance
                },
            );
            let entered = self.zone_at(Vec3::new(point.x, 0.0, point.y));
            if entered != zone {
                out.push(ZoneCrossing {
                    fraction: at,
                    zone: entered,
                });
                zone = entered;
            }
        }
    }
}

fn horizontal(vector: Vec3) -> Vec2 {
    Vec2::new(vector.x, vector.z)
}

fn hit_tree(tree: &Tree, from: Vec3, to: Vec3, radius: Real) -> Option<ObstacleHit> {
    let origin = horizontal(from - tree.base);
    let delta = horizontal(to - from);
    let inflated = tree.trunk_radius_m + radius;
    let a = delta.length_squared();
    let b = origin.dot(delta);
    let c = origin.length_squared() - inflated * inflated;
    let discriminant = b * b - a * c;
    if a < 1e-12 || c < 0.0 || discriminant < 0.0 {
        return None;
    }
    let fraction = (-b - fm::sqrt(discriminant)) / a;
    let point = from.lerp(to, fraction);
    let height = if tree.cone {
        tree.height_m
    } else {
        (tree.height_m + tree.crown_base_m) * 0.5
    };
    if !(0.0..=1.0).contains(&fraction)
        || !(tree.base.y - radius..=tree.base.y + height).contains(&point.y)
    {
        return None;
    }
    let direction = horizontal(point - tree.base).normalized();
    Some(ObstacleHit {
        kind: ObstacleKind::Trunk,
        point,
        normal: Vec3::new(direction.x, 0.0, direction.y),
        fraction,
    })
}

fn hit_wall(
    wall: &Wall,
    a: Vec3,
    b: Vec3,
    from: Vec3,
    to: Vec3,
    radius: Real,
) -> Option<ObstacleHit> {
    let edge = horizontal(b - a);
    let length = edge.length();
    if length < 1e-6 {
        return None;
    }
    let along = Vec3::new(edge.x, 0.0, edge.y) / length;
    let across = UP.cross(-along);
    let side = wall.width_m * 0.5 + radius;
    let mut enter = 0.0;
    let mut leave: Real = 1.0;
    let mut normal = Vec3::ZERO;
    let move_by = to - from;
    for (axis, start, lo, hi) in [
        (along, (from - a).dot(along), -radius, length + radius),
        (across, (from - a).dot(across), -side, side),
        (
            UP,
            from.y,
            a.y.min(b.y) - 2.0,
            a.y.max(b.y) + wall.height_m + radius,
        ),
    ] {
        let speed = move_by.dot(axis);
        if speed.abs() < 1e-12 {
            if !(lo..=hi).contains(&start) {
                return None;
            }
            continue;
        }
        let near = (lo - start) / speed;
        let far = (hi - start) / speed;
        if near.min(far) > enter {
            enter = near.min(far);
            normal = if speed > 0.0 { -axis } else { axis };
        }
        leave = leave.min(near.max(far));
        if enter > leave {
            return None;
        }
    }
    (normal != Vec3::ZERO).then(|| ObstacleHit {
        kind: ObstacleKind::Wall,
        point: from.lerp(to, enter),
        normal,
        fraction: enter,
    })
}

fn dict(value: &Variant) -> &Dict {
    #[allow(
        clippy::unwrap_used,
        reason = "precision preflight checks the required fields before replay"
    )]
    value.as_dict().unwrap()
}
fn field<'a>(input: &'a Dict, name: &str) -> &'a Variant {
    #[allow(
        clippy::panic,
        reason = "precision preflight checks the required fields before replay"
    )]
    input.get(name).unwrap_or_else(|| panic!("missing {name}"))
}
fn number(input: &Dict, name: &str) -> Real {
    match field(input, name) {
        Variant::Float(value) => value.value(),
        Variant::Int(value) => value.value() as Real,
        #[allow(
            clippy::panic,
            reason = "precision preflight checks the required fields before replay"
        )]
        _ => panic!("expected a number at {name}"),
    }
}
fn integer(value: &Variant) -> i64 {
    #[allow(
        clippy::panic,
        reason = "precision preflight checks the required fields before replay"
    )]
    let Variant::Int(value) = value else {
        panic!("expected integer")
    };
    value.value()
}
fn bool_field(input: &Dict, name: &str) -> bool {
    #[allow(
        clippy::panic,
        reason = "precision preflight checks the required fields before replay"
    )]
    let Variant::Bool(value) = field(input, name) else {
        panic!("expected boolean at {name}")
    };
    *value
}
fn vec2(value: &Variant) -> Vec2 {
    #[allow(
        clippy::panic,
        reason = "precision preflight checks the required fields before replay"
    )]
    let Variant::Vector2(value) = value else {
        panic!("expected Vector2")
    };
    Vec2::new(value.values[0], value.values[1])
}
fn vec3(value: &Variant) -> Vec3 {
    #[allow(
        clippy::panic,
        reason = "precision preflight checks the required fields before replay"
    )]
    let Variant::Vector3(value) = value else {
        panic!("expected Vector3")
    };
    let [x, y, z] = value.values;
    Vec3::new(x, y, z)
}
fn entries(value: &Variant) -> &[Variant] {
    #[allow(
        clippy::panic,
        reason = "precision preflight checks the required fields before replay"
    )]
    let Variant::Array(value) = value else {
        panic!("expected array")
    };
    &value.items
}
fn code(value: &Variant) -> usize {
    #[allow(
        clippy::unwrap_used,
        reason = "precision preflight checks the required fields before replay"
    )]
    usize::try_from(integer(value)).unwrap()
}

pub(in crate::corpus) fn launch(input: &Dict) -> Launch {
    let n = |name| number(input, name);
    let v = |name| vec3(field(input, name));
    let contact = [
        Contact::Face,
        Contact::LeadingEdge,
        Contact::TopEdge,
        Contact::Sand,
        Contact::SideEdge,
        Contact::Miss,
    ];
    Launch {
        position: v("position"),
        velocity: v("velocity"),
        spin: v("spin"),
        aim: v("aim"),
        readout: LaunchReadout {
            ball_speed_mps: n("ball_speed_mps"),
            launch_angle_rad: n("launch_angle_rad"),
            launch_direction_rad: n("launch_direction_rad"),
            spin_rate_rad_s: n("spin_rate_rad_s"),
            spin_axis_rad: n("spin_axis_rad"),
        },
        club_speed_mps: n("club_speed_mps"),
        club_speed_at_ball_mps: n("club_speed_at_ball_mps"),
        smash_factor: n("smash_factor"),
        club_path_rad: n("club_path_rad"),
        attack_angle_rad: n("attack_angle_rad"),
        face_angle_rad: n("face_angle_rad"),
        dynamic_loft_rad: n("dynamic_loft_rad"),
        face_to_path_rad: n("face_to_path_rad"),
        spin_loft_rad: n("spin_loft_rad"),
        valid: bool_field(input, "valid"),
        #[allow(
            clippy::indexing_slicing,
            reason = "preflight bounds the recorded enum codes and checks the row shape"
        )]
        contact: contact[code(field(input, "contact"))],
        strike_toe_m: n("strike_toe_m"),
        strike_up_m: n("strike_up_m"),
        low_point_ahead_m: n("low_point_ahead_m"),
        low_point_height_m: n("low_point_height_m"),
        turf_entry_behind_m: n("turf_entry_behind_m"),
        turf_contact_start: Some(v("turf_contact_start")).filter(|point| point.is_finite()),
        turf_contact_end: Some(v("turf_contact_end")).filter(|point| point.is_finite()),
        turf_contact_depth_m: n("turf_contact_depth_m"),
        interference: n("interference"),
        ball_temperature_c: n("ball_temperature_c"),
    }
}

fn ground_sample(input: &Dict) -> GroundSample {
    GroundSample {
        #[allow(
            clippy::indexing_slicing,
            reason = "preflight bounds the recorded enum codes and checks the row shape"
        )]
        surface: Surface::ALL[code(field(input, "surface"))],
        height_m: number(input, "height_m"),
        normal: vec3(field(input, "normal")),
        firmness: number(input, "firmness"),
        moisture: number(input, "moisture"),
        green_speed_m: number(input, "green_speed_m"),
        grass_height_m: number(input, "grass_height_m"),
        grass_density: number(input, "grass_density"),
    }
}

fn plane(input: &Dict) -> PlaneGround {
    let mut ground = PlaneGround::new(
        ground_sample(dict(field(input, "base"))),
        vec3(field(input, "origin")),
    );
    for patch in entries(field(input, "patches")).iter().map(dict) {
        ground.add_patch(
            vec2(field(patch, "min")),
            vec2(field(patch, "max")),
            ground_sample(dict(field(patch, "sample"))),
        );
    }
    for trunk in entries(field(input, "trunks")).iter().map(dict) {
        ground.add_trunk(
            vec2(field(trunk, "c")),
            number(trunk, "r"),
            number(trunk, "h"),
        );
    }
    for canopy in entries(field(input, "canopies")).iter().map(dict) {
        ground.add_canopy(
            vec3(field(canopy, "c")),
            number(canopy, "r"),
            number(canopy, "d"),
        );
    }
    if let Some(zones) = field(input, "zones").as_dict() {
        #[allow(
            clippy::indexing_slicing,
            reason = "preflight bounds the recorded enum codes and checks the row shape"
        )]
        let decode_zone = |code| [Zone::InPlay, Zone::PenaltyArea, Zone::OutOfBounds][code];
        ground.set_outside_zone(decode_zone(code(field(zones, "outside"))));
        #[allow(
            clippy::panic,
            reason = "precision preflight checks the required fields before replay"
        )]
        let Variant::PackedInt32Array(kinds) = field(zones, "kinds") else {
            panic!("expected zone kinds")
        };
        let polygons = entries(field(zones, "polygons"));

        for (&kind, polygon) in kinds.iter().zip(polygons) {
            #[allow(
                clippy::panic,
                reason = "precision preflight checks the required fields before replay"
            )]
            let Variant::PackedVector2Array(points) = polygon else {
                panic!("expected polygon")
            };
            #[allow(
                clippy::panic,
                reason = "precision preflight checks the required fields before replay"
            )]
            let &[min, _, max, _] = points.values.as_slice() else {
                panic!("expected rectangle")
            };
            #[allow(
                clippy::unwrap_used,
                reason = "precision preflight checks the required fields before replay"
            )]
            ground.add_zone(
                Vec2::new(min[0], min[1]),
                Vec2::new(max[0], max[1]),
                decode_zone(usize::try_from(kind).unwrap()),
            );
        }
    }
    ground
}

fn conditions(input: &Dict) -> ConstantAir {
    let mut conditions = ConstantAir::new(air_sample(dict(field(input, "air"))));
    for gust in entries(field(input, "gusts")).iter().map(dict) {
        conditions.add_gust(
            number(gust, "start"),
            number(gust, "end"),
            vec3(field(gust, "gust")),
        );
    }
    conditions
}

struct PracticeGround {
    plane: PlaneGround,
    centre: Vec3,
    gradient: Vec2,
    inner: Real,
    outer: Real,
}

impl GroundSampler for PracticeGround {
    fn sample_ground(&self, x: Real, z: Real) -> GroundSample {
        let mut sample = self.plane.sample_ground(x, z);
        let offset = Vec2::new(x - self.centre.x, z - self.centre.z);
        let distance = offset.length();
        if self.gradient != Vec2::ZERO && distance < self.outer {
            let span = self.outer - self.inner;
            let t = ((distance - self.inner) / span).clamp(0.0, 1.0);
            let weight = 1.0 - t * t * (3.0 - 2.0 * t);
            let rise = self.gradient.dot(offset);
            let mut slope = Vec3::new(-sample.normal.x, 0.0, -sample.normal.z) / sample.normal.y
                + Vec3::new(self.gradient.x, 0.0, self.gradient.y) * weight;
            if distance > self.inner {
                slope += Vec3::new(offset.x, 0.0, offset.y) / distance
                    * (rise * (-6.0 * t * (1.0 - t) / span));
            }
            sample.height_m += rise * weight;
            sample.normal = Vec3::new(-slope.x, 1.0, -slope.z).normalized();
        }
        sample
    }

    fn obstacle_hit(&self, from: Vec3, to: Vec3, radius: Real) -> Option<ObstacleHit> {
        self.plane.obstacle_hit(from, to, radius)
    }

    fn canopy_density(&self, position: Vec3) -> Real {
        self.plane.canopy_density(position)
    }
    fn has_zones(&self) -> bool {
        self.plane.has_zones()
    }
    fn zone_at(&self, at: Vec3) -> Zone {
        self.plane.zone_at(at)
    }
    fn crossings(&self, from: Vec3, to: Vec3, zone: Zone, out: &mut Vec<ZoneCrossing>) {
        self.plane.crossings(from, to, zone, out);
    }
    fn is_planar(&self) -> bool {
        self.gradient == Vec2::ZERO && self.plane.is_planar()
    }
    fn is_uniform_flat(&self) -> bool {
        self.gradient == Vec2::ZERO && self.plane.is_uniform_flat()
    }
    fn maximum_grade(&self) -> Real {
        if self.gradient == Vec2::ZERO {
            return Real::INFINITY;
        }
        let normal = self.plane.sample_ground(0.0, 0.0).normal;
        horizontal(normal).length() / normal.y
            + self.gradient.length() * (1.0 + 1.5 * self.outer / (self.outer - self.inner))
    }
}

struct MownGround<'a>(Box<dyn GroundSampler + 'a>);

impl GroundSampler for MownGround<'_> {
    fn sample_ground(&self, x: Real, z: Real) -> GroundSample {
        golf_sim_stroke::wrappers::MownGround(self.0.as_ref()).sample_ground(x, z)
    }
}

fn ground<'a>(
    input: &Dict,
    course: Option<&'a Course>,
) -> Result<Box<dyn GroundSampler + 'a>, String> {
    #[allow(
        clippy::unwrap_used,
        reason = "precision preflight checks the required fields before replay"
    )]
    Ok(match field(input, "kind").as_str().unwrap() {
        "plane" => Box::new(plane(input)),
        "mown_ground" => Box::new(MownGround(ground(dict(field(input, "ground")), course)?)),
        "practice_ground" => Box::new(PracticeGround {
            plane: plane(dict(field(input, "plane"))),
            centre: vec3(field(input, "pad_centre")),
            gradient: vec2(field(input, "pad_gradient")),
            inner: number(input, "flat_radius_m"),
            outer: number(input, "blend_radius_m"),
        }),
        "course_ground" => {
            let course = course.ok_or("input.ground.course: missing course")?;
            Box::new(CourseGround::new(
                course,
                number(input, "firmness"),
                number(input, "moisture"),
                number(input, "green_speed_m"),
            ))
        }
        kind => return Err(format!("input.ground.kind: unknown ground {kind:?}")),
    })
}

macro_rules! read_fields {
    ($record:expr, $type:ident, $($key:ident),+ $(,)?) => {
        $type { $($key: number($record, stringify!($key))),+ }
    };
    ($record:expr, $type:ident { $($name:ident: $other:expr),+ }, $($key:ident),+ $(,)?) => {
        $type { $($name: $other,)+ $($key: number($record, stringify!($key))),+ }
    };
}

fn club(input: &Dict) -> ClubSpec {
    #[allow(
        clippy::indexing_slicing,
        reason = "preflight bounds the recorded enum codes and checks the row shape"
    )]
    let category = [
        ClubCategory::Driver,
        ClubCategory::Wood,
        ClubCategory::Hybrid,
        ClubCategory::Iron,
        ClubCategory::Wedge,
        ClubCategory::Putter,
    ][code(field(input, "category"))];
    #[allow(
        clippy::unwrap_used,
        reason = "precision preflight checks the required fields before replay"
    )]
    let fail = || {
        read_fields!(
            input,
            ClubSpec {
                id: field(input, "id").as_str().unwrap().to_owned(),
                category: category
            },
            loft_rad,
            length_m,
            head_mass_kg,
            cor,
            cor_speed_slope_delta,
            cor_falloff_toe,
            cor_falloff_up,
            cg_depth_m,
            cg_up_m,
            cg_toe_m,
            moi_vertical,
            moi_heel_toe,
            moi_forward,
            bulge_radius_m,
            roll_radius_m,
            face_center_height_m,
            face_height_m,
            face_half_width_m,
            face_friction,
            tangential_restitution_up,
            tangential_restitution_toe,
            tangential_restitution_speed_slope,
            arc_radius_m,
            sole_width_m,
            sole_bounce_rad,
        )
    };
    fail()
}

fn delivery(input: &Dict) -> Delivery {
    read_fields!(
        input,
        Delivery,
        club_speed_mps,
        path_rad,
        attack_rad,
        face_rad,
        dynamic_loft_rad,
        dynamic_lie_rad,
        strike_toe_m,
        sole_height_m,
    )
}

fn ball(input: &Dict) -> BallSpec {
    read_fields!(input, BallSpec, mass_kg, radius_m, inertia_factor)
}

fn lie(input: &Dict) -> Lie {
    #[allow(
        clippy::indexing_slicing,
        reason = "preflight bounds the recorded enum codes and checks the row shape"
    )]
    let fail = || {
        read_fields!(
            input,
            Lie {
                surface: Surface::ALL[code(field(input, "surface"))]
            },
            ball_height_m,
            grass_height_m,
            grass_density,
            sand_firmness,
        )
    };
    fail()
}

fn ball_output(ball: BallSpec) -> Variant {
    record! {
        mass_kg: ball.mass_kg,
        radius_m: ball.radius_m,
        inertia_factor: ball.inertia_factor,
    }
}

fn club_output(club: ClubSpec) -> Variant {
    record! {
        id: club.id.as_str(),
        category: club.category as i64,
        loft_rad: club.loft_rad,
        length_m: club.length_m,
        head_mass_kg: club.head_mass_kg,
        cor: club.cor,
        cor_speed_slope_delta: club.cor_speed_slope_delta,
        cor_falloff_toe: club.cor_falloff_toe,
        cor_falloff_up: club.cor_falloff_up,
        cg_depth_m: club.cg_depth_m,
        cg_up_m: club.cg_up_m,
        cg_toe_m: club.cg_toe_m,
        moi_vertical: club.moi_vertical,
        moi_heel_toe: club.moi_heel_toe,
        moi_forward: club.moi_forward,
        bulge_radius_m: club.bulge_radius_m,
        roll_radius_m: club.roll_radius_m,
        face_center_height_m: club.face_center_height_m,
        face_height_m: club.face_height_m,
        face_half_width_m: club.face_half_width_m,
        face_friction: club.face_friction,
        tangential_restitution_up: club.tangential_restitution_up,
        tangential_restitution_toe: club.tangential_restitution_toe,
        tangential_restitution_speed_slope: club.tangential_restitution_speed_slope,
        arc_radius_m: club.arc_radius_m,
        sole_width_m: club.sole_width_m,
        sole_bounce_rad: club.sole_bounce_rad,
    }
}

fn air_sample(input: &Dict) -> AirSample {
    AirSample {
        temperature_c: number(input, "temperature_c"),
        pressure_pa: number(input, "pressure_pa"),
        relative_humidity: number(input, "relative_humidity"),
        mean_wind_mps: vec3(field(input, "mean_wind_mps")),
        gust_mps: vec3(field(input, "gust_mps")),
        wind_reference_height_m: number(input, "wind_reference_height_m"),
        roughness_length_m: number(input, "roughness_length_m"),
    }
}

fn air_output(air: AirSample) -> Variant {
    record! {
        temperature_c: air.temperature_c,
        pressure_pa: air.pressure_pa,
        relative_humidity: air.relative_humidity,
        mean_wind_mps: vector(air.mean_wind_mps),
        gust_mps: vector(air.gust_mps),
        wind_reference_height_m: air.wind_reference_height_m,
        roughness_length_m: air.roughness_length_m,
    }
}

fn cup(value: &Variant) -> Option<Cup> {
    value.as_dict().map(|input| Cup {
        position: vec3(field(input, "position")),
        flagstick_in: bool_field(input, "flagstick_in"),
    })
}

fn request(input: &Dict) -> ShotRequest {
    let temperature = number(input, "ball_temperature_c");
    ShotRequest {
        club: club(dict(field(input, "club"))),
        ball: ball(dict(field(input, "ball"))),
        delivery: delivery(dict(field(input, "delivery"))),
        lie: lie(dict(field(input, "lie"))),
        position: vec3(field(input, "position")),
        aim: vec3(field(input, "aim")),
        time_s: number(input, "time_s"),
        ball_temperature_c: (!temperature.is_nan()).then_some(temperature),
        cup: cup(field(input, "cup")),
    }
}

fn check_carry(case: &Dict, carry: Real, bound: impl FnOnce() -> Real, drift: bool) -> Variant {
    let Some(Variant::Float(reference)) = case.get("output") else {
        return carry.into();
    };
    let reference = reference.value();
    let error = (carry - reference).abs();
    let scale = carry.abs().max(reference.abs()).max(1.0);
    if error.is_finite() && error > super::impact::EIGHT_SINGLE_PRECISION_STEPS * scale {
        let bound = bound();
        if error <= bound {
            #[allow(
                clippy::unwrap_used,
                reason = "precision preflight checks the required fields before replay"
            )]
            let id = field(case, "id").as_str().unwrap();
            crate::corpus::precision::diagnostic(format_args!(
                "case {id}: carry {error:.3e} m within {bound:.3e} m from accumulated reference height rounding"
            ));
            if !drift {
                return reference.into();
            }
        }
    }
    carry.into()
}

fn compare_trajectory(
    case: &Dict,
    result: &ShotResult,
    context: super::trajectory::FlightContext<'_>,
    drift: bool,
) -> Variant {
    let mut output = shot_snapshot(result);
    #[allow(
        clippy::unreachable,
        reason = "the replay constructs this snapshot and its fields"
    )]
    let Variant::Dict(actual) = &mut output else {
        unreachable!()
    };
    super::trajectory::compare(case, actual, context, drift);
    output
}

pub(in crate::corpus) fn verify_delivery(
    case: &Dict,
    actual: &Variant,
    course: Option<&Course>,
    limits: &crate::tolerance::Layer,
) -> Result<(), String> {
    let input = dict(field(case, "input"));
    let request = request(dict(field(input, "request")));
    let ground = ground(dict(field(input, "ground")), course)?;
    let expected = field(dict(field(case, "output")), "launch");
    let mut actual = dict(field(dict(actual), "launch")).clone();
    super::impact::verify_strike_rounding(dict(expected), &actual, &request, &*ground)?;
    super::impact::compare_launch_rounding(
        case,
        dict(expected),
        &mut actual,
        &request,
        &*ground,
        false,
    )?;
    limits
        .checkpoint_difference(expected, &Variant::Dict(actual), "launch")
        .map_or(Ok(()), |field| {
            Err(format!("launch.{field} exceeds output row"))
        })
}

pub(in crate::corpus) fn replay_checkpoint(
    case: &Dict,
    course: Option<&Course>,
    recorded: Option<&Launch>,
    checkpoint: golf_sim_physics::integrator::Checkpoint,
) -> Result<Variant, String> {
    use golf_sim_physics::integrator::{self, Options};

    let input = dict(field(case, "input"));
    let arg = |key| dict(field(input, key));
    let air = conditions(arg("conditions"));
    let ground = ground(arg("ground"), course)?;
    let mut options = Options {
        playback: bool_field(input, "playback"),
        ..Options::default()
    };
    #[allow(
        clippy::unwrap_used,
        reason = "precision preflight checks the required fields before replay"
    )]
    let (launch, ball, cup) = match field(case, "call").as_str().unwrap() {
        "golf_sim.simulate_shot" => {
            let request = request(arg("request"));
            options.time_s = request.time_s;
            (
                *recorded.ok_or("missing recorded launch")?,
                request.ball,
                request.cup,
            )
        }
        "golf_sim.simulate_launch" => {
            options.time_s = number(input, "time_s");
            (
                launch(arg("launch")),
                ball(arg("ball")),
                cup(field(input, "cup")),
            )
        }
        "shot_integrator.run" => {
            options.time_s = number(input, "t0");
            options.release = bool_field(input, "drop");
            options.step_scale = number(input, "step_scale");
            (
                launch(arg("launch")),
                ball(arg("ball")),
                cup(field(input, "cup")),
            )
        }
        _ => return Err("case does not integrate a shot".into()),
    };
    let shot =
        integrator::run_with_checkpoint(&launch, &ball, &air, &*ground, cup, options, checkpoint)
            .ok_or("checkpoint unavailable in the core replay")?;
    let context = super::trajectory::FlightContext {
        ball: &ball,
        air: &air,
        ground: &*ground,
        t0: options.time_s,
        dt: golf_sim_physics::tunables::FLIGHT_DT * options.step_scale,
    };
    Ok(compare_trajectory(case, &shot, context, false))
}

pub(in crate::corpus) fn replay(
    case: &Dict,
    course: Option<&Course>,
    probe: &mut impl Probe,
    drift: bool,
) -> Result<Variant, String> {
    replay_with_launch(case, course, probe, drift, None)
}

pub(in crate::corpus) fn replay_with_launch(
    case: &Dict,
    course: Option<&Course>,
    probe: &mut impl Probe,
    drift: bool,
    recorded: Option<&Launch>,
) -> Result<Variant, String> {
    #[allow(
        clippy::unwrap_used,
        reason = "precision preflight checks the required fields before replay"
    )]
    let call = field(case, "call")
        .as_str()
        .unwrap()
        .strip_prefix("golf_sim.")
        .unwrap();
    let input = dict(field(case, "input"));
    let arg = |key| dict(field(input, key));
    Ok(match call {
        "air_density" => sim::air_density(&air_sample(arg("air"))).into(),
        "wind_at_height" => vector(sim::wind_at_height(
            &air_sample(arg("air")),
            number(input, "height_m"),
        )),
        "pressure_at_altitude" => sim::pressure_at_altitude(number(input, "altitude_m")).into(),
        "standard_air" => air_output(sim::standard_air()),
        "standard_ball" => ball_output(sim::standard_ball()),
        #[allow(
            clippy::unwrap_used,
            reason = "precision preflight checks the required fields before replay"
        )]
        "standard_club" => club_output(sim::standard_club(
            ClubId::from_name(field(input, "id").as_str().unwrap()).unwrap(),
        )),
        "standard_club_ids" => Variant::PackedStringArray(
            sim::standard_club_ids()
                .iter()
                .map(|id| id.name().to_owned())
                .collect(),
        ),
        "sole_height_for_strike" => sim::sole_height_for_strike(
            &club(arg("club")),
            &ball(arg("ball")),
            &delivery(arg("delivery")),
            &lie(arg("lie")),
            number(input, "strike_up_m"),
        )
        .into(),
        _ => {
            let conditions = conditions(arg("conditions"));
            let ground = ground(arg("ground"), course)?;
            match call {
                "strike" => {
                    let request = request(arg("request"));
                    let mut actual =
                        launch_snapshot(sim::strike(&request, &conditions, &*ground, probe));
                    if let Variant::Dict(output) = &mut actual {
                        super::impact::compare_launch_rounding(
                            case,
                            dict(field(case, "output")),
                            output,
                            &request,
                            &*ground,
                            drift,
                        )?;
                    }
                    actual
                }
                "simulate_shot" => {
                    let request = request(arg("request"));
                    let playback = bool_field(input, "playback");
                    let result = match recorded {
                        Some(launch) => sim::simulate_launch(
                            launch,
                            &request.ball,
                            request.time_s,
                            &conditions,
                            &*ground,
                            request.cup,
                            playback,
                            probe,
                        ),
                        None => {
                            sim::simulate_shot(&request, &conditions, &*ground, playback, probe)
                        }
                    };
                    let context = super::trajectory::FlightContext {
                        ball: &request.ball,
                        air: &conditions,
                        ground: &*ground,
                        t0: request.time_s,
                        dt: golf_sim_physics::tunables::FLIGHT_DT,
                    };
                    let mut shot = compare_trajectory(case, &result, context, drift);
                    if recorded.is_none()
                        && let Variant::Dict(actual) = &mut shot
                    {
                        super::impact::compare_shot_launch(
                            dict(field(case, "output")),
                            actual,
                            |expected, launch| {
                                super::impact::compare_launch_rounding(
                                    case, expected, launch, &request, &*ground, drift,
                                )
                            },
                        )?;
                    }
                    shot
                }
                "simulate_launch" => {
                    let ball = ball(arg("ball"));
                    let time = number(input, "time_s");
                    let result = sim::simulate_launch(
                        &launch(arg("launch")),
                        &ball,
                        time,
                        &conditions,
                        &*ground,
                        cup(field(input, "cup")),
                        bool_field(input, "playback"),
                        probe,
                    );
                    let context = super::trajectory::FlightContext {
                        ball: &ball,
                        air: &conditions,
                        ground: &*ground,
                        t0: time,
                        dt: golf_sim_physics::tunables::FLIGHT_DT,
                    };
                    compare_trajectory(case, &result, context, drift)
                }
                "simulate_drop" => shot_snapshot(&sim::simulate_drop(
                    &ball(arg("ball")),
                    vec3(field(input, "release_point")),
                    number(input, "time_s"),
                    &conditions,
                    &*ground,
                    bool_field(input, "playback"),
                    probe,
                )),
                "carry_to_height" => {
                    let launch = launch(arg("launch"));
                    let ball = ball(arg("ball"));
                    let time = number(input, "time_s");
                    let level = number(input, "height_m");
                    let carry =
                        sim::carry_to_height(&launch, &ball, time, &conditions, &*ground, level);
                    check_carry(
                        case,
                        carry,
                        || {
                            super::flight::carry_rounding_bound(
                                &launch,
                                &ball,
                                time,
                                &conditions,
                                &*ground,
                                level,
                                carry,
                            )
                        },
                        drift,
                    )
                }
                _ => return Err(format!("call: unknown facade call {call}")),
            }
        }
    })
}

pub(in crate::corpus) fn strokes(
    case: &Dict,
    course: Option<&Course>,
    versions: super::models::Versions,
    drift: bool,
) -> Result<crate::tolerance::CaseOutcome, String> {
    use golf_sim_base::variant;
    use golf_sim_physics::integrator::{self, Options};

    let input = dict(field(case, "input"));
    let launch = launch(dict(field(input, "launch")));
    let b = dict(field(input, "ball"));
    let ball = BallSpec {
        mass_kg: number(b, "mass_kg"),
        radius_m: number(b, "radius_m"),
        inertia_factor: number(b, "inertia_factor"),
    };
    let conditions = conditions(dict(field(input, "conditions")));
    let ground = ground(dict(field(input, "ground")), course)?;
    #[allow(
        clippy::unwrap_used,
        reason = "precision preflight checks the required fields before replay"
    )]
    match field(case, "call").as_str().unwrap() {
        "shot_integrator.carry_to_height" => {
            let time = number(input, "t0");
            let level = number(input, "height_m");
            let carry =
                integrator::carry_to_height(&launch, &ball, time, &conditions, &*ground, level);
            Ok(check_carry(
                case,
                carry,
                || {
                    super::flight::carry_rounding_bound(
                        &launch,
                        &ball,
                        time,
                        &conditions,
                        &*ground,
                        level,
                        carry,
                    )
                },
                drift,
            )
            .into())
        }
        #[allow(
            clippy::unwrap_used,
            reason = "precision preflight checks the required fields before replay"
        )]
        "shot_integrator.run" => {
            let cup = field(input, "cup").as_dict().map(|d| Cup {
                position: vec3(field(d, "position")),
                flagstick_in: bool_field(d, "flagstick_in"),
            });
            let options = Options {
                time_s: number(input, "t0"),
                playback: bool_field(input, "playback"),
                release: bool_field(input, "drop"),
                step_scale: number(input, "step_scale"),
            };
            let result = integrator::run(
                &launch,
                &ball,
                &conditions,
                &*ground,
                cup,
                options,
                &mut NoProbe,
            );
            let output = shot_snapshot(&result);
            versions.run(|probe| {
                let traced =
                    integrator::run(&launch, &ball, &conditions, &*ground, cup, options, probe);
                if variant::encode(&output).map_err(|error| error.to_string())?
                    != variant::encode(&shot_snapshot(&traced))
                        .map_err(|error| error.to_string())?
                {
                    return Err("probe changed the integrator output".into());
                }
                let context = super::trajectory::FlightContext {
                    ball: &ball,
                    air: &conditions,
                    ground: &*ground,
                    t0: options.time_s,
                    dt: golf_sim_physics::tunables::FLIGHT_DT * options.step_scale,
                };
                Ok(compare_trajectory(case, &result, context, drift))
            })
        }
        call => Err(format!("unknown integrator call {call:?}")),
    }
}

#[cfg(test)]
mod precision_tests {
    use super::*;
    use golf_sim_base::{digest::sha256_hex, variant};
    use golf_sim_physics::{
        integrator::{self, Checkpoint as IntegrationCheckpoint, Options},
        tunables as t,
        values::EventKind,
    };
    use std::fs;

    fn corrupt_field(value: &Variant, path: &str, replacement: Option<Variant>) -> Variant {
        let (head, tail) = path
            .split_once('.')
            .map_or((path, None), |(head, tail)| (head, Some(tail)));
        let fields = value.as_dict().unwrap();
        Variant::Dict(Dict::new(
            fields
                .entries()
                .iter()
                .filter_map(|(key, value)| {
                    if key.as_str() != Some(head) {
                        Some((key.clone(), value.clone()))
                    } else {
                        tail.map(|tail| corrupt_field(value, tail, replacement.clone()))
                            .or_else(|| replacement.clone())
                            .map(|value| (key.clone(), value))
                    }
                })
                .collect(),
        ))
    }

    fn malformed_fields(path: &str, value: &Variant) -> Vec<(String, Variant)> {
        let wrong_type = |value: &Variant| {
            if matches!(value, Variant::Bool(_)) {
                "wrong type".into()
            } else {
                Variant::Bool(false)
            }
        };
        let mut cases = Vec::new();
        match value {
            Variant::Dict(fields) => {
                for (index, (name, value)) in fields.entries().iter().enumerate() {
                    let key = name.as_str().unwrap();
                    if key == "id" && path.is_empty() {
                        continue;
                    }
                    let field = if path.is_empty() {
                        key.to_owned()
                    } else {
                        format!("{path}.{key}")
                    };
                    let mut removed = fields.entries().to_vec();
                    removed.remove(index);
                    cases.push((field.clone(), Variant::Dict(Dict::new(removed))));
                    let replacements = [
                        (field.clone(), Variant::Nil),
                        (field.clone(), wrong_type(value)),
                    ];
                    for (path, replacement) in replacements
                        .into_iter()
                        .filter(|(_, replacement)| replacement != value)
                        .chain(malformed_fields(&field, value))
                    {
                        let mut entries = fields.entries().to_vec();
                        entries[index].1 = replacement;
                        cases.push((path, Variant::Dict(Dict::new(entries))));
                    }
                }
            }
            Variant::Array(values) => {
                for (index, value) in values.items.iter().enumerate() {
                    let field = format!("{path}[{index}]");
                    for (path, replacement) in [
                        (field.clone(), Variant::Nil),
                        (field.clone(), wrong_type(value)),
                    ]
                    .into_iter()
                    .chain(malformed_fields(&field, value))
                    {
                        let mut items = values.items.clone();
                        items[index] = replacement;
                        cases.push((path, Variant::Array(Array::new(items))));
                    }
                }
            }
            _ => {}
        }
        cases
    }

    #[test]
    fn precision_rebuild_admits_only_verified_cases_and_replaces_only_its_key() {
        let ground = PlaneGround::default();
        let air = sim::standard_air();
        let conditions = ConstantAir::new(air);
        let ball = t::BALL;
        let radius = ball.radius_m;
        let step = Real::from(f32::EPSILON);
        let speed = t::ROLL_STOP_SPEED - 0.01 * step;
        let launch = Launch {
            position: Vec3::new(0.0, radius, 0.0),
            velocity: Vec3::new(speed, 0.0, 0.0),
            spin: Vec3::new(0.0, 0.0, -speed / radius),
            ..Launch::default()
        };
        let options = Options::default();
        let computed = integrator::run(
            &launch,
            &ball,
            &conditions,
            &ground,
            None,
            options,
            &mut NoProbe,
        );
        let (event_index, roll) = computed
            .events
            .iter()
            .enumerate()
            .find(|(_, event)| event.kind == EventKind::PureRoll)
            .unwrap();
        let speed = t::ROLL_STOP_SPEED + 0.01 * step;
        let checkpoint = IntegrationCheckpoint {
            event_index,
            kind: EventKind::PureRoll,
            time_s: roll.time_s,
            position: roll.position,
            velocity: Vec3::new(speed, 0.0, 0.0),
            spin: Vec3::new(0.0, 0.0, -speed / radius),
        };
        let reference = integrator::run_with_checkpoint(
            &launch,
            &ball,
            &conditions,
            &ground,
            None,
            options,
            checkpoint,
        )
        .unwrap();
        let mut rejected = reference.clone();
        rejected.rest_position.x += 100.0;
        let base = ground.sample_ground(0.0, 0.0);
        let input = record! {
            launch: launch_snapshot(launch),
            ball: ball_output(ball),
            conditions: record! { kind: "constant_air", air: air_output(air), gusts: array([]) },
            ground: record! {
                kind: "plane",
                base: record! {
                    surface: base.surface as i64,
                    height_m: base.height_m,
                    normal: vector(base.normal),
                    firmness: base.firmness,
                    moisture: base.moisture,
                    green_speed_m: base.green_speed_m,
                    grass_height_m: base.grass_height_m,
                    grass_density: base.grass_density,
                },
                origin: vector(Vec3::ZERO),
                patches: array([]),
                trunks: array([]),
                canopies: array([]),
                zones: Variant::Nil,
            },
            t0: options.time_s,
            playback: Variant::Bool(options.playback),
            drop: Variant::Bool(options.release),
            step_scale: options.step_scale,
            cup: Variant::Nil,
        };
        let case = |id: &str, result| {
            object([
                ("id", Variant::from(id)),
                ("call", "shot_integrator.run".into()),
                ("input", input.clone()),
                ("output", shot_snapshot(result)),
            ])
        };
        let fixture = record! {
            format: 1_i64,
            layer: "physics/strokes",
            oracle: record! { versions: record! { sample: "test" }, commit: "test", hash: "test" },
            cases: array([case("proved", &reference), case("wrong-rest", &rejected), case("already-passes", &computed)]),
        };
        let dir = std::env::temp_dir().join(format!("golf-precision-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let dir = PrecisionTestDir(dir);
        let path = dir.0.join("strokes.bin");
        let write_fixture = |path: &std::path::Path, fixture| {
            let payload = variant::encode(&fixture).unwrap();
            fs::write(
                path,
                [
                    b"GSCORP01".as_slice(),
                    &(payload.len() as u32).to_le_bytes(),
                    &payload,
                ]
                .concat(),
            )
            .unwrap();
        };
        write_fixture(&path, fixture.clone());
        let ledger = dir.0.join("departures.toml");
        let other = r#"
# Keep this formatting exactly
[[precision_departure]]
fixture = 'stroke/facade'
call = 'stroke.play'
threshold = 'recorded launch'
ids_sha256 = [ 'other-key' ]
"#;
        fs::write(&ledger, format!(
            "[[precision_departure]]\nfixture = 'physics/strokes'\ncall = 'shot_integrator.run'\nthreshold = 'stop'\nids_sha256 = ['stale']\n{other}"
        )).unwrap();
        let run = || {
            crate::corpus::rebuild_precision(
                std::slice::from_ref(&path),
                Some("physics"),
                &[],
                Some(&ledger),
            )
            .unwrap()
        };
        assert!(run().contains("3 cases, 1 proved, 0 refused, 1 failed"));
        let first = fs::read_to_string(&ledger).unwrap();
        assert!(first.contains(&sha256_hex(b"proved")));
        for id in ["wrong-rest", "already-passes", "stale"] {
            assert!(!first.contains(&sha256_hex(id.as_bytes())));
            assert!(!first.contains(id));
        }
        assert!(first.ends_with(other));
        run();
        assert_eq!(first, fs::read_to_string(ledger).unwrap());

        let testdata = dir.0.join("testdata");
        fs::create_dir(&testdata).unwrap();
        let verified = testdata.join("verified.bin");
        fs::copy(&path, &verified).unwrap();
        fs::write(
            testdata.join("departures.toml"),
            first.replace(&sha256_hex(b"proved"), &sha256_hex(b"wrong-rest")),
        )
        .unwrap();
        let error = crate::corpus::FixtureRun::read(&verified, None, &[])
            .unwrap()
            .check()
            .unwrap_err()
            .to_string();
        assert!(error.contains("replay from recorded launch"), "{error}");
        assert!(error.contains("rest_position"), "{error}");

        let wrong_call = first.replace(
            "call = \"shot_integrator.run\"",
            "call = \"golf_sim.simulate_launch\"",
        );
        fs::write(testdata.join("departures.toml"), wrong_call).unwrap();
        let error = crate::corpus::FixtureRun::read(&verified, None, &[])
            .unwrap()
            .check()
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("listed precision departure expects call"),
            "{error}"
        );

        let conflict = format!(
            "{first}\n[[precision_departure]]\nfixture = \"physics/strokes\"\ncall = \"shot_integrator.run\"\nthreshold = \"contact\"\nids_sha256 = [\"{}\"]\n",
            sha256_hex(b"proved")
        );
        fs::write(testdata.join("departures.toml"), conflict).unwrap();
        let error = crate::corpus::FixtureRun::read(&verified, None, &[])
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("conflicting precision rules"), "{error}");

        let course_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/courses/test-course");
        fs::write(testdata.join("departures.toml"), &first).unwrap();
        let mut fixture = fixture.as_dict().unwrap().clone();
        for (key, descriptor, reason) in [
            (
                "course",
                object([
                    ("id", "test-course".into()),
                    ("revision", "unavailable".into()),
                ]),
                "unavailable",
            ),
            (
                "conditions",
                object([("kind", "unknown_air".into())]),
                "unsupported air sampler",
            ),
        ] {
            let mut corrupt = case("proved", &rejected).as_dict().unwrap().clone();
            let row = corrupt.get_mut("input").unwrap();
            let inputs = row
                .as_dict()
                .unwrap()
                .entries()
                .iter()
                .filter(|(name, _)| name.as_str() != Some(key))
                .cloned()
                .chain([(key.into(), descriptor)]);
            *row = Variant::Dict(Dict::new(inputs.collect()));
            *fixture.get_mut("cases").unwrap() = array(
                (0..100)
                    .map(|n| case(&format!("valid-{n:03}"), &computed))
                    .chain([Variant::Dict(corrupt)]),
            );
            write_fixture(&verified, Variant::Dict(fixture.clone()));
            let error =
                crate::corpus::FixtureRun::read(&verified, None, std::slice::from_ref(&course_dir))
                    .unwrap()
                    .check()
                    .expect_err("unverifiable precision case passed")
                    .to_string();
            assert!(
                error.contains("listed precision departure could not be verified"),
                "{error}"
            );
            assert!(error.contains(reason), "{error}");
        }

        fs::write(
            testdata.join("departures.toml"),
            format!("{first}\n[[departure]]\nid = 'proved'\nlayer = 'physics/strokes'\nchange = 'previous change'\n"),
        )
        .unwrap();
        let error =
            crate::corpus::FixtureRun::read(&verified, None, std::slice::from_ref(&course_dir))
                .unwrap()
                .check()
                .expect_err("ordinary departure hid an unverified precision case")
                .to_string();
        assert!(
            error.contains("listed precision departure could not be verified"),
            "{error}"
        );

        let corrupt = corrupt_field(
            &case("proved", &reference),
            "input.launch.ball_temperature_c",
            Some(Variant::Nil),
        );
        *fixture.get_mut("cases").unwrap() = array([corrupt, case("valid", &computed)]);
        write_fixture(&verified, Variant::Dict(fixture.clone()));
        fs::write(testdata.join("departures.toml"), &first).unwrap();
        let summary =
            crate::corpus::rebuild_precision(std::slice::from_ref(&verified), None, &[], None)
                .unwrap();
        assert!(
            summary.contains("2 cases, 0 proved, 0 refused, 1 failed"),
            "{summary}"
        );
        assert!(
            summary.contains("input.launch.ball_temperature_c"),
            "{summary}"
        );
        let report = crate::corpus::FixtureRun::read(&verified, None, &[])
            .unwrap()
            .check()
            .expect_err("malformed listed case passed")
            .to_string();
        assert!(
            report.contains("input.launch.ball_temperature_c"),
            "{report}"
        );

        let matching = "matching-across-recordings";
        let duplicate = testdata.join("second.bin");
        let test_ledger = testdata.join("departures.toml");
        fs::write(&test_ledger, &first).unwrap();
        *fixture.get_mut("cases").unwrap() =
            array([case("proved", &reference), case(matching, &reference)]);
        write_fixture(&path, Variant::Dict(fixture.clone()));
        *fixture.get_mut("cases").unwrap() =
            array([case("proved", &rejected), case(matching, &reference)]);
        write_fixture(&duplicate, Variant::Dict(fixture));

        let one_proof = sha256_hex(b"proved");
        let both_proved = sha256_hex(matching.as_bytes());
        for files in [[path.clone(), duplicate.clone()], [duplicate.clone(), path]] {
            let summary =
                crate::corpus::rebuild_precision(&files, None, &[], Some(&test_ledger)).unwrap();
            let saved = fs::read_to_string(&test_ledger).unwrap();
            assert!(!saved.contains(&one_proof), "one good copy admitted the id");
            assert!(saved.contains(&both_proved));
            assert!(summary.contains(&format!("withheld SHA-256 {one_proof}")));
            assert!(summary.contains("only 1 of 2 copies proved a precision departure"));
        }
        let error = crate::corpus::FixtureRun::read(&duplicate, None, &[])
            .unwrap()
            .check()
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("cases[0].output.") && error.contains("case \"proved\""),
            "{error}"
        );
        assert!(!error.contains("replay from recorded launch"), "{error}");
    }

    #[test]
    fn bad_fields_fail_individually_in_all_precision_runners() {
        use crate::{
            corpus::{FixtureRun, rebuild_precision},
            tolerance::CheckReport,
        };

        let ground = record! {
            kind: "plane",
            base: record! {
                surface: Surface::Fairway as i64,
                height_m: 0.0,
                normal: vector(UP),
                firmness: 0.5,
                moisture: 0.3,
                green_speed_m: 3.0,
                grass_height_m: 0.0,
                grass_density: 0.0,
            },
            origin: vector(Vec3::ZERO),
            patches: array([]),
            trunks: array([]),
            canopies: array([]),
            zones: Variant::Nil,
        };
        let air = record! { kind: "constant_air", air: air_output(sim::standard_air()), gusts: array([]) };
        let launch = Launch {
            position: Vec3::new(0.0, 0.02135, 0.0),
            velocity: Vec3::new(0.0, 0.0, 2.0),
            ..Launch::default()
        };
        let ball = sim::standard_ball();
        let strokes_input = record! {
            launch: launch_snapshot(launch), ball: ball_output(ball),
            conditions: air.clone(), ground: ground.clone(), cup: Variant::Nil,
            t0: 0.0, playback: Variant::Bool(true), drop: Variant::Bool(false), step_scale: 1.0,
        };
        let facade_input = record! {
            launch: launch_snapshot(launch), ball: ball_output(ball),
            conditions: air.clone(), ground: ground.clone(), cup: Variant::Nil,
            time_s: 0.0, playback: Variant::Bool(true),
        };
        let stroke_input = record! {
            world: record! { air: air, ground: ground, cup: vector(Vec3::new(Real::INFINITY, Real::INFINITY, Real::INFINITY)),
                clock_s: 0.0, lie: Variant::Nil },
            spot: vector(Vec3::ZERO), knee_height_m: 0.50,
        };
        let shot = shot_snapshot(&sim::simulate_launch(
            &launch,
            &ball,
            0.0,
            &ConstantAir::new(sim::standard_air()),
            &PlaneGround::new(
                GroundSample {
                    surface: Surface::Fairway,
                    firmness: 0.5,
                    moisture: 0.3,
                    green_speed_m: 3.0,
                    grass_height_m: 0.0,
                    grass_density: 0.0,
                    ..GroundSample::default()
                },
                Vec3::ZERO,
            ),
            None,
            true,
            &mut NoProbe,
        ));
        let dir = std::env::temp_dir().join(format!("golf-precision-fuzz-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let dir = PrecisionTestDir(dir);

        for (key, call, input, output) in [
            (
                "physics/strokes",
                "shot_integrator.run",
                strokes_input,
                shot.clone(),
            ),
            (
                "physics/facade",
                "golf_sim.simulate_launch",
                facade_input,
                shot,
            ),
            (
                "stroke/facade",
                "stroke.drop",
                stroke_input,
                record! { first: vector(Vec3::ZERO), rest: vector(Vec3::ZERO) },
            ),
        ] {
            let mut valid = object([
                ("id", "valid".into()),
                ("call", call.into()),
                ("input", input),
                ("output", output),
            ]);
            if key == "stroke/facade" {
                let actual =
                    crate::corpus::stroke::facade(valid.as_dict().unwrap(), None, false).unwrap();
                let Variant::Dict(fields) = &mut valid else {
                    unreachable!()
                };
                *fields.get_mut("output").unwrap() = actual;
            }
            let mut diagnostics = Vec::new();
            let corrupt = malformed_fields("", &valid).into_iter().enumerate().map(
                |(index, (field, mut value))| {
                    let id = format!("bad-{index:04}");
                    let Variant::Dict(fields) = &mut value else {
                        unreachable!()
                    };
                    *fields.get_mut("id").unwrap() = id.as_str().into();
                    diagnostics.push((id, field));
                    value
                },
            );
            let cases = array(corrupt.chain(std::iter::once(valid.clone())));
            let fixture = record! {
                format: 1_i64, layer: key,
                oracle: record! { versions: record! { sample: "test" }, commit: "test", hash: "test" },
                cases: cases,
            };
            let path = dir.0.join("fixture.bin");
            let payload = variant::encode(&fixture).unwrap();
            fs::write(
                &path,
                [
                    b"GSCORP01".as_slice(),
                    &(payload.len() as u32).to_le_bytes(),
                    &payload,
                ]
                .concat(),
            )
            .unwrap();
            let report =
                CheckReport::from_result(FixtureRun::read(&path, None, &[]).unwrap().check())
                    .unwrap();
            assert_eq!(report.checked, diagnostics.len() + 1, "{key}: {report}");
            assert_eq!(report.failure_count(), diagnostics.len(), "{key}: {report}");
            let messages = report.to_string();
            for (id, field) in &diagnostics {
                assert!(
                    messages
                        .lines()
                        .any(|line| line.contains(&format!("case {id:?}")) && line.contains(field)),
                    "{key}: {id} did not name {field}"
                );
            }
            let summary = rebuild_precision(std::slice::from_ref(&path), None, &[], None).unwrap();
            assert!(
                summary.contains(&format!("{} failed without a departure", diagnostics.len())),
                "{key}: {summary}"
            );
            for (id, field) in &diagnostics {
                let hash = sha256_hex(id.as_bytes());
                assert!(
                    summary.contains(&format!("SHA-256 {hash}: {field}")),
                    "{key}: {hash} did not name {field}"
                );
            }
        }
    }

    struct PrecisionTestDir(std::path::PathBuf);

    impl Drop for PrecisionTestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
