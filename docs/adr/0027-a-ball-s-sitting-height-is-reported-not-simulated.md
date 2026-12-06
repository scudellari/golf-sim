# 0027. A ball's sitting height is reported, not simulated

- Status: Accepted, amended below (2026-12-06)
- Date: 2026-12-06

## Context

- A lie says how far the bottom of the ball sits above the soil: 2 mm on a green, up to 30 mm in rough, the tee height on a tee, and below zero for a ball sitting down in sand or a divot. The strike starts the ball's centre that far plus its radius above the ground.
- The roll keeps the ball's centre one radius above the ground. So a putt's Impact event sat 2 to 4 mm above its RollStart event and its first sample at the same instant, and a ball at rest sat on the ground while its lie said it sat up in the grass.
- The view at address gave no height for a teed ball, so a host that draws the shot exactly as the core returns it drew the ball on the ground at address, 38 mm under the strike's Impact event.
- The hole rolls the lie at rest after the roll, from the attempt's seed. The physics cannot know it.

## Decision

- **The roll stays on the ground.** The physics keeps the ball's centre one radius above the ground through the roll and at rest.
- **A ball that starts on the ground is put on it before the strike's event.** A ball starts on the ground when it touches the ground and moves into it, or when it sits within the lie's support height of 8 mm and still moves along the ground once it leaves the lie. The Impact event, the first sample and the RollStart or touchdown of such a stroke share one position at t = 0, and the Impact event keeps the launch velocity. A lofted shot, a ball teed higher or sitting up in rough, and a drop start in the air and keep the lie's height. This is physics 0.16.1, as the reference's 0.13.2.
- **The views report the sitting height at both ends.** `AddressView::ball_sits_m` is the height the strike uses at address. `PlaybackView::rest_sits_m` is the sitting height of the lie the stroke's ball comes to rest in on a hole, and None unless the stroke ends at rest. A host eases the ball between these heights and the samples.

## Alternatives considered

- **The roll starts and rests at the lie's sitting height.** The reference built both designs behind a switch and counted the events each one moves on its scripted golfer's holes. Resting the roll at the lie's height moved at least 4,049 events, 1,233 samples and 2,674 rests, and it still cannot rest the ball at its lie's height, because the hole rolls the sit after the roll. The Impact after the snap moved 1,375 events, the Impact of each ball that starts on the ground, and nothing else.

## Consequences

- Only that event moves, by 2 to 4 mm on a putt. Every layer is recorded again at the reference's 0.13.2, and the bundles that store a played putt are made again.
- The hole layer's playback check lets a strike's launch event differ from the launch position in height only, by no more than a lie lifts or sinks the ball. A drop's must still equal it.

## Amendment, 2026-12-06: a ball on the green sits on the ground

- **Context.** A putt is struck from the ground, but `AddressView::ball_sits_m` said a ball on the green sat 2 mm up. A host that draws the ball at that height saw it drop 2 mm at a putt's impact.
- **Decision.** The views sit a ball that is not on a tee and sits at most 4 mm up, the height the lie holds fully (`SUPPORTED_LIE_HEIGHT_M`), on the ground. `BallLie::sits_m` gives the height for both fields. A putt from such a lie starts on the ground: the strike puts a ball there whenever its stroke rolls off the lie. The roll rests it on the ground, so the playback's rest and the next address agree.
- **What it costs.** Two strokes from such a lie still start at the lie's height. One is a lofted stroke. The other is a stroke that leaves the lie upward faster than the lie absorbs, about 0.24 m/s. A host sees that ball rise 2 to 4 mm at impact, where the stroke is fast. A ball sitting down in sand or a divot keeps its negative height.
- **Alternatives.** Keeping the 2 mm in the strike is the roll at the lie's height above, which moves thousands of events. Reporting 0 only with the putter in hand would make the ball's height change with the club, and the rest and the next address would disagree on every green.
