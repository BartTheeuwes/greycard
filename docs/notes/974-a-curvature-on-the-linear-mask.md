# §974. A curvature on the Linear mask

A Linear shape has a Curvature, which bends its gradient into an arc to
follow a hill, a shoreline, or a curved horizon (issue 512). At zero,
the default, the mask is to the bit the one it was.

**The model.** The curvature model (edge distance
`d = y0 - c * x0^2`) is the idea used by darktable's gradient mask. The
formula alone is taken, with the credit in the file headers; no code of
it was copied or ported. `x0` runs along the edge and `y0` across it,
both from the gradient's middle and in units of the picture's diagonal.
The ramp reads `d` where it read `y0`, so the three lines are one
parabola shifted along the axis, and the fade follows the curve with
the same ease (`mask::LinearRamp`).

**What it costs.** `d` is measured along the gradient's axis, not square
to the curve, so the fade is narrower where the curve is steep. darktable
has the same, and a true distance to a parabola is a cubic to solve at
every pixel.

**In diagonals.** The masks' units are the picture's width, and a
quarter turn changes the width but not the diagonal. Held in diagonals,
the curvature is the same number after a turn of the frame, and
`Shape::turn` leaves it alone. The price is that the mask has to know
the picture's shape: `Local` carries its aspect, and `Mask::at_cut` and
`Shape::at` are given it.

**One number for the shader.** The CPU folds the curvature, the
diagonal, and the gradient's length into one factor, the ramp's `bend`,
and hands the shader the same one, so the two cannot differ in how they
make it. The mask is evaluated at every pixel (or every texel of a
Refine edge's grid, as before), never on a coarser grid, so a steep
curve is as smooth as a straight line. At a bend of exactly zero both
sides skip the term.

**The guide.** A straight gradient's lines are drawn by their angles as
before. A curved one's are paths of quadratic Beziers, which a parabola
is exactly, in 64 short stretches, since a keystone bends a Bezier a
little otherwise. They are drawn where they cross the picture, so no
point is mapped past a keystone's horizon.

**The wheel.** Over the middle handle a click of the wheel is a
twentieth of the way from straight to the most, and with Shift a
hundredth, as Shift makes a slider's drag fine. Ctrl and the wheel still
zoom, because a pinch arrives as that on Windows. The wheel and the
slider move one property, so they cannot part, and each step lands on a
whole unit of the slider, so scrolling back reaches exactly zero.

**In a file.** `curvature` is written only when it is not zero, so a
straight gradient writes and keys as it did, and an old file reads as
straight. A curved one holds an edit level of its own
(`levels::CURVATURE_LEVEL`), since an earlier build would draw it
straight and drop the field.
