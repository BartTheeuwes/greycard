# §1156. The resample held to the pixels round it (2026-12-28)

A star photo pushed several stops had black, blue, and purple dots round
its larger stars, one pixel each, on the edge of the white core.

**The cause.** The lens correction reads each pixel at a position between
the source's, with Catmull-Rom over four by four. The outer taps weigh
under zero. Beside a star hundreds of times brighter than its sky they
outweigh the sky, and a channel goes under zero. Each channel does so on
its own, so what is left is a dot of the other channels' color, and the
exposure makes it plain. The capture sharpen after it deepens the dot.

**The change.** The resample runs along the rows and then between them,
and each sum is held to the two samples its position is between, so the
result stays in the range of the four pixels round it:
`lens::sample_cubic`, and the same in `lens.wgsl`. A ramp comes back as
it was. The straighten and the perspective resample with the same kernel
and had the same fault, so they are held too, for the picture and the
masks' planes alike: `geometry::cubic_by` for the export, `sample_cubic`
and `edge_cubic` in `viewport.wgsl` for the window.

**Measured.** One 24 MP X-Trans frame, 13 mm at f/1.4, its own edit
(+4.8 stops, the learned denoiser, Structure at 100), above the horizon.
A dropout is a channel under 100 of 255 with at least four of its eight
neighbors at 200 or more; black is one under 8.

| | dropouts | black |
|---|---|---|
| Before | 233 | 36 |
| Held | 97 | 0 |
| Before, sharpen off | 132 | 27 |
| Held, sharpen off | 32 | 0 |

It moved 23% of the pixels there, 0.04% of them by more than 8 levels,
and took 2% off the mean difference between neighbors: fine contrast at
the pixel, grain with it, is what the hold costs. The time on an RX 9070
XT is as it was (0.41 to 0.53 s against 0.46 to 0.49, a busy machine).

The same edit straightened by 3 degrees, the lens off, went from 449
dropouts, 131 black, to 81 and 1. The before there is a build of
2026-12-20 with other changes between, so it is not the hold alone.

**Tried and dropped.** The whole sum held to the four pixels at once cost
less contrast (0.5%) and left 126 dropouts, none black, but it jumps: the
four change as the position crosses a pixel's row or column, and so does
the range. The GPU and the reference, a rounding apart in position, came
out 6.9e-4 apart where the bound is 2.7e-4. An axis at a time is
continuous, and they are 1.3e-4 apart. Only a floor, at the least of all
sixteen taps, left 165 dropouts and 3 black.

**Process 18**, not yet released, takes this too, and the edited
pictures' recipes go to 0x8025 and 0x8026. The lens is before the masks'
tap, but as with the CA a learned mask's raster keeps its key. The render
gate's `lens`, `lens-scale`, `crop-straighten`, and `keystone` move along
their hard edges and are blessed under 18, on Windows, where the gate is
not enforced; no other case moves.

**Left.** The colored rims round the same stars are another fault: they
stay with the lens, the sharpen, the CA correction, or the learned
denoiser off, and Defringe takes only part of them. Most of the dropouts
that remain go with the sharpen off. The merges warp by kernels of
their own (`register::Kernel`, Lanczos 3 among them), which weigh under
zero too and are not looked at here.
