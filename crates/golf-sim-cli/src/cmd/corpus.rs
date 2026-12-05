use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use golf_sim_testkit::corpus::{FixtureRun, rebuild_precision};

use super::Outcome;

#[derive(Subcommand)]
pub enum Command {
    /// Compare the core with recorded reference fixtures.
    ///
    /// Keep companion fixtures in their corpus directories beside the input layer.
    /// Hole advice and observation use records/holes. Hole records use rules/transitions.
    Corpus(CorpusArgs),
}

#[derive(Args)]
pub struct CorpusArgs {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Check a fixture against a layer's tolerances.
    Check {
        fixture: PathBuf,
        #[arg(long)]
        layer: Option<String>,
        /// Course bundle directory or parent of course bundles. May be repeated.
        #[arg(long)]
        course_dir: Vec<PathBuf>,
        /// Check every case as local data: a real-course recording, whose hole records are
        /// checked stroke by stroke.
        #[arg(long)]
        local: bool,
    },
    /// Report numeric drift and discrete differences in a fixture.
    Drift {
        fixture: PathBuf,
        #[arg(long)]
        layer: Option<String>,
        /// Course bundle directory or parent of course bundles. May be repeated.
        #[arg(long)]
        course_dir: Vec<PathBuf>,
    },
    /// Rebuild precision departures for the supplied fixtures using their replay proofs.
    Precision {
        #[arg(required = true)]
        fixtures: Vec<PathBuf>,
        #[arg(long)]
        layer: Option<String>,
        /// Course bundle directory or parent of course bundles. May be repeated.
        #[arg(long)]
        course_dir: Vec<PathBuf>,
        /// Replace the rules for these fixture keys in an existing departures file.
        #[arg(long, value_name = "DEPARTURES.TOML")]
        write: Option<PathBuf>,
    },
}

pub fn run(command: Command) -> Outcome {
    match command {
        Command::Corpus(args) => match args.action {
            Action::Check {
                fixture,
                layer,
                course_dir,
                local,
            } => {
                print!("{}", open(&fixture, layer, &course_dir, local)?.check()?);
                Ok(())
            }
            Action::Precision {
                fixtures,
                layer,
                course_dir,
                write,
            } => {
                print!(
                    "{}",
                    rebuild_precision(&fixtures, layer.as_deref(), &course_dir, write.as_deref())?
                );
                Ok(())
            }
            Action::Drift {
                fixture,
                layer,
                course_dir,
            } => {
                print!(
                    "{}",
                    FixtureRun::read(&fixture, layer.as_deref(), &course_dir)?.drift()?
                );
                Ok(())
            }
        },
    }
}

fn open(
    fixture: &Path,
    layer: Option<String>,
    course_dir: &[PathBuf],
    local: bool,
) -> Result<FixtureRun, Box<dyn std::error::Error>> {
    let run = FixtureRun::read(fixture, layer.as_deref(), course_dir)?;
    Ok(if local { run.as_local() } else { run })
}
