# §1130. An anamorphic desqueeze (2026-12-29)

An anamorphic lens squeezes the picture along the camera's long side,
by 1.33, 1.5, 1.8, or 2, and the raw holds it squeezed (issue 212). The
geometry now has a `desqueeze`, 1 for none and up to 3, that makes that
side as many times as long. The perspective's **Stretch** could come
near it by eye, but it is a correction inside a frame of the source's
shape: the export kept the camera's 3:2, and the crop paid for it.

**The plane grows.** `Geometry::plane_size` is the source at the
factor, so a 6000 × 4000 frame at 1.33 is a plane of 7980 × 4000. We
keep the short side and stretch the long one, which is the convention
and loses nothing that was recorded. The crop is fractions of the
plane, and the masks and the retouch are on the source, so all of them
stay where they were on the picture with nothing rewritten.

**One resample.** The factor divides the last row of the plane-to-source
matrix, after the quarter turns and the mirror, so the angle, the tilts,
the stretch, and the shear act on the picture desqueezed, and a line
leveled there is level. The export reads one matrix, one perspective
row, and one plane, as before, and so does the viewport's shader, which
did not change. The guides, Auto, and the level work on the picture
desqueezed too, since a stroke's angle on the squeezed source is not the
angle seen.

**Whole pixels.** Each side of the frame is rounded to the nearest pixel;
a desqueezed frame's exact half goes down, since rounded up its last
pixel's center lies on the picture's very edge and is written black. The
side not stretched starts a crop on a whole source pixel, so it is the
source's own rows and is not softened. A file's factor is held from 1 to
3 as it is read. A Fill's cached result does not depend on it: what the
crop hides is said in the source's pixels.

**Which side.** The squeeze is along the camera's long side, which is
the source's height on a frame shot on end. We read it from the source's
shape, not from a switch: a frame's own turn, and a paste from a frame
lying to one on end, then need nothing said. A source has to be a
twentieth taller than wide to count as standing, so that a near-square
one does not change sides when it is reduced by whole pixels. The cost
is a source whose shape is not the camera's: a panorama stitched taller
than wide, or a lens turned in its mount, is stretched the wrong way.
Neither has a setting yet.

**What carries it.** It belongs to the lens, so it goes with **Lens** in
a paste, a sync, and a preset, or alone as `lens.desqueeze`, and never
with the crop. It lives on the geometry all the same: that is where it
acts, and it needs no develop. A frame's own crop held to a ratio is
fitted to that ratio again when a desqueeze lands on it
(`Preset::crop_onto`), which wants the frame's shape; where that is not
known, the crop keeps its place on the picture and its ratio is off until
it is next touched.

A paste or a sync of **Lens** from a frame with none takes it off: it is
that frame's lens, whole. A preset of the whole section with none leaves
the frame its own. Its file cannot tell none from one saved before there
was a desqueeze, and a preset for a profile or a defringe that quietly
squeezed a folder again would be a trap. A preset that is to take it off
carries the part.

**Where it is.** The row is in **PERSPECTIVE** and not in **LENS**: that
section has a switch, off on a new edit, which would say the desqueeze
was off when it was not. The section's reset takes it off with the rest.

**Limits.** The export's 200 MP frame limit is now read against the
source desqueezed, so a whole frame is never refused for its squeeze.
Before an edit's own pictures are made, the grid shows the camera's
preview, still squeezed. A brush's cursor is a circle where its dab on a
desqueezed picture is an ellipse, as it is under a stretch.
