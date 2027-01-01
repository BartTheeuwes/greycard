# §1119. A float raw's NaN photosites, repaired at the door (2026-12-29)

A float raw may store a NaN. It passes the normalize's clamp, and every
pass that reads a neighbor spread it: one photosite became a blotch
(§759 left it open).

**One door, after the crop.** Every develop, preview, export, and
merge takes its samples from `balanced_samples`, and so do the device
and the learned denoiser, which are handed what it made. Just after the
levels and the crop, before the DNG's own opcodes, the noise measure,
and anything else that looks sideways, a NaN is made again: the median
of its good same-color neighbors, the repair a DNG's bad-pixel list
already takes (`bad_pixels::repair`). A linear frame's channels are
read as a plane each. There is nothing for a shader to do, so the two
paths cannot differ.

**Not the hot pixel pass.** It can be turned off, it never sees a
linear frame or a merge, and it judges a photosite against measured
noise, which a NaN has already spoiled. A NaN needs no judging.

**An infinity is not broken.** The clamp makes it the white or the
black, as it does any value out of range. A positive one is most likely
a clipped white: a half float overflows to it past 65,504, so a file
scaled to 65,535 stores its blown areas so. We tried repairing it. The
rim of every blown area, four photosites deep, was made again from the
darker light around it, no longer read as clipped, and turned magenta;
a glint smaller than that was lost. Left as the white, it is rebuilt
with the rest of the highlights, and a lone one is the hot pixel
repair's to judge. On a linear frame or a merge, which that pass does
not see, a lone one stays a white dot, as a huge finite value does.

**With nothing to repair from**, more than four photosites from a good
one, a NaN is black, and a frame of nothing but NaN opens black. The
log says how many there were and how many were made again.

A frame with none is left to the bit. An integer frame is not even
looked through unless its black level is no finite number (a DNG
rational over zero), which can make the same blotch; a float frame
costs one look at its samples, about 7 ms at 48 megapixels.
