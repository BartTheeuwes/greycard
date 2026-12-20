# §979. The X-Trans demosaic blended with bilinear where the picture is flat

Markesteijn's demosaic chooses, at every pixel, the direction in
which the picture is most even. On flat noise there is no such
direction, and the noise decides. What comes out is noise in short
colored strokes along the rows and columns, a faint maze, where Bayer
frames show fine, even grain. Bayer's default avoids it by blending
AMaZE with VNG4 where the picture is flat (§13m); X-Trans had no such
pair, and the backlog held the item since an experiment measured it.

**The method.** `markesteijn-3-bilinear` is Markesteijn's three passes
where there is detail and bilinear where there is only noise, by the
Bayer dual's mask and thresholds (`dual::demosaic_markesteijn_bilinear`).
It is the X-Trans default. VNG4 is Bayer's alone; bilinear takes every
X-Trans frame, since each 3x3 window holds all three colors, and it has
no direction to choose. The threshold is the dual's: from the frame's
measured noise in a develop, so a clean frame stays almost all
Markesteijn and a noisy one takes bilinear wherever the noise is all
there is.

**The grown detail.** The first build blended on the Bayer dual's mask
and lost to Markesteijn alone on clean edges, by 0.4 dB of CPSNR in
sRGB on a checker turned 5 degrees. The mask's blur (sigma 2) lays some
bilinear over the first two pixels on either side of an edge, and
bilinear zippers there far worse than VNG4 does. The mask now drops
specks a pixel wide (a minimum over 3x3) and grows what is left by
two pixels (a maximum over 7x7) before the blur. The specks go first
because on heavy noise the grow alone spread every speck that crossed
the threshold, took back 77% of a flat field, and left the maze. With
both, the blend scores above Markesteijn alone on every scene and noise
level below. A grow of four gives back flat area for nothing.

## Measured

`crates/greycard-core/examples/xtrans_blend.rs` takes both sets again.
The maze figure is the error's power within 15 degrees of the axes over
its power within 15 degrees of the diagonals, from 0.1 to 0.5 cycles a
pixel: 1 for noise with no direction, above it for strokes along the
rows and columns.

On scenes made in the example, 384 pixels square, mosaicked at the
X-Trans phase of an X-T5's crop, the noise given as shot noise of the
sigma at mid grey with a tenth of it as read noise, the threshold from
that model (clean scenes take the reference's tile search). CPSNR in
sRGB:

| scene | sigma | markesteijn-3 | markesteijn-3-bilinear | mimizan | mimizan-bilinear |
|---|---|---|---|---|---|
| flat grey | 0.01 | 38.82 | 40.66 | 38.42 | 40.67 |
| flat grey | 0.04 | 26.51 | 28.46 | 26.15 | 28.53 |
| 1/f texture | 0 | 51.34 | 51.34 | 59.07 | 59.07 |
| 1/f texture | 0.01 | 37.80 | 39.63 | 38.37 | 39.70 |
| zone plate | 0 | 34.20 | 34.20 | 40.50 | 40.50 |
| zone plate | 0.02 | 29.44 | 29.46 | 30.43 | 29.87 |
| edges | 0 | 33.26 | 33.61 | 37.85 | 37.82 |
| edges | 0.005 | 33.09 | 33.65 | 37.20 | 37.26 |
| edges | 0.02 | 29.49 | 30.61 | 31.28 | 32.33 |

On flat noise the maze figure falls from 1.00–1.03 to 0.82–0.85: no
longer along the axes (bilinear's 3x3 means, if anything, soften the
axes a little more than the diagonals).

On 11 frames of a 40 MP X-T5 (7728x5152), developed to the demosaic
with their measured noise: the share of each frame the blend took
from bilinear, the maze figure on its six flattest mid-tone tiles (128
pixels, high-passed), their luminance's neighbor-difference noise against
Markesteijn's, and the fine energy of its six busiest tiles against
Markesteijn's:

| frame | flat share | maze: markesteijn-3 | maze: blend | flat noise | busiest tiles' fine energy |
|---|---|---|---|---|---|
| XT503788 | 0.695 | 1.265 | 1.105 | 0.779 | 0.999 |
| XT506380 | 0.681 | 1.087 | 0.987 | 0.718 | 1.000 |
| XT506385 | 0.929 | 1.017 | 0.910 | 0.711 | 0.999 |
| XT506435 | 0.997 | 1.278 | 1.108 | 0.731 | 0.757 |
| XT506703 | 0.700 | 1.126 | 0.989 | 0.720 | 1.000 |
| XT506735 | 0.908 | 1.009 | 0.900 | 0.723 | 0.986 |
| XT506752 | 0.950 | 1.148 | 1.001 | 0.714 | 0.923 |
| XT506753 | 0.941 | 1.180 | 0.955 | 0.713 | 0.968 |
| XT506827 | 0.986 | 1.165 | 0.964 | 0.706 | 0.883 |
| XT506992 | 0.875 | 1.129 | 0.982 | 0.719 | 0.990 |
| XT507019 | 0.923 | 1.200 | 0.971 | 0.710 | 0.999 |

The three frames whose busiest tiles lose more than a few percent are
the three the blend took 95% or more of: noisy frames with little in
focus, whose busiest tiles are soft surfaces and fur. Side by side at
3x, their edges are Markesteijn's, and most of what went is noise;
but fur at the noise's own contrast goes a little softer too, as it
does under the Bayer dual. Mimizan with the blend kept more of it
(below).

**Time.** 2.4 to 3.0 s against 1.5 to 2.2 s for Markesteijn alone on
those frames, on a Ryzen 5 5600X (six cores, twelve threads): the
mask, its grow, and the bilinear half, about 1 s.

## Mimizan and the blend

The blend was tried with Mimizan both ways. Mimizan as the flat half,
under Markesteijn's detail, is no better than Markesteijn alone:
Mimizan's strength is detail (6 dB over Markesteijn on the zone plate,
4.6 on edges), and on flat noise it is no smoother. On the real frames
it is noisier there than Markesteijn, 1.11 to 1.36 times on all but
one (1.69).

Mimizan as the detail half, with bilinear where it is flat, keeps
Mimizan's detail and loses most of its noise, and that is
`mimizan-bilinear`: Mimizan (`demosaic_mimizan_until`), then the blend
into it on the same mask, with a quarter of Mimizan kept where the
blend would take all bilinear (`dual::MIMIZAN_FLOOR`, below). On the
real frames its busiest tiles keep 1.00 to 1.08 of Markesteijn's fine
energy on ten frames and 0.98 on the eleventh, where the default
keeps 0.76 to 1.00. It costs Mimizan's time: 28 to 62 s a
40 MP frame on the CPU above (two runs went past 200 s with the
machine busy), a few seconds on a fast card, against 2.4 to 3.0 s for
the default. Mimizan gives way to a newer request between its parts,
and the blend comes after, so a blended Mimizan gives way as Mimizan
does. It is a choice in the menu, not the default, for the time.

**The floor.** The flat-noise figure above is the luminance's. Taken
on the color differences too (red and blue less green, over the
tile's mean), bilinear's flat noise turns out colored: the default's
is 1.51 of Markesteijn's on average over the 11 frames, where its
luminance noise is 0.72. Mimizan's is the other way about, 0.47 and
1.30. So `mimizan-bilinear` was measured with its threshold lowered
(0.75 and 0.5 of the noise's) and with a floor of Mimizan on flat
ground (0.25 and 0.5): `blend_xtrans_bilinear_tuned`, and the example's
`--tune`. Means over the 11 frames, against Markesteijn's three passes:

| | luminance noise | color noise | maze | busiest tiles |
|---|---|---|---|---|
| markesteijn-3 | 1.00 | 1.00 | 1.15 | 1.00 |
| markesteijn-3-bilinear | 0.72 | 1.51 | 0.99 | 0.96 |
| mimizan | 1.30 | 0.47 | 1.04 | 1.15 |
| Mimizan and bilinear, no floor | 0.72 | 1.50 | 0.99 | 1.02 |
| threshold 0.75 | 0.73 | 1.50 | 0.99 | 1.06 |
| threshold 0.5 | 0.74 | 1.46 | 0.99 | 1.12 |
| floor 0.25 | 0.83 | 1.17 | 0.98 | 1.04 |
| floor 0.5 | 0.96 | 0.87 | 1.00 | 1.07 |

A lower threshold barely moves the noise on these frames, and on the
scenes made here it loses up to 2 dB on flat noise at sigma 0.04 and
brings the maze back (0.98); what it adds to the busiest tiles is
mostly Mimizan's noise. A floor trades the two noises, and since the
two demosaics' errors are only partly the same, a share of each
scores over either alone: a floor of 0.25 scores 0.4 to 0.7 dB over
none on flat noise and texture at every level, and as well on edges;
0.5 less. The floor is 0.25: the later denoise takes colored noise
more easily than grain.

The default's colored flat noise is the same bilinear's. A floor of
Markesteijn under it would take some back, and with it some maze; it
is not measured here.

## On the device

The walk runs the device's Markesteijn or Mimizan and the device's
blend into it (`walk::demosaic_on_device`, greycard-gpu's
`xtrans_blend`). The blend's mask is the Bayer dual's kernels
(`dual.wgsl`) with the opening and the X-Trans bilinear of its own,
in bands of whole rows with a halo of 32 that make the frame's result
to the bit. Markesteijn's result stays on the device between the
two (`Context::demosaic_markesteijn_bilinear`): its tiles go into a
frame of whole rows there, its border, which is the CPU's, goes up
beside it in strips (2.5 MB at 40 MP), and each band of the blend
starts from its rows of the frame with the border laid over them.
Only the mosaic goes up and the blend comes back. Under the
automatic search, which reads the detail on the host, and for
Mimizan, whose result comes back, the detail goes up again with the
mosaic. The blend comes back into a picture of its own that takes the
demosaic's place only once every band has landed, so wherever the
device declines it (a frame under 16 a side, bands it cannot hold) or
fails it short of a lost device (out of memory, a read back), the
reference's blend takes the device's demosaic as it was: a failed
blend never costs Mimizan's run, nor counts against Mimizan's room on
the card. Where the frame kept for Markesteijn's blend fails the same
way, Markesteijn runs again and comes back for the blend.

Markesteijn on the device is the reference's to the bit; the blend
into it is within the mask's roundings, as the Bayer dual's is (the
cube root, the sigmoid's division and root, a lightness on a half unit
of L* taking the table's next entry). On an RX 9070 XT the largest
difference is 1.2e-7 on scenes made in greycard-gpu's
`tests/xtrans_blend.rs`, which hold it to 1e-4 with a few steps in a
thousand to 0.05; `a_learned_pair_s_plain_demosaic_runs_on_the_device`
holds the default edit's to the same. Mimizan on the device is within
2e-4 of the reference, and so is the blend into it
(`the_walk_s_mimizan_on_the_device_is_the_reference_s`). Short of
memory, a blended Mimizan is Mimizan's to retry.

**Time.** At 40 MP (7728x5152) on an RX 9070 XT, Markesteijn and
the blend on the device take 0.36 s with Markesteijn's result kept
there, and 0.73 s read back and sent up again (`timing`, ignored, in
that test). The blend alone, from the host, is 0.51 to 0.58 s against
0.70 to 0.82 s for the reference on that machine's twelve threads:
its kernels are a few milliseconds of it, and the rest is the 16
bytes a pixel up and 12 back. The kept frame is 12 bytes a pixel on
the device, 480 MB at 40 MP, beside the bands' 256 MB.

## The edit

`markesteijn-3-bilinear` and `mimizan-bilinear` are new values of the
edit's `demosaic`, both at feature level 33 (31 is a gradient's curvature
and 32 the film's filter): an earlier build reads
the name as its default and opens the file read-only. The default
resolving to the first stores nothing.
A sync from an X-Trans frame carries its demosaic as it runs, so a
sync of a frame never changed now stores the new name, and its targets
hold 33, unless the method is the target's default: a sync stores
that as the edit's default, which holds nothing. The newer-build
fixtures follow it, a level past the last known.

Process 12: an X-Trans frame at its default demosaic renders
differently, the edited pictures' recipes move to 0x8015 and 0x8016,
and the thumbnail recipe to 6 for a raw developed for its thumbnail.
As with the X-Trans CA (process 9), a learned mask's raster keeps its
key.
