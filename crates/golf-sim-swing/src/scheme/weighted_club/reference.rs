//! One club body's reference swing on one forgiveness level, read from the table (table.rs).

use golf_sim_base::Real;

use super::{
    super::{
        forgiveness::{Forgiveness, Level},
        tape::{ClubBody, SchemeSpec},
    },
    club_mapping::{self as m, LetGo, Reading, Turn},
    pendulum::{Body, Pendulum},
    table::{self, BODIES, Entry, FIRST_STEP},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    /// The club the table was made for, in words.
    pub club: &'static str,
    /// The body the table holds for it.
    pub body: ClubBody,
    /// The club's reference downswing stroke, seconds, and its turn from the top to PACE_TO.
    pub tempo_s: Real,
    pub pace_s: Real,
    /// The pendulum's response to a turn slowing into the ball, per unit of decel: speed_scale
    /// (less one), loft_deg, face_deg, low_point_m.
    pub decel_gains: [Real; 4],
    /// The reference lets go this long after its own top, at every reach.
    pub release_after_top_usec: i64,
    rows: &'static [u64],
}

fn bits(body: &ClubBody) -> [u64; 5] {
    [
        body.length_m.to_bits(),
        body.head_mass_kg.to_bits(),
        body.arc_radius_m.to_bits(),
        body.plane_rad.to_bits(),
        body.nominal_mps.to_bits(),
    ]
}

impl Reference {
    fn of(entry: &'static Entry, level: Level) -> Self {
        let [length_m, head_mass_kg, arc_radius_m, plane_rad, nominal_mps] =
            entry.body.map(Real::from_bits);
        let at_level = &entry.levels[level.index()];
        Self {
            club: entry.club,
            body: ClubBody {
                length_m,
                head_mass_kg,
                arc_radius_m,
                plane_rad,
                nominal_mps,
            },
            tempo_s: Real::from_bits(entry.tempo_s),
            pace_s: Real::from_bits(entry.pace_s),
            decel_gains: entry.decel_gains.map(Real::from_bits),
            release_after_top_usec: at_level.release_after_top_usec,
            rows: at_level.rows,
        }
    }

    /// The table's reference for the club body `body` on `level`, or None when the table has no
    /// row for it.
    pub fn for_body(body: &ClubBody, level: Level) -> Option<Self> {
        let key = bits(body);
        BODIES
            .iter()
            .find(|entry| entry.body == key)
            .map(|entry| Self::of(entry, level))
    }

    /// The reference a swing of `spec` on `level` is judged against. A spec with no club body, or
    /// one the table does not hold, swings the table's default club, the 7-iron.
    pub fn for_spec(spec: &SchemeSpec, level: Level) -> Self {
        Self::for_body(&spec.body, level).unwrap_or_else(|| {
            let entry = BODIES
                .iter()
                .find(|entry| entry.club == table::DEFAULT_CLUB)
                .unwrap_or(&BODIES[0]);
            Self::of(entry, level)
        })
    }

    pub fn arm_hold(&self, reach_step: i64) -> Real {
        self.value(reach_step, 0)
    }

    pub fn release_share(&self, reach_step: i64) -> Real {
        self.value(reach_step, 1)
    }

    fn value(&self, reach_step: i64, column: usize) -> Real {
        let row = usize::try_from(reach_step - FIRST_STEP).unwrap_or(0);
        Real::from_bits(self.rows[row * 2 + column])
    }
}

/// The swing lab's tuned reference tempos, seconds, for its three clubs, kept so the game judges
/// those clubs as the lab tuned them. Every other club's tempo comes from the bisection.
const LAB_TEMPO_S: [(&str, Real); 3] = [("driver", 0.6052), ("7iron", 0.6993), ("sw", 0.8354)];
/// The putter's stroke keeps the 7-iron's tempo. No pace gives its nominal speed at a full turn: at
/// the bisection's slowest the pendulum is still faster.
const PUTTER_TEMPO_OF: &str = "7iron";
/// The search for the reference's let-go starts where the arm is back down to this share of its
/// turn, and looks this far either side of it in steps, then refines.
const RELEASE_AT: Real = 0.75;
const SEARCH_BACK_USEC: i64 = 200_000;
const SEARCH_AHEAD_USEC: i64 = 100_000;
const SEARCH_STEP_USEC: i64 = 20_000;
/// The tempo bisection's bracket, seconds, and its steps.
const TEMPO_LO_S: Real = 0.3;
const TEMPO_HI_S: Real = 1.6;
const TEMPO_STEPS: usize = 12;
/// The decel gains read the pendulum at this much of the fade.
const GAIN_AMOUNT: Real = 0.5;

/// One club's entry of the table as the search finds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Searched {
    pub tempo_s: Real,
    pub pace_s: Real,
    pub decel_gains: [Real; 4],
    /// Per level: the let-go after the top, and per reach step the arm hold and release share.
    pub levels: Vec<(i64, Vec<Real>)>,
    /// Steps whose reference let go elsewhere than the level's offset.
    pub problems: Vec<String>,
}

/// The table's entry for the club `club` of body `body`, by the reference's own search.
pub fn search(club: &str, body: &ClubBody) -> Searched {
    let free = Body::of(body, 1.0);
    let tempo_of = if club == "putter" {
        PUTTER_TEMPO_OF
    } else {
        club
    };
    let tempo = LAB_TEMPO_S
        .iter()
        .find(|(id, _)| *id == tempo_of)
        .map_or_else(|| find_tempo(body), |&(_, tempo)| tempo);
    let steps: Vec<i64> = (FIRST_STEP..=table::LAST_STEP).collect();
    // The top of a turn that never lets go does not depend on the let-go's fade.
    let tops: Vec<i64> = steps
        .iter()
        .map(|&k| {
            m::run(
                &free,
                m::reach_of(k),
                Turn::Smooth,
                LetGo::Never,
                tempo,
                1.0,
            )
            .top_usec
        })
        .collect();
    let full_top = m::run(&free, 1.0, Turn::Smooth, LetGo::Never, tempo, 1.0).top_usec;
    let mut levels = Vec::new();
    let mut problems = Vec::new();
    let mut club_ideal = None;
    let mut club_offset = 0;
    for level in Level::ALL {
        let f = Forgiveness::of(level);
        let pendulum_body = Body::of(body, f.tolerance);
        let offset = best_release(&pendulum_body, 1.0, tempo) - full_top;
        let mut rows = Vec::new();
        for (n, &k) in steps.iter().enumerate() {
            let reach = m::reach_of(k);
            let release = tops[n] + offset;
            let p = m::run(
                &pendulum_body,
                reach,
                Turn::Smooth,
                LetGo::At(release),
                tempo,
                1.0,
            );
            let ideal = m::read(&p);
            if ideal.release_usec - ideal.top_usec != offset {
                problems.push(format!(
                    "{club} at {reach:.2} on {}: the reference lets go {} us after its top, not {offset}",
                    level.name(),
                    ideal.release_usec - ideal.top_usec
                ));
            }
            rows.push(ideal.arm_hold);
            rows.push(p.rec_th[p.row_at(release)] / p.theta_max);
            if level == Level::Club && k == m::reach_step(1.0) {
                club_ideal = Some(ideal);
                club_offset = offset;
            }
        }
        levels.push((offset, rows));
    }
    let decel_gains = club_ideal.map_or([Real::NAN; 4], |ideal| {
        decel_gains(body, tempo, &ideal, full_top + club_offset)
    });
    Searched {
        tempo_s: tempo,
        pace_s: m::pace_s(tempo, Turn::Smooth, 1.0),
        decel_gains,
        levels,
        problems,
    }
}

/// The pendulum's response to a turn slowing into the ball, per unit of decel: a full swing on Club
/// let go on time whose turn fades, read against the smooth reference.
fn decel_gains(club: &ClubBody, tempo: Real, ideal: &Reading, release: i64) -> [Real; 4] {
    let body = Body::of(club, Forgiveness::of(Level::Club).tolerance);
    let fade = m::read(&m::run(
        &body,
        1.0,
        Turn::Fade,
        LetGo::At(release),
        tempo,
        GAIN_AMOUNT,
    ));
    let decel = ideal.arm_hold - fade.arm_hold;
    let d = m::deltas(&fade, ideal, &body);
    [
        (d.speed_scale - 1.0) / decel,
        d.loft_deg / decel,
        d.face_deg / decel,
        d.low_point_m / decel,
    ]
}

/// The let-go instant of the smooth swing of `body` turned back to `reach` that gives the most club
/// speed at the ball: a sweep either side of the rule's let-go, then a halving refinement.
fn best_release(body: &Body, reach: Real, tempo: Real) -> i64 {
    let speed = |p: &Pendulum| p.impact.map_or(0.0, |impact| impact.speed_mps);
    let at = |t: i64| {
        speed(&m::run(
            body,
            reach,
            Turn::Smooth,
            LetGo::At(t.max(0)),
            tempo,
            1.0,
        ))
    };
    let rule = m::run(
        body,
        reach,
        Turn::Smooth,
        LetGo::Rule(RELEASE_AT),
        tempo,
        1.0,
    );
    let mut best_v = speed(&rule);
    let mut step = SEARCH_STEP_USEC;
    let mut centre = rule.release_at;
    let mut t = rule.release_at - SEARCH_BACK_USEC;
    while t <= rule.release_at + SEARCH_AHEAD_USEC {
        let v = at(t);
        if v > best_v {
            best_v = v;
            centre = t.max(0);
        }
        t += step;
    }
    let mut best = centre;
    while step > 1000 {
        step /= 2;
        for t in [centre - step, centre + step] {
            let v = at(t);
            if v > best_v {
                best_v = v;
                best = t.max(0);
            }
        }
        centre = best;
    }
    best
}

/// The reference downswing time of `club`: the pace whose full swing, let go at its best instant,
/// reaches the club's nominal speed. A bisection, at the fade of tolerance 1.
fn find_tempo(club: &ClubBody) -> Real {
    let body = Body::of(club, 1.0);
    let (mut lo, mut hi) = (TEMPO_LO_S, TEMPO_HI_S);
    for _ in 0..TEMPO_STEPS {
        let mid = (lo + hi) * 0.5;
        let p = m::run(
            &body,
            1.0,
            Turn::Smooth,
            LetGo::At(best_release(&body, 1.0, mid)),
            mid,
            1.0,
        );
        if p.impact
            .is_some_and(|impact| impact.speed_mps > club.nominal_mps)
        {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}
