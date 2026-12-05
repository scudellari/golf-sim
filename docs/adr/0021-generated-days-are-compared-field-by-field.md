# 0021. Generated days are compared field by field

- Status: Accepted, amended below (2026-12-04)
- Date: 2026-12-04

## Context

A round's fingerprint is the SHA-256 of every layer's Variant bytes, and its digest adds the request, the generator version, the course revision and the analysis and physics versions. The earlier implementation records both for each seed of `generator/rounds`.

golf-sim's passes match the earlier implementation's within the generator's tolerance, not bit for bit. The calendar, weather pattern, history and timeline differ in the last place because golf-sim's maths library is not the earlier implementation's (`generator/passes-a`, 1e-12 relative), a divot's height is blended in double precision (`generator/passes-b`), and a wet hollow's covering ellipse is summed in double precision ([ADR 0020](0020-a-round-patch-s-turn-is-not-compared.md)). In a first recording of a consumer's courses and the lab hole, every one of the 965 rounds that generate had another fingerprint, while each traced day's layers matched the earlier implementation's within those bounds. A physics version of its own also enters each digest.

## Decision

- golf-sim's fingerprints and digests are its own. `generator/rounds` does not compare them.
- For every seed and custom request, `generator/rounds` holds whether the round generates, its error, the checks that failed on the way, its retries and its safe defaults to the earlier implementation's exactly.
- The earlier implementation records the full layers of every tenth seed, of each custom request, and of every day that marks a wet hollow. `generator/rounds` holds those days field by field and exactly, except where a pass's own bounds allow: the calendar, history, timeline and gusts to 1e-12 relative, a divot's height to 2 single-precision steps, a divot's bearing to 1e-15 rad as well, and a marked area's centre and outline by ADR 0020's rule. A day that differs in any other field fails, so a pin, a tee or a check that the centre moved would fail.
- Each round is generated on the earlier implementation's recorded analysis, restamped with this build's physics version, so the check is of the generator alone. `generator/analysis` checks the builder.

## Alternatives considered

- **Copy the earlier implementation's maths library and single-precision sums.** Matching every bit would tie golf-sim's days to another implementation's rounding, which has no lasting value once golf-sim is the game's simulation.
- **List each day whose fingerprint differs.** Almost every day would be listed, which hides everything else those days do, and the 1% bound on listed seeds would fail.
- **Record every day's layers.** A real course's day is about 500 KB, so 506 seeds of each course would put over 250 MB in the cache for the same coverage the sample gives.

## Consequences

- A recorded request's fingerprint names the earlier implementation's round, so `generate` refuses it. The runner clears it, and a record made on an exported day still plays on that exported day.
- A consumer's recording holds the layers of 330 days: a real course 152 (111 that mark a wet hollow), the lab hole 89 (41), the coastal test course 49 and the test course 40. 17 of the hollow days are also sampled. The public fixture holds 17 sampled days and no hollow. Every day passes, and no pin, tee, drop zone, check or hourly layer differs at all.
- Between the sampled seeds only the outcome is checked. A layer that drifts there is found only through a sampled day, a traced pass run or a check iteration.
- The divot bearing's absolute bound comes from one hollow day whose bearing is 1.04e-5 rad and differs by 5.6e-17, more than 1e-12 of its value. The bearing is the difference of two terms near a quarter turn, so this is their last place. The wear pass reads only the setup and the tees, which match exactly, so the hollow's centre does not move it. About 150 recorded bearings lie within 1e-3 of a full turn's wrap, where a last-place difference would show as a whole turn and fail.

## Amendment (2026-12-04): a public hollow and a public bisection

The coastal test course now has a dip in its first fairway and a third green tilted at 3.5%. The public fixture of `generator/rounds` holds 160 rounds and the layers of 17 days, one of which marks a wet hollow (the coastal course's seed 18). The public fixture of `generator/analysis` has three cups and two probes whose holding speed lies between the slowest and fastest speeds searched, so the bisection is checked without the local data. The hollow day's layers take part of the coastal course's share of the public bytes, so its public rounds fell from 40 to 30 and the total from 170 to 160. The hollow stays public only while seed 18 comes early enough to fit; the reference's recorder fails when the public days lose it. `a_public_wet_hollow_day_whose_centre_moved_fails` and `a_public_holding_probe_reaches_the_bisection_and_its_speed_is_held` fail if either goes.

On 2026-12-05 the third green's tilt fell to 1.5%, the steepest that the reference's course checks accept for its pins. Its back cup holds up to 4.36 m and two probes up to 4.03 m, so the bisection is still reached publicly, and the public rounds still number 160.
