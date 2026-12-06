# 0015. The console and the range share one stroke loop

- Status: Accepted, amended 2026-12-03 and 2026-12-04
- Date: 2026-12-02

## Context

The reference implementation has one stroke loop: the address, the swing, the commit and the watch. Its hole and its range each drive that loop as a mode. A mode gives the loop the situation of each address, plays the stroke the loop hands out, and says what follows the watch.

golf-sim built the console first, with the loop's stages inside `Console`. The range came next and kept its own copy of the stages, about 250 lines, because the console's file was being rewritten at the same time. The copy had its own stroke job, `RangeStroke`, and its own stage enum. Every later change to the loop would have had to land twice: the profile's Stock and presets, the play settings, the demo, and the swing styles.

## Decision

- `StrokeLoop` holds the stages, the address, the preview and the rangefinder read with their jobs, the deferred stroke, and the last stroke's playback and report.
- `Console` and `Range` each own one loop and implement `LoopMode`. A mode supplies the world the loop reads (`AddressWorld`: the stroke input at address, the meter, and the preview, which the amendment below replaces), plays the stroke a step hands out, says what follows the watch, and adds its own preview jobs: the caddie's plan for the hole, and the shot card's breakdown for the range. `LoopMode` runs the advance once for both modes, with its two rounds of previews.
- One `StrokeJob` serves both modes, and it is not `Clone`, so only the waiting job can be handed back. `RangeStroke` is deleted. A stroke continued from a given rest is played with `Console::finish_stroke_from`, which replaces `StrokeJob::seeded`.
- A mode shows a phase of its own over the idle loop only as a `Pause`: a ruling, the relief menu, or the hole done.

## Alternatives considered

- **Keep the range's copy.** It cost nothing at first, but each change to the loop lands twice, and the two copies can drift without a trace noticing it, because the traces record each mode only in the states its own sessions reach.
- **A generic session that owns the mode.** The loop would call into the mode to play a stroke and to begin the next address. The mode's own state (the hole, the range's history) would then be reachable only through the loop. The reference's shape, with the mode calling the loop, keeps each mode's code in one place.
- **One preview-job enum for both modes.** Each mode's enum would then hold the other mode's job, which the mode never hands out. Each mode keeps its own enum, and the loop's two jobs map into both.

## Consequences

- A change to the address, the swing, the commit or the watch is made once and reaches both modes.
- `traces/hole` and `traces/range`, public and on a consumer's real course, give byte-identical drift and check output before and after the change.
- The range's view and the console's view repeated the loop's fields, and only the console had a HUD, until the amendment below.

## Amendment (2026-12-03): the HUD and the view are the loop's

- The loop builds the HUD for both modes, and it holds the stock carry. `AddressWorld` no longer gives a preview. It gives the level the HUD tells at and a read of the world at the address's clock, and the loop reads the preview, the wind, the caddie's read and the rangefinder's ground through them. The level also decides whether the rangefinder reads through the physics, which only Easy does. The hole tells at the player's level. The range tells at Easy, because it coaches, as the reference's range does.
- A `Situation` names its world by the clock and a revision. The preview carries over only while the ball and the target stay put in the same world, as in the reference. The hole's world follows its clock alone, so every stroke starts a new one. The range's clock stays at zero, and its revision changes with every world its options build, so the next ball keeps the preview and a new option ends it. A mode that builds a new world at the same clock, such as a hole played again, wear or a range's day, must change the revision.
- `traces/range` compares the HUD at address and in the swing, under `traces/hole`'s bounds for the HUD. That includes the rangefinder's Easy read.
- `StrokeLoop::view` builds one `LoopView`: the phase, the address panel, the aim, the ball, the stance, the meter, the swing style's panel, the range's timing cue, what the host's router sends, the HUD, the playback and the shot card. `ConsoleView` and `RangeSessionView` hold it as `stroke`, beside the hole's numbers and the caddie's plan, or the range's own values. At the hole the console moves the ball to where the rules left it and shows a holed ball's last frame.

## Amendment (2026-12-04): the profile is the loop's

- The loop holds the player's `Profile`, as the reference's loop does. `Range::new` and `Console::new` take it, and `profile()` gives it back as the session changed it.
- A club comes with the player's Stock, and a slot after Stock gives a shot type's setup or one of the player's own presets. A shot type's slot holds the player's tuned setup, or the caddie's steps from the player's Stock. The profile file keeps the tuned slots under `shots`, and an older preset named for a shot type fills that slot.
- The loop saves, updates, deletes and renames presets, retunes Stock, loads the reference's four starter presets, and changes a play setting at address and while the ball flies. Each change to the profile is a `ProfileChanged` event. The console also changes a setting while a ruling or a finished hole is shown. `PlaySettings` holds Tour's two assists, but nothing applies them yet. A profile or a record writes each only while it is on, so earlier files keep their bytes.
- The profile's settings pace the playback and set the level the HUD tells at. A mode that coaches, as the range does, tells at Easy at every level. The caddie's preview compares the setup with the player's Stock.
- `AddressWorld` still gives the meter. The range judges a swing by the profile's settings. The hole judges every swing by the settings its record began with, because `Hole::resume` replays each recorded swing by them. A change of level or strike variant during a hole therefore does not change that hole's meter, where the reference's does.
- At the hole, whether the caddie is asked follows the profile's level. Until the amendment below, a new level drops the plan on its way, puts back the player's aim unless the new level is Tour, and asks again. What the hole's caddie plans still uses the level its record began with, the built-in Stock and shot setups, and the straight line to the point asked. So a hole begun at Tour and switched to a caddie level shows the caddie planning and then takes up no plan, and a hole begun with a caddie and switched to Tour still holds his plan at each arrival, though the console does not take it up.
- `traces/range` has a case that retunes a Stock, saves and selects a preset and changes the pace.

## Amendment (2026-12-04): the hole's caddie plans from the profile

- The hole's caddie plans from the profile's level, Stock and shot setups, as the reference's `plan_to` reads them from the profile when he is asked, and the Caddie level's chart holds rows for the player's stocks. The console hands the hole the profile at each ask, so a retune while a plan is on its way does not change that plan. At each new address it hands it over again, and the hole asks for its arrival plan again when the profile changed since the hole last planned. A hole played from its record alone plans at the record's level with the built-in setups.
- A hole begun at Tour and switched to a caddie level therefore takes up his plan, and one switched to Tour holds none at the next arrival, except a ball played again from its last spot, which keeps the plan made there.
- The stock read the hole keeps for `observe` is still taken for the built-in Stock as the golfer arrives. The console's HUD reads its stock carry from the loop.
- `traces/hole` has a case that retunes a Stock and two wedge slots at the first address, steps up to Caddie, and points short of the cup, which the caddie plays as a pitch from the tuned slot.
