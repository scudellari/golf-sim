//! The console's views as dictionaries, field for field under the core's names. An enum the core
//! keeps in the reference's order is its index there, and the caddie level is the reference's
//! `info_level` (Easy 0, Caddie 1, Tour 2), as a profile writes it. A shot report and a card
//! stroke take the protocol's form, whose enums are names.

use godot::prelude::*;
use golf_sim::{
    console::{
        Event,
        view::{ConsoleView, HoleView, HudView, LoopView, ReliefView, RoundView},
    },
    physics::{tunables::SAMPLE_INTERVAL_S, values::ShotResult},
    range::{
        layout::{Area, RangeLayout, Rect, Station},
        view::{Mark, OptionView, RangeSessionView, RangeView},
    },
    swing::scheme::cue::Step as CueStep,
};

use crate::convert::{doubles3, fields, points2, points3, serialized};

pub(crate) fn console(view: &ConsoleView) -> VarDictionary {
    fields! {
        "stroke" => stroke(&view.stroke).to_variant(),
        "planning" => view.planning,
        "hole" => hole(&view.hole).to_variant(),
        "round" => view.round.as_ref().map(|round| round_view(round).to_variant()),
    }
}

pub(crate) fn range(view: &RangeSessionView) -> VarDictionary {
    fields! {
        "stroke" => stroke(&view.stroke).to_variant(),
        "range" => range_view(&view.range).to_variant(),
    }
}

pub(crate) fn events(events: &[Event]) -> VarArray {
    events.iter().map(|each| event(each).to_variant()).collect()
}

pub(crate) fn event(event: &Event) -> VarDictionary {
    fields! {
        "kind" => event.kind as i64,
        "time_usec" => event.time_usec,
        "phase" => event.phase as i64,
        "report" => event.report.as_ref().map(serialized),
        "timing" => event.timing.as_ref().map(|timing| fields! {
            "swing_usec" => timing.swing_usec,
            "gaps" => timing.gaps.iter().map(|gap| fields! {
                "name" => gap.name,
                "measured_ms" => gap.measured_ms,
                "target_ms" => gap.target_ms,
            }.to_variant()).collect::<VarArray>().to_variant(),
        }.to_variant()),
    }
}

/// A timing cue's inputs, each with its lane, its edge, its checkpoint, its due gap and when it
/// was heard.
fn cue_steps(steps: &[CueStep]) -> Variant {
    steps
        .iter()
        .map(|step| {
            fields! {
                "lane" => step.lane,
                "name" => step.name,
                "edge_up" => step.edge_up,
                "checkpoint_id" => step.checkpoint_id,
                "after_usec" => step.after_usec,
                "heard_usec" => step.heard_usec,
            }
            .to_variant()
        })
        .collect::<VarArray>()
        .to_variant()
}

/// A stroke's flight and roll. A view finds the ball at a time by interpolating `positions`
/// over `times`, as the core's `position_at` does. Each `_xyz` field holds the same points as
/// the core's doubles, for a view that fits curves finer than single precision. Consecutive
/// `times` are at most `sample_interval_s` apart.
pub(crate) fn shot(shot: &ShotResult) -> VarDictionary {
    fields! {
        "sample_interval_s" => SAMPLE_INTERVAL_S,
        "launch" => shot.launch.map(|launch| fields! {
            "position" => launch.position,
            "velocity" => launch.velocity,
            "spin" => launch.spin,
            "aim" => launch.aim,
        }.to_variant()),
        "times" => shot.times.iter().copied().collect::<PackedFloat64Array>().to_variant(),
        "positions" => points3(&shot.positions).to_variant(),
        "positions_xyz" => doubles3(&shot.positions).to_variant(),
        "events" => shot.events.iter().map(|event| fields! {
            "kind" => event.kind as i64,
            "time_s" => event.time_s,
            "position" => event.position,
            "position_xyz" => doubles3(&[event.position]).to_variant(),
            "velocity" => event.velocity,
            "spin" => event.spin,
            "surface" => event.surface as i64,
            "zone" => event.zone as i64,
        }.to_variant()).collect::<Vec<_>>(),
        "touchdowns" => shot.touchdowns.iter().map(|touchdown| fields! {
            "time_s" => touchdown.time_s,
            "position" => touchdown.position,
            "position_xyz" => doubles3(&[touchdown.position]).to_variant(),
            "contact_point" => touchdown.contact_point,
            "velocity" => touchdown.velocity,
            "depth_m" => touchdown.depth_m,
            "surface" => touchdown.surface as i64,
        }.to_variant()).collect::<Vec<_>>(),
        "end_reason" => shot.end_reason as i64,
        "rest_position" => shot.rest_position,
        "rest_surface" => shot.rest_surface as i64,
        "embedded" => shot.embedded,
    }
}

fn stroke(view: &LoopView) -> VarDictionary {
    let address = &view.address;
    let setup = &address.address;
    let footprint = &view.footprint;
    fields! {
        "phase" => view.phase as i64,
        "address" => fields! {
            "club" => address.club.name(),
            "address" => fields! {
                "stance_open_rad" => setup.stance_open_rad,
                "ball_forward_m" => setup.ball_forward_m,
                "face_open_rad" => setup.face_open_rad,
                "hands_forward_rad" => setup.hands_forward_rad,
                "grip_down_m" => setup.grip_down_m,
                "swing_length" => setup.swing_length,
                "tee_height_m" => setup.tee_height_m,
                "clamped" => setup.clamped.iter().map(|&setting| setting as i64).collect::<Vec<_>>(),
            }.to_variant(),
            "slot" => address.slot,
            "shape" => address.shape,
            "height" => address.height,
            "aim_offset_rad" => address.aim_offset_rad,
            "teed" => address.teed,
            "flagstick_in" => address.flagstick_in,
            "slope_along_rad" => address.slope_along_rad,
            "slope_across_rad" => address.slope_across_rad,
            "ball_sits_m" => address.ball_sits_m,
        }.to_variant(),
        "aim" => view.aim,
        "aim_point" => view.aim_point,
        "target" => view.target,
        "ball_position" => view.ball_position,
        "footprint" => fields! {
            "lead_foot_m" => footprint.lead_foot_m,
            "trail_foot_m" => footprint.trail_foot_m,
            "club_entry_m" => footprint.club_entry_m,
        }.to_variant(),
        "meter" => view.meter.as_ref().map(|meter| fields! {
            "phase" => meter.phase as i64,
            "target_power" => meter.target_power,
            "power_cap" => meter.power_cap,
            "meter_rate_per_s" => meter.meter_rate_per_s,
            "meter" => meter.meter,
            "ring_s" => meter.ring_s,
            "ring_min_s" => meter.ring_min_s,
            "ring_max_s" => meter.ring_max_s,
            "window_early_s" => meter.window_early_s,
            "window_late_s" => meter.window_late_s,
            "timeout_after_s" => meter.timeout_after_s,
            "since_power_s" => meter.since_power_s,
            "since_impact_s" => meter.since_impact_s,
            "club_speed_mps" => meter.club_speed_mps,
            "has_reticle" => meter.has_reticle,
            "reticle_m" => meter.reticle_m,
            "timing_error_s" => meter.timing_error_s,
            "timed_out" => meter.timed_out,
        }.to_variant()),
        "hud" => hud(&view.hud).to_variant(),
        "playback" => view.playback.as_ref().map(|playback| fields! {
            "time_s" => playback.time_s,
            "ball" => playback.ball,
            "landed" => playback.landed,
            "at_rest" => playback.at_rest,
            "rest_s" => playback.rest_s,
            "holed" => playback.holed,
            "rest_sits_m" => playback.rest_sits_m.unwrap_or(f64::NAN),
        }.to_variant()),
        "report" => view.report.as_ref().map(serialized),
        "report_landed" => view.report_landed,
        "report_final" => view.report_final,
        "practising" => view.practising,
        "demo_line" => view.demo_line.as_str(),
        "swing_panel" => view.swing_panel.as_ref().map(|panel| fields! {
            "hint" => panel.hint.as_str(),
            "note" => panel.note.as_str(),
            "lanes" => panel.lanes.iter().map(|lane| fields! {
                "label" => lane.label.as_str(),
                "held" => lane.held,
                "down_usec" => lane.down_usec,
                "up_usec" => lane.up_usec,
                "target" => lane.target.map(|target| fields! {
                    "from_usec" => target.from_usec,
                    "to_usec" => target.to_usec,
                    "at_usec" => target.at_usec,
                }.to_variant()),
                "target_on_press" => lane.target_on_press,
                "checkpoint_id" => lane.checkpoint_id.as_str(),
            }.to_variant()).collect::<VarArray>().to_variant(),
            "pendulum" => panel.pendulum.as_ref().map(|pendulum| fields! {
                "arm_rad" => pendulum.arm_rad,
                "club_rad" => pendulum.club_rad,
                "holding" => pendulum.holding,
                "top_rad" => pendulum.top_rad,
                "target_release_rad" => pendulum.target_release_rad,
                "reach_rad" => pendulum.reach_rad,
                "trail" => pendulum.trail.iter().map(|&[arm, club]| Vector2::new(arm as f32, club as f32)).collect::<PackedVector2Array>().to_variant(),
            }.to_variant()),
            "guide" => panel.guide,
            "at_usec" => panel.at_usec,
        }.to_variant()),
        "swing_cue" => view.swing_cue.as_ref().map(|cue| fields! {
            "known_usec" => cue.known_usec,
            "beat_usec" => cue.beat_usec,
            "wind" => cue_steps(&cue.wind),
            "steps" => cue_steps(&cue.steps),
            "rhythm" => cue.rhythm,
        }.to_variant()),
        "swing_listen" => fields! {
            "stamps" => view.swing_listen.stamps,
            "lanes" => view.swing_listen.lanes.iter().map(|&lane| GString::from(lane)).collect::<PackedStringArray>().to_variant(),
            "buttons" => view.swing_listen.buttons.iter().map(|&button| button as i32).collect::<PackedInt32Array>().to_variant(),
            "pointer" => view.swing_listen.pointer,
            "capture" => view.swing_listen.capture,
        }.to_variant(),
    }
}

fn hud(hud: &HudView) -> VarDictionary {
    fields! {
        "mode" => hud.mode.level(),
        "bag_index" => hud.bag_index,
        "face_half_width_m" => hud.face_half_width_m,
        "face_height_m" => hud.face_height_m,
        "face_is_wood" => hud.face_is_wood,
        "putting" => hud.putting,
        "wind_mph" => hud.wind_mph,
        "felt_wind_mps" => hud.felt_wind_mps,
        "flag_wind_mps" => hud.flag_wind_mps,
        "target_distance_m" => hud.target_distance_m,
        "plays_like_m" => hud.plays_like_m,
        "nominal_carry_m" => hud.nominal_carry_m,
        "stock_carry_m" => hud.stock_carry_m,
        "aim_distance_m" => hud.aim_distance_m,
        "range_distance_m" => hud.range_distance_m,
        "range_rise_m" => hud.range_rise_m,
        "range_plays_like_m" => hud.range_plays_like_m,
        "nominal_roll_m" => hud.nominal_roll_m,
        "putt_line" => points3(&hud.putt_line).to_variant(),
    }
}

fn hole(hole: &HoleView) -> VarDictionary {
    fields! {
        "number" => hole.number,
        "par" => hole.par,
        "length_yd" => hole.length_yd,
        "stroke" => hole.stroke,
        "strokes" => hole.strokes,
        "penalties" => hole.penalties,
        "provisional" => hole.provisional,
        "pin" => hole.pin,
        "on_green" => hole.on_green,
        "on_tee" => hole.on_tee,
        "tee_offset" => hole.tee_offset,
        "landing" => hole.landing,
        "prompt" => hole.prompt as i64,
        "selected_option" => hole.selected_option,
        "relief_menu" => hole.relief_menu,
        "relief_available" => hole.relief_available,
        "relief" => hole.relief.as_ref().map(|relief| relief_view(relief).to_variant()),
        "card" => hole.card.iter().map(serialized).collect::<Vec<_>>(),
    }
}

fn relief_view(relief: &ReliefView) -> VarDictionary {
    fields! {
        "reference" => relief.reference,
        "original" => relief.original,
        "hole" => relief.hole,
        "on_line" => relief.on_line,
        "reach_m" => relief.reach_m,
        "outline" => points2(&relief.outline).to_variant(),
        "spots" => points3(&relief.spots).to_variant(),
        "selected" => relief.selected,
    }
}

fn round_view(round: &RoundView) -> VarDictionary {
    let columns = round
        .columns
        .iter()
        .map(|column| {
            fields! {
                "hole" => column.hole,
                "par" => column.par,
                "yards" => column.yards,
                "strokes" => column.strokes,
                "putts" => column.putts,
                "penalties" => column.penalties,
                "to_par" => column.to_par,
                "picked_up" => column.picked_up,
                "ended" => column.ended,
                "current" => column.current,
            }
            .to_variant()
        })
        .collect::<Vec<_>>();
    fields! {
        "columns" => columns,
        "pick_up_enabled" => round.pick_up_enabled,
        "pick_up_offer" => round.pick_up_offer,
        "walk" => round.walk.map(|walk| fields! {
            "length_m" => walk.length_m,
            "time_s" => walk.time_s,
        }.to_variant()),
        "done" => round.done,
    }
}

/// The range's view without its layout, which stays fixed for a session: `layout()` gives it.
fn range_view(range: &RangeView) -> VarDictionary {
    fields! {
        "revision" => range.revision,
        "station" => range.station,
        "target" => range.target,
        "options" => range.options.iter().map(|option| option_view(option).to_variant()).collect::<Vec<_>>(),
        "pad_centre" => range.pad_centre,
        "pad_uphill" => range.pad_uphill,
        "pad_grade" => range.pad_grade,
        "pad_half_m" => range.pad_half_m,
        "pad_cells" => range.pad_cells,
        "pad_heights" => range.pad_heights.iter().copied().collect::<PackedFloat64Array>().to_variant(),
        "pad_surfaces" => range.pad_surfaces.iter().map(|&surface| surface as i64).collect::<Vec<_>>(),
        "lie_surface" => range.lie_surface as i64,
        "lie_patch_half_m" => range.lie_patch_half_m,
        "history" => range.history.iter().map(|mark| mark_view(mark).to_variant()).collect::<Vec<_>>(),
        "count" => range.count,
        "mean_carry_m" => range.mean_carry_m,
        "mean_offline_m" => range.mean_offline_m,
        "sd_carry_m" => range.sd_carry_m,
        "sd_offline_m" => range.sd_offline_m,
        "stats_label" => range.stats_label.clone(),
    }
}

fn option_view(option: &OptionView) -> VarDictionary {
    fields! {
        "option" => option.option as i64,
        "label" => option.label,
        "choices" => option.choices.clone(),
        "choice" => option.choice,
        "applies" => option.applies,
    }
}

fn mark_view(mark: &Mark) -> VarDictionary {
    fields! {
        "carry" => mark.carry,
        "rest" => mark.rest,
        "landing_point" => mark.landing_point,
        "rest_point" => mark.rest_point,
        "club" => mark.club.name(),
        "style_id" => mark.style_id,
        "quality" => mark.quality,
        "counted" => mark.counted,
    }
}

pub(crate) fn layout(layout: &RangeLayout) -> VarDictionary {
    fields! {
        "field" => rect(layout.field).to_variant(),
        "areas" => layout.areas.iter().map(|area| area_view(area).to_variant()).collect::<Vec<_>>(),
        "stations" => layout.stations.iter().map(|station| station_view(station).to_variant()).collect::<Vec<_>>(),
        "cup" => layout.cup,
        "marker_positions" => points3(&layout.marker_positions).to_variant(),
        "marker_yards" => layout.marker_yards.clone(),
    }
}

fn rect(rect: Rect) -> VarDictionary {
    fields! {
        "position" => rect.position,
        "size" => rect.size,
    }
}

fn area_view(area: &Area) -> VarDictionary {
    fields! {
        "surface" => area.surface as i64,
        "rect" => rect(area.rect).to_variant(),
    }
}

fn station_view(station: &Station) -> VarDictionary {
    fields! {
        "name" => station.name,
        "spots" => points3(&station.spots).to_variant(),
        "targets" => points3(&station.targets).to_variant(),
        "target_labels" => station.target_labels.clone(),
        "default_target" => station.default_target,
        "lies" => station.lies.clone(),
        "lie_follows_club" => station.lie_follows_club,
        "stances" => station.stances,
        "default_club" => station.default_club.name(),
        "plays_to_cup" => station.plays_to_cup,
    }
}
