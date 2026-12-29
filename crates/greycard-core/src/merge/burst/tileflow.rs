//! Local sub-pixel tile alignment (`AlignmentMode::TileFlow`).
//!
//! Operates on exposure-normalized, variance-stabilized binned luminance planes
//! *after* global similarity pre-alignment (`q_global = H(p)`), estimating a
//! smooth residual displacement field `f(p)` in raw pixels such that:
//!
//! ```text
//! ref(p) ~= alt(H(p + f(p)))
//! ```
//!
//! Stages:
//! 1. Exact center-preserving 2x2 box pyramid (`x_fine = 2 * x_coarse + 0.5`,
//!    up to 4 levels) — avoids the 0.5 px shift bias of odd-tap decimation.
//! 2. Coarse-to-fine overlapping tile block matching (tile side `T`, 50%
//!    overlap `S = T / 2`), mean-subtracted SSD with median outlier filtering
//!    between levels.
//! 3. Parabolic sub-pixel peak refinement followed by per-tile
//!    inverse-compositional Lucas-Kanade (`u, v, bias`) on the finest level.
//! 4. Structure-tensor noise-calibrated confidence (`sigma_flow` from minimum
//!    eigenvalue minus gradient noise floor), magnitude prior, neighborhood
//!    outlier damping, and normalized-convolution fill falling back smoothly
//!    toward zero residual (= global alignment) in flat regions.

use rayon::prelude::*;

use super::prepare::{BinnedPlane, raw_to_bin_homography, raw_to_bin_transform};
use crate::develop::noise::NoiseModel;
use crate::merge::{KNEE, LOW};
use crate::register::{self, Edge, Homography, Kernel, Transform};

/// Parameters controlling [`estimate_tile_flow`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileFlowParams {
    /// Tile side in binned pixels (default 16 = 32 raw px on Bayer).
    pub tile_size: usize,
    /// Maximum pyramid levels (default 4).
    pub max_levels: usize,
    /// Integer search radius at the coarsest pyramid level (default 4 px).
    pub search_coarse: isize,
    /// Integer search radius at finer pyramid levels (default 1 px).
    pub search_fine: isize,
    /// Maximum inverse-compositional LK iterations per tile on level 0.
    pub lk_iters: usize,
    /// Predicted flow std (binned px) for full tile confidence.
    pub std_good: f32,
    /// Predicted flow std (binned px) for zero tile confidence.
    pub std_bad: f32,
    /// Maximum allowed residual flow magnitude in binned pixels.
    pub max_flow_bin: f32,
}

impl Default for TileFlowParams {
    fn default() -> Self {
        Self {
            tile_size: 16,
            max_levels: 4,
            search_coarse: 4,
            search_fine: 1,
            lk_iters: 6,
            std_good: 0.04,
            std_bad: 0.15,
            max_flow_bin: 24.0,
        }
    }
}

/// Smooth local residual displacement field stored on the tile grid in raw
/// pixel units (`ref_raw -> ref_raw + f(p)` before applying `global`).
#[derive(Debug, Clone, PartialEq)]
pub struct TileFlowField {
    /// Residual `(fx, fy)` in raw pixels at each tile `(gy * gw + gx)`.
    pub flow: Vec<[f32; 2]>,
    /// Per-tile confidence in `[0, 1]`.
    pub confidence: Vec<f32>,
    pub gw: usize,
    pub gh: usize,
    /// Raw pixel coordinate of tile `(0, 0)`'s center.
    pub origin_x: f64,
    pub origin_y: f64,
    /// Spacing between adjacent tile centers in raw pixels.
    pub step: f64,
}

impl TileFlowField {
    /// Bilinearly sample the local residual `(fx, fy)` in raw pixels at raw
    /// coordinate `(px, py)` with edge clamping.
    #[inline]
    pub fn sample_raw(&self, px: f64, py: f64) -> (f64, f64) {
        if self.gw == 0 || self.gh == 0 {
            return (0.0, 0.0);
        }
        let gx = ((px - self.origin_x) / self.step).clamp(0.0, (self.gw - 1) as f64);
        let gy = ((py - self.origin_y) / self.step).clamp(0.0, (self.gh - 1) as f64);
        let x0 = (gx.floor() as usize).min(self.gw - 1);
        let y0 = (gy.floor() as usize).min(self.gh - 1);
        let x1 = (x0 + 1).min(self.gw - 1);
        let y1 = (y0 + 1).min(self.gh - 1);
        let ax = gx - x0 as f64;
        let ay = gy - y0 as f64;

        let f00 = self.flow[y0 * self.gw + x0];
        let f10 = self.flow[y0 * self.gw + x1];
        let f01 = self.flow[y1 * self.gw + x0];
        let f11 = self.flow[y1 * self.gw + x1];

        let w00 = (1.0 - ax) * (1.0 - ay);
        let w10 = ax * (1.0 - ay);
        let w01 = (1.0 - ax) * ay;
        let w11 = ax * ay;

        let fx = w00 * f64::from(f00[0])
            + w10 * f64::from(f10[0])
            + w01 * f64::from(f01[0])
            + w11 * f64::from(f11[0]);
        let fy = w00 * f64::from(f00[1])
            + w10 * f64::from(f10[1])
            + w01 * f64::from(f01[1])
            + w11 * f64::from(f11[1]);
        (fx, fy)
    }

    /// Map a reference raw coordinate `(px, py)` through the composed motion
    /// `q = global(p + f(p))`.
    #[inline]
    pub fn map_raw(&self, global: &Transform, px: f64, py: f64) -> (f64, f64) {
        let (fx, fy) = self.sample_raw(px, py);
        global.apply(px + fx, py + fy)
    }

    /// Map a reference raw coordinate `(px, py)` through a projective global
    /// homography composed with local flow `q = H(p + f(p))`.
    #[inline]
    pub fn map_raw_homography(&self, global: &Homography, px: f64, py: f64) -> (f64, f64) {
        let (fx, fy) = self.sample_raw(px, py);
        global.apply(px + fx, py + fy)
    }

    /// Mean confidence across all tiles (diagnostic).
    pub fn mean_confidence(&self) -> f32 {
        if self.confidence.is_empty() {
            return 0.0;
        }
        self.confidence.iter().sum::<f32>() / self.confidence.len() as f32
    }
}

/// Precomputed reference-frame state for [`estimate_tile_flow_with_ref`].
///
/// Holds the `exposure == 1.0` variance-stabilized box pyramid, central
/// gradients, per-tile Lucas-Kanade inverse normal matrices, and aliasing
/// guards so multi-frame bursts avoid recomputing reference data on every
/// alternate frame.
pub struct TileFlowRef {
    bw: usize,
    bh: usize,
    bin: usize,
    tile_size: usize,
    step: usize,
    max_levels: usize,
    gw: usize,
    gh: usize,
    vst_var: f32,
    a_luma: f32,
    b_luma: f32,
    pr: Vec<(usize, usize, Vec<f32>)>,
    gxr: Vec<f32>,
    gyr: Vec<f32>,
    lk_tiles: Vec<(f32, Option<[[f64; 3]; 3]>)>,
    alias_guard: Vec<f32>,
}

/// Prepared exposure-matched reference data for GPU [`TileFlow`] execution.
///
/// Built from [`TileFlowRef`] (reusing `alias_guard` and, when `exposure == 1.0`,
/// reusing the cached pyramid and LK inverse normal matrices without recomputing).
pub struct TileFlowPreparedRef {
    pub bw: usize,
    pub bh: usize,
    pub bin: usize,
    pub tile_size: usize,
    pub step: usize,
    pub gw: usize,
    pub gh: usize,
    pub a_luma: f32,
    pub b_luma: f32,
    pub vst_var: f32,
    pub pr: Vec<(usize, usize, Vec<f32>)>,
    pub lk_tiles: Vec<(f32, Option<[[f64; 3]; 3]>)>,
    pub conf_raw: Vec<f32>,
}

/// Structure-tensor noise-calibrated tile confidence combined with the
/// intra-cell aliasing guard (shared by CPU and GPU `TileFlow`).
pub fn compute_conf_raw(
    lk_tiles: &[(f32, Option<[[f64; 3]; 3]>)],
    alias_guard: &[f32],
    vst_var: f32,
    tile_size: usize,
    params: TileFlowParams,
) -> Vec<f32> {
    let sg2 = 0.5 * vst_var;
    let inv_span = 1.0 / (params.std_bad - params.std_good).max(1e-4);
    let area = (tile_size * tile_size) as f32;
    lk_tiles
        .iter()
        .zip(alias_guard)
        .map(|(&(lam, _), &guard)| {
            let lam_sig = (lam - sg2).max(1e-12);
            let flow_std = (2.0 * vst_var / (area * lam_sig)).sqrt();
            let base = ((params.std_bad - flow_std) * inv_span).clamp(0.0, 1.0);
            if base <= 0.0 { 0.0 } else { base * guard }
        })
        .collect()
}

impl TileFlowRef {
    /// Precompute reference-frame pyramid, gradients, per-tile LK Hessians,
    /// and aliasing guards for `exposure == 1.0`. Returns `None` if `ref_bin`
    /// is too small for `params.tile_size`.
    pub fn new(
        ref_bin: &BinnedPlane,
        noise: &NoiseModel,
        gains: [f32; 3],
        params: TileFlowParams,
    ) -> Option<Self> {
        let (bw, bh) = (ref_bin.width, ref_bin.height);
        let t = params.tile_size.max(8);
        let step = (t / 2).max(4);
        if bw < t + 2 || bh < t + 2 {
            return None;
        }

        let (a_luma, b_luma, vst_var) = luma_vst_noise(noise, gains, ref_bin.bin);
        let ref_vst = build_ref_vst(&ref_bin.luma, 1.0, a_luma, b_luma);
        let pr = box_pyramid(ref_vst, bw, bh, params.max_levels, t);
        let (gw, gh) = grid_shape(bw, bh, t, step);
        let (gxr, gyr) = central_gradients(&pr[0].2, bw, bh);
        let lk_tiles = precompute_lk_tiles(&gxr, &gyr, bw, bh, t, step, gw, gh);
        let alias_guard = precompute_alias_guard(ref_bin, t, step, gw, gh);

        Some(Self {
            bw,
            bh,
            bin: ref_bin.bin,
            tile_size: t,
            step,
            max_levels: params.max_levels,
            gw,
            gh,
            vst_var,
            a_luma,
            b_luma,
            pr,
            gxr,
            gyr,
            lk_tiles,
            alias_guard,
        })
    }

    /// Reference binned dimensions `(bw, bh)`.
    pub fn dimensions(&self) -> (usize, usize) {
        (self.bw, self.bh)
    }

    /// Binning factor (2 for Bayer, 3 for X-Trans).
    pub fn bin(&self) -> usize {
        self.bin
    }

    /// Tile side in binned pixels.
    pub fn tile_size(&self) -> usize {
        self.tile_size
    }

    /// Tile grid stride in binned pixels.
    pub fn step(&self) -> usize {
        self.step
    }

    /// Maximum pyramid levels built in this reference state.
    pub fn max_levels(&self) -> usize {
        self.max_levels
    }

    /// Level-0 tile grid dimensions `(gw, gh)`.
    pub fn grid_shape(&self) -> (usize, usize) {
        (self.gw, self.gh)
    }

    /// Cached `(a_luma, b_luma, vst_var)` parameters for `exposure == 1.0`.
    pub fn vst_params(&self) -> (f32, f32, f32) {
        (self.a_luma, self.b_luma, self.vst_var)
    }

    /// Cached `exposure == 1.0` variance-stabilized box pyramid.
    pub fn pyramid(&self) -> &[(usize, usize, Vec<f32>)] {
        &self.pr
    }

    /// Cached per-tile `(lam_min, inv_normal_matrix)` for `exposure == 1.0`.
    pub fn lk_tiles(&self) -> &[(f32, Option<[[f64; 3]; 3]>)] {
        &self.lk_tiles
    }

    /// Cached per-tile intra-cell aliasing guard.
    pub fn alias_guard(&self) -> &[f32] {
        &self.alias_guard
    }

    /// Whether the cached `exposure == 1.0` reference pyramid and LK matrices
    /// match `(ref_bin, exposure, noise, gains, params)` directly without
    /// rebuilding.
    pub fn matches_cached(
        &self,
        ref_bin: &BinnedPlane,
        exposure: f64,
        noise: &NoiseModel,
        gains: [f32; 3],
        params: TileFlowParams,
    ) -> bool {
        let t = params.tile_size.max(8);
        let (a_luma, b_luma, _) = luma_vst_noise(noise, gains, ref_bin.bin);
        self.bw == ref_bin.width
            && self.bh == ref_bin.height
            && self.bin == ref_bin.bin
            && self.tile_size == t
            && (exposure - 1.0).abs() < 1e-4
            && (a_luma - self.a_luma).abs() <= 1e-12
            && (b_luma - self.b_luma).abs() <= 1e-12
            && self.max_levels == params.max_levels
    }

    /// Build exposure-matched reference pyramid, LK inverse normal matrices,
    /// and raw tile confidence (reusing `alias_guard` when the grid matches).
    pub fn prepare_ref_state_for_exposure(
        &self,
        ref_bin: &BinnedPlane,
        exposure: f64,
        noise: &NoiseModel,
        gains: [f32; 3],
        params: TileFlowParams,
    ) -> Option<TileFlowPreparedRef> {
        let (bw, bh) = (ref_bin.width, ref_bin.height);
        let t = params.tile_size.max(8);
        let step = (t / 2).max(4);
        if bw < t + 2 || bh < t + 2 {
            return None;
        }
        let (a_luma, b_luma, vst_var) = luma_vst_noise(noise, gains, ref_bin.bin);
        let ref_vst = build_ref_vst(&ref_bin.luma, exposure, a_luma, b_luma);
        let pr = box_pyramid(ref_vst, bw, bh, params.max_levels, t);
        let (gw, gh) = grid_shape(bw, bh, t, step);
        let (gxr, gyr) = central_gradients(&pr[0].2, bw, bh);
        let lk_tiles = precompute_lk_tiles(&gxr, &gyr, bw, bh, t, step, gw, gh);
        let same_grid =
            self.bw == bw && self.bh == bh && self.bin == ref_bin.bin && self.tile_size == t;
        let conf_raw = if same_grid {
            compute_conf_raw(&lk_tiles, &self.alias_guard, vst_var, t, params)
        } else {
            let guard = precompute_alias_guard(ref_bin, t, step, gw, gh);
            compute_conf_raw(&lk_tiles, &guard, vst_var, t, params)
        };
        Some(TileFlowPreparedRef {
            bw,
            bh,
            bin: ref_bin.bin,
            tile_size: t,
            step,
            gw,
            gh,
            a_luma,
            b_luma,
            vst_var,
            pr,
            lk_tiles,
            conf_raw,
        })
    }
}

pub fn luma_vst_noise(noise: &NoiseModel, gains: [f32; 3], bin: usize) -> (f32, f32, f32) {
    let n_sites = (bin * bin) as f32;
    let balanced_noise = noise.after_gains(gains);
    let a_luma =
        (0.25 * balanced_noise.a[0] + 0.50 * balanced_noise.a[1] + 0.25 * balanced_noise.a[2])
            / n_sites;
    let b_luma =
        (0.25 * balanced_noise.b[0] + 0.50 * balanced_noise.b[1] + 0.25 * balanced_noise.b[2])
            / n_sites;
    // Derivative of sqrt(x + b/a) is 1/(2 sqrt(x+b/a)), so var = (a*x+b)/(4*(x+b/a)) = a/4.
    let vst_var = if a_luma > 1e-10 {
        (a_luma * 0.25).max(1e-9)
    } else {
        b_luma.max(1e-9)
    };
    (a_luma, b_luma, vst_var)
}

fn build_ref_vst(ref_luma: &[f32], exposure: f64, a_luma: f32, b_luma: f32) -> Vec<f32> {
    let e = exposure.max(1e-6) as f32;
    let hi = KNEE * (1.0 / e).min(1.0);
    let lo = (LOW * (1.0 / e).max(1.0)).min(hi * 0.5);
    if a_luma > 1e-10 {
        let offset = (b_luma / a_luma).max(1e-6);
        ref_luma
            .par_iter()
            .map(|&v| {
                let clamped = if v.is_finite() { v.clamp(lo, hi) } else { hi };
                (clamped.max(0.0) + offset).sqrt()
            })
            .collect()
    } else {
        ref_luma
            .par_iter()
            .map(|&v| if v.is_finite() { v.clamp(lo, hi) } else { hi })
            .collect()
    }
}

fn build_alt_vst(alt_luma: &[f32], exposure: f64, a_luma: f32, b_luma: f32) -> Vec<f32> {
    let e = exposure.max(1e-6) as f32;
    let hi = KNEE * (1.0 / e).min(1.0);
    let lo = (LOW * (1.0 / e).max(1.0)).min(hi * 0.5);
    if a_luma > 1e-10 {
        let offset = (b_luma / a_luma).max(1e-6);
        alt_luma
            .par_iter()
            .map(|&v| {
                let s = v / e;
                let clamped = if s.is_finite() { s.clamp(lo, hi) } else { hi };
                (clamped.max(0.0) + offset).sqrt()
            })
            .collect()
    } else {
        alt_luma
            .par_iter()
            .map(|&v| {
                let s = v / e;
                if s.is_finite() { s.clamp(lo, hi) } else { hi }
            })
            .collect()
    }
}

fn precompute_alias_guard(
    ref_bin: &BinnedPlane,
    t: usize,
    step: usize,
    gw: usize,
    gh: usize,
) -> Vec<f32> {
    let (bw, bh) = (ref_bin.width, ref_bin.height);
    (0..gh * gw)
        .into_par_iter()
        .map(|idx| {
            let gy = idx / gw;
            let gx = idx % gw;
            let oy = gy * step;
            let ox = gx * step;
            let y1 = (oy + t).min(bh);
            let x1 = (ox + t).min(bw);
            let mut hf_sum = 0.0f64;
            let mut lum_g_sum = 0.0f64;
            let mut n = 0usize;
            for yy in oy..y1 {
                let r = yy * bw;
                let y_up = yy.saturating_sub(1) * bw;
                let y_dn = (yy + 1).min(bh - 1) * bw;
                for xx in ox..x1 {
                    hf_sum += f64::from(ref_bin.hf_var[r + xx]);
                    let lx = f64::from(
                        ref_bin.luma[r + (xx + 1).min(bw - 1)]
                            - ref_bin.luma[r + xx.saturating_sub(1)],
                    ) * 0.5;
                    let ly = f64::from(ref_bin.luma[y_dn + xx] - ref_bin.luma[y_up + xx]) * 0.5;
                    lum_g_sum += lx * lx + ly * ly;
                    n += 1;
                }
            }
            let nf = n.max(1) as f64;
            let hf_mean = hf_sum / nf;
            let g_mean = lum_g_sum / nf;
            // On normal resolved scenes, binned gradient energy exceeds
            // intra-cell aliasing variance; on pure aliased Nyquist targets,
            // hf_mean >> g_mean, smoothly damping local flow back to global.
            let alias_ratio = (hf_mean / (g_mean + 1e-6)) as f32;
            (1.0 / (1.0 + (alias_ratio * 0.5).powi(2))).clamp(0.0, 1.0)
        })
        .collect()
}

/// Estimate the local residual [`TileFlowField`] between `ref_bin` and
/// `alt_bin` after pre-warping `alt_bin` by `global` (`ref_raw -> alt_raw`).
pub fn estimate_tile_flow(
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    global: &Transform,
    exposure: f64,
    noise: &NoiseModel,
    gains: [f32; 3],
    params: TileFlowParams,
) -> Option<TileFlowField> {
    estimate_tile_flow_optional_homography(
        ref_bin, alt_bin, global, None, exposure, noise, gains, params,
    )
}

/// Like [`estimate_tile_flow`], pre-warping `alt_bin` by `global_homography`
/// when `Some` instead of `global`.
#[allow(clippy::too_many_arguments)]
pub fn estimate_tile_flow_optional_homography(
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    global: &Transform,
    global_homography: Option<&Homography>,
    exposure: f64,
    noise: &NoiseModel,
    gains: [f32; 3],
    params: TileFlowParams,
) -> Option<TileFlowField> {
    let (bw, bh) = (ref_bin.width, ref_bin.height);
    let t = params.tile_size.max(8);
    let step = (t / 2).max(4);
    if (bw, bh) != (alt_bin.width, alt_bin.height) || bw < t + 2 || bh < t + 2 {
        return None;
    }

    let (a_luma, b_luma, vst_var) = luma_vst_noise(noise, gains, ref_bin.bin);
    let ref_vst = build_ref_vst(&ref_bin.luma, exposure, a_luma, b_luma);
    let pr = box_pyramid(ref_vst, bw, bh, params.max_levels, t);
    let (gw, gh) = grid_shape(bw, bh, t, step);
    let (gxr, gyr) = central_gradients(&pr[0].2, bw, bh);
    let lk_tiles = precompute_lk_tiles(&gxr, &gyr, bw, bh, t, step, gw, gh);
    let alias_guard = precompute_alias_guard(ref_bin, t, step, gw, gh);

    Some(estimate_with_ref_state(
        alt_bin,
        global,
        global_homography,
        exposure,
        a_luma,
        b_luma,
        vst_var,
        &pr,
        &gxr,
        &gyr,
        &lk_tiles,
        &alias_guard,
        ref_bin.bin,
        t,
        step,
        gw,
        gh,
        params,
    ))
}

/// Estimate the local residual [`TileFlowField`] using precomputed reference
/// state from [`TileFlowRef::new`].
///
/// When `exposure` matches `1.0` within `1e-4` (uniform exposure burst), all
/// reference pyramid, gradient, Lucas-Kanade Hessian, and aliasing-guard work
/// is reused directly. For exposure brackets (`extend_dr`), exposure-matched
/// reference VST/pyramid/gradients/Hessians are built while still reusing
/// `cached.alias_guard`.
#[allow(clippy::too_many_arguments)]
pub fn estimate_tile_flow_with_ref(
    cached: &TileFlowRef,
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    global: &Transform,
    exposure: f64,
    noise: &NoiseModel,
    gains: [f32; 3],
    params: TileFlowParams,
) -> Option<TileFlowField> {
    estimate_tile_flow_with_ref_optional_homography(
        cached, ref_bin, alt_bin, global, None, exposure, noise, gains, params,
    )
}

/// Like [`estimate_tile_flow_with_ref`], pre-warping `alt_bin` by
/// `global_homography` when `Some` instead of `global`.
#[allow(clippy::too_many_arguments)]
pub fn estimate_tile_flow_with_ref_optional_homography(
    cached: &TileFlowRef,
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    global: &Transform,
    global_homography: Option<&Homography>,
    exposure: f64,
    noise: &NoiseModel,
    gains: [f32; 3],
    params: TileFlowParams,
) -> Option<TileFlowField> {
    let (bw, bh) = (ref_bin.width, ref_bin.height);
    let t = params.tile_size.max(8);
    let step = (t / 2).max(4);
    if (bw, bh) != (alt_bin.width, alt_bin.height) || bw < t + 2 || bh < t + 2 {
        return None;
    }

    let (a_luma, b_luma, vst_var) = luma_vst_noise(noise, gains, ref_bin.bin);
    let same_grid =
        cached.bw == bw && cached.bh == bh && cached.bin == ref_bin.bin && cached.tile_size == t;
    let same_ref = same_grid
        && (exposure - 1.0).abs() < 1e-4
        && (a_luma - cached.a_luma).abs() <= 1e-12
        && (b_luma - cached.b_luma).abs() <= 1e-12
        && cached.max_levels == params.max_levels;

    if same_ref {
        return Some(estimate_with_ref_state(
            alt_bin,
            global,
            global_homography,
            exposure,
            cached.a_luma,
            cached.b_luma,
            cached.vst_var,
            &cached.pr,
            &cached.gxr,
            &cached.gyr,
            &cached.lk_tiles,
            &cached.alias_guard,
            cached.bin,
            cached.tile_size,
            cached.step,
            cached.gw,
            cached.gh,
            params,
        ));
    }

    let ref_vst = build_ref_vst(&ref_bin.luma, exposure, a_luma, b_luma);
    let pr = box_pyramid(ref_vst, bw, bh, params.max_levels, t);
    let (gw, gh) = grid_shape(bw, bh, t, step);
    let (gxr, gyr) = central_gradients(&pr[0].2, bw, bh);
    let lk_tiles = precompute_lk_tiles(&gxr, &gyr, bw, bh, t, step, gw, gh);
    if same_grid {
        Some(estimate_with_ref_state(
            alt_bin,
            global,
            global_homography,
            exposure,
            a_luma,
            b_luma,
            vst_var,
            &pr,
            &gxr,
            &gyr,
            &lk_tiles,
            &cached.alias_guard,
            cached.bin,
            cached.tile_size,
            cached.step,
            cached.gw,
            cached.gh,
            params,
        ))
    } else {
        let alias_guard = precompute_alias_guard(ref_bin, t, step, gw, gh);
        Some(estimate_with_ref_state(
            alt_bin,
            global,
            global_homography,
            exposure,
            a_luma,
            b_luma,
            vst_var,
            &pr,
            &gxr,
            &gyr,
            &lk_tiles,
            &alias_guard,
            ref_bin.bin,
            t,
            step,
            gw,
            gh,
            params,
        ))
    }
}

#[allow(clippy::too_many_arguments)]
fn estimate_with_ref_state(
    alt_bin: &BinnedPlane,
    global: &Transform,
    global_homography: Option<&Homography>,
    exposure: f64,
    a_luma: f32,
    b_luma: f32,
    vst_var: f32,
    pr: &[(usize, usize, Vec<f32>)],
    gxr: &[f32],
    gyr: &[f32],
    lk_tiles: &[(f32, Option<[[f64; 3]; 3]>)],
    alias_guard: &[f32],
    bin: usize,
    t: usize,
    step: usize,
    gw: usize,
    gh: usize,
    params: TileFlowParams,
) -> TileFlowField {
    let (bw, bh, ref_vst) = (pr[0].0, pr[0].1, &pr[0].2);
    let alt_vst = build_alt_vst(&alt_bin.luma, exposure, a_luma, b_luma);

    // Pre-warp alternate onto reference binned grid via global transform (or
    // homography when fitted) using Lanczos-3 so sub-pixel pre-alignment
    // preserves crisp detail without bilinear attenuation.
    let mut alt_warped = if let Some(h) = global_homography {
        let h_bin = raw_to_bin_homography(h, bin);
        register::warp_plane_homography(
            &alt_vst,
            bw,
            bh,
            bw,
            bh,
            &h_bin,
            Edge::Fill(f32::NAN),
            Kernel::Lanczos3,
        )
    } else {
        let t_bin = raw_to_bin_transform(global, bin);
        register::warp_plane(
            &alt_vst,
            bw,
            bh,
            bw,
            bh,
            &t_bin,
            Edge::Fill(f32::NAN),
            Kernel::Lanczos3,
        )
    };
    alt_warped.par_iter_mut().zip(ref_vst).for_each(|(a, &r)| {
        if !a.is_finite() {
            *a = r;
        }
    });

    // Precompute structure-tensor noise-calibrated tile confidence before
    // finest-level matching so zero-confidence flat tiles (which
    // `regularize_flow` weights by exactly 0.0) skip level-0 block matching
    // and Lucas-Kanade refinement bit-identically.
    let conf_raw = compute_conf_raw(lk_tiles, alias_guard, vst_var, t, params);

    // Build exact 2x2 box pyramid (x_fine = 2 * x_coarse + 0.5).
    let pa = box_pyramid(alt_warped, bw, bh, params.max_levels, t);
    let levels = pr.len().min(pa.len());

    let mut flow_lvl: Vec<[f32; 2]> = Vec::new();
    let mut cur_gw = 0usize;
    let mut cur_gh = 0usize;

    for lvl in (0..levels).rev() {
        let (lw, lh, ref_p) = (pr[lvl].0, pr[lvl].1, &pr[lvl].2);
        let alt_p = &pa[lvl].2;
        let (ngw, ngh) = grid_shape(lw, lh, t, step);
        let (prior, radius) = if flow_lvl.is_empty() {
            (vec![[0.0f32; 2]; ngw * ngh], params.search_coarse)
        } else {
            (
                upsample_flow(&flow_lvl, cur_gw, cur_gh, ngw, ngh, t, step),
                params.search_fine,
            )
        };
        cur_gw = ngw;
        cur_gh = ngh;
        let parabolic = lvl == 0;
        let active_conf = (lvl == 0 && cur_gw == gw && cur_gh == gh).then_some(conf_raw.as_slice());
        flow_lvl = block_match(
            ref_p,
            alt_p,
            lw,
            lh,
            t,
            step,
            &prior,
            active_conf,
            cur_gw,
            cur_gh,
            radius,
            parabolic,
        );
        if lvl > 0 && cur_gw >= 3 && cur_gh >= 3 {
            flow_lvl = median_filter_flow(&flow_lvl, cur_gw, cur_gh);
        }
    }

    // Finest-level inverse-compositional Lucas-Kanade refinement per tile.
    let (w0, h0, ref0) = (pr[0].0, pr[0].1, &pr[0].2);
    let alt0 = &pa[0].2;
    let mut flow_lk = lk_refine(
        ref0,
        alt0,
        gxr,
        gyr,
        lk_tiles,
        &conf_raw,
        w0,
        h0,
        t,
        step,
        &flow_lvl,
        gw,
        gh,
        params.lk_iters,
        params.max_flow_bin,
    );

    // Pre-regularization Global vs. TileFlow arbitration: suppress false period
    // locks and diverged tiles before normalized convolution so bad vectors
    // cannot bleed into adjacent static tiles.
    // On 2x2 Bayer, `[1, 3, 3, 1]/8` luma has 0.390625x the noise energy of a
    // 2x2 box; scale alternate VST variance by exposure for HDR accuracy.
    let bin_filter_factor = if bin == 2 { 0.390_625f32 } else { 1.0f32 };
    let ref_arb_var = vst_var * bin_filter_factor;
    let e_safe = if exposure.is_finite() {
        (exposure as f32).clamp(0.1, 16.0)
    } else {
        1.0
    };
    let alt_arb_var = ref_arb_var / e_safe;

    let mut conf_work = conf_raw.clone();
    arbitrate_against_global(
        ref0,
        alt0,
        w0,
        h0,
        t,
        step,
        gw,
        ref_arb_var,
        alt_arb_var,
        None,
        &mut flow_lk,
        &mut conf_work,
    );

    let (mut flow_reg, mut conf_reg) = regularize_flow(&flow_lk, &conf_work, gw, gh);

    // Post-regularization Global vs. TileFlow arbitration: protect textured
    // static tiles from moving-object flow bleed while allowing `nconv_flow`
    // to smoothly fill low-texture (`conf_raw == 0`) interior regions of
    // parallax foregrounds without creating artificial flow-shear holes.
    arbitrate_against_global(
        ref0,
        alt0,
        w0,
        h0,
        t,
        step,
        gw,
        ref_arb_var,
        alt_arb_var,
        Some(&conf_raw),
        &mut flow_reg,
        &mut conf_reg,
    );

    // Convert binned displacement into raw pixel coordinates.
    let bin_f64 = bin as f64;
    let bin_f32 = bin as f32;
    let flow_raw: Vec<[f32; 2]> = flow_reg
        .into_iter()
        .map(|[u, v]| [u * bin_f32, v * bin_f32])
        .collect();
    let half_bin = (bin - 1) as f64 * 0.5;
    let origin = bin_f64 * ((t - 1) as f64 * 0.5) + half_bin;

    TileFlowField {
        flow: flow_raw,
        confidence: conf_reg,
        gw,
        gh,
        origin_x: origin,
        origin_y: origin,
        step: step as f64 * bin_f64,
    }
}

fn grid_shape(w: usize, h: usize, t: usize, step: usize) -> (usize, usize) {
    (
        (w.saturating_sub(t) / step + 1).max(1),
        (h.saturating_sub(t) / step + 1).max(1),
    )
}

/// Center-preserving 2x2 box pyramid (`x_fine = 2 * x_coarse + 0.5`).
fn box_pyramid(
    base: Vec<f32>,
    w: usize,
    h: usize,
    max_levels: usize,
    tile: usize,
) -> Vec<(usize, usize, Vec<f32>)> {
    let mut levels = vec![(w, h, base)];
    while levels.len() < max_levels {
        let (pw, ph, prev) = levels.last().unwrap();
        let (nw, nh) = (pw / 2, ph / 2);
        if nw < tile + 2 || nh < tile + 2 {
            break;
        }
        let mut next = vec![0.0f32; nw * nh];
        next.par_chunks_mut(nw).enumerate().for_each(|(y, row)| {
            let r0 = &prev[(2 * y) * pw..];
            let r1 = &prev[(2 * y + 1) * pw..];
            for x in 0..nw {
                row[x] = 0.25 * (r0[2 * x] + r0[2 * x + 1] + r1[2 * x] + r1[2 * x + 1]);
            }
        });
        levels.push((nw, nh, next));
    }
    levels
}

/// Bilinearly upsample coarse tile flow (x2) to exact fine tile centers.
fn upsample_flow(
    coarse: &[[f32; 2]],
    cgw: usize,
    cgh: usize,
    gw: usize,
    gh: usize,
    t: usize,
    step: usize,
) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0f32; 2]; gw * gh];
    let half_t = (t as f64 - 1.0) * 0.5;
    let step_f = step as f64;
    for gy in 0..gh {
        let cy_fine = gy as f64 * step_f + half_t;
        let cy_coarse = (cy_fine - 0.5) * 0.5;
        let gyf = ((cy_coarse - half_t) / step_f).clamp(0.0, (cgh - 1) as f64);
        let y0 = (gyf.floor() as usize).min(cgh - 1);
        let y1 = (y0 + 1).min(cgh - 1);
        let ay = gyf - y0 as f64;
        for gx in 0..gw {
            let cx_fine = gx as f64 * step_f + half_t;
            let cx_coarse = (cx_fine - 0.5) * 0.5;
            let gxf = ((cx_coarse - half_t) / step_f).clamp(0.0, (cgw - 1) as f64);
            let x0 = (gxf.floor() as usize).min(cgw - 1);
            let x1 = (x0 + 1).min(cgw - 1);
            let ax = gxf - x0 as f64;

            let c00 = coarse[y0 * cgw + x0];
            let c10 = coarse[y0 * cgw + x1];
            let c01 = coarse[y1 * cgw + x0];
            let c11 = coarse[y1 * cgw + x1];
            let w00 = (1.0 - ax) * (1.0 - ay);
            let w10 = ax * (1.0 - ay);
            let w01 = (1.0 - ax) * ay;
            let w11 = ax * ay;
            let u = 2.0
                * (w00 * f64::from(c00[0])
                    + w10 * f64::from(c10[0])
                    + w01 * f64::from(c01[0])
                    + w11 * f64::from(c11[0]));
            let v = 2.0
                * (w00 * f64::from(c00[1])
                    + w10 * f64::from(c10[1])
                    + w01 * f64::from(c01[1])
                    + w11 * f64::from(c11[1]));
            out[gy * gw + gx] = [u as f32, v as f32];
        }
    }
    out
}

/// Mean-subtracted SSD block matching per tile, with optional 1-D parabolic
/// sub-pixel peak interpolation around the integer winner.
#[allow(clippy::too_many_arguments)]
fn block_match(
    ref_p: &[f32],
    alt_p: &[f32],
    w: usize,
    h: usize,
    t: usize,
    step: usize,
    prior: &[[f32; 2]],
    active_conf: Option<&[f32]>,
    gw: usize,
    gh: usize,
    radius: isize,
    parabolic: bool,
) -> Vec<[f32; 2]> {
    let side = (2 * radius + 1) as usize;
    let min_n = (t * t) / 2;

    (0..gh)
        .into_par_iter()
        .flat_map(|gy| {
            let mut row = vec![[0.0f32; 2]; gw];
            let mut costs = vec![f64::INFINITY; side * side];
            let oy = gy * step;
            let y_end = (oy + t).min(h);
            for (gx, out_slot) in row.iter_mut().enumerate().take(gw) {
                let idx = gy * gw + gx;
                if let Some(conf) = active_conf
                    && conf[idx] <= 0.0
                {
                    *out_slot = prior[idx];
                    continue;
                }
                let ox = gx * step;
                let x_end = (ox + t).min(w);
                let [pf_x, pf_y] = prior[idx];
                let px = pf_x.round() as isize;
                let py = pf_y.round() as isize;
                let mut best = f64::INFINITY;
                let mut bix = radius as usize;
                let mut biy = radius as usize;
                let mut bdx = px;
                let mut bdy = py;

                for (iy, dy_off) in (-radius..=radius).enumerate() {
                    let dy = py + dy_off;
                    let yy_start = (oy as isize).max(-dy);
                    let yy_end = (y_end as isize).min(h as isize - dy);
                    if yy_start >= yy_end {
                        costs[iy * side..(iy + 1) * side].fill(f64::INFINITY);
                        continue;
                    }
                    let y0 = yy_start as usize;
                    let y1 = yy_end as usize;
                    let y_rows = y1 - y0;

                    for (ix, dx_off) in (-radius..=radius).enumerate() {
                        let dx = px + dx_off;
                        let xx_start = (ox as isize).max(-dx);
                        let xx_end = (x_end as isize).min(w as isize - dx);
                        let c = if xx_start < xx_end {
                            let x0 = xx_start as usize;
                            let row_len = (xx_end - xx_start) as usize;
                            let n = y_rows * row_len;
                            if n >= min_n {
                                let ax0 = (xx_start + dx) as usize;
                                let mut s = 0.0f32;
                                let mut sr = 0.0f32;
                                if row_len == 16 {
                                    for yy in y0..y1 {
                                        let ay = (yy as isize + dy) as usize;
                                        let a16: &[f32; 16] = alt_p
                                            [ay * w + ax0..ay * w + ax0 + 16]
                                            .try_into()
                                            .unwrap();
                                        let r16: &[f32; 16] = ref_p[yy * w + x0..yy * w + x0 + 16]
                                            .try_into()
                                            .unwrap();
                                        let mut rs = 0.0f32;
                                        let mut rsr = 0.0f32;
                                        for k in 0..16 {
                                            let d = a16[k] - r16[k];
                                            rs += d * d;
                                            rsr += d;
                                        }
                                        s += rs;
                                        sr += rsr;
                                    }
                                } else {
                                    for yy in y0..y1 {
                                        let ay = (yy as isize + dy) as usize;
                                        let a_slice = &alt_p[ay * w + ax0..ay * w + ax0 + row_len];
                                        let r_slice = &ref_p[yy * w + x0..yy * w + x0 + row_len];
                                        for (&av, &rv) in a_slice.iter().zip(r_slice) {
                                            let d = av - rv;
                                            s += d * d;
                                            sr += d;
                                        }
                                    }
                                }
                                let nf = n as f64;
                                let s64 = f64::from(s);
                                let sr64 = f64::from(sr);
                                let bias_free = (s64 - sr64 * sr64 / nf) / nf;
                                bias_free + 1e-9 * ((dx - px).pow(2) + (dy - py).pow(2)) as f64
                            } else {
                                f64::INFINITY
                            }
                        } else {
                            f64::INFINITY
                        };
                        costs[iy * side + ix] = c;
                        if c < best {
                            best = c;
                            bix = ix;
                            biy = iy;
                            bdx = dx;
                            bdy = dy;
                        }
                    }
                }

                let mut fx = bdx as f64;
                let mut fy = bdy as f64;
                if parabolic && best.is_finite() {
                    if bix > 0 && bix + 1 < side {
                        let cl = costs[biy * side + bix - 1];
                        let cc = costs[biy * side + bix];
                        let cr = costs[biy * side + bix + 1];
                        let denom = cl - 2.0 * cc + cr;
                        if cl.is_finite() && cr.is_finite() && denom > 1e-12 {
                            fx += (0.5 * (cl - cr) / denom).clamp(-0.5, 0.5);
                        }
                    }
                    if biy > 0 && biy + 1 < side {
                        let cu = costs[(biy - 1) * side + bix];
                        let cc = costs[biy * side + bix];
                        let cd = costs[(biy + 1) * side + bix];
                        let denom = cu - 2.0 * cc + cd;
                        if cu.is_finite() && cd.is_finite() && denom > 1e-12 {
                            fy += (0.5 * (cu - cd) / denom).clamp(-0.5, 0.5);
                        }
                    }
                }
                *out_slot = [fx as f32, fy as f32];
            }
            row
        })
        .collect()
}

fn central_gradients(plane: &[f32], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    let mut gx = vec![0.0f32; w * h];
    let mut gy = vec![0.0f32; w * h];
    gx.par_chunks_mut(w)
        .zip(gy.par_chunks_mut(w))
        .enumerate()
        .for_each(|(y, (rx, ry))| {
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(h - 1);
            let row = &plane[y * w..];
            let up = &plane[y0 * w..];
            let down = &plane[y1 * w..];
            for x in 0..w {
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(w - 1);
                rx[x] = 0.5 * (row[x1] - row[x0]);
                ry[x] = 0.5 * (down[x] - up[x]);
            }
        });
    (gx, gy)
}

#[inline]
fn sample_bilinear(img: &[f32], w: usize, h: usize, x: f64, y: f64) -> f64 {
    let x = x.clamp(0.0, (w - 1) as f64 - 1e-4);
    let y = y.clamp(0.0, (h - 1) as f64 - 1e-4);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let ax = x - x0 as f64;
    let ay = y - y0 as f64;
    let v00 = f64::from(img[y0 * w + x0]);
    let v10 = f64::from(img[y0 * w + x1]);
    let v01 = f64::from(img[y1 * w + x0]);
    let v11 = f64::from(img[y1 * w + x1]);
    ((v00 * (1.0 - ax) + v10 * ax) * (1.0 - ay)) + ((v01 * (1.0 - ax) + v11 * ax) * ay)
}

/// Precompute per-tile structure-tensor minimum eigenvalue `lam_min` and
/// inverse 3x3 Lucas-Kanade normal matrix for `(u, v, bias)`.
#[allow(clippy::too_many_arguments)]
fn precompute_lk_tiles(
    gxr: &[f32],
    gyr: &[f32],
    w: usize,
    h: usize,
    t: usize,
    step: usize,
    gw: usize,
    gh: usize,
) -> Vec<(f32, Option<[[f64; 3]; 3]>)> {
    (0..gh * gw)
        .into_par_iter()
        .map(|idx| {
            let gy = idx / gw;
            let gx = idx % gw;
            let oy = gy * step;
            let ox = gx * step;
            let y0 = oy.max(1);
            let x0 = ox.max(1);
            let y1 = (oy + t).min(h.saturating_sub(1));
            let x1 = (ox + t).min(w.saturating_sub(1));

            let mut a11 = 0.0f64;
            let mut a12 = 0.0f64;
            let mut a22 = 0.0f64;
            let mut a13 = 0.0f64;
            let mut a23 = 0.0f64;
            let mut n = 0usize;
            for yy in y0..y1 {
                let row = yy * w;
                for xx in x0..x1 {
                    let gx_ = f64::from(gxr[row + xx]);
                    let gy_ = f64::from(gyr[row + xx]);
                    a11 += gx_ * gx_;
                    a12 += gx_ * gy_;
                    a22 += gy_ * gy_;
                    a13 += gx_;
                    a23 += gy_;
                    n += 1;
                }
            }
            if n < 16 {
                return (0.0, None);
            }
            let nf = n as f64;
            let tr = a11 + a22;
            let det2 = a11 * a22 - a12 * a12;
            let disc = (tr * tr * 0.25 - det2).max(0.0).sqrt();
            let lam_min = ((tr * 0.5 - disc) / nf).max(0.0) as f32;

            // Solve 3x3 symmetric normal matrix for (du, dv, dbias) with
            // J = [gx, gy, -1]:
            //   [[a11, a12, -a13], [a12, a22, -a23], [-a13, -a23, n]]
            let minv = inv3x3([
                [a11 + 1e-9, a12, -a13],
                [a12, a22 + 1e-9, -a23],
                [-a13, -a23, nf],
            ]);
            (lam_min, minv)
        })
        .collect()
}

/// Per-tile inverse-compositional Lucas-Kanade with `(u, v, bias)`, using
/// precomputed per-tile inverse normal matrices from [`precompute_lk_tiles`].
#[allow(clippy::too_many_arguments)]
fn lk_refine(
    ref_p: &[f32],
    alt_p: &[f32],
    gxr: &[f32],
    gyr: &[f32],
    lk_tiles: &[(f32, Option<[[f64; 3]; 3]>)],
    conf_raw: &[f32],
    w: usize,
    h: usize,
    t: usize,
    step: usize,
    init: &[[f32; 2]],
    gw: usize,
    gh: usize,
    iters: usize,
    max_flow: f32,
) -> Vec<[f32; 2]> {
    (0..gh * gw)
        .into_par_iter()
        .map(|idx| {
            if conf_raw[idx] <= 0.0 {
                return init[idx];
            }
            let Some(minv) = lk_tiles[idx].1 else {
                return init[idx];
            };
            let gy = idx / gw;
            let gx = idx % gw;
            let oy = gy * step;
            let ox = gx * step;
            let y0 = oy.max(1);
            let x0 = ox.max(1);
            let y1 = (oy + t).min(h.saturating_sub(1));
            let x1 = (ox + t).min(w.saturating_sub(1));
            if x1 <= x0 || y1 <= y0 {
                return init[idx];
            }

            let mut u = f64::from(init[idx][0]);
            let mut v = f64::from(init[idx][1]);
            let limit = f64::from(max_flow);
            let mut ok = true;

            for _ in 0..iters {
                let mut b0 = 0.0f64;
                let mut b1 = 0.0f64;
                let mut b2 = 0.0f64;
                let u_floor = u.floor();
                let v_floor = v.floor();
                let dx = u_floor as isize;
                let dy = v_floor as isize;
                let interior = w >= 2
                    && h >= 2
                    && u.is_finite()
                    && v.is_finite()
                    && x0 as f64 + u >= 0.0
                    && (x1 - 1) as f64 + u <= (w - 2) as f64
                    && y0 as f64 + v >= 0.0
                    && (y1 - 1) as f64 + v <= (h - 2) as f64
                    && x0 as isize + dx >= 0
                    && (x1 - 1) as isize + dx <= (w - 2) as isize
                    && y0 as isize + dy >= 0
                    && (y1 - 1) as isize + dy <= (h - 2) as isize;

                if interior {
                    let ax = (u - u_floor) as f32;
                    let ay = (v - v_floor) as f32;
                    let w00 = (1.0 - ax) * (1.0 - ay);
                    let w10 = ax * (1.0 - ay);
                    let w01 = (1.0 - ax) * ay;
                    let w11 = ax * ay;
                    let ax_start = (x0 as isize + dx) as usize;
                    let len = x1 - x0;
                    for yy in y0..y1 {
                        let ay0 = (yy as isize + dy) as usize;
                        let a_off0 = ay0 * w + ax_start;
                        let a_off1 = a_off0 + w;
                        let r_off = yy * w + x0;
                        let a0 = &alt_p[a_off0..a_off0 + len + 1];
                        let a1 = &alt_p[a_off1..a_off1 + len + 1];
                        let r0 = &ref_p[r_off..r_off + len];
                        let gx0 = &gxr[r_off..r_off + len];
                        let gy0 = &gyr[r_off..r_off + len];
                        let mut rb0 = 0.0f32;
                        let mut rb1 = 0.0f32;
                        let mut rb2 = 0.0f32;
                        for i in 0..len {
                            let sample =
                                w00 * a0[i] + w10 * a0[i + 1] + w01 * a1[i] + w11 * a1[i + 1];
                            let e = sample - r0[i];
                            rb0 += gx0[i] * e;
                            rb1 += gy0[i] * e;
                            rb2 -= e;
                        }
                        b0 += f64::from(rb0);
                        b1 += f64::from(rb1);
                        b2 += f64::from(rb2);
                    }
                } else {
                    for yy in y0..y1 {
                        let row = yy * w;
                        for xx in x0..x1 {
                            let e = sample_bilinear(alt_p, w, h, xx as f64 + u, yy as f64 + v)
                                - f64::from(ref_p[row + xx]);
                            b0 += f64::from(gxr[row + xx]) * e;
                            b1 += f64::from(gyr[row + xx]) * e;
                            b2 -= e;
                        }
                    }
                }
                let du = minv[0][0] * b0 + minv[0][1] * b1 + minv[0][2] * b2;
                let dv = minv[1][0] * b0 + minv[1][1] * b1 + minv[1][2] * b2;
                u -= du;
                v -= dv;
                if !u.is_finite() || !v.is_finite() || u.abs() > limit || v.abs() > limit {
                    ok = false;
                    break;
                }
                if du * du + dv * dv < 1e-6 {
                    break;
                }
            }

            if ok { [u as f32, v as f32] } else { init[idx] }
        })
        .collect()
}

fn inv3x3(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
    let c01 = -(m[1][0] * m[2][2] - m[1][2] * m[2][0]);
    let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
    let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
    if det.abs() < 1e-20 || !det.is_finite() {
        return None;
    }
    let inv = 1.0 / det;
    let c10 = -(m[0][1] * m[2][2] - m[0][2] * m[2][1]);
    let c11 = m[0][0] * m[2][2] - m[0][2] * m[2][0];
    let c12 = -(m[0][0] * m[2][1] - m[0][1] * m[2][0]);
    let c20 = m[0][1] * m[1][2] - m[0][2] * m[1][1];
    let c21 = -(m[0][0] * m[1][2] - m[0][2] * m[1][0]);
    let c22 = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    Some([
        [c00 * inv, c10 * inv, c20 * inv],
        [c01 * inv, c11 * inv, c21 * inv],
        [c02 * inv, c12 * inv, c22 * inv],
    ])
}

fn median_filter_flow(flow: &[[f32; 2]], gw: usize, gh: usize) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0f32; 2]; gw * gh];
    if gw == 0 || gh == 0 {
        return out;
    }
    out.par_chunks_mut(gw).enumerate().for_each(|(gy, row)| {
        let mut xs = [0.0f32; 9];
        let mut ys = [0.0f32; 9];
        for (gx, slot) in row.iter_mut().enumerate() {
            let mut n = 0usize;
            for dy in -1isize..=1 {
                let ny = (gy as isize + dy).clamp(0, gh as isize - 1) as usize;
                for dx in -1isize..=1 {
                    let nx = (gx as isize + dx).clamp(0, gw as isize - 1) as usize;
                    let f = flow[ny * gw + nx];
                    xs[n] = f[0];
                    ys[n] = f[1];
                    n += 1;
                }
            }
            xs[..n].sort_unstable_by(f32::total_cmp);
            ys[..n].sort_unstable_by(f32::total_cmp);
            *slot = [xs[n / 2], ys[n / 2]];
        }
    });
    out
}

/// Mean-subtracted tile MSE at global `(0, 0)` and shifted `(u, v)` evaluated
/// over the **exact same** in-bounds pixel subset, returning
/// `(mse_global, mse_flow, bilinear_noise_factor)`.
#[allow(clippy::too_many_arguments)]
fn tile_bias_free_mse_pair(
    ref_p: &[f32],
    alt_p: &[f32],
    w: usize,
    h: usize,
    ox: usize,
    oy: usize,
    t: usize,
    u: f64,
    v: f64,
) -> Option<(f64, f64, f64)> {
    let x1 = (ox + t).min(w);
    let y1 = (oy + t).min(h);
    if x1 <= ox || y1 <= oy {
        return None;
    }
    let len = x1 - ox;
    let n = (y1 - oy) * len;
    if n < 16 {
        return None;
    }

    let u_floor = u.floor();
    let v_floor = v.floor();
    let ax = u - u_floor;
    let ay = v - v_floor;
    let s_bilin = ((1.0 - ax) * (1.0 - ax) + ax * ax) * ((1.0 - ay) * (1.0 - ay) + ay * ay);
    let dx = u_floor as isize;
    let dy = v_floor as isize;

    let interior = w >= 2
        && h >= 2
        && ox as isize + dx >= 0
        && (x1 - 1) as isize + dx <= (w - 2) as isize
        && oy as isize + dy >= 0
        && (y1 - 1) as isize + dy <= (h - 2) as isize;

    let mut sg = 0.0f64;
    let mut srg = 0.0f64;
    let mut sf = 0.0f64;
    let mut srf = 0.0f64;
    let valid_n = if interior {
        let ax32 = ax as f32;
        let ay32 = ay as f32;
        let w00 = (1.0 - ax32) * (1.0 - ay32);
        let w10 = ax32 * (1.0 - ay32);
        let w01 = (1.0 - ax32) * ay32;
        let w11 = ax32 * ay32;
        let ax_start = (ox as isize + dx) as usize;
        for yy in oy..y1 {
            let ay0 = (yy as isize + dy) as usize;
            let a_off0 = ay0 * w + ax_start;
            let a_off1 = a_off0 + w;
            let r_off = yy * w + ox;
            let a0 = &alt_p[a_off0..a_off0 + len + 1];
            let a1 = &alt_p[a_off1..a_off1 + len + 1];
            let ag = &alt_p[r_off..r_off + len];
            let r0 = &ref_p[r_off..r_off + len];
            let mut rsg = 0.0f32;
            let mut rsrg = 0.0f32;
            let mut rsf = 0.0f32;
            let mut rsrf = 0.0f32;
            for i in 0..len {
                let dg = ag[i] - r0[i];
                rsg += dg * dg;
                rsrg += dg;
                let sample = w00 * a0[i] + w10 * a0[i + 1] + w01 * a1[i] + w11 * a1[i + 1];
                let df = sample - r0[i];
                rsf += df * df;
                rsrf += df;
            }
            sg += f64::from(rsg);
            srg += f64::from(rsrg);
            sf += f64::from(rsf);
            srf += f64::from(rsrf);
        }
        n
    } else {
        let mut cnt = 0usize;
        let max_x = (w - 1) as f64;
        let max_y = (h - 1) as f64;
        for yy in oy..y1 {
            let fy = yy as f64 + v;
            if fy < 0.0 || fy > max_y {
                continue;
            }
            let r_row = &ref_p[yy * w + ox..yy * w + x1];
            let ag_row = &alt_p[yy * w + ox..yy * w + x1];
            for (dx_i, (&rv32, &ag32)) in r_row.iter().zip(ag_row).enumerate() {
                let fx = (ox + dx_i) as f64 + u;
                if fx < 0.0 || fx > max_x {
                    continue;
                }
                let rv = f64::from(rv32);
                let dg = f64::from(ag32) - rv;
                let df = sample_bilinear(alt_p, w, h, fx, fy) - rv;
                sg += dg * dg;
                srg += dg;
                sf += df * df;
                srf += df;
                cnt += 1;
            }
        }
        if cnt < n / 2 {
            return None;
        }
        cnt
    };

    let nf = valid_n as f64;
    let mse_g = ((sg - srg * srg / nf) / nf).max(0.0);
    let mse_f = ((sf - srf * srf / nf) / nf).max(0.0);
    Some((mse_g, mse_f, s_bilin))
}

/// Arbitrate each tile's local residual flow against zero residual (global
/// alignment) using noise-unbiased mean-subtracted tile MSE on the
/// variance-stabilized binned luminance plane.
///
/// Adding `(1 - s_bilin) * alt_var` removes bilinear noise-attenuation bias so
/// white noise never prefers fractional shifts over `(0, 0)`. When
/// `textured_mask` is `Some(conf_raw)` (post-regularization), the large-jump
/// improvement requirement (`keep_jump`) applies only to textured tiles
/// (`conf_raw[idx] > 0`) so smooth interiors of parallax foregrounds keep
/// smooth regularized flow without artificial shear holes.
#[allow(clippy::too_many_arguments)]
fn arbitrate_against_global(
    ref_p: &[f32],
    alt_p: &[f32],
    w: usize,
    h: usize,
    t: usize,
    step: usize,
    gw: usize,
    ref_var: f32,
    alt_var: f32,
    textured_mask: Option<&[f32]>,
    flow: &mut [[f32; 2]],
    conf: &mut [f32],
) {
    let rvar = f64::from(ref_var.max(1e-12));
    let avar = f64::from(alt_var.max(1e-12));
    let pair_var = rvar + avar;
    flow.par_iter_mut()
        .zip(conf.par_iter_mut())
        .enumerate()
        .for_each(|(idx, (f_slot, c_slot))| {
            let [u, v] = *f_slot;
            let mag = f64::from(u).hypot(f64::from(v));
            if !mag.is_finite() {
                *f_slot = [0.0, 0.0];
                *c_slot = 0.0;
                return;
            }
            if mag < 1e-4 {
                return;
            }
            let gy = idx / gw;
            let gx = idx % gw;
            let ox = gx * step;
            let oy = gy * step;
            let Some((mse_g, mse_f, s_bilin)) =
                tile_bias_free_mse_pair(ref_p, alt_p, w, h, ox, oy, t, f64::from(u), f64::from(v))
            else {
                *f_slot = [0.0, 0.0];
                *c_slot = 0.0;
                return;
            };

            let adj_f = mse_f + (1.0 - s_bilin) * avar;

            // 1. Never worse than global (with small noise-calibrated hysteresis).
            let slack = 0.08 * pair_var + 0.02 * mse_g;
            let excess = (adj_f - mse_g).max(0.0);
            let keep_worse = if excess <= slack {
                1.0
            } else {
                let u_t = ((excess - slack) / (3.0 * slack).max(1e-12)).clamp(0.0, 1.0);
                1.0 - u_t * u_t * (3.0 - 2.0 * u_t)
            };

            // 2. Large residual jumps (> 0.6 binned px) on textured tiles must
            //    genuinely improve on global alignment rather than tying on a
            //    periodic texture.
            let check_jump = textured_mask.is_none_or(|m| m[idx] > 0.0);
            let keep_jump = if !check_jump || mag <= 0.6 {
                1.0
            } else {
                let j = ((mag - 0.6) / 0.6).clamp(0.0, 1.0);
                let jump_gate = j * j * (3.0 - 2.0 * j);
                let gain = (mse_g - adj_f) / mse_g.max(pair_var);
                let g = ((gain - 0.03) / 0.09).clamp(0.0, 1.0);
                let gain_ok = g * g * (3.0 - 2.0 * g);
                1.0 - jump_gate * (1.0 - gain_ok)
            };

            let keep = keep_worse.min(keep_jump) as f32;
            if keep < 1.0 {
                f_slot[0] *= keep;
                f_slot[1] *= keep;
                *c_slot *= keep;
            }
        });
}

/// Confidence-weighted normalized convolution with zero-flow prior + outlier
/// suppression so flat tiles fall back smoothly to the global alignment.
fn regularize_flow(
    flow: &[[f32; 2]],
    conf_in: &[f32],
    gw: usize,
    gh: usize,
) -> (Vec<[f32; 2]>, Vec<f32>) {
    let mag_scale = 2.5f32;
    let outlier_tol = 0.35f32;
    let sigma = 2.0f32;
    let prior_weight = 0.5f32;

    let mut conf: Vec<f32> = flow
        .iter()
        .zip(conf_in)
        .map(|(&[u, v], &c)| {
            let mag = u.hypot(v);
            c / (1.0 + (mag / mag_scale).powi(2))
        })
        .collect();

    let smooth = nconv_flow(flow, &conf, gw, gh, sigma, prior_weight);
    for ((f, s), c) in flow.iter().zip(&smooth).zip(&mut conf) {
        let dev = (f[0] - s[0]).hypot(f[1] - s[1]);
        *c *= (-(dev / outlier_tol).powi(2)).exp();
    }
    let fill = nconv_flow(flow, &conf, gw, gh, sigma, prior_weight);
    let out: Vec<[f32; 2]> = flow
        .iter()
        .zip(&fill)
        .zip(&conf)
        .map(|((f, fl), &c)| [c * f[0] + (1.0 - c) * fl[0], c * f[1] + (1.0 - c) * fl[1]])
        .collect();
    (out, conf)
}

fn nconv_flow(
    flow: &[[f32; 2]],
    conf: &[f32],
    gw: usize,
    gh: usize,
    sigma: f32,
    prior_weight: f32,
) -> Vec<[f32; 2]> {
    let r = (3.0 * sigma).ceil().max(1.0) as isize;
    let k: Vec<f32> = (-r..=r)
        .map(|d| (-(d as f32).powi(2) / (2.0 * sigma * sigma)).exp())
        .collect();
    let ksum: f32 = k.iter().sum();
    let kn: Vec<f32> = k.iter().map(|v| v / ksum).collect();
    let peak = kn[r as usize] * kn[r as usize];
    let inv_peak = 1.0 / peak.max(1e-12);

    let blur_zero = |src: &[f32]| -> Vec<f32> {
        if gw == 0 || gh == 0 {
            return Vec::new();
        }
        let mut tmp = vec![0.0f32; gw * gh];
        tmp.par_chunks_mut(gw).enumerate().for_each(|(y, out_row)| {
            let src_row = &src[y * gw..(y + 1) * gw];
            for (x, slot) in out_row.iter_mut().enumerate() {
                let mut s = 0.0f32;
                for (i, &w) in kn.iter().enumerate() {
                    let xx = x as isize + i as isize - r;
                    if xx >= 0 && xx < gw as isize {
                        s += w * src_row[xx as usize];
                    }
                }
                *slot = s;
            }
        });
        let mut dst = vec![0.0f32; gw * gh];
        dst.par_chunks_mut(gw).enumerate().for_each(|(y, out_row)| {
            for (x, slot) in out_row.iter_mut().enumerate() {
                let mut s = 0.0f32;
                for (i, &w) in kn.iter().enumerate() {
                    let yy = y as isize + i as isize - r;
                    if yy >= 0 && yy < gh as isize {
                        s += w * tmp[yy as usize * gw + x];
                    }
                }
                *slot = s * inv_peak;
            }
        });
        dst
    };

    let wsum = blur_zero(conf);
    let cu: Vec<f32> = flow.iter().zip(conf).map(|(f, &c)| f[0] * c).collect();
    let cv: Vec<f32> = flow.iter().zip(conf).map(|(f, &c)| f[1] * c).collect();
    let bu = blur_zero(&cu);
    let bv = blur_zero(&cv);

    bu.iter()
        .zip(&bv)
        .zip(&wsum)
        .map(|((&u, &v), &w)| {
            let d = w + prior_weight;
            [u / d, v / d]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::burst::prepare::bin_to_raw_transform;

    #[test]
    fn tileflow_with_ref_matches_direct_for_shifted_rotated_pair() {
        let (bw, bh, bin) = (96usize, 80usize, 2usize);
        let mut ref_luma = vec![0.0f32; bw * bh];
        let mut hf_var = vec![0.0f32; bw * bh];
        for y in 0..bh {
            for x in 0..bw {
                let fx = x as f64;
                let fy = y as f64;
                let v = 0.18
                    + 0.05 * (fx * 0.21).sin() * (fy * 0.17).cos()
                    + 0.04 * (fx * 0.37 + fy * 0.29).cos()
                    + 0.03 * (fx * 0.11 - fy * 0.43).sin();
                ref_luma[y * bw + x] = v.clamp(0.02, 0.32) as f32;
                hf_var[y * bw + x] =
                    (1e-4 * (1.0 + 0.5 * (fx * 0.13).sin() * (fy * 0.17).cos())) as f32;
            }
        }

        // True motion `ref_bin -> alt_bin`: sub-pixel shift + small rotation.
        let t_true_bin =
            Transform::similarity(1.0, 0.45f64.to_radians(), [48.0, 40.0], [1.35, -0.85]);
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
            hf_var: hf_var.clone(),
            clipped: vec![false; bw * bh],
        };
        let noise = NoiseModel {
            a: [2e-5; 3],
            b: [2e-6; 3],
        };
        let gains = [1.8, 1.0, 1.5];
        let params = TileFlowParams::default();
        let cached = TileFlowRef::new(&ref_bin, &noise, gains, params)
            .expect("reference plane is large enough");

        // Perturbed global estimate so TileFlow must recover real residual
        // shift and rotation across the tile grid.
        let global_bin = Transform::translation(1.0, -0.5);
        let global_raw = bin_to_raw_transform(&global_bin, bin);
        let t_true_raw = bin_to_raw_transform(&t_true_bin, bin);

        for exposure in [1.0f64, 2.0f64] {
            let alt_luma: Vec<f32> = alt_luma_1x.iter().map(|&v| v * exposure as f32).collect();
            let alt_bin = BinnedPlane {
                width: bw,
                height: bh,
                bin,
                rgb: vec![0.0f32; bw * bh * 3],
                luma: alt_luma,
                hf_var: hf_var.clone(),
                clipped: vec![false; bw * bh],
            };

            let direct = estimate_tile_flow(
                &ref_bin,
                &alt_bin,
                &global_raw,
                exposure,
                &noise,
                gains,
                params,
            )
            .expect("direct tile flow");
            let with_ref = estimate_tile_flow_with_ref(
                &cached,
                &ref_bin,
                &alt_bin,
                &global_raw,
                exposure,
                &noise,
                gains,
                params,
            )
            .expect("cached tile flow");

            assert_eq!((with_ref.gw, with_ref.gh), (direct.gw, direct.gh));
            assert_eq!(with_ref.flow.len(), direct.flow.len());
            assert!((with_ref.origin_x - direct.origin_x).abs() < 1e-12);
            assert!((with_ref.origin_y - direct.origin_y).abs() < 1e-12);
            assert!((with_ref.step - direct.step).abs() < 1e-12);

            let max_flow_diff = with_ref
                .flow
                .iter()
                .zip(&direct.flow)
                .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
                .fold(0.0f32, f32::max);
            let max_conf_diff = with_ref
                .confidence
                .iter()
                .zip(&direct.confidence)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_flow_diff < 1e-6,
                "exposure={exposure}: max flow diff {max_flow_diff} >= 1e-6"
            );
            assert!(
                max_conf_diff < 1e-6,
                "exposure={exposure}: max confidence diff {max_conf_diff} >= 1e-6"
            );

            // Confirm the recovered field accurately maps interior points.
            let mut sq_err = 0.0f64;
            let mut cnt = 0usize;
            for y in (32..128).step_by(8) {
                for x in (32..160).step_by(8) {
                    let (gx, gy) = with_ref.map_raw(&global_raw, x as f64, y as f64);
                    let (tx, ty) = t_true_raw.apply(x as f64, y as f64);
                    sq_err += (gx - tx).powi(2) + (gy - ty).powi(2);
                    cnt += 1;
                }
            }
            let rmse = (sq_err / cnt as f64).sqrt();
            assert!(
                rmse < 0.05,
                "exposure={exposure}: interior RMSE {rmse:.4} px exceeds 0.05 px"
            );
        }
    }

    #[test]
    fn arbitration_prevents_periodic_false_lock_on_static_stripes() {
        let (bw, bh, bin) = (128usize, 96usize, 2usize);
        let mut ref_luma = vec![0.0f32; bw * bh];
        let mut alt_luma = vec![0.0f32; bw * bh];
        let hf_var = vec![2e-5f32; bw * bh];

        // Static periodic striped wall on the left + moving high-contrast block
        // (+4 binned px = +8 raw px) on the right.
        for y in 0..bh {
            for x in 0..bw {
                let fx = x as f64;
                let fy = y as f64;
                let stripe = 0.22
                    + 0.12 * (std::f64::consts::TAU * fx / 4.0 + 0.30 * fy).cos()
                    + 0.05 * (std::f64::consts::TAU * fy / 5.0).sin();
                let mut rv = stripe;
                let mut av = stripe;
                if (68..104).contains(&x) && (28..68).contains(&y) {
                    rv = 0.30 + 0.15 * ((fx - 68.0) * 0.56).sin() * ((fy - 28.0) * 0.48).cos();
                }
                if (72..108).contains(&x) && (28..68).contains(&y) {
                    av = 0.30 + 0.15 * ((fx - 72.0) * 0.56).sin() * ((fy - 28.0) * 0.48).cos();
                }
                ref_luma[y * bw + x] = rv.clamp(0.02, 0.8) as f32;
                alt_luma[y * bw + x] = av.clamp(0.02, 0.8) as f32;
            }
        }
        let ref_bin = BinnedPlane {
            width: bw,
            height: bh,
            bin,
            rgb: vec![0.0f32; bw * bh * 3],
            luma: ref_luma,
            hf_var: hf_var.clone(),
            clipped: vec![false; bw * bh],
        };
        let alt_bin = BinnedPlane {
            width: bw,
            height: bh,
            bin,
            rgb: vec![0.0f32; bw * bh * 3],
            luma: alt_luma,
            hf_var,
            clipped: vec![false; bw * bh],
        };
        let noise = NoiseModel {
            a: [3e-5; 3],
            b: [1.5e-5; 3],
        };
        let gains = [1.8, 1.0, 1.5];
        let tf = estimate_tile_flow(
            &ref_bin,
            &alt_bin,
            &Transform::IDENTITY,
            1.0,
            &noise,
            gains,
            TileFlowParams::default(),
        )
        .expect("tile flow");

        // Static periodic striped wall on the left (raw x in 16..120, y in 16..176)
        // must stay tightly anchored to global identity rather than false-locking
        // onto shifted stripe periods or mover bleed.
        let mut max_err = 0.0f64;
        for y in (16..176).step_by(8) {
            for x in (16..120).step_by(8) {
                let (fx, fy) = tf.sample_raw(x as f64, y as f64);
                max_err = max_err.max(fx.hypot(fy));
            }
        }
        assert!(
            max_err < 0.35,
            "arbitrated TileFlow should not false-lock on static periodic stripes: max_err={max_err:.3} px"
        );
    }

    #[test]
    fn arbitration_preserves_smooth_interior_of_parallax_foreground() {
        let (bw, bh, bin) = (96usize, 96usize, 2usize);
        let mut ref_luma = vec![0.10f32; bw * bh];
        let mut alt_luma = vec![0.10f32; bw * bh];
        let hf_var = vec![1e-6f32; bw * bh];

        // A foreground region (56x56 binned px) with a 2-D textured rim around
        // a 24x24 binned-px flat interior shifted by +2.0 binned px (+4.0 raw px):
        // post-regularization arbitration must keep the smooth interior's
        // regularized flow intact rather than snapping it to 0 and creating
        // artificial flow-shear holes.
        let paint = |buf: &mut [f32], shift_x: isize| {
            for y in 20..76 {
                for x in 20..76 {
                    let sx = (x as isize + shift_x).clamp(0, bw as isize - 1) as usize;
                    let inside_smooth = (36..60).contains(&x) && (36..60).contains(&y);
                    let v = if inside_smooth {
                        0.45
                    } else {
                        let fx = x as f64;
                        let fy = y as f64;
                        0.45 + 0.12 * (fx * 0.65).sin() * (fy * 0.61).cos()
                    };
                    buf[y * bw + sx] = v as f32;
                }
            }
        };
        paint(&mut ref_luma, 0);
        paint(&mut alt_luma, 2);

        let ref_bin = BinnedPlane {
            width: bw,
            height: bh,
            bin,
            rgb: vec![0.0f32; bw * bh * 3],
            luma: ref_luma,
            hf_var: hf_var.clone(),
            clipped: vec![false; bw * bh],
        };
        let alt_bin = BinnedPlane {
            width: bw,
            height: bh,
            bin,
            rgb: vec![0.0f32; bw * bh * 3],
            luma: alt_luma,
            hf_var,
            clipped: vec![false; bw * bh],
        };
        let noise = NoiseModel {
            a: [2e-5; 3],
            b: [2e-6; 3],
        };
        let tf = estimate_tile_flow(
            &ref_bin,
            &alt_bin,
            &Transform::IDENTITY,
            1.0,
            &noise,
            [1.8, 1.0, 1.5],
            TileFlowParams::default(),
        )
        .expect("tile flow");

        // Center of the smooth foreground square (raw 96, 96) should retain
        // positive regularized x-flow rather than collapsing to 0.0.
        let (fx, _fy) = tf.sample_raw(96.0, 96.0);
        assert!(
            fx > 1.0,
            "smooth interior of shifted parallax foreground should keep regularized flow, got fx={fx:.3} px"
        );
    }
}
