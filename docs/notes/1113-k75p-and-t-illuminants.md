# §1113. The tungsten and projector lights for Kodak cine stocks (2026-12-28)

The pack already has the profiles and neutral filters. What kept
`kodak_vision3_200t` and `kodak_vision3_500t` out of Film stock was
their taking light, `T`. What kept `kodak_2383` and `kodak_2393` out of
Paper was the projector light the developed print is viewed under,
`K75P`. The enlarger still uses its own lamp, `TH-KG3`.

With both spectra available, the engine offers the stocks by its usual
test. The pack's `target_print` now wins in `default_paper` for all four
Vision3 negatives, `kodak_vision3_50d`, `kodak_vision3_250d`,
`kodak_vision3_200t`, and `kodak_vision3_500t`. Each defaults to
`kodak_2383`. The pack also names that target for `kodak_verita_200d`,
so it changes with them. An edit that already names a paper keeps it.
Previously available pairs render the same way, so the film cache key
stays at its current version.

## The source and the grid

Both tables come from [Colour 0.4.7's light sources](https://github.com/colour-science/colour/blob/fd4f08c8e08baed1349a73abf05ec7eac24debd4/colour/colorimetry/datasets/light_sources/sds.py)
at `fd4f08c8e08baed1349a73abf05ec7eac24debd4`. Its
[BSD-3-Clause license](https://github.com/colour-science/colour/blob/fd4f08c8e08baed1349a73abf05ec7eac24debd4/LICENSE)
is compatible with GPL-3.0-or-later. The full notice ships with the
packages. The tables live apart from the CIE data in `light_sources.rs`.

- `T` is Incandescent from Ohno and Davis's NIST CQS simulation 7.4
  (2008). Its 81 samples already cover 380 to 780 nm in 5 nm steps.
- `K75P` is Kinoton 75P, cited by Colour as `Houston2015a` (`sds.py`
  lists T. Borer's 2017 discussion with T. Mansencal and N. Shaw;
  `BIBLIOGRAPHY.bib` lists J. Houston, 2015, private discussion with
  T. Mansencal). Its 201 samples cover
  the same range in 2 nm steps. Colour registers this source with
  `LinearInterpolator`, which [align](https://github.com/colour-science/colour/blob/fd4f08c8e08baed1349a73abf05ec7eac24debd4/colour/colorimetry/spectrum.py)
  preserves even on a uniform grid. Running spektrafilm's
  `SDS_LIGHT_SOURCES["Kinoton 75P"].copy().align(SpectralShape(380, 780, 5))`
  keeps the samples at multiples of 10 nm and averages the two nearest
  samples in between. The largest absolute difference from the filter
  curves' `akima_resample` at scale 1 was 0.00000115657764935 at 495 nm,
  before normalization.

Both go through the usual mean-one normalization. Summing the aligned
tables against Colour's CIE 1931 2° observer on those same 81 bands
gave xy (0.4507325976, 0.4080496034) for T and (0.3152468589,
0.3328584711) for K75P. The pack's illuminants reproduce both.

## Mid grey on the real pack

On `spektrafilm-3bb2c2d`, `match_grey` reached the display target
(Y = 0.26689892) for scene grey 0.18 in every row. These are print
exposure offsets with `Params::new()` and the engine's folded path.
The last two columns are the matched patch's chromaticity, from the
linear Rec.2020 output converted to XYZ.

| Negative | Print | EV | x | y |
| --- | --- | ---: | ---: | ---: |
| Portra 400 | 2383 | −0.29929003 | 0.317934 | 0.332046 |
| Vision3 250D | 2383 | −0.29894033 | 0.318079 | 0.331969 |
| Vision3 200T | 2383 | −0.29409310 | 0.317936 | 0.331830 |
| Vision3 500T | 2383 | −0.29808065 | 0.318097 | 0.331986 |
| Vision3 50D | 2393 | −0.34715173 | 0.315688 | 0.330589 |

## Grain in the shadows

The tonal band in §1006 was measured on six color papers. With the
projector light available, the grain test also measures 2383 and 2393.
Their blacks reach around 0.001 to 0.010 in encoded sRGB. At 0.1 the
grain can still be 0.71 of its peak in the model and 0.73 using Kodak's
500T sheet, above the paper band's 0.65. All 36 cine curves had one
peak. The test reports them separately and keeps the original bounds
on paper. Tungsten stocks now use their own taking light throughout
the test, replacing the 3200 K approximation.
