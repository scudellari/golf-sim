//! A planar double pendulum of the lead arm and the club, in the swing plane: the Cochran and Stobbs
//! model. The arm turns about a fixed hub under a torque from the body, which servos it toward a
//! target angle within a torque limit that falls with speed. The club hangs from the wrist on a
//! hinge. While the hold is on, the wrists hold their set under a capped torque. Letting go fades
//! the hold out over a few milliseconds and starts the wrists unhinging.
//!
//! The model steps on a fixed 1 ms grid from time 0, the swing's start. A change of target, hold or
//! release takes effect at the first step that starts at or after its stamp, so the result depends
//! only on the stamps, never on when `step_to` was called.
//!
//! Angles are in the swing plane, measured from straight down. Positive is toward the backswing.
//! The head's place and velocity are the engine's single-precision vectors, as the reference's are.

use golf_sim_base::{
    Real, fm,
    num::{clampf, deg_to_rad, lerpf},
    variant::{single, single_length},
};

use super::super::{maxf, signf, tape::ClubBody};

pub const VERSION: &str = "1";
pub const STEP_USEC: i64 = 1000;
const DT: Real = STEP_USEC as Real / 1e6;
const G: Real = 9.81;
/// The wrist's shaft, beside the head: its mass, spread along the club.
const SHAFT_KG: Real = 0.11;

/// A plane vector as the engine holds one: single-precision components, each operation rounded.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector2 {
    pub x: Real,
    pub y: Real,
}

impl Vector2 {
    pub fn new(x: Real, y: Real) -> Self {
        Self {
            x: single(x),
            y: single(y),
        }
    }

    /// The vector times a scalar, which the engine first narrows to single precision.
    pub fn scaled(self, s: Real) -> Self {
        let s = single(s);
        Self::new(self.x * s, self.y * s)
    }

    /// The vector over a scalar, which the engine first narrows to single precision.
    pub fn over(self, s: Real) -> Self {
        let s = single(s);
        Self::new(self.x / s, self.y / s)
    }

    pub fn plus(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y)
    }

    pub fn length(self) -> Real {
        single_length(self.x, self.y)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub arm_m: Real,
    /// The arm's inertia about the hub, and its first moment for gravity.
    pub arm_i: Real,
    pub arm_s: Real,
    pub club_m: Real,
    pub club_mass: Real,
    /// First and second moments of the club about the wrist.
    pub s: Real,
    pub i: Real,
    pub g_plane: Real,
    /// Plane incline from the ground, radians.
    pub plane_rad: Real,
    /// The head's arc about the hands, metres, for the low point.
    pub arc_radius_m: Real,
    /// The body's servo on the arm: natural frequency, the torque limit, and the arm speed at which
    /// the torque has fallen to nothing.
    pub servo_w: Real,
    pub torque_max: Real,
    pub omega_max: Real,
    /// The wrist set: full cock, reached once the arm has turned set_full_rad.
    pub cock_rad: Real,
    pub set_full_rad: Real,
    pub hold_k: Real,
    pub hold_c: Real,
    /// The wrists' torques as shares of the arm's pull on the club at the ball in a nominal swing.
    pub hold_floor: Real,
    pub hold_share: Real,
    pub throw_share: Real,
    pub throw_taper_rad: Real,
    /// The arm's pull on the club at the ball in a full nominal swing, and the share of it a swing
    /// of each length gets.
    pub pull_full: Real,
    pub speed_at_zero: Real,
    pub full_turn_rad: Real,
    pub fade_s: Real,
    /// The free wrist: a soft spring toward straight, light damping, and two stops.
    pub soft_k: Real,
    pub soft_c: Real,
    pub stop_min_rad: Real,
    pub stop_max_rad: Real,
    pub stop_k: Real,
    pub stop_c: Real,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            arm_m: 0.6,
            arm_i: 1.15,
            arm_s: 2.0,
            club_m: 1.0,
            club_mass: 0.31,
            s: 0.27,
            i: 0.3,
            g_plane: 8.0,
            plane_rad: 1.0,
            arc_radius_m: 1.0,
            servo_w: 50.0,
            torque_max: 200.0,
            omega_max: 60.0,
            cock_rad: deg_to_rad(90.0),
            set_full_rad: deg_to_rad(90.0),
            hold_k: 150.0,
            hold_c: 3.0,
            hold_floor: 4.0,
            hold_share: 0.6,
            throw_share: 0.6,
            throw_taper_rad: 0.2,
            pull_full: 30.0,
            speed_at_zero: 0.2,
            full_turn_rad: deg_to_rad(145.0),
            fade_s: 0.025,
            soft_k: 0.5,
            soft_c: 0.05,
            stop_min_rad: deg_to_rad(-25.0),
            stop_max_rad: deg_to_rad(95.0),
            stop_k: 300.0,
            stop_c: 2.0,
        }
    }
}

impl Body {
    /// The pendulum of `club`. `fade_scale` stretches the let-go's fade: the forgiveness's
    /// tolerance.
    pub fn of(club: &ClubBody, fade_scale: Real) -> Self {
        let mut b = Self {
            club_m: club.length_m,
            ..Self::default()
        };
        let head = club.head_mass_kg;
        b.club_mass = head + SHAFT_KG;
        b.s = head * b.club_m + SHAFT_KG * b.club_m * 0.5;
        b.i = head * b.club_m * b.club_m + SHAFT_KG * b.club_m * b.club_m / 3.0;
        b.plane_rad = club.plane_rad;
        b.arc_radius_m = club.arc_radius_m;
        b.g_plane = G * fm::sin(b.plane_rad);
        b.fade_s *= fade_scale;
        let arm_speed = club.nominal_mps / (b.arm_m + 2.0 * b.club_m);
        b.pull_full = b.s * b.arm_m * arm_speed * arm_speed;
        b
    }

    /// The arm's pull for a swing that turned back `reached` radians.
    pub fn pull(&self, reached: Real) -> Real {
        let share = self.speed_at_zero
            + (1.0 - self.speed_at_zero) * clampf(reached / self.full_turn_rad, 0.0, 1.0);
        self.pull_full * share * share
    }

    pub fn radius(&self) -> Real {
        self.arm_m + self.club_m
    }
}

/// What the club did at the ball, interpolated inside the step that crossed it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Impact {
    pub usec: i64,
    pub speed_mps: Real,
    /// Club angle and wrist angle at the ball.
    pub psi: Real,
    pub theta: Real,
    pub beta: Real,
    pub theta_dot: Real,
    /// The head's place and velocity at the ball, in the plane.
    pub head: Vector2,
    pub velocity: Vector2,
    /// The head's speed peak before the ball: its instant and size.
    pub peak_usec: i64,
    pub peak_mps: Real,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    Target(Real),
    Hold,
    LetGo,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pendulum {
    pub body: Body,
    /// The next step starts here.
    pub t_usec: i64,
    pub th: Real,
    pub thd: Real,
    pub be: Real,
    pub bed: Real,
    pub target: Real,
    pub hold_from: i64,
    pub release_at: i64,
    pub theta_max: Real,
    pub top_usec: i64,
    pub impact: Option<Impact>,
    /// One row per step start: usec, arm angle, arm speed, wrist angle, head speed.
    pub rec_usec: Vec<i64>,
    pub rec_th: Vec<Real>,
    pub rec_thd: Vec<Real>,
    pub rec_be: Vec<Real>,
    pub rec_speed: Vec<Real>,
    /// Changes not yet applied, in the order given.
    pending: Vec<(i64, Change)>,
}

impl Pendulum {
    pub fn new(body: Body) -> Self {
        Self {
            body,
            t_usec: 0,
            th: 0.0,
            thd: 0.0,
            be: 0.0,
            bed: 0.0,
            target: 0.0,
            hold_from: -1,
            release_at: -1,
            theta_max: 0.0,
            top_usec: -1,
            impact: None,
            rec_usec: Vec::new(),
            rec_th: Vec::new(),
            rec_thd: Vec::new(),
            rec_be: Vec::new(),
            rec_speed: Vec::new(),
            pending: Vec::new(),
        }
    }

    /// The arm's target angle from `usec` on.
    pub fn set_target(&mut self, usec: i64, angle: Real) {
        self.pending.push((usec, Change::Target(angle)));
    }

    pub fn press(&mut self, usec: i64) {
        self.pending.push((usec, Change::Hold));
    }

    pub fn let_go(&mut self, usec: i64) {
        self.pending.push((usec, Change::LetGo));
    }

    /// Integrates every step that starts before `usec`. Changes stamped at or before a step's start
    /// apply to it.
    pub fn step_to(&mut self, usec: i64) {
        while self.t_usec < usec && self.impact.is_none() {
            if !self.pending.is_empty() {
                self.apply_pending();
            }
            self.record();
            let (th0, thd0, be0, bed0) = (self.th, self.thd, self.be, self.bed);
            let phi0 = self.head_angle();
            self.rk4();
            self.after_step(th0, thd0, be0, bed0, phi0);
            self.t_usec += STEP_USEC;
        }
    }

    pub fn head_at(&self, theta: Real, beta: Real) -> Vector2 {
        u(theta)
            .scaled(self.body.arm_m)
            .plus(u(theta + beta).scaled(self.body.club_m))
    }

    pub fn head_velocity(
        &self,
        theta: Real,
        theta_dot: Real,
        beta: Real,
        beta_dot: Real,
    ) -> Vector2 {
        du(theta)
            .scaled(self.body.arm_m * theta_dot)
            .plus(du(theta + beta).scaled(self.body.club_m * (theta_dot + beta_dot)))
    }

    /// The row of the step that starts at or before `usec`, clamped to the rows recorded.
    pub fn row_at(&self, usec: i64) -> usize {
        let after = self.rec_usec.partition_point(|&at| at <= usec);
        after
            .saturating_sub(1)
            .min(self.rec_usec.len().saturating_sub(1))
    }

    fn apply_pending(&mut self) {
        let now = self.t_usec;
        let mut keep = Vec::new();
        for &(at, change) in &self.pending {
            if at > now {
                keep.push((at, change));
                continue;
            }
            match change {
                Change::Target(angle) => self.target = angle,
                Change::Hold => {
                    if self.hold_from < 0 {
                        self.hold_from = at;
                    }
                }
                Change::LetGo => {
                    if self.hold_from >= 0 && self.release_at < 0 {
                        self.release_at = at;
                    }
                }
            }
        }
        self.pending = keep;
    }

    fn record(&mut self) {
        self.rec_usec.push(self.t_usec);
        self.rec_th.push(self.th);
        self.rec_thd.push(self.thd);
        self.rec_be.push(self.be);
        let speed = self
            .head_velocity(self.th, self.thd, self.be, self.bed)
            .length();
        self.rec_speed.push(speed);
    }

    /// One classic Runge-Kutta step, each stage in the reference's order so the sums round alike.
    fn rk4(&mut self) {
        let t = self.t_usec as Real / 1e6;
        let h = DT * 0.5;
        let (th, thd, be, bed) = (self.th, self.thd, self.be, self.bed);
        let (k1_thd, k1_bed) = self.deriv(t, th, thd, be, bed);
        let s2_thd = thd + k1_thd * h;
        let s2_bed = bed + k1_bed * h;
        let (k2_thd, k2_bed) = self.deriv(t + h, th + thd * h, s2_thd, be + bed * h, s2_bed);
        let s3_thd = thd + k2_thd * h;
        let s3_bed = bed + k2_bed * h;
        let (k3_thd, k3_bed) = self.deriv(t + h, th + s2_thd * h, s3_thd, be + s2_bed * h, s3_bed);
        let s4_thd = thd + k3_thd * DT;
        let s4_bed = bed + k3_bed * DT;
        let (k4_thd, k4_bed) =
            self.deriv(t + DT, th + s3_thd * DT, s4_thd, be + s3_bed * DT, s4_bed);
        self.th += DT / 6.0 * (thd + 2.0 * s2_thd + 2.0 * s3_thd + s4_thd);
        self.thd += DT / 6.0 * (k1_thd + 2.0 * k2_thd + 2.0 * k3_thd + k4_thd);
        self.be += DT / 6.0 * (bed + 2.0 * s2_bed + 2.0 * s3_bed + s4_bed);
        self.bed += DT / 6.0 * (k1_bed + 2.0 * k2_bed + 2.0 * k3_bed + k4_bed);
    }

    /// The two-link equations of motion at time t, solved for the arm's and the wrist's angular
    /// accelerations.
    fn deriv(
        &self,
        t: Real,
        theta: Real,
        theta_dot: Real,
        beta: Real,
        beta_dot: Real,
    ) -> (Real, Real) {
        let b = &self.body;
        let psi = theta + beta;
        let psi_dot = theta_dot + beta_dot;
        let tau_w = self.wrist_torque(t, maxf(self.theta_max, theta), beta, beta_dot);
        let tau_s = self.body_torque(theta, theta_dot);
        let m11 = b.arm_i + b.club_mass * b.arm_m * b.arm_m;
        let m12 = b.s * b.arm_m * fm::cos(beta);
        let sa = b.s * b.arm_m * fm::sin(beta);
        let r1 = tau_s - tau_w + sa * psi_dot * psi_dot
            - (b.arm_s + b.club_mass * b.arm_m) * b.g_plane * fm::sin(theta);
        let r2 = tau_w - sa * theta_dot * theta_dot - b.s * b.g_plane * fm::sin(psi);
        let det = m11 * b.i - m12 * m12;
        let a_th = (r1 * b.i - m12 * r2) / det;
        let a_be = (m11 * r2 - m12 * r1) / det - a_th;
        (a_th, a_be)
    }

    /// The body's torque on the arm toward the target: a stiff servo, limited by a torque that
    /// falls to nothing at the arm's top speed in the direction it is turning.
    fn body_torque(&self, theta: Real, theta_dot: Real) -> Real {
        let b = &self.body;
        let w = b.servo_w;
        let cmd = (b.arm_i + b.club_mass * b.arm_m * b.arm_m)
            * (w * w * (self.target - theta) - 2.0 * w * theta_dot);
        let mut cap = b.torque_max;
        if signf(cmd) == signf(theta_dot) {
            cap *= maxf(0.0, 1.0 - theta_dot.abs() / b.omega_max);
        }
        clampf(cmd, -cap, cap)
    }

    fn wrist_torque(&self, t: Real, reached: Real, beta: Real, beta_dot: Real) -> Real {
        let b = &self.body;
        let mut tau = -b.soft_k * beta - b.soft_c * beta_dot;
        let hold = self.hold_share(t);
        let pull = b.pull(reached);
        if self.release_at >= 0 {
            tau -= (1.0 - hold)
                * b.throw_share
                * pull
                * clampf((beta - b.stop_min_rad) / b.throw_taper_rad, 0.0, 1.0);
        }
        if hold > 0.0 {
            let set_to = b.cock_rad * clampf(reached / b.set_full_rad, 0.0, 1.0);
            let cap = maxf(b.hold_floor, b.hold_share * pull) * hold;
            tau += clampf(
                hold * (b.hold_k * (set_to - beta) - b.hold_c * beta_dot),
                -cap,
                cap,
            );
        }
        if beta < b.stop_min_rad {
            tau += b.stop_k * (b.stop_min_rad - beta) - b.stop_c * beta_dot;
        } else if beta > b.stop_max_rad {
            tau += b.stop_k * (b.stop_max_rad - beta) - b.stop_c * beta_dot;
        }
        tau
    }

    fn hold_share(&self, t: Real) -> Real {
        if self.hold_from < 0 {
            return 0.0;
        }
        if self.release_at < 0 {
            return 1.0;
        }
        let since = t - self.release_at as Real / 1e6;
        if since <= 0.0 {
            1.0
        } else {
            fm::exp(-since / self.body.fade_s)
        }
    }

    fn head_angle(&self) -> Real {
        let p = self.head_at(self.th, self.be);
        fm::atan2(p.x, -p.y)
    }

    /// Tracks the top and finds the ball: the first crossing of angle 0 on the way down, once the
    /// arm has turned back.
    fn after_step(&mut self, th0: Real, thd0: Real, be0: Real, bed0: Real, phi0: Real) {
        if self.th > self.theta_max {
            self.theta_max = self.th;
            self.top_usec = self.t_usec + STEP_USEC;
        }
        if self.theta_max < 0.2 || self.thd >= 0.0 {
            return;
        }
        let phi1 = self.head_angle();
        // The head below the hub's level: past straight up the angle wraps, and that is not the
        // ball.
        if phi0 > 0.0 && phi1 <= 0.0 && phi0 < std::f64::consts::PI * 0.5 {
            self.impact_at(th0, thd0, be0, bed0, phi0 / (phi0 - phi1));
        }
    }

    fn impact_at(&mut self, th0: Real, thd0: Real, be0: Real, bed0: Real, f: Real) {
        let theta = lerpf(th0, self.th, f);
        let theta_dot = lerpf(thd0, self.thd, f);
        let beta = lerpf(be0, self.be, f);
        let beta_dot = lerpf(bed0, self.bed, f);
        let velocity = self.head_velocity(theta, theta_dot, beta, beta_dot);
        let mut m = Impact {
            usec: self.t_usec + fm::round(f * STEP_USEC as Real) as i64,
            theta,
            theta_dot,
            beta,
            psi: theta + beta,
            head: self.head_at(theta, beta),
            velocity,
            speed_mps: velocity.length(),
            ..Impact::default()
        };
        for k in 0..self.rec_usec.len() {
            if self.rec_usec[k] >= self.top_usec && self.rec_speed[k] > m.peak_mps {
                m.peak_mps = self.rec_speed[k];
                m.peak_usec = self.rec_usec[k];
            }
        }
        if m.speed_mps >= m.peak_mps {
            m.peak_mps = m.speed_mps;
            m.peak_usec = m.usec;
        }
        self.impact = Some(m);
    }
}

fn u(a: Real) -> Vector2 {
    Vector2::new(fm::sin(a), -fm::cos(a))
}

fn du(a: Real) -> Vector2 {
    Vector2::new(fm::cos(a), fm::sin(a))
}
