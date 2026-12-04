# 0020. A round patch's turn is not compared

- Status: Accepted
- Date: 2026-12-04

## Context

The ground under repair pass marks a wet hollow with an ellipse that covers its cells: a centre, two radii and a turn, `0.5 * atan2(2xz, xx - zz)` of the cells' second moments. The outline is 16 points that start on the long axis, so the turn moves every point.

The earlier implementation sums the centre in a single-precision vector, and golf-sim sums it in double precision. Of 312 low spots that are large enough to mark, on the test courses and on a consumer's real courses, 126 centres differ by up to 6.75 single-precision steps of their coordinates. The turn then rests on that rounding in two cases.

- **A round patch.** When the two axes are equal, the turn is the angle of a rounding error. 8 of the 312 spots have equal axes, and a review probe of round disks at course coordinates gave turns up to pi/2 apart.
- **An axis along z.** When `xz` is zero and `xx < zz`, the sign of the rounding picks a turn of pi/2 or -pi/2. That is the same ellipse after a half turn, but its points start at the other end. 4 of the 312 spots differ this way.

Copying the earlier implementation's single-precision sum would match these turns, but only by reproducing its rounding.

## Decision

- golf-sim sums the covering ellipse's centre and moments in double precision. It forms the radii and the outline's points in single precision, as the earlier implementation's vectors do.
- `generator/passes-c` compares a marked area's outline by its shape. The outline's points are turned back by the turn of their first point. The turn is compared as the direction of twice its angle, so a half turn changes nothing.
- A patch is round when the outline's two radii, measured from its centre to its first point and to its fifth, differ by at most 8 single-precision steps of the centre's coordinates. That is 1.9 mm at 2 km. A round patch's turn is not compared.
- The centre is held to 8 single-precision steps. The shape's points are held to 2 mm, and the direction of twice the turn to 2e-3, about 1e-3 rad of turn.
- The pass finds an area it marked earlier in the day by a centre within 1 cm, where the earlier implementation compares centres exactly. A check of one pass reads the earlier implementation's marked areas, whose centres differ from golf-sim's by a few single-precision steps. Distinct spots lie at least a cell apart.

## Alternatives considered

- **Copy the single-precision sum.** The turn would match, but only by reproducing a rounding error, and golf-sim's own days would then carry that error.
- **Compare the outline point by point.** That fails every round patch and every half turn, although the ground marked is the same.
- **Change the earlier implementation to sum in double precision and record again.** That changes the reference's days to fix a comparison, and older recordings would still differ.

## Consequences

- The thresholds come from the 312 low spots, not from recorded pass runs. No recorded run, public or private, marks a round patch or a half turn, so neither exemption has been exercised. In the runs that are recorded, the largest centre difference is 0.57 steps.
- In the 312 spots, the axes are either equal or at least 0.088 m apart. Away from round, twice the turn differs by at most 1.4e-7.
- The turn's error is about the square of the centre's error over twice the spread. So the smallest gap between the radii at which the turn holds is about 0.85 mm at 2 km, about half the 1.9 mm threshold.
- The 8-step bound on the centre is measured, not proven. The single-precision sum's error can grow to about half a step for each cell, and a 500 m² hollow has about 125 cells.
- The 2 mm bound on the shape allows for future data at course scale, where single-precision noise is about 1.2e-4 m for each coordinate. The recorded runs pass at no tolerance at all.
- A digest of every day with a marked hollow differs from the earlier implementation's, because its centre does, so `generator/rounds` will list or fail those days. For a round patch the outlines differ point by point by up to r√2. As ground covered they differ by at most r(1 - cos(pi/16)), about 2% of the radius, so the check of a pin inside a marked area can decide differently only in that sliver at the edge.
- The public test course's traced days mark no ground and hold no standing water. Only a consumer's real-course runs check those outlines until a wetter test day is recorded.
