# 0023. Every green keeps a wedge's backspin, at any firmness

- Status: Accepted
- Date: 2026-12-05

## Context

- A host drew the core's shots and found that wedges and irons could not check on a green. A 74 m lob wedge at 7,800 rpm ran 12.8 m after it landed.
- Physics 0.11.0 fitted a loaded iron landing on a green to the measured impacts: SPIN07's championship green, Haake's slipping green and R04's sand wedges. It used that fit only on a slipping green, and `bounce::impact` took the class from the sampled firmness: rolling at 0.5 and slipping from 0.8, through `smoothstep(0.5, 0.8, firmness)`.
- An ordinary generated day has a firmness of 0.5 to 0.62. Its greens took the rolling response, which comes from Haake's two rows on a rolling green and sends a wedge out of its first bounce with topspin.
- The firmness rule contradicts the data the fit was made from. Mapped by `green_firmness`, R04's six greens sit at firmness 0.20 to 0.73, mostly on the rolling side of the rule, and every one of them kept a sand wedge's backspin. Haake ties his two classes to how a green is built: free-draining greens with little Poa annua kept backspin, and poorly drained or Poa-heavy greens sent the ball out with topspin.

## Decision

- **Every green slips, at any firmness.** `bounce::impact` gives a green the slipping class. The firmness still moves the response inside the slipping fit, as R04's trend of speed and angle with stiffness requires.
- **The rolling response stays for a rolling green.** It is reached only through an explicit class, `impact_with_green_class` or `impact_with_slipping`, which the tests use for Haake's rows. No course declares a rolling green, so the course format gains no field for it.
- **Physics 0.16.0.** The reference takes the same rule in its own physics version, and the fixtures are recorded again at it.

## Alternatives considered

- **Keep the firmness rule and firm the greens.** A firmness of 0.8 every day would move the roll of every putt and chip, and R04's soft greens show that firmness does not decide the class.
- **Add a green class to the course.** It would let a course carry rolling greens. No course has them, and the course reader and the fixtures would change for a value nothing reads.
- **Change the impulse so that friction cannot reverse the slip.** Haake's own rolling rows reverse it, and the rolling response matches them.

## Consequences

- On a flat green at firmness 0.5, a tour 9-iron, pitching wedge and sand wedge now spin back after they land, and a 5-iron runs about 5 m instead of 20 m.
- A landing that meets the ground at under about 8 m/s, such as a short chip, and every second bounce, still take the base law fitted to Haake's rolling rows, because the slipping fit is gated on a loaded landing. No dataset covers such a chip.
- The sign of the spin is now right, and its size is not. At each R04 site's own firmness the sand wedge leaves with 4,300 to 4,800 rpm of backspin against 2,200 to 4,300 measured, so the spin-back is probably too long. A refit of the spin across R04's sites is a follow-up.
- The measured checks follow the classes. SPIN07's landings are checked at its championship greens' nominal firmness of 1.0, in the stroke test as in the model check. Haake's two rows on a rolling green keep their short launch, and their landing takes the rolling class. A stroke cannot reach that class, so the stroke test leaves them to the model check.
- SPIN07D's bounce-and-roll rows stay a known miss (ADR 0010), and their earlier predictions are refreshed. The first bounce moves 0.16 to 0.33 yd longer, closer to the measured one. The total moves up to 2.33 yd shorter, because the kept spin is too large, and 7 of its 20 rows now fall outside the 2 sd band. The ledger records the shift.
