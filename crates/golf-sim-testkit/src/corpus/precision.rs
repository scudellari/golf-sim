use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    fmt, fs,
    io::Write,
    path::{Path, PathBuf},
};

use golf_sim_base::{
    corpus,
    digest::sha256_hex,
    variant::{Dict, Variant},
};
use serde::Deserialize;

use crate::tolerance::{CaseOutcome, CheckReport, Departures};

use super::{FixtureRun, Result};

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

type Thresholds = BTreeMap<(&'static str, &'static str), BTreeSet<String>>;

#[derive(Default)]
pub(super) struct Precision {
    rules: BTreeMap<String, Thresholds>,
}

impl Precision {
    pub fn insert(&mut self, key: &str, call: &'static str, threshold: &'static str, id: &str) {
        self.rules
            .entry(key.into())
            .or_default()
            .entry((call, threshold))
            .or_default()
            .insert(sha256_hex(id.as_bytes()));
    }

    fn merge(&mut self, scan: Self) {
        for (key, rules) in scan.rules {
            let merged = self.rules.entry(key).or_default();
            for (rule, ids) in rules {
                merged.entry(rule).or_default().extend(ids);
            }
        }
    }

    fn blocks(&self) -> BTreeMap<&str, Vec<String>> {
        self.rules.iter().map(|(key, rules)| {
            let blocks = rules.iter().map(|(&(call, threshold), ids)| {
                let lines = ids.iter().map(|id| format!("    \"{id}\",\n")).collect::<String>();
                format!(
                    "[[precision_departure]]\nfixture = {key:?}\ncall = {call:?}\nthreshold = {threshold:?}\nids_sha256 = [\n{lines}]"
                )
            }).collect();
            (key.as_str(), blocks)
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
    use fmt::Write as _;

    if files.is_empty() {
        return Err("precision requires at least one fixture".into());
    }
    let mut combined = Precision::default();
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
        let count = run.cases().len();
        run.precision_scan = Some(Precision::default());
        let previous = SCANNING.replace(true);
        let report = run.check_with(|_| {});
        SCANNING.set(previous);
        let report = CheckReport::from_result(report)?;
        let mut scan = run.precision_scan.take().unwrap();
        let rules = scan.rules.entry(run.key.clone()).or_default();
        let admitted = rules.values().map(BTreeSet::len).sum::<usize>();
        writeln!(
            summary,
            "# {}: {count} cases, {admitted} proved, {} refused, {} failed without a departure",
            run.key,
            report.refused.len(),
            report.failure_count(),
        )?;
        combined.merge(scan);
    }
    for (key, rules) in &combined.rules {
        for ((call, threshold), ids) in rules {
            writeln!(summary, "# {key} {call}, {threshold}: {} ids", ids.len())?;
        }
    }
    let blocks = combined.blocks();
    if let Some(path) = write {
        let original = fs::read_to_string(path)?;
        let rewritten = replace_rules(&original, blocks)?;
        if rewritten != original {
            write_replacement(path, &rewritten)?;
        }
    } else {
        for rules in blocks.into_values() {
            for rule in rules {
                writeln!(summary, "\n{rule}")?;
            }
        }
    }
    Ok(summary)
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
