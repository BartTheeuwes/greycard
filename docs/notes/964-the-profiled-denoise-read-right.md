# §964. The profiled denoise, read right

Three changes to the profiled denoise, found one after another. Its
inverse corrected for noise the demosaic had already averaged away, and
lifted the shadows. The noise model read texture as grain on frames with
no flat area, so every Strength denoised twice as hard there. And a new
edit started at the benchmark's Strength of 1.5, which smooths a real
frame's texture away. A new edit now starts at 1.

## The noise a demosaic keeps

The profiled denoise brightened what it denoised, and the darker a tone,
the more. On the bench, at a sigma of 0.05 at mid grey, the denoise
alone lifted mid grey by about 1% and a level of 0.01 by a tenth. Its
transform is the generalized Anscombe transform for the frame's
measured model, variance `a·x + b`. Its inverse is Mäkitalo and Foi's
closed-form unbiased one, which corrects for what the transform's
curvature does to noise of that variance. The denoise runs after the
demosaic, though, and the model is the mosaic's. An interpolated pixel
averages its neighbours' noise, so it carries only a share of the
mosaic's variance. The inverse corrected for noise that was no longer
there, and the excess came out as a lift.

### What a demosaic keeps

`kept_variance` measures the share once per pattern and method.
It demosaics a flat mosaic at 0.5 with a known Gaussian noise, then
divides each channel's variance away from the edges by the noise's.
The result is cached for the process's life. Measured:

| demosaic | R | G | B |
|---|---|---|---|
| bilinear (Bayer) | 0.56 | 0.62 | 0.56 |
| AMaZE + VNG4, the Bayer default | 0.64 | 0.48 | 0.63 |
| Markesteijn 3-pass, the X-Trans default | 0.97 | 0.80 | 0.97 |

Bilinear agrees with the arithmetic: 9/16 for red and blue, 5/8 for
green. X-Trans keeps almost all of the red and blue noise, because
Markesteijn interpolates them from green's differences rather than
averaging red and blue sites. Its lift was smaller from the start.

The dual demosaic's share depends on its threshold. Led by the noise, a
flat field goes to VNG4, and the table shows that share. A fixed
threshold is measured at that threshold and cached separately. At 0,
AMaZE runs everywhere and keeps what AMaZE alone keeps, about 0.8 to
0.9; reading it as the noise-led share would correct the shadows too far
and darken them.

### The inverse for a kept share `k`

The transform for the variance actually present, `k·(a·x + b)`, has
the same form after scaling by √k. That is the plain transform with
`s0 = sqrt(3k·a²/8 + b)` in place of `sqrt(3a²/8 + b)`. The denoisers
therefore see values on the same scale as before, so a Strength means
what it meant. The inverse becomes

    a·d²/4 + d·s0 + k·a/4 + k·a·poly(√k · a / (a·d + 2·s0))

At `k = 1` it is the old inverse to the bit, which
`a_whole_share_is_the_plain_transform` holds. Monochrome sensors and
frames with no pattern keep `k = 1`.

Without the denoise between them, the transform and inverse are
unbiased for Poisson counts with variance `k` times the model's
(`the_inverse_for_a_kept_share_is_unbiased`): within 0.3% at a mean of
four photons or more, and within 0.8% at one or two, where the closed
form's own error lies. Denoising a demosaiced grey of AMaZE + VNG4 at a
mid-grey sigma of 0.05 shifted its mean by:

| level | whole share (before) | kept share |
|---|---|---|
| 0.01 | +10.0% | +0.9% |
| 0.02 | +4.5% | −1.3% |
| 0.05 | +2.9% | +0.0% |
| 0.18 | +1.0% | +0.2% |

### On the bench

The bench (`greycard-bench`, Kodak and McMaster) now takes `--poisson`,
for a shot noise drawn as Poisson counts at the gain the sigma implies
plus a read noise of a tenth of it, and `--whole-variance`, for the old
inverse. Linear, AMaZE + VNG4, noise-led dual contrast, the hybrid at
its automatic Strength. Each cell is whole → kept, Kodak / McMaster.
"Coarse" is the RMS L* error of 16×16 block means, which catches a
lift that per-pixel PSNR dilutes:

| noise | CPSNR | coarse |
|---|---|---|
| 0.01 Gaussian | 34.00 / 32.48 → 34.03 / 32.52 | 0.272 / 0.305 → 0.222 / 0.240 |
| 0.01 Poisson | 33.99 / 32.50 → 34.02 / 32.55 | 0.272 / 0.302 → 0.222 / 0.240 |
| 0.03 Gaussian | 31.60 / 30.29 → 31.66 / 30.51 | 0.495 / 0.685 → 0.369 / 0.507 |
| 0.03 Poisson | 31.64 / 30.34 → 31.72 / 30.58 | 0.489 / 0.662 → 0.367 / 0.493 |
| 0.05 Gaussian | 29.58 / 27.94 → 29.74 / 28.35 | 0.800 / 1.292 → 0.560 / 0.947 |
| 0.05 Poisson | 29.68 / 28.02 → 29.86 / 28.45 | 0.729 / 1.227 → 0.526 / 0.884 |

Mean ΔE is better in every row, and dab is level or better. The coarse
error falls by a quarter to a third.

**The bench's Strength.** We swept the hybrid's Strength again with the
correction, under Poisson noise. 1.5 is still the bench's best at 0.03
and 0.05 and level at 0.01, so the engine's automatic Strength stays
there; what a new edit starts at is another matter (below). The sweep
also turned up something this change does not touch: at 0.05 the
wavelets' automatic ramp (1.5 rising to 2.5) loses to a flat 1.5
(29.24 / 27.37 against 29.11 / 27.20). That was true before this change
too, and the ramp also sets the hybrid's wavelet stage, so changing it
is a decision of its own.

**Mottle is not what moved.** The coarse error mixes the lift with
mottle, the patchy variation that is left. Measured alone, as the
spread of 16 px block means about their own mean on flat greys
(AMaZE + VNG4, Poisson, three seeds), mottle is the same with the share
to within a few hundredths of a percent of the level from 0.1 up. In the
deep shadows it is a little higher: at 0.01, with a sigma of 0.05,
luminance mottle is 1.26% against 1.12%. The share fixes the level and
the cast it put in the shadows, not mottle. The denoise leaves luminance
mottle at about half of the undenoised frame's, and red and blue against
green at about a fifth. The demosaic's noise is strongest at the coarse
scales (the band ratios under "Tried and not taken"), so those scales
are where mottle would be fought.

### On real frames

The only raws at hand were an X-T20 (X-Trans) at ISO 3200 and a Z 6III
(Bayer) at ISO 400. There was no Bayer frame at high ISO, which is
where the correction matters most. We developed each frame to the
denoise, denoised it with and without the share, and compared the means
of 32 px blocks with the undenoised blocks, binned by level:

- **X-T20 at ISO 3200, sigma 0.016–0.020 at mid grey.** The lift falls
  by about a tenth at every level, as `k` near 0.97 predicts. A lift
  remains in the deep shadows: about +1.4% at 2⁻⁷ and +10% at 2⁻⁸ in a
  dark frame, against +1.7% and +11% before. That is some other cause,
  not the demosaic's share. Candidates are the model's read-noise fit
  and the clamp at zero ahead of the transform. It is not diagnosed
  here.
- **Z 6III at ISO 400, sigma 0.003–0.004.** Before, the frame was lifted
  1% at 2⁻¹⁰ and 3.5% at 2⁻¹¹. With the share, the shifts stay within
  ±0.4% down to 2⁻¹⁰, with +2% at 2⁻¹¹ over 21 blocks.

Side by side at the X-T20's own exposure, the two denoised crops are
not distinguishable by eye. The change shows in measured levels, not in
texture.

The share is measured on a flat field. In texture, the demosaic keeps
more of the noise along edges than across them, so the share there
differs from the flat-field figure. The bench's textured sets are where
the gains above were measured, and they hold there. A frame whose
denoise is moved by its texture will not be corrected exactly.

### What it costs

The measurement is a 288×288 demosaic, run once per pattern and method
in the process's life: a few milliseconds the first time and a lookup
after that. The GPU's parameters gain one vec4, the share, and its
inverse takes the same form as the CPU reference.
`the_denoise_after_a_demosaic_matches_the_reference` holds it to the
CPU within 1e-4 for the Bayer and X-Trans shares; on this machine the
largest difference was 4e-6.

## A mosaic's noise line under its quiet shadows

Found while checking why the profiled denoise looked best barely over its
least Strength on an X-T20 frame at ISO 3200 (rock and foliage, no flat
area above the shadows).

**The frame's noise read twice the sensor's.** Shot noise per ISO is the
sensor's, not the scene's, so frames of one body at one ISO should read
one slope. Over 77 frames of one X-T20, those with flat areas agree on a
slope of 1.0e-7 per ISO to within 5%, from ISO 320 to 3200. The rock
frame read 1.8, 2.2 and 1.85 times that sigma at mid grey (R, G, B), and
textured frames at ISO 400 up to 3.5 times. Each Strength on such a frame
denoises as twice itself would on a frame read right; the second stage,
the wavelets at their own strength, overshoots at every Strength too.

**Why.** The quietest quarter of each bin's blocks is taken for grain
(§694). On this frame no block above the shadows is flat: its quietest
blocks climb from about 4.5e-4 of variance over level in the shadows to
2.8e-3 at 0.25, ten times its grain at the top. A sensor with no low-pass
filter sees foliage and rock as white at the photosite, so no block
statistic tells it from grain there. The shadows, under 0.02, read close
to the grain.

**The rule.** Noise over level, `a + b / x`, cannot rise with the level;
texture of a fixed contrast adds `t x^2` to the variance and rises with
it. Texture only adds to a bin's quiet variance, so a bin that is clear
of black (three of the line's sigmas) and has 32 blocks or more bounds the
line from above, with a tenth of slack. The bound is drawn only when the
upper half of the bins, by level, still climbs in variance over level by
more than 0.3 of its mean across that half; then the line is the one
nearest the bins (weighted as the mosaic line's first round) that passes
no bound. `under_quiet_bins` and `climb` in `develop/noise.rs`.

Two guards came from review. First, the nearest line is judged only on
the bins the mosaic line kept clear of black, because the crushed bins
are quiet from the clamp, not from low noise. Second, the line keeps a
slope: at least an eighth of the free line's where some line under the
bounds can, and above zero always. Otherwise a flat run of shadows held
at their read noise could take all the shot noise out of the model. The
steepest correction the survey needed was 5.3 times, on DSCF9672's red,
so the floor sits under that. Neither guard moved a frame of the survey.

The gate is what keeps §694's crushed shadows right. A bound alone held
the line of `a_dense_black_background_does_not_draw_the_line` to 0.28 of
its grain: shadows made quieter than the grain by the black's own
handling look, bin by bin, like grain under texture. Their bins step up
out of the shadows and run flat above; texture's keep climbing.

**Measured.** The 77 frames, sigma over the sensor's at mid grey, 225
channels:

| | median | p90 | max | over 1.2 | under 0.85 |
|---|---|---|---|---|---|
| line through every bin | 1.06 | 2.17 | 3.53 | 75 | 0 |
| held under the quiet bins | 1.06 | 1.71 | 3.53 | 68 | 0 |

Frames with flat areas do not move (to the third digit). The rock frame
goes to 1.24, 1.28, 1.23; an ISO 400 frame of foliage from 3.1, 3.3, 2.6
to 1.35, 1.71, 1.50. A synthetic frame textured at one contrast over
every level (`texture_above_the_shadows_is_held_to_their_grain`) reads
+0.94 at worst through every bin and +0.19 held. The estimator's tests
pass, the crushed-black one among them. On the benchmark the estimate
over truth at noise 0.01 goes from 2.06 to 1.99 and CPSNR moves by under
0.1 dB at 0.01, 0.03 and 0.05: its scans are small and mid-toned, and
rarely have the climbing bins.

**What it still gets wrong.** It takes back most of the overestimate,
not all of it: the quiet shadows themselves hold some texture, so the
rock frame still reads a quarter over. A frame as textured whose upper
bins do not climb past the gate (another from the same burst, 1.74, 2.20,
2.01) is left where it was, and the worst channel with it. A database of
each body's noise per ISO, or one learned from a body's frames with flat
areas, is what would read these right; neither is built.

## A new edit starts at Strength 1

With the line held, Strength 0.3 to 0.5 keeps the rock's texture where
it was smoothed before, and 1.5, the benchmark's choice and every new
edit's until now, still smooths it; on a frame of the same body read
right all along, 1.0 and 1.5 smudge foliage that 0.5 keeps. The
benchmark's PSNR rewards a smoothing an eye does not take.

A new edit starts at 1 and writes it, and the slider's reset gives 1, as
the sharpen's iterations went to ten (§784). A state that leaves the
Strength out reads 1.5 (`Noise::STRENGTH_LEFT_OUT`), as every build
wrote it, so a recorded frame keeps its bytes, its id, and its render,
and the golden defaults of schema 10 do not move. The edited mark and
the history's Original take three starts now (`Edit::starts`): this
build's, the one at ten iterations and 1.5, and the one before at twenty
and 1.5. A line from before schema 10 at its own build's start is
untouched only at 1.5. The profiled denoise is off by default, so only a
frame where it is turned on is touched. A preset with the noise section
and no Strength carries 1.5. The engine's automatic Strength, which the
command line and the benchmark use, stays 1.5.

## Tried and not taken

For the lift and the mottle, before the kept share was found:

- **The wavelets' band noise for the demosaic's noise color.** I
  measured each band's variance ratio through AMaZE + VNG4 and scaled
  the shrink's thresholds by it. In the opponent channels the ratio
  runs from 0.03 at the finest scale to 4.7 at the coarsest. The hybrid
  did not move, and the wavelets alone lost 0.1–0.6 dB. Tried again
  for mottle, with the kept share in, raising each band's threshold to
  the demosaic's ratio where that was higher: the ratios after the
  means are 1.7–8 at the coarse scales, for both Bayer and X-Trans,
  against the hybrid's 0.4–1. On flat greys it cut luminance mottle to
  about a third (0.73% to 0.23% of the level at 0.1, at a sigma of 0.03).
  On the bench it was level in PSNR and 1–4% worse in block-mean error,
  also in the smoothest blocks alone. On an X-T20 frame at ISO 3200 it
  could not be told apart by eye. In a photograph the coarse bands hold
  far more signal than noise, so the local shrink keeps them either way;
  only a truly flat field shows the gain.
- **A Wiener second pass, BM3D-style,** with the non-local means'
  answer as its pilot. Every variant lost to the hybrid, by 0.2 to
  0.8 dB.

For the noise line on textured frames:

- **The smallest eigenvalues of the covariance of 6×6 same-color tiles**
  per level bin (Pyatykh, Hesser and Zheng 2013; Chen, Zhu and Heng
  2015): worse, 2.3, 1.7, 2.5 on the rock frame and a median of 1.15.
  The texture is full rank at that scale.
- **A texture term in the line,** `b + a x + t x^2`, all three
  non-negative: the rock frame to 0.99, 0.84, 1.05, but two frames whose
  texture grows faster than `x^2` read no noise at all.
- **The bound without the gate:** fails the crushed-black test.

## What changes for stored edits

- **Process 11.** An edit with the profiled denoise on renders
  differently under the kept share. One with it off can move too: a
  textured frame whose noise line is now held under its quiet bins
  feeds that lower line to the hot-pixel repair and the dual demosaic's
  automatic threshold. A frame whose line is not held, with the
  profiled denoise off, renders as before. The engine's edit recipes
  go to 0x8013 and 0x8014, and the pictures' key goes with them
  (`PROCESS_KEYED` 11). The render gate's kept pictures stay within its
  tolerance; its one profiled case is a small synthetic frame at low
  noise, so the set is renewed under process 11 without a picture
  rewritten.
- **`DEVELOP_RECIPE` 9.** The hot-pixel repair, the dual demosaic's
  automatic threshold, and both denoisers read the noise line by
  default, so kept previews and thumbnails are made again on frames the
  bound moves.
- **Strength.** No stored edit moves: one that leaves the Strength out
  reads 1.5 as before, and one that says it keeps it.
