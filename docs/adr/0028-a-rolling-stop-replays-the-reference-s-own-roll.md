# 0028. A rolling stop replays the reference's own roll

- Status: Accepted
- Date: 2026-12-06

## Context

[ADR 0018](0018-a-rolling-stop-is-replayed-at-the-reference-s-precision.md) replays a pure roll to rest at the reference's precision, from the recorded pure roll event, and the replay must give the recorded rest time. A real-course lab shot near the top of an uphill roll, about 1,943 m from the course's origin, rests at 16.71 s in the reference, and the replay stopped on a rise at 9.69 s. A step-by-step trace of the reference's roll beside the replay found where they part. The replay was wrong in four places.

- **The ground query.** The replay queried the ground at the ball's single-precision position. The reference queries it in double. At 1,943 m one single-precision step is 1.2e-4 m, about 1e-5 m of height on a 0.17 slope.
- **The ground sample.** The reference samples a course in single precision: its Catmull-Rom weights, the rows above the datum, the dot products and the fine-tile and property blends are single-precision values, the height is the datum plus that offset in double, and the normal is normalized in single precision. The replay used the core's double-precision sample. Rounding that sample is not enough: a normal the reference holds at y = 0.99999994 rounds to 1.0 from the double.
- **The travel.** The reference moves the ball by its single-precision velocity times the step in double. The replay rounded the product.
- **The start.** The reference holds the ball's centre in double precision, and the recorded event rounds it to single precision.

The extra height that decides a rise is a difference of two heights about 1e-10 m apart, so each of these moves a stop by a step. Given the reference's samples, its travel and its own start, the replay gives the reference's roll bit for bit on the traced shots.

In a consumer's local recordings, `physics/strokes` proves 89 shots and leaves 17 unproven with the earlier replay. A double-precision query and start alone prove 85 and leave 21, because the earlier noise had landed four rolling stops on the recorded step. With all four changes, 90 are proved and 16 left, and every rolling stop on a course ground is proved. `physics/facade` goes from 202 proved and 24 left to 203 and 23. The shots left fail before their pure roll, or do not end in one.

## Decision

- At the reference's precision, the replay samples a course ground as the reference does, in `reference_precision::course_surface`. In double precision it keeps the core's sampler, and it must still give the core's rest exactly. The two replays no longer share a sampler, so the proof no longer catches a port error in the core's course sampler. The `course/grids` layer checks that sampler against the reference instead.
- The replay queries the ground in double precision, and moves the ball by the velocity times the step, unrounded.
- A recorded case may carry `pure_roll_from`, three doubles at its top level: where the reference's last pure roll began, in its own double precision. The replay at the reference's precision starts from it. It must round to the recorded event's position, or the proof fails. A case without it starts from the event's position.

## Alternatives considered

- **Search the start's rounding cell.** It needs no new recording, but it passes a stop when any start in the cell gives the recorded rest, about 1 start in 20 on the lab shot, so a port error that moves the rest by a step could pass the same way.
- **Round the core's double-precision sample.** It differs from the reference's sample in the last bit of the normal, which is enough to move a stop.

## Consequences

- A plane, practice or test ground is still sampled by the core at both precisions. The reference builds their normals as single-precision vectors too, so a stop on one of them can still fail by a step.
- The flight replay to the first event still samples the core's ground.
- `stroke/facade` still has no stop proof. Its cases do not carry the start.

## Links

- [ADR 0018](0018-a-rolling-stop-is-replayed-at-the-reference-s-precision.md), which this changes in the query, the sample, the travel and the start.
