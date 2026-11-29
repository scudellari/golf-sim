# 0008. An unported part of the reference is a counted refusal

- Status: Accepted
- Date: 2026-11-29

## Context

The corpus check runs every recorded case through the core. A case the core cannot run is refused with a reason, and a fixture fails when its refusals pass 1% of its cases. Refusals on a modified copy of a course already do not count against that limit.

The reference implementation now plays its recorded holes at the Easy and Tour information levels. An Easy hole plans each shot with the reference's physics shot plan, and the core has not ported that plan. The core refuses every Easy case by name: 50 of the 117 cases in `hole/advice` and in `hole/observe`, and 15 of the 30 in `records/holes`. Those shares are far above 1%, so every hole check failed although each Tour case matched.

## Decision

- A runner may refuse a case as unported, with a reason that names the missing part of the reference. The only such reason is the Easy one: "Easy requires the unported physics shot plan".
- An unported refusal is listed with its case, counted per reason in the report, and does not count against the 1% limit. Every other refusal still counts.
- The tests of each hole fixture pin the number of unported refusals and require that each one gives that reason. Every Tour case is compared as before.
- No case departure is listed and no fixture row is dropped for Easy.

## Alternatives considered

- **Case departures for each Easy case.** A departure says that a golf-sim change moved a case on purpose. Easy is not a change; it is work that has not been done, and 115 departures would hide that.
- **Leave the Easy rows out of the fixtures.** The recording would no longer match the reference's output, and porting the shot plan would need a new recording before it could be checked.
- **Raise the refusal limit for the hole fixtures.** A higher limit would also let other refusals pass without notice.

## Consequences

- The hole checks compare every Tour case, and the reports say how many Easy cases wait for the shot plan.
- The pins fail when the shot plan is ported or when the recording changes its number of Easy plays. The change that ports the plan removes the refusal and compares the Easy cases.
- The core's Caddie level has no recorded hole play in the public fixtures, because the reference records Easy and Tour.
