# §966. Perspective from the picture's own lines

The other half of issue 630, and the backlog's "perspective fit
automatically from the picture's own lines, as darktable's rotate and
perspective does". §944 left it undone: Four lines takes two upright
lines and two level ones from a hand, and nothing found them.

## The decision

PERSPECTIVE gains an **Auto** button over the three guides. It finds
the picture's long straight edges, sorts them into those near upright
and those near level, finds where each family meets, and sets what the
guides would have set had those lines been traced:

- Both families meet at a point: the four-line solve of §944, which
  sets Angle, Vertical, Horizontal, and Shear.
- One family alone: that axis's pair solve of §75, which sets Angle
  and that axis's tilt; the other tilt and Shear are set to zero.
- Neither: nothing changes, and the status line says so and points at
  Four lines.

Every one of the four is set, from zero, whatever is in force. So the
answer depends on the picture and not on the sliders, and a second
press changes nothing: the lines are read on the develop before the
edit's geometry, as Auto level's are (§419). The stretch, the quarter
turns, and the mirror are kept; the quarter turns say which family
stands upright.

## Written here, not ported

darktable's rotate and perspective (`ashift`, by Ulrich Pegelow), and
RawTherapee's port of it, find lines with LSD and then fit their own
parameters (rotation, lens shift, shear) by a simplex search over how
true the lines come out. We already had both halves of something
simpler: an LSD-style segment detector (§419) and an exact solve from
two vanishing points (§944) in our own parameters. What was missing
was the vanishing points themselves, which is textbook geometry. A
port would have brought a second model of the keystone to keep in step
with ours. Nothing here is taken from either.

## The finder

`greycard_core::vanishing` takes the segments `horizon` finds (now
`shrunk_segments`, shared) and splits them into two families: within
30° of the picture's x axis, and within 30° of its y axis. For each:

- **Proposals.** Every pair of the 40 longest segments meets at a point
  (the cross product of their lines, homogeneous, so parallel lines
  meet at infinity with no special case). The point that the most
  segment length runs through wins. A segment runs through a point when
  the line from its middle toward the point is within the angle a pixel
  and a half makes across its length, held between 0.25° and 2°.
- **Refit.** The point is refit on the segments through it by least
  squares on the sine of the angle each one misses it by: the smallest
  eigenvector of `Σ wᵢ lᵢ lᵢᵀ`, each line weighed by its length over
  the square of its middle's distance to the point (iteratively
  reweighted, four rounds, then the segments through the new point
  again, three times). The sine is what a tilt is wrong by, wherever
  the point is, near or at infinity.
- **Refused.** A family has no point when the segments through it add
  to less than a quarter of the long edge, hold less than 60% of the
  family's length, or lie within 3% of the long edge of one line (one
  edge in pieces says nothing of where its family meets). Also when
  the point is inside the picture: no tilt in range puts it there, and
  lines radiating from something in the frame do. The 60% is what
  refuses a corner: two facades' courses split between two points.

## The shear is held to 5°

§944's shear is what squares up a facade that two tilts of a lens at a
fixed focal length leave a little off. From traced lines, a large one
is what the user asked for. From found lines it most often means the
level family is not square to the uprights where it stands (a roof's
slope, a stair's rail, a second facade that won the vote). Auto keeps
the four-line answer only while its shear is within 5°
(`AUTO_SHEAR`), and otherwise sets the uprights alone. The test is
level lines leaning 25°: the uprights' answer comes back, the
horizontal tilt and the shear at zero. (At 40° the four-line solve
gives a turn of 21° and a shear of 19°, both in range.)

The turn is held the same way, to 10° (`AUTO_ANGLE`): parallel lines
on a slant, a stair's rail or a roof's rafters, are taken for a family
as readily as a wall is, and would turn the picture by their slant.
Past it the four-line answer falls back to the uprights, and an answer
from one family is not set.

## In the window

The press reads the develop off the GPU the way Auto level does and
runs the finder on a thread of its own. The two share the flag that
lets one search run at a time, and the thread, read, and landing code
is now one generic `search` for both. The points come back on the
grid's pixels and go to the source's through the same map Auto level
uses for its line, taken as the affine map it is so a homogeneous
point (at infinity too) goes through it. A quarter turn the texture
lags by swaps which family runs along x.

## Not done

- No weight for where an edge is. A tree's trunk near the edge of the
  frame counts as an upright as much as a wall does.
- The stretch is not set. Four lines cannot say it (§944), and found
  lines cannot either.
- Lens distortion is whatever the develop already corrected; a
  barreled edge is a short segment or none.
- Not measured on real frames yet. The synthetic tests below are
  exact; how often a real facade's courses beat the 60% share, and
  whether 5° of shear is the right ceiling, wants a set of frames.

## Tests

In `vanishing.rs`: converging uprights and courses come back to within
0.05° of where they were drawn, as seen from across the frame; parallel
ones meet at infinity; a picture larger than the detector's grid is
read in its own pixels; one line, a corner's split courses, noise, and
a flat frame have no point; and the eigenvector. In `geometry.rs`:
under quarter turns, mirrors, and a stretch, points made from plane
lines give back the settings that made them, whatever is in force; the
uprights alone give the turn and the vertical; level lines that ask for
too much shear fall back to the uprights. In the window: a facade's
bars drawn through a turn of 2 and a vertical tilt of 12 set those to
within 0.3 and stand the uprights on one plane x; a second press adds
no history step; a blank frame sets nothing and says so.
