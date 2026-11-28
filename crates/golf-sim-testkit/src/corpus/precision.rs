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
}

impl Precision {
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
