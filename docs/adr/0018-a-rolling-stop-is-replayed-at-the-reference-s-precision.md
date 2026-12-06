# 0018. A rolling stop is replayed at the reference's precision

- Status: Accepted
- Date: 2026-12-03

## Context

In a consumer's local recordings, on its real course and in its own test suites, 36 recorded strokes in `physics/strokes` failed because the ball came to rest one or a few ground steps earlier or later than in the core, a step being 2.08 ms on a green and 4.17 ms elsewhere, against the 1 ms row for an event time. Every checkpoint before the rest was within its row. Restarted from the recorded pure roll, the core still stopped on its own step, so the restart proof refused them. `physics/facade` had the same 36 launches and 22 delivered shots.

The reference holds the rolling ball's velocity in single precision. The roll slows by about 1e-3 m/s a step, and over some 2,000 steps the rounding of each step's velocity moves the speed by enough to cross the stop threshold a step or more sooner or later. A replay of the pure roll with the core's ground step, each vector result rounded to single precision as in [ADR 0011](0011-a-stroke-s-first-event-is-replayed-at-the-reference-s-precision.md), and the ground queried at the ball's single-precision position as the reference queries it, gives the recorded rest time on 35 of the 36 strokes, and on all 22 delivered shots. The same replay in double precision gives the core's rest time and position exactly on all of them. On a level green, for example, the reference stops at 4.8375 s after 2,139 steps and the core at 4.8396 s after 2,140. The single-precision replay stops at 4.8375 s, and its rest lies within one single-precision step of the recorded one.

## Decision

- When a stroke's precision proof fails, the proof tries the stop. Both shots must end in a pure roll and its rest.
- The pure roll is replayed to rest with the core's ground step, operation for operation, twice.
  - From the recorded pure roll at the reference's precision, the replay must give the recorded rest time to within 1e-9 s, and its rest within 4 single-precision steps of the recorded one.
  - From the core's own pure roll in double precision, the replay must give the core's rest time and position exactly.
- Both replays must end the same way: stopped by the rolling step, or by a rise. The rests may lie any number of ground steps apart, because each replay must give its own rest. Both shots are then cut before the earlier rest, less the time between the two rests, and must agree within their rows. The proof's threshold is `rolling stop`.
- A delivered shot in `physics/facade` tries the stop on its replay from the recorded launch. Its threshold is `recorded launch, rolling stop`. `stroke/facade` has no stop proof.
- A replay that leaves the ground, meets an obstacle, the flagstick or the cup, or changes surface is refused, and the stroke keeps the ordinary check.

## Alternatives considered

- **A wider row for the rest time.** It would also pass a ground step with a wrong deceleration, which moves the rest by the same amount.
- **A bound on the velocity's rounding over the roll.** Each step's rounding depends on the speed and the slope, so the bound needs a constant for every operation, and it is looser than a replay that must give the recorded step.
- **List the strokes as departures without a proof.** A port error in the ground step would look the same.

## Consequences

- The replay mirrors `roll::step`, the ground step's travel, the rise that stops a roll and the terrain following. A change to any of them must change the replay too, or the double-precision check refuses the proof.
- One stroke still stops a step from the single-precision replay. The reference's roll there differs from the replay in some operation not yet found, and it stays a failure.
- The precision ledger lists the proved strokes, publicly and from a consumer's real course, as `golf corpus precision` writes it.
- [ADR 0028](0028-a-rolling-stop-replays-the-reference-s-own-roll.md) changes the replay: it queries the ground in double precision and samples a course as the reference does, moves the ball by its unrounded travel, and starts from the reference's own double-precision start when the case records it.
