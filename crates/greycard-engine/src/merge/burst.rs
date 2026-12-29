//! Streaming 1x computational RAW burst denoise (`Merge to denoise`) in
//! `greycard-engine`.
//!
//! Orchestrates the demosaic-free `KernelSplat` burst pipeline from
//! `greycard-core` one frame at a time with bounded memory:
//! - Stage 1 sharpness scoring runs in parallel and caches raw buffers up to
//!   [`SCORE_CACHE_BUDGET`] (1 GiB) to avoid double-decoding.
//! - Stage 2-4 streams alternate frames through a 2-worker pre-decoder,
//!   aligns with 3-tier global alignment (IC-LK -> RANSAC -> 8-DOF Homography)
//!   plus GPU/CPU `TileFlow`, computes Q25 chi-square robustness, and splats
//!   onto the RGB canvas (GPU worker thread overlapped with CPU prep/align, or
//!   CPU fallback).
//! - Output is written atomically via `write_merged_dng` (16-bit half-float
//!   Deflate DNG 1.4) with accurate `BaselineExposure`, `NoiseProfile`, and a
//!   forward-compatible `DNGPrivateData` tag (`kind = "denoise"`, carrying a
//!   `BurstRecipe` so `greycard merge again` replays bit-identically).

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use greycard_core::decode::{RawMetadata, decode_path, decode_path_with_metadata};
use greycard_core::develop::DemosaicMethod;
use greycard_core::develop::noise::NoiseModel;
use greycard_core::dng::{LinearDngOptions, Merged, write_merged_dng};
use greycard_core::merge::burst::align::{self, AlignmentRef, FrameAlignment};
use greycard_core::merge::burst::pipeline::scale_noise_model;
use greycard_core::merge::burst::prepare::{
    SignedPrepared, bin_prepared, brightest_sample, demosaic_signed, frame_sharpness,
    prepare_signed, prepare_signed_with_noise, reconstruct_highlights_signed, score_raw_fast,
    select_reference,
};
use greycard_core::merge::burst::splat::{
    RobustnessParams, RobustnessRef, SplatAccumulator, compute_robustness_with_ref_and_dark_anchor,
    estimate_kernels_full, kernel_params_for_burst,
};
use greycard_core::merge::burst::tileflow::{
    TileFlowField, TileFlowParams, estimate_tile_flow_optional_homography,
    estimate_tile_flow_with_ref_optional_homography,
};
use greycard_core::merge::burst::{AlignmentMode, BurstOptions, FusionMode};
use greycard_core::merge::{self, BurstPlaced, BurstRecipe, Geometry, Noise, Recipe};
use greycard_core::output::OnExists;
use greycard_core::raw::{RawFrame, Samples};
use greycard_core::register::Transform;
use greycard_edit::Edit;

use super::{CaFits, Files, Head, Progress, Sources, Step, hashes, hold};

/// Maximum decoded RAW sample bytes cached between Stage 1 sharpness scoring
/// and the Stage 2-4 streaming loop so bursts up to ~1 GiB of raw integer
/// samples never decode any RAW file twice.
const SCORE_CACHE_BUDGET: usize = 1024 << 20;

/// Options for [`burst`] and [`burst_of`].
#[derive(Debug, Clone)]
pub struct Options {
    pub burst: BurstOptions,
    /// Explicit output path; `None` writes beside the first frame with the
    /// default suffix (`<first>-denoise.dng`).
    pub out: Option<PathBuf>,
    pub on_exists: OnExists,
    /// How mosaic-domain lateral CA is fitted across the burst.
    pub ca: CaFits,
    /// Optional explicit demosaic method override for reference kernel
    /// estimation and motion-region fallback.
    pub demosaic: Option<DemosaicMethod>,
    /// Optional custom filename suffix (overrides `burst.default_suffix()`).
    pub suffix: Option<&'static str>,
    /// Saved per-frame placements from a `BurstRecipe` (`greycard merge again`),
    /// skipping sharpness scoring and global alignment.
    pub placed: Option<Vec<BurstPlaced>>,
    /// Use a hardware GPU (`greycard-gpu`) for `TileFlow` and `KernelSplat`
    /// when available and within VRAM budget, falling back silently to CPU.
    pub use_gpu: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            burst: BurstOptions::clean_1x(),
            out: None,
            on_exists: OnExists::default(),
            ca: CaFits::Once,
            demosaic: None,
            suffix: None,
            placed: None,
            use_gpu: true,
        }
    }
}

/// Per-frame diagnostics reported after a burst denoise merge.
#[derive(Debug, Clone)]
pub struct FrameReport {
    pub name: String,
    pub sharpness: f32,
    pub weight: f32,
    pub exposure: f64,
    pub moved: f64,
    pub aligned: bool,
    pub noise: Noise,
    pub mean_robustness: Option<f32>,
}

/// Result of a completed burst denoise merge written to disk.
#[derive(Debug, Clone)]
pub struct Report {
    pub out: PathBuf,
    pub reference: usize,
    pub width: usize,
    pub height: usize,
    pub output_width: usize,
    pub output_height: usize,
    pub scale: f32,
    pub alignment: AlignmentMode,
    pub fusion: FusionMode,
    /// Whether `TileFlow` or `KernelSplat` ran on a hardware GPU.
    pub gpu: bool,
    pub frames: Vec<FrameReport>,
    pub effective_frames: f32,
    pub headroom_stops: f32,
    pub noise_profile: [f64; 2],
    pub seconds: Vec<(&'static str, f64)>,
    pub warnings: Vec<String>,
}

/// Default output path `<first-stem><suffix>.dng` beside `first`.
pub fn default_output(first: &Path, suffix: &str) -> PathBuf {
    let stem = first
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "burst".into());
    let name = format!("{stem}{suffix}.dng");
    match first.parent() {
        Some(dir) => dir.join(name),
        None => PathBuf::from(name),
    }
}

/// Starting edit for a `Merge to denoise` linear DNG: keeps the reference
/// frame's exposure and look while clearing learned denoising and highlight
/// fill (since the merged file already denoised and reconstructed highlights).
pub fn edit_for_denoise(reference: &Edit) -> Edit {
    let mut edit = reference.clone();
    edit.noise.learned = greycard_edit::Learned::Off;
    edit.highlight_fill = None;
    edit
}

/// Merge a burst of RAW files on disk into one denoised linear DNG beside the
/// first frame (or at `options.out`).
pub fn burst(
    files: &[PathBuf],
    edit: &Edit,
    options: &Options,
    progress: &dyn Progress,
) -> Result<Report> {
    let suffix = options
        .suffix
        .unwrap_or_else(|| options.burst.default_suffix());
    let first = files
        .first()
        .map(|f| default_output(f, suffix))
        .unwrap_or_else(|| PathBuf::from(format!("burst{suffix}.dng")));
    burst_of(&Files(files), &first, edit, options, progress)
}

/// Streaming burst denoise over any [`Sources`] implementation.
pub fn burst_of(
    sources: &dyn Sources,
    default_out: &Path,
    edit: &Edit,
    options: &Options,
    progress: &dyn Progress,
) -> Result<Report> {
    let started = Instant::now();
    let mut seconds = Vec::new();
    options.burst.validate()?;
    let FusionMode::KernelSplat = options.burst.fusion;
    let of = sources.len();
    if of < 2 {
        bail!("a burst merge wants two frames or more; got {of}");
    }
    if let Some(given) = &options.placed
        && given.len() != of
    {
        bail!(
            "the burst recipe places {} frames and the merge has {of}",
            given.len()
        );
    }

    // Validate heads (same camera body) without decoding samples.
    let heads: Vec<Head> = (0..of)
        .map(|i| sources.head(i))
        .collect::<Result<Vec<_>>>()?;
    fn body(h: &Head) -> (&str, &str) {
        (h.make.as_str(), h.model.as_str())
    }
    if heads.iter().any(|h| body(h) != body(&heads[0])) {
        bail!("a burst merge wants frames of one body");
    }
    let exif_abs: Vec<Option<f64>> = heads
        .iter()
        .map(|h| merge::exif_exposure(&h.shot))
        .collect();

    let out = match &options.out {
        Some(p) => p.clone(),
        None => default_out.to_path_buf(),
    };
    let reserved = hold(sources, &out, options.on_exists)?;
    let out = reserved.out().to_path_buf();

    let file_paths: Option<Vec<PathBuf>> = (0..of).map(|k| sources.path(k)).collect();

    // Stage 1 sharpness scoring pass (skipped on recipe replay or explicit reference).
    let needs_score_pass = options.placed.is_none() && options.burst.reference.is_none();
    let t_score = Instant::now();
    let mut cached_frames: Vec<Option<(RawFrame, RawMetadata)>> = (0..of).map(|_| None).collect();
    let mut scores: Vec<f32> = if needs_score_pass {
        if let Some(paths) = &file_paths
            && of >= 2
        {
            let (s, cached) = score_files_parallel(paths, progress)?;
            cached_frames = cached;
            s
        } else {
            let mut s = Vec::with_capacity(of);
            let mut cached_bytes = 0usize;
            for (k, slot) in cached_frames.iter_mut().enumerate().take(of) {
                progress.step(Step::Frame { index: k + 1, of });
                let (raw, meta) = sources.load(k)?;
                s.push(score_raw_fast(&raw)?);
                let bytes = raw_sample_bytes(&raw);
                if cached_bytes.saturating_add(bytes) <= SCORE_CACHE_BUDGET {
                    cached_bytes += bytes;
                    *slot = Some((raw, meta));
                }
            }
            s
        }
    } else {
        vec![1.0; of]
    };
    if needs_score_pass {
        seconds.push(("score", t_score.elapsed().as_secs_f64()));
    }

    let reference = select_reference(&scores, &exif_abs, &options.burst)?;
    let frame_weights: Vec<f32> = if let Some(given) = &options.placed {
        given.iter().map(|p| p.weight).collect()
    } else {
        vec![1.0; of]
    };

    let ref_iso = heads[reference].shot.iso;
    let iso_rel: Vec<f64> = heads
        .iter()
        .map(|h| match (h.shot.iso, ref_iso) {
            (Some(a), Some(b)) if a > 0 && b > 0 => f64::from(a) / f64::from(b),
            _ => 1.0,
        })
        .collect();
    let demosaic = options.demosaic.unwrap_or_else(|| edit.demosaic.method());

    // Load and prepare reference frame first (fits CA once if requested).
    let t_ref = Instant::now();
    if !needs_score_pass {
        progress.step(Step::Frame { index: 1, of });
    }
    let (mut ref_raw, ref_meta) = if let Some(pair) = cached_frames[reference].take() {
        pair
    } else {
        sources.load(reference)?
    };
    let raw_size = (ref_raw.width, ref_raw.height);
    let fit_ca = options.ca == CaFits::Once;
    let (mut ref_prep, ca_fit) = prepare_signed(
        &ref_raw,
        None,
        fit_ca || options.ca == CaFits::PerFrame,
        true,
        true,
    )?;
    ref_raw.samples = Samples::U16(Vec::new());

    let (w, h) = (ref_prep.width, ref_prep.height);
    let ref_gains = ref_prep.gains;
    let ref_wb = ref_prep.white_balance;
    let ref_model = ref_prep.noise;
    let ref_noise = ref_prep.scalar_noise();
    let ref_bin = bin_prepared(&ref_prep);
    reconstruct_highlights_signed(&mut ref_prep)?;
    let mut max_top = brightest_sample(&ref_prep).max(1.0);
    let ref_score = if needs_score_pass {
        scores[reference]
    } else {
        frame_sharpness(&ref_bin)
    };
    scores[reference] = ref_score;
    seconds.push(("reference", t_ref.elapsed().as_secs_f64()));

    let frame_models: Vec<NoiseModel> = (0..of)
        .map(|k| scale_noise_model(&ref_model, iso_rel[k] as f32))
        .collect();
    let frame_noises: Vec<Noise> = (0..of)
        .map(|k| ref_noise.at_iso(iso_rel[k] as f32))
        .collect();

    let mut warnings = Vec::new();
    let mut reports: Vec<Option<FrameReport>> = vec![None; of];
    let mut placed_out: Vec<BurstPlaced> = (0..of)
        .map(|k| BurstPlaced {
            exposure: 1.0,
            weight: frame_weights[k],
            shift: None,
            homography: None,
        })
        .collect();

    enum SplatBackend {
        Cpu(SplatAccumulator),
        Gpu(greycard_gpu::GpuSplatAccumulator),
    }
    let mut splat_state: Option<(SplatBackend, Vec<f32>)> = None;
    let mut gpu_used = false;

    let uncached_active_ks: Vec<usize> = (0..of)
        .filter(|&k| k != reference && frame_weights[k] > 0.0 && cached_frames[k].is_none())
        .collect();
    let (permits_tx_init, permits_rx) = mpsc::sync_channel::<()>(2);
    let work_queue: Mutex<VecDeque<(usize, mpsc::SyncSender<Result<RawFrame>>)>> =
        Mutex::new(VecDeque::new());
    let permits_rx = Mutex::new(permits_rx);

    struct GpuSplatJob {
        name: String,
        prep: SignedPrepared,
        alignment: FrameAlignment,
        r_map: Vec<f32>,
        rw: usize,
        rh: usize,
        rbin: usize,
        weight: f32,
        model: NoiseModel,
    }

    std::thread::scope(|scope| -> Result<()> {
        let permits_tx = permits_tx_init;
        let predecode_rxs = if let Some(paths) = &file_paths
            && !uncached_active_ks.is_empty()
        {
            let mut rxs: Vec<Option<mpsc::Receiver<Result<RawFrame>>>> =
                (0..of).map(|_| None).collect();
            {
                let mut q = work_queue.lock().unwrap();
                for &k in &uncached_active_ks {
                    let (tx, rx) = mpsc::sync_channel(1);
                    q.push_back((k, tx));
                    rxs[k] = Some(rx);
                }
            }
            let inflight = uncached_active_ks.len().min(2);
            for _ in 0..inflight {
                let _ = permits_tx.send(());
            }
            for _ in 0..inflight {
                let work_q = &work_queue;
                let perm_rx = &permits_rx;
                scope.spawn(move || {
                    loop {
                        let got_permit = perm_rx.lock().unwrap().recv().is_ok();
                        if !got_permit {
                            break;
                        }
                        let next_item = work_q.lock().unwrap().pop_front();
                        let Some((k, tx)) = next_item else {
                            break;
                        };
                        let res = decode_path(&paths[k])
                            .map_err(anyhow::Error::from)
                            .with_context(|| format!("reading {}", paths[k].display()));
                        if tx.send(res).is_err() {
                            break;
                        }
                    }
                });
            }
            Some(rxs)
        } else {
            None
        };

        let t_setup = Instant::now();
        let ref_rgb = demosaic_signed(&ref_prep, demosaic)?;
        let kernel_exps = vec![1.0f64; of];
        let (k_params, k_frames) =
            kernel_params_for_burst(&kernel_exps, &frame_weights, false, options.burst.scale);
        let kernels = estimate_kernels_full(
            &ref_rgb,
            w,
            h,
            &ref_model,
            ref_gains,
            k_frames,
            options.burst.scale,
            k_params,
        );
        let (align_ref, rob_ref, gpu_backend) = std::thread::scope(|setup_scope| {
            let ref_handle = setup_scope.spawn(|| {
                let a = AlignmentRef::new(
                    options.burst.alignment,
                    &ref_bin,
                    w,
                    h,
                    &ref_model,
                    ref_gains,
                    options.burst.tile_size,
                )
                .with_homography(options.burst.allow_homography);
                let r = RobustnessRef::new(&ref_bin);
                (a, r)
            });
            let mut backend = None;
            if options.use_gpu {
                match greycard_gpu::GpuSplatAccumulator::for_export(
                    w,
                    h,
                    options.burst.scale,
                    &kernels,
                    &ref_model,
                    ref_gains,
                    false,
                ) {
                    Ok(mut gpu_acc) => {
                        match gpu_acc.add_frame(
                            &ref_prep,
                            &FrameAlignment::identity(),
                            None,
                            1.0,
                            frame_weights[reference],
                            &frame_models[reference],
                            false,
                            false,
                        ) {
                            Ok(()) => {
                                log::info!(
                                    "burst: GPU KernelSplat active on {} ({} bands, {:.0} MB VRAM)",
                                    gpu_acc.adapter_name(),
                                    gpu_acc.band_count(),
                                    gpu_acc.vram_bytes() as f64 / (1024.0 * 1024.0)
                                );
                                backend = Some(SplatBackend::Gpu(gpu_acc));
                            }
                            Err(e) => {
                                log::info!(
                                    "burst: GPU KernelSplat failed on reference ({e}); using CPU"
                                );
                            }
                        }
                    }
                    Err(e) => {
                        log::info!("burst: GPU KernelSplat unavailable ({e}); using CPU");
                    }
                }
            }
            let (a, r) = ref_handle.join().expect("reference setup thread");
            (a, r, backend)
        });
        let backend = match gpu_backend {
            Some(b) => {
                gpu_used = true;
                b
            }
            None => {
                let mut acc = SplatAccumulator::new(
                    w,
                    h,
                    options.burst.scale,
                    kernels,
                    &ref_model,
                    ref_gains,
                );
                acc.add_frame(
                    &ref_prep,
                    &FrameAlignment::identity(),
                    None,
                    1.0,
                    frame_weights[reference],
                    &frame_models[reference],
                    false,
                    false,
                );
                SplatBackend::Cpu(acc)
            }
        };
        drop(ref_prep);
        splat_state = Some((backend, ref_rgb));

        reports[reference] = Some(FrameReport {
            name: sources.name(reference),
            sharpness: ref_score,
            weight: frame_weights[reference],
            exposure: 1.0,
            moved: 0.0,
            aligned: true,
            noise: frame_noises[reference],
            mean_robustness: Some(1.0),
        });
        seconds.push(("setup", t_setup.elapsed().as_secs_f64()));

        let t_frames = Instant::now();
        let mut sub_decode_s = 0.0f64;
        let mut sub_prepare_s = 0.0f64;
        let mut sub_bin_s = 0.0f64;
        let mut sub_align_s = 0.0f64;
        let mut sub_rob_s = 0.0f64;
        let mut sub_splat_s = 0.0f64;

        let mut gpu_tileflow = if options.use_gpu
            && options.burst.alignment == AlignmentMode::TileFlow
            && let Some(tf_ref) = align_ref.tile_flow_ref()
        {
            let tf_params = TileFlowParams {
                tile_size: options.burst.tile_size,
                ..Default::default()
            };
            match greycard_gpu::GpuTileFlow::for_export(tf_ref, tf_params, false) {
                Ok(tf) => {
                    log::info!(
                        "burst: GPU TileFlow active on {} ({:.0} MB VRAM)",
                        tf.adapter_name(),
                        tf.vram_bytes() as f64 / (1024.0 * 1024.0)
                    );
                    gpu_used = true;
                    Some(tf)
                }
                Err(e) => {
                    log::info!("burst: GPU TileFlow unavailable ({e}); using CPU");
                    None
                }
            }
        } else {
            None
        };

        let mut gpu_ref_rgb: Option<Vec<f32>> = None;
        let gpu_acc_for_worker = match splat_state.take() {
            Some((SplatBackend::Gpu(acc), ref_rgb)) => {
                gpu_ref_rgb = Some(ref_rgb);
                Some(acc)
            }
            other => {
                splat_state = other;
                None
            }
        };

        let (mut gpu_tx, gpu_handle) = if let Some(mut gpu_acc) = gpu_acc_for_worker {
            let (tx, rx) = mpsc::sync_channel::<GpuSplatJob>(0);
            let handle = scope.spawn(move || -> Result<greycard_gpu::GpuSplatAccumulator> {
                while let Ok(job) = rx.recv() {
                    let rob = Some((job.r_map.as_slice(), job.rw, job.rh, job.rbin));
                    gpu_acc
                        .add_frame(
                            &job.prep,
                            &job.alignment,
                            rob,
                            1.0,
                            job.weight,
                            &job.model,
                            false,
                            false,
                        )
                        .with_context(|| format!("GPU burst splat on {}", job.name))?;
                }
                Ok(gpu_acc)
            });
            (Some(tx), Some(handle))
        } else {
            (None, None)
        };

        let rob_params = RobustnessParams {
            sharp_motion_guard: options.burst.sharp_motion_guard,
            ..RobustnessParams::default()
        };

        let mut step_counter = 1usize;
        for k in 0..of {
            if k == reference {
                continue;
            }
            step_counter += 1;
            if !needs_score_pass {
                progress.step(Step::Frame {
                    index: step_counter,
                    of,
                });
            } else {
                progress.step(Step::Blending {
                    index: step_counter,
                    of,
                });
            }

            if frame_weights[k] <= 0.0 {
                reports[k] = Some(FrameReport {
                    name: sources.name(k),
                    sharpness: scores[k],
                    weight: 0.0,
                    exposure: 1.0,
                    moved: 0.0,
                    aligned: false,
                    noise: frame_noises[k],
                    mean_robustness: None,
                });
                continue;
            }

            let t0 = Instant::now();
            let mut from_predecoder = false;
            let raw = if let Some((cached_raw, _)) = cached_frames[k].take() {
                cached_raw
            } else if let Some(rx) = predecode_rxs.as_ref().and_then(|rxs| rxs[k].as_ref()) {
                from_predecoder = true;
                rx.recv()
                    .map_err(|_| anyhow::anyhow!("pre-decoder channel closed early"))??
            } else {
                sources.load(k)?.0
            };
            sub_decode_s += t0.elapsed().as_secs_f64();
            if (raw.width, raw.height) != raw_size {
                bail!(
                    "{} is {}x{} and the reference is {}x{}: a burst merge wants frames of one size",
                    sources.name(k),
                    raw.width,
                    raw.height,
                    raw_size.0,
                    raw_size.1
                );
            }

            let t0 = Instant::now();
            let known_noise =
                (heads[k].shot.iso.is_some() && heads[k].shot.iso == ref_iso).then_some(ref_model);
            let (mut prep, _) = match options.ca {
                CaFits::Once => prepare_signed_with_noise(
                    &raw,
                    ca_fit.as_ref(),
                    false,
                    true,
                    true,
                    known_noise,
                )?,
                CaFits::PerFrame => {
                    prepare_signed_with_noise(&raw, None, true, true, true, known_noise)?
                }
                CaFits::Off => {
                    prepare_signed_with_noise(&raw, None, false, true, true, known_noise)?
                }
            };
            drop(raw);
            if from_predecoder {
                let _ = permits_tx.send(());
            }
            sub_prepare_s += t0.elapsed().as_secs_f64();
            if (prep.width, prep.height) != (w, h) {
                bail!(
                    "{} prepares to {}x{} and the reference to {w}x{h}",
                    sources.name(k),
                    prep.width,
                    prep.height
                );
            }

            let t0 = Instant::now();
            let bin = bin_prepared(&prep);
            if !needs_score_pass {
                scores[k] = frame_sharpness(&bin);
            }
            sub_bin_s += t0.elapsed().as_secs_f64();

            let t0 = Instant::now();
            let mut alignment = match options.placed.as_ref().map(|g| g[k]) {
                Some(g) => {
                    let global = g.shift.unwrap_or(Transform::IDENTITY);
                    let homography = g.homography;
                    let corner_motion = if let Some(h_raw) = homography {
                        [
                            (0.0, 0.0),
                            (w.saturating_sub(1) as f64, 0.0),
                            (0.0, h.saturating_sub(1) as f64),
                            (w.saturating_sub(1) as f64, h.saturating_sub(1) as f64),
                        ]
                        .iter()
                        .map(|&(cx, cy)| {
                            let (hx, hy) = h_raw.apply(cx, cy);
                            (hx - cx).hypot(hy - cy)
                        })
                        .fold(0.0f64, f64::max)
                    } else {
                        global.corner_distance(&Transform::IDENTITY, w, h)
                    };
                    FrameAlignment {
                        global,
                        homography,
                        tile_flow: None,
                        corner_motion,
                        residual: 0.0,
                        accepted: true,
                    }
                }
                None => {
                    let al = if options.burst.alignment == AlignmentMode::None {
                        FrameAlignment::identity()
                    } else {
                        align::fit_global_with_ref(&align_ref, &ref_bin, &bin, 1.0)
                    };
                    if !al.accepted && options.burst.alignment != AlignmentMode::None {
                        warnings.push(format!(
                            "{}: global alignment did not hold; frame kept unshifted",
                            sources.name(k)
                        ));
                    }
                    al
                }
            };
            if options.burst.alignment == AlignmentMode::TileFlow {
                let tf_params = TileFlowParams {
                    tile_size: options.burst.tile_size,
                    ..Default::default()
                };
                alignment.tile_flow = estimate_tile_flow_maybe_gpu(
                    &mut gpu_tileflow,
                    &align_ref,
                    &ref_bin,
                    &bin,
                    &alignment.global,
                    alignment.homography.as_ref(),
                    1.0,
                    &ref_model,
                    ref_gains,
                    tf_params,
                );
            }
            sub_align_s += t0.elapsed().as_secs_f64();

            reconstruct_highlights_signed(&mut prep)?;
            max_top = max_top.max(brightest_sample(&prep));

            let corner_motion = alignment.corner_motion;
            let aligned_ok = alignment.accepted;
            placed_out[k] = BurstPlaced {
                exposure: 1.0,
                weight: frame_weights[k],
                shift: (corner_motion > 1e-6).then_some(alignment.global),
                homography: alignment.homography,
            };

            let t_r = Instant::now();
            let (r_map, mean_r) = compute_robustness_with_ref_and_dark_anchor(
                &rob_ref,
                &ref_bin,
                &bin,
                &alignment,
                1.0,
                &ref_model,
                &frame_models[k],
                options.burst.robustness,
                false,
                rob_params,
                None,
            );
            sub_rob_s += t_r.elapsed().as_secs_f64();

            let t_s = Instant::now();
            if let Some(tx) = &gpu_tx {
                let job = GpuSplatJob {
                    name: sources.name(k),
                    prep,
                    alignment,
                    r_map,
                    rw: ref_bin.width,
                    rh: ref_bin.height,
                    rbin: ref_bin.bin,
                    weight: frame_weights[k],
                    model: frame_models[k],
                };
                if tx.send(job).is_err() {
                    break;
                }
            } else if let Some((SplatBackend::Cpu(acc), _)) = splat_state.as_mut() {
                let rob = Some((r_map.as_slice(), ref_bin.width, ref_bin.height, ref_bin.bin));
                acc.add_frame(
                    &prep,
                    &alignment,
                    rob,
                    1.0,
                    frame_weights[k],
                    &frame_models[k],
                    false,
                    false,
                );
            }
            sub_splat_s += t_s.elapsed().as_secs_f64();

            reports[k] = Some(FrameReport {
                name: sources.name(k),
                sharpness: scores[k],
                weight: frame_weights[k],
                exposure: 1.0,
                moved: corner_motion,
                aligned: aligned_ok,
                noise: frame_noises[k],
                mean_robustness: Some(mean_r),
            });
        }
        drop(gpu_tileflow);
        drop(gpu_tx.take());
        if let Some(handle) = gpu_handle {
            let t_drain = Instant::now();
            let gpu_acc = handle
                .join()
                .map_err(|_| anyhow::anyhow!("GPU burst splat worker panicked"))??;
            sub_splat_s += t_drain.elapsed().as_secs_f64();
            splat_state = Some((
                SplatBackend::Gpu(gpu_acc),
                gpu_ref_rgb.take().expect("gpu ref rgb"),
            ));
        }
        log::info!(
            "burst frames breakdown: decode_wait={sub_decode_s:.2}s prepare={sub_prepare_s:.2}s \
             bin={sub_bin_s:.2}s align={sub_align_s:.2}s rob={sub_rob_s:.2}s splat={sub_splat_s:.2}s"
        );
        seconds.push(("frames", t_frames.elapsed().as_secs_f64()));
        Ok(())
    })?;

    let t_fuse = Instant::now();
    let (backend, ref_rgb) = splat_state.take().expect("splat state");
    let mut image = match backend {
        SplatBackend::Cpu(acc) => acc.finish_with_fallback(&ref_rgb, w, h),
        SplatBackend::Gpu(acc) => acc
            .finish_with_fallback(&ref_rgb, w, h)
            .context("finishing GPU burst splat")?,
    };
    seconds.push(("fuse", t_fuse.elapsed().as_secs_f64()));

    merge::hold_to(&mut image, max_top.max(1.0));

    progress.step(Step::Writing);
    let t_write = Instant::now();
    let headroom = merge::headroom(&image, ref_gains);
    let noise_inputs: Vec<(f64, Noise)> = (0..of)
        .filter(|&k| frame_weights[k] > 0.0)
        .map(|k| (1.0, frame_noises[k]))
        .collect();
    let noise_profile = merge::noise_profile(&noise_inputs, headroom);

    let w_sum: f32 = frame_weights.iter().sum();
    let w_sq: f32 = frame_weights.iter().map(|wt| wt * wt).sum();
    let effective_frames = if w_sq > 0.0 {
        (w_sum * w_sum) / w_sq
    } else {
        1.0
    };

    let (heads_hash, wholes_hash) = hashes(sources);
    let tag = merge::Tag {
        kind: "denoise".into(),
        frames: (0..of).map(|i| sources.name(i)).collect(),
        reference,
        denoised: false,
        headroom_stops: headroom.log2(),
        lens_corrected: false,
        heads: heads_hash,
        wholes: wholes_hash,
        unread: None,
        recipe: Some(Recipe {
            ca: options.ca.name().into(),
            denoise: None,
            noise: None,
            deghost: None,
            kernel: None,
            geometry: Geometry::Burst(BurstRecipe {
                scale: options.burst.scale,
                alignment: options.burst.alignment,
                fusion: options.burst.fusion,
                tile_size: options.burst.tile_size,
                robustness: options.burst.robustness,
                sharp_motion_guard: options.burst.sharp_motion_guard,
                allow_homography: options.burst.allow_homography,
                frames: placed_out,
            }),
        }),
    };

    let (output_width, output_height) = (image.width, image.height);
    let preview = merge::preview(&image, &ref_wb, merge::PREVIEW_SIDE)?;
    let software = concat!("greycard ", env!("CARGO_PKG_VERSION"));
    let dng = LinearDngOptions {
        metadata: Some(&ref_meta),
        preview: Some(&preview),
        software: Some(software),
        headroom: Some(headroom),
        ..Default::default()
    };

    let part = reserved.part();
    let written = (|| -> Result<()> {
        let file = std::fs::File::create(&part)?;
        let mut writer = std::io::BufWriter::new(file);
        write_merged_dng(
            &mut writer,
            &ref_raw,
            image,
            ref_gains,
            &dng,
            &Merged {
                noise_profile,
                tag: &tag,
            },
        )?;
        writer.flush()?;
        greycard_core::fs::sync_file(writer.get_ref(), &part, true)?;
        drop(writer);
        Ok(())
    })();
    if let Err(e) = written {
        return Err(e.context(format!("writing {}", out.display())));
    }
    reserved.promote(&part)?;
    drop(reserved);
    seconds.push(("write", t_write.elapsed().as_secs_f64()));
    seconds.push(("total", started.elapsed().as_secs_f64()));

    Ok(Report {
        out,
        reference,
        width: w,
        height: h,
        output_width,
        output_height,
        scale: options.burst.scale,
        alignment: options.burst.alignment,
        fusion: options.burst.fusion,
        gpu: gpu_used,
        frames: reports.into_iter().flatten().collect(),
        effective_frames,
        headroom_stops: headroom.log2(),
        noise_profile,
        seconds,
        warnings,
    })
}

#[allow(clippy::too_many_arguments)]
fn estimate_tile_flow_maybe_gpu(
    gpu_tileflow: &mut Option<greycard_gpu::GpuTileFlow>,
    align_ref: &AlignmentRef,
    ref_bin: &greycard_core::merge::burst::prepare::BinnedPlane,
    alt_bin: &greycard_core::merge::burst::prepare::BinnedPlane,
    global: &Transform,
    homography: Option<&greycard_core::register::Homography>,
    exposure: f64,
    noise: &NoiseModel,
    gains: [f32; 3],
    params: TileFlowParams,
) -> Option<TileFlowField> {
    if let (Some(gpu), Some(cached)) = (gpu_tileflow.as_mut(), align_ref.tile_flow_ref()) {
        match gpu.estimate(
            cached, ref_bin, alt_bin, global, homography, exposure, noise, gains,
        ) {
            Ok(field) => return Some(field),
            Err(e) => {
                log::warn!("burst: GPU TileFlow failed ({e}); falling back to CPU");
                if matches!(
                    e,
                    greycard_gpu::Error::Lost(_)
                        | greycard_gpu::Error::OutOfMemory { .. }
                        | greycard_gpu::Error::Gpu { .. }
                        | greycard_gpu::Error::ReadBack(_)
                ) {
                    *gpu_tileflow = None;
                }
            }
        }
    }
    match align_ref.tile_flow_ref() {
        Some(cached) => estimate_tile_flow_with_ref_optional_homography(
            cached, ref_bin, alt_bin, global, homography, exposure, noise, gains, params,
        ),
        None => estimate_tile_flow_optional_homography(
            ref_bin, alt_bin, global, homography, exposure, noise, gains, params,
        ),
    }
}

fn raw_sample_bytes(raw: &RawFrame) -> usize {
    match &raw.samples {
        Samples::U16(v) => v.len() * std::mem::size_of::<u16>(),
        Samples::F32(v) => v.len() * std::mem::size_of::<f32>(),
    }
}

#[allow(clippy::type_complexity)]
fn score_files_parallel(
    paths: &[PathBuf],
    progress: &dyn Progress,
) -> Result<(Vec<f32>, Vec<Option<(RawFrame, RawMetadata)>>)> {
    let of = paths.len();
    let max_workers = if cfg!(target_os = "macos") { 6 } else { 3 };
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(max_workers)
        .min(of);
    let next = AtomicUsize::new(0);
    let cached_bytes = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, Result<(f32, Option<(RawFrame, RawMetadata)>)>)>();
    let mut scores = vec![0.0f32; of];
    let mut cached: Vec<Option<(RawFrame, RawMetadata)>> = (0..of).map(|_| None).collect();
    let mut first_err: Option<anyhow::Error> = None;

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let next = &next;
            let cached_bytes = &cached_bytes;
            scope.spawn(move || {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= of {
                        break;
                    }
                    let res = decode_path_with_metadata(&paths[k])
                        .map_err(anyhow::Error::from)
                        .with_context(|| format!("reading {}", paths[k].display()))
                        .and_then(|(raw, meta)| {
                            let score = score_raw_fast(&raw).map_err(anyhow::Error::from)?;
                            let bytes = raw_sample_bytes(&raw);
                            let keep = cached_bytes
                                .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                                    cur.checked_add(bytes)
                                        .filter(|&sum| sum <= SCORE_CACHE_BUDGET)
                                })
                                .is_ok();
                            Ok((score, keep.then_some((raw, meta))))
                        });
                    if tx.send((k, res)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (i, (k, res)) in rx.into_iter().enumerate() {
            progress.step(Step::Frame { index: i + 1, of });
            match res {
                Ok((score, pair)) => {
                    scores[k] = score;
                    cached[k] = pair;
                }
                Err(e) if first_err.is_none() => first_err = Some(e),
                Err(_) => {}
            }
        }
    });

    if let Some(e) = first_err {
        return Err(e);
    }
    Ok((scores, cached))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::{Again, Overrides, again};
    use greycard_core::decode::{Decoder, RawlerDecoder};
    use greycard_core::merge::burst::synth::{SynthBurstConfig, SynthScene, generate_burst};
    use greycard_core::raw::SensorLayout;

    fn scratch(what: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("greycard-denoise-{what}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn burst_denoise_dng_round_trips_and_merge_again_reproduces_bit_identically() {
        let dir = scratch("roundtrip-again");
        let mut cfg = SynthBurstConfig::bayer(96, 64, SynthScene::Textured, 4);
        cfg.frames[1].shift = (0.5, -0.25);
        cfg.frames[2].shift = (-0.75, 0.5);
        cfg.frames[3].shift = (1.25, 0.75);
        let synth_burst = generate_burst(&cfg);
        let files = synth_burst.write_dngs(&dir);

        let report = burst(&files, &Edit::default(), &Options::default(), &|_: Step| {}).unwrap();
        assert_eq!(report.out, dir.join("BURST_00-denoise.dng"));

        let bytes = std::fs::read(&report.out).unwrap();
        let back = RawlerDecoder.decode_bytes(&bytes).unwrap();
        assert_eq!(back.layout, SensorLayout::Linear);
        assert_eq!((back.width, back.height, back.channels), (96, 64, 3));
        let Samples::F32(samples_before) = back.samples else {
            panic!("expected float DNG");
        };
        let tag = back.dng.merged.expect("burst DNGPrivateData tag");
        assert_eq!(tag.kind, "denoise");
        assert!(tag.recipe.is_some());
        assert!(!crate::merge::can_denoise_again(&report.out, &tag));

        let replayed = again(
            &report.out,
            &Overrides::default(),
            &Edit::default(),
            &mut crate::walk::NoModels,
            &|_: Step| {},
        )
        .unwrap();
        let Again::Burst(rep_again) = replayed else {
            panic!("expected Again::Burst");
        };
        assert_eq!(rep_again.out, report.out);
        let back_after = greycard_core::decode::decode_path(&report.out).unwrap();
        let Samples::F32(samples_after) = back_after.samples else {
            panic!("expected float DNG");
        };
        assert_eq!(samples_before.len(), samples_after.len());
        assert!(
            samples_before
                .iter()
                .zip(&samples_after)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "merge again did not reproduce bit-identical float DNG samples"
        );

        greycard_core::testing::remove_dir_retry(&dir);
    }
}
