//! The caddie's read of a stroke: the distance he measures, and what each rule of thumb adds to it.
//!
//! He knows the measured distance and what he can see and feel: the climb to the target, the
//! treetops, the lie, the stance and the day's air. He never asks the physics about the stroke in
//! hand, so his read is rounded as a person says it and can be wrong. Each share was set against
//! the physics on level ground in standard air and rounded the way a caddie would say it. A
//! positive share plays longer.

use std::f64::consts::PI;

use golf_sim_base::{
    ClubId, Real, Surface, Vec2, Vec3, fm,
    num::{rad_to_deg, roundi, snappedf},
};
use golf_sim_conditions::{
    lies::{BallLie, DivotLie, Sit},
    world::World,
};
use golf_sim_physics::samplers::GroundSampler;

use crate::stroke;

pub const YARD: Real = 0.9144;
const FOOT: Real = 0.3048;
const MPH: Real = 0.44704;

/// A 7-iron's carry on a 5% grade fell 1.4 m for each metre of rise, and its roll fell too. Down
/// the same grade it carried 0.8 m farther for each metre of fall.
const CLIMB_UP_PER_M: Real = 1.5;
const CLIMB_DOWN_PER_M: Real = 0.8;
/// A putt loses 2 g h of its speed squared to a climb of h. On a green whose stimp is s, the climb
/// plays 2 g s / 1.83² ≈ 5.86 s times longer.
const PUTT_CLIMB_PER_STIMP_M: Real = 5.86;
/// A downhill putt plays at least this share of its length.
const PUTT_FLOOR_SHARE: Real = 0.4;
/// The stimp a green reads when the ground gives none.
const STIMP_DEFAULT_M: Real = 3.0;
const WIND_STEP_MPH: Real = 5.0;
const INTO_SHARE_PER_MPH: Real = 0.015;
const HELPING_SHARE_PER_MPH: Real = 0.01;
/// A crosswind at least this strong gets a word about the drift.
const CROSS_NAMED_MPH: Real = 5.0;
/// A club's gap, for "a one-club wind": about 12 yd through the irons.
pub const CLUB_M: Real = 12.0 * YARD;
pub const STANCE_SHARE_PER_DEG: Real = 0.01;
const STANCE_NAMED_DEG: Real = 2.0;
/// Air is named when it moves the distance by this share or more.
const AIR_NAMED_SHARE: Real = 0.02;
const TEMPERATURE_SHARE_PER_C: Real = 0.0025;
const STANDARD_TEMPERATURE_C: Real = 15.0;
const PRESSURE_SHARE: Real = 0.36;
const STANDARD_PRESSURE_PA: Real = 101_325.0;
/// The share a wedge keeps of its fairway yardage out of heavy grass, by stand (open, thick) and
/// by sit (up, normal, down), rounded down so a planned hack-out gets out.
const HACK_SHARE: [[Real; 3]; 2] = [[0.65, 0.65, 0.55], [0.35, 0.35, 0.3]];
/// A stand at least this dense reads as thick.
const THICK_DENSITY: Real = 0.45;
/// From the fringe the caddie putts when no more fringe than this lies before the green.
pub const FRINGE_PUTT_M: Real = 1.0;
/// The share of a wedge's fairway yardage the caddie counts on from a buried lie in the sand. A
/// full wedge from 12 mm down in level sand carried about 34% (sand wedge) or 37% (lob wedge) of
/// its fairway carry, and he rounds down so the wedge he plans gets out.
pub const BURIED_SAND_SHARE: Real = 0.30;
/// A read from this far out is rounded to 5 yd, and one nearer to the yard.
const FAR_M: Real = 50.0 * YARD;
/// A chip or pitch from short grass inside this distance reads no lie.
pub const SPLASH_RANGE_M: Real = 45.0;
const NUMBERS: [&str; 7] = ["no", "one", "two", "three", "four", "five", "six"];
/// The reference engine's tolerance for "approximately zero" and "approximately equal".
const CMP_EPSILON: Real = 1e-5;

/// The shot a plan plays, in the reference's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ShotKind {
    Full,
    Pitch,
    Chip,
    Bunker,
    Putt,
}

impl ShotKind {
    pub const ALL: [Self; 5] = [
        Self::Full,
        Self::Pitch,
        Self::Chip,
        Self::Bunker,
        Self::Putt,
    ];

    /// The reference's `ShotPlan.LABELS`, which a profile file keys a tuned slot by.
    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "Full swing",
            Self::Pitch => "Pitch",
            Self::Chip => "Chip",
            Self::Bunker => "Bunker splash",
            Self::Putt => "Putt",
        }
    }
}

/// A rule of thumb, in the reference's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Term {
    Climb,
    Wind,
    Lie,
    Stance,
    Air,
}

impl Term {
    pub const ALL: [Self; 5] = [Self::Climb, Self::Wind, Self::Lie, Self::Stance, Self::Air];
}

/// What one rule adds. Positive plays longer.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub term: Term,
    pub metres: Real,
    /// The reason as the caddie says it after "Plays like 160,", such as "8 yards uphill".
    pub reason: String,
    /// What the rule means for the stroke as its own sentence, or empty.
    pub then: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaddieRead {
    /// The flat distance from the ball to the target, as a rangefinder measures it.
    pub measured_m: Real,
    pub parts: Vec<Part>,
    /// The rounding of the parts together: a person's number, not a measurement.
    pub step_m: Real,
    /// The measured distance plus the parts, rounded together to `step_m`.
    pub plays_like_m: Real,
    /// The wind across the line as its own sentence, or empty.
    pub drift: &'static str,
    /// The read in a sentence, such as "Plays like 160, about a one-club wind into you."
    pub summary: String,
}

impl CaddieRead {
    /// True when the read moves the distance at all.
    pub fn adjusts(&self) -> bool {
        !self.plays_like_m.is_nan() && !is_equal_approx(self.plays_like_m, self.measured_m)
    }

    pub fn part(&self, term: Term) -> Option<&Part> {
        self.parts.iter().find(|part| part.term == term)
    }

    fn add(&mut self, term: Term, metres: Real, reason: String, then: &'static str) {
        if is_zero_approx(metres) && then.is_empty() {
            return;
        }
        self.parts.push(Part {
            term,
            metres,
            reason,
            then,
        });
    }
}

/// The read of a stroke from `lie` along the horizontal unit `aim` to `target`, with only the
/// rules in `terms`. `kind` is the shot the read is for, or None before a plan has chosen one.
pub fn read(
    world: &World<'_>,
    lie: &BallLie,
    aim: Vec3,
    target: Vec3,
    terms: &[Term],
    kind: Option<ShotKind>,
) -> CaddieRead {
    let spot = lie.spot;
    let measured_m = Vec2::new(target.x - spot.x, target.z - spot.z).length();
    let ground = world.ground();
    let at_target = ground.sample_ground(target.x, target.z);
    let putt = at_target.surface == Surface::Green
        && (lie.surface == Surface::Green
            || (lie.surface == Surface::Fringe && green_within(world, spot, aim, FRINGE_PUTT_M)));
    let step_m = if putt {
        FOOT
    } else if measured_m >= FAR_M {
        5.0 * YARD
    } else {
        YARD
    };
    let mut r = CaddieRead {
        measured_m,
        parts: Vec::new(),
        step_m,
        plays_like_m: Real::NAN,
        drift: "",
        summary: String::new(),
    };
    let climb = at_target.height_m - spot.y;
    if terms.contains(&Term::Climb) {
        let stimp = if at_target.green_speed_m > 0.0 {
            at_target.green_speed_m
        } else {
            STIMP_DEFAULT_M
        };
        let per_m = if putt {
            PUTT_CLIMB_PER_STIMP_M * stimp
        } else if climb > 0.0 {
            CLIMB_UP_PER_M
        } else {
            CLIMB_DOWN_PER_M
        };
        let mut metres = climb * per_m;
        if putt {
            metres = metres.max((PUTT_FLOOR_SHARE - 1.0) * measured_m);
        }
        let amount = roundi(metres.abs() / if putt { FOOT } else { YARD });
        let unit = match (putt, amount == 1) {
            (true, true) => "foot",
            (true, false) => "feet",
            (false, true) => "yard",
            (false, false) => "yards",
        };
        let way = if metres > 0.0 { "uphill" } else { "downhill" };
        r.add(Term::Climb, metres, format!("{amount} {unit} {way}"), "");
    }
    if !putt {
        let air = world.wind_readout(spot, 0.0);
        if terms.contains(&Term::Wind) {
            // The reference reads the mean wind at the treetops. A constant-day world has one
            // mean wind at every height, so its mean wind is the treetop wind.
            wind(&mut r, air.mean_mps, aim);
        }
        if terms.contains(&Term::Lie) {
            lie_rule(
                &mut r,
                lie,
                ground.material_name_at(spot).unwrap_or(""),
                kind,
            );
        }
        if terms.contains(&Term::Stance) {
            let seven = ClubId::Iron7;
            let footprint = stroke::footprint(seven, &stroke::stock(seven));
            let along = rad_to_deg(
                world
                    .address_lie(*lie, &footprint, aim)
                    .ball_slope_along_rad,
            );
            if along.abs() >= STANCE_NAMED_DEG {
                let reason = if along > 0.0 {
                    "an uphill lie"
                } else {
                    "a downhill lie"
                };
                r.add(
                    Term::Stance,
                    STANCE_SHARE_PER_DEG * along * measured_m,
                    reason.into(),
                    "",
                );
            }
        }
        if terms.contains(&Term::Air) {
            let warm = TEMPERATURE_SHARE_PER_C * (STANDARD_TEMPERATURE_C - air.temperature_c);
            if warm.abs() >= AIR_NAMED_SHARE {
                let reason = if warm > 0.0 { "cold air" } else { "warm air" };
                r.add(Term::Air, warm * measured_m, reason.into(), "");
            }
            let thin = PRESSURE_SHARE * (air.pressure_pa / STANDARD_PRESSURE_PA - 1.0);
            if thin.abs() >= AIR_NAMED_SHARE {
                let reason = if thin < 0.0 {
                    "thin air up here"
                } else {
                    "heavy air"
                };
                r.add(Term::Air, thin * measured_m, reason.into(), "");
            }
        }
    }
    let total: Real = r.parts.iter().map(|part| part.metres).sum();
    r.plays_like_m = measured_m + snappedf(total, r.step_m);
    r.summary = summary(&r, putt);
    r
}

/// The share of a wedge's fairway yardage that it keeps out of the heavy grass of `lie`.
pub fn hack_share(lie: &BallLie) -> Real {
    HACK_SHARE[usize::from(lie.grass_density >= THICK_DENSITY)][sit_index(lie.sit)]
}

/// True for a chip or pitch from the short rough inside the splash range, which reads no lie.
pub fn short_grass_shot(surface: Surface, distance_m: Real, kind: Option<ShotKind>) -> bool {
    matches!(surface, Surface::FirstCut | Surface::Rough)
        && distance_m <= SPLASH_RANGE_M
        && matches!(kind, Some(ShotKind::Chip | ShotKind::Pitch))
}

fn sit_index(sit: Sit) -> usize {
    match sit {
        Sit::Up => 0,
        Sit::Normal => 1,
        Sit::Down => 2,
    }
}

fn is_zero_approx(value: Real) -> bool {
    value.abs() < CMP_EPSILON
}

/// Godot's `is_equal_approx`, which the reference compares its plan targets with.
pub fn is_equal_approx(a: Real, b: Real) -> bool {
    a == b || (a - b).abs() < (CMP_EPSILON * a.abs()).max(CMP_EPSILON)
}

/// True when the green begins within `reach_m` along the aim.
fn green_within(world: &World<'_>, spot: Vec3, aim: Vec3, reach_m: Real) -> bool {
    let mut distance = 0.0;
    while distance <= reach_m {
        let point = spot + aim * distance;
        if world.ground().sample_ground(point.x, point.z).surface == Surface::Green {
            return true;
        }
        distance += 0.5;
    }
    false
}

/// The wind the treetops show, to WIND_STEP_MPH and an eighth of the compass against the aim.
fn wind(r: &mut CaddieRead, wind_mps: Vec3, aim: Vec3) {
    let flat = Vec2::new(wind_mps.x, wind_mps.z);
    let mph = snappedf(flat.length() / MPH, WIND_STEP_MPH);
    if mph < WIND_STEP_MPH {
        return;
    }
    let forward = Vec2::new(aim.x, aim.z).normalized();
    let right = Vec2::new(-forward.y, forward.x);
    let to = flat.normalized();
    let angle = snappedf(fm::atan2(to.dot(right), to.dot(forward)), PI / 4.0);
    let along = fm::cos(angle) * mph;
    let across = fm::sin(angle) * mph;
    if across.abs() >= CROSS_NAMED_MPH {
        r.drift = if across > 0.0 {
            "It'll move left to right."
        } else {
            "It'll move right to left."
        };
    }
    if along.abs() < 0.5 {
        return;
    }
    let share = if along > 0.0 {
        -HELPING_SHARE_PER_MPH * along
    } else {
        INTO_SHARE_PER_MPH * -along
    };
    let metres = share * r.measured_m;
    let clubs = snappedf(metres.abs() / CLUB_M, 0.5);
    let side = if along < 0.0 {
        "into you"
    } else {
        "behind you"
    };
    let words = if is_equal_approx(clubs, 0.5) {
        format!("half a club of wind {side}")
    } else if is_equal_approx(clubs, 1.0) {
        format!("about a one-club wind {side}")
    } else if is_equal_approx(clubs, 1.5) {
        format!("a club and a half of wind {side}")
    } else if clubs >= 2.0 {
        let whole = fm::floor(clubs);
        let name = NUMBERS[(whole as usize).min(NUMBERS.len() - 1)];
        if clubs > whole {
            format!("{name} and a half clubs of wind {side}")
        } else {
            format!("about a {name}-club wind {side}")
        }
    } else {
        format!("a little wind {side}")
    };
    r.add(Term::Wind, metres, words, "");
}

/// The mown grass the player's chart is read from, by the ball's sit. A shot from it comes out
/// with the grass's spin, about 45% of a clean lie's from the rough, so it carries and runs as a
/// flyer, and the chart's row from the lie holds that. Its rule below adds no distance.
pub const CHARTED: [Surface; 2] = [Surface::FirstCut, Surface::Rough];

/// The lie rule by surface, as (share, reason, then) for a ball sitting up, normal and down. A
/// `CHARTED` lie keeps only its words.
fn surface_rule(surface: Surface, sit: Sit) -> Option<(Real, &'static str, &'static str)> {
    let rows: [(Real, &str, &str); 3] = match surface {
        Surface::Rough => [
            (0.0, "a flyer lie", "It'll jump."),
            (0.0, "out of the rough", "It may jump."),
            (
                0.0,
                "sitting down in the rough",
                "It'll come out short and low.",
            ),
        ],
        Surface::Bunker => [
            (0.1, "off the sand", "Pick it clean."),
            (0.1, "off the sand", "Pick it clean."),
            (0.15, "off the sand, sitting down", ""),
        ],
        Surface::Hardpan => [(0.05, "off hardpan", "It'll come out low."); 3],
        Surface::CartPath => [(0.05, "off the path", "It'll come out low."); 3],
        _ => return None,
    };
    Some(rows[sit_index(sit)])
}

fn lie_rule(r: &mut CaddieRead, lie: &BallLie, ground_name: &str, kind: Option<ShotKind>) {
    if short_grass_shot(lie.surface, r.measured_m, kind) {
        return;
    }
    if lie.surface == Surface::Bunker
        && (kind == Some(ShotKind::Bunker)
            || (kind.is_none() && r.measured_m <= SPLASH_RANGE_M)
            || (kind == Some(ShotKind::Full) && lie.sit == Sit::Down))
    {
        return;
    }
    let (share, reason, then) = if lie.divot != DivotLie::None {
        (
            0.05,
            "out of a divot".to_owned(),
            "Hit down on it, it'll come out low.",
        )
    } else if lie.surface == Surface::DeepRough {
        let grass = if ground_name.is_empty() {
            "fescue".to_owned()
        } else {
            ground_name.to_lowercase()
        };
        let how = if lie.sit == Sit::Down {
            "buried in"
        } else {
            "out of"
        };
        (
            1.0 / hack_share(lie) - 1.0,
            format!("{how} the {grass}"),
            "Just get it out.",
        )
    } else if let Some((share, reason, then)) = surface_rule(lie.surface, lie.sit) {
        (share, reason.to_owned(), then)
    } else {
        return;
    };
    if is_zero_approx(share) && reason.is_empty() {
        return;
    }
    r.add(Term::Lie, share * r.measured_m, reason, then);
}

/// "Plays like 160, X and Y." from the two parts that move it most, or "Plays the number." when
/// none moves it by half a step.
fn summary(r: &CaddieRead, putt: bool) -> String {
    let mut named: Vec<&Part> = r
        .parts
        .iter()
        .filter(|part| part.metres.abs() >= 0.5 * r.step_m && !part.reason.is_empty())
        .collect();
    named.sort_by(|a, b| b.metres.abs().total_cmp(&a.metres.abs()));
    if named.is_empty() || !r.adjusts() {
        return "Plays the number.".into();
    }
    let reasons: Vec<&str> = named
        .iter()
        .take(2)
        .map(|part| part.reason.as_str())
        .collect();
    let distance = if putt {
        format!("{} ft", roundi(r.plays_like_m / FOOT))
    } else {
        roundi(r.plays_like_m / YARD).to_string()
    };
    format!("Plays like {distance}, {}.", reasons.join(" and "))
}

/// How a plan gets out of heavy grass or sand, with the ground it goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Escape {
    None,
    /// A hack-out to playable ground.
    HackOut {
        to: Surface,
    },
    /// No swing gets out to short grass; the drop is from a penalty area or for an unplayable
    /// ball, and `toward` is the ground the hack would go to, when the planner found one.
    NoWayOut {
        toward: Surface,
        in_penalty_area: bool,
    },
}

/// What the caddie's line says of a plan: its shot, its club, its escape, and its turn off the
/// line for the crosswind, left positive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanLine {
    pub kind: ShotKind,
    pub club: ClubId,
    pub escape: Escape,
    pub aim_off_rad: Real,
}

/// The shot type's words, by shot kind, before the club.
const TAKE: [&str; 5] = [
    "Take the",
    "Soft pitch with the",
    "Chip it on with the",
    "Splash it out with the",
    "Putt",
];

/// The ground a hack-out may go to, by name in his line.
pub(crate) fn playable(surface: Surface) -> Option<&'static str> {
    Some(match surface {
        Surface::Fairway => "the fairway",
        Surface::FirstCut => "the first cut",
        Surface::Rough => "the rough",
        Surface::Fringe => "the fringe",
        Surface::Green => "the green",
        _ => return None,
    })
}

/// The caddie's line for a plan made from `read`: the read, the club and the shot, and what the
/// lie does. "Plays like 160, about a one-club wind into you. Take the 6 Iron and keep it down."
pub fn advice(read: &CaddieRead, plan: &PlanLine, lie: &BallLie) -> String {
    let escape = escape_advice(plan, lie);
    if !escape.is_empty() {
        return escape;
    }
    let mut take = match plan.kind {
        ShotKind::Putt => TAKE[4].to_owned(),
        ShotKind::Chip => format!("{} {} and let it run", TAKE[2], bag_label(plan.club)),
        kind => format!("{} {}", TAKE[kind as usize], bag_label(plan.club)),
    };
    let wind = read.part(Term::Wind);
    if plan.kind == ShotKind::Full && wind.is_some_and(|part| part.metres >= CLUB_M) {
        take.push_str(" and keep it down");
    }
    let mut sentences = vec![read.summary.clone(), format!("{take}.")];
    if let Some(part) = read.part(Term::Lie)
        && !part.then.is_empty()
        && plan.kind != ShotKind::Putt
    {
        sentences.push(part.then.to_owned());
    }
    if !read.drift.is_empty() && plan.aim_off_rad != 0.0 {
        // The plan aims a full swing off for the wind, left for a positive turn.
        let start = if plan.aim_off_rad > 0.0 {
            "left"
        } else {
            "right"
        };
        sentences.push(format!(
            "{}, so start it {start}.",
            read.drift.trim_end_matches('.')
        ));
    } else if !read.drift.is_empty() {
        sentences.push(read.drift.to_owned());
    }
    sentences.join(" ")
}

/// The caddie's line for a plan out of heavy grass or sand: the hack-out to playable ground, or,
/// when no swing gets out, a drop with a penalty. Empty for any other plan.
pub fn escape_advice(plan: &PlanLine, lie: &BallLie) -> String {
    let club = bag_label(plan.club);
    if lie.surface == Surface::Bunker {
        let buried = lie.sit == Sit::Down && plan.kind == ShotKind::Full;
        if plan.escape == Escape::None && !buried {
            return String::new();
        }
        let lead = if lie.sit == Sit::Down {
            "It's sitting down in the sand. "
        } else {
            ""
        };
        let to = match plan.escape {
            Escape::HackOut { to } => format!(" to {}", playable(to).unwrap_or("")),
            _ => String::new(),
        };
        return match (plan.escape, plan.kind) {
            (Escape::NoWayOut { .. }, _) => format!(
                "{lead}Take an unplayable, or splash toward the lowest face with the {club}."
            ),
            (_, ShotKind::Bunker) => format!("{lead}Splash it out{to} with the {club}."),
            _ => format!("{lead}Get it out{to} with the {club}."),
        };
    }
    match plan.escape {
        Escape::HackOut { to } => format!(
            "No shot at the green from this grass. Hack it out to {} with the {club}.",
            playable(to).unwrap_or("")
        ),
        Escape::NoWayOut {
            toward,
            in_penalty_area,
        } => {
            let toward =
                playable(toward).map_or("forward".to_owned(), |name| format!("toward {name}"));
            let drop = if in_penalty_area {
                "a drop from the penalty area"
            } else {
                "an unplayable"
            };
            format!(
                "No swing gets this out to short grass. Take {drop}, or hack it {toward} with the {club}."
            )
        }
        Escape::None => String::new(),
    }
}

fn bag_label(club: ClubId) -> &'static str {
    crate::bag::label(club)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MPH_TO_MPS: Real = MPH;

    fn blank(measured_m: Real) -> CaddieRead {
        CaddieRead {
            measured_m,
            parts: Vec::new(),
            step_m: 5.0 * YARD,
            plays_like_m: Real::NAN,
            drift: "",
            summary: String::new(),
        }
    }

    #[test]
    fn the_wind_is_named_in_clubs_and_the_crosswind_in_a_sentence() {
        let aim = Vec3::new(0.0, 0.0, -1.0);
        for (blowing, words) in [
            (
                Vec3::new(0.0, 0.0, -15.0),
                "about a two-club wind behind you",
            ),
            (
                Vec3::new(0.0, 0.0, -20.0),
                "two and a half clubs of wind behind you",
            ),
            (
                Vec3::new(0.0, 0.0, 15.0),
                "about a three-club wind into you",
            ),
            (
                Vec3::new(0.0, 0.0, 60.0),
                "six and a half clubs of wind into you",
            ),
        ] {
            let mut r = blank(150.0);
            wind(&mut r, blowing * MPH_TO_MPS, aim);
            assert_eq!(
                r.part(Term::Wind).map(|part| part.reason.as_str()),
                Some(words)
            );
            assert_eq!(r.drift, "");
        }
        let mut r = blank(150.0);
        wind(&mut r, Vec3::new(10.0, 0.0, 0.0) * MPH_TO_MPS, aim);
        assert!(r.parts.is_empty());
        assert_eq!(r.drift, "It'll move left to right.");
    }

    #[test]
    fn each_lie_reads_its_rule_and_the_heavy_grass_its_name() {
        let lie = |surface, sit| BallLie::on(surface, sit, Vec3::ZERO);
        let mut divot = lie(Surface::Fairway, Sit::Normal);
        divot.divot = DivotLie::Fresh;
        let mut marsh = lie(Surface::DeepRough, Sit::Normal);
        marsh.grass_density = 0.55;
        let mut fescue = lie(Surface::DeepRough, Sit::Down);
        fescue.grass_density = 0.3;
        for (lie, name, distance, kind, expected) in [
            (divot, "", 150.0, None, Some((0.05, "out of a divot"))),
            (
                lie(Surface::Hardpan, Sit::Up),
                "",
                150.0,
                None,
                Some((0.05, "off hardpan")),
            ),
            (
                lie(Surface::CartPath, Sit::Down),
                "",
                150.0,
                None,
                Some((0.05, "off the path")),
            ),
            (lie(Surface::FirstCut, Sit::Down), "", 150.0, None, None),
            (lie(Surface::FirstCut, Sit::Normal), "", 150.0, None, None),
            (
                lie(Surface::Rough, Sit::Up),
                "",
                150.0,
                None,
                Some((0.0, "a flyer lie")),
            ),
            (
                marsh,
                "Marsh",
                150.0,
                None,
                Some((1.0 / 0.35 - 1.0, "out of the marsh")),
            ),
            (
                fescue,
                "",
                150.0,
                None,
                Some((1.0 / 0.55 - 1.0, "buried in the fescue")),
            ),
            (
                lie(Surface::Bunker, Sit::Down),
                "",
                150.0,
                Some(ShotKind::Full),
                None,
            ),
            (lie(Surface::Bunker, Sit::Normal), "", 30.0, None, None),
            (
                lie(Surface::Bunker, Sit::Down),
                "",
                150.0,
                None,
                Some((0.15, "off the sand, sitting down")),
            ),
            (
                lie(Surface::Rough, Sit::Up),
                "",
                40.0,
                Some(ShotKind::Chip),
                None,
            ),
        ] {
            let mut r = blank(distance);
            lie_rule(&mut r, &lie, name, kind);
            let read = r
                .part(Term::Lie)
                .map(|part| (part.metres, part.reason.as_str()));
            let expected = expected.map(|(share, reason)| (share * distance, reason));
            assert_eq!(read, expected, "{:?} {:?}", lie.surface, lie.sit);
        }
    }

    #[test]
    fn the_escapes_name_the_ground_the_drop_and_the_club() {
        let sw = crate::bag::label(ClubId::SandWedge);
        let plan = |kind, escape| PlanLine {
            kind,
            club: ClubId::SandWedge,
            escape,
            aim_off_rad: 0.0,
        };
        let heavy = BallLie::on(Surface::DeepRough, Sit::Normal, Vec3::ZERO);
        let buried = BallLie::on(Surface::Bunker, Sit::Down, Vec3::ZERO);
        for (plan, lie, line) in [
            (
                plan(
                    ShotKind::Full,
                    Escape::HackOut {
                        to: Surface::FirstCut,
                    },
                ),
                heavy,
                format!(
                    "No shot at the green from this grass. Hack it out to the first cut with the {sw}."
                ),
            ),
            (
                plan(
                    ShotKind::Full,
                    Escape::NoWayOut {
                        toward: Surface::Water,
                        in_penalty_area: true,
                    },
                ),
                heavy,
                format!(
                    "No swing gets this out to short grass. Take a drop from the penalty area, or hack it forward with the {sw}."
                ),
            ),
            (
                plan(
                    ShotKind::Bunker,
                    Escape::NoWayOut {
                        toward: Surface::Fairway,
                        in_penalty_area: false,
                    },
                ),
                buried,
                format!(
                    "It's sitting down in the sand. Take an unplayable, or splash toward the lowest face with the {sw}."
                ),
            ),
            (
                plan(ShotKind::Full, Escape::None),
                buried,
                format!("It's sitting down in the sand. Get it out with the {sw}."),
            ),
            (plan(ShotKind::Pitch, Escape::None), heavy, String::new()),
        ] {
            assert_eq!(escape_advice(&plan, &lie), line);
        }
    }
}
