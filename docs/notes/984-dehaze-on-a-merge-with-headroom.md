# §984. Dehaze on a merge, at its reference frame's levels

A merge stores its samples divided by its headroom (`2^headroom`), so the file's
white stands above the reference frame's by that many stops and the finish
brings the picture back up (§525, §741). Dehaze runs before the finish, and its
guided filter regularizes the guide luminance's variance with a fixed
`GUIDE_EPS = 0.0003`. On a merge whose levels are divided by `S = 2^headroom`,
the guide's variance shrinks by `S^2` (69× on a 3.06-stop HDR merge), making
`GUIDE_EPS` that much too large relative to the variance: the transmission map
over-smooths across edges and halos widen. On very dark scenes, the fixed
`MIN_AIRLIGHT` floor (`1e-4`) is likewise `S` times too high.

**The scale.** `DehazeOptions::level_scale` is `2^headroom` at the headroom the
finish shows the merge at (`baseline::shown`, hundredths of a stop, matching
`SharpenOptions::at_headroom`). `Reduced::fit_at` divides `GUIDE_EPS` by
`level_scale^2` and floors the raw airlight mean at `MIN_AIRLIGHT / level_scale`.
With `cov` scaling as `1 / S`, `var` and `eps` scaling as `1 / S^2`, and
`airlight` scaling as `1 / S`, the linear model's slope scales by `S`, its
intercept stays unchanged, and `t = a * lum + b` reproduces the reference
frame's transmission map. The GPU path runs the same CPU `Reduced::model` fit
over GPU block sums and its apply shader is already scale-equivariant.

**Mask Dehaze and callers.** `DetailPlanes::make_at_scale` / `make_with` pass
`level_scale` into `Reduced::fit_at_scale(1.0, level_scale)` and take the
scaled airlight from `model.airlight()`, so a mask's Dehaze on a merge matches
the global path. `stages::stages` wires `baseline::shown(facts.headroom())` to
both `Stage::Dehaze` and `Tap::Planes`, and `greycard-cli`'s `develop` wires
the same headroom into `after.dehaze`.

**What does not change.** Any file with no headroom takes `level_scale = 1.0`,
where `1.0 * 1.0 == 1.0` and `GUIDE_EPS / 1.0 == GUIDE_EPS` to the bit. All
recorded CPU hashes and all existing render-gate outputs remain unchanged.

**Process 15.** Because merges with headroom and nonzero Dehaze render
differently, `PROCESS` and `PROCESS_KEYED` advance to 15 and the engine's
edited picture recipes advance to `0x8017` / `0x8018` (past the masks' tap,
leaving `DEVELOP_RECIPE` untouched).
