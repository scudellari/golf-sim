use std::{
    fs,
    io::{self, BufWriter, Write},
    num::NonZeroUsize,
    ops::RangeInclusive,
    panic,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

use clap::{Args, Subcommand, ValueEnum};
use golf_sim::{
    base::{Seed, log::tracing},
    bundle::{HoleBundle, stroke_count},
    course::course::Course,
    hole::Hole,
    records::hole::HoleRecord,
    setup::{HoleSetup, Mode},
};
use serde::Serialize;

use super::{
    Outcome,
    day::{DayChoice, PlayedDay, day_choice},
};
use crate::{
    policy::{self, Hands, Played},
    protocol::{ProfileName, write_line},
};

#[derive(Subcommand)]
pub enum Command {
    /// Play independent holes in parallel and write one JSON line per play, in seed order.
    Batch(BatchArgs),
}

#[derive(Args)]
pub struct BatchArgs {
    #[arg(long, value_name = "DIR")]
    course: PathBuf,
    /// Comma-separated hole numbers. Defaults to every hole.
    #[arg(long, value_delimiter = ',')]
    holes: Vec<i64>,
    /// Inclusive range of seeds.
    #[arg(long, value_name = "FIRST-LAST", value_parser = seed_range, allow_hyphen_values = true)]
    seeds: RangeInclusive<i64>,
    /// `constant`, or the seed of a generated day to play every hole in.
    #[arg(long, default_value = "constant", value_parser = day_choice)]
    day: DayChoice,
    #[arg(long, default_value = "1")]
    jobs: NonZeroUsize,
    /// Save a hole record for each play.
    #[arg(long, value_name = "DIR")]
    records: Option<PathBuf>,
    /// Save repro bundles for failed plays in this directory.
    #[arg(long, value_name = "DIR", default_value = "repros")]
    repros: PathBuf,
    #[arg(long, value_enum, default_value = "caddie")]
    mode: InfoMode,
    /// Swing with the requested power, zero timing fault and a centred strike.
    #[arg(long, conflicts_with = "profile")]
    exact: bool,
    /// Swing with a seeded skill profile. Defaults to exact swings.
    #[arg(long, value_enum)]
    profile: Option<ProfileName>,
}

#[derive(Clone, ValueEnum)]
enum InfoMode {
    Easy,
    Caddie,
    Tour,
}

#[derive(Serialize)]
struct Row {
    seed: i64,
    hole: i64,
    #[serde(flatten)]
    result: PlayResult,
    #[serde(skip)]
    diagnostic: Option<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum PlayResult {
    Played {
        strokes: usize,
        penalties: usize,
        holed: bool,
    },
    Failed {
        error: String,
    },
}

pub fn run(command: Command) -> Outcome {
    let Command::Batch(args) = command;
    let course = Course::open(&args.course)?;
    let mut holes = args.holes;
    if holes.is_empty() {
        holes.extend(course.data().holes.iter().map(|hole| hole.number));
    }
    holes.sort_unstable();
    holes.dedup();
    if holes.is_empty() {
        return Err("course has no holes".into());
    }
    let mode = match args.mode {
        InfoMode::Easy => Mode::Easy,
        InfoMode::Caddie => Mode::Caddie,
        InfoMode::Tour => Mode::Tour,
    };
    let hands = args.profile.map_or(Hands::Exact, Hands::Profile);
    if let Some(path) = &args.records {
        fs::create_dir_all(path)?;
    }
    let day = match args.day {
        DayChoice::Constant => None,
        DayChoice::Seed(seed) => Some(PlayedDay::generate(&course, seed)?),
    };
    let play = |seed, hole| {
        let (result, diagnostic) = play_one(
            &course,
            day.as_ref(),
            seed,
            hole,
            mode,
            hands,
            args.records.as_deref(),
            &args.repros,
        );
        Row {
            seed,
            hole,
            result,
            diagnostic,
        }
    };
    let first = i128::from(*args.seeds.start());
    let count = (i128::from(*args.seeds.end()) - first + 1) * holes.len() as i128;
    let workers = args
        .jobs
        .get()
        .min(usize::try_from(count).unwrap_or(usize::MAX));
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let mut output = BufWriter::new(io::stdout().lock());
    thread::scope(|scope| -> Outcome {
        let mut rows = Vec::new();
        for worker in 0..workers {
            // Each worker produces every Nth row. A bounded queue keeps the
            // reorder buffer small even when one hole takes much longer.
            let (send, receive) = mpsc::sync_channel(1);
            let dispatch = &dispatch;
            let play = &play;
            let holes = &holes;
            thread::Builder::new().spawn_scoped(scope, move || {
                tracing::dispatcher::with_default(dispatch, || {
                    for index in (worker as i128..count).step_by(workers) {
                        let seed = first + index / holes.len() as i128;
                        let hole = holes[(index % holes.len() as i128) as usize];
                        if send.send(play(seed as i64, hole)).is_err() {
                            break;
                        }
                    }
                });
            })?;
            rows.push(receive);
        }
        for receive in rows
            .iter()
            .cycle()
            .zip(0..count)
            .map(|(receive, _)| receive)
        {
            let row = receive.recv()?;
            if let Some(diagnostic) = &row.diagnostic {
                eprintln!("{diagnostic}");
            }
            write_line(&mut output, &row)?;
        }
        Ok(())
    })?;
    output.flush()?;
    Ok(())
}

pub(super) fn seed_range(text: &str) -> Result<RangeInclusive<i64>, String> {
    let (first, last) = text
        .get(1..)
        .and_then(|tail| tail.find('-'))
        .map(|index| text.split_at(index + 1))
        .ok_or("expected an inclusive seed range FIRST-LAST")?;
    let first: i64 = first.parse().map_err(|_| "invalid first seed")?;
    let last: i64 = last[1..].parse().map_err(|_| "invalid last seed")?;
    if first > last {
        return Err("first seed must be at most the last seed".into());
    }
    Ok(first..=last)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one play's course, day, seed, hole, policy and outputs"
)]
fn play_one(
    course: &Arc<Course>,
    day: Option<&PlayedDay>,
    seed: i64,
    number: i64,
    mode: Mode,
    hands: Hands,
    records: Option<&Path>,
    repros: &Path,
) -> (PlayResult, Option<String>) {
    let mut setup = match day {
        None => HoleSetup::standard(course, number, Seed(seed)),
        Some(day) => day.setup(course, number, seed),
    };
    setup.settings.info_mode = mode;
    let record = HoleRecord::begin(setup, HoleRecord::agent_driver("golf batch"));
    let mut hole = None;
    let result = panic::catch_unwind(panic::AssertUnwindSafe(|| -> Result<Played, String> {
        let bytes = record.to_bytes().map_err(|error| error.to_string())?;
        let hole = hole.insert(
            Hole::resume_in(course.clone(), &bytes, day.map(PlayedDay::round))
                .map_err(|error| error.to_string())?
                .with_traces(3),
        );
        let result = policy::play(hole, mode, hands);
        if let Some(dir) = records {
            let path = dir.join(format!("hole-{number}-seed-{seed}.rec"));
            let bytes = hole
                .record()
                .to_bytes()
                .map_err(|error| error.to_string())?;
            save_record(&path, &bytes).map_err(|error| format!("{}: {error}", path.display()))?;
        }
        result
    }));
    let result = match result {
        Ok(result) => result,
        Err(payload) => {
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("unknown panic");
            Err(format!("play panicked: {message}"))
        }
    };
    let failure = match &result {
        Ok(played) if !played.holed => Some("play reached the stroke limit".into()),
        Err(error) => Some(error.clone()),
        _ => None,
    };
    let diagnostic = failure.map(|note| {
        let label = format!("batch-hole-{number}-seed-{seed}");
        let bundle = match hole {
            Some(hole) => hole.bundle(note, stroke_count(hole.record())),
            None => HoleBundle::from_record(&record, note, 0),
        };
        match bundle
            .map_err(Into::into)
            .and_then(|bundle| save_repro(repros, &label, &bundle))
        {
            Ok(path) => format!("saved repro {}", path.display()),
            Err(error) => format!("could not save repro for {label}: {error}"),
        }
    });
    let result = match result {
        Ok(Played { score, holed, .. }) => PlayResult::Played {
            strokes: score.strokes,
            penalties: score.penalties,
            holed,
        },
        Err(error) => PlayResult::Failed { error },
    };
    (result, diagnostic)
}

pub(super) fn save_repro(
    root: &Path,
    label: &str,
    bundle: &HoleBundle,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    fs::create_dir_all(root)?;
    for index in 0.. {
        let dir = if index == 0 {
            root.join(label)
        } else {
            root.join(format!("{label}-{index}"))
        };
        match fs::create_dir(&dir) {
            Ok(()) => {
                if let Err(error) = bundle.write(&dir) {
                    let _ = fs::remove_dir(&dir);
                    return Err(error.into());
                }
                return Ok(dir);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    unreachable!()
}

fn save_record(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let staged = path.with_file_name(format!(
        ".golf-batch-{}-{}.tmp",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::File::create_new(&staged)?;
    let written = file.write_all(bytes);
    drop(file);
    let saved = written.and_then(|()| fs::rename(&staged, path));
    if saved.is_err() {
        let _ = fs::remove_file(staged);
    }
    saved
}
