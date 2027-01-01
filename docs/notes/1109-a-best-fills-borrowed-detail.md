# §1109. A Best fill's borrowed detail (2026-12-28)

The remove runs at 1024, so a window larger than that is taken down,
filled, and enlarged (§916). On a 102 MP frame a window of 1976x1664
is made at about half its size each way, and the fill came out soft
beside its surround. Patch has borrowed fine detail from round its
hole since it was built; the step was written for LaMa and gated on
it, and no decision kept it from the remove.

Patch's step as it stood would not do: it replaces the fill's fine
band with the borrowed one, and that wipes out detail the remove had
really drawn. So a Best or Fast fill keeps its own detail and borrows
only the strength it lacks against its surround, and only where the
window was scaled down. At a scale of 1.00 the fill is bit for bit as
before, and so is Patch.

The frame's noise is put back after the fill. Where the fill already
had detail enough, the first cut of this step removed that noise and
borrowed nothing, so the noise now stays by as much as the borrowed
detail leaves out.

With the real model on the CPU, on crops from test frames: leaves
taken down 1.93 times went from 0.81 to 2.28 in the finest band,
against 3.53 in the photo; at 3.86 times, 0.39 to 1.45 against 3.92.
Knit gains clearly, water moderately, broken rock barely (0.82 to
1.00 against 4.59). The fill is still softer than the photo
everywhere.

The cost in a development build is about 2 s for a window of 1344 px
and 10 s at 3360 px, with 30 to 260 MB more at the peak; it scales
with the window, not the frame.

The fill cache's version stays at 9, as it did when Patch got its
borrowing: kept fills are served as they are, and one that is remade
(a cleared cache, another machine) comes with the new detail.

Not yet seen: a fill in the app on a real GPU, the Fast tier with its
real model, and whether a fill at 1.00 would gain from the same step.
