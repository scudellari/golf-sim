# 0025. A relief extent is proved at the reference's precision

- Status: Accepted
- Date: 2026-12-05

## Context

`complete_relief.extent_limit` is the largest distance from the relief's origin to a point of the condition's outline, moved by a stance offset. On a consumer's real course, a reference test that supplies relief from generated conditions recorded extents that lay 51 to 130 single-precision steps from the core's, past the relief layer's 8.

The reference computes `(point - offset).distance_to(origin)` on single-precision engine vectors. That test's origin lies some 900 m and 600 m from the course's origin, where one single-precision step is 6e-5 m. So `point - offset` rounds by up to 3e-5 m before the origin is subtracted, and a distance of about 2 m keeps that error. With no offset the move is exact, and those cases pass. The core computes the same expression in double precision.

Replayed on single-precision vectors, each difference rounded and the distance measured as the engine measures it, every extent of that test gives the recorded output to the bit, the failing ones included.

## Decision

- When an `extent_limit` case's output differs from the core's, the check replays the extent at the reference's precision. If the replay gives the recorded output to the bit, the case is proved and passes.
- The replay mirrors the core's expression, operation for operation, with each vector difference and the distance rounded to single precision.
- A case whose recorded output the replay does not give keeps the ordinary check against the relief layer's bound.

## Alternatives considered

- **A wider bound for relief extents.** It would also pass a port error of the same size.
- **Compute the extent in single precision in the core.** The core computes in double precision everywhere outside its codecs, and a consumer far from its origin would get the reference's rounding as its rule.
- **List the cases as departures.** A listing names cases, not why they differ, and a port error would look the same.

## Consequences

- The replay mirrors `relief::extent_limit`. A change to it must change the replay, or the proof stops giving the recorded output and the cases fail again.
- The proof needs no ledger: it holds or fails from the case alone, on public and local data alike.
