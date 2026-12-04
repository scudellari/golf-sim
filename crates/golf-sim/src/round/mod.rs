//! A round: the course's holes in order on one generated day, each played as its own `Hole`. The
//! round adds what lies between and around the holes: the card, picking up, the walk to the next
//! tee, the end of the round, and the round's record. The round clock runs on, so each hole starts
//! where the last one ended, after the walk.

use std::sync::Arc;

use golf_sim_base::{
    Real, Seed, Surface, Vec2, Vec3, log,
    variant::{Dict, Variant},
};
use golf_sim_conditions::{analysis::value::CourseAnalysis, plan::RoundPlan};
use golf_sim_course::course::{Course, Hole as CourseHole};

use crate::{
    action::Action,
    hole::{Hole, InRound, Step, prompt::ActionRefusal},
    records::{
        hole::{Refusal, StrokeFacts},
        round::{Ending, PickUpMode, PickUpRule, RoundHole, RoundRecord},
    },
    setup::HoleSetup,
};

/// A golfer's walking pace with a bag, on the flat.
pub const WALK_MPS: Real = 1.25;
/// A walk adds this much time for each metre it climbs: a minute for every 10 m (Naismith). A
/// change to the walk changes the round record's format, because a resume checks each hole's
/// start.
pub const CLIMB_S_PER_M: Real = 6.0;
/// A walk the course gives no path for is the straight line from the last green, this much
/// longer.
pub const WINDING: Real = 1.25;

/// Where the round stands between strokes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The hole in play takes strokes and decisions.
    Playing,
    /// The hole in play has ended, holed or picked up. Leaving it walks to the next tee.
    Ended,
    /// The next hole has begun in the record, and the golfer walks to its tee.
    Walking,
    /// The round is over, and the card is final.
    Done,
}

/// The walk to a tee: its length and its time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walk {
    pub length_m: Real,
    pub time_s: Real,
}

#[derive(Debug)]
pub struct Round {
    course: Arc<Course>,
    plan: Arc<RoundPlan>,
    analysis: Arc<CourseAnalysis>,
    /// Every hole begun, with how each ended. The hole in play's own bytes are filled in by
    /// `record()`.
    record: RoundRecord,
    hole: Hole,
    stage: Stage,
    /// The walk to the hole in play, or None on the first hole.
    walk: Option<Walk>,
}

impl Round {
    /// Starts a round of `plan` from the `tees` tees, played by `driver`. The plan and analysis
    /// must be the ones the plan was generated on, for `course`.
    pub fn start(
        course: Arc<Course>,
        plan: Arc<RoundPlan>,
        analysis: Arc<CourseAnalysis>,
        tees: &str,
        pick_up: PickUpRule,
        driver: Dict,
    ) -> Result<Self, Refusal> {
        if pick_up.over_par < 1 {
            return Err(Refusal::Round(
                "a pick-up cap is at least one over par".into(),
            ));
        }
        if let Some(problem) = problems(&course, &plan, tees).into_iter().next() {
            return Err(Refusal::Round(problem));
        }
        let data = course.data();
        let record = RoundRecord {
            versions: RoundRecord::build_versions(),
            driver,
            course_id: data.id.clone(),
            course_name: data.name.clone(),
            course_revision: course.revision().into(),
            request: plan.request(),
            generator: plan.identity().generator_version.clone(),
            tees: tees.into(),
            order: data.holes.iter().map(|hole| hole.number).collect(),
            pick_up,
            holes: Vec::new(),
        };
        let first = data
            .holes
            .first()
            .ok_or_else(|| Refusal::Round(format!("{} has no hole to play", data.name)))?;
        let tee_time_s = plan.round().calendar.tee_time_s;
        let hole = begin_hole(&course, &plan, &analysis, &record, first, tee_time_s)?;
        let mut round = Self {
            course,
            plan,
            analysis,
            record,
            hole,
            stage: Stage::Playing,
            walk: None,
        };
        round.add_entry();
        Ok(round)
    }

    /// Rebuilds a round from its record, its plan and its analysis: each hole through
    /// `Hole::resume_in`, with the clock each hole began at and the score each finished hole made
    /// checked against the record. The round resumes where its record leaves it.
    pub fn resume(
        course: Arc<Course>,
        bytes: &[u8],
        plan: Arc<RoundPlan>,
        analysis: Arc<CourseAnalysis>,
    ) -> Result<Self, Refusal> {
        let record = RoundRecord::from_bytes(bytes)?;
        let _span = log::round(Seed(record.request.seed)).entered();
        // A build's release and commit do not change a replay; every format and model version
        // does.
        for (key, version) in RoundRecord::build_versions().entries() {
            let key = key.as_str().unwrap_or_default();
            let recorded = record.versions.get(key);
            if !matches!(key, "release" | "commit") && recorded != Some(version) {
                return Err(Refusal::Round(format!(
                    "the round needs {key} version {}, and this build has {}",
                    recorded.and_then(Variant::as_str).unwrap_or("none"),
                    version.as_str().unwrap_or_default()
                )));
            }
        }
        if record.course_id != course.data().id {
            return Err(Refusal::Round(format!(
                "the round is on course {}, and this course is {}",
                record.course_id,
                course.data().id
            )));
        }
        if record.course_revision != course.revision() {
            return Err(Refusal::CourseRevision {
                recorded: record.course_revision.clone(),
                supplied: course.revision().into(),
            });
        }
        if record.request != plan.request() {
            return Err(Refusal::Round(format!(
                "the round record plays round {}, and the plan is round {}",
                record.request.fingerprint,
                plan.fingerprint()
            )));
        }
        let generator = &plan.identity().generator_version;
        if &record.generator != generator {
            return Err(Refusal::Round(format!(
                "the round needs conditions generator version {}, and the plan was made by \
                 {generator}",
                record.generator
            )));
        }
        if let Some(early) = record
            .holes
            .iter()
            .rev()
            .skip(1)
            .find(|hole| !hole.finished())
        {
            return Err(Refusal::Round(format!(
                "hole {}: the record has it in play before a later hole",
                early.number
            )));
        }
        let numbers: Vec<_> = course.data().holes.iter().map(|hole| hole.number).collect();
        if record.order != numbers {
            return Err(Refusal::Round(format!(
                "the round plays holes {:?}, and the course has {numbers:?}",
                record.order
            )));
        }
        let mut clock_s = plan.round().calendar.tee_time_s;
        let mut walk = None;
        let mut hole = None;
        for (k, entry) in record.holes.iter().enumerate() {
            let in_play = replay_hole(&course, &plan, &analysis, &record, k, entry, clock_s)
                .map_err(|why| Refusal::Round(format!("hole {}: {why}", entry.number)))?;
            if k > 0 {
                walk = Some(walk_to(&course, &plan, &record.tees, k));
            }
            if entry.finished() {
                clock_s = in_play.clock_s() + walk_to(&course, &plan, &record.tees, k + 1).time_s;
            }
            hole = Some(in_play);
        }
        let hole =
            hole.ok_or_else(|| Refusal::Round("the round record has no hole begun".into()))?;
        let mut round = Self {
            course,
            plan,
            analysis,
            record,
            hole,
            stage: Stage::Playing,
            walk,
        };
        round.close_if_ended();
        round.stage = round.stage_after_resume();
        Ok(round)
    }

    pub fn plan(&self) -> &RoundPlan {
        &self.plan
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// The hole in play, or the hole walked to.
    pub fn hole(&self) -> &Hole {
        &self.hole
    }

    /// The walk to the hole in play, or None on the first hole.
    pub fn walk(&self) -> Option<Walk> {
        self.walk
    }

    /// The record so far. It is the save file.
    pub fn record(&self) -> Result<RoundRecord, Refusal> {
        let mut record = self.record.clone();
        if let Some(last) = record.holes.last_mut() {
            last.record = self.hole.record().to_bytes()?;
        }
        Ok(record)
    }

    /// Plays an action on the hole in play. A holed ball ends the hole, and in `Cap` mode with
    /// automatic pick-up so does a ball at rest past the hole's most strokes.
    pub fn act(&mut self, action: Action) -> Result<Step, ActionRefusal> {
        if self.stage != Stage::Playing {
            return Err(ActionRefusal::Invalid(Refusal::Round(
                "the round has no hole in play".into(),
            )));
        }
        let _span = log::round(Seed(self.record.request.seed)).entered();
        let step = self.hole.act(action)?;
        self.close_if_ended();
        Ok(step)
    }

    /// Plays a stroke recorded elsewhere on the hole in play, as `Hole::act_recorded` does, and
    /// ends the hole as `act` would. A check plays another implementation's rounds this way.
    #[doc(hidden)]
    pub fn act_recorded(&mut self, facts: StrokeFacts, rest: Vec3) -> Result<Step, Refusal> {
        if self.stage != Stage::Playing {
            return Err(Refusal::Round("the round has no hole in play".into()));
        }
        let _span = log::round(Seed(self.record.request.seed)).entered();
        let step = self.hole.act_recorded(facts, rest)?;
        self.close_if_ended();
        Ok(step)
    }

    /// Picks up on the hole in play, which scores the cap. Only in `Cap` mode, at address or at a
    /// ruling. Returns whether the hole ended.
    pub fn pick_up(&mut self) -> bool {
        let rules = self.hole.rules();
        if self.stage != Stage::Playing
            || self.record.pick_up.mode == PickUpMode::Off
            || rules.holed()
            || rules.picked_up()
        {
            return false;
        }
        self.end_hole(Ending::PickedUp);
        true
    }

    /// Leaves an ended hole: begins the next one, in the record too, and starts the walk to its
    /// tee, or ends the round after the last hole.
    pub fn leave_hole(&mut self) -> Result<Stage, Refusal> {
        if self.stage != Stage::Ended {
            return Ok(self.stage);
        }
        let index = self.record.holes.len();
        let Some(next) = self.course.data().holes.get(index) else {
            self.stage = Stage::Done;
            return Ok(self.stage);
        };
        let walk = walk_to(&self.course, &self.plan, &self.record.tees, index);
        let clock_s = self.hole.clock_s() + walk.time_s;
        self.record = self.record()?;
        self.hole = begin_hole(
            &self.course,
            &self.plan,
            &self.analysis,
            &self.record,
            next,
            clock_s,
        )?;
        self.walk = Some(walk);
        self.add_entry();
        self.stage = Stage::Walking;
        Ok(self.stage)
    }

    /// The golfer reaches the tee, and the hole's play begins there.
    pub fn arrive(&mut self) {
        if self.stage == Stage::Walking {
            self.stage = Stage::Playing;
        }
    }

    /// The most strokes the hole in play scores.
    pub fn cap(&self) -> i64 {
        self.record.holes.last().map_or(0, |hole| hole.par) + self.record.pick_up.over_par
    }

    fn add_entry(&mut self) {
        let number = self.hole.record().setup.hole;
        let par = self.course.hole(number).map_or(0, |hole| hole.par);
        self.record.holes.push(RoundHole {
            number,
            record: Vec::new(),
            ending: Ending::Playing,
            strokes: 0,
            putts: 0,
            penalties: 0,
            par,
        });
    }

    /// True with the ball at rest at address: the hole not holed and no ruling pending.
    fn at_address(&self) -> bool {
        let rules = self.hole.rules();
        !rules.holed() && !rules.picked_up() && !rules.pending()
    }

    fn should_pick_up(&self) -> bool {
        let rule = self.record.pick_up;
        rule.mode == PickUpMode::Cap
            && rule.automatic
            && self.at_address()
            && self.hole.rules().strokes() as i64 + 1 > self.cap()
    }

    /// Ends the hole in play when it has ended without the round hearing it.
    fn close_if_ended(&mut self) {
        if self.record.holes.last().is_some_and(RoundHole::finished) {
            return;
        }
        if self.hole.rules().holed() {
            self.end_hole(Ending::Holed);
        } else if self.should_pick_up() {
            self.end_hole(Ending::PickedUp);
        }
    }

    fn end_hole(&mut self, ending: Ending) {
        let (strokes, putts, penalties) = score(
            &self.course,
            &self.hole,
            self.record.pick_up,
            self.cap(),
            ending,
        );
        if let Some(entry) = self.record.holes.last_mut() {
            entry.ending = ending;
            entry.strokes = strokes;
            entry.putts = putts;
            entry.penalties = penalties;
        }
        self.stage = Stage::Ended;
    }

    /// Where a resumed round stands: on the final card, on the last hole's result, on the walk
    /// to a hole with no stroke yet, or on the hole in play.
    fn stage_after_resume(&self) -> Stage {
        if self.record.finished() {
            return Stage::Done;
        }
        if self.record.holes.last().is_some_and(RoundHole::finished) {
            return Stage::Ended;
        }
        if self.record.holes.len() > 1 && self.hole.record().entries.is_empty() {
            return Stage::Walking;
        }
        Stage::Playing
    }
}

/// The hole's strokes with penalties, its putts, and its penalty strokes, as it ended. A
/// picked-up hole scores the cap, and in `Cap` mode the cap also limits a holed ball's score.
fn score(
    course: &Course,
    hole: &Hole,
    rule: PickUpRule,
    cap: i64,
    ending: Ending,
) -> (i64, i64, i64) {
    let rules = hole.rules();
    let putts = rules
        .rulings
        .iter()
        .filter(|ruling| {
            ruling.attempt.is_some()
                && course
                    .material_at(ruling.from)
                    .is_some_and(|material| material.kind == Surface::Green)
        })
        .count() as i64;
    let mut strokes = rules.strokes() as i64;
    if rule.mode == PickUpMode::Cap {
        strokes = if ending == Ending::PickedUp {
            cap
        } else {
            strokes.min(cap)
        };
    }
    (strokes, putts, rules.penalties() as i64)
}

/// What the course and plan lack for a round from the `tees` tees, hole by hole: a hole, or a
/// hole's tee, cup, tee marker or pin. Empty when the round can be played.
pub fn problems(course: &Course, plan: &RoundPlan, tees: &str) -> Vec<String> {
    let holes = &course.data().holes;
    if holes.is_empty() {
        return vec![format!("{} has no hole to play", course.data().name)];
    }
    let mut out = Vec::new();
    for hole in holes {
        let tee_id = tee_on(hole, tees);
        let setup = HoleSetup::in_round(course, plan, hole.number, &tee_id);
        if setup.tee(course).is_none() {
            out.push(format!("hole {} has no tee '{tee_id}'", hole.number));
        } else if setup.cup(course).is_none() {
            out.push(format!(
                "hole {} has no cup '{}/{}'",
                hole.number, setup.pin_zone, setup.cup_id
            ));
        } else if plan.tee_position(hole.number, &tee_id).is_none() {
            out.push(format!(
                "the round has no marker for hole {}'s tee '{tee_id}'",
                hole.number
            ));
        }
    }
    out
}

/// The round's tee set on `hole`, or its middle tee when the hole has no such tee.
pub fn tee_on(hole: &CourseHole, tees: &str) -> String {
    if hole.tees.iter().any(|tee| tee.id == tees) {
        tees.into()
    } else {
        "middle".into()
    }
}

/// Each hole rolls from its own seed, so two holes of a round never share a roll.
pub fn hole_seed(plan: &RoundPlan, number: i64) -> Seed {
    Seed(plan.request().seed).derive(&format!("round/hole/{number}"))
}

fn begin_hole(
    course: &Arc<Course>,
    plan: &Arc<RoundPlan>,
    analysis: &Arc<CourseAnalysis>,
    record: &RoundRecord,
    hole: &CourseHole,
    clock_s: Real,
) -> Result<Hole, Refusal> {
    let mut setup = HoleSetup::in_round(course, plan, hole.number, &tee_on(hole, &record.tees));
    setup.tee_time_s = clock_s;
    setup.seed = hole_seed(plan, hole.number);
    Hole::start_in(
        course.clone(),
        setup,
        Some(InRound::new(plan.clone(), analysis.clone())),
    )
}

/// The walk to the hole at `index`, from the last green: the course's traced path when it has
/// one, and otherwise the straight line, longer by WINDING. Either way it ends at the round's
/// marker on the tee the golfer plays. No walk leads to the first hole or past the last.
pub fn walk_to(course: &Course, plan: &RoundPlan, tees: &str, index: usize) -> Walk {
    let holes = &course.data().holes;
    let (Some(to), Some(from)) = (
        holes.get(index),
        index.checked_sub(1).and_then(|i| holes.get(i)),
    ) else {
        return Walk {
            length_m: 0.0,
            time_s: 0.0,
        };
    };
    let tee_id = tee_on(to, tees);
    let tee = plan
        .tee_position(to.number, &tee_id)
        .unwrap_or(from.green.center);
    let (mut path, winding) = if to.walk.is_empty() {
        (vec![from.green.center], WINDING)
    } else {
        (to.walk.clone(), 1.0)
    };
    path.push(tee);
    let (mut metres, mut climb) = (0.0, 0.0);
    for pair in path.windows(2) {
        let [a, b] = pair else { continue };
        metres += Vec2::new(b.x - a.x, b.z - a.z).length();
        climb += (b.y - a.y).max(0.0);
    }
    metres *= winding;
    Walk {
        length_m: metres,
        time_s: metres / WALK_MPS + climb * CLIMB_S_PER_M,
    }
}

/// Replays the record's hole `k`, which must begin at round clock `clock_s`. Returns why it
/// cannot.
fn replay_hole(
    course: &Arc<Course>,
    plan: &Arc<RoundPlan>,
    analysis: &Arc<CourseAnalysis>,
    record: &RoundRecord,
    k: usize,
    entry: &RoundHole,
    clock_s: Real,
) -> Result<Hole, String> {
    let Some(course_hole) = course.data().holes.get(k) else {
        return Err("the course has no hole there".into());
    };
    if entry.number != course_hole.number {
        return Err(format!(
            "the round plays hole {} next, and the record has hole {}",
            course_hole.number, entry.number
        ));
    }
    let hole = Hole::resume_in(
        course.clone(),
        &entry.record,
        Some(InRound::new(plan.clone(), analysis.clone())),
    )
    .map_err(|refusal| refusal.to_string())?;
    let setup = &hole.record().setup;
    if setup.hole != entry.number
        || setup.tee_id != tee_on(course_hole, &record.tees)
        || setup.seed != hole_seed(plan, entry.number)
    {
        return Err("its record is not a hole of this round".into());
    }
    if setup.tee_time_s != clock_s {
        return Err(format!(
            "it begins at the round clock {:.3} s, and the round reaches its tee at {clock_s:.3} s",
            setup.tee_time_s
        ));
    }
    if !entry.finished() {
        return Ok(hole);
    }
    if entry.ending == Ending::PickedUp && record.pick_up.mode == PickUpMode::Off {
        return Err("the record has it picked up with pick-up off".into());
    }
    let holed = hole.rules().holed();
    if holed != (entry.ending == Ending::Holed) {
        return Err(format!(
            "the record has it {}, and it replays {}",
            if holed { "picked up" } else { "holed" },
            if holed { "holed" } else { "not holed" }
        ));
    }
    let par = course_hole.par;
    let cap = par + record.pick_up.over_par;
    let (strokes, putts, penalties) = score(course, &hole, record.pick_up, cap, entry.ending);
    if (strokes, putts, penalties, par) != (entry.strokes, entry.putts, entry.penalties, entry.par)
    {
        return Err(format!(
            "the record scores it {} with {} putts and {} penalties at par {}, and it replays \
             {strokes}, {putts} and {penalties} at par {par}",
            entry.strokes, entry.putts, entry.penalties, entry.par
        ));
    }
    Ok(hole)
}
