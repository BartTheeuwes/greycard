# §1158. The Film section's grain, measured (2026-12-30)

*2026-12-26*

The grain quality harness (§1006) measured today's grain and a
reference. The Film section has its own grain, spektrafilm's particle
model on the film's density (`greycard-film`'s `grain`). This runs the
same requirements on it, as `FilmGrain` in
`crates/greycard-render/src/grain_quality/models/film.rs`, from an
ignored test:

```sh
GREYCARD_FILM_STORE=~/.cache/greycard/film \
cargo test --release -p greycard-render \
    grain_quality::tests::film_grain_meets_every_requirement \
    -- --ignored --nocapture
```

`GREYCARD_FILM_STORE` names greycard's own film download (Settings,
Film, Download). The test reads it as the Film section does, couplers'
presets and profile packs included, so the Negs slides take their
presets. About 80 s in a release build.

## What it measures

Six films, two of each kind, all of them offered by the Film section:

- Color negatives, from spektrafilm: Portra 400, the section's first
  pick, and VISION3 50D, on Portra Endura. 50D is the one offered
  stock whose datasheet granularity curves the Tonal band was derived
  from (§1006). Its pair there, 500T, is not offered: the pack has no
  table for its tungsten light.
- Slides, scanned, from Negs: Provia 400X and Velvia 50.
- Black and white, from Negs: Delta 3200 and HP5 Plus, on 2302, the
  print film the Tonal band holds black and white to.

Each film is measured in the case its own picture asks for. A color
film's grain is measured in a color picture, as color grain. A black
and white film's is measured in a black and white picture, as one
grain for all channels.

Of the controls, the Film section's grain has the Amount alone, 0 to
200% of the stock's own, so Controls reads the Amount and not the Size
or the Roughness. Each film is measured at 100%, the default, and at
50% and 200%, Controls' ×½ and ×2, the second the slider's end. The
Amount is applied as the develop applies it (`GrainParams::at`), and
at 100% that is the stock's own grain, to the bit.

One more check is the film's alone: whether its grain keeps the
density's mean (Unbiased, below).

## How the film is drawn on a patch

The film is set up as the develop sets it up (`greycard-engine`'s
`film_for`): upstream's spatial passes for the stock, on a 35 mm
frame, the print exposure at greycard's grey match, on the folded path.
The output is sRGB, encoded. The develop hands linear Rec. 2020 to the
finish instead, which encodes it, so the two are the same for a grey.

- **The grain is what the Grain adds, at its Amount.** Each patch is
  rendered with it and without, and the difference is laid on the
  tone. The
  viewing glare's random veil is in both renders, so it cancels. The
  scanner's unsharp mask stays, and it sharpens the grain.
- **Halation and the couplers' diffusion are left out.** On a flat
  field they change nothing: the halation is renormalized, and the
  diffusion spreads a flat inhibition. Leaving them out drops their
  reach, which for the couplers is a fifth of the frame.
- **A tone's patch is the scene that prints to it.** The film draws
  its grain on its density, not on the output. So the model first
  finds the neutral grey whose print has the tone's luma, then the
  color whose print is the tone. Where the print cannot reach a tone,
  the grain is the print's at its nearest, laid on the tone asked for.
  The test prints where each film reaches. Every film reaches 0.1 to
  0.8 but one: Delta 3200's black on 2302 is 0.18, so its figure at
  0.1 is its grain at 0.18. The whites stop at 0.83 to 0.89.
- **Each patch is a frame of its own.** It has a margin of every
  pass's reach, and the seed changes with the window's place. A whole
  6000-pixel frame would be 288 MB a tone. The grain is a hash of the
  seed and the pixel, so the patches are independent.

## Unbiased: the grain's own mean

Mean asks whether a patch's tone moves when the grain is switched on.
It treats the grain as a black box, so it cannot tell two causes apart:

- The grain's mean is right, but the print's curve bends the spread of
  the grain into a shift of light.
- The grain's mean itself is off.

Mean also reads only the harness's 13 patches. A shift that swings
between them can pass.

Unbiased reads the second cause alone, at many more tones
(`FilmGrain::bias`). At every eighth of a stop whose print falls
within the harness's greys, it develops 16 flat frames 128 pixels
across with the grain, each with its own seed and with the grain's
reach left out at the edges. It prints the mean of the grained
density, and compares that with the print of the density without the
grain. It reads the shift in the print, so its unit is the Mean's,
and holds it to the Mean's band: one 8-bit step beyond two standard
errors.

The harness has no such check for other grains. It is the film's
because the film's grain has a density to be unbiased on.

At the full plan, at 100%, on master at e56532d5:

| Film | Uniform | Gaussian | Shapeless | Tonal | Mean | Unbiased | Color | Scale |
|---|---|---|---|---|---|---|---|---|
| Portra 400 | pass | pass | pass | pass | pass, 0.99 | FAIL, 1.15 | FAIL | FAIL |
| VISION3 50D | pass | pass | pass | pass | pass, 0.97 | FAIL, 1.18 | FAIL | FAIL |
| Provia 400X | pass | pass | pass | pass | pass, 0.98 | pass, 0.05 | FAIL | FAIL |
| Velvia 50 | pass | pass | pass | pass | FAIL, 2.68 | FAIL, 2.74 | FAIL | FAIL |
| Delta 3200 | pass | pass | pass | pass | pass, 0.58 | pass, 0.60 | pass | FAIL |
| HP5 Plus | pass | pass | pass | pass | FAIL, 1.24 | pass, 0.68 | pass | FAIL |

The Mean's and Unbiased's figures are the largest shift, in 8-bit
steps; the band is 1.

The texture is film's. Excess kurtosis is -0.03 to 0.00, 4.0% of
pixels are near zero, nothing is anisotropic or repeats, and the
strength follows the tone: it peaks at 0.4 to 0.6, with 0.21 to 0.40
of the peak at 0.1 and 0.35 to 0.54 at 0.8.

The grain's size is the same for every stock: a length of 0.88 px and
a spread of 0.45. Only its strength differs, from 0.025 (Velvia 50) to
0.048 (HP5 Plus) at mid grey. Upstream gives the grain's last
blur and the scanner's unsharp mask in pixels, and at this pitch they
set the size, not the stock's crystals.

- **Scale** fails the same way for every film: 0.71 of the deviation
  at half size, 0.63 at a quarter, and lengths 1.3 times as long. The
  same pixel-sized blurs cause it. A print made at half size is
  smoother than the full print made smaller, by the blurs' own
  factor. An export prints the frame at its own size and makes it
  smaller after, so it does not show this. The window's quick round
  and the binned pictures print at their own size, so a zoomed-out
  view shows less grain than an export of that size.
- **Color** fails for every color film. The channels' grain is
  unequal: blue's is 1.20 to 1.23 of the mean, green's 0.72 to 0.85.
  Red and blue are uncorrelated (-0.05 to -0.09). The other pairs fall
  inside the band (0.15 to 0.75), but Provia 400X's green and blue
  (0.11) do not. Film's layers do differ like this. The band was set
  so that greycard's own grain adds no tint.
- **Mean** fails for two films, and three more pass within a few
  hundredths of the band. Unbiased tells the causes apart.
  - HP5 Plus, the strongest grain here, shifts its tone by 1.24 steps,
    but passes Unbiased (0.68). The print's curve turns the grain's
    spread into light, and the stronger the grain, the more.
  - Velvia 50 moves its tone by up to 2.68 steps and fails Unbiased by
    as much (2.74, blue, at print 0.70): its grain's own mean is off.
- **Unbiased** fails for three films. Where the sweep was read
  exposure by exposure (Portra 400, HP5 Plus, and Velvia 50), the
  grained density's mean swings either side of the plain density,
  about once a stop, by an amount that depends on the stock:
  - Portra 400's swing is between +1.0 and -1.15 steps in red. Its
    worst point is at print 0.55, between the harness's 0.5 and 0.6
    greys, so Mean, which reads only those, passes at 0.99. VISION3 50D
    is the same.
  - Velvia 50's swing reaches 2.74 steps.
  - HP5 Plus and Delta 3200 swing by about 0.6, inside the band.
  - Provia 400X stays within 0.05.

  A regular swing once a stop suggests the grain reads its layers'
  curves differently from the plain development, so the two disagree
  between the curves' points. That is not checked here. Where it
  comes from, the port or the profiles, is the next thing to find.

## The Amount

The Amount does what Controls asks of it: the deviation is 0.50 of
the stock's own at 50% and 2.00 to 2.01 at 200%, for every film. The
texture holds at both, and so does Tonal. Color fails at both as at
100%: the Amount scales the channels' grain alike. The Mean is
another matter. At 200% every film fails it:

| Film | Mean 50% | Mean 100% | Mean 200% | Unbiased 50% | Unbiased 100% | Unbiased 200% |
|---|---|---|---|---|---|---|
| Portra 400 | pass, 0.33 | pass, 0.99 | FAIL, 4.53 | pass, 0.57 | FAIL, 1.15 | pass, 1.08 |
| VISION3 50D | pass, 0.28 | pass, 0.97 | FAIL, 3.92 | pass, 0.59 | FAIL, 1.18 | FAIL, 1.17 |
| Provia 400X | pass, 0.24 | pass, 0.98 | FAIL, 3.93 | pass, 0.03 | pass, 0.05 | pass, 0.11 |
| Velvia 50 | FAIL, 1.26 | FAIL, 2.68 | FAIL, 3.61 | FAIL, 1.37 | FAIL, 2.74 | FAIL, 2.78 |
| Delta 3200 | pass, 0.24 | pass, 0.58 | FAIL, 1.29 | pass, 0.30 | pass, 0.60 | pass, 0.60 |
| HP5 Plus | pass, 0.42 | FAIL, 1.24 | FAIL, 3.58 | pass, 0.34 | pass, 0.68 | pass, 0.74 |

Figures are the largest shift in 8-bit steps, as above. Portra 400's
1.08 at 200% passes because its error there is 0.08.

Unbiased tells the two causes apart, and they act differently on each
side of 100%:

- **Over 100%, the print's curve.** Each grain is drawn further from
  its own mean, so the grain's own mean stays: Unbiased reads at 200%
  about what it reads at 100%. The Mean's shift comes from the print's curve
  bending a spread twice as wide, and it grows with the variance,
  about fourfold. Portra 400 goes from 0.99 to 4.53 steps, though
  its grain's mean density is no further off.
- **Under 100%, the grain's bias.** The density is blended with its
  grained self, so the bias falls with the share: Velvia 50's 2.74
  steps at 100% are 1.37 at 50%, half. The curve's part falls faster,
  with the square, so at 50% Portra 400's and VISION3 50D's Mean
  turns negative (−0.33 and −0.28): their grain's bias is the larger
  part there.

So at 200% the Film section's grain lifts the tone by up to four and
a half 8-bit steps, Portra 400's the most, where today's grain lifts
the darkest patch at 200% by one and a half (cubic) to three
(tabular). An offset that keeps the mean
light, as the reference grain has, would take that out; the film's
grain has none.

## Limits

- Six films, not the complete pack. Adding one is a line in `FILMS`.
- Three Amounts: 50%, 100%, and 200%. Adding one is a number in
  `FILM_AMOUNTS`.
- Colors are matched through the print, not through the finish, so
  the face and the sky patches the Mean reads may differ from an
  export's by the finish's gamut mapping.
- The develop's frame-sized passes (halation, couplers' diffusion)
  are left out, which is exact only for flat patches. That is all the
  harness draws.
