use std::path::Path;

use golf_sim::{
    action::{Action, StrokeChoice, Swing},
    console::{
        Console, EventKind, PreviewJob,
        command::{Command, Input},
        view::Phase,
    },
    hole::Hole,
    records::hole::{Entry, HoleRecord},
    setup::{HoleSetup, Mode, Profile},
};
use golf_sim_base::{ClubId, PromptKind, Seed, Vec3, variant::Variant};
use golf_sim_course::course::Course;
use golf_sim_stroke::{
    address::{Address, Setting},
    caddie::ShotKind,
    plan, stroke,
};

fn console(mode: Mode) -> Console {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let mut setup = HoleSetup::standard(&course, 1, Seed(1));
    setup.settings.info_mode = mode;
    let profile = Profile {
        settings: setup.settings,
        ..Profile::default()
    };
    Console::new(Hole::start(course, setup).unwrap(), profile)
}

fn press(console: &mut Console, time_usec: i64) -> Vec<EventKind> {
    console
        .handle(Command::new(time_usec, Input::SwingPress))
        .unwrap()
        .into_iter()
        .map(|event| event.kind)
        .collect()
}

#[test]
fn a_pressed_stroke_replays_from_its_presses_and_its_address_start() {
    let mut console = console(Mode::Tour);
    console
        .handle(Command::new(
            1_000_000,
            Input::Adjust {
                setting: Setting::SwingLength,
                steps: -2,
                big: false,
            },
        ))
        .unwrap();
    assert_eq!(press(&mut console, 1_400_000), [EventKind::PhaseChanged]);
    assert_eq!(console.view(1_400_000).stroke.phase, Phase::Swing);
    press(&mut console, 2_300_000);
    let ring = console.view(2_300_000).stroke.meter.unwrap().ring_s;
    let impact = 2_300_000 + (ring * 1e6).round() as i64;
    assert_eq!(
        press(&mut console, impact),
        [EventKind::Impact, EventKind::PhaseChanged]
    );
    assert_eq!(console.view(impact).stroke.phase, Phase::Watch);

    let record = console.hole().record();
    let Some(Entry::Stroke(stroke)) = record.entries.last() else {
        panic!("expected a stroke entry");
    };
    assert_eq!(stroke.address_usec, Some(1_000_000));
    assert_eq!(
        stroke.facts.gust_time_s,
        (stroke.facts.played.impact_usec() - 1_000_000) as f64 / 1e6
    );
    assert_eq!(
        stroke.swing.get("presses"),
        Some(&Variant::Array(golf_sim_base::variant::Array::new(vec![
            1_400_000_i64.into(),
            2_300_000_i64.into(),
            impact.into(),
        ])))
    );
    let bytes = record.to_bytes().unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let resumed = Hole::resume(course, &bytes).unwrap();
    assert_eq!(resumed.record(), record);
    assert!(HoleRecord::from_bytes(&bytes).is_ok());
}

#[test]
fn the_preview_falls_due_once_a_change_has_rested() {
    let mut console = console(Mode::Tour);
    console.defer_previews(true);
    console.advance(1_000_000).unwrap();
    assert_eq!(console.pending_previews(), [PreviewJob::Preview]);
    console.finish_preview(PreviewJob::Preview);
    console
        .handle(Command::new(2_000_000, Input::AimTurn(0.01)))
        .unwrap();
    console.advance(2_149_999).unwrap();
    assert!(console.pending_previews().is_empty());
    console.advance(2_150_000).unwrap();
    assert_eq!(console.pending_previews(), [PreviewJob::Preview]);
}

#[test]
fn the_caddie_plan_is_taken_up_when_it_comes_back() {
    let mut console = console(Mode::Easy);
    console.defer_previews(true);
    let before = console.view(0);
    assert!(before.planning);
    console.advance(200_000).unwrap();
    assert_eq!(
        console.pending_previews(),
        [PreviewJob::Plan, PreviewJob::Preview]
    );
    console.finish_preview(PreviewJob::Plan);
    assert!(
        console.pending_previews().is_empty(),
        "the plan's setup replaces the preview on its way"
    );
    let after = console.view(0);
    assert!(!after.planning);
    let plan = console.hole().plan().unwrap();
    assert_eq!(after.stroke.address.club, plan.club);
    assert_eq!(after.stroke.address.address, plan.address);

    let mut console = self::console(Mode::Easy);
    console.defer_previews(true);
    console
        .handle(Command::new(
            10,
            Input::Adjust {
                setting: Setting::Stance,
                steps: 1,
                big: false,
            },
        ))
        .unwrap();
    assert!(!console.view(10).planning, "the player's choice wins");
    assert!(
        console.hole().plan().is_none(),
        "the hole keeps no plan the player never took up"
    );

    let mut console = self::console(Mode::Easy);
    console.defer_previews(true);
    console.finish_preview(PreviewJob::Plan);
    let arrival = console.hole().plan().cloned();
    let ball = console.view(0).stroke.ball_position;
    console
        .handle(Command::new(
            20,
            Input::AimAt(golf_sim_base::Vec2::new(ball.x + 30.0, ball.z + 5.0)),
        ))
        .unwrap();
    assert!(console.view(20).planning);
    console
        .handle(Command::new(30, Input::AimTurn(0.01)))
        .unwrap();
    assert_eq!(
        console.hole().plan().cloned(),
        arrival,
        "a plan the player cancelled is never taken up"
    );
}

#[test]
fn a_new_level_drops_the_last_caddies_plan_and_asks_its_own() {
    let mut console = console(Mode::Easy);
    console.defer_previews(true);
    let held = console.view(0).stroke.address;
    let to_tour = Input::PlaySetting { key: 1, value: 2.0 };
    let events: Vec<_> = console
        .handle(Command::new(10, to_tour))
        .unwrap()
        .into_iter()
        .map(|event| event.kind)
        .collect();
    assert_eq!(events, [EventKind::ProfileChanged]);
    assert_eq!(console.profile().settings.info_mode, Mode::Tour);
    assert!(!console.view(10).planning, "Tour has no caddie to ask");
    assert!(console.hole().plan().is_none());
    console.advance(500_000).unwrap();
    for job in console.pending_previews() {
        console.finish_preview(job);
    }
    let after = console.view(500_000).stroke.address;
    assert_eq!(after.club, held.club);
    assert_eq!(after.address, held.address);

    let caddie = Input::PlaySetting { key: 1, value: 1.0 };
    console.handle(Command::new(600_000, caddie)).unwrap();
    assert!(
        console.view(600_000).planning,
        "a level with a caddie asks him"
    );
}

#[test]
fn the_caddie_plans_the_first_address_from_the_players_stock() {
    let built_in = console(Mode::Caddie).hole().plan().cloned().unwrap();
    let club = built_in.club;
    let tuned =
        Address::stock(club)
            .adjust(club, Setting::Face, 2)
            .adjust(club, Setting::BallPosition, -2);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let mut setup = HoleSetup::standard(&course, 1, Seed(1));
    setup.settings.info_mode = Mode::Caddie;
    let profile = Profile {
        settings: setup.settings,
        stock: [(club, tuned.clone())].into(),
        ..Profile::default()
    };
    let console = Console::new(Hole::start(course, setup).unwrap(), profile);
    let plan = console.hole().plan().unwrap();
    assert_ne!(*plan, built_in);
    assert_eq!(plan.club, club);
    for setting in [Setting::Face, Setting::BallPosition] {
        assert_eq!(
            plan.address.value(setting),
            tuned.value(setting),
            "the plan plays the player's Stock"
        );
    }
}

/// The plan for a point the player picked after turning the face, retuning the Stock to it while
/// the plan is on its way when `retune`.
fn picked_plan(mode: Mode, retune: bool) -> plan::ShotPlan {
    let mut console = console(mode);
    console.advance(1).unwrap();
    console.defer_previews(true);
    let cup = console.hole().plan().unwrap().target;
    let face = Input::Adjust {
        setting: Setting::Face,
        steps: 2,
        big: false,
    };
    console.handle(Command::new(10, face)).unwrap();
    console
        .handle(Command::new(
            20,
            Input::AimAt(golf_sim_base::Vec2::new(cup.x, cup.z)),
        ))
        .unwrap();
    if retune {
        console
            .handle(Command::new(30, Input::PresetUpdate))
            .unwrap();
        assert!(console.view(30).planning, "a retune does not drop the plan");
    }
    for job in console.pending_previews() {
        console.finish_preview(job);
    }
    console.hole().plan().cloned().unwrap()
}

#[test]
fn the_caddie_plans_from_the_profile_as_it_was_when_asked() {
    for mode in [Mode::Easy, Mode::Caddie] {
        assert_eq!(
            picked_plan(mode, true),
            picked_plan(mode, false),
            "{mode:?}"
        );
    }
}

/// A console at Easy on the test course's first hole, with the caddie's plan taken up, on the
/// first seed whose plan turns the aim off its line for the crosswind.
fn turned_by_its_plan() -> Console {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    (1..40)
        .map(|seed| {
            let mut setup = HoleSetup::standard(&course, 1, Seed(seed));
            setup.settings.info_mode = Mode::Easy;
            let profile = Profile {
                settings: setup.settings,
                ..Profile::default()
            };
            let mut console = Console::new(Hole::start(course.clone(), setup).unwrap(), profile);
            console.advance(1).unwrap();
            console
        })
        .find(|console| console.view(1).stroke.address.aim_offset_rad != 0.0)
        .expect("a seed whose plan aims off")
}

#[test]
fn a_new_level_puts_back_the_aim_the_last_plan_turned() {
    let mut console = turned_by_its_plan();
    console.defer_previews(true);
    let caddie = Input::PlaySetting { key: 1, value: 1.0 };
    console.handle(Command::new(10, caddie)).unwrap();
    assert!(console.view(10).planning);
    assert_eq!(
        console.view(10).stroke.address.aim_offset_rad,
        0.0,
        "the new caddie is asked from the aim the player chose"
    );

    let mut console = turned_by_its_plan();
    let turned = console.view(1).stroke.address.aim_offset_rad;
    let tour = Input::PlaySetting { key: 1, value: 2.0 };
    console.handle(Command::new(10, tour)).unwrap();
    assert_eq!(
        console.view(10).stroke.address.aim_offset_rad,
        turned,
        "Tour asks no caddie, and the aim stays where the plan left it"
    );
}

/// Plays a Tour console's first stroke on the meter's mark and returns the impact's stamp.
fn swing_on_the_mark(console: &mut Console) -> i64 {
    press(console, 1_400_000);
    press(console, 2_300_000);
    let ring = console.view(2_300_000).stroke.meter.unwrap().ring_s;
    let impact = 2_300_000 + (ring * 1e6).round() as i64;
    press(console, impact);
    impact
}

#[test]
fn the_view_says_how_high_the_ball_sits_at_address_and_at_rest() {
    let mut console = console(Mode::Tour);
    let tee = console.view(1_000_000).stroke;
    let setup = &tee.address;
    assert!(setup.teed && setup.address.tee_height_m > 0.0);
    assert_eq!(
        setup.ball_sits_m, setup.address.tee_height_m,
        "a teed ball sits at the tee height"
    );
    let impact = swing_on_the_mark(&mut console);
    let watch = console.view(impact + 100_000).stroke.playback.unwrap();
    let strike = console.last_result().unwrap().playback.events[0].position;
    let radius = golf_sim_physics::tunables::BALL.radius_m;
    let centre = tee.ball_position + Vec3::new(0.0, radius + setup.ball_sits_m, 0.0);
    assert!(
        (strike - centre).length() < 1e-9,
        "the strike starts the ball where the view puts it on its tee: {strike:?}, {centre:?}"
    );
    console.advance(impact + 60_000_000).unwrap();
    let next = console.view(impact + 60_000_000).stroke;
    assert_eq!(next.phase, Phase::Address);
    assert!(!next.address.teed);
    assert_eq!(
        watch.rest_sits_m,
        Some(next.address.ball_sits_m),
        "the playback tells the height of the lie the ball rests in, which the next address has"
    );
    let t0 = impact + 61_000_000;
    press(&mut console, t0);
    let meter = console.view(t0).stroke.meter.unwrap();
    let top = t0 + (meter.target_power / meter.meter_rate_per_s * 1e6).round() as i64;
    press(&mut console, top);
    let ring = console.view(top).stroke.meter.unwrap().ring_s;
    press(&mut console, top + (ring * 1e6).round() as i64);
    let second = console.last_result().unwrap();
    let sitting = next.ball_position + Vec3::new(0.0, radius + next.address.ball_sits_m, 0.0);
    assert_ne!(next.address.club, golf_sim_base::ClubId::Putter);
    assert!(
        (second.playback.events[0].position - sitting).length() < 1e-9,
        "a lofted stroke from {} mm up strikes the ball where the view sits it: {:?}, {sitting:?}",
        1000.0 * next.address.ball_sits_m,
        second.playback.events[0].position
    );
}

/// Swings at `t0` to the meter's target power and on its mark. Returns the impact's stamp.
fn stroke_on_the_mark(console: &mut Console, t0: i64) -> i64 {
    press(console, t0);
    let meter = console.view(t0).stroke.meter.unwrap();
    let top = t0 + (meter.target_power / meter.meter_rate_per_s * 1e6).round() as i64;
    press(console, top);
    let impact = top + (console.view(top).stroke.meter.unwrap().ring_s * 1e6).round() as i64;
    press(console, impact);
    impact
}

#[test]
fn a_putt_strikes_the_ball_where_the_view_sits_it_on_the_green() {
    let mut console = console(Mode::Caddie);
    let mut t = 1_000_000;
    let mut rest_sits_m = None;
    while console.view(t).stroke.address.club != ClubId::Putter {
        assert!(
            t < 400_000_000,
            "the caddie hands over the putter on the green"
        );
        let impact = stroke_on_the_mark(&mut console, t);
        rest_sits_m = console
            .view(impact + 100_000)
            .stroke
            .playback
            .unwrap()
            .rest_sits_m;
        t = impact + 60_000_000;
        console.advance(t).unwrap();
        assert_eq!(console.view(t).stroke.phase, Phase::Address);
    }
    let green = console.view(t).stroke;
    assert_eq!(
        (rest_sits_m, green.address.ball_sits_m),
        (Some(0.0), 0.0),
        "a ball on the green sits on the ground at rest and at address"
    );
    stroke_on_the_mark(&mut console, t);
    let putt = &console.last_result().unwrap().playback;
    let radius = golf_sim_physics::tunables::BALL.radius_m;
    let sitting = green.ball_position + Vec3::new(0.0, radius + green.address.ball_sits_m, 0.0);
    // On a slope the roll holds the centre one radius off the ground along its normal, a micron
    // higher than one radius straight up.
    assert!(
        (putt.events[0].position - sitting).length() < 1e-5
            && (putt.positions[0] - sitting).length() < 1e-5,
        "the putt's strike and first sample start where the view sits the ball: {:?}, {:?}, {sitting:?}",
        putt.events[0].position,
        putt.positions[0]
    );
}

#[test]
fn a_level_changed_in_the_watch_plans_the_next_address() {
    let mut console = console(Mode::Tour);
    let impact = swing_on_the_mark(&mut console);
    assert_eq!(console.view(impact).stroke.phase, Phase::Watch);
    let caddie = Input::PlaySetting { key: 1, value: 1.0 };
    console.handle(Command::new(impact + 1, caddie)).unwrap();
    console.advance(impact + 60_000_000).unwrap();
    assert_eq!(
        console.view(impact + 60_000_000).stroke.phase,
        Phase::Address
    );
    assert!(
        console.hole().plan().is_some(),
        "the caddie of the new level plans the next address"
    );

    let mut console = self::console(Mode::Caddie);
    let impact = swing_on_the_mark(&mut console);
    let tour = Input::PlaySetting { key: 1, value: 2.0 };
    console.handle(Command::new(impact + 1, tour)).unwrap();
    console.advance(impact + 60_000_000).unwrap();
    assert_eq!(
        console.view(impact + 60_000_000).stroke.phase,
        Phase::Address
    );
    assert!(console.hole().plan().is_none(), "Tour plans nothing");
}

#[test]
fn a_setting_changes_while_a_ruling_is_shown() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let mut setup = HoleSetup::standard(&course, 1, Seed(1));
    setup.settings.info_mode = Mode::Tour;
    let mut hole = Hole::start(course, setup).unwrap();
    let ball = hole.ball_lie().unwrap();
    let aim = hole
        .advice()
        .unwrap()
        .first_aim
        .rotated(Vec3::new(0.0, 1.0, 0.0), 0.8);
    let mut choice =
        StrokeChoice::stock(ClubId::Driver, ball.spot + aim * 100.0).with_swing(Swing::Exact {
            power: 0.95,
            timing_fault: 0.0,
            strike_m: None,
        });
    choice.address = choice.address.with_value(Setting::SwingLength, 0.95);
    hole.act(Action::Stroke(choice)).unwrap();
    assert_eq!(hole.prompt().kind, PromptKind::MaybeLost);
    let profile = Profile {
        settings: hole.record().setup.settings,
        ..Profile::default()
    };
    let mut console = Console::new(hole, profile);
    assert_eq!(console.view(0).stroke.phase, Phase::Decide);
    let events = console
        .handle(Command::new(10, Input::PlaySetting { key: 2, value: 1.0 }))
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::ProfileChanged);
    assert_eq!(console.profile().settings.pace, 1.0);
    assert_eq!(console.view(10).stroke.phase, Phase::Decide);
}

#[test]
fn a_command_reads_from_the_references_fields() {
    let fields = golf_sim_base::variant::Dict::new(vec![
        ("kind".into(), 3_i64.into()),
        ("time_usec".into(), 250_000_i64.into()),
        ("index".into(), 5_i64.into()),
        ("steps".into(), (-1_i64).into()),
        ("big".into(), Variant::Bool(true)),
        ("amount".into(), 0.0.into()),
    ]);
    assert_eq!(
        Command::from_dict(&fields).unwrap(),
        Command::new(
            250_000,
            Input::Adjust {
                setting: Setting::SwingLength,
                steps: -1,
                big: true,
            }
        )
    );
}

#[test]
fn a_ball_played_again_restores_the_club_setup_and_aim() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let mut setup = HoleSetup::standard(&course, 1, Seed(1));
    setup.settings.info_mode = Mode::Tour;
    let mut hole = Hole::start(course, setup).unwrap();
    let ball = hole.ball_lie().unwrap();
    let aim = hole
        .advice()
        .unwrap()
        .first_aim
        .rotated(Vec3::new(0.0, 1.0, 0.0), 0.8);
    let mut choice =
        StrokeChoice::stock(ClubId::Driver, ball.spot + aim * 100.0).with_swing(Swing::Exact {
            power: 0.95,
            timing_fault: 0.0,
            strike_m: None,
        });
    choice.address = choice.address.with_value(Setting::SwingLength, 0.95);
    hole.act(Action::Stroke(choice)).unwrap();
    assert_eq!(hole.prompt().kind, PromptKind::MaybeLost);
    hole.act(Action::GoForward).unwrap();
    assert!(hole.prompt().from_last_spot());

    let profile = Profile {
        settings: hole.record().setup.settings,
        ..Profile::default()
    };
    let console = Console::new(hole, profile);
    let view = console.view(0);
    let Some(Entry::Stroke(played)) = console.hole().record().entries.first() else {
        panic!("expected the stroke first");
    };
    assert_eq!(view.stroke.address.club, ClubId::Driver);
    assert_eq!(view.stroke.address.address, played.facts.address);
    assert!(view.stroke.aim.distance_to(played.facts.aim) < 1e-9);
    assert!(!view.planning);
}

#[test]
fn a_wedge_slot_resets_to_its_shot_setup() {
    let mut console = console(Mode::Tour);
    console.handle(Command::new(0, Input::Club(11))).unwrap();
    console
        .handle(Command::new(10, Input::PresetSelect(2)))
        .unwrap();
    let chip = console.view(10).stroke.address;
    assert_eq!(chip.slot, 2);
    assert_eq!(
        chip.address,
        plan::shot_setup(
            ShotKind::Chip,
            ClubId::SandWedge,
            stroke::stock(ClubId::SandWedge)
        )
    );
    console
        .handle(Command::new(
            20,
            Input::Adjust {
                setting: Setting::Face,
                steps: 3,
                big: false,
            },
        ))
        .unwrap();
    console
        .handle(Command::new(30, Input::ResetAddress))
        .unwrap();
    assert_eq!(console.view(30).stroke.address.address, chip.address);
    console.defer_previews(true);
    console.advance(500_000).unwrap();
    console.finish_preview(PreviewJob::Preview);
    console
        .handle(Command::new(600_000, Input::PresetSelect(4)))
        .unwrap();
    console.advance(749_999).unwrap();
    assert!(console.pending_previews().is_empty());
    console.advance(750_000).unwrap();
    assert_eq!(
        console.pending_previews(),
        [PreviewJob::Preview],
        "a slot the group lacks still waits for the preview"
    );
    assert_eq!(
        console.view(750_000).stroke.address.slot,
        2,
        "the sand wedge has three shot slots"
    );
}

#[test]
fn an_unplayable_ball_is_dropped_through_the_relief_menu() {
    let mut console = console(Mode::Tour);
    press(&mut console, 1_000_000);
    press(&mut console, 1_900_000);
    let ring = console.view(1_900_000).stroke.meter.unwrap().ring_s;
    let impact = 1_900_000 + (ring * 1e6).round() as i64;
    press(&mut console, impact);
    let watching = console.view(impact);
    assert_eq!(watching.hole.strokes, 0, "the score trails the playback");
    let mut now = impact + 20_000;
    console.handle(Command::new(now, Input::Skip)).unwrap();
    assert_eq!(console.view(now).hole.strokes, 1);

    let kinds = |events: Vec<golf_sim::console::Event>| -> Vec<(EventKind, Phase)> {
        events
            .into_iter()
            .map(|event| (event.kind, event.phase))
            .collect()
    };
    let opened = console.handle(Command::new(now, Input::Relief)).unwrap();
    assert_eq!(kinds(opened), [(EventKind::PhaseChanged, Phase::Decide)]);
    let menu = console.view(now);
    assert!(menu.hole.relief_menu);
    assert_eq!(menu.hole.selected_option, 0);
    let closed = console.handle(Command::new(now, Input::Relief)).unwrap();
    assert_eq!(kinds(closed), [(EventKind::PhaseChanged, Phase::Address)]);
    assert_eq!(console.view(now).stroke.phase, Phase::Address);

    // The last unplayable option is a lateral drop, one stroke's penalty.
    let lay = console.view(now).stroke.ball_position;
    console.handle(Command::new(now, Input::Relief)).unwrap();
    console
        .handle(Command::new(
            now,
            Input::AimStep {
                steps: -1,
                big: false,
            },
        ))
        .unwrap();
    assert!(
        console.view(now).hole.selected_option > 0,
        "the cursor wraps to the last option"
    );
    now += 20_000;
    let chosen = kinds(console.handle(Command::new(now, Input::Skip)).unwrap());
    assert_eq!(
        chosen,
        [
            (EventKind::Ruling, Phase::Address),
            (EventKind::PhaseChanged, Phase::Decide),
            (EventKind::RecordChanged, Phase::Address),
        ]
    );
    let dropping = console.view(now);
    let relief = dropping.hole.relief.expect("a drop offers its spots");
    assert!(!relief.spots.is_empty());
    assert!(!dropping.hole.relief_menu);
    assert_eq!(dropping.stroke.ball_position, relief.original);
    assert!(
        (relief.original - lay).length() < 0.05,
        "the drop is taken from where the ball lay"
    );
    let spot = relief.spots[relief.selected];
    now += 20_000;
    let dropped = kinds(console.handle(Command::new(now, Input::Skip)).unwrap());
    assert_eq!(
        dropped.last(),
        Some(&(EventKind::RecordChanged, Phase::Address))
    );
    let after = console.view(now);
    assert_eq!(after.stroke.phase, Phase::Address);
    assert_eq!(after.hole.penalties, 1);
    assert_eq!(after.hole.stroke, 3);
    let moved = after.stroke.ball_position - spot;
    assert!(
        golf_sim_base::Vec2::new(moved.x, moved.z).length() < 2.0,
        "the ball is played from where it was dropped"
    );
}

#[test]
fn a_seeded_drop_continues_from_the_given_rest() {
    let mut console = console(Mode::Tour);
    press(&mut console, 1_000_000);
    press(&mut console, 1_900_000);
    let ring = console.view(1_900_000).stroke.meter.unwrap().ring_s;
    let impact = 1_900_000 + (ring * 1e6).round() as i64;
    press(&mut console, impact);
    let mut now = impact + 20_000;
    console.handle(Command::new(now, Input::Skip)).unwrap();
    console.handle(Command::new(now, Input::Relief)).unwrap();
    let last_option = Input::AimStep {
        steps: -1,
        big: false,
    };
    console.handle(Command::new(now, last_option)).unwrap();
    now += 20_000;
    console.handle(Command::new(now, Input::Skip)).unwrap();
    let relief = console
        .view(now)
        .hole
        .relief
        .expect("a drop offers its spots");
    let rest = relief.spots[relief.selected] + Vec3::new(0.4, 0.0, -0.3);
    console.seed_drops([Some(rest)]);
    now += 20_000;
    console.handle(Command::new(now, Input::Skip)).unwrap();
    let after = console.view(now);
    assert_eq!(after.stroke.phase, Phase::Address);
    assert_eq!(
        [after.stroke.ball_position.x, after.stroke.ball_position.z],
        [rest.x, rest.z],
        "the ball is played from the seeded rest"
    );
}

#[test]
fn a_ball_played_again_at_a_later_clock_waits_for_its_own_preview() {
    let mut console = console(Mode::Easy);
    console.defer_previews(true);
    console.advance(1_000_000).unwrap();
    console.finish_preview(PreviewJob::Preview);
    assert!(console.view(1_000_000).stroke.hud.nominal_carry_m.is_some());
    console
        .handle(Command::new(1_000_000, Input::AimTurn(-0.8)))
        .unwrap();
    console.advance(1_200_000).unwrap();
    console.finish_preview(PreviewJob::Preview);
    let tee = console.view(1_200_000).stroke.ball_position;
    press(&mut console, 1_300_000);
    let meter = console.view(1_300_000).stroke.meter.unwrap();
    let top = 1_300_000 + (meter.target_power / meter.meter_rate_per_s * 1e6).round() as i64;
    press(&mut console, top);
    let ring = console.view(top).stroke.meter.unwrap().ring_s;
    let impact = top + (ring * 1e6).round() as i64;
    press(&mut console, impact);
    let now = impact + 20_000;
    console.handle(Command::new(now, Input::Skip)).unwrap();
    assert_eq!(console.hole().prompt().kind, PromptKind::MaybeLost);
    console.handle(Command::new(now, Input::GoForward)).unwrap();
    let again = console.view(now);
    assert_eq!(again.stroke.phase, Phase::Address);
    assert_eq!(again.stroke.ball_position, tee);
    assert_eq!(
        again.stroke.hud.nominal_carry_m, None,
        "the stroke moved the clock, so the preview of the old world is gone"
    );
}

fn first_aim(console: &Console) -> Vec3 {
    console.hole().advice().unwrap().first_aim
}

#[test]
fn an_exact_stroke_plays_as_the_hole_plays_it_and_replays() {
    let mut console = console(Mode::Tour);
    let aim = first_aim(&console).rotated(Vec3::new(0.0, 1.0, 0.0), 0.3);
    let mut hole = console.hole().clone();
    console.advance(1_000_000).unwrap();
    let events = console
        .stroke_exact(1_000_000, ClubId::Iron7, aim, 0.8, 0.12)
        .unwrap();
    assert_eq!(
        events.iter().map(|event| event.kind).collect::<Vec<_>>(),
        [EventKind::Impact, EventKind::PhaseChanged]
    );
    assert_eq!(console.view(1_000_000).stroke.phase, Phase::Watch);
    let watched = console.view(1_000_000).stroke;
    assert!(watched.meter.is_none(), "an exact swing has no meter");
    assert_eq!(
        watched.address.club,
        ClubId::Iron7,
        "the watch shows the club played"
    );
    assert!(
        watched.aim.distance_to(aim) < 1e-9,
        "and its aim: {:?} against {aim:?}",
        watched.aim
    );

    let choice = StrokeChoice::stock(ClubId::Iron7, Vec3::ZERO)
        .with_aim_direction(aim)
        .with_swing(Swing::Exact {
            power: 0.8,
            timing_fault: 0.12,
            strike_m: None,
        });
    let step = hole.act(Action::Stroke(choice)).unwrap();
    assert_eq!(console.last_result(), step.stroke.as_ref());
    assert_eq!(console.hole().record(), hole.record());

    let bytes = console.hole().record().to_bytes().unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let course = Course::open(&data.join("courses/test-course")).unwrap();
    let resumed = Hole::resume(course, &bytes).unwrap();
    assert_eq!(resumed.record(), console.hole().record());
    assert_eq!(resumed.ball_lie(), console.hole().ball_lie());
}

#[test]
fn an_exact_stroke_is_refused_away_from_the_address() {
    let mut console = console(Mode::Tour);
    let aim = first_aim(&console);
    console.advance(1_000_000).unwrap();
    console
        .stroke_exact(1_000_000, ClubId::Iron7, aim, 0.8, 0.0)
        .unwrap();
    console.advance(1_100_000).unwrap();
    let record = console.hole().record().clone();
    assert_eq!(
        console.stroke_exact(1_100_000, ClubId::Iron7, aim, 0.8, 0.0),
        Err(golf_sim::hole::prompt::ActionRefusal::NotAtAddress)
    );
    assert_eq!(console.hole().record(), &record, "the hole is unchanged");
}

#[test]
fn an_exact_stroke_gives_up_a_caddie_plan_on_its_way() {
    let mut console = console(Mode::Easy);
    console.defer_previews(true);
    console.advance(1_000_000).unwrap();
    assert!(
        console.pending_previews().contains(&PreviewJob::Plan),
        "the caddie is asked at the address"
    );
    let aim = first_aim(&console);
    console
        .stroke_exact(1_000_000, ClubId::Iron7, aim, 0.8, 0.0)
        .unwrap();
    assert!(
        !console.pending_previews().contains(&PreviewJob::Plan),
        "the player's stroke gives the plan up"
    );
}
