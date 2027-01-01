# The preset format

A `.gcp` is a UTF-8 JSON object, one preset per file. This reference
describes the format written by version 0.15.0 of greycard. The numbers
are greycard's settings, not a promise that another editor's similarly
named control has the same effect. Converting a preset requires knowing
both editors' processing; some settings or masks may have no equivalent.

The file does not contain a photograph, a look table, or a camera or
lens profile. A look or profile is named and must be available
separately. A preset does not carry a crop, straighten, other geometry
(but for an anamorphic lens's desqueeze, which goes with the lens),
retouch, or the learned denoiser. Those are frame edits, rather than
preset settings.

## The object

| Key | Meaning |
|---|---|
| `version` | Required for a correctly interpreted preset: the edit schema version, currently `10`. Older edits are migrated when read; there is no automatic downgrade for older greycard versions. |
| `name` | Preset name; if empty, the filename without its extension is used. |
| `sections` | Array of whole-section names to apply. |
| `parts` | Optional array of individual controls in sections not carried whole. |
| `masks` | Optional `replace` or `join`: replace the frame's masks or add the preset's to them. Omitted means `replace`. |
| `edit` | An edit object holding the selected settings, and defaults for the rest. |

Only the selected sections and parts are applied; the presence of a
value in `edit` does not itself select it. A whole section takes its
switch and its settings. A part takes its setting but leaves the
section's switch and other settings alone. If a section is selected
whole, its parts need not be listed separately.

Give the preset's `version`. If `edit` has its own `version`, the
reader uses that instead; otherwise it uses the preset's. If both are
missing, the edit is read as version 1 and every migration runs.

### Whole sections

These are the names in `sections`. The right-hand column is the key
under `edit`; hyphens in a section name do not always match the JSON
key.

| Section name | Edit key |
|---|---|
| `light` | `light` |
| `display-curve` | `display_curve` |
| `film` | `film` |
| `white-balance` | `white_balance` |
| `negative` | `negative` |
| `noise` | `noise` |
| `detail` | `detail` |
| `sharpen` | `sharpen` |
| `output-sharpen` | `output_sharpen` |
| `curves` | `curves` |
| `mixer` | `mixer` |
| `color` | `color` |
| `black-and-white` | `bw` |
| `grading` | `grading` |
| `tint` | `tint` |
| `look` | `look` |
| `lens` | `lens` |
| `vignette` | `vignette` |
| `grain` | `grain` |
| `bloom` | `effects.bloom` |
| `halation` | `effects.halation` |
| `diffusion` | `effects.diffusion` |
| `lens-blur` | `lens_blur` |
| `demosaic` | `demosaic`, `hot_pixels` and `highlight_fill` |
| `camera` | `camera` |
| `adjustments` (Masks) | `adjustments` |

### Individual parts

The `parts` names are:

- `negative.base` (the base and its source), `negative.kind`,
  `negative.exposure`, `negative.balance`, `negative.points`
- `light.exposure`, `light.contrast`, `light.highlights`,
  `light.midtones`, `light.shadows`, `light.whites`, `light.blacks`
- `color.vibrance`, `color.saturation`
- `curves.parametric`, `curves.rgb`, `curves.red`, `curves.green`,
  `curves.blue`, `curves.red-green`, `curves.blue-yellow`
- `mixer.red`, `mixer.orange`, `mixer.yellow`, `mixer.green`,
  `mixer.aqua`, `mixer.blue`, `mixer.purple`, `mixer.magenta`
- `black-and-white.weights`, `black-and-white.strength`
- `grading.shadows`, `grading.midtones`, `grading.highlights`,
  `grading.balance` (one wheel carries no harmony, and ends the
  frame's where it changes a linked wheel's hue)
- `lens.profile`, `lens.vignetting`,
  `lens.profile-chromatic-aberration`,
  `lens.manual-chromatic-aberration`, `lens.distortion`, `lens.scale`,
  `lens.desqueeze`, `lens.defringe`
- `detail.texture`, `detail.clarity`, `detail.structure`, `detail.dehaze`
- `vignette.amount`, `vignette.midpoint`, `vignette.feather`,
  `vignette.roundness`, `vignette.center`
- `grain.amount`, `grain.size`, `grain.roughness`, `grain.kind`

A mixer part carries the hue, saturation, and luminance of one band.
Some other parts carry more than one field too: for example,
`lens.defringe` carries its switch and windows. A part's name is a
selection, not necessarily a path to a field in `edit`.

The Light tone parts select fields under `edit.light.tone`; exposure
selects `edit.light.exposure`. The color-curve parts `red-green` and
`blue-yellow` select `edit.curves.red_green` and
`edit.curves.blue_yellow`. The lens parts select:

| Part | Fields under `edit.lens` |
|---|---|
| `lens.profile` | `profile`, `chosen`, `distortion` |
| `lens.vignetting` | `vignetting` |
| `lens.profile-chromatic-aberration` | `chromatic_aberration`, `ca_mode` |
| `lens.manual-chromatic-aberration` | `ca_red`, `ca_blue`, `ca_mode` |
| `lens.distortion` | `manual` |
| `lens.scale` | `auto_scale`, `scale` |
| `lens.defringe` | `defringe` and the radius, threshold, and purple and green window fields |

`lens.desqueeze` carries `edit.geometry.desqueeze`, and so does `lens`
whole: how many times as long a picture shot with an
anamorphic lens is made, from `1` (none, and left out) to `3`; a number
outside that is taken as the nearer end. It is the one field of
`edit.geometry` a preset carries. A preset of `lens` whole that leaves it
out leaves each frame the desqueeze it has; one that is to take it off
lists the part `lens.desqueeze`.

`vignette.amount` carries `place` as well as `amount`. The other
individual parts select the corresponding field in their section. Bloom,
Halation, and Diffusion have no parts: each goes whole, its switch too.

## Edit settings

The tables below name the keys in `edit`. Switches called `enabled`
are booleans. Unless stated otherwise, the numeric settings are
floating-point numbers; a zero value is not necessarily the neutral
value. Except for `version` as described above, settings can be
omitted: the reader fills defaults for the edit schema. A saved preset
may also contain default settings outside its selection, which do not
apply.

### Defaults and ranges

The defaults below are what this reader fills when a field is omitted
from an edit at the current schema, unless stated otherwise. The
ranges are the editor's slider limits, not a JSON validation rule:
some fields are clamped when used and others can retain values outside
the slider. Older files are migrated before their settings are read.
`null` means no value, not zero. Values shown as percentages in the
editor are usually fractions in the file: `0.5` is 50%.

| Setting | Default | Editor range, in file units |
|---|---|---|
| `light.exposure` | `0` | -5 to 5 stops |
| `light.tone.contrast` | `1` | 0.5 to 2 |
| `light.tone.highlights`, `midtones`, `shadows`, `whites` | `0` each | -2 to 2 |
| `light.tone.blacks` | `0` | -0.3 to 0.3 |
| `display_curve` | `channels` | `channels`, `agx` |
| `white_balance` | `{"mode":"as_shot"}` | Custom temperature 2000 to 12000 K, tint -0.05 to 0.05 Duv; picture-offset limits depend on its white |
| `color.saturation`, `vibrance` | `0` each | -1 to 1 |
| `curves` point arrays | Diagonal `[[0,0],[1,1]]`; `red_green` and `blue_yellow` use `[[0,0.5],[1,0.5]]` | Each point's x and y: 0 to 1 |
| `curves.parametric` amounts | `0` each | -1 to 1 |
| `curves.parametric.splits` | `[0.25,0.5,0.75]` | Ordered positions on 0 to 1 |
| `mixer.hue` | Eight zeroes | -30 to 30 degrees per band |
| `mixer.saturation`, `luminance` | Eight zeroes each | -1 to 1 per band |
| `bw.weights` | Eight zeroes | -1 to 1 per band |
| `bw.strength` | `1` | 0 to 3 |
| `grading` wheel `hue`, `saturation` | `0` each | Hue 0 to 360 degrees, saturation 0 to 1 |
| `grading.balance` | `0` | -1 to 1 |
| `grading.harmony.swapped` | `false` | `true` or `false` |
| `tint.hue`, `amount` | `0` each | Hue 0 to 360 degrees, amount 0 to 1 |
| `noise.profiled`, `strength` | `false`, `1.5` when omitted; a new edit starts at `1` and writes it | Strength 0.1 to 3 |
| `detail.texture`, `clarity`, `structure`, `dehaze` | `0` each | -1 to 1 |
| `sharpen.auto_radius`, `radius`, `auto_threshold`, `threshold` | `true`, `0.75`, `true`, `0.1` | Radius 0.4 to 2 pixels; threshold 0 to 2 |
| `sharpen.iterations` | `20` when omitted; a new edit starts at `10` and writes it | 5 to 50 |
| `output_sharpen.amount`, `radius`, `threshold` | `0`, `1`, `0.01` | 0 to 2; 0.5 to 3 pixels; 0 to 0.1 |
| `lens.manual`, `ca_red`, `ca_blue` | `0` each | Manual -0.5 to 0.5; CA -0.01 to 0.01 |
| `lens.ca_mode` | left out | `auto` or `manual` |
| `lens.chosen` | `from_file` | A database lens or LCP can be selected by name |
| `lens.auto_scale`, `scale` | `true`, `1` | Scale 0.5 to 2 |
| `lens.defringe_radius`, `defringe_threshold` | `2`, `13` | Radius 0.5 to 5 pixels; threshold 0 to 100 |
| `lens.defringe_purple_center`, `defringe_green_center` | `310`, `130` | 0 to 360 degrees |
| `lens.defringe_purple_width`, `defringe_green_width` | `120` each | 10 to 360 degrees |
| `lens.defringe_purple_amount`, `defringe_green_amount` | `1` each | 0 to 1 |
| `look.enabled` | `true` | |
| `look.lut`, `strength` | `none`, `1` | Strength 0 to 1 |
| `vignette.amount`, `midpoint`, `feather`, `roundness` | `0`, `0.5`, `0.5`, `0` | -5 to 5 stops; 0 to 1; 0 to 1; -1 to 1 |
| `vignette.place` | `scene` | `scene`, `display` |
| `vignette.center` | `[0.5, 0.5]` | fractions of the frame's width and height from its top left, each 0 to 1 |
| `grain.amount`, `size`, `roughness` | `0`, `0.5`, `0.5` | 0 to 2; 0.1 to 2; 0 to 1 |
| `grain.kind` | `cubic` | `cubic`, `tabular` |
| `effects.bloom.amount`, `radius`, `threshold` | `0`, `0.008`, `0` | 0 to 1; 0.001 to 0.02 of the long edge; -4 to 2 stops |
| `effects.halation.amount`, `radius`, `threshold`, `hue` | `0`, `0.005`, `0`, `39` | 0 to 1; 0.001 to 0.02 of the long edge; -4 to 2 stops; 0 to 360 degrees |
| `effects.diffusion.amount`, `radius` | `0`, `0.015` | 0 to 0.5; 0.005 to 0.08 of the long edge |
| `lens_blur.amount`, `range`, `boost` | `0.5`, `0.1`, `0.25` | 0 to 1 each |
| `lens_blur.focus` | `null` (Auto) | 0.01 to 1 |
| `lens_blur.shape` | `round` | `round` |
| `film.exposure` | `0` | -3 to 3 stops |
| `film.halation_amount`, `grain_amount` | `1` each | 0 to 2, `1` the default; under 0.005 is none |
| `film.grain_color_amount` | `null` (as `grain_amount`) | 0 to 2; under 0.005 is none |
| `film.filter` | `none` | `none`, `yellow`, `orange`, `red`, `green`, `blue` |
| `film.format` | `35mm` | `35mm`, `6x6`, `6x7`, `6x9`, `4x5`, `8x10` |
| `negative.film_type`, `base_source` | `color-negative`, `fallback` | `color-negative`, `black-white-negative`, `slide`; `sampled`, `manual`, `fallback` |
| `negative.base` | `[1, 1, 1]` | Three linear working-space values; with `base_source` at `fallback` the conversion uses its own fallback base instead |
| `negative.exposure`, `balance` | `0`; `[0, 0, 0]` | -2 to 2 stops each; plus brightens the positive, or that channel of it |
| `negative.black`, `white` | `[0, 0, 0]`, `[2, 2, 2]` | 0 to 4 density each, used while `auto_black_white` is `false` |
| `demosaic`, `hot_pixels`, `highlight_fill` | `amaze-vng4`, `normal`, `null` | Demosaic and hot pixel choices are listed below; fill names a model version |
| `camera.profile` | `embedded` | `embedded` or a DCP name |

`enabled` defaults to `true` for Light, Color, Curves, Mixer, Grading,
Tint, Noise, Detail, both sharpening sections, Lens, Vignette, Grain,
and each of Bloom, Halation, and Diffusion. Black and white's, Negative's, and Lens
blur's `enabled` default to `false`. `negative.auto_black_white` and
`negative.black_white_linked` default to `true`. Lens's `profile`, `distortion`, `chromatic_aberration`, and
`vignetting` default to `true`; `defringe` defaults to `false`. The
camera's `look_table` and `tone_curve` default to `false`. The preset's own
`sections` and `parts` default to empty arrays, `masks` to `replace`,
and `name` to an empty string.

The edit also has `version` (the edit schema, currently `10`) and
`process` (the rendering version). If `process` is omitted from an
edit object, the reader uses `1`; a newly created edit uses the current
process, `18`. These are metadata, not selectable preset controls.
Before 1.0, `process` only records which rendering the preset was made
with; this build renders it using its own current rendering.

### Light, color, and curves

| Key | Contents |
|---|---|
| `light.enabled` | Light switch. |
| `light.exposure` | Exposure in stops. |
| `light.tone` | `contrast` is a slope, neutral at `1`; `highlights`, `midtones`, `shadows`, and `whites` are shifts in stops; `blacks` is the black-point adjustment. |
| `display_curve` | `channels` or `agx`. |
| `color` | `enabled`, `saturation`, `vibrance`; the latter two scale Oklab chroma, from `-1` to `1`, neutral at `0`. |
| `curves` | `enabled`, `parametric`, and point arrays `rgb`, `red`, `green`, `blue`, `red_green`, `blue_yellow`. Each point is `[x, y]` on axes from `0` to `1`. RGB and channel curves are neutral along the diagonal; the two color curves are neutral at `y = 0.5`. |
| `curves.parametric` | `highlights`, `lights`, `darks`, `shadows` from `-1` to `1`, and three ordered `splits` along the encoded axis. |
| `mixer` | `enabled` and eight-element arrays `hue`, `saturation`, `luminance`: red, orange, yellow, green, aqua, blue, purple, magenta. Hue is in Oklab degrees, saturation is a chroma change, luminance is in stops. |
| `bw` | `enabled`, eight band `weights` in the same order as the mixer, and `strength`. |
| `grading` | `enabled`, `shadows`, `midtones`, `highlights`, and `balance`. Each range is an object with Oklab `hue` in degrees and `saturation` (Strength) from `0` to `1`; balance runs from `-1` to `1`. |
| `grading.harmony` | Left out for Off. An object with a `rule` (`monochromatic`, `analogous`, `complementary`, `split_complementary`, or `triad`), the `anchor` wheel (`shadows`, `midtones`, or `highlights`), and `swapped`. It links the wheels while they are edited and draws nothing: the hues come from the wheels, so write them to fit the rule. |
| `tint` | `enabled`, Oklab `hue` in degrees, and `amount` from `0` to `1`. |

### White balance, detail, and noise

| Key | Contents |
|---|---|
| `white_balance` | `mode` is `as_shot` or `custom`. Custom has `temperature` in kelvin and `tint` in Duv. An `as_shot` object can also have `offset` with `mired` and `tint` for a picture's relative white balance. An unknown mode reads as `as_shot`. |
| `noise` | `enabled`, `profiled`, and `strength` select the profiled denoiser. The learned denoiser's settings belong to the frame and are not applied by a preset. |
| `detail` | `enabled`, `texture`, `clarity`, `structure`, and `dehaze`; the controls run from `-1` to `1`. |
| `sharpen` | `enabled`, `auto_radius`, `radius`, `iterations`, `auto_threshold`, and `threshold`. Radius is a standard deviation in pixels; threshold is a fraction. If `iterations` is omitted, the reader uses `20`. |
| `output_sharpen` | `enabled`, `amount` from `0` to `2`, `radius` in output pixels, and `threshold` in encoded luminance. |

### Lens, camera, look, and finish

| Key | Contents |
|---|---|
| `lens` | `enabled`, `profile`, `chosen`, `distortion`, `chromatic_aberration`, `vignetting`, `manual`, `ca_red`, `ca_blue`, `ca_mode`, `auto_scale`, `scale`, and the `defringe` fields below. |
| `lens.chosen` | `from_file`, or an object such as `{"database":"lens name"}` or `{"lcp":"profile.lcp"}`. |
| `lens.manual` | Manual distortion's polynomial coefficient; `ca_red` and `ca_blue` are radial scale changes relative to green. `scale` is magnification when `auto_scale` is off. |
| `lens.ca_mode` | `auto` or `manual`: which corrections of the lateral chromatic aberration run. `auto` is the one measured on a raw, or else the profile's, with `ca_red` and `ca_blue` on top; `manual` is `ca_red` and `ca_blue` alone, and no correction when both are `0`. Left out is the same as `auto`, and is what the editor writes for it. |
| `lens.defringe` | Boolean. Its settings are `defringe_radius`, `defringe_threshold`, and `defringe_purple_center`, `defringe_purple_width`, `defringe_purple_amount`, `defringe_green_center`, `defringe_green_width`, `defringe_green_amount`. Centers and widths are Oklab hue degrees. |
| `negative` | The film negative's conversion into a positive, after the lens and before the tone tools: `enabled`, `film_type` (`color-negative`, `black-white-negative`, or `slide`, which is shown as it is and adds no stage; an unknown film type reads as a color negative), `base` (the clear film's three linear working-space values) and `base_source` (`sampled`, `manual`, or `fallback`; an unknown base source reads as the fallback), `exposure` in stops, `balance` (three per-channel shifts in stops, plus brightening that channel in the positive), `black` and `white` (three density points each), `auto_black_white` (the points are measured from the frame while it is on), and `black_white_linked` (the channels share one black and one white point). A preset does not carry it by default: the base is one roll's. |
| `camera` | `profile` is `embedded` or a DCP name; `look_table` and `tone_curve` are switches. Applying a named profile turns its look table on; the embedded profile has neither its own look table nor tone curve. |
| `look` | `enabled` is the section's switch, left out while on; `lut` is `none` or a look-table name, and `strength` runs from `0` to `1`. |
| `vignette` | `enabled`, `amount` in stops, `midpoint`, `feather`, `roundness`, `place` (`scene` or `display`), and `center` (`[x, y]`, fractions of the frame from its top left, left out in the middle). An unknown place acts as `scene` and is dropped on write. |
| `grain` | `enabled`, `amount` from `0` to `2`, `size` in thousandths of the frame width, `roughness` from `0` to `1`, and `kind` (`cubic` or `tabular`). |
| `effects` | `bloom`, `halation`, and `diffusion`, each with its own `enabled`: light spread in the scene before the tone curve, doing nothing while every `amount` is `0`; an effect switched off acts as its `amount` at `0`. Bloom's and Halation's `amount` is the share of the light over the threshold spread (for Halation, the strength of its second exposure); `radius` is a standard deviation as a fraction of the frame's long edge; `threshold` is in stops over a diffuse white. Halation's `hue` is the Oklab hue in degrees it returns in. Diffusion's `amount` is the share of all the light spread, and its `radius` is as above. Values past the editor's ranges are clamped when used. |
| `lens_blur` | `enabled`, `amount`, `focus`, `range`, `boost`, and `shape`: a shallow depth of field from the frame's depth. `amount` is the deepest blur behind the focus, as a share of the largest; `focus` is the disparity in focus, from near `1` toward infinity at `0`, or `null` for Auto, found on the frame when it is developed; `range` is the relative defocus still in focus; `boost` is how far a lone light is raised before the blur. `shape` is `round`, the only shape so far. A preset does not carry `focus`: applying one sets the frame's focus to Auto. |
| `film` | `enabled`, `negative`, `paper`, `base`, `exposure`, `halation`, `grain`, `halation_amount`, `grain_amount`, `grain_color_amount`, `filter`, and `format`: a film simulation, a negative printed on a paper, in the display curve's place. `negative` and `paper` are stock ids of the film data (`kodak_portra_400`, `kodak_portra_endura`); a stock the film data lacks renders the frame without the film and is kept as written. When `negative` names a slide film it is scanned, not printed, and `paper` is kept and unused. `base` is the print exposure, in stops, that lands mid grey where the display curve puts it, recorded when the pair was chosen; `null` matches it when the frame is developed. `exposure` is the print's brightness on top of it, in stops. `halation` and `grain` are switches, and `halation_amount` and `grain_amount` how much of each while its switch is on, left out at `1`. An amount of 0 is written as the switch off; an older greycard ignores the amounts and applies `1`. `grain_color_amount` splits the grain: with a number, `grain` and `grain_amount` are the grain's brightness and it is the grain's color, `0` none of it; left out or `null`, one amount serves both. It does nothing on a print of one color, black and white film or paper, and an older greycard ignores it. `filter` is a colored filter in front of the lens, `none`, `yellow`, `orange`, `red`, `green`, or `blue`; a neutral grey exposes the film as without it. `format` is the size of film the picture is taken as, `35mm`, `6x6`, `6x7`, `6x9`, `4x5`, or `8x10`: its long edge is the picture's, so grain and halation cover less of the picture on a larger one. It is left out at `35mm`; a preset without it keeps the format of a picture that has a film already, and gives one with none over 10000 pixels on its long side a larger format, picked by its size. An older greycard ignores it and prints 35 mm. |
| `demosaic` | `amaze-vng4`, `rcd-vng4`, `amaze`, `rcd`, `vng4`, `bilinear`, `markesteijn-1`, `markesteijn-3`, `markesteijn-3-bilinear`, `mimizan`, or `mimizan-bilinear`. The frame's mosaic determines which methods can run. |
| `hot_pixels` | `off`, `normal`, or `aggressive`: how hard the hot pixel repair looks. `normal` takes a photosite far out from its own color's neighbors when the other colors round it sit at their background; `aggressive` also lowers the threshold on a frame dense with defects (a long exposure), takes a defect that bleeds slightly into the next photosite, and takes a defect of several photosites of one color. Left out at `normal`. |
| `highlight_fill` | A learned highlight-fill version name, or `null` when off. |

## Local adjustments

`edit.adjustments` (Masks in the panel) is an array. A preset carries
it when `adjustments` is in `sections`; a save can select individual
masks. Each adjustment has:

| Key | Meaning |
|---|---|
| `id` | Numeric identifier; applying a preset gives its masks their own IDs. |
| `name` | Name shown in the panel. |
| `enabled` | Whether the adjustment acts. |
| `opacity` | Strength from `0` to `1`; omitted means `1`. |
| `mask` | The region on which the look acts. |
| `look` | The local settings, described below. |

For example, this shortened preset adds a radial exposure adjustment
to the frame's masks:

```json
{
  "version": 10,
  "name": "Radial lift",
  "sections": ["adjustments"],
  "masks": "join",
  "edit": {
    "version": 10,
    "adjustments": [
      {
        "id": 1,
        "name": "Radial 1",
        "enabled": true,
        "mask": {
          "components": [
            {
              "shape": {
                "kind": "radial",
                "center": [0.5, 0.3],
                "radius": [0.2, 0.15],
                "angle": 0.0,
                "feather": 0.5
              },
              "mode": "add",
              "invert": false,
              "enabled": true
            }
          ],
          "invert": false
        },
        "look": { "light": { "exposure": 0.5 } }
      }
    ]
  }
}
```

With `join`, a mask already on the frame is not added twice, and no
mask is added past 16. The frame's own masks are never trimmed. With
`replace`, the preset's masks replace the frame's.

The local `look` can contain `light`, `curves`, `mixer`, `color`,
`grading`, and `tint` as above, plus:

- `white_balance`: `mode` is `off`, `absolute`, `relative`, or
  `kept_relative`. Absolute uses `temperature` in kelvin and `tint` in
  Duv; relative uses `mired` and `tint`. `kept_relative` is switched
  off with its `mired` and `tint` offset kept for when it is turned
  back on. An `off` mode can retain a `temperature` and `tint` for
  when it is turned back on. An unknown mode reads as `off` without
  retained values.
- `detail`: `enabled`, `texture`, `clarity`, `structure`, `dehaze`,
  `sharpen`, `output_sharpen`, `output_sharpen_radius`, and
  `output_sharpen_threshold`. `sharpen` and `output_sharpen` are
  local sharpening adjustments; the optional radius and threshold are
  the mask's own values, or `null` to use the global settings.
- `grain`: `enabled` and `amount`, from `-1` to `1`, added to the
  picture's grain amount under the mask.

### Masks and shapes

A `mask` has an ordered `components` array, an `invert` boolean, and
`refine` (Refine edge) from `0` to `1`. Each component has `enabled`,
`invert`, `mode` (`add`, `subtract`, or `intersect`), and a `shape`
object. A shape's `kind` selects its fields:

At a picture point, greycard starts with a mask weight of zero and
combines enabled components in order. With the accumulated weight
`a` and the component's weight `s`, `add` gives `a + s - a*s`,
`subtract` gives `a*(1-s)`, and `intersect` gives `a*s`. A
component's `invert` first replaces `s` with `1-s`; the mask's
`invert` inverts the combined result. A mask with no enabled,
recognized shapes remains empty even if inverted. An added,
non-inverted brush can also cut the accumulated weight, as described
below. `refine` adjusts the composed edge against the picture with a
guided filter; it is a setting, not a stored refined raster.

| Kind | Fields |
|---|---|
| `linear` | `from` and `to`: two points defining the gradient; and an optional `curvature`, usually from `-2` to `2`, that bends it into a parabola (`0`, the default, is straight). |
| `radial` | `center`, `radius` (two radii), `angle` in degrees, and `feather` from `0` to `1`. |
| `brush` | `strokes`: an ordered array of brush strokes. |
| `subject`, `background` | An optional `fine`, `true` for fine edges. |
| `sky` | `picks`: optional correction clicks. |
| `landscape` | `group`: `water`, `foliage`, `mountain`, or `building`; other strings are accepted. |
| `object` | `picks` and `boxes`; each box is a pair of points; and an optional `fine`, `true` for fine edges. |
| `part` | `phrase`, `route` (`whole`, `eye`, or `mouth`; other strings are accepted), and optional `person`. |
| `luminance` | `low`, `high`, `low_feather`, `high_feather`, in Oklab lightness. |
| `color` | Oklab `hue`, `width`, and `hue_feather` in degrees, plus `chroma` and `chroma_feather`. |
| `depth` | `near`, `far`, `near_feather`, `far_feather`; depth is relative to the frame, from near `0` to far `1`. |
| `fill_frame` | No additional fields; the whole frame, edge to edge. |

Points and radii are pairs of numbers in units of the developed
picture's width, in both directions. A `pick` has `pos` and a
`positive` boolean. A brush stroke has `points`, `radius` (Size) in the
same units, `feather` and `flow` (Opacity) from `0` to `1`, and `op`:
`add`, `subtract`, `erase`, or `lift` (what Subtract did in older files).
Other `group` and `route` strings are kept on write, but the shape
counts as unknown to this build.

A `person` has `at`, a face position; `signature`, an object with
`kind` and numeric `values`; and optionally `picture`, the source
picture's content hash. The signature is model data, not a portable
description of a person. Subject, sky, landscape, object, person, and
depth shapes depend on greycard's models and the target picture; the
file does not contain their resulting masks.

#### Defaults and controls

An adjustment defaults to `id: 0`, an empty `name`, `enabled: true`,
and `opacity: 1`. Its mask defaults to no components, `invert: false`,
and `refine: 0`. A component defaults to `enabled: true`,
`invert: false`, `mode: "add"`, and a linear shape from `[0,0]` to
`[0,1]`. A stroke defaults to no points, `radius: 0.05`,
`feather: 0.5`, `flow: 1`, and `op: "add"`. A sky's omitted `picks`
and an omitted `person` are respectively an empty array and `null`.
An omitted `curvature` is `0`, a straight gradient, and an omitted
`fine` is `false`.
Other shape fields shown in the table are required for that kind; a
known `kind` missing a required field causes the whole preset to be
refused. An unknown `kind` reads as an unknown shape and is dropped on
write.

The local look's Light, Color, Curves, Mixer, Grading, Tint, and
Detail use the same defaults and ranges as their global counterparts.
The local white defaults to `{"mode":"off"}`. Its absolute temperature
and tint default to 5500 K and `0` Duv; a relative offset defaults to
`0` mired and `0` Duv. The absolute controls run from 2000 to 12000 K
and -0.05 to 0.05 Duv; the relative controls run from -450 to 450
mired and -0.1 to 0.1 Duv.

Local `detail.sharpen` defaults to `0` and runs from -1 to 1;
`detail.output_sharpen` defaults to `0` and runs from -1 to 2 (from
0 when the picture's output sharpen is off). Its
optional `output_sharpen_radius` and `output_sharpen_threshold` default
to `null`, meaning the global settings; their controls run from 0.5 to
3 pixels and 0 to 0.1. Local `grain.enabled` defaults to `true` and
`grain.amount` to `0`; amount runs from -1 to 1.

Mask `opacity` (Opacity), `refine` (Refine edge), radial `feather`,
brush `feather`, and brush `flow` (Opacity) have controls from 0 to 1.
Brush `radius` (Size) runs from 0.002 to 0.5 of the picture width.
Luminance and depth endpoints run from 0 to 1, with feathers from 0
to 0.5. Color-mask hue runs from 0 to 360 degrees, width from 0 to
180 degrees, hue feather from 0 to 90 degrees, chroma from 0 to 0.2,
and chroma feather from 0 to 0.1. Positions are not percentages of
each axis independently: both coordinates use the picture's width,
and may lie outside the picture.

#### A painted mask

A brush shape stores a list of strokes, not an image of the painted
mask. Each stroke keeps its points in drawing order, its radius,
feather, flow, and operation. For example, this is a `shape` inside
one component:

```json
{
  "kind": "brush",
  "strokes": [
    {
      "points": [[0.2, 0.3], [0.25, 0.32], [0.3, 0.35]],
      "radius": 0.05,
      "feather": 0.5,
      "flow": 0.8,
      "op": "add"
    }
  ]
}
```

greycard rebuilds a raster by stamping feathered discs along each
stroke, interpolating between its points. In this build the brush
raster is 2048 pixels wide, with height following the picture's
aspect. `add` paints, `subtract` cuts, and `erase` clears the brush's
own paint and cuts. `lift` clears the brush's own paint and cuts by
the flow, feathered, without cutting earlier shapes: it is what a
Subtract stroke did before schema version 8. The stroke's operation
is separate from the component's `mode`, which combines the shape with
earlier components.
In particular, a non-inverted brush joined with `add` can cut from
the mask before it; other brush combinations use its paint as a shape.
The resulting raster is not stored in the preset.

#### A background or other learned mask

A Background shape with its Fine edges off is stored as just:

```json
{"kind": "background"}
```

It is a distinct kind, not a Subject shape with its `invert` flag
set. This build obtains its weight as one minus the Subject model's
matte. The subject matte is computed for the picture on which the
preset is applied; it is not embedded in the JSON. A later model could
make Background differently. Sky keeps its optional correction clicks,
Object its clicks and boxes, and a person-part shape its phrase, route,
and optional person information; their model-generated rasters are
likewise rebuilt for the target picture. A shape that needs a model
cannot be reproduced from the preset alone without that model and
picture.

## Versions and further detail

An older preset may omit fields that did not exist when it was saved.
greycard migrates its edit when reading it, and fills missing values
with the defaults for that schema. Fields and recognized values may
grow in later versions. An older greycard may reject a newer schema,
or read a preset but ignore settings it does not understand, even
when the schema version is unchanged. There is no automatic conversion
back to an older version; changing the version number alone does not
make a preset compatible. Keep the original file when translating or
trying it in an older build. Do not treat an omitted value as zero
without checking its default.

The implementation defines the exact serialization and processing:
[`Preset`](https://github.com/jessolmstead/greycard/blob/master/crates/greycard-edit/src/preset.rs),
[`Edit` and `Adjustment`](https://github.com/jessolmstead/greycard/blob/master/crates/greycard-edit/src/edit.rs),
and [mask shapes](https://github.com/jessolmstead/greycard/blob/master/crates/greycard-edit/src/mask.rs).
The [schema 10 field census](https://github.com/jessolmstead/greycard/blob/master/crates/greycard-edit/fixtures/filled-at-10.txt)
records fields and reader defaults, including frame-edit fields that a
preset does not carry. Fields added after the schema 10 census are
listed [separately](https://github.com/jessolmstead/greycard/blob/master/crates/greycard-edit/src/sparse/census.rs).
Neither list is a newer-version compatibility promise.

## Field index

Paths are relative to `edit`: `[]` means an array element, and
`{kind}` or `{mode}` selects a variant, not a literal JSON key.
These rows include optional fields accepted by the reader, even where
the writer leaves them out. Frame-only geometry (all but
`desqueeze`), retouch, learned
denoising, and frame metadata are not preset controls.

A quick-brush association may be carried with a mask.
`masking_brush.id` identifies the brush, and an id the reader does not
know is kept as it is; `radius`, `feather`, `opacity`, and `op` hold its
next-stroke settings. They do not change strokes already recorded in
the mask, or the picture.

| Object | Fields |
|---|---|
| `adjustments[]` | `enabled`, `id`, `look`, `mask`, `masking_brush`, `name`, `opacity` |
| `adjustments[].masking_brush` | `feather`, `id`, `opacity`, `op`, `radius` |
| `adjustments[].look` | `color`, `curves`, `detail`, `grading`, `grain`, `light`, `mixer`, `tint`, `white_balance` |
| `adjustments[].look.color` | `enabled`, `saturation`, `vibrance` |
| `adjustments[].look.curves` | `blue`, `blue_yellow`, `enabled`, `green`, `parametric`, `red`, `red_green`, `rgb` |
| `adjustments[].look.curves.parametric` | `darks`, `highlights`, `lights`, `shadows`, `splits` |
| `adjustments[].look.detail` | `clarity`, `dehaze`, `enabled`, `output_sharpen`, `output_sharpen_radius`, `output_sharpen_threshold`, `sharpen`, `structure`, `texture` |
| `adjustments[].look.grading` | `balance`, `enabled`, `harmony`, `highlights`, `midtones`, `shadows` |
| `adjustments[].look.grading.harmony` | `anchor`, `rule`, `swapped` |
| `adjustments[].look.grading.highlights` | `hue`, `saturation` |
| `adjustments[].look.grading.midtones` | `hue`, `saturation` |
| `adjustments[].look.grading.shadows` | `hue`, `saturation` |
| `adjustments[].look.grain` | `amount`, `enabled` |
| `adjustments[].look.light` | `enabled`, `exposure`, `tone` |
| `adjustments[].look.light.tone` | `blacks`, `contrast`, `highlights`, `midtones`, `shadows`, `whites` |
| `adjustments[].look.mixer` | `enabled`, `hue`, `luminance`, `saturation` |
| `adjustments[].look.tint` | `amount`, `enabled`, `hue` |
| `adjustments[].look.white_balance{absolute}` | `mired`, `mode`, `temperature`, `tint` |
| `adjustments[].look.white_balance{kept_relative}` | `mired`, `mode`, `temperature`, `tint` |
| `adjustments[].look.white_balance{off}` | `mired`, `mode`, `temperature`, `tint` |
| `adjustments[].look.white_balance{relative}` | `mired`, `mode`, `temperature`, `tint` |
| `adjustments[].mask` | `components`, `invert`, `refine` |
| `adjustments[].mask.components[]` | `enabled`, `invert`, `mode`, `shape` |
| `adjustments[].mask.components[].shape{background}` | `fine`, `kind` |
| `adjustments[].mask.components[].shape{brush}` | `kind`, `strokes` |
| `adjustments[].mask.components[].shape{brush}.strokes[]` | `feather`, `flow`, `op`, `points`, `radius` |
| `adjustments[].mask.components[].shape{color}` | `chroma`, `chroma_feather`, `hue`, `hue_feather`, `kind`, `width` |
| `adjustments[].mask.components[].shape{fill_frame}` | `kind` |
| `adjustments[].mask.components[].shape{depth}` | `far`, `far_feather`, `kind`, `near`, `near_feather` |
| `adjustments[].mask.components[].shape{landscape}` | `group`, `kind` |
| `adjustments[].mask.components[].shape{linear}` | `curvature`, `from`, `kind`, `to` |
| `adjustments[].mask.components[].shape{luminance}` | `high`, `high_feather`, `kind`, `low`, `low_feather` |
| `adjustments[].mask.components[].shape{object}` | `boxes`, `fine`, `kind`, `picks` |
| `adjustments[].mask.components[].shape{object}.picks[]` | `pos`, `positive` |
| `adjustments[].mask.components[].shape{part}` | `kind`, `person`, `phrase`, `route` |
| `adjustments[].mask.components[].shape{part}.person` | `at`, `picture`, `signature` |
| `adjustments[].mask.components[].shape{part}.person.signature` | `kind`, `values` |
| `adjustments[].mask.components[].shape{radial}` | `angle`, `center`, `feather`, `kind`, `radius` |
| `adjustments[].mask.components[].shape{sky}` | `kind`, `picks` |
| `adjustments[].mask.components[].shape{sky}.picks[]` | `pos`, `positive` |
| `adjustments[].mask.components[].shape{subject}` | `fine`, `kind` |
| `bw` | `enabled`, `strength`, `weights` |
| `camera` | `look_table`, `profile`, `tone_curve` |
| `color` | `enabled`, `saturation`, `vibrance` |
| `curves` | `blue`, `blue_yellow`, `enabled`, `green`, `parametric`, `red`, `red_green`, `rgb` |
| `curves.parametric` | `darks`, `highlights`, `lights`, `shadows`, `splits` |
| `detail` | `clarity`, `dehaze`, `enabled`, `output_sharpen`, `output_sharpen_radius`, `output_sharpen_threshold`, `sharpen`, `structure`, `texture` |
| `edit` | `adjustments`, `bw`, `camera`, `color`, `curves`, `demosaic`, `detail`, `display_curve`, `effects`, `film`, `geometry`, `grading`, `grain`, `highlight_fill`, `hot_pixels`, `lens`, `lens_blur`, `light`, `look`, `mixer`, `negative`, `noise`, `output_sharpen`, `process`, `sharpen`, `tint`, `version`, `vignette`, `white_balance` |
| `effects` | `bloom`, `diffusion`, `halation` |
| `effects.bloom` | `amount`, `enabled`, `radius`, `threshold` |
| `effects.diffusion` | `amount`, `enabled`, `radius` |
| `effects.halation` | `amount`, `enabled`, `hue`, `radius`, `threshold` |
| `film` | `base`, `enabled`, `exposure`, `filter`, `format`, `grain`, `grain_amount`, `grain_color_amount`, `halation`, `halation_amount`, `negative`, `paper` |
| `grading` | `balance`, `enabled`, `harmony`, `highlights`, `midtones`, `shadows` |
| `grading.harmony` | `anchor`, `rule`, `swapped` |
| `grading.highlights` | `hue`, `saturation` |
| `grading.midtones` | `hue`, `saturation` |
| `grading.shadows` | `hue`, `saturation` |
| `grain` | `amount`, `enabled`, `kind`, `roughness`, `size` |
| `geometry` | `desqueeze` |
| `lens` | `auto_scale`, `ca_blue`, `ca_mode`, `ca_red`, `chosen`, `chromatic_aberration`, `defringe`, `defringe_green_amount`, `defringe_green_center`, `defringe_green_width`, `defringe_purple_amount`, `defringe_purple_center`, `defringe_purple_width`, `defringe_radius`, `defringe_threshold`, `distortion`, `enabled`, `manual`, `profile`, `scale`, `vignetting` |
| `lens.chosen` | `database`, `lcp` |
| `lens_blur` | `amount`, `boost`, `enabled`, `focus`, `range`, `shape` |
| `light` | `enabled`, `exposure`, `tone` |
| `light.tone` | `blacks`, `contrast`, `highlights`, `midtones`, `shadows`, `whites` |
| `look` | `enabled`, `lut`, `strength` |
| `mixer` | `enabled`, `hue`, `luminance`, `saturation` |
| `negative` | `auto_black_white`, `balance`, `base`, `base_source`, `black`, `black_white_linked`, `enabled`, `exposure`, `film_type`, `white` |
| `noise` | `enabled`, `profiled`, `strength` |
| `output_sharpen` | `amount`, `enabled`, `radius`, `threshold` |
| `sharpen` | `auto_radius`, `auto_threshold`, `enabled`, `iterations`, `radius`, `threshold` |
| `tint` | `amount`, `enabled`, `hue` |
| `vignette` | `amount`, `center`, `enabled`, `feather`, `midpoint`, `place`, `roundness` |
| `white_balance{as_shot}` | `mode`, `offset`, `temperature`, `tint` |
| `white_balance{as_shot}.offset` | `mired`, `tint` |
| `white_balance{custom}` | `mode`, `offset`, `temperature`, `tint` |
