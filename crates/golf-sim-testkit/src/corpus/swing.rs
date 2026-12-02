use super::{
    read::{self, FieldError, Read},
    rules::choice,
};
use golf_sim_base::{
    Real, Seed, Vec2,
    digest::object,
    variant::{Array, Components, Dict, FloatWidth, Variant},
};
use golf_sim_swing::{
    execution::{DEFAULT_PURE_FAULT, Execution},
    session::{Phase, SwingSession, SwingView},
    spec::{StrikeMode, SwingSpec},
};

macro_rules! record {
    ($($key:ident: $value:expr),+ $(,)?) => {
        object([$( (stringify!($key), ($value).into()) ),+])
    };
}

fn vector(point: Vec2) -> Variant {
    Variant::Vector2(Components {
        values: [point.x, point.y],
        width: FloatWidth::Double,
    })
}

// A swing lasts seconds. The reference records a meter rate of 1/1.1 per second, a cap of 1.1,
// a tempo ratio of 2 or 3, rings from 0.2 to 0.42 s, and windows and a timeout under half a
// second. These ranges sit far outside that, and inside them every stamp a session derives
// stays far inside its microsecond clock.
pub(super) const MAX_POWER: Real = 2.0;
const MAX_DURATION_S: Real = 10.0;
const METER_RATES_PER_S: [Real; 2] = [0.1, 10.0];
const TEMPO_RATIOS: [Real; 2] = [0.5, 10.0];

/// A recorded execution's pure zone: the default when the reference left it out, as it does for
/// the default.
pub(super) fn pure_fault(execution: &Dict) -> Read<Real> {
    if execution.get("pure_fault").is_some() {
        read::real_within_at(execution, "pure_fault", 0.0, 1.0)
    } else {
        Ok(DEFAULT_PURE_FAULT)
    }
}

pub(super) fn spec(input: &Dict) -> Read<SwingSpec> {
    let within = |key, [min, max]: [Real; 2]| read::real_within_at(input, key, min, max);
    let power = |key| within(key, [0.0, MAX_POWER]);
    let duration = |key| within(key, [0.0, MAX_DURATION_S]);
    let vec2 = |key| read::vec2_at(input, key);
    Ok(SwingSpec {
        target_power: power("target_power")?,
        power_cap: power("power_cap")?,
        meter_rate_per_s: within("meter_rate_per_s", METER_RATES_PER_S)?,
        tempo_ratio: within("tempo_ratio", TEMPO_RATIOS)?,
        ring_min_s: duration("ring_min_s")?,
        ring_max_s: duration("ring_max_s")?,
        window_early_s: duration("window_early_s")?,
        window_late_s: duration("window_late_s")?,
        pure_fault: within("pure_fault", [0.0, 1.0])?,
        timeout_after_s: duration("timeout_after_s")?,
        strike_mode: read::at(input, "strike_mode", |code| {
            choice(&[StrikeMode::Reticle, StrikeMode::None], code)
        })?,
        drift_bias_m: vec2("drift_bias_m")?,
        drift_start_sd_m: vec2("drift_start_sd_m")?,
        drift_slide_sd_mps: vec2("drift_slide_sd_mps")?,
        steer_vertical: read::boolean_at(input, "steer_vertical")?,
        downswing_slide_gain: read::real_at(input, "downswing_slide_gain")?,
        wobble_m: vec2("wobble_m")?,
    })
}

enum Action {
    Press,
    Steer(Vec2),
    Advance,
}

struct Event {
    usec: i64,
    action: Action,
}

fn event(value: &Variant) -> Read<Event> {
    let event = read::dict(value)?;
    let usec = read::integer_at(event, "usec")?;
    let action = match read::text_at(event, "kind")? {
        "press" => Action::Press,
        "steer" => Action::Steer(read::vec2_at(event, "delta_m")?),
        "advance" => Action::Advance,
        kind => return Err(FieldError::new("kind", format!("unknown event {kind}"))),
    };
    Ok(Event { usec, action })
}

struct Stream {
    spec: SwingSpec,
    start_usec: i64,
    seed: Seed,
    events: Vec<Event>,
}

impl Stream {
    fn read(input: &Dict) -> Read<Self> {
        Ok(Self {
            spec: read::at(input, "spec", |spec| self::spec(read::dict(spec)?))?,
            start_usec: read::integer_at(input, "start_usec")?,
            seed: Seed(read::integer_at(input, "seed")?),
            events: read::list_at(input, "events", event)?,
        })
    }

    fn session(&self) -> SwingSession {
        SwingSession::new(self.spec, self.start_usec, self.seed)
    }
}

fn apply(session: &mut SwingSession, event: &Event) {
    match event.action {
        Action::Press => session.press(event.usec),
        Action::Steer(delta) => session.steer(event.usec, delta),
        Action::Advance => session.advance(event.usec),
    }
}

fn execution_snapshot(execution: Execution) -> Variant {
    let pure_fault = (execution.pure_fault != DEFAULT_PURE_FAULT)
        .then(|| ("pure_fault", execution.pure_fault.into()));
    object(
        [
            ("power", execution.power.into()),
            ("timing_error_s", execution.timing_error_s.into()),
            ("timing_fault", execution.timing_fault.into()),
            ("timed_out", Variant::Bool(execution.timed_out)),
            ("has_strike", Variant::Bool(execution.strike_m.is_some())),
            ("strike_m", vector(execution.strike_m.unwrap_or(Vec2::ZERO))),
            ("impact_usec", execution.impact_usec.into()),
            ("backswing_s", execution.backswing_s.into()),
            ("ring_s", execution.ring_s.into()),
        ]
        .into_iter()
        .chain(pure_fault),
    )
}

fn phase_code(phase: Phase) -> i64 {
    match phase {
        Phase::Backswing => 0,
        Phase::Downswing => 1,
        Phase::Done => 2,
    }
}

fn view_snapshot(view: SwingView) -> Variant {
    record! {
        phase: phase_code(view.phase),
        target_power: view.target_power,
        power_cap: view.power_cap,
        meter_rate_per_s: view.meter_rate_per_s,
        meter: view.meter,
        ring_s: view.ring_s,
        ring_min_s: view.ring_min_s,
        ring_max_s: view.ring_max_s,
        window_early_s: view.window_early_s,
        window_late_s: view.window_late_s,
        timeout_after_s: view.timeout_after_s,
        since_power_s: view.since_power_s,
        since_impact_s: view.since_impact_s,
        club_speed_mps: view.club_speed_mps,
        has_reticle: Variant::Bool(view.has_reticle),
        reticle_m: vector(view.reticle_m),
        timing_error_s: view.timing_error_s,
        timed_out: Variant::Bool(view.timed_out),
    }
}

struct View {
    usec: i64,
    phase: i64,
}

fn view(value: &Variant) -> Read<View> {
    let query = read::dict(value)?;
    // The recorder stores the query stamp in the view envelope.
    Ok(View {
        usec: read::integer_at(query, "usec")?,
        phase: read::at(query, "view", |view| {
            read::integer_at(read::dict(view)?, "phase")
        })?,
    })
}

fn replay(id: &str, stream: Stream, expected: &Dict) -> Result<Variant, String> {
    let mut session = stream.session();
    let output = |error: FieldError| error.within("output");
    let states = read::list_at(expected, "states", |state| {
        read::integer_at(read::dict(state)?, "close_usec")
    })
    .map_err(output)?;
    let queries = read::list_at(expected, "views", view).map_err(output)?;
    if states.len() != stream.events.len() {
        return Err(format!(
            "{id}: output.states: count differs from input.events"
        ));
    }
    let mut actual_states = Vec::new();
    let mut actual_views = Vec::new();
    let mut observe = |session: &SwingSession, query: &View| {
        let stamp = query.usec;
        let view = session.view_at(stamp);
        if phase_code(view.phase) != query.phase {
            return Err(format!("{id}: output.views: phase differs at {stamp}"));
        }
        actual_views.push(record! {
            usec: stamp,
            view: view_snapshot(view),
            reticle: vector(session.reticle_at(stamp)),
        });
        Ok(())
    };
    let mut queries = queries.iter().peekable();
    for (index, (event, &recorded_close)) in stream.events.iter().zip(&states).enumerate() {
        while let Some(query) = queries.next_if(|query| query.usec < event.usec) {
            observe(&session, query)?;
        }
        apply(&mut session, event);
        let close = session.close_usec();
        if close != recorded_close {
            return Err(format!("{id}: output.states[{index}].close_usec differs"));
        }
        actual_states.push(record! {
            done: Variant::Bool(session.is_done()),
            close_usec: close,
        });
    }
    for query in queries {
        observe(&session, query)?;
    }
    let execution = if let Some(actual) = session.execution() {
        let expected = expected
            .get("execution")
            .and_then(Variant::as_dict)
            .ok_or_else(|| format!("{id}: output.execution: expected execution"))?;
        let within = |error: FieldError| output(error.within("execution"));
        if actual.impact_usec != read::integer_at(expected, "impact_usec").map_err(within)? {
            return Err(format!("{id}: output.execution.impact_usec differs"));
        }
        if actual.timing_fault.partial_cmp(&0.0)
            != read::real_at(expected, "timing_fault")
                .map_err(within)?
                .partial_cmp(&0.0)
        {
            return Err(format!(
                "{id}: output.execution.timing_fault: fault side differs"
            ));
        }
        execution_snapshot(actual)
    } else {
        Variant::Nil
    };
    Ok(record! {
        states: Variant::Array(Array::new(actual_states)),
        execution: execution,
        views: Variant::Array(Array::new(actual_views)),
    })
}

fn read_case(case: &Dict) -> Read<(&str, Stream)> {
    Ok((
        read::text_at(case, "id")?,
        read::at(case, "input", |input| Stream::read(read::dict(input)?))?,
    ))
}

pub(super) fn run(case: &Dict) -> Result<Variant, String> {
    let (id, stream) = read_case(case)?;
    replay(id, stream, read::dict_at(case, "output")?)
}

fn at_cadence(stream: &Stream, end_usec: i64, step: Option<i64>) -> Option<Execution> {
    let mut session = stream.session();
    let mut next = stream.start_usec;
    for event in &stream.events {
        if let Some(step) = step {
            while next <= event.usec {
                session.advance(next);
                next += step;
            }
        } else if matches!(event.action, Action::Advance) {
            continue;
        }
        apply(&mut session, event);
    }
    if let Some(step) = step {
        while next <= end_usec {
            session.advance(next);
            next += step;
        }
    }
    // A timeout still needs the caller to report the end of the observation.
    session.advance(end_usec);
    session.execution()
}

pub fn check_cadence(case: &Dict) -> Result<(), String> {
    super::case_fields::validate(super::Runner::SwingStreams, case)?;
    let (id, stream) = read_case(case)?;
    let mut recorded = stream.session();
    let mut end_usec = stream.start_usec;
    for event in &stream.events {
        apply(&mut recorded, event);
        end_usec = end_usec.max(event.usec);
    }
    let expected = recorded.execution();
    for cadence in [None, Some(1_000)] {
        if at_cadence(&stream, end_usec, cadence) != expected {
            return Err(format!(
                "{id}: swing execution differs at cadence {cadence:?}"
            ));
        }
    }
    Ok(())
}
