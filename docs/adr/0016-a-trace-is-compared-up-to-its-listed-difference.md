# 0016. A trace is compared up to its listed difference

- Status: Accepted, amended by 0017 and below (2026-12-04)
- Date: 2026-12-02

## Context

`traces/hole` plays a recorded session through the console call by call. On a consumer's real course, 201 of 211 recorded traces pass. Each of the other 10 matches every call before its first difference. A throwaway build that changed one input at a time showed what moves each one.

- **Four strokes hit the flagstick.** Each carries within 6e-5 m of the reference's carry and hits the stick at 1.5 to 2.6 m/s. Moving the start of two of them across its single-precision cell moves the rest by 3 cm at most, against differences of 1.6 and 2.0 m. With the reference's flagstick restitution and friction (0.3 and 0.3), three of the strokes rest within 9 mm of the recorded rest. The fourth reaches the stick at 1.5 m/s, and the reference holes it. The reference's stick catches any ball at 1.626 m/s or less, and the core's stick tests the catch along the rebound line.
- **One putt is captured on a slope.** It is a putt preview's roll and the putt itself. With the reference's capture speed, which ignores the slope, the whole trace passes.
- **Three drops.** The reference keeps its drop spots in a single-precision array, and the ball settles from the rounded spot. The dropped ball lies at most 1.1e-4 m from the core's ball, less than one single-precision step of its coordinates. The HUD's distances from that ball differ by no more than the ball does, but that is up to 51 steps of their own size, because the tolerance takes its steps from the result's magnitude and not from the coordinates'.
- **One aim.** The reference reads the aim point in single precision. Over the 46 m aim, half a step of the coordinates turns the aim by 8.4 steps of its own size, against a bound of 8.
- **One putt line.** The line ends at its first point 0.9 m from its start. The core's point at that index lies 0.89999 m from the start, and the reference's single-precision point lies 0.90001 m from it, so the core's line has one more point.

The physics layers prove precision at run time (ADR 0011) and find the model changes with a probe in the physics. Neither reaches a trace. The console plays its strokes and previews without a probe, and a trace has no checkpoints to replay.

## Decision

- A `[[trace_departure]]` rule in `testdata/departures.toml` names a fixture key, the SHA-256 of a case ID, the first call that differs, and the change or the single-precision value that moves it. The call is the index the check's failure path prints, which counts the compared calls. The settings calls a trace replays without comparing, such as `defer_previews`, are not counted.
- The check compares the listed trace up to that call. Every call before it must match within the layer's tolerances, and the listed call must leave them. A rule whose call is past the trace's end fails.
- The ten traces above are listed. The flagstick strokes name physics 0.9.0, the slope capture names physics 0.10.0, and each precision listing names the single-precision value.

## Alternatives considered

- **Skip the ten cases whole.** A whole-case departure says nothing about the calls before the difference, and a later fault in them would pass unseen.
- **Widen the HUD's and the aim's bounds.** A wider bound would pass the same error on every trace, also on short distances, where it would hide a real fault.
- **Find the model changes with the physics probe.** This is more robust than a list, because a recorded trace again would need no new rule. It needs a probe through the console's strokes and previews, which the console does not have. It is a later change.
- **Place a dropped ball at the reference's recorded position, as the strokes are placed at their recorded rests (ADR 0009).** It would check the rest of each drop's trace. It needs a seeded drop in the hole for the runner only.

## Consequences

- A listed trace is checked up to its first difference, and only that one call is listed.
- A rule fails when its trace stops differing at the listed call or starts differing earlier. A trace recorded again whose calls move needs its rule moved.
- A rule matches no case when its trace is not in the fixture, as on a run without the local data. A rule for a trace that leaves the local data stays until someone removes it.
- A precision listing rests on the evidence above, not on a proof run by the check. A fault that shows first at the listed call would pass. A fault anywhere before it still fails.

## Amendment (2026-12-03): the model probe is gone

Every fixture is now recorded at the reference's physics 0.12.0, which took the flagstick, slope-capture and green-bounce responses, so the physics layers no longer find model changes with a probe. The probe is deleted, and the alternative above no longer applies.

## Amendment (2026-12-04): a hole record's stroke can be listed

Two real-course records of `records/holes` fail from their recorded rests at a new course revision, each on its second stroke: one rests 0.155 m from the recorded rest and one 0.052 m. Moving the recorded rest of the stroke before by one single-precision step in each axis moves the second rest by up to 0.11 m, past its difference. For the first, a start one step up in z rests 0.8 mm from the recorded rest, and one step up in x 2.0 mm: a neighbouring start gives the reference's result. The same two strokes are listed as precision departures of `traces/hole`.

- A `[[trace_departure]]` rule may name `records/holes`. Its `call` is the listed stroke's attempt, counted from 0.
- The listed stroke's simulated result must differ. Its lie and rulings are settled at the recorded rest, so they are still compared. Every other stroke is still compared, each from its recorded rest, so strokes after the listed one are checked too, which a trace cannot do. A rule whose stroke matches, or is not in the record, fails.
- A listed record is not replayed as one chain, because the chain carries the listed difference into every later stroke.
