# 0009. Each recorded stroke is checked from its recorded rest

- Status: Accepted, amended by 0017 and below (2026-12-04)
- Date: 2026-11-30

## Context

The hole layer compares the core with the reference implementation's recorded holes. The records runner played each record as one chain: every stroke started from the core's own rest of the stroke before. The advice and observation runners played the same chain and checked each address on the way.

On the public test course every record passes that way. On real-course records supplied through the local data root, 21 of 95 Tour records failed. The reference keeps the ball's height, velocity and spin in single precision, and its rounding grows with the coordinates, which are several times larger on those courses. From the same start, 132 of 473 replayed strokes rest more than 1 mm from the recorded rest and 15 more than 1 cm. A few strokes later the start is off by several millimetres, and then a bounce, a roll or a putt at the cup's edge comes out differently. When each stroke starts from the recorded rest, 15 of the 21 records pass. Of the other six, five are strokes where a start moved by 2 mm moves the result as far as the recorded difference, and one is the core's own flagstick model. The advice and observation fixtures failed 38 and 47 cases in the same records, nearly all on ball positions that follow the drift.

## Decision

- `Hole::act_seeded(choice, rest)` plays a stroke as `act` does and returns the simulated result unchanged. The hole continues from `rest`: the settled lie, the rules transition, and the record entry's rest and lie take it in place of the simulated rest. It takes a `StrokeChoice`, so no decision can be seeded.
- The records runner plays every record stroke by stroke. Each stroke starts from the recorded rest of the stroke before. The stroke's result is compared as simulated, and its lie and ruling are compared as settled at the recorded rest, so a simulated rest within the position tolerance but across a boundary line passes. `golf corpus drift` reports the per-stroke differences the same way.
- A record from the public fixture is also replayed as one chain, as before, and that chained record must resume to the same bytes, rules, lie and clock. A case appended from the local data root is checked only stroke by stroke.
- The advice and observation runners start each stroke from its recorded rest. The advice runner tries each offered action on a copy of the hole, not on a resume of its record, so only the chained replay of a public record checks that it resumes.

## Alternatives considered

- **List the drifting records as case departures.** A departure says that a golf-sim change moved a case on purpose. Drift is not a change, and 15 departures would hide a real fault that lands in the same records.
- **Widen the position tolerance.** The drift grows with every stroke, so no fixed tolerance holds for a long hole, and a wider one also passes real faults.
- **Chained replay only.** Every check after the first few millimetres of drift tests the drift, not the port.

## Consequences

- A porting fault still fails, at the stroke where it shows, and the next stroke starts clean.
- The ill-conditioned strokes still fail. They need a precision answer, such as a bound proved by perturbing the start, and the flagstick case waits for playback that can support a comparison.
- A record played with seeded rests does not resume exactly, because it carries the recorded rests and not the simulated ones. Only the chained replay checks resume.
- The chained path keeps running on the public cases, so a fault that only shows over a whole hole still fails there.

## Amendment (2026-12-04): a consumer's cached recording is local data

A consumer checks its own real-course recordings with `golf corpus check` on the cached fixture itself, not through the local data root. Every case of that file was public to the runner, so its real-course records were also replayed as one chain. On a consumer's course at a new revision, 17 of 285 cached records failed that way. 15 of them pass stroke by stroke. Each of the 15 starts its failing stroke 0.04 mm to 41 mm from the recorded rest, 1 to 1006 single-precision steps, and that start alone reproduces its difference: rests 3 cm to 6.58 m away, two other rest surfaces, and one putt that the chain holes. That is the drift this ADR describes. The other two fail from the recorded rest; see the amendment of [ADR 0016](0016-a-trace-is-compared-up-to-its-listed-difference.md).

- `golf corpus check --local` checks every case of the fixture as a case of the local data root, so its hole records are checked stroke by stroke only. A consumer passes it for the fixtures its cache holds. `golf corpus drift` already replays each record from its recorded rests, so it takes no flag.
- A consumer that forgets the flag sees the chain's failures, so the mistake is loud, not silent.
- Without the flag nothing changes: the public cases are still replayed as one chain too.
- Two alternatives lost. Pointing `GOLF_SIM_LOCAL_DATA` at a staged ledger needs a `LICENCES.toml`, the matching public fixture and its courses for every key a consumer checks. Treating every case on a course outside the public fixtures as local ties the check to a list of public courses. The consumer knows its cache holds real-course data, so it says so.
