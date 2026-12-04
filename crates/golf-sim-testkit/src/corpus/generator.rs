//! `generator/engine`: the reference engine's runs, played again by golf-sim's engine. And
//! `generator/terrain` and the passes' keys, below.
//!
//! The passes and the checks are not golf-sim's own yet, so each case runs the engine on stand-in
//! tables: the reference's pass and check rows from the course's table case, with passes that
//! write placeholders (the recorded calendar where a row writes it, since the engine reads the
//! hours from it) and checks that give each recorded verdict at its iteration and hour. A forced
//! case adds its forced check. Every run's pass, try, hour and safe flag, its stream seed, each
//! try seed, the retries, the safe defaults, the log and the error must be the reference's
//! exactly. A table case is held to having no table problems.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

use golf_sim_base::{
    Real, Seed, Vec2, Vec3,
    seed::SeedStream,
    variant::{Array, Dict, Variant},
};
use golf_sim_conditions::{
    analysis::{
        builder, greens,
        raster::Raster,
        terrain::{self, Grid},
        value::{CourseAnalysis, Stamps},
    },
    engine::{
        context::Layers,
        engine::{self as generator, Check, Pass, Step},
    },
    grounds::CourseGround,
    layers::{Field, HourLayers, RoundLayers, Scope},
    request::RoundRequest,
};

mod rounds;

pub(super) use rounds::round_runs;

use super::{
    FixtureRun, Result,
    console::object,
    projection::{Projected, compared, id, rows},
};

const FORCED_CHECK: &str = "forced";

struct Row {
    id: String,
    scope: Scope,
    reads: Vec<String>,
    writes: Vec<String>,
    safe: bool,
}

struct CheckRow {
    id: String,
    family: String,
    scope: Scope,
    blames: String,
    blame_of: bool,
}

struct Table {
    passes: Vec<Row>,
    checks: Vec<CheckRow>,
}

struct Failure {
    check: String,
    hour: i64,
    message: String,
    blames: String,
}

struct Iteration {
    calendar: Variant,
    failures: Vec<Failure>,
}

/// What the stand-ins share: the recorded iterations, the iteration the checks are on, and what
/// the passes saw.
struct Replay {
    seed: i64,
    iterations: Vec<Iteration>,
    current: Cell<usize>,
    started: Cell<bool>,
    fresh: Cell<bool>,
    runs: RefCell<Vec<i32>>,
    streams: RefCell<Vec<i64>>,
    try_seeds: RefCell<Vec<(String, i64)>>,
}

pub(super) fn engine(run: &mut FixtureRun, header: &Dict) -> Result<Vec<Projected>> {
    let mut tables = BTreeMap::new();
    for case in rows(header) {
        if id(case).ends_with("/table") {
            tables.insert(course_id(case)?, table(case)?);
        }
    }
    Ok(rows(header)
        .map(|case| {
            let course = course_id(case)?;
            let table = tables
                .get(&course)
                .ok_or_else(|| format!("no table case for course {course}"))?;
            if id(case).ends_with("/table") {
                let problems =
                    generator::table_problems(&passes(table, None), &checks(table, None, None));
                let projected = |problems: Vec<String>| object([("problems", strings(problems))]);
                return Ok(compared((projected(Vec::new()), projected(problems))));
            }
            let revision = field(case, "course")?
                .as_dict()
                .and_then(|course| course.get("revision"))
                .and_then(Variant::as_str)
                .ok_or("course.revision: expected a string")?
                .to_owned();
            match run.open_course(&course, &revision) {
                Ok(opened) => replay(case, table, &opened).map(compared),
                Err(outcome) => Ok((Variant::Nil, *outcome)),
            }
        })
        .collect())
}

fn replay(
    case: &Dict,
    table: &Table,
    course: &golf_sim_course::course::Course,
) -> Result<(Variant, Variant)> {
    let request = RoundRequest::from_variant(field(case, "request")?, "request")?;
    let forced = match field(case, "forced")?.as_dict() {
        Some(forced) if !forced.entries().is_empty() => Some(
            forced
                .get("blames")
                .and_then(Variant::as_str)
                .ok_or("forced.blames: expected a string")?
                .to_owned(),
        ),
        _ => None,
    };
    let state = Rc::new(Replay {
        seed: request.seed,
        iterations: iterations(field(case, "iterations")?)?,
        current: Cell::new(0),
        started: Cell::new(false),
        fresh: Cell::new(false),
        runs: RefCell::default(),
        streams: RefCell::default(),
        try_seeds: RefCell::default(),
    });
    let analysis = CourseAnalysis {
        stamps: Stamps {
            course_revision: String::new(),
            version: String::new(),
            sim_version: String::new(),
        },
        material_count: 0,
        areas: Vec::new(),
        landing_zones: Vec::new(),
        greens: Vec::new(),
    };
    let ran = generator::run(
        course,
        &analysis,
        &request,
        &passes(table, Some(&state)),
        &checks(table, Some(&state), forced.as_deref()),
    );
    let expected = object([
        ("passes", field(case, "passes")?.clone()),
        ("runs", field(case, "runs")?.clone()),
        ("streams", field(case, "streams")?.clone()),
        ("try_seeds", field(case, "try_seeds")?.clone()),
        ("retries", field(case, "retries")?.clone()),
        ("defaulted", field(case, "defaulted")?.clone()),
        ("log", field(case, "log")?.clone()),
        ("error", field(case, "error")?.clone()),
        ("usage_writes", recorded_writes(field(case, "usage")?)?),
    ]);
    let actual = object([
        (
            "passes",
            Variant::PackedStringArray(table.passes.iter().map(|row| row.id.clone()).collect()),
        ),
        (
            "runs",
            Variant::PackedInt32Array(state.runs.borrow().clone()),
        ),
        (
            "streams",
            Variant::PackedInt64Array(state.streams.borrow().clone()),
        ),
        ("try_seeds", dict(state.try_seeds.borrow().iter().cloned())),
        ("retries", dict(ran.retries.iter().cloned())),
        (
            "defaulted",
            Variant::PackedStringArray(ran.defaulted.clone()),
        ),
        ("log", Variant::PackedStringArray(ran.log.clone())),
        ("error", Variant::String(ran.error.clone())),
        (
            "usage_writes",
            Variant::Dict(Dict::new(
                ran.usage
                    .iter()
                    .map(|usage| {
                        (
                            Variant::String(usage.pass.clone()),
                            Variant::PackedStringArray(usage.writes.clone()),
                        )
                    })
                    .collect(),
            )),
        ),
    ]);
    Ok((expected, actual))
}

/// The table's passes. With `state` they record each run and write placeholders; without it
/// they do nothing, for a check of the table alone.
fn passes(table: &Table, state: Option<&Rc<Replay>>) -> Vec<Pass> {
    table
        .passes
        .iter()
        .enumerate()
        .map(|(index, row)| Pass {
            id: row.id.clone(),
            scope: row.scope,
            reads: row.reads.clone(),
            writes: row.writes.clone(),
            run: stand_in(index, row, state, false),
            safe: row.safe.then(|| stand_in(index, row, state, true)),
        })
        .collect()
}

fn stand_in(index: usize, row: &Row, state: Option<&Rc<Replay>>, safe: bool) -> Step {
    let Some(state) = state.cloned() else {
        return Box::new(|_| {});
    };
    let (id, writes) = (row.id.clone(), row.writes.clone());
    Box::new(move |ctx| {
        state.fresh.set(true);
        let tried = try_of(&id, state.seed, ctx.try_seed());
        state
            .runs
            .borrow_mut()
            .extend([index as i32, tried, ctx.hour() as i32, i32::from(safe)]);
        // The seed is recorded only when the pass's stream draws as a stream of that seed does.
        let drawn = ctx.stream.next_int();
        let seeded = SeedStream::new(ctx.stream_seed()).next_int();
        let seed = if drawn == seeded {
            ctx.stream_seed().0
        } else {
            0
        };
        state.streams.borrow_mut().push(seed);
        let key = format!("{id}/{tried}");
        let mut try_seeds = state.try_seeds.borrow_mut();
        match try_seeds.iter_mut().find(|(at, _)| *at == key) {
            Some(entry) => entry.1 = ctx.try_seed().0,
            None => try_seeds.push((key, ctx.try_seed().0)),
        }
        // The checks of the iteration these passes run for come next.
        let next = if state.started.get() {
            state.current.get() + 1
        } else {
            0
        };
        for layer in &writes {
            let value = match (layer.as_str(), state.iterations.get(next)) {
                ("calendar", Some(iteration)) => iteration.calendar.clone(),
                _ => Variant::Nil,
            };
            ctx.write_value(layer, value);
        }
    })
}

/// The table's checks, and the forced check when one is named. With `state` each gives its
/// recorded verdict; without it each passes.
fn checks(table: &Table, state: Option<&Rc<Replay>>, forced: Option<&str>) -> Vec<Check> {
    let forced = forced.map(|blames| CheckRow {
        id: FORCED_CHECK.into(),
        family: "playability".into(),
        scope: Scope::Round,
        blames: blames.into(),
        blame_of: false,
    });
    table
        .checks
        .iter()
        .chain(forced.as_ref())
        .map(|row| {
            let verdict = state.cloned().map(|state| recorded(state, row.id.clone()));
            Check {
                id: row.id.clone(),
                family: row.family.clone(),
                scope: row.scope,
                blames: row.blames.clone(),
                test: match verdict {
                    Some(verdict) => Box::new(move |_, hour| verdict(hour).0),
                    None => Box::new(|_, _| String::new()),
                },
                blame_of: state.filter(|_| row.blame_of).cloned().map(|state| {
                    let verdict = recorded(state, row.id.clone());
                    Box::new(move |_: &Layers<'_>, hour| verdict(hour).1) as generator::BlameOf
                }),
            }
        })
        .collect()
}

/// A check's recorded verdict at an hour of the current iteration: its message and the pass it
/// blamed. The first call after a pass has run starts the next iteration.
fn recorded(state: Rc<Replay>, check: String) -> impl Fn(i64) -> (String, String) {
    move |hour| {
        if state.fresh.replace(false) && state.started.replace(true) {
            state.current.set(state.current.get() + 1);
        }
        state
            .iterations
            .get(state.current.get())
            .and_then(|iteration| {
                iteration
                    .failures
                    .iter()
                    .find(|failure| failure.check == check && failure.hour == hour)
            })
            .map_or_else(Default::default, |failure| {
                (failure.message.clone(), failure.blames.clone())
            })
    }
}

/// The try of a pass's stream: 0 for its first stream, n for the stream of its n-th retry.
fn try_of(pass: &str, round_seed: i64, try_seed: Seed) -> i32 {
    let first = Seed(round_seed).derive(&format!("conditions/{pass}"));
    (0..=generator::MAX_RETRIES as i32)
        .find(|n| {
            let seed = if *n == 0 {
                first
            } else {
                first.derive(&format!("try/{n}"))
            };
            seed == try_seed
        })
        .unwrap_or(-1)
}

fn table(case: &Dict) -> Result<Table> {
    let rows_of = |key: &str| -> Result<Vec<&Dict>> {
        match field(case, key)? {
            Variant::Array(rows) => rows
                .items
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    row.as_dict()
                        .ok_or_else(|| format!("{key}[{i}]: expected a dictionary").into())
                })
                .collect(),
            _ => Err(format!("{key}: expected an array").into()),
        }
    };
    let passes = rows_of("passes")?
        .into_iter()
        .map(|row| {
            Ok(Row {
                id: text(row, "id")?,
                scope: scope(row)?,
                reads: names(row, "reads")?,
                writes: names(row, "writes")?,
                safe: flag(row, "safe")?,
            })
        })
        .collect::<Result<_>>()?;
    let checks = rows_of("checks")?
        .into_iter()
        .map(|row| {
            Ok(CheckRow {
                id: text(row, "id")?,
                family: text(row, "family")?,
                scope: scope(row)?,
                blames: text(row, "blames")?,
                blame_of: flag(row, "blame_of")?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Table { passes, checks })
}

fn iterations(value: &Variant) -> Result<Vec<Iteration>> {
    let Variant::Array(items) = value else {
        return Err("iterations: expected an array".into());
    };
    items
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let item = item
                .as_dict()
                .ok_or_else(|| format!("iterations[{i}]: expected a dictionary"))?;
            let Some(Variant::Array(failures)) = item.get("failures") else {
                return Err(format!("iterations[{i}].failures: expected an array").into());
            };
            let failures = failures
                .items
                .iter()
                .map(|failure| {
                    let failure = failure.as_dict().ok_or_else(|| {
                        format!("iterations[{i}].failures: expected dictionaries")
                    })?;
                    Ok(Failure {
                        check: text(failure, "check")?,
                        hour: int(failure, "hour")?,
                        message: text(failure, "message")?,
                        blames: text(failure, "blames")?,
                    })
                })
                .collect::<Result<_>>()?;
            Ok(Iteration {
                calendar: item.get("calendar").cloned().unwrap_or(Variant::Nil),
                failures,
            })
        })
        .collect()
}

/// The layers each pass wrote, from the reference's usage: {pass: {reads, writes}} with each
/// layer a key.
fn recorded_writes(usage: &Variant) -> Result<Variant> {
    let usage = usage.as_dict().ok_or("usage: expected a dictionary")?;
    let entries = usage
        .entries()
        .iter()
        .map(|(pass, used)| {
            let writes = used
                .as_dict()
                .and_then(|used| used.get("writes"))
                .and_then(Variant::as_dict)
                .ok_or("usage: expected {reads, writes} dictionaries")?;
            let names = writes
                .entries()
                .iter()
                .map(|(layer, _)| {
                    layer
                        .as_str()
                        .map(str::to_owned)
                        .ok_or("usage: expected layer names")
                })
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok((pass.clone(), Variant::PackedStringArray(names)))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Variant::Dict(Dict::new(entries)))
}

fn field<'a>(case: &'a Dict, key: &str) -> Result<&'a Variant> {
    case.get(key)
        .ok_or_else(|| format!("{key}: missing").into())
}

fn course_id(case: &Dict) -> Result<String> {
    field(case, "course")?
        .as_dict()
        .and_then(|course| course.get("id"))
        .and_then(Variant::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "course.id: expected a string".into())
}

fn text(row: &Dict, key: &str) -> Result<String> {
    row.get(key)
        .and_then(Variant::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{key}: expected a string").into())
}

fn int(row: &Dict, key: &str) -> Result<i64> {
    match row.get(key) {
        Some(Variant::Int(value)) => Ok(value.value()),
        _ => Err(format!("{key}: expected an integer").into()),
    }
}

fn flag(row: &Dict, key: &str) -> Result<bool> {
    match row.get(key) {
        Some(Variant::Bool(value)) => Ok(*value),
        _ => Err(format!("{key}: expected a bool").into()),
    }
}

fn names(row: &Dict, key: &str) -> Result<Vec<String>> {
    match row.get(key) {
        Some(Variant::PackedStringArray(names)) => Ok(names.clone()),
        Some(Variant::Array(names)) => names
            .items
            .iter()
            .map(|name| {
                name.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("{key}: expected names").into())
            })
            .collect(),
        _ => Err(format!("{key}: expected names").into()),
    }
}

fn scope(row: &Dict) -> Result<Scope> {
    match text(row, "scope")?.as_str() {
        "round" => Ok(Scope::Round),
        "hour" => Ok(Scope::Hour),
        other => Err(format!("scope: unknown scope {other:?}").into()),
    }
}

fn strings(names: Vec<String>) -> Variant {
    Variant::Array(Array::new(names.into_iter().map(Variant::String).collect()))
}

fn dict(entries: impl Iterator<Item = (String, i64)>) -> Variant {
    Variant::Dict(Dict::new(
        entries
            .map(|(key, value)| (Variant::String(key), Variant::from(value)))
            .collect(),
    ))
}

/// `generator/terrain`: each tile's terrain analysis worked out again from the grids the
/// reference analysed, and held to its rasters, flow directions and low spots. The builder reads
/// the same grids and tree cover from the course, and they must be the recorded ones exactly.
pub(super) fn terrain(run: &mut FixtureRun, header: &Dict) -> Vec<Projected> {
    rows(header)
        .map(|case| {
            let course = as_dict(field(case, "course")?, "course")?;
            let course = match run.open_course(&text(course, "id")?, &text(course, "revision")?) {
                Ok(course) => course,
                Err(outcome) => return Ok((Variant::Nil, *outcome)),
            };
            let tile =
                usize::try_from(int(case, "tile")?).map_err(|_| "tile: expected a tile index")?;
            if tile >= course.data().terrain_tiles.len() {
                return Err(format!("tile {tile}: the course has no such terrain tile").into());
            }
            let (expected, actual) = terrain_pair(case)?;
            let (grids_expected, grids_actual) =
                grids_pair(case, &builder::tile_grids(&course, tile))?;
            Ok(compared((
                object([("grids", grids_expected), ("terrain", expected)]),
                object([("grids", grids_actual), ("terrain", actual)]),
            )))
        })
        .collect()
}

/// The grids and cover the reference's builder analysed for a tile, and the ones golf-sim's
/// builder reads from the course.
fn grids_pair(case: &Dict, built: &builder::TileGrids) -> Result<(Variant, Variant)> {
    let flow_in = as_dict(field(case, "flow")?, "flow")?;
    let exposure_in = as_dict(field(case, "exposure")?, "exposure")?;
    let Variant::Rect2i(inner) = field(exposure_in, "inner")? else {
        return Err("exposure.inner: expected a Rect2i".into());
    };
    let projected = |flow: &Grid, exposure: &Grid, cover: Vec<Real>, inner: [i32; 4]| {
        object([
            ("flow", grid_variant(flow)),
            ("exposure", grid_variant(exposure)),
            ("cover", Variant::PackedFloat32Array(cover)),
            ("inner", Variant::PackedInt32Array(inner.to_vec())),
        ])
    };
    Ok((
        projected(
            &grid_of(as_dict(field(flow_in, "grid")?, "flow.grid")?)?,
            &grid_of(as_dict(field(exposure_in, "grid")?, "exposure.grid")?)?,
            reals(field(exposure_in, "cover")?, "exposure.cover")?,
            *inner,
        ),
        projected(
            &built.flow,
            &built.exposure,
            built.cover.clone(),
            built.inner,
        ),
    ))
}

fn grid_variant(grid: &Grid) -> Variant {
    object([
        ("origin", grid.origin.write()),
        ("cell_m", grid.cell_m.into()),
        ("size", Variant::Vector2i(grid.size)),
        ("heights", Variant::PackedFloat32Array(grid.heights.clone())),
    ])
}

fn terrain_pair(case: &Dict) -> Result<(Variant, Variant)> {
    let flow_in = as_dict(field(case, "flow")?, "flow")?;
    let exposure_in = as_dict(field(case, "exposure")?, "exposure")?;
    let fine = grid_of(as_dict(field(flow_in, "grid")?, "flow.grid")?)?;
    let coarse = grid_of(as_dict(field(exposure_in, "grid")?, "exposure.grid")?)?;
    let cover = reals(field(exposure_in, "cover")?, "exposure.cover")?;
    let reach_m = real(field(exposure_in, "reach_m")?, "exposure.reach_m")?;
    let Variant::Rect2i(inner) = field(exposure_in, "inner")? else {
        return Err("exposure.inner: expected a Rect2i".into());
    };
    let water = terrain::flow(&fine);
    let slope = terrain::slope(&fine);
    let wetness = terrain::wetness(&fine, &water);
    let spots = terrain::low_spots(&water, terrain::LOW_SPOT_MIN_DEPTH_M, 2);
    let exposure = terrain::wind_exposure(&coarse, &cover, reach_m, Some(*inner));
    let recorded = as_dict(field(flow_in, "flow")?, "flow.flow")?;
    let expected = object([
        ("slope", values(field(flow_in, "slope")?)?),
        ("area_m2", values(field(recorded, "area_m2")?)?),
        ("depth_m", values(field(recorded, "depth_m")?)?),
        ("receiver", field(recorded, "receiver")?.clone()),
        ("wetness", values(field(flow_in, "wetness")?)?),
        ("low_spots", field(flow_in, "low_spots")?.clone()),
        ("ground_m", values(field(exposure_in, "ground_m")?)?),
        ("open", layers(field(exposure_in, "open")?)?),
        ("sheltered", layers(field(exposure_in, "sheltered")?)?),
    ]);
    let raster = |raster: &Raster| {
        object([
            ("origin", raster.origin.write()),
            ("cell_m", raster.cell_m.into()),
            ("size", Variant::Vector2i(raster.size)),
            ("values", Variant::PackedFloat32Array(raster.values.clone())),
        ])
    };
    let actual = object([
        ("slope", raster(&slope)),
        ("area_m2", raster(&water.area_m2)),
        ("depth_m", raster(&water.depth_m)),
        (
            "receiver",
            Variant::PackedInt32Array(water.receiver.clone()),
        ),
        ("wetness", raster(&wetness)),
        (
            "low_spots",
            Variant::Array(Array::new(
                spots
                    .iter()
                    .map(|spot| {
                        object([
                            ("nodes", Variant::PackedInt32Array(spot.nodes.clone())),
                            (
                                "depths_m",
                                Variant::PackedFloat32Array(spot.depths_m.clone()),
                            ),
                            ("centre", vector2(spot.centre)),
                            ("max_depth_m", spot.max_depth_m.into()),
                            ("area_m2", spot.area_m2.into()),
                            ("catchment_m2", spot.catchment_m2.into()),
                        ])
                    })
                    .collect(),
            )),
        ),
        ("ground_m", raster(&exposure.ground_m)),
        (
            "open",
            Variant::Array(Array::new(exposure.open.iter().map(raster).collect())),
        ),
        (
            "sheltered",
            Variant::Array(Array::new(exposure.sheltered.iter().map(raster).collect())),
        ),
    ]);
    Ok((expected, actual))
}

fn as_dict<'a>(value: &'a Variant, path: &str) -> Result<&'a Dict> {
    value
        .as_dict()
        .ok_or_else(|| format!("{path}: expected a dictionary").into())
}

fn real(value: &Variant, path: &str) -> Result<Real> {
    match value {
        Variant::Float(value) => Ok(value.value()),
        Variant::Int(value) => Ok(value.value() as Real),
        _ => Err(format!("{path}: expected a number").into()),
    }
}

fn reals(value: &Variant, path: &str) -> Result<Vec<Real>> {
    match value {
        Variant::PackedFloat32Array(values) | Variant::PackedFloat64Array(values) => {
            Ok(values.clone())
        }
        _ => Err(format!("{path}: expected packed floats").into()),
    }
}

fn vector2(p: Vec2) -> Variant {
    p.write()
}

fn grid_of(value: &Dict) -> Result<Grid> {
    let Some(Variant::Vector2(origin)) = value.get("origin") else {
        return Err("grid.origin: expected a Vector2".into());
    };
    let Some(Variant::Vector2i(size)) = value.get("size") else {
        return Err("grid.size: expected a Vector2i".into());
    };
    Ok(Grid {
        origin: Vec2::new(origin.values[0], origin.values[1]),
        cell_m: real(field(value, "cell_m")?, "grid.cell_m")?,
        size: *size,
        heights: reals(field(value, "heights")?, "grid.heights")?,
    })
}

fn values(raster: &Variant) -> Result<Variant> {
    as_dict(raster, "raster")?;
    Ok(raster.clone())
}

fn layers(value: &Variant) -> Result<Variant> {
    let Variant::Array(layers) = value else {
        return Err("expected an array of rasters".into());
    };
    Ok(Variant::Array(Array::new(
        layers.items.iter().map(values).collect::<Result<_>>()?,
    )))
}

/// `generator/passes-a` and the keys of the other passes: each recorded run of a pass played
/// again on the layers it read, on its stream, at its hour, and held to what it wrote and to the
/// violations it made. A pass that golf-sim has not ported yet fails its case. Each run reads its
/// course's analysis from the `generator/analysis` fixture beside it.
pub(super) fn pass_runs(run: &mut FixtureRun, header: &Dict) -> Result<Vec<Projected>> {
    let analyses = analyses(&run.companion("generator/analysis")?)?;
    Ok(rows(header)
        .map(|case| {
            let course = course_id(case)?;
            let revision = as_dict(field(case, "course")?, "course")?
                .get("revision")
                .and_then(Variant::as_str)
                .ok_or("course.revision: expected a string")?
                .to_owned();
            let analysis = analyses
                .get(&(course.clone(), revision.clone()))
                .ok_or_else(|| {
                    format!("generator/analysis has no analysis of {course} at {revision}")
                })?;
            match run.open_course(&course, &revision) {
                Ok(opened) => pass_pair(case, &opened, analysis).map(compared),
                Err(outcome) => Ok((Variant::Nil, *outcome)),
            }
        })
        .collect())
}

/// Each course's analysis in a `generator/analysis` fixture, by course id and revision.
fn analyses(fixture: &Variant) -> Result<BTreeMap<(String, String), CourseAnalysis>> {
    let header = as_dict(fixture, "generator/analysis")?;
    let mut out = BTreeMap::new();
    for case in rows(header) {
        let course = as_dict(field(case, "course")?, "course")?;
        let stamps = as_dict(field(case, "stamps")?, "stamps")?;
        let Variant::PackedByteArray(bytes) = field(case, "bytes")? else {
            return Err("bytes: expected the analysis bytes".into());
        };
        let expected = Stamps {
            course_revision: text(stamps, "course_revision")?,
            version: text(stamps, "version")?,
            sim_version: text(stamps, "sim_version")?,
        };
        let analysis = CourseAnalysis::from_bytes(bytes, &expected)
            .map_err(|refusal| format!("{refusal:?}"))?;
        out.insert((text(course, "id")?, text(course, "revision")?), analysis);
    }
    Ok(out)
}

fn ported(id: &str) -> Option<Pass> {
    use golf_sim_conditions::engine::passes::{
        bunker_sand, calendar, firmness, green_speed, history, maintenance, moisture,
        pins_and_tees, repair, rough, temporary_water, timeline, wear, weather_pattern,
    };
    Some(match id {
        calendar::ID => calendar::pass(),
        weather_pattern::ID => weather_pattern::pass(),
        history::ID => history::pass(),
        timeline::ID => timeline::pass(),
        maintenance::ID => maintenance::pass(),
        rough::ID => rough::pass(),
        wear::ID => wear::pass(),
        moisture::ID => moisture::pass(),
        firmness::ID => firmness::pass(),
        green_speed::ID => green_speed::pass(),
        temporary_water::ID => temporary_water::pass(),
        repair::ID => repair::pass(),
        bunker_sand::ID => bunker_sand::pass(),
        pins_and_tees::ID => pins_and_tees::pass(),
        _ => return None,
    })
}

fn pass_pair(
    case: &Dict,
    course: &golf_sim_course::course::Course,
    analysis: &CourseAnalysis,
) -> Result<(Variant, Variant)> {
    let id = text(case, "pass")?;
    let row = ported(&id).ok_or_else(|| format!("pass {id:?} has no port"))?;
    let request = RoundRequest::from_variant(field(case, "request")?, "request")?;
    let mut layers = Layers::new(course, analysis, &request);
    let Variant::Array(reads) = field(case, "reads")? else {
        return Err("reads: expected an array".into());
    };
    for read in &reads.items {
        let read = as_dict(read, "reads[*]")?;
        let layer = text(read, "layer")?;
        if !read
            .get("value")
            .is_some_and(|value| *value != Variant::Nil)
        {
            continue;
        }
        layers.insert(&layer, int(read, "hour")?, field(read, "value")?.clone())?;
    }
    let try_seed = Seed(int(case, "try_seed")?);
    let staged = generator::run_pass(
        &row,
        &layers,
        try_seed,
        int(case, "hour")?,
        flag(case, "safe")?,
    );
    let violations = |names: Vec<String>| Variant::PackedStringArray(names);
    let actual_writes = Variant::Dict(Dict::new(
        staged
            .writes
            .into_iter()
            .map(|(layer, value)| (Variant::String(layer), value))
            .collect(),
    ));
    let (expected_writes, actual_writes) = repair_shapes(field(case, "writes")?, &actual_writes);
    let expected = object([
        ("writes", expected_writes),
        (
            "violations",
            violations(match field(case, "violations")? {
                Variant::PackedStringArray(names) => names.clone(),
                _ => return Err("violations: expected names".into()),
            }),
        ),
    ]);
    let actual = object([
        ("writes", actual_writes),
        ("violations", violations(staged.violations)),
    ]);
    Ok((expected, actual))
}

/// Two radii of a marked area closer than this many single-precision steps of its centre's
/// coordinates make a round patch, whose turn carries no meaning (ADR 0020).
const ROUND_WITHIN_STEPS: Real = 8.0;

/// Both runs' writes, with the outline of each marked area of ground under repair replaced by its
/// shape: the outline's points turned back by the turn of its first point, so that a half turn,
/// which leaves an ellipse as it was, changes nothing, and the turn itself as the direction of
/// twice its angle. A round patch, as the reference's area says, gives no turn.
fn repair_shapes(expected: &Variant, actual: &Variant) -> (Variant, Variant) {
    const LAYER: &str = "ground_under_repair";
    let areas = |writes: &Variant| match writes.as_dict().and_then(|dict| dict.get(LAYER)) {
        Some(Variant::Array(areas)) => areas.items.clone(),
        _ => Vec::new(),
    };
    let round: Vec<bool> = areas(expected)
        .iter()
        .map(|area| ellipse_of(area).is_some_and(|(round, _, _)| round))
        .collect();
    let shaped = |writes: &Variant| {
        let Some(dict) = writes.as_dict() else {
            return writes.clone();
        };
        let entries = dict.entries().iter().map(|(key, value)| {
            if key.as_str() != Some(LAYER) {
                return (key.clone(), value.clone());
            }
            let items = areas(writes)
                .iter()
                .enumerate()
                .map(|(k, area)| shape(area, round.get(k).copied().unwrap_or(false)))
                .collect();
            (key.clone(), Variant::Array(Array::new(items)))
        });
        Variant::Dict(Dict::new(entries.collect()))
    };
    (shaped(expected), shaped(actual))
}

/// Whether a marked area's outline is round, its points turned back by the turn of its first
/// point, and the direction of twice that turn.
fn ellipse_of(area: &Variant) -> Option<(bool, Vec<Real>, Vec<Real>)> {
    let dict = area.as_dict()?;
    let (Some(Variant::Vector2(centre)), Some(Variant::PackedVector2Array(outline))) =
        (dict.get("centre"), dict.get("outline"))
    else {
        return None;
    };
    let [cx, cy] = centre.values;
    let offsets: Vec<Vec2> = outline
        .values
        .iter()
        .map(|[x, y]| Vec2::new(x - cx, y - cy))
        .collect();
    let (first, quarter) = (*offsets.first()?, *offsets.get(offsets.len() / 4)?);
    let step = cx.abs().max(cy.abs()).max(1.0) * Real::from(f32::EPSILON);
    let round = (first.length() - quarter.length()).abs() <= ROUND_WITHIN_STEPS * step;
    let turn = golf_sim_base::fm::atan2(first.y, first.x);
    let points = offsets
        .iter()
        .flat_map(|p| {
            let back = p.rotated(-turn);
            [back.x, back.y]
        })
        .collect();
    let axis = vec![
        golf_sim_base::fm::cos(2.0 * turn),
        golf_sim_base::fm::sin(2.0 * turn),
    ];
    Some((round, points, axis))
}

fn shape(area: &Variant, round: bool) -> Variant {
    let (Some(dict), Some((_, points, axis))) = (area.as_dict(), ellipse_of(area)) else {
        return area.clone();
    };
    let entries = dict.entries().iter().flat_map(|(key, value)| {
        if key.as_str() != Some("outline") {
            return vec![(key.clone(), value.clone())];
        }
        let mut shape = vec![(
            Variant::String("outline_points".into()),
            Variant::PackedFloat64Array(points.clone()),
        )];
        if !round {
            shape.push((
                Variant::String("outline_axis".into()),
                Variant::PackedFloat64Array(axis.clone()),
            ));
        }
        shape
    });
    Variant::Dict(Dict::new(entries.collect()))
}

/// `generator/checks`: each check iteration of the reference's traced rounds, its layers put in
/// as they were checked and every check called again at the recorded hour, in the recorded order.
/// Each call is held to the reference's message and to the pass it blames.
pub(super) fn check_runs(run: &mut FixtureRun, header: &Dict) -> Result<Vec<Projected>> {
    let analyses = analyses(&run.companion("generator/analysis")?)?;
    let table = golf_sim_conditions::engine::checks::table();
    Ok(rows(header)
        .map(|case| {
            let course = course_id(case)?;
            let revision = text(as_dict(field(case, "course")?, "course")?, "revision")?;
            let analysis = analyses
                .get(&(course.clone(), revision.clone()))
                .ok_or_else(|| {
                    format!("generator/analysis has no analysis of {course} at {revision}")
                })?;
            match run.open_course(&course, &revision) {
                Ok(opened) => check_pair(case, &opened, analysis, &table).map(compared),
                Err(outcome) => Ok((Variant::Nil, *outcome)),
            }
        })
        .collect())
}

fn check_pair(
    case: &Dict,
    course: &golf_sim_course::course::Course,
    analysis: &CourseAnalysis,
    table: &[Check],
) -> Result<(Variant, Variant)> {
    let request = RoundRequest::from_variant(field(case, "request")?, "request")?;
    let mut layers = Layers::new(course, analysis, &request);
    let recorded = as_dict(field(case, "layers")?, "layers")?;
    // A check reads a missing or malformed layer as empty and passes, so each one must read.
    RoundLayers::read(field(recorded, "round")?, "layers.round")?;
    for (layer, value) in as_dict(field(recorded, "round")?, "layers.round")?.entries() {
        let layer = layer.as_str().ok_or("layers.round: expected layer names")?;
        layers.insert(layer, 0, value.clone())?;
    }
    let Variant::Array(hours) = field(recorded, "hours")? else {
        return Err("layers.hours: expected an array".into());
    };
    for (hour, values) in hours.items.iter().enumerate() {
        HourLayers::read(values, &format!("layers.hours[{hour}]"))?;
        for (layer, value) in as_dict(values, "layers.hours[*]")?.entries() {
            let layer = layer.as_str().ok_or("layers.hours: expected layer names")?;
            layers.insert(layer, hour as i64, value.clone())?;
        }
    }
    let Variant::Array(calls) = field(case, "calls")? else {
        return Err("calls: expected an array".into());
    };
    let mut actual = Vec::new();
    for call in &calls.items {
        let call = as_dict(call, "calls[*]")?;
        let id = text(call, "check")?;
        let hour = int(call, "hour")?;
        let row = table
            .iter()
            .find(|row| row.id == id)
            .ok_or_else(|| format!("check {id:?} has no port"))?;
        let message = (row.test)(&layers, hour);
        let blames = match &row.blame_of {
            Some(blame_of) if !message.is_empty() => blame_of(&layers, hour),
            _ => row.blames.clone(),
        };
        actual.push(object([
            ("check", Variant::String(id)),
            ("hour", hour.into()),
            ("message", Variant::String(message)),
            ("blames", Variant::String(blames)),
        ]));
    }
    Ok((
        Variant::Array(calls.clone()),
        Variant::Array(Array::new(actual)),
    ))
}

/// `generator/analysis`: each course's analysis built again from its course and held to the
/// reference's, field by field. The recorded bytes must also decode and encode again to the same
/// bytes. The physics version in the stamps is golf-sim's own, so it is not compared.
pub(super) fn analysis(run: &mut FixtureRun, header: &Dict) -> Vec<Projected> {
    rows(header)
        .map(|case| {
            let stamps = as_dict(field(case, "stamps")?, "stamps")?;
            let Variant::PackedByteArray(bytes) = field(case, "bytes")? else {
                return Err("bytes: expected the analysis bytes".into());
            };
            let expected = Stamps {
                course_revision: text(stamps, "course_revision")?,
                version: text(stamps, "version")?,
                sim_version: text(stamps, "sim_version")?,
            };
            let recorded = CourseAnalysis::from_bytes(bytes, &expected)
                .map_err(|refusal| format!("{refusal:?}"))?;
            if recorded.to_bytes()? != *bytes {
                return Err("the recorded analysis does not encode again to its bytes".into());
            }
            let course = as_dict(field(case, "course")?, "course")?;
            let course = match run.open_course(&text(course, "id")?, &text(course, "revision")?) {
                Ok(course) => course,
                Err(outcome) => return Ok((Variant::Nil, *outcome)),
            };
            let mut built = builder::build(&course);
            built.stamps.sim_version = recorded.stamps.sim_version.clone();
            let Variant::Array(probes) = field(case, "holding")? else {
                return Err("holding: expected an array of probes".into());
            };
            let ground = CourseGround::new(&course, 0.5, 0.3, 0.0);
            let mut rolled = Vec::new();
            for probe in &probes.items {
                let probe = as_dict(probe, "holding")?;
                let Some(Variant::Vector3(position)) = probe.get("position") else {
                    return Err("holding.position: expected a Vector3".into());
                };
                let [x, y, z] = position.values;
                let speed = greens::holding_speed(&ground, Vec3::new(x, y, z));
                rolled.push(object([
                    ("hole", field(probe, "hole")?.clone()),
                    ("position", field(probe, "position")?.clone()),
                    ("holding_speed_m", speed.into()),
                ]));
            }
            Ok(compared((
                with_holding(recorded.to_variant(), Variant::Array(probes.clone())),
                with_holding(built.to_variant(), Variant::Array(Array::new(rolled))),
            )))
        })
        .collect()
}

/// An analysis's dictionary with the holding probes beside its fields.
fn with_holding(analysis: Variant, holding: Variant) -> Variant {
    let Variant::Dict(analysis) = analysis else {
        return analysis;
    };
    let entries = analysis.entries().iter().cloned();
    Variant::Dict(Dict::new(
        entries
            .chain([(Variant::from("holding"), holding)])
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use golf_sim_base::{Real, Vec2, variant::Variant};
    use golf_sim_conditions::{
        engine::support::ground,
        layers::{Field, Outline, RepairArea},
    };

    use super::{object, repair_shapes};

    fn writes(radii: (Real, Real), turn: Real) -> Variant {
        let centre = Vec2::new(1500.0, -800.0);
        let area = RepairArea {
            hole: 3,
            centre,
            outline: Outline(ground::ellipse(
                centre,
                Vec2::new(radii.0, radii.1),
                turn,
                16,
            )),
            reason: "wet hollow".into(),
        };
        object([("ground_under_repair", vec![area].write())])
    }

    fn shape(writes: &Variant, key: &str) -> Option<Vec<Real>> {
        let Some(Variant::Array(areas)) = writes.as_dict()?.get("ground_under_repair") else {
            return None;
        };
        match areas.items[0].as_dict()?.get(key)? {
            Variant::PackedFloat64Array(values) => Some(values.clone()),
            _ => None,
        }
    }

    fn apart(a: &[Real], b: &[Real]) -> Real {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, Real::max)
    }

    #[test]
    fn a_half_turn_leaves_a_marked_area_as_it_was() {
        let (a, b) = repair_shapes(
            &writes((6.0, 3.0), 0.4),
            &writes((6.0, 3.0), 0.4 + std::f64::consts::PI),
        );
        assert!(
            apart(
                &shape(&a, "outline_points").unwrap(),
                &shape(&b, "outline_points").unwrap()
            ) < 1e-3
        );
        assert!(
            apart(
                &shape(&a, "outline_axis").unwrap(),
                &shape(&b, "outline_axis").unwrap()
            ) < 1e-3
        );
        assert!(
            shape(&a, "outline").is_none(),
            "the outline is replaced by its shape"
        );
    }

    #[test]
    fn a_marked_area_that_turns_differs() {
        let (a, b) = repair_shapes(&writes((6.0, 3.0), 0.4), &writes((6.0, 3.0), 0.5));
        assert!(
            apart(
                &shape(&a, "outline_axis").unwrap(),
                &shape(&b, "outline_axis").unwrap()
            ) > 0.1
        );
        let (a, b) = repair_shapes(&writes((6.0, 3.0), 0.4), &writes((6.1, 3.0), 0.4));
        assert!(
            apart(
                &shape(&a, "outline_points").unwrap(),
                &shape(&b, "outline_points").unwrap()
            ) > 0.05
        );
    }

    #[test]
    fn a_round_area_is_compared_without_its_turn() {
        let (a, b) = repair_shapes(&writes((4.0, 4.0), 0.1), &writes((4.0, 4.0), 1.3));
        assert!(
            apart(
                &shape(&a, "outline_points").unwrap(),
                &shape(&b, "outline_points").unwrap()
            ) < 1e-3
        );
        assert!(shape(&a, "outline_axis").is_none() && shape(&b, "outline_axis").is_none());
        // At 1.5 km a single-precision step is 1.2e-4 m, so radii a centimetre apart are told
        // apart, and then the turn is compared.
        let (a, _) = repair_shapes(&writes((4.01, 4.0), 0.1), &writes((4.01, 4.0), 1.3));
        assert!(shape(&a, "outline_axis").is_some());
    }
}
