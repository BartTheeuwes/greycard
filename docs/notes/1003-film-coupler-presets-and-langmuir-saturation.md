# §1003. Film DIR coupler presets and Langmuir saturation

*2026-12-21*

The hardcoded linear DIR couplers from spektrafilm's `main` branch fold
on steep reversal curves, producing strong color casts on the
datasheet-backed slides added from Negs. Upstream's `experimental`
branch (`28bf883`) solves this with two parts: per-stock gamma presets
in `presets/couplers.toml` and amplitude-matched Langmuir saturation
(`S(x) = x * (k + x_ref) / (k + x)`), applied donor-side on silver for
negatives (`K = d_max`, `D_ref = 0.5 * d_max`) and receiver-side on
inhibition for positives (`Kr = 2 * c_ref`, `c_ref = D_ref · M_unit`).

`presets/couplers.toml` ships as its own required base pack entry
(`COUPLERS`, pinned from `noahhaasis/negs` at `980849c`) rather than
inside the optional `NEGS` profile pack. Keeping it beside `SPEKTRAFILM` spares
anyone with film a second download of the 12 MB `SPEKTRAFILM` pack. Negative
gammas are clamped to zero on read so a malformed table cannot produce
NaN on a slide.

`NEGS` stays profiles-only (21 files: the 7 B&W stocks from PR #786 plus
14 datasheet-backed color slides, pinned at `980849c` after the
upstream `density_curves_layers` axis fix). Because only film edits
change, `greycard_edit::key::FILM` moves from `"film-1"` to `"film-2"`,
leaving `PROCESS` and the engine recipes untouched.

**Only the added slides take the presets (2026-12-21).** As first
merged, every stock took the table's gammas and the Langmuir
saturation, and that retuned the stocks that were already there: on a
portrait on Portra 400, skin lost 6 to 17% of its chroma and its hue
turned 6 to 7 degrees toward pink, the gammas turning the hue and the
saturation taking the chroma. Upstream gives no reference the table was
fitted against, and the earlier rendering is the one we had judged on
real pictures. So a stock takes the presets and the saturation only
when it is a color slide read in from an extra pack entry
(`Pack::preset_stocks`), which is the fourteen this section added, the
ones whose curves fold without them. Every other stock keeps
`Couplers::for_profile` and no saturation, and renders as it did
before: with them, the same frame's export matches one made before
this section to within JPEG noise. The black and white print balance,
which had been solved with the earlier gammas all along, agrees with
the render again. `FILM` moves to `"film-3"`. The donor-side saturation
for negatives stays, tested on the CPU and the GPU, for a choice of
tuning later.
