# 0024. A clicked hinge is an option of Weighted Club

- Status: Accepted
- Date: 2026-12-05

## Context

Weighted Club's hinge is the left mouse button or the hold lane, held from address and let go on the way down. Some players cannot hold a button through a swing. A host asked to play the hinge as clicks. In the reference, a bare click is a press and a let-go at once, so it judges as a let-go at address: the earliest let-go there is. A click cannot stand for a hold without a change to the scheme.

## Decision

- Weighted Club takes the style option `click_hinge`, off by default. It is recorded on the tape with the style's other options.
- With the option on, a press let go within 250 ms, while the arm has turned back under 0.2 rad, is a bare click. It sets the hinge, and the hinge holds. The next press lets go at its own instant, and its release is ignored.
- Everything else plays as the reference does. A swing that holds the hinge, and every swing with the option off, gives the same bits as without the option.

## Alternatives considered

- **Toggle on every click.** A press that is a real hold would then set the hinge and need a second click to let go, so one style would read the same input two ways.
- **Leave it to the host.** A host could turn clicks into a held lane. But then the tape records presses the player never made, and a record would not show how the swing was played.

## Consequences

- A tape with the option replays only in golf-sim. The reference has no such option and judges its clicks as a let-go at once.
- The option's input is checked by tests, not by reference data: a clicked hinge plays as the hold from click to click, and without the option a bare click lets go at once.
