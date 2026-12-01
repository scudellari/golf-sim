# 0012. A plan's stroke is proven at its rest

- Status: Accepted
- Date: 2026-11-30

## Context

The `stroke/plan` fixture records, for each stroke a plan played, only where the stroke landed and came to rest along its aim. It records no flight, so the proof of [ADR 0011](0011-a-stroke-s-first-event-is-replayed-at-the-reference-s-precision.md) has no recorded event to match. On a consumer's real course, 7 recorded cases of 5 plans failed because one stroke rested more than the stroke layer's 0.05 m from the reference's. Every choice the plans made was the same.

- In 2 plans, 3 strokes met a tree trunk first, 0.035 and 0.073 s after launch, and rested 0.065, 0.474 and 0.979 m from the reference. Flown to the trunk contact with single-precision vectors, as the reference computes, and on in golf-sim, they rest 0.0005, 0.0004 and 0.0027 m from it.
- In the other 3 plans the gap starts at the strike. The reference keeps the course height, 90 to 340 m, in the single-precision frame of its club-ball contact, so its contact height carries up to 1.5e-5 m of rounding. That moves its ball speed by 1.3e-4 to 3.8e-4 of itself, inside the strike rounding bound the stroke layer already accepts. With that frame at height zero, the reference's launch matches golf-sim's to 4e-6. Flown from the reference's own launch, golf-sim rests within 0.001 m of the reference. A first-event replay cannot prove these, because it starts from golf-sim's launch.

## Decision

- A stroke that both plans played alike, before their first different choice, and that rests more than 0.05 m from the reference's stroke, gets a run-time proof.
  - The stroke played again from the plan's lie along its aim must rest where the planner's stroke rested, to the bit.
  - Its flight is replayed to its first event, the apex or a trunk contact, in double precision and in the reference's precision, and golf-sim flies each on from there. The double-precision replay must give golf-sim's own event to the bit, as in ADR 0011.
  - The stroke's rest moved by the difference of the two split flights must lie within 0.05 m of the reference's rest. The restart at the event moves both splits alike, so the difference is the reference's rounding before the event.
- A proven stroke departs with its moved rest and landing, and the plan that took it departs with them. On the 3 trunk strokes, golf-sim's own flight restarted at the event rests where it did without the restart.

## Alternatives considered

- **Match the first event to the bit, as ADR 0011 does.** The fixture has no event to match.
- **A wider bound for plan strokes.** It would also pass a stroke whose launch is wrong.
- **List the 2 plans as departures without a proof.** That leaves a port error and rounding looking the same.

## Consequences

- The proof is weaker than ADR 0011's. It holds a stroke to the stroke layer's own 0.05 m rest bound after the rounding before the first event is taken out. A launch error that moves the rest by more than that still fails.
- The proof changes no choice. Plans still match choice for choice, and a different plan still has to come out of the planner fed the reference's strokes. Recorded plans changed to another club, a rest 0.1 m farther for the proven stroke or the plan, or a shorter swing on a stroke all fail.
- A stroke the planner played elsewhere, along a turned aim or on the level ground of a sand yardage, is refused, unless replaying it from the plan's lie gives its rest to the bit. Only a world that is symmetric under that change can do that.
- A stroke whose flight meets the ground, a canopy or a solid other than a trunk before the apex, such as a putt, gets no proof.
- The 3 plans whose gap starts at the strike still fail. Their proof needs the reference's strike replayed at its precision.

## Amendment (2026-11-30): the reference's strike

The reference now builds its club-ball contact frame at the ball, so a strike gives the same launch at any course height. Recorded again, the consumer's real course has 305 plan cases and none fails; 2 plans depart by the proof above. The 3 plans whose gap started at the strike were recorded on the old frame, and their lies are no longer played. The strike rounding bound no longer allows for the course height.
