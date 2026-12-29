//! Stage 2: pluggable alignment field (`None`, `Global`, and `TileFlow`).
//!
//! Coordinates follow [`crate::register`]: pixel centers at integer `(x, y)`.
//! A frame alignment maps reference raw coordinates `(x, y)` to the alternate
//! frame's raw coordinates `(u, v)`.

use rayon::prelude::*;

use super::AlignmentMode;
use super::prepare::{BinnedPlane, bin_to_raw_homography, bin_to_raw_transform};
use super::tileflow::{
    TileFlowField, TileFlowParams, TileFlowRef, estimate_tile_flow_optional_homography,
    estimate_tile_flow_with_ref_optional_homography,
};
use crate::develop::noise::NoiseModel;
use crate::merge::{self, KNEE, LOW, features};
use crate::register::{self, Edge, Homography, Kernel, Model, Transform};

/// Estimated geometric alignment of one frame onto the reference frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameAlignment {
    /// Global affine transform mapping reference raw coordinates to this
    /// frame's raw coordinates (`ref -> alt`).
    pub global: Transform,
    /// Optional 8-DOF projective homography (`ref -> alt`) fitted on large
    /// handheld pans when it meaningfully lowers the alignment residual.
    pub homography: Option<Homography>,
    /// Optional local sub-pixel tile residual field (`AlignmentMode::TileFlow`).
    pub tile_flow: Option<TileFlowField>,
    /// Largest displacement from identity across the four raw frame corners,
    /// in raw pixels.
    pub corner_motion: f64,
    /// Normalized log-luminance RMS residual from the global fit.
    pub residual: f32,
    /// Whether the fit was accepted (rather than falling back to identity).
    pub accepted: bool,
}

impl FrameAlignment {
    pub fn identity() -> Self {
        Self {
            global: Transform::IDENTITY,
            homography: None,
            tile_flow: None,
            corner_motion: 0.0,
            residual: 0.0,
            accepted: true,
        }
    }

    /// Whether this alignment is effectively identity (no global move, no
    /// homography, and no local tile flow), so callers can skip resampling.
    #[inline]
    pub fn is_identity(&self) -> bool {
        self.corner_motion < 1e-4 && self.homography.is_none() && self.tile_flow.is_none()
    }

    /// Map a reference raw pixel coordinate `(px, py)` into this frame's raw
    /// coordinates using the global transform (or homography) composed with
    /// any local tile flow.
    #[inline]
    pub fn map_raw(&self, px: f64, py: f64) -> (f64, f64) {
        if let Some(h) = &self.homography {
            if let Some(tf) = &self.tile_flow {
                tf.map_raw_homography(h, px, py)
            } else {
                h.apply(px, py)
            }
        } else if let Some(tf) = &self.tile_flow {
            tf.map_raw(&self.global, px, py)
        } else {
            self.global.apply(px, py)
        }
    }
}

/// Precomputed reference-frame alignment state built once per burst via
/// [`AlignmentRef::new`] and reused across all alternate frames via
/// [`fit_alignment_with_ref`].
pub struct AlignmentRef {
    mode: AlignmentMode,
    raw_width: usize,
    raw_height: usize,
    tile_size: usize,
    finest_level: usize,
    allow_homography: bool,
    ref_clamped_1x: Vec<f32>,
    cond_1x: f64,
    prepared_ref: Option<register::PreparedReference>,
    tile_flow_ref: Option<TileFlowRef>,
}

impl AlignmentRef {
    /// Precompute reference-frame registration and tile-flow state once per
    /// burst for `mode`.
    pub fn new(
        mode: AlignmentMode,
        ref_bin: &BinnedPlane,
        raw_width: usize,
        raw_height: usize,
        noise: &NoiseModel,
        gains: [f32; 3],
        tile_size: usize,
    ) -> Self {
        let mut r = Self::global_only(mode, ref_bin, raw_width, raw_height, tile_size);
        r.init_tile_flow(ref_bin, noise, gains);
        r
    }

    /// Precompute global reference-frame registration state only (deferring
    /// `TileFlowRef` construction until handheld motion is confirmed via
    /// [`Self::init_tile_flow`]). Keeps `mode`'s exact `finest_level` intact.
    pub fn global_only(
        mode: AlignmentMode,
        ref_bin: &BinnedPlane,
        raw_width: usize,
        raw_height: usize,
        tile_size: usize,
    ) -> Self {
        if mode == AlignmentMode::None {
            return Self {
                mode,
                raw_width,
                raw_height,
                tile_size,
                finest_level: 0,
                allow_homography: false,
                ref_clamped_1x: Vec::new(),
                cond_1x: 1.0,
                prepared_ref: None,
                tile_flow_ref: None,
            };
        }

        let (bw, bh) = (ref_bin.width, ref_bin.height);
        // On large real-camera binned planes (>= 1200 px wide, i.e. >= ~12 MP),
        // stop global pre-alignment at pyramid level 1 (~4x faster, ~0.1 px
        // accuracy) since TileFlow immediately refines locally to < 0.02 px.
        let finest_level = match mode {
            AlignmentMode::None | AlignmentMode::Global => 0,
            AlignmentMode::TileFlow => usize::from(bw >= 1200),
        };

        let (ref_clamped_1x, cond_1x, prepared_ref) = if bw >= 8 && bh >= 8 {
            let clamped: Vec<f32> = ref_bin
                .luma
                .par_iter()
                .map(|&v| {
                    if v.is_finite() {
                        v.clamp(LOW, KNEE)
                    } else {
                        KNEE
                    }
                })
                .collect();
            let cond = adaptive_condition(&clamped, bw, bh);
            let (trans_opts, _) = global_options(finest_level);
            let prep = register::prepare_reference(&clamped, bw, bh, &trans_opts).ok();
            (clamped, cond, prep)
        } else {
            (Vec::new(), 1.0, None)
        };

        Self {
            mode,
            raw_width,
            raw_height,
            tile_size,
            finest_level,
            allow_homography: false,
            ref_clamped_1x,
            cond_1x,
            prepared_ref,
            tile_flow_ref: None,
        }
    }

    /// Lazily build the reference-frame [`TileFlowRef`] when `mode == TileFlow`.
    pub fn init_tile_flow(&mut self, ref_bin: &BinnedPlane, noise: &NoiseModel, gains: [f32; 3]) {
        if self.mode == AlignmentMode::TileFlow && self.tile_flow_ref.is_none() {
            let params = TileFlowParams {
                tile_size: self.tile_size,
                ..TileFlowParams::default()
            };
            self.tile_flow_ref = TileFlowRef::new(ref_bin, noise, gains, params);
        }
    }

    /// Enable or disable adaptive 8-DOF perspective (homography) global
    /// alignment on large handheld pans (`corner_motion >= 12 px`).
    pub fn with_homography(mut self, allow: bool) -> Self {
        self.allow_homography = allow;
        self
    }

    /// Cached reference-frame tile-flow state, when `mode == AlignmentMode::TileFlow`.
    pub fn tile_flow_ref(&self) -> Option<&TileFlowRef> {
        self.tile_flow_ref.as_ref()
    }
}

/// Fit global and optional local tile alignment using precomputed reference
/// state from [`AlignmentRef::new`].
pub fn fit_alignment_with_ref(
    cached: &AlignmentRef,
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    exposure: f64,
    noise: &NoiseModel,
    gains: [f32; 3],
) -> FrameAlignment {
    match cached.mode {
        AlignmentMode::None => FrameAlignment::identity(),
        AlignmentMode::Global => fit_global_with_ref(cached, ref_bin, alt_bin, exposure),
        AlignmentMode::TileFlow => {
            let mut global = fit_global_with_ref(cached, ref_bin, alt_bin, exposure);
            let params = TileFlowParams {
                tile_size: cached.tile_size,
                ..TileFlowParams::default()
            };
            global.tile_flow = if let Some(tf_ref) = &cached.tile_flow_ref {
                estimate_tile_flow_with_ref_optional_homography(
                    tf_ref,
                    ref_bin,
                    alt_bin,
                    &global.global,
                    global.homography.as_ref(),
                    exposure,
                    noise,
                    gains,
                    params,
                )
            } else {
                estimate_tile_flow_optional_homography(
                    ref_bin,
                    alt_bin,
                    &global.global,
                    global.homography.as_ref(),
                    exposure,
                    noise,
                    gains,
                    params,
                )
            };
            global
        }
    }
}

/// Fit global and optional local tile alignment according to `mode`.
#[allow(clippy::too_many_arguments)]
pub fn fit_alignment(
    mode: AlignmentMode,
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    raw_width: usize,
    raw_height: usize,
    exposure: f64,
    noise: &NoiseModel,
    gains: [f32; 3],
    tile_size: usize,
) -> FrameAlignment {
    match mode {
        AlignmentMode::None => FrameAlignment::identity(),
        AlignmentMode::Global => {
            fit_global_binned_with_finest(ref_bin, alt_bin, raw_width, raw_height, exposure, 0)
        }
        AlignmentMode::TileFlow => {
            // On large real-camera binned planes (>= 1200 px wide, i.e. >= ~12 MP),
            // stop global pre-alignment at pyramid level 1 (~4x faster, ~0.1 px
            // accuracy) since TileFlow immediately refines locally to < 0.02 px.
            let finest_level = usize::from(ref_bin.width >= 1200);
            let mut global = fit_global_binned_with_finest(
                ref_bin,
                alt_bin,
                raw_width,
                raw_height,
                exposure,
                finest_level,
            );
            let params = TileFlowParams {
                tile_size,
                ..TileFlowParams::default()
            };
            global.tile_flow = estimate_tile_flow_optional_homography(
                ref_bin,
                alt_bin,
                &global.global,
                global.homography.as_ref(),
                exposure,
                noise,
                gains,
                params,
            );
            global
        }
    }
}

/// Exposure-normalized clamped luminance planes on the binned grid, matching
/// [`crate::merge::fit_planes`] so clips move with the scene rather than with
/// exposure. Guards wide (> 6.1 EV) brackets so `lo <= hi` always holds.
pub fn fit_luma_planes(ref_luma: &[f32], alt_luma: &[f32], exposure: f64) -> (Vec<f32>, Vec<f32>) {
    let e = exposure.max(1e-6) as f32;
    let hi = KNEE * (1.0 / e).min(1.0);
    let lo = (LOW * (1.0 / e).max(1.0)).min(hi * 0.5);
    let hold = |v: f32| if v.is_finite() { v.clamp(lo, hi) } else { hi };
    let a = ref_luma.par_iter().map(|&v| hold(v)).collect();
    let b = alt_luma.par_iter().map(|&v| hold(v / e)).collect();
    (a, b)
}

/// Re-measure exposure ratio `alt / ref` on globally aligned binned proxy
/// planes so handheld drift/rotation never biases the median ratio.
pub fn refine_exposure_binned_aligned(
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    global_raw: &Transform,
) -> Option<crate::merge::Measured> {
    let (bw, bh) = (ref_bin.width, ref_bin.height);
    if (bw, bh) != (alt_bin.width, alt_bin.height) || bw < 4 || bh < 4 {
        return None;
    }
    let t_bin = super::prepare::raw_to_bin_transform(global_raw, ref_bin.bin);
    let n = bw * bh;
    let stride = if n > 200_000 { 5 } else { 1 };
    let min_samples = crate::merge::MIN_SAMPLES.min(n / 8).max(32);
    let max_x = (bw - 1) as f64;
    let max_y = (bh - 1) as f64;
    let mut ratios: Vec<f32> = (0..n)
        .into_par_iter()
        .step_by(stride)
        .filter_map(|i| {
            if ref_bin.clipped[i] {
                return None;
            }
            let x = (i % bw) as f64;
            let y = (i / bw) as f64;
            let (ux, uy) = t_bin.apply(x, y);
            if ux < 0.0 || uy < 0.0 || ux > max_x || uy > max_y {
                return None;
            }
            let ax = ux.round() as usize;
            let ay = uy.round() as usize;
            let j = ay * bw + ax;
            if alt_bin.clipped[j] {
                return None;
            }
            let a = merge::luma(&ref_bin.rgb[i * 3..i * 3 + 3]);
            let b = merge::luma(&alt_bin.rgb[j * 3..j * 3 + 3]);
            (a > LOW && b > LOW && a < KNEE && b < KNEE).then(|| b / a)
        })
        .collect();
    if ratios.len() < min_samples {
        return None;
    }
    let mid = ratios.len() / 2;
    ratios.select_nth_unstable_by(mid, f32::total_cmp);
    let ratio = f64::from(ratios[mid]);
    (ratio.is_finite() && ratio > 0.0).then_some(crate::merge::Measured {
        ratio,
        samples: ratios.len(),
    })
}

/// Fit a global similarity transform between two binned luminance planes and
/// return it in full raw pixel-center coordinates (`ref_raw -> alt_raw`).
///
/// Unlike tripod HDR (which ignores moves under `0.1 px`), burst alignment
/// keeps sub-pixel shifts so multi-frame super-resolution and sub-pixel
/// merging benefit from tiny handheld motion.
pub fn fit_global_binned(
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    raw_width: usize,
    raw_height: usize,
    exposure: f64,
) -> FrameAlignment {
    fit_global_binned_with_finest(ref_bin, alt_bin, raw_width, raw_height, exposure, 0)
}

fn global_options(finest_level: usize) -> (register::Options, register::Options) {
    let trans_opts = register::Options {
        model: Model::Translation,
        epsilon: 0.002,
        max_iterations: 40,
        finest_level,
        ..Default::default()
    };
    let sim_opts = register::Options {
        model: Model::Similarity,
        ..trans_opts
    };
    (trans_opts, sim_opts)
}

/// Maximum total raw-pixel displacement considered a candidate for snapping a
/// static tripod frame back to identity in temporal RGB modes.
pub const STILL_MAX_DISP_PX: f64 = 0.25;

/// Unconditional sub-pixel deadband for temporal RGB tripod snapping, matching
/// [`crate::merge::MOVED`].
const STILL_DEADBAND_PX: f64 = merge::MOVED;

/// Minimum post-warp-to-unwarped MSE ratio (`after^2 / before^2`) required to
/// treat a tiny `< STILL_MAX_DISP_PX` fit as noise-driven jitter rather than
/// real camera motion. Set to `0.96` so Lanczos-3 noise attenuation (~1–2.5%
/// variance drop at `<= 0.125` binned px) never fools the check into warping a
/// static noisy tripod frame.
const STILL_ERROR_RATIO: f64 = 0.96;

/// Non-mutating check for whether `alignment` indicates a camera locked on a
/// tripod relative to the reference frame (`accepted`, no homography, total
/// displacement `< STILL_MAX_DISP_PX`, and either `<= STILL_DEADBAND_PX` or
/// `Lanczos3` warping fails to lower MSE by at least `1 - STILL_ERROR_RATIO`).
///
/// Unlike [`snap_still_alignment_to_identity`], this returns `true` if
/// `alignment` is already accepted identity and returns `false` if global
/// alignment did not hold (`!alignment.accepted`), so a failed fit on a wild
/// handheld frame is never misclassified as tripod-locked.
pub fn is_frame_still_tripod(
    alignment: &FrameAlignment,
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    exposure: f64,
    raw_width: usize,
    raw_height: usize,
) -> bool {
    if !alignment.accepted || alignment.homography.is_some() {
        return false;
    }
    if alignment.is_identity() {
        return true;
    }
    is_small_noise_jitter(alignment, ref_bin, alt_bin, exposure, raw_width, raw_height)
}

/// Snap a tiny, noise-driven alignment back to exact identity for **temporal
/// RGB burst modes only** (`Mean`, `Max`, `RemoveMovers`).
///
/// Must **never** be called for [`super::FusionMode::KernelSplat`] or
/// [`super::FusionMode::TileWiener`], where sub-pixel handheld jitter is
/// essential for Bayer moiré suppression and multi-frame super-resolution.
///
/// Returns `true` if `alignment` was snapped to identity, allowing callers to
/// skip `Lanczos3` resampling and preserve bit-exact tripod sharpness.
pub fn snap_still_alignment_to_identity(
    alignment: &mut FrameAlignment,
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    exposure: f64,
    raw_width: usize,
    raw_height: usize,
) -> bool {
    if alignment.is_identity() || alignment.homography.is_some() {
        return false;
    }
    let snap = is_small_noise_jitter(alignment, ref_bin, alt_bin, exposure, raw_width, raw_height);
    if snap {
        alignment.global = Transform::IDENTITY;
        alignment.homography = None;
        alignment.tile_flow = None;
        alignment.corner_motion = 0.0;
    }
    snap
}

fn is_small_noise_jitter(
    alignment: &FrameAlignment,
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    exposure: f64,
    raw_width: usize,
    raw_height: usize,
) -> bool {
    if !alignment.corner_motion.is_finite() || alignment.corner_motion >= STILL_MAX_DISP_PX {
        return false;
    }

    let mut max_disp = alignment.corner_motion;
    if let Some(tf) = &alignment.tile_flow {
        if raw_width > 0 && raw_height > 0 {
            let max_x = (raw_width - 1) as f64;
            let max_y = (raw_height - 1) as f64;
            for &(cx, cy) in &[(0.0, 0.0), (max_x, 0.0), (0.0, max_y), (max_x, max_y)] {
                let (qx, qy) = alignment.map_raw(cx, cy);
                let d = (qx - cx).hypot(qy - cy);
                if !d.is_finite() {
                    return false;
                }
                max_disp = max_disp.max(d);
            }
        }
        for gy in 0..tf.gh {
            let py = tf.origin_y + gy as f64 * tf.step;
            for gx in 0..tf.gw {
                let px = tf.origin_x + gx as f64 * tf.step;
                let (qx, qy) = alignment.map_raw(px, py);
                let d = (qx - px).hypot(qy - py);
                if !d.is_finite() {
                    return false;
                }
                max_disp = max_disp.max(d);
            }
        }
        if max_disp >= STILL_MAX_DISP_PX {
            return false;
        }
    }

    if max_disp <= STILL_DEADBAND_PX {
        return true;
    }
    let (bw, bh) = (ref_bin.width, ref_bin.height);
    if (bw, bh) != (alt_bin.width, alt_bin.height) || bw < 8 || bh < 8 {
        return false;
    }
    let (a, b) = fit_luma_planes(&ref_bin.luma, &alt_bin.luma, exposure);
    let before = merge::residual(&a, &b);
    if !before.is_finite() || before <= 1e-6 {
        return true;
    }
    let warped = if alignment.tile_flow.is_none() {
        let t_bin = super::prepare::raw_to_bin_transform(&alignment.global, ref_bin.bin);
        register::warp_plane(
            &b,
            bw,
            bh,
            bw,
            bh,
            &t_bin,
            Edge::Fill(f32::NAN),
            Kernel::Lanczos3,
        )
    } else {
        warp_luma_binned_lanczos3(&b, bw, bh, ref_bin.bin, alignment)
    };
    let after = merge::residual(&a, &warped);
    !after.is_finite() || (after * after) >= STILL_ERROR_RATIO * (before * before)
}

fn warp_luma_binned_lanczos3(
    src: &[f32],
    bw: usize,
    bh: usize,
    bin: usize,
    alignment: &FrameAlignment,
) -> Vec<f32> {
    let mut out = vec![f32::NAN; bw * bh];
    let max_x = (bw - 1) as f64;
    let max_y = (bh - 1) as f64;
    let bin_f = bin as f64;
    let inv_bin = 1.0 / bin_f;
    let raw_half = (bin.saturating_sub(1)) as f64 * 0.5;
    let w_i = bw as isize;
    let h_i = bh as isize;

    out.par_chunks_mut(bw).enumerate().for_each(|(by, row)| {
        let py = by as f64 * bin_f + raw_half;
        for (bx, dst) in row.iter_mut().enumerate() {
            let px = bx as f64 * bin_f + raw_half;
            let (qx, qy) = alignment.map_raw(px, py);
            let u = (qx - raw_half) * inv_bin;
            let v = (qy - raw_half) * inv_bin;
            if !(u >= 0.0 && v >= 0.0 && u <= max_x && v <= max_y) {
                continue;
            }
            let x0 = u.floor() as isize;
            let y0 = v.floor() as isize;
            let wx = normalized_taps(Kernel::Lanczos3, u - x0 as f64);
            let wy = normalized_taps(Kernel::Lanczos3, v - y0 as f64);
            let mut acc = 0.0f32;
            for (ky, &wy_k) in wy.iter().enumerate() {
                let sy = (y0 + ky as isize - 2).clamp(0, h_i - 1) as usize;
                let base = sy * bw;
                let mut rx = 0.0f32;
                for (kx, &wx_k) in wx.iter().enumerate() {
                    let sx = (x0 + kx as isize - 2).clamp(0, w_i - 1) as usize;
                    rx += src[base + sx] * wx_k;
                }
                acc += rx * wy_k;
            }
            *dst = acc;
        }
    });
    out
}

/// Fit global alignment alone using precomputed reference state from
/// [`AlignmentRef::new`]. Callers running GPU `TileFlow` use this to fit the
/// global pre-alignment while keeping [`AlignmentRef`]'s `TileFlow`
/// `finest_level` setting intact.
pub fn fit_global_with_ref(
    cached: &AlignmentRef,
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    exposure: f64,
) -> FrameAlignment {
    let (bw, bh) = (ref_bin.width, ref_bin.height);
    if (bw, bh) != (alt_bin.width, alt_bin.height) || bw < 8 || bh < 8 {
        return FrameAlignment::identity();
    }
    if (exposure - 1.0).abs() < 1e-4
        && let Some(prepared_ref) = &cached.prepared_ref
        && prepared_ref.width() == bw
        && prepared_ref.height() == bh
        && cached.ref_clamped_1x.len() == bw * bh
    {
        let e = exposure.max(1e-6) as f32;
        let hi = KNEE * (1.0 / e).min(1.0);
        let lo = (LOW * (1.0 / e).max(1.0)).min(hi * 0.5);
        let b: Vec<f32> = alt_bin
            .luma
            .par_iter()
            .map(|&v| {
                let s = v / e;
                if s.is_finite() { s.clamp(lo, hi) } else { hi }
            })
            .collect();
        return fit_global_from_prepared(
            prepared_ref,
            &cached.ref_clamped_1x,
            &b,
            bw,
            bh,
            ref_bin.bin,
            cached.raw_width,
            cached.raw_height,
            cached.cond_1x,
            cached.finest_level,
            cached.allow_homography,
        );
    }

    fit_global_binned_with_options(
        ref_bin,
        alt_bin,
        cached.raw_width,
        cached.raw_height,
        exposure,
        cached.finest_level,
        cached.allow_homography,
    )
}

fn fit_global_binned_with_finest(
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    raw_width: usize,
    raw_height: usize,
    exposure: f64,
    finest_level: usize,
) -> FrameAlignment {
    fit_global_binned_with_options(
        ref_bin,
        alt_bin,
        raw_width,
        raw_height,
        exposure,
        finest_level,
        false,
    )
}

fn fit_global_binned_with_options(
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    raw_width: usize,
    raw_height: usize,
    exposure: f64,
    finest_level: usize,
    allow_homography: bool,
) -> FrameAlignment {
    let (bw, bh) = (ref_bin.width, ref_bin.height);
    if (bw, bh) != (alt_bin.width, alt_bin.height) || bw < 8 || bh < 8 {
        return FrameAlignment::identity();
    }
    let (a, b) = fit_luma_planes(&ref_bin.luma, &alt_bin.luma, exposure);
    let (trans_opts, _) = global_options(finest_level);
    let Ok(prepared_ref) = register::prepare_reference(&a, bw, bh, &trans_opts) else {
        log::debug!("burst align: global fit failed; keeping identity");
        return FrameAlignment {
            accepted: false,
            ..FrameAlignment::identity()
        };
    };
    let cond = adaptive_condition(&a, bw, bh);
    fit_global_from_prepared(
        &prepared_ref,
        &a,
        &b,
        bw,
        bh,
        ref_bin.bin,
        raw_width,
        raw_height,
        cond,
        finest_level,
        allow_homography,
    )
}

/// Maximum dimension (in pixels) used when extracting keypoints during the
/// RANSAC global alignment fallback so feature extraction stays fast (< 0.3s)
/// on large sensors.
const RANSAC_MAX_DIM: usize = 960;
/// Minimum consensus inliers required to accept a RANSAC similarity seed.
const RANSAC_MIN_INLIERS: usize = 6;
/// Number of 2-point RANSAC trials for similarity estimation.
const RANSAC_SIM_ITERATIONS: usize = 1500;
/// Number of 4-point RANSAC trials for optional homography seeding.
const RANSAC_HOMOG_ITERATIONS: usize = 1500;
/// Coarse rotation angles (degrees) searched only if 0-degree keypoint
/// matching does not already produce a strong consensus, allowing axis-aligned
/// Harris patch descriptors to lock onto large handheld rolls up to ~40 deg.
const RANSAC_TRIAL_ANGLES_DEG: [f64; 6] = [12.0, -12.0, 24.0, -24.0, 36.0, -36.0];

struct GlobalCandidate {
    transform: Transform,
    residual: f32,
    after: f64,
    corner_motion: f64,
    believable: bool,
    converged: bool,
    aligned: bool,
}

#[allow(clippy::too_many_arguments)]
fn fit_global_from_prepared(
    prepared_ref: &register::PreparedReference,
    a: &[f32],
    b: &[f32],
    bw: usize,
    bh: usize,
    bin: usize,
    raw_width: usize,
    raw_height: usize,
    cond: f64,
    finest_level: usize,
    allow_homography: bool,
) -> FrameAlignment {
    // 1. Fast pyramidal IC-LK path first (zero overhead on normal bursts).
    // Fit pure translation first, then try refining to a similarity transform
    // on the same precomputed pyramids. Keeping translation unless similarity
    // meaningfully lowers the standardized residual prevents scale/rotation
    // drift on radially or periodically symmetric targets while still capturing
    // genuine handheld roll and focus breathing.
    let (trans_opts, sim_opts) = global_options(finest_level);
    let ic_lk_fit = match register::fit_pair_with_reference(prepared_ref, b, &trans_opts, &sim_opts)
    {
        Ok((tf, Some(sf))) => {
            let s = sf.transform.scale();
            let ang = sf.transform.rotation().abs();
            let sim_sane = (0.92..=1.08).contains(&s) && ang <= 0.25;
            Some(if sim_sane && sf.residual < tf.residual * 0.985 {
                sf
            } else {
                tf
            })
        }
        Ok((tf, None)) => Some(tf),
        Err(_) => None,
    };

    let before = merge::residual(a, b);
    let eval_candidate = |t_bin: Transform, fit_residual: f32, converged: bool, aligned: bool| {
        let raw_t = bin_to_raw_transform(&t_bin, bin);
        let corner_motion = raw_t.corner_distance(&Transform::IDENTITY, raw_width, raw_height);
        let warped = register::warp_plane(
            b,
            bw,
            bh,
            bw,
            bh,
            &t_bin,
            Edge::Fill(f32::NAN),
            Kernel::Bilinear,
        );
        let after = merge::residual(a, &warped);
        let believable = if corner_motion > 1.5 {
            cond >= merge::MIN_CONDITION && after.is_finite() && after <= before * 0.995
        } else {
            cond >= merge::MIN_CONDITION * 0.5 && after.is_finite() && after <= before * 1.005
        };
        GlobalCandidate {
            transform: t_bin,
            residual: if fit_residual.is_finite() {
                fit_residual
            } else {
                after as f32
            },
            after,
            corner_motion,
            believable,
            converged,
            aligned,
        }
    };

    let mut best =
        ic_lk_fit.map(|f| eval_candidate(f.transform, f.residual, f.converged, f.aligned()));

    // 2. Keypoint + RANSAC global alignment fallback: only runs when IC-LK
    // failed, did not converge, was rejected as unbelievable, failed to lower
    // the residual meaningfully (after > before * 0.98), or settled in a high-
    // residual wrong local valley.
    let should_try_ransac = cond >= merge::MIN_CONDITION * 0.5
        && match &best {
            None => true,
            Some(c) => {
                !c.converged
                    || !c.believable
                    || (before.is_finite()
                        && before > 1e-3
                        && !c.aligned
                        && ((c.after > before * 0.98
                            && !(c.corner_motion < 1.0 && c.residual <= 0.20))
                            || c.residual > 0.45
                            || (c.residual > 0.35 && c.after > before * 0.70)))
            }
        };

    let mut used_ransac = false;
    let mut ransac_homography_seed: Option<Homography> = None;
    if should_try_ransac
        && let Some((seed_t, seed_h)) = ransac_global_seed(a, b, bw, bh, before, allow_homography)
    {
        ransac_homography_seed = seed_h;
        let polish_opts = register::Options {
            model: Model::Similarity,
            max_levels: finest_level + if bw.max(bh) > RANSAC_MAX_DIM { 3 } else { 2 },
            epsilon: 0.002,
            max_iterations: 40,
            finest_level,
            min_overlap: 0.15,
            ..Default::default()
        };
        let seed_cand = eval_candidate(seed_t, f32::INFINITY, true, false);
        let cand = match register::fit_from(a, b, bw, bh, &polish_opts, &seed_t) {
            Ok(pf) if is_ransac_similarity_sane(&pf.transform) => {
                let pc = eval_candidate(pf.transform, pf.residual, pf.converged, pf.aligned());
                if pc.after <= seed_cand.after {
                    pc
                } else {
                    seed_cand
                }
            }
            _ => seed_cand,
        };

        let better_than_ic_lk = match &best {
            None => true,
            Some(prev) => !prev.believable || cand.after < prev.after,
        };
        if cand.believable && cand.after < before * 0.98 && better_than_ic_lk {
            log::debug!(
                "burst align: RANSAC fallback recovered {:.2} px move (res {:.4} vs before \
                 {:.4})",
                cand.corner_motion,
                cand.after,
                before
            );
            best = Some(cand);
            used_ransac = true;
        }
    }

    let Some(chosen) = best else {
        log::debug!("burst align: global fit failed; keeping identity");
        return FrameAlignment {
            accepted: false,
            ..FrameAlignment::identity()
        };
    };

    if !chosen.believable {
        // When a well-conditioned scene already matches tightly at identity
        // (`before <= 0.12` EV RMS) and IC-LK converged to a tiny sub-quarter-
        // pixel noise jitter whose bilinear warp slightly raises the residual
        // above identity, identity itself IS the verified optimum (rock-solid
        // tripod frame), not a failed handheld alignment.
        if cond >= merge::MIN_CONDITION * 0.5
            && chosen.converged
            && chosen.corner_motion <= STILL_MAX_DISP_PX
            && before.is_finite()
            && before <= 0.12
        {
            return FrameAlignment {
                global: Transform::IDENTITY,
                homography: None,
                tile_flow: None,
                corner_motion: 0.0,
                residual: before as f32,
                accepted: true,
            };
        }
        log::debug!(
            "burst align: rejected global move {:.3} px (cond {cond:.3}, res {:.4} vs \
             {before:.4})",
            chosen.corner_motion,
            chosen.after
        );
        return FrameAlignment {
            global: Transform::IDENTITY,
            homography: None,
            tile_flow: None,
            corner_motion: 0.0,
            residual: chosen.residual,
            accepted: false,
        };
    }

    let raw_t = bin_to_raw_transform(&chosen.transform, bin);
    let corner_motion = chosen.corner_motion;
    let after = chosen.after;

    // 3. Adaptive 8-DOF homography upgrade on large handheld pans (>= 12 raw px):
    // captures lens yaw/pitch keystone distortion that 4-DOF similarity cannot.
    // Standard capture: depths in 0.5..=2.0, corner delta <= 30 raw px, residual
    // drops >= 1.5%. Wider ultra-wide (14-24 mm) capture: strictly well-
    // conditioned depths in 0.6..=1.65, corner delta <= 80 raw px, residual
    // drops >= 3%.
    let mut homography = None;
    let mut final_corner_motion = corner_motion;
    let mut final_residual = chosen.residual;
    let mut best_after_h = after;
    if allow_homography && corner_motion >= 12.0 {
        let homog_opts = register::Options {
            model: Model::Homography,
            epsilon: 0.002,
            max_iterations: 30,
            finest_level,
            min_overlap: if used_ransac { 0.15 } else { 0.25 },
            ..Default::default()
        };
        let bin_corners = [
            (0.0, 0.0),
            ((bw - 1) as f64, 0.0),
            (0.0, (bh - 1) as f64),
            ((bw - 1) as f64, (bh - 1) as f64),
        ];
        let raw_corners = [
            (0.0, 0.0),
            (raw_width.saturating_sub(1) as f64, 0.0),
            (0.0, raw_height.saturating_sub(1) as f64),
            (
                raw_width.saturating_sub(1) as f64,
                raw_height.saturating_sub(1) as f64,
            ),
        ];
        let mut seeds = Vec::with_capacity(2);
        seeds.push(Homography::from(chosen.transform));
        if let Some(h_seed) = ransac_homography_seed {
            seeds.push(h_seed);
        }

        for init_h in seeds {
            let Ok(h_fit) =
                register::fit_homography_with_reference(prepared_ref, b, &homog_opts, &init_h)
            else {
                continue;
            };
            let h_bin = h_fit.transform;
            let depths_ok = bin_corners.iter().all(|&(cx, cy)| {
                let d = h_bin.depth(cx, cy);
                d.is_finite() && (0.5..=2.0).contains(&d)
            });
            if !depths_ok {
                continue;
            }
            let strict_depths_ok = bin_corners.iter().all(|&(cx, cy)| {
                let d = h_bin.depth(cx, cy);
                d.is_finite() && (0.6..=1.65).contains(&d)
            });
            let h_raw = bin_to_raw_homography(&h_bin, bin);
            let max_delta_vs_sim = raw_corners
                .iter()
                .map(|&(cx, cy)| {
                    let (sx, sy) = raw_t.apply(cx, cy);
                    let (hx, hy) = h_raw.apply(cx, cy);
                    (hx - sx).hypot(hy - sy)
                })
                .fold(0.0f64, f64::max);
            if !max_delta_vs_sim.is_finite() || max_delta_vs_sim > 80.0 {
                continue;
            }
            if max_delta_vs_sim > 30.0 && !strict_depths_ok {
                continue;
            }
            let warped_h = register::warp_plane_homography(
                b,
                bw,
                bh,
                bw,
                bh,
                &h_bin,
                Edge::Fill(f32::NAN),
                Kernel::Bilinear,
            );
            let after_h = merge::residual(a, &warped_h);
            let accepted_h = after_h.is_finite()
                && ((max_delta_vs_sim <= 30.0 && after_h < after * 0.985)
                    || (strict_depths_ok && max_delta_vs_sim <= 80.0 && after_h < after * 0.97));
            if accepted_h && after_h < best_after_h {
                let h_motion = raw_corners
                    .iter()
                    .map(|&(cx, cy)| {
                        let (hx, hy) = h_raw.apply(cx, cy);
                        (hx - cx).hypot(hy - cy)
                    })
                    .fold(0.0f64, f64::max);
                log::debug!(
                    "burst align: accepted 8-DOF homography (res {after_h:.4} vs sim \
                     {after:.4}, corner delta {max_delta_vs_sim:.2} px)"
                );
                homography = Some(h_raw);
                final_corner_motion = h_motion;
                final_residual = h_fit.residual;
                best_after_h = after_h;
            }
        }
    }

    FrameAlignment {
        global: raw_t,
        homography,
        tile_flow: None,
        corner_motion: final_corner_motion,
        residual: final_residual,
        accepted: true,
    }
}

fn is_ransac_similarity_sane(t: &Transform) -> bool {
    let s = t.scale();
    let ang = t.rotation().abs();
    t.m.iter().all(|v| v.is_finite())
        && s.is_finite()
        && ang.is_finite()
        && (0.85..=1.18).contains(&s)
        && ang <= 0.85
}

/// Build a downsampled log2-luminance plane for keypoint extraction so
/// multiplicative exposure differences become additive offsets canceled by
/// normalized patch descriptors.
fn build_log_feature_plane(
    plane: &[f32],
    width: usize,
    height: usize,
    ds: usize,
) -> (Vec<f32>, usize, usize) {
    let (fw, fh) = (width / ds, height / ds);
    if ds == 1 {
        let out = plane
            .par_iter()
            .map(|&v| {
                if v.is_finite() {
                    v.max(1e-6).log2()
                } else {
                    f32::NAN
                }
            })
            .collect();
        return (out, fw, fh);
    }
    let inv = 1.0 / (ds * ds) as f32;
    let out = (0..fw * fh)
        .into_par_iter()
        .map(|i| {
            let (x0, y0) = ((i % fw) * ds, (i / fw) * ds);
            let mut sum = 0.0f32;
            for dy in 0..ds {
                let row = &plane[(y0 + dy) * width + x0..(y0 + dy) * width + x0 + ds];
                for &v in row {
                    if !v.is_finite() {
                        return f32::NAN;
                    }
                    sum += v;
                }
            }
            (sum * inv).max(1e-6).log2()
        })
        .collect();
    (out, fw, fh)
}

fn fit_similarity_2pt(
    p1: (f64, f64),
    p2: (f64, f64),
    q1: (f64, f64),
    q2: (f64, f64),
) -> Option<Transform> {
    let dx = p2.0 - p1.0;
    let dy = p2.1 - p1.1;
    let denom = dx * dx + dy * dy;
    if denom < 16.0 {
        return None;
    }
    let du = q2.0 - q1.0;
    let dv = q2.1 - q1.1;
    let a = (dx * du + dy * dv) / denom;
    let b = (dx * dv - dy * du) / denom;
    let tx = q1.0 - (a * p1.0 - b * p1.1);
    let ty = q1.1 - (b * p1.0 + a * p1.1);
    let t = Transform {
        m: [a, -b, tx, b, a, ty],
    };
    is_ransac_similarity_sane(&t).then_some(t)
}

fn fit_similarity_lsq(
    src: &[(f64, f64)],
    dst: &[(f64, f64)],
    indices: &[usize],
) -> Option<Transform> {
    if indices.len() < 2 {
        return None;
    }
    let inv_n = 1.0 / indices.len() as f64;
    let (mut mx, mut my, mut mu, mut mv) = (0.0, 0.0, 0.0, 0.0);
    for &i in indices {
        mx += src[i].0;
        my += src[i].1;
        mu += dst[i].0;
        mv += dst[i].1;
    }
    mx *= inv_n;
    my *= inv_n;
    mu *= inv_n;
    mv *= inv_n;

    let (mut denom, mut num_a, mut num_b) = (0.0, 0.0, 0.0);
    for &i in indices {
        let dx = src[i].0 - mx;
        let dy = src[i].1 - my;
        let du = dst[i].0 - mu;
        let dv = dst[i].1 - mv;
        denom += dx * dx + dy * dy;
        num_a += dx * du + dy * dv;
        num_b += dx * dv - dy * du;
    }
    if denom < 16.0 {
        return None;
    }
    let a = num_a / denom;
    let b = num_b / denom;
    let tx = mu - (a * mx - b * my);
    let ty = mv - (b * mx + a * my);
    let t = Transform {
        m: [a, -b, tx, b, a, ty],
    };
    is_ransac_similarity_sane(&t).then_some(t)
}

/// Deterministic 2-point RANSAC for a 4-DOF similarity transform (`src -> dst`),
/// followed by iterated least-squares refitting over all inliers.
fn ransac_similarity(
    src: &[(f64, f64)],
    dst: &[(f64, f64)],
    iterations: usize,
    threshold: f64,
) -> Option<(Transform, Vec<usize>)> {
    let n = src.len();
    if n < RANSAC_MIN_INLIERS || dst.len() != n {
        return None;
    }
    let thr2 = threshold * threshold;
    let count_inliers = |t: &Transform| -> (usize, f64) {
        let mut count = 0usize;
        let mut sse = 0.0f64;
        for i in 0..n {
            let (u, v) = t.apply(src[i].0, src[i].1);
            let d2 = (u - dst[i].0).powi(2) + (v - dst[i].1).powi(2);
            if d2 < thr2 {
                count += 1;
                sse += d2;
            }
        }
        (count, sse)
    };
    let collect_inliers = |t: &Transform| -> Vec<usize> {
        (0..n)
            .filter(|&i| {
                let (u, v) = t.apply(src[i].0, src[i].1);
                (u - dst[i].0).powi(2) + (v - dst[i].1).powi(2) < thr2
            })
            .collect()
    };

    let mut best_t: Option<Transform> = None;
    let mut best_count = 0usize;
    let mut best_sse = f64::INFINITY;

    let mut consider = |i: usize, j: usize| {
        if let Some(t) = fit_similarity_2pt(src[i], src[j], dst[i], dst[j]) {
            let (c, sse) = count_inliers(&t);
            if c > best_count || (c == best_count && sse < best_sse) {
                best_count = c;
                best_sse = sse;
                best_t = Some(t);
            }
        }
    };

    if n * (n - 1) / 2 <= iterations {
        for i in 0..n {
            for j in i + 1..n {
                consider(i, j);
            }
        }
    } else {
        for it in 0..iterations {
            let mut s =
                0x9E37_79B9_7F4A_7C15u64 ^ (it as u64 + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let mut next = || {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                (s % n as u64) as usize
            };
            let i = next();
            let mut j = next();
            if j == i {
                j = (i + 1) % n;
            }
            consider(i, j);
        }
    }

    let mut t = best_t?;
    let mut inliers = collect_inliers(&t);
    for _ in 0..2 {
        let Some(refit) = fit_similarity_lsq(src, dst, &inliers) else {
            break;
        };
        let again = collect_inliers(&refit);
        if again.len() < inliers.len() {
            break;
        }
        t = refit;
        inliers = again;
    }
    (inliers.len() >= RANSAC_MIN_INLIERS).then_some((t, inliers))
}

/// Extract Harris keypoints on log-luminance planes via [`crate::merge::features`],
/// match descriptors, and run RANSAC to produce an initial similarity seed (and
/// optional homography seed when `allow_homography` is true) in binned
/// pixel-center coordinates.
fn ransac_global_seed(
    a: &[f32],
    b: &[f32],
    bw: usize,
    bh: usize,
    before: f64,
    allow_homography: bool,
) -> Option<(Transform, Option<Homography>)> {
    let ds = bw.max(bh).div_ceil(RANSAC_MAX_DIM).max(1);
    let (log_a, fw, fh) = build_log_feature_plane(a, bw, bh, ds);
    if fw <= 44 || fh <= 44 {
        return None;
    }
    let (log_b, _, _) = build_log_feature_plane(b, bw, bh, ds);
    let corners = if fw.min(fh) <= 320 {
        features::Corners {
            grid: 8,
            per_cell: 12,
        }
    } else {
        features::Corners {
            grid: 12,
            per_cell: 6,
        }
    };
    let ka = features::keypoints(&log_a, fw, fh, &corners);
    if ka.len() < RANSAC_MIN_INLIERS {
        return None;
    }

    let ds_f = ds as f64;
    let threshold = 2.5 * ds_f;
    let (cx, cy) = ((fw - 1) as f64 * 0.5, (fh - 1) as f64 * 0.5);
    let bin_corners = [
        (0.0, 0.0),
        ((bw - 1) as f64, 0.0),
        (0.0, (bh - 1) as f64),
        ((bw - 1) as f64, (bh - 1) as f64),
    ];

    let try_angle = |angle_deg: f64| -> Option<(Transform, Option<Homography>, usize, f64)> {
        let (kb, rot) = if angle_deg == 0.0 {
            (features::keypoints(&log_b, fw, fh, &corners), None)
        } else {
            let rot = Transform::similarity(1.0, angle_deg.to_radians(), [cx, cy], [0.0, 0.0]);
            let b_rot = register::warp_plane(
                &log_b,
                fw,
                fh,
                fw,
                fh,
                &rot,
                Edge::Fill(f32::NAN),
                Kernel::Bilinear,
            );
            (features::keypoints(&b_rot, fw, fh, &corners), Some(rot))
        };
        if kb.len() < RANSAC_MIN_INLIERS {
            return None;
        }
        let matched = features::matches(&ka, &kb);
        if matched.len() < RANSAC_MIN_INLIERS {
            return None;
        }
        let mut src = Vec::with_capacity(matched.len());
        let mut dst = Vec::with_capacity(matched.len());
        for (i, j) in matched {
            let sx = f64::from(ka[i].x) * ds_f - 0.5;
            let sy = f64::from(ka[i].y) * ds_f - 0.5;
            let (bx_f, by_f) = if let Some(r) = rot {
                let (ux, uy) = r.apply(f64::from(kb[j].x) - 0.5, f64::from(kb[j].y) - 0.5);
                ((ux + 0.5) * ds_f - 0.5, (uy + 0.5) * ds_f - 0.5)
            } else {
                (
                    f64::from(kb[j].x) * ds_f - 0.5,
                    f64::from(kb[j].y) * ds_f - 0.5,
                )
            };
            src.push((sx, sy));
            dst.push((bx_f, by_f));
        }

        let (t_sim, sim_inliers) = ransac_similarity(&src, &dst, RANSAC_SIM_ITERATIONS, threshold)?;
        let warped = register::warp_plane(
            b,
            bw,
            bh,
            bw,
            bh,
            &t_sim,
            Edge::Fill(f32::NAN),
            Kernel::Bilinear,
        );
        let seed_after = merge::residual(a, &warped);
        if !seed_after.is_finite() {
            return None;
        }

        let h_cand = if allow_homography && src.len() >= 8 {
            features::ransac(&src, &dst, RANSAC_HOMOG_ITERATIONS, threshold).and_then(|c| {
                let depths_ok = bin_corners.iter().all(|&(x, y)| {
                    let d = c.homography.depth(x, y);
                    d.is_finite() && (0.5..=2.0).contains(&d)
                });
                (c.inliers.len() >= 8 && c.homography.determinant() > 0.0 && depths_ok)
                    .then_some(c.homography)
            })
        } else {
            None
        };

        Some((t_sim, h_cand, sim_inliers.len(), seed_after))
    };

    let mut best = try_angle(0.0);
    if let Some((t_sim, h_cand, inliers, seed_after)) = best
        && inliers >= 10
        && before.is_finite()
        && seed_after < before * 0.65
    {
        return Some((t_sim, h_cand));
    }

    for &angle_deg in &RANSAC_TRIAL_ANGLES_DEG {
        if let Some(cand) = try_angle(angle_deg) {
            let is_better = match &best {
                None => true,
                Some(prev) => {
                    cand.3 < prev.3 || ((cand.3 - prev.3).abs() < 1e-6 && cand.2 > prev.2)
                }
            };
            if is_better {
                best = Some(cand);
            }
            if cand.2 >= 12 && before.is_finite() && cand.3 < before * 0.50 {
                break;
            }
        }
    }

    best.map(|(t_sim, h_cand, _, _)| (t_sim, h_cand))
}

/// Structure-tensor condition number at an adaptive downscale step (from 1 on
/// compact planes up to 8 on full-size sensors) so small frames or dense
/// high-frequency textures are not box-averaged to flat grey.
fn adaptive_condition(plane: &[f32], width: usize, height: usize) -> f64 {
    let s = (width.min(height) / 24).clamp(1, 8);
    let (w, h) = (width / s, height / s);
    if w < 3 || h < 3 {
        return 1.0;
    }
    let small: Vec<f64> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let mut sum = 0.0f64;
            for yy in y * s..(y + 1) * s {
                let row = &plane[yy * width + x * s..yy * width + (x + 1) * s];
                sum += row.iter().map(|v| f64::from(*v)).sum::<f64>();
            }
            (sum / (s * s) as f64).max(1e-6).log2()
        })
        .collect();
    let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let gx = (small[y * w + x + 1] - small[y * w + x - 1]) * 0.5;
            let gy = (small[(y + 1) * w + x] - small[(y - 1) * w + x]) * 0.5;
            xx += gx * gx;
            yy += gy * gy;
            xy += gx * gy;
        }
    }
    let (t, d) = (xx + yy, xx * yy - xy * xy);
    if t <= 0.0 {
        return 0.0;
    }
    let root = ((t * t * 0.25) - d).max(0.0).sqrt();
    let (big, small_ev) = (t * 0.5 + root, t * 0.5 - root);
    (small_ev / big).max(0.0)
}

/// Warp signed camera RGB onto the reference grid via `transform` (`ref -> alt`),
/// preserving negative read noise while clamping wide-kernel ringing to the
/// source's own `(min, max)` range and returning the grown clip/outside mask.
pub fn warp_rgb_signed(
    rgb: &[f32],
    width: usize,
    height: usize,
    transform: &Transform,
    kernel: Kernel,
) -> (Vec<f32>, Vec<bool>) {
    warp_rgb_signed_masked(rgb, width, height, transform, kernel, true)
}

fn rgb_nonfinite_mask(rgb: &[f32], width: usize, height: usize) -> Vec<bool> {
    assert_eq!(rgb.len(), width * height * 3);
    rgb.par_chunks_exact(3)
        .map(|p| !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite())
        .collect()
}

/// Like [`warp_rgb_signed`], with control over whether sensor-clipped
/// highlights (`>= CLIP`) are included in the mask (`true` for HDR brackets)
/// or only out-of-bounds / non-finite pixels (`false` for uniform bursts).
pub fn warp_rgb_signed_masked(
    rgb: &[f32],
    width: usize,
    height: usize,
    transform: &Transform,
    kernel: Kernel,
    mask_clipped: bool,
) -> (Vec<f32>, Vec<bool>) {
    let range = register::sample_range(rgb);
    let mut warped =
        register::warp_rgb(rgb, width, height, transform, Edge::Fill(f32::NAN), kernel);
    let base_mask = |buf: &[f32]| {
        if mask_clipped {
            merge::clip_mask(buf, width, height)
        } else {
            rgb_nonfinite_mask(buf, width, height)
        }
    };
    if kernel == Kernel::Bilinear {
        let mask = base_mask(&warped);
        return (warped, mask);
    }
    register::clamp_samples(&mut warped, range);
    let mask = merge::grow(
        &base_mask(&warped),
        width,
        height,
        (kernel.reach() - 1) as usize,
    );
    (warped, mask)
}

/// Warp signed camera RGB onto the reference grid via `alignment`
/// (`ref -> alt`), applying both the global transform and any local
/// [`TileFlowField`], while preserving negative read noise and clamping
/// wide-kernel ringing to the source's own `(min, max)` range.
pub fn warp_rgb_signed_aligned(
    rgb: &[f32],
    width: usize,
    height: usize,
    alignment: &FrameAlignment,
    kernel: Kernel,
) -> (Vec<f32>, Vec<bool>) {
    warp_rgb_signed_aligned_masked(rgb, width, height, alignment, kernel, true)
}

/// Like [`warp_rgb_signed_aligned`], with control over whether sensor-clipped
/// highlights (`>= CLIP`) are masked (`mask_clipped = true` for HDR) or only
/// out-of-bounds / non-finite pixels (`mask_clipped = false` for uniform bursts).
pub fn warp_rgb_signed_aligned_masked(
    rgb: &[f32],
    width: usize,
    height: usize,
    alignment: &FrameAlignment,
    kernel: Kernel,
    mask_clipped: bool,
) -> (Vec<f32>, Vec<bool>) {
    assert_eq!(rgb.len(), width * height * 3);
    if alignment.is_identity() {
        let mask = if mask_clipped {
            merge::clip_mask(rgb, width, height)
        } else {
            rgb_nonfinite_mask(rgb, width, height)
        };
        return (rgb.to_vec(), mask);
    }
    if alignment.tile_flow.is_none() {
        if let Some(h) = &alignment.homography {
            let range = register::sample_range(rgb);
            let mut warped =
                register::warp_rgb_homography(rgb, width, height, h, Edge::Fill(f32::NAN), kernel);
            let base_mask = |buf: &[f32]| {
                if mask_clipped {
                    merge::clip_mask(buf, width, height)
                } else {
                    rgb_nonfinite_mask(buf, width, height)
                }
            };
            if kernel == Kernel::Bilinear {
                let mask = base_mask(&warped);
                return (warped, mask);
            }
            register::clamp_samples(&mut warped, range);
            let mask = merge::grow(
                &base_mask(&warped),
                width,
                height,
                (kernel.reach() - 1) as usize,
            );
            return (warped, mask);
        }
        return warp_rgb_signed_masked(rgb, width, height, &alignment.global, kernel, mask_clipped);
    }
    if width == 0 || height == 0 {
        return (Vec::new(), Vec::new());
    }
    let range = register::sample_range(rgb);
    let mut warped = vec![0.0f32; width * height * 3];
    let max_x = (width - 1) as f64;
    let max_y = (height - 1) as f64;
    warped
        .par_chunks_mut(width * 3)
        .enumerate()
        .for_each(|(y, line)| {
            let (pixels, _) = line.as_chunks_mut::<3>();
            let yf = y as f64;
            for (x, px) in pixels.iter_mut().enumerate() {
                let (u, v) = alignment.map_raw(x as f64, yf);
                if !(u >= 0.0 && v >= 0.0 && u <= max_x && v <= max_y) {
                    *px = [f32::NAN; 3];
                    continue;
                }
                *px = match kernel {
                    Kernel::Bilinear => sample_rgb_bilinear(rgb, width, height, u, v),
                    Kernel::Cubic | Kernel::Lanczos3 => {
                        sample_rgb_wide(rgb, width, height, u, v, kernel)
                    }
                };
            }
        });
    let base_mask = |buf: &[f32]| {
        if mask_clipped {
            merge::clip_mask(buf, width, height)
        } else {
            rgb_nonfinite_mask(buf, width, height)
        }
    };
    if kernel == Kernel::Bilinear {
        let mask = base_mask(&warped);
        return (warped, mask);
    }
    register::clamp_samples(&mut warped, range);
    let mask = merge::grow(
        &base_mask(&warped),
        width,
        height,
        (kernel.reach() - 1) as usize,
    );
    (warped, mask)
}

#[inline]
fn normalized_taps(kernel: Kernel, t: f64) -> [f32; 6] {
    let w = kernel.taps(t);
    let n = (2 * kernel.reach()) as usize;
    let sum: f64 = w[..n].iter().sum();
    let mut out = [0.0f32; 6];
    for (o, &w_i) in out[..n].iter_mut().zip(&w[..n]) {
        *o = (w_i / sum) as f32;
    }
    out
}

#[inline]
fn sample_rgb_bilinear(rgb: &[f32], width: usize, height: usize, u: f64, v: f64) -> [f32; 3] {
    let x0 = u.floor();
    let y0 = v.floor();
    let fx = (u - x0) as f32;
    let fy = (v - y0) as f32;
    let i = x0 as usize;
    let j = y0 as usize;
    let i1 = (i + 1).min(width - 1);
    let j1 = (j + 1).min(height - 1);
    let r0 = j * width;
    let r1 = j1 * width;
    let p00 = &rgb[(r0 + i) * 3..(r0 + i) * 3 + 3];
    let p01 = &rgb[(r0 + i1) * 3..(r0 + i1) * 3 + 3];
    let p10 = &rgb[(r1 + i) * 3..(r1 + i) * 3 + 3];
    let p11 = &rgb[(r1 + i1) * 3..(r1 + i1) * 3 + 3];
    let all_finite = p00[0].is_finite()
        & p00[1].is_finite()
        & p00[2].is_finite()
        & p01[0].is_finite()
        & p01[1].is_finite()
        & p01[2].is_finite()
        & p10[0].is_finite()
        & p10[1].is_finite()
        & p10[2].is_finite()
        & p11[0].is_finite()
        & p11[1].is_finite()
        & p11[2].is_finite();
    if !all_finite {
        return [f32::NAN; 3];
    }
    std::array::from_fn(|c| {
        let a = p00[c] + fx * (p01[c] - p00[c]);
        let b = p10[c] + fx * (p11[c] - p10[c]);
        a + fy * (b - a)
    })
}

#[inline]
fn sample_rgb_wide(
    rgb: &[f32],
    width: usize,
    height: usize,
    u: f64,
    v: f64,
    kernel: Kernel,
) -> [f32; 3] {
    let x0 = u.floor();
    let y0 = v.floor();
    let wx = normalized_taps(kernel, u - x0);
    let wy = normalized_taps(kernel, v - y0);
    let reach = kernel.reach();
    let n = (2 * reach) as usize;
    let ix = x0 as isize - reach + 1;
    let iy = y0 as isize - reach + 1;
    let w_max = width as isize - 1;
    let h_max = height as isize - 1;
    let row_stride = width * 3;
    let mut cols = [0usize; 6];
    let mut rows = [0usize; 6];
    for (k, (col_slot, row_slot)) in cols[..n].iter_mut().zip(&mut rows[..n]).enumerate() {
        *col_slot = (ix + k as isize).clamp(0, w_max) as usize * 3;
        *row_slot = (iy + k as isize).clamp(0, h_max) as usize * row_stride;
    }
    let mut out = [0.0f32; 3];
    let mut all_finite = true;
    for (&row_off, &wy_j) in rows[..n].iter().zip(&wy[..n]) {
        let row = &rgb[row_off..];
        let mut acc = [0.0f32; 3];
        for (&col_off, &wx_i) in cols[..n].iter().zip(&wx[..n]) {
            let s0 = row[col_off];
            let s1 = row[col_off + 1];
            let s2 = row[col_off + 2];
            all_finite &= s0.is_finite() & s1.is_finite() & s2.is_finite();
            acc[0] += wx_i * s0;
            acc[1] += wx_i * s1;
            acc[2] += wx_i * s2;
        }
        out[0] += wy_j * acc[0];
        out[1] += wy_j * acc[1];
        out[2] += wy_j * acc[2];
    }
    if all_finite && out[0].is_finite() && out[1].is_finite() && out[2].is_finite() {
        out
    } else {
        [f32::NAN; 3]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alignment_with_ref_matches_direct_for_global_and_tileflow() {
        let (bw, bh, bin) = (96usize, 80usize, 2usize);
        let (raw_w, raw_h) = (bw * bin, bh * bin);
        let mut ref_luma = vec![0.0f32; bw * bh];
        for y in 0..bh {
            for x in 0..bw {
                let fx = x as f64;
                let fy = y as f64;
                let v = 0.18
                    + 0.05 * (fx * 0.21).sin() * (fy * 0.17).cos()
                    + 0.04 * (fx * 0.37 + fy * 0.29).cos()
                    + 0.03 * (fx * 0.11 - fy * 0.43).sin();
                ref_luma[y * bw + x] = v.clamp(0.02, 0.32) as f32;
            }
        }

        let t_true_bin =
            Transform::similarity(1.0, 0.35f64.to_radians(), [48.0, 40.0], [1.25, -0.75]);
        let alt_luma_1x = register::warp_plane(
            &ref_luma,
            bw,
            bh,
            bw,
            bh,
            &t_true_bin.inverse().expect("invertible"),
            Edge::Clamp,
            Kernel::Lanczos3,
        );

        let ref_bin = BinnedPlane {
            width: bw,
            height: bh,
            bin,
            rgb: vec![0.0f32; bw * bh * 3],
            luma: ref_luma,
            hf_var: vec![0.0f32; bw * bh],
            clipped: vec![false; bw * bh],
        };
        let noise = NoiseModel {
            a: [2e-5; 3],
            b: [2e-6; 3],
        };
        let gains = [1.8, 1.0, 1.5];

        for mode in [AlignmentMode::Global, AlignmentMode::TileFlow] {
            let cached = AlignmentRef::new(mode, &ref_bin, raw_w, raw_h, &noise, gains, 16);
            for exposure in [1.0f64, 2.0f64] {
                let alt_bin = BinnedPlane {
                    width: bw,
                    height: bh,
                    bin,
                    rgb: vec![0.0f32; bw * bh * 3],
                    luma: alt_luma_1x.iter().map(|&v| v * exposure as f32).collect(),
                    hf_var: vec![0.0f32; bw * bh],
                    clipped: vec![false; bw * bh],
                };
                let direct = fit_alignment(
                    mode, &ref_bin, &alt_bin, raw_w, raw_h, exposure, &noise, gains, 16,
                );
                let with_ref =
                    fit_alignment_with_ref(&cached, &ref_bin, &alt_bin, exposure, &noise, gains);

                assert_eq!(with_ref.accepted, direct.accepted);
                assert!(with_ref.accepted);
                assert!(
                    with_ref
                        .global
                        .corner_distance(&direct.global, raw_w, raw_h)
                        < 1e-6,
                    "mode={mode} exposure={exposure}: global transforms differ"
                );
                assert_eq!(with_ref.tile_flow.is_some(), direct.tile_flow.is_some());
                if let (Some(a), Some(b)) = (&with_ref.tile_flow, &direct.tile_flow) {
                    let max_diff = a
                        .flow
                        .iter()
                        .zip(&b.flow)
                        .map(|(u, v)| (u[0] - v[0]).abs().max((u[1] - v[1]).abs()))
                        .fold(0.0f32, f32::max);
                    assert!(
                        max_diff < 1e-6,
                        "mode={mode} exposure={exposure}: tile flow diff {max_diff}"
                    );
                }
            }
        }
    }

    #[test]
    fn warp_rgb_signed_aligned_matches_global_bit_for_bit_and_recovers_local_shear() {
        let (w, h) = (80usize, 64usize);
        let scene = |x: f64, y: f64| -> [f32; 3] {
            let r = 0.25 + 0.18 * (x * 0.15).sin() * (y * 0.13).cos();
            let g = 0.30 + 0.16 * (x * 0.11 + y * 0.14).cos();
            // Dips slightly negative to verify signed read-noise preservation.
            let b = 0.14 + 0.16 * (x * 0.13 - y * 0.12).sin();
            [r as f32, g as f32, b as f32]
        };

        let mut ref_rgb = vec![0.0f32; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let px = scene(x as f64, y as f64);
                let i = (y * w + x) * 3;
                ref_rgb[i..i + 3].copy_from_slice(&px);
            }
        }

        // 1. Without tile_flow, warp_rgb_signed_aligned must match warp_rgb_signed bit-for-bit.
        let global_only = FrameAlignment {
            global: Transform::similarity(1.01, 0.5f64.to_radians(), [40.0, 32.0], [1.75, -1.25]),
            homography: None,
            tile_flow: None,
            corner_motion: 2.5,
            residual: 0.002,
            accepted: true,
        };
        for kernel in [Kernel::Bilinear, Kernel::Lanczos3] {
            let (w_ref, m_ref) = warp_rgb_signed(&ref_rgb, w, h, &global_only.global, kernel);
            let (w_got, m_got) = warp_rgb_signed_aligned(&ref_rgb, w, h, &global_only, kernel);
            assert_eq!(m_got, m_ref, "kernel={kernel:?}: clip masks differ");
            assert_eq!(w_got.len(), w_ref.len());
            for (idx, (&a, &b)) in w_got.iter().zip(&w_ref).enumerate() {
                assert_eq!(
                    a.to_bits(),
                    b.to_bits(),
                    "kernel={kernel:?} sample {idx}: {a} vs {b}"
                );
            }
        }

        // 2. With a non-zero TileFlowField encoding a local shear plus global shift,
        // warp_rgb_signed_aligned recovers the reference RGB to < 0.01 on interior pixels.
        let (tx_g, ty_g) = (1.25f64, -0.75f64);
        let (cx, cy) = (40.0f64, 32.0f64);
        let (s_xy, s_yx) = (0.08f64, -0.06f64);
        let det = 1.0 - s_xy * s_yx;

        let (gw, gh) = (5usize, 4usize);
        let (origin_x, origin_y, step) = (8.0f64, 8.0f64, 16.0f64);
        let mut flow = Vec::with_capacity(gw * gh);
        for gy in 0..gh {
            let ty = origin_y + gy as f64 * step;
            for gx in 0..gw {
                let tx = origin_x + gx as f64 * step;
                flow.push([(s_xy * (ty - cy)) as f32, (s_yx * (tx - cx)) as f32]);
            }
        }
        let alignment = FrameAlignment {
            global: Transform::translation(tx_g, ty_g),
            homography: None,
            tile_flow: Some(TileFlowField {
                flow,
                confidence: vec![1.0; gw * gh],
                gw,
                gh,
                origin_x,
                origin_y,
                step,
            }),
            corner_motion: 3.5,
            residual: 0.002,
            accepted: true,
        };

        // Construct alt_rgb via the exact analytic inverse of u = x + s_xy*(y-cy) + tx_g,
        // v = y + s_yx*(x-cx) + ty_g.
        let mut alt_rgb = vec![0.0f32; w * h * 3];
        for v in 0..h {
            let vp = v as f64 - ty_g - cy;
            for u in 0..w {
                let up = u as f64 - tx_g - cx;
                let x = cx + (up - s_xy * vp) / det;
                let y = cy + (-s_yx * up + vp) / det;
                let px = scene(x, y);
                let i = (v * w + u) * 3;
                alt_rgb[i..i + 3].copy_from_slice(&px);
            }
        }

        // Verify global-only warping fails to remove the local shear.
        let (global_warped, _) =
            warp_rgb_signed(&alt_rgb, w, h, &alignment.global, Kernel::Lanczos3);
        let mut global_max_err = 0.0f32;
        for y in 14..50 {
            for x in 14..66 {
                let i = (y * w + x) * 3;
                for c in 0..3 {
                    let diff = (global_warped[i + c] - ref_rgb[i + c]).abs();
                    global_max_err = global_max_err.max(diff);
                }
            }
        }
        assert!(
            global_max_err > 0.03,
            "expected global-only warp to leave shear error > 0.03, got {global_max_err}"
        );

        for kernel in [Kernel::Bilinear, Kernel::Lanczos3] {
            let (warped, mask) = warp_rgb_signed_aligned(&alt_rgb, w, h, &alignment, kernel);
            let mut max_err = 0.0f32;
            for y in 14..50 {
                for x in 14..66 {
                    assert!(
                        !mask[y * w + x],
                        "kernel={kernel:?}: unexpected interior mask at ({x},{y})"
                    );
                    let i = (y * w + x) * 3;
                    for c in 0..3 {
                        let v = warped[i + c];
                        assert!(v.is_finite(), "kernel={kernel:?}: non-finite at ({x},{y})");
                        max_err = max_err.max((v - ref_rgb[i + c]).abs());
                    }
                }
            }
            assert!(
                max_err < 0.01,
                "kernel={kernel:?}: local shear recovery error {max_err} >= 0.01"
            );
        }

        // 3. A non-finite tap must propagate NaN and set the clip mask.
        let mut alt_nan = alt_rgb;
        alt_nan[(32 * w + 40) * 3] = f32::NAN;
        for kernel in [Kernel::Bilinear, Kernel::Lanczos3] {
            let (warped, mask) = warp_rgb_signed_aligned(&alt_nan, w, h, &alignment, kernel);
            let (u, v) = alignment.map_raw(39.0, 33.0);
            assert!((u - 40.25).abs() < 0.25 && (v - 32.25).abs() < 0.25);
            let idx = (33 * w + 39) * 3;
            assert!(
                warped[idx].is_nan() && warped[idx + 1].is_nan() && warped[idx + 2].is_nan(),
                "kernel={kernel:?}: non-finite tap did not produce NaN"
            );
            assert!(
                mask[33 * w + 39],
                "kernel={kernel:?}: NaN output pixel not flagged in clip mask"
            );
        }
    }

    /// Smooth non-periodic multi-scale value noise producing rich Harris
    /// corners across the entire frame (in positive linear luminance `[0.18, 0.62]`).
    fn textured_scene(seed: u64) -> impl Fn(f64, f64) -> f32 {
        let hash = move |i: i64, j: i64, o: u64| {
            let mut s = seed
                ^ (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ (j as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
                ^ o.wrapping_mul(0x1656_67B1_9E37_79F9);
            s ^= s >> 29;
            s = s.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            s ^= s >> 32;
            (s >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        move |x, y| {
            let log_v: f64 = [(6.0, 0.55), (13.0, 0.45), (25.0, 0.30)]
                .iter()
                .enumerate()
                .map(|(o, &(cell, amp))| {
                    let (u, v) = (x / cell, y / cell);
                    let (i, j) = (u.floor() as i64, v.floor() as i64);
                    let (fu, fv) = (u - i as f64, v - j as f64);
                    let s = |t: f64| t * t * (3.0 - 2.0 * t);
                    let (su, sv) = (s(fu), s(fv));
                    let o = o as u64;
                    let top = hash(i, j, o) * (1.0 - su) + hash(i + 1, j, o) * su;
                    let bottom = hash(i, j + 1, o) * (1.0 - su) + hash(i + 1, j + 1, o) * su;
                    amp * (top * (1.0 - sv) + bottom * sv)
                })
                .sum();
            (0.34 * log_v.exp2()).clamp(0.18, 0.62) as f32
        }
    }

    fn make_binned_plane(width: usize, height: usize, bin: usize, luma: Vec<f32>) -> BinnedPlane {
        let n = width * height;
        BinnedPlane {
            width,
            height,
            bin,
            rgb: vec![0.0f32; n * 3],
            luma,
            hf_var: vec![0.0f32; n],
            clipped: vec![false; n],
        }
    }

    #[test]
    fn ransac_fallback_recovers_large_rotation_and_shift_where_ic_lk_fails() {
        let (bw, bh, bin) = (160usize, 160usize, 1usize);
        let scene = textured_scene(42);
        let ref_luma: Vec<f32> = (0..bw * bh)
            .map(|i| scene((i % bw) as f64, (i / bw) as f64))
            .collect();

        // 18 deg rotation + (28, -22) px shift: well beyond plain IC-LK's capture basin.
        let t_true = Transform::similarity(
            1.0,
            18.0f64.to_radians(),
            [bw as f64 * 0.5, bh as f64 * 0.5],
            [28.0, -22.0],
        );
        let t_inv = t_true.inverse().expect("invertible");
        let alt_luma: Vec<f32> = (0..bw * bh)
            .map(|i| {
                let (x, y) = t_inv.apply((i % bw) as f64, (i / bw) as f64);
                scene(x, y)
            })
            .collect();

        // Confirm plain IC-LK alone cannot recover this transform.
        let (a, b) = fit_luma_planes(&ref_luma, &alt_luma, 1.0);
        let (trans_opts, sim_opts) = global_options(0);
        let prep = register::prepare_reference(&a, bw, bh, &trans_opts).expect("prep");
        let ic_lk_err = register::fit_pair_with_reference(&prep, &b, &trans_opts, &sim_opts)
            .ok()
            .map(|(tf, sf)| {
                let best = sf.unwrap_or(tf);
                best.transform.corner_distance(&t_true, bw, bh)
            })
            .unwrap_or(f64::INFINITY);
        assert!(
            ic_lk_err > 5.0,
            "expected plain IC-LK to fail capture on 18 deg + (28, -22) shift, got {ic_lk_err:.2} px"
        );

        let ref_bin = make_binned_plane(bw, bh, bin, ref_luma);
        let alt_bin = make_binned_plane(bw, bh, bin, alt_luma);
        let aligned = fit_global_binned(&ref_bin, &alt_bin, bw, bh, 1.0);
        assert!(
            aligned.accepted,
            "expected RANSAC fallback to accept alignment"
        );
        let corner_err = aligned.global.corner_distance(&t_true, bw, bh);
        assert!(
            corner_err < 1.0,
            "expected corner accuracy < 1.0 px, got {corner_err:.4} px (found {:?} vs true {:?})",
            aligned.global.m,
            t_true.m
        );
    }

    #[test]
    fn ransac_fallback_handles_extreme_four_stop_exposure_spread() {
        let (bw, bh, bin) = (160usize, 160usize, 1usize);
        let scene = textured_scene(99);
        let ref_luma: Vec<f32> = (0..bw * bh)
            .map(|i| scene((i % bw) as f64, (i / bw) as f64))
            .collect();

        // 4 EV darker (0.0625 ratio) with large shift (18, -14) and 18 deg rotation.
        let exposure = 0.0625f64;
        for angle_deg in [0.0f64, 18.0f64] {
            let t_true = Transform::similarity(
                1.0,
                angle_deg.to_radians(),
                [bw as f64 * 0.5, bh as f64 * 0.5],
                [18.0, -14.0],
            );
            let t_inv = t_true.inverse().expect("invertible");
            let alt_luma: Vec<f32> = (0..bw * bh)
                .map(|i| {
                    let (x, y) = t_inv.apply((i % bw) as f64, (i / bw) as f64);
                    scene(x, y) * exposure as f32
                })
                .collect();

            let ref_bin = make_binned_plane(bw, bh, bin, ref_luma.clone());
            let alt_bin = make_binned_plane(bw, bh, bin, alt_luma);
            let aligned = fit_global_binned(&ref_bin, &alt_bin, bw, bh, exposure);
            assert!(
                aligned.accepted,
                "angle={angle_deg}: expected accepted alignment at 4 EV spread"
            );
            let corner_err = aligned.global.corner_distance(&t_true, bw, bh);
            assert!(
                corner_err < 1.0,
                "angle={angle_deg}: expected corner accuracy < 1.0 px at 4 EV spread, got \
                 {corner_err:.4} px"
            );
        }
    }

    #[test]
    fn wider_homography_capture_accepts_ultrawide_keystone_up_to_80px() {
        let (bw, bh, bin) = (200usize, 160usize, 4usize);
        let (raw_w, raw_h) = (bw * bin, bh * bin);
        let scene = textured_scene(1337);
        let ref_luma: Vec<f32> = (0..bw * bh)
            .map(|i| scene((i % bw) as f64, (i / bw) as f64))
            .collect();

        // Strong projective keystone simulating a 14-24mm handheld pan:
        // depths stay strictly inside [0.6, 1.65] while raw corner delta vs
        // similarity exceeds the old 30 px cap (~45-65 raw px).
        let h_true_bin = Homography {
            m: [1.0, 0.015, 10.0, -0.015, 1.0, -6.0, 1.1e-3, -4.0e-4, 1.0],
        };
        let bin_corners = [
            (0.0, 0.0),
            ((bw - 1) as f64, 0.0),
            (0.0, (bh - 1) as f64),
            ((bw - 1) as f64, (bh - 1) as f64),
        ];
        for &(cx, cy) in &bin_corners {
            let d = h_true_bin.depth(cx, cy);
            assert!(
                (0.6..=1.65).contains(&d),
                "test homography depth {d} out of [0.6, 1.65]"
            );
        }

        let h_inv = h_true_bin.inverse().expect("invertible");
        let alt_luma: Vec<f32> = (0..bw * bh)
            .map(|i| {
                let (x, y) = h_inv.apply((i % bw) as f64, (i / bw) as f64);
                scene(x, y)
            })
            .collect();

        let ref_bin = make_binned_plane(bw, bh, bin, ref_luma);
        let alt_bin = make_binned_plane(bw, bh, bin, alt_luma);
        let noise = NoiseModel {
            a: [2e-5; 3],
            b: [2e-6; 3],
        };
        let gains = [1.8, 1.0, 1.5];
        let cached = AlignmentRef::new(
            AlignmentMode::Global,
            &ref_bin,
            raw_w,
            raw_h,
            &noise,
            gains,
            16,
        )
        .with_homography(true);

        let aligned = fit_alignment_with_ref(&cached, &ref_bin, &alt_bin, 1.0, &noise, gains);
        assert!(aligned.accepted, "expected accepted alignment");
        let h_raw = aligned
            .homography
            .expect("expected wider homography capture to accept ultra-wide keystone");

        let raw_corners = [
            (0.0, 0.0),
            ((raw_w - 1) as f64, 0.0),
            (0.0, (raw_h - 1) as f64),
            ((raw_w - 1) as f64, (raw_h - 1) as f64),
        ];
        let delta_vs_sim = raw_corners
            .iter()
            .map(|&(cx, cy)| {
                let (sx, sy) = aligned.global.apply(cx, cy);
                let (hx, hy) = h_raw.apply(cx, cy);
                (hx - sx).hypot(hy - sy)
            })
            .fold(0.0f64, f64::max);
        assert!(
            delta_vs_sim > 30.0 && delta_vs_sim <= 80.0,
            "expected corner delta vs similarity in (30, 80] raw px, got {delta_vs_sim:.2}"
        );

        let h_true_raw = bin_to_raw_homography(&h_true_bin, bin);
        let corner_err = h_raw.corner_distance(&h_true_raw, raw_w, raw_h);
        assert!(
            corner_err < 1.0,
            "expected homography corner accuracy < 1.0 raw px, got {corner_err:.4} px"
        );
    }

    #[test]
    fn snap_still_alignment_snaps_tripod_jitter_and_preserves_real_shifts() {
        let (bw, bh, bin) = (64usize, 48usize, 2usize);
        let (raw_w, raw_h) = (bw * bin, bh * bin);
        let scene = |x: f64, y: f64| -> f32 {
            let v = 0.25
                + 0.12 * (x * 0.27).sin() * (y * 0.21).cos()
                + 0.08 * ((x - 32.0) * 0.13 + (y - 24.0) * 0.19).cos();
            v as f32
        };
        let mut rng = 0xA1B2_C3D4_E5F6_0718u64;
        let mut next_noise = || -> f32 {
            let mut s = 0.0f32;
            for _ in 0..6 {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                s += (rng >> 40) as f32 * (1.0 / (1u32 << 24) as f32) - 0.5;
            }
            s * 0.015
        };

        let ref_luma: Vec<f32> = (0..bw * bh)
            .map(|i| scene((i % bw) as f64, (i / bw) as f64) + next_noise())
            .collect();
        let alt_static_luma: Vec<f32> = (0..bw * bh)
            .map(|i| scene((i % bw) as f64, (i / bw) as f64) + next_noise())
            .collect();
        let ref_bin = make_binned_plane(bw, bh, bin, ref_luma);
        let alt_static = make_binned_plane(bw, bh, bin, alt_static_luma);

        // 1. Static noisy tripod frame with tiny bogus global shift (0.08 px & 0.16 px) snaps.
        for shift in [0.08f64, 0.16] {
            let mut al = FrameAlignment {
                global: Transform::translation(shift, -0.05),
                homography: None,
                tile_flow: None,
                corner_motion: shift.hypot(-0.05),
                residual: 0.02,
                accepted: true,
            };
            assert!(
                snap_still_alignment_to_identity(&mut al, &ref_bin, &alt_static, 1.0, raw_w, raw_h),
                "static tripod frame with bogus {shift} px shift must snap to identity"
            );
            assert!(al.is_identity());
            assert_eq!(al.corner_motion, 0.0);
        }

        // 2. Static noisy tripod frame with tiny bogus TileFlow also snaps and clears tile_flow.
        let mut al_tf = FrameAlignment {
            global: Transform::translation(0.06, 0.04),
            homography: None,
            tile_flow: Some(TileFlowField {
                flow: vec![[0.08, -0.06]; 4 * 3],
                confidence: vec![1.0; 4 * 3],
                gw: 4,
                gh: 3,
                origin_x: 16.0,
                origin_y: 16.0,
                step: 16.0,
            }),
            corner_motion: 0.06f64.hypot(0.04),
            residual: 0.02,
            accepted: true,
        };
        assert!(snap_still_alignment_to_identity(
            &mut al_tf,
            &ref_bin,
            &alt_static,
            1.0,
            raw_w,
            raw_h
        ));
        assert!(al_tf.is_identity());
        assert!(al_tf.tile_flow.is_none());

        // 3. Genuinely shifted frames (0.5 px and 2.0 px) do NOT snap.
        for shift in [0.5f64, 2.0] {
            let alt_shifted = make_binned_plane(
                bw,
                bh,
                bin,
                (0..bw * bh)
                    .map(|i| scene((i % bw) as f64 - shift / bin as f64, (i / bw) as f64))
                    .collect(),
            );
            let mut al = FrameAlignment {
                global: Transform::translation(shift, 0.0),
                homography: None,
                tile_flow: None,
                corner_motion: shift,
                residual: 0.005,
                accepted: true,
            };
            assert!(
                !snap_still_alignment_to_identity(
                    &mut al,
                    &ref_bin,
                    &alt_shifted,
                    1.0,
                    raw_w,
                    raw_h
                ),
                "real {shift} px shift must NOT snap to identity"
            );
            assert!(!al.is_identity());
        }

        // 4. HDR exposure-scaled static tripod frame (0.25x & 4.0x) still snaps cleanly.
        for exp in [0.25f64, 4.0] {
            let alt_hdr = make_binned_plane(
                bw,
                bh,
                bin,
                alt_static.luma.iter().map(|&v| v * exp as f32).collect(),
            );
            let mut al = FrameAlignment {
                global: Transform::translation(0.15, 0.0),
                homography: None,
                tile_flow: None,
                corner_motion: 0.15,
                residual: 0.02,
                accepted: true,
            };
            assert!(snap_still_alignment_to_identity(
                &mut al, &ref_bin, &alt_hdr, exp, raw_w, raw_h
            ));
            assert!(al.is_identity());
        }
    }
}
