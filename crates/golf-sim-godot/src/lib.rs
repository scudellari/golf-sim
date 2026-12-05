//! The Godot 4.7 binding of the golf-sim core. `GolfSession` plays a hole, a round or the range
//! from the game's stamped commands, and `GolfCourse` answers a view's queries about a course.
//! Both convert the core's own values to Godot values and name no class of any game. Every call
//! runs on Godot's main thread.

use godot::prelude::*;

mod convert;
mod course;
mod log;
mod session;
mod view;

pub use course::GolfCourse;
pub use session::GolfSession;

struct GolfSim;

#[gdextension]
unsafe impl ExtensionLibrary for GolfSim {
    fn on_stage_init(stage: InitStage) {
        if stage == InitStage::Scene {
            log::install();
        }
    }
}
