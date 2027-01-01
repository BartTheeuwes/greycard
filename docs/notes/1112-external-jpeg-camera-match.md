# §1112. Fitting camera looks from external JPEGs beside the raw (2026-12-28)

Camera match previously read only the camera JPEG embedded inside each
raw file. That required shooting with the target film simulation or
recipe already selected in camera. With manufacturer raw converters
such as Fujifilm X RAW Studio, photographers can render any film
simulation or custom recipe from existing raws afterward and save the
resulting JPEGs beside the raws.

## Scope and discovery

External JPEG discovery is automatic in **This folder** scope, with no
new UI control or library database schema change:

- **Library scope** continues to read from the SQLite index and uses
  embedded JPEGs only.
- **This folder scope** checks whether the folder holds any non-hidden
  `.jpg` or `.jpeg` file paired with a `.raf` file. If none exist, the
  existing `from_index()` fast path is used unchanged. If any paired
  JPEG is present, the raws still come from the index where it has read
  them all, and only the raws with a JPEG beside them, and those JPEGs,
  are opened (`survey_indexed()`).
- **Fujifilm `.jpg`/`.jpeg` first.** Other makers (Canon DPP, Nikon NX
  Studio) and HEIF/HIF exports are deferred until real exports are
  checked for metadata and color-space handling.

## Filename pairing

`is_paired_jpeg(raw_path, jpeg_path)` pairs a `.raf` file with a
`.jpg`/`.jpeg` file in the same folder (ignoring hidden `._` companion
files) when the JPEG's stem is either:

- an exact case-insensitive match for the raw's stem (`DSCH2175.jpg`),
  or
- the raw's stem followed immediately by `_`, `-`, a space, or `(`
  (`DSCH2175_CN.jpg`, `DSCH2175-CN.jpg`, `DSCH2175 CN.jpg`,
  `DSCH2175(1).jpg`).

The separator check prevents false matches such as `IMG_10.jpg`
pairing with `IMG_1.RAF`, while accepting X RAW Studio's `(1)`
duplicate suffix when multiple recipes are exported into the same
folder. Where the names of several raws fit, the JPEG is of the longest
alone: `trip_2.jpg` of `trip_2.RAF`, not of `trip.RAF`.

## Validation safeguards

Before an external JPEG enters a group,
`read_fujifilm_external_jpeg(raw_path, jpeg_path)` scans both the
raw's embedded JPEG and the external JPEG headers (APP1 EXIF, APP2 ICC
profile, and SOF0–SOF15 dimensions, without decoding pixel data) and
requires:

1. **Provenance:** Fujifilm `Make`, matching `Model`, matching
   `DateTimeOriginal`, and a `Software` tag that is the camera's own
   (`Digital Camera X-H2 Ver5.30`: the model, then the firmware). X RAW
   Studio leaves it, and an editor writes its own name there, so a
   JPEG with another `Software`, or none, is refused.
2. **Color space:** EXIF `ColorSpace` must be sRGB (`1`) or absent,
   and no APP2 `ICC_PROFILE` segment may carry an Adobe RGB, Display
   P3, ProPhoto, or ROMM profile (checking with NUL bytes stripped so
   both ICC v2 ASCII and ICC v4 UTF-16BE `mluc` descriptions match).
3. **Size and geometry:** At least a quarter of the embedded JPEG's
   pixels, and no more than the raw's own. Oriented aspect ratio
   (applying EXIF `Orientation` 5–8 swaps) must match the embedded JPEG
   within 1%, rejecting cropped exports before development.
4. **Base white balance:** Fujifilm MakerNote `WhiteBalance` (`0x1002`)
   and `ColorTemperature` (`0x1005`) must match the embedded JPEG so
   the raw's as-shot white-balance gains still match the external
   JPEG's base white balance.
5. **White balance shift (`§1063`):** X RAW Studio never rewrites the
   raw's `WB_GRBLevels`. On `FUJI_SHIFT_IN_RAW` bodies (`X-H2`,
   `GFX100RF`), if the raw itself was shifted (`raw_shift != (0, 0)`),
   only an external JPEG with the same shift is accepted (parsed with
   `shift_in_look = false`); if the raw was unshifted—or on any body
   outside `FUJI_SHIFT_IN_RAW`—any external shift is treated as part
   of the look (`shift_in_look = true`).

## Target-side capture lift

X RAW Studio allows lowering Dynamic Range on export (for example,
exporting a DR200 `.RAF` at DR100). `Frame` carries an optional
`jpeg: Option<PathBuf>` and `lift: Option<f32>` normalized through
`greycard_edit::baseline::lift`. When `frame.jpeg` is set,
`measure()` uses `frame.lift` (even when `None` for DR100) rather than
`developed.lift()`, so the develop finishes against the external
JPEG's own DR baseline and highlight shoulder.

## Per-raw deduplication

- During `survey_with_external()`, `seen_per_raw` keys on
  `(raw_path, group_key, recipe)`: one raw contributes at most once
  per `(group_key, recipe)`, with the embedded JPEG winning ties and
  duplicate identical external copies collapsing to one frame.
- Inside `split_recipes()`, frames remaining in the base group after
  splitting out `>= MIN_FRAMES` recipes are deduplicated by
  `frame.path` (preferring embedded over external, and neutral over an
  unsplit recipe). This guarantees that one raw contributes at most
  once to any final group and prevents two `< MIN_FRAMES` unsplit
  external recipes on 10 raws from inflating a base group to 20 frames.

## Logging

- `measure()` includes `(JPEG <path>)` in its info log line when the
  target came from an external JPEG.
- `run()` logs `N of M usable frames from JPEGs beside the raws` when
  a group used at least one external JPEG.

## Performance

- **Survey:** Pairing indexes `.raf` stems in a `HashMap` (`O(N + M)`
  in both `from_index()` and `survey_files()`), parses each `.RAF`'s
  `FujifilmRawRef` once across all its sibling JPEGs, and reads up to
  `JPEG_HEAD` (160 KB) in a single read in `jpeg_scan_meta()` before
  falling back to seeking.
- **External JPEG decode:** Full-resolution 40–100 MP external JPEGs
  are downscaled in `u8` (`FilterType::Triangle`) to `LONG_EDGE`
  (`2048`) inside `jpeg_preview_path()` before converting to `f32` and
  orienting, avoiding aliasing in `warp_to`. The peak, by the sizes in
  the code, is 0.3 GB at 40 MP and 0.6 GB at 100 MP: the decoded JPEG,
  and the resize's four-float picture beside it.
- **Multi-recipe fitting:** Inside `run()`, shrunk (`LONG_EDGE`, ~33
  MB) `FrameDevelop` instances for `.RAF`s sampled by more than one
  active group are cached (an eighth of the machine's memory at the
  most, and no more than 48) and evicted as soon
  as their last active group finishes with them, avoiding redundant
  raw demosaics when fitting multiple recipes from one folder of raws.

## Parity with embedded JPEGs

To confirm that Fujifilm X RAW Studio introduces no chroma
subsampling, profile, or tone-curve bias relative to the camera's own
embedded JPEG, nine `.RAF` files were exported through X RAW Studio at
their original shot settings (4 Fujifilm X-H2 sRGB frames across DR100
and DR200, including `Ver5.30` raws exported on `Ver5.33`, plus 5
Fujifilm X-Pro2 Adobe RGB frames):

- **X-H2 sRGB (4 pairs, `YCbCr4:2:2` in both embedded `4416×2944`
  and X RAW Studio `7728×5152`):**
  - Direct 16×16 block averages match to `0.11–0.25 / 255` RGB, Oklab
    ΔE mean `0.00060–0.00120` (median `0.00000–0.00079`), with zero
    green/luminance bias (`-0.017` to `+0.002 / 255`).
  - Through greycard's `measure()` and `fit_group()` pipeline (with
    `2048 px` `u8` downscaling on the external JPEGs), `ncc` is
    `0.9893–0.9989` (equal to or higher than embedded), exposure
    offsets match within `0.0010–0.0044` stops, and the 4-frame fit
    matches closely (`0.00753` fitted / `0.01398` held-out ΔE
    embedded vs. `0.00789` fitted / `0.01391` held-out ΔE X RAW
    Studio).
- **X-Pro2 Adobe RGB (5 pairs, EXIF `ColorSpace = 65535`):**
  - All five are rejected by `read_fujifilm_external_jpeg()` as
    intended by the sRGB guard. Direct block Oklab ΔE between the
    `1920×1280` embedded preview and `6000×4000` X RAW Studio JPEG is
    `0.00241–0.00317`.

## Left open

- **HEIF/HIF exports:** Modern Fujifilm bodies and X RAW Studio can
  write 10-bit `.HIF`/`.HEIF` files; supporting them as external
  targets is a separate follow-up.
- **Other makers:** Canon Digital Photo Professional and Nikon NX
  Studio exports can reuse the same folder-scope pattern once real
  sample pairs are verified for EXIF/MakerNote provenance and color
  space.
