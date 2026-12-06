//! Runners for recorded corpus fixtures, selected by the fixture header.

#![cfg_attr(
    not(test),
    forbid(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo
    ),
    deny(clippy::indexing_slicing)
)]

mod case_fields;
mod console;
mod course;
mod courses;
mod days;
mod foundation;
mod generator;
pub mod hole;
pub mod physics;
mod precision;
mod projection;
mod range;
mod read;
mod round;
pub mod rules;
mod scheme_holes;
pub mod schemes;
pub mod stroke;
pub mod swing;
mod tools;
mod world;

use std::{
    collections::BTreeSet,
    error::Error,
    path::{Path, PathBuf},
    sync::Arc,
};

use golf_sim_base::{
    corpus, local_data,
    variant::{Dict, Variant},
};

use golf_sim_conditions::grounds::CourseGround;
use golf_sim_course::course::Course;

use crate::tolerance::{
    self, CaseOutcome, CheckReport, Departures, DriftReport, Fixture, PrecisionDepartureRule,
};

use self::courses::Courses;
use self::precision::{Precision, PrecisionCall, Proof};

pub use precision::rebuild_precision;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The ground sampler that the reference's tests define for themselves.
const TEST_SAMPLER: &str = "test_sampler";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Runner {
    Variant,
    MathPrims,
    SeedStreams,
    GeometryCases,
    CourseGrids,
    CourseQueries,
    PhysicsValues,
    PhysicsFlight,
    PhysicsContact,
    PhysicsImpact,
    PhysicsFacade,
    PhysicsStrokes,
    WorldConstant,
    StrokeDelivery,
    StrokeChannels,
    StrokeFacade,
    StrokeAdvise,
    StrokePlan,
    SwingStreams,
    SwingSchemes,
    RulesTransitions,
    RulesRelief,
    RecordsHoles,
    HoleAdvice,
    HoleObserve,
    TracesHole,
    TracesRound,
    TracesRange,
    DaysExported,
    WorldRound,
    RecordsRounds,
    RecordsSchemeHoles,
    GeneratorEngine,
    GeneratorTerrain,
    GeneratorPasses,
    GeneratorChecks,
    GeneratorAnalysis,
    GeneratorRounds,
    ToolsProbe,
    ToolsStrategy,
}

impl Runner {
    fn projects(self) -> bool {
        matches!(
            self,
            Self::MathPrims
                | Self::SeedStreams
                | Self::GeometryCases
                | Self::RulesRelief
                | Self::StrokeAdvise
                | Self::StrokePlan
                | Self::RecordsHoles
                | Self::HoleAdvice
                | Self::HoleObserve
                | Self::TracesHole
                | Self::TracesRound
                | Self::TracesRange
                | Self::DaysExported
                | Self::WorldRound
                | Self::RecordsRounds
                | Self::RecordsSchemeHoles
                | Self::GeneratorEngine
                | Self::GeneratorTerrain
                | Self::GeneratorPasses
                | Self::GeneratorChecks
                | Self::GeneratorAnalysis
                | Self::GeneratorRounds
                | Self::ToolsProbe
                | Self::ToolsStrategy
        )
    }

    fn for_key(key: &str) -> Result<Self> {
        Ok(match key {
            "variant" | "variant/digests" => Self::Variant,
            "math/prims" => Self::MathPrims,
            "seed/streams" => Self::SeedStreams,
            "geometry/cases" => Self::GeometryCases,
            "course/grids" => Self::CourseGrids,
            "course/queries" => Self::CourseQueries,
            "physics/values" => Self::PhysicsValues,
            "physics/flight" => Self::PhysicsFlight,
            "physics/contact" => Self::PhysicsContact,
            "physics/impact" => Self::PhysicsImpact,
            "physics/facade" => Self::PhysicsFacade,
            "physics/strokes" => Self::PhysicsStrokes,
            "world/constant" => Self::WorldConstant,
            "stroke/delivery" => Self::StrokeDelivery,
            "stroke/channels" => Self::StrokeChannels,
            "stroke/facade" => Self::StrokeFacade,
            "stroke/advise" => Self::StrokeAdvise,
            "stroke/plan" => Self::StrokePlan,
            "swing/streams" => Self::SwingStreams,
            "swing/schemes" | "swing/weighted_club" => Self::SwingSchemes,
            "rules/transitions" => Self::RulesTransitions,
            "rules/relief" => Self::RulesRelief,
            "records/holes" => Self::RecordsHoles,
            "hole/advice" => Self::HoleAdvice,
            "hole/observe" => Self::HoleObserve,
            "traces/hole" => Self::TracesHole,
            "traces/round" => Self::TracesRound,
            "traces/range" => Self::TracesRange,
            "days/exported" => Self::DaysExported,
            "world/round" => Self::WorldRound,
            "records/rounds" => Self::RecordsRounds,
            "records/scheme_holes" => Self::RecordsSchemeHoles,
            "generator/engine" => Self::GeneratorEngine,
            "generator/terrain" => Self::GeneratorTerrain,
            "generator/passes-a" | "generator/passes-b" | "generator/passes-c" => {
                Self::GeneratorPasses
            }
            "generator/checks" => Self::GeneratorChecks,
            "generator/analysis" => Self::GeneratorAnalysis,
            "generator/rounds" => Self::GeneratorRounds,
            "tools/probe" => Self::ToolsProbe,
            "tools/strategy" => Self::ToolsStrategy,
            _ => return Err(format!("no corpus runner for fixture key {key:?}").into()),
        })
    }
}

pub struct FixtureRun {
    runner: Runner,
    layer: String,
    key: String,
    path: PathBuf,
    header_course: Option<Dict>,
    courses: Courses,
    testdata: PathBuf,
    header: Dict,
    query_checks: course::QueryChecks,
    scratch: Option<generated::WithDepartures>,
    impact_base_read_only: bool,
    precision_departures: Vec<PrecisionDepartureRule>,
    stroke_limits: Option<tolerance::Layer>,
    precision_scan: Option<Precision>,
    tunable_departures: Option<physics::values::TunableDepartures>,
    local_cases: BTreeSet<String>,
}

impl FixtureRun {
    pub fn read(path: &Path, layer: Option<&str>, course_dirs: &[PathBuf]) -> Result<Self> {
        let (fixture, local_cases) = corpus::read_naming_local(path)?;
        Ok(Self {
            local_cases,
            ..Self::from_fixture(path, layer, course_dirs, fixture)?
        })
    }

    /// Checks every case of the fixture as a case of the local data root: real-course data, whose
    /// hole records are checked stroke by stroke (ADR 0009). A consumer's cache of its real-course
    /// recordings is checked this way.
    pub fn as_local(mut self) -> Self {
        self.local_cases = self
            .cases()
            .map(|case| projection::id(case).to_owned())
            .collect();
        self
    }

    fn is_local(&self, case: &Dict) -> bool {
        self.local_cases.contains(projection::id(case))
    }

    fn from_fixture(
        path: &Path,
        layer: Option<&str>,
        course_dirs: &[PathBuf],
        fixture: Variant,
    ) -> Result<Self> {
        let Variant::Dict(header) = fixture else {
            return Err("fixture header: expected dictionary".into());
        };
        let key = header
            .get("layer")
            .and_then(Variant::as_str)
            .ok_or("fixture layer: expected string")?;
        let runner = Runner::for_key(key)?;
        let fixture_layer = key.split_once('/').map_or(key, |(layer, _)| layer);
        if let Some(layer) = layer
            && layer != fixture_layer
        {
            return Err(format!(
                "fixture key {key:?} belongs to layer {fixture_layer:?}, requested {layer:?}"
            )
            .into());
        }
        let testdata = testdata_for(path);
        let roots = if course_dirs.is_empty() {
            default_course_roots(&testdata)
        } else {
            course_dirs.to_vec()
        };
        let header_course = child(&header, "oracle")
            .and_then(|oracle| child(oracle, "course"))
            .cloned();
        let scratch = generated::WithDepartures::prepare(&testdata, runner, &header)?;
        let tunable_departures = (runner == Runner::PhysicsValues)
            .then(|| {
                physics::values::TunableDepartures::new(
                    &header,
                    Departures::load(&testdata)?.field_departure,
                )
            })
            .transpose()?;
        let impact_base_read_only = physics::impact::base_read_only(&header);
        let stroke_limits = matches!(
            runner,
            Runner::PhysicsStrokes | Runner::PhysicsFacade | Runner::StrokeFacade
        )
        .then(|| tolerance::Layer::for_fixture(&testdata, key))
        .transpose()?;
        let precision_departures: Vec<_> = if stroke_limits.is_some() {
            Departures::load(&testdata)?
                .precision_departure
                .into_iter()
                .filter(|rule| rule.fixture == key)
                .collect()
        } else {
            Vec::new()
        };
        precision::verify_ledger(key, &precision_departures)?;
        Ok(Self {
            runner,
            layer: fixture_layer.to_owned(),
            key: key.to_owned(),
            path: path.to_owned(),
            header_course,
            courses: Courses::new(roots, course_dirs),
            testdata,
            header,
            query_checks: course::QueryChecks::default(),
            scratch,
            tunable_departures,
            impact_base_read_only,
            precision_departures,
            stroke_limits,
            precision_scan: None,
            local_cases: BTreeSet::new(),
        })
    }

    /// Cases from the loaded fixture, before projection or departure filtering.
    pub fn cases(&self) -> impl ExactSizeIterator<Item = &Dict> {
        projection::rows(&self.header)
    }

    pub fn check(self) -> Result<CheckReport> {
        self.check_observing(|_| {})
    }

    pub fn check_observing(mut self, observe: impl FnMut(&Dict)) -> Result<CheckReport> {
        self.check_with(observe)
    }

    fn check_with(&mut self, mut observe: impl FnMut(&Dict)) -> Result<CheckReport> {
        let header = std::mem::take(&mut self.header);
        if self.runner == Runner::Variant {
            return self.comparison(header).check(&self.layer, |case| {
                observe(case);
                tolerance::variant_snapshot(case)
            });
        }
        if self.runner.projects() {
            let mut projected = self.project(&header, false)?;
            return projected.fixture().check_cases(&self.layer, |case| {
                observe(case);
                projected.outcome(case)
            });
        }
        let prepared = self.primary_course(&header);
        let prepared = prepared
            .as_deref()
            .map(|course| PreparedCourse::new(course, self.runner));
        let fixture = self.comparison(header);
        let layer = self.layer.clone();
        let verify_precision =
            self.precision_scan.is_none() && !self.precision_departures.is_empty();
        let report = fixture.check_cases_verifying_precision(&layer, verify_precision, |case| {
            observe(case);
            self.run(case, false, prepared.as_ref())
        });
        if self.runner == Runner::CourseQueries {
            let bounds = self.query_checks.finish();
            let report = report?;
            bounds?;
            Ok(report)
        } else {
            report
        }
    }

    pub fn drift(mut self) -> Result<DriftReport> {
        let header = std::mem::take(&mut self.header);
        if self.runner.projects() {
            let mut projected = self.project(&header, true)?;
            return projected
                .fixture()
                .drift_cases(&self.layer, |case| projected.outcome(case));
        }
        let prepared = self.primary_course(&header);
        let prepared = prepared
            .as_deref()
            .map(|course| PreparedCourse::new(course, self.runner));
        let fixture = self.comparison(header);
        let layer = self.layer.clone();
        let report = fixture.drift_cases(&layer, |case| self.run(case, true, prepared.as_ref()));
        if self.runner == Runner::CourseQueries {
            let _ = self.query_checks.finish();
        }
        report
    }

    fn comparison(&self, header: Dict) -> Fixture {
        let testdata = self.scratch.as_ref().map_or_else(
            || self.testdata.clone(),
            generated::WithDepartures::testdata,
        );
        Fixture::from_header(header, testdata)
    }

    fn project(&mut self, header: &Dict, drift: bool) -> Result<projection::Projection> {
        // Recorded actions can diverge after a model change, before the projected values are compared.
        let listed = Departures::load(&self.testdata)?;
        let listed = listed.cases_for(&self.key);

        let mut excluded = std::collections::BTreeMap::new();
        for (index, case) in projection::rows(header).enumerate() {
            if listed.contains_key(projection::id(case)) {
                excluded.insert(index, Ok(CaseOutcome::from(Variant::Nil)));
            } else if self.runner == Runner::RulesRelief {
                match case_fields::validate(self.runner, case) {
                    Err(message) => {
                        excluded.insert(index, Err(message));
                    }
                    Ok(()) => match self.case_course(case).map_err(|missing| *missing) {
                        Err(NoCourse::Outcome(outcome)) => {
                            excluded.insert(index, Ok(outcome));
                        }
                        Err(NoCourse::Malformed(message)) => {
                            excluded.insert(index, Err(message));
                        }
                        Ok(_) => {}
                    },
                }
            }
        }
        let replay = (!excluded.is_empty()).then(|| projection::replay_header(header, &excluded));
        let replay = replay.as_ref().unwrap_or(header);
        let (pairs, tolerance_layer) = match self.runner {
            Runner::MathPrims | Runner::SeedStreams | Runner::GeometryCases => (
                projection::rows(replay)
                    .map(|case| {
                        foundation::project(self.runner, case, drift).map(projection::compared)
                    })
                    .collect(),
                None,
            ),
            Runner::RulesRelief => (rules::project(self, replay, drift)?, Some("relief")),
            Runner::RecordsHoles => (hole::records(self, replay, drift)?, Some("hole")),
            Runner::StrokeAdvise => (stroke::advise(self, replay)?, None),
            Runner::StrokePlan => (stroke::plan(self, replay, drift)?, None),
            Runner::HoleAdvice | Runner::HoleObserve => {
                (hole::addresses(self, replay, drift)?, None)
            }
            Runner::TracesHole => (console::traces(self, replay)?, Some("console")),
            Runner::TracesRound => (console::round_traces(self, replay)?, Some("console")),
            Runner::TracesRange => (range::traces(replay)?, None),
            Runner::DaysExported => (days::exported(self, replay)?, None),
            Runner::WorldRound => (round::worlds(self, replay)?, None),
            Runner::RecordsRounds => (hole::rounds(self, replay)?, None),
            Runner::RecordsSchemeHoles => (scheme_holes::run(self, replay), None),
            Runner::GeneratorEngine => (generator::engine(self, replay)?, None),
            Runner::GeneratorTerrain => (generator::terrain(self, replay), None),
            Runner::GeneratorPasses => (generator::pass_runs(self, replay)?, None),
            Runner::GeneratorChecks => (generator::check_runs(self, replay)?, None),
            Runner::GeneratorAnalysis => (generator::analysis(self, replay), None),
            Runner::GeneratorRounds => (generator::round_runs(self, replay)?, None),
            Runner::ToolsProbe => (tools::probe(self, replay), None),
            Runner::ToolsStrategy => (tools::strategy_cases(self, replay), None),
            _ => return Err("runner uses unprojected output".into()),
        };
        let departures = if self.runner == Runner::RulesRelief {
            projection::rows(header)
                .filter(|case| rules::uses_generated_stroke(case))
                .map(|case| (projection::id(case), "requires the day generator"))
                .collect()
        } else {
            Vec::new()
        };
        projection::Projection::prepare(
            header,
            &self.testdata,
            tolerance_layer,
            pairs,
            departures,
            excluded,
        )
    }

    fn companion(&self, key: &str) -> Result<Variant> {
        let file = self.path.file_name().ok_or("fixture has no filename")?;
        let candidate = self
            .path
            .parent()
            .filter(|dir| dir.ends_with(&self.key))
            .and_then(|dir| dir.parent()?.parent())
            .map(|root| root.join(key));
        let path = candidate
            .into_iter()
            .flat_map(|dir| [dir.join(file), dir.join("fixture.bin")])
            .find(|path| path.is_file())
            .unwrap_or_else(|| self.testdata.join(key).join("fixture.bin"));
        let companion =
            corpus::read(&path).map_err(|error| format!(
                "companion {key:?}: {error}. Expected corpus layout <root>/{key}/fixture.bin beside <root>/{}/fixture.bin",
                self.key,
            ))?;
        if companion
            .as_dict()
            .and_then(|header| header.get("layer"))
            .and_then(Variant::as_str)
            != Some(key)
        {
            return Err(
                format!("{}: expected companion fixture key {key:?}", path.display()).into(),
            );
        }
        Ok(companion)
    }

    fn require_course(&mut self, case: &Dict) -> Result<Arc<Course>> {
        self.resolve_course(case)?
            .ok_or_else(|| "fixture has no course identity".into())
    }

    fn resolve_course(&mut self, case: &Dict) -> Result<Option<Arc<Course>>> {
        self.case_course(case).map_err(|missing| match *missing {
            NoCourse::Outcome(CaseOutcome::Refused(reason)) | NoCourse::Malformed(reason) => {
                reason.into()
            }
            NoCourse::Outcome(CaseOutcome::ModifiedCourse { course, revision }) => {
                format!("modified copy of {course}, revision {revision:?}").into()
            }
            NoCourse::Outcome(_) => "unexpected course lookup outcome".into(),
        })
    }

    fn case_course(
        &mut self,
        case: &Dict,
    ) -> std::result::Result<Option<Arc<Course>>, Box<NoCourse>> {
        let Some(identity) = course_identity(case).or(self.header_course.as_ref()) else {
            return Ok(None);
        };
        let (id, revision) =
            course_key(identity).map_err(|error| Box::new(NoCourse::Malformed(error.into())))?;
        let (id, revision) = (id.to_owned(), revision.to_owned());
        self.open_course(&id, &revision)
            .map(Some)
            .map_err(|outcome| Box::new(NoCourse::Outcome(*outcome)))
    }

    /// A course by its identity, or the outcome of a case on a course the check cannot open: a
    /// refusal, or a modified copy of a course it has.
    fn open_course(
        &mut self,
        id: &str,
        revision: &str,
    ) -> std::result::Result<Arc<Course>, Box<CaseOutcome>> {
        let outcome = match self.courses.open(id, revision) {
            Ok(Some(course)) => return Ok(course),
            Ok(None) if self.courses.is_modified_copy(id, revision) => {
                CaseOutcome::ModifiedCourse {
                    course: id.to_owned(),
                    revision: revision.to_owned(),
                }
            }
            Ok(None) => CaseOutcome::Refused(missing_course(id, revision)),
            Err(reason) => CaseOutcome::Refused(reason),
        };
        Err(Box::new(outcome))
    }

    fn primary_course(&mut self, header: &Dict) -> Option<Arc<Course>> {
        if !matches!(
            self.runner,
            Runner::CourseQueries | Runner::WorldConstant | Runner::StrokeFacade
        ) {
            return None;
        }
        let identity = self
            .header_course
            .as_ref()
            .or_else(|| projection::rows(header).find_map(course_identity))?;
        let (id, revision) = course_key(identity).ok()?;
        self.courses.open(id, revision).ok().flatten()
    }

    fn run(
        &mut self,
        case: &Dict,
        drift: bool,
        prepared: Option<&PreparedCourse<'_>>,
    ) -> Result<CaseOutcome> {
        let precision_runner = matches!(
            self.runner,
            Runner::PhysicsFacade | Runner::PhysicsStrokes | Runner::StrokeFacade
        );
        let unsupported = self.unsupported_sampler(case);
        if unsupported.is_none() {
            case_fields::validate(self.runner, case)?;
        }
        let resolved = match unsupported {
            Some(outcome) => Err(Box::new(NoCourse::Outcome(outcome))),
            None => {
                if precision_runner && let Err(error) = precision::validate_case(self.runner, case)
                {
                    if let Some(scan) = &mut self.precision_scan {
                        scan.malformed(projection::id(case), &error);
                    }
                    return Err(error.into());
                }
                self.case_course(case)
            }
        };
        let resolved = match resolved {
            Ok(course) => course,
            Err(missing) => {
                let refusal = match *missing {
                    NoCourse::Outcome(outcome) => outcome,
                    NoCourse::Malformed(message) => return Err(message.into()),
                };
                if !drift && self.precision_scan.is_none() && self.precision_rule(case).is_some() {
                    let reason = match refusal {
                        CaseOutcome::Refused(reason) | CaseOutcome::TestSampler(reason) => reason,
                        CaseOutcome::ModifiedCourse { course, revision } => {
                            format!("modified copy of {course}, revision {revision:?}")
                        }
                        _ => "unexpected course lookup outcome".into(),
                    };
                    return Err(format!(
                        "listed precision departure could not be verified: {reason}"
                    )
                    .into());
                }
                return Ok(refusal);
            }
        };
        let course = resolved.as_deref();
        if precision_runner
            && course.is_none()
            && let Some(input) = child(case, "input")
        {
            let world = child(input, "world");
            if world
                .or(Some(input))
                .and_then(|input| child(input, "ground"))
                .map(unwrapped_ground)
                .and_then(|ground| ground.get("kind"))
                .and_then(Variant::as_str)
                == Some("course_ground")
            {
                let path = if world.is_some() {
                    "input.world.ground.course"
                } else {
                    "input.ground.course"
                };
                let error = format!("{path}: missing course identity");
                if let Some(scan) = &mut self.precision_scan {
                    scan.malformed(projection::id(case), &error);
                }
                return Err(error.into());
            }
        }
        let prepared = prepared
            .filter(|prepared| course.is_some_and(|course| std::ptr::eq(course, prepared.course)));
        let shared_ground = prepared.and_then(|prepared| prepared.ground.as_ref());

        if self.stroke_limits.is_some() {
            let call = PrecisionCall::of(case);
            if let Some(mut scan) = self.precision_scan.take() {
                let result = call.map(|call| self.scan_precision(case, course, call, &mut scan));
                self.precision_scan = Some(scan);
                if let Some(result) = result {
                    return result;
                }
            } else if let Some(rule) = self.precision_rule(case) {
                let call = call.filter(|call| rule.call == call.name).ok_or_else(|| {
                    format!(
                        "listed precision departure expects call {:?}, found {:?}",
                        rule.call,
                        case.get("call")
                    )
                })?;
                let proof = self
                    .prove_precision(case, course, call, drift)?
                    .ok_or("listed precision departure no longer has an over-bound checkpoint")?;
                if proof.threshold != rule.threshold {
                    return Err(format!(
                        "expected verified {}, found {}: {}",
                        rule.threshold, proof.threshold, proof.change
                    )
                    .into());
                }
                return Ok(proof.outcome());
            }
        }

        Ok(match self.runner {
            Runner::Variant => tolerance::variant_snapshot(case)?,
            Runner::CourseGrids => {
                course::grids(course.ok_or("fixture has no course identity")?, case)?
            }
            Runner::CourseQueries => {
                let course = course.ok_or("fixture has no course identity")?;
                let fallback;
                let queries = if let Some(queries) = prepared.and_then(|p| p.queries.as_ref()) {
                    queries
                } else {
                    fallback = course::Queries::new(course);
                    &fallback
                };
                course::queries(queries, case, &mut self.query_checks, drift)?
            }
            Runner::PhysicsValues => {
                return self
                    .tunable_departures
                    .as_ref()
                    .ok_or("missing physics values comparison")?
                    .run(case, drift);
            }
            Runner::PhysicsFlight => physics::flight::replay(case)?,
            Runner::PhysicsContact => physics::contact::run(case, drift)?,
            Runner::PhysicsImpact => {
                physics::impact::compare(case, course, self.impact_base_read_only, drift)?
            }
            Runner::PhysicsFacade | Runner::PhysicsStrokes | Runner::StrokeFacade => {
                self.stroke_outcome(case, course, drift)?
            }
            Runner::WorldConstant => world::replay(case, course, shared_ground)?,
            Runner::StrokeDelivery => stroke::delivery::run(case)?,
            Runner::StrokeChannels => stroke::channels::run(case)?,
            Runner::SwingStreams => swing::run(case)?,
            Runner::SwingSchemes => schemes::run(case)?,
            Runner::RulesTransitions => rules::run(case, course, drift)?,
            Runner::MathPrims
            | Runner::SeedStreams
            | Runner::GeometryCases
            | Runner::RulesRelief
            | Runner::StrokeAdvise
            | Runner::StrokePlan
            | Runner::RecordsHoles
            | Runner::HoleAdvice
            | Runner::HoleObserve
            | Runner::TracesHole
            | Runner::TracesRound
            | Runner::TracesRange
            | Runner::DaysExported
            | Runner::WorldRound
            | Runner::RecordsRounds
            | Runner::RecordsSchemeHoles
            | Runner::GeneratorEngine
            | Runner::GeneratorTerrain
            | Runner::GeneratorPasses
            | Runner::GeneratorChecks
            | Runner::GeneratorAnalysis
            | Runner::GeneratorRounds
            | Runner::ToolsProbe
            | Runner::ToolsStrategy => {
                return Err("runner uses projected output".into());
            }
        }
        .into())
    }

    fn scan_precision(
        &self,
        case: &Dict,
        course: Option<&Course>,
        call: PrecisionCall,
        scan: &mut Precision,
    ) -> Result<CaseOutcome> {
        let outcome = self.stroke_outcome(case, course, false);
        let outside = match &outcome {
            Ok(actual) => self
                .stroke_limits
                .as_ref()
                .ok_or("missing stroke tolerances")?
                .case_differs(case, actual, &self.layer)?,
            Err(_) => true,
        };
        if outside && let Ok(Some(proof)) = self.prove_precision(case, course, call, false) {
            scan.insert(call.name, proof.threshold, case);
            return Ok(proof.outcome());
        }
        outcome.map(Into::into)
    }

    fn precision_rule(&self, case: &Dict) -> Option<&PrecisionDepartureRule> {
        if self.precision_departures.is_empty() {
            return None;
        }
        let key = crate::tolerance::precision_key(case);
        self.precision_departures
            .iter()
            .find(|rule| rule.shots_sha256.contains(&key))
    }

    fn stroke_outcome(&self, case: &Dict, course: Option<&Course>, drift: bool) -> Result<Variant> {
        Ok(match self.runner {
            Runner::PhysicsStrokes => physics::strokes(case, course, drift)?,
            Runner::PhysicsFacade => physics::facade(case, course, drift)?,
            Runner::StrokeFacade => stroke::facade_with_limits(
                case,
                course,
                drift,
                self.stroke_limits
                    .as_ref()
                    .ok_or("missing stroke tolerances")?,
            )?,
            _ => return Err("expected a stroke runner".into()),
        })
    }

    fn prove_precision(
        &self,
        case: &Dict,
        course: Option<&Course>,
        call: PrecisionCall,
        drift: bool,
    ) -> Result<Option<Proof>> {
        if call.recorded_launch {
            return self.prove_recorded_launch(case, course, drift).map(Some);
        }
        let raw = self.stroke_outcome(case, course, true)?;
        let actual = self.stroke_outcome(case, course, false)?;
        let step_scale = if self.runner == Runner::PhysicsStrokes {
            match child(case, "input").and_then(|input| input.get("step_scale")) {
                Some(Variant::Float(value)) => value.value(),
                Some(Variant::Int(value)) => value.value() as f64,
                _ => return Err("missing integrator step scale".into()),
            }
        } else {
            1.0
        };
        let expected = case.get("output").ok_or("missing stroke output")?;
        let rounding = physics::playback::check_initial_rounding(expected, &raw, |precision| {
            physics::replay_first_event(case, course, None, precision)
        });
        let limits = self
            .stroke_limits
            .as_ref()
            .ok_or("missing stroke tolerances")?;
        let proof = match physics::playback::verify_response(
            expected,
            &actual,
            limits,
            step_scale,
            |checkpoint| physics::replay_checkpoint(case, course, None, checkpoint),
        ) {
            Ok(proof) => proof,
            Err(failure) => Some(
                physics::playback::verify_first_contact(
                    expected,
                    &actual,
                    &raw,
                    limits,
                    step_scale,
                    |precision| physics::replay_first_event(case, course, None, precision),
                    |checkpoint| physics::replay_checkpoint(case, course, None, checkpoint),
                )
                .or_else(|contact| {
                    physics::playback::verify_stop(
                        expected,
                        &actual,
                        &raw,
                        physics::playback::recorded_roll_from(case)?,
                        limits,
                        |start, precision| physics::replay_roll(case, course, start, precision),
                    )
                    .map(|()| physics::playback::VerifiedResponse {
                        threshold: "rolling stop",
                        first_over_bound: failure.clone(),
                    })
                    .or_else(|stop| {
                        physics::playback::verify_touchdown_tick(
                            expected,
                            &actual,
                            &raw,
                            limits,
                            step_scale,
                            |start, precision| {
                                physics::replay_touchdown(case, course, None, start, precision)
                            },
                        )
                        .map_err(|touchdown| {
                            format!(
                                "replay from recorded launch: {contact}; stop: {stop}; \
                                 touchdown: {touchdown}"
                            )
                        })
                    })
                })?,
            ),
        };
        let Some(proof) = proof else {
            return Ok(None);
        };
        let first =
            rounding.map_err(|failure| format!("replay from recorded launch passed; {failure}"))?;
        Ok(Some(Proof {
            threshold: proof.threshold,
            actual: if drift { raw } else { actual },
            change: format!(
                "float rounding ({}); first difference {first}; first over-bound {}",
                proof.threshold, proof.first_over_bound
            ),
        }))
    }

    fn prove_recorded_launch(
        &self,
        case: &Dict,
        course: Option<&Course>,
        drift: bool,
    ) -> Result<Proof> {
        let actual = self.stroke_outcome(case, course, true)?;
        let limits = self
            .stroke_limits
            .as_ref()
            .ok_or("missing stroke tolerances")?;
        let strike = match self.runner {
            Runner::PhysicsFacade => physics::verify_delivery(case, &actual, course, limits),
            Runner::StrokeFacade => stroke::verify_delivery(case, &actual, course, limits),
            _ => return Err("recorded-launch departure requires a delivered shot".into()),
        };
        let expected = case.get("output").ok_or("missing stroke output")?;
        let launch = physics::playback::playback(expected)
            .and_then(Variant::as_dict)
            .and_then(|shot| child(shot, "launch"))
            .map(physics::recorded_launch)
            .ok_or("missing recorded launch")??;
        let replay = |checkpoint| match self.runner {
            Runner::PhysicsFacade => match checkpoint {
                None => physics::facade_with_launch(case, course, false, Some(&launch)),
                Some(checkpoint) => {
                    physics::replay_checkpoint(case, course, Some(&launch), checkpoint)
                }
            },
            Runner::StrokeFacade => stroke::replay_from_launch(case, course, &launch, checkpoint),
            _ => Err("expected a delivered shot runner".into()),
        };
        let replayed =
            replay(None).map_err(|error| format!("replay from recorded launch: {error}"))?;
        let threshold = match physics::playback::verify_response(
            expected,
            &replayed,
            limits,
            1.0,
            |checkpoint| replay(Some(checkpoint)),
        ) {
            Ok(_) => "recorded launch",
            Err(_) if self.runner == Runner::PhysicsFacade => {
                let raw = physics::facade_with_launch(case, course, true, Some(&launch))?;
                match physics::playback::verify_first_contact(
                    expected,
                    &replayed,
                    &raw,
                    limits,
                    1.0,
                    |precision| physics::replay_first_event(case, course, Some(&launch), precision),
                    |checkpoint| replay(Some(checkpoint)),
                ) {
                    Ok(_) => "recorded launch, first contact",
                    Err(contact) => match physics::playback::verify_stop(
                        expected,
                        &replayed,
                        &raw,
                        physics::playback::recorded_roll_from(case)?,
                        limits,
                        |start, precision| physics::replay_roll(case, course, start, precision),
                    ) {
                        Ok(()) => "recorded launch, rolling stop",
                        Err(stop) => {
                            physics::playback::verify_touchdown_tick(
                                expected,
                                &replayed,
                                &raw,
                                limits,
                                1.0,
                                |start, precision| {
                                    physics::replay_touchdown(
                                        case,
                                        course,
                                        Some(&launch),
                                        start,
                                        precision,
                                    )
                                },
                            )
                            .map_err(|touchdown| {
                                format!(
                                    "replay from recorded launch: {contact}; stop: {stop}; \
                                     touchdown: {touchdown}"
                                )
                            })?;
                            "recorded launch, touchdown tick"
                        }
                    },
                }
            }
            Err(failure) => return Err(format!("replay from recorded launch: {failure}").into()),
        };
        strike
            .map_err(|failure| format!("strike: {failure}; replay from recorded launch passed"))?;
        Ok(Proof {
            threshold,
            actual: if drift { actual } else { replayed },
            change: "launch rounding at the strike, flight verified from the recorded launch"
                .into(),
        })
    }

    /// The refusal of a case whose world samples air or ground the core does not have. A
    /// reference test's own sampler is listed apart, out of the refusal limit.
    fn unsupported_sampler(&self, case: &Dict) -> Option<CaseOutcome> {
        let input = child(case, "input")?;
        if self.runner == Runner::PhysicsImpact {
            return physics::impact::unsupported_ground(input).map(CaseOutcome::Refused);
        }
        let (air, ground, ground_kinds): (_, _, &[_]) = match self.runner {
            Runner::WorldConstant
            | Runner::StrokeDelivery
            | Runner::StrokeFacade
            | Runner::StrokeAdvise
            | Runner::StrokePlan => {
                let world = child(input, "world")?;
                (
                    child(world, "air"),
                    child(world, "ground"),
                    &["course_ground", "practice_ground", "plane"],
                )
            }
            Runner::PhysicsFacade | Runner::PhysicsStrokes => (
                child(input, "conditions"),
                child(input, "ground"),
                &["course_ground", "practice_ground", "plane"],
            ),
            _ => return None,
        };
        let ground = if matches!(self.runner, Runner::PhysicsFacade | Runner::PhysicsStrokes) {
            ground.map(unwrapped_ground)
        } else {
            ground
        };
        for (sampler, name, supported) in [
            (air, "air", &["constant_air"][..]),
            (ground, "ground", ground_kinds),
        ] {
            if let Some(kind) = sampler
                .and_then(|sampler| sampler.get("kind"))
                .and_then(Variant::as_str)
                && !supported.contains(&kind)
            {
                let reason = format!("unsupported {name} sampler {kind:?}");
                return Some(if kind == TEST_SAMPLER {
                    CaseOutcome::TestSampler(reason)
                } else {
                    CaseOutcome::Refused(reason)
                });
            }
        }
        None
    }
}

struct PreparedCourse<'a> {
    course: &'a Course,
    queries: Option<course::Queries<'a>>,
    ground: Option<CourseGround<'a>>,
}

impl<'a> PreparedCourse<'a> {
    fn new(course: &'a Course, runner: Runner) -> Self {
        Self {
            course,
            queries: (runner == Runner::CourseQueries).then(|| course::Queries::new(course)),
            ground: (runner == Runner::WorldConstant)
                .then(|| CourseGround::new(course, 0.5, 0.3, 0.0)),
        }
    }
}

/// Why a case's course is not open.
enum NoCourse {
    /// The course is missing or modified, and the case has this outcome.
    Outcome(CaseOutcome),
    /// The case names its course with a malformed identity, so the case fails.
    Malformed(String),
}

fn course_key(identity: &Dict) -> read::Read<(&str, &str)> {
    let field = |key| read::text_at(identity, key).map_err(|error| error.within("course"));
    Ok((field("id")?, field("revision")?))
}

fn missing_course(id: &str, revision: &str) -> String {
    format!("course {id:?} revision {revision:?} was not found (use --course-dir)")
}

fn unwrapped_ground(mut ground: &Dict) -> &Dict {
    while ground.get("kind").and_then(Variant::as_str) == Some("mown_ground") {
        let Some(inner) = child(ground, "ground") else {
            break;
        };
        ground = inner;
    }
    ground
}

fn course_identity(case: &Dict) -> Option<&Dict> {
    let input = child(case, "input");
    let world = input.and_then(|input| child(input, "world"));
    let ground = world.or(input).and_then(|args| child(args, "ground"));
    ground
        .and_then(|ground| child(unwrapped_ground(ground), "course"))
        .or_else(|| world.and_then(|world| child(world, "course")))
        .or_else(|| {
            input
                .and_then(|input| child(input, "terrain"))
                .and_then(|terrain| child(terrain, "course"))
        })
        .or_else(|| input.and_then(|input| child(input, "course")))
        .or_else(|| child(case, "course"))
        .or_else(|| input.and_then(rules::legal_identity))
}

fn child<'a>(dict: &'a Dict, name: &str) -> Option<&'a Dict> {
    dict.get(name).and_then(Variant::as_dict)
}

/// The course folders a check reads when it is given none: the fixture's testdata, the
/// workspace's, and the `courses` folder of the local data root, each once. A folder that does
/// not exist is left out; one that cannot be read stays, so the inventory names its error.
fn default_course_roots(testdata: &Path) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for root in [
        Some(testdata.join("courses")),
        Some(local_data::workspace_testdata().join("courses")),
        local_data::courses().ok().flatten(),
    ]
    .into_iter()
    .flatten()
    .filter_map(|root| match root.canonicalize() {
        Ok(path) => Some(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(root),
    }) {
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

fn testdata_for(path: &Path) -> PathBuf {
    let location = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    location
        .ancestors()
        .skip(1)
        .find(|parent| parent.file_name().is_some_and(|name| name == "testdata"))
        .unwrap_or_else(|| Path::new("testdata"))
        .to_path_buf()
}

mod generated;

#[cfg(test)]
mod malformed_cases {
    use std::collections::BTreeMap;

    use golf_sim_base::{Real, variant::Array};

    use super::*;

    pub(super) fn fixture_with_cases(header: &Dict, cases: Vec<Variant>) -> Variant {
        Variant::Dict(Dict::new(
            header
                .entries()
                .iter()
                .filter(|(key, _)| key.as_str() != Some("cases"))
                .cloned()
                .chain([("cases".into(), Variant::Array(Array::new(cases)))])
                .collect(),
        ))
    }

    fn run(path: &Path, header: &Dict, cases: Vec<Variant>) -> Result<CheckReport> {
        let fixture = FixtureRun::from_fixture(path, None, &[], fixture_with_cases(header, cases))?;
        CheckReport::from_result(fixture.check())
    }

    #[test]
    fn a_delivery_from_a_world_with_an_unsupported_air_sampler_is_refused() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/stroke/delivery/fixture.bin");
        let Variant::Dict(header) = corpus::read_with_local(&path, None).unwrap() else {
            unreachable!()
        };
        let sample = projection::rows(&header).next().unwrap().clone();
        let with_air = |kind: &str| {
            let mut case = sample.clone();
            let Some(Variant::Dict(input)) = case.get_mut("input") else {
                unreachable!()
            };
            let Some(Variant::Dict(world)) = input.get_mut("world") else {
                unreachable!()
            };
            *world.get_mut("air").unwrap() = golf_sim_base::digest::object([("kind", kind.into())]);
            case
        };
        let mut fixture =
            FixtureRun::from_fixture(&path, None, &[], fixture_with_cases(&header, vec![]))
                .unwrap();
        let outcome = fixture.run(&with_air("test_sampler"), false, None).unwrap();
        let CaseOutcome::TestSampler(reason) = outcome else {
            panic!("expected a test sampler refusal");
        };
        assert_eq!(reason, "unsupported air sampler \"test_sampler\"");
        let outcome = fixture
            .run(&with_air("storm_sampler"), false, None)
            .unwrap();
        let CaseOutcome::Refused(reason) = outcome else {
            panic!("expected a counted refusal");
        };
        assert_eq!(reason, "unsupported air sampler \"storm_sampler\"");
    }

    fn check_id_mutations(header: &Dict, sample: &Dict) {
        let fields = sample.entries();
        assert_eq!(fields[0].0.as_str(), Some("id"));
        for id in [
            None,
            Some(Variant::Nil),
            Some(Variant::Bool(false)),
            Some("".into()),
        ] {
            let corrupt = id
                .into_iter()
                .map(|value| ("id".into(), value))
                .chain(fields[1..].iter().cloned())
                .collect();
            let fixture = fixture_with_cases(header, vec![Variant::Dict(Dict::new(corrupt))]);
            let body = golf_sim_base::variant::encode(&fixture).unwrap();
            let fixture = [
                b"GSCORP01".as_slice(),
                &(body.len() as u32).to_le_bytes(),
                &body,
            ]
            .concat();
            let error = corpus::decode(&fixture).expect_err("malformed case id passed");
            assert!(error.to_string().contains("cases[0].id"), "{error}");
        }
    }

    fn mutations(value: &Variant, path: &str) -> Vec<(String, Variant)> {
        let mut results = Vec::new();
        match value {
            Variant::Dict(fields) => {
                for (index, (key, value)) in fields.entries().iter().enumerate() {
                    let name = key
                        .as_str()
                        .map_or_else(|| format!("[{key:?}]"), str::to_owned);
                    if path.is_empty() && name == "id" {
                        continue;
                    }
                    let full = if path.is_empty() {
                        name
                    } else {
                        format!("{path}.{name}")
                    };
                    let mut entries = fields.entries().to_vec();
                    entries.remove(index);
                    results.push((format!("{full} removed"), Variant::Dict(Dict::new(entries))));
                    for (description, replacement) in replacements(value, &full)
                        .into_iter()
                        .chain(mutations(value, &full))
                    {
                        let mut entries = fields.entries().to_vec();
                        entries[index].1 = replacement;
                        results.push((description, Variant::Dict(Dict::new(entries))));
                    }
                }
            }
            Variant::Array(array) => {
                for (index, value) in array.items.iter().enumerate() {
                    let full = format!("{path}[{index}]");
                    let mut without = array.clone();
                    without.items.remove(index);
                    results.push((format!("{full} removed"), Variant::Array(without)));
                    for (description, replacement) in replacements(value, &full)
                        .into_iter()
                        .chain(mutations(value, &full))
                    {
                        let mut copy = array.clone();
                        copy.items[index] = replacement;
                        results.push((description, Variant::Array(copy)));
                    }
                }
            }
            _ => {}
        }
        results
    }

    fn replacements(value: &Variant, path: &str) -> Vec<(String, Variant)> {
        let wrong_type = if matches!(value, Variant::Bool(_)) {
            "wrong type".into()
        } else {
            Variant::Bool(false)
        };
        let mut values = vec![("nil", Variant::Nil), ("wrong type", wrong_type)];
        match value {
            Variant::String(_) => values.extend([
                ("empty", "".into()),
                ("unknown", "unknown-test-value".into()),
            ]),
            Variant::Int(n) => values.extend([
                ("unknown number", 999.into()),
                ("negative", (-2).into()),
                ("as float", (n.value() as Real).into()),
            ]),
            Variant::Float(n) if n.value().is_finite() && n.value().abs() < 1.0e15 => {
                values.push(("as integer", (n.value().round() as i64).into()));
            }
            _ => {}
        }
        values
            .into_iter()
            .filter(|(_, replacement)| value != replacement)
            .map(|(name, replacement)| (format!("{path} {name}"), replacement))
            .collect()
    }

    fn required_fields(key: &str, call: &str, case: &Dict) -> Dict {
        let optional_input: &[&str] = match (key, call) {
            ("hole/advice", _) => &[
                "ball_lie",
                "club_in_hand",
                "distance_to_flag_m",
                "profile",
                "restore_take",
                "setup",
                "time_usec",
                "timeline_index",
                "world",
            ],
            ("hole/observe", _) => &[
                "address",
                "aim",
                "aim_offset_rad",
                "club_id",
                "first_aim",
                "flagstick_in",
                "gust_time_s",
                "height",
                "played_strokes",
                "profile",
                "range_above_m",
                "range_point",
                "range_preview",
                "restore_take",
                "rules",
                "setup",
                "shape",
                "slot",
                "stock_carry_m",
                "target",
                "time_usec",
                "timeline_index",
                "world",
            ],
            ("records/holes", _) => &["info_mode", "profile", "setup", "timeline"],
            ("rules/transitions" | "rules/relief", "rules.after_drop" | "rules.place") => {
                &["course", "setup", "world"]
            }
            _ => &[],
        };
        let optional_output: &[&str] = match key {
            "hole/advice" => &["aim"],
            "hole/observe" => &["phase", "rows", "slots"],
            "records/holes" => &["decoded"],
            _ => &[],
        };
        // A pure roll's recorded start is read only by a stop proof, which falls back to the event.
        Dict::new(
            case.entries()
                .iter()
                .filter(|(name, _)| name.as_str() != Some("pure_roll_from"))
                .map(|(name, value)| {
                    let omit = match name.as_str() {
                        Some("input") => optional_input,
                        Some("output") => optional_output,
                        _ => &[],
                    };
                    let value = if omit.is_empty() {
                        value.clone()
                    } else {
                        Variant::Dict(Dict::new(
                            value
                                .as_dict()
                                .unwrap()
                                .entries()
                                .iter()
                                .filter(|(key, _)| {
                                    !key.as_str().is_some_and(|key| omit.contains(&key))
                                })
                                .cloned()
                                .collect(),
                        ))
                    };
                    (name.clone(), value)
                })
                .collect(),
        )
    }

    fn must_fail(mutation: &str) -> bool {
        let (call, field) = mutation.split_once(' ').unwrap();
        let (path, replacement) = field.split_once(' ').unwrap();
        // A nil stock address is the stock one, which the sampled preview also records.
        if mutation == "stroke.preview input.stock_address nil" {
            return false;
        }
        let direct = path.split(['.', '[']).count() <= 2 && !path.contains('[');
        if direct && matches!(replacement, "removed" | "nil" | "wrong type") {
            return true;
        }
        // Compare these wire constraints independently of their readers.
        let leaf = path.rsplit('.').next().unwrap();
        match replacement {
            "unknown number" => {
                matches!(leaf, "from_area" | "phase")
                    || matches!(
                        path,
                        "input.outcome.end"
                            | "input.spec.strike_mode"
                            | "input.assists.strike_mode"
                    )
                    || path.ends_with(".base.surface")
            }
            "negative" => {
                matches!(leaf, "drops" | "penalty_strokes" | "from_area") || path == "input.points"
            }
            "empty" | "unknown" => {
                matches!(leaf, "call" | "op" | "label")
                    || mutation.starts_with("tunables.standard_club input.id ")
                    || path.ends_with(".events[0].kind")
            }
            "nil" | "removed" | "wrong type" => {
                matches!(call, "world.settle")
                    && matches!(path, "input.world.ground" | "input.world.air")
                    || path == "input.outcome.end"
            }
            _ => false,
        }
    }

    #[derive(Clone, Copy)]
    struct Probe<'a> {
        key: &'a str,
        call: &'a str,
        nth: usize,
        path: &'a [&'a str],
        replace: &'a dyn Fn(&Variant) -> Variant,
        field: &'a str,
    }

    /// Edits each probe's recorded case and checks that the case fails, naming the field.
    fn fail_each(probes: &[Probe<'_>]) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        fn edit(value: &mut Variant, path: &[&str], replace: &dyn Fn(&Variant) -> Variant) {
            let Variant::Dict(dict) = value else {
                panic!("expected a dictionary above {path:?}")
            };
            let slot = dict.get_mut(path[0]).unwrap();
            if path.len() == 1 {
                *slot = replace(slot);
            } else {
                edit(slot, &path[1..], replace);
            }
        }
        for &Probe {
            key,
            call,
            nth,
            path,
            replace,
            field,
        } in probes
        {
            let fixture = root.join(key).join("fixture.bin");
            let Variant::Dict(header) = corpus::read(&fixture).unwrap() else {
                unreachable!()
            };
            let mut case = Variant::Dict(
                projection::rows(&header)
                    .filter(|case| case.get("call").and_then(Variant::as_str) == Some(call))
                    .nth(nth)
                    .unwrap()
                    .clone(),
            );
            edit(&mut case, path, replace);
            let report = run(&fixture, &header, vec![case]).unwrap();
            assert_eq!(report.failure_count(), 1, "{key} {call} {field}: {report}");
            assert!(report.to_string().contains(field), "{key} {call}: {report}");
        }
    }

    #[test]
    fn values_that_would_not_end_a_loop_fail_their_case() {
        let huge = |_: &Variant| Variant::from(1e300);
        let far = |_: &Variant| {
            Variant::Vector3(golf_sim_base::variant::Components {
                values: [1e300, 0.0, 1e300],
                width: golf_sim_base::variant::FloatWidth::Double,
            })
        };
        let bigger = |radius: &Variant| Variant::from(read::real(radius).unwrap() + 100.0);
        let infinite = |_: &Variant| Variant::from(Real::INFINITY);
        let tiny = |_: &Variant| Variant::from(1e-300);
        let lowest = |_: &Variant| Variant::from(-9.2e18);
        let far_footprint = |_: &Variant| {
            Variant::PackedVector2Array(golf_sim_base::variant::Components {
                values: vec![[-1e5, 0.0]],
                width: golf_sim_base::variant::FloatWidth::Double,
            })
        };
        let probes = [
            Probe {
                key: "physics/strokes",
                call: "shot_integrator.run",
                nth: 156,
                path: &["input", "step_scale"],
                replace: &tiny,
                field: "input.step_scale",
            },
            Probe {
                key: "stroke/facade",
                call: "stroke.preview",
                nth: 0,
                path: &["input", "input", "address", "grip_down_m"],
                replace: &lowest,
                field: "stroke.preview",
            },
            Probe {
                key: "rules/relief",
                call: "complete_relief.nearest",
                nth: 0,
                path: &["input", "area", "footprint"],
                replace: &far_footprint,
                field: "input.origin",
            },
            Probe {
                key: "course/queries",
                call: "ray_hit",
                nth: 0,
                path: &["input", "max_m"],
                replace: &infinite,
                field: "input.max_m",
            },
            Probe {
                key: "course/queries",
                call: "ray_hit",
                nth: 0,
                path: &["input", "max_m"],
                replace: &huge,
                field: "input.max_m",
            },
            Probe {
                key: "rules/relief",
                call: "complete_relief.nearest",
                nth: 0,
                path: &["input", "origin"],
                replace: &far,
                field: "input.origin",
            },
            Probe {
                key: "physics/strokes",
                call: "shot_integrator.run",
                nth: 156,
                path: &["input", "step_scale"],
                replace: &huge,
                field: "input.step_scale",
            },
            Probe {
                key: "physics/strokes",
                call: "shot_integrator.run",
                nth: 156,
                path: &["input", "ball", "radius_m"],
                replace: &bigger,
                field: "input.ball.radius_m",
            },
            Probe {
                key: "physics/facade",
                call: "golf_sim.simulate_launch",
                nth: 134,
                path: &["input", "ball", "radius_m"],
                replace: &bigger,
                field: "input.ball.radius_m",
            },
        ];
        fail_each(&probes);
    }

    #[test]
    fn swing_timings_beyond_the_swing_clock_fail_their_case() {
        let huge = |_: &Variant| Variant::from(1e300);
        let infinite = |_: &Variant| Variant::from(Real::INFINITY);
        let tiny = |_: &Variant| Variant::from(1e-300);
        fail_each(&[
            Probe {
                key: "swing/streams",
                call: "session",
                nth: 0,
                path: &["input", "spec", "power_cap"],
                replace: &infinite,
                field: "input.spec.power_cap",
            },
            Probe {
                key: "swing/streams",
                call: "session",
                nth: 0,
                path: &["input", "spec", "power_cap"],
                replace: &huge,
                field: "input.spec.power_cap",
            },
            Probe {
                key: "swing/streams",
                call: "session",
                nth: 0,
                path: &["input", "spec", "meter_rate_per_s"],
                replace: &tiny,
                field: "input.spec.meter_rate_per_s",
            },
            Probe {
                key: "swing/streams",
                call: "session",
                nth: 0,
                path: &["input", "spec", "ring_min_s"],
                replace: &infinite,
                field: "input.spec.ring_min_s",
            },
            Probe {
                key: "swing/streams",
                call: "session",
                nth: 0,
                path: &["input", "spec", "ring_min_s"],
                replace: &huge,
                field: "input.spec.ring_min_s",
            },
            Probe {
                key: "swing/streams",
                call: "session",
                nth: 0,
                path: &["input", "spec", "timeout_after_s"],
                replace: &infinite,
                field: "input.spec.timeout_after_s",
            },
            Probe {
                key: "swing/streams",
                call: "session",
                nth: 0,
                path: &["input", "spec", "timeout_after_s"],
                replace: &huge,
                field: "input.spec.timeout_after_s",
            },
            Probe {
                key: "stroke/facade",
                call: "stroke.preview",
                nth: 1,
                path: &["input", "input", "address", "swing_length"],
                replace: &huge,
                field: "input.input.address.swing_length",
            },
            Probe {
                key: "stroke/facade",
                call: "stroke.preview",
                nth: 2,
                path: &["input", "stock_address", "swing_length"],
                replace: &huge,
                field: "input.stock_address.swing_length",
            },
        ]);
    }

    #[test]
    fn malformed_fields_fail_without_panics_in_all_corpus_runners() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        let mut calls = 0;
        let mut mutations_run = 0;
        let mut checks = 0;
        let mut type_swaps = 0;
        for key in [
            "variant",
            "variant/digests",
            "math/prims",
            "seed/streams",
            "geometry/cases",
            "course/grids",
            "course/queries",
            "physics/values",
            "physics/flight",
            "physics/contact",
            "physics/impact",
            "physics/facade",
            "physics/strokes",
            "world/constant",
            "stroke/delivery",
            "stroke/facade",
            "swing/streams",
            "rules/transitions",
            "rules/relief",
            "records/holes",
            "hole/advice",
            "hole/observe",
        ] {
            let source_key = if key == "variant" {
                "variant/digests"
            } else {
                key
            };
            let path = root.join(source_key).join("fixture.bin");
            let Variant::Dict(mut header) = corpus::read_with_local(&path, None).unwrap() else {
                unreachable!()
            };
            *header.get_mut("layer").unwrap() = key.into();
            let header = &header;
            let mut by_call = BTreeMap::<_, Vec<_>>::new();
            for case in projection::rows(header) {
                let call = case
                    .get("call")
                    .or_else(|| case.get("op"))
                    .and_then(Variant::as_str)
                    .unwrap();
                by_call.entry(call).or_default().push(case);
            }
            if key == "physics/facade" {
                by_call.insert(
                    "golf_sim.carry_to_height",
                    by_call["golf_sim.simulate_launch"].clone(),
                );
            } else if key == "physics/strokes" {
                by_call.insert(
                    "shot_integrator.carry_to_height",
                    by_call["shot_integrator.run"].clone(),
                );
            }
            let version_case = golf_sim_base::digest::object([
                ("id", "synthetic-version".into()),
                ("call", "tunables.VERSION".into()),
                ("input", golf_sim_base::digest::object([])),
                ("output", golf_sim_physics::tunables::VERSION.into()),
            ]);
            if key == "physics/values" {
                by_call.insert("tunables.VERSION", vec![version_case.as_dict().unwrap()]);
            }
            let mut fixture =
                FixtureRun::from_fixture(&path, None, &[], fixture_with_cases(header, vec![]))
                    .unwrap();
            let mut batches = Vec::new();
            let mut fields = Vec::new();
            for (call, cases) in by_call {
                let sample = cases
                    .into_iter()
                    .take(100)
                    .filter_map(|case| {
                        let mut case = required_fields(key, call, case);
                        if matches!(
                            call,
                            "golf_sim.carry_to_height" | "shot_integrator.carry_to_height"
                        ) {
                            *case.get_mut("id").unwrap() = "synthetic-carry".into();
                            *case.get_mut("call").unwrap() = call.into();
                            let input = child(&case, "input").unwrap();
                            let fields = input
                                .entries()
                                .iter()
                                .filter(|(key, _)| {
                                    matches!(
                                        key.as_str(),
                                        Some(
                                            "ball"
                                                | "conditions"
                                                | "ground"
                                                | "launch"
                                                | "t0"
                                                | "time_s"
                                        )
                                    )
                                })
                                .cloned()
                                .chain([("height_m".into(), 0.0.into())])
                                .collect();
                            *case.get_mut("input").unwrap() = Variant::Dict(Dict::new(fields));
                            *case.get_mut("output").unwrap() = 0.0.into();
                            let CaseOutcome::Compared { actual, .. } =
                                fixture.run(&case, true, None).ok()?
                            else {
                                return None;
                            };
                            *case.get_mut("output").unwrap() = actual;
                        }
                        if key == "hole/observe" {
                            let Variant::Dict(input) = case.get_mut("input").unwrap() else {
                                unreachable!()
                            };
                            *input.get_mut("preview").unwrap() = Variant::Nil;
                        }
                        if call == "rules.go_forward"
                            && child(&case, "input").and_then(|input| input.get("area"))
                                != Some(&Variant::Nil)
                        {
                            return None;
                        }
                        let report = run(&path, header, vec![Variant::Dict(case.clone())]).unwrap();
                        (report.checked == 1
                            && report.failure_count() == 0
                            && report.discrete.is_empty()
                            && (report.field_departures.is_empty() || call == "tunables.constants"))
                            .then_some(case)
                    })
                    .next()
                    .unwrap_or_else(|| panic!("{key} {call}: no passing sample"));

                calls += 1;
                check_id_mutations(header, &sample);
                for (field, case) in mutations(&Variant::Dict(sample), "") {
                    batches.push(case);
                    fields.push(format!("{call} {field}"));
                }
            }
            mutations_run += fields.len();
            type_swaps += fields
                .iter()
                .filter(|field| field.ends_with(" as float") || field.ends_with(" as integer"))
                .count();
            if matches!(key, "variant" | "variant/digests") {
                for (case, mutation) in batches.into_iter().zip(&fields) {
                    match run(&path, header, vec![case]) {
                        Err(error) => {
                            assert!(
                                error.to_string().starts_with("cases[0]"),
                                "{mutation}: {error}"
                            );
                            checks += 1;
                        }
                        Ok(report) if report.failure_count() > 0 => checks += 1,
                        Ok(report) => assert!(!must_fail(mutation), "{mutation}: {report}"),
                    }
                }
                continue;
            }
            let report = run(&path, header, batches).unwrap();
            let messages = report.to_string();
            let failures: BTreeMap<_, _> = messages
                .lines()
                .filter_map(|line| {
                    let (index, message) = line.strip_prefix("cases[")?.split_once(']')?;
                    Some((index.parse::<usize>().ok()?, message))
                })
                .collect();
            let missing: Vec<_> = fields
                .iter()
                .enumerate()
                .filter(|(index, mutation)| must_fail(mutation) && !failures.contains_key(index))
                .collect();
            assert!(missing.is_empty(), "{key}: {missing:?}");
            for (mutation, diagnostic) in [
                (
                    "rules.go_forward input.from_area unknown number",
                    "input.from_area",
                ),
                (
                    "rules.after_stroke input.outcome.end unknown number",
                    "input.outcome.end",
                ),
                ("world.settle input.world.ground nil", "input.world.ground"),
                ("world.settle input.world.air nil", "input.world.air"),
            ] {
                if let Some(index) = fields.iter().position(|field| field == mutation) {
                    assert!(
                        failures[&index].contains(diagnostic),
                        "{mutation}: {}",
                        failures[&index]
                    );
                }
            }
            checks += report.failure_count();
        }
        eprintln!(
            "Ran {mutations_run} replay mutations, {type_swaps} of them integer and float swaps, without panics. Rejected {checks} mutations and {} invalid ids across {calls} passing cases.",
            4 * calls
        );
    }
}

#[cfg(test)]
mod stance {
    use std::path::Path;

    use super::*;

    /// The reference once placed the feet in single precision, and a recorded slope that moved
    /// by that rounding was taken as recorded. It places them in double precision now, so a
    /// recorded slope a few microradians off must fail the comparison.
    #[test]
    fn a_recorded_stance_slope_gets_no_rounding_slack() {
        let testdata = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        let path = testdata.join("world/constant/fixture.bin");
        let Variant::Dict(header) = corpus::read_with_local(&path, None).unwrap() else {
            unreachable!()
        };
        let key = "slope_along_rad";
        let field = |case: &Dict, name: &str| case.get(name).unwrap().as_dict().unwrap().clone();
        let mut case = projection::rows(&header)
            .find(|case| {
                let ground = field(&field(&field(case, "input"), "world"), "ground");
                case.get("call").and_then(Variant::as_str) == Some("world.address_lie")
                    && ground.get("kind").and_then(Variant::as_str) == Some("course_ground")
                    && read::real_at(&field(case, "output"), key).unwrap().abs() > 1e-3
            })
            .expect("a course address lie steeper than 1e-3 rad")
            .clone();
        let check = |case: &Dict| {
            let fixture = FixtureRun::from_fixture(
                &path,
                None,
                &[testdata.join("courses")],
                malformed_cases::fixture_with_cases(&header, vec![Variant::Dict(case.clone())]),
            )
            .unwrap();
            CheckReport::from_result(fixture.check()).unwrap()
        };
        assert_eq!(check(&case).failure_count(), 0);
        let recorded = read::real_at(&field(&case, "output"), key).unwrap();
        let Some(Variant::Dict(output)) = case.get_mut("output") else {
            unreachable!()
        };
        *output.get_mut(key).unwrap() = (recorded + 3e-6).into();
        let report = check(&case);
        assert_eq!(report.failure_count(), 1);
        assert!(report.to_string().contains(key), "{report}");
    }
}
