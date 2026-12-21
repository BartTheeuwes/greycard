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
inside the optional `NEGS` profile pack. Putting it in `NEGS` would make
every base stock render differently depending on whether the extra
profiles were downloaded; keeping it beside `SPEKTRAFILM` guarantees
consistent rendering on every machine with film without forcing
existing users to re-download the 12 MB `SPEKTRAFILM` pack. Negative
gammas are clamped to zero on read so a malformed table cannot produce
NaN on a slide.

`NEGS` stays profiles-only (21 files: the 7 B&W stocks from PR #786 plus
14 datasheet-backed color slides, pinned at `980849c` after the
upstream `density_curves_layers` axis fix). Because only film edits
change, `greycard_edit::key::FILM` moves from `"film-1"` to `"film-2"`,
leaving `PROCESS` and the engine recipes untouched.
