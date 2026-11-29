use golf_sim_base::{Real, Seed};
use golf_sim_swing::{
    hands::{Swing, exact},
    session::SwingSession,
    spec::SwingSpec,
};

const START_USEC: i64 = 1_000_000;
const POWER_USEC: i64 = START_USEC + 800_000;
const IMPACT_USEC: i64 = POWER_USEC + 300_000;

fn swung(spec: SwingSpec) -> SwingSession {
    let mut session = SwingSession::new(spec, START_USEC, Seed(7));
    session.press(POWER_USEC);
    session.press(IMPACT_USEC);
    session
}

#[test]
fn a_cap_the_meter_never_reaches_leaves_both_presses_to_the_golfer() {
    for (power_cap, meter_rate_per_s) in [(Real::INFINITY, 1.0), (1e300, 1.0), (1.1, 1e-300)] {
        let spec = SwingSpec {
            power_cap,
            meter_rate_per_s,
            ..SwingSpec::default()
        };
        let execution = swung(spec).execution().unwrap();
        assert_eq!(
            execution.impact_usec, IMPACT_USEC,
            "cap {power_cap}, rate {meter_rate_per_s}"
        );
        assert!(!execution.timed_out);
    }
}

#[test]
fn a_ring_longer_than_the_clock_closes_at_the_clock_end() {
    for ring_min_s in [Real::INFINITY, 1e300] {
        let spec = SwingSpec {
            ring_min_s,
            ..SwingSpec::default()
        };
        let session = swung(spec);
        assert_eq!(session.close_usec(), i64::MAX, "ring {ring_min_s}");
        assert_eq!(session.execution().unwrap().impact_usec, IMPACT_USEC);
    }
}

#[test]
fn a_timeout_longer_than_the_clock_never_times_out() {
    for timeout_after_s in [Real::INFINITY, 1e300] {
        let spec = SwingSpec {
            timeout_after_s,
            ..SwingSpec::default()
        };
        let mut session = SwingSession::new(spec, START_USEC, Seed(7));
        session.press(POWER_USEC);
        session.advance(i64::MAX - 1);
        assert!(!session.is_done(), "timeout {timeout_after_s}");
        session.press(IMPACT_USEC);
        assert_eq!(session.execution().unwrap().impact_usec, IMPACT_USEC);
    }
}

#[test]
fn an_exact_swing_longer_than_the_clock_strikes_at_the_clock_end() {
    let swing = Swing::Exact {
        power: 1e300,
        timing_fault: 0.0,
        strike_m: None,
    };
    let execution = exact(&SwingSpec::default(), swing, START_USEC);
    assert_eq!(execution.impact_usec, i64::MAX);
}
