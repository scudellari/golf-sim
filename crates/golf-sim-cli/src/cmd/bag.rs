use clap::{Args, Subcommand};
use golf_sim::{
    physics::tunables::VERSION as SIM_VERSION, stroke::tuning::VERSION as TUNING_VERSION,
    tools::bag,
};

use super::Outcome;

#[derive(Subcommand)]
pub enum Command {
    /// Print the default golfer's nominal Stock delivery and flight beside the reference bag.
    Bag(BagArgs),
}

#[derive(Args)]
pub struct BagArgs {}

pub fn run(command: Command) -> Outcome {
    match command {
        Command::Bag(_) => {
            print!("{}", text());
            Ok(())
        }
    }
}

fn text() -> String {
    let mut out = format!(
        "Stroke tuning {TUNING_VERSION}, GolfSim {SIM_VERSION}, {:.0} m altitude, 15 C, calm, firmness 0.5\n",
        bag::ALTITUDE_M
    );
    out += "Club    Club mph  Attack°   Loft°  Face-path°  Toe mm   Up mm  Ball mph  Launch°  Spin rpm  Apex yd  Land°  Carry yd  Total yd  Ref yd\n";
    for r in bag::rows() {
        out += &format!(
            "{:<7} {:8.1} {:8.1} {:7.1} {:11.2} {:7.1} {:7.1} {:9.1} {:8.1} {:9.0} {:8.1} {:6.1} {:9.1} {:9.1} {:7}\n",
            r.club.name(),
            r.club_mph,
            r.attack_deg,
            r.dynamic_loft_deg,
            r.face_to_path_deg,
            r.strike_toe_mm,
            r.strike_up_mm,
            r.ball_mph,
            r.launch_deg,
            r.spin_rpm,
            r.apex_yd,
            r.land_deg,
            r.carry_yd,
            r.total_yd,
            r.reference_yd
        );
    }
    out
}
