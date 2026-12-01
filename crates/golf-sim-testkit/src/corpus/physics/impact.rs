use golf_sim_conditions::grounds::CourseGround;
use golf_sim_course::course::Course;
use std::cell::Cell;

use golf_sim_base::{
    Real, Surface, Vec2, Vec3, fm,
    trace::NoProbe,
    variant::{Components, Dict, FloatWidth, Variant},
};
use golf_sim_physics::{
    impact,
    plane::PlaneGround,
    samplers::{AirSample, GroundSample, GroundSampler},
    strike::{self, PreImpact},
    tunables as t,
    values::{BallSpec, ClubCategory, ClubSpec, Contact, Delivery, Launch, Lie, ShotRequest},
};

use super::values::version;
use crate::corpus::{
    child,
    read::{self, FieldError, Read},
    rules::choice,
};

pub(in crate::corpus) fn base_read_only(header: &Dict) -> bool {
    // The recorder in 0.9.1 stopped tracing samples taken by the strike arc.
    child(header, "oracle")
        .and_then(|oracle| child(oracle, "versions"))
        .and_then(|versions| versions.get("GolfSim.VERSION"))
        .and_then(Variant::as_str)
        .and_then(version)
        .is_some_and(|version| version >= (0, 9, 1))
}

pub const EIGHT_SINGLE_PRECISION_STEPS: Real = 8.0 / (1 << 23) as Real;

fn vector(v: Vec3) -> Variant {
    Variant::Vector3(Components {
        values: [v.x, v.y, v.z],
        width: FloatWidth::Double,
    })
}

fn turf_point(point: Option<Vec3>) -> Variant {
    vector(point.unwrap_or(Vec3::new(Real::INFINITY, Real::INFINITY, Real::INFINITY)))
}

macro_rules! record {
    ($($key:ident: $value:expr),+ $(,)?) => {
        Variant::Dict(Dict::new(vec![$((stringify!($key).into(), ($value).into())),+]))
    };
}

macro_rules! read_fields {
    ($record:expr, $type:ident, $($key:ident),+ $(,)?) => {
        $type { $($key: read::real_at($record, stringify!($key))?),+ }
    };
    ($record:expr, $type:ident { $($name:ident: $other:expr),+ }, $($key:ident),+ $(,)?) => {
        $type { $($name: $other,)+ $($key: read::real_at($record, stringify!($key))?),+ }
    };
}

const CATEGORIES: [ClubCategory; 6] = [
    ClubCategory::Driver,
    ClubCategory::Wood,
    ClubCategory::Hybrid,
    ClubCategory::Iron,
    ClubCategory::Wedge,
    ClubCategory::Putter,
];

pub(super) fn club(value: &Variant) -> Read<ClubSpec> {
    let input = read::dict(value)?;
    Ok(read_fields!(
        input,
        ClubSpec {
            id: read::text_at(input, "id")?.to_owned(),
            category: read::at(input, "category", |code| choice(&CATEGORIES, code))?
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
    ))
}

pub(super) fn delivery(value: &Variant) -> Read<Delivery> {
    let input = read::dict(value)?;
    Ok(read_fields!(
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
    ))
}

pub(super) fn ball(value: &Variant) -> Read<BallSpec> {
    let input = read::dict(value)?;
    Ok(read_fields!(
        input,
        BallSpec,
        mass_kg,
        radius_m,
        inertia_factor
    ))
}

pub(super) fn lie(value: &Variant) -> Read<Lie> {
    let input = read::dict(value)?;
    Ok(read_fields!(
        input,
        Lie {
            surface: read::at(input, "surface", |code| choice(Surface::ALL, code))?
        },
        ball_height_m,
        grass_height_m,
        grass_density,
        sand_firmness,
    ))
}

fn strike_request(value: &Variant) -> Read<ShotRequest> {
    let req = read::dict(value)?;
    let mut request = ShotRequest::new(
        read::at(req, "club", club)?,
        read::at(req, "ball", ball)?,
        read::at(req, "delivery", delivery)?,
        read::at(req, "lie", lie)?,
    );
    request.position = read::vec3_at(req, "position")?;
    request.aim = read::vec3_at(req, "aim")?;
    let temperature = read::real_at(req, "ball_temperature_c")?;
    request.ball_temperature_c = (!temperature.is_nan()).then_some(temperature);
    Ok(request)
}

pub(super) fn ground_sample(value: &Variant) -> Read<GroundSample> {
    let input = read::dict(value)?;
    let real = |name| read::real_at(input, name);
    Ok(GroundSample {
        surface: read::at(input, "surface", |code| choice(Surface::ALL, code))?,
        normal: read::vec3_at(input, "normal")?,
        height_m: real("height_m")?,
        firmness: real("firmness")?,
        moisture: real("moisture")?,
        green_speed_m: real("green_speed_m")?,
        grass_height_m: real("grass_height_m")?,
        grass_density: real("grass_density")?,
    })
}

fn plane(ground: &Dict) -> Read<PlaneGround> {
    let mut plane = PlaneGround::new(
        read::at(ground, "base", ground_sample)?,
        read::vec3_at(ground, "origin")?,
    );
    let patches = read::list_at(ground, "patches", |patch| {
        let patch = read::dict(patch)?;
        Ok((
            read::vec2_at(patch, "min")?,
            read::vec2_at(patch, "max")?,
            read::at(patch, "sample", ground_sample)?,
        ))
    })?;
    for (min, max, sample) in patches {
        plane.add_patch(min, max, sample);
    }
    Ok(plane)
}

fn divot(value: &Variant) -> Read<DivotGround> {
    let params = read::dict(value)?;
    Ok(read_fields!(params, DivotGround, depth, back))
}

struct DivotGround {
    depth: Real,
    back: Real,
}

impl GroundSampler for DivotGround {
    fn sample_ground(&self, x: Real, z: Real) -> GroundSample {
        // The reference test sampler takes a Vector3 even when called with scalar x and z.
        let x = Real::from(x as f32);
        let z = Real::from(z as f32);
        let inside = x.abs() < 0.03 && z >= -0.05 && z <= self.back;
        GroundSample {
            height_m: if inside { -self.depth } else { 0.0 },
            ..GroundSample::default()
        }
    }
}

struct GroundReads<'a> {
    reads: &'a [Variant],
    arc_course: Option<&'a CourseGround<'a>>,
    index: Cell<usize>,
    error: Cell<Option<String>>,
}

impl GroundReads<'_> {
    fn recorded(&self, x: Real, z: Real, strike: Option<Surface>) -> Result<GroundSample, String> {
        let i = self.index.get();
        if let Some(read) = self.reads.get(i) {
            let path = format!("input.ground_reads[{i}]");
            let in_read = |error: FieldError| error.within(&path);
            let read = read::dict(read).map_err(in_read)?;
            for (axis, actual) in [("x", x), ("z", z)] {
                let expected = read::real_at(read, axis).map_err(in_read)?;
                if !actual.is_finite()
                    || !expected.is_finite()
                    || (actual - expected).abs()
                        > expected.abs().max(1.0) * EIGHT_SINGLE_PRECISION_STEPS
                {
                    return Err(format!(
                        "{path}.{axis}: requested {actual}, recorded {expected}"
                    ));
                }
            }
            let sample = read::at(read, "sample", ground_sample).map_err(in_read)?;
            self.index.set(i + 1);
            return Ok(sample);
        }
        // The reference recorder hooks the base-height read. Its strike sampler
        // also reads the arc, but those reads are absent from newer traces.
        if let Some((surface, course)) = strike.zip(self.arc_course) {
            return Ok(course.sample_strike_ground(x, z, surface));
        }
        Err(format!("input.ground_reads[{i}]: no sample for ({x}, {z})"))
    }

    fn sample(&self, x: Real, z: Real, strike: Option<Surface>) -> GroundSample {
        match self.recorded(x, z, strike) {
            Ok(sample) => sample,
            Err(error) => {
                self.error.set(self.error.take().or(Some(error)));
                GroundSample::default()
            }
        }
    }
}

impl GroundSampler for GroundReads<'_> {
    fn sample_ground(&self, x: Real, z: Real) -> GroundSample {
        self.sample(x, z, None)
    }

    fn sample_strike_ground(&self, x: Real, z: Real, lie_surface: Surface) -> GroundSample {
        self.sample(x, z, Some(lie_surface))
    }
}

pub(in crate::corpus) fn unsupported_ground(input: &Dict) -> Option<String> {
    let ground = input.get("ground")?.as_dict()?;
    let kind = ground.get("kind")?.as_str()?;
    match kind {
        "plane" | "course_ground" => None,
        "test_sampler" if is_divot_ground(ground) => None,
        _ => Some(format!("unsupported ground sampler {kind:?}")),
    }
}

fn is_divot_ground(ground: &Dict) -> bool {
    ground
        .get("script")
        .and_then(Variant::as_str)
        .and_then(|script| script.rsplit("::").next())
        == Some("DivotGround")
}

enum GroundTrace {
    Full,
    BaseOnly,
    Optional,
}

impl GroundTrace {
    fn before_ball(base_read_only: bool) -> Self {
        if base_read_only {
            Self::BaseOnly
        } else {
            Self::Full
        }
    }
}

fn with_ground<T>(
    input: &Dict,
    course: Option<&Course>,
    trace: GroundTrace,
    run: impl FnOnce(&dyn GroundSampler) -> T,
) -> Result<T, String> {
    let ground = read::input_at(input, "ground", read::dict)?;
    let in_ground = |error: FieldError| error.within("ground").within("input");
    Ok(match read::text_at(ground, "kind").map_err(in_ground)? {
        "plane" => run(&plane(ground).map_err(in_ground)?),
        "course_ground" => {
            let number = |key| read::real_at(ground, key).map_err(in_ground);
            let course = match course {
                Some(course) => Some(CourseGround::new(
                    course,
                    number("firmness")?,
                    number("moisture")?,
                    number("green_speed_m")?,
                )),
                None => None,
            };
            let Some(reads) = input.get("ground_reads") else {
                if matches!(trace, GroundTrace::Optional) {
                    return Ok(run(course.as_ref().ok_or(
                        "course ground has neither a course identity nor ground reads",
                    )?));
                }
                return Err("input.ground_reads: missing base read".into());
            };
            let Variant::Array(reads) = reads else {
                return Err("input.ground_reads: expected an array".into());
            };
            let base_read_only = matches!(trace, GroundTrace::BaseOnly);
            if base_read_only && reads.items.len() != 1 {
                return Err(format!(
                    "input.ground_reads: expected one base read, recorded {}",
                    reads.items.len()
                ));
            }
            let ground = GroundReads {
                reads: &reads.items,
                arc_course: course.as_ref().filter(|_| base_read_only),
                index: Cell::default(),
                error: Cell::default(),
            };
            let output = run(&ground);
            if let Some(error) = ground.error.take() {
                return Err(error);
            }
            if ground.index.get() != ground.reads.len() {
                return Err(format!(
                    "input.ground_reads[{}]: sample was not requested",
                    ground.index.get()
                ));
            }
            output
        }
        "test_sampler" if is_divot_ground(ground) => {
            run(&read::at(ground, "parameters", divot).map_err(in_ground)?)
        }
        kind => return Err(format!("unknown ground kind {kind}")),
    })
}

pub fn launch_output(launch: Launch) -> Variant {
    record! {
        position: vector(launch.position),
        velocity: vector(launch.velocity),
        spin: vector(launch.spin),
        aim: vector(launch.aim),
        ball_speed_mps: launch.readout.ball_speed_mps,
        launch_angle_rad: launch.readout.launch_angle_rad,
        launch_direction_rad: launch.readout.launch_direction_rad,
        spin_rate_rad_s: launch.readout.spin_rate_rad_s,
        spin_axis_rad: launch.readout.spin_axis_rad,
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
        turf_contact_start: turf_point(launch.turf_contact_start),
        turf_contact_end: turf_point(launch.turf_contact_end),
        turf_contact_depth_m: launch.turf_contact_depth_m,
        interference: launch.interference,
        ball_temperature_c: launch.ball_temperature_c,
    }
}

#[derive(Default)]
struct StrikeBounds {
    normal: Real,
    face_up: Real,
    velocity: Real,
    spin: [Real; 3],
}

#[derive(Clone, Copy)]
struct CollisionFrame<'a> {
    request: &'a ShotRequest,
    pre: PreImpact,
    head: impact::Head,
    approach: Vec3,
    temperature: Real,
}

#[derive(Default)]
struct CollisionBounds {
    error: StrikeBounds,
    velocity: Vec3,
    spin: Vec3,
}

fn strike_bounds(
    request: &ShotRequest,
    ground: &(impl GroundSampler + ?Sized),
    launch: &Dict,
) -> Read<StrikeBounds> {
    const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    let aim = Vec3::new(request.aim.x, 0.0, request.aim.z).normalized();
    let right = aim.cross(UP);
    let delivery = &request.delivery;
    let pre = strike::before_ball(request, aim, right, ground);
    let frame = CollisionFrame {
        request,
        pre,
        head: impact::head_orientation(
            &request.club,
            delivery,
            aim,
            right,
            pre.face_close_rad,
            pre.face_deloft_rad,
        ),
        approach: (aim * fm::cos(delivery.path_rad) + right * fm::sin(delivery.path_rad))
            * fm::cos(delivery.attack_rad)
            + UP * fm::sin(delivery.attack_rad),
        temperature: read::real_at(launch, "ball_temperature_c")?,
    };
    let contact = read::at(launch, "contact", read::index)?;
    let up = read::real_at(launch, "strike_up_m")?;
    let toe = read::real_at(launch, "strike_toe_m")?;
    let height = request.ball.radius_m + request.lie.ball_height_m;
    if pre.sand_fraction * pre.sand_blend > 0.0 {
        return Ok(frame
            .bunker_bounds(launch, height, toe, up, contact)?
            .unwrap_or_default());
    }
    Ok(collision(
        frame,
        height,
        toe,
        up,
        contact,
        Some(read::vec3_at(launch, "velocity")?),
    )
    .error)
}

fn launch_readouts_match(launch: &Dict, request: &ShotRequest) -> Read<bool> {
    const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    let velocity = read::vec3_at(launch, "velocity")?;
    let spin = read::vec3_at(launch, "spin")?;
    let forward = Vec3::new(request.aim.x, 0.0, request.aim.z).normalized();
    let right = forward.cross(UP);
    let horizontal = Vec2::new(velocity.dot(forward), velocity.dot(right));
    let side = (forward * horizontal.x + right * horizontal.y)
        .normalized()
        .cross(UP);
    let horizontal_spin = Vec2::new(spin.x, spin.z).length();
    let signed_spin = if spin.dot(side) < 0.0 {
        -horizontal_spin
    } else {
        horizontal_spin
    };
    let speed = velocity.length();
    let club_speed = request.delivery.club_speed_mps;
    let smash = if club_speed > 0.0 {
        speed / club_speed
    } else {
        0.0
    };
    // The core's snapshot preserves the doubles used to compute these readouts.
    for (key, derived) in [
        ("ball_speed_mps", speed),
        (
            "launch_angle_rad",
            fm::atan2(velocity.y, horizontal.length()),
        ),
        (
            "launch_direction_rad",
            fm::atan2(horizontal.y, horizontal.x),
        ),
        ("spin_rate_rad_s", spin.length()),
        ("spin_axis_rad", fm::atan2(-spin.y, signed_spin)),
        ("smash_factor", smash),
    ] {
        if read::real_at(launch, key)? != derived {
            return Ok(false);
        }
    }
    Ok(true)
}

impl CollisionFrame<'_> {
    fn face_height(self, center_y: Real, sole_y: Real, toe: Real) -> Option<Real> {
        let club = &self.request.club;
        if toe.abs() > club.face_half_width_m {
            return None;
        }
        let roll = if club.roll_radius_m > 0.0 {
            1.0 / club.roll_radius_m
        } else {
            0.0
        };
        let bulge = if club.bulge_radius_m > 0.0 {
            1.0 / club.bulge_radius_m
        } else {
            0.0
        };
        let bottom = -club.face_center_height_m;
        let top = club.face_height_m + bottom;
        let head = self.head;
        let derivative = head.face_up.y.abs()
            - roll
                * (bottom.abs().max(top.abs()) * head.normal.y.abs() + self.request.ball.radius_m);
        if derivative <= 0.0 {
            return None;
        }
        let sag = |u: Real, x: Real| 0.5 * (u * u * roll + x * x * bulge);
        let leading_y = head.face_up.y * bottom - head.normal.y * sag(bottom, 0.0);
        let residual = |u| {
            let normal =
                (head.normal + head.face_up * (u * roll) + head.toe * (toe * bulge)).normalized();
            center_y
                - normal.y * self.request.ball.radius_m
                - (head.face_up.y * u + head.toe.y * toe - head.normal.y * sag(u, toe))
                + leading_y
                - sole_y
        };
        let (mut lo, mut hi) = (bottom, top);
        let sign = residual(lo).signum();
        if residual(hi).signum() == sign {
            return None;
        }
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            if residual(mid).signum() == sign {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(0.5 * (lo + hi))
    }

    fn bunker_bounds(
        self,
        launch: &Dict,
        center_y: Real,
        toe: Real,
        up: Real,
        contact: usize,
    ) -> Read<Option<StrikeBounds>> {
        const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);
        let pre = self.pre;
        let face = Contact::Face as usize;
        if contact != face || self.request.club.category == ClubCategory::Driver {
            return Ok(None);
        }
        let Some(direct_up) = self.face_height(center_y, pre.sole_height_m, toe) else {
            return Ok(None);
        };
        if (direct_up - up).abs() > 1e-12 {
            return Ok(None);
        }
        let direct = collision(self, center_y, toe, direct_up, face, None);

        let supported_y = self.request.ball.radius_m + self.request.lie.ball_height_m.max(0.0);
        let sole_y = pre.sole_height_m.max(0.0);
        let Some(supported_up) = self.face_height(supported_y, sole_y, toe) else {
            return Ok(None);
        };
        let supported_frame = Self {
            pre: PreImpact {
                club_speed_mps: pre.club_speed_mps,
                ..PreImpact::default()
            },
            ..self
        };
        let supported = collision(supported_frame, supported_y, toe, supported_up, face, None);

        let speed = supported.velocity.length();
        let speed_error = supported.error.velocity;
        if speed <= speed_error || speed_error == 0.0 || direct.error.velocity == 0.0 {
            return Ok(None);
        }
        let step = Real::from(f32::EPSILON);
        let weight = t::SAND_FACE_WEIGHT;
        let direction = supported
            .velocity
            .normalized()
            .lerp(self.head.normal, weight)
            + UP * (fm::sin(pre.sand_bounce_rad) * t::SAND_BOUNCE_LAUNCH_GAIN);
        let direction_error =
            (1.0 - weight) * 2.0 * speed_error / speed + 8.0 * step * (1.0 + direction.length());
        if direction.length() <= direction_error {
            return Ok(None);
        }
        let keep_speed = 1.0 - t::SAND_OPEN_SPEED_LOSS * pre.sand_opening;
        let keep_spin = t::SAND_SPIN_KEEP * (1.0 - t::SAND_OPEN_SPIN_LOSS * pre.sand_opening);
        let splash_velocity = direction.normalized() * (speed * keep_speed);
        let splash_error =
            keep_speed.abs() * (speed_error + 2.0 * speed * direction_error / direction.length());
        let fraction = pre.sand_fraction;
        let blend = pre.sand_blend;
        let access = golf_sim_base::num::lerpf(pre.direct_sand_access, 1.0, fraction);
        let transfer = pre.sand_transfer * access;
        let sand_velocity = supported.velocity.lerp(splash_velocity, fraction) * transfer;
        let sand_spin = supported.spin.lerp(supported.spin * keep_spin, fraction)
            * transfer
            * pre.sand_spin_transfer;
        let velocity = direct.velocity.lerp(sand_velocity, blend);
        let spin = direct.spin.lerp(sand_spin, blend);
        if (read::vec3_at(launch, "velocity")? - velocity).length()
            > 1e-10 * velocity.length().max(1.0)
            || (read::vec3_at(launch, "spin")? - spin).length() > 1e-10 * spin.length().max(1.0)
            || !launch_readouts_match(launch, self.request)?
        {
            return Ok(None);
        }

        // The two contact branches have different errors and different spin and speed weights.
        let mix_error = |direct_error, supported_error, splash_error, transfer| {
            (1.0 - blend) * direct_error
                + blend * transfer * ((1.0 - fraction) * supported_error + fraction * splash_error)
        };
        let velocity = mix_error(direct.error.velocity, speed_error, splash_error, transfer)
            + 8.0 * step * (direct.velocity.length() + sand_velocity.length());
        let axis = |direct_error: Real, clean: Real, direct_spin: Real, sand_spin: Real| {
            mix_error(
                direct_error,
                clean,
                clean * keep_spin.abs(),
                transfer * pre.sand_spin_transfer,
            ) + 8.0 * step * (direct_spin.abs() + sand_spin.abs())
        };
        let [direct_x, direct_y, direct_z] = direct.error.spin;
        let [clean_x, clean_y, clean_z] = supported.error.spin;
        let spin = [
            axis(direct_x, clean_x, direct.spin.x, sand_spin.x),
            axis(direct_y, clean_y, direct.spin.y, sand_spin.y),
            axis(direct_z, clean_z, direct.spin.z, sand_spin.z),
        ];
        Ok(Some(StrikeBounds {
            velocity,
            spin,
            ..direct.error
        }))
    }
}

fn collision(
    frame: CollisionFrame<'_>,
    center_y: Real,
    actual_toe: Real,
    up: Real,
    contact: usize,
    reported_velocity: Option<Vec3>,
) -> CollisionBounds {
    use golf_sim_base::Basis;

    const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);

    let CollisionFrame {
        request,
        pre,
        head,
        approach,
        temperature,
    } = frame;
    let club = &request.club;
    let ball = &request.ball;
    let delivery = &request.delivery;
    let step = Real::from(f32::EPSILON);
    let toe = delivery.strike_toe_m;
    if ![
        Contact::Face,
        Contact::LeadingEdge,
        Contact::TopEdge,
        Contact::SideEdge,
    ]
    .into_iter()
    .any(|kind| contact == kind as usize)
    {
        return CollisionBounds::default();
    }
    let curvature = |radius| if radius > 0.0 { 1.0 / radius } else { 0.0 };
    let roll = curvature(club.roll_radius_m);
    let bulge = curvature(club.bulge_radius_m);
    let face_normal = |height| {
        (head.normal + head.face_up * (height * roll) + head.toe * (toe * bulge)).normalized()
    };
    let offset = |toe, up| {
        head.face_up * up + head.toe * toe
            - head.normal * (0.5 * (up * up * roll + toe * toe * bulge))
    };
    // The reference builds its contact frame at the ball, so no course height enters it.
    let local_scale =
        center_y.abs() + ball.radius_m + up.abs() + toe.abs() + club.face_center_height_m;
    let dy = (Real::from(center_y as f32) - center_y).abs() + 8.0 * step * local_scale;

    let (normal, dn, dup, edge_distance, offset_error) = if contact == Contact::Face as usize {
        let face_limit = club
            .face_center_height_m
            .max((club.face_height_m - club.face_center_height_m).abs());
        let derivative =
            head.face_up.y.abs() - roll * (face_limit * head.normal.y.abs() + ball.radius_m);
        if derivative <= 0.0 {
            return CollisionBounds::default();
        }
        let dup = dy / derivative;
        if up - dup < -club.face_center_height_m
            || up + dup > club.face_height_m - club.face_center_height_m
        {
            return CollisionBounds::default();
        }
        (
            face_normal(up),
            roll * dup + EIGHT_SINGLE_PRECISION_STEPS,
            dup,
            0.0,
            dup * (1.0 + roll * (up.abs() + 0.5 * dup)),
        )
    } else {
        // Bound the extended-face tangency before finding the first sphere/edge root.
        let sole = |h| {
            center_y - face_normal(h).y * ball.radius_m - offset(toe, h).y
                + offset(0.0, -club.face_center_height_m).y
        };
        let mut tangent_up = 0.0;
        for _ in 0..6 {
            let derivative = (sole(tangent_up + 0.0001) - sole(tangent_up - 0.0001)) / 0.0002;
            if derivative.abs() <= 1e-5 {
                return CollisionBounds::default();
            }
            tangent_up += (pre.sole_height_m - sole(tangent_up)) / derivative;
        }
        let derivative = head.face_up.y.abs()
            - roll * ((tangent_up.abs() + ball.radius_m) * head.normal.y.abs() + ball.radius_m);
        if derivative <= 0.0 {
            return CollisionBounds::default();
        }
        let dup = (dy + (pre.sole_height_m - sole(tangent_up)).abs()) / derivative;
        if dup > ball.radius_m {
            return CollisionBounds::default();
        }
        let to_edge = face_normal(tangent_up) * ball.radius_m + offset(toe, tangent_up)
            - offset(actual_toe, up);
        let perpendicular = to_edge.slide(approach);
        let chord2 = ball.radius_m * ball.radius_m - perpendicular.length_squared();
        let world_error = 1.5 * step * (2.0 * local_scale + tangent_up.abs());
        let dperp = world_error + dup * (1.0 + roll * (ball.radius_m + tangent_up.abs() + dup));
        let dc = dperp * (2.0 * perpendicular.length() + dperp);
        if chord2 <= dc {
            return CollisionBounds::default();
        }
        let chord = fm::sqrt(chord2);
        let droot = dc / (chord + fm::sqrt(chord2 - dc));
        let normal = (perpendicular + approach * chord).normalized();
        let dn = (dperp + droot + world_error) / ball.radius_m + EIGHT_SINGLE_PRECISION_STEPS;
        (
            normal,
            dn,
            dup,
            Vec2::new(toe - actual_toe, tangent_up - up).length(),
            0.0,
        )
    };
    let face_offset = offset(actual_toe, up);
    let rc = face_offset + head.forward * club.cg_depth_m
        - head.up * club.cg_up_m
        - head.toe * club.cg_toe_m;

    // The contact point, face center and three CG additions are written into vectors.
    // The point cancels in the arm subtraction, so only the latter four stores enter.
    let world_scale = local_scale + rc.length();
    let drc = 2.0 * step * world_scale + offset_error + 8.0 * step * rc.length();
    let rb = -normal * ball.radius_m;
    let drb = ball.radius_m * dn;
    let ib = ball.moment_of_inertia();
    let inertia = |v: Vec3| {
        head.forward * (head.forward.dot(v) / club.moi_forward)
            + head.up * (head.up.dot(v) / club.moi_vertical)
            + head.toe * (head.toe.dot(v) / club.moi_heel_toe)
    };
    let inv_ic = 1.0
        / club
            .moi_forward
            .min(club.moi_vertical)
            .min(club.moi_heel_toe);
    let k_min = 1.0 / ball.mass_kg + 1.0 / club.head_mass_kg;
    let k_norm = k_min + rb.length_squared() / ib + rc.length_squared() * inv_ic;
    let dk = (2.0 * rb.length() + drb) * drb / ib
        + (2.0 * rc.length() + drc) * drc * inv_ic
        + 16.0 * step * k_norm;
    let response = |v| v * k_min - rb.cross(rb.cross(v)) / ib - rc.cross(inertia(rc.cross(v)));
    let [x, y, z] = [Vec3::new(1.0, 0.0, 0.0), UP, Vec3::new(0.0, 0.0, 1.0)].map(response);
    let k = Basis {
        rows: [
            Vec3::new(x.x, y.x, z.x),
            Vec3::new(x.y, y.y, z.y),
            Vec3::new(x.z, y.z, z.z),
        ],
    };
    let incoming = -approach * (pre.club_speed_mps * (1.0 + toe / club.arc_radius_m));
    let speed = incoming.length();
    let un = incoming.dot(normal);
    let dun = speed * (dn + 4.0 * step);
    let slip = incoming - normal * un;
    let dslip = dun + (un.abs() + dun) * dn + 4.0 * step * speed;
    let toe_axis = head.toe.slide(normal).normalized();
    let up_axis = normal.cross(toe_axis);
    let dtoe = 2.0 * dn / head.toe.slide(normal).length();
    let dup_axis = dn + dtoe;
    let cor_slope = if matches!(club.category, ClubCategory::Driver | ClubCategory::Putter) {
        0.0
    } else {
        t::COR_SPEED_SLOPE + club.cor_speed_slope_delta
    };
    let e = if cor_slope == 0.0 {
        club.cor
    } else {
        (club.cor + cor_slope * (t::COR_REFERENCE_SPEED + un)).min(t::COR_LOW_SPEED_MAX)
    };
    let contact_cor =
        1.0 - club.cor_falloff_toe * actual_toe * actual_toe - club.cor_falloff_up * up * up;
    let edge_cor = 1.0
        - (1.0 - t::EDGE_COR_FACTOR)
            * golf_sim_base::num::smoothstep(0.0, t::EDGE_COR_BLEND_M, edge_distance);
    let restitution = ((e * contact_cor
        + t::COR_PER_DEGREE_C * (temperature - t::COR_TEMPERATURE_REFERENCE_C))
        * edge_cor
        * (1.0 - pre.cushion * t::INTERFERENCE_COR_LOSS))
        .clamp(0.05, 0.95);
    let de = (contact_cor.abs() + 1.0) * cor_slope.abs() * dun
        + if contact == Contact::Face as usize {
            e.abs() * club.cor_falloff_up.abs() * (2.0 * up.abs() + dup) * dup
        } else {
            1.5 * (1.0 - t::EDGE_COR_FACTOR) * dup / t::EDGE_COR_BLEND_M
        };
    let keep = 1.0 - pre.interference * t::INTERFERENCE_TANGENTIAL_LOSS;
    let kt = club.tangential_restitution_toe * keep;
    let ku = (club.tangential_restitution_up
        + club.tangential_restitution_speed_slope
            * (t::COR_REFERENCE_SPEED + un).clamp(0.0, t::TANGENTIAL_SPEED_RANGE_MPS))
        * keep;
    let dku = club.tangential_restitution_speed_slope.abs() * dun * keep.abs();
    let target = normal * (-restitution * un)
        - toe_axis * (kt * slip.dot(toe_axis))
        - up_axis * (ku * slip.dot(up_axis));
    let unconstrained = k.inverse().xform(target - incoming);
    let impulse_error = (restitution * dun
        + (un.abs() + dun) * de
        + restitution * un.abs() * dn
        + kt.abs() * (2.0 * slip.length() * dtoe + dslip)
        + ku.abs() * (2.0 * slip.length() * dup_axis + dslip)
        + dku * (slip.length() + dslip)
        + dk * unconstrained.length()
        + 8.0 * step * speed)
        / k_min;
    let mu = club.face_friction
        * (1.0 - pre.interference * t::INTERFERENCE_FRICTION_LOSS)
        * fm::exp(-t::GRASS_FILM_FRICTION_DECAY * pre.grass_film);
    let jn = unconstrained.dot(normal);
    let tangent = unconstrained - normal * jn;
    let dj_n = impulse_error + unconstrained.length() * dn;
    let cone_error = impulse_error + (1.0 + mu.abs()) * dj_n + jn.abs() * dn;
    let cone_margin = mu * jn - tangent.length();
    let (impulse, dv) = if jn > dj_n && cone_margin > cone_error {
        (unconstrained, impulse_error / ball.mass_kg)
    } else if cone_margin < -cone_error && slip.length() > dslip {
        let dir = normal - slip.normalized() * mu;
        let ddir = dn + mu.abs() * 2.0 * dslip / slip.length();
        let denominator = normal.dot(k.xform(dir));
        let db = dk * (dir.length() + ddir) + k_norm * (ddir + dn * dir.length());
        let a = -(1.0 + restitution) * un;
        let da = (1.0 + restitution) * dun + (un.abs() + dun) * de;
        if denominator <= db {
            return CollisionBounds::default();
        }
        let quotient = a / denominator;
        let dq = (da + quotient.abs() * db) / (denominator - db);
        (
            dir * quotient,
            (dir.length() * dq + (quotient.abs() + dq) * ddir) / ball.mass_kg,
        )
    } else {
        return CollisionBounds {
            error: StrikeBounds {
                normal: dn,
                face_up: dup,
                ..StrikeBounds::default()
            },
            ..CollisionBounds::default()
        };
    };
    let computed_velocity = impulse / ball.mass_kg * pre.direct_sand_access * pre.grass_transfer;
    let computed_spin = rb.cross(impulse) / ib * pre.direct_sand_access * pre.grass_transfer;
    let velocity = reported_velocity.unwrap_or(computed_velocity);
    let factor = (pre.direct_sand_access * pre.grass_transfer).abs();
    let mut dv = dv * factor + 8.0 * step * velocity.length();
    if reported_velocity.is_some() && club.category == ClubCategory::Driver {
        // Clamping the velocity to the smash-limit ball is a nonexpansive projection.
        dv += 4.0 * step * velocity.length();
    }
    // Spin is r_ball × (m * velocity) / inertia, including the same final scaling as velocity.
    let spin = [
        ((normal.y, normal.z), (velocity.y, velocity.z)),
        ((normal.z, normal.x), (velocity.z, velocity.x)),
        ((normal.x, normal.y), (velocity.x, velocity.y)),
    ]
    .map(|((a, b), (v, w))| {
        let component = (a.abs() + b.abs()) * dv
            + dn * (v.abs() + w.abs() + 2.0 * dv)
            + 8.0 * step * ((a * w).abs() + (b * v).abs());
        component / (ball.radius_m * ball.inertia_factor)
    });
    CollisionBounds {
        error: StrikeBounds {
            normal: dn,
            face_up: dup,
            velocity: dv,
            spin,
        },
        velocity: computed_velocity,
        spin: computed_spin,
    }
}

fn check_strike_fields(expected: &Dict, actual: &Dict) -> Result<(), String> {
    if expected.get("contact") != actual.get("contact") {
        return Err("contact kind differs".into());
    }
    for key in [
        "velocity",
        "spin",
        "ball_speed_mps",
        "launch_angle_rad",
        "launch_direction_rad",
        "spin_rate_rad_s",
        "spin_axis_rad",
        "smash_factor",
        "face_angle_rad",
        "dynamic_loft_rad",
        "face_to_path_rad",
        "spin_loft_rad",
        "strike_toe_m",
        "strike_up_m",
    ] {
        let Some(value) = actual.get(key) else {
            continue;
        };
        let finite = match value {
            Variant::Vector3(v) => v.values.iter().all(|n| n.is_finite()),
            Variant::Float(f) => f.value().is_finite(),
            _ => false,
        };
        if !finite {
            return Err(format!("core {key} is not finite"));
        }
    }
    Ok(())
}

fn exceeds_strike_row(a: Real, b: Real, scale: Real) -> bool {
    (a - b).abs()
        > 1e-6_f64
            .max(1e-5 * a.abs().max(b.abs()))
            .max(EIGHT_SINGLE_PRECISION_STEPS * scale)
}

pub(in crate::corpus) fn verify_strike_rounding(
    expected: &Dict,
    actual: &Dict,
    request: &ShotRequest,
    ground: &(impl GroundSampler + ?Sized),
) -> Result<(), String> {
    check_strike_fields(expected, actual)?;
    let computed = |error: FieldError| error.within("computed launch");
    let recorded = |key| read::vec3_at(expected, key).map_err(|error| error.within("launch"));
    let bounds = strike_bounds(request, ground, actual).map_err(computed)?;
    let a = recorded("position")?;
    let b = read::vec3_at(actual, "position").map_err(computed)?;
    let position_bound = 4.0
        * f32::EPSILON as Real
        * [a.x, a.y, a.z, b.x, b.y, b.z]
            .into_iter()
            .map(Real::abs)
            .fold(1.0, Real::max);
    for (key, allowed) in [
        ("position", [position_bound; 3]),
        ("velocity", [bounds.velocity; 3]),
        ("spin", bounds.spin),
    ] {
        let a = recorded(key)?;
        let b = read::vec3_at(actual, key).map_err(computed)?;
        for ((axis, delta), bound) in ["x", "y", "z"]
            .into_iter()
            .zip([(a.x - b.x).abs(), (a.y - b.y).abs(), (a.z - b.z).abs()])
            .zip(allowed)
        {
            if !delta.is_finite() || !bound.is_finite() || delta > bound {
                return Err(format!(
                    "launch.{key}.{axis}: {delta:.6e} exceeds strike rounding bound {bound:.6e}"
                ));
            }
        }
    }
    Ok(())
}

pub(in crate::corpus) fn compare_launch_rounding(
    case: &Dict,
    expected: &Dict,
    actual: &mut Dict,
    request: &ShotRequest,
    ground: &(impl GroundSampler + ?Sized),
    drift: bool,
) -> Result<(), String> {
    check_strike_fields(expected, actual)?;
    let id = read::text_at(case, "id")?;
    let needs_bound = actual.entries().iter().any(|(key, value)| {
        let Some(reference) = key.as_str().and_then(|key| expected.get(key)) else {
            return false;
        };
        match (value, reference) {
            (Variant::Vector3(a), Variant::Vector3(b))
                if key.as_str() == Some("spin") || key.as_str() == Some("velocity") =>
            {
                let scale = b.values.into_iter().map(Real::abs).fold(1.0, Real::max);
                a.values
                    .into_iter()
                    .zip(b.values)
                    .any(|(a, b)| exceeds_strike_row(a, b, scale))
            }
            (Variant::Float(a), Variant::Float(b)) => exceeds_strike_row(a.value(), b.value(), 1.0),
            _ => false,
        }
    });
    if !needs_bound {
        return Ok(());
    }
    let computed = |error: FieldError| error.within("computed launch");
    let bounds = strike_bounds(request, ground, actual).map_err(computed)?;
    let velocity = read::vec3_at(actual, "velocity").map_err(computed)?;
    let spin = read::vec3_at(actual, "spin").map_err(computed)?;
    let dynamic_loft = read::real_at(actual, "dynamic_loft_rad").map_err(computed)?;
    let spin_loft = read::real_at(actual, "spin_loft_rad").map_err(computed)?;
    let spin_bound = Vec3::new(bounds.spin[0], bounds.spin[1], bounds.spin[2]).length();
    let direction = |radius: Real, length: Real| {
        if radius < length {
            fm::asin(radius / length)
        } else {
            0.0
        }
    };
    let heading = direction(bounds.velocity, Vec2::new(velocity.x, velocity.z).length());
    let loft = direction(bounds.velocity, velocity.length());
    let face = direction(bounds.normal, fm::cos(dynamic_loft).abs());
    let spin_axis = direction(spin_bound, spin.length());
    let contact_normal = direction(bounds.normal, 1.0);
    let spin_loft = spin_loft_rounding_bound(spin_loft) + contact_normal;
    for (key, bound) in [
        ("ball_speed_mps", bounds.velocity),
        ("launch_angle_rad", loft),
        ("launch_direction_rad", heading),
        ("spin_rate_rad_s", spin_bound),
        ("spin_axis_rad", spin_axis),
        (
            "smash_factor",
            bounds.velocity / request.delivery.club_speed_mps.max(1.0),
        ),
        ("face_angle_rad", face),
        ("dynamic_loft_rad", contact_normal),
        ("face_to_path_rad", face),
        ("spin_loft_rad", spin_loft),
        ("strike_up_m", bounds.face_up),
        ("velocity", bounds.velocity),
        ("spin", spin_bound),
    ] {
        let (Some(reference), Some(computed)) = (expected.get(key), actual.get_mut(key)) else {
            continue;
        };
        let accept = |reference: Real, computed: Real, scale: Real, bound: Real| {
            let difference = (reference - computed).abs();
            let error = if key == "spin_axis_rad" {
                difference.min((std::f64::consts::TAU - difference).abs())
            } else {
                difference
            };
            let ordinary = 1e-6_f64
                .max(1e-5 * reference.abs().max(computed.abs()))
                .max(EIGHT_SINGLE_PRECISION_STEPS * scale.max(1.0));
            if difference > ordinary && (error <= ordinary || (bound.is_finite() && error <= bound))
            {
                crate::corpus::precision::diagnostic(format_args!(
                    "case {id} {key}: {error:.3e} within {:.3e} from contact operand rounding",
                    ordinary.max(bound)
                ));
                !drift
            } else {
                false
            }
        };
        match (reference, computed) {
            (Variant::Vector3(reference), Variant::Vector3(computed)) => {
                let scale = reference
                    .values
                    .into_iter()
                    .map(Real::abs)
                    .fold(1.0, Real::max);
                let axes = computed
                    .values
                    .iter_mut()
                    .zip(reference.values)
                    .zip(bounds.spin);
                for ((computed, reference), spin_bound) in axes {
                    let bound = if key == "spin" { spin_bound } else { bound };
                    if accept(reference, *computed, scale, bound) {
                        *computed = reference;
                    }
                }
            }
            (Variant::Float(reference), Variant::Float(computed))
                if accept(reference.value(), computed.value(), 1.0, bound) =>
            {
                *computed = *reference;
            }
            _ => {}
        }
    }
    Ok(())
}

pub(in crate::corpus) fn compare_shot_launch(
    expected: &Dict,
    actual: &mut Dict,
    compare: impl FnOnce(&Dict, &mut Dict) -> Result<(), String>,
) -> Result<(), String> {
    use golf_sim_physics::values::EventKind;
    let Some(expected_launch) = expected.get("launch").and_then(Variant::as_dict) else {
        return Ok(());
    };
    let Some(Variant::Dict(launch)) = actual.get_mut("launch") else {
        return Ok(());
    };

    let original = launch.clone();
    compare(expected_launch, launch)?;
    let corrected = launch.clone();
    let Some(Variant::Array(events)) = actual.get_mut("events") else {
        return Ok(());
    };
    let Some(Variant::Dict(event)) = events.items.first_mut() else {
        return Ok(());
    };
    let expected_events = match expected.get("events") {
        Some(events) => read::items(events).map_err(|error| error.within("events"))?,
        None => &[],
    };
    let Some(expected_event) = expected_events.first().and_then(Variant::as_dict) else {
        return Ok(());
    };
    let is_impact = |event: &Dict| {
        matches!(event.get("kind"), Some(Variant::Int(kind))
        if kind.value() == EventKind::Impact as i64)
    };
    if !is_impact(event) || !is_impact(expected_event) {
        return Ok(());
    }
    for key in ["velocity", "spin"] {
        if original.get(key) == event.get(key)
            && expected_launch.get(key) == expected_event.get(key)
            && let (Some(value), Some(slot)) = (corrected.get(key), event.get_mut(key))
        {
            *slot = value.clone();
        }
    }
    Ok(())
}

fn replay(
    case: &Dict,
    course: Option<&Course>,
    base_read_only: bool,
    drift: bool,
) -> Result<Variant, String> {
    let call = read::text_at(case, "call")?;
    let input = read::dict_at(case, "input")?;
    let real = |key| read::input_at(input, key, read::real);
    let point = |key| read::input_at(input, key, read::vec3);
    let result = match call {
        "club_impact.head_orientation" => {
            let head = impact::head_orientation(
                &read::input_at(input, "club", club)?,
                &read::input_at(input, "d", delivery)?,
                point("f")?,
                point("s")?,
                real("close_rad")?,
                real("deloft_rad")?,
            );
            record! {
                normal: vector(head.normal),
                face_up: vector(head.face_up),
                toe: vector(head.toe),
                forward: vector(head.forward),
                up: vector(head.up),
            }
        }
        "club_impact.sole_height_for_strike" => impact::sole_height_for_strike(
            &read::input_at(input, "club", club)?,
            &read::input_at(input, "ball", ball)?,
            &read::input_at(input, "d", delivery)?,
            &read::input_at(input, "lie", lie)?,
            real("up")?,
        )
        .into(),
        "strike_contact.before_ball" => {
            let mut request = ShotRequest::new(
                read::input_at(input, "club", club)?,
                BallSpec {
                    radius_m: real("ball_radius")?,
                    ..BallSpec::default()
                },
                read::input_at(input, "d", delivery)?,
                read::input_at(input, "lie", lie)?,
            );
            request.position = point("ground_point")?;
            let (forward, side) = (point("f")?, point("s")?);
            let before_ball = |sole_shift_m: Real| {
                let mut request = request.clone();
                request.delivery.sole_height_m += sole_shift_m;
                let trace = GroundTrace::before_ball(base_read_only);
                with_ground(input, course, trace, |ground| {
                    pre_impact_output(strike::before_ball(&request, forward, side, ground))
                })
            };
            let mut output = before_ball(0.0)?;
            if let Variant::Dict(actual) = &mut output {
                accept_turf_touch_rounding(case, actual, request.position.y, before_ball, drift)?;
            }
            output
        }
        "club_impact.strike" => {
            let request = read::input_at(input, "req", strike_request)?;
            let air = AirSample {
                temperature_c: read::input_at(input, "air", |air| {
                    read::real_at(read::dict(air)?, "temperature_c")
                })?,
                ..AirSample::default()
            };
            let expected = read::dict_at(case, "output")?;
            // The recorder attaches course traces to before_ball, leaving separate strike calls untraced.
            with_ground(input, course, GroundTrace::Optional, |ground| {
                let mut output =
                    launch_output(impact::strike(&request, &air, ground, &mut NoProbe));
                let Variant::Dict(actual) = &mut output else {
                    return Err("computed launch is not a Dictionary".to_owned());
                };
                if input.get("ground_reads").is_some() {
                    check_strike_fields(expected, actual)?;
                } else {
                    compare_launch_rounding(case, expected, actual, &request, ground, drift)?;
                }
                Ok(output)
            })??
        }
        _ => return Err(format!("unknown impact call {call}")),
    };
    Ok(result)
}

/// The arc meets the ground at the ball by construction, so the depth there is a rounding residue
/// of the ground height, which the reference reads in single precision. Its sign decides whether
/// the turf contact starts or ends at the ball, one sample away, or does not happen. The recorded
/// turf points are accepted when a sole height moved by no more than one single-precision step of
/// the ground height reproduces them.
fn accept_turf_touch_rounding(
    case: &Dict,
    actual: &mut Dict,
    ground_height_m: Real,
    before_ball: impl Fn(Real) -> Result<Variant, String>,
    drift: bool,
) -> Result<(), String> {
    const KEYS: [&str; 2] = ["turf_start", "turf_end"];
    let expected = read::dict_at(case, "output")?;
    let differs = |output: &Dict| {
        KEYS.iter()
            .any(|key| match (output.get(key), expected.get(key)) {
                (Some(Variant::Vector3(a)), Some(Variant::Vector3(b))) => {
                    let scale = b.values.into_iter().map(Real::abs).fold(1.0, Real::max);
                    a.values.into_iter().zip(b.values).any(|(a, b)| {
                        if a.is_finite() && b.is_finite() {
                            exceeds_strike_row(a, b, scale)
                        } else {
                            a != b
                        }
                    })
                }
                _ => false,
            })
    };
    if drift || !differs(actual) {
        return Ok(());
    }
    let height = ground_height_m.abs().max(1.0) as f32;
    let bound = Real::from(f32::from_bits(height.to_bits() + 1) - height);
    let shifts = [1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2, 1e-1, 1.0].map(|share| bound * share);
    for sole_shift in shifts.into_iter().flat_map(|shift| [shift, -shift]) {
        let Ok(Variant::Dict(shifted)) = before_ball(sole_shift) else {
            continue;
        };
        if differs(&shifted) {
            continue;
        }
        crate::corpus::precision::diagnostic(format_args!(
            "case {} turf points: reproduced with the sole height moved by {sole_shift:.3e} m",
            read::text_at(case, "id")?
        ));
        for key in KEYS {
            if let (Some(value), Some(slot)) = (expected.get(key), actual.get_mut(key)) {
                *slot = value.clone();
            }
        }
        return Ok(());
    }
    Ok(())
}

fn pre_impact_output(pre: PreImpact) -> Variant {
    record! {
        club_speed_mps: pre.club_speed_mps,
        face_close_rad: pre.face_close_rad,
        face_deloft_rad: pre.face_deloft_rad,
        interference: pre.interference,
        cushion: pre.cushion,
        sole_height_m: pre.sole_height_m,
        low_point_ahead_m: pre.low_point_ahead_m,
        low_point_height_m: pre.low_point_height_m,
        entry_behind_m: pre.entry_behind_m,
        turf_start: turf_point(pre.turf_start),
        turf_end: turf_point(pre.turf_end),
        turf_depth_m: pre.turf_depth_m,
        sand_fraction: pre.sand_fraction,
        sand_blend: pre.sand_blend,
        sand_transfer: pre.sand_transfer,
        sand_bounce_rad: pre.sand_bounce_rad,
        sand_opening: pre.sand_opening,
        direct_sand_access: pre.direct_sand_access,
        sand_spin_transfer: pre.sand_spin_transfer,
        grass_transfer: pre.grass_transfer,
        grass_film: pre.grass_film,
    }
}

pub const SPIN_LOFT_CASES: [&str; 3] = [
    "suite/test_contact/test_difficult_lie_launches_change_smoothly/001343",
    "suite/test_contact/test_difficult_lie_launches_change_smoothly/001423",
    "suite/test_contact/test_difficult_lie_launches_change_smoothly/001427",
];

fn spin_loft_rounding_bound(angle: Real) -> Real {
    let dot = fm::cos(angle);
    let lower = fm::acos((dot + EIGHT_SINGLE_PRECISION_STEPS).min(1.0));
    let upper = fm::acos((dot - EIGHT_SINGLE_PRECISION_STEPS).max(-1.0));
    (angle - lower).max(upper - angle)
}

pub(in crate::corpus) fn compare(
    case: &Dict,
    course: Option<&Course>,
    base_read_only: bool,
    drift_report: bool,
) -> Result<Variant, String> {
    crate::corpus::precision::validate_impact(case)?;
    let mut actual = replay(case, course, base_read_only, drift_report)?;
    if read::text_at(case, "call")? == "club_impact.strike" {
        let key = "spin_loft_rad";
        let expected = read::dict_at(case, "output")?;
        let Variant::Dict(actual_fields) = &mut actual else {
            return Err("expected launch output".into());
        };
        let Some(slot) = actual_fields.get_mut(key) else {
            return Err(format!("computed launch.{key}: missing"));
        };
        let angle =
            read::real(slot).map_err(|error| error.within(key).within("computed launch"))?;
        let recorded_value = read::field(expected, key).map_err(|error| error.within("output"))?;
        let recorded =
            read::real(recorded_value).map_err(|error| error.within(key).within("output"))?;
        let drift = (recorded - angle).abs();
        let normal = 1e-6_f64.max(1e-5 * recorded.abs().max(angle.abs()));
        let bound = spin_loft_rounding_bound(angle);
        if (normal..=bound).contains(&drift) {
            let id = read::text_at(case, "id")?;
            crate::corpus::precision::diagnostic(format_args!(
                "case {id} {key}: {drift:.3e} rad from acos of the rounded direction dot product (bound {bound:.3e} rad)"
            ));
            if !drift_report {
                *slot = recorded_value.clone();
            }
        }
    }
    Ok(actual)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(value: &Variant) -> &Dict {
        read::dict(value).unwrap()
    }

    fn number(record: &Dict, key: &str) -> Real {
        read::real_at(record, key).unwrap()
    }

    fn vec3(record: &Dict, key: &str) -> Vec3 {
        read::vec3_at(record, key).unwrap()
    }

    #[test]
    fn only_the_new_impact_recording_can_borrow_arc_reads() {
        use golf_sim_base::{ClubId, digest::object, variant::Array};
        use std::path::Path;

        let bundle =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/courses/test-course");
        let course = Course::open(&bundle).unwrap();
        let baked = CourseGround::new(&course, 0.6, 0.3, 3.0);
        let sample = |x: Real, z: Real, base: GroundSample| {
            record! {
                x: x,
                z: z,
                sample: record! {
                    surface: base.surface as i64,
                    normal: vector(base.normal),
                    height_m: base.height_m,
                    firmness: base.firmness,
                    moisture: base.moisture,
                    green_speed_m: base.green_speed_m,
                    grass_height_m: base.grass_height_m,
                    grass_density: base.grass_density,
                },
            }
        };
        let mut reads = vec![sample(0.0, 0.0, baked.sample_ground(0.0, 0.0))];
        let samples = t::ARC_SAMPLES as i32;
        let step = t::ARC_LOOKBACK_M / t::ARC_SAMPLES as Real;
        reads.extend((-samples..=samples).rev().map(|i| {
            let z = Real::from(i) * step;
            sample(0.0, z, baked.sample_strike_ground(0.0, z, Surface::Fairway))
        }));
        assert_eq!(reads.len(), 142);

        let input = |count| {
            object([
                (
                    "ground",
                    record! { kind: "course_ground", firmness: 0.6, moisture: 0.3, green_speed_m: 3.0 },
                ),
                (
                    "ground_reads",
                    Variant::Array(Array::new(reads[..count].to_vec())),
                ),
            ])
        };
        let header = |version: &str| {
            object([(
                "oracle",
                object([("versions", object([("GolfSim.VERSION", version.into())]))]),
            )])
        };
        let run = |ground: &dyn GroundSampler| {
            let request = ShotRequest::new(
                t::standard_club(ClubId::Iron7),
                t::standard_ball(),
                Delivery {
                    club_speed_mps: 30.0,
                    ..Delivery::default()
                },
                Lie {
                    surface: Surface::Fairway,
                    ..Lie::default()
                },
            );
            let pre = strike::before_ball(
                &request,
                Vec3::new(0.0, 0.0, -1.0),
                Vec3::new(1.0, 0.0, 0.0),
                ground,
            );
            pre_impact_output(pre)
        };
        let replay = |version, count, course| {
            with_ground(
                dict(&input(count)),
                course,
                GroundTrace::before_ball(base_read_only(dict(&header(version)))),
                run,
            )
        };
        assert_eq!(replay("0.8.0", 142, Some(&course)).unwrap(), run(&baked));
        assert_eq!(replay("0.9.1", 1, Some(&course)).unwrap(), run(&baked));
        for (version, count) in [("0.8.0", 142), ("0.9.1", 1)] {
            let input = input(count);
            let without_reads = Dict::new(
                dict(&input)
                    .entries()
                    .iter()
                    .filter(|(key, _)| key.as_str() != Some("ground_reads"))
                    .cloned()
                    .collect(),
            );
            let error = with_ground(
                &without_reads,
                Some(&course),
                GroundTrace::before_ball(base_read_only(dict(&header(version)))),
                run,
            )
            .expect_err("deleted ground reads passed");
            assert!(error.contains("input.ground_reads: missing"), "{error}");
            assert_eq!(
                with_ground(&without_reads, Some(&course), GroundTrace::Optional, run).unwrap(),
                run(&baked),
            );
        }
        for (version, count, course, expected) in [
            ("0.8.0", 2, Some(course.as_ref()), "input.ground_reads[2]"),
            ("0.8.0", 1, Some(course.as_ref()), "input.ground_reads[1]"),
            ("0.9.1", 2, Some(course.as_ref()), "expected one base read"),
            ("0.9.1", 1, None, "input.ground_reads[1]"),
        ] {
            let error = replay(version, count, course).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn turf_points_that_flip_on_the_touch_residue_pass_only_within_its_rounding() {
        use std::path::Path;

        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/physics/impact/fixture.bin");
        let header = golf_sim_base::corpus::read_with_local(&path, None).unwrap();
        let plane_strike = crate::corpus::projection::rows(dict(&header))
            .find(|case| {
                let input = read::dict_at(case, "input").unwrap();
                read::text_at(case, "call").unwrap() == "strike_contact.before_ball"
                    && read::text_at(read::dict_at(input, "ground").unwrap(), "kind").unwrap()
                        == "plane"
                    && vec3(input, "ground_point") == Vec3::ZERO
            })
            .unwrap();
        let with_sole = |case: &Dict, sole_height_m: Real, output: Option<Variant>| {
            let mut case = case.clone();
            let Some(Variant::Dict(input)) = case.get_mut("input") else {
                unreachable!()
            };
            let Some(Variant::Dict(delivery)) = input.get_mut("d") else {
                unreachable!()
            };
            *delivery.get_mut("sole_height_m").unwrap() = sole_height_m.into();
            if let Some(output) = output {
                *case.get_mut("output").unwrap() = output;
            }
            case
        };
        let turf =
            |output: &Variant| ["turf_start", "turf_end"].map(|key| dict(output).get(key).cloned());
        let rest = |output: &Variant| {
            dict(output)
                .entries()
                .iter()
                .filter(|(key, _)| !matches!(key.as_str(), Some("turf_start" | "turf_end")))
                .cloned()
                .collect::<Vec<_>>()
        };
        let touching = with_sole(plane_strike, -1e-12, None);
        let touched = replay(&touching, None, false, true).unwrap();
        for (recorded_sole, accepted) in [(1e-12, true), (1e-3, false)] {
            let recorded = replay(
                &with_sole(plane_strike, recorded_sole, None),
                None,
                false,
                true,
            )
            .unwrap();
            assert_ne!(turf(&recorded), turf(&touched));
            let case = with_sole(plane_strike, -1e-12, Some(recorded.clone()));
            let checked = replay(&case, None, false, false).unwrap();
            assert_eq!(
                turf(&checked) == turf(&recorded),
                accepted,
                "{recorded_sole}"
            );
            assert_eq!(rest(&checked), rest(&touched));
            assert_eq!(
                turf(&replay(&case, None, false, true).unwrap()),
                turf(&touched)
            );
        }
    }

    fn bunker_strike(height_m: Real) -> (ShotRequest, PlaneGround) {
        use golf_sim_base::{ClubId, num::deg_to_rad};

        let club = t::standard_club(ClubId::SandWedge);
        let ball = t::standard_ball();
        let lie = Lie {
            surface: Surface::Bunker,
            sand_firmness: 0.5,
            ball_height_m: -0.001,
            ..Lie::default()
        };
        let delivery = Delivery {
            club_speed_mps: 28.0,
            dynamic_loft_rad: deg_to_rad(48.0),
            attack_rad: deg_to_rad(-6.0),
            sole_height_m: -0.003,
            ..Delivery::default()
        };
        let mut request = ShotRequest::new(club, ball, delivery, lie);
        request.position = Vec3::new(0.0, height_m, 0.0);
        request.aim = Vec3::new(0.0, 0.0, -1.0);
        let ground = PlaneGround::new(
            GroundSample {
                surface: Surface::Bunker,
                ..GroundSample::default()
            },
            request.position,
        );
        (request, ground)
    }

    /// A 7-iron struck `up` metres above the face centre, on level ground at `height_m`.
    fn iron_strike(height_m: Real, up: Real) -> (ShotRequest, PlaneGround) {
        use golf_sim_base::ClubId;

        let club = t::standard_club(ClubId::Iron7);
        let ball = t::standard_ball();
        let lie = Lie {
            ball_height_m: 0.004,
            ..Lie::default()
        };
        let mut delivery = Delivery {
            club_speed_mps: 30.0,
            dynamic_loft_rad: 0.38,
            ..Delivery::default()
        };
        delivery.sole_height_m = impact::sole_height_for_strike(&club, &ball, &delivery, &lie, up);
        let mut request = ShotRequest::new(club, ball, delivery, lie);
        request.position = Vec3::new(0.0, height_m, 0.0);
        request.aim = Vec3::new(0.0, 0.0, -1.0);
        let ground = PlaneGround::new(GroundSample::default(), request.position);
        (request, ground)
    }

    #[test]
    fn the_strike_bound_does_not_grow_with_the_course_height() {
        type Strike = fn(Real) -> (ShotRequest, PlaneGround);
        let strikes: [(Strike, Contact); 3] = [
            (bunker_strike, Contact::Face),
            (|height| iron_strike(height, 0.0), Contact::Face),
            (
                |height| {
                    let face_bottom =
                        -t::standard_club(golf_sim_base::ClubId::Iron7).face_center_height_m;
                    iron_strike(height, face_bottom - 0.002)
                },
                Contact::LeadingEdge,
            ),
        ];
        for (strike, contact) in strikes {
            let bound_at = |height_m| {
                let (request, ground) = strike(height_m);
                let launch = impact::strike(&request, &AirSample::default(), &ground, &mut NoProbe);
                assert_eq!(launch.contact, contact);
                let output = launch_output(launch);
                let bounds = strike_bounds(&request, &ground, dict(&output)).unwrap();
                (bounds.normal, bounds.face_up, bounds.velocity, bounds.spin)
            };
            assert_eq!(bound_at(256.0), bound_at(0.0), "{contact:?}");
        }

        // The course height once added more than 2e-3 m/s to this strike's velocity bound.
        let (request, ground) = bunker_strike(256.0);
        let launch = impact::strike(&request, &AirSample::default(), &ground, &mut NoProbe);
        let output = launch_output(launch);
        let actual = dict(&output);
        let mut reference = actual.clone();
        *reference.get_mut("velocity").unwrap() =
            vector(launch.velocity + Vec3::new(0.0, 1.2e-3, 0.0));
        let refused = verify_strike_rounding(&reference, actual, &request, &ground).unwrap_err();
        assert!(refused.starts_with("launch.velocity.y"), "{refused}");
    }

    #[test]
    fn bunker_rounding_requires_both_contact_branches_and_the_core_blend() {
        use golf_sim_base::digest::object;

        let (request, ground) = bunker_strike(256.0);
        let launch = impact::strike(&request, &AirSample::default(), &ground, &mut NoProbe);
        assert_eq!(launch.contact, Contact::Face);
        let actual = launch_output(launch);
        let actual = dict(&actual);
        let bounds = strike_bounds(&request, &ground, actual).unwrap();
        assert!(bounds.face_up > 0.0);
        assert!(bounds.velocity > 1e-4);
        let shift = 0.6 * bounds.velocity;

        let case = object([("id", "bunker-blend".into())]);
        let mut reference = actual.clone();
        let shifted = launch.velocity + Vec3::new(0.0, shift, 0.0);
        *reference.get_mut("velocity").unwrap() = vector(shifted);
        let compare_velocity = |mut computed: Dict| {
            compare_launch_rounding(
                dict(&case),
                &reference,
                &mut computed,
                &request,
                &ground,
                false,
            )
            .unwrap();
            vec3(&computed, "velocity")
        };
        assert_eq!(compare_velocity(actual.clone()), shifted);

        let mut wrong_core = actual.clone();
        let mutated = launch.velocity + Vec3::new(0.0, -shift, 0.0);
        *wrong_core.get_mut("velocity").unwrap() = vector(mutated);
        assert_eq!(compare_velocity(wrong_core), mutated);

        let key = "ball_speed_mps";
        let mutated = launch.readout.ball_speed_mps + 0.002;
        let mut wrong_core = actual.clone();
        *wrong_core.get_mut(key).unwrap() = mutated.into();
        compare_launch_rounding(
            dict(&case),
            actual,
            &mut wrong_core,
            &request,
            &ground,
            false,
        )
        .unwrap();
        assert_eq!(number(&wrong_core, key), mutated);

        for key in [
            "launch_angle_rad",
            "launch_direction_rad",
            "spin_rate_rad_s",
            "spin_axis_rad",
            "smash_factor",
        ] {
            let mut wrong_core = actual.clone();
            *wrong_core.get_mut(key).unwrap() = (number(actual, key) + 0.002).into();
            assert_eq!(compare_velocity(wrong_core), launch.velocity, "{key}");
        }
    }

    #[test]
    fn the_reference_divot_sampler_rounds_plan_coordinates_before_the_edge_test() {
        let back = 0.0625;
        let ground = DivotGround { depth: 0.01, back };
        assert_eq!(ground.sample_ground(0.0, back - 1e-7).height_m, -0.01);
        assert_eq!(ground.sample_ground(0.0, back + 1e-9).height_m, -0.01);
        assert_eq!(ground.sample_ground(0.0, back + 1e-7).height_m, 0.0);
    }

    #[test]
    fn a_nonfinite_spin_or_wrong_contact_cannot_use_the_rounding_bound() {
        let launch = Launch::default();
        let expected = launch_output(launch);
        let actual = launch_output(Launch {
            spin: Vec3::new(0.0, Real::INFINITY, 0.0),
            ..launch
        });
        assert_eq!(
            check_strike_fields(dict(&expected), dict(&actual)).unwrap_err(),
            "core spin is not finite"
        );
        let actual = launch_output(Launch {
            contact: Contact::TopEdge,
            ..launch
        });
        assert_eq!(
            check_strike_fields(dict(&expected), dict(&actual)).unwrap_err(),
            "contact kind differs"
        );
    }

    #[test]
    fn spin_loft_bound_tightens_away_from_parallel_directions() {
        let dot = 1.0 - EIGHT_SINGLE_PRECISION_STEPS * 0.5;
        let drift = fm::acos(dot);
        assert!(drift > 1e-6);
        assert!(drift <= spin_loft_rounding_bound(0.0));
        assert!(spin_loft_rounding_bound(std::f64::consts::FRAC_PI_2) < drift);
    }
}
