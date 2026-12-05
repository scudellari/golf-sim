//! The console's round on the test course's first exported day: each hole opens on the day's
//! briefing, the pick-up key asks first and picks up at the second press, the walk card waits for
//! the continue key or the swing key, and the final card ends the round.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use golf_sim::{
    console::{
        EventKind,
        command::{Command, Input},
        round::RoundConsole,
        view::{HolePrompt, Phase},
    },
    records::{
        hole::HoleRecord,
        round::{Ending, PickUpRule},
    },
    setup::{Mode, Profile},
};
use golf_sim_base::{corpus, variant::Variant};
use golf_sim_conditions::day_file::{Exported, read_case};
use golf_sim_course::course::Course;

const INFO_MODE: i64 = 1;
const PACE: i64 = 2;
const STEP_USEC: i64 = 250_000;

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

fn round(pick_up: PickUpRule) -> RoundConsole {
    let course = Course::open(&testdata().join("courses/test-course")).unwrap();
    let fixture =
        corpus::read_with_local(&testdata().join("days/exported/fixture.bin"), None).unwrap();
    let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
        panic!("expected cases");
    };
    let (mut plan, mut analysis) = (None, None);
    for case in &cases.items {
        let id = case.as_dict().unwrap().get("id").unwrap().as_str().unwrap();
        match read_case(case, id).unwrap().value {
            Exported::Day(day) if plan.is_none() => plan = Some(*day),
            Exported::Analysis(value) => analysis = Some(*value),
            _ => {}
        }
    }
    RoundConsole::start(
        course,
        Arc::new(plan.unwrap()),
        Arc::new(analysis.unwrap()),
        "middle",
        pick_up,
        Profile::default(),
        HoleRecord::agent_driver("test"),
    )
    .unwrap()
}

struct Player {
    round: RoundConsole,
    now: i64,
}

impl Player {
    fn press(&mut self, input: Input) -> Vec<EventKind> {
        self.now += STEP_USEC;
        let events = self.round.handle(Command::new(self.now, input)).unwrap();
        events.into_iter().map(|event| event.kind).collect()
    }

    fn phase(&self) -> Phase {
        self.round.view(self.now).stroke.phase
    }
}

#[test]
fn each_hole_opens_on_its_briefing_and_play_begins_at_the_continue_key() {
    let mut player = Player {
        round: round(PickUpRule::default()),
        now: 1_000_000,
    };
    assert_eq!(player.phase(), Phase::Briefing);
    assert!(player.round.view(player.now).stroke.meter.is_none());
    assert!(player.round.advance(5_000_000).unwrap().is_empty());
    assert!(
        player.round.pending_previews().is_empty(),
        "the caddie is not asked during the briefing"
    );
    let changed = player.press(Input::PlaySetting {
        key: PACE,
        value: 1.0,
    });
    assert_eq!(changed, [EventKind::ProfileChanged]);
    assert_eq!(player.round.profile().settings.pace, 1.0);
    player.press(Input::PlaySetting {
        key: INFO_MODE,
        value: 2.0,
    });
    let begun = player.press(Input::Skip);
    assert_eq!(
        player.round.hole().record().setup.settings.info_mode,
        Mode::Tour,
        "the hole judges its swings at the level the briefing closed at"
    );
    assert_eq!(begun.first(), Some(&EventKind::PhaseChanged));
    assert_eq!(player.phase(), Phase::Address);
    assert!(
        player.press(Input::PickUp).is_empty(),
        "pick-up is off, so the key does nothing"
    );
}

#[test]
fn a_capped_round_picks_up_when_asked_twice_and_walks_to_each_tee() {
    let mut player = Player {
        round: round(PickUpRule::cap(1)),
        now: 1_000_000,
    };
    let holes = 3;
    for hole in 0..holes {
        if hole == 0 {
            player.press(Input::Skip);
        }
        assert_eq!(player.phase(), Phase::Address, "hole {hole}");
        let offer = |player: &Player| player.round.view(player.now).round.unwrap().pick_up_offer;
        let par = player.round.view(player.now).hole.par;
        assert_eq!(offer(&player), None, "hole {hole}: no offer before the key");
        assert_eq!(player.press(Input::PickUp), [EventKind::Message]);
        assert_eq!(offer(&player), Some(par + 1), "hole {hole}: the cap");
        player.press(Input::AimTurn(0.01));
        assert_eq!(
            offer(&player),
            None,
            "hole {hole}: another key turns it down"
        );
        assert_eq!(player.press(Input::PickUp), [EventKind::Message]);
        let picked = player.press(Input::PickUp);
        assert_eq!(
            picked,
            [EventKind::RecordChanged, EventKind::PhaseChanged],
            "hole {hole}"
        );
        let view = player.round.view(player.now);
        assert_eq!(view.stroke.phase, Phase::HoleDone);
        assert_eq!(view.hole.prompt, HolePrompt::HoleDone);
        let left = player.press(Input::Skip);
        if hole + 1 == holes {
            assert_eq!(left, [EventKind::PhaseChanged]);
            break;
        }
        assert_eq!(left, [EventKind::PhaseChanged, EventKind::RecordChanged]);
        let walk = player.round.view(player.now);
        assert_eq!(walk.stroke.phase, Phase::Walk);
        assert!(
            walk.round
                .unwrap()
                .walk
                .is_some_and(|walk| walk.time_s > 0.0)
        );
        assert!(
            player.press(Input::PickUp).is_empty(),
            "the walk takes no pick-up"
        );
        let arrived = if hole == 0 {
            player.press(Input::SwingPress)
        } else {
            player.press(Input::Skip)
        };
        assert_eq!(arrived.first(), Some(&EventKind::HoleStarted));
        assert!(arrived.contains(&EventKind::PhaseChanged));
    }
    let card = player.round.view(player.now);
    assert_eq!(card.stroke.phase, Phase::RoundDone);
    let round = card.round.unwrap();
    assert!(round.done);
    let record = player.round.record().unwrap();
    assert!(record.finished());
    for (column, hole) in round.columns.iter().zip(&record.holes) {
        assert_eq!(hole.ending, Ending::PickedUp);
        assert!(column.picked_up && column.ended && !column.current);
        assert_eq!(
            column.strokes,
            column.par + 1,
            "a picked-up hole scores the cap"
        );
    }
    let total = round.columns.last().unwrap();
    assert!(total.hole.is_none());
    assert_eq!(total.to_par, Some(holes));
    assert_eq!(player.press(Input::Skip), [EventKind::Left]);
}

#[test]
fn an_exact_stroke_plays_after_the_briefing_closes() {
    use golf_sim::hole::prompt::ActionRefusal;
    use golf_sim_base::{ClubId, Vec3};

    let mut player = Player {
        round: round(PickUpRule::default()),
        now: 1_000_000,
    };
    let aim = Vec3::new(0.0, 0.0, -1.0);
    player.round.advance(player.now).unwrap();
    assert_eq!(
        player
            .round
            .stroke_exact(player.now, ClubId::Iron7, aim, 0.8, 0.0),
        Err(ActionRefusal::NotAtAddress),
        "nothing is played during the briefing"
    );
    player.press(Input::Skip);
    player.now += STEP_USEC;
    player.round.advance(player.now).unwrap();
    let played = player
        .round
        .stroke_exact(player.now, ClubId::Iron7, aim, 0.8, 0.0)
        .unwrap();
    assert_eq!(
        played.iter().map(|event| event.kind).collect::<Vec<_>>(),
        [
            EventKind::Impact,
            EventKind::PhaseChanged,
            EventKind::RecordChanged
        ],
        "the round keeps the stroke in its record"
    );
    assert_eq!(player.phase(), Phase::Watch);
    assert_eq!(player.round.hole().record().entries.len(), 1);
}

#[test]
fn an_exact_stroke_turns_down_a_pick_up_offer() {
    use golf_sim_base::{ClubId, Vec3};

    let mut player = Player {
        round: round(PickUpRule::cap(1)),
        now: 1_000_000,
    };
    player.press(Input::Skip);
    assert_eq!(player.press(Input::PickUp), [EventKind::Message]);
    let offer = |player: &Player| player.round.view(player.now).round.unwrap().pick_up_offer;
    assert!(offer(&player).is_some(), "the key offers the pick-up");
    player.now += STEP_USEC;
    player.round.advance(player.now).unwrap();
    player
        .round
        .stroke_exact(
            player.now,
            ClubId::Iron7,
            Vec3::new(0.0, 0.0, -1.0),
            0.8,
            0.0,
        )
        .unwrap();
    assert_eq!(offer(&player), None, "the stroke turns it down");
}
