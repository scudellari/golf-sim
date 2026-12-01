# 0008. An unported part of the reference is a counted refusal

- Status: Superseded by [0013](0013-the-hole-takes-up-the-caddie-s-plan-on-arrival.md), except the amendment on a test's own sampler, which stands
- Date: 2026-11-29

## Context

The corpus check runs every recorded case through the core. A case the core cannot run is refused with a reason, and a fixture fails when its refusals pass 1% of its cases. Refusals on a modified copy of a course already do not count against that limit.

The reference implementation now plays its recorded holes at the Easy and Tour information levels. An Easy hole plans each shot with the reference's physics shot plan, and the core has not ported that plan. The core refuses every Easy case by name: 50 of the 117 cases in `hole/advice` and in `hole/observe`, and 15 of the 30 in `records/holes`. Those shares are far above 1%, so every hole check failed although each Tour case matched.

## Decision

- A runner may refuse a case as unported, with a reason that names the missing part of the reference. There are two such reasons:
  - "Easy requires the unported physics shot plan", for every Easy case.
  - "Caddie requires the unported caddie read and yardage chart", for the address cases of `hole/advice` and `hole/observe` played at information level 1, Caddie. The reference's Caddie advice and views read its caddie read and yardage chart. The strokes of those plays are exact swings, so `records/holes` and `rules/transitions` replay them and compare them as they do Tour. A record that names the earlier `info_mode` field keeps its Caddie, which reads neither.
- An unported refusal is listed with its case, counted per reason in the report, and does not count against the 1% limit. Every other refusal still counts.
- The tests of each hole fixture pin the number of unported refusals and require that each one gives that reason. Every Tour case is compared as before.
- No case departure is listed and no fixture row is dropped for Easy or Caddie.

## Alternatives considered

- **Case departures for each Easy case.** A departure says that a golf-sim change moved a case on purpose. Easy is not a change; it is work that has not been done, and 115 departures would hide that.
- **Leave the Easy rows out of the fixtures.** The recording would no longer match the reference's output, and porting the shot plan would need a new recording before it could be checked.
- **Raise the refusal limit for the hole fixtures.** A higher limit would also let other refusals pass without notice.

## Consequences

- The hole checks compare every Tour case, and the reports say how many Easy cases wait for the shot plan.
- The pins fail when the recording changes its number of Easy or Caddie plays. The refusals are keyed on the level, so porting a missing part changes nothing by itself: the change that ports the shot plan, or the caddie read and yardage chart, removes its refusal, and the pins move with it.

## Amendment (2026-11-30)

The reference now also records its holes at the Caddie level: 15 plays in `records/holes`, and 61 address cases each in `hole/advice` and `hole/observe`. Its Caddie advice and views come from the caddie read and the yardage chart, so all 61 of the core's views differ from them by whole clubs and metres. Only 5 of the 61 advice cases differ, each in its club; the other 56 agree by coincidence, not because the core reads what the reference reads, so they are refused with the views. The Caddie reason above was added for those address cases only. The 15 Caddie plays replay and pass in `records/holes`. The same recording has 51 Easy address cases in each address fixture, one more than before.

## Amendment (2026-11-30): a test's own sampler

Some reference tests record strokes in a world on an air or ground sampler they define for themselves, `test_sampler`. The core will never port a test double, so a case on one is refused and listed by its reason, and, like a test's modified course copy, it does not count against the 1% limit. It is not an unported refusal, because no later work will compare it. The `stroke/advise` fixture made the rule necessary: one such case in 89 passed the limit.
