# 0019. A world serves constant or round air

- Status: Accepted
- Date: 2026-12-04

## Context

A world held one `ConstantAir`, and `World::air_at_impact` and `World::air_mean` returned that type. A world at a moment of a generated round reads a different air: the weather between the hours around the clock, the wind share of the place, and the gusts of the second, with the mean weather held at the world's clock. The physics already samples air through `&dyn AirSampler`, so it does not need to know which air a world holds.

## Decision

- `world::Air` is an enum of the two airs a world can hold: `Constant(ConstantAir)` and `Round(ClockedAir)`. It implements `AirSampler`, and each variant forwards to its own.
- `World::air_at_impact` returns `&Air`, and `World::air_mean` returns `Air`. A constant world gives `Air::Constant` with the same samples as before. A round world gives its clocked round air, and its mean air without gusts, which varies by place and height as the air a stroke meets does.
- `Ground` gains `Round(RoundGround)` in the same way, and `World::at` builds a world from a `RoundDay`, a hole, a clock and the wear.

## Alternatives considered

- **A boxed `dyn AirSampler` in the world.** It hides which air a world holds from the code that reads it, and `air_mean` would have to box a new value on every call.
- **A generic world, `World<A: AirSampler>`.** Every function that takes a world would need the parameter, and a session that holds either kind of world could not hold one type.

## Consequences

- Code that named `ConstantAir` as the world's air type takes `Air`, or `&dyn AirSampler` when it only samples it.
- A third kind of air is a new variant, and every `match` on `Air` must handle it.
