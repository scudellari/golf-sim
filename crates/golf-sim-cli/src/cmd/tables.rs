use std::{collections::BTreeMap, fmt::Write as _, fs, path::PathBuf};

use clap::{Args, Subcommand};
use golf_sim::{
    base::{ClubId, Real, Seed},
    conditions::lies::Sit,
    physics::{tunables::VERSION as SIM_VERSION, values::Contact},
    range::setup::{RangeOption, RangeSetup},
    setup::StrikeVariant,
    stroke::{bag, tuning::VERSION as TUNING_VERSION, wrappers::StrikeQuality},
    tools::{sweep, tables},
};

use super::Outcome;

#[derive(Subcommand)]
pub enum Command {
    /// Print how each club's Stock swing fares from each lie and sit.
    LieTable(LieTableArgs),
    /// Print what the ground costs one delivery against the height of its sole.
    FatTable(FatTableArgs),
    /// Map how a club's shot falls off as each swing input moves away from a perfect swing.
    SweepSwing(SweepSwingArgs),
    /// Print a club's Stock delivery and perfect shot against the tee height.
    TeeTable(TeeTableArgs),
}

#[derive(Args)]
pub struct LieTableArgs {
    #[arg(
        long,
        value_delimiter = ',',
        default_value = "driver,3wood,hybrid,4iron,7iron,pw,sw"
    )]
    clubs: Vec<String>,
    #[arg(
        long,
        value_delimiter = ',',
        default_value = "Fairway,First cut,Rough,Deep rough,Bunker,Hardpan"
    )]
    lies: Vec<String>,
    /// Near-good swings are 8 a seed.
    #[arg(long, default_value_t = 8)]
    seeds: i64,
    /// Tilts the stance pad, as rise over run toward the target.
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    grade: Real,
    /// A starter preset's name or a wedge shot type's label, played in place of Stock.
    #[arg(long, default_value = "")]
    preset: String,
}

#[derive(Args)]
pub struct FatTableArgs {
    #[arg(long, default_value = "driver")]
    club: String,
    #[arg(long, default_value = "Fairway")]
    lie: String,
    /// Club speed in m/s.
    #[arg(long, default_value_t = 30.0)]
    speed: Real,
    /// Degrees of attack, positive up.
    #[arg(long, default_value_t = 4.0, allow_hyphen_values = true)]
    attack: Real,
    /// Degrees of dynamic loft.
    #[arg(long, default_value_t = 14.0)]
    loft: Real,
}

#[derive(Args)]
pub struct SweepSwingArgs {
    #[arg(long, default_value = "driver")]
    club: String,
    /// A lie of the range tee, or "opening" for the lie the tee gives the club.
    #[arg(long, default_value = "opening")]
    lie: String,
    /// The strike variant, a or b.
    #[arg(long, default_value = "a")]
    variant: String,
    #[arg(long, default_value_t = 16)]
    seeds: i64,
    /// Also write every stroke to this CSV file.
    #[arg(long)]
    csv: Option<PathBuf>,
}

#[derive(Args)]
pub struct TeeTableArgs {
    #[arg(long, value_delimiter = ',', default_value = "driver")]
    clubs: Vec<String>,
}

pub fn run(command: Command) -> Outcome {
    let text = match command {
        Command::LieTable(args) => lie_table(&args)?,
        Command::FatTable(args) => fat_table(&args)?,
        Command::SweepSwing(args) => sweep_swing(&args)?,
        Command::TeeTable(args) => tee_table(&args)?,
    };
    print!("{text}");
    Ok(())
}

fn club(name: &str) -> Result<ClubId, String> {
    ClubId::from_name(name).ok_or_else(|| format!("no club named {name}"))
}

/// A contact by the reference's enum key.
fn contact_key(contact: Contact) -> &'static str {
    match contact {
        Contact::Face => "FACE",
        Contact::LeadingEdge => "LEADING_EDGE",
        Contact::TopEdge => "TOP_EDGE",
        Contact::Sand => "SAND",
        Contact::SideEdge => "SIDE_EDGE",
        Contact::Miss => "MISS",
    }
}

fn tee_table(args: &TeeTableArgs) -> Result<String, String> {
    let clubs = args
        .clubs
        .iter()
        .map(|name| club(name))
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = String::new();
    for r in tables::tee_rows(&clubs) {
        if r.tee_in == 0.0 {
            let _ = writeln!(
                out,
                "{}: tee in | attack deg | dynamic loft deg | sole mm | launch deg | strike up mm | spin rpm | carry yd | reticle drift up and down, mm",
                r.club.name()
            );
        }
        let contact = if r.contact == Contact::Face {
            String::new()
        } else {
            format!("  {}", contact_key(r.contact))
        };
        let _ = writeln!(
            out,
            "  {:7.4} | {:6.2} | {:6.2} | {:7.2} | {:6.2} | {:6.1} | {:5.0} | {:6.1} | {:4.2}{contact}",
            r.tee_in,
            r.attack_deg,
            r.dynamic_loft_deg,
            r.sole_mm,
            r.launch_deg,
            r.strike_up_mm,
            r.spin_rpm,
            r.carry_yd,
            r.drift_up_mm
        );
    }
    Ok(out)
}

fn fat_table(args: &FatTableArgs) -> Result<String, String> {
    let surface = tables::lie(&args.lie).ok_or_else(|| format!("no lie named {}", args.lie))?;
    let mut out = format!(
        "{} from {} at {:.0} m/s, {:+.0} degrees of attack, {:.0} degrees of loft\n",
        args.club, args.lie, args.speed, args.attack, args.loft
    );
    out += "  sole mm | in behind the ball, cm | speed left | soil alone | face blocked | contact | label\n";
    for r in tables::fat_rows(
        club(&args.club)?,
        surface,
        args.speed,
        args.attack,
        args.loft,
    ) {
        let _ = writeln!(
            out,
            "  {:5.1} | {:5.1} | {:5.1}% | {:5.1}% | {:4.2} | {:<12} | {}",
            r.sole_mm,
            r.behind_cm,
            r.speed_left_pct,
            r.soil_alone_pct,
            r.face_blocked,
            contact_key(r.contact),
            if r.fat { "fat" } else { "-" }
        );
    }
    Ok(out)
}

fn lie_table(args: &LieTableArgs) -> Result<String, String> {
    for name in &args.clubs {
        club(name)?;
    }
    for name in &args.lies {
        tables::lie(name).ok_or_else(|| format!("no lie named {name}"))?;
    }
    let setup = tables::LieSetup::new(args.grade, &args.preset)
        .ok_or_else(|| format!("no starter preset or shot type '{}'", args.preset))?;
    let mut out = format!(
        "stroke tuning {TUNING_VERSION}, sim {SIM_VERSION}, {} seeds, grade {:+.2}\n",
        args.seeds, args.grade
    );
    out += "| Club | Lie | Sit | Perfect carry | Launch | Strike up | Contact | Speed at ball | Ground first | Reads | Near-good carry, median (worst) | Fat | Mishit |\n";
    out += "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n";
    let clubs: Vec<&str> = args.clubs.iter().map(String::as_str).collect();
    let lies: Vec<&str> = args.lies.iter().map(String::as_str).collect();
    for r in tables::lie_rows(&clubs, &lies, args.seeds, &setup) {
        let sit = match r.sit {
            Sit::Up => "up",
            Sit::Normal => "normal",
            Sit::Down => "down",
        };
        let quality = match r.quality {
            StrikeQuality::Pure => "pure",
            StrikeQuality::Solid => "solid",
            StrikeQuality::Mishit => "mishit",
        };
        let _ = writeln!(
            out,
            "| {} | {} | {sit} | {:.0} yd, {:.0}% | {:.1}° | {:+.0} mm | {} | {:.0}% | {:.0} cm back, {:.1} mm deep | {quality}{} | {:.0}% ({:.0}%) | {} of {} | {} of {} |",
            r.club.name(),
            r.lie,
            r.carry_yd,
            r.carry_pct,
            r.launch_deg,
            r.strike_up_mm,
            contact_key(r.contact).to_lowercase().replace('_', " "),
            r.speed_at_ball_pct,
            r.ground_behind_cm,
            r.ground_depth_mm,
            if r.fat { ", fat" } else { "" },
            r.near_good_median_pct,
            r.near_good_worst_pct,
            r.near_good_fat,
            r.near_good_swings,
            r.near_good_mishit,
            r.near_good_swings
        );
    }
    Ok(out)
}

/// Neighbouring cells whose carry differs by more than this share of the stock carry.
const CLIFF: Real = 0.2;

fn sweep_swing(args: &SweepSwingArgs) -> Result<String, String> {
    let club_id = club(&args.club)?;
    if club_id == ClubId::Putter {
        return Err("sweep-swing sweeps a full swing; the putter has none".into());
    }
    let lie = match args.lie.as_str() {
        "opening" => None,
        label => Some(
            RangeSetup::new(Seed(0))
                .labels(RangeOption::Lie)
                .iter()
                .position(|name| name == label)
                .ok_or_else(|| format!("the range tee has no lie named {label}"))?,
        ),
    };
    let variant = if args.variant.eq_ignore_ascii_case("b") {
        StrikeVariant::B
    } else {
        StrikeVariant::A
    };
    let seeds = args.seeds.max(1);
    let strokes = sweep::rows(club_id, lie, variant, seeds);
    if let Some(path) = &args.csv {
        fs::write(path, csv(&strokes))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    }
    Ok(sweep_text(&strokes, club_id, &args.lie, variant, seeds))
}

const CSV_KEYS: [&str; 29] = [
    "sweep",
    "cell",
    "seed",
    "power",
    "target_power",
    "timing_ms",
    "timed_out",
    "carry_yd",
    "total_yd",
    "offline_yd",
    "apex_ft",
    "ball_mph",
    "club_mph",
    "attack_deg",
    "loft_deg",
    "low_point_cm",
    "turf_behind_cm",
    "toe_mm",
    "up_mm",
    "face_deg",
    "path_deg",
    "launch_deg",
    "spin_rpm",
    "quality",
    "shape",
    "cause",
    "strike",
    "fault",
    "power_words",
];

fn csv(strokes: &[sweep::Stroke]) -> String {
    let quote = |text: &str| {
        if text.contains([',', '"', '\n']) {
            format!("\"{}\"", text.replace('"', "\"\""))
        } else {
            text.to_owned()
        }
    };
    let mut out = CSV_KEYS.join(",") + "\n";
    for s in strokes {
        let n = s.numbers();
        let r = &s.report;
        let fields = [
            s.sweep.to_owned(),
            s.cell.label.clone(),
            s.seed.to_string(),
            r.power.to_string(),
            r.target_power.to_string(),
            n.timing_ms.to_string(),
            r.timed_out.to_string(),
            n.carry_yd.to_string(),
            n.total_yd.to_string(),
            n.offline_yd.to_string(),
            n.apex_ft.to_string(),
            n.ball_mph.to_string(),
            n.club_mph.to_string(),
            n.attack_deg.to_string(),
            n.loft_deg.to_string(),
            s.low_point_cm.to_string(),
            s.turf_behind_cm.to_string(),
            n.toe_mm.to_string(),
            n.up_mm.to_string(),
            n.face_deg.to_string(),
            n.path_deg.to_string(),
            n.launch_deg.to_string(),
            n.spin_rpm.to_string(),
            n.quality.to_owned(),
            n.shape,
            n.cause,
            n.strike,
            n.fault,
            n.power_words,
        ];
        out += &fields
            .iter()
            .map(|field| quote(field))
            .collect::<Vec<_>>()
            .join(",");
        out += "\n";
    }
    out
}

fn sweep_text(
    strokes: &[sweep::Stroke],
    club: ClubId,
    lie_label: &str,
    variant: StrikeVariant,
    seeds: i64,
) -> String {
    let a = variant == StrikeVariant::A;
    let mut by_cell: BTreeMap<(&str, &str), Vec<&sweep::Stroke>> = BTreeMap::new();
    for s in strokes {
        by_cell
            .entry((s.sweep, s.cell.label.as_str()))
            .or_default()
            .push(s);
    }
    let carry = |s: &sweep::Stroke| s.report.carry.exact_m / golf_sim::physics::values::units::YARD;
    for cell in by_cell.values_mut() {
        cell.sort_by(|x, y| carry(x).total_cmp(&carry(y)));
    }
    let mut out = format!(
        "# {}, {lie_label} lie, strike variant {}, {seeds} strokes a cell\n",
        bag::label(club),
        if a { "A" } else { "B" }
    );
    let _ = writeln!(
        out,
        "Stroke tuning {TUNING_VERSION}, GolfSim {SIM_VERSION}. Caddie mode. A perfect swing is on the mark, on the ring's close{}.\n",
        if a {
            ", with the reticle steered to the centre"
        } else {
            ""
        }
    );
    let stock_yd = carry(median(&by_cell[&("stock", "perfect")]));
    let _ = writeln!(
        out,
        "The stock carry is {stock_yd:.0} yd: the median carry of a perfect swing."
    );
    let mut cliffs = Vec::new();
    for section in sweep::layout(a, strokes[0].teed) {
        if section.sweep == "stock" {
            continue;
        }
        let sweep = section.sweep;
        if let Some((rows, columns)) = &section.grid {
            let _ = writeln!(out, "\n## {}: median carry, % of stock\n", section.title);
            let head: Vec<String> = std::iter::once(String::new())
                .chain(columns.iter().map(|&c| signed(c)))
                .collect();
            let rule = vec!["---"; columns.len() + 1];
            let _ = writeln!(out, "| {} |", head.join(" | "));
            let _ = writeln!(out, "| {} |", rule.join(" | "));
            for &row in rows {
                let mut line = vec![signed(row)];
                for &column in columns {
                    let label = format!("{}, {}", signed(row), signed(column));
                    let cell = &by_cell[&(sweep, label.as_str())];
                    line.push(format!(
                        "{}",
                        (100.0 * carry(median(cell)) / stock_yd).round() as i64
                    ));
                }
                let _ = writeln!(out, "| {} |", line.join(" | "));
            }
            continue;
        }
        let _ = writeln!(out, "\n## {}\n", section.title);
        out += "| Cell | Carry yd (shortest to longest) | Of stock | Total yd | Off aim yd | Apex ft | Club mph | Attack | Dyn. loft | Low point cm | Turf behind cm | Strike mm (toe, up) | Face | Path | The HUD's first line | Ball and strike |\n";
        out += "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n";
        let mut previous: Option<(Real, &str)> = None;
        for cell in &section.cells {
            let rows = &by_cell[&(sweep, cell.label.as_str())];
            let m = median(rows);
            let n = m.numbers();
            let yd = n.carry_yd;
            let _ = writeln!(
                out,
                "| {} | {:.0} ({:.0} to {:.0}) | {}% | {:.0} | {:+.0} | {:.0} | {:.1} | {:+.1}° | {:.1}° | {:+.1} | {:.0} | {:+.0}, {:+.0} | {:+.1}° | {:+.1}° | {} | {} · {} · {} |",
                cell.label,
                yd,
                carry(rows[0]),
                carry(rows[rows.len() - 1]),
                (100.0 * yd / stock_yd).round() as i64,
                n.total_yd,
                n.offline_yd,
                n.apex_ft,
                n.club_mph,
                n.attack_deg,
                n.loft_deg,
                m.low_point_cm,
                m.turf_behind_cm,
                n.toe_mm,
                n.up_mm,
                n.face_deg,
                n.path_deg,
                n.cause,
                n.shape,
                n.quality,
                n.strike
            );
            if let Some((previous_yd, previous_label)) = previous
                && (yd - previous_yd).abs() > CLIFF * stock_yd
            {
                cliffs.push(format!(
                    "- {}: {previous_label} carries {previous_yd:.0} yd and {} carries {yd:.0} yd",
                    section.sweep, cell.label
                ));
            }
            previous = Some((yd, cell.label.as_str()));
        }
    }
    let _ = writeln!(
        out,
        "\n## Cliffs: neighbouring cells more than {}% of the stock carry apart\n",
        (CLIFF * 100.0).round() as i64
    );
    out += &if cliffs.is_empty() {
        "None.".to_owned()
    } else {
        cliffs.join("\n")
    };
    out += "\n";
    out
}

fn signed(value: Real) -> String {
    format!("{:+}", value.round() as i64)
}

fn median<'a>(cell: &[&'a sweep::Stroke]) -> &'a sweep::Stroke {
    cell[(cell.len() - 1) / 2]
}
