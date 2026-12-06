# The golf-sim core

golf-sim is a deterministic golf simulation in Rust. This document explains how the core is shaped, the rules that keep it deterministic, how it is checked against measured data, how a person or an agent finds out what happened in a stroke, the formats it reads and writes, and the plan that builds it in small units. The decisions behind it are in [`docs/adr/`](../adr/README.md).

Status: in progress, 2026-11-26. The workspace, its stubs and the determinism lints have landed (C01), and C63 brings them to this revised design. [Units](#units) lists the work.

## What the core does

The core decides every outcome of a round of golf. That covers the ball's flight, bounce and roll, the strike, the course's ground, the day's weather and turf, the lie, the stroke, the Rules of Golf, and the flow of a hole and a round with its record. Nothing outside the core changes an outcome.

Three callers use the same core:

- **A test or an agent** plays through the library or through the `golf` command-line program, with no game engine. Its job is automated testing: regression tests with expected results, playtests, and balance sweeps. It states each swing exactly, or lets a seeded skill profile press the meter.
- **A game engine** draws the round and turns a person's input into the core's commands. The `golf-sim-godot` crate binds the core to Godot 4.7.
- **A replay** applies a saved record, and the core checks every stored result against the one it computes.

The same seed plays the same round on macOS, Linux and Windows. Every record and every repro bundle replays bit for bit, and any stroke can be explained phase by phase.

The core began as a port of a GDScript implementation that runs inside a Godot game. The goal is physics that matches measured golf, not the same bits as that implementation. Each physics unit is accepted against published measurements, and the earlier implementation serves as a coarse check within a tolerance until it is retired. [Checks](#checks) says how.

## Usage

### A regression test in Rust

```rust
use golf_sim::{Action, ClubId, Course, Day, End, Hole, HoleStart, Lie, Mode, StrokeChoice, Swing};

let course = Course::open(Path::new("testdata/courses/test-course"))?;      // checks the manifest's SHA-256
let mut hole = Hole::start(course.clone(), HoleStart::new(1, Day::Constant, 7))?;

let drive = StrokeChoice::stock(ClubId::Driver, hole.observe(Mode::Caddie).aim_point)
	.with_swing(Swing::Exact { power: 1.0, timing_fault: 0.0, strike_m: [0.0, 0.0] });
let step = hole.act(Action::Stroke(drive))?;                      // one deterministic outcome
assert_eq!(step.stroke.end, End::AtRest);
assert!((step.stroke.carry_m - 228.4).abs() < 0.05);
assert_eq!(step.stroke.lie, Lie::Fairway);
std::fs::write("hole.rec", hole.record().to_bytes())?;            // the mode and the seed are in the record
```

An exact swing states the meter's result: the power, the ring's timing fault (early or late, which sets the face and path) and the strike point on the face. The club and the aim come with the stroke choice. The outcome is a function of the course, the day, the seed and those values, so a test can expect it.

### A balance sweep

```rust
let profile = Profile::HCP15;                                    // provisional values, see Units (C20)
for seed in 1..=500 {
	let mut hole = Hole::start(course.clone(), HoleStart::new(5, Day::Constant, seed))?;
	while !hole.prompt().is_done() {
		let action = golfer.decide(&hole);                    // the scripted golfer
		hole.act(action.with_swing(Swing::Skill(profile)))?;   // the profile presses the real meter
	}
	scores.push(hole.score());
}
```

A skill profile presses a real swing meter with seeded errors in a person's units, milliseconds and millimetres. A hard lie narrows the timing window, so the same profile faults more there. The same profile and seed give the same round every time. `golf sweep` does this from the command line and reports the score distribution and where each stroke finished. `Round` has the same calls and adds `Action::PickUp` and the walk between holes.

### A test or an agent over JSON

`golf play` reads one JSON request per line on stdin and writes one reply per line on stdout:

```text
$ golf play --course testdata/courses/test-course --hole 1 --day constant --seed 7 --mode caddie
> {"id":1,"op":"observe"}
< {"id":1,"ok":{"protocol":4,"prompt":{"play":{}},"hole":{"number":1,"par":4},"ball":{"spot":[12.5,301.2,-8.1],"lie":"tee"},
   "to_cup_m":351.7,"strokes":0,"wind":{"felt_mps":3.1,"from_deg":245.0},"advice":{"club":"driver"}}}
> {"id":2,"op":"preview","stroke":{"club":"driver","aim_at":[402.0,-88.5]}}
< {"id":2,"ok":{"carry_m":228.4,"plays_like_m":236.0,"wind_aloft":"more","roll_m":19.2}}
> {"id":3,"op":"act","action":{"stroke":{"club":"driver","aim_at":[402.0,-88.5],"swing":{"exact":{"power":1.0,"timing_fault":0.0,"strike_m":[0.0,0.0]}}}}}
< {"id":3,"ok":{"stroke":{"end":"at_rest","carry_m":224.9,"total_m":246.3,"lie":"fairway"},"ruling":null,"prompt":{"play":{}}}}
> {"id":4,"op":"act","action":{"drop":{"at":[1.0,2.0,3.0]}}}
< {"id":4,"refused":{"not_now":{"prompt":"play"}}}
> {"id":5,"op":"save","path":"runs/hole.rec"}
```

A stroke's swing is `{"exact":{...}}` or `{"profile":"hcp15"}`. `--profile <name>` sets the default for strokes that name none. The operations are `observe`, `legal`, `preview`, `act`, `record` and `save`. Every double crosses the protocol exactly, because `serde_json` with its `float_roundtrip` feature writes the shortest text that reads back to the same bits. A test sent a million random doubles through it and got every one back unchanged. `golf schema` prints the protocol's JSON schema, which is a committed snapshot. Any change to it raises the `protocol` number.

Other commands:

- `golf batch --course <dir> --seeds 1-1000 --profile hcp15 --jobs 8` plays holes or rounds in parallel and writes one JSON line per play, in seed order.
- `golf sweep --course <dir> --holes 5 --days 1-20 --profiles player_scratch,player_hcp15 --seeds 1-500 --jobs 8` plays a hole or a round over days, profiles and seeds, and reports the score distribution, fairways, greens, putts, penalties, and where each stroke finished.
- `golf scenario run <file>` plays a scripted hole with exact swings and checks each expected result. `golf scenario bless <file>` writes the expectations from a run, and `golf scenario from-repro <bundle>` turns a failure into a scenario.
- `golf replay <record or bundle> [--stroke N]` applies a record and names the first entry that diverges. A round record, or a hole record of a round, also takes `--day <fixture>`, a `days/exported` fixture that holds its day, since such a record names the earlier implementation's round.
- `golf explain <record or bundle> --stroke N` tells the story of one stroke, phase by phase. A round record takes `--hole N` and `--day <fixture>` too.
- `golf validate` runs the measured-data targets and prints the residuals.
- `golf stroke`, `golf day`, `golf digests` and `golf course check` run single pieces for tools and tests. `golf play`, `golf batch` and `golf sweep` take a generated day's seed with `--day` (`--days FIRST-LAST` for a sweep).
- `golf probe`, `golf reach`, `golf bag`, `golf lie-table`, `golf fat-table`, `golf tee-table` and `golf sweep-swing` are the course and tuning tools. Each prints the lines its reference tool prints, from values in `golf_sim::tools` that `tools/probe` holds row by row to the stroke layer's bounds: the reference records each tool's values before its printer rounds them. They refuse what the reference warns about and plays through: an unknown club, lie or preset, no seeds, and a putter on the swing sweep.

### A game engine through Godot

```gdscript
var session := GolfSession.open_round(course_dir, setup, profile)   # golf-sim-godot
func _on_command(command: Dictionary) -> void:                      # a stamped key press or mouse move
	_emit(session.handle(command))
func _process(_delta: float) -> void:
	var now := Time.get_ticks_usec()
	_emit(session.advance(now))
	_draw(session.view(now))                                        # a Dictionary of the core's view values
```

`GolfCourse` answers the queries a view makes to place or pick things (`ground_at`, `height_at`, `material_at`, `ray_hit`). It also hands over the payload's drawing data untouched. A game that judges its own swing plays a stroke with `GolfSession.stroke_exact(time_usec, club, aim, power, timing_fault)`: an exact swing from the address, with the club's stock address, as `Hole::act` plays it, recorded so it replays. A game that records its player's swing tape plays it with `GolfSession.stroke_scheme(time_usec, club, aim, tape, guide)`: the core judges the tape, and the stroke plays the channels with no meter noise. `GolfSession.traces(n)` and `log_tail(n)` give a feedback bundle the last strokes' traces and the core's log. The binding names no class of any game. It converts the core's own values to Godot values and back, and every call runs on the main thread.

## The shape of the core

### One function applies every decision

A decision is the unit of play: a stroke, a drop, a choice of relief, a provisional ball, going forward, picking up. Each decision becomes a record entry, and one function applies every entry:

```text
person:  stamped key presses -> Console -> Action --\
test:    Action with an exact swing or a profile ----> resolve() -> Entry -> apply() -> Step
replay:  Entry with stored results ------------------------------^   compares, names the first divergence
```

- `Hole::act(action)` resolves an action into an entry: the address from its settings, the stance's footprint, the execution the swing produces, and the gust time. Then it calls `apply`.
- `Hole::act_seeded(choice, rest)` does the same for a stroke, but the hole continues from `rest` in place of the simulated rest. Only a reference replay uses it ([ADR 0009](../adr/0009-each-recorded-stroke-is-checked-from-its-recorded-rest.md)).
- `apply(entry)` plays the stroke or the ruling, moves the clock and the wear, settles the lie, and asks the rules what comes next. With no stored results it stores them. With stored results it compares them exactly and refuses at the first difference.
- The prompt is derived from the rules state on every call and is never stored beside it.
- `observe()`, `legal()`, `preview()` and `prompt()` take `&self` and change nothing. `Hole` holds no interior mutability and no lazy cache, so it is `Send + Sync`, and a sweep can run previews on many threads.

[ADR 0001](../adr/0001-every-decision-goes-through-one-apply.md) records this decision, and [ADR 0005](../adr/0005-tests-and-agents-state-a-swing-or-use-a-seeded-profile.md) amends it for tests and agents.

### Three ways to make a swing

A person's swing goes through a meter: a press to start, a press at the power, a press when the ring closes, and the steering of the strike point. The `swing` crate judges those stamped presses into an `Execution`. A test or an agent gets an `Execution` one of two ways:

- **Exact.** `Swing::Exact { power, timing_fault, strike_m }` states the meter's result, and the core fills in the rest from the swing spec: the ring's close, the backswing, the timing error and the impact stamp. Regression tests use it.
- **A skill profile.** `Swing::Skill(profile)` presses a real swing session with seeded errors, drawn from a `SeedStream` seeded with `Seed::derive(attempt_seed, "hands")`. The presets come in two sets ([ADR 0014](../adr/0014-batch-players-are-separate-from-the-calibration-hands.md)). `scratch` and `hcp15` are the calibration hands, on which each swing style's solid and pure targets are defined. `player_scratch` and `player_hcp15` model real players, fitted to published round statistics, and add the batch golfer's aim error. Balance sweeps play the players.

Each record entry says which way its execution was made, with an exact swing's values or the profile's, so a record reproduces itself whatever made it. An agent's swing starts 0.25 s after the address starts, and the entry stores that time, so the gust a stroke meets follows from the swing alone. No caller waits at address.

The scripted golfer behind `golf batch` and `golf sweep` decides mostly from what a player would know: the `observe` numbers, the caddie's preview and his plan. At Easy and Caddie, away from a putt, he swings on the mark of the caddie's plan whenever he holds its club and setup, because the plan already plays the stroke to rest at the target, by the physics at Easy and by the caddie's read at Caddie. He fits a putt's pace to the preview's roll at both levels, as a player judges it, though Caddie shows only the line. That is a choice inside that golfer, not a limit of the interface. The library and the program read the whole hole.

A swing style judges stamped input instead of a meter. The `swing::scheme` module holds the styles' shared contract: the stamps and tapes, the three forgiveness levels, the checkpoints and the channels, which are the delivery's errors with the faults behind them. A scheme's result depends only on its tape, so a replay at any frame rate gives the same bits. A stamp names a lane, never a key: the host turns its keys and mouse buttons into lane edges through `Bindings`, which refuse one control on two lanes. Rolled Chord, with four keys or two, and Weighted Club are ported, and `stroke::channels` builds the delivery from the channels through the same arithmetic as the meter, with no hidden noise. A stroke plays a `stroke::played::Played` swing: a meter execution, or a scheme swing's channels and checkpoints. `StrokeChoice::with_scheme` takes one to `Hole::act`, the putter's too. At the console a putt plays the meter unless the swing setup plays putts in the style (`style_putts`). A scheme stroke's record entry holds no `execution`: its `swing` keeps the channels as numbers, each checkpoint's id, position, side and pure window, the mapper version and the tape. Through `Hole::act` the tape's start is the step-in, and the address starts 0.25 s before it, as it does before an exact swing. A resumed hole plays the stored channels and never judges the tape, and a record whose scheme stroke names another mapper version is refused. The `records/scheme_holes` check judges every stored tape again and plays each stroke from its recorded rest. At the console a session takes the swing setup command, the swing key steps into a scheme at address, and lane and pointer stamps feed it, so a hole played in a style from its stamps gives the reference's entries and rests. On the range the demo keys play the style's demos, or the meter's for the meter and a putt the style does not play, at address on a clock of their own, and the practice key stands until it is pressed again. A meter swing hears a key-down of the press lane as a press, so a meter tape plays through it. The shot card names a scheme swing's costliest miss: with its words and fix on the range, and by name at Easy. A scheme shows its swing as a `scheme::panel::Panel`: its lanes, each lit while held and with the window its timed edge should land in, a hint, and Weighted Club's pendulum. The loop view carries it as `swing_panel`: the style's lanes at rest at address, the scheme's through the swing, a practice swing's while the next one stands stepped in, and on the range the finished swing's timing through the watch, the meter's ring too. On the range a scheme's `scheme::cue::Cue` says when its timed inputs are due, the listen key plays the style's rhythm at address, and a judged swing gives a `Timed` event with its gaps against their targets. Weighted Club's pendulum reads the pointer in the engine's single-precision vectors, as the reference does, and its reference table is the reference's own, which the same search in Rust reproduces. Its clicked hinge is an option ([ADR 0024](../adr/0024-a-clicked-hinge-is-an-option-of-weighted-club.md)).

### The person's console

A person drives a game with key presses, not decisions. The `Console` turns stamped input into actions. It owns, partly through its stroke loop, the state that belongs to a screen: the address being built, the swing meter in progress, the relief option under the cursor, the drop spot being picked, the club the caddie handed over, the briefing, and the end of a flight's playback. It schedules the caddie's preview 150 ms after a change settles. Its `view(now)` builds the values a screen draws and changes nothing. A pressed stroke's entry keeps its stamped presses, so a replay can judge the meter again. The meter is judged at the swing setup's forgiveness, and an entry judged at another than the level's names it (ADR 0026). A hole the console begins keeps the player's swing setup in its record's `swing_setup`, without calibrations, as the reference's record does. A hole rebuilt from a record keeps the record's own, and replay never reads it.

The console holds no rule. It only produces actions, so a person and a test reach the same `apply`.

The address, the swing and the watch are one `StrokeLoop`, which the console, for the hole, and the range each drive as a mode, as the reference's hole and range share one loop. A mode gives the loop the situation of each address and the world it reads, plays each stroke the loop hands it, and says what follows the watch: the next address, or a phase of the mode's own ([ADR 0015](../adr/0015-the-console-and-the-range-share-one-stroke-loop.md)).

`traces/hole` checks the console against the reference's session traces. The corpus plays each trace's calls on a `Console` in order and compares the events of every call with an impact's shot report, and the previews handed back. In every view it compares the ball, the hole's numbers and card, the playback, the last report and the meter, which shows from the swing key until the watch of its stroke ends, and at a ruling the option under the cursor, the relief menu and the drop being placed. At address and in the swing it also compares the setup, the aim, the stance, the HUD's numbers and the caddie's plan on its way. A stroke the console plays before another address is compared at its rest as a whole stroke, and the trace then goes on from the rest the reference's next address or ruling shows, as `records/holes` does ([ADR 0009](../adr/0009-each-recorded-stroke-is-checked-from-its-recorded-rest.md)). The traced golfer skips each flight at impact, so a watch that runs to its hold is not compared yet. The putting gauge and Tour's plays-like assists are not ported. The console holds the player's profile: it takes the slots, the preset edits and the play settings at address, and the hole's caddie plans from the profile's level, Stock and shot setups ([ADR 0015](../adr/0015-the-console-and-the-range-share-one-stroke-loop.md)). It takes no demo. One trace tunes the profile and steps up to Caddie before the caddie plans. The hole takes up the caddie's plan to the flag as the golfer arrives ([ADR 0013](../adr/0013-the-hole-takes-up-the-caddie-s-plan-on-arrival.md)), and gives it up when the player changes the club, the setup or the aim before the console takes it up, as the reference never takes it up then. On arrival the hole asks along the first aim, where the reference asks along the aim carried over when the ball has not moved, as after a whiff.

The console's round, `RoundConsole`, plays a round on one hole console at a time and adds the stages between them, as `Round` does for an agent: the hole in play, picked up, the walk card, and the final card. Both keep the round's card, stage and walk in one `RoundState` beside the hole in play. A hole of a round opens on the day's briefing, and nothing moves until the continue key closes it, so the first address and the caddie's first plan start at that key's stamp. The pick-up key asks first and picks up at the second press, at address or at a ruling, and a cap that picks up by itself ends the hole as its ball comes to rest. The walk waits for the continue key or the swing key, and the round's view holds the card's columns with their sums, the offer, the walk and the end. `traces/round` checks it against the reference's round traces as `traces/hole` checks a hole, on a day of `days/exported` beside it, and compares the round's card and stage in every view. A `[[trace_departure]]` also lists a case of `records/rounds`, compared up to a listed hole.

`traces/range` checks the range the same way. `Range` plays the stroke loop in a practice world built from its setup: the layout's surfaces, the chosen lie as a patch under the ball, the stance as a tilted pad, and the weather as constant air. Its playback is the console's `Watch`, with the standard hold. The corpus compares the events of every call with each impact's report, the previews handed back, the views at address and in the swing, and in every view the ball, the playback, the shot card, the meter and the range's own values: the layout, the options, the stance pad, and the shot history with its dispersion. The HUD is the stroke loop's, compared at address and in the swing. The range tells it at Easy at every level, as the reference's range coaches. Each ball is played from the station, so a stroke is compared only through its history mark, at its landing and its rest as a whole stroke. The corpus starts the range from the choices the trace recorded at the session's start. Like the console it holds the player's profile: its clubs start from the player's Stock, and it takes the slots, the preset edits and the play settings. It plays the meter only, and it takes no demo and no generated day. The recorded session selects every option, skips a playback, clears the history and reads the rangefinder at Easy, which the HUD shows.

### The world one stroke reads

A `World` is a value that holds the ground, the air, the cup, the clock, the legal areas and the round's moment. A stroke reads one world. The world changes only when `apply` commits a stroke, through a new clock or new wear.

- `Ground` and `Air` are closed enums with a native form for every case: the course's ground, a generated day's ground, the practice ground, a plane, and the stroke's own wrappers. The physics never calls out of the core.
- A generated day is a `RoundPlan` that holds every hourly state. No layer is computed during play.

### Crates

The crates follow the dependency order of the domain, so the compiler enforces which layer may use which.

| Crate | Owns | Depends on |
| --- | --- | --- |
| `golf-sim-base` | `fm` (every transcendental), engine-order vectors, plane geometry, seeds, the Variant codec, the bundle container, digests, the stroke trace, the log's span names, the workspace data resolver | nothing |
| `golf-sim-physics` | Flight, bounce, roll, the cup, obstacles, the strike, tunables, the sampler traits, the plane ground, constant air, the zone map | base |
| `golf-sim-course` | The course bundle reader, grids, materials, regions, obstacles, the legal map, `ray_hit` | base, physics |
| `golf-sim-conditions` | The world, the samplers, wear, lies, the round plan, the generator, course analysis | base, physics, course |
| `golf-sim-swing` | The meter judgment, exact swings, skill profiles and the swing styles | base |
| `golf-sim-stroke` | The bag, the address, the delivery, a stroke, a preview, a drop, the caddie's read and the yardage chart | base, physics, course, conditions, swing |
| `golf-sim-rules` | The hole's rules state, rulings, relief | base, physics, course, stroke |
| `golf-sim` | `Hole`, `Round`, `Action`, records, observation, the console, the range | every crate above |
| `golf-sim-validate` | The measured-data targets, the licence ledger and the residual report | base |
| `golf-sim-cli` | The `golf` program, repro bundles, `explain`, sweeps and scenarios | golf-sim, golf-sim-validate, golf-sim-testkit (for `golf corpus`) |
| `golf-sim-godot` | The Godot binding, a `cdylib` | golf-sim |
| `golf-sim-testkit` | The determinism suite, the tolerance comparisons, the fixture loaders and the earlier implementation's record decoders, for tests only | golf-sim |

`golf-sim`, `golf-sim-cli` and `golf-sim-godot` are the entry points. The other crates are internal and are not published on their own. A consumer depends on `golf-sim`, and a check in the consuming game fails if it names an internal crate.

## Finding out what happened

A person who plays the game, a programmer and an agent each need to find out why a stroke did what it did. The core makes that a matter of running a command, not of guessing. [ADR 0006](../adr/0006-every-result-can-be-replayed-and-explained.md) records the decision.

### Every record reproduces itself

A record carries everything that reproduces it: the seeds, the golf-sim release and commit, every model version, the course revision, the conditions request for a generated day, and each decision with the swing that made it (the stamped presses, an exact swing, or a profile with its values). `golf replay <record>` plays it again on the same build and requires the same bits, and `--stroke N` stops at stroke N. Because the determinism rules hold on every platform, a record from one machine replays on the others.

### Repro bundles

A repro bundle is a folder that one command replays:

| File | Holds |
| --- | --- |
| `bundle.json` | `format`, the `engine` that wrote it, the time, a note, the course (`id` and `revision`), the focus (the hole and the stroke), and the list of files present. A reader keeps keys it does not know. |
| `record.bin` | The stroke repro, hole record or round record, as its codec writes it. |
| `traces.json` | Optional. The stroke traces of the last strokes, as below. |
| `log.jsonl` | Optional. The log's tail, one JSON event per line. |

A failing scenario and a failing `golf batch` play each save a bundle under `repros/`. `golf replay` and `golf explain` find the course by `--course <dir>` or in the folders of `GOLF_COURSES`, and refuse a course whose revision differs from the bundle's. A game's playtest feedback is the same format with more files, such as a screenshot and the camera and settings, which the core ignores. `golf replay <bundle>` replays to the focus. `golf explain <bundle> --stroke N` explains a stroke. A round bundle holds a round record and focuses on a stroke of one of its holes; it replays and explains on its day, given with `--day`. `golf scenario from-repro <bundle>` writes a scenario that expects the bundle's results, so a fixed bug becomes a regression test with one command.

### Stroke traces

`golf explain` plays a stroke with a `Trace` and prints a plain-language account of each phase, then the trace as JSON. An account looks like this (the values and tunable names are illustrative):

```text
$ golf explain repros/lip-out --stroke 3
delivery   7-iron, 83.6 mph club speed, -4.0 deg attack, 24.0 deg delivered loft (Stock), strike 6 mm low
impact     107.3 mph ball speed, 16.8 deg launch, 7,077 rpm (impact model 0.8.0)
flight     apex 29.8 m at 3.1 s; landed 147.3 yd out at 41 m/s, 48 deg (drag and lift: tunables AERO_*)
bounce 1   on firm fairway (firmness 0.72): restitution 0.41 normal, spin 6,200 rpm in, 3,900 rpm out; bounced 3.1 m
roll       checked because 6,200 rpm exceeded the release threshold (tunable SPIN_CHECK_RPM); rolled 2.4 m; stopped: speed below 0.05 m/s
lie        fairway, sitting up 4 mm (one seeded draw, seed lie/3)
```

The physics functions take `&mut impl Probe`, and `Probe` has `const ENABLED: bool`. A `Trace` records every phase: the delivery, the impact and the launch; the flight, sampled; each bounce with its incidence, surface, firmness, restitution and spin in and out; the skid, the roll and the reason it stopped; the cup; the lie; and each ruling with its reason. Each value names the tunable, the turf or course value, or the seed draw it came from. Work done only for the trace runs inside `if P::ENABLED` or in a closure. `NoProbe` is a zero-sized type with `ENABLED = false` and empty methods, so a stroke without a trace compiles to the same code. A benchmark holds the cost of `NoProbe` to at most 1%, and a test requires the same bits with the trace on and off. Unit C56 writes the JSON schema to `docs/design/trace.md`.

### Logging

The core logs with the `tracing` crate. Spans cover the round, the hole, the stroke and each physics phase, and carry the seed, the hole, the stroke and the club. `golf --log <file> --log-level <level>` writes one JSON event per line. With no subscriber, a disabled event costs one check. A log event only reads values. The determinism suite runs once with logging at the `trace` level and once with logging off, and requires the same digests. The Godot binding forwards the core's events into Godot's log by level and keeps a tail for a feedback bundle.

### Breakpoints

Debug builds keep their symbols, and the `debugging` profile adds full debug information to an optimized build. `docs/how-to/debug.md` (unit C60) shows how to set breakpoints in VS Code with CodeLLDB and in lldb, how to debug `golf replay` (`just debug-replay <bundle>` builds the profile and starts the replay under lldb), and how to attach to a running Godot that loaded the binding's debug library. The core keeps its hot paths free of macros that hide control flow from a debugger.

## The determinism rules

These rules make a test run on one machine stand for every platform. Each rule has a check that fails the build when it is broken.

| Rule | Check |
| --- | --- |
| One pure-Rust maths library computes every transcendental: the `libm` crate with its `force-soft-floats` feature, called only through `golf_sim_base::fm`. The core never calls the platform's maths library. | Clippy's `disallowed-methods` bans every `f32` and `f64` transcendental method (`sin`, `cos`, `tan`, `atan2`, `exp`, `ln`, `log10`, `powf`, `powi`, `sqrt`, `hypot`, `sin_cos` and the rest) in every crate. `fm` calls the `libm` crate's functions, not std's. |
| No fused multiply-add, written or produced by a compiler flag. | `mul_add` is a disallowed method. The workspace sets no `target-cpu` or `target-feature`. A test computes `a * b + c` for inputs where a fused result differs and requires the unfused one. |
| No hash-map order reaches an outcome. Iterate ordered maps, or sort before iterating. | `disallowed-types` bans `std::collections::HashMap` and `HashSet` in every crate. |
| Parallel work reduces in a fixed order. The core starts no thread. | `disallowed-methods` bans `std::thread::spawn` and `std::thread::scope` outside `golf-sim-cli` and `golf-sim-godot`. A test fails when a core crate's dependency tree holds a thread pool. `golf batch` and `golf sweep` run independent plays in parallel and write them in seed order. The binding may move a job to its own thread, but the job is a whole stroke or preview, so no result depends on which thread ran it. |
| The core computes in 64-bit floats. Single precision appears only where a format stores it, and the codec widens it on read. | A test scans the core crates for `f32` outside the codecs. |
| Loading a course does not depend on path separators or line endings. | `Course::open` joins paths with `Path::join`, resolves manifest names by their `/` components, parses JSON, and hashes bytes, never text. `.gitattributes` keeps text at LF and marks fixtures binary. A test opens a bundle through a path with `.` and `..` parts and a manifest rewritten with CRLF, and requires the same revision and the same course. |
| Watching never changes a result: not a trace, not a log event. | A stroke gives the same bits with a `Trace` and with `NoProbe`. The determinism suite gives the same digests with logging at `trace` and with logging off. |

[ADR 0002](../adr/0002-one-pure-rust-maths-library-on-every-platform.md) records the maths decision. The pure maths library and Apple's library disagree by one unit in the last place on 1% to 18% of inputs, depending on the function. So a result computed with the platform's library would differ between machines, and these rules exist to stop that.

### When the platforms are checked

- **Every change, on the developer's Mac.** `cargo test --workspace` runs the unit tests and the determinism suite. The rules above remove the known causes of a platform difference, so a pass on one machine is strong evidence for the others.
- **Every push and pull request, on Linux.** `.github/workflows/ci.yml` runs `cargo test --workspace` and clippy with the determinism lints on `ubuntu-latest`, with a cache. It catches a broken build or a broken rule within minutes.
- **Each release, and on demand.** The [release workflow](#build-and-release) runs the same tests and the determinism suite on macOS, Linux and Windows, and compares the three platforms' digests. Run it by hand (`workflow_dispatch`) before a tag. The build plan runs it at the end of every phase, so a platform difference is found in the phase that caused it.

### The determinism suite

The suite plays a fixed set of strokes and seeded rounds on the synthetic test course and computes the SHA-256 of each result's Variant bytes. Each layer keeps its items in `crates/golf-sim-testkit/src/items/<layer>.rs` and their expected digests in `testdata/determinism/<layer>.json`. A change that moves a digest fails the suite until the change raises the version it affects and the layer is stored again with `cargo run -p golf-sim-testkit -- bless <layer>`.

## Checks

The core is checked three ways, and each answers a different question. [ADR 0004](../adr/0004-checked-against-measured-golf-not-the-earlier-implementation-s-bits.md) records why.

| Check | Question it answers | Where |
| --- | --- | --- |
| Validation against measured data | Does the ball do what a real ball does? | `golf validate`, `golf-sim-validate` |
| The earlier implementation within a tolerance | Did the port slip? | `golf corpus check`, `testdata/<layer>/` |
| The determinism suite and the records | Does the same input give the same bits everywhere, every time? | `cargo test`, `golf replay` |

### Validation against measured data

The acceptance standard for the physics is published measurement. Each physics unit is done when its targets pass.

| Layer | Public targets |
| --- | --- |
| Flight | Lyu and Li aerodynamic coefficients |
| Impact | The R&A robot face map, Wood et al. on lob-wedge start direction, and bunker and putter measurements |
| Turf bounce | Biber et al. (2023), 693 natural-turf trials, Haake (1989) high-backspin impacts, and USGA and R&A landing measurements |
| Run-out and greens | Stimpmeter exit speed and Brede's slope formula |
| Cup | Hogan and Antali, Penner's capture on a slope, and Bilder's flagstick trials |
| The stroke | Stock carry against USGA and R&A launch-condition data |

A target holds the inputs (a launch, a club delivery, an impact on turf, a run-out, a stimp reading), the measured values, the source's own tolerance where it states one, and the earlier implementation's residual. A target passes when the core is within the source's tolerance, or no further from the measurement than the earlier implementation was, plus the layer's tolerance. So the port can never make a residual worse, and a model that closes a known gap shows it. A known miss, a quantity golf-sim produces outside the source's spread, carries golf-sim's own prediction instead, labelled `via: golf-sim` ([ADR 0010](../adr/0010-a-measured-miss-is-pinned-not-reported.md)).

The suite lists and skips missing `fetch` datasets. `golf validate` prints the prediction, measurement and residual for each available target. Use `--json` to save a report for comparison. Committed targets live in `testdata/validation/targets/`. Each file names its source. See [Contributing](../../CONTRIBUTING.md#validation-data-and-fixtures) for validation and fixture setup.

**The licence ledger.** `testdata/validation/targets/LICENCES.toml` lists every dataset with its terms and how the core uses it. A test fails when a data file has no entry.

- Openly licensed data goes in whole with its attribution. Biber's supplement is CC BY 4.0.
- The ledger marks committed figures from sources such as the USGA and R&A reports as `cite`.
- A `fetch` entry names an optional download that calibration can stage locally.

**Calibration.** `calibration/fit.py` and its helpers fit the marked blocks of the tunables (`BEGIN FIT` to `END FIT` in `tunables.rs`) to the targets. `golf fit impact`, `golf fit runout` and `golf fit parity` give the script the model's outputs. A target file can declare a `fits` array with `impact`, `aero`, `carry-gain`, `parity` or `runout`. Those roles select inputs by target kind. A file with launch carry gains supplies one launch without a gain as its baseline. See the [calibration guide](../../calibration/README.md) for the public run.

### The earlier implementation, within a tolerance

Until the GDScript implementation is retired, it is a coarse oracle. Tools in the consuming game record its inputs and outputs layer by layer as fixture files: the magic `GSCORP01`, a u32 length, and Variant bytes of `{format, layer, oracle: {versions, commit}, cases: [{id, call, input, output}]}`. Fixtures on the synthetic test course and on flat ground live in `testdata/<layer>/<set>/`, and the first unit that compares against a set commits it.

`golf corpus check <fixture> --layer <layer>` runs each case through the core and compares it within that layer's tolerance in `testdata/tolerances.toml`. It reports the path and the size of the first difference beyond it, such as `cases[12].output.events[3].time_s: 0.0021 s`. `golf corpus drift <fixture>` reports the largest absolute and relative difference of each numeric field, and every case whose discrete result differs: an end reason, a surface, a prompt, a holed ball.

The earlier implementation computes vectors in single precision and takes its transcendentals from the platform's maths library, so the core cannot match its bits and does not try. The tolerances are wide enough for that difference and narrow enough to catch a porting slip, such as reading a value before it is resampled:

| Layer | Numbers | Discrete results that may differ |
| --- | --- | --- |
| Maths built-ins | 4 ULP for a scalar, 1e-6 relative for a vector operation | none |
| Seeds | Derivations and streams exact, Gaussians 1e-12 relative | none |
| Variant bytes, records, course decoding | Exact | none |
| Physics values, flight step, contact, impact | 1e-5 relative, or 1e-6 in SI units near zero | none |
| Whole strokes and the tools built on them | Rest and samples within 0.05 m, carry within 0.1 m, speeds within 1e-4 relative | 0.5% of cases, each listed |
| Rules, relief, the console | Positions within 1 mm, times within 1 microsecond | none, except after a listed stroke difference |
| The hole and the round | Compared as rulings, prompts and stroke counts | 0.5% of holes, each listed |
| The generator and the analysis | 1e-4 relative | 1% of seeds, each listed |

**Single-precision reference data.** A value the earlier implementation passed through a vector or a packed float array was rounded to single precision, so its error grows with the size of the numbers it came from. A tolerance against such data is written in single-precision steps of the operands' magnitude: a number may differ by k × 2^-23 × s, where s is max(1, the largest magnitude among the operands and the result), never by one fixed absolute bound. The maths tests use 8 steps for a vector operation and the geometry tests 4 steps of the largest coordinate. `testdata/tolerances.toml` states the rule as `f32_steps = k` on a layer or field row, with `scale_from` naming the input paths whose magnitude enters s, and a number passes when it is within any of its row's bounds.

**Rows for a fixture and for a computation.** A row may name a fixture's full key, such as `["physics/strokes"]`, and then replaces the layer row for that fixture. A field key may use `[*]` for any index, as in `events[*].time_s`. Whole strokes use such rows: rest, samples, event and touchdown positions within 0.05 m, event times within 1 ms, playback times within 10 ms (a rolling ball's stop time is ill-conditioned near the stop speed), velocities within 1 mm/s or 1e-4 relative, and spins within 0.05 rad/s or 1e-4 relative. Some values are ill-conditioned in a way that no table row can express. A unit compares such a value within the bound its computation implies, and its test lists the cases by id with the reason:

- an `acos` of a dot product near 1: the angle that the dot product's rounding implies;
- a difference of two results: the rounding of both operands;
- a normal from a point at course scale: the point's magnitude;
- a march with a fixed refinement: its resolution;
- a grazing intersection: the along-ray distance within the bound divided by the sine of the grazing angle;
- the turn of a covering ellipse: compared modulo a half turn, and not at all when its two radii differ by at most 8 single-precision steps of its centre's coordinates ([ADR 0020](../adr/0020-a-round-patch-s-turn-is-not-compared.md)).

These are starting values. A unit may tighten its layer's row when its drift report shows room. Widening a row needs a drift report that shows the difference comes from precision, posted with the change.

A case the core cannot run is refused with its reason, and a fixture fails when its refusals pass 1% of its cases. Two kinds do not count against that limit: a case on a modified copy of a course, and a case recorded on a sampler that a reference test defines for itself. The report lists each one and counts them by reason. [ADR 0008](../adr/0008-an-unported-reference-area-is-a-counted-refusal.md) records why. The hole fixtures compare every play at all three information levels, Easy, Caddie and Tour: the hole takes up the caddie's plan as the golfer arrives at the ball ([ADR 0013](../adr/0013-the-hole-takes-up-the-caddie-s-plan-on-arrival.md)).

A discrete difference comes from a threshold: a putt that dies on the lip in one implementation drops in the other. The comparison of a hole stops at the first stroke whose discrete result differs, and the test lists it. Traces of the console compare every stamp, discrete fields exactly, until such a stroke.

The hole runners check each recorded stroke on its own. Each stroke starts where the reference's did: the runner plays it with `Hole::act_seeded`, compares the simulated result, and continues the hole from the recorded rest, so that a millimetre difference does not build up from stroke to stroke. A record from the public fixture is also replayed as one chain from the core's own rests and must resume exactly. [ADR 0009](../adr/0009-each-recorded-stroke-is-checked-from-its-recorded-rest.md) records why.

### Improving the physics

The core may correct a known residual, such as the short iron carries or the lift at high spin. Model changes follow these steps.

1. Raise the physics version.
2. Show the scorecard before and after with `golf score --against <before.json>`, where the before file comes from the parent commit. No target may fail, the rows the change is for must improve, and no row may get worse beyond its tolerance.
3. List each fixture case that now leaves its tolerance in `testdata/departures.toml`, with the change that moved it. The corpus check skips listed cases.
4. Store the determinism suite's affected layers again.

A `[[field_departure]]` rule relaxes only the fields it names. Set `reference_version` to the version of the reference implementation that first includes the change. The rule applies to recordings older than that version. Omit `reference_version` for changes exclusive to golf-sim. The two projects number their physics independently, so the version values have their own rules.

`golf corpus check --local` checks every case of the fixture as local data, so a consumer's cached real-course recording is checked as the local data root's cases are: hole records stroke by stroke. `golf corpus drift` already replays each hole record from its recorded rests ([ADR 0009](../adr/0009-each-recorded-stroke-is-checked-from-its-recorded-rest.md)).

`golf corpus precision <fixture>...` prints precision departures verified by replay. Supply all recordings for a fixture key in one run, and repeat `--course-dir` for their course folders. With `--write <departures.toml>`, the command replaces the precision rules for the supplied keys. It lists each shot by a SHA-256 of the shot itself: its case id without a trailing all-digit segment (the shot's index in its test), its call, and its input as Godot's binary encoding writes it. Every copy of a listed shot, in one recording or several, must prove the departure. A shot added to or removed from a test therefore leaves the listings of the other shots in that test alone. `golf corpus check` runs the proof again for each listed shot.

A proof restarts a stroke from the reference's recorded state before the first response that leaves its row, and the restart must then match. The reference keeps the ball's position in double precision, so the restart gets no allowance for the course's height.

Every checkpoint up to the first that differs must lie within single-precision rounding: 4 steps of the largest vector component, or 1e-6 s for a time. The rounding of a long flight builds up past that bound by its first event. So when `events[1]` exceeds the bound, the proof replays the flight to that event with the core's own operations. In double precision the replay must give the core's event exactly. With single-precision vectors and double-precision scalars, as the reference computes, it must give the recorded event: its vectors to the bit, and its time to the bit or to the single-precision rounding of the replayed time. The event must be the apex or a trunk contact. When the rows first fail at a trunk contact reproduced that way, the shot is replayed on from the recorded contact and must stay within its rows. [ADR 0011](../adr/0011-a-stroke-s-first-event-is-replayed-at-the-reference-s-precision.md) records why.

A rolling ball's stop is ill-conditioned: the rounding of its single-precision velocity over a long roll can move the rest by a ground step. When both shots end in a pure roll and its rest, the proof replays the pure roll to rest with the core's ground step. From the reference's pure roll at the reference's precision it must give the recorded rest time, and from the core's own pure roll in double precision the core's rest exactly. Both replays query the ground in double precision. The reference's replay samples a course as the reference does, in single precision, moves the ball by its unrounded travel, and starts from `pure_roll_from`, the reference's own double-precision start, when the case records it, and from the recorded event otherwise. Before the earlier rest, both shots must agree within their rows. [ADR 0018](../adr/0018-a-rolling-stop-is-replayed-at-the-reference-s-precision.md) and [ADR 0028](../adr/0028-a-rolling-stop-replays-the-reference-s-own-roll.md) record why.

A touchdown within a few microseconds of a flight step's end can fall on opposite sides of it in the two shots. At the standard step each whole flight step records a playback sample, so the shot whose step completes records its end, and the other shot's samples lag one sample interval behind until its first ground step records one more. When the rows first fail at a playback sample and the other proofs refuse, the proof replays the flight that ends at the last touchdown before it, from the launch or the bounce before it, over a planar ground. Two bounces must agree within single-precision rounding. From the reference's start at the reference's precision the replay must give the recorded touchdown time within 1e-9 s and its position and velocity within 4 single-precision steps, and from the core's start in double precision the core's touchdown exactly. The two replays must take whole flight steps that differ by one. Without the sample at the extra step's end and the other shot's catch-up sample, every checkpoint must lie within its row. [ADR 0029](../adr/0029-a-touchdown-at-a-step-s-end-is-proved-by-its-replays.md) records why.

A relief extent far from a course's origin carries the reference's single-precision rounding of each outline point moved by its offset. When a `complete_relief.extent_limit` case differs from the core, the check replays it on single-precision vectors, and the case passes when the replay gives the recorded output to the bit. [ADR 0025](../adr/0025-a-relief-extent-is-proved-at-the-reference-s-precision.md) records why.

A `[[trace_departure]]` rule lists one session trace by the SHA-256 of its case ID and the first call that leaves its tolerance, as the check's failure path numbers the compared calls, with the change or the single-precision value that moves it. The check compares the trace up to that call, and the call must differ, so a rule that no longer describes its trace fails. [ADR 0016](../adr/0016-a-trace-is-compared-up-to-its-listed-difference.md) records why.

A plan's stroke records only where it landed and came to rest, not its flight, so no event can be matched to the bit. The `stroke/plan` runner proves a stroke that rests outside the stroke layer's 0.05 m in another way. The stroke played again from the plan's lie along its aim must rest where the planner's did, to the bit. Its flight is replayed to the first event in double precision, which must give the core's own event to the bit, and in the reference's precision, and the core flies each on from there. The stroke's rest, moved by the difference of the two, must lie within 0.05 m of the reference's. Only strokes before the plans' first different choice are proven, and no choice is relaxed. A stroke whose flight meets the ground, a canopy or a solid other than a trunk before the apex gets no proof. [ADR 0012](../adr/0012-a-plan-s-stroke-is-proven-at-its-rest.md) records why.

The hole records runner reports the first differing field in replay. A records difference caused by a golf-sim change the reference implementation lacks fails until the recorder records playback that can support a comparison.

New data and new models arrive the same way. A new source is a target file and a ledger entry. A new model of a phase, such as a different lift curve or a turf model with speed-dependent resistance, sits behind the same physics facade, and the residual report decides whether it replaces the current one.

**The scorecard.** Every target names its sub-model (flight, impact, turf bounce, run-out and greens, the cup, the stroke) and its role: `fit` targets calibrate the model and `held-out` targets only score it. A scorecard row is a source, a sub-model and a role, with the licence verdict from the ledger, the tolerance and the residuals. A quantity whose source states no uncertainty, and that has no earlier prediction, is reported and never failed. So is a quantity that its target lists in `reported_only` because the model cannot produce it, though it keeps the source's spread for the score. A quantity the model produces outside the source's spread is a known miss: its earlier prediction pins it at golf-sim's own current value, so further drift fails and a law change that closes the gap passes, and the ledger entry names the model gap. A quantity the model does not predict fails when it has a source tolerance or an earlier prediction, unless its target lists it in `reported_only`. A sub-model's score is the mean of its rows' residuals as a share of their tolerances, given separately for fit and held-out rows. `golf score` prints it, and the calibration fits only `fit` rows.

The first model changes of this kind are planned as units: the flagstick's rim response, cup capture on slopes, green bounce across the iron range, and lift capped near a spin ratio of 0.3. Each lands after the layer it changes has been ported and after the scorecard, and they land one after another because they share the tunables and the departures. Applicable fixture departures carry forward into later comparisons.

## Formats

### The course bundle

A course is a folder that holds `manifest.json` and `course.payload`. The bundle is produced by a course baker outside this repository. The core only reads it.

- `manifest.json` names the format (`format_version` 1), the bake version, the course id, the revision, and each file with its SHA-256.
- `course.payload` is a Godot compressed file: the magic `GCPF`, a u32 mode (2 is zstd), a u32 block size, a u32 total size, one u32 compressed size per block, then the blocks. Each block is a zstd frame of at most one block size.
- The decompressed bytes are one Godot Variant, a dictionary. The course's revision is the SHA-256 of those bytes.

`Course::open` refuses a format version it does not know, a revision that differs from the manifest, and a missing or mistyped key, which it names by its path. A spike read two real bundles of 5.9 MB and 76.4 MB this way. Both revisions matched, and re-encoding the decoded Variant gave back every byte.

### Variant bytes

The core reads and writes Godot 4.7's binary Variant encoding exactly. A value starts with a u32 header whose low byte is the type. A float is 4 bytes when it survives a round trip through `f32`, otherwise 8 bytes with header bit 16 set. An int is 4 bytes when it fits in `i32`, otherwise 8 bytes with bit 16 set. A string is a u32 length, its UTF-8 bytes, and padding to 4 bytes. A dictionary keeps insertion order, and the core's `Dict` is an ordered list of pairs. The types in use are nil, bool, int, float, String, Vector2, Vector2i, Vector3, Transform3D, Array, Dictionary, PackedByteArray, PackedFloat32Array, PackedFloat64Array, PackedStringArray, PackedVector2Array and PackedVector3Array. [ADR 0003](../adr/0003-godot-variant-bytes-for-courses-records-and-digests.md) records why the core uses this format.

### Records

A hole record is the magic `LLHOLE01`, a u32 length, and a Variant dictionary: `{format, versions, course_revision, setup, settings, driver, entries}`. A round record is `LLROUND1`, a u32 length, and `{format, versions, course_id, course_name, course_revision, request, generator, tees, order, pick_up_rule, driver, holes}`, where each hole holds its own record's bytes. The core writes hole format 5 and round format 3, with every position in 64-bit floats. The formats may change freely until the first release that a game ships. No earlier save is kept or converted.

- `versions` names the golf-sim release, the commit (from `GOLF_SIM_COMMIT` at build time, `dev` when unset) and every model version.
- `driver` says what played the record: `{kind: "console"}`, or `{kind: "agent", tool: "golf sweep"}`.
- Each stroke entry's `swing` says how its execution was made: `{mode: "pressed", presses: [...]}` (with `forgiveness`, the level's name, when the meter was judged at another than the level's), `{mode: "exact", power, timing_fault, strike_m}`, or `{mode: "skill", profile: {name, values}}`. An agent's entry also stores `address_usec`, the time from the address to the swing.
- With the seed in `setup`, the conditions `request` and the course revision, a record names everything that reproduces it.

A reader keeps keys it does not know in `driver` and `swing`, so a later field, such as who played, needs no new format. The testkit alone decodes the earlier implementation's hole formats 4 and 5 and its round format 2, for the comparisons. Its hole format 5 adds the player's swing setup as text, which the testkit does not read, and keeps format 4's replay inputs and results.

### Digests and fingerprints

A digest is the SHA-256 of a value's Variant bytes, where an object becomes a dictionary of its fields in declaration order. A round plan's fingerprint is the digest of its layers. Its digest adds the request, the generator version, the course revision, and the analysis and physics versions. A request that carries a fingerprint generates that round or an error.

### The generator's engine

The generator runs a pass table into a round's layers and holds them to a check table, as the earlier implementation does. A pass runs once or for each hour from midnight to the calendar's last hour, and draws from the stream of `conditions/<pass>`, then `try/<n>` on its n-th retry, then `hour/<h>` in an hourly pass. It reads copies of the layers its row names, in their snapshot form, and stages its writes, so a read or a write outside its row, a read of an hour not yet computed, or a declared layer it leaves unwritten ends the generation with an error. A failed check names the pass it blames. The engine runs again from the earliest blamed pass, on its next stream, and after four retries the pass's safe defaults stand in. A check that still fails then ends the generation. `generator/engine` checks the engine on the reference's own runs with stand-in passes and checks that give the recorded verdicts, and requires every run, stream, retry, default, log line and error to match exactly.

### The passes

Each pass module gives its table row (`pass()`): its id, whether it runs once or by the hour, the layers it reads and writes, its run and its safe defaults. The calendar, weather pattern, history and timeline come first, and the timeline also writes the turf frost, the actual calendar and the gusts. The maintenance setup, the rough, the hourly moisture, firmness and green speed, the temporary water, the ground under repair, the bunker sand, the pins and tees, and the wear follow; they read the course analysis's zones, low spots, seeps, greens and landing zones, and the passes' runner takes each course's analysis from the `generator/analysis` fixture beside it. `engine::run_pass` runs one pass on given layers as the engine does, so the passes' keys check each recorded run on the layers it read, on its stream and at its hour, and hold its writes and violations to the generator's tolerance.

### The checks

`engine::checks::table()` gives the 14 checks in their three families, physical consistency, course sense and playability, each with the pass a failure is traced to; the wind and the closed holes name their cause by the hour. `engine::table::table()` gives the pass table from each pass module's row. `generator/checks` puts each of the reference's check iterations' layers in and calls every check again at the recorded hour, and holds its message and blamed pass to the reference's exactly. A vector in a message prints as the engine prints it.

### Round generation

`generate::analyze` builds a course's analysis, and `generate::generate` runs the pass and check tables into a round's plan, or gives an error that names the request's problem, a stale analysis, or the check that still failed with safe defaults standing in. An analysis carries its course revision, the builder's version and the physics version its test putts rolled on, and `generate` refuses one that this build did not make. A request that names a fingerprint, as a record's does, gives that round or an error. golf-sim's fingerprints and digests are its own: a fingerprint hashes every bit of every layer, and the maths library moves a weather value in its last place ([ADR 0021](../adr/0021-generated-days-are-compared-field-by-field.md)). `generator/rounds` generates each recorded seed and custom request again on the reference's analysis and holds whether it generates, its error, the checks that failed on the way, its retries and its safe defaults to the reference's exactly. The reference records the layers of every tenth seed, of each custom request, and of every day that marks a wet hollow, and those are held field by field to the passes' own bounds. `golf day`, `golf days`, `golf digests` and `golf golden` generate days on any seed. Exported days stay readable, since the reference's records name the reference's rounds, and `golf replay` and `golf explain` generate a golf-sim round's day again from its record's request.

### Terrain analysis

The course analysis reads each tile's ground as a height grid and works out its slope, where water flows by priority flood, how much ground drains through each node, the wetness index, the closed low spots, and the share of the wind that reaches each node from 16 directions. Its rasters keep the single-precision values the reference stores, through `variant::single`, so a flood whose keys tie, a sort of equal depths, or a threshold reads the same numbers. The heap gives equal keys up in node order. `generator/terrain` works out each tile again from the grids the reference analysed and holds every raster, flow direction and low spot to it exactly.

### The course analysis

`analysis::builder::build` makes a course's analysis: for each terrain tile its hole, its material areas, the terrain layers, its low spots with their points, material and distance from the play line, and up to eight seeps; the landing zones a typical player from each tee reaches, with the fairway in each; and a green surface for each hole. The builder reads each tile's ground through `Grid::from` and forms its rectangles, points and plan distances in single precision, as the reference's vectors do. `analysis::greens` takes each green's slope and each authored cup's steepest grade, and finds the fastest green speed at which a cup holds by bisection over test putts rolled through golf-sim's physics. `generator/terrain` also holds the grids and tree cover the builder reads to the reference's: their rectangles and cells exactly, and their heights to one single-precision step, since a height is the course's. `generator/analysis` builds each course's analysis again and holds it to the reference's. A green's slope comes from the course, which golf-sim blends in double precision, so a slope node is held to 3 single-precision steps, a cup's grade to a quarter step, and a real course's wetness to 1e-5 relative, each just above what the recorded courses show. The test putts form their points and directions in single precision, as the reference's vectors do. Most authored cups hold at the fastest speed searched, so the reference also records holding probes on each green, the green nodes nearest three grades, and the runner finds each probe's speed again by the same bisection. The coastal test course's third green is steep, so its public cups and probes reach the bisection; a consumer's real course reaches 13 speeds between the ends.

## Build and release

### Building

The workspace needs Rust 1.94 or later. `cargo build` and `cargo test` work offline once the crates are fetched. To build where the network is closed, run `just vendor <dir>` with the network once and point Cargo at the folder with the `[source]` lines it prints. Put those lines in an untracked `.cargo/config.toml`, never in the repository, and build with `--offline`. Run `just vendor` again whenever `Cargo.lock` changes. [CONTRIBUTING.md](../../CONTRIBUTING.md) has the steps.

### The workflows

Two workflows run on GitHub's hosted runners.

- **`.github/workflows/ci.yml`** runs on every push to `main` and every pull request, on `ubuntu-latest` only: `cargo test --workspace` with the determinism suite, and clippy with the determinism lints. It caches the registry and the target folder.
- **`.github/workflows/release.yml`** builds and checks the core on three platforms. It runs only when a tag matching `v*` is pushed, when a GitHub release is published, or when someone starts it by hand.

| Platform | Runner | Target |
| --- | --- | --- |
| macOS | `macos-15` | `aarch64-apple-darwin` |
| Linux | `ubuntu-latest` | `x86_64-unknown-linux-gnu`, built with `cargo zigbuild` against glibc 2.28 |
| Windows | `windows-latest` | `x86_64-pc-windows-msvc` |

On each runner the release workflow runs `cargo test --workspace` with the determinism suite, then builds the release artifacts: the `golf` program and the `golf-sim-godot` library. A final job compares the three platforms' determinism digests and fails on any difference. A tagged run attaches the artifacts and a `SHA256SUMS` file to the GitHub release.

The glibc floor costs nothing in determinism, because the core takes no maths from glibc. A macOS x86_64 or universal library is left for the first macOS export that needs one. It would be one more target on the same runner.

## Units

The core is built in small units. Each unit lands on its own on `main` with its tests, and each has a check that proves it done. Units in the same track touch different files, so they run at the same time. A unit's Label names who builds it. Every unit that writes code here is fully specified, checked by tests, and runs headless and offline. The one unit with the other label runs the workflows on GitHub and cuts the first release.

Every unit follows the determinism rules and builds offline. A porting unit's issue names the files, the fixtures it compares against, the measured-data targets it must pass, and the commands that prove it. A unit that needs data from the earlier implementation waits for it, and the table names that wait as reference data from the consuming game.

<!-- units:begin -->
Sizes are estimates in lines of Rust, tests included. Some units also wait for reference data that the consuming game produces. Units whose dependencies are met run at the same time.

### Phase 0. Foundation

| Unit | Title | Track | Label | Depends on | Size |
| --- | --- | --- | --- | --- | ---: |
| [C01](https://github.com/scudellari/golf-sim/issues/1) | Workspace skeleton, shared types, determinism lints and offline builds | Shared base | codex | nothing | ~500 |
| [C53](https://github.com/scudellari/golf-sim/issues/79) | The validation suite: measured targets, the licence ledger, the residual report and the scorecard | Shared base | codex | C48, reference data from the consuming game | ~420 |
| [C02](https://github.com/scudellari/golf-sim/issues/2) | Maths: `fm`, engine-order vectors and the engine's built-ins | Maths and determinism | codex | C01, reference data from the consuming game, C05 | ~550 |
| [C03](https://github.com/scudellari/golf-sim/issues/3) | Plane geometry: point in polygon, nearest point, segment crossing, cell-run union | Maths and determinism | codex | C01, reference data from the consuming game, C05 | ~300 |
| [C04](https://github.com/scudellari/golf-sim/issues/4) | Seeds: `Seed::derive` and `SeedStream` | Maths and determinism | codex | C01, reference data from the consuming game, C05, C02 | ~180 |
| [C05](https://github.com/scudellari/golf-sim/issues/5) | Variant codec, ordered dictionary, bundle container and digests | Variant, bundle and records | codex | C01, reference data from the consuming game | ~550 |
| [C06](https://github.com/scudellari/golf-sim/issues/6) | The determinism suite | Shared base | codex | C02, C04, C05 | ~250 |
| [C48](https://github.com/scudellari/golf-sim/issues/7) | The tolerance table, the drift report and `golf corpus` | Shared base | codex | C05, C06, C63 | ~350 |
| [C07](https://github.com/scudellari/golf-sim/issues/8) | Release workflow: tests, determinism and artifacts on macOS, Linux and Windows | Release | codex | C06, C48 | ~200 |
| [C63](https://github.com/scudellari/golf-sim/issues/53) | Revise the skeleton: no reference feature, new pins, new stubs and a library for the program | Shared base | codex | C01 | ~200 |
| [C52](https://github.com/scudellari/golf-sim/issues/54) | A cheap check on every push: Linux tests and clippy | Release | codex | C63 | ~60 |
| [C62](https://github.com/scudellari/golf-sim/issues/55) | Run both workflows on GitHub and cut v0.1.0 | Release | claude | C07, C52 | n/a |
| [C56](https://github.com/scudellari/golf-sim/issues/56) | The stroke trace: a recorder that costs nothing when off | Shared base | codex | C63 | ~250 |
| [C57](https://github.com/scudellari/golf-sim/issues/57) | Logging: `tracing` spans, levels and JSON files | Shared base | codex | C06, C56 | ~200 |

### Phase 1. Strokes on a constant day

| Unit | Title | Track | Label | Depends on | Size |
| --- | --- | --- | --- | --- | ---: |
| [C64](https://github.com/scudellari/golf-sim/issues/63) | Single-precision steps in the tolerance table | Shared base | codex | C48 | ~150 |
| [C69](https://github.com/scudellari/golf-sim/issues/68) | Move the workflows' actions off the Node.js 20 runtime | Release | codex | C62 | ~40 |
| [C70](https://github.com/scudellari/golf-sim/issues/69) | Keep the testkit's embedded tables inside its crate | Shared base | codex | C64 | ~120 |
| [C08](https://github.com/scudellari/golf-sim/issues/9) | Course data: typed parse and grids | Course | codex | C05, reference data from the consuming game, C48, C64 | ~550 |
| [C10](https://github.com/scudellari/golf-sim/issues/10) | Physics values, sampler traits, the plane ground and constant air | Physics solver | codex | C02, C03, reference data from the consuming game, C48, C56, C57, C64 | ~550 |
| [C09](https://github.com/scudellari/golf-sim/issues/11) | Course obstacles, zone map, legal map and the stance footprint | Course | codex | C08, C03, C10 | ~550 |
| [C11](https://github.com/scudellari/golf-sim/issues/77) | Flight: atmosphere, aerodynamics and the flight step | Physics solver | codex | C10, C53 | ~300 |
| [C12](https://github.com/scudellari/golf-sim/issues/13) | Ground contact: bounce, roll, the cup and solid sweep | Physics solver | codex | C10, C53 | ~400 |
| [C13](https://github.com/scudellari/golf-sim/issues/14) | The stroke integrator | Physics solver | codex | C11, C12 | ~800 |
| [C14](https://github.com/scudellari/golf-sim/issues/15) | Club impact and strike contact | Physics solver | codex | C10, C53 | ~550 |
| [C15](https://github.com/scudellari/golf-sim/issues/78) | The physics facade | Physics solver | codex | C13, C14 | ~300 |
| [C16](https://github.com/scudellari/golf-sim/issues/17) | The world on a constant day | World and stroke | codex | C09, C15, reference data from the consuming game | ~550 |
| [C17](https://github.com/scudellari/golf-sim/issues/18) | Stroke setup: address, bag, tuning and delivery | World and stroke | codex | C16 | ~600 |
| [C18](https://github.com/scudellari/golf-sim/issues/19) | The stroke facade, `golf stroke` and `golf course check` | World and stroke | codex | C17 | ~500 |
| [C54](https://github.com/scudellari/golf-sim/issues/58) | `golf validate`, `golf score`, `golf fit` and the calibration script | Tools | codex | C18, C53 | ~560 |
| [C58](https://github.com/scudellari/golf-sim/issues/59) | `golf explain` and stroke repros | Tools | codex | C54 | ~450 |
| [C65](https://github.com/scudellari/golf-sim/issues/64) | The flagstick's rim response | Physics solver | codex | C12, C54, C58, C70 | ~250 |
| [C66](https://github.com/scudellari/golf-sim/issues/65) | Cup capture on slopes | Physics solver | codex | C12, C54, C65 | ~200 |
| [C67](https://github.com/scudellari/golf-sim/issues/66) | Green bounce across the iron range | Physics solver | codex | C12, C54, C66 | ~350 |
| [C68](https://github.com/scudellari/golf-sim/issues/80) | Lift capped near spin ratio 0.3, then a refit | Physics solver | codex | C11, C54, C67 | ~300 |
| [C71](https://github.com/scudellari/golf-sim/issues/73) | `golf corpus` runners for the phase 1 layers | Tools | codex | C18, C54, C68 | ~600 |

### Phase 2. A hole on a constant day

| Unit | Title | Track | Label | Depends on | Size |
| --- | --- | --- | --- | --- | ---: |
| [C74](https://github.com/scudellari/golf-sim/issues/76) | Real-course findings of the phase 1 close | Tools | codex | C71, C72 | ~450 |
| [C19](https://github.com/scudellari/golf-sim/issues/20) | The swing meter's judgment | Swing and rules | codex | C02, C04, reference data from the consuming game, C48, C64 | ~350 |
| [C20](https://github.com/scudellari/golf-sim/issues/21) | Swings: an exact swing and seeded skill profiles | Swing and rules | codex | C19, C17 | ~300 |
| [C21](https://github.com/scudellari/golf-sim/issues/22) | Rules: rulings, prompts and the provisional ball | Swing and rules | codex | C18, C09, reference data from the consuming game | ~450 |
| [C22](https://github.com/scudellari/golf-sim/issues/23) | Relief: areas, complete relief, abnormal conditions, drops and placement | Swing and rules | codex | C21, C03 | ~450 |
| [C23](https://github.com/scudellari/golf-sim/issues/24) | Hole records and the hole's setup | Variant, bundle and records | codex | C05, C17, C19, C16, reference data from the consuming game | ~450 |
| [C51](https://github.com/scudellari/golf-sim/issues/25) | The hole's relief ground | Hole, testing and CLI | codex | C22, C23 | ~250 |
| [C24](https://github.com/scudellari/golf-sim/issues/26) | The hole: actions, entries, `apply` and replay | Hole, testing and CLI | codex | C18, C20, C51 | ~450 |
| [C25](https://github.com/scudellari/golf-sim/issues/27) | The hole: prompts, legal actions, previews and the caddie's advice | Hole, testing and CLI | codex | C24 | ~350 |
| [C26](https://github.com/scudellari/golf-sim/issues/28) | Observation: the HUD's numbers | Hole, testing and CLI | codex | C25 | ~400 |
| [C27](https://github.com/scudellari/golf-sim/issues/29) | `golf play`, `golf replay` and `golf schema` | Hole, testing and CLI | codex | C26, C58 | ~500 |
| [C28](https://github.com/scudellari/golf-sim/issues/30) | `golf batch` and the scripted golfer | Hole, testing and CLI | codex | C27 | ~350 |
| [C55](https://github.com/scudellari/golf-sim/issues/60) | `golf sweep` and `golf scenario`: balance reports and expected results | Hole, testing and CLI | codex | C28, C58 | ~450 |
| [C59](https://github.com/scudellari/golf-sim/issues/61) | Repro bundles: replay a failure, explain it, and turn it into a test | Hole, testing and CLI | codex | C55, C58, C68 | ~400 |
| [C60](https://github.com/scudellari/golf-sim/issues/62) | Debugging guide: breakpoints in the program and in Godot | Hole, testing and CLI | codex | C59 | ~150 |
| [C72](https://github.com/scudellari/golf-sim/issues/74) | `golf corpus` runners for the phase 2 layers | Hole, testing and CLI | codex | C71, C26, C51 | ~450 |
| [C73](https://github.com/scudellari/golf-sim/issues/71) | Keep the release version out of determinism digests and committed records | Hole, testing and CLI | codex | C24, C27, C59 | ~120 |
| [C76](https://github.com/scudellari/golf-sim/issues/84) | Swing styles: stamps, forgiveness, checkpoints and Rolled Chord | Swing and rules | codex | C19, reference data from the consuming game | ~500 |
| [C77](https://github.com/scudellari/golf-sim/issues/85) | Weighted Club: the pendulum and its reference table | Swing and rules | codex | C76 | ~550 |
| [C78](https://github.com/scudellari/golf-sim/issues/86) | Deliveries from channels, and a scheme swing's quality | World and stroke | codex | C17, C76 | ~300 |
| [C79](https://github.com/scudellari/golf-sim/issues/87) | Records: a scheme stroke's swing entry | Variant, bundle and records | codex | C23, C76, C78 | ~250 |

### Phase 3. The person's console, headless

| Unit | Title | Track | Label | Depends on | Size |
| --- | --- | --- | --- | --- | ---: |
| [C75](https://github.com/scudellari/golf-sim/issues/83) | The stroke cases C74 left open | Tools | codex | C74 | ~400 |
| [C29](https://github.com/scudellari/golf-sim/issues/31) | Console: building the address and swinging | Console | codex | C26, reference data from the consuming game | ~450 |
| [C30](https://github.com/scudellari/golf-sim/issues/32) | Console: watching, the hole's screens and the view | Console | codex | C29 | ~450 |
| [C31](https://github.com/scudellari/golf-sim/issues/33) | The range | Console | codex | C29 | ~450 |
| [C80](https://github.com/scudellari/golf-sim/issues/88) | Console: swing styles | Console | codex | C29, C77, C79 | ~400 |

### Phase 4. A round on an exported day

| Unit | Title | Track | Label | Depends on | Size |
| --- | --- | --- | --- | --- | ---: |
| [C47](https://github.com/scudellari/golf-sim/issues/34) | The course analysis value and its cache bytes | Round ground, air and round | codex | C05, C08, reference data from the consuming game | ~400 |
| [C32](https://github.com/scudellari/golf-sim/issues/35) | Round layers, the request and the plan | Round ground, air and round | codex | C47, C16 | ~550 |
| [C33](https://github.com/scudellari/golf-sim/issues/36) | Round ground and air, the moment and `World::at` | Round ground, air and round | codex | C32, reference data from the consuming game | ~450 |
| [C34](https://github.com/scudellari/golf-sim/issues/37) | The round: holes in order, the walk, the card and the round record | Round ground, air and round | codex | C33, C24, C59 | ~550 |
| [C49](https://github.com/scudellari/golf-sim/issues/38) | Console: the round's stages | Console | codex | C34, C30 | ~300 |

### Phase 5. The day's generator and course analysis

| Unit | Title | Track | Label | Depends on | Size |
| --- | --- | --- | --- | --- | ---: |
| [C35](https://github.com/scudellari/golf-sim/issues/39) | The generator's engine | Generator and analysis | codex | C32, C04, reference data from the consuming game | ~600 |
| [C36](https://github.com/scudellari/golf-sim/issues/40) | Passes: calendar, weather pattern, history and timeline | Generator and analysis | codex | C35 | ~550 |
| [C37](https://github.com/scudellari/golf-sim/issues/41) | Passes: maintenance, rough, wear, moisture, firmness and green speed | Generator and analysis | codex | C35 | ~550 |
| [C38](https://github.com/scudellari/golf-sim/issues/42) | Passes: temporary water, ground under repair, bunker sand, frost and pins | Generator and analysis | codex | C35 | ~500 |
| [C39](https://github.com/scudellari/golf-sim/issues/43) | The playability checks and the passes table | Generator and analysis | codex | C35 | ~400 |
| [C40](https://github.com/scudellari/golf-sim/issues/44) | Terrain analysis | Generator and analysis | codex | C47, reference data from the consuming game | ~450 |
| [C41](https://github.com/scudellari/golf-sim/issues/45) | Course analysis: the builder and the green surfaces | Generator and analysis | codex | C40, C15, C16 | ~550 |
| [C42](https://github.com/scudellari/golf-sim/issues/46) | `Conditions::generate`, `golf day` and any seed for the agent | Generator and analysis | codex | C36, C37, C38, C39, C41, C34 | ~350 |

### Phase 6. Tools on the command line

| Unit | Title | Track | Label | Depends on | Size |
| --- | --- | --- | --- | --- | ---: |
| [C43](https://github.com/scudellari/golf-sim/issues/47) | `golf probe`, `golf reach`, `golf bag` and the range tables | Tools | codex | C18, C42, reference data from the consuming game | ~500 |
| [C44](https://github.com/scudellari/golf-sim/issues/48) | `golf strategy` and `golf play-course` | Tools | codex | C42, C28, reference data from the consuming game | ~400 |

### Phase 7. The game on the core

| Unit | Title | Track | Label | Depends on | Size |
| --- | --- | --- | --- | --- | ---: |
| [C45](https://github.com/scudellari/golf-sim/issues/50) | The Godot binding | Godot binding | codex | C49, C31, C42 | ~700 |
<!-- units:end -->

## Later: agents as competing players

Today an agent plays to test the game. A later version could let an agent play the game as a competitor, beside people. That would add:

- **An information view.** A filter in front of `observe` that shows an agent only what a person in the same information mode sees, with no seed and no coming gust, and a matching limit on the program's other reads.
- **Patience at address.** `Action::Wait`, which lets an agent spend address time to meet a different gust, as a patient person can.
- **Fair hands.** A rule that a competing agent swings only through a skill profile, never an exact swing, so a hard lie costs it what it costs a person.
- **Who played.** A player's identity in each record, and leaderboards that keep agents' rounds apart from people's.

Today's design leaves room for each, and nothing above blocks them:

- `observe` is one function over `&Hole`, so an information view can wrap it without touching the hole.
- Every decision goes through one `apply`, so a competing agent reaches the same rules and records as a person.
- Each record states the mode and the seed behind every swing, and its `driver` and `swing` dictionaries keep unknown keys, so a player field needs no new format.
- Each agent entry stores its address time, so a later wait changes no earlier record's replay.
