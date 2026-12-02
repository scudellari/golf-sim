# 0014. Batch players are separate from the calibration hands

- Status: Accepted
- Date: 2026-12-02

## Context

The `scratch` and `hcp15` skill profiles have two jobs. The reference's swing styles define their solid and pure targets on these hands, on a level 7-iron at each forgiveness level. Balance sweeps also play them as the golfers whose scores judge a course.

Since the full-swing meter takes the reference's windows (6.6 ms half-width at Club, a floor of 40% of it, and a 10% pure zone), the two jobs no longer agree. A course's slopes and rough narrow the window: on one consumer course its median half-width is 5.8 ms off the tee, 4.7 ms from the fairway and 3.8 ms from the rough. With a 15 ms timing spread, `hcp15` times 15% to 23% of his full swings inside it, and scores about 100 on a par of 71, against 88 to 89 for published 15-handicap players. Strike spread, aim error, putt misreads and club choice each move him by less than 4 strokes, and all of them make him worse. Only a narrower timing spread closes the gap. The calibration hands' spreads cannot change without moving every swing style's targets.

## Decision

- `golf`'s profiles come in two sets. `scratch` and `hcp15` stay the calibration hands, unchanged. `player_scratch` and `player_hcp15` model real players of that handicap, fitted to published round statistics (score against par, greens in regulation, fairways, putts and penalties) on seeds 1 to 200 of a consumer course.
- `player_scratch` has the scratch hands and a 2 degree standard deviation of aim error off the line the batch golfer chooses, drawn per stroke from the hole's seed. Putts aim as read.
- `player_hcp15` has the hcp15 hands with a 10 ms timing spread and a 10 mm strike spread on each axis, and aims true. His timing and strike already spread his drives about 7 degrees, against 6.4 degrees measured for players who score 84 to 97, so an aim error would count that spread twice.
- `golf sweep` plays the two players by default. `golf batch --profile` takes any of the four.
- The new names change `golf play`'s schema, so its protocol is now version 3.

## Alternatives considered

- **Narrow `hcp15`'s timing spread.** It fits the round statistics, but it moves the green and pure rates on which every swing style is calibrated.
- **Soften the miss past the window, or ease the stance-slope difficulty.** Either changes the game for every player, not only the batch golfer.
- **Rename the calibration hands to `hands_scratch` and `hands_hcp15`.** It would change every record and fixture that names them, for no change in play.
- **A wider power-press spread for `player_hcp15`.** At 1.5 and 2 times the hcp15 spread it costs him 2 and 4 more putts a round, because the putter uses the same press.

## Consequences

- A balance sweep's default report changes, and comparisons with earlier sweeps need `--profiles scratch,hcp15`.
- On seeds 1 to 200 of that course, `player_scratch` scores 71.9 with 11.4 greens, 7.5 of 13 fairways and 29.9 putts. Seeds 201 to 400 give 73.3, 10.5, 6.5 and 29.4, so a 200-seed sweep moves by about a stroke and half a green with the seeds. `player_hcp15` scores 89.7 with 5.9 greens, 6.2 fairways and 34.7 putts.
- `player_hcp15` hits one to two greens a round more than published 15-handicap players at the same score. His approaches finish about 1.5 times as far from the hole and he gets up and down 18% of the time against 21% to 34%, so matching his score needs more greens.
- Both players take fewer penalties than published: 0.03 and 0.28 a round, against about 0.6 and 2.5. Penalties depend on a course's hazards more than on the hands.
- A consumer that plays the same golfer outside golf-sim copies the player's values from `ProfileName`.
