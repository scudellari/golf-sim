# 0007. One bake version, the one the reference baker writes

- Status: Accepted
- Date: 2026-11-29

## Context

A course bundle names the version of the baker that wrote it, in `manifest.json` and in the payload. The core's reader accepted exactly bake 0.6.0. The course baker has since moved to 0.9.0 in three steps, with the format version still 1:

- 0.7.0 shapes each tee as a level, squared pad on even banks. Only the ground changes.
- 0.8.0 places the stakes and painted lines of every penalty area and out-of-bounds region in the bake, as a new `markings` list.
- 0.9.0 carries hand-framed tee cameras into each hole, as a new `cameras` entry, and gives a tee an optional `target`.

The keys the core reads keep their names and types. The new keys are view data that the core does not read, and the reader ignores them as it ignores the other view keys. Every recorded layer that reads the test course matches when the reader accepts a 0.9.0 bundle. The one exception is the reference's Easy hole plays, which the core refuses until it ports the physics shot plan ([ADR 0008](0008-an-unported-reference-area-is-a-counted-refusal.md)).

The reference implementation refuses a bundle from any other baker version, so a consumer bakes again whenever the baker changes. A record names the revision of the course it was played on, so it replays only against that exact bundle.

## Decision

- The reader accepts bake 0.9.0 and no other version.
- The test course in `testdata/courses/test-course/` is the 0.9.0 bake, revision `7fafefcd`. The 0.6.0 test course, revision `82b40c2b`, is retired, and the fixtures, records and repro bundles that named it are recorded again against the new one.
- When the baker's version changes, the reader moves to the new version in the same change that brings the new test course.

## Alternatives considered

- **A range of bake versions, 0.6.0 to 0.9.0.** No consumer keeps a 0.6.0 bundle that it cannot bake again, and the reference implementation already refuses one. A range would also need a second test course to prove both ends, and every fixture that names a course would have to be recorded twice.
- **No version check.** A future bake could change a key the core reads, and the reader would then misread it without a clear error.

## Consequences

- A bundle from an older or newer baker fails to open, with the version it has and the one the core expects.
- Each change of the bake version costs one new test course and one recording of the layers that read it.
