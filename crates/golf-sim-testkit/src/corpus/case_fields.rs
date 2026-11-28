use golf_sim_base::{
    ClubId, Real, Surface,
    variant::{Dict, Variant},
};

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
    check_output(runner, call, output)?;
    let case = Fields::root(case);
    let input = case.dict("input")?;
    match runner {
        Runner::RulesRelief => {
            rules_inputs(call, &input)?;
            relief_fields(call, &input, output)
        }
        Runner::RulesTransitions => rules_inputs(call, &input),
        Runner::PhysicsContact => contact_inputs(call, &input),
        Runner::PhysicsFlight => flight_inputs(call, &input),
        Runner::PhysicsValues => values_inputs(call, &input),
        Runner::SwingStreams => swing_inputs(&input, &case.dict("output")?),
        Runner::StrokeDelivery => super::precision::validate_delivery(case.dict),
        Runner::WorldConstant => world_inputs(call, &input),
        _ => Ok(()),
    }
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

pub(super) struct Fields<'a> {
    pub(super) dict: &'a Dict,
    pub(super) path: String,
}

impl<'a> Fields<'a> {
    pub(super) fn root(dict: &'a Dict) -> Self {
        Self {
            dict,
            path: String::new(),
        }
    }

    pub(super) fn path(&self, key: &str) -> String {
        if self.path.is_empty() {
            key.to_owned()
        } else {
            format!("{}.{key}", self.path)
        }
    }

    pub(super) fn error(&self, key: &str, message: &str) -> String {
        format!("{}: {message}", self.path(key))
    }

    pub(super) fn get(&self, key: &str) -> Result<&'a Variant> {
        self.dict.get(key).ok_or_else(|| self.error(key, "missing"))
    }

    pub(super) fn read<T>(
        &self,
        key: &str,
        expected: &str,
        read: impl FnOnce(&'a Variant) -> Option<T>,
    ) -> Result<T> {
        read(self.get(key)?).ok_or_else(|| self.error(key, expected))
    }

    pub(super) fn dict(&self, key: &str) -> Result<Self> {
        Ok(Self {
            dict: self.read(key, "expected dictionary", Variant::as_dict)?,
            path: self.path(key),
        })
    }

    pub(super) fn nullable(&self, key: &str, check: impl FnOnce(&Self) -> Result) -> Result {
        if matches!(self.get(key)?, Variant::Nil) {
            Ok(())
        } else {
            check(&self.dict(key)?)
        }
    }

    pub(super) fn items(&self, key: &str) -> Result<&'a [Variant]> {
        self.read(key, "expected array", |value| match value {
            Variant::Array(items) => Some(items.items.as_slice()),
            _ => None,
        })
    }

    pub(super) fn rows(&self, key: &str, mut check: impl FnMut(&Self) -> Result) -> Result {
        for (index, item) in self.items(key)?.iter().enumerate() {
            let path = format!("{}[{index}]", self.path(key));
            let dict = item
                .as_dict()
                .ok_or_else(|| format!("{path}: expected dictionary"))?;
            check(&Self { dict, path })?;
        }
        Ok(())
    }

    pub(super) fn string(&self, key: &str) -> Result<&'a str> {
        self.read(key, "expected string", Variant::as_str)
    }

    pub(super) fn boolean(&self, key: &str) -> Result {
        self.read(key, "expected boolean", |value| {
            matches!(value, Variant::Bool(_)).then_some(())
        })
    }

    pub(super) fn integer(&self, key: &str) -> Result<i64> {
        self.read(key, "expected integer", |value| match value {
            Variant::Int(value) => Some(value.value()),
            _ => None,
        })
    }

    pub(super) fn code(&self, key: &str, choices: usize) -> Result {
        if (0..choices as i64).contains(&self.integer(key)?) {
            Ok(())
        } else {
            Err(self.error(key, "unknown enum value"))
        }
    }

    pub(super) fn number(&self, key: &str, accepts_integer: bool) -> Result<Real> {
        self.read(key, "expected number", |value| match value {
            Variant::Float(value) => Some(value.value()),
            Variant::Int(value) if accepts_integer => Some(value.value() as Real),
            _ => None,
        })
    }

    pub(super) fn numbers(&self, keys: &[&str], accepts_integer: bool) -> Result {
        for key in keys {
            self.number(key, accepts_integer)?;
        }
        Ok(())
    }

    pub(super) fn vector(&self, key: &str, finite: bool) -> Result {
        self.read(
            key,
            if finite {
                "expected finite Vector3"
            } else {
                "expected Vector3"
            },
            |value| match value {
                Variant::Vector3(value)
                    if !finite || value.values.iter().all(|n| n.is_finite()) =>
                {
                    Some(())
                }
                _ => None,
            },
        )
    }

    pub(super) fn vector2(&self, key: &str) -> Result {
        self.read(key, "expected finite Vector2", |value| match value {
            Variant::Vector2(value) if value.values.iter().all(|n| n.is_finite()) => Some(()),
            _ => None,
        })
    }

    pub(super) fn club_id(&self, key: &str) -> Result {
        ClubId::from_name(self.string(key)?)
            .map(|_| ())
            .ok_or_else(|| self.error(key, "unknown club"))
    }

    pub(super) fn surface(&self, key: &str) -> Result {
        self.code(key, Surface::ALL.len())
    }
}

fn rules_inputs(call: &str, input: &Fields<'_>) -> Result {
    for (key, validate) in [
        ("rules", rules_state as fn(&Fields<'_>) -> Result),
        ("condition", condition),
        ("outcome", stroke_outcome),
        ("legal", legal),
        ("drop", drop_result),
        ("area", relief_area),
    ] {
        if input.dict.get(key).is_some() {
            input.nullable(key, validate)?;
        }
    }
    if let Some(value) = input.dict.get("self") {
        let own = input.dict("self")?;
        if call.starts_with("abnormal_condition.") {
            condition(&own)?;
        } else if call.starts_with("relief_area.") {
            relief_area(&own)?;
        } else {
            return Err(input.error("self", &format!("unexpected value {value:?}")));
        }
    }
    if input.dict.get("from_area").is_some() {
        input.code("from_area", super::rules::AREAS.len())?;
    }
    if input.dict.get("attempt").is_some() {
        sentinel_index(input, "attempt")?;
    }
    if call == "relief_area.outline" && !(0..=10_000).contains(&input.integer("points")?) {
        return Err(input.error(
            "points",
            "expected an outline point count from 0 through 10000",
        ));
    }
    if call == "abnormal_condition.create" {
        condition_name(input, "label")?;
    }
    Ok(())
}

fn sentinel_index(input: &Fields<'_>, key: &str) -> Result {
    let value = input.integer(key)?;
    if value < -1 || (value >= 0 && usize::try_from(value).is_err()) {
        return Err(input.error(key, "expected -1 or a nonnegative index"));
    }
    Ok(())
}

fn rules_state(input: &Fields<'_>) -> Result {
    input.vector("tee", true)?;
    input.rows("rulings", |row| {
        row.code("status", super::rules::STATUSES.len())?;
        row.code("next", super::rules::CONSEQUENCES.len())?;
        for key in ["penalty_strokes", "drops"] {
            usize::try_from(row.integer(key)?)
                .map_err(|_| row.error(key, "expected a nonnegative count"))?;
        }
        for key in ["from", "rest", "place_at", "penalty_entry", "spot"] {
            row.vector(key, false)?;
        }
        sentinel_index(row, "attempt")?;
        for key in [
            "provisional_from_last",
            "embedded",
            "playable_in_penalty_area",
        ] {
            row.boolean(key)?;
        }
        row.nullable("penalty_area", penalty)?;
        row.nullable("relief", relief_area)?;
        row.nullable("provisional", rules_state)
    })
}

fn stroke_outcome(input: &Fields<'_>) -> Result {
    input.code("end", super::rules::ENDS.len())?;
    input.surface("rest_surface")?;
    for key in ["start", "rest", "penalty_entry"] {
        input.vector(key, false)?;
    }
    input.boolean("embedded")?;
    input.numbers(&["ball_radius_m", "carry_m", "total_m"], false)
}

fn drop_result(input: &Fields<'_>) -> Result {
    input.vector("first", false)?;
    input.vector("rest", false)
}

fn relief_area(input: &Fields<'_>) -> Result {
    input.code("option", super::rules::OPTIONS.len())?;
    for key in ["reference", "hole"] {
        input.vector(key, false)?;
    }
    for key in ["bunker", "tee", "green", "footprint"] {
        polygon(input, key)?;
    }
    input.nullable("penalty_area", penalty)?;
    input.nullable("condition", condition)?;
    if input.integer("required_area")? != -1 {
        input.code("required_area", super::rules::AREAS.len())?;
    }
    input.boolean("green_placement")?;
    input.numbers(&["club_length_m", "ball_radius_m"], false)
}

fn polygon(input: &Fields<'_>, key: &str) -> Result {
    polygon_value(input.get(key)?)
        .ok_or_else(|| input.error(key, "expected finite polygon coordinates"))
}

fn polygon_value(value: &Variant) -> Option<()> {
    match value {
        Variant::PackedVector2Array(points)
            if points.values.iter().flatten().all(|v| v.is_finite()) =>
        {
            Some(())
        }
        _ => None,
    }
}

fn penalty(input: &Fields<'_>) -> Result {
    input.boolean("red")?;
    polygon(input, "outline")
}

fn condition_name(input: &Fields<'_>, key: &str) -> Result {
    match input.string(key)? {
        "Temporary water" | "Ground under repair" | "Immovable obstruction" => Ok(()),
        _ => Err(input.error(key, "unknown condition")),
    }
}

fn condition(input: &Fields<'_>) -> Result {
    condition_name(input, "name")?;
    polygon(input, "outline")
}

fn legal(input: &Fields<'_>) -> Result {
    for key in ["in_bounds", "out_of_bounds", "lost_ball", "bunkers"] {
        for (index, outline) in input.items(key)?.iter().enumerate() {
            polygon_value(outline).ok_or_else(|| {
                format!(
                    "{}[{index}]: expected finite polygon coordinates",
                    input.path(key)
                )
            })?;
        }
    }
    input.rows("penalty_areas", penalty)
}

fn swing_inputs(input: &Fields<'_>, output: &Fields<'_>) -> Result {
    let spec = input.dict("spec")?;
    spec.code("strike_mode", 2)?;
    spec.boolean("steer_vertical")?;
    for key in [
        "drift_bias_m",
        "drift_start_sd_m",
        "drift_slide_sd_mps",
        "wobble_m",
    ] {
        spec.vector2(key)?;
    }
    spec.numbers(
        &[
            "target_power",
            "power_cap",
            "meter_rate_per_s",
            "tempo_ratio",
            "ring_min_s",
            "ring_max_s",
            "window_early_s",
            "window_late_s",
            "timeout_after_s",
            "downswing_slide_gain",
        ],
        true,
    )?;
    let time = |fields: &Fields<'_>, key| {
        let stamp = fields.integer(key)?;
        if !(0..=i64::MAX / 2).contains(&stamp) {
            return Err(fields.error(key, "timestamp out of range"));
        }
        Ok(())
    };
    time(input, "start_usec")?;
    input.rows("events", |event| {
        time(event, "usec")?;
        match event.string("kind")? {
            "press" | "advance" => Ok(()),
            "steer" => event.vector2("delta_m"),
            _ => Err(event.error("kind", "unknown swing event")),
        }
    })?;
    output.rows("states", |state| {
        state.integer("close_usec")?;
        Ok(())
    })?;
    output.rows("views", |view| {
        time(view, "usec")?;
        view.dict("view")?.code("phase", 3)
    })?;
    output.nullable("execution", |execution| {
        execution.integer("impact_usec")?;
        execution.number("timing_fault", true)?;
        Ok(())
    })
}

fn world_inputs(call: &str, input: &Fields<'_>) -> Result {
    if call == "world.address_lie" {
        let footprint = input.dict("footprint")?;
        for key in ["lead_foot_m", "trail_foot_m", "club_entry_m"] {
            footprint.vector2(key)?;
        }
    }
    if matches!(call, "wear.divot_at" | "wear.with_marks") {
        let wear = input.dict("wear")?;
        wear.rows("divots", |divot| {
            divot.integer("hole")?;
            divot.vector("position", true)?;
            divot.numbers(&["bearing_rad", "length_m", "width_m", "depth_m"], false)?;
            divot.code("state", 3)?;
            divot.boolean("own")
        })?;
        wear.rows("ball_marks", |mark| {
            mark.integer("hole")?;
            mark.vector("position", true)?;
            mark.number("depth_m", false)?;
            mark.boolean("own")
        })?;
    }
    if call == "wear.with_marks" {
        input.rows("marks", |mark| {
            mark.code("kind", 2)?;
            mark.surface("surface")?;
            mark.vector("start", true)?;
            mark.vector("end", true)?;
            mark.number("depth_m", false)?;
            Ok(())
        })?;
    }
    Ok(())
}

fn contact_inputs(call: &str, input: &Fields<'_>) -> Result {
    if input.dict.get("ground").is_some() {
        super::precision::validate_ground_sample(&input.dict("ground")?)?;
        if let Some(Variant::Array(reads)) = input.dict.get("ground_reads") {
            let [read] = reads.items.as_slice() else {
                return Err(input.error("ground_reads", "expected one sample"));
            };
            if read.as_dict().and_then(|row| row.get("sample")) != input.dict.get("ground") {
                return Err(input.error("ground_reads[0].sample", "ground sample differs"));
            }
        }
    }
    if input.dict.get("ball").is_some() {
        super::precision::validate_ball(&input.dict("ball")?)?;
    }
    if input.dict.get("air").is_some() {
        input
            .dict("air")?
            .numbers(&["density", "viscosity", "half_area_per_mass"], true)?;
    }
    if call == "ground_roll.step" {
        let state = input.dict("s")?;
        state.vector("velocity", true)?;
        state.vector("spin", true)?;
        state.code("motion", 3)?;
    }
    if call == "solid_sweep.cylinder" {
        input.code("kind", 7)?;
    }
    Ok(())
}

fn flight_inputs(call: &str, input: &Fields<'_>) -> Result {
    match call {
        "ball_flight.Air.update" => {
            let before = input.dict("self")?;
            before.numbers(
                &["temperature", "pressure", "humidity", "half_area_per_mass"],
                true,
            )?;
            super::precision::validate_air_sample(&input.dict("sample")?)
        }
        "ball_flight.acceleration" | "ball_flight.step" | "ball_flight.decay_spin" => {
            let air = input.dict("air")?;
            air.numbers(&["density", "viscosity", "canopy"], true)?;
            air.vector("wind", true)?;
            super::precision::validate_ball(&input.dict("ball")?)
        }
        "atmosphere.density"
        | "atmosphere.viscosity"
        | "atmosphere.wind_at"
        | "atmosphere.valid" => input.nullable("air", super::precision::validate_air_sample),
        _ => Ok(()),
    }
}

fn values_inputs(call: &str, input: &Fields<'_>) -> Result {
    match call {
        "tunables.surface" => input.surface("kind"),
        "tunables.standard_club" => input.club_id("id"),
        "sim_ball_spec.area" | "sim_ball_spec.moment_of_inertia" => {
            super::precision::validate_ball(&input.dict("self")?)
        }
        "sim_launch.from_readout" => super::precision::validate_ball(&input.dict("ball")?),
        "sim_zone_map.zone_at" => super::precision::validate_zones(&input.dict("self")?),
        "sim_constant_conditions.sample_air" => {
            super::precision::validate_air(&input.dict("self")?)
        }
        "sim_shot_result.position_at" => {
            let shot = input.dict("self")?;
            let times = shot.read("times", "expected PackedFloat64Array", |v| match v {
                Variant::PackedFloat64Array(values) => Some(values.as_slice()),
                _ => None,
            })?;
            let positions = shot.read("positions", "expected PackedVector3Array", |v| match v {
                Variant::PackedVector3Array(values) => Some(values.values.as_slice()),
                _ => None,
            })?;
            if times.len() != positions.len() {
                return Err(shot.error("positions", "expected one position per time"));
            }
            shot.vector("rest_position", false)
        }
        call if call.starts_with("sim_plane_ground.") => {
            super::precision::validate_plane(&input.dict("self")?)
        }
        _ => Ok(()),
    }
}

fn relief_fields(call: &str, input: &Fields<'_>, output: &Variant) -> Result {
    if call == "relief_ground._cart_path_outlines" {
        let Variant::Array(outlines) = output else {
            return Err("output: expected array of outlines".into());
        };
        for (index, row) in outlines.items.iter().enumerate() {
            polygon_value(row)
                .ok_or_else(|| format!("output[{index}]: expected a finite outline"))?;
        }
    }
    if call == "relief_ground.conditions" {
        let Variant::Array(conditions) = output else {
            return Err("output: expected array of conditions".into());
        };
        for (index, row) in conditions.items.iter().enumerate() {
            let path = format!("output[{index}]");
            let dict = row
                .as_dict()
                .ok_or_else(|| format!("{path}: expected dictionary"))?;
            condition(&Fields { dict, path })?;
        }
    }
    if call.starts_with("relief_ground.") {
        let world = input.dict("world")?;
        let course = world.dict("course")?;
        course.string("id")?;
        course.string("revision")?;
        world.number("clock_s", true)?;
        match world.string("kind")? {
            "standard" => (),
            "generated" => {
                world.vector("cup", true)?;
                for key in ["puddles", "repair_areas"] {
                    world.rows(key, |row| polygon(row, "outline"))?;
                }
            }
            _ => return Err(world.error("kind", "unknown world kind")),
        }
    }
    Ok(())
}
