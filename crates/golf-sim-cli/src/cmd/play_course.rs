use std::{fmt::Write as _, path::PathBuf};

use clap::{Args, Subcommand};
use golf_sim::{
    conditions::request::RoundRequest, course::course::Course, hole::Hole,
    records::hole::HoleRecord, setup::Mode,
};

use super::{Outcome, day::PlayedDay};
use crate::policy::{self, Hands};

#[derive(Subcommand)]
pub enum Command {
    /// Play every hole of a course with the batch golfer at Easy with exact swings, from the
    /// middle tee to the cup on 10 July at 09:00 of a generated day, and print a line for each
    /// hole; exits 1 when a hole is not played out. The golfer takes relief for a ball it cannot
    /// move lateral first, where the reference's golfer goes back on the line unless two club
    /// lengths reach other ground.
    PlayCourse(PlayCourseArgs),
}

#[derive(Args)]
pub struct PlayCourseArgs {
    /// The course bundle's folder.
    #[arg(long)]
    course: PathBuf,
    /// Hole numbers. Defaults to every hole.
    #[arg(long, value_delimiter = ',')]
    holes: Vec<i64>,
    /// The seed of the generated day, which also seeds each hole.
    #[arg(long, default_value_t = 7)]
    day: i64,
}

pub fn run(command: Command) -> Outcome {
    let Command::PlayCourse(args) = command;
    let course = Course::open(&args.course)?;
    let holes: Vec<i64> = if args.holes.is_empty() {
        course.data().holes.iter().map(|hole| hole.number).collect()
    } else {
        args.holes
    };
    let request = RoundRequest::on_date(args.day, 2026, 7, 10, 9.0 * 3600.0);
    let day = PlayedDay::requested(&course, &request)
        .map_err(|error| format!("day {} gives no round: {error}", args.day))?;
    let mut out = String::new();
    let mut failed = 0;
    for number in holes {
        // The scripted golfer's caddie plans through the physics, at Easy.
        let mut setup = day.setup(&course, number, args.day);
        setup.settings.info_mode = Mode::Easy;
        let record = HoleRecord::begin(setup, HoleRecord::agent_driver("golf play-course"));
        let played = Hole::resume_in(course.clone(), &record.to_bytes()?, Some(day.round()))
            .map_err(|error| error.to_string())
            .and_then(|mut hole| policy::play(&mut hole, Mode::Easy, Hands::Exact));
        match played {
            Ok(played) if played.holed => {
                let _ = writeln!(
                    out,
                    "hole {number}: {} strokes, {} unplayable",
                    played.score.strokes, played.unplayable
                );
            }
            Ok(played) => {
                failed += 1;
                let _ = writeln!(
                    out,
                    "hole {number}: capped at {} strokes, {} unplayable",
                    played.score.strokes, played.unplayable
                );
            }
            Err(error) => {
                failed += 1;
                let _ = writeln!(out, "hole {number}: not played out ({error})");
            }
        }
    }
    print!("{out}");
    if failed > 0 {
        return Err(format!("{failed} holes not played out").into());
    }
    Ok(())
}
