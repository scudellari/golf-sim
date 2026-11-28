use golf_sim_base::variant::{Dict, Variant};

use super::Runner;

type Result<T = ()> = std::result::Result<T, String>;

#[derive(Clone, Copy)]
enum Field<'a> {
    Array(&'a str),
    Boolean(&'a str),
    Dictionary(&'a str),
    Float32Array(&'a str),
    Float(&'a str),
    Integer(&'a str),
    NullableDictionary(&'a str),
    NullableVector2(&'a str),
    Number(&'a str),
    OptionalArray(&'a str),
    OptionalDictionary(&'a str),
    OptionalNumber(&'a str),
    OptionalString(&'a str),
    Polygon(&'a str),
    Text(&'a str),
    Vector2(&'a str),
    Vector3(&'a str),
    Vector4(&'a str),
}

use Field::*;

fn check(dict: &Dict, prefix: &str, fields: &[Field<'_>]) -> Result {
    for &field in fields {
        let (name, kind, optional) = match field {
            Array(name) => (name, "array", false),
            Boolean(name) => (name, "boolean", false),
            Dictionary(name) => (name, "dictionary", false),
            Float(name) => (name, "float", false),
            Float32Array(name) => (name, "packed float array", false),
            Integer(name) => (name, "integer", false),
            NullableVector2(name) => (name, "Vector2 or Nil", false),
            NullableDictionary(name) => (name, "dictionary or Nil", false),
            Number(name) => (name, "number", false),
            OptionalArray(name) => (name, "array", true),
            OptionalDictionary(name) => (name, "dictionary", true),
            OptionalNumber(name) => (name, "number", true),
            OptionalString(name) => (name, "string", true),
            Polygon(name) => (name, "packed polygon", false),
            Text(name) => (name, "string", false),
            Vector2(name) => (name, "Vector2", false),
            Vector3(name) => (name, "Vector3", false),
            Vector4(name) => (name, "Vector4", false),
        };
        let Some(value) = dict.get(name) else {
            if optional {
                continue;
            }
            return Err(format!("{prefix}{name}: missing"));
        };
        let valid = match field {
            Array(_) | OptionalArray(_) => matches!(value, Variant::Array(_)),
            Boolean(_) => matches!(value, Variant::Bool(_)),
            Dictionary(_) | OptionalDictionary(_) => matches!(value, Variant::Dict(_)),
            Float(_) => matches!(value, Variant::Float(_)),
            Float32Array(_) => matches!(value, Variant::PackedFloat32Array(_)),
            Integer(_) => matches!(value, Variant::Int(_)),
            NullableVector2(_) => matches!(value, Variant::Vector2(_) | Variant::Nil),
            NullableDictionary(_) => matches!(value, Variant::Dict(_) | Variant::Nil),
            Number(_) | OptionalNumber(_) => matches!(value, Variant::Float(_) | Variant::Int(_)),
            Polygon(_) => matches!(value, Variant::PackedVector2Array(_)),
            Text(_) | OptionalString(_) => value.as_str().is_some(),
            Vector2(_) => matches!(value, Variant::Vector2(_)),
            Vector3(_) => matches!(value, Variant::Vector3(_)),
            Vector4(_) => matches!(value, Variant::Vector4(_)),
        };
        if !valid {
            return Err(format!("{prefix}{name}: expected {kind}"));
        }
    }
    Ok(())
}

pub(super) fn validate(runner: Runner, case: &Dict) -> Result {
    if !matches!(
        runner,
        Runner::CourseGrids
            | Runner::CourseQueries
            | Runner::PhysicsContact
            | Runner::PhysicsFlight
            | Runner::PhysicsImpact
            | Runner::PhysicsValues
            | Runner::RulesRelief
            | Runner::RulesTransitions
            | Runner::StrokeDelivery
            | Runner::SwingStreams
            | Runner::WorldConstant
    ) {
        return Ok(());
    }
    let call = case
        .get("call")
        .and_then(Variant::as_str)
        .ok_or("call: expected string")?;
    let input = case
        .get("input")
        .and_then(Variant::as_dict)
        .ok_or("input: expected dictionary")?;
    let output = case.get("output").ok_or("output: missing")?;
    let fields: &[Field<'_>] = match (runner, call) {
        (Runner::CourseGrids, "ground_split_at" | "material_index_at") => &[Vector2("p")],
        (Runner::CourseGrids, "height_at" | "material_at" | "normal_at") => &[Vector3("position")],
        (Runner::CourseQueries, "canopy_density" | "zone_at") => &[Vector3("position")],
        (Runner::CourseQueries, "ground_at") => &[Vector2("p")],
        (Runner::CourseQueries, "legal.area_at") => {
            &[Polygon("green"), Vector3("point"), Polygon("tee")]
        }
        (Runner::CourseQueries, "legal.bunker_at") => &[Vector3("point")],
        (Runner::CourseQueries, "legal.in_lost_ball_zone") => &[Vector3("centre")],
        (Runner::CourseQueries, "legal.out_of_bounds") => &[Vector3("centre"), Number("radius_m")],
        (Runner::CourseQueries, "legal.penalty_area.edge_near") => {
            &[Polygon("outline"), Vector2("point")]
        }
        (Runner::CourseQueries, "legal.penalty_at") => &[Vector3("point"), Number("radius_m")],
        (Runner::CourseQueries, "obstacle_hit") => {
            &[Vector3("from"), Float("radius"), Vector3("to")]
        }
        (Runner::CourseQueries, "ray_hit") => {
            &[Vector3("direction"), Float("max_m"), Vector3("origin")]
        }
        (Runner::CourseQueries, "stance.centre_m") => &[
            Vector2("club_entry_m"),
            Vector2("lead_foot_m"),
            Vector2("trail_foot_m"),
        ],
        (Runner::CourseQueries, "stance.to_world") => {
            &[Vector3("aim"), Vector3("ball"), Vector2("point_m")]
        }
        (Runner::CourseQueries, "zone_map.crossings") => {
            &[Vector3("from"), Integer("from_zone"), Vector3("to")]
        }
        (Runner::PhysicsContact, "cup_contact.crosses_rim_height") => &[
            Number("centre_height"),
            Vector3("cup"),
            Vector3("from"),
            Vector3("to"),
        ],
        (Runner::PhysicsContact, "cup_contact.putt_capture_speed") => &[Number("lateral")],
        (Runner::PhysicsContact, "cup_contact.rim_crossing") => {
            &[Vector3("cup"), Vector3("from"), Vector3("to")]
        }
        (Runner::PhysicsContact, "cup_contact.rim_hit") => &[
            Vector3("cup"),
            Vector3("from"),
            Number("radius"),
            Vector3("to"),
        ],
        (Runner::PhysicsContact, "cup_contact.within") => {
            &[Vector3("cup"), Vector3("p"), Number("radius")]
        }
        (Runner::PhysicsContact, "ground_roll.air_drag") => &[
            Dictionary("air"),
            Dictionary("ball"),
            Vector3("spin"),
            Vector3("velocity"),
        ],
        (Runner::PhysicsContact, "ground_roll.gravity_along") => &[Vector3("n")],
        (Runner::PhysicsContact, "ground_roll.resistance") => &[
            Dictionary("ground"),
            OptionalArray("ground_reads"),
            Number("speed"),
            OptionalDictionary("terrain"),
        ],
        (Runner::PhysicsContact, "ground_roll.step") => &[
            Dictionary("air"),
            Dictionary("ball"),
            Number("dt"),
            Dictionary("ground"),
            OptionalArray("ground_reads"),
            Dictionary("s"),
            OptionalDictionary("terrain"),
        ],
        (Runner::PhysicsContact, "solid_sweep.cylinder") => &[
            Number("ball_radius"),
            Vector3("base"),
            Vector3("from"),
            Number("height"),
            Integer("kind"),
            Number("radius"),
            Vector3("to"),
        ],
        (Runner::PhysicsContact, "turf_bounce.crater_angle") => &[
            Dictionary("ground"),
            OptionalArray("ground_reads"),
            Number("incidence_rad"),
            Number("normal_speed"),
            Number("speed"),
            OptionalDictionary("terrain"),
        ],
        (Runner::PhysicsContact, "turf_bounce.impact") => &[
            Dictionary("ball"),
            Dictionary("ground"),
            OptionalArray("ground_reads"),
            Vector3("spin"),
            OptionalDictionary("terrain"),
            Vector3("velocity"),
        ],
        (Runner::PhysicsContact, "turf_bounce.pitch_depth" | "turf_bounce.restitution") => &[
            Dictionary("ground"),
            OptionalArray("ground_reads"),
            Number("normal_speed"),
            OptionalDictionary("terrain"),
        ],
        (Runner::PhysicsFlight, "aero.coefficients" | "aero.drag") => &[Number("re"), Number("s")],
        (Runner::PhysicsFlight, "aero.lift") => &[Number("s")],
        (Runner::PhysicsFlight, "atmosphere.density" | "atmosphere.viscosity") => {
            &[Dictionary("air")]
        }
        (Runner::PhysicsFlight, "atmosphere.isa_pressure_pa") => &[Number("altitude_m")],
        (Runner::PhysicsFlight, "atmosphere.saturation_vapor_pressure_pa") => {
            &[Number("temperature_c")]
        }
        (Runner::PhysicsFlight, "atmosphere.valid") => &[NullableDictionary("air")],
        (Runner::PhysicsFlight, "atmosphere.wind_at") => &[Dictionary("air"), Number("height_m")],
        (Runner::PhysicsFlight, "ball_flight.Air.update") => &[
            Number("foliage"),
            Number("height"),
            Dictionary("sample"),
            Dictionary("self"),
        ],
        (Runner::PhysicsFlight, "ball_flight.acceleration") => &[
            Dictionary("air"),
            Dictionary("ball"),
            Vector3("spin"),
            Vector3("velocity"),
        ],
        (Runner::PhysicsFlight, "ball_flight.decay_spin") => &[
            Vector3("after"),
            Dictionary("air"),
            Dictionary("ball"),
            Vector3("before"),
            Number("dt"),
            Vector3("spin"),
        ],
        (Runner::PhysicsFlight, "ball_flight.step") => &[
            Dictionary("air"),
            Dictionary("ball"),
            Number("dt"),
            Vector3("spin"),
            Vector3("velocity"),
        ],
        (Runner::PhysicsImpact, "club_impact.head_orientation") => &[
            Number("close_rad"),
            Dictionary("club"),
            Dictionary("d"),
            OptionalNumber("deloft_rad"),
            Vector3("f"),
            Vector3("s"),
        ],
        (Runner::PhysicsImpact, "club_impact.sole_height_for_strike") => &[
            Dictionary("ball"),
            Dictionary("club"),
            Dictionary("d"),
            Dictionary("lie"),
            Number("up"),
        ],
        (Runner::PhysicsImpact, "club_impact.strike") => {
            &[Dictionary("air"), Dictionary("ground"), Dictionary("req")]
        }
        (Runner::PhysicsImpact, "strike_contact.before_ball") => &[
            Number("ball_radius"),
            Dictionary("club"),
            Dictionary("d"),
            Vector3("f"),
            Dictionary("ground"),
            Vector3("ground_point"),
            OptionalArray("ground_reads"),
            Dictionary("lie"),
            Vector3("s"),
        ],
        (
            Runner::PhysicsValues,
            "sim_ball_spec.area"
            | "sim_ball_spec.moment_of_inertia"
            | "sim_plane_ground.is_planar"
            | "sim_plane_ground.is_uniform_flat",
        ) => &[Dictionary("self")],
        (Runner::PhysicsValues, "sim_constant_conditions.sample_air") => {
            &[Vector3("position"), Dictionary("self"), Number("time_s")]
        }
        (Runner::PhysicsValues, "sim_delivery.path_on_plane") => &[
            Number("attack_rad"),
            Number("plane_rad"),
            Number("swing_direction_rad"),
        ],
        (Runner::PhysicsValues, "sim_launch.from_readout") => &[
            Vector3("aim_dir"),
            Dictionary("ball"),
            Number("ball_speed_mps"),
            Vector3("ground_point"),
            Number("launch_angle_rad"),
            Number("launch_direction_rad"),
            Number("spin_axis_rad"),
            Number("spin_rate_rad_s"),
        ],
        (
            Runner::PhysicsValues,
            "sim_plane_ground.canopy_density"
            | "sim_plane_ground.sample_ground"
            | "sim_zone_map.zone_at",
        ) => &[Vector3("position"), Dictionary("self")],
        (Runner::PhysicsValues, "sim_plane_ground.height_at") => {
            &[Dictionary("self"), Number("x"), Number("z")]
        }
        (Runner::PhysicsValues, "sim_plane_ground.obstacle_hit") => &[
            Vector3("from"),
            Number("radius"),
            Dictionary("self"),
            Vector3("to"),
        ],
        (Runner::PhysicsValues, "sim_shot_result.position_at") => {
            &[Dictionary("self"), Number("t")]
        }
        (
            Runner::PhysicsValues,
            "sim_units.fahrenheit_to_celsius"
            | "sim_units.feet"
            | "sim_units.inches"
            | "sim_units.mph"
            | "sim_units.rpm"
            | "sim_units.yards",
        ) => &[Number("value")],
        (Runner::PhysicsValues, "sim_units.to_feet" | "sim_units.to_yards") => &[Number("meters")],
        (Runner::PhysicsValues, "sim_units.to_mph") => &[Number("mps")],
        (Runner::PhysicsValues, "sim_units.to_rpm") => &[Number("rad_per_s")],
        (
            Runner::PhysicsValues,
            "tunables.constants"
            | "tunables.standard_ball"
            | "tunables.standard_club_ids"
            | "tunables.VERSION",
        ) => &[],
        (Runner::PhysicsValues, "tunables.standard_club") => &[Text("id")],
        (Runner::PhysicsValues, "tunables.surface") => &[Integer("kind")],
        (Runner::RulesRelief, "abnormal_condition.closest_edge") => {
            &[Vector2("point"), Polygon("polygon")]
        }
        (Runner::RulesRelief, "abnormal_condition.create") => &[Text("label"), Polygon("polygon")],
        (Runner::RulesRelief, "abnormal_condition.interferes") => &[
            Vector2("line_to"),
            Polygon("offsets"),
            Vector2("point"),
            Number("radius"),
            Dictionary("self"),
        ],
        (Runner::RulesRelief, "abnormal_condition.touches") => {
            &[Vector2("point"), Number("radius"), Dictionary("self")]
        }
        (Runner::RulesRelief, "complete_relief.extent_limit") => {
            &[Vector2("offset"), Vector2("origin"), Polygon("outline")]
        }
        (Runner::RulesRelief, "complete_relief.nearest") => {
            &[Dictionary("area"), Dictionary("legal"), Vector3("origin")]
        }
        (Runner::RulesRelief, "relief_area.accepts_first" | "relief_area.allows") => {
            &[Dictionary("legal"), Vector3("point"), Dictionary("self")]
        }
        (Runner::RulesRelief, "relief_area.accepts_rest") => &[
            Vector3("first"),
            Dictionary("legal"),
            Vector3("point"),
            Dictionary("self"),
        ],
        (
            Runner::RulesRelief,
            "relief_area.back"
            | "relief_area.on_line"
            | "relief_area.penalty"
            | "relief_area.reach_m",
        ) => &[Dictionary("self")],
        (Runner::RulesRelief, "relief_area.flat") => &[Vector3("point")],
        (Runner::RulesRelief, "relief_area.outline") => &[Integer("points"), Dictionary("self")],
        (Runner::RulesRelief, "relief_ground._cart_path_outlines") => &[
            Dictionary("course"),
            Vector2("point"),
            Dictionary("setup"),
            Dictionary("world"),
        ],
        (Runner::RulesRelief, "relief_ground.conditions") => &[
            Dictionary("course"),
            Vector3("point"),
            Dictionary("setup"),
            Dictionary("world"),
        ],
        (Runner::RulesRelief, "relief_ground.drop_spots") => &[
            Dictionary("area"),
            Dictionary("course"),
            Dictionary("setup"),
            Dictionary("world"),
        ],
        (Runner::RulesRelief, "relief_ground.tee_outline") => &[
            Dictionary("course"),
            Dictionary("setup"),
            Dictionary("world"),
        ],
        (Runner::RulesRelief, "rules.after_drop") => &[
            OptionalDictionary("course"),
            Dictionary("drop"),
            Dictionary("legal"),
            Dictionary("rules"),
            OptionalDictionary("setup"),
            OptionalDictionary("world"),
        ],
        (Runner::RulesRelief, "rules.place") => &[
            OptionalDictionary("course"),
            Dictionary("rules"),
            OptionalDictionary("setup"),
            Vector3("spot"),
            OptionalDictionary("world"),
        ],
        (Runner::RulesRelief, "stroke.drop") => &[
            Dictionary("course"),
            Number("knee_height_m"),
            Dictionary("setup"),
            Vector3("spot"),
            Dictionary("world"),
        ],
        (Runner::RulesRelief, "stroke.place") => &[
            Dictionary("course"),
            Integer("seed_value"),
            Dictionary("setup"),
            Vector3("spot"),
            Dictionary("world"),
        ],
        (Runner::RulesTransitions, "rules.after_drop") => &[
            OptionalDictionary("course"),
            Dictionary("drop"),
            Dictionary("legal"),
            Dictionary("rules"),
            OptionalDictionary("setup"),
            OptionalDictionary("world"),
        ],
        (Runner::RulesTransitions, "rules.after_stroke") => &[
            Integer("attempt"),
            Boolean("doubtful"),
            Vector3("hole"),
            Dictionary("legal"),
            Dictionary("outcome"),
            Dictionary("rules"),
        ],
        (
            Runner::RulesTransitions,
            "rules.ask_relief" | "rules.embedded_available" | "rules.embedded_relief",
        ) => &[Dictionary("area"), Dictionary("legal"), Dictionary("rules")],
        (Runner::RulesTransitions, "rules.choose_penalty" | "rules.declare_provisional") => &[
            Dictionary("area"),
            Integer("from_area"),
            Dictionary("rules"),
        ],
        (Runner::RulesTransitions, "rules.consequence") => &[Integer("found")],
        (Runner::RulesTransitions, "rules.declare_unplayable") => &[
            Dictionary("area"),
            Integer("from_area"),
            Dictionary("legal"),
            Dictionary("rules"),
        ],
        (Runner::RulesTransitions, "rules.go_forward") => &[
            NullableDictionary("area"),
            Integer("from_area"),
            Dictionary("rules"),
        ],
        (Runner::RulesTransitions, "rules.penalty_options" | "rules.provisional_available") => {
            &[Dictionary("rules")]
        }
        (Runner::RulesTransitions, "rules.place") => &[
            OptionalDictionary("course"),
            Dictionary("rules"),
            OptionalDictionary("setup"),
            Vector3("spot"),
            OptionalDictionary("world"),
        ],
        (Runner::RulesTransitions, "rules.relief_available") => &[
            Dictionary("area"),
            Dictionary("condition"),
            Dictionary("legal"),
            Dictionary("rules"),
        ],
        (Runner::RulesTransitions, "rules.start_hole") => &[Vector3("tee_spot")],
        (Runner::RulesTransitions, "rules.status") => &[Dictionary("legal"), Dictionary("outcome")],
        (Runner::RulesTransitions, "rules.unplayable_options") => &[
            Boolean("in_bunker"),
            Boolean("in_penalty"),
            Dictionary("rules"),
        ],
        (Runner::StrokeDelivery, "delivery_builder.build") => &[
            Dictionary("execution"),
            Dictionary("input"),
            Boolean("with_noise"),
            Dictionary("world"),
        ],
        (Runner::SwingStreams, "session") => &[
            Array("events"),
            OptionalString("golfer"),
            Integer("seed"),
            Dictionary("source"),
            Dictionary("spec"),
            Integer("start_usec"),
        ],
        (
            Runner::WorldConstant,
            "course_ground.sample_ground" | "practice_ground.sample_ground",
        ) => &[Vector3("position"), Dictionary("world")],
        (Runner::WorldConstant, "wear.divot_at") => {
            &[Vector3("spot"), Dictionary("wear"), Dictionary("world")]
        }
        (Runner::WorldConstant, "wear.with_marks") => &[
            Integer("hole"),
            Array("marks"),
            Dictionary("wear"),
            Dictionary("world"),
        ],
        (Runner::WorldConstant, "world.address_lie") => &[
            Vector3("aim"),
            Dictionary("ball_lie"),
            Dictionary("footprint"),
            Dictionary("world"),
        ],
        (Runner::WorldConstant, "world.settle") => {
            &[Integer("seed_value"), Vector3("spot"), Dictionary("world")]
        }
        (Runner::WorldConstant, "world.wind_at_heights") => &[
            Float("gust_time_s"),
            Float32Array("heights_m"),
            Vector3("spot"),
            Dictionary("world"),
        ],
        (Runner::WorldConstant, "world.wind_readout") => {
            &[Float("gust_time_s"), Vector3("spot"), Dictionary("world")]
        }
        _ => return Err(format!("call: unknown call {call:?}")),
    };
    check(input, "input.", fields)?;
    check_output(runner, call, output)
}

pub(super) fn foundation(runner: Runner, case: &Dict) -> Result {
    let op = case
        .get("op")
        .and_then(Variant::as_str)
        .ok_or("op: expected string")?;
    let fields: &[Field<'_>] = match (runner, op) {
        (Runner::MathPrims, op) if op.starts_with("f_") => {
            &[Float("a"), Float("b"), Float("c"), Float("out")]
        }
        (Runner::MathPrims, "v4_dot") => &[Vector4("a"), Vector4("b"), Float("out")],
        (Runner::MathPrims, op) if op.starts_with("v2_") => {
            &[Vector2("a"), Vector2("b"), Float("s"), Vector2("out")]
        }
        (Runner::MathPrims, _) => &[Vector3("a"), Vector3("b"), Float("s"), Vector3("out")],
        (Runner::SeedStreams, "derive") => &[Integer("parent"), Text("label"), Integer("out")],
        (Runner::SeedStreams, "stream") => &[Integer("seed"), Array("calls"), Array("out")],
        (Runner::GeometryCases, "is_point_in_polygon") => &[
            Text("category"),
            Vector2("point"),
            Polygon("polygon"),
            Boolean("out"),
        ],
        (Runner::GeometryCases, "get_closest_point_to_segment") => &[
            Text("category"),
            Vector2("point"),
            Vector2("a"),
            Vector2("b"),
            Vector2("out"),
        ],
        (Runner::GeometryCases, "segment_intersects_segment") => &[
            Text("category"),
            Vector2("a"),
            Vector2("b"),
            Vector2("c"),
            Vector2("d"),
            NullableVector2("out"),
        ],
        _ => return Err(format!("op: unknown operation {op:?}")),
    };
    check(case, "", fields)
}

fn check_output(runner: Runner, call: &str, output: &Variant) -> Result {
    let fields: &[Field<'_>] = match (runner, call) {
        (Runner::CourseQueries, "obstacle_hit") if matches!(output, Variant::Nil) => return Ok(()),
        (Runner::CourseQueries, "obstacle_hit") => &[
            Integer("kind"),
            Vector3("point"),
            Vector3("normal"),
            Float("fraction"),
        ],
        (Runner::CourseQueries, "ray_hit") => {
            return matches!(output, Variant::Vector3(_))
                .then_some(())
                .ok_or_else(|| "output: expected Vector3".into());
        }
        (Runner::CourseQueries, "zone_map.crossings") => &[],
        (Runner::CourseQueries, "legal.penalty_at") if matches!(output, Variant::Nil) => {
            return Ok(());
        }
        (Runner::CourseQueries, "legal.penalty_at") => &[Polygon("outline"), Boolean("red")],
        (Runner::PhysicsContact, "turf_bounce.impact") => &[Vector3("spin")],
        (Runner::PhysicsImpact, "strike_contact.before_ball") => &[],
        (Runner::PhysicsImpact, "club_impact.strike") => &[Number("spin_loft_rad")],
        (Runner::WorldConstant, "world.wind_readout") => &[],
        (Runner::WorldConstant, "world.address_lie") => {
            &[Float("slope_along_rad"), Float("slope_across_rad")]
        }
        (Runner::SwingStreams, "session") => &[
            Array("views"),
            Array("states"),
            NullableDictionary("execution"),
        ],
        (Runner::RulesRelief, "relief_ground._cart_path_outlines" | "relief_ground.conditions") => {
            return matches!(output, Variant::Array(_))
                .then_some(())
                .ok_or_else(|| "output: expected array".into());
        }
        (Runner::RulesRelief, "stroke.drop" | "stroke.place") => &[],
        _ => return Ok(()),
    };
    let output = output.as_dict().ok_or("output: expected dictionary")?;
    check(output, "output.", fields)
}
