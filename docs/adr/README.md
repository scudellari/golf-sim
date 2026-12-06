# Architecture decision records

An ADR records one decision that shapes the core. It says what was decided, why, what lost, and what the decision costs. [`docs/design/core.md`](../design/core.md) describes how the core works now. An ADR explains why it works that way.

## Index

| ADR | Decision | Status | Date |
| --- | --- | --- | --- |
| [0001](0001-every-decision-goes-through-one-apply.md) | Every decision goes through one `apply`, for people, agents and replays | Accepted, amended by 0005 | 2026-11-26 |
| [0002](0002-one-pure-rust-maths-library-on-every-platform.md) | One pure-Rust maths library on every platform | Accepted, amended by 0004 | 2026-11-26 |
| [0003](0003-godot-variant-bytes-for-courses-records-and-digests.md) | Godot Variant bytes for courses, records and digests | Accepted | 2026-11-26 |
| [0004](0004-checked-against-measured-golf-not-the-earlier-implementation-s-bits.md) | Checked against measured golf, not against the earlier implementation's bits | Accepted | 2026-11-26 |
| [0005](0005-tests-and-agents-state-a-swing-or-use-a-seeded-profile.md) | Tests and agents state a swing exactly or use a seeded skill profile | Accepted | 2026-11-26 |
| [0006](0006-every-result-can-be-replayed-and-explained.md) | Every result can be replayed and explained | Accepted | 2026-11-26 |
| [0007](0007-one-bake-version-the-reference-baker-writes.md) | One bake version, the one the reference baker writes | Accepted | 2026-11-29 |
| [0008](0008-an-unported-reference-area-is-a-counted-refusal.md) | An unported part of the reference is a counted refusal | Superseded by 0013, except its test-sampler amendment | 2026-11-29 |
| [0009](0009-each-recorded-stroke-is-checked-from-its-recorded-rest.md) | Each recorded stroke is checked from its recorded rest | Accepted, amended by 0017 and on 2026-12-04 | 2026-11-30 |
| [0010](0010-a-measured-miss-is-pinned-not-reported.md) | A measured miss is pinned at golf-sim's own value, not reported only | Accepted | 2026-11-30 |
| [0011](0011-a-stroke-s-first-event-is-replayed-at-the-reference-s-precision.md) | A stroke's first event is replayed at the reference's precision | Accepted | 2026-11-30 |
| [0012](0012-a-plan-s-stroke-is-proven-at-its-rest.md) | A plan's stroke is proven at its rest | Accepted | 2026-11-30 |
| [0013](0013-the-hole-takes-up-the-caddie-s-plan-on-arrival.md) | The hole takes up the caddie's plan on arrival | Accepted | 2026-12-01 |
| [0014](0014-batch-players-are-separate-from-the-calibration-hands.md) | Batch players are separate from the calibration hands | Accepted | 2026-12-02 |
| [0015](0015-the-console-and-the-range-share-one-stroke-loop.md) | The console and the range share one stroke loop | Accepted | 2026-12-02 |
| [0016](0016-a-trace-is-compared-up-to-its-listed-difference.md) | A trace is compared up to its listed difference | Accepted, amended by 0017 and on 2026-12-04 | 2026-12-02 |
| [0017](0017-a-recorded-drop-is-checked-from-its-recorded-rest.md) | A recorded drop is checked from its recorded rest | Accepted | 2026-12-02 |
| [0018](0018-a-rolling-stop-is-replayed-at-the-reference-s-precision.md) | A rolling stop is replayed at the reference's precision | Accepted | 2026-12-03 |
| [0019](0019-a-world-serves-constant-or-round-air.md) | A world serves constant or round air | Accepted | 2026-12-04 |
| [0020](0020-a-round-patch-s-turn-is-not-compared.md) | A round patch's turn is not compared | Accepted | 2026-12-04 |
| [0021](0021-generated-days-are-compared-field-by-field.md) | Generated days are compared field by field | Accepted, amended on 2026-12-04 | 2026-12-04 |
| [0022](0022-a-precision-departure-lists-the-shot-itself.md) | A precision departure lists the shot itself | Accepted | 2026-12-05 |
| [0023](0023-every-green-keeps-a-wedge-s-backspin.md) | Every green keeps a wedge's backspin, at any firmness | Accepted | 2026-12-05 |
| [0024](0024-a-clicked-hinge-is-an-option-of-weighted-club.md) | A clicked hinge is an option of Weighted Club | Accepted | 2026-12-05 |
| [0025](0025-a-relief-extent-is-proved-at-the-reference-s-precision.md) | A relief extent is proved at the reference's precision | Accepted | 2026-12-05 |
| [0026](0026-a-pressed-meter-stroke-keeps-its-forgiveness.md) | A pressed meter stroke keeps its forgiveness | Accepted | 2026-12-06 |
| [0027](0027-a-ball-s-sitting-height-is-reported-not-simulated.md) | A ball's sitting height is reported, not simulated | Accepted, amended on 2026-12-06 | 2026-12-06 |
| [0028](0028-a-rolling-stop-replays-the-reference-s-own-roll.md) | A rolling stop replays the reference's own roll | Accepted | 2026-12-06 |
| [0029](0029-a-touchdown-at-a-step-s-end-is-proved-by-its-replays.md) | A touchdown at a step's end is proved by its replays | Accepted | 2026-12-06 |

## When to write one

Write an ADR when a decision changes a crate boundary, a public type, a file format, a determinism rule or the release process, or when it would cost more than a day to reverse. Commit it with the change it records, and add its row to the index.

## Template

```markdown
# NNNN. The decision, as a short noun phrase

- Status: Proposed, Accepted, or Superseded by NNNN
- Date: YYYY-MM-DD

## Context

The forces that led to the decision, with the measurements.

## Decision

What the core does.

## Alternatives considered

- **The alternative.** Why it lost.

## Consequences

- What the decision makes cheaper or possible, and what it costs.
```
