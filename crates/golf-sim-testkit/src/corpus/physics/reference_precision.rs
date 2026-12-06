//! A stroke's flight from launch to its first event, a flight to its touchdown, and a pure roll to
//! its rest, replayed with the core's operations in the reference's precision. The reference keeps
//! vectors in single precision and scalars in double precision, and rounds each vector operation's
//! result. It keeps the ball's position in double scalars and rounds it only where a query or an
//! event takes a vector. The replay does the same, operation for operation, so it reproduces the
//! reference's first event to the bit, and in double precision it reproduces the core's. The first
//! event is the apex or a trunk contact; any other contact before the apex is refused.

use golf_sim_base::{Real, Surface, Vec2, Vec3, fm, num::smoothstep};
use golf_sim_course::{
    course::{Course, FINE_BLEND_M, PROPERTY_BLEND_M},
    grid::{HeightGrid, SplitHeight},
};
use golf_sim_physics::{
    air, cup,
    flight::coefficients,
    samplers::{AirSample, AirSampler, GroundSample, GroundSampler},
    tunables as t,
    values::{BallSpec, Cup, EventKind, Launch, ObstacleKind},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Precision {
    /// Single-precision vectors and double-precision scalars, as the reference computes.
    Reference,
    /// Double precision throughout, as the core computes.
    Double,
}

impl Precision {
    fn s(self, x: Real) -> Real {
        match self {
            Self::Reference => Real::from(x as f32),
            Self::Double => x,
        }
    }

    fn v(self, v: Vec3) -> Vec3 {
        Vec3::new(self.s(v.x), self.s(v.y), self.s(v.z))
    }

    fn add(self, a: Vec3, b: Vec3) -> Vec3 {
        self.v(a + b)
    }

    fn sub(self, a: Vec3, b: Vec3) -> Vec3 {
        self.v(a - b)
    }

    /// A vector times a double, which the reference first narrows to a vector component.
    fn scale(self, a: Vec3, k: Real) -> Vec3 {
        self.v(a * self.s(k))
    }

    fn divide(self, a: Vec3, k: Real) -> Vec3 {
        let k = self.s(k);
        Vec3::new(self.s(a.x / k), self.s(a.y / k), self.s(a.z / k))
    }

    fn dot(self, a: Vec3, b: Vec3) -> Real {
        self.s(self.s(self.s(a.x * b.x) + self.s(a.y * b.y)) + self.s(a.z * b.z))
    }

    fn length(self, a: Vec3) -> Real {
        self.s(fm::sqrt(self.dot(a, a)))
    }

    fn cross(self, a: Vec3, b: Vec3) -> Vec3 {
        Vec3::new(
            self.s(self.s(a.y * b.z) - self.s(a.z * b.y)),
            self.s(self.s(a.z * b.x) - self.s(a.x * b.z)),
            self.s(self.s(a.x * b.y) - self.s(a.y * b.x)),
        )
    }

    fn lerp(self, a: Vec3, b: Vec3, weight: Real) -> Vec3 {
        let weight = self.s(weight);
        let one = |a: Real, b: Real| self.s(a + self.s(self.s(b - a) * weight));
        Vec3::new(one(a.x, b.x), one(a.y, b.y), one(a.z, b.z))
    }
}

/// A trunk as the reference's course meets it: a vertical cylinder from the base to the top.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Trunk {
    pub base: Vec3,
    pub radius_m: Real,
    pub top_m: Real,
}

pub(crate) fn trunks(course: Option<&Course>) -> Vec<Trunk> {
    course.map_or_else(Vec::new, |course| {
        let trees = &course.data().trees.instances;
        trees
            .iter()
            .map(|tree| Trunk {
                base: tree.base,
                radius_m: tree.trunk_radius_m,
                top_m: if tree.cone {
                    tree.height_m
                } else {
                    tree.crown_base_m + 0.5 * (tree.height_m - tree.crown_base_m)
                },
            })
            .collect()
    })
}

pub(crate) struct Flight<'a> {
    pub launch: &'a Launch,
    pub ball: &'a BallSpec,
    pub air: &'a dyn AirSampler,
    pub ground: &'a dyn GroundSampler,
    pub cup: Option<Cup>,
    pub trunks: &'a [Trunk],
    pub t0: Real,
    pub step_scale: Real,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FirstEvent {
    pub kind: EventKind,
    pub time_s: Real,
    pub position: Vec3,
    pub velocity: Vec3,
    pub spin: Vec3,
}

struct LocalAir {
    density: Real,
    viscosity: Real,
    wind: Vec3,
}

impl LocalAir {
    fn new(p: Precision, sample: &AirSample, height_m: Real) -> Self {
        let z0 = sample.roughness_length_m.max(air::MIN_ROUGHNESS_M);
        let wind = p.add(p.v(sample.mean_wind_mps), p.v(sample.gust_mps));
        let still = wind == Vec3::ZERO
            || height_m <= z0
            || sample.wind_reference_height_m < t::MIN_WIND_REFERENCE_RATIO * z0;
        Self {
            density: air::density(sample),
            viscosity: air::viscosity(sample),
            wind: if still {
                Vec3::ZERO
            } else {
                p.scale(
                    wind,
                    fm::log(height_m / z0) / fm::log(sample.wind_reference_height_m / z0),
                )
            },
        }
    }

    fn acceleration(&self, p: Precision, velocity: Vec3, spin: Vec3, ball: &BallSpec) -> Vec3 {
        let relative = p.sub(velocity, self.wind);
        let speed = p.length(relative);
        let mut acceleration = Vec3::new(0.0, p.s(-t::GRAVITY), 0.0);
        if speed < 1e-6 {
            return acceleration;
        }
        let lift_axis = p.cross(spin, relative);
        let cross_length = p.length(lift_axis);
        let spin_ratio = ball.radius_m * cross_length / (speed * speed);
        let reynolds = self.density * speed * 2.0 * ball.radius_m / self.viscosity;
        let (cd, cl) = coefficients(reynolds, spin_ratio);
        let (cd, cl) = (p.s(cd), p.s(cl));
        let force = 0.5 * ball.area() / ball.mass_kg * self.density * speed;
        acceleration = p.sub(acceleration, p.scale(relative, force * cd));
        if cross_length > 1e-9 {
            acceleration = p.add(
                acceleration,
                p.scale(lift_axis, force * cl * speed / cross_length),
            );
        }
        acceleration
    }
}

impl Flight<'_> {
    fn dt(&self) -> Real {
        t::FLIGHT_DT * self.step_scale
    }

    /// The launch's lie, refused when the ball starts on the ground or the lie absorbs part of the
    /// launch.
    fn lie(&self, p: Precision) -> Result<GroundSample, String> {
        let position = p.v(self.launch.position);
        let lie = self.ground.sample_ground(position.x, position.z);
        let clearance = (position.y - lie.height_m) * lie.normal.y - self.ball.radius_m;
        let normal_speed = p.v(self.launch.velocity).dot(lie.normal);
        if clearance <= t::CONTACT_SLOP_M && normal_speed < -t::CONTACT_SLOP_M {
            return Err("the launch touches down".into());
        }
        if clearance <= t::SUPPORT_BLEND_HEIGHT_M && normal_speed >= -t::CONTACT_SLOP_M {
            let supported = 1.0
                - smoothstep(
                    t::SUPPORTED_LIE_HEIGHT_M,
                    t::SUPPORT_BLEND_HEIGHT_M,
                    clearance,
                );
            let settle = fm::sqrt(2.0 * t::GRAVITY * lie.normal.y * t::MIN_HOP_HEIGHT_M);
            let absorbed = normal_speed.min(settle)
                * supported
                * (1.0 - smoothstep(settle, 3.0 * settle, normal_speed));
            if absorbed != 0.0 {
                return Err("the lie absorbs part of the launch".into());
            }
        }
        Ok(lie)
    }

    /// One flight step from `from`, `ground_height` above the ground below it: the velocity at the
    /// step's end and the travel over it.
    fn step(
        &self,
        p: Precision,
        time: Real,
        from: Vec3,
        ground_height: Real,
        before: Vec3,
        spin: Vec3,
    ) -> Result<(Vec3, Vec3), String> {
        let dt = self.dt();
        let query = p.v(from);
        if self.ground.canopy_density(query) > 0.0 {
            return Err("a canopy on the flight".into());
        }
        let sample = self.air.sample_air(self.t0 + time, query);
        if !air::valid(&sample) {
            return Err("invalid air".into());
        }
        let local = LocalAir::new(p, &sample, from.y - ground_height);
        let acceleration = |v| local.acceleration(p, v, spin, self.ball);
        let a1 = acceleration(before);
        let v2 = p.add(before, p.scale(a1, dt * 0.5));
        let a2 = acceleration(v2);
        let v3 = p.add(before, p.scale(a2, dt * 0.5));
        let a3 = acceleration(v3);
        let v4 = p.add(before, p.scale(a3, dt));
        let a4 = acceleration(v4);
        let gained = p.add(p.add(p.add(a1, p.scale(a2, 2.0)), p.scale(a3, 2.0)), a4);
        let after = p.add(before, p.scale(gained, dt / 6.0));
        let swept = p.add(p.add(p.add(before, p.scale(v2, 2.0)), p.scale(v3, 2.0)), v4);
        Ok((after, p.scale(swept, dt / 6.0)))
    }
}

/// Replays the flight to its first event after launch.
pub(crate) fn first_event(flight: &Flight<'_>, p: Precision) -> Result<FirstEvent, String> {
    let Flight {
        launch,
        ball,
        ground,
        ..
    } = *flight;
    let dt = flight.dt();
    let lie = flight.lie(p)?;
    let position = p.v(launch.position);
    let (mut x, mut y, mut z) = (position.x, position.y, position.z);
    let mut velocity = p.v(launch.velocity);
    let mut spin = p.v(launch.spin);
    let mut ground_height = lie.height_m;
    let mut time = 0.0;
    loop {
        if time >= t::MAX_SHOT_TIME_S {
            return Err("no apex".into());
        }
        let from = Vec3::new(x, y, z);
        let query = p.v(from);
        let before = velocity;
        let (after, travel) = flight.step(p, time, from, ground_height, before, spin)?;
        let to = Vec3::new(x + travel.x, from.y + travel.y, z + travel.z);
        let next = ground.sample_ground(x + travel.x, z + travel.z);
        if (to.y - next.height_m) * next.normal.y - ball.radius_m <= 0.0 {
            return Err("the ground before the apex".into());
        }
        if let Some(cup) = flight.cup
            && cup::crosses_rim_height(from, to, cup.position, cup.position.y + ball.radius_m)
                <= 1.0
        {
            return Err("the cup before the apex".into());
        }
        if let Some(hit) = ground.obstacle_hit(query, p.v(to), ball.radius_m) {
            if hit.kind != ObstacleKind::Trunk {
                return Err(format!("a {:?} contact before the apex", hit.kind));
            }
            let (fraction, normal) = flight
                .trunks
                .iter()
                .filter_map(|trunk| trunk_hit(p, trunk, query, p.v(to), ball.radius_m))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .ok_or("a trunk contact the replay misses")?;
            x += travel.x * fraction;
            z += travel.z * fraction;
            let hit_y = from.y + (to.y - from.y) * fraction;
            velocity = p.lerp(before, after, fraction);
            let elapsed = dt * fraction;
            spin = p.scale(spin, fm::exp(-t::SPIN_DECAY_PER_S * elapsed));
            time += elapsed;
            let nudge = p.scale(normal, t::CONTACT_SLOP_M);
            x += nudge.x;
            z += nudge.z;
            let position = p.v(Vec3::new(x, hit_y + nudge.y, z));
            let (velocity, spin) = trunk_response(p, velocity, spin, normal, ball);
            return Ok(FirstEvent {
                kind: EventKind::Obstacle,
                time_s: time,
                position,
                velocity,
                spin,
            });
        }
        x += travel.x;
        y = to.y;
        z += travel.z;
        velocity = after;
        let spin_before = spin;
        spin = p.scale(spin, fm::exp(-t::SPIN_DECAY_PER_S * dt));
        time += dt;
        ground_height = next.height_m;
        if before.y > 0.0 && velocity.y <= 0.0 {
            let f = before.y / (before.y - velocity.y);
            let spin = p.scale(spin_before, fm::exp(-t::SPIN_DECAY_PER_S * (dt * f)));
            return Ok(FirstEvent {
                kind: EventKind::Apex,
                time_s: time - dt * (1.0 - f),
                position: p.v(Vec3::new(
                    x - travel.x * (1.0 - f),
                    from.y + before.y * f * dt * 0.5,
                    z - travel.z * (1.0 - f),
                )),
                velocity: p.lerp(before, velocity, f),
                spin,
            });
        }
    }
}

/// Where a flight to a touchdown starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FlightStart {
    /// The stroke's launch.
    Launch,
    /// A bounce: its time, its point on the ground, and the velocity and spin it leaves with.
    Bounce {
        time_s: Real,
        position: Vec3,
        velocity: Vec3,
        spin: Vec3,
    },
}

/// Where and when a flight meets the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ReplayedTouchdown {
    pub time_s: Real,
    pub position: Vec3,
    pub velocity: Vec3,
    /// The whole flight steps before the touchdown.
    pub steps: u32,
    /// The time at the end of the last whole step.
    pub step_end_s: Real,
}

/// Replays a flight over a planar ground to its touchdown, with the core's flight step operation
/// for operation. A canopy, an obstacle, the flagstick or the cup on the way is refused.
pub(crate) fn touchdown(
    flight: &Flight<'_>,
    start: FlightStart,
    p: Precision,
) -> Result<ReplayedTouchdown, String> {
    let Flight { ball, ground, .. } = *flight;
    if !ground.is_planar() {
        return Err("the ground is not planar".into());
    }
    let radius = ball.radius_m;
    let clearance = |y: Real, below: &GroundSample| (y - below.height_m) * below.normal.y - radius;
    let dt = flight.dt();
    let (mut time, position, mut velocity, mut spin, mut below) = match start {
        FlightStart::Launch => (
            0.0,
            p.v(flight.launch.position),
            p.v(flight.launch.velocity),
            p.v(flight.launch.spin),
            flight.lie(p)?,
        ),
        FlightStart::Bounce {
            time_s,
            position,
            velocity,
            spin,
        } => {
            // The core leaves a bounce lifted by the contact slop, above the ground it touched.
            let below = ground.sample_ground(position.x, position.z);
            (
                time_s,
                position + p.scale(below.normal, t::CONTACT_SLOP_M),
                p.v(velocity),
                p.v(spin),
                below,
            )
        }
    };
    let (mut x, mut y, mut z) = (position.x, position.y, position.z);
    let mut steps = 0;
    loop {
        if time >= t::MAX_SHOT_TIME_S {
            return Err("no touchdown".into());
        }
        let from = Vec3::new(x, y, z);
        let before = velocity;
        let (after, travel) = flight.step(p, time, from, below.height_m, before, spin)?;
        let to = Vec3::new(x + travel.x, from.y + travel.y, z + travel.z);
        if ground.obstacle_hit(p.v(from), p.v(to), radius).is_some() {
            return Err("an obstacle on the flight".into());
        }
        let next = ground.sample_ground(to.x, to.z);
        let end = clearance(to.y, &next);
        let fraction = if end > 0.0 {
            Real::INFINITY
        } else {
            let start = clearance(from.y, &below);
            if start > 0.0 {
                start / (start - end)
            } else {
                0.0
            }
        };
        if let Some(cup) = flight.cup
            && (cup::flagstick_hit(from, to, cup, radius).is_some()
                || cup::rim_hit(from, to, cup.position, radius).is_some()
                || cup::crosses_rim_height(from, to, cup.position, cup.position.y + radius) <= 1.0
                || (fraction <= 1.0
                    && (from.y + travel.y * fraction - cup.position.y - radius).abs() <= radius
                    && cup::within(from + travel * fraction, cup.position, t::CUP_RADIUS_M)))
        {
            return Err("the cup on the flight".into());
        }
        if fraction <= 1.0 {
            let (at_x, at_z) = (x + travel.x * fraction, z + travel.z * fraction);
            let touched = ground.sample_ground(at_x, at_z);
            return Ok(ReplayedTouchdown {
                time_s: time + dt * fraction,
                position: p.v(Vec3::new(
                    at_x,
                    touched.height_m + radius / touched.normal.y,
                    at_z,
                )),
                velocity: p.lerp(before, after, fraction),
                steps,
                step_end_s: time,
            });
        }
        (x, y, z) = (to.x, to.y, to.z);
        velocity = after;
        spin = p.scale(spin, fm::exp(-t::SPIN_DECAY_PER_S * dt));
        time += dt;
        steps += 1;
        below = next;
    }
}

/// The reference course's trunk test: the entry into the trunk's plan circle grown by the ball,
/// then the height at that point.
fn trunk_hit(
    p: Precision,
    trunk: &Trunk,
    from: Vec3,
    to: Vec3,
    radius: Real,
) -> Option<(Real, Vec3)> {
    let base = p.v(trunk.base);
    let reach = trunk.radius_m + radius;
    let plan_dot = |a: (Real, Real), b: (Real, Real)| p.s(p.s(a.0 * b.0) + p.s(a.1 * b.1));
    let start = (p.s(from.x - base.x), p.s(from.z - base.z));
    let along = (p.s(to.x - from.x), p.s(to.z - from.z));
    let qa = plan_dot(along, along);
    if qa < 1e-12 {
        return None;
    }
    let qb = 2.0 * plan_dot(start, along);
    let qc = plan_dot(start, start) - reach * reach;
    let disc = qb * qb - 4.0 * qa * qc;
    if qc < 0.0 || disc < 0.0 {
        return None;
    }
    let fraction = (-qb - fm::sqrt(disc)) / (2.0 * qa);
    if !(0.0..=1.0).contains(&fraction) {
        return None;
    }
    let point = p.lerp(from, to, fraction);
    if point.y < base.y - radius || point.y > base.y + trunk.top_m {
        return None;
    }
    let out = (p.s(point.x - base.x), p.s(point.z - base.z));
    let length = p.s(fm::sqrt(plan_dot(out, out)));
    Some((
        fraction,
        Vec3::new(p.s(out.0 / length), 0.0, p.s(out.1 / length)),
    ))
}

fn trunk_response(
    p: Precision,
    velocity: Vec3,
    spin: Vec3,
    normal: Vec3,
    ball: &BallSpec,
) -> (Vec3, Vec3) {
    let props = t::obstacle(ObstacleKind::Trunk);
    let incoming = p.dot(velocity, normal);
    if incoming >= 0.0 {
        return (velocity, spin);
    }
    let arm = p.scale(-normal, ball.radius_m);
    let contact = p.add(velocity, p.cross(spin, arm));
    let slip = p.sub(contact, p.scale(normal, p.dot(contact, normal)));
    let impulse = -(1.0 + props.cor) * incoming;
    let inertia = ball.inertia_factor;
    let mut friction = p.scale(-slip, inertia / (1.0 + inertia));
    let limit = p.s(props.friction * impulse);
    let length = p.length(friction);
    if length > 0.0 && limit < length {
        friction = p.scale(p.divide(friction, length), limit);
    }
    let velocity = p.add(velocity, p.add(p.scale(normal, impulse), friction));
    let turn = p.divide(
        p.cross(arm, friction),
        inertia * ball.radius_m * ball.radius_m,
    );
    (velocity, p.add(spin, turn))
}

/// A course's height and normal at a plan point, as the reference samples them: the core's
/// Catmull-Rom split in single-precision vectors (the weights, the rows above the datum, their dot
/// products and the tile blends), the height summed from its two parts in double, and the normal
/// normalized in single precision.
pub(crate) fn course_surface(course: &Course, x: Real, z: Real) -> (Real, Vec3) {
    let split = course_split(course, Vec2::new(x, z));
    let p = Precision::Reference;
    let normal = p.normalized(p.v(Vec3::new(-split.slope.x, 1.0, -split.slope.y)));
    (split.height(), normal)
}

fn course_split(course: &Course, at: Vec2) -> SplitHeight {
    let data = course.data();
    for tile in &data.fine_tiles {
        let depth = tile.inner_distance(at);
        if depth >= FINE_BLEND_M {
            return grid_split(tile, at);
        }
        if depth > 0.0 {
            let coarse = coarse_split(course, at);
            return single_blend(coarse, grid_split(tile, at), depth, FINE_BLEND_M, tile, at);
        }
    }
    coarse_split(course, at)
}

#[allow(
    clippy::indexing_slicing,
    reason = "the course loader refuses a course without terrain tiles"
)]
fn coarse_split(course: &Course, at: Vec2) -> SplitHeight {
    let data = course.data();
    let mut tile = &data.terrain_tiles[0];
    let mut depth = tile.inner_distance(at);
    for candidate in &data.terrain_tiles[1..] {
        let distance = candidate.inner_distance(at);
        if distance > depth {
            (tile, depth) = (candidate, distance);
        }
    }
    let property = match &data.property {
        Some(property) if depth < PROPERTY_BLEND_M => &property.terrain,
        _ => return grid_split(tile, at),
    };
    let coarse = grid_split(property, at);
    if depth <= 0.0 {
        return coarse;
    }
    single_blend(
        coarse,
        grid_split(tile, at),
        depth,
        PROPERTY_BLEND_M,
        tile,
        at,
    )
}

/// The blend across a tile's edge band, which the reference computes in double and stores in a
/// single-precision vector.
fn single_blend(
    coarse: SplitHeight,
    near: SplitHeight,
    depth: Real,
    width: Real,
    tile: &HeightGrid,
    at: Vec2,
) -> SplitHeight {
    let blended = coarse.blend(near, depth, width, tile.inner_direction(at));
    let p = Precision::Reference;
    SplitHeight {
        datum_m: blended.datum_m,
        offset_m: p.s(blended.offset_m),
        slope: Vec2::new(p.s(blended.slope.x), p.s(blended.slope.y)),
    }
}

#[allow(
    clippy::indexing_slicing,
    reason = "the course loader checks that a grid holds its width times its height of nodes, at \
              least four each way, and the cell's 4 by 4 window is clamped inside"
)]
fn grid_split(grid: &HeightGrid, at: Vec2) -> SplitHeight {
    let frame = grid.frame();
    let [width, height] = frame.size;
    let gx = (at.x - frame.origin.x) / frame.cell_m;
    let gz = (at.y - frame.origin.y) / frame.cell_m;
    let i = (fm::floor(gx) as usize).clamp(1, width - 3);
    let j = (fm::floor(gz) as usize).clamp(1, height - 3);
    let (wx, dx) = spline_weights((gx - i as Real).clamp(0.0, 1.0));
    let (wz, dz) = spline_weights((gz - j as Real).clamp(0.0, 1.0));
    let heights = grid.heights();
    let datum = heights[j * width + i] as f32;
    let row = |r: usize| {
        let start = (j - 1 + r) * width + i - 1;
        [0, 1, 2, 3].map(|k| heights[start + k] as f32 - datum)
    };
    let rows = [row(0), row(1), row(2), row(3)];
    let along = rows.map(|row| dot4(row, wx));
    let across = rows.map(|row| dot4(row, dx));
    let p = Precision::Reference;
    SplitHeight {
        datum_m: Real::from(datum),
        offset_m: Real::from(dot4(wz, along)),
        slope: Vec2::new(
            p.s(Real::from(dot4(wz, across)) / frame.cell_m),
            p.s(Real::from(dot4(dz, along)) / frame.cell_m),
        ),
    }
}

/// The Catmull-Rom weights and their derivatives, each computed in double in the reference's order
/// of operations and stored in a single-precision vector.
fn spline_weights(t: Real) -> ([f32; 4], [f32; 4]) {
    let t2 = t * t;
    let half = |weights: [Real; 4]| weights.map(|w| 0.5 * w as f32);
    (
        half([
            -t2 * t + 2.0 * t2 - t,
            3.0 * t2 * t - 5.0 * t2 + 2.0,
            -3.0 * t2 * t + 4.0 * t2 + t,
            t2 * t - t2,
        ]),
        half([
            -3.0 * t2 + 4.0 * t - 1.0,
            9.0 * t2 - 10.0 * t,
            -9.0 * t2 + 8.0 * t + 1.0,
            3.0 * t2 - 2.0 * t,
        ]),
    )
}

fn dot4(a: [f32; 4], b: [f32; 4]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

/// The state at a pure roll event, from which the roll to rest is replayed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RollStart {
    pub time_s: Real,
    pub position: Vec3,
    pub velocity: Vec3,
    pub spin: Vec3,
}

/// A ground as each precision samples it.
#[derive(Clone, Copy)]
pub(crate) struct Grounds<'a> {
    pub reference: &'a dyn GroundSampler,
    pub double: &'a dyn GroundSampler,
}

impl<'a> Grounds<'a> {
    fn at(self, p: Precision) -> &'a dyn GroundSampler {
        match p {
            Precision::Reference => self.reference,
            Precision::Double => self.double,
        }
    }
}

pub(crate) struct Roll<'a> {
    pub ball: &'a BallSpec,
    pub ground: Grounds<'a>,
    pub cup: Option<Cup>,
    pub density: Real,
    pub viscosity: Real,
    pub step_scale: Real,
    pub start: RollStart,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rest {
    pub time_s: Real,
    pub position: Vec3,
}

/// How a replayed roll ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestBy {
    /// The rolling step stopped the ball.
    Step,
    /// A rise the ball could not climb.
    Rise,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ReplayedRest {
    pub rest: Rest,
    pub by: RestBy,
}

impl Precision {
    fn slide(self, a: Vec3, normal: Vec3) -> Vec3 {
        self.sub(a, self.scale(normal, self.dot(a, normal)))
    }

    fn normalized(self, a: Vec3) -> Vec3 {
        let squared = self.dot(a, a);
        if squared == 0.0 {
            a
        } else {
            self.divide(a, fm::sqrt(squared))
        }
    }
}

fn roll_air_drag(p: Precision, roll: &Roll<'_>, velocity: Vec3, spin: Vec3) -> Real {
    let ball = roll.ball;
    let speed_squared = p.dot(velocity, velocity);
    let excess = speed_squared - t::STIMP_EXIT_SPEED * t::STIMP_EXIT_SPEED;
    if excess <= 0.0 {
        return 0.0;
    }
    let reynolds = roll.density * fm::sqrt(speed_squared) * 2.0 * ball.radius_m / roll.viscosity;
    let spin_ratio = ball.radius_m * p.length(p.cross(spin, velocity)) / speed_squared;
    let ratio = spin_ratio.clamp(0.0, t::CD_SPIN_PEAK);
    let crisis = ((t::CD_CRISIS_RE - reynolds) / t::CD_CRISIS_WIDTH).clamp(0.0, 1.0);
    let drag =
        t::CD_BASE + t::CD_SPIN * ratio + t::CD_SPIN2 * ratio * ratio + t::CD_CRISIS_RISE * crisis;
    0.5 * ball.area() / ball.mass_kg * roll.density * drag * excess
}

/// Replays a pure roll to its rest with the core's ground step, operation for operation. Leaving
/// the ground, an obstacle, the flagstick, the cup or another surface on the way is refused.
pub(crate) fn roll_to_rest(roll: &Roll<'_>, p: Precision) -> Result<ReplayedRest, String> {
    let ball = roll.ball;
    let k = ball.inertia_factor;
    let radius = ball.radius_m;
    let sampler = roll.ground.at(p);
    let planar = sampler.is_planar();
    let state = roll.start;
    let start = sampler.sample_ground(state.position.x, state.position.z);
    let dt = roll.step_scale
        * if matches!(start.surface, Surface::Green | Surface::Fringe) {
            t::PUTTING_GROUND_DT
        } else {
            t::GROUND_DT
        };
    let (mut x, mut y, mut z) = (state.position.x, state.position.y, state.position.z);
    let mut velocity = p.v(state.velocity);
    let mut spin = p.v(state.spin);
    let mut ground = start;
    let mut time = state.time_s;
    let rest = |time, x, y, z, by| {
        Ok(ReplayedRest {
            rest: Rest {
                time_s: time,
                position: p.v(Vec3::new(x, y, z)),
            },
            by,
        })
    };
    loop {
        if time >= t::MAX_SHOT_TIME_S {
            return Err("no rest".into());
        }
        let normal = ground.normal;
        let v = p.slide(velocity, normal);
        let downhill = p.slide(p.v(Vec3::new(0.0, -t::GRAVITY, 0.0)), normal);
        let speed = p.length(v);
        let drag = roll_air_drag(p, roll, v, spin);
        let drive = p.divide(downhill, 1.0 + k);
        let rolling = golf_sim_physics::roll::resistance(&ground, speed);
        let decel = rolling + drag / (1.0 + k);
        let can_stop = p.length(drive) <= decel;
        let mut stopped = speed < t::ROLL_STOP_SPEED && can_stop;
        let mut next_velocity = Vec3::ZERO;
        if !stopped {
            let mut moved = p.add(v, p.scale(drive, dt));
            let speed_with_drive = p.length(moved);
            if speed_with_drive > 0.0 {
                let slowed = (speed_with_drive - decel * dt).max(0.0);
                if slowed == 0.0 && can_stop {
                    stopped = true;
                } else {
                    moved = p.scale(moved, slowed / speed_with_drive);
                }
            }
            next_velocity = moved;
        }
        // The reference moves the ball by its single-precision velocity times the double step,
        // and keeps the product in double.
        let travel = next_velocity * dt;
        let (tx, tz) = (x + travel.x, z + travel.z);
        let next = sampler.sample_ground(tx, tz);
        let ty = next.height_m + radius / next.normal.y;
        let extra_height = if planar {
            0.0
        } else {
            let tangent_rise = -(normal.x * travel.x + normal.z * travel.z) / normal.y;
            ty - (ground.height_m + radius / normal.y) - tangent_rise
        };
        if -extra_height > t::CONTACT_SLOP_M * 0.1
            && p.dot(next_velocity, next.normal) > t::GRAVITY * next.normal.y * dt
        {
            return Err("the roll leaves the ground".into());
        }
        if sampler
            .obstacle_hit(p.v(Vec3::new(x, y, z)), p.v(Vec3::new(tx, ty, tz)), radius)
            .is_some()
        {
            return Err("an obstacle on the roll".into());
        }
        if let Some(cup) = roll.cup
            && cup::flagstick_hit(Vec3::new(x, y, z), Vec3::new(tx, ty, tz), cup, radius).is_some()
        {
            return Err("the flagstick on the roll".into());
        }
        if let Some(cup) = roll.cup
            && (y - cup.position.y - radius).abs() <= radius
            && cup::rim_crossing(Vec3::new(x, y, z), Vec3::new(tx, ty, tz), cup.position) <= 1.0
        {
            return Err("the cup on the roll".into());
        }
        let inertia = if stopped { 1.0 } else { 1.0 + k };
        if extra_height > 0.0
            && 2.0 * t::GRAVITY * extra_height > p.dot(next_velocity, next_velocity) * inertia
        {
            return rest(time, x, y, z, RestBy::Rise);
        }
        time += dt;
        (x, y, z) = (tx, ty, tz);
        velocity = next_velocity;
        if !stopped {
            spin = p.divide(p.cross(normal, velocity), radius);
            if !planar {
                let speed_squared = p.dot(velocity, velocity);
                if speed_squared > 0.0 {
                    let corrected =
                        (speed_squared - 2.0 * t::GRAVITY * extra_height / (1.0 + k)).max(0.0);
                    velocity = p.scale(
                        p.normalized(p.slide(velocity, next.normal)),
                        fm::sqrt(corrected),
                    );
                    spin = p.divide(p.cross(next.normal, velocity), radius);
                }
            }
        }
        if next.surface != start.surface {
            return Err("the roll changes surface".into());
        }
        ground = next;
        if stopped {
            return rest(time, x, y, z, RestBy::Step);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use golf_sim_base::variant::{Components, Dict, Variant};

    use super::*;
    use crate::corpus::{FixtureRun, projection, read};

    fn fixture(key: &str) -> FixtureRun {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        FixtureRun::read(&root.join(key).join("fixture.bin"), None, &[]).unwrap()
    }

    fn cases<'a>(run: &'a FixtureRun, call: &'a str) -> impl Iterator<Item = Dict> + 'a {
        projection::rows(&run.header)
            .filter(move |case| read::text_at(case, "call").ok() == Some(call))
            .cloned()
    }

    #[test]
    fn the_course_split_is_the_references_on_its_recorded_points() {
        let mut run = fixture("course/grids");
        let mut compared = 0;
        for case in cases(&run, "ground_split_at").collect::<Vec<_>>() {
            let course = run.require_course(&case).unwrap();
            let input = read::dict_at(&case, "input").unwrap();
            let at = read::input_at(input, "p", read::vec2).unwrap();
            let Some(Variant::Vector4(Components { values, .. })) = case.get("output") else {
                panic!("a ground split records a Vector4");
            };
            let split = course_split(&course, at);
            let mirrored = [split.datum_m, split.offset_m, split.slope.x, split.slope.y];
            assert_eq!(mirrored, *values, "{}", projection::id(&case));
            compared += 1;
        }
        assert!(compared > 0, "no recorded ground splits");
    }

    #[test]
    fn the_course_surface_is_the_references_on_its_recorded_samples() {
        let mut run = fixture("world/constant");
        let mut compared = 0;
        for case in cases(&run, "course_ground.sample_ground").collect::<Vec<_>>() {
            let course = run.require_course(&case).unwrap();
            let input = read::dict_at(&case, "input").unwrap();
            let at = read::input_at(input, "position", read::vec3).unwrap();
            let output = read::dict_at(&case, "output").unwrap();
            let recorded = (
                read::real_at(output, "height_m").unwrap(),
                read::vec3_at(output, "normal").unwrap(),
            );
            assert_eq!(
                course_surface(&course, at.x, at.z),
                recorded,
                "{}",
                projection::id(&case)
            );
            compared += 1;
        }
        assert!(compared > 0, "no recorded course samples");
    }
}
