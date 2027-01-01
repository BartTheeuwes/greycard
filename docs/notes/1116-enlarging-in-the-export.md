# §1116. Enlarging in the export (2026-12-28)

Issue 973 asks for exports larger than the picture. The Export menu has
**Enlarge** under **Long edge**: Off, 1.25x, 1.5x, and 2x, shown and read
only at **Full**. This is the plain resize. No model is involved, and no
detail is added.

## How it is made

The resize is the one the export already had. `fit_exact` takes a picture
up as well as down; only `fit_size`, which reads the long edge, refused a
larger size, and still does, so a long edge over the picture's leaves it
as it is. `Settings::resized` is now the one place that says what size a
picture is made at, for the picture, the masks' detail bands, and the
range masks' picture. The masks, the vignette, and the grain are placed by
the frame, so they stay where they were.

The steps are fixed. A free factor would ask for a number field and
gives little that the steps do not.

## The sharpen

This departs from §43, where Sharpen acts only on an export smaller than
the picture: it now acts on an enlarged one too. The three levels stay
as they are, at radii of 0.45, 0.55, and 0.65. They were chosen for a
downsize, so we checked them: 27 patches of nine frames, ISO 64 to
10000, made smaller by each factor, enlarged again by the same,
sharpened at nine radii, and compared with the patch.

| Factor | Best SSIM at radius | SSIM there | Not sharpened | Standard, 0.55 |
| --- | --- | --- | --- | --- |
| 1.25 | 0.45 | 0.9740 | 0.9726 | 0.9719 |
| 1.5 | 0.45 | 0.9548 | 0.9530 | 0.9545 |
| 2 | 0.55 and 0.7 | 0.9177 | 0.9146 | 0.9177 |

The fine detail the deconvolution brings back peaks at a radius of 0.7,
0.85, and 1 for the three factors, and falls past it. PSNR falls with
every sharpen. A patch made smaller is cleaner than
a camera's own pixels, so this favors sharpening more than a real frame
does.

## Size and memory

An enlarging past `MAX_FRAME_PIXELS`, 200 megapixels, is refused before any
of it is allocated, with the size it would have had: a frame over 50 MP at
2x. WebP's own limit, 16383 pixels a side, still holds at the write: a
45 MP frame at 2x is past it. A 45 MP frame at 2x (16512 × 11008) peaked
at 7.6 GiB, against 2.0 GiB at its own size, and took 16 s against 5 s, the
median of four runs. In a batch, the memory asked for beside the next frame counts the
enlarged picture and the planes its masks read (`Unwritten::enlarging`), of
the whole frame, since the next one may have no crop. The mixer's and the
black and white's planes are not counted. Nothing warns of short memory below the
200 megapixels.

A batch's fingerprints say the factor only where it acts, so a folder
exported before this is not written again.
