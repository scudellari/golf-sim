//! Pass 5, the maintenance setup: everyday or tournament, from the course's maintenance profile
//! and its irrigation. The green speed the greens are cut for, the mowing heights, the water each
//! night, and how long ago the divots were filled and the rough was cut.

use golf_sim_base::{Real, num::lerpf, variant::single};
use golf_sim_course::course::{Course, MaintenanceSetup};

use crate::{
    engine::{context::Context, engine::Pass},
    layers::{Scope, Setup, Singles},
    request::SetupChoice,
};

pub const ID: &str = "maintenance";
const EVERYDAY: &str = "everyday";
const TOURNAMENT: &str = "tournament";
/// The share of open rounds that find the course set up for a tournament.
const TOURNAMENT_CHANCE: Real = 0.15;
/// The rough is cut once in this many days.
const ROUGH_MOWN_EVERY_DAYS: i64 = 7;
const FALLBACK_SPEED_M: [Real; 2] = [2.9, 3.2];

pub fn pass() -> Pass {
    Pass {
        id: ID.into(),
        scope: Scope::Round,
        reads: Vec::new(),
        writes: vec!["setup".into()],
        run: Box::new(run),
        safe: Some(Box::new(safe)),
    }
}

pub fn run(ctx: &mut Context<'_, '_>) {
    let chance = ctx.stream.next_float();
    let has_tournament = ctx.course.data().maintenance.tournament.is_some();
    let id = match ctx.request.setup {
        SetupChoice::Tournament => TOURNAMENT,
        SetupChoice::Any if chance < TOURNAMENT_CHANCE && has_tournament => TOURNAMENT,
        SetupChoice::Any | SetupChoice::Everyday => EVERYDAY,
    };
    let speed = ctx.stream.next_float();
    let divots = ctx.stream.next_float();
    let rough = ctx.stream.next_float();
    let setup = setup(ctx.course, id, speed, divots, rough);
    ctx.write("setup", &setup);
}

/// The slowest speed of the setup's range, with every job just done. The setup is the one the
/// request fixes, or the everyday one.
pub fn safe(ctx: &mut Context<'_, '_>) {
    let id = if ctx.request.setup == SetupChoice::Tournament {
        TOURNAMENT
    } else {
        EVERYDAY
    };
    let setup = setup(ctx.course, id, 0.0, 0.0, 0.0);
    ctx.write("setup", &setup);
}

fn profile<'a>(course: &'a Course, id: &str) -> Option<&'a MaintenanceSetup> {
    let maintenance = &course.data().maintenance;
    if id == TOURNAMENT {
        maintenance.tournament.as_ref()
    } else {
        maintenance.everyday.as_ref()
    }
}

fn setup(course: &Course, id: &str, speed_draw: Real, divot_draw: Real, rough_draw: Real) -> Setup {
    let profile = profile(course, id);
    let speeds = profile
        .and_then(|p| p.green_speed_m)
        .unwrap_or(FALLBACK_SPEED_M);
    let every = if profile
        .and_then(|p| p.divot_repair.as_deref())
        .is_some_and(|text| text.starts_with("daily"))
    {
        1
    } else {
        7
    };
    let data = course.data();
    // The last zone that names a material sets its water.
    let watered = |material: &str| {
        data.irrigation
            .zones
            .iter()
            .rev()
            .find(|zone| zone.materials.iter().any(|m| m == material))
            .map_or(0.0, |zone| {
                zone.mm_per_night.get(id).copied().unwrap_or(0.0)
            })
    };
    let mowing = profile.map(|p| &p.mowing_mm);
    let schedule = data.irrigation.schedule.as_ref();
    Setup {
        id: id.into(),
        green_speed_m: lerpf(speeds[0], speeds[1], speed_draw),
        greens_rolled: profile.and_then(|p| p.greens_rolled).unwrap_or(false),
        greens_cut_hour: 6,
        mown_m: Singles(
            data.materials
                .iter()
                .map(|m| single(mowing.map_or(-1.0, |table| mown_m(table, &m.id))))
                .collect(),
        ),
        irrigation_mm: Singles(
            data.materials
                .iter()
                .map(|m| single(watered(&m.id)))
                .collect(),
        ),
        irrigation_replaces: profile
            .and_then(|p| p.irrigation_et_replaced)
            .unwrap_or(0.7),
        irrigation_start_s: clock_s(schedule.and_then(|s| s.start.as_deref()).unwrap_or("02:00")),
        irrigation_end_s: clock_s(schedule.and_then(|s| s.end.as_deref()).unwrap_or("05:00")),
        divot_repair_every_days: every,
        days_since_divot_repair: (divot_draw * every as Real) as i64,
        days_since_rough_mown: (rough_draw * ROUGH_MOWN_EVERY_DAYS as Real) as i64,
        bunkers_hand_raked: profile
            .and_then(|p| p.bunker_raking.as_deref())
            .is_some_and(|text| text.contains("hand")),
    }
}

/// The mowing height of a material: the row of the profile's table that names it, or that its id
/// extends, as `rough_low` extends `rough`. -1 for a material the table does not mow.
fn mown_m(mowing: &std::collections::BTreeMap<String, Real>, material_id: &str) -> Real {
    let mut best: Option<(&str, Real)> = None;
    for (key, mm) in mowing {
        let matches = material_id == key || material_id.starts_with(&format!("{key}_"));
        if matches && best.is_none_or(|(chosen, _)| key.len() > chosen.len()) {
            best = Some((key, *mm));
        }
    }
    best.map_or(-1.0, |(_, mm)| mm / 1000.0)
}

fn clock_s(text: &str) -> Real {
    let mut parts = text.split(':');
    let number = |part: Option<&str>| {
        part.and_then(|p| p.trim().parse::<Real>().ok())
            .unwrap_or(0.0)
    };
    let hours = number(parts.next());
    let minutes = parts.next().map(|m| number(Some(m)) * 60.0).unwrap_or(0.0);
    hours * 3600.0 + minutes
}
