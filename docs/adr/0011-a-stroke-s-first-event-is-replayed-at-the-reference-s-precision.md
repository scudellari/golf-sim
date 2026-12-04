# 0011. A stroke's first event is replayed at the reference's precision

- Status: Accepted
- Date: 2026-11-30

## Context

A precision proof accepts a stroke only when every checkpoint before the first one that differs lies within single-precision rounding: 4 steps of the largest vector component, and 1e-6 s for a time. On a consumer's real course, 129 recorded strokes failed that check at their first event after launch. 127 of these events were the apex, from 0.3 to 3.5 s into the flight, and 2 were a trunk contact at 0.09 s. The excess was 1 to 3 times the bound on the apex time, 1 to 8 times on the spin, and 159 times on the outgoing speed of the trunk contact. A height search within 4 steps of the launch moved none of them.

The reference holds vectors in single precision and scalars in double precision. A replay of its flight with golf-sim's operations, each vector result rounded to single precision, reproduces all 129 events to the bit, in all ten fields. The same replay in double precision gives golf-sim's own events exactly. The excess is the reference's rounding, gathered over the steps. The spin is the clearest case. The reference's decay factor per step, exp(-0.0278 / 60) in single precision, is 2.1e-8 too small, so the spin drifts by 0.18 of a step every step. Over 175 steps that predicts 3.0e-3 rad/s on the largest case, and the measured drift is 3.0e-3 rad/s. A trunk contact takes its normal from positions near 950 m, where one single-precision step is 6e-5 m. A shift of 1e-5 m across the path moves the outgoing speed by 1.7e-4 m/s.

## Decision

- When the first checkpoint that exceeds the rounding bound is `events[1]`, the proof replays the stroke's flight to its first event with golf-sim's operations twice.
  - In double precision, the replay must give the core's own event exactly.
  - In the reference's precision, the replay must give the recorded event: each recorded number equals the replayed one or its single-precision rounding.
- The first event must be the apex or a trunk contact. A replay that meets the ground, the cup, a canopy or another solid first is refused, and the stroke keeps the ordinary check.
- Every checkpoint after `events[1]` keeps the ordinary rows and response proofs.

## Alternatives considered

- **A bound that grows with the step count.** It is looser than a replay that must match to the bit, and per-field growth rates need a constant for every operation.
- **A wider fixed bound for the first event.** It would also pass a wrong flight, such as a launch speed off by 0.01%.
- **Accept these strokes as listed departures without a proof.** That leaves a port error and rounding looking the same.

## Consequences

- The replay mirrors the flight step, the trunk test and the obstacle response operation for operation. A change to any of them must change the replay too. Otherwise the double-precision check fails and the proof is refused.
- At a trunk contact the replay takes the contact height as the reference does, by interpolating between the step's two heights. The core adds the scaled travel instead. In double precision the two can differ in the last bit, and the proof then refuses an honest stroke. It never accepts a wrong one.
- A replay of a launch whose upward speed is 0.01% off differs from the reference on every one of the 127 apex strokes. So does a launch 8 single-precision steps higher on 126 of them. On the other one, the apex is high enough that 8 steps of the launch height round away.
- Rounding cannot hide a port error in the first event, because the replay must match to the bit.

## Amendment (2026-11-30): the reference's ball height

The reference now keeps the ball's position in double precision, height included, and rounds it to a vector only for an air, canopy or obstacle query and for a reported position. The replay does the same, so a step's height no longer gathers rounding. Recorded again, every key on the consumer's real course checks as before or better: physics/facade fails 129 strokes where it failed 148, and physics/strokes 78 where it failed 92. No stroke needs the height rounding proof any more, and it is removed.

## Amendment (2026-12-03): a first trunk contact that leaves its row

A trunk contact amplifies the rounding of the flight before it: a glancing contact turns a difference of a few single-precision steps in the incoming state into an outgoing velocity that leaves its row. On a consumer's real course, five strokes in `physics/strokes` failed only that way, with the contact as the first event, and in `physics/facade` five launches and two delivered shots. The replay of each flight to the contact gives the recorded contact to the bit at the reference's precision and the core's exactly in double precision.

- When a stroke's rows first fail at `events[1]` and that event is an obstacle contact, the proof replays the flight to it at both precisions as above. When both replays match, the shot is replayed on from the recorded contact, and every later checkpoint must lie within its row. The proof is tried before the rolling stop of ADR 0018. The ledger names these strokes `first contact`, and the delivered shots of `physics/facade` `recorded launch, first contact`. `stroke/facade` has no such proof, as it has no rolling stop.
- An obstacle contact after a bounce or during a roll is not covered. Its flight does not start at the launch, and the replay starts only there.
