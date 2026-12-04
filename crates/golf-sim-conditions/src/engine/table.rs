//! The pass table of conditions stage v1a: every step of round generation in the order it runs,
//! causes before effects, each row from its pass module's `pass()`.

use super::{
    engine::Pass,
    passes::{
        bunker_sand, calendar, firmness, green_speed, history, maintenance, moisture,
        pins_and_tees, repair, rough, temporary_water, timeline, wear, weather_pattern,
    },
};

pub fn table() -> Vec<Pass> {
    vec![
        calendar::pass(),
        weather_pattern::pass(),
        history::pass(),
        timeline::pass(),
        maintenance::pass(),
        rough::pass(),
        moisture::pass(),
        firmness::pass(),
        green_speed::pass(),
        temporary_water::pass(),
        repair::pass(),
        bunker_sand::pass(),
        pins_and_tees::pass(),
        wear::pass(),
    ]
}
