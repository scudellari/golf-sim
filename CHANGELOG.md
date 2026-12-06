# Changelog

## Unreleased

- **A touchdown at a flight step's end is proved.** When a touchdown falls on opposite sides of a flight step's end in the reference and the core, the two shots' playback samples part by one sample interval. The testkit's precision proof replays the flight to that touchdown at both precisions, requires a bounce it starts from to agree in the two shots within single-precision rounding, the reference's replay to give the recorded touchdown and the double replay the core's, and compares the shots without the extra step's sample and the catch-up sample (ADR 0029).

## 0.16.0 (2026-12-06)

The range gives a swing style's timing cue, the meter's practice refusal sends no event, and a host's own scheme compiles again.

- **The range's timing cue.** A scheme says when its timed inputs are due as a `scheme::cue::Cue`: the wind's presses as they came, the count-in's beat, and each timed input with its target gap after the one before it and when it was heard. Rolled Chord has one, and Weighted Club none. On the range `LoopView::swing_cue` carries the swing's cue from the swing key through the watch, a practice swing's while the next swing stands stepped in until its wind is in, and at address the rhythm of the listen key (`Input::SwingListen`): the style's ideal at the pace of the last swing, from 0.4 s after the key, gone 0.8 s after its last input. A judged swing or practice swing gives a `Timed` event, before its impact, whose `timing` holds each timed gap against its target, and the card's `ShotReport::timing_text` reads them. A hole has none of it. `LoopView::swing_listen` says what the host's router sends while a swing is in hand: a scheme's lanes, buttons and pointer, or the meter's reticle. The binding carries the cue, the listen and the event's reading, and the trace checks compare them without their text. The play protocol is 5. Its transcripts change only in the protocol field and the empty `timing_text` of each report.
- **The meter's practice refusal sends no event.** The practice key with the meter leaves the console at address and returns no event, where it sent a `Message`. The reference only says so in its HUD, as it does for the listen key with no timing cue, and the console sends nothing for that one either.
- **A host's own scheme keeps compiling.** `Scheme::panel_at` defaults to an empty panel, as `cue_at` defaults to no cue. 0.14.0 added it with no default, which broke a scheme written outside the crate. From now on a new `Scheme` method comes with a default, so a host's scheme shows nothing new rather than failing to build.

## 0.15.0 (2026-12-06)

A ball on the green sits on the ground in the views, and the rolling-stop proof replays the reference's own roll.

- **A ball on the green sits on the ground in the views.** `AddressView::ball_sits_m` and `PlaybackView::rest_sits_m` give 0 for a ball that is not on a tee and sits at most 4 mm up, as on a green, where a putt is struck from the ground. A host that draws the ball at `ball_sits_m` no longer sees it drop 2 mm at a putt's impact. A lofted stroke from such a lie still starts at the lie's height. `BallLie::sits_m` gives the height (ADR 0027).
- **The rolling-stop proof replays the reference's own roll.** The testkit's proof of a rolling stop queries the ground in double precision, samples a course as the reference does, moves the ball without rounding the step, and starts from the recorded `pure_roll_from`. Every rolling stop on a course ground is now proved (ADR 0028).

## 0.14.0 (2026-12-06)

A swing style shows its panel in the loop view.

- **The swing styles' panels.** A scheme shows its swing as `scheme::panel::Panel`: each lane lit while held, with the window its timed edge should land in, a hint, a note, and Weighted Club's pendulum with its reach mark, trail and let-go angle. `LoopView::swing_panel` carries it: the style's lanes at rest at address, the scheme's through the swing with no targets once the stroke is committed, a practice swing's while the next swing stands stepped in, and on the range the finished swing's timing through the watch, the meter's ring too. A scheme demo shows its own. The binding's view has it under `swing_panel`.
- **The range trace skips a reference demo job.** The reference hands back a demo's flights as a job with no class name. The console flies a demo when it starts, so the range check skips that hand-back.

## 0.13.0 (2026-12-06)

A ball on the ground is struck where its roll starts, the views report the ball's sitting height at address and at rest, the range plays the meter's demos, and a hole's record keeps the swing setup it began with.

- **The strike's event of a ball on the ground.** A ball that starts on the ground is put on it before its Impact event, which keeps the launch velocity, so a putt's Impact event, its first sample and its RollStart share one position at t = 0. Only that event moves, by 2 to 4 mm on a putt. Physics 0.16.1.
- **The ball's sitting height in the views.** The roll keeps the ball one radius above the ground. `AddressView::ball_sits_m` gives the height the strike uses at address, the tee height on a tee and the lie's sitting height elsewhere, so a host draws a teed ball on its tee. On a hole, `PlaybackView::rest_sits_m` gives the sitting height of the lie the stroke's ball comes to rest in, for a host to ease the ball to, and None unless the stroke ends at rest on a hole: on the range, and for a ball holed, in water or timed out (ADR 0027). Both can be negative in sand. The binding carries both, the second as NaN when there is none.
- **The record keeps the swing setup the hole began with.** A hole the console plays writes `swing_setup` in its record, as the reference's record does: the style, the forgiveness, the guide and the pointer of the player's setup when the hole began, with no calibrations, or the meter of the player's level when there is none. A setup chosen later in the hole leaves it. A hole rebuilt from a record keeps the record's own. A record whose `swing_setup` is not a setup's text is refused, by the reader and by the testkit's reference reader. A hole a library or agent begins keeps none, and replay never reads it. The binding's profile dictionary takes the session's setup text under `swing_setup`, so a hole the game opens begins with it.
- **The meter's demos.** On the range the demo keys play the meter's four demos, as the reference's demo player does: the power pressed on the mark and the ring at its close, the ring two windows early and two late, and the power 0.1 short of the mark, each with its flight and its card. A demo swings with no reticle. The view's meter is the demo's while it swings. A meter swing also hears a key-down of the press lane as a press, as the reference's meter does, so a meter tape plays through it. The demo's flights are still judged in the call that starts or renews it, where the reference runs them as worker jobs.

## 0.12.0 (2026-12-06)

The range plays the swing styles with a standing practice key and a demo player, the shot card names a swing style's costliest miss, and the meter takes the swing setup's forgiveness.

- **Swing styles on the range.** A scheme swing already played a ball on the range; its mark now names the session's style, and the meter's with no setup. The practice key stands on the range, as in the reference: every swing is a practice swing that plays no ball until the key is pressed again, which steps out of a swing not yet begun. A step-out ends it too. On a hole the key still plays one practice swing. `LoopView::practising` says when it stands.
- **The range's demo player.** The demo keys play the style's demo tapes at address, the ideal and each named miss, judged by a fresh judge on a clock of their own: the ball's flight from the impact at real speed, the card half a second after it, and the tape again 3 s after its ball. The keys play or stop the ideal, step through the misses, slow the swing 4 times up to the ball, stop the demo, or play the ideal once. A demo is never a ball: the history, the attempt and the swing in hand never hear of it. `LoopView::demo_line` names the demo, and the view's playback and report are the demo's while it plays. A change of the address plays the demo again on the new ball. A hole still refuses the demo keys, and on the range the meter's demo key plays nothing, as the meter's demos are not ported. The binding carries `demo_line` and `practising`.
- **The meter at the swing setup's forgiveness.** On a hole and on the range the meter is judged at the forgiveness of the session's swing setup, as the reference's is, and with no setup at the player's information level at that swing. A pressed stroke's entry names its forgiveness when it differs from the record's level (`swing.forgiveness`, ADR 0026), so a resumed hole judges its presses at it. Every record written before keeps its bytes.
- **The costliest miss on the shot card.** `ShotReport` gains `miss_name`, `miss_text` and `miss_fix`, and `ShotCause` gains `Swing`. A scheme swing's costliest miss is named on the range with its words and its fix, and on a hole at Easy by name alone; Caddie and Tour show the shot. The miss is the cause unless the strike already was. A record keeps a scheme swing's channels without their faults, so a resumed hole judges the stored tape again to name the miss. The play protocol is 4.

## 0.11.0 (2026-12-06)

A Weighted Club putt judges its reach by its own stroke, a hole plays a scheme tape at its planned length, and a host can build a scheme spec from the real stance.

- **A Weighted Club putt judges its reach by its own stroke.** The reach's window and the price of its cost inside were in shares of a full turn on every club, so on a short putt almost any backswing played the mark's length, and a backswing past the window putted far long: the overswing demo rolled 91 to 198% long at 1 m. On the putter the window and the price are now multiplied by the address swing length, and the pointer floor still holds. The power past the window is unchanged per turn of excess, so a putt past its window misses by a share of its mark. The reach miss demos are solved in the same unit, so a putt has a short backswing demo too, and the solver no longer accepts a demo that names no fault. The catalogue's half swing and overswing are half and 1.28 of a putt's stroke, not of a full turn, so the catalogue's overswing on a 1 m putt rolls up to 36% long instead of 33 times its length. The reach's fault words count in the same unit. Only putter tapes judge differently, and the judge version is `weighted_club/5`. In `swing/weighted_club` the three putter cases move and a putter reach demo is new, in `stroke/channels` the putter cases move, and `records/scheme_holes` and `swing/schemes` change only in their headers.
- **A scheme stroke plays its tape's planned swing length through `Hole::act`.** A host that played a `StrokeChoice::with_scheme` with a stock address got the address's length, so a 7-iron tape planned at 0.75 or 0.5 carried as far as a full one. `Hole::act` now takes the length from the tape, as `Console::stroke_scheme` did, and the console no longer sets it itself.
- **`Hole::scheme_spec`.** It builds the spec a scheme style judges a stroke against from the club, the address and the aim, with the stance's slope, as the console builds it. A host outside the crate could only build a level stance before.

## 0.10.0 (2026-12-05)

The console plays the swing styles, putts can play them as an option, and Weighted Club judges a replayed tape as live play did.

- **Swing styles at the console.** A session takes the swing setup command. With a scheme style, the swing key steps in at address, lane edges and raw pointer motion feed the scheme, and its finished swing plays the stroke through the hole, timed from the address. A putt plays the meter unless the setup plays putts in the style. Esc steps out before the first press. The setup is heard in every phase and kept on the profile, so it lasts across a round's holes, and text that does not read changes nothing. A calibrating style's first swings are practice, and the practice key at address steps into one: each is judged, makes no entry, keeps the new calibration in the profile's setup and gives a `Calibrated` event. The meter takes no practice swing. A hole and a round refuse the demo keys in every phase, and the range's demo key plays nothing. The `Calibrated` event carries no payload: the host reads `Profile::swing`. Not ported yet: the demo player, the range's standing practice key, the meter at the setup's forgiveness, the scheme's panels and cue, and Easy's naming of the costliest miss.
- **A scheme spec and a calibration's record form.** `stroke::channels::spec` builds the spec a scheme judges a stroke against, and `Calibration::to_variant` and `from_variant` give a calibration's record form, as a tape stores it.
- **Putts in the swing styles, as an option.** A swing setup whose text holds `"style_putts": true` plays putts in its style: the swing key on a putt steps into the scheme, and the putt plays from its channels as every other club does. Without it, putts play the meter, so every existing setup text, record and fixture plays as before. The putter has a scheme spec and keeps the 7-iron's timing: its pace scale is 1.0, and Weighted Club's reference table has a putter row at the 7-iron's tempo. `Hole::act` plays a scheme putt, and its record replays.
- **Weighted Club ignores stamps after the impact.** A stamp from after the impact moves only the clock, so the verdict no longer depends on input the host feeds after the ball. The judge version is `weighted_club/4`. Of the recorded Weighted Club cases, the derived windows and the placed runs of most move, because neither the on-time run nor the turn's pace reads the pointer after the impact, and five tapes judge to other channels. A live swing was always judged at the first instant past the impact, so replaying a recorded tape now judges it as play did.
- **A partial scheme tape plays its planned length through the console.** `Console::stroke_scheme`, and so `RoundConsole::stroke_scheme` and the binding's `GolfSession.stroke_scheme`, took the stock address's full swing length, so a Rolled Chord tape planned at a partial length played full. The stroke now takes the tape's planned swing length, as `Hole::act` does with the address set to it.
- **Public API changes.**
  - `Profile` gains `swing`, the session's swing setup. `console::swing_styles` (`SwingSetup`, `LiveScheme`) is new, and `console::command::Input` gains `SwingInput`, `SwingSetup`, `StepOut`, `Practice` and `SwingDemo`.
  - `stroke::channels::{pace_scale, spec}` and `Calibration::{to_variant, from_variant}` are new.

## 0.9.0 (2026-12-05)

A hole plays a swing a scheme style judged, keeps it in its record, and takes it from a game through the binding.

- **Scheme strokes in a hole.** A hole plays a swing a scheme style judged: `StrokeChoice::with_scheme` takes it to `Hole::act`, and the stroke plays its channels through `stroke::channels` with no meter noise. A putt plays the meter in every style. The tape's start is the step-in, and the address starts 0.25 s before it, so the gust is timed from there; a tape that starts sooner, or whose impact comes before its start, is refused. A scheme stroke's record entry keeps the channels, the checkpoints and the tape in its `swing` and holds no `execution`, as the reference writes it. A resumed hole plays the stored channels without judging the tape, and refuses a scheme stroke that names another mapper version.
- **A scheme stroke on the binding.** `Console::stroke_scheme`, `RoundConsole::stroke_scheme` and `GolfSession.stroke_scheme` play a club from the address with the swing a recorded tape judges to. The stroke is recorded and replays.
- **`golf corpus`.** It gains `records/scheme_holes`: holes the reference played in each swing style, whose tapes judge again to the stored channels and checkpoints, and whose strokes come to the recorded rests.
- **Two listings removed.** A generated round's hole and a hole trace no longer differ from the reference since 0.8.0, so their listings are gone.
- **Public API and format changes.**
  - `stroke::played` (`Played`, `SchemeSwing`, `KeptCheckpoint`) is new. `stroke::play`, `play_with_simulation` and `launch` take `&Played`, and `wrappers::quality` takes `&Played`.
  - `StrokeFacts::execution` is now `StrokeFacts::played`.
  - `StrokeChoice::swing` is a `ChosenSwing`, and `StrokeChoice::with_scheme` is new.
  - `stroke::channels::{build, fault, pure}` take `KeptCheckpoint`s, and `stroke::channels::MAPPER_VERSION` is new.
  - `records::swing_entry` is new, and `golf_sim::swing` re-exports the swing crate.

## 0.8.0 (2026-12-05)

Wedges check on a green, the swing styles judge a swing from its tape, and a game that judges its own swing plays through the binding.

- **Wedges check on a green.** Every green takes the slipping class at any firmness, so a loaded wedge or iron landing keeps its backspin, as every measured green of the fit did. The rolling class stays for an explicit argument (ADR 0023). Physics 0.16.0.
- **The apex's spin.** The apex event holds the spin of its own time, decayed from the step's start, so an apex at a step's end and one at the next step's start agree. Physics 0.16.0.
- **A relief extent's proof.** A relief extent far from a course's origin is replayed at the reference's single precision, and passes when the replay gives the recorded output to the bit (ADR 0025).
- **A cut flight step's height.** A flight step cut at an obstacle, a cup crossing or the ground takes its height as the reference does, so the precision proof replays a trunk contact to the bit.
- **Swing styles.** `swing::scheme` holds the styles' shared contract: the swing tape, forgiveness, checkpoints, channels and the `Scheme` trait. Rolled Chord, with four keys and with two, and Weighted Club, with its pendulum and its reference table, judge a swing from its tape alone. `Bindings` turn a host's keys and mouse buttons into lanes, and refuse one control on two lanes. Weighted Club's `click_hinge` option plays the hinge as clicks (ADR 0024).
- **Deliveries from channels.** One `deliver()` builds every delivery from terms. `stroke::channels::{build, fault, pure}` turn a scheme's channels into a delivery, and `BuiltDelivery::would_shank` says when a strike was held at the heel.
- **`golf corpus`.** It gains `swing/schemes`, `swing/weighted_club` and `stroke/channels`.
- **An exact stroke on the binding.** `Console::stroke_exact`, `RoundConsole::stroke_exact` and `GolfSession.stroke_exact` play a club from the address with an exact swing, as `Hole::act` plays it, so a game that judges its own swing plays through the session. The stroke is recorded and replays.
- **Playback as doubles.** `GolfSession.last_result()` gains `positions_xyz`, each event's and touchdown's `position_xyz`, and `sample_interval_s`.
- **Fresh public data.** Every fixture is recorded again at a newer reference with both physics changes, and the precision departures are rebuilt from them.
- **Public API and format changes.**
  - `bounce::impact` gives every green the slipping class.
  - `ActionRefusal::NotAtAddress` is new.
  - `Console::stroke_exact`, `RoundConsole::stroke_exact` and `GolfSession.stroke_exact` are new.
  - `swing::scheme` (with `rolled_chord` and `weighted_club`) and `stroke::channels` are new, and `BuiltDelivery` gains `would_shank`.

## 0.7.0 (2026-12-05)

A game engine can call the core, and the physics data follow the reference's latest swing.

- **The Godot binding.** `golf-sim-godot` binds the core to Godot 4.7: `GolfSession` plays a hole, a round or the range from the game's stamped commands, and `GolfCourse` answers a view's queries about a course.
- **Precision departures list the shot.** A precision departure names a shot by a SHA-256 of its case id without its trailing index, its call and its input, so a reference test that gains or loses shots no longer moves the other shots' listings (ADR 0022).
- **Fresh public data.** The physics fixtures are recorded again at a newer reference, and the precision departures are rebuilt from them. The coastal test course's third green tilts 1.5% instead of 3.5%, and its bundle and the generator and tool fixtures are recorded again on it.
- **Public API and format changes.**
  - `departures.toml`: `precision_departure` lists `shots_sha256` in place of `ids_sha256`.
  - `golf_sim_testkit::tolerance::precision_key` is new.

## 0.6.0 (2026-12-04)

The course and tuning tools run on the core.

- **The course tools.** `golf probe` plays the default golfer's stand-in shots on a tilted plane, and `golf reach` drives each tee, plays on from the middle tee and tests each cup on a baked course; it exits 1 when a cup does not hold a ball.
- **The tuning tables.** `golf bag`, `golf lie-table`, `golf fat-table`, `golf tee-table` and `golf sweep-swing` print the bag's yardages and the range tables. Each command prints the lines its reference tool prints.
- **Strategy and play.** `golf strategy` counts how often a generated day changes a sensible player's plan for a hole, and exits 1 when it changes too little. `golf play-course` plays every hole of a course in one generated day and prints a line a hole; it exits 1 when a hole is not played out.
- **`golf corpus`.** It gains `tools/probe` and `tools/strategy`, which hold each tool's values before the reference prints them.
- **Public API changes.**
  - `tools` is new: `bag`, `probe`, `reach`, `tables`, `sweep` and `strategy`, with `contact_key`, `zone_key` and `end_key`.
  - `observe::shape_text`, `strike_text`, `fault_text`, `power_text` and `ON_TIME_FAULT` are new.
  - `Range::last_result` is new.

## 0.5.1 (2026-12-04)

A consumer can check its cached real-course recordings as the local data root's cases are checked.

- **`golf corpus check --local`.** It checks every case of the fixture as local data, so hole records on a real course are checked stroke by stroke from their recorded rests and not also replayed as one chain (ADR 0009, amended).
- **Listed hole-record strokes.** A `[[trace_departure]]` rule can name `records/holes` with a stroke's attempt. The stroke's simulated result must differ, and its lie, its rulings and every other stroke must match (ADR 0016, amended). Two real-course strokes are listed.
- **Public API changes.** `FixtureRun::as_local` is new.

## 0.5.0 (2026-12-04)

golf-sim generates the day's conditions on any seed and analyses a course itself.

- **The generator.** The engine runs the passes and checks of conditions stage v1a: the calendar, weather pattern, history and timeline; the maintenance setup, rough, wear, moisture, firmness and green speed; the temporary water, ground under repair, bunker sand, and pins and tees. `engine::checks::table()` gives the 14 checks and `engine::table::table()` the pass table.
- **The course analysis.** `analysis::builder::build` makes a course's analysis: terrain, low spots and seeps, wind exposure, landing zones and green surfaces, with each cup's holding speed found by bisection over test putts.
- **Generation.** `generate::analyze` and `generate::generate` give a round's plan, or an error that names the request's problem, a stale analysis, or the check that still failed. golf-sim's fingerprints and digests are its own (ADR 0021).
- **CLI.** `golf day`, `golf days`, `golf digests` and `golf golden` generate days. `golf play`, `golf batch` and `golf sweep` take a generated day's seed with `--day`, and `--days FIRST-LAST` for a sweep.
- **`golf corpus`.** It gains `generator/engine`, `generator/passes-a`, `-b` and `-c`, `generator/checks`, `generator/terrain`, `generator/analysis` and `generator/rounds`. A rounds check compares each seed's outcome, and the layers of sampled days and of days that mark a wet hollow field by field. A covering ellipse's turn is compared only away from round (ADR 0020).
- **Public API changes.**
  - `generate` is new: `analyze`, `generate`, `RoundOutcome`, `GENERATOR_VERSION` and `GOLDEN_SEEDS`.
  - `analysis::builder` and `analysis::greens` are new, with `builder::VERSION` and `builder::stamps`.
  - The engine's modules are new: `engine::engine`, `engine::context`, `engine::support`, `engine::passes`, `engine::checks` and `engine::table`.
  - `variant::single_length` and `variant::single_distance` are new.
  - `SurfaceGrid::materials` is new.

## 0.4.1 (2026-12-04)

golf-sim builds with its minimum Rust, 1.94, again, so this release has the binaries 0.4.0 lacks.

- **Build.** `CourseAnalysis::most_wind_share` iterates its boxed rasters with `iter()`, which Rust 1.94 accepts. 0.4.0 has the same behaviour and no release binaries.

## 0.4.0 (2026-12-04)

golf-sim plays a whole round on a day that the earlier implementation generated and exported, for an agent and on the console.

- **Exported days.** `day_file` reads an exported day as a `RoundPlan`, and the course analysis value and its bytes are ported. A plan refuses another course revision or analysis, layers whose shapes do not fit the course, and turf frost that does not reach each of its hours.
- **The round's world.** `RoundDay`, `RoundMoment`, `RoundGround` and `RoundAir` read a generated day at a hole and a clock: the hourly numbers, the pin and green speed, puddles and repair areas, the day's rough, sand and divots, and gusts that overlap and are held to the strongest. `World::at` builds a hole's world from them and the wear (ADR 0019).
- **A hole in a round.** A hole can name its round. It tees at the day's marker, plays each world as `World::at`, takes each stroke's marks into its wear, and the caddie plans in the round's world.
- **`Round`.** It plays the course's holes in order on one day: the seed of each hole, the walk between them on the round clock, the card, and the pick-up rule, by hand or by itself at the cap. The round record, format 3, resumes where it leaves off.
- **The console's round.** `RoundConsole` plays a round for a person on one hole console at a time. A hole opens on the day's briefing, the pick-up key asks first and picks up at the second press, the walk card waits for the continue key or the swing key, and the final card ends the round. The view holds the card's columns with their sums, the offer, the walk and the end.
- **CLI.** `golf replay` and `golf explain` read round records, a round's hole records and round bundles, with `--day <days/exported fixture>` until the core generates days, and `--hole` for a round's hole.
- **`golf corpus`.** It gains `days/exported`, `world/round`, `records/rounds` and `traces/round`. A check without `--course-dir` reads the fixture's, the workspace's and the local data root's course folders, never one relative to the working directory. A `[[trace_departure]]` can list a `traces/round` case, and a `records/rounds` case compared up to a listed hole. One real-course round is listed: one single-precision step of an 8-iron's start moves its rest further than its difference.
- **Public API changes.**
  - `World::air_at_impact` and `World::air_mean` return `world::Air`, either constant or round air.
  - `Ground` has a `Round` case.
  - `HoleSetup` has `round`, the round's request and generator.
  - `Hole` has `start_in`, `resume_in`, `act_recorded` and `round`.
  - `records::hole::Refusal` has a `Round` case.
  - `ReproBundle` has a `Round` case.
  - `ConsoleView` has `round: Option<RoundView>`. `RoundView` and `CardColumn` are new.
  - `Console` has `in_round` and `phase`.
  - `console::round::RoundConsole` is new.

## 0.3.3 (2026-12-04)

The hole's caddie plans from the player's profile.

- **The caddie at the hole.** He plans from the profile's level, Stock and shot setups, read when he is asked, and the Caddie level's chart holds rows for the player's stocks. A new level at address, during the watch or at a ruling plans the next address at that level. A hole played from its record alone plans as before (ADR 0015).
- **`golf corpus`.** `traces/hole` has a public case that tunes a Stock and two wedge slots, steps up to Caddie and asks for a pitch. Two precision traces of a consumer's real course are listed, and one stale listing is gone.

## 0.3.2 (2026-12-04)

The console and the range share one stroke loop with its HUD, its view and the player's profile.

- **The player's profile in the stroke loop.** A club comes with the player's Stock, and the slots after Stock give the shot types' setups and the player's own presets. The loop saves, updates, deletes and renames presets, retunes Stock, loads the four starter presets, and changes a play setting at address and while the ball flies. The profile's settings pace the playback, set the HUD's level and judge the range's swings. The hole judges its swings by its record's settings (ADR 0015).
- **The range's HUD.** The range tells at Easy at every level and reads its preview, its stock carry, the wind and the rangefinder from the shared loop. The preview carries over while the ball, the target and the world stay.
- **The meter in the watch.** The swing meter stays in view while the ball flies, until the watch of its stroke ends.
- **`golf corpus`.** `traces/range` compares the HUD and has a case that keeps a profile. A rolling stop is proven by its roll at the earlier implementation's precision (ADR 0018), and a first trunk contact by its replay and the shot from the recorded contact (ADR 0011). The model probe is deleted, because every fixture is now recorded after the earlier implementation took the responses it covered.
- **Public API changes.**
  - `ConsoleView` and `RangeSessionView` hold the loop's view as `stroke: LoopView`, in place of their own copies of its fields.
  - `Situation` has a `revision` beside its clock.
  - `Console::new` takes the player's `Profile`, and `Console::profile` gives it back.
  - `Input` has the preset and play-setting commands and is no longer `Copy`, and neither is `Command`.
  - `Profile` has `shots`, `slots_for`, `slot_address`, `shot_for`, `slot_of` and `shot_named`, and `presets_for` is gone.
  - `PlaySettings` has Tour's `assist_slope` and `assist_lie`, written only while on, and `apply_key`, which sets a setting by the earlier implementation's key. `PlaySetting` has `AssistSlope`, `AssistLie` and `from_key`.
  - `plan::shot_address` is replaced by `plan::shot_setup`, which takes the player's Stock, and `plan::shot_slots`. `Preset::starters` returns the four starter presets.
  - `ShotKind` has `ALL` and `label`.

## 0.3.1 (2026-12-03)

The earlier implementation took golf-sim's flagstick response and capture on a slope, so the two run one physics.

- **Reference fixtures.** Recorded again at the earlier implementation's physics 0.12.0. The departures for the flagstick response and capture on a slope are gone, and a model response departs only from a fixture recorded before the earlier implementation took it.
- **Drops in recorded traces.** `Hole::drop_seeded` and `Console::seed_drops` continue a hole from a recorded drop's rest, and `traces/hole` checks each drop from it and compares the simulated rest (ADR 0017).

## 0.3.0 (2026-12-02)

The console plays a hole and the range for a person, headless. Recorded sessions of the earlier implementation replay through it call by call, on the test courses and on a consumer's real courses.

- **The console.** `Console` builds the address and the swing, plays and watches the stroke, and shows the HUD's numbers, the hole's numbers and card, and the last stroke's report. It answers the hole's rulings with the relief menu, the cursor and the drop. The range plays on the same stroke loop (ADR 0015).
- **The caddie's shot plan.** The caddie reads the lie, gives a line of advice and keeps a yardage chart. He plans each stroke through the physics at every level: lay-ups, the aim off for a crosswind, the flyer from the rough, and splash shots and hack-outs from sand and heavy grass. The hole takes up his plan when the player arrives (ADR 0013).
- **Play.** A full swing goes along the ground at the ball and splashes out of sand. Putts use a tempo meter, the full-swing meter is sized as the earlier implementation's, and the hole follows its pitch marks and divot fills.
- **Batch players.** Sweeps play with batch players, kept separate from the calibration hands (ADR 0014).
- **`golf corpus`.** `traces/hole` and `traces/range` replay recorded sessions. A `[[trace_departure]]` rule compares a listed trace up to its first difference (ADR 0016). A stroke's first event is proven by replay at the earlier implementation's precision (ADR 0011), a plan's stroke is proven at its rest (ADR 0012), and a measured miss is pinned at golf-sim's own value (ADR 0010).
- **Reference fixtures.** Recorded again for sand play, the zone fix, one pitch mark a shot, the flyer plan and green landing.

## 0.2.3 (2026-11-30)

- **Physics 0.15.0: spin decays at a constant rate in flight.** Spin falls by 0.0278 per second, plus a canopy's loss, in place of a rate that grew with airspeed. The lift and drag law is unchanged. The physics reports each green landing's rollout and landing spin.
- **Validation.** A target can report some of its quantities without failing them; new aero and green-bounce sources use this for the rows the model misses, which stay findings to work on rather than wider bands.
- **Course bundles.** The reader accepts the bake 0.9.0 bundle, every holed ball drops to the cup's floor, and grass work grows with club speed.
- **Hole replays.** `Hole::act_seeded` continues a hole from a given rest, and the corpus checks each recorded stroke from its recorded rest.
- **`golf corpus`.** Every runner reads its fields fallibly and fails a malformed case without a panic. Easy hole plays, and the address views of Caddie plays, are refused by name until the reference's shot plan, caddie read and yardage chart are ported. More rounding differences are bounded per case, among them a turf impact's outgoing velocity and a turf point that flips on the arc's touch.
- **Reference fixtures.** Recorded again from the reference implementation for the new physics.

## 0.2.2 (2026-11-27)

- **Validation and reference fixtures.** One local data folder supplies validation targets with the `local` verdict and extra fixture cases. Target files declare their fit roles.
- **`golf corpus` on a consumer's real courses.** The runners reach every case. A case the core cannot rerun is refused with its reason and listed; a test's modified course copy is listed by revision and kept out of the 1% refusal cap, and a course entry that cannot be read counts toward it. A fixture recorded with earlier tunables departs by field for each later model change. Differences that come from the earlier implementation's single-precision rounding are bounded per case from that rounding (zones, crossings, rays, obstacles, the cup, the stance slope, the strike, carry and bunker launches), each with a synthetic test where a wrong core answer fails. A stroke departs as a precision difference only when a run-time check proves it, and a preview is checked from its recorded operand shots.
- **Rays.** The ray march finds the first crown entry, including at a cone's tip.
- **`golf sweep`.** A resume is refused only for a different format or model version, never for the release number alone, and a failed play becomes an error row.
- **Builds with Rust 1.94 again.**

## 0.2.1 (2026-11-27)

- **`golf corpus` checks every phase 1 layer.** `golf corpus check` and `golf corpus drift` run course, physics, world and stroke fixtures through the same runners as the tests, and `--course-dir` opens the course a fixture names, so a consumer can compare its own courses' fixtures.
- **Repro bundles and debugging.** Hole repro bundles with `golf replay`, `golf explain` and `golf scenario from-repro`, a `debugging` build profile, `just debug-replay <bundle>` and the debugging guide in `docs/how-to/debug.md`.
- **Stable fixtures.** Determinism digests and committed records no longer change with the release number.

## 0.2.0 (2026-11-27)

A stroke plays on a constant day, and a hole plays to the cup. The physics is version 0.11.0, checked against published measurements, and every layer was compared with the earlier implementation within its stated tolerance.

### What is in it

- **The physics.** Flight, ground contact, bounce, roll, the cup, the flagstick, club impact and the stroke integrator, with tunables fitted to measured data. Since the port, three model changes have landed, each scored before and after: the flagstick's rim response, cup capture on slopes, and green bounce across the iron range. A lift cap at high spin was tried and held, because no form passed the rule that a change may not make any target worse.
- **Validation.** `golf validate` prints the residuals against the measured targets, `golf score` compares two models, and `golf fit` drives the calibration script. The licence ledger lists every dataset.
- **The course and the world.** Course grids, obstacles, the legal map, the stance footprint, the constant-day world, lies and wear.
- **A stroke.** The address, the bag, the delivery, `golf stroke`, `golf course check`, stroke traces, `golf explain` and stroke repro bundles.
- **The swing.** The swing meter's judgment from stamped presses, exact swings, and the provisional `scratch` and `hcp15` skill profiles.
- **The rules and the hole.** Rulings, prompts, the provisional ball, relief, hole records (format 5), the caddie's advice and the HUD's numbers. `Hole` applies every decision through one function and replays its own records bit for bit.
- **The program.** `golf play` speaks a JSON-lines protocol (protocol 1, with `golf schema`), `golf replay` names the first entry that diverges, `golf batch` plays holes on parallel threads with the scripted golfer, `golf sweep` reports score distributions over profiles and seeds, and `golf scenario` checks scripted holes against expected results.

The downloads and their checksums are attached to the release, as for 0.1.0.

## 0.1.0 (2026-11-26)

This is a foundation release. It has no physics. The `golf` program cannot play a stroke, a hole or a round, and most of its commands report that they are not built yet. The Godot library builds but registers no classes.

The release publishes the base that the physics will stand on, and it proves that one build gives the same results on macOS, Linux and Windows.

### What is in it

- **The workspace.** The crates, the shared types, the clippy lints that reject platform maths, and a test that rejects `f32` outside the codecs. The crates build offline from a vendored copy, as `CONTRIBUTING.md` describes.
- **Maths.** Every transcendental goes through `fm`, which uses `libm` on the soft-float path on every platform (ADR 0002). The release also has Godot's vector operations, computed in Godot's order, and Godot's scalar maths built-ins.
- **Plane geometry.** Point in polygon, nearest point, segment crossing, and the union of cell runs.
- **Seeds.** Seed derivation and deterministic random streams.
- **The course-file reader.** Godot's zstd block container, the course manifest, the Variant codec, and course bundle checks. A synthetic test course is in `testdata/courses/test-course/`.
- **The determinism suite.** A layered suite that stores a digest for each result. The release workflow runs it on all three platforms and fails when any digest differs. `golf corpus check` and `golf corpus drift` compare a recorded fixture against the tolerance table.
- **Logging.** `golf --log FILE` writes JSON log events, and `--log-level` sets the most verbose level.
- **Traces.** The stroke phases, probes and simulation spans that later releases record for each stroke.
- **The release workflow.** A pushed `v*` tag builds, tests and compares digests on the three platforms, then attaches the files below to the GitHub release.

### Downloads

| File | Platform |
| --- | --- |
| `golf-macos`, `libgolf_sim_godot-macos.dylib` | macOS, Apple silicon (`aarch64-apple-darwin`) |
| `golf-linux`, `libgolf_sim_godot-linux.so` | Linux x86_64, glibc 2.28 or later |
| `golf-windows.exe`, `golf_sim_godot-windows.dll` | Windows x86_64 (MSVC) |
| `SHA256SUMS` | The SHA-256 checksum of each file |

The macOS files are not signed or notarized.
