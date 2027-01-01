# §1131. Fujifilm Dynamic Range, white balance shift, and Camera Match measurements (2026-12-29)

Fujifilm `.RAF` files combine three independent camera mechanisms:
as-shot white balance gains (`WB_GRBLevels`, which may or may not
include `WhiteBalanceFineTune`), deliberate raw underexposure for
Dynamic Range (`DR200`, `DR400`, `DR Auto`, or `D-Range Priority`),
and film simulation plus recipe tweaks (`Color`, `Color Chrome Effect`,
`Color Chrome FX Blue`, `Highlight Tone`, and `Shadow Tone`).

This note records the three-layer architecture, the MakerNote lift
mapping, and the real-camera measurements behind the user guide's
Fujifilm section (`docs/guide/camera-match.md`), §823, §890, §901,
§1063, §1085, and §1112.

## Three separate layers

```mermaid
flowchart TD
    A["Fujifilm .RAF file (raw data + embedded JPEG + MakerNotes)"] --> B["Layer 1: Raw Decode (WB_GRBLevels)"]
    A --> C["Layer 2: Capture Lift (Edit::lift -> Source::lifted)"]
    A --> D["Layer 3: Camera Match Look (.cube 3D LUT)"]

    B --> B1["As-shot white balance in linear camera space\n(includes WB Shift on X-H2 & GFX100RF; unshifted on GFX 50R, X-Pro2, X-Pro1)"]
    C --> C1["DR200 / DRP Weak: +1.0 EV | DR400 / DRP Strong: +2.0 EV\nShifts exposure zero AND display white together into the highlight shoulder"]
    D --> D1["Color & tone rendering of the film simulation + recipe\nApplied at the end of Develop, reusable across DR settings"]

    B1 --> E["Scene-referred Develop (linear Rec.2020)"]
    C1 --> E
    E --> F["Display Curve (Per channel or AgX)"]
    F --> D1
```

## Capture lift mapping (`fujifilm_lift()`)

`fujifilm_lift()` in `crates/greycard-core/src/decode/style.rs` reads
the capture lift independently of Camera Match grouping. Inside
`Source::lifted()`, `Edit::lift` is added to `white_baseline` rather
than `light.exposure`, shifting exposure zero and display white
together into the highlight shoulder (§775, §890).

| Camera setting | MakerNote tags read | Capture lift (`Edit::lift`) |
|---|---|---:|
| **D-Range Priority** (`0x1443` present — wins first) | `0x1445` (Auto) or `0x1444` (Fixed): `1` Weak / `2` Strong | `+1.0 EV` / `+2.0 EV` |
| **Manual DR** (`0x1402 = 1` or absent) | `0x1403` (`DevelopmentDynamicRange`): `100` / `200` / `400` | `0.0` / `+1.0` / `+2.0 EV` |
| **DR Auto** (`0x1402 = 0`) | `0x140b` (`AutoDynamicRange`): `100` / `200` / `400` | `0.0` / `+1.0` / `+2.0 EV` |
| **Standard** (`0x1402 = 256`) | *(100%)* | `0.0 EV` |
| Wide modes (`512`, `513`) or unknown codes | — | `None` (no lift) |

## Dynamic Range vs. D-Range Priority measurements

### 1. Same-scene 7-shot F9 set on X-H2 (`Reala Ace`, `Color +2, Chrome Weak, Chrome Blue Weak, Highlight -0.5, Shadow -0.5`)

All seven `.RAF` frames (`DSCH2819`–`DSCH2825`) were shot at f/9 on
the same scene and measured with `greycard-ui 0.15.0`
(`--measure-baseline` and lifted default develops, with no sidecars
so `Edit::lift` applies automatically):

| Frame | Setting | `Edit::lift` | Baseline | `--measure-baseline` slider | Registration NCC | Per-frame median exp-aligned ΔE | Shadows `L<0.35` `dL` | Midtones `0.35–0.50` `dL` | Highlights `L>0.80` `dL` |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `DSCH2819` | DR Auto → 100 | `0.0 EV` | `0.80` | `-0.28` | `0.993` | `0.0295` | `+0.0245` | `+0.0564` | `-0.0072` |
| `DSCH2820` | Manual DR100 | `0.0 EV` | `0.80` | `-0.45` | `0.993` | `0.0371` | `-0.0067` | `+0.0096` | `-0.0957` |
| `DSCH2821` | Manual DR200 | `+1.0 EV` | `1.80` | `-0.39` | `0.993` | `0.0313` | `+0.0223` | `+0.0556` | `-0.0036` |
| `DSCH2822` | Manual DR400 | `+2.0 EV` | `2.80` | `-0.47` | `0.993` | `0.0309` | `+0.0169` | `+0.0505` | `-0.0019` |
| `DSCH2823` | DRP Auto → Weak | `+1.0 EV` | `1.80` | `-0.84` | `0.989` | `0.0316` | `-0.0487` | `+0.0078` | `-0.0026` |
| `DSCH2825` | DRP Fixed → Weak | `+1.0 EV` | `1.80` | `-0.81` | `0.990` | `0.0316` | `-0.0440` | `+0.0029` | `-0.0039` |
| `DSCH2824` | DRP Fixed → Strong | `+2.0 EV` | `2.80` | `-1.40` | `0.984` | `0.0536` | `-0.1487` | `-0.0663` | — |

**Note on `DSCH2820` (Manual DR100) vs. `DSCH2819` (DR Auto → 100):**
Under per-frame median alignment, `DSCH2819` (DR Auto → 100),
`DSCH2821` (Manual DR200), and `DSCH2822` (Manual DR400) sit within
`0.002` ΔE (`0.0295` / `0.0313` / `0.0309`) with highlights within
`0.005` L (`-0.0072` / `-0.0036` / `-0.0019`). `DSCH2820` (Manual
DR100) had identical camera settings to `DSCH2819` (`1/80 s`, `f/9.0`,
`ISO 200`, `Highlight -0.5`, `Shadow -0.5`, `WB Auto`), shot 6 seconds
later under ~0.18 stops brighter ambient sky. That pushed 684 smooth
sky blocks in the camera JPEG past the script's `0.97` clip cutoff
(`684` clipped vs. `0` on `DSCH2819`/`DSCH2822` and `1` on
`DSCH2821`), dropping the frame's `L >= 0.80` share from over 50% to
23% and flipping the bimodal median from `-0.16..-0.23` EV to `-0.65`
EV. Evaluated at a common `-0.20` EV alignment, all four frames track
together in shadows and midtones, with a small monotonic highlight
rise toward DR400:

| Frame | Setting | Kept blocks (`L<0.5` / `L>=0.8`) | At `-0.20` EV: ΔE | Shadows `L<0.35` `dL` | Midtones `0.35–0.50` `dL` | Highlights `L>0.80` `dL` |
|---|---|---:|---:|---:|---:|---:|
| `DSCH2819` | DR Auto → 100 | `1,743` (`801` / `923`) | `0.0305` | `+0.0215` | `+0.0518` | `-0.0160` |
| `DSCH2820` | Manual DR100 | `979` (`727` / `224`) | `0.0365` | `+0.0230` | `+0.0557` | `-0.0089` |
| `DSCH2821` | Manual DR200 | `1,676` (`716` / `935`) | `0.0313` | `+0.0216` | `+0.0546` | `-0.0055` |
| `DSCH2822` | Manual DR400 | `1,593` (`675` / `894`) | `0.0315` | `+0.0188` | `+0.0535` | `+0.0036` |

By contrast, D-Range Priority Weak and Strong force Highlight and
Shadow Tone to `0`, lift shadows by `0.07`–`0.17` Oklab L, and shift
exposure by an extra `-0.4` to `-0.95` stops—confirming D-Range
Priority belongs in its own group (§823).

### 2. Multi-shoot X-H2 Astia recipe cross-test (50 frames)

An existing `0.15.0` 40-frame DR100-fitted `.cube` look (`fit: 4`,
per-channel curve) evaluated across 50 registered frames from multiple
shoots (`Astia, Color +2, Chrome Weak, Chrome Blue Weak, Highlight
-0.5, Shadow -0.5`):

| Subset | Usable frames | Blocks | Raw EV median (sd) | No-look ΔE | DR100 `.cube` ΔE | `\|dL\|` | Chroma | `L>0.80` `dL` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Manual DR100 | 11 | 23,689 | `-0.523` (`0.139`) | `0.0286` | **`0.0225`** | `0.0203` | `0.0063` | `-0.0382` |
| Manual DR200 | 11 | 28,169 | `-0.399` (`0.113`) | `0.0216` | **`0.0188`** | `0.0167` | `0.0054` | `-0.0200` |
| DR Auto → 200 | 10 | 29,461 | `-0.442` (`0.279`) | `0.0210` | **`0.0166`** | `0.0152` | `0.0044` | `-0.0258` |
| Manual DR400 | 18 | 40,133 | `-0.586` (`0.199`) | `0.0338` | **`0.0296`** | `0.0253` | `0.0106` | `-0.0239` |

Fitting a color matrix directly on the 18 DR400 frames vs. applying
the DR100 matrix to DR400 differed by `0.0020` Oklab ΔE (`0.0309` vs.
`0.0329`, chroma `0.0001`).

### 3. Multi-shoot GFX 50R `--match-compare` check (§1085, issue 947, `@farewell-ladmin`)

Measured on 120 Manual DR frames (24 per DR on Classic Chrome
DR100/200/400 and Classic Neg. DR100/400) plus 72 DR Auto frames
(Provia Auto → 100, Auto → 200, and Manual DR100):

- **All-DRs-mixed pooling vs. DR-split:** held-out Oklab ΔE moved by
  at most `0.0025`, with signed highlight `ΔL` (`L > 0.80`) within
  `0.010`–`0.013` L.
- **DR100-first (fitting on DR100 alone once 20+ DR100 frames exist):**
  keeps DR100 frames identical to before; lifted frames stay close in
  ΔE (`+0.0005` to `+0.0017` per channel on Classic Chrome and Provia,
  `+0.0055` on the noisier Classic Neg. night set), while lifted
  highlights (`L > 0.80`) come out `+0.015` to `+0.020` Oklab L
  brighter per channel on some recipes than their own split fit
  (`-0.008` to `+0.001` L under AgX on Classic Chrome and Provia).

Taken together, a DR100-fitted look applied to lifted DR200 and DR400
frames is **close, with slightly brighter highlights** on some recipes.

## White balance shift (`0x100a`) across Fujifilm bodies

Across five measured Fujifilm bodies (§1063 and archive checks):

| Body | Processor generation | Firmware checked | Shifted frames checked | `WB_GRBLevels` carries shift? | Effect in greycard |
|---|---|---|---:|---|---|
| **X-H2** | X-Processor 5 | `0520`, `0530` | 220 Auto (plus 2026 frames) | **Yes** (`220 / 220` shifted) | Raw opens shifted; WB shift is **not** part of the look |
| **GFX100RF** | X-Processor 5 | — | 118 Kelvin / Daylight | **Yes** (`118 / 118` shifted) | Raw opens shifted; WB shift is **not** part of the look |
| **GFX 50R** | X-Processor Pro | `3.11` | 722 Auto + 297 Kelvin | **No** (`722 / 722` equal to Auto) | Raw opens unshifted; WB shift **is** part of the look (`WB R+x B-y`) |
| **X-Pro2** | X-Processor Pro | `0501`, `0511` | 673 Auto (`R+1 B-1` to `R+2 B-2`) | **No** (`673 / 673` equal to Auto) | Raw opens unshifted; WB shift **is** part of the look (`WB R+x B-y`) |
| **X-Pro1** | EXR Processor Pro | `0380` | 299 Auto (`B-1` to `R+4 B-5`) | **No** (`299 / 299` equal to Auto) | Raw opens unshifted; WB shift **is** part of the look (`WB R+x B-y`) |

By default on every Fujifilm body, a nonzero white balance shift
counts as part of the look (`WB R+x B-y`) unless the body is listed
in `FUJI_SHIFT_IN_RAW` (`X-H2` and `GFX100RF`).

To check an untested body (such as `X-T3`, `X-T4`, `X-T5`, `X100V`,
or `X100VI`), run `exiftool` on a single **Auto WB** `.RAF` shot with
a **nonzero WB shift** (unshifted `R+0, B+0` frames always show equal
gains):

```sh
exiftool -Model -FirmwareVersion -WhiteBalance -WhiteBalanceFineTune -WB_GRBLevels -WB_GRBLevelsAuto IMG.RAF
```

If `WB_GRBLevels` equals `WB_GRBLevelsAuto`, the raw leaves the shift
out; if it differs (typically ~3% per Red/Blue step), the raw carries
the shift and the body can be added to `FUJI_SHIFT_IN_RAW`.

## External JPEGs from Fujifilm X RAW Studio

In **This folder** scope, Camera Match also pairs `.jpg`/`.jpeg`
exports saved beside `.RAF` files (see
§1112 for full validation rules
and the 9-pair X-H2 / X-Pro2 parity measurements):

- **Target-side capture lift:** X RAW Studio can lower Dynamic Range
  on export (for example, rendering a DR200 `.RAF` at DR100). Camera
  Match measures against the external JPEG's own DR lift rather than
  the raw's embedded lift.
- **White balance shift (`§1063`):** X RAW Studio never rewrites the
  raw's `WB_GRBLevels`. On `FUJI_SHIFT_IN_RAW` bodies (`X-H2`,
  `GFX100RF`), a shifted raw only pairs with an external JPEG carrying
  the same shift; an unshifted raw—or any body outside
  `FUJI_SHIFT_IN_RAW`—learns any external shift as part of the look.

## Settings summary

| Setting | Role in greycard | Notes |
|---|---|---|
| **Film Simulation** (`0x1401` / mono `0x1003`) | Base group key | Always required for grouping. |
| **Dynamic Range** (`DR100`, `DR200`, `DR400`, `DR Auto`) | Capture lift (`Edit::lift`) | `DR Auto → 100` counts as fixed (§832); lifted in Develop and Camera Match (§890); DR200/DR400 recipes pool with DR100 preferring DR100 when 20+ exist (§1085); external JPEGs use their own target-side lift. |
| **D-Range Priority** (`Weak`, `Strong`) | Own group + capture lift | Separate group because it forces Highlight/Shadow Tone to `0` and applies its own strong curve (§823). |
| **Color, Color Chrome Effect, Color Chrome FX Blue, Highlight Tone, Shadow Tone** | Recipe group suffix | At 20+ frames, splits into its own named group (§901, §1085); custom names in the menu are preserved across refits. |
| **White Balance Shift** (`0x100a`) | Recipe suffix unless in `FUJI_SHIFT_IN_RAW` | Ignored on `X-H2` and `GFX100RF` (unless an unshifted raw is paired with a shifted external JPEG); included as `WB R+x B-y` on `GFX 50R`, `X-Pro2`, `X-Pro1`, and unmeasured bodies (§1063). |
| **Clarity, Grain, Sharpness, Noise Reduction** | Ignored by Camera Match | Spatial filters are averaged out by the 24×24 flat-block sampler (§879). |
