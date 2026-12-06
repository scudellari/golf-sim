use std::path::{Path, PathBuf};

use golf_sim_base::{
    Real,
    variant::{Dict, Variant},
};
use golf_sim_swing::scheme::{
    self,
    forgiveness::Level,
    stamp::{Input, Stamp},
    tape::{Calibration, ClubBody, Tape},
    weighted_club::{
        self, club_mapping, reference, table,
        tapes::{self, Script},
    },
};
use golf_sim_testkit::corpus::FixtureRun;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/swing/weighted_club/fixture.bin")
}

#[test]
fn every_weighted_club_case_matches_the_reference() {
    let fixture = FixtureRun::read(&fixture(), Some("swing"), &[]).unwrap();
    let case_count = fixture.cases().len();
    let report = fixture.check().unwrap();
    assert_eq!(report.checked, case_count);
    assert!(
        report.skipped.is_empty() && report.discrete.is_empty(),
        "{report}"
    );
    print!("{report}");
}

/// The search's numbers may differ from the reference's by the last bits its platform's sine and
/// cosine round differently.
const TABLE_REL: Real = 1e-12;

/// The search reproduces the table's entry for `club` on every level: every let-go to the
/// microsecond, and every number within TABLE_REL. Returns the largest relative difference.
fn search_matches_the_table(club: &str) -> Real {
    let entry = table::BODIES
        .iter()
        .find(|entry| entry.club == club)
        .unwrap();
    let found = reference::search(club, &body_of(entry));
    assert!(found.problems.is_empty(), "{:?}", found.problems);
    let mut worst: Real = 0.0;
    let mut near = |what: &str, got: &[Real], want: &[u64]| {
        assert_eq!(got.len(), want.len(), "{club}: {what}");
        for (k, (&got, &want)) in got.iter().zip(want).enumerate() {
            let want = Real::from_bits(want);
            let rel = (got - want).abs() / want.abs().max(1.0);
            worst = worst.max(rel);
            assert!(rel <= TABLE_REL, "{club}: {what}[{k}] {got} against {want}");
        }
    };
    near("tempo", &[found.tempo_s], &[entry.tempo_s]);
    near("pace", &[found.pace_s], &[entry.pace_s]);
    near("decel gains", &found.decel_gains, &entry.decel_gains);
    for (level, (offset, rows)) in entry.levels.iter().zip(&found.levels) {
        assert_eq!(*offset, level.release_after_top_usec, "{club}: let-go");
        near("rows", rows, level.rows);
    }
    worst
}

fn body_of(entry: &table::Entry) -> ClubBody {
    let [length_m, head_mass_kg, arc_radius_m, plane_rad, nominal_mps] =
        entry.body.map(Real::from_bits);
    ClubBody {
        length_m,
        head_mass_kg,
        arc_radius_m,
        plane_rad,
        nominal_mps,
    }
}

#[test]
fn the_search_finds_the_whole_table() {
    let worst = table::BODIES
        .iter()
        .map(|entry| search_matches_the_table(entry.club))
        .fold(0.0, Real::max);
    println!("largest relative difference {worst:e}");
}

/// The judgment's every bit: the impact, the channels with their faults, and the checkpoints.
fn bits(tape: &Tape) -> String {
    let scheme = scheme::replay(tape).unwrap();
    assert!(scheme.is_done(), "{}: not done", tape.note);
    let result = scheme.result(&[]).unwrap();
    format!(
        "{} {:?} {:?}",
        result.impact_usec, result.channels, result.checkpoints
    )
}

/// The 7-iron's head on Club, past practice, with the click hinge as given.
fn head(click_hinge: bool) -> Tape {
    let style = scheme::find(weighted_club::ID).unwrap();
    let calibration = Calibration {
        swings: weighted_club::PRACTICE,
        ..Calibration::default()
    };
    let mut head = style.head(Default::default(), Level::Club, calibration, 0);
    if click_hinge {
        head.options = Dict::new(vec![(
            weighted_club::CLICK_HINGE.into(),
            Variant::Bool(true),
        )]);
    }
    head
}

/// `held` with its hold turned into two clicks: a bare one at address, and one to let go.
fn clicked(held: &Tape) -> Tape {
    let mut out = held.head();
    for &stamp in &held.stamps {
        match stamp.input {
            Input::ButtonDown(button) => {
                out.stamps.push(stamp);
                out.stamps
                    .push(Stamp::new(stamp.usec + 60_000, Input::ButtonUp(button)));
            }
            Input::ButtonUp(button) => {
                out.stamps
                    .push(Stamp::new(stamp.usec, Input::ButtonDown(button)));
                out.stamps
                    .push(Stamp::new(stamp.usec + 80_000, Input::ButtonUp(button)));
            }
            Input::Motion(_) | Input::LaneDown(_) | Input::LaneUp(_) => out.stamps.push(stamp),
        }
    }
    out.stamps.sort_by_key(|stamp| stamp.usec);
    out
}

#[test]
fn a_clicked_hinge_plays_as_the_hold_from_click_to_click() {
    let script = Script::default();
    let held = tapes::script_tape(&head(true), "held", &script);
    let clicks = clicked(&held);
    assert_eq!(bits(&clicks), bits(&held));
    // A hold that is no bare click plays as it always did.
    let plain = tapes::script_tape(&head(false), "held", &script);
    assert_eq!(bits(&held), bits(&plain));
}

#[test]
fn without_the_option_a_bare_click_lets_go_at_once() {
    let script = Script::default();
    let held = tapes::script_tape(&head(false), "held", &script);
    let scheme = scheme::replay(&clicked(&held)).unwrap();
    let release = scheme.result(&[]).unwrap();
    let release = release.checkpoint(weighted_club::RELEASE).unwrap();
    assert_eq!(release.side, "early", "{}", release.text);
}

#[test]
fn the_hold_lane_plays_as_the_left_button() {
    let held = tapes::script_tape(&head(false), "held", &Script::default());
    let mut lane = held.head();
    lane.stamps = held
        .stamps
        .iter()
        .map(|&stamp| match stamp.input {
            Input::ButtonDown(_) => {
                Stamp::new(stamp.usec, Input::LaneDown(weighted_club::HOLD_LANE))
            }
            Input::ButtonUp(_) => Stamp::new(stamp.usec, Input::LaneUp(weighted_club::HOLD_LANE)),
            _ => stamp,
        })
        .collect();
    assert_ne!(lane.stamps, held.stamps);
    assert_eq!(bits(&lane), bits(&held));
}

/// A host that feeds stamps from after the impact changes nothing the judge says: each demo tape on
/// every level judges to the same channels and checkpoints with pointer motion and button edges
/// added after its impact.
#[test]
fn stamps_after_the_impact_change_no_verdict() {
    for level in Level::ALL {
        let style = scheme::find(weighted_club::ID).unwrap();
        let calibration = Calibration {
            swings: weighted_club::PRACTICE,
            ..Calibration::default()
        };
        let mut head = style.head(Default::default(), level, calibration, 0);
        let mut clicked_head = head.clone();
        clicked_head.options = Dict::new(vec![(
            weighted_club::CLICK_HINGE.into(),
            Variant::Bool(true),
        )]);
        head.options = Dict::new(vec![]);
        let demos = tapes::demos(&head);
        // The clicked hinge, golf-sim's own option, hears a late click as no let-go too.
        let clicked_demos: Vec<Tape> = tapes::demos(&clicked_head).iter().map(clicked).collect();
        for tape in demos.into_iter().chain(clicked_demos) {
            let impact = scheme::replay(&tape)
                .unwrap()
                .result(&[])
                .unwrap()
                .impact_usec;
            let mut fed = tape.clone();
            for k in 0..60_i64 {
                let at = impact + 1 + k * 7_000;
                let raw = golf_sim_base::Vec2::new(
                    if k % 2 == 0 { 300.0 } else { -250.0 },
                    if k % 3 == 0 { -180.0 } else { 120.0 },
                );
                fed.stamps.push(Stamp::new(at, Input::Motion(raw)));
                if k % 10 == 5 {
                    fed.stamps.push(Stamp::new(
                        at,
                        if k % 20 == 5 {
                            Input::ButtonDown(weighted_club::LEFT_BUTTON)
                        } else {
                            Input::ButtonUp(weighted_club::LEFT_BUTTON)
                        },
                    ));
                }
            }
            fed.stamps.sort_by_key(|stamp| stamp.usec);
            assert_eq!(bits(&fed), bits(&tape), "{} on {level:?}", tape.note);
        }
    }
}

/// The putter's address mark for a flat 1 m, 3 m and 20 m putt at stimp 10.
const MARK_1M: Real = 0.1616;
const MARK_3M: Real = 0.2801;
const MARK_20M: Real = 0.7718;

/// A putter head of `length` on `level`, past practice.
fn putter_head(length: Real, level: Level) -> Tape {
    let putter = table::BODIES
        .iter()
        .find(|entry| entry.club == "putter")
        .unwrap();
    let spec = scheme::tape::SchemeSpec {
        swing_length: length,
        club_id: "putter".into(),
        body: body_of(putter),
        ..Default::default()
    };
    let calibration = Calibration {
        swings: weighted_club::PRACTICE,
        ..Calibration::default()
    };
    let style = scheme::find(weighted_club::ID).unwrap();
    style.head(spec, level, calibration, 0)
}

fn power(tape: &Tape) -> Real {
    scheme::replay(tape)
        .unwrap()
        .result(&[])
        .unwrap()
        .channels
        .power
}

/// A putt judges its reach in shares of its own stroke: the reach miss demos, one price past the
/// window, change the putt's power by a like share of its mark on a short putt as on a long one,
/// and the catalogue's overswing, 1.28 of the stroke, by less than a quarter.
#[test]
fn a_putts_reach_misses_are_a_share_of_its_stroke() {
    for length in [MARK_1M, MARK_20M] {
        for level in Level::ALL {
            let head = putter_head(length, level);
            let mut misses = 0;
            for tape in tapes::demos(&head) {
                if tape.checkpoint_id != weighted_club::REACH {
                    continue;
                }
                misses += 1;
                let power = power(&tape);
                let share = (power / length - 1.0) * if tape.side == "long" { 1.0 } else { -1.0 };
                assert!(
                    share > 0.02 && share < 0.15,
                    "{} at {length} on {level:?}: power {power}, {share} of the stroke",
                    tape.note
                );
            }
            assert!(misses >= 1, "{length} on {level:?}: a reach miss demo");
            let catalogue = tapes::examples(&head);
            let overswing = catalogue.iter().find(|t| t.note == "overswing").unwrap();
            let share = power(overswing) / length - 1.0;
            assert!(
                (-1e-9..0.25).contains(&share),
                "the catalogue's overswing at {length} on {level:?}: {share} of the stroke"
            );
        }
    }
}

/// A putt's window is a share of its stroke: on a 3 m putt on Club, a backswing half again as long
/// as the mark names an overswing, where a full turn's window would have held it.
#[test]
fn a_putt_half_again_past_its_mark_is_an_overswing() {
    let head = putter_head(MARK_3M, Level::Club);
    let script = Script {
        reach: Some(1.5 * MARK_3M),
        ..Script::default()
    };
    let tape = tapes::script_tape(&head, "long", &script);
    let channels = scheme::replay(&tape).unwrap().result(&[]).unwrap().channels;
    assert!(
        channels.faults.iter().any(|f| f.id == "OVERSWING"),
        "{:?}",
        channels.faults
    );
}

/// The panel shows the hold, the pendulum and its reach mark at address, the arm's trail on the
/// way back, and past the top the let-go's window and its arm angle.
#[test]
fn the_panel_shows_the_pendulum_the_reach_mark_and_the_let_go() {
    let head = head(false);
    let tape = tapes::examples(&head)
        .into_iter()
        .find(|tape| tape.note == "clean")
        .unwrap();
    let s = scheme::replay(&tape).unwrap();
    let style = scheme::find(weighted_club::ID).unwrap();
    let at_address = style.make(&tape.head()).panel_at(tape.start_usec);
    let pendulum = at_address.pendulum.unwrap();
    assert!(
        !at_address.hint.is_empty() && at_address.lanes.len() == 1 && !at_address.lanes[0].held
    );
    assert!(
        (pendulum.reach_rad - tape.spec.swing_length * club_mapping::full_turn_rad()).abs() < 1e-9
    );
    let top = s.top_usec();
    let before_top = s.panel_at(top - 200_000);
    let pendulum = before_top.pendulum.unwrap();
    assert!(before_top.lanes[0].held && before_top.lanes[0].target.is_none());
    assert!(pendulum.top_rad.is_nan() && pendulum.arm_rad > 0.5 && !pendulum.trail.is_empty());
    let after_top = s.panel_at(top + 50_000);
    let target = after_top.lanes[0].target.unwrap();
    let pendulum = after_top.pendulum.unwrap();
    assert!(target.from_usec < target.at_usec && target.at_usec < target.to_usec);
    assert_eq!(s.windows()[0].at_usec, target.at_usec);
    assert!(pendulum.top_rad > 0.0 && pendulum.target_release_rad > 0.0);
    assert!(pendulum.target_release_rad < pendulum.top_rad);
    let done = s.panel_at(s.impact_usec() + 100_000);
    assert!(!done.lanes[0].held && done.lanes[0].up_usec > 0);
}
