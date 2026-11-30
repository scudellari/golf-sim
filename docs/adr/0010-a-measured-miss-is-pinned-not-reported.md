# 0010. A measured miss is pinned at golf-sim's own value, not reported only

- Status: Accepted
- Date: 2026-11-30

## Context

A validation quantity passes inside its source's stated spread, or within its earlier prediction's residual. A quantity with neither is reported and never fails. When a new source arrived, the rows the model missed were listed in `reported_only`, so they kept the source's spread for the score but could not fail. In the public targets that list held 153 rows: lift and drag of two aero sources, and the first bounce on a firm green. The model produces every one of them. Nothing stopped those rows from drifting further from the measurement.

## Decision

- Each reported-only row falls into one of three cases.
  - **The model produces it inside the source's spread.** It gates on the spread.
  - **The model produces it outside the spread.** It is a known miss. Its earlier prediction is golf-sim's current value, labelled `via: golf-sim`, so the row passes at today's residual and fails if it drifts further. The target's other quantities get golf-sim's values too, since an earlier prediction is a whole run; each lies inside its symmetric source band, so its gate loosens by no more than the allowance. The ledger's `use` text names the model gap in words.
  - **The model cannot produce it, or the source states no uncertainty.** It stays reported only, and the ledger says why.
- A known miss is pinned by golf-sim's own value. The earlier implementation's predictions never pin one.
- For a quantity with no tolerance, the source is read for an uncertainty it states itself before the row is left reported only.

At this decision no public reported-only row fell in the first case. 153 became known misses. 157 stayed reported only, because their sources state no measurement uncertainty for them.

## Alternatives considered

- **Keep misses reported only.** A row that cannot fail can get worse without notice.
- **Widen the band to the miss.** It hides the gap and changes the score's denominator.
- **Pin at the reference's prediction.** The check is against measured golf, not the earlier implementation ([ADR 0004](0004-checked-against-measured-golf-not-the-earlier-implementation-s-bits.md)).

## Consequences

- A flight-law or bounce change that moves a known miss further away fails validation. One that closes the gap passes.
- A deliberate change that moves a known miss further needs its earlier prediction refreshed, with the shift in the ledger.
- `reported_only` remains only for quantities the model cannot produce.
- `earlier` has two kinds, told apart by `via`: the earlier implementation's prediction (`production`, `fit model`), which bounds a port, and golf-sim's own (`golf-sim`), which pins a known miss.
