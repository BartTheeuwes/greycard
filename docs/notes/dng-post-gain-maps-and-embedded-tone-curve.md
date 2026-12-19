# DNG OpcodeList3 gain maps and embedded ProfileToneCurve without a gain table

*2026-12-06*

A DJI Mini 4 Pro DNG (`DJI FC8482`) — both straight from the camera and
after Adobe DNG Converter — carries a `GainMap` in `OpcodeList3`
alongside `WarpRectilinear`, and an embedded `ProfileToneCurve` on IFD 0
with no `ProfileGainTableMap`. Both were skipped: `opcodes::corrections`
read `GainMap` only from `OpcodeList2`, and `RawFrame::own_render()`
required both a `ProfileGainTableMap` and a `ProfileToneCurve` (§808),
so a non-phone DNG carrying only a curve got no **Profile tone curve**
switch on the Embedded profile.

## OpcodeList3 gain maps

- `opcodes::corrections` now parses `GainMap` (opcode 9) in
  `OpcodeList3` alongside `WarpRectilinear` / `WarpRectilinear2` into a
  single ordered `Vec<PostOp>` (`Corrections::post`, carried on
  `DngTags::post` and `WarpOptions::ops`).
- `develop::warp::apply_post_ops` runs `OpcodeList3` in file order,
  batching consecutive warps into one resample and running each
  `GainMap` where it sits via `develop::gain_map::apply_gain_maps_rgb`,
  both in `apply_dng_warps` (full develop, reduced develop, linear DNG
  demosaic) and in `Stage::Warp` (engine walk, including learned
  denoiser pairs).
- `apply_gain_maps_rgb` caps each channel at `limit[plane]`
  (`prepared.ceiling * prepared.headroom` on the develop path, `gains` on
  `demosaic`) and holds negative gains at `0.0`; a sample already at
  its limit stays there whatever its gain, as the mosaic's maps hold
  theirs at the white. Scene-referred highlights within the develop's
  ceiling survive, while clipped corners stay clipped and neutral under
  unequal per-channel gains, over one or under it. Binned
  buffers sample at each block's center, matching `WarpPlacement::binned`.
- `develop::gain_map::apply_one` now indexes a map's planes relative to
  `map.plane` (`plane - map.plane as usize`) rather than by the absolute
  image plane index.
- `greycard_edit::lens::FileCorrects` now tracks `vignetting` alongside
  distortion and lateral chromatic aberration: when a DNG carries any
  `GainMap` (`OpcodeList2` or `OpcodeList3`), `Lens::over_file` stands
  the file's lens-profile vignetting down so shading is not corrected
  twice. A lens picked by hand keeps its vignetting.
- `fuzz/fuzz_targets/dng_opcodes.rs` now exercises `apply_post_ops` at
  both `bin = 1` and `bin = 2`.

These change the picture of a DNG already edited, so we raised the
process to 10 and the DNG decode to `dng-decode-3`, as §744 did for
the monochrome repair. A key knows a file by its name, not its body,
so every DNG's thumbnails, previews, mask bases, and kept fills are
made again once, not only those with a gain map; every other file's
are found as they were.

## Embedded ProfileToneCurve without ProfileGainTableMap

- `RawFrame::own_tone_curve` returns IFD 0's `ProfileToneCurve` for any
  non-greycard, non-merged DNG, whether or not it carries a
  `ProfileGainTableMap`. `RawFrame::own_render()` is unchanged, so only
  phone DNGs carrying a gain table map open with their own render on by
  default.
- `Edit::own_tone_curve` (default `false`, outside every section,
  sidecar level 30) records the **Profile tone curve** switch on the
  Embedded profile for DNGs that carry a curve without a gain table map.
  Keeping it separate from `Edit::own_render` preserves schema 10's
  `camera.profile = "embedded"` contract and `Edit::develops_as` (so
  turning the switch on counts as a develop and Reset turns it back
  off).
- `ProfileTone::of` renders `own_tone_curve` with `ProfileTone::new` at
  Adobe's `BaselineExposure` (same as a DCP's curve, with no negative
  exposure ramp). The panel shows the existing **Profile tone curve**
  switch whenever `own_tone_curve` is present, routing it to
  `edit.own_render` for full own-render frames and `edit.own_tone_curve`
  otherwise.
