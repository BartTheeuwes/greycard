# Merge to denoise

Multi-frame raw denoising via demosaic-free 1× anisotropic kernel splatting,
exposed as **Merge to denoise** in the frame context menu and menu bar, and as
`greycard merge denoise` on the command line.

Unlike single-frame denoising or averaging already-demosaiced RGB frames,
merging raw mosaic samples directly onto the 1× output grid avoids demosaic
noise correlation, reduces shot and read noise by up to sqrt(N) without
smearing fine detail, and suppresses Bayer/X-Trans color moiré where sub-pixel
camera shake provides multi-channel coverage.

## Pipeline

Everything in `greycard-core::merge::burst` operates on signed, black-level-
subtracted, white-balanced camera-space samples (preserving negative read-noise
fluctuations around zero so deep shadows remain unbiased):

1. **Reference selection (`prepare`).** Each frame is scored for sharpness on
   its binned green plane and the sharpest frame is selected as the reference.
   In `greycard-engine`, Stage 1 scores frames in parallel and retains decoded
   raws up to a 1 GiB budget (`SCORE_CACHE_BUDGET`) to avoid double-decoding
   small bursts.
2. **Global alignment (`align`).** Every alternate frame is aligned to the
   reference through a 3-tier fallback:
   - pyramidal inverse-compositional Lucas-Kanade similarity (`register`),
   - feature-based RANSAC similarity when handheld motion exceeds IC-LK capture
     range, and
   - an 8-DOF planar homography fit (`allow_homography = true`) to capture
     perspective tilt and wide-angle keystone.
3. **Local alignment with per-tile arbitration (`tileflow`).** A 4-level
   coarse-to-fine block matcher (`16×16` tiles, `tile_size = 16`) refines
   sub-pixel displacements on a variance-stabilized luma pyramid. Each tile
   arbitrates between the global transform and the local tile vector: the local
   vector is only accepted when it beats the global warp by a statistically
   significant margin, preventing false locks on flat sky or periodic stripes
   while tracking genuine local parallax and rolling shutter.
4. **Robustness and anisotropic kernel splatting (`splat`).** For each
   alternate frame, a per-pixel robustness map compares the warped frame
   against the reference using local mean/variance statistics and a sharp-motion
   guard. Noise variance is self-calibrated from the lower quartile (Q25) of
   the per-tile chi-square residual distribution so moving foreground subjects
   do not inflate the noise estimate and cause ghosting. Raw CFA samples
   (Bayer, X-Trans, monochrome, or linear RGB) are splatted onto the 1× RGB
   canvas with covariance kernels oriented along the local structure tensor,
   then normalized by accumulated per-channel weight.
5. **Output DNG and edit (`greycard-engine::merge::burst`).** The merged
   linear camera-space image is written atomically as a 16-bit half-float
   Deflate DNG 1.4 (`<first>-denoise.dng`), with `NoiseProfile` scaled by
   `1 / N_eff` and a sidecar edit copied from the first frame with
   merge-appropriate defaults (`edit_for_denoise`).

## Streaming and GPU execution

`greycard-engine::merge::burst` streams alternate frames one at a time through
a 2-worker pre-decoder so peak RAM stays bounded even on large bursts.

Two WGSL compute pipelines in `greycard-gpu` accelerate the heavy stages:

- `burst_tileflow.wgsl` (`GpuTileFlow`): coarse-to-fine pyramid alignment and
  per-tile arbitration.
- `burst_splat.wgsl` (`GpuSplatAccumulator`): anisotropic kernel splat
  accumulation, overlapped on a dedicated worker thread while the CPU decodes
  and aligns the next frame.

Both shaders have CPU references in `greycard-core::merge::burst`, pass
`greycard-gpu`'s `fxc` static checks (including `no_shader_has_a_loop_fxc_drops`
and `no_shader_writes_where_fxc_cannot`), and automatically fall back to the
CPU reference when no GPU adapter is available or the output exceeds the VRAM
budget. Tested on Apple M3 (Metal via wgpu).

## DNGPrivateData tag and replay

Merged DNGs carry a `DNGPrivateData` tag with `merge=denoise` and a
`Geometry::Burst(BurstRecipe)` payload recording the merge options (`scale`,
`alignment`, `fusion`, `tile-size`, `robustness`, `sharp-motion-guard`,
`homography-align`) and each frame's `exposure`, optional `weight`, and fitted
`shift` / `homography`.

`greycard merge again` reads this recipe and replays the merge bit-identically
without re-fitting alignment. `can_denoise_again` excludes `tag.kind ==
"denoise"` because the merge itself is the raw-domain denoiser (users can still
apply spatial/NLM denoising in the Noise panel, informed by the scaled
`NoiseProfile`).

To keep the recipe forward-compatible if future PRs add optional modes:

- Every option that matters to 1× splat behavior is written explicitly today so
  future defaults for new optional keys will not alter replay of existing DNGs.
- Any unrecognized fact key in a `merge=denoise` tag is captured by
  `Read::unknown` and drops only `tag.recipe` into `tag.unread` (preserving
  header facts such as `headroom`, `ca_measured()`, and the frame list), so a
  DNG written by a future version still opens and develops safely on older
  builds without mis-replaying.

## UI and scope

Only the **Merge to denoise** action is added — in the frame context menu
(`frame-menu.slint`) and the Frame → Merge native menu bar (`app.slint`),
routed through `greycard-ui::panel::merge` with the existing Jobs progress row.
No extra dialog or sheet is added.

Tripod auto-routing, multi-exposure HDR burst fusion, 2× super-resolution, and
temporal modes are intentionally out of scope for this change.
