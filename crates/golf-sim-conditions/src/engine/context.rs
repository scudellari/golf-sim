//! What one pass can touch while it runs, and the layers of a round in the making.
//!
//! A pass sees the course, the analysis, the request, its own random stream, the layers its row
//! reads, and the layers its row writes. A read hands out a copy, so a pass cannot change a layer
//! it only reads. A write is staged, and the engine stores it when the pass returns without a
//! violation. A read or a write of an undeclared layer, and a read of an hour this run has not
//! computed, are recorded as violations and fail the generation.

use golf_sim_base::{Seed, seed::SeedStream, variant::Variant};
use golf_sim_course::course::Course;

use crate::{
    analysis::value::CourseAnalysis,
    layers::{Calendar, Field, Scope, TABLE},
    request::RoundRequest,
};

use super::engine::Pass;

/// The hours of the day a round holds a value for: 0 to 24.
pub const HOURS: usize = 25;

/// The position of a layer in `TABLE`, or `None` for a name that is not a layer.
pub fn layer_index(layer: &str) -> Option<usize> {
    TABLE.iter().position(|(id, _)| *id == layer)
}

/// The scope of a layer, or `None` for a name that is not a layer.
pub fn scope_of(layer: &str) -> Option<Scope> {
    layer_index(layer).map(|index| TABLE[index].1)
}

/// Read-only access to every layer of a round in the making, for the checks and the plan.
pub struct Layers<'a> {
    pub course: &'a Course,
    pub analysis: &'a CourseAnalysis,
    pub request: &'a RoundRequest,
    round: Vec<Option<Variant>>,
    hours: Vec<Vec<Option<Variant>>>,
}

impl<'a> Layers<'a> {
    pub fn new(
        course: &'a Course,
        analysis: &'a CourseAnalysis,
        request: &'a RoundRequest,
    ) -> Self {
        Self {
            course,
            analysis,
            request,
            round: vec![None; TABLE.len()],
            hours: vec![vec![None; TABLE.len()]; HOURS],
        }
    }

    /// A round layer's value in snapshot form.
    pub fn of_round(&self, layer: &str) -> Option<&Variant> {
        self.round.get(layer_index(layer)?)?.as_ref()
    }

    /// An hourly layer's value at `hour` of the day, in snapshot form.
    pub fn at(&self, layer: &str, hour: i64) -> Option<&Variant> {
        let hour = usize::try_from(hour).ok()?;
        self.hours.get(hour)?.get(layer_index(layer)?)?.as_ref()
    }

    /// The calendar, which sets the hours the hourly passes and checks run on.
    pub fn calendar(&self) -> Option<Calendar> {
        Calendar::read(self.of_round("calendar")?, "calendar").ok()
    }

    /// Puts a layer's value in, for a round layer or at `hour` of an hourly one, as a check of
    /// one pass on recorded layers needs.
    pub fn insert(&mut self, layer: &str, hour: i64, value: Variant) -> Result<(), String> {
        let scope = scope_of(layer).ok_or_else(|| format!("layer '{layer}' is not a layer"))?;
        self.store(layer, scope, hour, value)
    }

    /// Stores a value a pass of `scope` staged, for the round or for `hour`. Errs on an hour
    /// the day does not have.
    pub(crate) fn store(
        &mut self,
        layer: &str,
        scope: Scope,
        hour: i64,
        value: Variant,
    ) -> Result<(), String> {
        let index = layer_index(layer).ok_or_else(|| format!("layer '{layer}' is not a layer"))?;
        match scope {
            Scope::Round => self.round[index] = Some(value),
            Scope::Hour => {
                let slot = usize::try_from(hour)
                    .ok()
                    .and_then(|at| self.hours.get_mut(at))
                    .ok_or_else(|| format!("layer '{layer}' has no hour {hour}"))?;
                slot[index] = Some(value);
            }
        }
        Ok(())
    }
}

/// One run of one pass: what it reads and writes, and its stream.
pub struct Context<'a, 'b> {
    pub course: &'a Course,
    pub analysis: &'a CourseAnalysis,
    pub request: &'a RoundRequest,
    /// This pass's own stream for this try, and for this hour in an hourly pass.
    pub stream: SeedStream,
    pub(crate) violations: Vec<String>,
    pub(crate) used_reads: Vec<String>,
    pub(crate) used_writes: Vec<String>,
    pub(crate) staged: Vec<(String, Variant)>,
    row: &'b Pass,
    try_seed: Seed,
    stream_seed: Seed,
    hour: i64,
    layers: &'b Layers<'a>,
}

impl<'a, 'b> Context<'a, 'b> {
    /// `try_seed` is the seed of the pass for this try. An hourly pass draws from its child for
    /// the hour.
    pub(crate) fn new(row: &'b Pass, layers: &'b Layers<'a>, try_seed: Seed, hour: i64) -> Self {
        let stream_seed = if hour < 0 {
            try_seed
        } else {
            try_seed.derive(&format!("hour/{hour}"))
        };
        Self {
            course: layers.course,
            analysis: layers.analysis,
            request: layers.request,
            stream: SeedStream::new(stream_seed),
            hour,
            violations: Vec::new(),
            used_reads: Vec::new(),
            used_writes: Vec::new(),
            staged: Vec::new(),
            row,
            try_seed,
            stream_seed,
            layers,
        }
    }

    /// The hour of the day an hourly pass is working on. -1 in a pass that runs once.
    pub fn hour(&self) -> i64 {
        self.hour
    }

    /// The seed of this pass for this try.
    pub fn try_seed(&self) -> Seed {
        self.try_seed
    }

    /// The seed `stream` started from.
    pub fn stream_seed(&self) -> Seed {
        self.stream_seed
    }

    /// A stream of this pass that is the same at every hour, for a draw that must not change
    /// through the day, such as one green's share of the speed.
    pub fn steady_stream(&self, label: &str) -> SeedStream {
        SeedStream::derived(self.try_seed, label)
    }

    /// A declared layer's value: a round layer, or this hour's value of an hourly layer.
    pub fn read<T: Field>(&mut self, layer: &str) -> Option<T> {
        let value = self.read_value(layer)?;
        self.parsed(layer, &value)
    }

    /// `read` in snapshot form.
    pub fn read_value(&mut self, layer: &str) -> Option<Variant> {
        if scope_of(layer) == Some(Scope::Hour) && self.hour < 0 {
            self.violations.push(format!(
                "pass '{}' read hourly layer '{layer}' without naming an hour",
                self.row.id
            ));
            return None;
        }
        self.fetch(layer, self.hour, false)
    }

    /// A declared hourly layer's value at an hour of the day this run has computed: any hour up
    /// to the last for a pass that runs once, and this hour or an earlier one for an hourly pass.
    pub fn read_at<T: Field>(&mut self, layer: &str, at_hour: i64) -> Option<T> {
        let value = self.read_value_at(layer, at_hour)?;
        self.parsed(layer, &value)
    }

    /// `read_at` in snapshot form.
    pub fn read_value_at(&mut self, layer: &str, at_hour: i64) -> Option<Variant> {
        if scope_of(layer).is_some_and(|scope| scope != Scope::Hour) {
            return None;
        }
        self.fetch(layer, at_hour, false)
    }

    /// The value an hourly layer had one hour ago, or `None` at the first hour. A pass may ask
    /// this of a layer it reads or writes.
    pub fn previous<T: Field>(&mut self, layer: &str) -> Option<T> {
        let value = self.previous_value(layer)?;
        self.parsed(layer, &value)
    }

    /// `previous` in snapshot form.
    pub fn previous_value(&mut self, layer: &str) -> Option<Variant> {
        if self.hour > 0 {
            self.fetch(layer, self.hour - 1, true)
        } else {
            None
        }
    }

    /// Stages a declared layer's value: for the round, or for this hour.
    pub fn write<T: Field>(&mut self, layer: &str, value: &T) {
        self.write_value(layer, value.write());
    }

    /// `write` in snapshot form.
    pub fn write_value(&mut self, layer: &str, value: Variant) {
        if !self.row.writes.iter().any(|id| id == layer) {
            self.violations.push(format!(
                "pass '{}' wrote layer '{layer}', which its row does not declare",
                self.row.id
            ));
            return;
        }
        note(&mut self.used_writes, layer);
        match self.staged.iter_mut().find(|(id, _)| id == layer) {
            Some(staged) => staged.1 = value,
            None => self.staged.push((layer.into(), value)),
        }
    }

    /// The one road from a pass to the round's layers: it checks the row and the hour, and hands
    /// out a copy.
    fn fetch(&mut self, layer: &str, at: i64, own: bool) -> Option<Variant> {
        if self.row.reads.iter().any(|id| id == layer) {
            note(&mut self.used_reads, layer);
        } else if !(own && self.row.writes.iter().any(|id| id == layer)) {
            self.violations.push(format!(
                "pass '{}' read layer '{layer}', which its row does not declare",
                self.row.id
            ));
            return None;
        }
        if scope_of(layer) == Some(Scope::Round) {
            return self.layers.of_round(layer).cloned();
        }
        // An hourly pass has computed up to its own hour in this run, and a pass that runs once
        // comes after every hour.
        let computed = if self.hour >= 0 {
            self.hour
        } else {
            self.layers
                .calendar()
                .map_or(-1, |calendar| calendar.last_hour)
        };
        if at < 0 || at > computed {
            self.violations.push(format!(
                "pass '{}' read layer '{layer}' at hour {at}, which this run has not computed",
                self.row.id
            ));
            return None;
        }
        self.layers.at(layer, at).cloned()
    }

    fn parsed<T: Field>(&mut self, layer: &str, value: &Variant) -> Option<T> {
        match T::read(value, layer) {
            Ok(value) => Some(value),
            Err(error) => {
                self.violations.push(format!(
                    "pass '{}' read layer '{layer}' as the wrong type: {error}",
                    self.row.id
                ));
                None
            }
        }
    }
}

/// Adds `layer` to `used` once, keeping the order of first use.
fn note(used: &mut Vec<String>, layer: &str) {
    if !used.iter().any(|id| id == layer) {
        used.push(layer.into());
    }
}
