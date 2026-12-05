# 0022. A precision departure lists the shot itself

- Status: Accepted
- Date: 2026-12-05

## Context

A precision departure (ADRs 0011 and 0018) lists the shots whose one-step proof holds. It listed each shot by the SHA-256 of its case id. A physics case id ends in the shot's index in its test, after the suite and the test (and in the local data, the call). The reference later changed three test suites, and each change added or removed shots. The index of every shot after a change moved. 68 listings then named other shots and failed as having no over-bound checkpoint. The shots they meant failed as unlisted, among 112 over-bound shots in those suites. No physics had changed.

## Decision

- A listing names the shot by the SHA-256 of three parts: its case id without a trailing all-digit segment (the index), its call, and its input as Godot's binary encoding writes it. The table's field is `shots_sha256`.
- `golf corpus precision` writes these keys. `golf corpus check` matches by them. The rebuild counts copies of a shot by them, so every copy of a shot, in one recording or several, must prove it.
- The table was keyed again with no proof run. Each listed id was found in the public fixtures or the local store, and the case's new key replaced its old one.

## Alternatives considered

- **Name the reference's physics cases by a hash of their input.** This would also stop the index moving. But it changes the ids of every layer that the reference's recording shim writes, so every fixture would need recording again. golf-sim would still depend on how the reference names its cases.
- **Key by the input alone.** Then a shot that two tests play the same way would share one listing, and a test removed from the reference would leave its listing behind under another test's name.

## Consequences

- A test that gains or loses shots leaves the listings of its other shots alone. Only a changed shot loses its listing, and a changed shot needs a new proof.
- A shot whose input changes for another reason, such as a new course revision, also loses its listing. The next `golf corpus precision` run lists it again if the proof still holds.
- The key assumes that the test, the call and the input fix the outcome. Some recorded shots break that assumption: shots on a generated day, whose sampler state is not in the input, share a key with different outputs (32 such cases in the local physics/strokes data and 54 in physics/facade, none listed). This fails closed, because a key is listed only when every copy proves it.
- A lab case id keeps its scenario's number before the label. Inserting a scenario earlier in a lab's list still moves the keys of the scenarios after it.
- A listing whose shot changed matches no case and is silently ignored. The changed shot still fails as unlisted.
- The key reads the input bytes, so a malformed input gets its own key. A test that lists a malformed shot must list it by that key.
