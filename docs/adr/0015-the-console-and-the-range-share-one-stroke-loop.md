# 0015. The console and the range share one stroke loop

- Status: Accepted
- Date: 2026-12-02

## Context

The reference implementation has one stroke loop: the address, the swing, the commit and the watch. Its hole and its range each drive that loop as a mode. A mode gives the loop the situation of each address, plays the stroke the loop hands out, and says what follows the watch.

golf-sim built the console first, with the loop's stages inside `Console`. The range came next and kept its own copy of the stages, about 250 lines, because the console's file was being rewritten at the same time. The copy had its own stroke job, `RangeStroke`, and its own stage enum. Every later change to the loop would have had to land twice: the profile's Stock and presets, the play settings, the demo, and the swing styles.

## Decision

- `StrokeLoop` holds the stages, the address, the preview and the rangefinder read with their jobs, the deferred stroke, and the last stroke's playback and report.
- `Console` and `Range` each own one loop and implement `LoopMode`. A mode supplies the world the loop reads (`AddressWorld`: the stroke input at address, the meter, and the preview), plays the stroke a step hands out, says what follows the watch, and adds its own preview jobs: the caddie's plan for the hole, and the shot card's breakdown for the range. `LoopMode` runs the advance once for both modes, with its two rounds of previews.
- One `StrokeJob` serves both modes, and it is not `Clone`, so only the waiting job can be handed back. `RangeStroke` is deleted. A stroke continued from a given rest is played with `Console::finish_stroke_from`, which replaces `StrokeJob::seeded`.
- A mode shows a phase of its own over the idle loop only as a `Pause`: a ruling, the relief menu, or the hole done.

## Alternatives considered

- **Keep the range's copy.** It cost nothing at first, but each change to the loop lands twice, and the two copies can drift without a trace noticing it, because the traces record each mode only in the states its own sessions reach.
- **A generic session that owns the mode.** The loop would call into the mode to play a stroke and to begin the next address. The mode's own state (the hole, the range's history) would then be reachable only through the loop. The reference's shape, with the mode calling the loop, keeps each mode's code in one place.
- **One preview-job enum for both modes.** Each mode's enum would then hold the other mode's job, which the mode never hands out. Each mode keeps its own enum, and the loop's two jobs map into both.

## Consequences

- A change to the address, the swing, the commit or the watch is made once and reaches both modes.
- `traces/hole` and `traces/range`, public and on a consumer's real course, give byte-identical drift and check output before and after the change.
- The range's view and the console's view still repeat the loop's fields, and only the console has a HUD. The range's HUD is the next use of the shared loop.
