# 0017. A recorded drop is checked from its recorded rest

- Status: Accepted
- Date: 2026-12-02

## Context

[ADR 0009](0009-each-recorded-stroke-is-checked-from-its-recorded-rest.md) starts each recorded stroke from its recorded rest, and it lets no decision be seeded. A drop is a decision, but where the dropped ball comes to rest is physics.

The reference keeps its drop spots in single precision. On a real course far from the origin, the ball it drops lands up to one single-precision step of its coordinates away from the core's. Every distance from that ball differs by as much. Against a short distance's own tolerance that is many steps, so three hole traces were compared only up to their first distance after a drop ([ADR 0016](0016-a-trace-is-compared-up-to-its-listed-difference.md)).

## Decision

- `Hole::drop_seeded(spot, rest)` drops at `spot` as `act` does, and the hole continues from `rest` when the dropped ball comes to rest. A drop that does not come to rest is not seeded. The step's `dropped` keeps the simulated rest.
- `Console::seed_drops(rests)` takes a rest for each next drop, in order. A drop the rules refuse keeps its rest for the next drop. `Console::take_seeded_drop` hands back each seeded drop's seed and simulated rest.
- The trace runner seeds each drop from the ball that the reference's next address shows, and compares the simulated rest with the seed as it compares a seeded stroke's. A drop is a command that changes the record while the reference shows the drop's spots. A drop followed by a ruling instead of an address, or by another drop with no view between, is not seeded.
- This replaces the three precision listings that [ADR 0016](0016-a-trace-is-compared-up-to-its-listed-difference.md) made for drops, and takes the alternative it set aside.

## Alternatives considered

- **Seed the drop spot.** The reference's spot is in its relief view, but the drop's own roll from it is computed again in single precision, so the rest could still differ (not measured).
- **Keep the listed traces.** Every call after a drop would go unchecked.

## Consequences

- The three traces are checked to their end, and their departures go.
- A drop's simulated rest is still compared, within the position tolerance, at the call that drops it.
