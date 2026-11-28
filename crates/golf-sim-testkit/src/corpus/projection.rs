use std::{
    collections::BTreeMap,
    fmt::Write,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use golf_sim_base::variant::{Array, Dict, Variant};

use crate::tolerance::{CaseOutcome, Fixture};

use super::Result;

pub(super) type Pair = (Variant, Variant);
pub(super) type Projected = Result<(Variant, CaseOutcome)>;
type Outcome = std::result::Result<CaseOutcome, String>;

pub(super) fn compared((expected, actual): Pair) -> (Variant, CaseOutcome) {
    (expected, actual.into())
}

pub(super) fn rows(header: &Dict) -> impl ExactSizeIterator<Item = &Dict> {
    #[allow(
        clippy::unreachable,
        reason = "the envelope decoder validates the header, rows, and case IDs"
    )]
    let Some(Variant::Array(cases)) = header.get("cases") else {
        unreachable!("validated fixture cases");
    };
    #[allow(
        clippy::unwrap_used,
        reason = "the envelope decoder validates the header, rows, and case IDs"
    )]
    cases.items.iter().map(|case| case.as_dict().unwrap())
}

pub(super) fn id(case: &Dict) -> &str {
    #[allow(
        clippy::unwrap_used,
        reason = "the envelope decoder validates the header, rows, and case IDs"
    )]
    case.get("id").and_then(Variant::as_str).unwrap()
}

pub(super) fn replay_header(header: &Dict, excluded: &BTreeMap<usize, Outcome>) -> Dict {
    let mut replay = header.clone();
    #[allow(
        clippy::unreachable,
        reason = "the envelope decoder validates the header, rows, and case IDs"
    )]
    let Some(Variant::Array(cases)) = replay.get_mut("cases") else {
        unreachable!("validated fixture cases");
    };
    let mut index = 0;
    cases.items.retain(|_| {
        let keep = !excluded.contains_key(&index);
        index += 1;
        keep
    });
    replay
}

pub(super) struct Projection {
    dir: PathBuf,
    outcomes: Vec<Option<Outcome>>,
    header: Dict,
}

impl Projection {
    pub(super) fn prepare(
        header: &Dict,
        testdata: &Path,
        tolerance_layer: Option<&str>,
        pairs: impl IntoIterator<Item = Projected>,
        departures: Vec<(&str, &str)>,
        mut excluded: BTreeMap<usize, Outcome>,
    ) -> Result<Self> {
        let dir = Self::scratch_dir()?;
        let mut projection = Self {
            dir,
            outcomes: Vec::new(),
            header: header.clone(),
        };
        fs::create_dir(projection.dir.join("testdata"))?;
        let mut cases = Vec::new();
        let mut pairs = pairs.into_iter();
        for (index, case) in rows(header).enumerate() {
            let (expected, outcome) = match excluded.remove(&index) {
                Some(outcome) => (Variant::Nil, outcome),
                None => match pairs.next().ok_or("missing projected case")? {
                    Ok((expected, outcome)) => (expected, Ok(outcome)),
                    Err(error) => (Variant::Nil, Err(error.to_string())),
                },
            };
            let mut case = case.entries().to_vec();
            case.retain(|(key, _)| {
                !matches!(key.as_str(), Some("output" | "corpus_projection_index"))
            });
            case.push(("output".into(), expected));
            case.push((
                "corpus_projection_index".into(),
                (projection.outcomes.len() as i64).into(),
            ));
            cases.push(Variant::Dict(Dict::new(case)));
            projection.outcomes.push(Some(outcome));
        }
        *projection
            .header
            .get_mut("cases")
            .ok_or("missing projected cases")? = Variant::Array(Array::new(cases));

        let config = testdata.join("tolerances.toml");
        let limits = match fs::read_to_string(config) {
            Ok(limits) => limits,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                include_str!("../../tolerances.toml").to_owned()
            }
            Err(error) => return Err(error.into()),
        };
        let limits = if let Some(layer) = tolerance_layer {
            let key = header
                .get("layer")
                .and_then(Variant::as_str)
                .ok_or("missing projected fixture layer")?;
            let mut table: toml::Table = toml::from_str(&limits)?;
            if !table.contains_key(key) {
                let row = table
                    .get(layer)
                    .ok_or_else(|| format!("no tolerances for {layer:?}"))?;
                table.insert(key.into(), row.clone());
            }
            toml::to_string(&table)?
        } else {
            limits
        };
        fs::write(projection.dir.join("testdata/tolerances.toml"), limits)?;
        let mut listed = match fs::read_to_string(testdata.join("departures.toml")) {
            Ok(listed) => listed,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                include_str!("../../departures.toml").to_owned()
            }
            Err(error) => return Err(error.into()),
        };
        let key = header
            .get("layer")
            .and_then(Variant::as_str)
            .ok_or("missing projected fixture layer")?;
        let layer = key.split_once('/').map_or(key, |(layer, _)| layer);
        let quoted = |value: &str| toml::Value::String(value.to_owned());
        for (id, reason) in departures {
            writeln!(
                listed,
                "\n[[departure]]\nid = {}\nlayer = {}\nchange = {}",
                quoted(id),
                quoted(layer),
                quoted(reason),
            )?;
        }
        fs::write(projection.dir.join("testdata/departures.toml"), listed)?;
        Ok(projection)
    }

    pub(super) fn outcome(&mut self, case: &Dict) -> std::result::Result<CaseOutcome, String> {
        let Some(Variant::Int(index)) = case.get("corpus_projection_index") else {
            return Err("missing projected case index".into());
        };
        usize::try_from(index.value())
            .ok()
            .and_then(|index| self.outcomes.get_mut(index))
            .and_then(Option::take)
            .ok_or_else(|| "unknown or previously checked projected case index".to_owned())?
    }

    pub(super) fn fixture(&mut self) -> Fixture {
        Fixture::from_header(std::mem::take(&mut self.header), self.dir.join("testdata"))
    }

    fn scratch_dir() -> Result<PathBuf> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("golf-projection-{}-{seq}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(path),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl Drop for Projection {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
