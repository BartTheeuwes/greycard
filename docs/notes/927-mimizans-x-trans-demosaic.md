# §927. Mimizan's X-Trans demosaic

Dragan Bojovic's Mimizan treats an X-Trans mosaic as a sampled signal
instead of interpolating it: luminance and two chrominances, each
modulated onto its own carriers by the 6x6 tile, separated by a
least-squares solve. Its paper is `docs/PAPER-XTRANS.md` in
<https://github.com/Draganito/mimizan>, and its code is the crate
`mimizan-lab-xtrans`. Both are GPL-3.0-or-later like ours, so the method
can be ported with attribution. This section brings it in as a CPU
reference, `develop/mimizan.rs`, with its own tests, and offers it as
`mimizan`, a demosaic method for X-Trans frames, in the editor's menu,
in presets, and on the command line.

## What was ported

The port follows Mimizan's code at commit 3211a064 (0.99.21). The paper
describes 0.99.18 and says that where the two differ, the code is
right. The file header names the source files and the author, and
says what was changed and when, as section 5(a) of the GPL asks.

The steps and constants are Mimizan's:

- The model `m = L + C1·pg + C2·pd` with `g = 5/9`. `pg` has eight
  carriers (2/9 on the diagonals, 1/9 on the axes) and `pd` has four
  (1/3, 1/6 c/px beside Nyquist). A test pins both.
- One 36x36 Hermitian solve for each set of frequencies the tile ties
  together, in windows of 960 px with 48 px margins and reflect-101
  edges. A set's covariance depends on the prior and the window size,
  not on the picture, so it is factored once for each prior. The
  covariance falls into blocks (four of nine, or two of eighteen when
  red and blue noise differ), each factored on its own. A test holds
  the block factor to a dense solve.
- The prior: power laws with a knee at 0.01 c/px, white noise, a
  Gaussian lens, and the red and blue noise as a power of the balance.
  It is found by Nelder–Mead on Whittle's likelihood over up to nine
  windows and every eighth set, from four starts, with the weak holds
  on the shares and on the color exponent.
- A bank of 21 priors around the one found, weighed per pixel by
  `exp(−10·(score − best))`, where the score is
  `ln(Gaussian₆(m·G⁻¹m)) + log det G`.
- The slow means (σ = 24 px) held out and put back. The edge step
  (one round, its keep test on the luminance's roughness). The
  separation runs under the sRGB curve, and the result is brought back
  to light channel by channel. The means are lifted in light when the
  search finds the colors' noise different.

## Departures

All of these are also in the file header.

- **It is a demosaic, not a converter.** It takes the engine's
  normalized, balanced samples, and the balance comes in as `gains`.
  Without gains the noise is the same for every color and the lift in
  light does not run. This is what Mimizan does with a balance of one.
- **Edges.** Mimizan crops to the largest frame whose edges are mirror
  lines of the tile, which removes at most seven columns and seven
  rows. We cannot crop, so those rows and columns, and any frame under
  24 px, are demosaiced bilinearly.
- **One plain path.** The port has no GPU kernels, lanes or staged
  sets. The weights use logs and exponentials and are kept as running
  sums. Each covariance entry gets the same sums as Mimizan's, in a
  different order, so the covariances agree to rounding, not to the
  bit.
- **The bank's evidence is smoothed over the frame.** Mimizan smooths it
  in each window, margin and all. The weights therefore differ within 18
  px of a window's seam and of the frame's edge. With this port changed
  to smooth in each window, the sRGB pictures of eight X-Trans raws moved
  by at most 0.86 of 255 near a seam and 5.8 at the frame's edge. Which
  is better at the edge was not measured.
- **Single precision in the bank.** The spectra, solves and transforms
  of the bank are in single, with the factors made in double and
  rounded. Mimizan's processor path is in double. See Speed below.
  A pivot lost to rounding is floored at half the least noise, where
  no true pivot can be, instead of Mimizan's 10⁻³⁰⁰, which single
  precision would make zero. No prior the search can reach has needed
  it.
- **Clamp.** Output is clamped to `0..=max(1, largest sample)`, as the
  other demosaics are. A sample that is not a number is taken as 0, or
  as the brightest of the rest when it is +∞, before anything else:
  through the transforms it would reach every pixel of its window.

## As a method

`DemosaicMethod::Mimizan` is listed for X-Trans after the Markesteijn
pair, so the default stays `markesteijn-3`. Like every other method,
a Mimizan choice on a Bayer frame resolves to that frame's default.
The develop now passes its white balance gains to the demosaic through
`demosaic_cfa_balanced`. Mimizan reads them as the extra noise of red
and blue, and the other methods ignore them. `demosaic_cfa_with` keeps
its signature and passes no gains.

In the edit it is `Demosaic::Mimizan`, written as `mimizan`. That is a
variant after schema 10, so it takes a feature level, 25, with its
`LATER` line in the census and no schema bump. 23 and 24 are promised
to two other changes, and the test that no level is skipped lists them
until they land. An earlier build reads the name loosely as the
default, so it opens such a file read-only and develops it with
Markesteijn. The tests' "file from a newer build" fixtures move to 26
in every crate that has one. The menu shows the engine's names untranslated,
so the choice adds no translatable text.

It came in with no device version; [the GPU's](935-mimizan-on-the-gpu.md)
followed. Where the CPU runs it, the viewport, the prefetch, and the
export can stop it part way: the walk's give-way
(`Hold::give_way_inside`) is asked after the search, before each of the
21 priors, and before and after the second step. At 24 megapixels the
priors are about 0.6 s apart, and the longest wait between two asks is
about 2.5 s, where the color means and the windows' spectra are taken,
against 20 s for the frame. A stop drops what was made and keeps
nothing. `demosaic_mimizan_until` and `demosaic_prepared_until` take
the ask; the other demosaics never ask it.
The reduced develop bins in the demosaic's place as before.

## Speed

Measured with `greycard develop` in release on a 24-megapixel X-T
frame (6000x4000) on a Ryzen 5 5600X (six cores, twelve threads).
Markesteijn-3 develops the frame in 2.4 s with a peak of 0.75 GB.

As first ported, Mimizan took 57 s and peaked near 6 GB. The bank of
21 priors was 51 s of that. Every prior took each of the 35 windows'
forward transforms again, copied its windows into the frame in one
thread, and scattered each window's solved sets through a list of
tuples in one thread. Each window's `G⁻¹m` went back in a transform of
its own. The color counts of the slow means were three full lowpasses
of 145 taps.

The bank now takes each window's spectrum once, gathered by set: about
316 MB for this frame. That is cheaper than holding the factors for
every prior so the windows could go outside, since with red and blue
noise apart a set is one block of 666 entries and 21 priors would hold
about 3.5 GB. For each prior it solves the sets in parallel and fills
the spectrum row by row from the set that holds each bin (or its
mirror's conjugate), with per-column tables in place of divisions. Two
windows' `G⁻¹m` go back in one transform, as in Mimizan. The transforms
reuse their scratch and turn the columns over in strips. The counts are
taken once per place in the tile, which is exact where the tile mirrors
at the frame's edges, and a test holds them to the lowpass bit for bit.

The develop now takes 27.3 s with a peak of 1.85 GB. Its 16-bit output
is the same in every pixel as the first port's. Timed just before the
per-column tables, which took the develop from 28.4 s to 27.3 s, the
separation's 25 s were: the bank's solves 3.1 s, its gathers 3.5 s, its
inverse transforms 4.4 s, copying into the frame 1.7 s, the weights
with their σ = 6 lowpass 3.6 s, the slow means 2.1 s, the edge step
2.1 s, and the search 1.2 s. Mimizan reports 29 s for its estimator on 26 megapixels
on a Ryzen 7 5700U held at 1.8 GHz.

Two more changes keep every number as it was:
- The weights take the σ = 6 lowpass along the columns a row at a time
  and weigh that row at once, so the level is never a plane of its own.
  The chroma goes into the frame in one pass.
- A transform back keeps only a window's core: every row is
  transformed, but only the core's columns, and only the core's rows
  are turned back. A test holds the core to the whole transform bit for
  bit.

Together they take the develop to 25.8 s, with a peak of 2.0 GB, and the
output is still the same in every pixel.

The bank then went to single precision. The factors are still made in
double, where the covariances can be badly conditioned, and rounded.
The spectra, solves and transforms are in single. The search, the
weights, the slow means and the edge step stay in double. This took the
develop to 20.3 s (a fifth less) and the peak to 1.7–1.9 GB. Of the 72
million 16-bit samples, 12,803 (0.018%) moved, each by exactly one step,
and none by two. Two runs agree with each other in every sample. For
scale, Markesteijn-3 differs from Mimizan on this frame by 76 steps on
average. The test of the factor now holds the solve's residual against
the right side's size; it measures 4·10⁻⁸.

The device version is [its own note](935-mimizan-on-the-gpu.md).

## Dependency

The windows are transformed by `rustfft` (MIT OR Apache-2.0), the
library Mimizan uses. Adding it made cargo re-resolve some unrelated
Windows crates in the lock file. The lock instead carries only
rustfft's four entries, and `cargo build --locked` accepts it.
