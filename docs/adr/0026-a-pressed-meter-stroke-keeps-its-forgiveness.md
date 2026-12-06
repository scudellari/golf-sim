# 0026. A pressed meter stroke keeps its forgiveness

- Status: Accepted
- Date: 2026-12-06

## Context

- The reference's live meter is judged at the forgiveness of the session's swing setup: Casual, Club or Championship. With no setup, the forgiveness follows the information level: Championship at Tour and Club at the other levels. The reference records the meter's execution, the judged result, so its replay never judges the presses again.
- The core judged every meter swing at the level's forgiveness, and ignored the setup. Its console records a pressed meter stroke as its presses, and a resumed hole judges them again from the record's settings. The judged execution must then match the one the stroke played.
- The setup is heard in every phase, so it can change during a hole. A forgiveness kept once per record would not cover a stroke after the change.

## Decision

- **The meter is judged at the setup's forgiveness.** On the range and on a hole, a meter swing's windows come from the session's swing setup, or with no setup from the forgiveness of the player's information level at that swing.
- **A pressed stroke's entry names its forgiveness when it differs from the record's level.** The entry's `swing` gains `"forgiveness"`, the forgiveness's name, only then. A resumed hole judges the presses at that forgiveness, and at the record's level without the key.
- Every record a build wrote before keeps its bytes and its replay, because no such stroke differs from the record's level.

## Alternatives considered

- **Record the execution, as the reference does.** The replay would stop judging the presses, so it would no longer check the meter's port on every resumed stroke.
- **Keep the setup once in the record, as the reference's format 5 keeps `swing_setup`.** A setup changed during the hole would leave later strokes judged at the wrong forgiveness on replay.
- **A play setting for the meter's forgiveness.** The forgiveness belongs to the swing setup, which every style reads, not to the play settings.

## Consequences

- A host that sets a forgiveness gets the meter it chose on every hole and on the range.
- A record with the new key usually does not replay on an earlier build, which judges the presses at the record's level and refuses any stroke whose judged execution then differs.
- Porting the reference's record-level `swing_setup` stays open. It would describe the hole's first setup only.
