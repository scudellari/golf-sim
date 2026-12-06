# 0029. A touchdown at a step's end is proved by its replays

- Status: Accepted
- Date: 2026-12-06

## Context

In a consumer's local recordings, 4 recorded strokes in `physics/strokes` failed at a playback sample right after a touchdown, while every event and touchdown was within its row. The samples of the two shots were one sample interval, 1/60 s, apart. The times row is 0.01 s.

At the standard step, each whole flight step lasts one sample interval and records a playback sample at its end. A step cut short by a touchdown records none. Each of these touchdowns fell within about 2e-6 s of a flight step's end, and the reference and the core put it on opposite sides. The shot whose step completed recorded the step's end. The other shot's samples then lagged one sample interval behind through the bounces after it, until its first ground step, at most a quarter of an interval long, recorded one sample more and caught up. One landing, for example, is at 4.483332130 s in the reference, 268 whole steps and a fraction 0.99993 of the next, and at 4.483334247 s in the core, 269 whole steps and a fraction 5.5e-5.

Three of the touchdowns are landings, whose flight starts at the launch. The fourth is a later bounce. The bounce before it differs by 4.7e-7 s, and its position and velocity by 0.18 and 2.6 single-precision steps, within the rounding bound. A replay of each flight with the core's flight step, each vector result rounded to single precision as in [ADR 0011](0011-a-stroke-s-first-event-is-replayed-at-the-reference-s-precision.md), gives the recorded touchdown from the reference's own start: to the bit on the 3 landings, and within 2.1e-10 s on the bounce, whose recorded start is rounded to single precision. In double precision the same replay from the core's start gives the core's touchdown exactly. So the reference's precision alone moves each landing across the step's end, and the earlier drift moves the bounce.

With the proof below, `physics/strokes` proves 94 recorded strokes and leaves 12 unproven, against 90 and 16 before. `physics/facade` proves 211 and leaves 15, against 203 and 23: the same launches, and 3 delivered shots replayed from their recorded launch. No stroke that was proved before stops proving.

## Decision

- When a stroke's rows first fail at a playback sample and the proofs of [ADR 0011](0011-a-stroke-s-first-event-is-replayed-at-the-reference-s-precision.md) and [ADR 0018](0018-a-rolling-stop-is-replayed-at-the-reference-s-precision.md) refuse it, the proof takes the last touchdown before the failure. Its flight starts at the launch, or at the bounce of the touchdown before it. Any event on the way but the apex refuses the proof.
- A flight that starts at a bounce needs the two shots' bounces to agree within the rounding bound of [ADR 0011](0011-a-stroke-s-first-event-is-replayed-at-the-reference-s-precision.md): 1e-6 s on the time, and 4 single-precision steps of the largest component on the position and on the velocity. Each replay starts from its own shot's bounce.
- The flight is replayed to the touchdown with the core's flight step, operation for operation, twice.
  - From the reference's start at the reference's precision, the replay must give the recorded touchdown time within 1e-9 s, and its position and velocity within 4 single-precision steps of the recorded ones.
  - From the core's unadjusted start in double precision, the replay must give the core's touchdown time, position and velocity exactly.
  - The two replays must take whole flight steps that differ by exactly one.
- The shot with the extra whole step must hold a playback sample at that step's end, within 1e-9 s. The proof removes it. It also removes the other shot's catch-up sample: its first later sample that comes more than half a putting step before the other shot's, if the ball is on the ground there. Every other checkpoint must lie within its row.
- The proof's threshold is `touchdown tick`, and for a delivered shot in `physics/facade`, `recorded launch, touchdown tick`. It is tried after the rolling stop. `stroke/facade` has no such proof.
- The replay covers only a planar ground. A canopy, an obstacle, the flagstick or the cup on the flight refuses it.

## Alternatives considered

- **A wider row for a sample time.** It would have to pass a whole sample interval, so it would also pass a shot whose samples are an interval off for any reason.
- **Restart the core from the recorded checkpoint before the touchdown.** A landing has no recorded checkpoint before it but the launch, and the core flies from there to its own side of the step's end. It would cover only the bounce that follows a drift.
- **Pair every sample with the nearest one in time.** It needs no replay, but it would also pass a shot whose samples part for a reason other than a touchdown at a step's end.

## Consequences

- The replay mirrors the core's flight step, its ground fraction over a planar ground and the lift after a bounce. A change to any of them must change the replay too, or the double-precision check refuses the proof.
- A course ground is refused. The core sweeps its terrain at heights that the reference interpolates differently, and the replay does not mirror that sweep.
- A replay that gives the same number of whole steps at both precisions refuses the proof. So does one whose touchdown is a step later than the recorded one, or one that does not give the core's touchdown. Each of the first two, made at the reference's precision, leaves all 4 strokes unproven.
- A bounce that drifted more than rounding before its touchdown is refused, even when each replay gives its own shot's touchdown. Such a drift lies within the rows, but nothing shows that it is rounding.
- A putt that parts after a cup event is not covered. It has no touchdown. Its ground steps after the cup event are about 2.6e-5 s apart in the two shots, so a sample due between them falls one putting step apart. Where the core's due sample falls on its pure roll and on its rest, the two merge, and the reference keeps two samples more.
- The precision ledger lists the proved strokes as `golf corpus precision` writes it.
