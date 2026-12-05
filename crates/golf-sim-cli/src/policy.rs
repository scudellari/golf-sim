use golf_sim::{
    action::{Action, ChosenSwing, ReliefOption, StrokeChoice, Swing},
    base::{
        ClubId, PromptKind, Real, Seed, Surface, Vec2, Vec3, fm, num::snappedf, seed::SeedStream,
    },
    conditions::lies::{AddressLie, BallLie, Sit},
    hole::Hole,
    observe::{LieReading, Observation, Score},
    setup::Mode,
    stroke::{
        address::Setting,
        delivery::DeliveryInput,
        results::{End, Preview},
        stroke::{self, StrokeInput},
        tuning::{PUTT_REACH_SPEED, SPEED_AT_ZERO_POWER},
    },
};

use crate::protocol::ProfileName;

const STROKE_LIMIT: usize = 20;
/// The step the session snaps a putt's length to, a few inches of roll on a short putt.
const PUTT_MARK_STEP: Real = 0.002;
/// The trial putts a break read rolls after the first, and the pass it settles for.
const READ_TRIES: usize = 6;
const READ_CLOSE_M: Real = 0.01;
const RELIEF_ORDER: [ReliefOption; 3] = [
    ReliefOption::Lateral,
    ReliefOption::BackOnLine,
    ReliefOption::StrokeAndDistance,
];

#[derive(Clone, Copy)]
pub enum Hands {
    Exact,
    Profile(ProfileName),
}

impl Hands {
    /// A seeded draw of how far a stroke's aim strays from the line the golfer chose, or none
    /// for hands that aim true.
    fn aim_error_rad(self, hole: &Hole, strokes: usize) -> Option<Real> {
        let Self::Profile(profile) = self else {
            return None;
        };
        let sd = profile.aim_sd_deg();
        if sd == 0.0 {
            return None;
        }
        let seed = hole.record().setup.seed.derive(&format!("aim/{strokes}"));
        Some((sd * SeedStream::new(seed).next_gaussian()).to_radians())
    }
}

pub struct Played {
    pub score: Score,
    pub holed: bool,
    /// How many times the golfer took relief for a ball it could not move.
    pub unplayable: usize,
}

pub fn play(hole: &mut Hole, mode: Mode, hands: Hands) -> Result<Played, String> {
    let mut golfer = Golfer::default();
    loop {
        let view = hole.observe(mode);
        if view.prompt == PromptKind::Done || view.score.strokes >= STROKE_LIMIT {
            return Ok(Played {
                score: view.score,
                holed: view.prompt == PromptKind::Done,
                unplayable: golfer.unplayable,
            });
        }
        let action = golfer.decide(hole, &view, hands)?;
        hole.act(action).map_err(|error| error.to_string())?;
    }
}

struct Golfer {
    last: Option<Shot>,
    reliefs_here: usize,
    unplayable: usize,
    tee_retries: usize,
    putt_scale: Real,
}

struct Shot {
    ball: LieReading,
    penalties: usize,
    club: ClubId,
    length: Real,
    chip: bool,
}

impl Default for Golfer {
    fn default() -> Self {
        Self {
            last: None,
            reliefs_here: 0,
            unplayable: 0,
            tee_retries: 0,
            putt_scale: 24.0 * PUTT_REACH_SPEED * PUTT_REACH_SPEED,
        }
    }
}

impl Golfer {
    fn decide(&mut self, hole: &Hole, view: &Observation, hands: Hands) -> Result<Action, String> {
        match view.prompt {
            PromptKind::Play => {}
            PromptKind::MaybeLost => return Ok(Action::GoForward),
            PromptKind::Choose => {
                return choose_relief(hole, 0)
                    .map(|(_, action)| action)
                    .ok_or_else(|| "no usable relief offered".into());
            }
            _ => {
                return hole
                    .legal()
                    .into_iter()
                    .next()
                    .ok_or_else(|| format!("no action offered at {:?}", view.prompt));
            }
        }

        let ball = view.ball.ok_or("no ball at address")?;
        let address = view.address.as_ref().ok_or("no club at address")?;
        let mut previous_chip = None;
        if let Some(last) = &self.last {
            let report = view
                .last_stroke
                .as_ref()
                .ok_or("no previous stroke report")?;
            let moved = (point(ball.spot) - point(last.ball.spot)).length() >= 1.0;
            if !moved
                && ball.surface != Surface::Green
                && view.score.penalties == last.penalties
                && view.relief_available
                && let Some((index, action)) = choose_relief(hole, self.reliefs_here)
            {
                self.reliefs_here = (index + 1).min(RELIEF_ORDER.len() - 1);
                self.unplayable += 1;
                return Ok(action);
            }
            if view.score.penalties == last.penalties && moved {
                self.reliefs_here = 0;
            }
            if ball.surface == Surface::Tee && view.score.penalties > last.penalties {
                self.tee_retries += 1;
            }
            if last.club == ClubId::Putter && report.total.exact_m > 0.15 {
                let power = report.power.max(0.05);
                self.putt_scale += 0.7 * (report.total.exact_m / (power * power) - self.putt_scale);
            }
            if last.chip {
                previous_chip = Some((report.power.clamp(0.05, 1.0), report.total.exact_m));
            }
        }

        let distance = view.to_flag.ok_or("no distance to the flag")?.exact_m;
        let mut aim = point(address.aim);
        if ball.surface == Surface::Tee && self.tee_retries > 0 {
            let turn = 12.0 * self.tee_retries.div_ceil(2) as Real;
            let sign = if self.tee_retries.is_multiple_of(2) {
                -1.0
            } else {
                1.0
            };
            aim = turn_aim(aim, (sign * turn).to_radians());
        }
        let plan = hole.held_plan().filter(|plan| plan.club != ClubId::Putter);
        let club = match plan {
            Some(plan) => plan.club,
            None if view.mode == Mode::Tour && !address.putting && ball.surface != Surface::Tee => {
                if distance < 78.0 {
                    ClubId::SandWedge
                } else if distance < 170.0 {
                    ClubId::Iron7
                } else {
                    ClubId::Hybrid
                }
            }
            None => address.club,
        };
        if club != ClubId::Putter
            && let Some(error) = hands.aim_error_rad(hole, view.score.strokes)
        {
            aim = turn_aim(aim, error);
        }
        let mut choice =
            StrokeChoice::stock(club, point(address.aim_point)).with_aim_direction(aim);
        choice.flagstick_in = Some(ball.surface != Surface::Green);
        if let Some(plan) = plan {
            // The plan's mark plays the stroke to rest at the target, its roll included, by the
            // physics at Easy and by the caddie's read and chart at Caddie.
            choice.address = plan.address.clone();
            return Ok(self.swing(choice, plan.address.swing_length, false, ball, view, hands));
        }
        if let Some(last) = self.last.as_ref().filter(|last| last.club == club) {
            choice.address.swing_length = last.length;
        }
        let putting = club == ClubId::Putter;
        let mut power = if !putting {
            fit_stock(&mut choice, ball, distance)?
        } else if view.mode == Mode::Tour {
            // As the reference's Tour golfer does, set the putt's length to the power and press on
            // the mark: the putting meter runs only a share past its mark.
            let length = snappedf(self.putt_power(distance), PUTT_MARK_STEP);
            choice.address = choice
                .address
                .clone()
                .with_value(Setting::SwingLength, length)
                .fit(club);
            choice.address.swing_length
        } else {
            // The reference's Caddie golfer paces a putt from his last putts, as that level shows
            // no nominal roll. This golfer reads the roll at both levels, as a player judges the
            // pace, and three-putts far less. He fits the length from the caddie's putt when he
            // has one, as the reference's golfer does at Easy.
            if let Some(putt) = hole.held_plan().filter(|plan| plan.club == ClubId::Putter) {
                choice.address = putt.address.clone();
            }
            let (power, preview) = fit_putt(hole, &mut choice, distance)?;
            let read = if view.mode == Mode::Caddie {
                read_break(hole, &choice, power, aim, point(ball.spot), point(view.cup))?
            } else {
                read_putt(&preview, aim, point(ball.spot), point(view.cup), distance)
            };
            choice = choice.with_aim_direction(read);
            power
        };
        let chip = !putting && distance < 18.0;
        if chip
            && let Some((previous_power, travel)) = previous_chip
            && travel > distance + 1.0
        {
            // Below the mark, the speed of a chip still has a nonzero floor.
            let floor = SPEED_AT_ZERO_POWER;
            let speed = floor + (1.0 - floor) * previous_power;
            power = power.min((speed * fm::sqrt(distance / travel) - floor) / (1.0 - floor));
        }
        Ok(self.swing(choice, power, chip, ball, view, hands))
    }

    fn swing(
        &mut self,
        mut choice: StrokeChoice,
        power: Real,
        chip: bool,
        ball: LieReading,
        view: &Observation,
        hands: Hands,
    ) -> Action {
        let power = power.clamp(0.05, 1.0);
        choice.swing = ChosenSwing::Meter(match hands {
            Hands::Exact => Swing::Exact {
                power,
                timing_fault: 0.0,
                strike_m: Some(Vec2::ZERO),
            },
            Hands::Profile(profile) => {
                // Skill swings press at the address's target power.
                let [min, _] = Setting::SwingLength.range(choice.club);
                choice.address.swing_length = power.max(min);
                profile.swing()
            }
        });
        self.last = Some(Shot {
            ball,
            penalties: view.score.penalties,
            club: choice.club,
            length: choice.address.swing_length,
            chip,
        });
        Action::Stroke(choice)
    }

    fn putt_power(&self, distance: Real) -> Real {
        fm::sqrt((distance + 0.35) / self.putt_scale)
    }
}

fn fit_stock(choice: &mut StrokeChoice, ball: LieReading, distance: Real) -> Result<Real, String> {
    let measure = |choice: &StrokeChoice| Ok((stock_carry(choice, ball), ()));
    let initial = measure(choice)?;
    fit_length(choice, carry_target(distance), initial, measure).map(|(power, ())| power)
}

fn choose_relief(hole: &Hole, first: usize) -> Option<(usize, Action)> {
    let legal = hole.legal();
    RELIEF_ORDER
        .iter()
        .enumerate()
        .skip(first)
        .find_map(|(index, wanted)| {
            legal
                .iter()
                .find(|action| matches!(action, Action::Relief { option, .. } if option == wanted))
                .cloned()
                .map(|action| (index, action))
        })
}

fn fit_putt(
    hole: &Hole,
    choice: &mut StrokeChoice,
    distance: Real,
) -> Result<(Real, Preview), String> {
    let measure = |choice: &StrokeChoice| {
        let preview = hole.preview(choice).map_err(|error| error.to_string())?;
        Ok((preview.roll_m, preview))
    };
    let initial = measure(choice)?;
    fit_length(choice, distance + 0.35, initial, measure)
}

fn fit_length<T>(
    choice: &mut StrokeChoice,
    wanted: Real,
    (mut reach, mut reading): (Real, T),
    measure: impl Fn(&StrokeChoice) -> Result<(Real, T), String>,
) -> Result<(Real, T), String> {
    let setting = Setting::SwingLength;
    let [min, max] = setting.range(choice.club);
    let mut length = choice.address.swing_length;
    let direction = if reach < wanted { 1.0 } else { -1.0 };
    while reach.is_finite() && reach != wanted {
        let next = (length + direction * setting.step_size()).clamp(min, max);
        if (next - length).abs() < 1e-9 {
            break;
        }
        choice.address.swing_length = next;
        let (trial_reach, trial) = measure(choice)?;
        if !trial_reach.is_finite()
            || (direction < 0.0 && (trial_reach < wanted || trial_reach >= reach))
            || (direction > 0.0 && trial_reach <= reach)
        {
            break;
        }
        length = next;
        reading = trial;
        reach = trial_reach;
        if direction > 0.0 && reach >= wanted {
            break;
        }
    }
    choice.address.swing_length = length;
    let power = if reach > wanted {
        length * fm::sqrt(wanted / reach)
    } else {
        length
    };
    Ok((power, reading))
}

fn carry_target(distance: Real) -> Real {
    distance * if distance < 40.0 { 0.8 } else { 0.94 }
}

fn point([x, y, z]: [Real; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn turn_aim(aim: Vec3, angle: Real) -> Vec3 {
    let side = Vec3::new(-aim.z, 0.0, aim.x);
    aim * fm::cos(angle) + side * fm::sin(angle)
}

fn read_putt(preview: &Preview, aim: Vec3, ball: Vec3, cup: Vec3, distance: Real) -> Vec3 {
    if distance < 0.2 || preview.putt_line.is_empty() {
        return aim;
    }
    let side = Vec3::new(-aim.z, 0.0, aim.x);
    let mut drift = 0.0;
    for &point in &preview.putt_line {
        let from_ball = point - ball;
        drift = from_ball.dot(side);
        if from_ball.dot(aim) >= distance {
            break;
        }
    }
    let correction = fm::atan2((cup - ball).dot(side) - drift, distance);
    if correction.abs() > 0.001 {
        turn_aim(aim, correction)
    } else {
        aim
    }
}

/// At Caddie the golfer reads the whole break, as a good player reads a green: he rolls the putt
/// on a copy of the hole with exact hands and turns the aim until its line runs over the cup. The
/// start line the preview shows is under a metre, so it shows almost none of the break.
fn read_break(
    hole: &Hole,
    choice: &StrokeChoice,
    power: Real,
    aim: Vec3,
    ball: Vec3,
    cup: Vec3,
) -> Result<Vec3, String> {
    let toward = Vec3::new(cup.x - ball.x, 0.0, cup.z - ball.z);
    let distance = toward.length();
    if distance < 0.2 {
        return Ok(aim);
    }
    let at_cup = toward * (1.0 / distance);
    let side = Vec3::new(-at_cup.z, 0.0, at_cup.x);
    // The signed width the line passes the cup by, right positive, or None when it drops.
    let pass = |angle: Real| -> Result<Option<Real>, String> {
        let mut trial = hole.clone();
        let mut putt = choice.clone().with_aim_direction(turn_aim(at_cup, angle));
        putt = putt.with_swing(Swing::Exact {
            power,
            timing_fault: 0.0,
            strike_m: Some(Vec2::ZERO),
        });
        let step = trial
            .act(Action::Stroke(putt))
            .map_err(|error| error.to_string())?;
        let stroke = step.stroke.ok_or("no stroke from a trial putt")?;
        if stroke.outcome.end == End::Holed {
            return Ok(None);
        }
        let nearest = stroke
            .playback
            .positions
            .iter()
            .map(|&p| Vec3::new(p.x - cup.x, 0.0, p.z - cup.z))
            .min_by(|a, b| a.length().total_cmp(&b.length()))
            .ok_or("no path from a trial putt")?;
        Ok(Some(if nearest.dot(side) >= 0.0 {
            nearest.length()
        } else {
            -nearest.length()
        }))
    };
    // Secant steps on the pass width, from the line at the cup and a turn by its first miss.
    let mut a = 0.0;
    let Some(mut miss_a) = pass(a)? else {
        return Ok(at_cup);
    };
    let mut best = (miss_a.abs(), a);
    let mut b = -miss_a / distance;
    for _ in 0..READ_TRIES {
        let Some(miss_b) = pass(b)? else {
            return Ok(turn_aim(at_cup, b));
        };
        if miss_b.abs() < best.0 {
            best = (miss_b.abs(), b);
        }
        if miss_b.abs() < READ_CLOSE_M || miss_b == miss_a {
            break;
        }
        let next = b - miss_b * (b - a) / (miss_b - miss_a);
        (a, miss_a) = (b, miss_b);
        b = next;
    }
    Ok(turn_aim(at_cup, best.1))
}

fn stock_carry(choice: &StrokeChoice, ball: LieReading) -> Real {
    // Without a plan, the club's stock yardage on level ground, independent of the lie.
    let surface = if ball.surface == Surface::Tee {
        Surface::Tee
    } else {
        Surface::Fairway
    };
    let input = StrokeInput::new(
        DeliveryInput {
            club: choice.club,
            address: choice.address.clone(),
            lie: AddressLie {
                ball: BallLie::on(surface, Sit::Normal, point(ball.spot)),
                slope_along_rad: 0.0,
                slope_across_rad: 0.0,
                ball_slope_along_rad: 0.0,
                lead_foot_surface: surface,
                trail_foot_surface: surface,
                club_entry_surface: surface,
            },
            attempt_seed: Seed(0),
        },
        Vec3::new(0.0, 0.0, -1.0),
    );
    stroke::stock_carry(&input)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use golf_sim::{
        base::Seed,
        course::course::Course,
        records::hole::{Entry, HoleRecord},
        setup::HoleSetup,
    };

    use super::*;

    /// With exact hands at Caddie the golfer reads each putt's whole break, so his first putt drops.
    #[test]
    fn exact_hands_at_caddie_hole_the_first_putt() {
        let course = Course::open(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/courses/test-course"),
        )
        .unwrap();
        for number in 1..=3 {
            for seed in 1..=5 {
                let mut setup = HoleSetup::standard(&course, number, Seed(seed));
                setup.settings.info_mode = Mode::Caddie;
                let bytes = HoleRecord::begin(setup, HoleRecord::agent_driver("policy test"))
                    .to_bytes()
                    .unwrap();
                let mut hole = Hole::resume(course.clone(), &bytes).unwrap();
                let played = play(&mut hole, Mode::Caddie, Hands::Exact).unwrap();
                let putts = hole
                    .record()
                    .entries
                    .iter()
                    .filter(|entry| {
                        matches!(entry, Entry::Stroke(stroke) if stroke.facts.club_id == ClubId::Putter)
                    })
                    .count();
                assert!(
                    played.holed && putts <= 1,
                    "hole {number}, seed {seed}: {putts} putts"
                );
            }
        }
    }
}
