//! A `tracing` layer that forwards the core's spans and events into Godot's log and keeps the
//! last lines for a feedback bundle. Godot prints info and above: a warning as a warning, an
//! error as an error. The tail keeps debug and above. Every call runs on Godot's main thread, so
//! one lock serves the tail.

use std::{
    collections::VecDeque,
    fmt::Write as _,
    sync::{Mutex, Once},
};

use godot::prelude::*;
use tracing::{
    Event, Level, Subscriber,
    field::{Field, Visit},
    span::Attributes,
};
use tracing_subscriber::{
    Layer, filter::filter_fn, layer::Context, prelude::*, registry::LookupSpan,
};

const TAIL_LINES: usize = 200;

static TAIL: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static INSTALL: Once = Once::new();

/// Makes the layer the process's subscriber, once. A host that installed its own keeps it, and
/// the tail then stays empty.
///
/// The layer keeps events, and the round, hole and recorded-stroke spans, which name the seed,
/// the hole and the club. It turns away the physics' phase and step spans by their metadata, so
/// those cost one check each, as with no subscriber.
pub(crate) fn install() {
    INSTALL.call_once(|| {
        let kept = filter_fn(|metadata| {
            *metadata.level() <= Level::DEBUG
                && (metadata.is_event()
                    || matches!(metadata.name(), "round" | "hole")
                    || metadata.fields().field("stroke_number").is_some())
        });
        if tracing_subscriber::registry()
            .with(GodotLog.with_filter(kept))
            .try_init()
            .is_err()
        {
            godot_warn!(
                "golf-sim: another tracing subscriber is installed, so log_tail stays empty"
            );
        }
    });
}

/// The last `n` lines, oldest first.
pub(crate) fn tail(n: usize) -> PackedStringArray {
    let tail = TAIL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tail.iter()
        .skip(tail.len().saturating_sub(n))
        .map(GString::from)
        .collect()
}

/// A request the core refused, as a warning.
pub(crate) fn refused(message: &str) {
    tracing::warn!(target: "golf_sim_godot", "{message}");
}

struct GodotLog;

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for GodotLog {
    fn on_new_span(&self, attributes: &Attributes<'_>, _: &tracing::span::Id, _: Context<'_, S>) {
        let metadata = attributes.metadata();
        let mut line = Line(metadata.name().to_owned());
        attributes.record(&mut line);
        emit(*metadata.level(), line.0);
    }

    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        let metadata = event.metadata();
        let mut line = Line(String::new());
        if let Some(scope) = context.event_scope(event) {
            for span in scope.from_root() {
                let _ = write!(line.0, "{}: ", span.name());
            }
        }
        event.record(&mut line);
        emit(*metadata.level(), line.0);
    }
}

fn emit(level: Level, line: String) {
    let line = format!("golf-sim {level}: {}", line.trim());
    if level == Level::ERROR {
        godot_error!("{line}");
    } else if level == Level::WARN {
        godot_warn!("{line}");
    } else if level == Level::INFO {
        godot_print!("{line}");
    }
    let mut tail = TAIL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if tail.len() == TAIL_LINES {
        tail.pop_front();
    }
    tail.push_back(line);
}

struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.0, " {value:?}");
        } else {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            let _ = write!(self.0, " {value}");
        } else {
            let _ = write!(self.0, " {}={value}", field.name());
        }
    }
}
