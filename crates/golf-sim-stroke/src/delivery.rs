//! Build club delivery from a resolved address, lie, and swing.

use golf_sim_base::{
    ClubId, Real, Seed, Surface, fm,
    num::{clampf, deg_to_rad, lerpf},
    seed::SeedStream,
    trace::{Phase, Probe, Source},
};
use golf_sim_conditions::lies::AddressLie;
use golf_sim_physics::{
    facade::{sole_height_for_strike, standard_ball, standard_club},
    values::{ClubSpec, Delivery, Lie},
};
use golf_sim_swing::execution::Execution;

use crate::{address::Address, tuning as t};

#[derive(Clone, Debug, PartialEq)]
pub struct DeliveryInput {
    pub club: ClubId,
    pub address: Address,
    pub lie: AddressLie,
    pub attempt_seed: Seed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BuiltDelivery {
    pub club: ClubSpec,
    pub delivery: Delivery,
    pub lie: Lie,
    pub fault: Real,
    /// The swing asked for a strike past the heel. The physics cannot play a shank, so the strike
    /// is held at the heel and the swing reports what it would have been.
    pub would_shank: bool,
}

/// What a swing adds to its setup's delivery, before any scatter. The default is the setup's own
/// swing at power 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Terms {
    pub power: Real,
    /// Club speed is the expected speed of `power` times (1 + speed_add + scatter) times
    /// speed_scale.
    pub speed_add: Real,
    pub speed_scale: Real,
    pub face_deg: Real,
    pub path_deg: Real,
    pub loft_deg: Real,
    /// True when moving the low point also adds the loft the arc gives it.
    pub loft_follows_arc: bool,
    pub low_point_m: Real,
    /// Positive is deeper into the ground.
    pub depth_m: Real,
    /// The strike across the face, metres toward the toe, before scatter and the hold to the face.
    pub toe_m: Real,
    /// The strike up the face on a peg, metres.
    pub up_m: Real,
    pub fault: Real,
}

impl Default for Terms {
    fn default() -> Self {
        Self {
            power: 0.0,
            speed_add: 0.0,
            speed_scale: 1.0,
            face_deg: 0.0,
            path_deg: 0.0,
            loft_deg: 0.0,
            loft_follows_arc: false,
            low_point_m: 0.0,
            depth_m: 0.0,
            toe_m: 0.0,
            up_m: 0.0,
            fault: 0.0,
        }
    }
}

/// The meter's drawn noise: its hidden noise and spread, and whether the toe takes them.
struct Scatter {
    hidden: t::Hidden,
    spread: t::Spread,
    on_toe: bool,
}

impl DeliveryInput {
    pub fn on_a_peg(&self) -> bool {
        self.lie.ball.is_teed() && self.address.tee_height_m > 0.0
    }

    pub fn peg_share(&self) -> Real {
        if !self.on_a_peg() {
            return 0.0;
        }
        let stock_tee = Address::stock(self.club).tee_height_m;
        if stock_tee > 0.0 {
            clampf(self.address.tee_height_m / stock_tee, 0.0, 1.0)
        } else {
            1.0
        }
    }

    /// The slope along the aim that the golfer stands on: the ground under the feet, up to the
    /// steepest bank a person keeps their balance on through a swing.
    pub fn stance_along_rad(&self) -> Real {
        clampf(
            self.lie.slope_along_rad,
            -t::STANCE_SLOPE_LIMIT_RAD,
            t::STANCE_SLOPE_LIMIT_RAD,
        )
    }

    /// The slope from the feet to the ball's line that the golfer stands on, limited the same way.
    pub fn stance_across_rad(&self) -> Real {
        clampf(
            self.lie.slope_across_rad,
            -t::STANCE_SLOPE_LIMIT_RAD,
            t::STANCE_SLOPE_LIMIT_RAD,
        )
    }

    pub fn expected_speed_mps(&self, power: Real) -> Real {
        let speed_fraction = speed_fraction(power, self.club == ClubId::Putter);
        let slopes = self.stance_along_rad().abs() + self.stance_across_rad().abs();
        let feet_in_sand = Real::from(u8::from(self.lie.lead_foot_surface == Surface::Bunker))
            + Real::from(u8::from(self.lie.trail_foot_surface == Surface::Bunker));
        t::club_speed_mps(self.club)
            * speed_fraction
            * (1.0 - t::GRIP_SPEED_PER_M * self.address.grip_down_m)
            * (1.0 - t::SLOPE_SPEED_LOSS_PER_RAD * slopes)
            * (1.0 - t::SAND_FOOT_SPEED_LOSS * feet_in_sand)
    }

    pub fn expected_toe_m(&self) -> Real {
        let bias = t::SLOPE_TOE_BIAS_M_PER_RAD * self.stance_across_rad();
        if bias < 0.0 {
            (bias + t::GRIP_TOE_RELIEF_M_PER_M * self.address.grip_down_m).min(0.0)
        } else {
            bias
        }
    }
}

/// The share of a full swing's club speed that a press at `power` gives. The putter's rises in one
/// line through every length, so its gauge has no overswing.
pub(crate) fn speed_fraction(power: Real, putter: bool) -> Real {
    if putter {
        t::PUTT_REACH_SPEED * power
    } else if power > 1.0 {
        1.0 + t::OVERSWING_SPEED_GAIN * (power - 1.0)
    } else {
        lerpf(t::SPEED_AT_ZERO_POWER, 1.0, power)
    }
}

pub fn fault_curve(timing_fault: Real) -> Real {
    let magnitude = timing_fault.abs();
    (0.5 * magnitude.min(1.0) + 0.5 * fm::asinh((magnitude - 1.0).max(0.0))).copysign(timing_fault)
}

/// A meter swing's delivery. Previews disable hidden noise and spread. A timeout still resolves as
/// a seeded mishit.
pub fn build<P: Probe>(
    input: &DeliveryInput,
    execution: Execution,
    with_noise: bool,
    probe: &mut P,
) -> BuiltDelivery {
    let address = &input.address;
    let putter = input.club == ClubId::Putter;

    if P::ENABLED {
        probe.begin_phase(Phase::Delivery);
    }
    let (fault, power, timeout_toe, spread_u) = if execution.timed_out {
        let mut stream = SeedStream::derived(input.attempt_seed, "timeout");
        let sign = record_draw(probe, "timeout.sign", stream.next_sign());
        let size = record_draw(
            probe,
            "timeout.fault",
            stream.next_range(t::TIMEOUT_FAULT_MIN, t::TIMEOUT_FAULT_MAX),
        );
        let power_scale = record_draw(
            probe,
            "timeout.power",
            stream.next_range(t::TIMEOUT_POWER_MIN, 1.0),
        );
        let toe = record_draw(probe, "timeout.toe", stream.next_gaussian());
        (
            sign * size,
            execution.power * power_scale,
            toe * t::TIMEOUT_TOE_SD_M,
            t::SPREAD_CAP_U,
        )
    } else {
        (
            fault_curve(execution.timing_fault),
            execution.power,
            0.0,
            (execution.timing_fault.abs() - 1.0).clamp(0.0, t::SPREAD_CAP_U),
        )
    };
    let overshoot = (power - address.swing_length).max(0.0);
    let spread_u = (spread_u + t::OVERSHOOT_SPREAD_U * overshoot).min(t::SPREAD_CAP_U);
    let (hidden_scale, spread_scale) = if with_noise {
        let putt_scale = if putter { t::PUTT_HIDDEN_SCALE } else { 1.0 };
        (
            (1.0 + t::OVERSWING_NOISE_GAIN * overshoot) * putt_scale,
            spread_u * t::SPREAD_GAIN,
        )
    } else {
        (0.0, 0.0)
    };
    let (hidden, spread) = execution_noise(
        input.attempt_seed,
        putter,
        hidden_scale,
        spread_scale,
        probe,
    );
    let pattern = match (putter, fault > 0.0) {
        (true, true) => t::PUTT_LATE,
        (true, false) => t::PUTT_EARLY,
        (false, true) => t::LATE,
        (false, false) => t::EARLY,
    };
    let size = fault.abs();
    let strike = if execution.timed_out {
        None
    } else {
        execution.strike_m
    };
    let toe_bias = input.expected_toe_m();
    let toe_m = if execution.timed_out {
        toe_bias + timeout_toe
    } else {
        strike.map_or(toe_bias + pattern.toe_m * size, |strike| strike.x)
    };
    let terms = Terms {
        power,
        speed_add: pattern.speed * size,
        face_deg: pattern.face_deg * size,
        path_deg: pattern.path_deg * size,
        loft_deg: pattern.loft_deg * size,
        low_point_m: pattern.lp_m * size,
        depth_m: -(pattern.depth_m * size),
        toe_m,
        up_m: strike.map_or(0.0, |strike| strike.y),
        fault,
        ..Terms::default()
    };
    let scatter = Scatter {
        hidden,
        spread,
        on_toe: !execution.timed_out,
    };
    deliver(input, &terms, Some(&scatter), probe)
}

/// The one arithmetic from a swing's terms to its delivery. The meter's bits depend on the order of
/// every sum here, as the reference's do.
fn deliver<P: Probe>(
    input: &DeliveryInput,
    terms: &Terms,
    scatter: Option<&Scatter>,
    probe: &mut P,
) -> BuiltDelivery {
    let club = standard_club(input.club);
    let row = t::club(input.club);
    let address = &input.address;
    let stock = Address::stock(input.club);
    let lie = input.lie.sim_lie(address.tee_height_m);
    let none = Scatter {
        hidden: t::Hidden::default(),
        spread: t::Spread::default(),
        on_toe: false,
    };
    let Scatter {
        hidden,
        spread,
        on_toe,
    } = scatter.unwrap_or(&none);

    let speed = input.expected_speed_mps(terms.power)
        * (1.0 + terms.speed_add + hidden.speed + spread.speed)
        * terms.speed_scale;

    let arc = club.arc_radius_m;
    let reach = t::LOW_POINT_LIMIT * arc;
    let peg = input.peg_share();
    let peg_attack = deg_to_rad(row.attack_deg);
    let ground_attack = peg_attack.min(deg_to_rad(t::UNTEED_ATTACK_MAX_DEG));
    let attack0 = lerpf(ground_attack, peg_attack, peg);
    let loft0 =
        club.loft_rad + deg_to_rad(row.loft_delta_deg) + t::LOFT_PER_ARC * (attack0 - peg_attack);
    let low_point0 = -arc * fm::sin(attack0);
    let hands = address.hands_forward_rad - stock.hands_forward_rad;
    let low_point_setup = clampf(
        low_point0 - (address.ball_forward_m - stock.ball_forward_m)
            + hands * t::HANDS_LOW_POINT_M_PER_RAD,
        -reach,
        reach,
    );
    let attack_setup = -fm::asin(low_point_setup / arc);
    let loft_setup = loft0 + t::LOFT_PER_ARC * (attack_setup - attack0) - hands
        + t::FACE_OPEN_LOFT * address.face_open_rad;
    let low_point = clampf(
        low_point_setup + terms.low_point_m + hidden.lp_m + spread.lp_m,
        -reach,
        reach,
    );
    let attack = -fm::asin(low_point / arc);

    let nominal = Delivery {
        club_speed_mps: speed,
        attack_rad: attack0,
        dynamic_loft_rad: loft0,
        ..Delivery::default()
    };
    let ball = standard_ball();
    let strike_up0 = row.strike_up_mm / 1000.0;
    let sole_for = |lie: &Lie, up| sole_height_for_strike(&club, &ball, &nominal, lie, up);
    let bunker = lie.surface == Surface::Bunker;
    let mut sole0 = sole_for(&lie, strike_up0).max(t::sole_clearance_m(lie.surface));
    if bunker {
        sole0 += lie.ball_height_m.min(0.0);
    }

    // In sand the arc stays under the stance. Moving the ball forward can turn a pick
    // into a splash, because the club reaches the sand well before it reaches the ball.
    let follows = if bunker { 0.0 } else { t::ARC_FOLLOWS_SETUP };
    let expected_rise = lerpf(
        arc_rise(arc, low_point0),
        arc_rise(arc, low_point_setup),
        follows,
    );
    let mut peg_strike = 0.0;
    if peg > 0.0 {
        let arc_lie = Lie::tee(
            stock.tee_height_m + t::TEE_ARC_FOLLOW * (address.tee_height_m - stock.tee_height_m),
        );
        let peg_sole0 = sole_for(&arc_lie, strike_up0);
        sole0 = lerpf(sole0, peg_sole0, peg);
        let strike_up = terms.up_m + hidden.up_m;
        peg_strike = peg * (sole_for(&arc_lie, strike_up0 + strike_up) - peg_sole0);
    }
    let sole = sole0 - expected_rise - terms.depth_m
        + hidden.depth_m
        + arc_rise(arc, low_point)
        + peg_strike;

    let toe = if *on_toe {
        terms.toe_m + (hidden.toe_m + spread.toe_m)
    } else {
        terms.toe_m
    };
    let plane = deg_to_rad(row.plane_deg);
    let swing_direction = -Delivery::path_on_plane(0.0, plane, attack0) - address.stance_open_rad
        + deg_to_rad(terms.path_deg + hidden.path_deg + spread.path_deg);
    let mut loft = loft_setup + deg_to_rad(terms.loft_deg + hidden.loft_deg);
    if terms.loft_follows_arc {
        loft += t::LOFT_PER_ARC * (attack - attack_setup);
    }
    // The club swings through the ground at the ball, so the arc and the loft tilt with the
    // slope there, whatever the feet stand on.
    let tilt = input.lie.ball_slope_along_rad;
    let delivery = Delivery {
        club_speed_mps: speed.max(0.0),
        attack_rad: attack + tilt,
        dynamic_loft_rad: loft + tilt,
        path_rad: Delivery::path_on_plane(swing_direction, plane, attack),
        face_rad: address.face_open_rad
            + deg_to_rad(terms.face_deg + hidden.face_deg + spread.face_deg),
        dynamic_lie_rad: t::SLOPE_LIE_FRACTION * input.stance_across_rad(),
        sole_height_m: sole,
        strike_toe_m: clampf(toe, -club.face_half_width_m, club.face_half_width_m),
    };

    trace_setup(probe, input.club, row, terms.fault, low_point);
    let would_shank = toe < -club.face_half_width_m;
    BuiltDelivery {
        club,
        delivery,
        lie,
        fault: terms.fault,
        would_shank,
    }
}

fn arc_rise(radius: Real, along: Real) -> Real {
    radius - fm::sqrt(radius * radius - along * along)
}

fn execution_noise(
    seed: Seed,
    putter: bool,
    hidden_scale: Real,
    spread_scale: Real,
    probe: &mut impl Probe,
) -> (t::Hidden, t::Spread) {
    let mut stream = SeedStream::derived(seed, "execution");
    let mut draw = |name, deviation, scale| {
        record_draw(probe, name, stream.next_gaussian()) * deviation * scale
    };

    // Draw every field in order, including ones that are disabled for this stroke.
    let h = t::HIDDEN;
    let hidden = t::Hidden {
        face_deg: draw("hidden.face_deg", h.face_deg, hidden_scale),
        path_deg: draw("hidden.path_deg", h.path_deg, hidden_scale),
        loft_deg: draw("hidden.loft_deg", h.loft_deg, hidden_scale),
        speed: draw("hidden.speed", h.speed, hidden_scale),
        lp_m: draw("hidden.lp_m", h.lp_m, hidden_scale),
        depth_m: draw("hidden.depth_m", h.depth_m, hidden_scale),
        toe_m: draw("hidden.toe_m", h.toe_m, hidden_scale),
        up_m: draw("hidden.up_m", h.up_m, hidden_scale),
    };
    let s = if putter { t::PUTT_SPREAD } else { t::SPREAD };
    let spread = t::Spread {
        face_deg: draw("spread.face_deg", s.face_deg, spread_scale),
        path_deg: draw("spread.path_deg", s.path_deg, spread_scale),
        speed: draw("spread.speed", s.speed, spread_scale),
        toe_m: draw("spread.toe_m", s.toe_m, spread_scale),
        lp_m: draw("spread.lp_m", s.lp_m, spread_scale),
    };
    (hidden, spread)
}

fn record_draw<P: Probe>(probe: &mut P, name: &str, draw: Real) -> Real {
    if P::ENABLED {
        probe.value(name, draw, "1", Source::SeedDraw { name: name.into() });
    }
    draw
}

fn trace_setup<P: Probe>(
    probe: &mut P,
    club: ClubId,
    row: t::ClubTuning,
    fault: Real,
    low_point: Real,
) {
    if P::ENABLED {
        for (name, value, unit) in [
            ("club_speed_mps", t::club_speed_mps(club), "m/s"),
            ("attack_deg", row.attack_deg, "deg"),
            ("loft_delta_deg", row.loft_delta_deg, "deg"),
            ("plane_deg", row.plane_deg, "deg"),
            ("strike_up_mm", row.strike_up_mm, "mm"),
        ] {
            probe.value(name, value, unit, Source::Tunable { name: name.into() });
        }
        probe.value("fault", fault, "1", Source::Computed);
        probe.value("low_point", low_point, "m", Source::Computed);
    }
}
