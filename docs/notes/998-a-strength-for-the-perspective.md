# §998. A strength for the perspective

A keystone taken out whole stands a tall building's sides exactly
upright, and that often reads as wrong: the eye expects a little
convergence looking up. Capture One's keystone has an Amount for this,
and DxO's ViewPoint a natural-looking ratio. Ours had only the tilts,
so keeping some lean meant guessing a smaller tilt by hand, and a
guide or Auto set the whole one again.

## The decision

PERSPECTIVE gains **Strength**, 0 to 100 percent, above Vertical and
Horizontal, the two it scales. It is `Geometry::strength`, at `FULL_STRENGTH` (100) by
default and left out of a state there, so a state from before it
reads, writes, and is keyed as it was.

The strength scales the tilts' row (§49's `k`, the tangents over the
half sides) and nothing else:

    k_shown = (strength / 100) · k

The tilts stay the whole correction. A guide or Auto sets them as it
did, solving for lines that come out true, and the strength says how
much of that shows. So Auto then 80 percent is the found correction
with a fifth of the lean left, and a second Auto changes nothing.

## Why the row

The perspective is the homography `I + e₃kᵀ` (§49), and two of those
multiply to the one whose row is the sum. So the full correction undone
after one at strength `s` is the keystone with row `(s − 1) k`: what is
left is exactly `1 − s` of the original convergence, in the tilts'
tangents. Any other place to scale (the angles, or a blend of the
corrected and uncorrected pictures) leaves something that is not a
keystone of the camera's own, and lines that are not straight.

The stretch and the shear are not scaled. They act before the
perspective (§803) and are set to taste after the tilts, often to
take back what a strong tilt stretched; scaling them with the strength
would undo that taste.

## What followed

- `keystoned()` is false at zero strength, so a frame with tilts at
  zero strength does not resample and is the identity where nothing
  else is set.
- `guided_at` holds the other axis's tilt at its whole value
  (`whole_tilts`): a guide's answer is the same at any strength.
- The CPU resampler, the shader, `to_source`, `fits`, and the crop's
  fit all take `perspective()`, which carries the strength, so nothing
  else changed for them; the shader is handed the same uniform.
- A RawTherapee profile keeps the frame's strength with its tilts. A
  Lightroom Transform carried in is the whole of its keystone, so it
  sets the strength to full.
- A paste, a sync, and a preset never carry it, as they never carry
  the tilts. Reset on the section's header and Reset all put it at
  full. The history names a change of it Perspective.
- Sidecar level 34 (`PERSPECTIVE_STRENGTH_LEVEL`, a named number
  settled at landing): a build at 33 would take the whole keystone out
  and drop the field.

## Tests

In `geometry.rs`: at full strength the map is the one before it to the
bit; at zero the tilts do nothing; between, the full correction undone
after one at strength `s` is the keystone of `1 − s` of the tangents,
under a turn, a mirror, a stretch, and a shear; a guide gives the same
answer at any strength. In the render crate the CPU resample at 60 and
35 percent lands where `to_source` says. The level, the census, the
checked-save matrix, and the RawTherapee import carry it. In the window:
the slider shows the frame's strength, the wheel sets the geometry's and
lays the grid, Reset all puts it at full, and the section's reset puts
it back while the crop's and the rotation's leave it.

## Not done

- No GPU-against-CPU run at a partial strength: the shader takes the
  same row as at any other, but no test has drawn one.
- Not tried on real frames: whether 0 to 100 in steps of 1 is the
  range a tester wants, or whether a strength past 100 (more than the
  lines ask, as darktable allows) is ever asked for.
