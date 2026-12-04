use std::{
    fs,
    io::{self, Write},
};

use clap::Subcommand;
use golf_sim::{base::trace::Trace, bundle::ReproBundle, records::hole::HoleRecord};

use super::{Outcome, replay};
use crate::narrate;

#[derive(Subcommand)]
pub enum Command {
    /// Explain a stroke from a hole record, a round record or a repro bundle.
    Explain(replay::ExplainArgs),
}

pub fn run(command: Command) -> Outcome {
    let Command::Explain(args) = command;
    let explicit = args.course.as_deref();
    let trace = if args.path.is_dir() {
        match ReproBundle::read(&args.path)? {
            ReproBundle::Stroke(bundle) => {
                let (repro, course) = replay::load_stroke(bundle, explicit, args.stroke)?;
                let mut trace = Trace::default();
                repro.replay(&course, &mut trace)?;
                trace
            }
            ReproBundle::Hole(bundle) => {
                let stroke = args
                    .stroke
                    .or_else(|| replay::bundle_focus(&bundle))
                    .ok_or("this bundle contains no strokes")?;
                let (record, course) = replay::load_hole(&bundle, explicit)?;
                let round = replay::hole_round(&record, &course, args.day.as_deref())?;
                replay::explain_hole_in(record, course, round, stroke)?
            }
            ReproBundle::Round(bundle) => {
                let focus = &bundle.manifest.focus;
                let stroke = args
                    .stroke
                    .or(Some(focus.stroke).filter(|&stroke| stroke != 0))
                    .ok_or("this bundle focuses on no stroke: supply --stroke N")?;
                let (record, course, round) = replay::round_hole(
                    &bundle.record,
                    args.hole.or(focus.hole),
                    explicit,
                    args.day.as_deref(),
                )?;
                replay::explain_hole_in(record, course, round, stroke)?
            }
            ReproBundle::Earlier(bundle) => return Err(replay::earlier(bundle)),
        }
    } else {
        let bytes = fs::read(&args.path)?;
        let stroke = args.stroke.ok_or("supply --stroke N")?;
        let day = args.day.as_deref();
        let (record, course, round) = if bytes.starts_with(replay::ROUND_MAGIC) {
            replay::round_hole(&bytes, args.hole, explicit, day)?
        } else {
            let record = HoleRecord::from_bytes(&bytes)?;
            let course = replay::record_course(&record, explicit)?;
            let round = replay::hole_round(&record, &course, day)?;
            (record, course, round)
        };
        replay::explain_hole_in(record, course, round, stroke)?
    };
    let json = serde_json::to_vec_pretty(&trace)?;
    let mut out = io::stdout().lock();
    narrate::write(&mut out, &trace)?;
    writeln!(out)?;
    out.write_all(&json)?;
    writeln!(out)?;
    Ok(())
}
