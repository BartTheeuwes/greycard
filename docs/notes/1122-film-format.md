# §1122. A format for the film (2026-12-29)

The film was always a 35 mm frame. Its sizes are microns on the film, so
on a large picture each covers many pixels. A merged panorama of 244
megapixels puts 1.7 µm on a pixel, where the light scattered in the
emulsion reaches five or six, and it printed soft at 1:1 whatever the
Grain slider said. `film.format` is now a choice.

**The formats, and the long edge each lays on the picture's.**

| Format | Long edge |
|---|---|
| 35 mm | 35 mm |
| 6 × 6 | 56 mm |
| 6 × 7 | 70 mm |
| 6 × 9 | 84 mm |
| 4 × 5 | 120 mm |
| 8 × 10 | 245 mm |

These are the frames a camera or a holder leaves exposed, about, not the
film's own edges. 35 mm keeps the 35 it had, though the real gate is 36,
so no print moves. 6 × 4.5 has the long edge of 6 × 6 and would print the
same picture, so it is not listed. Smaller gauges wait: 16 mm leaves some
layers under one crystal a pixel.

**The long edge goes on the long edge, whatever the shape.** We do not
crop to the format or ask how the picture would have fitted. A panorama
twice as wide as high is taken as a strip across the whole width of the
film. A real 6 × 17 is that: 120 film with a 168 mm frame, between 4 × 5
and 8 × 10 here. We leave it out of the menu, since only its long edge
would count, and 4 × 5 is near it. The pitch is set before the crop, so a
crop enlarges the grain, as enlarging part of a negative does.

**What follows the format.** The scatter in the emulsion, the halation's
bounces, the couplers' spread, the crystals in a pixel, their dye
clouds, and the crystals' own fine structure. The clouds' blur is written
in pixels, but it is worked out from one crystal's density, which grows
as the pixel shrinks on the film, so it is a size on the film too.

**What does not.** The grain's last blur, the glare's, and the unsharp
mask: they are the scanner's, and it reads the same pixels whatever film
is in it. A held slider's reduced print still shrinks these three by its
own factor, and that is the same factor for every format. The tone, the
color, the filter, and the grey match have no size, so the recorded base
stands and nothing is matched again.

No shader changed: the GPU reads each blur as the CPU resolves it. It is
not quicker for being sharper. A blur over six pixels is made on a
coarse grid and a narrower one at every pixel, and more crystals take
longer to draw, so at the panorama's pitch the CPU print takes 1.1 to
1.4 times what it does at 35 mm, 6 × 9 the most. That is what an
ordinary frame at 35 mm costs a pixel. The memory is the same.

**In the file.** `film.format` is left out at 35 mm, so an edit from
before it is written to the byte as it was and its kept pictures keep
their keys. No process step: no old edit renders differently. A format
other than 35 mm takes a feature level, as the filter did, so an older
greycard opens the file read-only instead of dropping it. A preset has no
levels, and there an older greycard prints 35 mm.
