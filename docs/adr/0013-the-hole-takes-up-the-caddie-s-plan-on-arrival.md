# 0013. The hole takes up the caddie's plan on arrival

- Status: Accepted
- Date: 2026-12-01

## Context

The reference implementation has three information levels. At Easy its caddie plans each stroke through the physics. At Caddie he plans from his read and the player's yardage chart. Tour has no caddie. When the golfer reaches the ball, the reference's session asks for a plan to the cup along the first aim, and takes up its club, its setup with the swing-length mark, and for a hack-out the line to the ground it goes to. A stroke played again from where the last one was keeps that stroke and gets no plan. The views at address then show the plan's club and setup.

golf-sim had two modes, Caddie and Tour. Its advice picked a club by a carry-table search that the reference no longer uses, and its views read the legacy Caddie mode. [ADR 0008](0008-an-unported-reference-area-is-a-counted-refusal.md) therefore refused every Easy play, and the address views of every Caddie play, as unported. golf-sim-stroke now has the reference's planner, its caddie read and its yardage chart.

## Decision

- `Mode` gains `Easy`. A record keeps writing Caddie and Tour as `info_mode` 0 and 1, so their bytes do not change, and writes Easy as the reference's `info_level` 0, because the reference reads an `info_mode` it does not know as Caddie. Records and profiles read `info_level` in the reference's order, Easy, Caddie, Tour, before `info_mode`.
- At Easy and Caddie, the hole plans to the cup along the first aim each time the golfer arrives at a ball in play: as the hole starts, and after every entry, replayed ones included, so a resumed hole holds what live play held. Easy plans through the physics and Caddie through the read and the chart. A hack-out is played along the line to its ground and read to it. `Hole::plan` returns the plan in hand, and `Hole::plan_to` plans to a point the player picks, along the line to it, with no choice of a hack-out's ground.
- A stroke played again from the same spot holds the club and setup it replays, and keeps the plan made there, as the reference keeps its plan while the ball has not moved.
- The hole keeps the club and setup its stock carry was last read for, and from what lie, as the reference reads it again only when the club or the setup changes.
- The hole keeps the Caddie level's yardage chart. A chart row is a pure function of its club and setup, so the chart saves work and changes no plan.
- `Hole::advice` reports the plan's club. Without a plan, the golfer keeps the last club, or takes the putter on the green and the driver on the tee of a long hole. The carry-table search is deleted.
- The views at address follow the reference's three levels. Easy shows the nominal stroke's plays-like distance, its carry and its roll. Caddie shows the caddie's read when it moves the distance. Both show the rise to the flag, the air temperature and the green's slopes.
- The two unported reasons and the unported refusal kind are deleted. The hole fixtures compare every case at every level.
- The view's `displayed_plays_like_yd` becomes `shown_plays_like_m`, and `nominal_carry` and `nominal_roll` are Easy's only, so `golf play`'s protocol is now version 2.

## Alternatives considered

- **Plan on demand when the advice or a view is read.** The plan is a pure function of the hole at address, but the hole has to hold the plan that `plan_to` asked for, the plan a stroke played again keeps, and the stock read that a take-up changes.
- **Plan only at the end of a resume, as the reference does.** The stock read after a replayed stroke depends on the plan taken up before it, so a resume would not hold what live play held.
- **Keep the carry-table search for Caddie.** ADR 0008's amendment found its clubs differed in 5 of 61 recorded Caddie addresses and its views in all 61, and it reads none of the planner's rules for heavy grass, sand and chips.
- **Write Easy as `info_mode` 2.** It is the next code, but the reference reads it as Caddie without a warning.
- **Write every level as `info_level`.** It would change the bytes of every Caddie and Tour record the core writes.
- **Keep the legacy views beside the new levels.** Nothing the reference records reads them.

## Consequences

- Every Easy and Caddie case in `hole/advice`, `hole/observe` and `records/holes` is compared. Publicly that is 179 address cases in each address fixture and 45 records; on a consumer's real course, 1,542 address cases in each, which all pass.
- A hole at Easy plays the planner's strokes at each address, a resume included, which costs time in a batch of many holes. The batch policy that swings on the plan's mark is the next unit.
- After a whiff, the reference plans again along the aim in hand, without choosing a hack-out's ground when the golfer had turned to one. The core plans along the first aim. No recorded play shows the difference.
- A recording with a different number of plays at a level no longer moves any pin. The address fixtures' tests require cases at all three levels, and every hole fixture's test requires that none is refused.
