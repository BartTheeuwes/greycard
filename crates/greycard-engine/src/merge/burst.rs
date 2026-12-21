//! Streaming computational RAW burst merge in `greycard-engine`.
//!
//! Orchestrates the five-stage burst pipeline from `greycard-core` one frame
//! at a time so peak memory stays bounded even on 20-frame 45 MP bursts:
//! - For streaming modes (`KernelSplat`, `TileWiener`, `Mean`, `Max`), frames
//!   are decoded, prepared, optionally flicker-corrected, aligned, accumulated,
//!   and dropped immediately.
//! - For reference-free temporal modes (`RemoveMovers`: `Median` and
//!   Winsorized sigma-clipped mean), aligned frames are spilled to the
//!   reserved work folder (`.<out>.merging/`) and fused in horizontal strips
//!   strictly bounded by `memory_budget` (default 512 MiB).
//! - Output is written atomically via `write_merged_dng` (16-bit half-float
//!   Deflate DNG 1.4) with accurate `BaselineExposure`, `NoiseProfile`, and
//!   `DNGPrivateData` tag (`kind = "burst"`, carrying a complete `BurstRecipe`
//!   so `greycard merge again` replays bit-identically).

use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use greycard_core::CameraImage;
use greycard_core::decode::decode_path;
use greycard_core::develop::DemosaicMethod;
use greycard_core::develop::noise::NoiseModel;
use greycard_core::dng::{LinearDngOptions, Merged, write_merged_dng};
use greycard_core::merge::burst::align::{self, AlignmentRef, FrameAlignment};
use greycard_core::merge::burst::flicker;
use greycard_core::merge::burst::pipeline::scale_noise_model;
use greycard_core::merge::burst::prepare::{
    SignedPrepared, bin_prepared, demosaic_signed, frame_sharpness, lucky_weights,
    neutralize_clipped_highlights, prepare_signed, prepare_signed_with_noise,
    refine_exposure_binned, score_raw_fast, select_reference,
};
use greycard_core::merge::burst::splat::{
    KernelParams, RobustnessParams, RobustnessRef, SplatAccumulator, compute_robustness_with_ref,
    estimate_kernels_full,
};
use greycard_core::merge::burst::temporal::{
    DEFAULT_STRIP_BUDGET, MaxAccumulator, MeanAccumulator, TemporalFrame, TemporalFrameMeta,
    cfa_clip_mask, fuse_remove_movers_strips,
};
use greycard_core::merge::burst::tileflow::{
    TileFlowParams, estimate_tile_flow, estimate_tile_flow_with_ref,
};
use greycard_core::merge::burst::wiener::{
    TileWienerAccumulator, extract_wiener_planes, join_bayer_planes, join_rgb_planes,
    split_bayer_planes, split_rgb_planes,
};
use greycard_core::merge::burst::{AlignmentMode, BurstOptions, FusionMode};
use greycard_core::merge::{self, BurstPlaced, BurstRecipe, Geometry, Measured, Noise, Recipe};
use greycard_core::output::OnExists;
use greycard_core::raw::Samples;
use greycard_core::register::{Kernel, Transform};
use greycard_edit::Edit;

use super::{CaFits, Files, Head, Progress, Sources, Step, hashes, hold};

/// Options for [`burst`] and [`burst_of`].
#[derive(Debug, Clone)]
pub struct Options {
    pub burst: BurstOptions,
    /// Explicit output path; `None` writes beside the first frame with the
    /// preset/mode suffix (for example `<first>-burst.dng` or `<first>-SR.dng`).
    pub out: Option<PathBuf>,
    pub on_exists: OnExists,
    /// How mosaic-domain lateral CA is fitted across the burst.
    pub ca: CaFits,
    /// Optional explicit demosaic method override for modes that demosaic.
    pub demosaic: Option<DemosaicMethod>,
    /// Memory budget for strip-based modes (`RemoveMovers`).
    pub memory_budget: usize,
    /// Optional custom filename suffix (overrides `burst.default_suffix()`).
    pub suffix: Option<&'static str>,
    /// Saved per-frame placements from a `BurstRecipe` (`greycard merge again`),
    /// skipping sharpness scoring, exposure fitting, and global alignment.
    pub placed: Option<Vec<BurstPlaced>>,
    /// Use a hardware GPU (`greycard-gpu`) for `KernelSplat` when available
    /// and within VRAM budget, falling back silently to CPU otherwise.
    pub use_gpu: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            burst: BurstOptions::default(),
            out: None,
            on_exists: OnExists::default(),
            ca: CaFits::Once,
            demosaic: None,
            memory_budget: DEFAULT_STRIP_BUDGET,
            suffix: None,
            placed: None,
            use_gpu: true,
        }
    }
}

/// Per-frame diagnostics reported after a burst merge.
#[derive(Debug, Clone)]
pub struct FrameReport {
    pub name: String,
    pub sharpness: f32,
    pub weight: f32,
    pub dropped_blur: bool,
    pub exif: Option<f64>,
    pub measured: Option<Measured>,
    pub exposure: f64,
    pub moved: f64,
    pub aligned: bool,
    pub noise: Noise,
    pub mean_robustness: Option<f32>,
    pub flicker_rms: Option<f32>,
}

/// Result of a completed burst merge written to disk.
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
    /// Whether `KernelSplat` ran on a hardware GPU (`greycard-gpu`).
    pub gpu: bool,
    pub frames: Vec<FrameReport>,
    pub all_clipped: usize,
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

/// One aligned frame spilled to disk inside the merge's reserved work folder
/// so `RemoveMovers` can read bounded horizontal strips across any number of
/// frames.
struct BurstSpill {
    data_path: PathBuf,
    mask_path: PathBuf,
}

impl BurstSpill {
    fn write(data_path: PathBuf, mask_path: PathBuf, data: &[f32], mask: &[bool]) -> Result<Self> {
        {
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&data_path)
                .with_context(|| format!("writing {}", data_path.display()))?;
            let mut w = std::io::BufWriter::new(file);
            w.write_all(bytemuck::cast_slice(data))?;
            w.flush()?;
        }
        {
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&mask_path)
                .with_context(|| format!("writing {}", mask_path.display()))?;
            let mut w = std::io::BufWriter::new(file);
            let bytes: Vec<u8> = mask.iter().map(|&b| u8::from(b)).collect();
            w.write_all(&bytes)?;
            w.flush()?;
        }
        Ok(Self {
            data_path,
            mask_path,
        })
    }

    fn read_strip(
        &self,
        y0: usize,
        y1: usize,
        width: usize,
        channels: usize,
    ) -> Result<(Vec<f32>, Vec<bool>)> {
        let rows = y1 - y0;
        let pix_offset = y0 * width;
        let pix_count = rows * width;
        let mut data = vec![0.0f32; pix_count * channels];
        {
            let mut f = std::fs::File::open(&self.data_path)
                .with_context(|| format!("reading {}", self.data_path.display()))?;
            f.seek(SeekFrom::Start(
                (pix_offset * channels * std::mem::size_of::<f32>()) as u64,
            ))?;
            f.read_exact(bytemuck::cast_slice_mut(&mut data))?;
        }
        let mut mask_bytes = vec![0u8; pix_count];
        {
            let mut f = std::fs::File::open(&self.mask_path)
                .with_context(|| format!("reading {}", self.mask_path.display()))?;
            f.seek(SeekFrom::Start(pix_offset as u64))?;
            f.read_exact(&mut mask_bytes)?;
        }
        let mask = mask_bytes.into_iter().map(|b| b != 0).collect();
        Ok((data, mask))
    }
}

impl Drop for BurstSpill {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.data_path);
        let _ = std::fs::remove_file(&self.mask_path);
    }
}

/// Merge a burst of RAW files on disk into one editable linear DNG beside the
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

/// Streaming burst merge over any [`Sources`] implementation.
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

    // Streaming Stage 1 scoring pass (skipped when replaying a saved recipe,
    // or when reference is fixed/EXIF-determined and Lucky Imaging is off).
    let needs_score_pass = options.placed.is_none()
        && (options.burst.lucky_imaging
            || (options.burst.reference.is_none()
                && !(options.burst.extend_dr && exposures_vary(&exif_abs))));

    let t_score = Instant::now();
    let mut scores: Vec<f32> = if needs_score_pass {
        if let Some(paths) = &file_paths
            && of >= 2
        {
            score_files_parallel(paths, progress)?
        } else {
            let mut s = Vec::with_capacity(of);
            for k in 0..of {
                progress.step(Step::Frame { index: k + 1, of });
                let (raw, _) = sources.load(k)?;
                s.push(score_raw_fast(&raw)?);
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
    } else if options.burst.lucky_imaging {
        lucky_weights(&scores, reference, options.burst.lucky_cutoff)
    } else {
        vec![1.0; of]
    };

    let ref_exif = exif_abs[reference];
    let exif_rel: Vec<Option<f64>> = exif_abs.iter().map(|e| Some((*e)? / ref_exif?)).collect();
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
    let (mut ref_raw, ref_meta) = sources.load(reference)?;
    let raw_size = (ref_raw.width, ref_raw.height);
    let fit_ca = options.ca == CaFits::Once;
    let (ref_prep, ca_fit) = prepare_signed(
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
    let mut exposures = vec![1.0f64; of];
    let mut placed_out: Vec<BurstPlaced> = (0..of)
        .map(|k| BurstPlaced {
            exposure: 1.0,
            weight: frame_weights[k],
            shift: None,
        })
        .collect();

    let cfa_direct = options.burst.alignment == AlignmentMode::None && ref_prep.pattern.is_some();
    let temporal_channels = if cfa_direct { 1 } else { 3 };

    // Initialize the chosen streaming fusion backend from the reference frame.
    enum SplatBackend {
        Cpu(SplatAccumulator),
        Gpu(greycard_gpu::GpuSplatAccumulator),
    }
    type WienerState = (
        TileWienerAccumulator,
        bool,
        Option<(usize, usize, Vec<f32>)>,
    );
    let mut splat_state: Option<(SplatBackend, Vec<f32>)> = None;
    let mut gpu_used = false;
    let mut wiener_state: Option<WienerState> = None;
    let mut mean_acc = matches!(options.burst.fusion, FusionMode::Mean)
        .then(|| MeanAccumulator::new(w, h, temporal_channels));
    let mut max_acc = matches!(options.burst.fusion, FusionMode::Max)
        .then(|| MaxAccumulator::new(w, h, temporal_channels));
    let mut spills: Vec<Option<BurstSpill>> = (0..of).map(|_| None).collect();
    let mut darkest_exp = 1.0f64;
    let mut darkest_buf: Option<(Vec<f32>, TemporalFrameMeta)> = None;

    let ref_meta_t = TemporalFrameMeta {
        exposure: 1.0,
        noise: frame_noises[reference],
        weight: frame_weights[reference],
        extend_dr: options.burst.extend_dr,
    };

    // Start the bounded 2-worker RAW pre-decoder before reference setup so the
    // first two active alternate frames decode in the background while
    // reference demosaic, kernel estimation, AlignmentRef, RobustnessRef, and
    // GPU initialization run (strictly bounded to <= 2 decoded raw u16 buffers
    // in memory via the 2-permit channel).
    let active_ks: Vec<usize> = (0..of)
        .filter(|&k| k != reference && frame_weights[k] > 0.0)
        .collect();
    let (permits_tx_init, permits_rx) = mpsc::sync_channel::<()>(2);
    let work_queue: Mutex<
        VecDeque<(
            usize,
            mpsc::SyncSender<Result<greycard_core::raw::RawFrame>>,
        )>,
    > = Mutex::new(VecDeque::new());
    let permits_rx = Mutex::new(permits_rx);

    struct GpuSplatJob {
        name: String,
        prep: SignedPrepared,
        alignment: FrameAlignment,
        r_map: Vec<f32>,
        rw: usize,
        rh: usize,
        rbin: usize,
        exposure: f64,
        weight: f32,
        model: NoiseModel,
        extend_dr: bool,
    }

    let ref_template = std::thread::scope(|scope| -> Result<SignedPrepared> {
        let permits_tx = permits_tx_init;
        let predecode_rxs = if let Some(paths) = &file_paths
            && !active_ks.is_empty()
        {
            let mut rxs = Vec::with_capacity(active_ks.len());
            {
                let mut q = work_queue.lock().unwrap();
                for &k in &active_ks {
                    let (tx, rx) = mpsc::sync_channel(1);
                    q.push_back((k, tx));
                    rxs.push((k, rx));
                }
            }
            let inflight = active_ks.len().min(2);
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
        // Precompute reference-frame alignment pyramids, tile Hessians, and
        // robustness statistics once so alternate frames never redo reference work.
        // For KernelSplat with GPU enabled, overlap AlignmentRef + RobustnessRef
        // (CPU) with DX12 shader compilation, buffer upload, and reference splat.
        let align_ref: AlignmentRef;
        let rob_ref: Option<RobustnessRef>;

        match options.burst.fusion {
            FusionMode::KernelSplat => {
                let ref_rgb = demosaic_signed(&ref_prep, demosaic)?;
                let kernels = estimate_kernels_full(
                    &ref_rgb,
                    w,
                    h,
                    &ref_model,
                    ref_gains,
                    of,
                    options.burst.scale,
                    KernelParams::default(),
                );
                let (a_ref, r_ref, gpu_backend) = std::thread::scope(|setup_scope| {
                    let ref_handle = setup_scope.spawn(|| {
                        let a = AlignmentRef::new(
                            options.burst.alignment,
                            &ref_bin,
                            w,
                            h,
                            &ref_model,
                            ref_gains,
                            options.burst.tile_size,
                        );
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
                                    options.burst.extend_dr,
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
                align_ref = a_ref;
                rob_ref = Some(r_ref);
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
                            options.burst.extend_dr,
                        );
                        SplatBackend::Cpu(acc)
                    }
                };
                splat_state = Some((backend, ref_rgb));
            }
            FusionMode::TileWiener => {
                align_ref = AlignmentRef::new(
                    options.burst.alignment,
                    &ref_bin,
                    w,
                    h,
                    &ref_model,
                    ref_gains,
                    options.burst.tile_size,
                );
                rob_ref = None;
                if let Some((pw, ph, ref_planes, colors, offsets)) = split_bayer_planes(&ref_prep) {
                    let acc = TileWienerAccumulator::new(
                        pw,
                        ph,
                        ref_planes,
                        colors,
                        2.0,
                        offsets,
                        options.burst.tile_size,
                        &frame_models[reference],
                        frame_weights[reference],
                        options.burst.robustness,
                    );
                    wiener_state = Some((acc, true, Some((pw, ph, ref_prep.samples.clone()))));
                } else {
                    let ref_rgb = demosaic_signed(&ref_prep, demosaic)?;
                    let ref_planes = split_rgb_planes(&ref_rgb, w, h);
                    let acc = TileWienerAccumulator::new(
                        w,
                        h,
                        ref_planes,
                        vec![0, 1, 2],
                        1.0,
                        vec![(0.0, 0.0); 3],
                        options.burst.tile_size,
                        &frame_models[reference],
                        frame_weights[reference],
                        options.burst.robustness,
                    );
                    wiener_state = Some((acc, false, None));
                }
            }
            FusionMode::Mean => {
                align_ref = AlignmentRef::new(
                    options.burst.alignment,
                    &ref_bin,
                    w,
                    h,
                    &ref_model,
                    ref_gains,
                    options.burst.tile_size,
                );
                rob_ref = None;
                let (data, mask) = if cfa_direct {
                    let m = cfa_clip_mask(&ref_prep.samples);
                    (ref_prep.samples.clone(), m)
                } else {
                    let rgb = demosaic_signed(&ref_prep, demosaic)?;
                    let m = merge::clip_mask(&rgb, w, h);
                    (rgb, m)
                };
                if let Some(acc) = mean_acc.as_mut() {
                    acc.add(&TemporalFrame {
                        data: &data,
                        mask: &mask,
                        meta: ref_meta_t,
                        tile_weights: None,
                    });
                }
                darkest_buf = Some((data, ref_meta_t));
            }
            FusionMode::Max => {
                align_ref = AlignmentRef::new(
                    options.burst.alignment,
                    &ref_bin,
                    w,
                    h,
                    &ref_model,
                    ref_gains,
                    options.burst.tile_size,
                );
                rob_ref = None;
                let (data, mask) = if cfa_direct {
                    let m = cfa_clip_mask(&ref_prep.samples);
                    (ref_prep.samples.clone(), m)
                } else {
                    let rgb = demosaic_signed(&ref_prep, demosaic)?;
                    let m = merge::clip_mask(&rgb, w, h);
                    (rgb, m)
                };
                if let Some(acc) = max_acc.as_mut() {
                    acc.add(&TemporalFrame {
                        data: &data,
                        mask: &mask,
                        meta: ref_meta_t,
                        tile_weights: None,
                    });
                }
            }
            FusionMode::RemoveMovers(_) => {
                align_ref = AlignmentRef::new(
                    options.burst.alignment,
                    &ref_bin,
                    w,
                    h,
                    &ref_model,
                    ref_gains,
                    options.burst.tile_size,
                );
                rob_ref = None;
                let (data, mask) = if cfa_direct {
                    let m = cfa_clip_mask(&ref_prep.samples);
                    (ref_prep.samples.clone(), m)
                } else {
                    let rgb = demosaic_signed(&ref_prep, demosaic)?;
                    let m = merge::clip_mask(&rgb, w, h);
                    (rgb, m)
                };
                spills[reference] = Some(BurstSpill::write(
                    reserved.join(&format!("burst-{reference}.data")),
                    reserved.join(&format!("burst-{reference}.mask")),
                    &data,
                    &mask,
                )?);
            }
        }

        reports[reference] = Some(FrameReport {
            name: sources.name(reference),
            sharpness: ref_score,
            weight: frame_weights[reference],
            dropped_blur: false,
            exif: Some(1.0),
            measured: None,
            exposure: 1.0,
            moved: 0.0,
            aligned: true,
            noise: frame_noises[reference],
            mean_robustness: matches!(options.burst.fusion, FusionMode::KernelSplat).then_some(1.0),
            flicker_rms: None,
        });

        // Release reference sample buffer; keep pattern/gains/WB for single-pass demosaic.
        let ref_template = SignedPrepared {
            samples: Vec::new(),
            ..ref_prep
        };
        seconds.push(("setup", t_setup.elapsed().as_secs_f64()));

        // Stream alternate frames one at a time, consuming pre-decoded frames
        // from the background workers started above.
        let t_frames = Instant::now();
        let mut sub_decode_s = 0.0f64;
        let mut sub_prepare_s = 0.0f64;
        let mut sub_bin_s = 0.0f64;
        let mut sub_align_s = 0.0f64;
        let mut sub_rob_s = 0.0f64;
        let mut sub_splat_s = 0.0f64;

        // Move the GPU accumulator onto a dedicated worker thread during the frame
        // loop so GPU KernelSplat overlaps with CPU prepare/align/robustness on the
        // next frame (strictly bounded via a rendezvous channel to +1 in-flight
        // prepared frame, preserving exact frame order and bit-identical output).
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
                            job.exposure,
                            job.weight,
                            &job.model,
                            job.extend_dr,
                        )
                        .with_context(|| format!("GPU burst splat on {}", job.name))?;
                }
                Ok(gpu_acc)
            });
            (Some(tx), Some(handle))
        } else {
            (None, None)
        };

        let mut next_slot = 0usize;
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
                    dropped_blur: true,
                    exif: exif_rel[k],
                    measured: None,
                    exposure: exif_rel[k].unwrap_or(1.0),
                    moved: 0.0,
                    aligned: false,
                    noise: frame_noises[k],
                    mean_robustness: None,
                    flicker_rms: None,
                });
                continue;
            }

            let t0 = Instant::now();
            let raw = if let Some(rxs) = &predecode_rxs {
                let (recv_k, rx) = &rxs[next_slot];
                next_slot += 1;
                debug_assert_eq!(*recv_k, k);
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
            // Reuse the reference noise model on alternate frames shot at the
            // exact same ISO so we skip redundant full-frame noise estimation.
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
            if predecode_rxs.is_some() {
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
            let mut bin = bin_prepared(&prep);
            if !needs_score_pass {
                scores[k] = frame_sharpness(&bin);
            }
            sub_bin_s += t0.elapsed().as_secs_f64();

            let t0 = Instant::now();
            let given = options.placed.as_ref().map(|g| g[k]);
            let (measured, exposure, mut alignment) = match given {
                Some(g) => {
                    let global = g.shift.unwrap_or(Transform::IDENTITY);
                    let corner_motion = global.corner_distance(&Transform::IDENTITY, w, h);
                    let tile_flow = if options.burst.alignment == AlignmentMode::TileFlow {
                        let tf_params = TileFlowParams {
                            tile_size: options.burst.tile_size,
                            ..Default::default()
                        };
                        match align_ref.tile_flow_ref() {
                            Some(cached) => estimate_tile_flow_with_ref(
                                cached, &ref_bin, &bin, &global, g.exposure, &ref_model, ref_gains,
                                tf_params,
                            ),
                            None => estimate_tile_flow(
                                &ref_bin, &bin, &global, g.exposure, &ref_model, ref_gains,
                                tf_params,
                            ),
                        }
                    } else {
                        None
                    };
                    (
                        None,
                        g.exposure,
                        FrameAlignment {
                            global,
                            tile_flow,
                            corner_motion,
                            residual: 0.0,
                            accepted: true,
                        },
                    )
                }
                None => {
                    let measured = if options.burst.extend_dr {
                        refine_exposure_binned(&ref_bin, &bin)
                    } else {
                        None
                    };
                    let exposure = if options.burst.extend_dr {
                        match (measured, exif_rel[k]) {
                            (Some(m), _) => m.ratio,
                            (None, Some(e)) => {
                                warnings.push(format!(
                                    "{}: exposure could not be measured from pixels; EXIF ratio used",
                                    sources.name(k)
                                ));
                                e
                            }
                            (None, None) => 1.0,
                        }
                    } else {
                        1.0
                    };
                    let al = align::fit_alignment_with_ref(
                        &align_ref, &ref_bin, &bin, exposure, &ref_model, ref_gains,
                    );
                    if !al.accepted && options.burst.alignment != AlignmentMode::None {
                        warnings.push(format!(
                            "{}: global alignment did not hold; frame kept unshifted",
                            sources.name(k)
                        ));
                    }
                    (measured, exposure, al)
                }
            };

            let mut flicker_rms = None;
            if options.burst.suppress_flicker
                && let Some(curve) =
                    flicker::estimate_row_flicker(&ref_bin, &bin, &alignment, exposure, h)
            {
                flicker_rms = Some(curve.rms_amplitude);
                flicker::apply_row_flicker(&mut prep, &curve);
                bin = bin_prepared(&prep);
                if options.burst.alignment == AlignmentMode::TileFlow {
                    let tf_params = TileFlowParams {
                        tile_size: options.burst.tile_size,
                        ..Default::default()
                    };
                    alignment.tile_flow = match align_ref.tile_flow_ref() {
                        Some(cached) => estimate_tile_flow_with_ref(
                            cached,
                            &ref_bin,
                            &bin,
                            &alignment.global,
                            exposure,
                            &ref_model,
                            ref_gains,
                            tf_params,
                        ),
                        None => estimate_tile_flow(
                            &ref_bin,
                            &bin,
                            &alignment.global,
                            exposure,
                            &ref_model,
                            ref_gains,
                            tf_params,
                        ),
                    };
                }
            }
            sub_align_s += t0.elapsed().as_secs_f64();

            exposures[k] = exposure;
            let corner_motion = alignment.corner_motion;
            let aligned_ok = alignment.accepted;
            placed_out[k] = BurstPlaced {
                exposure,
                weight: frame_weights[k],
                shift: (corner_motion > 1e-6).then_some(alignment.global),
            };

            let mut mean_rob = None;
            let meta = TemporalFrameMeta {
                exposure,
                noise: frame_noises[k],
                weight: frame_weights[k],
                extend_dr: options.burst.extend_dr,
            };

            match options.burst.fusion {
                FusionMode::KernelSplat => {
                    let t_r = Instant::now();
                    let (r_map, mean_r) = compute_robustness_with_ref(
                        rob_ref.as_ref().expect("robustness ref"),
                        &ref_bin,
                        &bin,
                        &alignment,
                        exposure,
                        &ref_model,
                        &frame_models[k],
                        options.burst.robustness,
                        options.burst.extend_dr,
                        RobustnessParams::default(),
                    );
                    sub_rob_s += t_r.elapsed().as_secs_f64();
                    mean_rob = Some(mean_r);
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
                            exposure,
                            weight: frame_weights[k],
                            model: frame_models[k],
                            extend_dr: options.burst.extend_dr,
                        };
                        if tx.send(job).is_err() {
                            // GPU worker exited with an error; drain handle below.
                            break;
                        }
                    } else if let Some((SplatBackend::Cpu(acc), _)) = splat_state.as_mut() {
                        let rob =
                            Some((r_map.as_slice(), ref_bin.width, ref_bin.height, ref_bin.bin));
                        acc.add_frame(
                            &prep,
                            &alignment,
                            rob,
                            exposure,
                            frame_weights[k],
                            &frame_models[k],
                            options.burst.extend_dr,
                        );
                    }
                    sub_splat_s += t_s.elapsed().as_secs_f64();
                }
                FusionMode::TileWiener => {
                    if let Some((acc, use_bayer, _)) = wiener_state.as_mut() {
                        let alt_planes = extract_wiener_planes(&prep, *use_bayer, demosaic)?;
                        acc.add_alternate(
                            &alt_planes,
                            &alignment,
                            exposure,
                            frame_weights[k],
                            &frame_models[k],
                            options.burst.extend_dr,
                        );
                    }
                }
                FusionMode::Mean => {
                    let (data, mask) = if cfa_direct {
                        let m = cfa_clip_mask(&prep.samples);
                        (prep.samples, m)
                    } else {
                        let rgb = demosaic_signed(&prep, demosaic)?;
                        drop(prep);
                        if alignment.corner_motion >= 1e-4 || alignment.tile_flow.is_some() {
                            align::warp_rgb_signed_aligned(&rgb, w, h, &alignment, Kernel::Lanczos3)
                        } else {
                            let m = merge::clip_mask(&rgb, w, h);
                            (rgb, m)
                        }
                    };
                    if let Some(acc) = mean_acc.as_mut() {
                        acc.add(&TemporalFrame {
                            data: &data,
                            mask: &mask,
                            meta,
                            tile_weights: None,
                        });
                    }
                    if exposure < darkest_exp {
                        darkest_exp = exposure;
                        darkest_buf = Some((data, meta));
                    }
                }
                FusionMode::Max => {
                    let (data, mask) = if cfa_direct {
                        let m = cfa_clip_mask(&prep.samples);
                        (prep.samples, m)
                    } else {
                        let rgb = demosaic_signed(&prep, demosaic)?;
                        drop(prep);
                        if alignment.corner_motion >= 1e-4 || alignment.tile_flow.is_some() {
                            align::warp_rgb_signed_aligned(&rgb, w, h, &alignment, Kernel::Lanczos3)
                        } else {
                            let m = merge::clip_mask(&rgb, w, h);
                            (rgb, m)
                        }
                    };
                    if let Some(acc) = max_acc.as_mut() {
                        acc.add(&TemporalFrame {
                            data: &data,
                            mask: &mask,
                            meta,
                            tile_weights: None,
                        });
                    }
                }
                FusionMode::RemoveMovers(_) => {
                    let (data, mask) = if cfa_direct {
                        let m = cfa_clip_mask(&prep.samples);
                        (prep.samples, m)
                    } else {
                        let rgb = demosaic_signed(&prep, demosaic)?;
                        drop(prep);
                        if alignment.corner_motion >= 1e-4 || alignment.tile_flow.is_some() {
                            align::warp_rgb_signed_aligned(&rgb, w, h, &alignment, Kernel::Lanczos3)
                        } else {
                            let m = merge::clip_mask(&rgb, w, h);
                            (rgb, m)
                        }
                    };
                    spills[k] = Some(BurstSpill::write(
                        reserved.join(&format!("burst-{k}.data")),
                        reserved.join(&format!("burst-{k}.mask")),
                        &data,
                        &mask,
                    )?);
                }
            }

            reports[k] = Some(FrameReport {
                name: sources.name(k),
                sharpness: scores[k],
                weight: frame_weights[k],
                dropped_blur: false,
                exif: exif_rel[k],
                measured,
                exposure,
                moved: corner_motion,
                aligned: aligned_ok,
                noise: frame_noises[k],
                mean_robustness: mean_rob,
                flicker_rms,
            });
        }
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
        Ok(ref_template)
    })?;

    // Finalize fusion.
    let t_fuse = Instant::now();
    let (mut image, all_clipped) = match options.burst.fusion {
        FusionMode::KernelSplat => {
            let (backend, ref_rgb) = splat_state.take().expect("splat state");
            let img = match backend {
                SplatBackend::Cpu(acc) => acc.finish_with_fallback(&ref_rgb, w, h),
                SplatBackend::Gpu(acc) => acc
                    .finish_with_fallback(&ref_rgb, w, h)
                    .context("finishing GPU burst splat")?,
            };
            (img, 0)
        }
        FusionMode::TileWiener => {
            let (acc, use_bayer, bayer_info) = wiener_state.take().expect("wiener state");
            let planes = acc.finish();
            let img = if use_bayer {
                let (pw, ph, ref_samples) = bayer_info.expect("bayer info");
                let merged_cfa = join_bayer_planes(&planes, pw, ph, &ref_samples, w, h);
                let merged_prep = SignedPrepared {
                    samples: merged_cfa,
                    ..ref_template
                };
                let rgb = demosaic_signed(&merged_prep, demosaic)?;
                CameraImage::from_data(w, h, rgb)?
            } else {
                join_rgb_planes(&planes, w, h)
            };
            (img, 0)
        }
        FusionMode::Mean => {
            let mut acc = mean_acc.take().expect("mean accumulator");
            let all_clipped = if let Some((dark_data, dark_meta)) = darkest_buf.take() {
                let none = vec![false; w * h];
                acc.fill_clipped(&TemporalFrame {
                    data: &dark_data,
                    mask: &none,
                    meta: dark_meta,
                    tile_weights: None,
                })
            } else {
                0
            };
            let buf = acc.finish();
            let rgb = if cfa_direct {
                let merged_prep = SignedPrepared {
                    samples: buf,
                    ..ref_template
                };
                demosaic_signed(&merged_prep, demosaic)?
            } else {
                buf
            };
            (CameraImage::from_data(w, h, rgb)?, all_clipped)
        }
        FusionMode::Max => {
            let buf = max_acc.take().expect("max accumulator").finish();
            let rgb = if cfa_direct {
                let merged_prep = SignedPrepared {
                    samples: buf,
                    ..ref_template
                };
                demosaic_signed(&merged_prep, demosaic)?
            } else {
                buf
            };
            (CameraImage::from_data(w, h, rgb)?, 0)
        }
        FusionMode::RemoveMovers(method) => {
            let mut active_metas = Vec::new();
            let mut active_spills = Vec::new();
            for k in 0..of {
                if let Some(sp) = spills[k].take() {
                    active_metas.push(TemporalFrameMeta {
                        exposure: exposures[k],
                        noise: frame_noises[k],
                        weight: frame_weights[k],
                        extend_dr: options.burst.extend_dr,
                    });
                    active_spills.push(sp);
                }
            }
            let buf = fuse_remove_movers_strips(
                w,
                h,
                temporal_channels,
                &active_metas,
                method,
                options.memory_budget,
                |idx, y0, y1| {
                    active_spills[idx]
                        .read_strip(y0, y1, w, temporal_channels)
                        .map_err(|e| greycard_core::Error::Unsupported(e.to_string()))
                },
            )?;
            let rgb = if cfa_direct {
                let merged_prep = SignedPrepared {
                    samples: buf,
                    ..ref_template
                };
                demosaic_signed(&merged_prep, demosaic)?
            } else {
                buf
            };
            (CameraImage::from_data(w, h, rgb)?, 0)
        }
    };
    seconds.push(("fuse", t_fuse.elapsed().as_secs_f64()));

    let min_exposure = if options.burst.extend_dr {
        let m = (0..of)
            .filter(|&k| frame_weights[k] > 0.0)
            .map(|k| exposures[k])
            .fold(f64::INFINITY, f64::min)
            .min(1.0);
        if m < 0.98 { m } else { 1.0 }
    } else {
        1.0
    };
    neutralize_clipped_highlights(&mut image, ref_gains, min_exposure);

    // Stage 5: headroom, noise profile, tag with full recipe, preview, and atomic DNG write.
    progress.step(Step::Writing);
    let t_write = Instant::now();
    let headroom = merge::headroom(&image, ref_gains);
    let noise_inputs: Vec<(f64, Noise)> = (0..of)
        .filter(|&k| frame_weights[k] > 0.0)
        .map(|k| (exposures[k], frame_noises[k]))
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
        kind: "burst".into(),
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
                extend_dr: options.burst.extend_dr,
                lucky_imaging: options.burst.lucky_imaging,
                lucky_cutoff: options.burst.lucky_cutoff,
                suppress_flicker: options.burst.suppress_flicker,
                tile_size: options.burst.tile_size,
                robustness: options.burst.robustness,
                frames: placed_out,
            }),
        }),
    };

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
            &image,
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
        output_width: image.width,
        output_height: image.height,
        scale: options.burst.scale,
        alignment: options.burst.alignment,
        fusion: options.burst.fusion,
        gpu: gpu_used,
        frames: reports.into_iter().flatten().collect(),
        all_clipped,
        effective_frames,
        headroom_stops: headroom.log2(),
        noise_profile,
        seconds,
        warnings,
    })
}

/// Score file-backed burst frames in Stage 1 using at most 3 concurrent
/// decoders so single-threaded raw decoding overlaps while keeping extra peak
/// memory bounded to ~3 raw integer frames.
fn score_files_parallel(paths: &[PathBuf], progress: &dyn Progress) -> Result<Vec<f32>> {
    let of = paths.len();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(3)
        .min(of);
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, Result<f32>)>();
    let mut scores = vec![0.0f32; of];
    let mut first_err: Option<anyhow::Error> = None;

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let next = &next;
            scope.spawn(move || {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= of {
                        break;
                    }
                    let res = decode_path(&paths[k])
                        .map_err(anyhow::Error::from)
                        .with_context(|| format!("reading {}", paths[k].display()))
                        .and_then(|raw| score_raw_fast(&raw).map_err(anyhow::Error::from));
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
                Ok(score) => scores[k] = score,
                Err(e) if first_err.is_none() => first_err = Some(e),
                Err(_) => {}
            }
        }
    });

    if let Some(e) = first_err {
        return Err(e);
    }
    Ok(scores)
}

fn exposures_vary(exif: &[Option<f64>]) -> bool {
    let valid: Vec<f64> = exif.iter().copied().flatten().collect();
    if valid.len() < 2 {
        return false;
    }
    let min_e = valid.iter().copied().fold(f64::INFINITY, f64::min);
    let max_e = valid.iter().copied().fold(0.0f64, f64::max);
    min_e > 0.0 && max_e / min_e > 1.15
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::{Again, Overrides, again};
    use greycard_core::decode::{Decoder, RawlerDecoder};
    use greycard_core::merge::burst::synth::{Mover, SynthBurstConfig, SynthScene, generate_burst};
    use greycard_core::raw::SensorLayout;

    fn scratch(what: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("greycard-burst-{what}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    /// Gate 1.7 + Gate 3.3: End-to-end streaming burst merge writes a valid
    /// float linear DNG with accurate tags, headroom, and NoiseProfile, and
    /// `merge::again` reproduces bit-identical samples without re-fitting.
    #[test]
    fn burst_dng_round_trips_and_merge_again_reproduces_bit_identically() {
        let dir = scratch("roundtrip-again");
        let mut cfg = SynthBurstConfig::bayer(96, 64, SynthScene::Composite, 4);
        cfg.frames[0].exposure = 0.25;
        cfg.frames[1].exposure = 1.0;
        cfg.frames[2].exposure = 1.0;
        cfg.frames[2].shift = (0.5, -0.25);
        cfg.frames[3].exposure = 4.0;
        let synth_burst = generate_burst(&cfg);
        let files = synth_burst.write_dngs(&dir);

        let mut bopts = BurstOptions::clean_1x();
        bopts.extend_dr = true;
        let opts = Options {
            burst: bopts,
            ..Default::default()
        };
        let report = burst(&files, &Edit::default(), &opts, &|_: Step| {}).unwrap();
        assert_eq!(report.out, dir.join("BURST_00-clean.dng"));
        assert!(
            report.headroom_stops > 1.0,
            "headroom {}",
            report.headroom_stops
        );

        // No hidden temp folder left behind.
        let hidden: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with('.'))
            .collect();
        assert!(hidden.is_empty(), "{hidden:?}");

        // Round-trip through RawlerDecoder.
        let bytes = std::fs::read(&report.out).unwrap();
        let back = RawlerDecoder.decode_bytes(&bytes).unwrap();
        assert_eq!(back.layout, SensorLayout::Linear);
        assert_eq!((back.width, back.height, back.channels), (96, 64, 3));
        let Samples::F32(samples_before) = back.samples else {
            panic!("expected float DNG");
        };
        let wb = back.as_shot_coefficients.expect("AsShotNeutral");
        assert!(
            (wb[0] - 2.0).abs() < 1e-3 && (wb[2] - 1.5).abs() < 1e-3,
            "{wb:?}"
        );
        assert!(
            back.dng
                .baseline_exposure
                .is_some_and(|be| (be - report.headroom_stops).abs() < 0.01)
        );
        assert!(back.dng.noise_profile.is_some_and(|n| n.a[0] > 0.0));
        let tag = back.dng.merged.expect("burst DNGPrivateData tag");
        assert_eq!(tag.kind, "burst");
        assert!(tag.recipe.is_some(), "expected saved burst recipe");

        // Replay via `merge::again` and verify bit-identical output samples!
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
        assert!(rep_again.frames.iter().all(|f| f.measured.is_none()));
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

    /// Streaming RemoveMovers uses disk-spilled strips under a tiny memory
    /// budget and cleanly erases a mover in frame 0.
    #[test]
    fn remove_movers_spills_and_fuses_in_strips() {
        let dir = scratch("movers-strip");
        let mut cfg = SynthBurstConfig::bayer(80, 64, SynthScene::Textured, 5);
        cfg.frames[0].mover = Some(Mover {
            center: (40.0, 32.0),
            radius: (6.0, 6.0),
            color: [0.45, 0.90, 0.10],
            rectangle: true,
        });
        let synth_burst = generate_burst(&cfg);
        let files = synth_burst.write_dngs(&dir);

        let mut bopts = BurstOptions::remove_movers();
        bopts.reference = Some(0);
        let opts = Options {
            burst: bopts,
            memory_budget: 1 << 20,
            ..Default::default()
        };
        let report = burst(&files, &Edit::default(), &opts, &|_: Step| {}).unwrap();
        assert!(report.out.is_file());

        let back = greycard_core::decode::decode_path(&report.out).unwrap();
        let Samples::F32(samples) = back.samples else {
            panic!("expected float DNG");
        };
        let gt = synth_burst.ground_truth(1.0);
        let scale = report.headroom_stops.exp2();
        let idx = (32 * 80 + 40) * 3;
        let got_g = samples[idx + 1] * scale;
        let want_g = gt.pixel(40, 32)[1];
        assert!(
            (got_g - want_g).abs() < 0.04,
            "spilled strip RemoveMovers leaked mover: got {got_g:.4}, want {want_g:.4}"
        );

        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Streaming TileWiener produces a clean linear DNG and replays via again.
    #[test]
    fn tile_wiener_streams_and_replays() {
        let dir = scratch("wiener-stream");
        let cfg = SynthBurstConfig::bayer(80, 80, SynthScene::Textured, 4);
        let synth_burst = generate_burst(&cfg);
        let files = synth_burst.write_dngs(&dir);

        let mut bopts = BurstOptions::hdr_burst();
        bopts.extend_dr = false;
        let opts = Options {
            burst: bopts,
            ..Default::default()
        };
        let report = burst(&files, &Edit::default(), &opts, &|_: Step| {}).unwrap();
        assert_eq!(report.out, dir.join("BURST_00-burst.dng"));

        let back = greycard_core::decode::decode_path(&report.out).unwrap();
        assert_eq!((back.width, back.height), (80, 80));
        assert_eq!(back.dng.merged.unwrap().kind, "burst");

        greycard_core::testing::remove_dir_retry(&dir);
    }
}
