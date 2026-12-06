use std::collections::BTreeMap;

use golf_sim::{
    console::{
        EventKind,
        command::{Command, Input},
        view::Phase,
    },
    range::{
        Range,
        setup::{RangeOption, RangeSetup},
    },
    setup::{Mode, Profile},
};
use golf_sim_base::{ClubId, Seed, Surface};
use golf_sim_stroke::{
    address::{Address, Setting},
    bag,
};

fn range() -> Range {
    Range::new(RangeSetup::new(Seed(1)), Profile::default())
}

fn select(range: &mut Range, time_usec: i64, option: RangeOption, choice: i32) -> Vec<EventKind> {
    range
        .handle(Command::new(
            time_usec,
            Input::RangeSelect {
                option: option as i64,
                choice,
            },
        ))
        .into_iter()
        .map(|event| event.kind)
        .collect()
}

/// One swing on the meter's mark with the ring pressed as it closes. Returns the impact.
fn swing(range: &mut Range, start_usec: i64) -> i64 {
    range.handle(Command::new(start_usec, Input::SwingPress));
    let meter = range.view(start_usec).stroke.meter.unwrap();
    let top = start_usec + (meter.target_power / meter.meter_rate_per_s * 1e6).round() as i64;
    range.handle(Command::new(top, Input::SwingPress));
    let ring = range.view(top).stroke.meter.unwrap().ring_s;
    let impact = top + (ring * 1e6).round() as i64;
    range.handle(Command::new(impact, Input::SwingPress));
    assert_eq!(range.view(impact).stroke.phase, Phase::Watch);
    impact
}

#[test]
fn a_stance_tilts_the_pad_under_the_ball() {
    let mut range = range();
    assert!(range.view(0).range.pad_heights.is_empty());
    let uphill = 1;
    assert_eq!(
        select(&mut range, 1_000_000, RangeOption::Stance, uphill),
        [
            EventKind::PhaseChanged,
            EventKind::RangeChanged,
            EventKind::ProfileChanged
        ]
    );
    let view = range.view(1_000_000);
    let pad = &view.range;
    assert_eq!(pad.pad_grade, 0.07);
    assert_eq!(pad.pad_heights.len(), 37 * 37);
    assert_eq!(pad.pad_surfaces.len(), 36 * 36);
    // Rows run from the pad's low z, toward the target down the range, where the pad rises. It
    // blends back into level ground at its edge.
    let column = |row: usize| pad.pad_heights[row * 37 + 18];
    assert_eq!(column(0), 0.0);
    let (near_target, behind) = (column(9), column(27));
    assert!(near_target > 0.0 && behind < 0.0, "{near_target} {behind}");
    // The pad holds its full grade out to 2.5 m from the ball, in half-metre cells.
    let close = |actual: f64, expected: f64| (actual - expected).abs() < 1e-9;
    assert!(close(column(14), 0.07 * 2.0) && close(column(13), 0.07 * 2.5));
    assert!(column(12) < 0.07 * 3.0, "{}", column(12));
    assert!(view.stroke.address.slope_along_rad != 0.0);
}

#[test]
fn the_putting_green_takes_the_putter_and_no_stance() {
    let mut range = range();
    select(&mut range, 1_000_000, RangeOption::Stance, 3);
    assert_eq!(
        select(&mut range, 1_000_000, RangeOption::Station, 4),
        [
            EventKind::PhaseChanged,
            EventKind::RangeChanged,
            EventKind::ProfileChanged
        ]
    );
    let view = range.view(1_000_000);
    assert_eq!(view.stroke.address.club, ClubId::Putter);
    assert!(!view.stroke.address.flagstick_in);
    assert_eq!(view.range.lie_surface, Surface::Green);
    assert_eq!(view.range.pad_grade, 0.0);
    let applies = |option: RangeOption| view.range.options[option as usize].applies;
    assert!(!applies(RangeOption::Stance) && !applies(RangeOption::Sit));
    assert_eq!(range.profile().range_choices["station"], 4);
    assert_eq!(range.profile().range_choices["stance"], 0);
    // An option the station does not offer is refused whole.
    assert!(select(&mut range, 1_100_000, RangeOption::Stance, 1).is_empty());
}

#[test]
fn a_ball_goes_into_the_history_until_it_is_cleared() {
    let mut range = range();
    let impact = swing(&mut range, 1_000_000);
    let view = range.view(impact);
    assert_eq!(view.range.count, 1);
    let mark = &view.range.history[0];
    assert!(mark.counted && mark.carry.x > 100.0, "{mark:?}");
    assert_eq!(view.range.mean_carry_m, mark.carry.x);

    let later = impact + 60_000_000;
    let events = range.advance(later);
    assert_eq!(events.last().unwrap().kind, EventKind::PhaseChanged);
    assert!(events.last().unwrap().time_usec < later);
    // A shot with another club is not in the series the statistics describe.
    range.handle(Command::new(later, Input::ClubStep(1)));
    assert_eq!(range.view(later).range.count, 0);
    range.handle(Command::new(later, Input::RangeClearHistory));
    assert!(range.view(later).range.history.is_empty());
}

#[test]
fn stored_choices_wrap_into_what_the_range_offers() {
    let stored = BTreeMap::from([("station".to_owned(), 6), ("target".to_owned(), -1)]);
    let setup = RangeSetup::from_choices(&stored, Seed(1));
    assert_eq!(setup.choice(RangeOption::Station), 1);
    assert_eq!(setup.choice(RangeOption::Target), 2);
    assert_eq!(setup.to_choices()["target"], 2);
}

/// The last mark after one swing on the meter's mark from a fresh range with `choices` made.
fn mark_after(choices: &[(RangeOption, i32)]) -> golf_sim::range::view::Mark {
    let mut range = range();
    for &(option, choice) in choices {
        select(&mut range, 1_000_000, option, choice);
    }
    let impact = swing(&mut range, 1_000_000);
    range.view(impact).range.history.pop().unwrap()
}

#[test]
fn a_sloped_stance_tilts_the_address_as_the_reference_names_it() {
    let slopes = |stance: i32| {
        let mut range = range();
        select(&mut range, 1_000_000, RangeOption::Stance, stance);
        let address = range.view(1_000_000).stroke.address;
        (address.slope_along_rad, address.slope_across_rad)
    };
    let (uphill, _) = slopes(1);
    let (downhill, _) = slopes(2);
    let (_, above) = slopes(3);
    let (_, below) = slopes(4);
    assert!(uphill > 0.0 && downhill < 0.0, "{uphill} {downhill}");
    assert!(above > 0.0 && below < 0.0, "{above} {below}");
}

#[test]
fn the_sit_and_the_ground_reach_the_stroke() {
    let rough = (RangeOption::Lie, 3);
    let up = mark_after(&[rough, (RangeOption::Sit, 0)]);
    let down = mark_after(&[rough, (RangeOption::Sit, 2)]);
    assert!(up.carry.x > down.carry.x, "{up:?} {down:?}");

    let run_out = |mark: &golf_sim::range::view::Mark| mark.rest.x - mark.carry.x;
    let firm = mark_after(&[(RangeOption::Ground, 1)]);
    let soft = mark_after(&[(RangeOption::Ground, 2)]);
    assert!(run_out(&firm) > run_out(&soft), "{firm:?} {soft:?}");
}

#[test]
fn a_skip_puts_the_next_ball_down_and_the_history_keeps_sixty() {
    let mut range = range();
    let mut now = 1_000_000;
    let mut first = None;
    for shot in 0..61 {
        let impact = swing(&mut range, now);
        first.get_or_insert(range.view(impact).range.history[0].clone());
        now = impact + 100_000;
        // A press of the swing key skips the playback as the skip key does.
        let skip = if shot % 2 == 0 {
            Input::Skip
        } else {
            Input::SwingPress
        };
        let events = range.handle(Command::new(now, skip));
        assert_eq!(events.len(), 1);
        assert_eq!(
            (events[0].kind, events[0].time_usec, events[0].phase),
            (EventKind::PhaseChanged, now, Phase::Address)
        );
        now += 300_000;
    }
    let history = range.view(now).range.history;
    assert_eq!(history.len(), 60);
    assert_ne!(Some(&history[0]), first.as_ref());
}

#[test]
fn the_choices_read_as_the_reference_labels_them() {
    let mut setup = RangeSetup::new(Seed(1));
    assert_eq!(setup.labels(RangeOption::WindSpeed)[1], "5 mph at 10 m");
    assert_eq!(setup.labels(RangeOption::GreenSpeed)[1], "Stimp 10");
    setup.select(RangeOption::Station, 4);
    assert_eq!(
        setup.labels(RangeOption::Target),
        ["5 ft", "10 ft", "20 ft", "30 ft"]
    );
    setup.select(RangeOption::Station, 1);
    assert_eq!(
        setup.labels(RangeOption::Target),
        ["17 yd", "22 yd", "27 yd"]
    );
}

#[test]
fn the_air_the_wind_and_the_greens_reach_the_stroke() {
    let summer = mark_after(&[(RangeOption::Air, 1)]);
    let cold = mark_after(&[(RangeOption::Air, 2)]);
    assert!(summer.carry.x > cold.carry.x, "{summer:?} {cold:?}");

    let calm = mark_after(&[]);
    let from_the_right =
        mark_after(&[(RangeOption::WindSpeed, 3), (RangeOption::WindDirection, 2)]);
    assert!(
        from_the_right.carry.y < calm.carry.y - 1.0,
        "{from_the_right:?} {calm:?}"
    );

    let putting_green = (RangeOption::Station, 4);
    let slow = mark_after(&[putting_green, (RangeOption::GreenSpeed, 0)]);
    let fast = mark_after(&[putting_green, (RangeOption::GreenSpeed, 2)]);
    assert!(fast.rest.x > slow.rest.x, "{fast:?} {slow:?}");
}

#[test]
fn the_aim_holds_until_the_ball_or_the_target_moves() {
    let mut range = range();
    let aim = Input::AimStep {
        steps: 4,
        big: false,
    };
    range.handle(Command::new(1_000_000, aim));
    let turned = range.view(1_000_000).stroke.address.aim_offset_rad;
    assert!(turned != 0.0);
    range.handle(Command::new(1_100_000, Input::ClubStep(1)));
    assert_eq!(range.view(1_100_000).stroke.address.aim_offset_rad, turned);
    range.handle(Command::new(
        1_200_000,
        Input::RangeStep {
            option: RangeOption::Target as i64,
            steps: 1,
        },
    ));
    assert_eq!(range.view(1_200_000).stroke.address.aim_offset_rad, 0.0);
}

#[test]
fn the_meter_stays_in_view_through_the_watch() {
    let mut range = range();
    let impact = swing(&mut range, 1_000_000);
    let watching = range.view(impact + 500_000);
    assert_eq!(watching.stroke.phase, Phase::Watch);
    let meter = watching
        .stroke
        .meter
        .expect("the meter shows while the ball flies");
    assert_eq!(meter.since_impact_s, 0.5);
    assert_eq!(
        watching.stroke.playback.unwrap().rest_sits_m,
        None,
        "the range rolls no lie at rest, so the playback tells no sitting height"
    );
    let skip = impact + 600_000;
    range.handle(Command::new(skip, Input::Skip));
    let next = range.view(skip);
    assert_eq!(next.stroke.phase, Phase::Address);
    assert!(next.stroke.meter.is_none());
}

#[test]
fn the_range_tells_each_ball_as_at_easy_and_keeps_the_preview_of_its_world() {
    let mut profile = Profile::default();
    profile.settings.info_mode = Mode::Tour;
    let mut range = Range::new(RangeSetup::new(Seed(1)), profile);
    range.advance(1_000_000);
    let hud = range.view(1_000_000).stroke.hud;
    assert_eq!(hud.mode, Mode::Easy);
    assert!(hud.stock_carry_m.is_some());
    let carry = hud
        .nominal_carry_m
        .expect("Easy shows the preview's carry at every level");
    let impact = swing(&mut range, 2_000_000);
    let skip = impact + 600_000;
    range.handle(Command::new(skip, Input::Skip));
    assert_eq!(
        range.view(skip).stroke.hud.nominal_carry_m,
        Some(carry),
        "the next ball in the same world keeps the preview"
    );
    let windy = 2;
    select(&mut range, skip + 1, RangeOption::WindSpeed, windy);
    assert_eq!(
        range.view(skip + 1).stroke.hud.nominal_carry_m,
        None,
        "a new world ends the preview read in the last one"
    );
}

fn send(range: &mut Range, time_usec: i64, input: Input) -> Vec<EventKind> {
    range
        .handle(Command::new(time_usec, input))
        .into_iter()
        .map(|event| event.kind)
        .collect()
}

fn club(club: ClubId) -> Input {
    Input::Club(bag::ids().iter().position(|&id| id == club).unwrap() as i64)
}

fn face(steps: i32) -> Input {
    Input::Adjust {
        setting: Setting::Face,
        steps,
        big: false,
    }
}

#[test]
fn a_retuned_stock_and_a_saved_preset_come_back_from_the_profile() {
    let mut range = range();
    send(&mut range, 1_000_000, club(ClubId::Iron7));
    send(&mut range, 1_000_001, face(2));
    let tuned = range.view(1_000_001).stroke.address.address;
    assert!(!tuned.same_as(&Address::stock(ClubId::Iron7)));
    assert_eq!(
        send(&mut range, 1_000_002, Input::PresetUpdate),
        [EventKind::ProfileChanged]
    );
    send(&mut range, 1_000_003, club(ClubId::Driver));
    send(&mut range, 1_000_004, club(ClubId::Iron7));
    let view = range.view(1_000_004).stroke.address;
    assert_eq!(view.slot, 0);
    assert!(
        view.address.same_as(&tuned),
        "the club comes back with the retuned Stock"
    );

    send(&mut range, 1_000_005, face(3));
    let knockdown = range.view(1_000_005).stroke.address.address;
    assert_eq!(
        send(&mut range, 1_000_006, Input::PresetSave("Knockdown".into())),
        [EventKind::ProfileChanged]
    );
    assert_eq!(range.view(1_000_006).stroke.address.slot, 1);
    send(&mut range, 1_000_007, Input::PresetSelect(0));
    assert!(range.view(1_000_007).stroke.address.address.same_as(&tuned));
    send(&mut range, 1_000_008, Input::PresetSelect(1));
    let view = range.view(1_000_008).stroke.address;
    assert_eq!(view.slot, 1);
    assert!(view.address.same_as(&knockdown));

    assert_eq!(
        send(&mut range, 1_000_009, Input::PresetDelete(1)),
        [EventKind::ProfileChanged]
    );
    assert_eq!(range.view(1_000_009).stroke.address.slot, 0);
    assert!(range.profile().presets.is_empty());
    assert_eq!(
        send(&mut range, 1_000_010, Input::PresetDelete(1)),
        [],
        "a slot the group lacks deletes nothing"
    );
}

#[test]
fn a_wedges_shot_slots_follow_its_retuned_stock_and_take_a_preset_named_for_them() {
    let mut range = range();
    send(&mut range, 1_000_000, club(ClubId::SandWedge));
    send(&mut range, 1_000_001, Input::PresetSelect(2));
    let chip = range.view(1_000_001).stroke.address.address;
    send(&mut range, 1_000_002, Input::PresetSelect(0));
    send(&mut range, 1_000_003, face(4));
    send(&mut range, 1_000_004, Input::PresetUpdate);
    send(&mut range, 1_000_005, Input::PresetSelect(2));
    let retuned = range.view(1_000_005).stroke.address.address;
    assert!(
        !retuned.same_as(&chip),
        "an untuned shot slot is the caddie's steps from the player's Stock"
    );

    send(&mut range, 1_000_006, face(-2));
    let own = range.view(1_000_006).stroke.address.address;
    assert_eq!(
        send(&mut range, 1_000_007, Input::PresetSave(" chip ".into())),
        [EventKind::ProfileChanged]
    );
    assert!(range.profile().presets.is_empty());
    assert_eq!(range.view(1_000_007).stroke.address.slot, 2);
    send(&mut range, 1_000_008, Input::PresetSelect(0));
    send(&mut range, 1_000_009, Input::PresetSelect(2));
    assert!(range.view(1_000_009).stroke.address.address.same_as(&own));
}

#[test]
fn a_play_setting_changes_the_profile_and_paces_the_next_flight() {
    let flight = |pace: Option<f64>| {
        let mut range = range();
        if let Some(pace) = pace {
            assert_eq!(
                send(
                    &mut range,
                    900_000,
                    Input::PlaySetting {
                        key: 2,
                        value: pace
                    }
                ),
                [EventKind::ProfileChanged]
            );
            assert_eq!(range.profile().settings.pace, pace);
        }
        let impact = swing(&mut range, 1_000_000);
        range
            .view(impact + 4_000_000)
            .stroke
            .playback
            .unwrap()
            .time_s
    };
    let standard = flight(None);
    assert!(flight(Some(1.0)) < standard);
    assert!(flight(Some(2.0)) > standard);

    let mut range = range();
    let impact = swing(&mut range, 1_000_000);
    assert_eq!(
        send(
            &mut range,
            impact + 100_000,
            Input::PlaySetting { key: 2, value: 1.0 }
        ),
        [EventKind::ProfileChanged],
        "a setting changes while the ball flies"
    );
    assert_eq!(
        send(
            &mut range,
            impact + 200_000,
            Input::PlaySetting { key: 6, value: 1.0 }
        ),
        [EventKind::ProfileChanged]
    );
    assert!(range.profile().settings.assist_lie);
    assert_eq!(
        send(
            &mut range,
            impact + 250_000,
            Input::PlaySetting { key: 5, value: 1.0 }
        ),
        [EventKind::ProfileChanged]
    );
    let written = range.profile().to_dict();
    let reread = Profile::from_dict(&written);
    assert_eq!(&reread, range.profile());
    assert!(reread.settings.assist_slope && reread.settings.assist_lie);
    let mut one = reread.settings;
    one.assist_lie = false;
    let keys = one.to_dict();
    assert!(keys.get("assist_slope").is_some());
    assert!(
        keys.get("assist_lie").is_none(),
        "an assist is written only while on"
    );
    assert_eq!(
        send(
            &mut range,
            impact + 300_000,
            Input::PlaySetting { key: 7, value: 1.0 }
        ),
        [],
        "a key the reference lacks changes nothing"
    );
}

#[test]
fn deleting_a_preset_before_the_selected_one_keeps_it_selected() {
    let mut range = range();
    send(&mut range, 1_000_000, club(ClubId::Iron7));
    send(&mut range, 1_000_001, face(2));
    send(&mut range, 1_000_002, Input::PresetSave(String::new()));
    send(&mut range, 1_000_003, face(2));
    send(&mut range, 1_000_004, Input::PresetSave(String::new()));
    let second = range.view(1_000_004).stroke.address;
    assert_eq!(second.slot, 2);
    send(&mut range, 1_000_005, Input::PresetDelete(1));
    let view = range.view(1_000_005).stroke.address;
    assert_eq!(view.slot, 1);
    assert!(view.address.same_as(&second.address));
    assert_eq!(range.profile().presets[0].name, "Irons 2");

    for slot in 2..=8 {
        assert_eq!(
            send(
                &mut range,
                1_000_010 + slot,
                Input::PresetSave(String::new())
            ),
            [EventKind::ProfileChanged]
        );
    }
    assert_eq!(
        send(&mut range, 1_000_020, Input::PresetSave("Ninth".into())),
        [],
        "a group holds eight slots"
    );
    let rename = Input::PresetRename {
        slot: 8,
        name: " Last ".into(),
    };
    assert_eq!(
        send(&mut range, 1_000_021, rename),
        [EventKind::ProfileChanged]
    );
    assert_eq!(range.profile().presets[7].name, "Last");
}

#[test]
fn a_shot_slot_keeps_its_name_and_the_starter_choice_is_made_once() {
    let mut range = range();
    send(&mut range, 1_000_000, club(ClubId::SandWedge));
    let rename = Input::PresetRename {
        slot: 1,
        name: "Mine".into(),
    };
    assert_eq!(send(&mut range, 1_000_001, rename), []);
    assert_eq!(
        send(&mut range, 1_000_002, Input::StarterPresets(true)),
        [EventKind::ProfileChanged]
    );
    assert_eq!(range.profile().presets.len(), 4);
    assert_eq!(send(&mut range, 1_000_003, Input::StarterPresets(true)), []);
    assert_eq!(range.profile().presets.len(), 4);
}
