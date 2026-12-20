# Range masks on a merge, at its reference frame's levels

A merge stores its samples divided by its headroom (`2^headroom`), and the
finish brings the picture back up (§525, §741). Range masks (`Shape::Luminance`
and `Shape::Color`) sampled the picture at the global exposure alone, without
the merge's headroom, so on a 3-stop HDR merge Oklab lightness and chroma read
at `2^(-3/3) = 0.5` of the reference frame's (about `0.49×` at 3.06 stops).
Luminance windows missed highlights and midtones, Color windows lost faint
colors under the chroma floor, and the color range dropper under-reported
chroma.

**The exposure.** `Baked::sample_exposure` adds `self.source.headroom()` to
`self.light.exposure` (still excluding the body baseline, so a lightness of 1.0
stays at the reference frame's sensor white at exposure 0, and recovered HDR
highlights past reference white stay inside an open-ended `high = 1.0` window
via `open_window`). Every site that samples for range masks uses the same sum:

- CPU finish (`finish_with` in `greycard-render/src/finish.rs`).
- GPU viewport shader (`Params::range[2]` in `greycard-viewport/src/render/draw.rs`;
  the WGSL shader already multiplies linear RGB by `exp2(p.range.z)` before
  `to_oklab` — scaling Oklab lightness by `exp2(p.range.z / 3.0)` via the cube
  root — and scales local `a, b` by `exp2(p.range.z / 3.0)`, so no shader
  change is needed).
- Refined range masks (`export::render` in `greycard-render/src/export.rs` and
  `refine_locals` in `greycard-ui/src/panel/startup.rs`).
- The range mask color dropper (`greycard-ui/src/panel/viewport.rs`).

**What does not change.** Any file without merge headroom has
`source.headroom() == 0.0`, so `exposure + 0.0 == exposure` to the bit, with
one exception: with Light switched off and a nonzero exposure, a refined range
mask now follows the effective exposure in the viewport and export (as the
finish already did), which also moves non-merge frames in that state. All other
non-headroom renders and all existing render-gate outputs remain unchanged.

**Process.** Because merges with headroom and range masks render differently,
`PROCESS` and `PROCESS_KEYED` advance by 1 and the engine's edited picture
recipes advance beside them (finish alone, leaving `DEVELOP_RECIPE` untouched).
