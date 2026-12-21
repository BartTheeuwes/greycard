# §1006. Grain rendering quality

*2026-12-20*

The roadmap's grain rebuild ("Grain rebuilt to be the best there is")
had no way to tell a better grain from a worse one except the eye, and
"light and dark dots, not crystals" is hard to hold a change to. This
adds that measure first, as agreed in issue 772: what an organic grain
is, as characteristics a test can check, each a measurement and a band
it must fall in. It is test code only, `#[cfg(test)]` in
`crates/greycard-render/src/grain_quality/`, and no pixel changes.
Making the grain meet the bands is the rebuild's work, not this.

The aim is grain that looks pleasant and organic, not a copy of any
film's. Film grain reads as organic, so the characteristics start from
it. But stocks differ widely, and matching one is not a goal here, so
each band keeps what makes film grain read as organic and is wider
than film's figures where there is one. The film figures are the
roadmap's, from flat-field scans of four stocks, but for the tone's,
which come from the manufacturers' datasheets (see Bands and their
sources).

## How grain is measured

A model under test draws its grain over flat patches: 128-pixel
windows of a 6000 by 4000 frame at 1:1, eight of them, far enough
apart that no two share a crystal, a lattice cell, or a hash. A patch
grows, up to 1024, when the grain is too coarse for 24 grain lengths to
fit across it. Each window is drawn at 11 greys, encoded 0.05 to 0.95,
and two colors, a face and a sky. The flat tone is taken off and what
is left is measured. Texture is read on the luma of the grain at mid
grey; tone and mean at every patch. The full plan, for the ignored
tests, is sixteen 256-pixel windows.

`Today` reads today's grain exactly as the export lays it down: the
field at each output pixel's center through `Grain::apply` on the
encoded value. A test exports a flat frame through `export::render` and
holds the harness to it, to one 16-bit step.

## The characteristics

| Characteristic | What is measured | Band |
|---|---|---|
| Uniform | Correlation of the local energy, and of the grain itself, 4 to 16 grain lengths out (3 to 12 for coarse grain) | \|r\| ≤ 0.02 each |
| Gaussian | Excess kurtosis; share of pixels within 0.05σ of zero | −0.3 to 1.0; ≤ 6% |
| Shapeless | Strongest direction's energy over the weakest; strongest frequency over its ring; kurtosis of the steps between neighbors | ≤ 1.1 beyond 3 standard errors; under chance; ≤ 1.0 |
| Tonal | Where the deviation peaks; the deviation at 0.1 and 0.8 as a share of the peak; one hump | Peak at encoded 0.25 to 0.7; 0.15 to 0.65 at 0.1 and at 0.8 |
| Mean | Shift of each channel's mean light, at every patch and Amount | < one 8-bit step (0.13 EV at the darkest patch, 0.02 EV at mid grey), beyond 2 standard errors |
| Scale | Grain written at ½ and ¼ size against the full size averaged down: deviation and length | Ratios 0.8 to 1.25 |
| Color | Correlation between each pair of channels, by the grain's color asked for; each channel's deviation over the three's mean | Color grain 0.15 to 0.75; monochrome grain ≥ 0.999; deviations within 2% of their mean, beyond 2 standard errors, in either |
| Controls | Amount ×½ and ×2; Size ×2 and ×4; Roughness 0 to 1; every band at each | Deviation ±5%; length ±20% above 1.5 px; spread ×1.1 or more |

**Uniform: nothing larger than the grain.** A grain's strength is the
same everywhere, and it averages away as the area grows: Selwyn's law,
that the deviation times the root of the area it is averaged over is
constant, holds only when the grain is uncorrelated past its own size.
The local energy (each pixel's grain squared) catches clumps, where the
grain is strong in places and faint between; the grain's own
correlation catches blotches, a slow field added to it. A Gaussian
field's energy is correlated only as far as the grain itself (its
covariance squared, by Isserlis' theorem), so anything left past four
lengths is a clump. The lags are 4 to 16 grain lengths, the length
where the radial autocovariance falls to 1/e, where the patch is at
least 64 lengths across: fine grain, on patches of 128 or 256 pixels.
Every lag stays inside a quarter of the patch, and a patch grows, by
doubling, only until 24 lengths fit, so coarse grain is read on a patch
24 to 48 lengths across, from 3 to 6 lengths out to 6 to 12: 3 to 12 at
the widest, and narrower still at the largest patch, 1024 pixels.
Clumps are slow, many lengths across, so the narrower window still
catches them (the self-test's clumps are eight lengths across). Issue
594's blotches at Roughness 100 are clumps in this sense.

**Gaussian: no spikes and no gaps.** A pixel's grain is the sum of
many crystals, so it is close to Gaussian. Film measures 0.1 to 0.6
excess kurtosis, and the Boolean model −0.2 to 0; the band, −0.3 to
1.0, takes both with room. A Gaussian has 4% of its pixels within a
twentieth of a deviation of zero; more than 6% means gaps, a sparse
field of bumps with nothing between.

**Shapeless: no shape and no pattern.** From the Hann-windowed power
spectrum: each ring's bins over the ring's mean, so every ring counts
alike, summed in four directions a quarter turn apart. The strongest
over the weakest must be within 1.1 once three standard errors of
chance are allowed, out to 0.7 of the Nyquist frequency, where a
square pixel grid is still round. No single frequency may stand above
its ring by more than chance allows one of tens of thousands of bins
(a one-in-ten-million point of the averaged periodograms' chi-squared,
by Wilson and Hilferty, with a fifth more for the window), so nothing
repeats. And the steps between neighboring pixels must be close to
Gaussian too, kurtosis at most 1.0: a hard edge is a rare large step.

**Tonal: strength follows the tone.** Strongest in the midtones,
rising to its peak and falling from it, within 3% of the peak for the
patches' chance, and a share of the peak in the shadows and the
highlights. Film printed peaks at encoded 0.3 to 0.6, and keeps 0.19
to 0.52 of its peak at 0.1 and 0.22 to 0.63 at 0.8; the band is a peak
at 0.25 to 0.7, and 0.15 to 0.65 at both. The shares are read at 0.1
and 0.8, not at the outer patches, because no print reaches those: its
paper is black near 0.05 and white near 0.85, and its grain vanishes
there, as it does on film where there is no dye to vary. Beyond 0.1
and 0.8 the grain need only keep falling. How the band was derived is
under Bands and their sources. Tone is judged on the encoded value,
the value the eye sees and the one the export adds grain to today, so
any model is measured the same way whatever space it draws in (issue
772, answer 1).

**Mean: the tone stays.** The grain is added to the encoded value, and
the encoding curve bends, so grain even about an encoded value is
brighter on average than the value, and more so where it clips at
black. The curve is sRGB's for every output space: Display P3 and
Rec.2020 use it, and Adobe RGB and ProPhoto are encoded from it
afterwards (`Space::recode`), which keeps the light. Each channel's mean
light, at every patch and at the default and most Amount, must move
less than one 8-bit step beyond twice its standard error from patch to
patch (a coarse grain's own mean over a patch is not quite zero). In
exposure, a step is larger the darker the tone: 0.13 EV at the darkest
patch, encoded 0.05; 0.06 EV at 0.18; 0.02 EV at mid grey; 0.01 EV at
0.95. So the band is loosest in the deep shadows, where grain lifts
the light most, and a shift there that passes it is still under a
seventh of a stop. The step is one on the curve where the grain is added, not in the file's
own encoding, which differs a little for Adobe RGB and ProPhoto. What
is compared is light, so the characteristic holds unchanged for a
grain added elsewhere, in linear light or density; one added with no
mean in linear light keeps the mean by itself, but for clipping.

**Scale: the same at every size.** Seeing a grain at finite
resolution is a filter, and part of what makes it grainy (Newson et
al.). A smaller export is the full size seen from further off, so its grain
must be the full-size grain averaged down: once a pixel holds many
grains, a quarter-size export keeps about a quarter of the deviation,
as Selwyn's law says. The deviation and the correlation length at ½
and ¼ size, over the full size's averaged down by a box filter, must
be within 0.8 to 1.25.

**Color: as the edit asks.** A color negative's three dye layers
share part of their grain: color film measures channel correlations
of 0.17 to 0.64. Three independent grains read as chroma noise; one
grain for all three adds no color. Which a picture gets is the edit's
to choose (issue 772, answer 3): a black and white picture always has
monochrome grain, and a color picture has color grain unless the user
chooses monochrome. So there are three cases, and the harness measures
each as its own (`Case`), telling the model which grain is asked for:

| Case | Picture | Grain | Band |
|---|---|---|---|
| `COLOR_IMAGE_COLOR_GRAIN` | Color | Color, partly shared | 0.15 to 0.75 |
| `COLOR_IMAGE_MONO_GRAIN` | Color | Monochrome | ≥ 0.999 |
| `MONO_IMAGE_MONO_GRAIN` | Black and white | Monochrome | ≥ 0.999 |

Monochrome grain must be one grain, short of rounding. That bar has to
be that high: today's tabular grain correlates at 0.983 to 0.992, and a
band of 0.99 would pass it on two pairs of channels of three. A black
and white picture's patches are its greys, the face and the sky as
their luminance.

Correlation alone misses one flaw: the same grain, stronger in one
channel than another, red at 1.05 and blue at 0.95, correlates at 1.0
and still tints the grain, its bright grains reddish and its dark ones
bluish. Partly shared grain has the same gap. So in every case each
channel's deviation at mid grey, a neutral grey, must be within 2% of
the three's mean, beyond twice its standard error from patch to patch.
Monochrome grain is equal to rounding; the reference's color grain
reads within 0.6%, and today's grain within 0.9%, so the band is not
what today fails. For color grain the standard error grows with the
grain: twice it is 0.006 at the default Size and 0.013 on the coarse
grain of Size 2‰, so there an imbalance under about 3% is within
chance.

**Controls: each does one thing and keeps the rest.** The Amount
scales the deviation (within 5% at ×½ and ×2), the Size scales the
length (within 20% at ×2 and ×4, where the grain is over 1.5 pixels
long; below that the pixel sets it), and the Roughness widens the
spectrum, its spread of frequency about the mean over the mean at least
1.1 times as wide at 1 as at 0, as a wider spread of crystal sizes does
(issue 772, answer 5). Every other band must hold at each of those
settings.

## How the harness keeps itself honest

A band is worth having only if a grain can meet all of them at once,
and if each measurement catches what it is for. The tests show both:

1. **A reference meets every band**: in each of the three cases at
   the default and most Amount, and with monochrome grain at ½ and ¼
   size and at the ends of every control.
   It is Gaussian white noise on the full-size pixels, blurred by a
   Gaussian of the Size; the sum of three at sizes the Roughness spreads
   apart; partly shared by the channels at 0.4 where color grain is
   asked for, one grain where monochrome; box-averaged over each output pixel; added
   at a strength that follows the tone as film printed does (peaking at
   0.41, a third of its peak at 0.1 and at 0.8, none at black and white),
   less the offset that keeps the mean light. It is not a proposal for greycard's grain: it is slow and
   knows nothing of crystals. It only shows the bands can all be met.
2. **Each measurement catches its flaw.** The reference with one flaw
   put in fails the characteristic the flaw belongs to: clumps and
   blotches (uniform); spikes and hard edges (Gaussian); stretching,
   tiling, and hard edges (shapeless); a flat tone weight (tonal); no
   mean offset at 200% (mean); point sampling (scale); and for color,
   where color grain is asked for, one grain or three, and where
   monochrome is, in either picture, color grain or three; and in
   every case, the grain asked for, a twentieth stronger in red and
   weaker in blue.
3. **Today's grain fails where it is known to**, its color in each of
   the three cases. These tests are the known bad the bands are held
   to; the rebuild deletes them.
4. **The published model passes where its paper says it does.** The
   analytic grain of Zhang et al., the filtered Boolean model in closed
   form, passes uniform, Gaussian, shapeless, and the mean at a full
   Amount. It fails where the paper stops: tonal (its strength follows
   the Boolean model's own curve, a negative's, and keeps two thirds of
   its peak at 0.1 and 0.8 where film printed keeps a third), color (a
   grain a channel, in every case), the mean at 200% (no offset), scale
   (its pixels are the output's, so a smaller export is smoother and
   its grain longer), and controls (no Roughness). That the
   measurements agree with the literature is a check on them.
5. **The full check**, `#[ignore]`d: today's grain through every band
   at the full plan, both kinds, at the defaults, the ends of each
   control, with color grain; and with monochrome grain in a black and
   white picture, at the default and most Amount. Monochrome grain in a
   color picture, which the edit does not offer yet, is measured, in
   the report and the tests above, but left out of the full check for
   now. It fails today. The change that makes the grain meet the bands
   turns it on.

## Running the tests

The harness's tests come in two kinds: the everyday tests, which CI
runs, and three `#[ignore]`d ones, run by hand when wanted: the full
check and the report here, and the tone band's derivation in
`greycard-film`.

### The everyday tests

Sixteen tests: items 1 to 4 above, the check against the export, and
the FFT's own. They run wherever the crate's tests run: `cargo test`,
`cargo nextest run`, and CI, whenever a change reaches
`greycard-render`. To run them alone:

```sh
cargo test -p greycard-render --lib grain_quality
```

They stay quick, as issue 772 asked: about 4.2 s in a debug build,
about 55 s of one core's work, and half that in CI, which builds at
`opt-level = 1`. What needs no color is measured with monochrome grain,
which is a quarter of color grain's drawing: the flaws other than
color's, the scale, and the controls.

They are all pass or fail. A failure prints the report of the model
that failed (see below), with the characteristic, its figures, and its
band. What a failure means depends on the test:

- **The reference fails a band** (`the_reference_…`): the bands can no
  longer all be met at once. A band or a measurement was changed so
  that it contradicts another; the change is wrong, not the reference.
- **A measurement misses its flaw** (`each_measurement_catches_its_flaw`,
  `color_catches_…`): it no longer catches what it is for, and would
  pass the grain it should fail.
- **Today's grain passes where it should fail** (`todays_grain_…`): the
  grain got better there. That is the rebuild's progress, not a bug:
  take the assertion out, and see the full check below.
- **The paper's grain changes its verdict**
  (`the_papers_grain_passes_where_it_says`): a measurement no longer
  agrees with the literature.
- **The harness reads the export wrong**
  (`the_harness_draws_the_exports_grain`): the export's grain changed
  and `Today` no longer draws what it does. `Today` follows the export.

### The full check

```sh
cargo test --release -p greycard-render --lib \
    grain_quality::tests::todays_grain_meets_every_requirement \
    -- --ignored --nocapture
```

Item 5 above: today's grain through every band at the full plan,
both kinds, the defaults and the ends of each control, with color
grain, and with monochrome grain in a black and white picture. It
takes about 4 s in a release build; a debug build is slower many times
over. It fails today, and is meant to until the grain is rebuilt.

It prints every setting's report as it goes, then the failures, one a
line, as the case in brackets, the model, the characteristic, its
figures, and the band:

```text
74 failed:
[Color image, color grain] greycard-today: Cubic amount 1 size 0.5 roughness 0.5: Gaussian FAIL: excess kurtosis 1.62 ((-0.3, 1.0)), near zero 9.5% (≤ 6%)
…
[Color image, mono grain] greycard-today: Cubic: Scale FAIL: 1/2: deviation 1.55, length 0.94; 1/4: deviation 2.77, length 0.97 ((0.8, 1.25))
```

The count is the measure of a rebuild's progress: 74 on master at d360bd69.
Run it before and after a change to the grain. When it passes, take
its `#[ignore]` off and delete the tests of today's
grain's failures (item 3), so CI holds the grain to every band from
then on.

### The report

```sh
cargo test --release -p greycard-render --lib \
    grain_quality::tests::report_every_model \
    -- --ignored --nocapture
```

Every model's figures, for setting or checking a band and for
comparing grains. About 3 s in a release build. It never fails; it is
read, not passed. It comes in two parts:

- **The models**: the reference, today's grain at a few settings, and
  the paper's, each in every case, then the scale of three of them.
  These are the grains' own figures.
- **Self-test: does each measurement catch its flaw?** Not a grain
  under test, but the harness checking itself: the reference with one
  flaw put in on purpose (`reference with Clumps put in`), in the case
  where it is a flaw. Each must FAIL the characteristic its flaw
  belongs to, and each block ends with a line saying whether it did
  (`self-test: Uniform caught Clumps`, or `MISSED`). A flaw may fail
  other characteristics too: clumps, for one, also make the grain less
  Gaussian, and its steps between neighbors uneven. Those FAILs are
  expected, and say nothing against the reference.

Each block is one model in one case, the case first, in brackets:
`Color image, color grain`, `Color image, mono grain`, or `B&W image,
mono grain`. Scale, judged across sizes, is a line of its own with
the case it is read in, as are Controls in the full check.

```text
[Color image, color grain] reference: amount 1 size 0.5 roughness 0.5
  deviation 0.0244, length 1.36 px, spread 0.582, patches 128 px
  tone deviation 0.05:0.0035 0.1:0.0083 … 0.95:0.0006
  Uniform pass: energy correlation 0.0001 (|·| ≤ 0.02), far correlation 0.0000 (|·| ≤ 0.02)
  …
```

- **deviation**: the grain's standard deviation at mid grey, encoded:
  its strength.
- **length**: where its autocorrelation falls to 1/e, in pixels: its
  size.
- **spread**: its spectrum's spread of frequency about the mean, over
  the mean: what the Roughness widens.
- **patches**: the side of the windows it was measured over, grown for
  coarse grain.
- **tone deviation**: the deviation at each grey, which the tonal band
  reads.
- Then one line a characteristic, pass or FAIL, with its figures and,
  in brackets, its band.

To score a grain that is not here, another editor's or a candidate for
the rebuild, implement `Model` for it and add it to the report's list.

### The tone band's derivation

```sh
C=~/.cache/greycard/film
GREYCARD_FILM_DATA=$C/spektrafilm-3bb2c2d \
GREYCARD_FILM_EXTRA=$C/darktable-spektrafilm-b15cfe1 \
cargo test --release -p greycard-film --test grain_tone \
    -- --ignored --nocapture
```

Where the Tonal band comes from, and the check that film printed
still meets it: run it when the band, the film model, or the profiles
change. About a minute in a release build.

It reads film profiles, which are not in the repository. The simplest
way to get them is greycard's own download (Settings, Film,
Download), which keeps both folders above in the cache folder
(`~/.cache` on Linux, `~/Library/Caches` on macOS, `%LOCALAPPDATA%` on
Windows, or `$XDG_CACHE_HOME`):

- `GREYCARD_FILM_DATA`, needed: spektrafilm's pack, the folder holding
  its `profiles/`, `filters/`, and `luts/`; also upstream's
  `src/spektrafilm/data` at commit 3bb2c2d.
- `GREYCARD_FILM_EXTRA`, optional: more folders of profiles, as a path
  list (`:` between them, `;` on Windows). darktable-spektrafilm's
  black and white profiles (Double-X, and the 2302 print film) come
  with the download; also its `packs/0.3.3/profiles` at commit
  b15cfe1. Without them, the test measures color film alone. Negs'
  black and white profiles (`data/profiles` at d3d6a6e) want the
  reader pull request 786 brings; until it lands they are skipped,
  and said so.

It prints three parts:

- **Sigma D against density**: for VISION3 500T and 50D, each layer's
  granularity at densities 0.05 to 1.5 above its base, as a share of
  its granularity at 1.0, from the datasheet and from the model, the
  model at two settings of its uniformity; and each curve's Tonal
  figures on one paper.
- **Tonal**: every pairing, a line each: the grey the grain peaks at
  (and, in brackets, along the curve), its share of the peak at 0.1 and
  0.8, whether it is one hump, the darkest and lightest output the
  print reaches, and the deviation at each of the harness's greys as a
  share of the peak (`-` where the print does not reach the grey).
- **What each group spans**: the same figures' range over color
  negatives (the sheets' grain, and the model's), black and white
  negatives on each paper, and slides.

It fails if any color negative on any paper, or black and white on
2302, falls outside the band. A failure after a band change means the
band no longer holds film printed; after a change to the film model or
the profiles, that film moved, and the band may want moving with it.

## What it finds today

At the defaults (Amount 100%, Size 0.5‰, Roughness 50%), on master at
d360bd69:

- **Gaussian**: cubic grain's kurtosis is 1.6 with 9.4% of pixels at
  zero; tabular's 5.6 with 55%. Cubic at Roughness 100 is at 3.4.
- **Tonal**: 0.61 to 0.62 of the peak at 0.1 and 0.90 at 0.8, where
  film printed keeps about a third: the weight never falls below 55%.
- **Mean**: at 200%, grain lifts the darkest patch (encoded 0.05) by
  1.45 8-bit steps for cubic grain, 0.18 EV, and 2.9 for tabular,
  0.36 EV: about a third of a stop.
- **Scale**: drawn at each output pixel's center, so at ¼ size the
  deviation is 2.8 times what averaging leaves.
- **Uniform**: cubic grain at Roughness 100 clumps (energy correlation
  0.030).
- **Shapeless**: tabular grain, and cubic from Size 2‰, have hard
  edges (edge kurtosis 1.8 to 3.9).
- **Color**: nearly one grain with a tint, correlation 0.93 to 0.99,
  whatever is asked for, though as strong in each channel (within
  1%). That is too little color for color grain and
  too much for monochrome. There is no choice of the grain's color
  today, and the grain is added after the black and white conversion,
  so the conversion never reaches it: a black and white picture gets
  tinted grain.

Cubic grain at the defaults does pass Uniform, Shapeless, and Mean,
so the bands do not fail it everywhere.

## Bands and their sources

Datasheets are enough to set the bands, since the bands are wide, and
real scans stay the final judge when the grain itself is rebuilt (issue
772, answer 2). The film figures are the roadmap's scans, but for the
Tonal band's, which are derived from the datasheets here.

### The Tonal band, from datasheets

How strong grain is at each tone of a picture is the negative's grain
at each density, carried through the print. Datasheets give the first
half rarely: most give one RMS granularity, at a density of 1.0 and a
48 µm aperture (ISO 10505), and Kodak's newer still-film sheets give a
Print Grain Index instead, on another scale. Of the 26 datasheets read
for this (Kodak, Fujifilm, Ilford, and Agfa, color and black and
white, Double-X among them), no still-film sheet gives granularity at
any other density. Two of Kodak's motion-picture sheets do: VISION3
50D and 500T draw each layer's sigma D against the exposure over
their characteristic curves, as vector drawings that read off exactly
(250D's are pictures, so it is left out). The characteristic curves
are on the sheets, and spektrafilm's profiles are made from them (the
profiles say so), the papers' included.

So the derivation, `greycard-film`'s `tests/grain_tone.rs`:

1. Each stock is printed on each paper at the grey match greycard's
   Film section uses, sRGB out and encoded. At each tone, the output's
   change with each layer's density, times that layer's sigma D, is
   the grain's deviation in the picture; three color layers in
   quadrature, a black and white film's one emulsion as one. It is read
   on the encoded luma, as the harness reads it.
2. The sigma D is the sheet's own for VISION3 50D and 500T, against the
   sheet's own densities. For every stock, it is also the film model's
   grain (spektrafilm's particle model), measured on flat frames.
3. The model is held to the sheets. On the negative they differ in the
   toe: the sheets' granularity rises at the lowest densities (1.3 to
   1.85 times its value at 1.0, at 0.1 to 0.25 above the base) where the
   model's falls (0.8 to 1.35). From 0.5 to 1.25 they agree to 0.22
   (0.05 typically), and at 1.5 to 0.51 (0.13 typically). The print
   squeezes both ends of the negative into the deepest shadows and the
   lightest highlights, so in the picture the two agree to about 0.1,
   the same stock on the same paper: the peak within −0.11 to +0.05,
   the share at 0.1 within −0.04 to +0.09, at 0.8 within −0.09 to 0.
   The model's uniformity, its one setting not from a datasheet, moves
   the peak by 0.1 at most and the shares by 0.04 between 0.9 and
   0.999. So the model stands in for the curves the other sheets do
   not have.

What it finds, on six color papers (Endura Premier, Portra, Supra and
Ultra Endura, Ektacolor Edge, Crystal Archive Type II) and two black
and white ones:

| Film, printed | Peak at | At 0.1 | At 0.8 |
|---|---|---|---|
| Color negatives, the sheets' grain (VISION3 50D, 500T) | 0.30 to 0.52 | 0.23 to 0.52 | 0.23 to 0.37 |
| Color negatives, the model's grain (16 stocks) | 0.30 to 0.55 | 0.19 to 0.49 | 0.22 to 0.41 |
| Black and white on 2302 (7 stocks) | 0.42 to 0.60 | 0.19 to 0.38 | 0.36 to 0.47 |
| Black and white on Multigrade grade 2 (7 stocks) | 0.31 to 0.66, two humps | 0.05 to 0.10 | 0.55 to 0.63 |
| Slides, scanned (5 stocks) | 0.50 to 0.67 | 0.44 to 0.51 | 0.54 to 0.70 |

The peak is along the curve, the shares are of the peak at the
harness's greys. The darkest output a print reaches, its paper's black
through the film's base, is 0.02 to 0.07 on the color papers, 0.05 to
0.18 on 2302, and 0.09 to 0.14 on Multigrade; the lightest, its
paper's white, is 0.80 to 0.89. That is why the shares are read at 0.1
and 0.8.

The band, a peak at 0.25 to 0.7 and 0.15 to 0.65 at 0.1 and 0.8, is
what color negatives on every paper and black and white negatives on
2302 span, widened a little as the other bands are, and the test
holds them all to it. Black and white needs no band of its own. The
band does not hold Multigrade: its curve has a second hump, which the
same stocks on 2302 do not, so it is the paper's, and its black sits
on the 0.1 patch. Nor does it hold slides, scanned, whose grain is a
negative's with no print to narrow it, as the Boolean model's is. The
roadmap's scans' 0.2 to 0.4 at the ends falls inside the band.

The stocks are spektrafilm's color negatives, slides, and papers, and
darktable-spektrafilm's Double-X and 2302. Negs' black and white
stocks (Tri-X, HP5 Plus, FP4 Plus, Delta 3200, T-MAX 100, Acros II) and
Multigrade paper, CC BY-SA from Fotufilm and spektrafilm's method,
were read with the reader pull request 786 brings, which takes their
one-channel rows (`greycard-film` on master does not yet); the black
and white figures above are theirs, and Double-X's on 2302 is the one
master's reader reproduces. Two things the pack lacks were stood in for: the
tungsten films' taking light (a 3200 K black body), and the cine
print films' projector lamp (2383 and 2393 are left out).

## Limits

- Flat patches only. How grain sits on edges and detail is not
  measured.
- Texture is judged on luma at mid grey; color at mid grey too.
- Scale and controls are judged with monochrome grain in a color
  picture; neither depends on the grain's color.
- Monochrome grain in a color picture is measured but not in the full
  check: the edit has no such choice yet.
- The channels' balance is read at a neutral grey only, and held
  equal. A film's three layers differ in granularity, so a grain that
  follows one film's layers would want a band of its own.
- The GPU grain is not read here. It is checked against the CPU grain
  elsewhere (issue 772, answer 4).
- The Tonal band is film printed's. A negative scanned and inverted, or
  a slide, keeps more grain in the highlights and peaks lighter; if the
  grain is ever asked to look like a scan, that is another band.
- The Tonal band rests on two datasheets' granularity curves, and on
  the film model's grain where there are none. It is read through
  spektrafilm's profiles, not the sheets' drawn curves, but for the two
  VISION3 sheets.

## Sources

- Newson, Galerne, Delon, *Stochastic Modeling and Resolution-Free
  Rendering of Film Grain*, HAL preprint hal-01358392, 2016. The
  Boolean model of grain, and seeing it as a filter.
- Newson, Faraj, Delon, Galerne, *Realistic Film Grain Rendering*,
  IPOL 2017, doi:10.5201/ipol.2017.192. Its Monte Carlo rendering.
- Zhang, Wang, Tian, Pappas, *Film Grain Rendering and Parameter
  Estimation*, ACM Transactions on Graphics 42(4), 2023,
  doi:10.1145/3592127. The filtered Boolean model's covariance and
  variance in closed form (their eqs. 4 and 13), checked here as
  `Analytic`.
- ISO 10505, RMS granularity, and the manufacturers' film datasheets.
- Kodak, *KODAK VISION3 500T Color Negative Film 5219/7219*, technical
  data H-1-5219t, November 2007, and *KODAK VISION3 50D Color Negative
  Film 5203/7203*, H-1-5203t, July 2015: their Diffuse rms Granularity
  Curves, read off the sheets into `tests/grain_tone.rs`.
- Andrea Volpato, spektrafilm (GPL-3.0-or-later; its profiles CC BY-SA
  4.0), the film model and the stocks' and papers' profiles, made from
  their datasheets; darktable-spektrafilm's black and white profiles;
  and Negs (github.com/noahhaasis/negs), its black and white profiles,
  some adapted from Fotufilm by MUAStudio, CC BY-SA 4.0.
- Wilson and Hilferty, *The Distribution of Chi-Square*, PNAS 17, 1931,
  for the spectral peak's chance limit.
