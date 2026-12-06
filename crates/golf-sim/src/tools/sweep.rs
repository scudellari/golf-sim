//! `golf sweep-swing`: how a club's shot falls off as each swing input moves away from a perfect
//! swing. A real range plays every stroke from stamped commands, as the play scene sends them,
//! so a cell shows what a player gets and what the shot card says about it.

use golf_sim_base::{ClubId, Real, Seed, Surface, Vec2};
use golf_sim_physics::values::units::{FOOT, MPH, RPM, YARD};
use golf_sim_stroke::{bag, wrappers::StrikeQuality};
use golf_sim_swing::session::SwingView;

use crate::{
    console::command::{Command, Input},
    observe::{self, ShotCause, ShotReport},
    range::{
        Range,
        setup::{RangeOption, RangeSetup},
    },
    setup::{Mode, Profile, StrikeVariant},
};

const T0: i64 = 1_000_000;
/// Mouse travel the hand adds during a swing, in pixels.
pub const HAND_PX: [Real; 11] = [
    -800.0, -400.0, -200.0, -100.0, -50.0, 0.0, 50.0, 100.0, 200.0, 400.0, 800.0,
];
/// Reticle travel a pixel of mouse travel gives, the game's default.
const STEER_M_PER_PIXEL: Real = 0.00005;

/// One cell of a sweep: its label and its inputs as [`swing_with`] takes them.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub label: String,
    pub power_points: Real,
    /// NaN never presses the ring.
    pub ring_windows: Real,
    /// Where the reticle is steered to at impact; infinite leaves it to drift.
    pub steer_m: Vec2,
    pub hand_px: Vec2,
}

/// A table of each input alone, or a grid of two, with its cells row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub sweep: &'static str,
    pub title: &'static str,
    pub cells: Vec<Cell>,
    /// A grid's row and column values.
    pub grid: Option<(Vec<Real>, Vec<Real>)>,
}

/// One stroke of a sweep.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub sweep: &'static str,
    pub cell: Cell,
    pub seed: i64,
    pub teed: bool,
    pub report: ShotReport,
    pub low_point_cm: Real,
    pub turf_behind_cm: Real,
    pub in_sand: bool,
}

fn cell(label: String, power_points: Real, ring_windows: Real, steer_m: Vec2) -> Cell {
    Cell {
        label,
        power_points,
        ring_windows,
        steer_m,
        hand_px: Vec2::ZERO,
    }
}

/// A whole number with its sign, as the sweep labels its cells.
pub fn signed(value: Real) -> String {
    format!("{:+}", value.round() as i64)
}

fn grid(
    sweep: &'static str,
    title: &'static str,
    rows: &[Real],
    columns: &[Real],
    at: impl Fn(Real, Real) -> (Real, Real, Vec2),
) -> Section {
    let cells = rows
        .iter()
        .flat_map(|&row| columns.iter().map(move |&column| (row, column)))
        .map(|(row, column)| {
            let (power, ring, steer) = at(row, column);
            cell(
                format!("{}, {}", signed(row), signed(column)),
                power,
                ring,
                steer,
            )
        })
        .collect();
    Section {
        sweep,
        title,
        cells,
        grid: Some((rows.to_vec(), columns.to_vec())),
    }
}

/// The sections of a sweep in order: the perfect swing's cell, a table for each input alone,
/// and the grids of pairs. Variant A steers the reticle; `teed` adds the strikes up the face.
pub fn layout(a: bool, teed: bool) -> Vec<Section> {
    let table = |sweep, title, cells| Section {
        sweep,
        title,
        cells,
        grid: None,
    };
    let mut out = vec![table(
        "stock",
        "",
        vec![cell("perfect".into(), 0.0, 0.0, Vec2::ZERO)],
    )];
    out.push(table(
        "power",
        "Power press, points from the mark",
        (-15..=10)
            .map(|p| cell(format!("{p:+}"), Real::from(p), 0.0, Vec2::ZERO))
            .collect(),
    ));
    out.push(table(
        "ring",
        "Ring press, windows from the close (early is negative)",
        (-12..=12)
            .map(|q| {
                let windows = Real::from(q) * 0.25;
                cell(format!("{windows:+.2}"), 0.0, windows, Vec2::ZERO)
            })
            .collect(),
    ));
    if a {
        out.push(table(
            "strike toe",
            "Reticle steered to a point, mm toward the toe",
            (-50..=50)
                .step_by(10)
                .map(|mm| {
                    cell(
                        format!("{mm:+}"),
                        0.0,
                        0.0,
                        Vec2::new(Real::from(mm) / 1000.0, 0.0),
                    )
                })
                .collect(),
        ));
        if teed {
            out.push(table(
                "strike up",
                "Reticle steered to a point, mm up the face",
                (-32..=32)
                    .step_by(4)
                    .map(|mm| {
                        cell(
                            format!("{mm:+}"),
                            0.0,
                            0.0,
                            Vec2::new(0.0, Real::from(mm) / 1000.0),
                        )
                    })
                    .collect(),
            ));
        }
        let hand = |x: bool| -> Vec<Cell> {
            HAND_PX
                .iter()
                .map(|&px| Cell {
                    hand_px: if x {
                        Vec2::new(px, 0.0)
                    } else {
                        Vec2::new(0.0, px)
                    },
                    ..cell(
                        signed(px),
                        0.0,
                        0.0,
                        Vec2::new(Real::INFINITY, Real::INFINITY),
                    )
                })
                .collect()
        };
        out.push(table(
            "hand right",
            "Reticle left to drift, with the hand moving the mouse this many pixels to the right",
            hand(true),
        ));
        if teed {
            out.push(table(
                "hand down",
                "Reticle left to drift, with the hand moving the mouse this many pixels down",
                hand(false),
            ));
        }
    }
    out.push(table(
        "timeout",
        "No ring press",
        vec![cell("timeout".into(), 0.0, Real::NAN, Vec2::ZERO)],
    ));
    let windows = [-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0];
    out.push(grid(
        "power x ring",
        "Power (rows, points from the mark) by ring (columns, windows)",
        &[-15.0, -10.0, -5.0, 0.0, 3.0, 5.0, 10.0],
        &windows,
        |row, column| (row, column, Vec2::ZERO),
    ));
    if a {
        let toes = [-20.0, -10.0, 0.0, 10.0, 20.0];
        out.push(grid(
            "toe x ring",
            "Strike toward the toe (rows, mm) by ring (columns, windows)",
            &toes,
            &windows,
            |row, column| (0.0, column, Vec2::new(row / 1000.0, 0.0)),
        ));
        out.push(grid(
            "toe x power",
            "Strike toward the toe (rows, mm) by power (columns, points)",
            &toes,
            &[-10.0, -5.0, 0.0, 5.0, 10.0],
            |row, column| (column, 0.0, Vec2::new(row / 1000.0, 0.0)),
        ));
        if teed {
            out.push(grid(
                "up x ring",
                "Strike up the face (rows, mm) by ring (columns, windows)",
                &[-16.0, -8.0, 0.0, 8.0, 16.0],
                &windows,
                |row, column| (0.0, column, Vec2::new(0.0, row / 1000.0)),
            ));
        }
    }
    out
}

/// Every stroke of the sweep in the order played: the perfect swing's cell, then each cell of
/// each section of the layout, `seeds` strokes a cell. `lie` is a choice of the range's lie
/// option, or None for the lie the range tee gives the club.
pub fn rows(club: ClubId, lie: Option<usize>, variant: StrikeVariant, seeds: i64) -> Vec<Stroke> {
    let probe = cell(String::new(), 0.0, 0.0, Vec2::ZERO);
    let teed = stroke(club, lie, variant, 1, "", &probe).teed;
    let mut out = Vec::new();
    for section in layout(variant == StrikeVariant::A, teed) {
        for cell in &section.cells {
            for seed in 1..=seeds {
                out.push(stroke(club, lie, variant, seed, section.sweep, cell));
            }
        }
    }
    out
}

/// One stroke on a new range.
fn stroke(
    club: ClubId,
    lie: Option<usize>,
    variant: StrikeVariant,
    seed: i64,
    sweep: &'static str,
    cell: &Cell,
) -> Stroke {
    let mut profile = Profile {
        starter_choice_made: true,
        ..Profile::default()
    };
    profile.settings.info_mode = Mode::Easy;
    profile.settings.strike_variant = variant;
    let mut range = Range::new(RangeSetup::new(Seed(seed)), profile);
    let index = bag::ids()
        .iter()
        .position(|id| *id == club)
        .expect("the club is in the bag") as i64;
    range.handle(Command::new(0, Input::Club(index)));
    if let Some(lie) = lie {
        range.handle(Command::new(
            0,
            Input::RangeSelect {
                option: RangeOption::Lie as i64,
                choice: lie as i32,
            },
        ));
    }
    // Screen y grows downward and the face's y grows upward, as the input router has it.
    let hand_m = Vec2::new(cell.hand_px.x, -cell.hand_px.y) * STEER_M_PER_PIXEL;
    let end = swing_with(
        &mut range,
        T0,
        cell.power_points,
        cell.ring_windows,
        cell.steer_m,
        hand_m,
    );
    let view = range.view(end);
    let launch = range
        .last_result()
        .and_then(|result| result.playback.launch)
        .expect("the swing played a stroke");
    Stroke {
        sweep,
        cell: cell.clone(),
        seed,
        teed: view.stroke.address.teed,
        report: view.stroke.report.expect("the swing played a stroke"),
        low_point_cm: launch.low_point_ahead_m * 100.0,
        turf_behind_cm: launch.turf_entry_behind_m * 100.0,
        in_sand: range.setup().surface() == Surface::Bunker,
    }
}

fn meter(range: &Range, now_usec: i64) -> SwingView {
    range
        .view(now_usec)
        .stroke
        .meter
        .expect("the swing is under way")
}

fn usec(seconds: Real) -> i64 {
    (seconds * 1e6).round() as i64
}

/// Plays one swing with each input given as its distance from a perfect swing. The power press
/// lands `power_points` hundredths of the meter past the mark. The ring press lands
/// `ring_windows` timing windows after the ring's close, and NaN never presses the ring. With a
/// reticle, `steer_m` is where the mouse puts it at impact, and an infinite one leaves it to
/// drift. `hand_m` is reticle travel that the hand adds without meaning to. Returns the time the
/// swing ended, when the view has the stroke's report.
pub fn swing_with(
    range: &mut Range,
    t0: i64,
    power_points: Real,
    ring_windows: Real,
    steer_m: Vec2,
    hand_m: Vec2,
) -> i64 {
    range.handle(Command::new(t0, Input::SwingPress));
    let back = meter(range, t0);
    let rate = meter(range, t0 + 100_000).meter / 0.1;
    let power = (back.target_power + power_points / 100.0).min(back.power_cap - 0.001);
    let power_usec = t0 + usec(power / rate);
    range.handle(Command::new(power_usec, Input::SwingPress));
    let down = meter(range, power_usec);
    if ring_windows.is_nan() {
        let timeout_usec = power_usec + usec(down.ring_s + down.timeout_after_s) + 1000;
        range.advance(timeout_usec);
        return timeout_usec;
    }
    let window = if ring_windows > 0.0 {
        down.window_late_s
    } else {
        down.window_early_s
    };
    let impact_usec = power_usec + usec(down.ring_s + ring_windows * window);
    if down.has_reticle {
        if hand_m != Vec2::ZERO {
            range.handle(Command::new(impact_usec - 2000, Input::Steer(hand_m)));
        }
        if steer_m.x.is_finite() && steer_m.y.is_finite() {
            let reticle = meter(range, impact_usec).reticle_m;
            range.handle(Command::new(
                impact_usec - 1000,
                Input::Steer(steer_m - reticle),
            ));
        }
    }
    range.handle(Command::new(impact_usec, Input::SwingPress));
    range.advance(impact_usec);
    impact_usec
}

/// A stroke's numbers and words as the sweep's rows and CSV give them.
pub struct StrokeNumbers {
    pub carry_yd: Real,
    pub total_yd: Real,
    pub offline_yd: Real,
    pub apex_ft: Real,
    pub ball_mph: Real,
    pub club_mph: Real,
    pub attack_deg: Real,
    pub loft_deg: Real,
    pub toe_mm: Real,
    pub up_mm: Real,
    pub face_deg: Real,
    pub path_deg: Real,
    pub launch_deg: Real,
    pub spin_rpm: Real,
    pub timing_ms: Real,
    pub quality: &'static str,
    pub shape: String,
    pub cause: String,
    pub strike: String,
    pub fault: String,
    pub power_words: String,
}

impl Stroke {
    pub fn numbers(&self) -> StrokeNumbers {
        let r = &self.report;
        let strike = observe::strike_text(r, self.turf_behind_cm / 100.0, self.in_sand);
        let fault = observe::fault_text(r);
        let power_words = observe::power_text(r.power, r.target_power);
        let cause = match r.cause {
            ShotCause::Strike => strike.clone(),
            ShotCause::Power => power_words.clone(),
            ShotCause::Timing | ShotCause::None => fault.clone(),
            ShotCause::Swing => r.miss_name.clone(),
        };
        StrokeNumbers {
            carry_yd: r.carry.exact_m / YARD,
            total_yd: r.total.exact_m / YARD,
            offline_yd: r.total_offline.exact_m / YARD,
            apex_ft: r.apex_m / FOOT,
            ball_mph: r.ball_speed_mps / MPH,
            club_mph: r.club_speed_mps / MPH,
            attack_deg: r.attack_angle_rad.to_degrees(),
            loft_deg: r.dynamic_loft_rad.to_degrees(),
            toe_mm: r.strike_toe_m * 1000.0,
            up_mm: r.strike_up_m * 1000.0,
            face_deg: r.face_angle_rad.to_degrees(),
            path_deg: r.club_path_rad.to_degrees(),
            launch_deg: r.launch_angle_rad.to_degrees(),
            spin_rpm: r.spin_rate_rad_s / RPM,
            timing_ms: r.timing_error_s * 1000.0,
            quality: match r.quality {
                StrikeQuality::Pure => "Pure",
                StrikeQuality::Solid => "Solid",
                StrikeQuality::Mishit => "Mishit",
            },
            shape: observe::shape_text(r.launch_direction_rad, r.spin_axis_rad),
            cause,
            strike,
            fault,
            power_words,
        }
    }
}
