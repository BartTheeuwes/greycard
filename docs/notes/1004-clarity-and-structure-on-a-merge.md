# §1004. Clarity and Structure on a merge, at its reference frame's shadows

A merge stores its samples divided by its headroom (`2^headroom`), which shifts
its log luminance down by `headroom` stops (§525, §741). In local contrast, the
guided filters' differences and variances in log luminance are shift-invariant,
so Texture's, Clarity's, and Structure's raw bands do not change — only two
thresholds depend on the absolute level:

1. **The luminance floor (`FLOOR`):** deep shadows hit `1e-6` `headroom` stops
   early on a merge. Scaling the floor to `FLOOR / 2^headroom` keeps deep
   shadows at the same distance above the floor as on the reference frame.
2. **Clarity's and Structure's mid-tone weight (`midtone_weight`):**
   - **Shadow fade (`CLARITY_SHADOW_FADE = (-8.0, -5.5)`):** reading file stops
     directly started fading out early on a merge (weight `0.62` instead of
     `1.0` five stops under mid grey at `1.55` stops of headroom, and `0.0` at
     `3.0` stops). Shifting `CLARITY_SHADOW_FADE` down by `headroom` puts the
     shadow fade at the reference frame's scene levels for both Clarity and
     Structure.
   - **Highlight fade (`CLARITY_HIGHLIGHT_FADE = (1.5, 2.5)`):** kept in file
     stops, where it sits in the final stop below the merge's actual clip
     (`1.0`, at `2.47` file stops), alongside `clip_fade` (`0.75..1.0` of clip).
     Shifting the highlight fade down by `headroom` would shut Clarity and
     Structure off across all recovered HDR highlights above reference white;
     keeping it in file stops preserves local contrast in recovered HDR
     highlights while still protecting the merge's real clip ceiling.

**Wiring.** `LocalContrastOptions::at_headroom(stops)` mirrors
`SharpenOptions::at_headroom(stops)` and supplies `options.floor()` and
`options.shadow_fade()` to both the CPU implementation and the GPU uniform
block (`local_contrast.wgsl` already takes `fade` and `floor` as uniforms, so
no shader change is needed). Mask Clarity and Structure receive the same
headroom through `local_contrast::bands_at_headroom` and
`DetailPlanes::make_at_scale` / `make_with` (deriving `headroom` from
`level_scale`, with `KeptPlanes` and `planes_for` matching `level_scale`
unconditionally), and the CLI applies `at_headroom` beside Dehaze and capture
sharpening.

**What does not change.** Any file without merge headroom (`headroom == 0.0`)
keeps the exact `FLOOR` and `CLARITY_SHADOW_FADE` constants, producing
bit-identical output on both CPU and GPU.

**Process.** Because merges with headroom and local contrast render differently
in the shadows, `PROCESS` and `PROCESS_KEYED` advance by 1 and the engine's
edited picture recipes advance beside them (past the masks' tap, leaving
`DEVELOP_RECIPE` untouched).
