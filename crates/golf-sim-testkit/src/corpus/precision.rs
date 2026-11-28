use std::{
    cell::Cell,
    collections::BTreeMap,
    fmt::{self, Write as _},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use golf_sim_base::{
    corpus,
    variant::{Dict, Variant},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::tolerance::{CaseOutcome, CheckReport, Departures, PrecisionDepartureRule};

use super::{FixtureRun, Result, projection};

pub(super) use fields::{validate_case, validate_impact};

thread_local! {
    static SCANNING: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn diagnostic(args: fmt::Arguments<'_>) {
    if !SCANNING.get() {
        println!("{args}");
    }
}

#[derive(Clone, Copy)]
pub(super) struct PrecisionCall {
    pub name: &'static str,
    pub recorded_launch: bool,
}

impl PrecisionCall {
    pub fn of(case: &Dict) -> Option<Self> {
        let (name, recorded_launch) = match case.get("call")?.as_str()? {
            "shot_integrator.run" => ("shot_integrator.run", false),
            "golf_sim.simulate_launch" => ("golf_sim.simulate_launch", false),
            "golf_sim.simulate_shot" => ("golf_sim.simulate_shot", true),
            "stroke.play" => ("stroke.play", true),
            _ => return None,
        };
        Some(Self {
            name,
            recorded_launch,
        })
    }
}

pub(super) struct Proof {
    pub threshold: &'static str,
    pub actual: Variant,
    pub change: String,
}

impl Proof {
    pub fn outcome(self) -> CaseOutcome {
        CaseOutcome::PrecisionDeparture {
            actual: self.actual,
            change: self.change,
        }
    }
}

type CaseHash = [u8; 32];
type Rule = (&'static str, &'static str);

fn case_hash(id: &str) -> CaseHash {
    Sha256::digest(id.as_bytes()).into()
}

#[derive(Default)]
pub(super) struct Precision {
    proofs: BTreeMap<CaseHash, BTreeMap<Rule, usize>>,
    malformed: Vec<(String, String)>,
}

impl Precision {
    pub fn malformed(&mut self, id: &str, reason: &str) {
        self.malformed.push((
            golf_sim_base::digest::sha256_hex(id.as_bytes()),
            reason.to_owned(),
        ));
    }

    pub fn insert(&mut self, call: &'static str, threshold: &'static str, id: &str) {
        *self
            .proofs
            .entry(case_hash(id))
            .or_default()
            .entry((call, threshold))
            .or_default() += 1;
    }

    fn count(&self) -> usize {
        self.proofs.values().flat_map(BTreeMap::values).sum()
    }

    fn merge(&mut self, scan: Self) {
        for (id, proofs) in scan.proofs {
            let merged = self.proofs.entry(id).or_default();
            for (rule, count) in proofs {
                *merged.entry(rule).or_default() += count;
            }
        }
    }
}

#[derive(Default)]
struct Recordings {
    copies: Vec<CaseHash>,
    admitted: Precision,
}

impl Recordings {
    fn blocks(&mut self, key: &str, summary: &mut String) -> Result<Vec<String>> {
        self.copies.sort_unstable();
        let mut rules = BTreeMap::<Rule, Vec<String>>::new();
        for (hash, proofs) in &self.admitted.proofs {
            let copies = self.copies.partition_point(|id| id <= hash)
                - self.copies.partition_point(|id| id < hash);
            let mut id = String::with_capacity(64);
            for byte in hash {
                write!(id, "{byte:02x}")?;
            }
            let (&rule, &proved) = proofs.first_key_value().unwrap();
            if proofs.len() > 1 {
                let conflicts = proofs
                    .keys()
                    .map(|(call, threshold)| format!("{call} ({threshold})"))
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(
                    summary,
                    "# {key} withheld SHA-256 {id}: copies proved conflicting rules: {conflicts}"
                )?;
            } else if proved != copies {
                writeln!(
                    summary,
                    "# {key} withheld SHA-256 {id}: only {proved} of {copies} copies proved a precision departure"
                )?;
            } else {
                rules.entry(rule).or_default().push(id);
            }
        }
        rules.into_iter().map(|((call, threshold), ids)| {
            writeln!(summary, "# {key} {call}, {threshold}: {} ids", ids.len())?;
            let lines = ids.iter().map(|id| format!("    \"{id}\",\n")).collect::<String>();
            Ok(format!(
                "[[precision_departure]]\nfixture = {key:?}\ncall = {call:?}\nthreshold = {threshold:?}\nids_sha256 = [\n{lines}]"
            ))
        }).collect()
    }
}

/// Run the precision proofs on the cases beyond tolerance in the given fixtures.
pub fn rebuild_precision(
    files: &[PathBuf],
    layer: Option<&str>,
    course_dirs: &[PathBuf],
    write: Option<&Path>,
) -> Result<String> {
    if files.is_empty() {
        return Err("precision requires at least one fixture".into());
    }
    let mut combined = BTreeMap::<String, Recordings>::new();
    let mut layer = layer.map(str::to_owned);
    let mut summary = String::new();
    for path in files {
        // A rebuild is defined by its explicit inputs, including when local data is installed.
        let input = corpus::read_with_local(path, None)?;
        let mut run = FixtureRun::from_fixture(path, layer.as_deref(), course_dirs, input)?;
        if run.stroke_limits.is_none() {
            return Err(format!("no precision proofs for fixture key {:?}", run.key).into());
        }
        layer.get_or_insert_with(|| run.layer.clone());
        let recordings = combined.entry(run.key.clone()).or_default();
        let cases = run.cases();
        let count = cases.len();
        // Count even copies skipped by the ordinary departure ledger.
        recordings
            .copies
            .extend(cases.map(|case| case_hash(projection::id(case))));
        run.precision_scan = Some(Precision::default());
        let previous = SCANNING.replace(true);
        let report = run.check_with(|_| {});
        SCANNING.set(previous);
        let report = CheckReport::from_result(report)?;
        let scan = run.precision_scan.take().unwrap();
        let admitted = scan.count();
        writeln!(
            summary,
            "# {}: {count} cases, {admitted} proved, {} refused, {} failed without a departure",
            run.key,
            report.refused.len(),
            report.failure_count(),
        )?;
        for (id, reason) in &scan.malformed {
            writeln!(summary, "# {} malformed SHA-256 {id}: {reason}", run.key)?;
        }
        recordings.admitted.merge(scan);
    }
    let blocks = combined
        .iter_mut()
        .map(|(key, recordings)| Ok((key.as_str(), recordings.blocks(key, &mut summary)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    if let Some(path) = write {
        let original = fs::read_to_string(path)?;
        let rewritten = replace_rules(&original, blocks)?;
        if rewritten != original {
            write_replacement(path, &rewritten)?;
        }
    } else {
        for rule in blocks.into_values().flatten() {
            writeln!(summary, "\n{rule}")?;
        }
    }
    Ok(summary)
}

pub(super) fn verify_ledger(key: &str, rules: &[PrecisionDepartureRule]) -> Result<()> {
    verify_unique(
        key,
        rules.iter().flat_map(|rule| {
            rule.ids_sha256
                .iter()
                .map(|id| (id.as_str(), rule.call.as_str(), rule.threshold.as_str()))
        }),
    )
}

fn verify_unique<'a>(
    key: &str,
    assignments: impl Iterator<Item = (&'a str, &'a str, &'a str)>,
) -> Result<()> {
    let mut by_id = BTreeMap::new();
    for (id, call, threshold) in assignments {
        if let Some((previous_call, previous_threshold)) = by_id.insert(id, (call, threshold)) {
            return Err(format!(
                "conflicting precision rules for {key}, SHA-256 {id}: \
                 {previous_call} ({previous_threshold}) and {call} ({threshold})"
            )
            .into());
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct RuleSpans {
    #[serde(default)]
    precision_departure: Vec<toml::Spanned<BTreeMap<String, toml::Spanned<toml::Value>>>>,
}

fn replace_rules(original: &str, mut replacements: BTreeMap<&str, Vec<String>>) -> Result<String> {
    let _: Departures = toml::from_str(original)?;
    let spans: RuleSpans = toml::from_str(original)?;
    let mut slots = BTreeMap::<_, Vec<_>>::new();
    for rule in &spans.precision_departure {
        let fields = rule.get_ref();
        let key = fields["fixture"].get_ref().as_str().unwrap();
        if replacements.contains_key(key) {
            let start = rule.span().start;
            if !original[start..].starts_with("[[") {
                return Err(
                    "precision rules to replace must use [[precision_departure]] tables".into(),
                );
            }
            let end = fields.values().map(|field| field.span().end).max().unwrap();
            slots.entry(key).or_default().push(start..end);
        }
    }
    let mut edits = Vec::new();
    for (key, ranges) in slots {
        let blocks = replacements.remove(key).unwrap();
        let mut blocks = blocks.into_iter();
        let count = ranges.len();
        for (index, range) in ranges.into_iter().enumerate() {
            let replacement = if index + 1 == count {
                blocks.by_ref().collect::<Vec<_>>().join("\n\n")
            } else {
                blocks.next().unwrap_or_default()
            };
            edits.push((range, replacement));
        }
    }
    let mut rewritten = original.to_owned();
    edits.sort_by_key(|(range, _)| range.start);
    for (range, replacement) in edits.into_iter().rev() {
        rewritten.replace_range(range, &replacement);
    }
    for blocks in replacements
        .into_values()
        .filter(|blocks| !blocks.is_empty())
    {
        if !rewritten.is_empty() {
            if !rewritten.ends_with('\n') {
                rewritten.push('\n');
            }
            rewritten.push('\n');
        }
        rewritten.push_str(&blocks.join("\n\n"));
        rewritten.push('\n');
    }
    let _: Departures = toml::from_str(&rewritten)?;
    Ok(rewritten)
}

fn write_replacement(path: &Path, rewritten: &str) -> Result<()> {
    let name = path
        .file_name()
        .ok_or("departures file has no filename")?
        .to_string_lossy();
    let staged = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&staged)?;
    let result = file.write_all(rewritten.as_bytes()).and_then(|()| {
        drop(file);
        fs::rename(&staged, path)
    });
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    Ok(result?)
}

mod fields {
    use golf_sim_base::{
        ClubId, Real, Surface,
        variant::{Dict, Variant},
    };
    use golf_sim_physics::values::{EndReason, EventKind, Zone};
    use golf_sim_stroke::address::Setting;

    use super::super::Runner;

    type Result<T = ()> = std::result::Result<T, String>;

    struct Fields<'a> {
        dict: &'a Dict,
        path: String,
    }

    impl<'a> Fields<'a> {
        fn root(dict: &'a Dict) -> Self {
            Self {
                dict,
                path: String::new(),
            }
        }

        fn path(&self, key: &str) -> String {
            if self.path.is_empty() {
                key.to_owned()
            } else {
                format!("{}.{key}", self.path)
            }
        }

        fn error(&self, key: &str, message: &str) -> String {
            format!("{}: {message}", self.path(key))
        }

        fn get(&self, key: &str) -> Result<&'a Variant> {
            self.dict.get(key).ok_or_else(|| self.error(key, "missing"))
        }

        fn read<T>(
            &self,
            key: &str,
            expected: &str,
            read: impl FnOnce(&'a Variant) -> Option<T>,
        ) -> Result<T> {
            read(self.get(key)?).ok_or_else(|| self.error(key, expected))
        }

        fn dict(&self, key: &str) -> Result<Self> {
            Ok(Self {
                dict: self.read(key, "expected dictionary", Variant::as_dict)?,
                path: self.path(key),
            })
        }

        fn nullable(&self, key: &str, check: impl FnOnce(&Self) -> Result) -> Result {
            if matches!(self.get(key)?, Variant::Nil) {
                Ok(())
            } else {
                check(&self.dict(key)?)
            }
        }

        fn items(&self, key: &str) -> Result<&'a [Variant]> {
            self.read(key, "expected array", |value| match value {
                Variant::Array(items) => Some(items.items.as_slice()),
                _ => None,
            })
        }

        fn rows(&self, key: &str, mut check: impl FnMut(&Self) -> Result) -> Result {
            for (index, item) in self.items(key)?.iter().enumerate() {
                let path = format!("{}[{index}]", self.path(key));
                let dict = item
                    .as_dict()
                    .ok_or_else(|| format!("{path}: expected dictionary"))?;
                check(&Self { dict, path })?;
            }
            Ok(())
        }

        fn string(&self, key: &str) -> Result<&'a str> {
            self.read(key, "expected string", Variant::as_str)
        }

        fn boolean(&self, key: &str) -> Result {
            self.read(key, "expected boolean", |value| {
                matches!(value, Variant::Bool(_)).then_some(())
            })
        }

        fn integer(&self, key: &str) -> Result<i64> {
            self.read(key, "expected integer", |value| match value {
                Variant::Int(value) => Some(value.value()),
                _ => None,
            })
        }

        fn code(&self, key: &str, choices: usize) -> Result {
            if (0..choices as i64).contains(&self.integer(key)?) {
                Ok(())
            } else {
                Err(self.error(key, "unknown enum value"))
            }
        }

        fn number(&self, key: &str, accepts_integer: bool) -> Result<Real> {
            self.read(key, "expected number", |value| match value {
                Variant::Float(value) => Some(value.value()),
                Variant::Int(value) if accepts_integer => Some(value.value() as Real),
                _ => None,
            })
        }

        fn numbers(&self, keys: &[&str], accepts_integer: bool) -> Result {
            for key in keys {
                self.number(key, accepts_integer)?;
            }
            Ok(())
        }

        fn vector(&self, key: &str, finite: bool) -> Result {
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

        fn vector2(&self, key: &str) -> Result {
            self.read(key, "expected finite Vector2", |value| match value {
                Variant::Vector2(value) if value.values.iter().all(|n| n.is_finite()) => Some(()),
                _ => None,
            })
        }

        fn club_id(&self, key: &str) -> Result {
            ClubId::from_name(self.string(key)?)
                .map(|_| ())
                .ok_or_else(|| self.error(key, "unknown club"))
        }

        fn surface(&self, key: &str) -> Result {
            self.code(key, Surface::ALL.len())
        }
    }

    pub(in crate::corpus) fn validate_case(runner: Runner, case: &Dict) -> Result {
        let case = Fields::root(case);
        let call = case.string("call")?;
        let input = case.dict("input")?;
        if input.dict.get("course").is_some() {
            course(&input.dict("course")?)?;
        }
        if case.dict.get("course").is_some() {
            course(&case.dict("course")?)?;
        }
        match runner {
            Runner::PhysicsFacade => physics_facade(call, &input, &case),
            Runner::PhysicsStrokes => {
                launch(&input.dict("launch")?)?;
                ball(&input.dict("ball")?)?;
                conditions(&input.dict("conditions")?, true)?;
                ground(&input.dict("ground")?, true)?;
                input.number("t0", true)?;
                match call {
                    "shot_integrator.carry_to_height" => {
                        input.number("height_m", true)?;
                        case.number("output", true)?;
                        Ok(())
                    }
                    "shot_integrator.run" => {
                        let scale = input.number("step_scale", true)?;
                        if !scale.is_finite() || scale <= 0.0 {
                            return Err(
                                input.error("step_scale", "expected positive finite step scale")
                            );
                        }
                        input.boolean("drop")?;
                        input.boolean("playback")?;
                        input.nullable("cup", cup)?;
                        shot(&case.dict("output")?)
                    }
                    _ => Err(case.error("call", &format!("unknown integrator call {call:?}"))),
                }
            }
            Runner::StrokeFacade => stroke_facade(call, &input, &case.dict("output")?),
            _ => unreachable!("only the precision runners use these formats"),
        }
    }

    pub(in crate::corpus) fn validate_impact(case: &Dict) -> Result {
        let case = Fields::root(case);
        let input = case.dict("input")?;
        let call = case.string("call")?;
        if call == "club_impact.strike" {
            let request = input.dict("req")?;
            club(&request.dict("club")?)?;
            ball(&request.dict("ball")?)?;
            delivery(&request.dict("delivery")?)?;
            physics_lie(&request.dict("lie")?)?;
            request.vector("position", true)?;
            request.vector("aim", true)?;
            request.number("ball_temperature_c", true)?;
            input.dict("air")?.number("temperature_c", true)?;
        } else {
            club(&input.dict("club")?)?;
            delivery(&input.dict("d")?)?;
            if matches!(
                call,
                "strike_contact.before_ball" | "club_impact.sole_height_for_strike"
            ) {
                physics_lie(&input.dict("lie")?)?;
            }
            if call == "club_impact.sole_height_for_strike" {
                ball(&input.dict("ball")?)?;
            }
        }
        if matches!(call, "strike_contact.before_ball" | "club_impact.strike") {
            let ground = input.dict("ground")?;
            match ground.string("kind")? {
                "plane" => {
                    sample_ground(&ground.dict("base")?, true)?;
                    ground.vector("origin", true)?;
                    ground.rows("patches", |patch| {
                        patch.vector2("min")?;
                        patch.vector2("max")?;
                        sample_ground(&patch.dict("sample")?, true)
                    })?;
                }
                "course_ground" => {
                    ground.numbers(&["firmness", "moisture", "green_speed_m"], true)?
                }
                "test_sampler" => ground
                    .dict("parameters")?
                    .numbers(&["depth", "back"], true)?,
                kind => return Err(ground.error("kind", &format!("unknown ground {kind:?}"))),
            }
        }
        Ok(())
    }

    fn physics_facade(call: &str, input: &Fields<'_>, case: &Fields<'_>) -> Result {
        match call {
            "golf_sim.air_density" | "golf_sim.wind_at_height" => {
                air_sample(&input.dict("air")?, true)?;
                if call == "golf_sim.wind_at_height" {
                    input.number("height_m", true)?;
                    case.vector("output", false)
                } else {
                    case.number("output", true)?;
                    Ok(())
                }
            }
            "golf_sim.pressure_at_altitude" => {
                input.number("altitude_m", true)?;
                case.number("output", true)?;
                Ok(())
            }
            "golf_sim.standard_air" => air_sample(&case.dict("output")?, true),
            "golf_sim.standard_ball" => ball(&case.dict("output")?),
            "golf_sim.standard_club" => {
                input.club_id("id")?;
                club(&case.dict("output")?)
            }
            "golf_sim.standard_club_ids" => {
                case.read("output", "expected PackedStringArray", |value| {
                    matches!(value, Variant::PackedStringArray(_)).then_some(())
                })
            }
            "golf_sim.sole_height_for_strike" => {
                club(&input.dict("club")?)?;
                ball(&input.dict("ball")?)?;
                delivery(&input.dict("delivery")?)?;
                physics_lie(&input.dict("lie")?)?;
                input.number("strike_up_m", true)?;
                case.number("output", true)?;
                Ok(())
            }
            "golf_sim.strike"
            | "golf_sim.simulate_shot"
            | "golf_sim.simulate_launch"
            | "golf_sim.simulate_drop"
            | "golf_sim.carry_to_height" => {
                conditions(&input.dict("conditions")?, true)?;
                ground(&input.dict("ground")?, true)?;
                match call {
                    "golf_sim.strike" => {
                        request(&input.dict("request")?)?;
                        launch(&case.dict("output")?)
                    }
                    "golf_sim.simulate_shot" => {
                        request(&input.dict("request")?)?;
                        input.boolean("playback")?;
                        shot(&case.dict("output")?)
                    }
                    "golf_sim.simulate_launch" => {
                        launch(&input.dict("launch")?)?;
                        ball(&input.dict("ball")?)?;
                        input.number("time_s", true)?;
                        input.nullable("cup", cup)?;
                        input.boolean("playback")?;
                        shot(&case.dict("output")?)
                    }
                    "golf_sim.simulate_drop" => {
                        ball(&input.dict("ball")?)?;
                        input.vector("release_point", false)?;
                        input.number("time_s", true)?;
                        input.boolean("playback")?;
                        shot(&case.dict("output")?)
                    }
                    _ => {
                        launch(&input.dict("launch")?)?;
                        ball(&input.dict("ball")?)?;
                        input.numbers(&["time_s", "height_m"], true)?;
                        case.number("output", true)?;
                        Ok(())
                    }
                }
            }
            _ => Err(case.error("call", &format!("unknown facade call {call:?}"))),
        }
    }

    fn request(input: &Fields<'_>) -> Result {
        club(&input.dict("club")?)?;
        ball(&input.dict("ball")?)?;
        delivery(&input.dict("delivery")?)?;
        physics_lie(&input.dict("lie")?)?;
        input.vector("position", false)?;
        input.vector("aim", false)?;
        input.numbers(&["time_s", "ball_temperature_c"], true)?;
        input.nullable("cup", cup)
    }

    fn cup(input: &Fields<'_>) -> Result {
        input.vector("position", false)?;
        input.boolean("flagstick_in")
    }

    fn launch(input: &Fields<'_>) -> Result {
        for key in [
            "position",
            "velocity",
            "spin",
            "aim",
            "turf_contact_start",
            "turf_contact_end",
        ] {
            input.vector(key, false)?;
        }
        input.boolean("valid")?;
        input.code("contact", 6)?;
        input.numbers(
            &[
                "ball_speed_mps",
                "launch_angle_rad",
                "launch_direction_rad",
                "spin_rate_rad_s",
                "spin_axis_rad",
                "club_speed_mps",
                "club_speed_at_ball_mps",
                "smash_factor",
                "club_path_rad",
                "attack_angle_rad",
                "face_angle_rad",
                "dynamic_loft_rad",
                "face_to_path_rad",
                "spin_loft_rad",
                "strike_toe_m",
                "strike_up_m",
                "low_point_ahead_m",
                "low_point_height_m",
                "turf_entry_behind_m",
                "turf_contact_depth_m",
                "interference",
                "ball_temperature_c",
            ],
            true,
        )
    }

    fn ball(input: &Fields<'_>) -> Result {
        input.numbers(&["mass_kg", "radius_m", "inertia_factor"], true)
    }

    fn club(input: &Fields<'_>) -> Result {
        input.string("id")?;
        input.code("category", 6)?;
        input.numbers(
            &[
                "loft_rad",
                "length_m",
                "head_mass_kg",
                "cor",
                "cor_speed_slope_delta",
                "cor_falloff_toe",
                "cor_falloff_up",
                "cg_depth_m",
                "cg_up_m",
                "cg_toe_m",
                "moi_vertical",
                "moi_heel_toe",
                "moi_forward",
                "bulge_radius_m",
                "roll_radius_m",
                "face_center_height_m",
                "face_height_m",
                "face_half_width_m",
                "face_friction",
                "tangential_restitution_up",
                "tangential_restitution_toe",
                "tangential_restitution_speed_slope",
                "arc_radius_m",
                "sole_width_m",
                "sole_bounce_rad",
            ],
            true,
        )
    }

    fn delivery(input: &Fields<'_>) -> Result {
        input.numbers(
            &[
                "club_speed_mps",
                "path_rad",
                "attack_rad",
                "face_rad",
                "dynamic_loft_rad",
                "dynamic_lie_rad",
                "strike_toe_m",
                "sole_height_m",
            ],
            true,
        )
    }

    fn physics_lie(input: &Fields<'_>) -> Result {
        input.surface("surface")?;
        input.numbers(
            &[
                "ball_height_m",
                "grass_height_m",
                "grass_density",
                "sand_firmness",
            ],
            true,
        )
    }

    fn ball_lie(input: &Fields<'_>) -> Result {
        input.vector("spot", true)?;
        input.surface("surface")?;
        input.code("sit", 3)?;
        input.code("divot", 4)?;
        input.numbers(
            &[
                "ball_height_m",
                "grass_height_m",
                "grass_density",
                "sand_firmness",
            ],
            false,
        )
    }

    fn course(input: &Fields<'_>) -> Result {
        for key in ["id", "revision"] {
            input.string(key)?;
        }
        Ok(())
    }

    fn conditions(input: &Fields<'_>, accepts_integer: bool) -> Result {
        let kind = input.string("kind")?;
        if kind != "constant_air" {
            return Err(input.error("kind", &format!("unknown conditions {kind:?}")));
        }
        air_sample(&input.dict("air")?, accepts_integer)?;
        input.rows("gusts", |gust| {
            gust.numbers(&["start", "end"], accepts_integer)?;
            gust.vector("gust", true)
        })
    }

    fn air_sample(input: &Fields<'_>, accepts_integer: bool) -> Result {
        input.numbers(
            &[
                "temperature_c",
                "pressure_pa",
                "relative_humidity",
                "wind_reference_height_m",
                "roughness_length_m",
            ],
            accepts_integer,
        )?;
        input.vector("mean_wind_mps", true)?;
        input.vector("gust_mps", true)
    }

    fn ground(input: &Fields<'_>, accepts_integer: bool) -> Result {
        let mut current = Fields {
            dict: input.dict,
            path: input.path.clone(),
        };
        while accepts_integer && current.string("kind")? == "mown_ground" {
            current = current.dict("ground")?;
        }
        let input = &current;
        match input.string("kind")? {
            "plane" => plane(input, accepts_integer),
            "practice_ground" => {
                plane(&input.dict("plane")?, accepts_integer)?;
                input.vector("pad_centre", true)?;
                input.vector2("pad_gradient")?;
                input.numbers(&["flat_radius_m", "blend_radius_m"], accepts_integer)
            }
            "course_ground" => {
                if input.dict.get("course").is_some() {
                    course(&input.dict("course")?)?;
                }
                input.numbers(&["firmness", "moisture", "green_speed_m"], accepts_integer)
            }
            kind => Err(input.error("kind", &format!("unknown ground {kind:?}"))),
        }
    }

    fn plane(input: &Fields<'_>, accepts_integer: bool) -> Result {
        if input.string("kind")? != "plane" {
            return Err(input.error("kind", "expected plane"));
        }
        sample_ground(&input.dict("base")?, accepts_integer)?;
        input.vector("origin", true)?;
        input.rows("patches", |patch| {
            patch.vector2("min")?;
            patch.vector2("max")?;
            sample_ground(&patch.dict("sample")?, accepts_integer)
        })?;
        input.rows("trunks", |trunk| {
            trunk.vector2("c")?;
            trunk.numbers(&["r", "h"], accepts_integer)
        })?;
        input.rows("canopies", |canopy| {
            canopy.vector("c", true)?;
            canopy.numbers(&["r", "d"], accepts_integer)
        })?;
        input.nullable("zones", zones)
    }

    fn sample_ground(input: &Fields<'_>, accepts_integer: bool) -> Result {
        input.surface("surface")?;
        input.vector("normal", true)?;
        input.numbers(
            &[
                "height_m",
                "firmness",
                "moisture",
                "green_speed_m",
                "grass_height_m",
                "grass_density",
            ],
            accepts_integer,
        )
    }

    fn zones(input: &Fields<'_>) -> Result {
        input.code("outside", Zone::OutOfBounds as usize + 1)?;
        let kinds = input.read("kinds", "expected PackedInt32Array", |value| match value {
            Variant::PackedInt32Array(values) => Some(values.as_slice()),
            _ => None,
        })?;
        let polygons = input.items("polygons")?;
        if polygons.len() != kinds.len() {
            return Err(input.error("polygons", "expected one polygon per zone kind"));
        }
        for (index, (&kind, polygon)) in kinds.iter().zip(polygons).enumerate() {
            if !(0..=Zone::OutOfBounds as i32).contains(&kind) {
                return Err(input.error(&format!("kinds[{index}]"), "unknown zone"));
            }
            let rectangle = match polygon {
                Variant::PackedVector2Array(polygon)
                    if polygon.values.iter().flatten().all(|n| n.is_finite()) =>
                {
                    matches!(polygon.values.as_slice(), [[x0, z0], lower_right, [x1, z1], upper_left]
                    if *lower_right == [*x1, *z0] && *upper_left == [*x0, *z1])
                }
                _ => false,
            };
            if !rectangle {
                return Err(input.error(&format!("polygons[{index}]"), "expected rectangular zone"));
            }
        }
        Ok(())
    }

    fn shot(input: &Fields<'_>) -> Result {
        launch(&input.dict("launch")?)?;
        input.vector("rest_position", false)?;
        input.code("end_reason", EndReason::InvalidInput as usize + 1)?;
        input.surface("rest_surface")?;
        input.boolean("embedded")?;
        input.read("times", "expected PackedFloat64Array", |value| {
            matches!(value, Variant::PackedFloat64Array(_)).then_some(())
        })?;
        input.read("positions", "expected PackedVector3Array", |value| {
            matches!(value, Variant::PackedVector3Array(_)).then_some(())
        })?;
        input.rows("events", |event| {
            event.code("kind", EventKind::CupEntry as usize + 1)?;
            event.code("zone", Zone::OutOfBounds as usize + 1)?;
            event.number("time_s", false)?;
            for key in ["position", "velocity", "spin"] {
                event.vector(key, false)?;
            }
            event.surface("surface")
        })?;
        input.rows("touchdowns", |touchdown| {
            touchdown.numbers(&["time_s", "depth_m"], false)?;
            for key in ["position", "contact_point", "velocity"] {
                touchdown.vector(key, false)?;
            }
            touchdown.surface("surface")
        })
    }

    fn world(input: &Fields<'_>) -> Result {
        let ground_fields = input.dict("ground")?;
        ground(&ground_fields, false)?;
        if ground_fields.string("kind")? != "course_ground" {
            input.nullable("lie", ball_lie)?;
        }
        conditions(&input.dict("air")?, false)?;
        input.vector("cup", false)?;
        input.number("clock_s", false)?;
        if input.dict.get("course").is_some() {
            course(&input.dict("course")?)?;
        }
        Ok(())
    }

    fn address(input: &Fields<'_>) -> Result {
        for setting in Setting::ALL {
            let key = setting.key();
            if input.dict.get(key).is_some() && !input.number(key, true)?.is_finite() {
                return Err(input.error(key, "expected finite setting"));
            }
        }
        Ok(())
    }

    fn stroke_input(input: &Fields<'_>) -> Result {
        input.club_id("club_id")?;
        address(&input.dict("address")?)?;
        let lie = input.dict("lie")?;
        ball_lie(&lie.dict("ball")?)?;
        lie.numbers(
            &[
                "slope_along_rad",
                "slope_across_rad",
                "ball_slope_along_rad",
            ],
            true,
        )?;
        for key in [
            "lead_foot_surface",
            "trail_foot_surface",
            "club_entry_surface",
        ] {
            lie.surface(key)?;
        }
        input.integer("attempt_seed")?;
        input.vector("aim", false)?;
        input.number("gust_time_s", true)?;
        input.boolean("flagstick_in")
    }

    fn execution(input: &Fields<'_>) -> Result {
        input.numbers(&["power", "timing_fault"], true)?;
        input.boolean("timed_out")?;
        input.boolean("has_strike")?;
        if matches!(input.get("has_strike")?, Variant::Bool(true)) {
            input.vector2("strike_m")?;
        }
        Ok(())
    }

    fn stroke_facade(call: &str, input: &Fields<'_>, output: &Fields<'_>) -> Result {
        world(&input.dict("world")?)?;
        match call {
            "stroke.drop" => {
                input.vector("spot", false)?;
                input.number("knee_height_m", true)?;
                output.vector("first", false)?;
                output.vector("rest", false)
            }
            "stroke.place" => {
                input.vector("spot", false)?;
                input.integer("seed_value")?;
                ball_lie(output)
            }
            "stroke.launch" | "stroke.play" => {
                stroke_input(&input.dict("input")?)?;
                execution(&input.dict("execution")?)?;
                if call == "stroke.launch" {
                    return launch(output);
                }
                shot(&output.dict("playback")?)?;
                let outcome = output.dict("outcome")?;
                outcome.vector("start", false)?;
                outcome.vector("rest", false)?;
                outcome.vector("penalty_entry", false)?;
                outcome.code("end", 4)?;
                outcome.surface("rest_surface")?;
                outcome.numbers(&["total_m", "carry_m", "ball_radius_m"], true)?;
                outcome.boolean("embedded")?;
                outcome.rows("marks", |mark| {
                    mark.vector("start", false)?;
                    mark.vector("end", false)?;
                    mark.code("kind", 2)?;
                    mark.surface("surface")?;
                    mark.number("depth_m", true)?;
                    Ok(())
                })?;
                output.number("fault", true)?;
                output.integer("quality")?;
                output.boolean("fat")
            }
            "stroke.swing_spec" => {
                stroke_input(&input.dict("input")?)?;
                let assists = input.dict("assists")?;
                assists.number("window_scale", true)?;
                assists.code("strike_mode", 2)?;
                output.numbers(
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
                for name in [
                    "drift_bias_m",
                    "drift_start_sd_m",
                    "drift_slide_sd_mps",
                    "wobble_m",
                ] {
                    output.vector2(name)?;
                }
                output.boolean("steer_vertical")?;
                output.code("strike_mode", 2)
            }
            "stroke.preview" => {
                stroke_input(&input.dict("input")?)?;
                input.vector("target", false)?;
                input.nullable("stock_address", address)?;
                preview(output)
            }
            _ => Err(format!("call: unknown stroke call {call:?}")),
        }
    }

    fn preview(output: &Fields<'_>) -> Result {
        output.numbers(
            &[
                "carry_m",
                "carry_to_target_m",
                "roll_m",
                "target_distance_m",
                "plays_like_m",
                "hint_carry_m",
                "hint_apex_m",
                "hint_offline_m",
            ],
            true,
        )?;
        output.vector("wind_aloft_mps", false)?;
        output.vector("wind_here_mps", false)?;
        output.integer("aloft")?;
        output.boolean("has_hint")?;
        output.read("putt_line", "expected PackedVector3Array", |value| {
            matches!(value, Variant::PackedVector3Array(_)).then_some(())
        })?;

        if output.dict.get("operands").is_none() {
            return Ok(());
        }
        let operands = output.dict("operands")?;
        operands.nullable("launch", launch)?;
        for key in ["carry_m", "carry_to_target_m", "carry_standard_m"] {
            if operands.dict.get(key).is_some() {
                operands.number(key, true)?;
            }
        }
        for key in ["roll", "mine", "theirs"] {
            if operands.dict.get(key).is_some() {
                let operand = operands.dict(key)?;
                operand.nullable("launch", launch)?;
                if key == "roll" {
                    operand.vector("rest_position", false)?;
                } else {
                    operand.numbers(&["carry_m", "apex_height_m", "total_side_m"], true)?;
                }
            }
        }
        if operands.dict.get("standard_launch").is_some() {
            operands.nullable("standard_launch", launch)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_recordings_with_conflicting_proofs_withhold_the_id() {
        let key = "physics/strokes";
        let call = "shot_integrator.run";
        let id = "one-stable-id";
        let mut recordings = Recordings {
            copies: vec![case_hash(id); 2],
            admitted: Precision::default(),
        };
        recordings.admitted.insert(call, "contact", id);
        let mut second_recording = Precision::default();
        second_recording.insert(call, "obstacle contact", id);
        recordings.admitted.merge(second_recording);

        let mut summary = String::new();
        let blocks = recordings.blocks(key, &mut summary).unwrap();
        assert!(blocks.is_empty());
        let hash = golf_sim_base::digest::sha256_hex(id.as_bytes());
        assert!(
            summary.contains(&format!("{key} withheld SHA-256 {hash}"))
                && summary.contains("conflicting rules")
                && summary.contains("(contact)")
                && summary.contains("(obstacle contact)"),
            "{summary}"
        );
        assert!(!summary.contains(id), "{summary}");
    }
}
