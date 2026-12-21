# Modular computational RAW burst merging

One five-stage pre-demosaic pipeline takes a burst of camera RAW frames from
one camera body and sensor size and writes a single editable camera-space
linear float DNG (16-bit half-float Deflate DNG 1.4 via
`greycard_core::dng::write_merged_dng`). Rather than adding separate merge
tools for noise reduction, super-resolution, virtual ND, crowd removal, and
light trails, one composable architecture covers all six workflows with
zero changes to the Develop panel or `.gcd` edit schema.

## Architecture and crate layering

The implementation follows Greycard's strict crate boundaries (verified by
`crates/greycard-core/tests/layering.rs`):

- **`greycard-core` (`merge::burst`):** Pure CPU reference implementation
  and deterministic synthetic burst test harness (`merge::burst::synth`),
  with zero dependency on `wgpu`, ONNX Runtime, SQLite, Slint, or
  `greycard-edit`.
- **`greycard-gpu` (`burst_splat`):** Banded `wgpu` compute shader twin
  (`burst_splat.wgsl`) for `FusionMode::KernelSplat` (2×2 Bayer, 6×6
  X-Trans, monochrome, and 3-channel linear RGB), checked against the CPU
  reference to `< 5e-4` and verified FXC-clean (`fxc::shipped`). Allocates
  persistent `<= 64 MiB` horizontal output bands under explicit VRAM
  budgets (3 GiB shared/integrated, 4 GiB discrete), preferring DX12 when
  `WGPU_BACKEND` is unset on Windows so legacy Intel Vulkan ICDs are never
  probed, and falling back silently to CPU when VRAM is tight (verified on
  129.2 MP 2× MFSR needing ~4.5 GiB on a 3 GiB shared budget) or only a
  software adapter is present.
- **`greycard-engine` (`merge::burst`):** Streaming single-frame decode
  with a bounded 2-worker ordered RAW pre-decoder (`<= 2` decoded frames in
  flight, started before reference setup so `decode_wait` drops to `0.00 s`),
  asynchronous CPU + GPU pipelining for `KernelSplat` (`<= 1` in-flight
  prepared frame on a rendezvous channel), bounded strip spilling
  (`BurstSpill`) inside the atomic output's `Reserved` directory for
  reference-free temporal modes, `Tag` recipe serialization
  (`Geometry::Burst(BurstRecipe)`), atomic temp-file writes, and
  bit-identical `greycard merge again` replay.
- **`greycard-cli` (`merge burst` / `merge again`):** CLI-first
  prototyping, preset and composable flag interface (including `--cpu`),
  and benchmarking.
- **`greycard-slint` / `greycard-ui`:** One multi-select **Merge burst...**
  entry on the frame menu (hidden when one frame is selected) opening a
  compact burst sheet with six goal presets, a collapsible **Options**
  fold, and hover tips across every preset and control (with `app.slint`
  clearing stale tips on sheet open/fold/close while rendering tips inside
  open sheets), running through the existing `Worker` job queue and
  auto-stacking the output DNG on top of the burst.

## The five-stage pipeline

1. **Stage 0 — Pre-demosaic signed prepare (`prepare.rs`):** Decodes each
   frame through `RawlerDecoder`, applies fused black/white level
   normalization and active crop (`normalize_cropped_signed`), DNG mosaic
   opcodes, hot-pixel repair, noise modeling (reusing the reference model
   on alternate frames at identical ISO), and optional mosaic-domain
   lateral CA (fitted once on the reference, skipped immediately when
   `CaFit::is_noop()`, and applied in parallel with hoisted Bayer gains).
   Crucially, it stops before demosaicing and never clamps negative
   zero-mean read noise to zero.
2. **Stage 1 — Reference selection and scoring (`prepare.rs`):** Scores
   sharpness directly on raw integer photosites (`score_raw_fast`) across
   up to 3 parallel workers, picks the sharpest frame (or middle EV for
   exposure brackets), computes a fused single-pass anti-aliased binned
   luminance proxy (2×2 `[1, 3, 3, 1]/8` for Bayer, 3×3 for 6×6 X-Trans),
   refines exposure ratios on unclipped midtones, and computes optional
   Lucky Imaging blur-rejection weights (`cutoff * peak`).
3. **Stage 2 — Pluggable alignment (`align.rs`, `tileflow.rs`):**
   - `AlignmentMode::None`: identity transform (tripod locked).
   - `AlignmentMode::Global`: translation-first pyramidal Lucas-Kanade via
     `greycard_core::register::PreparedReference` and
     `fit_pair_with_reference`, precomputing the reference log-pyramid once
     per burst and building each moving frame's pyramid once.
   - `AlignmentMode::TileFlow`: global pre-alignment (stopping at pyramid
     level 1 on sensors `>= 1200 px` binned) followed by a 4-level
     center-preserving 2×2 box pyramid, SIMD-friendly coarse-to-fine
     overlapping tile block matching, parabolic sub-pixel peak refinement,
     and local inverse-compositional Lucas-Kanade per tile. `TileFlowRef`
     caches the reference pyramid, gradients, per-tile 3×3 LK Hessians,
     and aliasing guards once per burst, and `warp_rgb_signed_aligned`
     honors local tile flow across `Mean`, `Max`, and `RemoveMovers` as
     well as `KernelSplat` and `TileWiener`.
4. **Stage 3 — Normalization and confidence (`flicker.rs`, `splat.rs`):**
   Exposure scaling into reference units, clip masking (`>= 0.97`),
   optional row-wise periodic LED rolling-shutter flicker suppression,
   noise-variance weighting, sharpness weighting, and noise-calibrated
   continuous motion robustness $R \in [0, 1]$ via `RobustnessRef`
   (precomputing reference 3×3 means and variances once, warping alternates
   into planar buffers, and running fused 3×3 mean/variance passes with
   zero-allocation 5×5 valid-footprint masking).
5. **Stage 4 — Pluggable fusion (`splat.rs`, `wiener.rs`, `temporal.rs`):**
   - `FusionMode::KernelSplat`: anisotropic 2-D Gaussian kernel regression
     directly from raw CFA photosites into per-channel linear RGB
     accumulators, with 256-row cache-resident banded structure-tensor
     estimation (`estimate_kernels_full`), supporting 1× demosaic-free
     fusion and 1.5× / 2× optical super-resolution on both 2×2 Bayer and
     6×6 X-Trans sensors, accelerated on hardware GPUs via `greycard-gpu`
     or streaming on CPU with row-hoisted `TileFlow`, `k_bin == 1` index
     fast paths, `exp(-0.5·q)` LUTs, and tight per-kernel ellipse radii.
   - `FusionMode::TileWiener`: Hasinoff et al. (2016) frequency-domain
     raised-cosine overlap-add Wiener tile merge via `rustfft` (using
     single-transpose 2-D FFT spectra, hoisted interior bilinear tile
     extraction, Rayon per-thread scratch reuse, and parallel row-gather
     overlap-add synthesis) on 4 Bayer planes (followed by a single
     high-quality demosaic) or 3 signed RGB planes for X-Trans/linear
     inputs.
   - `FusionMode::Mean`, `FusionMode::RemoveMovers(Median | SigmaClip)`,
     and `FusionMode::Max`: linear-space virtual ND, reference-free
     striped crowd/mover removal within `ghost::BUDGET` (512 MiB), and
     hot-pixel-guarded peak light stacking.
6. **Stage 5 — Linear DNG output (`engine/merge/burst.rs`):** Enforces
   Greycard's balanced highlight ceiling (`min(gains) / e_min`), computes
   headroom and merged `NoiseProfile`, records `DNGPrivateData` with
   `kind = "burst"` and `Geometry::Burst`, and writes atomically beside
   the first frame.

### Presets and composable options

`BurstOptions` exposes six presets (`clean-1x`, `super-res-2x`,
`hdr-burst`, `virtual-nd`, `remove-movers`, `light-trails`) plus composable
alignment, fusion, scale (`1.0`, `1.5`, `2.0`), `extend_dr`,
`lucky_imaging`, and `suppress_flicker` controls, validated by
`BurstOptions::validate()`.

## Technical lessons that set the design

1. **Preserve signed zero-mean read noise through fusion.** Clamping
   black-subtracted dark samples to `0.0` before averaging lifts shadow
   means by $+\sigma / \sqrt{2\pi}$, producing severe purple/green shadow
   casts on high-ISO bursts. `prepare_signed` keeps signed `f32` values
   (capping only the upper linear white level at `1.0`), and
   `demosaic_signed` adds a neutral pedestal $+P$ before Greycard's
   demosaics and subtracts it afterwards so shadows remain strictly
   zero-mean.
2. **Never weight temporal averages by the sample's own noisy value.**
   Evaluating shot+read variance at a noisy pixel's measured level gives
   negative noise spikes smaller variance (and higher weight) than
   positive spikes, biasing flat shadows downward. Weighting by frame
   exposure and read noise eliminates that bias.
3. **Anti-aliased proxy and translation-first global fit.** Naive 2×2
   averaging on Bayer mosaics leaves strong aliasing beats on near-Nyquist
   stripes; a `[1, 3, 3, 1]/8` pre-filter stabilizes both alignment and
   robustness. Fitting `Model::Translation` before `Model::Similarity` and
   verifying the standardized log residual stops similarity registration
   from drifting on scale-invariant radial patterns (such as Siemens
   stars) while reliably tracking large handheld shifts (measured up to
   290 px on 32 MP bursts).
4. **ISO-bounded noise ceiling, constant flat-region kernel width, and
   dual-scale structure tensors.** Single-frame MAD noise estimators
   inflate on wall-to-wall textured scenes with no flat 16×16 blocks;
   preferring the DNG `NoiseProfile` when present and capping estimated
   noise to a generous ISO-scaled physical envelope prevents
   texture-induced blur. Conversely, shrinking the flat-region smoothing
   radius `s_flat` by $1/\sqrt{N}$ starved Bayer R/B channels (spaced
   2 px apart) on high-ISO night skies; keeping a constant flat-sky width
   (`k_denoise = 1.20 px`, `k_detail = 0.24 px`, `snr_lo = 1.1`,
   `snr_hi = 3.0`) cut ISO 12,800 flat-sky noise by 8.0× on 21 Canon R7
   frames while keeping crisp edges. Because a 3×3 Sobel gradient
   vanishes identically at Nyquist ($f = 0.50$), `KernelSplat` uses a
   centered 1-px Nyquist structure tensor for flatness and gates Sobel
   orientation/anisotropy by $4\lambda_{1,\text{sobel}} / \lambda_{1,\text{nyq}}$.
5. **Aliasing-guarded `TileFlow` and banded centroid chroma refinement.**
   Pre-warping alternates with `Kernel::Lanczos3`, damping local tile
   shifts where high-frequency beat variance dominates (`hf_var`),
   evaluating robustness on anti-aliased luminance with relaxed tolerance
   on subsampled R/B planes (`hf_mult = 3.0`), and applying a 256-row
   banded 3×3 luminance-guided chroma refinement pass
   (`refine_centroid_chroma`) eliminate sub-pixel Bayer centroid moiré
   without extra full-frame allocations.
6. **Balanced highlight ceiling (`HighlightMode::Clip` parity).** Raw
   saturated light sources (`[1, 1, 1]`) and their 1-px splatted halos
   turn magenta under white balance (`[g_R, 1, g_B]`) and trick
   `merge::headroom` into writing fake `BaselineExposure` stops on uniform
   bursts. Applying Greycard's balanced highlight ceiling
   `min(gains) / e_min` (with `e_min = 1.0` on uniform bursts and true
   `e_min < 0.98` preserved on HDR brackets) keeps clipped lamps and their
   edges crisp neutral white, guarantees `0.00 stops` headroom on uniform
   bursts, and preserves full multi-stop HDR recovery on real brackets
   (measured up to `+2.50 stops` on 5-frame night brackets).
7. **Banded streaming for high-megapixel MFSR and GPU stability.**
   Computing `estimate_kernels_full` in 256-row bands (~30 MB working set
   instead of ~2 GB on 32 MP), finalizing `SplatAccumulator` in-place, and
   partitioning GPU accumulators into `<= 64 MiB` bands with at most two
   submissions in flight keep both RAM (5.97 GB peak RSS on 129.2 MP 2×
   MFSR, down from 8.12 GB) and Windows' 2 s GPU TDR comfortably bounded.

## Verification suite (Gates 1–3, GPU parity, and UI)

All burst unit, parity, and UI tests pass with zero clippy warnings in
modified files:

- `greycard-core`: **29/29** `merge::burst` tests (18 core quality/mode
  gates + 11 optimization parity tests verifying `< 1e-5`/`< 1e-6`
  equivalence across banded kernels, `RobustnessRef`, `TileFlowRef`,
  `AlignmentRef`, `warp_rgb_signed_aligned`, `TileWiener` fast paths, and
  CPU `KernelSplat` fast paths), **33/33** `register::tests`, **10/10**
  `develop::ca::tests`, **5/5** `layering`, and **6/6** `scratch_removal`.
- `greycard-gpu`: **8/8** `burst_splat` tests (Bayer 1×, 2× MFSR +
  `extend_dr`, 6×6 X-Trans across non-multiple-of-6 band cuts, monochrome/
  linear RGB, standalone `for_export`, layout `offset_of!`, naga
  validation, and VRAM budget) and **4/4** `fxc` checks.
- `greycard-engine`: **3/3** `merge::burst` streaming/strip/replay tests.
- `greycard-cli`: **44/44** tests.
- `greycard-ui` / `greycard-slint`: `panel::merge` (**21/21**, including
  pointer-hover tooltip verification on open, Options fold toggle, and
  close), `spoken_names` (**5/5**), `every_sheet_holds_the_focus`
  (**1/1**), existing `lightbox::bar` and `tree::tests` tooltip checks, and
  `scripts/ui-words-check.py --base upstream/master` (58 strings: 0 errors,
  0 warnings).

| Verification gate | Metric | Result |
| --- | --- | --- |
| Noise scaling & zero shadow bias | Dark patch mean & $\sigma$ over 4 / 9 / 16 frames | $\sigma \propto 1/\sqrt{N}$; dark mean $0.000 \pm 10^{-3}$ |
| `RemoveMovers` (median & Winsorized $\sigma$-clip) | Moving object in frame 0 & alt frames | Erased cleanly without locking to reference |
| `Lucky Imaging` | Burst with blurred frames | Blurred frames rejected; beats equal-weight PSNR |
| `TileFlow` accuracy | Sub-pixel shifts & rotations | $< 0.05$ px RMSE |
| 1× `KernelSplat` moiré suppression | High-frequency diagonal stripes / zone plate | 50.3% lower false chroma than AMaZE, 77.6% lower than RCD, lower MSE than both |
| 2× MFSR (`KernelSplat` 2.0×) | Above-Nyquist scene vs. AMaZE + Lanczos 2× | **2.43× lower MSE** (`0.001698` vs. `0.004117`) |
| Motion robustness | Moving blob in 3 of 10 frames | Zero ghosting/doubling and no hard seam |
| `TileWiener` extreme low light | SNR $< 1$ per pixel (Bayer & X-Trans) | Clean recovery, zero block seams or shadow bias |
| LED flicker suppression | Sinusoidal rolling-shutter banding | $> 90\%$ periodic banding reduction |
| GPU vs. CPU parity (`burst_splat.wgsl`) | Synthetic + real 12.3 MP & 49.2 MP bursts | Synthetic $< 5\times 10^{-4}$; real 8-bit `p99.9 = 0.00`, `RMSE = 0.004–0.007` (> 91 dB PSNR) |
| `greycard merge again` | DNG round-trip & recipe replay | Exact `AsShotNeutral`, `BaselineExposure`, `NoiseProfile`, and bit-identical output |

## Real-world validation and performance benchmarks

Tested with `target/release/greycard.exe` on Windows (x86-64 laptop with
Intel UHD integrated graphics) across diverse public and personal RAW
bursts:

- **Google HDR+ bursts (`0006` Daylight, `0006` Low-Light, `0039` missing
  EXIF):** 7 × 12.3–13.1 MP Pixel/Nexus `.dng` bursts.
- **Jamy-L Handheld MFSR (MIT release 1.4):** 14 × 12 MP Samsung S8
  (`SM-G950F`, `(8, 8)` crop + 4× DNG `GainMap`) and 20 × 12 MP SIGGRAPH
  2022 (`GainMap` + `WarpRectilinear`).
- **Canon EOS 200D Night Cityscape:** 8 × 24.0 MP `.CR2` (ISO 800).
- **Canon EOS R7 High-ISO & Night-Walk Bursts:** 8- and 21-frame 32.3 MP
  `.CR3` bursts (ISO 3200–12,800, up to 289.6 px handheld drift), 5.2-stop
  handheld HDR brackets (`+2.50 stops` recovery via `KernelSplat --hdr`),
  LED rolling-shutter flicker bursts (`1.9–4.7%` periodic banding removed
  across 118.6 px drift), and 12-frame mover-removal and light-trail sets.

### Speedup progression (Baseline → Round 4, zero quality regression)

| Dataset & preset | Output | Baseline (CPU) | Round 1 (iGPU) | Round 2 (iGPU) | Round 3 (iGPU) | Round 4 (CPU) | **Round 4 (Intel UHD GPU)** | Speedup vs. baseline |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| HDR+ Low-Light (7 × 12.3 MP) — `clean-1x` | 12.3 MP | 37.4 s | 18.8 s | 14.7 s | 11.1 s | 15.9 s | **11.1–12.2 s** (`frames: 4.8 s`) | **3.4×** |
| HDR+ Low-Light (7 × 12.3 MP) — `super-res-2x` | 49.2 MP | ~95 s | 28.9 s | 24.1 s | 18.9 s | 37.9 s | **18.9–19.5 s** (`frames: 8.1 s`) | **~5.0×** |
| HDR+ Low-Light (7 × 12.3 MP) — `hdr-burst` | 12.3 MP | ~25 s | 14.6 s | 11.1 s | 10.1 s | **9.4 s** | — | **~2.7×** |
| Canon R7 (8 × 32.3 MP, ISO 12800) — `clean-1x` | 32.3 MP | 219 s | 110.6 s | 51.3 s | 44.6 s | 48.8 s | **42.5 s** (`frames: 22.1 s`) | **5.2×** (**4.5×** CPU) |
| Canon R7 (8 × 32.3 MP, ISO 12800) — `hdr-burst` | 32.3 MP | 85.4 s | — | — | 31.4 s | **28.9 s** | — | **3.0×** |
| Canon R7 (8 × 32.3 MP, ISO 12800) — `super-res-2x` | 129.2 MP | 150.6 s | — | — | — | **123.3 s** | *(auto CPU fallback > 3 GiB VRAM)* | **1.2×** + 2.15 GB lower RSS |

Round 3 vs. Round 4 outputs on real 12.3 MP HDR+ bursts matched bit-for-bit
on GPU (`max = 0.0`, `RMSE = 0.000000`) and within `p99.9 = 0.00`,
`RMSE = 0.0053` on `TileWiener`. Starting the 2-worker pre-decoder before
reference setup drove `decode_wait` to `0.00 s` across every tested burst.
Peak RSS on 129.2 MP 2× MFSR (`Canon R7 8f`) dropped from 8.12 GB to
5.97 GB via in-place finalization and banded chroma refinement.

### High-ISO flat-sky noise reduction (Canon R7 ISO 12,800)

Measured as 1-pixel and 15-pixel patch standard deviation ($\times 10^{-4}$
in linear RGB) on uniform night sky:

| Output | Frames | 1-px std [R, G, B] | 15-px std [R, G, B] | Notes |
| --- | ---: | --- | --- | --- |
| Single frame (`6F2A2664.CR3`) | 1 | `[121.3, 107.1, 140.4]` | `[173.5, 146.4, 208.1]` | Baseline single raw |
| `clean-1x` (`KernelSplat`) | 8 | `[17.3, 12.2, 18.8]` | `[42.2, 29.7, 46.6]` | 5–7× lower noise |
| `hdr-burst` (`TileWiener`) | 8 | `[25.2, 19.3, 27.2]` | `[43.0, 32.0, 49.0]` | 4.5–5.5× lower noise |
| `clean-1x` (`KernelSplat`) | 21 | `[10.4, 7.5, 11.5]` | `[25.4, 18.2, 28.4]` | **8.0× cleaner** than single frame |

## License and origin

All burst merging code in `greycard-core`, `greycard-gpu`,
`greycard-engine`, `greycard-cli`, `greycard-slint`, and `greycard-ui` is
original clean-room Rust/WGSL/Slint under `GPL-3.0-or-later`. The
anisotropic kernel regression follows Wronski et al. (*Handheld
Multi-Frame Super-Resolution*, SIGGRAPH 2019), and the frequency-domain
mosaic merge follows Hasinoff et al. (*Burst Photography for High Dynamic
Range and Low-Light Imaging on Mobile Cameras*, SIGGRAPH Asia 2016). No
code was copied from `Siril` or non-compatible repositories.

## Future seams

Kept out of scope here, with clean extension points preserved:

- **Additional `greycard-gpu` stages:** Porting `TileFlow` and
  `TileWiener` hot loops to `wgpu` compute shaders, checked against
  `greycard-core`'s CPU reference.
- **Dual-registration night-sky stacking:** Separating tracked sky alignment
  from static foreground alignment using `greycard-ai`'s local Sky mask.
- **Optical depth maps from focus stacks:** Extracting relative disparity
  from `greycard-core::stack` sharpness peaks for `LensBlurStage`.
