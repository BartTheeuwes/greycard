//! Stage 4 Backend A: Wronski-style anisotropic Gaussian kernel regression
//! directly from raw CFA photosites (`FusionMode::KernelSplat`).
//!
//! Works uniformly for:
//! - **1x demosaic-free handheld burst merge** ("Clean & Sharp"): fuses
//!   sub-pixel CFA samples directly into native-resolution linear RGB,
//!   eliminating color moire and zippering while reducing noise by `sqrt(N)`.
//! - **1.5x and 2x Multi-Frame Super-Resolution (MFSR)**: recovers genuine
//!   optical high-frequency detail above single-frame Nyquist from handheld
//!   sub-pixel diversity.
//! - **Both 2x2 Bayer and 6x6 X-Trans** (plus monochrome and linear inputs).
//!
//! Streams one frame at a time: memory scales with the output canvas
//! (`num[3]`, `den[3]`, and `eff_weight`), never with frame count `N`.
//!
//! Reference: B. Wronski et al., "Handheld Multi-Frame Super-Resolution",
//! ACM Transactions on Graphics (SIGGRAPH 2019). Written clean-room for
//! greycard.

use std::sync::OnceLock;

use rayon::prelude::*;

use super::align::FrameAlignment;
use super::prepare::{BinnedPlane, SignedPrepared, raw_to_bin_homography, raw_to_bin_transform};
use crate::develop::noise::NoiseModel;
use crate::image::CameraImage;
use crate::merge::{CLIP, Noise};

/// 25th percentile (first quartile) of a chi-square distribution with 3
/// degrees of freedom (`F_chi2_3(1.21253) = 0.25`). Anchoring self-calibration
/// at Q25 instead of the median keeps noise scaling locked to the static
/// background even when 40-55% of the frame contains moving subjects.
const CHI2_3_Q25: f32 = 1.2125;

const EXP_LUT_MAX: f32 = 16.0;
const EXP_LUT_STEPS: usize = 2048;
const EXP_LUT_SCALE: f32 = EXP_LUT_STEPS as f32 / EXP_LUT_MAX;

fn exp_neg_half_lut() -> &'static [f32; EXP_LUT_STEPS + 1] {
    static LUT: OnceLock<Box<[f32; EXP_LUT_STEPS + 1]>> = OnceLock::new();
    LUT.get_or_init(|| {
        let step = EXP_LUT_MAX / EXP_LUT_STEPS as f32;
        let table: Vec<f32> = (0..=EXP_LUT_STEPS)
            .map(|i| (-0.5 * (i as f32 * step)).exp())
            .collect();
        table
            .into_boxed_slice()
            .try_into()
            .expect("exp LUT length matches EXP_LUT_STEPS + 1")
    })
}

/// Fast linearly-interpolated approximation of `exp(-0.5 * quad)` for
/// `quad in [0.0, 16.0]` (maximum absolute error < 2e-6).
#[inline]
pub fn fast_exp_neg_half(quad: f32) -> f32 {
    fast_exp_neg_half_lut(exp_neg_half_lut(), quad)
}

#[inline(always)]
fn fast_exp_neg_half_lut(lut: &[f32; EXP_LUT_STEPS + 1], quad: f32) -> f32 {
    if quad <= 0.0 {
        return 1.0;
    }
    let pos = quad * EXP_LUT_SCALE;
    let idx = pos as usize;
    if idx >= EXP_LUT_STEPS {
        return lut[EXP_LUT_STEPS];
    }
    let frac = pos - idx as f32;
    let a = lut[idx];
    let b = lut[idx + 1];
    a + (b - a) * frac
}

/// Pack exact ellipse bounding half-extents `(rx, ry)` in `1..=3` for the
/// Mahalanobis cutoff `quad <= 16.0` into one byte: `(rx << 4) | ry`.
#[inline]
fn ellipse_radii_packed([ka, kb, kc]: [f32; 3]) -> u8 {
    let det = (ka * kc - kb * kb).max(1e-12);
    let inv_det = 16.0 / det;
    let rx_f = (kc * inv_det).max(0.0).sqrt().ceil();
    let ry_f = (ka * inv_det).max(0.0).sqrt().ceil();
    let rx = if rx_f.is_finite() {
        rx_f.clamp(1.0, 3.0) as u8
    } else {
        3
    };
    let ry = if ry_f.is_finite() {
        ry_f.clamp(1.0, 3.0) as u8
    } else {
        3
    };
    (rx << 4) | ry
}

/// Tunable parameters for structure-tensor anisotropic kernels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KernelParams {
    /// Base detail standard deviation in raw pixels.
    pub k_detail: f32,
    /// Elongation factor along strong edges.
    pub k_stretch: f32,
    /// Narrowing factor across strong edges.
    pub k_shrink: f32,
    /// Isotropic standard deviation in flat noise-dominated areas (raw px).
    pub k_denoise: f32,
    /// Edge SNR below which a region is treated as flat.
    pub snr_lo: f32,
    /// Edge SNR above which a region is treated as pure detail.
    pub snr_hi: f32,
    /// Structure-tensor integration Gaussian sigma (binned px).
    pub tensor_sigma: f32,
    /// Extra spatial smoothing where few frames survived robustness.
    pub low_count_boost: f32,
}

/// Choose safe [`KernelParams`] and effective per-tone frame count for
/// [`estimate_kernels_full`].
///
/// On a uniform-exposure burst every brightness level receives all `N` frames,
/// so default tight MFSR kernels (`k_detail = 0.24`) sample all R/G/B Bayer
/// phases densely. On a multi-stop exposure bracket (e.g., 5 frames across
/// `[-2, -1, 0, +1, +2] EV`), each brightness zone (highlights, midtones, or
/// shadows) is dominated by only ~1–1.5 frames; splatting a single Bayer CFA
/// frame with `sigma ~ 0.12-0.17` raw px leaves uncovered gaps between the
/// 2-px-spaced R/B photosites, causing Bayer checkerboard mesh and isolated
/// green/magenta chroma speckles. Widening `k_detail` smoothly when per-tone
/// effective frame count drops below `3.5` guarantees hole-free Bayer coverage
/// on both CPU and Metal GPU while leaving uniform bursts 100% untouched.
pub fn kernel_params_for_burst(
    exposures: &[f64],
    weights: &[f32],
    extend_dr: bool,
    scale: f32,
) -> (KernelParams, usize) {
    let active_count = weights.iter().filter(|&&w| w > 0.0).count().max(1);
    let mut params = KernelParams::default();
    if !extend_dr || exposures.len() != weights.len() || active_count <= 1 {
        return (params, active_count);
    }

    let mut min_e = f64::INFINITY;
    let mut max_e = 0.0f64;
    let mut sum_w_sh = 0.0f64;
    let mut sum_w2_sh = 0.0f64;
    for (&e, &w) in exposures.iter().zip(weights) {
        if w > 0.0 && e.is_finite() && e > 0.0 {
            min_e = min_e.min(e);
            max_e = max_e.max(e);
            let ws = f64::from(w) * e * e;
            sum_w_sh += ws;
            sum_w2_sh += ws * ws;
        }
    }
    if !(min_e.is_finite() && max_e > min_e * 1.35) {
        return (params, active_count);
    }

    let n_shadow = if sum_w2_sh > 0.0 {
        (sum_w_sh * sum_w_sh / sum_w2_sh) as f32
    } else {
        1.0
    };
    let n_highlight: f32 = exposures
        .iter()
        .zip(weights)
        .filter(|&(&e, &w)| w > 0.0 && e <= min_e * 1.42)
        .map(|(_, &w)| w)
        .sum();
    let n_mid: f32 = exposures
        .iter()
        .zip(weights)
        .filter(|&(&e, &w)| w > 0.0 && (0.70..=1.42).contains(&e))
        .map(|(_, &w)| w)
        .sum();
    let n_eff_tone = n_shadow.min(n_highlight.max(1.0)).min(n_mid.max(1.0));

    let sparse = ((3.5 - n_eff_tone) / 2.5).clamp(0.0, 1.0);
    if sparse > 0.0 {
        // Ensure `s_across >= ~0.58` raw px on single-frame-per-EV HDR brackets
        // so 2-px-spaced Bayer R/B sites overlap smoothly without holes or
        // channel-mismatch speckles.
        let target_kd = if scale > 1.0 { 0.68 } else { 0.56 };
        params.k_detail += sparse * (target_kd - params.k_detail);
        params.k_shrink = 1.4 - sparse * 0.28;
        params.k_stretch = 1.9 - sparse * 0.50;
    }
    let eff_n = (n_eff_tone.round() as usize).clamp(1, active_count);
    (params, eff_n)
}

impl Default for KernelParams {
    fn default() -> Self {
        Self {
            k_detail: 0.24,
            k_stretch: 1.9,
            k_shrink: 1.4,
            k_denoise: 1.20,
            snr_lo: 1.1,
            snr_hi: 3.0,
            tensor_sigma: 1.2,
            low_count_boost: 0.6,
        }
    }
}

/// Per-binned-pixel inverse covariance `[A, B, C]` in raw pixel^-2 units:
/// `d^T Omega^-1 d = A dx^2 + 2 B dx dy + C dy^2`.
#[derive(Debug, Clone)]
pub struct KernelField {
    pub inv_cov: Vec<[f32; 3]>,
    pub width: usize,
    pub height: usize,
    pub bin: usize,
}

/// Estimate anisotropic Gaussian inverse-covariance kernels from the reference
/// frame's full-resolution white-balanced luminance (`ref_rgb`) and noise model.
///
/// Computing gradients at full raw resolution before smoothing the structure
/// tensor ensures near-Nyquist and super-Nyquist detail (such as 2-pixel-period
/// stripes or Siemens stars) is never cancelled out by 2x2 binning into a false
/// "flat" classification.
///
/// Processes the image in 256-row horizontal bands with exact clamped borders
/// so working memory stays cache-resident and bounded regardless of sensor
/// height while matching the unbanded dual-scale structure-tensor equations.
#[allow(clippy::too_many_arguments)]
pub fn estimate_kernels_full(
    ref_rgb: &[f32],
    width: usize,
    height: usize,
    noise: &NoiseModel,
    gains: [f32; 3],
    n_frames: usize,
    scale: f32,
    params: KernelParams,
) -> KernelField {
    if width == 0 || height == 0 {
        return KernelField {
            inv_cov: Vec::new(),
            width,
            height,
            bin: 1,
        };
    }

    const BAND: usize = 256;
    let sigma_raw = (params.tensor_sigma * 1.25).max(1.0);
    let (r_tensor, k_tensor) = gaussian_kernel_1d(sigma_raw);
    let (r_mu, k_mu) = gaussian_kernel_1d(3.0);
    let gray_pad = r_mu.max(r_tensor + 1);

    let bal_noise = noise.after_gains(gains);
    let a_mean = 0.25 * bal_noise.a[0] + 0.50 * bal_noise.a[1] + 0.25 * bal_noise.a[2];
    let b_mean = 0.25 * bal_noise.b[0] + 0.50 * bal_noise.b[1] + 0.25 * bal_noise.b[2];

    let (kd, stretch, shrink) = if scale > 1.0 {
        // Super-resolution (>1x) needs tighter detail kernels to preserve
        // above-Nyquist frequencies recovered from sub-pixel shifts, while
        // respecting widened `params.k_detail` when per-tone frame support is
        // sparse (e.g., a 3-5 frame multi-stop HDR bracket).
        let mut kd_sr = params.k_detail;
        if n_frames > 1 {
            let factor = scale.min((n_frames as f32).sqrt()).sqrt();
            kd_sr = (kd_sr / factor).max(0.30 / scale);
        }
        (kd_sr, params.k_stretch.min(1.4), params.k_shrink.min(1.4))
    } else {
        (params.k_detail, params.k_stretch, params.k_shrink)
    };
    // Keep full isotropic spatial denoising width in genuinely noise-dominated
    // flat regions (snr <= snr_lo) rather than shrinking with 1/sqrt(N), so
    // Bayer R/B photosites (spaced 2 px apart) keep even multi-frame support.
    let s_flat = params.k_denoise.max(kd);
    let inv_snr_span = 1.0 / (params.snr_hi - params.snr_lo).max(1e-4);

    let max_pad_h = (BAND + 2 * gray_pad).min(height);
    let max_t_h = (BAND + 2 * r_tensor).min(height);
    let max_mu_h = (BAND + 2 * r_mu).min(height);

    let mut gray = vec![0.0f32; max_pad_h * width];
    let mut t_tmp = vec![[0.0f32; 6]; max_t_h * width];
    let mut mu_tmp = vec![0.0f32; max_mu_h * width];
    let mut inv_cov = vec![[0.0f32; 3]; width * height];

    let h_m1 = height as isize - 1;
    let w_m1 = width as isize - 1;
    let r_tensor_i = r_tensor as isize;
    let r_mu_i = r_mu as isize;
    let kt_len = k_tensor.len();

    let mut y_start = 0usize;
    while y_start < height {
        let y_end = (y_start + BAND).min(height);
        let pad_top = y_start.saturating_sub(gray_pad);
        let pad_bot = (y_end + gray_pad).min(height);
        let pad_h = pad_bot - pad_top;

        let t_top = y_start.saturating_sub(r_tensor);
        let t_bot = (y_end + r_tensor).min(height);
        let t_h = t_bot - t_top;

        let mu_top = y_start.saturating_sub(r_mu);
        let mu_bot = (y_end + r_mu).min(height);
        let mu_h = mu_bot - mu_top;

        // 1. White-balanced luminance at full raw resolution for `[pad_top..pad_bot]`.
        let gray_band = &mut gray[..pad_h * width];
        let rgb_band = &ref_rgb[pad_top * width * 3..pad_bot * width * 3];
        gray_band
            .par_chunks_mut(width)
            .zip(rgb_band.par_chunks(width * 3))
            .for_each(|(g_row, rgb_row)| {
                let (rgb_px, _) = rgb_row.as_chunks::<3>();
                for (dst, p) in g_row.iter_mut().zip(rgb_px) {
                    *dst =
                        (0.25 * p[0] * gains[0] + 0.50 * p[1] * gains[1] + 0.25 * p[2] * gains[2])
                            .max(0.0);
                }
            });

        // 2. Dual-scale structure tensor `[nxx, nxy, nyy, sxx, sxy, syy]` fused
        //    with its horizontal Gaussian pass over `[t_top..t_bot]`:
        //    - Centered 1-px finite-difference tensor peaks at Nyquist
        //      (0.5 cyc/px), so fine stripes, spokes, and super-Nyquist texture
        //      are never misclassified as flat noise.
        //    - Smooth 3x3 Sobel tensor vanishes near Nyquist, so directional
        //      elongation (`aniso`, `theta`) engages only on clean resolved
        //      edges and naturally stays tight and isotropic where single-frame
        //      demosaic orientation could be aliased.
        let gray_slice: &[f32] = gray_band;
        let t_band = &mut t_tmp[..t_h * width];
        t_band.par_chunks_mut(width).enumerate().for_each_init(
            || vec![[0.0f32; 6]; width],
            |row_raw, (local_ty, dst_row)| {
                let ty = t_top + local_ty;
                let ym = ty.saturating_sub(1) - pad_top;
                let yc = ty - pad_top;
                let yp = (ty + 1).min(height - 1) - pad_top;
                let up = &gray_slice[ym * width..(ym + 1) * width];
                let row = &gray_slice[yc * width..(yc + 1) * width];
                let down = &gray_slice[yp * width..(yp + 1) * width];

                let compute_col = |x: usize, xm: usize, xp: usize| -> [f32; 6] {
                    let c = row[x];
                    let dxf = row[xp] - c;
                    let dyf = down[x] - c;
                    let dxb = c - row[xm];
                    let dyb = c - up[x];
                    let nxx = 0.5 * (dxf * dxf + dxb * dxb);
                    let nxy = 0.5 * (dxf * dyf + dxb * dyb);
                    let nyy = 0.5 * (dyf * dyf + dyb * dyb);
                    let sx = ((up[xp] + 2.0 * row[xp] + down[xp])
                        - (up[xm] + 2.0 * row[xm] + down[xm]))
                        * 0.125;
                    let sy = ((down[xm] + 2.0 * down[x] + down[xp])
                        - (up[xm] + 2.0 * up[x] + up[xp]))
                        * 0.125;
                    [nxx, nxy, nyy, sx * sx, sx * sy, sy * sy]
                };

                if width == 1 {
                    row_raw[0] = compute_col(0, 0, 0);
                } else {
                    row_raw[0] = compute_col(0, 0, 1);
                    for (i, slot) in row_raw[1..width - 1].iter_mut().enumerate() {
                        let x = i + 1;
                        *slot = compute_col(x, x - 1, x + 1);
                    }
                    row_raw[width - 1] = compute_col(width - 1, width - 2, width - 1);
                }

                if width > 2 * r_tensor {
                    for (x, slot) in dst_row[..r_tensor].iter_mut().enumerate() {
                        let mut acc = [0.0f32; 6];
                        for (i, &kv) in k_tensor.iter().enumerate() {
                            let xx = (x as isize + i as isize - r_tensor_i).clamp(0, w_m1) as usize;
                            add_scaled_6(&mut acc, &row_raw[xx], kv);
                        }
                        *slot = acc;
                    }
                    for (offset, slot) in dst_row[r_tensor..width - r_tensor].iter_mut().enumerate()
                    {
                        let window = &row_raw[offset..offset + kt_len];
                        let mut acc = [0.0f32; 6];
                        for (&kv, v) in k_tensor.iter().zip(window) {
                            add_scaled_6(&mut acc, v, kv);
                        }
                        *slot = acc;
                    }
                    for (dx, slot) in dst_row[width - r_tensor..width].iter_mut().enumerate() {
                        let x = width - r_tensor + dx;
                        let mut acc = [0.0f32; 6];
                        for (i, &kv) in k_tensor.iter().enumerate() {
                            let xx = (x as isize + i as isize - r_tensor_i).clamp(0, w_m1) as usize;
                            add_scaled_6(&mut acc, &row_raw[xx], kv);
                        }
                        *slot = acc;
                    }
                } else {
                    for (x, slot) in dst_row.iter_mut().enumerate().take(width) {
                        let mut acc = [0.0f32; 6];
                        for (i, &kv) in k_tensor.iter().enumerate() {
                            let xx = (x as isize + i as isize - r_tensor_i).clamp(0, w_m1) as usize;
                            add_scaled_6(&mut acc, &row_raw[xx], kv);
                        }
                        *slot = acc;
                    }
                }
            },
        );

        // 3. Horizontal Gaussian blur (`sigma = 3.0`) on `gray` for `mu` over
        //    `[mu_top..mu_bot]`.
        let mu_band = &mut mu_tmp[..mu_h * width];
        let gray_mu_start = (mu_top - pad_top) * width;
        let gray_mu_src = &gray_slice[gray_mu_start..gray_mu_start + mu_h * width];
        mu_band
            .par_chunks_mut(width)
            .zip(gray_mu_src.par_chunks(width))
            .for_each(|(dst, row)| blur_row_1d(row, dst, &k_mu, r_mu));

        // 4. Vertical Gaussian blur of the 6 tensor channels and `mu` (writing
        //    only `[y_start..y_end]`), fused with inverse-covariance estimation.
        let t_slice: &[[f32; 6]] = t_band;
        let mu_slice: &[f32] = mu_band;
        let neg_ln_shrink = -shrink.ln();
        let ln_stretch = stretch.ln();
        let inv_s_flat2 = 1.0 / (s_flat * s_flat);
        inv_cov[y_start * width..y_end * width]
            .par_chunks_mut(width)
            .enumerate()
            .for_each_init(
                || (vec![[0.0f32; 6]; width], vec![0.0f32; width]),
                |(acc_t, acc_mu), (dy, out_row)| {
                    let y = y_start + dy;
                    acc_t.fill([0.0; 6]);
                    let t_interior = y >= r_tensor && y + r_tensor < height;
                    for (i, &kv) in k_tensor.iter().enumerate() {
                        let gy = if t_interior {
                            y + i - r_tensor
                        } else {
                            (y as isize + i as isize - r_tensor_i).clamp(0, h_m1) as usize
                        };
                        let local_ty = gy - t_top;
                        let src_row = &t_slice[local_ty * width..(local_ty + 1) * width];
                        for (a, s) in acc_t.iter_mut().zip(src_row) {
                            add_scaled_6(a, s, kv);
                        }
                    }

                    acc_mu.fill(0.0);
                    let m_interior = y >= r_mu && y + r_mu < height;
                    for (i, &kv) in k_mu.iter().enumerate() {
                        let gy = if m_interior {
                            y + i - r_mu
                        } else {
                            (y as isize + i as isize - r_mu_i).clamp(0, h_m1) as usize
                        };
                        let local_my = gy - mu_top;
                        let src_row = &mu_slice[local_my * width..(local_my + 1) * width];
                        for (a, &s) in acc_mu.iter_mut().zip(src_row) {
                            *a += kv * s;
                        }
                    }

                    for ((dst, t), &mu_v) in out_row.iter_mut().zip(acc_t.iter()).zip(acc_mu.iter())
                    {
                        let [njxx, njxy, njyy, xx, xy, yy] = *t;
                        // Flatness from Nyquist-sensitive 1-px tensor (var = 2 * var_gray).
                        let nt = njxx + njyy;
                        let nd = ((njxx - njyy) * (njxx - njyy) + 4.0 * njxy * njxy)
                            .max(0.0)
                            .sqrt();
                        let l1_nyq = 0.5 * (nt + nd);

                        let var_gray = (a_mean * mu_v.max(0.0) + b_mean).max(1e-12);
                        let snr = (l1_nyq / (var_gray * 2.0).max(1e-20)).sqrt();
                        let flat = ((params.snr_hi - snr) * inv_snr_span).clamp(0.0, 1.0);
                        if flat >= 1.0 {
                            *dst = [inv_s_flat2, 0.0, inv_s_flat2];
                            continue;
                        }

                        // Edge direction & anisotropy from Sobel tensor, damped where
                        // Nyquist energy greatly exceeds resolved Sobel edge energy.
                        let tr = xx + yy;
                        let dx_t = xx - yy;
                        let dy_t = 2.0 * xy;
                        let disc = (dx_t * dx_t + dy_t * dy_t).max(0.0).sqrt();
                        let l1 = 0.5 * (tr + disc);
                        let l2 = (0.5 * (tr - disc)).max(0.0);
                        // Resolved-edge gate: 1 on clean low/mid-freq edges, -> 0 on
                        // Nyquist/super-Nyquist oscillations where Sobel vanishes.
                        let resolved = (4.0 * l1 / (l1_nyq + 1e-12)).clamp(0.0, 1.0);
                        let aniso =
                            ((l1 - l2) / (l1 + l2).max(1e-20)).clamp(0.0, 1.0).sqrt() * resolved;

                        let s_across = kd * (aniso * neg_ln_shrink).exp();
                        let s_along = kd * (aniso * ln_stretch).exp();
                        let s1 = (1.0 - flat) * s_across + flat * s_flat;
                        let s2 = (1.0 - flat) * s_along + flat * s_flat;
                        let i1 = 1.0 / (s1 * s1);
                        let i2 = 1.0 / (s2 * s2);
                        // Exact half-angle identities for 2*theta = atan2(2*xy, xx - yy):
                        // cos^2(t) = (1 + cos 2t)/2, sin^2(t) = (1 - cos 2t)/2,
                        // cos(t) sin(t) = (sin 2t)/2.
                        let (cos_2t, sin_2t) = if disc > 1e-20 {
                            let inv_d = 1.0 / disc;
                            (dx_t * inv_d, dy_t * inv_d)
                        } else {
                            (1.0, 0.0)
                        };
                        let sum_half = 0.5 * (i1 + i2);
                        let diff_half = 0.5 * (i1 - i2);
                        let a = sum_half + diff_half * cos_2t;
                        let b = diff_half * sin_2t;
                        let c = sum_half - diff_half * cos_2t;
                        *dst = [a, b, c];
                    }
                },
            );

        y_start = y_end;
    }

    KernelField {
        inv_cov,
        width,
        height,
        bin: 1,
    }
}

/// Estimate anisotropic Gaussian inverse-covariance kernels from the reference
/// frame's binned luminance and noise model.
pub fn estimate_kernels(
    ref_bin: &BinnedPlane,
    noise: &NoiseModel,
    gains: [f32; 3],
    eff_frames: Option<&[f32]>,
    n_frames: usize,
    scale: f32,
    params: KernelParams,
) -> KernelField {
    let (w, h) = (ref_bin.width, ref_bin.height);
    let gray = &ref_bin.luma;
    let (gx, gy) = sobel_3x3(gray, w, h);

    let gxx: Vec<f32> = gx.par_iter().map(|&v| v * v).collect();
    let gxy: Vec<f32> = gx.par_iter().zip(&gy).map(|(&x, &y)| x * y).collect();
    let gyy: Vec<f32> = gy.par_iter().map(|&v| v * v).collect();

    let jxx = gaussian_blur(&gxx, w, h, params.tensor_sigma);
    let jxy = gaussian_blur(&gxy, w, h, params.tensor_sigma);
    let jyy = gaussian_blur(&gyy, w, h, params.tensor_sigma);
    let mu = gaussian_blur(gray, w, h, 2.0);

    let n_sites = (ref_bin.bin * ref_bin.bin) as f32;
    let bal_noise = noise.after_gains(gains);
    let a_mean = (0.25 * bal_noise.a[0] + 0.50 * bal_noise.a[1] + 0.25 * bal_noise.a[2]) / n_sites;
    let b_mean = (0.25 * bal_noise.b[0] + 0.50 * bal_noise.b[1] + 0.25 * bal_noise.b[2]) / n_sites;

    let mut kd = params.k_detail;
    if scale > 1.0 && n_frames > 1 {
        let factor = scale.min((n_frames as f32).sqrt()).sqrt();
        kd = (kd / factor).max(0.5 / scale);
    }

    let inv_snr_span = 1.0 / (params.snr_hi - params.snr_lo).max(1e-4);
    let inv_cov: Vec<[f32; 3]> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let xx = jxx[i];
            let xy = jxy[i];
            let yy = jyy[i];
            let tr = xx + yy;
            let disc = ((xx - yy) * (xx - yy) + 4.0 * xy * xy).max(0.0).sqrt();
            let l1 = 0.5 * (tr + disc);
            let l2 = (0.5 * (tr - disc)).max(0.0);
            let theta = 0.5 * (2.0 * xy).atan2(xx - yy);

            // Variance of Sobel/8 gradient of the binned luminance plane.
            let var_gray = (a_mean * mu[i].max(0.0) + b_mean).max(1e-12);
            let var_grad = var_gray * (12.0 / 64.0);
            let snr = (l1 / var_grad.max(1e-20)).sqrt();
            let flat = ((params.snr_hi - snr) * inv_snr_span).clamp(0.0, 1.0);
            let aniso = ((l1 - l2) / (l1 + l2).max(1e-20)).clamp(0.0, 1.0).sqrt();

            let s_across = kd / params.k_shrink.powf(aniso);
            let s_along = kd * params.k_stretch.powf(aniso);
            let mut s_flat = params.k_denoise;
            if let Some(fc) = eff_frames
                && n_frames > 1
            {
                let few = (1.0 - (fc[i] - 1.0) / (n_frames as f32 - 1.0).max(1.0)).clamp(0.0, 1.0);
                s_flat *= 1.0 + params.low_count_boost * few;
            }
            let s1 = (1.0 - flat) * s_across + flat * s_flat;
            let s2 = (1.0 - flat) * s_along + flat * s_flat;
            let (sin_t, cos_t) = theta.sin_cos();
            let i1 = 1.0 / (s1 * s1);
            let i2 = 1.0 / (s2 * s2);
            let a = cos_t * cos_t * i1 + sin_t * sin_t * i2;
            let b = cos_t * sin_t * (i1 - i2);
            let c = sin_t * sin_t * i1 + cos_t * cos_t * i2;
            [a, b, c]
        })
        .collect();

    KernelField {
        inv_cov,
        width: w,
        height: h,
        bin: ref_bin.bin,
    }
}

/// Parameters for noise-calibrated aliasing-aware motion robustness.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RobustnessParams {
    /// Lower chi-square normalized residual threshold (`R = 1` at or below).
    pub t_lo: f32,
    /// Upper chi-square normalized residual threshold (`R = 0` at or above).
    pub t_hi: f32,
    /// Extra tolerated variance multiplier for local aliased texture
    /// (`alpha * min(signal_var_ref, signal_var_alt)`).
    pub texture_tolerance: f32,
    /// Spatial Gaussian blur sigma applied after 3x3 min-erosion (binned px).
    pub blur_sigma: f32,
    /// When true, also check unblurred 3x3 patch luma MSE gated by local
    /// signal variance so swaying foliage / fine out-of-phase texture motion
    /// is rejected back to the crisp reference frame without affecting flat
    /// denoising.
    pub sharp_motion_guard: bool,
}

impl Default for RobustnessParams {
    fn default() -> Self {
        Self {
            t_lo: 2.5,
            t_hi: 4.5,
            texture_tolerance: 0.25,
            blur_sigma: 1.0,
            sharp_motion_guard: false,
        }
    }
}

/// Precomputed reference-frame local statistics for
/// [`compute_robustness_with_ref`].
///
/// Building this once from `ref_bin` avoids repeating the reference 3x3 box
/// blurs (`hf_var`, local means, and local signal variances) on every alternate
/// frame in a burst.
#[derive(Debug, Clone)]
pub struct RobustnessRef {
    width: usize,
    height: usize,
    hf_r_3: Vec<f32>,
    mu_r: [Vec<f32>; 3],
    sv_r: [Vec<f32>; 3],
    luma_min_3: Vec<f32>,
    luma_max_3: Vec<f32>,
}

impl RobustnessRef {
    /// Precompute 3x3 local means, local variances, local luma min/max
    /// envelopes, and smoothed intra-cell high-frequency energy for `ref_bin`.
    pub fn new(ref_bin: &BinnedPlane) -> Self {
        let (w, h) = (ref_bin.width, ref_bin.height);
        let n = w * h;
        if n == 0 {
            return Self {
                width: w,
                height: h,
                hf_r_3: Vec::new(),
                mu_r: [Vec::new(), Vec::new(), Vec::new()],
                sv_r: [Vec::new(), Vec::new(), Vec::new()],
                luma_min_3: Vec::new(),
                luma_max_3: Vec::new(),
            };
        }
        let hf_r_3 = box_blur_3x3(&ref_bin.hf_var, w, h);

        let mut ref_r = vec![0.0f32; n];
        let mut ref_b = vec![0.0f32; n];
        ref_r
            .par_iter_mut()
            .zip(ref_b.par_iter_mut())
            .zip(ref_bin.rgb.par_chunks_exact(3))
            .for_each(|((r, b), px)| {
                *r = px[0];
                *b = px[2];
            });

        let (mu_r0, sv_r0) = box_blur_mean_and_var(&ref_r, w, h);
        let (mu_r1, sv_r1) = box_blur_mean_and_var(&ref_bin.luma, w, h);
        let (mu_r2, sv_r2) = box_blur_mean_and_var(&ref_b, w, h);
        let (luma_min_3, luma_max_3) = box_min_max_3x3(&ref_bin.luma, w, h);

        Self {
            width: w,
            height: h,
            hf_r_3,
            mu_r: [mu_r0, mu_r1, mu_r2],
            sv_r: [sv_r0, sv_r1, sv_r2],
            luma_min_3,
            luma_max_3,
        }
    }
}

/// Compute continuous per-binned-pixel robustness `R in [0, 1]` for one
/// alternate frame against `ref_bin`, reusing reference statistics precomputed
/// once via [`RobustnessRef::new`].
#[allow(clippy::too_many_arguments)]
pub fn compute_robustness_with_ref(
    cached: &RobustnessRef,
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    alignment: &FrameAlignment,
    exposure: f64,
    ref_noise: &NoiseModel,
    alt_noise: &NoiseModel,
    robustness_mult: f32,
    extend_dr: bool,
    params: RobustnessParams,
) -> (Vec<f32>, f32) {
    compute_robustness_with_ref_and_dark_anchor(
        cached,
        ref_bin,
        alt_bin,
        alignment,
        exposure,
        ref_noise,
        alt_noise,
        robustness_mult,
        extend_dr,
        params,
        None,
    )
}

/// Like [`compute_robustness_with_ref`], with an optional darker HDR highlight
/// anchor `(anchor_bin, anchor_align, anchor_exposure, anchor_noise)` used to
/// deghost multi-dark-frame HDR highlights wherever `ref_bin` is clipped.
#[allow(clippy::too_many_arguments)]
pub fn compute_robustness_with_ref_and_dark_anchor(
    cached: &RobustnessRef,
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    alignment: &FrameAlignment,
    exposure: f64,
    ref_noise: &NoiseModel,
    alt_noise: &NoiseModel,
    robustness_mult: f32,
    extend_dr: bool,
    params: RobustnessParams,
    dark_anchor: Option<(&BinnedPlane, &FrameAlignment, f64, &NoiseModel)>,
) -> (Vec<f32>, f32) {
    let (w, h) = (ref_bin.width, ref_bin.height);
    assert_eq!(
        (cached.width, cached.height),
        (w, h),
        "RobustnessRef dimensions must match ref_bin"
    );
    let n = w * h;
    if n == 0 {
        return (Vec::new(), 0.0);
    }
    let e = exposure.max(1e-6) as f32;
    let bin = ref_bin.bin;
    let t_bin = raw_to_bin_transform(&alignment.global, bin);
    let h_bin = alignment
        .homography
        .as_ref()
        .map(|h| raw_to_bin_homography(h, bin));

    // Warp alternate binned R, anti-aliased luminance, B, and hf_var directly
    // into planar buffers on the reference binned grid using the composed
    // global + local tile alignment.
    let mut alt_r = vec![0.0f32; n];
    let mut alt_luma = vec![0.0f32; n];
    let mut alt_b = vec![0.0f32; n];
    let mut alt_hf = vec![0.0f32; n];
    let mut valid = vec![false; n];
    let mut alt_clipped = vec![false; n];

    let raw_half = (bin - 1) as f64 * 0.5;
    let bin_f = bin as f64;
    let inv_bin = 1.0 / bin_f;

    alt_r
        .par_chunks_mut(w)
        .zip(alt_luma.par_chunks_mut(w))
        .zip(alt_b.par_chunks_mut(w))
        .zip(alt_hf.par_chunks_mut(w))
        .zip(valid.par_chunks_mut(w))
        .zip(alt_clipped.par_chunks_mut(w))
        .enumerate()
        .for_each(
            |(by, (((((r_row, lum_row), b_row), hf_row), val_row), clip_row))| {
                let py = bin_f * by as f64 + raw_half;
                for bx in 0..w {
                    let (ux, uy) = if alignment.tile_flow.is_some() {
                        let px = bin_f * bx as f64 + raw_half;
                        let (qx, qy) = alignment.map_raw(px, py);
                        ((qx - raw_half) * inv_bin, (qy - raw_half) * inv_bin)
                    } else if let Some(hb) = &h_bin {
                        hb.apply(bx as f64, by as f64)
                    } else {
                        t_bin.apply(bx as f64, by as f64)
                    };
                    if ux < 0.0 || uy < 0.0 || ux > (w - 1) as f64 || uy > (h - 1) as f64 {
                        let idx = by * w + bx;
                        let idx3 = idx * 3;
                        r_row[bx] = ref_bin.rgb[idx3];
                        lum_row[bx] = ref_bin.luma[idx];
                        b_row[bx] = ref_bin.rgb[idx3 + 2];
                        hf_row[bx] = ref_bin.hf_var[idx];
                        continue;
                    }
                    let x0 = (ux.floor() as usize).min(w - 1);
                    let y0 = (uy.floor() as usize).min(h - 1);
                    let x1 = (x0 + 1).min(w - 1);
                    let y1 = (y0 + 1).min(h - 1);
                    let ax = (ux - x0 as f64) as f32;
                    let ay = (uy - y0 as f64) as f32;

                    let p00 = y0 * w + x0;
                    let p10 = y0 * w + x1;
                    let p01 = y1 * w + x0;
                    let p11 = y1 * w + x1;
                    clip_row[bx] = alt_bin.clipped[p00]
                        || alt_bin.clipped[p10]
                        || alt_bin.clipped[p01]
                        || alt_bin.clipped[p11];
                    val_row[bx] = true;

                    let l0 = alt_bin.luma[p00] * (1.0 - ax) + alt_bin.luma[p10] * ax;
                    let l1 = alt_bin.luma[p01] * (1.0 - ax) + alt_bin.luma[p11] * ax;
                    lum_row[bx] = (l0 * (1.0 - ay) + l1 * ay) / e;

                    let h0 = alt_bin.hf_var[p00] * (1.0 - ax) + alt_bin.hf_var[p10] * ax;
                    let h1 = alt_bin.hf_var[p01] * (1.0 - ax) + alt_bin.hf_var[p11] * ax;
                    hf_row[bx] = (h0 * (1.0 - ay) + h1 * ay) / (e * e);

                    let i00 = p00 * 3;
                    let i10 = p10 * 3;
                    let i01 = p01 * 3;
                    let i11 = p11 * 3;
                    let r0 = alt_bin.rgb[i00] * (1.0 - ax) + alt_bin.rgb[i10] * ax;
                    let r1 = alt_bin.rgb[i01] * (1.0 - ax) + alt_bin.rgb[i11] * ax;
                    r_row[bx] = (r0 * (1.0 - ay) + r1 * ay) / e;

                    let b0 = alt_bin.rgb[i00 + 2] * (1.0 - ax) + alt_bin.rgb[i10 + 2] * ax;
                    let b1 = alt_bin.rgb[i01 + 2] * (1.0 - ax) + alt_bin.rgb[i11 + 2] * ax;
                    b_row[bx] = (b0 * (1.0 - ay) + b1 * ay) / e;
                }
            },
        );

    // Smoothed intra-cell high-frequency energy common to BOTH frames:
    // near-Nyquist static patterns exhibit strong intra-cell photosite variance
    // in both reference and alternate frames (which flips subsampled R/B phase
    // on 1-px shifts), whereas a smooth moving object over texture has low
    // intra-cell variance in one frame so min(hf_r, hf_a) stays small.
    let hf_a_3 = (params.texture_tolerance > 0.0).then(|| box_blur_3x3(&alt_hf, w, h));
    drop(alt_hf);

    // Photosites per channel in each binned cell:
    // Bayer 2x2: [1 R, 2 G, 1 B]; X-Trans 3x3: [2 R, 5 G, 2 B].
    let n_c: [f32; 3] = if bin == 3 {
        [2.0, 5.0, 2.0]
    } else {
        [1.0, 2.0, 1.0]
    };

    let inv_e2 = 1.0 / (e * e);
    // Optional fine-motion patch MSE + 3x3 min/max envelope guard on aligned
    // unblurred luminance (applied cleanly AFTER `calib` so self-calibration
    // never cancels out foliage motion rejection).
    let detail_mse_3 = params.sharp_motion_guard.then(|| {
        let diff_sq: Vec<f32> = ref_bin
            .luma
            .par_iter()
            .zip(alt_luma.par_iter())
            .map(|(&r, &a)| {
                let d = r - a;
                d * d
            })
            .collect();
        box_blur_3x3(&diff_sq, w, h)
    });
    let mut r_foliage = if params.sharp_motion_guard {
        vec![0.0f32; n]
    } else {
        Vec::new()
    };
    let alt_planes = [alt_r, alt_luma, alt_b];
    let mut z2 = vec![0.0f32; n];
    for (c, (&nc, alt_ch)) in n_c.iter().zip(&alt_planes).enumerate() {
        // Use the anti-aliased luminance proxy for the green/luma channel so
        // static near-Nyquist stripes never false-trigger motion rejection,
        // while keeping full sensitivity to true luma and chroma movers.
        let mu_r = &cached.mu_r[c];
        if let Some(hf_a) = hf_a_3.as_deref() {
            let sv_r = &cached.sv_r[c];
            let hf_r = &cached.hf_r_3;
            let (mu_a, sv_a) = box_blur_mean_and_var(alt_ch, w, h);
            let hf_mult = if c == 1 { 0.15 } else { 3.0 };
            if c == 1
                && let Some(mse) = detail_mse_3.as_deref()
            {
                let lmin = &cached.luma_min_3;
                let lmax = &cached.luma_max_3;
                z2.par_iter_mut()
                    .zip(r_foliage.par_iter_mut())
                    .enumerate()
                    .for_each(|(i, (z, rf))| {
                        let mr = mu_r[i];
                        let ma = mu_a[i];
                        let mu = (0.5 * (mr + ma)).max(0.0);
                        let var_r = ref_noise.variance(c, mu).max(Noise::READ_FLOOR) / nc;
                        let var_a = alt_noise
                            .variance(c, (mu * e).max(0.0))
                            .max(Noise::READ_FLOOR)
                            * inv_e2
                            / nc;
                        let avg_px_var = 0.5 * (var_r + var_a);
                        let sig_var = (sv_r[i].min(sv_a[i]) - avg_px_var).max(0.0);
                        let hf_common = (hf_r[i].min(hf_a[i]) - avg_px_var).max(0.0);
                        let var = (var_r + var_a) / 9.0
                            + params.texture_tolerance * sig_var
                            + hf_mult * hf_common;
                        let d = mr - ma;
                        *z += (d * d) / var.max(1e-12);

                        // Textured-region foliage/fine-motion detector:
                        // gated by `sig_gate` so flat noisy sky & dark shadows
                        // are 100% unaffected (`sig_gate == 0`). Uses `0.18 * sig_var`
                        // tolerance on 3x3 MSE so static 0.5-binned-px-shifted MFSR
                        // edges (whose bilinear interpolation lies strictly inside
                        // `[lmin, lmax]`) keep full weight, while swaying leaves/twigs
                        // that actually move across binned cells trip both `r_det`
                        // and the 3x3 min/max envelope `r_env`.
                        let sig_gate = (sig_var / (sig_var + 3.0 * avg_px_var)).clamp(0.0, 1.0);
                        if sig_gate > 0.05 {
                            let detail_var = (var_r + var_a) + 0.18 * sig_var + 0.10 * hf_common;
                            let ratio = mse[i] / detail_var.max(1e-12);
                            let r_det = ((ratio - 1.35).max(0.0) * 3.5).sqrt() * sig_gate;

                            let noise_sd = (var_r + var_a).sqrt().max(1e-6);
                            let span = (lmax[i] - lmin[i]).max(0.0);
                            let margin = 2.8 * noise_sd + 0.03 * span;
                            let av = alt_ch[i];
                            let env_exc = (lmin[i] - margin - av)
                                .max(av - (lmax[i] + margin))
                                .max(0.0);
                            let r_env = (env_exc / noise_sd) * sig_gate * 1.1;
                            *rf = r_det.max(r_env);
                        }
                    });
            } else {
                z2.par_iter_mut().enumerate().for_each(|(i, z)| {
                    let mr = mu_r[i];
                    let ma = mu_a[i];
                    let mu = (0.5 * (mr + ma)).max(0.0);
                    let var_r = ref_noise.variance(c, mu).max(Noise::READ_FLOOR) / nc;
                    let var_a = alt_noise
                        .variance(c, (mu * e).max(0.0))
                        .max(Noise::READ_FLOOR)
                        * inv_e2
                        / nc;
                    let avg_px_var = 0.5 * (var_r + var_a);
                    let sig_var = (sv_r[i].min(sv_a[i]) - avg_px_var).max(0.0);
                    let hf_common = (hf_r[i].min(hf_a[i]) - avg_px_var).max(0.0);
                    let var = (var_r + var_a) / 9.0
                        + params.texture_tolerance * sig_var
                        + hf_mult * hf_common;
                    let d = mr - ma;
                    *z += (d * d) / var.max(1e-12);
                });
            }
        } else {
            let mu_a = box_blur_3x3(alt_ch, w, h);
            z2.par_iter_mut().enumerate().for_each(|(i, z)| {
                let mr = mu_r[i];
                let ma = mu_a[i];
                let mu = (0.5 * (mr + ma)).max(0.0);
                let var_r = ref_noise.variance(c, mu).max(Noise::READ_FLOOR) / nc;
                let var_a = alt_noise
                    .variance(c, (mu * e).max(0.0))
                    .max(Noise::READ_FLOOR)
                    * inv_e2
                    / nc;
                let var = (var_r + var_a) / 9.0;
                let d = mr - ma;
                *z += (d * d) / var.max(1e-12);
            });
        }
    }
    let alt_luma_for_anchor = if extend_dr && dark_anchor.is_some() && e < 0.98 {
        Some(alt_planes[1].clone())
    } else {
        None
    };
    drop(alt_planes);
    drop(hf_a_3);

    // Wronski et al. (SIGGRAPH 2019 §4.2) flow-discontinuity range map
    // `M = sqrt(M_x^2 + M_y^2)` on the tile-flow grid: catches moving object
    // silhouettes, parallax boundaries, and swaying branches even when color
    // momentarily matches background.
    let flow_shear_grid = alignment
        .tile_flow
        .as_ref()
        .filter(|tf| tf.gw >= 2 && tf.gh >= 2 && tf.flow.len() >= tf.gw * tf.gh)
        .map(|tf| {
            let mut m_grid = vec![0.0f32; tf.gw * tf.gh];
            for gy in 0..tf.gh {
                let y0 = gy.saturating_sub(1);
                let y1 = (gy + 1).min(tf.gh - 1);
                for gx in 0..tf.gw {
                    let x0 = gx.saturating_sub(1);
                    let x1 = (gx + 1).min(tf.gw - 1);
                    let mut min_x = f32::INFINITY;
                    let mut max_x = f32::NEG_INFINITY;
                    let mut min_y = f32::INFINITY;
                    let mut max_y = f32::NEG_INFINITY;
                    for yy in y0..=y1 {
                        for xx in x0..=x1 {
                            let f = tf.flow[yy * tf.gw + xx];
                            min_x = min_x.min(f[0]);
                            max_x = max_x.max(f[0]);
                            min_y = min_y.min(f[1]);
                            max_y = max_y.max(f[1]);
                        }
                    }
                    m_grid[gy * tf.gw + gx] = (max_x - min_x).hypot(max_y - min_y);
                }
            }
            (tf, m_grid)
        });
    let (shear_lo, shear_hi) = if params.sharp_motion_guard {
        (0.9f32, 3.2f32)
    } else {
        (1.6f32, 5.5f32)
    };
    let inv_shear_span = 1.0 / (shear_hi - shear_lo);

    // Self-calibrate chi-square scale on valid unclipped pixels.
    let mut sample_z2: Vec<f32> = (0..n)
        .step_by(4)
        .filter(|&i| valid[i] && !ref_bin.clipped[i] && !alt_clipped[i])
        .map(|i| z2[i])
        .filter(|v| v.is_finite())
        .collect();
    let calib = if sample_z2.len() >= 64 {
        let q25 = sample_z2.len() / 4;
        sample_z2.select_nth_unstable_by(q25, f32::total_cmp);
        (sample_z2[q25] / CHI2_3_Q25).clamp(0.5, 2.0)
    } else {
        1.0
    };

    // Optional dark-anchor luma in reference coordinates for deghosting
    // multi-dark-frame HDR highlights where `ref_bin` is clipped.
    let anchor_luma_ref = if extend_dr
        && e < 0.98
        && let Some((a_bin, a_align, a_exp, a_noise)) = dark_anchor
        && a_bin.width == w
        && a_bin.height == h
    {
        let a_e = a_exp.max(1e-6) as f32;
        let a_t = raw_to_bin_transform(&a_align.global, bin);
        let a_h = a_align
            .homography
            .as_ref()
            .map(|h| raw_to_bin_homography(h, bin));
        let mut lum = vec![f32::NAN; n];
        lum.par_chunks_mut(w).enumerate().for_each(|(by, row)| {
            let py = bin_f * by as f64 + raw_half;
            for (bx, dst) in row.iter_mut().enumerate() {
                let (ux, uy) = if a_align.tile_flow.is_some() {
                    let px = bin_f * bx as f64 + raw_half;
                    let (qx, qy) = a_align.map_raw(px, py);
                    ((qx - raw_half) * inv_bin, (qy - raw_half) * inv_bin)
                } else if let Some(hb) = &a_h {
                    hb.apply(bx as f64, by as f64)
                } else {
                    a_t.apply(bx as f64, by as f64)
                };
                if ux < 0.0 || uy < 0.0 || ux > (w - 1) as f64 || uy > (h - 1) as f64 {
                    continue;
                }
                let x0 = (ux.floor() as usize).min(w - 1);
                let y0 = (uy.floor() as usize).min(h - 1);
                let x1 = (x0 + 1).min(w - 1);
                let y1 = (y0 + 1).min(h - 1);
                let p00 = y0 * w + x0;
                let p10 = y0 * w + x1;
                let p01 = y1 * w + x0;
                let p11 = y1 * w + x1;
                if a_bin.clipped[p00]
                    || a_bin.clipped[p10]
                    || a_bin.clipped[p01]
                    || a_bin.clipped[p11]
                {
                    continue;
                }
                let ax = (ux - x0 as f64) as f32;
                let ay = (uy - y0 as f64) as f32;
                let l0 = a_bin.luma[p00] * (1.0 - ax) + a_bin.luma[p10] * ax;
                let l1 = a_bin.luma[p01] * (1.0 - ax) + a_bin.luma[p11] * ax;
                *dst = (l0 * (1.0 - ay) + l1 * ay) / a_e;
            }
        });
        Some((lum, a_e, a_noise))
    } else {
        None
    };

    let inv_span = 1.0 / (params.t_hi - params.t_lo).max(1e-4);
    let ref_clip_grown = extend_dr.then(|| crate::merge::grow(&ref_bin.clipped, w, h, 1));
    let mut r_map: Vec<f32> = (0..n)
        .into_par_iter()
        .map(|i| {
            if !valid[i] {
                return 0.0;
            }
            if extend_dr {
                let ref_clipped = ref_clip_grown
                    .as_deref()
                    .map_or(ref_bin.clipped[i], |g| g[i]);
                if ref_clipped {
                    if e < 0.98 {
                        // Cross-check against the unclipped dark highlight anchor
                        // when available so moving clouds/branches in multi-dark
                        // HDR brackets do not ghost!
                        if let (Some((a_lum, a_e, a_noise)), Some(cur_lum)) =
                            (anchor_luma_ref.as_ref(), alt_luma_for_anchor.as_deref())
                        {
                            let al = a_lum[i];
                            let cl = cur_lum[i];
                            if al.is_finite() && cl.is_finite() && !alt_clipped[i] {
                                let mu = (0.5 * (al + cl)).max(0.0);
                                let va = a_noise.variance(1, (mu * *a_e).max(0.0))
                                    / (*a_e * *a_e * n_c[1]);
                                let vc = alt_noise.variance(1, (mu * e).max(0.0)) * inv_e2 / n_c[1];
                                let sd = (va + vc + (0.04 * mu).powi(2)).max(1e-10).sqrt();
                                let r_dark = ((cl - al).abs() / sd) * robustness_mult;
                                let t = ((params.t_hi - r_dark) * inv_span).clamp(0.0, 1.0);
                                return t * t * (3.0 - 2.0 * t);
                            }
                        }
                        return 1.0;
                    }
                    if alt_clipped[i] && e > 1.02 {
                        return 0.0;
                    }
                } else if alt_clipped[i] && e > 1.02 {
                    return 0.0;
                }
            }
            let mut r = (z2[i] / (3.0 * calib)).max(0.0).sqrt() * robustness_mult;
            if !r_foliage.is_empty() {
                r = r.max(r_foliage[i] * robustness_mult);
            }
            let t = ((params.t_hi - r) * inv_span).clamp(0.0, 1.0);
            let mut rob = t * t * (3.0 - 2.0 * t);

            // Apply Wronski flow-discontinuity shear attenuation when tile_flow
            // shows strong local shear across an occlusion / swaying edge.
            if let Some((tf, m_grid)) = flow_shear_grid.as_ref() {
                let bx = i % w;
                let by = i / w;
                let px = bin_f * bx as f64 + raw_half;
                let py = bin_f * by as f64 + raw_half;
                let gx = ((px - tf.origin_x) / tf.step).clamp(0.0, (tf.gw - 1) as f64);
                let gy = ((py - tf.origin_y) / tf.step).clamp(0.0, (tf.gh - 1) as f64);
                let x0 = (gx.floor() as usize).min(tf.gw - 1);
                let y0 = (gy.floor() as usize).min(tf.gh - 1);
                let x1 = (x0 + 1).min(tf.gw - 1);
                let y1 = (y0 + 1).min(tf.gh - 1);
                let ax = (gx - x0 as f64) as f32;
                let ay = (gy - y0 as f64) as f32;
                let m0 = m_grid[y0 * tf.gw + x0] * (1.0 - ax) + m_grid[y0 * tf.gw + x1] * ax;
                let m1 = m_grid[y1 * tf.gw + x0] * (1.0 - ax) + m_grid[y1 * tf.gw + x1] * ax;
                let m_val = m0 * (1.0 - ay) + m1 * ay;
                if m_val > shear_lo {
                    let s = ((shear_hi - m_val) * inv_shear_span).clamp(0.0, 1.0);
                    rob *= s * s * (3.0 - 2.0 * s);
                }
            }
            rob
        })
        .collect();

    // 3x3 min-filter erosion prevents partial ghost halos around moving edges,
    // followed by a soft Gaussian transition and a direct 5x5 boolean valid
    // footprint mask (identical to double `erode_3x3` on a `{0, 1}` mask).
    r_map = erode_3x3(&r_map, w, h);
    if params.blur_sigma > 0.0 {
        r_map = gaussian_blur(&r_map, w, h, params.blur_sigma);
    }
    r_map.par_chunks_mut(w).enumerate().for_each(|(y, r_row)| {
        let y0 = y.saturating_sub(2);
        let y1 = (y + 2).min(h - 1);
        if (y0..=y1).all(|yy| valid[yy * w..(yy + 1) * w].iter().all(|&v| v)) {
            return;
        }
        for (x, r_slot) in r_row.iter_mut().enumerate() {
            let x0 = x.saturating_sub(2);
            let x1 = (x + 2).min(w - 1);
            let mut all_valid = true;
            'check: for yy in y0..=y1 {
                for &v in &valid[yy * w + x0..=yy * w + x1] {
                    if !v {
                        all_valid = false;
                        break 'check;
                    }
                }
            }
            if !all_valid {
                *r_slot = 0.0;
            }
        }
    });

    let mean_r = r_map.iter().sum::<f32>() / n as f32;
    (r_map, mean_r)
}

/// Compute continuous per-binned-pixel robustness `R in [0, 1]` for one
/// alternate frame against `ref_bin`.
///
/// Uses a noise-calibrated 3-channel chi-square test over 3x3 local means
/// with an aliasing-tolerance term (`alpha * min(sv_ref, sv_alt)`) so static
/// aliased texture is kept while moving objects smoothly drop toward `0`
/// without hard binary ghost seams.
#[allow(clippy::too_many_arguments)]
pub fn compute_robustness(
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    alignment: &FrameAlignment,
    exposure: f64,
    ref_noise: &NoiseModel,
    alt_noise: &NoiseModel,
    robustness_mult: f32,
    extend_dr: bool,
    params: RobustnessParams,
) -> (Vec<f32>, f32) {
    let cached = RobustnessRef::new(ref_bin);
    compute_robustness_with_ref(
        &cached,
        ref_bin,
        alt_bin,
        alignment,
        exposure,
        ref_noise,
        alt_noise,
        robustness_mult,
        extend_dr,
        params,
    )
}

/// Streaming O(1)-memory anisotropic kernel splatting accumulator.
pub struct SplatAccumulator {
    pub out_width: usize,
    pub out_height: usize,
    pub scale: f32,
    num: Vec<f32>,
    den: Vec<f32>,
    /// Effective surviving frame count per output pixel (for smooth fallback
    /// to reference demosaic in high-motion single-frame regions).
    eff_count: Vec<f32>,
    kernels: KernelField,
    /// Packed exact `(rx << 4) | ry` ellipse bounding half-extents (`1..=3`)
    /// per kernel pixel for the `quad <= 16.0` support cutoff.
    radii: Vec<u8>,
    ref_mid_var: f32,
    gains: [f32; 3],
    noise_bal: NoiseModel,
    frames_added: usize,
}

#[derive(Clone, Copy)]
struct SplatTap {
    ddx0: f32,
    ddy0: f32,
    inv_cov: [f32; 3],
    sx0: usize,
    sx1: usize,
    sy0: usize,
    sy1: usize,
}

#[derive(Clone, Copy)]
enum KernelXMap {
    Direct1x,
    Half2x,
    General,
}

#[derive(Clone, Copy)]
struct RowTileFlow<'a> {
    r0: &'a [[f32; 2]],
    r1: &'a [[f32; 2]],
    fay: f64,
    inv_fay: f64,
    origin_x: f64,
    inv_step: f64,
    gw_m1: usize,
}

#[derive(Clone, Copy)]
struct RowRobustness<'a> {
    r0: &'a [f32],
    r1: &'a [f32],
    ay: f32,
    inv_ay: f32,
}

#[allow(clippy::too_many_arguments)]
fn splat_loop<F>(
    num: &mut [f32],
    den: &mut [f32],
    eff_count: &mut [f32],
    ow: usize,
    inv_s: f64,
    sw: usize,
    sh: usize,
    kernels: &KernelField,
    radii: &[u8],
    alignment: &FrameAlignment,
    robustness: Option<(&[f32], usize, usize, usize)>,
    inv_e: f32,
    frame_weight: f32,
    accumulate_pixel: F,
) where
    F: Fn(SplatTap) -> ([f32; 3], [f32; 3]) + Sync,
{
    let (kw, kh, k_bin) = (kernels.width, kernels.height, kernels.bin);
    let kw_m1 = kw - 1;
    let kh_m1 = kh - 1;
    let inv_k_bin = 1.0 / k_bin as f64;
    let k_half = (k_bin - 1) as f64 * 0.5;
    let k_map = if k_bin == 1 && (inv_s - 1.0).abs() < 1e-9 {
        KernelXMap::Direct1x
    } else if k_bin == 1 && (inv_s - 0.5).abs() < 1e-9 {
        KernelXMap::Half2x
    } else {
        KernelXMap::General
    };
    let (rw, rh, r_bin) = robustness.map_or((kw, kh, k_bin), |(_, rw, rh, rb)| (rw, rh, rb));
    let inv_r_bin = 1.0 / r_bin as f64;
    let r_half = (r_bin - 1) as f64 * 0.5;
    let rob_slice =
        robustness.and_then(|(s, rw, rh, _)| (rw > 0 && rh > 0 && s.len() >= rw * rh).then_some(s));
    let inv_cov = &kernels.inv_cov;
    let m = alignment.global.m;
    let homography = alignment.homography.as_ref().map(|h| h.m);
    let tile_flow = alignment
        .tile_flow
        .as_ref()
        .filter(|tf| tf.gw > 0 && tf.gh > 0 && tf.flow.len() >= tf.gw * tf.gh)
        .map(|tf| (tf, 1.0 / tf.step));
    let sw_m1 = sw as isize - 1;
    let sh_m1 = sh as isize - 1;
    let rw_m1 = rw.saturating_sub(1);
    let rw_max = (rw_m1 as f64 - 1e-4).max(0.0);
    let rh_max = (rh.saturating_sub(1) as f64 - 1e-4).max(0.0);

    num.par_chunks_mut(ow * 3)
        .zip(den.par_chunks_mut(ow * 3))
        .zip(eff_count.par_chunks_mut(ow))
        .enumerate()
        .for_each(|(oy, ((num_row, den_row), eff_row))| {
            let py = (oy as f64 + 0.5) * inv_s - 0.5;
            let ki = match k_map {
                KernelXMap::Direct1x => oy.min(kh_m1),
                KernelXMap::Half2x => (oy >> 1).min(kh_m1),
                KernelXMap::General => {
                    let ky = (py - k_half) * inv_k_bin;
                    (ky.round() as isize).clamp(0, kh_m1 as isize) as usize
                }
            };
            let k_row = &inv_cov[ki * kw..(ki + 1) * kw];
            let r_row = &radii[ki * kw..(ki + 1) * kw];

            // Hoist y-dependent global affine terms and tile-flow row pointers
            // once per output row.
            let g_x_row = m[1] * py + m[2];
            let g_y_row = m[4] * py + m[5];

            let flow_y = tile_flow.map(|(tf, inv_step)| {
                let gy = ((py - tf.origin_y) / tf.step).clamp(0.0, (tf.gh - 1) as f64);
                let fy0 = (gy.floor() as usize).min(tf.gh - 1);
                let fy1 = (fy0 + 1).min(tf.gh - 1);
                let fay = gy - fy0 as f64;
                RowTileFlow {
                    r0: &tf.flow[fy0 * tf.gw..(fy0 + 1) * tf.gw],
                    r1: &tf.flow[fy1 * tf.gw..(fy1 + 1) * tf.gw],
                    fay,
                    inv_fay: 1.0 - fay,
                    origin_x: tf.origin_x,
                    inv_step,
                    gw_m1: tf.gw - 1,
                }
            });

            let rob_y = rob_slice.map(|rob| {
                let hy = (py - r_half) * inv_r_bin;
                let ry_f = hy.clamp(0.0, rh_max);
                let y0 = (ry_f as usize).min(rh - 1);
                let y1 = (y0 + 1).min(rh - 1);
                let ay = (ry_f - y0 as f64) as f32;
                RowRobustness {
                    r0: &rob[y0 * rw..(y0 + 1) * rw],
                    r1: &rob[y1 * rw..(y1 + 1) * rw],
                    ay,
                    inv_ay: 1.0 - ay,
                }
            });

            let (num_px, _) = num_row.as_chunks_mut::<3>();
            let (den_px, _) = den_row.as_chunks_mut::<3>();
            for (ox, ((eff_slot, num_slot), den_slot)) in eff_row
                .iter_mut()
                .zip(num_px.iter_mut())
                .zip(den_px.iter_mut())
                .enumerate()
            {
                let px = (ox as f64 + 0.5) * inv_s - 0.5;

                let r = if let Some(rb) = rob_y {
                    let hx = (px - r_half) * inv_r_bin;
                    let rx_f = hx.clamp(0.0, rw_max);
                    let x0 = (rx_f as usize).min(rw_m1);
                    let x1 = (x0 + 1).min(rw_m1);
                    let ax = (rx_f - x0 as f64) as f32;
                    let inv_ax = 1.0 - ax;
                    let v0 = rb.r0[x0] * inv_ax + rb.r0[x1] * ax;
                    let v1 = rb.r1[x0] * inv_ax + rb.r1[x1] * ax;
                    let rv = v0 * rb.inv_ay + v1 * rb.ay;
                    if rv < 1e-3 {
                        continue;
                    }
                    rv
                } else {
                    1.0
                };

                let base_w = r * frame_weight;
                *eff_slot += base_w;

                let kj = match k_map {
                    KernelXMap::Direct1x => ox.min(kw_m1),
                    KernelXMap::Half2x => (ox >> 1).min(kw_m1),
                    KernelXMap::General => {
                        let kx = (px - k_half) * inv_k_bin;
                        (kx.round() as isize).clamp(0, kw_m1 as isize) as usize
                    }
                };
                let ic = k_row[kj];
                let packed_r = r_row[kj];
                let rx = (packed_r >> 4) as isize;
                let ry = (packed_r & 0xF) as isize;

                let (qx, qy) = if let Some(hm) = homography {
                    let (sx_in, sy_in) = if let Some(tf) = flow_y {
                        let gx = ((px - tf.origin_x) * tf.inv_step).clamp(0.0, tf.gw_m1 as f64);
                        let x0 = (gx as usize).min(tf.gw_m1);
                        let x1 = (x0 + 1).min(tf.gw_m1);
                        let fax = gx - x0 as f64;
                        let inv_fax = 1.0 - fax;
                        let f00 = tf.r0[x0];
                        let f10 = tf.r0[x1];
                        let f01 = tf.r1[x0];
                        let f11 = tf.r1[x1];
                        let fx0 = f64::from(f00[0]) * inv_fax + f64::from(f10[0]) * fax;
                        let fx1 = f64::from(f01[0]) * inv_fax + f64::from(f11[0]) * fax;
                        let fy0 = f64::from(f00[1]) * inv_fax + f64::from(f10[1]) * fax;
                        let fy1 = f64::from(f01[1]) * inv_fax + f64::from(f11[1]) * fax;
                        (
                            px + fx0 * tf.inv_fay + fx1 * tf.fay,
                            py + fy0 * tf.inv_fay + fy1 * tf.fay,
                        )
                    } else {
                        (px, py)
                    };
                    let nw = hm[6] * sx_in + hm[7] * sy_in + hm[8];
                    if nw <= 1e-6 {
                        continue;
                    }
                    let inv_w = 1.0 / nw;
                    (
                        (hm[0] * sx_in + hm[1] * sy_in + hm[2]) * inv_w,
                        (hm[3] * sx_in + hm[4] * sy_in + hm[5]) * inv_w,
                    )
                } else if let Some(tf) = flow_y {
                    let gx = ((px - tf.origin_x) * tf.inv_step).clamp(0.0, tf.gw_m1 as f64);
                    let x0 = (gx as usize).min(tf.gw_m1);
                    let x1 = (x0 + 1).min(tf.gw_m1);
                    let fax = gx - x0 as f64;
                    let inv_fax = 1.0 - fax;
                    let f00 = tf.r0[x0];
                    let f10 = tf.r0[x1];
                    let f01 = tf.r1[x0];
                    let f11 = tf.r1[x1];
                    let fx0 = f64::from(f00[0]) * inv_fax + f64::from(f10[0]) * fax;
                    let fx1 = f64::from(f01[0]) * inv_fax + f64::from(f11[0]) * fax;
                    let fy0 = f64::from(f00[1]) * inv_fax + f64::from(f10[1]) * fax;
                    let fy1 = f64::from(f01[1]) * inv_fax + f64::from(f11[1]) * fax;
                    let fx = fx0 * tf.inv_fay + fx1 * tf.fay;
                    let fy = fy0 * tf.inv_fay + fy1 * tf.fay;
                    (
                        m[0] * (px + fx) + m[1] * fy + g_x_row,
                        m[3] * (px + fx) + m[4] * fy + g_y_row,
                    )
                } else {
                    (m[0] * px + g_x_row, m[3] * px + g_y_row)
                };
                let cx = (qx + 0.5).floor() as isize;
                let cy = (qy + 0.5).floor() as isize;

                let sy0 = (cy - ry).max(0);
                let sy1 = (cy + ry).min(sh_m1);
                let sx0 = (cx - rx).max(0);
                let sx1 = (cx + rx).min(sw_m1);
                if sy0 > sy1 || sx0 > sx1 {
                    continue;
                }

                let sx0 = sx0 as usize;
                let sx1 = sx1 as usize;
                let sy0 = sy0 as usize;
                let sy1 = sy1 as usize;
                let (n_acc, d_acc) = accumulate_pixel(SplatTap {
                    ddx0: (sx0 as f64 - qx) as f32,
                    ddy0: (sy0 as f64 - qy) as f32,
                    inv_cov: ic,
                    sx0,
                    sx1,
                    sy0,
                    sy1,
                });

                let num_scale = base_w * inv_e;
                num_slot[0] += n_acc[0] * num_scale;
                num_slot[1] += n_acc[1] * num_scale;
                num_slot[2] += n_acc[2] * num_scale;
                den_slot[0] += d_acc[0] * base_w;
                den_slot[1] += d_acc[1] * base_w;
                den_slot[2] += d_acc[2] * base_w;
            }
        });
}

impl SplatAccumulator {
    pub fn new(
        ref_width: usize,
        ref_height: usize,
        scale: f32,
        kernels: KernelField,
        ref_noise: &NoiseModel,
        gains: [f32; 3],
    ) -> Self {
        let out_width = (ref_width as f32 * scale).round() as usize;
        let out_height = (ref_height as f32 * scale).round() as usize;
        let ref_mid_var = ref_noise.variance(1, 0.18).max(Noise::READ_FLOOR);
        let radii: Vec<u8> = kernels
            .inv_cov
            .par_iter()
            .map(|&ic| ellipse_radii_packed(ic))
            .collect();
        Self {
            out_width,
            out_height,
            scale,
            num: vec![0.0; out_width * out_height * 3],
            den: vec![0.0; out_width * out_height * 3],
            eff_count: vec![0.0; out_width * out_height],
            kernels,
            radii,
            ref_mid_var,
            gains,
            noise_bal: ref_noise.after_gains(gains),
            frames_added: 0,
        }
    }

    /// Accumulate one [`SignedPrepared`] frame directly from its raw photosites
    /// (2x2 Bayer, 6x6 X-Trans, monochrome, or linear) into the output grid.
    ///
    /// When `extend_dr` is true, clipped photosites (`>= CLIP`) on non-darkest
    /// frames receive weight `0.0` so brighter saturated frames never corrupt
    /// highlights, while clipped photosites on the darkest frame (`is_darkest`,
    /// highlight-reconstructed beforehand) receive fallback weight `gw * 1e-3`.
    #[allow(clippy::too_many_arguments)]
    pub fn add_frame(
        &mut self,
        prepared: &SignedPrepared,
        alignment: &FrameAlignment,
        robustness: Option<(&[f32], usize, usize, usize)>,
        exposure: f64,
        frame_weight: f32,
        frame_noise: &NoiseModel,
        extend_dr: bool,
        is_darkest: bool,
    ) {
        if frame_weight <= 0.0
            || self.out_width == 0
            || self.out_height == 0
            || prepared.width == 0
            || prepared.height == 0
            || self.kernels.width == 0
            || self.kernels.height == 0
        {
            return;
        }
        self.frames_added += 1;
        let ow = self.out_width;
        let inv_s = 1.0 / f64::from(self.scale);
        let (sw, sh) = (prepared.width, prepared.height);
        let e = exposure.max(1e-6) as f32;
        let inv_e = 1.0 / e;
        let e2_ref_var = e * e * self.ref_mid_var;
        let exp_lut = exp_neg_half_lut();
        let samples = &prepared.samples;
        let noise_a_y = frame_noise.a[1];
        let b_floor = frame_noise.b[1]
            .max(noise_a_y * 0.002)
            .max(Noise::READ_FLOOR);
        let read_thresh_y = 4.0 * b_floor.sqrt();
        let hdr_clip_w = if is_darkest { 1e-3f32 } else { 0.0f32 };

        if let Some(pattern) = prepared.pattern.as_ref() {
            if pattern.width == 2 && pattern.height == 2 {
                // Specialized 2x2 Bayer fast paths: row-hoisted channel pairs
                // (`c0`, `c1`) with pure `f32` `ddx`/`ddy` stepping and scalar
                // pair accumulators so the innermost tap loop does no channel
                // LUT indexing.
                let bayer_lut: [usize; 4] = [
                    pattern.color_at(0, 0).rgb_index().unwrap_or(1),
                    pattern.color_at(0, 1).rgb_index().unwrap_or(1),
                    pattern.color_at(1, 0).rgb_index().unwrap_or(1),
                    pattern.color_at(1, 1).rgb_index().unwrap_or(1),
                ];
                if !extend_dr {
                    splat_loop(
                        &mut self.num,
                        &mut self.den,
                        &mut self.eff_count,
                        ow,
                        inv_s,
                        sw,
                        sh,
                        &self.kernels,
                        &self.radii,
                        alignment,
                        robustness,
                        inv_e,
                        frame_weight,
                        |tap| {
                            let [ka, kb, kc] = tap.inv_cov;
                            let mut n_acc = [0.0f32; 3];
                            let mut d_acc = [0.0f32; 3];
                            let x_phase0 = tap.sx0 & 1;
                            let x_phase1 = x_phase0 ^ 1;
                            let tap_len = tap.sx1 - tap.sx0 + 1;
                            let mut row_off = tap.sy0 * sw + tap.sx0;
                            let mut ddy = tap.ddy0;
                            for syu in tap.sy0..=tap.sy1 {
                                let kc_ddy2 = kc * ddy * ddy;
                                let two_kb_ddy = 2.0 * kb * ddy;
                                let row_phase = (syu & 1) << 1;
                                let c0 = bayer_lut[row_phase | x_phase0];
                                let c1 = bayer_lut[row_phase | x_phase1];
                                let (pairs, rem) =
                                    samples[row_off..row_off + tap_len].as_chunks::<2>();
                                let mut ddx = tap.ddx0;
                                let mut n0 = 0.0f32;
                                let mut d0 = 0.0f32;
                                let mut n1 = 0.0f32;
                                let mut d1 = 0.0f32;
                                let eval = |ddx: f32, v_raw: f32, n: &mut f32, d: &mut f32| {
                                    let quad = (ka * ddx + two_kb_ddy) * ddx + kc_ddy2;
                                    if quad <= 16.0 && v_raw.is_finite() {
                                        let w = fast_exp_neg_half_lut(exp_lut, quad);
                                        *n += w * v_raw;
                                        *d += w;
                                    }
                                };
                                for &[v0, v1] in pairs {
                                    eval(ddx, v0, &mut n0, &mut d0);
                                    ddx += 1.0;
                                    eval(ddx, v1, &mut n1, &mut d1);
                                    ddx += 1.0;
                                }
                                if let Some(&v0) = rem.first() {
                                    eval(ddx, v0, &mut n0, &mut d0);
                                }
                                n_acc[c0] += n0;
                                d_acc[c0] += d0;
                                n_acc[c1] += n1;
                                d_acc[c1] += d1;
                                ddy += 1.0;
                                row_off += sw;
                            }
                            (n_acc, d_acc)
                        },
                    );
                } else {
                    splat_loop(
                        &mut self.num,
                        &mut self.den,
                        &mut self.eff_count,
                        ow,
                        inv_s,
                        sw,
                        sh,
                        &self.kernels,
                        &self.radii,
                        alignment,
                        robustness,
                        inv_e,
                        frame_weight,
                        |tap| {
                            let [ka, kb, kc] = tap.inv_cov;
                            let mut n_acc = [0.0f32; 3];
                            let mut d_acc = [0.0f32; 3];
                            let mut n_clip = [0.0f32; 3];
                            let mut d_clip = [0.0f32; 3];
                            let x_phase0 = tap.sx0 & 1;
                            let x_phase1 = x_phase0 ^ 1;
                            let tap_len = tap.sx1 - tap.sx0 + 1;
                            let mut row_off = tap.sy0 * sw + tap.sx0;
                            let mut ddy = tap.ddy0;
                            for syu in tap.sy0..=tap.sy1 {
                                let kc_ddy2 = kc * ddy * ddy;
                                let two_kb_ddy = 2.0 * kb * ddy;
                                let row_phase = (syu & 1) << 1;
                                let c0 = bayer_lut[row_phase | x_phase0];
                                let c1 = bayer_lut[row_phase | x_phase1];
                                let (pairs, rem) =
                                    samples[row_off..row_off + tap_len].as_chunks::<2>();
                                let mut ddx = tap.ddx0;
                                let mut n0 = 0.0f32;
                                let mut d0 = 0.0f32;
                                let mut nc0 = 0.0f32;
                                let mut dc0 = 0.0f32;
                                let mut n1 = 0.0f32;
                                let mut d1 = 0.0f32;
                                let mut nc1 = 0.0f32;
                                let mut dc1 = 0.0f32;
                                let eval =
                                    |ddx: f32,
                                     v_raw: f32,
                                     n: &mut f32,
                                     d: &mut f32,
                                     nc: &mut f32,
                                     dc: &mut f32| {
                                        let quad = (ka * ddx + two_kb_ddy) * ddx + kc_ddy2;
                                        if quad <= 16.0 && v_raw.is_finite() {
                                            let gw = fast_exp_neg_half_lut(exp_lut, quad);
                                            if v_raw >= CLIP {
                                                if hdr_clip_w > 0.0 {
                                                    let w = gw * hdr_clip_w;
                                                    *nc += w * v_raw;
                                                    *dc += w;
                                                }
                                            } else {
                                                *n += gw * v_raw;
                                                *d += gw;
                                            }
                                        }
                                    };
                                for &[v0, v1] in pairs {
                                    eval(ddx, v0, &mut n0, &mut d0, &mut nc0, &mut dc0);
                                    ddx += 1.0;
                                    eval(ddx, v1, &mut n1, &mut d1, &mut nc1, &mut dc1);
                                    ddx += 1.0;
                                }
                                if let Some(&v0) = rem.first() {
                                    eval(ddx, v0, &mut n0, &mut d0, &mut nc0, &mut dc0);
                                }
                                n_acc[c0] += n0;
                                d_acc[c0] += d0;
                                n_clip[c0] += nc0;
                                d_clip[c0] += dc0;
                                n_acc[c1] += n1;
                                d_acc[c1] += d1;
                                n_clip[c1] += nc1;
                                d_clip[c1] += dc1;
                                ddy += 1.0;
                                row_off += sw;
                            }
                            apply_local_hdr_weight(
                                &mut n_acc,
                                &mut d_acc,
                                n_clip,
                                d_clip,
                                noise_a_y,
                                b_floor,
                                read_thresh_y,
                                e2_ref_var,
                            );
                            (n_acc, d_acc)
                        },
                    );
                }
            } else {
                // General repeating CFA (e.g. 6x6 X-Trans).
                let (pw, ph) = (pattern.width, pattern.height);
                let lut: Vec<usize> = (0..ph)
                    .flat_map(|r| {
                        (0..pw).map(move |c| pattern.color_at(r, c).rgb_index().unwrap_or(1))
                    })
                    .collect();
                splat_loop(
                    &mut self.num,
                    &mut self.den,
                    &mut self.eff_count,
                    ow,
                    inv_s,
                    sw,
                    sh,
                    &self.kernels,
                    &self.radii,
                    alignment,
                    robustness,
                    inv_e,
                    frame_weight,
                    |tap| {
                        let [ka, kb, kc] = tap.inv_cov;
                        let mut n_acc = [0.0f32; 3];
                        let mut d_acc = [0.0f32; 3];
                        let mut n_clip = [0.0f32; 3];
                        let mut d_clip = [0.0f32; 3];
                        let px_start = tap.sx0 % pw;
                        let mut py_mod = tap.sy0 % ph;
                        let tap_len = tap.sx1 - tap.sx0 + 1;
                        let mut row_off = tap.sy0 * sw + tap.sx0;
                        let mut ddy = tap.ddy0;
                        for _ in tap.sy0..=tap.sy1 {
                            let kc_ddy2 = kc * ddy * ddy;
                            let two_kb_ddy = 2.0 * kb * ddy;
                            let lut_row = &lut[py_mod * pw..py_mod * pw + pw];
                            py_mod += 1;
                            if py_mod == ph {
                                py_mod = 0;
                            }
                            let s_row = &samples[row_off..row_off + tap_len];
                            let mut px_mod = px_start;
                            let mut ddx = tap.ddx0;
                            for &v_raw in s_row {
                                let phase = px_mod;
                                px_mod += 1;
                                if px_mod == pw {
                                    px_mod = 0;
                                }
                                let quad = (ka * ddx + two_kb_ddy) * ddx + kc_ddy2;
                                if quad <= 16.0 && v_raw.is_finite() {
                                    let gw = fast_exp_neg_half_lut(exp_lut, quad);
                                    let c = lut_row[phase];
                                    if extend_dr && v_raw >= CLIP {
                                        if hdr_clip_w > 0.0 {
                                            let w = gw * hdr_clip_w;
                                            n_clip[c] += w * v_raw;
                                            d_clip[c] += w;
                                        }
                                    } else {
                                        n_acc[c] += gw * v_raw;
                                        d_acc[c] += gw;
                                    }
                                }
                                ddx += 1.0;
                            }
                            ddy += 1.0;
                            row_off += sw;
                        }
                        if extend_dr {
                            apply_local_hdr_weight(
                                &mut n_acc,
                                &mut d_acc,
                                n_clip,
                                d_clip,
                                noise_a_y,
                                b_floor,
                                read_thresh_y,
                                e2_ref_var,
                            );
                        }
                        (n_acc, d_acc)
                    },
                );
            }
        } else if prepared.monochrome {
            splat_loop(
                &mut self.num,
                &mut self.den,
                &mut self.eff_count,
                ow,
                inv_s,
                sw,
                sh,
                &self.kernels,
                &self.radii,
                alignment,
                robustness,
                inv_e,
                frame_weight,
                |tap| {
                    let [ka, kb, kc] = tap.inv_cov;
                    let mut n_acc = 0.0f32;
                    let mut d_acc = 0.0f32;
                    let mut n_clip = 0.0f32;
                    let mut d_clip = 0.0f32;
                    let tap_len = tap.sx1 - tap.sx0 + 1;
                    let mut row_off = tap.sy0 * sw + tap.sx0;
                    let mut ddy = tap.ddy0;
                    for _ in tap.sy0..=tap.sy1 {
                        let kc_ddy2 = kc * ddy * ddy;
                        let two_kb_ddy = 2.0 * kb * ddy;
                        let s_row = &samples[row_off..row_off + tap_len];
                        let mut ddx = tap.ddx0;
                        for &v_raw in s_row {
                            let quad = (ka * ddx + two_kb_ddy) * ddx + kc_ddy2;
                            if quad <= 16.0 && v_raw.is_finite() {
                                let gw = fast_exp_neg_half_lut(exp_lut, quad);
                                if extend_dr && v_raw >= CLIP {
                                    if hdr_clip_w > 0.0 {
                                        let w = gw * hdr_clip_w;
                                        n_clip += w * v_raw;
                                        d_clip += w;
                                    }
                                } else {
                                    n_acc += gw * v_raw;
                                    d_acc += gw;
                                }
                            }
                            ddx += 1.0;
                        }
                        ddy += 1.0;
                        row_off += sw;
                    }
                    let mut n3 = [n_acc; 3];
                    let mut d3 = [d_acc; 3];
                    if extend_dr {
                        apply_local_hdr_weight(
                            &mut n3,
                            &mut d3,
                            [n_clip; 3],
                            [d_clip; 3],
                            noise_a_y,
                            b_floor,
                            read_thresh_y,
                            e2_ref_var,
                        );
                    }
                    (n3, d3)
                },
            );
        } else if prepared.channels == 3 {
            splat_loop(
                &mut self.num,
                &mut self.den,
                &mut self.eff_count,
                ow,
                inv_s,
                sw,
                sh,
                &self.kernels,
                &self.radii,
                alignment,
                robustness,
                inv_e,
                frame_weight,
                |tap| {
                    let [ka, kb, kc] = tap.inv_cov;
                    let mut n_acc = [0.0f32; 3];
                    let mut d_acc = [0.0f32; 3];
                    let mut n_clip = [0.0f32; 3];
                    let mut d_clip = [0.0f32; 3];
                    let tap_len3 = (tap.sx1 - tap.sx0 + 1) * 3;
                    let row_stride3 = sw * 3;
                    let mut row_off3 = (tap.sy0 * sw + tap.sx0) * 3;
                    let mut ddy = tap.ddy0;
                    for _ in tap.sy0..=tap.sy1 {
                        let kc_ddy2 = kc * ddy * ddy;
                        let two_kb_ddy = 2.0 * kb * ddy;
                        let mut ddx = tap.ddx0;
                        for px_s in samples[row_off3..row_off3 + tap_len3].as_chunks::<3>().0 {
                            let quad = (ka * ddx + two_kb_ddy) * ddx + kc_ddy2;
                            if quad <= 16.0 && px_s.iter().all(|v| v.is_finite()) {
                                let gw = fast_exp_neg_half_lut(exp_lut, quad);
                                let clipped = extend_dr
                                    && (px_s[0] >= CLIP || px_s[1] >= CLIP || px_s[2] >= CLIP);
                                if clipped {
                                    if hdr_clip_w > 0.0 {
                                        let w = gw * hdr_clip_w;
                                        n_clip[0] += w * px_s[0];
                                        n_clip[1] += w * px_s[1];
                                        n_clip[2] += w * px_s[2];
                                        d_clip[0] += w;
                                        d_clip[1] += w;
                                        d_clip[2] += w;
                                    }
                                } else {
                                    n_acc[0] += gw * px_s[0];
                                    n_acc[1] += gw * px_s[1];
                                    n_acc[2] += gw * px_s[2];
                                    d_acc[0] += gw;
                                    d_acc[1] += gw;
                                    d_acc[2] += gw;
                                }
                            }
                            ddx += 1.0;
                        }
                        ddy += 1.0;
                        row_off3 += row_stride3;
                    }
                    if extend_dr {
                        apply_local_hdr_weight(
                            &mut n_acc,
                            &mut d_acc,
                            n_clip,
                            d_clip,
                            noise_a_y,
                            b_floor,
                            read_thresh_y,
                            e2_ref_var,
                        );
                    }
                    (n_acc, d_acc)
                },
            );
        }
    }

    /// Normalize accumulated `(num, den)` in-place and smoothly blend toward
    /// the signed-demosaiced reference image where motion rejection left sparse
    /// support (`eff_count` near 1.0), avoiding single-frame zippering, hard
    /// seams around moving objects, and extra full-canvas allocations.
    pub fn finish_with_fallback(
        mut self,
        ref_rgb: &[f32],
        ref_width: usize,
        ref_height: usize,
    ) -> CameraImage {
        let ow = self.out_width;
        let oh = self.out_height;
        let inv_s = 1.0 / f64::from(self.scale);

        // Reuse `self.num` in place to avoid allocating a second full RGB canvas.
        self.num
            .par_chunks_mut(ow * 3)
            .zip(self.den.par_chunks(ow * 3))
            .zip(self.eff_count.par_chunks(ow))
            .enumerate()
            .for_each(|(oy, ((n_row, d_row), e_row))| {
                let py = (oy as f64 + 0.5) * inv_s - 0.5;
                for (ox, &eff) in e_row.iter().enumerate().take(ow) {
                    let px = (ox as f64 + 0.5) * inv_s - 0.5;
                    let o3 = ox * 3;
                    // Smooth blend factor: 1.0 when >= ~2 frames contributed,
                    // smoothly falling to 0.0 when only the reference survived.
                    let mut alpha = ((eff - 1.05) / 0.85).clamp(0.0, 1.0);
                    // Smoothstep for C1 continuity (zero visible seam).
                    alpha = alpha * alpha * (3.0 - 2.0 * alpha);

                    let need_ref = alpha < 0.999
                        || d_row[o3] < 1e-5
                        || d_row[o3 + 1] < 1e-5
                        || d_row[o3 + 2] < 1e-5;
                    let fallback = if need_ref {
                        sample_rgb_bilinear(ref_rgb, ref_width, ref_height, px, py)
                    } else {
                        [0.0; 3]
                    };
                    // Never blend a clipped reference pixel back into recovered
                    // HDR highlights when valid splat support exists.
                    if need_ref
                        && (fallback[0] >= CLIP || fallback[1] >= CLIP || fallback[2] >= CLIP)
                        && d_row[o3] > 1e-8
                        && d_row[o3 + 1] > 1e-8
                        && d_row[o3 + 2] > 1e-8
                    {
                        alpha = 1.0;
                    }

                    for c in 0..3 {
                        let d = d_row[o3 + c];
                        n_row[o3 + c] = if d > 1e-8 {
                            let sp = n_row[o3 + c] / d;
                            if alpha >= 0.999 {
                                sp
                            } else {
                                alpha * sp + (1.0 - alpha) * fallback[c]
                            }
                        } else {
                            fallback[c]
                        };
                    }
                }
            });

        // Release denominator and kernel buffers before banded post-splat
        // refinement so peak RAM stays flat even on 100+ MP 2x MFSR outputs.
        let mut out = self.num;
        let eff_count = self.eff_count;
        drop(self.den);
        drop(self.kernels);
        drop(self.radii);

        // Post-splat refinement shared identically by CPU and Metal GPU:
        // 1. Correlation-gated 3x3 luminance-guided centroid chroma cleanup
        // 2. Per-pixel `eff_count` low-count chroma noise adaptation
        // 3. Mild noise-gated luminance-only PSF micro-acutance restoration
        if self.frames_added > 1 && ow >= 3 && oh >= 3 {
            post_splat_refine(
                &mut out,
                &eff_count,
                ow,
                oh,
                self.scale,
                self.gains,
                &self.noise_bal,
                self.frames_added,
            );
        }

        CameraImage::from_data(ow, oh, out).expect("splat output size")
    }
}

/// Shared CPU + GPU post-splat refinement pass (bounded 64-row bands):
/// 1. [`refine_centroid_chroma`] (irregular-centroid color moire suppression).
/// 2. Per-pixel `eff_count` low-count bilateral chroma cleanup where motion
///    rejection dropped surviving support to `< 2.2` frames (eliminating
///    jarring single-frame color-noise patches while keeping luminance crisp).
/// 3. Mild noise-gated luminance-only PSF compensation (restores optical
///    micro-acutance softened by 0th-order Gaussian kernel splatting without
///    boosting flat noise or ringing highlights).
#[allow(clippy::too_many_arguments)]
pub fn post_splat_refine(
    rgb: &mut [f32],
    eff_count: &[f32],
    w: usize,
    h: usize,
    scale: f32,
    gains: [f32; 3],
    noise_bal: &NoiseModel,
    n_frames: usize,
) {
    refine_centroid_chroma(rgb, w, h, gains, noise_bal, n_frames);
    if w < 3 || h < 3 || eff_count.len() != w * h || n_frames < 2 {
        return;
    }

    const BAND: usize = 64;
    let [g0, g1, g2] = gains;
    let inv_g = gains.map(|g| 1.0 / g.max(1e-6));
    let a_l = 0.25 * noise_bal.a[0] + 0.50 * noise_bal.a[1] + 0.25 * noise_bal.a[2];
    let b_l = 0.25 * noise_bal.b[0] + 0.50 * noise_bal.b[1] + 0.25 * noise_bal.b[2];
    let psf_amount = if scale > 1.0 { 0.28f32 } else { 0.20f32 };
    let do_low_count = n_frames >= 3;

    let max_pad_h = (BAND + 2).min(h);
    let mut band_src = vec![[0.0f32; 3]; max_pad_h * w];
    let mut band_lum = vec![0.0f32; max_pad_h * w];

    let mut y_start = 0usize;
    while y_start < h {
        let y_end = (y_start + BAND).min(h);
        let pad_top = y_start.saturating_sub(1);
        let pad_bot = (y_end + 1).min(h);
        let pad_h = pad_bot - pad_top;
        let pad_len = pad_h * w;

        let src_slice = &mut band_src[..pad_len];
        let lum_slice = &mut band_lum[..pad_len];
        src_slice
            .par_chunks_mut(w)
            .zip(lum_slice.par_chunks_mut(w))
            .zip(rgb[pad_top * w * 3..pad_bot * w * 3].par_chunks(w * 3))
            .for_each(|((s_row, l_row), in_row)| {
                let (in_px, _) = in_row.as_chunks::<3>();
                for ((sd, ld), &[r, g, b]) in s_row.iter_mut().zip(l_row.iter_mut()).zip(in_px) {
                    let br = r * g0;
                    let bg = g * g1;
                    let bb = b * g2;
                    *sd = [br, bg, bb];
                    *ld = 0.25 * br + 0.50 * bg + 0.25 * bb;
                }
            });

        let src_ref: &[[f32; 3]] = src_slice;
        let lum_ref: &[f32] = lum_slice;

        rgb[y_start * w * 3..y_end * w * 3]
            .par_chunks_mut(w * 3)
            .zip(eff_count[y_start * w..y_end * w].par_chunks(w))
            .enumerate()
            .for_each(|(dy, (dst_row, eff_row))| {
                let by = (y_start + dy) - pad_top;
                let ym = by.saturating_sub(1) * w;
                let yc = by * w;
                let yp = (by + 1).min(pad_h - 1) * w;
                let (dst_px, _) = dst_row.as_chunks_mut::<3>();

                for (x, (dst, &eff)) in dst_px.iter_mut().zip(eff_row).enumerate() {
                    let c_bal = src_ref[yc + x];
                    let lum_c = lum_ref[yc + x];
                    if !(lum_c.is_finite()
                        && c_bal[0].is_finite()
                        && c_bal[1].is_finite()
                        && c_bal[2].is_finite())
                    {
                        continue;
                    }
                    let xm = x.saturating_sub(1);
                    let xp = (x + 1).min(w - 1);

                    // 1. Per-pixel `eff_count` bilateral chroma cleanup on
                    //    motion-rejected 1-2 frame zones (preserves luminance 100%).
                    if do_low_count && eff < 2.2 {
                        let low_blend = ((2.2 - eff) / 1.2).clamp(0.0, 1.0) * 0.60;
                        let sigma_l = ((a_l * lum_c.max(0.0) + b_l).max(Noise::READ_FLOOR)
                            / eff.max(1.0))
                        .sqrt();
                        let inv_2s2 = 0.5 / (2.5 * sigma_l).max(1e-5).powi(2);
                        let mut sum_rg = 0.0f32;
                        let mut sum_bg = 0.0f32;
                        let mut w_tot = 0.0f32;
                        for &ry in &[ym, yc, yp] {
                            for &rx in &[xm, x, xp] {
                                let nl = lum_ref[ry + rx];
                                let nc = src_ref[ry + rx];
                                if !(nl.is_finite() && nc[0].is_finite() && nc[2].is_finite()) {
                                    continue;
                                }
                                let dl = nl - lum_c;
                                let wt = (-dl * dl * inv_2s2).exp();
                                sum_rg += wt * (nc[0] - nl);
                                sum_bg += wt * (nc[2] - nl);
                                w_tot += wt;
                            }
                        }
                        if w_tot > 1e-6 {
                            let filt_r = lum_c + sum_rg / w_tot;
                            let filt_b = lum_c + sum_bg / w_tot;
                            let nr = c_bal[0] + low_blend * (filt_r - c_bal[0]);
                            let nb = c_bal[2] + low_blend * (filt_b - c_bal[2]);
                            // Preserve exact balanced luminance `0.25 R + 0.5 G + 0.25 B`.
                            let ng = 2.0 * lum_c - 0.5 * (nr + nb);
                            dst[0] = nr * inv_g[0];
                            dst[1] = ng * inv_g[1];
                            dst[2] = nb * inv_g[2];
                        }
                        continue;
                    }

                    // 2. Mild noise-gated luminance-only PSF compensation on
                    //    well-stacked interior pixels below highlights. Starts
                    //    smoothly at `psf_eff_lo` (2.2 when low-count cleanup is
                    //    active, 1.5 on 2-frame bursts) for C0 continuity across
                    //    motion boundaries.
                    let psf_eff_lo = if do_low_count { 2.2 } else { 1.5 };
                    if eff >= psf_eff_lo
                        && lum_c > 1e-4
                        && dst[0] < 0.85
                        && dst[1] < 0.85
                        && dst[2] < 0.85
                    {
                        let l00 = lum_ref[ym + xm];
                        let l01 = lum_ref[ym + x];
                        let l02 = lum_ref[ym + xp];
                        let l10 = lum_ref[yc + xm];
                        let l12 = lum_ref[yc + xp];
                        let l20 = lum_ref[yp + xm];
                        let l21 = lum_ref[yp + x];
                        let l22 = lum_ref[yp + xp];
                        let l_blur = (l00
                            + 2.0 * l01
                            + l02
                            + 2.0 * l10
                            + 4.0 * lum_c
                            + 2.0 * l12
                            + l20
                            + 2.0 * l21
                            + l22)
                            * (1.0 / 16.0);
                        let l_mean =
                            (l00 + l01 + l02 + l10 + lum_c + l12 + l20 + l21 + l22) * (1.0 / 9.0);
                        let var_l = ((l00 - l_mean).powi(2)
                            + (l01 - l_mean).powi(2)
                            + (l02 - l_mean).powi(2)
                            + (l10 - l_mean).powi(2)
                            + (lum_c - l_mean).powi(2)
                            + (l12 - l_mean).powi(2)
                            + (l20 - l_mean).powi(2)
                            + (l21 - l_mean).powi(2)
                            + (l22 - l_mean).powi(2))
                            * (1.0 / 9.0);
                        let noise_l = (a_l * lum_c.max(0.0) + b_l).max(Noise::READ_FLOOR) / eff;
                        let snr_gate =
                            ((var_l / (noise_l * 6.0).max(1e-12) - 1.0) / 3.0).clamp(0.0, 1.0);
                        if snr_gate > 0.01 {
                            let eff_gate = ((eff - psf_eff_lo) / 1.5).clamp(0.0, 1.0);
                            let cap = 0.10 * lum_c.max(0.02);
                            let dl = (lum_c - l_blur).clamp(-cap, cap);
                            let ratio = ((lum_c + psf_amount * snr_gate * eff_gate * dl) / lum_c)
                                .clamp(0.85, 1.15);
                            dst[0] *= ratio;
                            dst[1] *= ratio;
                            dst[2] *= ratio;
                        }
                    }
                }
            });

        y_start = y_end;
    }
}

/// Correlation-gated 3x3 luminance-guided linear chroma refinement, processed
/// in bounded horizontal bands with separable 3-tap horizontal/vertical moment
/// sums so peak memory stays small and inner loops stay free of redundant
/// white-balance multiplies.
pub fn refine_centroid_chroma(
    rgb: &mut [f32],
    w: usize,
    h: usize,
    gains: [f32; 3],
    noise_bal: &NoiseModel,
    n_frames: usize,
) {
    if w < 3 || h < 3 {
        return;
    }
    const BAND: usize = 64;
    let [g0, g1, g2] = gains;
    let inv_g = gains.map(|g| 1.0 / g.max(1e-6));
    let n_f = n_frames.max(1) as f32;
    let a_l = (0.25 * noise_bal.a[0] + 0.50 * noise_bal.a[1] + 0.25 * noise_bal.a[2]) / n_f;
    let b_l = (0.25 * noise_bal.b[0] + 0.50 * noise_bal.b[1] + 0.25 * noise_bal.b[2]) / n_f;

    // Reusable band scratch buffers (66 rows max): pre-scaled balanced RGB,
    // luminance, and 11 horizontal 3-tap moment sums per pixel.
    let max_pad_h = (BAND + 2).min(h);
    let mut band_bal = vec![[0.0f32; 3]; max_pad_h * w];
    let mut band_luma = vec![0.0f32; max_pad_h * w];
    let mut h_mom = vec![[0.0f64; 11]; max_pad_h * w];

    let mut y_start = 0usize;
    while y_start < h {
        let y_end = (y_start + BAND).min(h);
        let pad_top = y_start.saturating_sub(1);
        let pad_bot = (y_end + 1).min(h);
        let pad_h = pad_bot - pad_top;
        let pad_len = pad_h * w;

        let bal_slice = &mut band_bal[..pad_len];
        let luma_slice = &mut band_luma[..pad_len];
        let h_slice = &mut h_mom[..pad_len];

        bal_slice
            .par_chunks_mut(w)
            .zip(luma_slice.par_chunks_mut(w))
            .zip(h_slice.par_chunks_mut(w))
            .zip(rgb[pad_top * w * 3..pad_bot * w * 3].par_chunks(w * 3))
            .for_each(|(((b_row, l_row), m_row), src_row)| {
                let (src_px, _) = src_row.as_chunks::<3>();
                for ((b_dst, l_dst), &[r, g, b]) in
                    b_row.iter_mut().zip(l_row.iter_mut()).zip(src_px)
                {
                    let br = r * g0;
                    let bg = g * g1;
                    let bb = b * g2;
                    *b_dst = [br, bg, bb];
                    *l_dst = 0.25 * br + 0.50 * bg + 0.25 * bb;
                }
                // Separable horizontal 3-tap moment sums:
                // [sum_l, sum_l2, sum_r, sum_r2, sum_rl, sum_g, sum_g2, sum_gl,
                //  sum_b, sum_b2, sum_bl].
                for (x, m_dst) in m_row.iter_mut().enumerate().take(w) {
                    let x0 = x.saturating_sub(1);
                    let x1 = (x + 1).min(w - 1);
                    let mut m = [0.0f64; 11];
                    for xx in x0..=x1 {
                        let lv = f64::from(l_row[xx]);
                        let [br, bg, bb] = b_row[xx];
                        let r = f64::from(br);
                        let g = f64::from(bg);
                        let b = f64::from(bb);
                        m[0] += lv;
                        m[1] += lv * lv;
                        m[2] += r;
                        m[3] += r * r;
                        m[4] += r * lv;
                        m[5] += g;
                        m[6] += g * g;
                        m[7] += g * lv;
                        m[8] += b;
                        m[9] += b * b;
                        m[10] += b * lv;
                    }
                    *m_dst = m;
                }
            });

        let bal_ref: &[[f32; 3]] = bal_slice;
        let luma_ref: &[f32] = luma_slice;
        let h_ref: &[[f64; 11]] = h_slice;

        rgb[y_start * w * 3..y_end * w * 3]
            .par_chunks_mut(w * 3)
            .enumerate()
            .for_each(|(dy, dst_row)| {
                let by = (y_start + dy) - pad_top;
                let y0 = by.saturating_sub(1);
                let y1 = (by + 1).min(pad_h - 1);
                let row_cnt = (y1 - y0 + 1) as f64;
                let row_center = by * w;
                let (dst_px, _) = dst_row.as_chunks_mut::<3>();

                for (x, dst) in dst_px.iter_mut().enumerate().take(w) {
                    let col_cnt = if x > 0 && x + 1 < w { 3.0 } else { 2.0 };
                    let inv_n = 1.0 / (row_cnt * col_cnt);
                    let mut m = [0.0f64; 11];
                    for yy in y0..=y1 {
                        let hm = h_ref[yy * w + x];
                        for k in 0..11 {
                            m[k] += hm[k];
                        }
                    }

                    let mu_l = m[0] * inv_n;
                    let var_l = (m[1] * inv_n - mu_l * mu_l).max(0.0);
                    let noise_var = f64::from((a_l * (mu_l as f32).max(0.0) + b_l).max(1e-10));
                    if var_l <= 3.0 * noise_var {
                        continue;
                    }
                    let gate =
                        ((var_l - 3.0 * noise_var) / (var_l + 3.0 * noise_var)).clamp(0.0, 1.0);
                    let idx = row_center + x;
                    let l_here = f64::from(luma_ref[idx]);
                    let cur_bal = bal_ref[idx];

                    for c in 0..3 {
                        let base = 2 + c * 3;
                        let mu_c = m[base] * inv_n;
                        let var_c = (m[base + 1] * inv_n - mu_c * mu_c).max(0.0);
                        let cov = m[base + 2] * inv_n - mu_c * mu_l;
                        // Only guide channels positively correlated with local
                        // luminance so opposing-brightness chromatic edges
                        // (e.g. red/cyan or blue/yellow) are never bled or
                        // desaturated.
                        if var_c <= 1e-12 || cov <= 0.0 {
                            continue;
                        }
                        let r2 = ((cov * cov) / (var_c * var_l)).clamp(0.0, 1.0);
                        let w_blend = gate * r2;
                        let a = (cov / (var_l + 1e-10)).clamp(0.0, 4.0);
                        let b = mu_c - a * mu_l;
                        let pred = a * l_here + b;
                        let cur = f64::from(cur_bal[c]);
                        let refined = (1.0 - w_blend) * cur + w_blend * pred;
                        dst[c] = (refined as f32) * inv_g[c];
                    }
                }
            });

        y_start = y_end;
    }
}

/// Optional reference-free hold-out prediction metric (cross-validation) for
/// verifying whether 2x MFSR adds real scene detail over native 1x Lanczos on
/// real bursts without ground truth.
///
/// Predicts `held_out`'s actual unclipped CFA photosites at their aligned
/// sub-pixel positions from both `native_rgb` (1x) and `sr_rgb` (at `scale`),
/// returning `(mse_native, mse_sr, noise_var, excess_ratio)` over the top 30%
/// textured photosites. An `excess_ratio < 0.9` confirms genuine super-resolved
/// scene information.
pub fn holdout_excess_ratio(
    native_rgb: &CameraImage,
    sr_rgb: &CameraImage,
    scale: f32,
    held_out: &SignedPrepared,
    alignment: &FrameAlignment,
    exposure: f64,
) -> Option<(f64, f64, f64, f64)> {
    let pattern = held_out.pattern.as_ref()?;
    let (w, h) = (held_out.width, held_out.height);
    let inv_global = alignment.global.inverse()?;
    let e = exposure.max(1e-6) as f32;

    // Gradient magnitude of native merge to identify textured pixels.
    let nat_luma: Vec<f32> = native_rgb
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| 0.25 * p[0] + 0.5 * p[1] + 0.25 * p[2])
        .collect();
    let (gx, gy) = sobel_3x3(&nat_luma, native_rgb.width, native_rgb.height);
    let mut grad: Vec<f32> = gx.iter().zip(&gy).map(|(&x, &y)| x.hypot(y)).collect();
    let k70 = ((grad.len() - 1) as f32 * 0.70).round() as usize;
    let (_, thresh, _) = grad.select_nth_unstable_by(k70, f32::total_cmp);
    let thresh = *thresh;
    // Recompute grad without mutating order:
    let grad_mag: Vec<f32> = gx.iter().zip(&gy).map(|(&x, &y)| x.hypot(y)).collect();

    let border = 6usize;
    let mut err_nat = 0.0f64;
    let mut err_sr = 0.0f64;
    let mut nvar_sum = 0.0f64;
    let mut count = 0usize;

    for sy in border..h.saturating_sub(border) {
        for sx in border..w.saturating_sub(border) {
            let v_raw = held_out.samples[sy * w + sx];
            if !v_raw.is_finite() || v_raw >= CLIP {
                continue;
            }
            // Invert q = H(p + f(p)) to first order: p ~= H^-1(q) - f(H^-1(q)).
            let (mut px, mut py) = inv_global.apply(sx as f64, sy as f64);
            if let Some(tf) = &alignment.tile_flow {
                let (fx, fy) = tf.sample_raw(px, py);
                px -= fx;
                py -= fy;
            }
            if px < border as f64
                || py < border as f64
                || px >= (native_rgb.width - border) as f64
                || py >= (native_rgb.height - border) as f64
            {
                continue;
            }
            let gm = grad_mag[(py.round() as usize) * native_rgb.width + (px.round() as usize)];
            if gm <= thresh {
                continue;
            }
            let c = pattern.color_at(sy, sx).rgb_index().unwrap_or(1);
            let val = v_raw / e;
            let p_nat = sample_channel_bicubic(
                &native_rgb.data,
                native_rgb.width,
                native_rgb.height,
                c,
                px,
                py,
            );
            let sr_x = f64::from(scale) * (px + 0.5) - 0.5;
            let sr_y = f64::from(scale) * (py + 0.5) - 0.5;
            let p_sr =
                sample_channel_bilinear(&sr_rgb.data, sr_rgb.width, sr_rgb.height, c, sr_x, sr_y);

            let dn = f64::from(p_nat - val);
            let ds = f64::from(p_sr - val);
            err_nat += dn * dn;
            err_sr += ds * ds;
            nvar_sum += f64::from(held_out.noise.variance(c, v_raw.max(0.0)) / (e * e));
            count += 1;
        }
    }
    if count < 64 {
        return None;
    }
    let nf = count as f64;
    let mse_nat = err_nat / nf;
    let mse_sr = err_sr / nf;
    let nv = nvar_sum / nf;
    let excess = (mse_sr - nv) / (mse_nat - nv).max(1e-12);
    Some((mse_nat, mse_sr, nv, excess))
}

// ------------------------------------------------------------------ helpers

/// Scale unbiased Gaussian-accumulated unclipped sums `(n_acc, d_acc)` by a
/// single shared inverse-variance HDR weight evaluated at the smooth local
/// Gaussian-averaged luminance `mu_local`, then add any darkest-frame clipped
/// fallback sums `(n_clip, d_clip)`.
///
/// Evaluating `var_s` once per output pixel on the smooth local mean instead
/// of per individual noisy photosite eliminates inverse-observed-variance
/// dark-noise bias and channel-mismatch green/magenta speckles while running
/// faster on both CPU and Metal GPU.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn apply_local_hdr_weight(
    n_acc: &mut [f32; 3],
    d_acc: &mut [f32; 3],
    n_clip: [f32; 3],
    d_clip: [f32; 3],
    noise_a_y: f32,
    b_floor: f32,
    read_thresh_y: f32,
    e2_ref_var: f32,
) {
    let mut lum_sum = 0.0f32;
    let mut lum_cnt = 0.0f32;
    if d_acc[0] > 1e-6 {
        lum_sum += 0.25 * (n_acc[0] / d_acc[0]);
        lum_cnt += 0.25;
    }
    if d_acc[1] > 1e-6 {
        lum_sum += 0.50 * (n_acc[1] / d_acc[1]);
        lum_cnt += 0.50;
    }
    if d_acc[2] > 1e-6 {
        lum_sum += 0.25 * (n_acc[2] / d_acc[2]);
        lum_cnt += 0.25;
    }
    let mu_local = if lum_cnt > 0.0 {
        (lum_sum / lum_cnt).max(0.0)
    } else {
        0.0
    };
    let level = if mu_local < read_thresh_y {
        0.0
    } else {
        mu_local
    };
    let var_s = (noise_a_y * level + b_floor).max(Noise::READ_FLOOR);
    let hdr_w = (e2_ref_var / var_s).clamp(1e-3, 1e3);
    for c in 0..3 {
        n_acc[c] = n_acc[c] * hdr_w + n_clip[c];
        d_acc[c] = d_acc[c] * hdr_w + d_clip[c];
    }
}

#[inline(always)]
fn add_scaled_6(acc: &mut [f32; 6], v: &[f32; 6], k: f32) {
    acc[0] += k * v[0];
    acc[1] += k * v[1];
    acc[2] += k * v[2];
    acc[3] += k * v[3];
    acc[4] += k * v[4];
    acc[5] += k * v[5];
}

fn gaussian_kernel_1d(sigma: f32) -> (usize, Vec<f32>) {
    let r = (3.0 * sigma).ceil().max(1.0) as isize;
    let k: Vec<f32> = (-r..=r)
        .map(|d| (-(d as f32).powi(2) / (2.0 * sigma * sigma)).exp())
        .collect();
    let s: f32 = k.iter().sum();
    let kn: Vec<f32> = k.into_iter().map(|v| v / s).collect();
    (r as usize, kn)
}

#[inline]
fn blur_row_1d(row: &[f32], dst: &mut [f32], kn: &[f32], ru: usize) {
    let w = row.len();
    let r = ru as isize;
    let w_m1 = w as isize - 1;
    let klen = kn.len();
    if w > 2 * ru {
        for (x, slot) in dst[..ru].iter_mut().enumerate() {
            let mut acc = 0.0f32;
            for (i, &kv) in kn.iter().enumerate() {
                let xx = (x as isize + i as isize - r).clamp(0, w_m1) as usize;
                acc += kv * row[xx];
            }
            *slot = acc;
        }
        for (offset, slot) in dst[ru..w - ru].iter_mut().enumerate() {
            let window = &row[offset..offset + klen];
            let mut acc = 0.0f32;
            for (&kv, &rv) in kn.iter().zip(window) {
                acc += kv * rv;
            }
            *slot = acc;
        }
        for (dx, slot) in dst[w - ru..w].iter_mut().enumerate() {
            let x = w - ru + dx;
            let mut acc = 0.0f32;
            for (i, &kv) in kn.iter().enumerate() {
                let xx = (x as isize + i as isize - r).clamp(0, w_m1) as usize;
                acc += kv * row[xx];
            }
            *slot = acc;
        }
    } else {
        for (x, slot) in dst.iter_mut().enumerate().take(w) {
            let mut acc = 0.0f32;
            for (i, &kv) in kn.iter().enumerate() {
                let xx = (x as isize + i as isize - r).clamp(0, w_m1) as usize;
                acc += kv * row[xx];
            }
            *slot = acc;
        }
    }
}

/// Separable 3x3 min and max envelopes over `src` (used by the fine-motion
/// foliage guard in [`compute_robustness_with_ref_and_dark_anchor`]).
fn box_min_max_3x3(src: &[f32], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    if w == 0 || h == 0 {
        return (Vec::new(), Vec::new());
    }
    let mut h_min = vec![0.0f32; w * h];
    let mut h_max = vec![0.0f32; w * h];
    h_min
        .par_chunks_mut(w)
        .zip(h_max.par_chunks_mut(w))
        .zip(src.par_chunks(w))
        .for_each(|((mn, mx), row)| {
            if w == 1 {
                mn[0] = row[0];
                mx[0] = row[0];
                return;
            }
            mn[0] = row[0].min(row[1]);
            mx[0] = row[0].max(row[1]);
            for x in 1..w - 1 {
                let a = row[x - 1];
                let b = row[x];
                let c = row[x + 1];
                mn[x] = a.min(b).min(c);
                mx[x] = a.max(b).max(c);
            }
            mn[w - 1] = row[w - 2].min(row[w - 1]);
            mx[w - 1] = row[w - 2].max(row[w - 1]);
        });

    let mut out_min = vec![0.0f32; w * h];
    let mut out_max = vec![0.0f32; w * h];
    out_min
        .par_chunks_mut(w)
        .zip(out_max.par_chunks_mut(w))
        .enumerate()
        .for_each(|(y, (mn, mx))| {
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(h - 1);
            mn.copy_from_slice(&h_min[y0 * w..(y0 + 1) * w]);
            mx.copy_from_slice(&h_max[y0 * w..(y0 + 1) * w]);
            for yy in (y0 + 1)..=y1 {
                let r_mn = &h_min[yy * w..(yy + 1) * w];
                let r_mx = &h_max[yy * w..(yy + 1) * w];
                for ((d_mn, d_mx), (&s_mn, &s_mx)) in
                    mn.iter_mut().zip(mx.iter_mut()).zip(r_mn.iter().zip(r_mx))
                {
                    *d_mn = d_mn.min(s_mn);
                    *d_mx = d_mx.max(s_mx);
                }
            }
        });
    (out_min, out_max)
}

/// Separable 3x3 cut-border box blur matching `sharpness::box_blur(src, w, h, 1)`
/// in two sequential passes without full-plane transposes.
fn box_blur_3x3(src: &[f32], w: usize, h: usize) -> Vec<f32> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mut tmp = vec![0.0f32; w * h];
    tmp.par_chunks_mut(w)
        .zip(src.par_chunks(w))
        .for_each(|(dst, row)| {
            if w == 1 {
                dst[0] = row[0];
                return;
            }
            dst[0] = ((f64::from(row[0]) + f64::from(row[1])) * 0.5) as f32;
            for (slot, win) in dst[1..w - 1].iter_mut().zip(row.windows(3)) {
                *slot = ((f64::from(win[0]) + f64::from(win[1]) + f64::from(win[2])) / 3.0) as f32;
            }
            dst[w - 1] = ((f64::from(row[w - 2]) + f64::from(row[w - 1])) * 0.5) as f32;
        });

    let mut out = vec![0.0f32; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, dst)| {
        if h == 1 {
            dst.copy_from_slice(&tmp[..w]);
        } else if y == 0 || y == h - 1 {
            let top = if y == 0 { 0 } else { h - 2 };
            let r0 = &tmp[top * w..(top + 1) * w];
            let r1 = &tmp[(top + 1) * w..(top + 2) * w];
            for (d, (&a, &b)) in dst.iter_mut().zip(r0.iter().zip(r1)) {
                *d = ((f64::from(a) + f64::from(b)) * 0.5) as f32;
            }
        } else {
            let r0 = &tmp[(y - 1) * w..y * w];
            let r1 = &tmp[y * w..(y + 1) * w];
            let r2 = &tmp[(y + 1) * w..(y + 2) * w];
            for (d, ((&a, &b), &c)) in dst.iter_mut().zip(r0.iter().zip(r1).zip(r2)) {
                *d = ((f64::from(a) + f64::from(b) + f64::from(c)) / 3.0) as f32;
            }
        }
    });
    out
}

/// Fused separable 3x3 cut-border box blur computing both local mean and local
/// variance `(mean_sq - mean^2).max(0.0)` in one horizontal + one vertical pass
/// without transposes or allocating a squared input plane.
fn box_blur_mean_and_var(src: &[f32], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    if w == 0 || h == 0 {
        return (Vec::new(), Vec::new());
    }
    let mut h_pair = vec![[0.0f32; 2]; w * h];
    h_pair
        .par_chunks_mut(w)
        .zip(src.par_chunks(w))
        .for_each(|(dst, row)| {
            if w == 1 {
                let v = row[0];
                dst[0] = [v, v * v];
                return;
            }
            let (v0, v1) = (row[0], row[1]);
            dst[0] = [
                ((f64::from(v0) + f64::from(v1)) * 0.5) as f32,
                ((f64::from(v0 * v0) + f64::from(v1 * v1)) * 0.5) as f32,
            ];
            for (slot, win) in dst[1..w - 1].iter_mut().zip(row.windows(3)) {
                let (a, b, c) = (win[0], win[1], win[2]);
                *slot = [
                    ((f64::from(a) + f64::from(b) + f64::from(c)) / 3.0) as f32,
                    ((f64::from(a * a) + f64::from(b * b) + f64::from(c * c)) / 3.0) as f32,
                ];
            }
            let (vl0, vl1) = (row[w - 2], row[w - 1]);
            dst[w - 1] = [
                ((f64::from(vl0) + f64::from(vl1)) * 0.5) as f32,
                ((f64::from(vl0 * vl0) + f64::from(vl1 * vl1)) * 0.5) as f32,
            ];
        });

    let mut mean = vec![0.0f32; w * h];
    let mut var = vec![0.0f32; w * h];
    mean.par_chunks_mut(w)
        .zip(var.par_chunks_mut(w))
        .enumerate()
        .for_each(|(y, (m_row, v_row))| {
            if h == 1 {
                let r0 = &h_pair[..w];
                for ((m, v), &[mu, msq]) in m_row.iter_mut().zip(v_row.iter_mut()).zip(r0) {
                    *m = mu;
                    *v = (msq - mu * mu).max(0.0);
                }
            } else if y == 0 || y == h - 1 {
                let top = if y == 0 { 0 } else { h - 2 };
                let r0 = &h_pair[top * w..(top + 1) * w];
                let r1 = &h_pair[(top + 1) * w..(top + 2) * w];
                for ((m, v), (a, b)) in m_row
                    .iter_mut()
                    .zip(v_row.iter_mut())
                    .zip(r0.iter().zip(r1))
                {
                    let mu = ((f64::from(a[0]) + f64::from(b[0])) * 0.5) as f32;
                    let msq = ((f64::from(a[1]) + f64::from(b[1])) * 0.5) as f32;
                    *m = mu;
                    *v = (msq - mu * mu).max(0.0);
                }
            } else {
                let r0 = &h_pair[(y - 1) * w..y * w];
                let r1 = &h_pair[y * w..(y + 1) * w];
                let r2 = &h_pair[(y + 1) * w..(y + 2) * w];
                for ((m, v), ((a, b), c)) in m_row
                    .iter_mut()
                    .zip(v_row.iter_mut())
                    .zip(r0.iter().zip(r1).zip(r2))
                {
                    let mu = ((f64::from(a[0]) + f64::from(b[0]) + f64::from(c[0])) / 3.0) as f32;
                    let msq = ((f64::from(a[1]) + f64::from(b[1]) + f64::from(c[1])) / 3.0) as f32;
                    *m = mu;
                    *v = (msq - mu * mu).max(0.0);
                }
            }
        });
    (mean, var)
}

/// Centered symmetric 1-px finite-difference outer product
/// `0.5 * (g_fwd g_fwd^T + g_bwd g_bwd^T)`. Guaranteed positive semi-definite
/// with zero spatial shift and peak frequency response at Nyquist (`0.5 cyc/px`).
#[cfg(test)]
fn nyquist_structure_tensor(plane: &[f32], w: usize, h: usize) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let mut gxx = vec![0.0f32; w * h];
    let mut gxy = vec![0.0f32; w * h];
    let mut gyy = vec![0.0f32; w * h];
    gxx.par_chunks_mut(w)
        .zip(gxy.par_chunks_mut(w))
        .zip(gyy.par_chunks_mut(w))
        .enumerate()
        .for_each(|(y, ((rxx, rxy), ryy))| {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            let row = &plane[y * w..];
            let up = &plane[ym * w..];
            let down = &plane[yp * w..];
            for x in 0..w {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);
                let c = row[x];
                let dxf = row[xp] - c;
                let dyf = down[x] - c;
                let dxb = c - row[xm];
                let dyb = c - up[x];
                rxx[x] = 0.5 * (dxf * dxf + dxb * dxb);
                rxy[x] = 0.5 * (dxf * dyf + dxb * dyb);
                ryy[x] = 0.5 * (dyf * dyf + dyb * dyb);
            }
        });
    (gxx, gxy, gyy)
}

fn sobel_3x3(plane: &[f32], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    let mut gx = vec![0.0f32; w * h];
    let mut gy = vec![0.0f32; w * h];
    gx.par_chunks_mut(w)
        .zip(gy.par_chunks_mut(w))
        .enumerate()
        .for_each(|(y, (rx, ry))| {
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(h - 1);
            let r0 = &plane[y0 * w..];
            let r1 = &plane[y * w..];
            let r2 = &plane[y1 * w..];
            for x in 0..w {
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(w - 1);
                rx[x] =
                    ((r0[x1] + 2.0 * r1[x1] + r2[x1]) - (r0[x0] + 2.0 * r1[x0] + r2[x0])) * 0.125;
                ry[x] = ((r2[x0] + 2.0 * r2[x] + r2[x1]) - (r0[x0] + 2.0 * r0[x] + r0[x1])) * 0.125;
            }
        });
    (gx, gy)
}

fn gaussian_blur(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma <= 0.0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let (ru, kn) = gaussian_kernel_1d(sigma);
    let r = ru as isize;

    let mut tmp = vec![0.0f32; w * h];
    tmp.par_chunks_mut(w)
        .zip(src.par_chunks(w))
        .for_each(|(dst, row)| blur_row_1d(row, dst, &kn, ru));

    let mut out = vec![0.0f32; w * h];
    let h_m1 = h as isize - 1;
    out.par_chunks_mut(w).enumerate().for_each(|(y, dst)| {
        let interior = y >= ru && y + ru < h;
        for (i, &kv) in kn.iter().enumerate() {
            let yy = if interior {
                y + i - ru
            } else {
                (y as isize + i as isize - r).clamp(0, h_m1) as usize
            };
            let row = &tmp[yy * w..(yy + 1) * w];
            for (o, &v) in dst.iter_mut().zip(row) {
                *o += kv * v;
            }
        }
    });
    out
}

fn erode_3x3(src: &[f32], w: usize, h: usize) -> Vec<f32> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mut out = vec![0.0f32; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, dst)| {
        let r0 = &src[y.saturating_sub(1) * w..][..w];
        let r1 = &src[y * w..][..w];
        let r2 = &src[(y + 1).min(h - 1) * w..][..w];
        if w == 1 {
            dst[0] = r0[0].min(r1[0]).min(r2[0]);
            return;
        }
        dst[0] = r0[0].min(r1[0]).min(r2[0]).min(r0[1].min(r1[1]).min(r2[1]));
        for (i, slot) in dst[1..w - 1].iter_mut().enumerate() {
            let a = r0[i].min(r1[i]).min(r2[i]);
            let b = r0[i + 1].min(r1[i + 1]).min(r2[i + 1]);
            let c = r0[i + 2].min(r1[i + 2]).min(r2[i + 2]);
            *slot = a.min(b).min(c);
        }
        let last = w - 1;
        dst[last] = r0[last - 1]
            .min(r1[last - 1])
            .min(r2[last - 1])
            .min(r0[last].min(r1[last]).min(r2[last]));
    });
    out
}

#[inline]
fn sample_rgb_bilinear(rgb: &[f32], w: usize, h: usize, px: f64, py: f64) -> [f32; 3] {
    let x = px.clamp(0.0, (w - 1) as f64 - 1e-4);
    let y = py.clamp(0.0, (h - 1) as f64 - 1e-4);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let ax = (x - x0 as f64) as f32;
    let ay = (y - y0 as f64) as f32;
    let i00 = (y0 * w + x0) * 3;
    let i10 = (y0 * w + x1) * 3;
    let i01 = (y1 * w + x0) * 3;
    let i11 = (y1 * w + x1) * 3;
    std::array::from_fn(|c| {
        let v0 = rgb[i00 + c] * (1.0 - ax) + rgb[i10 + c] * ax;
        let v1 = rgb[i01 + c] * (1.0 - ax) + rgb[i11 + c] * ax;
        v0 * (1.0 - ay) + v1 * ay
    })
}

#[inline]
fn sample_channel_bilinear(rgb: &[f32], w: usize, h: usize, c: usize, px: f64, py: f64) -> f32 {
    let x = px.clamp(0.0, (w - 1) as f64 - 1e-4);
    let y = py.clamp(0.0, (h - 1) as f64 - 1e-4);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let ax = (x - x0 as f64) as f32;
    let ay = (y - y0 as f64) as f32;
    let v0 = rgb[(y0 * w + x0) * 3 + c] * (1.0 - ax) + rgb[(y0 * w + x1) * 3 + c] * ax;
    let v1 = rgb[(y1 * w + x0) * 3 + c] * (1.0 - ax) + rgb[(y1 * w + x1) * 3 + c] * ax;
    v0 * (1.0 - ay) + v1 * ay
}

/// Catmull-Rom / cubic interpolation for fair native baseline in hold-out test.
#[inline]
fn sample_channel_bicubic(rgb: &[f32], w: usize, h: usize, c: usize, px: f64, py: f64) -> f32 {
    let x = px.clamp(0.0, (w - 1) as f64);
    let y = py.clamp(0.0, (h - 1) as f64);
    let ix = x.floor() as isize;
    let iy = y.floor() as isize;
    let fx = (x - ix as f64) as f32;
    let fy = (y - iy as f64) as f32;
    let cubic = |t: f32| -> [f32; 4] {
        let t2 = t * t;
        let t3 = t2 * t;
        [
            -0.5 * t3 + t2 - 0.5 * t,
            1.5 * t3 - 2.5 * t2 + 1.0,
            -1.5 * t3 + 2.0 * t2 + 0.5 * t,
            0.5 * t3 - 0.5 * t2,
        ]
    };
    let wx = cubic(fx);
    let wy = cubic(fy);
    let mut sum = 0.0f32;
    for (j, &wj) in wy.iter().enumerate() {
        let yy = (iy + j as isize - 1).clamp(0, h as isize - 1) as usize;
        let mut row = 0.0f32;
        for (i, &wi) in wx.iter().enumerate() {
            let xx = (ix + i as isize - 1).clamp(0, w as isize - 1) as usize;
            row += wi * rgb[(yy * w + xx) * 3 + c];
        }
        sum += wj * row;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::super::tileflow::TileFlowField;
    use super::*;
    use crate::color::monochrome_white_balance;
    use crate::raw::CfaPattern;
    use crate::register::Transform;
    use crate::sharpness;

    /// Reference unbanded `estimate_kernels_full` computing full-frame planes
    /// directly via `nyquist_structure_tensor`, `sobel_3x3`, and 7 `gaussian_blur`
    /// calls.
    #[allow(clippy::too_many_arguments)]
    fn estimate_kernels_full_reference(
        ref_rgb: &[f32],
        width: usize,
        height: usize,
        noise: &NoiseModel,
        gains: [f32; 3],
        n_frames: usize,
        scale: f32,
        params: KernelParams,
    ) -> Vec<[f32; 3]> {
        let gray: Vec<f32> = ref_rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| {
                (0.25 * p[0] * gains[0] + 0.50 * p[1] * gains[1] + 0.25 * p[2] * gains[2]).max(0.0)
            })
            .collect();
        let (nxx, nxy, nyy) = nyquist_structure_tensor(&gray, width, height);
        let (sgx, sgy) = sobel_3x3(&gray, width, height);
        let sxx: Vec<f32> = sgx.iter().map(|&v| v * v).collect();
        let sxy: Vec<f32> = sgx.iter().zip(&sgy).map(|(&x, &y)| x * y).collect();
        let syy: Vec<f32> = sgy.iter().map(|&v| v * v).collect();

        let sigma_raw = (params.tensor_sigma * 1.25).max(1.0);
        let njxx = gaussian_blur(&nxx, width, height, sigma_raw);
        let njxy = gaussian_blur(&nxy, width, height, sigma_raw);
        let njyy = gaussian_blur(&nyy, width, height, sigma_raw);
        let jxx = gaussian_blur(&sxx, width, height, sigma_raw);
        let jxy = gaussian_blur(&sxy, width, height, sigma_raw);
        let jyy = gaussian_blur(&syy, width, height, sigma_raw);
        let mu = gaussian_blur(&gray, width, height, 3.0);

        let bal_noise = noise.after_gains(gains);
        let a_mean = 0.25 * bal_noise.a[0] + 0.50 * bal_noise.a[1] + 0.25 * bal_noise.a[2];
        let b_mean = 0.25 * bal_noise.b[0] + 0.50 * bal_noise.b[1] + 0.25 * bal_noise.b[2];

        let (kd, stretch, shrink) = if scale > 1.0 {
            let mut kd_sr = params.k_detail.min(0.24);
            if n_frames > 1 {
                let factor = scale.min((n_frames as f32).sqrt()).sqrt();
                kd_sr = (kd_sr / factor).max(0.30 / scale);
            }
            (kd_sr, params.k_stretch.min(1.4), params.k_shrink.min(1.4))
        } else {
            (params.k_detail, params.k_stretch, params.k_shrink)
        };
        let s_flat = params.k_denoise.max(kd);
        let inv_snr_span = 1.0 / (params.snr_hi - params.snr_lo).max(1e-4);

        (0..width * height)
            .map(|i| {
                let nt = njxx[i] + njyy[i];
                let nd = ((njxx[i] - njyy[i]).powi(2) + 4.0 * njxy[i] * njxy[i])
                    .max(0.0)
                    .sqrt();
                let l1_nyq = 0.5 * (nt + nd);

                let var_gray = (a_mean * mu[i].max(0.0) + b_mean).max(1e-12);
                let snr = (l1_nyq / (var_gray * 2.0).max(1e-20)).sqrt();
                let flat = ((params.snr_hi - snr) * inv_snr_span).clamp(0.0, 1.0);

                let xx = jxx[i];
                let xy = jxy[i];
                let yy = jyy[i];
                let tr = xx + yy;
                let disc = ((xx - yy) * (xx - yy) + 4.0 * xy * xy).max(0.0).sqrt();
                let l1 = 0.5 * (tr + disc);
                let l2 = (0.5 * (tr - disc)).max(0.0);
                let theta = 0.5 * (2.0 * xy).atan2(xx - yy);
                let resolved = (4.0 * l1 / (l1_nyq + 1e-12)).clamp(0.0, 1.0);
                let aniso = ((l1 - l2) / (l1 + l2).max(1e-20)).clamp(0.0, 1.0).sqrt() * resolved;

                let s_across = kd / shrink.powf(aniso);
                let s_along = kd * stretch.powf(aniso);
                let s1 = (1.0 - flat) * s_across + flat * s_flat;
                let s2 = (1.0 - flat) * s_along + flat * s_flat;
                let (sin_t, cos_t) = theta.sin_cos();
                let i1 = 1.0 / (s1 * s1);
                let i2 = 1.0 / (s2 * s2);
                let a = cos_t * cos_t * i1 + sin_t * sin_t * i2;
                let b = cos_t * sin_t * (i1 - i2);
                let c = sin_t * sin_t * i1 + cos_t * cos_t * i2;
                [a, b, c]
            })
            .collect()
    }

    /// Reference `compute_robustness` using interleaved warping,
    /// `sharpness::box_blur`, and double `erode_3x3` on `valid`.
    #[allow(clippy::too_many_arguments)]
    fn compute_robustness_reference(
        ref_bin: &BinnedPlane,
        alt_bin: &BinnedPlane,
        alignment: &FrameAlignment,
        exposure: f64,
        ref_noise: &NoiseModel,
        alt_noise: &NoiseModel,
        robustness_mult: f32,
        extend_dr: bool,
        params: RobustnessParams,
    ) -> (Vec<f32>, f32) {
        let (w, h) = (ref_bin.width, ref_bin.height);
        let e = exposure.max(1e-6) as f32;
        let bin = ref_bin.bin;
        let t_bin = raw_to_bin_transform(&alignment.global, bin);

        let mut alt_warped = vec![0.0f32; w * h * 3];
        let mut alt_luma_warped = vec![0.0f32; w * h];
        let mut alt_hf_warped = vec![0.0f32; w * h];
        let mut valid = vec![false; w * h];
        let mut alt_clipped = vec![false; w * h];

        let raw_half = (bin - 1) as f64 * 0.5;
        let bin_f = bin as f64;
        let inv_bin = 1.0 / bin_f;

        for by in 0..h {
            let py = bin_f * by as f64 + raw_half;
            for bx in 0..w {
                let (ux, uy) = if let Some(tf) = &alignment.tile_flow {
                    let px = bin_f * bx as f64 + raw_half;
                    let (qx, qy) = tf.map_raw(&alignment.global, px, py);
                    ((qx - raw_half) * inv_bin, (qy - raw_half) * inv_bin)
                } else {
                    t_bin.apply(bx as f64, by as f64)
                };
                let dst_i = by * w + bx;
                if ux < 0.0 || uy < 0.0 || ux > (w - 1) as f64 || uy > (h - 1) as f64 {
                    alt_warped[dst_i * 3..dst_i * 3 + 3]
                        .copy_from_slice(&ref_bin.rgb[dst_i * 3..dst_i * 3 + 3]);
                    alt_luma_warped[dst_i] = ref_bin.luma[dst_i];
                    alt_hf_warped[dst_i] = ref_bin.hf_var[dst_i];
                    continue;
                }
                let x0 = (ux.floor() as usize).min(w - 1);
                let y0 = (uy.floor() as usize).min(h - 1);
                let x1 = (x0 + 1).min(w - 1);
                let y1 = (y0 + 1).min(h - 1);
                let ax = (ux - x0 as f64) as f32;
                let ay = (uy - y0 as f64) as f32;

                alt_clipped[dst_i] = alt_bin.clipped[y0 * w + x0]
                    || alt_bin.clipped[y0 * w + x1]
                    || alt_bin.clipped[y1 * w + x0]
                    || alt_bin.clipped[y1 * w + x1];
                valid[dst_i] = true;

                let l0 = alt_bin.luma[y0 * w + x0] * (1.0 - ax) + alt_bin.luma[y0 * w + x1] * ax;
                let l1 = alt_bin.luma[y1 * w + x0] * (1.0 - ax) + alt_bin.luma[y1 * w + x1] * ax;
                alt_luma_warped[dst_i] = (l0 * (1.0 - ay) + l1 * ay) / e;

                let h0 =
                    alt_bin.hf_var[y0 * w + x0] * (1.0 - ax) + alt_bin.hf_var[y0 * w + x1] * ax;
                let h1 =
                    alt_bin.hf_var[y1 * w + x0] * (1.0 - ax) + alt_bin.hf_var[y1 * w + x1] * ax;
                alt_hf_warped[dst_i] = (h0 * (1.0 - ay) + h1 * ay) / (e * e);

                let i00 = (y0 * w + x0) * 3;
                let i10 = (y0 * w + x1) * 3;
                let i01 = (y1 * w + x0) * 3;
                let i11 = (y1 * w + x1) * 3;
                for c in 0..3 {
                    let v0 = alt_bin.rgb[i00 + c] * (1.0 - ax) + alt_bin.rgb[i10 + c] * ax;
                    let v1 = alt_bin.rgb[i01 + c] * (1.0 - ax) + alt_bin.rgb[i11 + c] * ax;
                    alt_warped[dst_i * 3 + c] = (v0 * (1.0 - ay) + v1 * ay) / e;
                }
            }
        }

        let hf_r_3 = sharpness::box_blur(&ref_bin.hf_var, w, h, 1);
        let hf_a_3 = sharpness::box_blur(&alt_hf_warped, w, h, 1);
        let n_c: [f32; 3] = if bin == 3 {
            [2.0, 5.0, 2.0]
        } else {
            [1.0, 2.0, 1.0]
        };

        let mut z2 = vec![0.0f32; w * h];
        let inv_e2 = 1.0 / (e * e);
        for (c, &nc) in n_c.iter().enumerate() {
            let (r_ch, a_ch): (Vec<f32>, Vec<f32>) = if c == 1 {
                (ref_bin.luma.clone(), alt_luma_warped.clone())
            } else {
                (
                    ref_bin.rgb.iter().skip(c).step_by(3).copied().collect(),
                    alt_warped.iter().skip(c).step_by(3).copied().collect(),
                )
            };
            let mu_r = sharpness::box_blur(&r_ch, w, h, 1);
            let mu_a = sharpness::box_blur(&a_ch, w, h, 1);
            let (sq_r, sq_a) = if params.texture_tolerance > 0.0 {
                let r2: Vec<f32> = r_ch.iter().map(|&v| v * v).collect();
                let a2: Vec<f32> = a_ch.iter().map(|&v| v * v).collect();
                (
                    Some(sharpness::box_blur(&r2, w, h, 1)),
                    Some(sharpness::box_blur(&a2, w, h, 1)),
                )
            } else {
                (None, None)
            };

            for (i, z) in z2.iter_mut().enumerate() {
                let mr = mu_r[i];
                let ma = mu_a[i];
                let mu = (0.5 * (mr + ma)).max(0.0);
                let var_r = ref_noise.variance(c, mu).max(Noise::READ_FLOOR) / nc;
                let var_a = alt_noise
                    .variance(c, (mu * e).max(0.0))
                    .max(Noise::READ_FLOOR)
                    * inv_e2
                    / nc;
                let mut var = (var_r + var_a) / 9.0;
                if let (Some(sr), Some(sa)) = (&sq_r, &sq_a) {
                    let sv_r = (sr[i] - mr * mr).max(0.0);
                    let sv_a = (sa[i] - ma * ma).max(0.0);
                    let avg_px_var = 0.5 * (var_r + var_a);
                    let sig_var = (sv_r.min(sv_a) - avg_px_var).max(0.0);
                    let hf_common = (hf_r_3[i].min(hf_a_3[i]) - avg_px_var).max(0.0);
                    let hf_mult = if c == 1 { 0.15 } else { 3.0 };
                    var += params.texture_tolerance * sig_var + hf_mult * hf_common;
                }
                let d = mr - ma;
                *z += (d * d) / var.max(1e-12);
            }
        }

        let mut sample_z2: Vec<f32> = (0..w * h)
            .step_by(4)
            .filter(|&i| valid[i] && !ref_bin.clipped[i] && !alt_clipped[i])
            .map(|i| z2[i])
            .filter(|v| v.is_finite())
            .collect();
        let calib = if sample_z2.len() >= 64 {
            let q25 = sample_z2.len() / 4;
            sample_z2.select_nth_unstable_by(q25, f32::total_cmp);
            (sample_z2[q25] / CHI2_3_Q25).clamp(0.5, 2.0)
        } else {
            1.0
        };

        let inv_span = 1.0 / (params.t_hi - params.t_lo).max(1e-4);
        let ref_clip_grown = extend_dr.then(|| crate::merge::grow(&ref_bin.clipped, w, h, 1));
        let mut r_map: Vec<f32> = (0..w * h)
            .map(|i| {
                if !valid[i] {
                    return 0.0;
                }
                if extend_dr {
                    let ref_clipped = ref_clip_grown
                        .as_deref()
                        .map_or(ref_bin.clipped[i], |g| g[i]);
                    if ref_clipped {
                        if e < 0.98 {
                            return 1.0;
                        }
                        if alt_clipped[i] && e > 1.02 {
                            return 0.0;
                        }
                    } else if alt_clipped[i] && e > 1.02 {
                        return 0.0;
                    }
                }
                let r = (z2[i] / (3.0 * calib)).max(0.0).sqrt() * robustness_mult;
                let t = ((params.t_hi - r) * inv_span).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            })
            .collect();

        r_map = erode_3x3(&r_map, w, h);
        if params.blur_sigma > 0.0 {
            r_map = gaussian_blur(&r_map, w, h, params.blur_sigma);
        }
        let valid_f: Vec<f32> = valid.iter().map(|&v| if v { 1.0 } else { 0.0 }).collect();
        let valid_eroded = erode_3x3(&erode_3x3(&valid_f, w, h), w, h);
        for (r, &v) in r_map.iter_mut().zip(&valid_eroded) {
            *r *= v;
        }
        let mean_r = r_map.iter().sum::<f32>() / (w * h).max(1) as f32;
        (r_map, mean_r)
    }

    #[test]
    fn banded_estimate_kernels_full_matches_reference() {
        let gains = [1.85, 1.0, 1.55];
        let noise = NoiseModel {
            a: [2.5e-5, 1.8e-5, 3.0e-5],
            b: [5.0e-6, 3.5e-6, 6.0e-6],
        };
        let params = KernelParams::default();

        // Cross the 256-row band boundary (64x300) and also exercise a narrow
        // image smaller than `2 * r_mu` (7x5).
        for &(w, h, scale, n_frames) in &[
            (64usize, 300usize, 1.0f32, 6usize),
            (64, 300, 2.0, 6),
            (7, 5, 1.0, 3),
        ] {
            let mut rgb = Vec::with_capacity(w * h * 3);
            for y in 0..h {
                for x in 0..w {
                    let fx = x as f32;
                    let fy = y as f32;
                    // Combine smooth diagonal edges, Nyquist checkerboard
                    // across the y = 255..256 band seam, and flat areas.
                    let edge = if (fx * 0.7 + fy * 0.35) > 95.0 {
                        0.28
                    } else {
                        0.0
                    };
                    let nyq = if (240..272).contains(&y) && (16..48).contains(&x) {
                        if (x + y).is_multiple_of(2) {
                            0.14
                        } else {
                            -0.14
                        }
                    } else {
                        0.0
                    };
                    let wave = 0.08 * (fx * 0.27 - fy * 0.19).sin();
                    let r = (0.18 + 0.20 * (fx / w as f32) + edge + nyq + wave).clamp(0.01, 0.95);
                    let g =
                        (0.20 + 0.18 * (fy / h as f32) + edge + nyq - 0.5 * wave).clamp(0.01, 0.95);
                    let b =
                        (0.16 + 0.15 * ((fx + fy) / (w + h) as f32) + edge + nyq).clamp(0.01, 0.95);
                    rgb.extend_from_slice(&[r, g, b]);
                }
            }

            let banded = estimate_kernels_full(&rgb, w, h, &noise, gains, n_frames, scale, params);
            let reference =
                estimate_kernels_full_reference(&rgb, w, h, &noise, gains, n_frames, scale, params);
            assert_eq!((banded.width, banded.height, banded.bin), (w, h, 1));
            assert_eq!(banded.inv_cov.len(), reference.len());

            let mut worst_rel = 0.0f32;
            for (i, (&got, &want)) in banded.inv_cov.iter().zip(&reference).enumerate() {
                for c in 0..3 {
                    let diff = (got[c] - want[c]).abs();
                    let rel = diff / want[c].abs().max(1.0);
                    assert!(
                        rel < 1e-5,
                        "mismatch at ({}, {}) chan {c} ({w}x{h}, scale={scale}): got={}, want={}, \
                         diff={diff:.2e}, rel={rel:.2e}",
                        i % w,
                        i / w,
                        got[c],
                        want[c]
                    );
                    worst_rel = worst_rel.max(rel);
                }
            }
            assert!(worst_rel < 1e-5);
        }
    }

    #[test]
    fn compute_robustness_with_ref_matches_reference() {
        let (w, h) = (48usize, 36usize);
        let bin = 2usize;
        let n = w * h;
        let gains = [1.9f32, 1.0, 1.5];

        let eval_rgb = |x: f64, y: f64| -> [f32; 3] {
            let edge = if x * 0.6 + y * 0.4 > 24.0 { 0.25 } else { 0.0 };
            let r =
                (0.14 + 0.20 * (x / w as f64) + 0.08 * (x * 0.55 + y * 0.35).sin() + edge) as f32;
            let g =
                (0.16 + 0.18 * (y / h as f64) + 0.09 * (x * 0.45 - y * 0.50).cos() + edge) as f32;
            let b = (0.15 + 0.16 * (1.0 - x * y / (w * h) as f64) + edge) as f32;
            [r, g, b]
        };

        let mut ref_rgb = Vec::with_capacity(n * 3);
        let mut ref_luma = Vec::with_capacity(n);
        let mut ref_hf = Vec::with_capacity(n);
        let mut ref_clipped = vec![false; n];
        for y in 0..h {
            for x in 0..w {
                let mut px = eval_rgb(x as f64, y as f64);
                // Clipped highlight patch in top-right corner of reference.
                if (32..42).contains(&x) && (4..12).contains(&y) {
                    px = [1.0, 1.0, 1.0];
                    ref_clipped[y * w + x] = true;
                }
                ref_rgb.extend_from_slice(&px);
                ref_luma.push(
                    (0.25 * px[0] * gains[0] + 0.50 * px[1] * gains[1] + 0.25 * px[2] * gains[2])
                        .max(0.0),
                );
                ref_hf.push(0.002 + 0.004 * ((x as f32 * 0.8 + y as f32 * 0.6).sin().powi(2)));
            }
        }
        let ref_bin = BinnedPlane {
            width: w,
            height: h,
            bin,
            rgb: ref_rgb,
            luma: ref_luma,
            hf_var: ref_hf,
            clipped: ref_clipped,
        };

        let global = Transform::translation(4.6, -3.4);
        let flow = TileFlowField {
            flow: vec![[0.35, -0.25]; 6],
            confidence: vec![1.0; 6],
            gw: 3,
            gh: 2,
            origin_x: 16.0,
            origin_y: 16.0,
            step: 32.0,
        };
        let alignment = FrameAlignment {
            global,
            homography: None,
            tile_flow: Some(flow),
            corner_motion: 6.0,
            residual: 0.01,
            accepted: true,
        };
        let inv_global = global.inverse().expect("invertible translation");
        let ref_noise = NoiseModel {
            a: [2.5e-5, 1.8e-5, 3.0e-5],
            b: [5.0e-6, 4.0e-6, 6.0e-6],
        };
        let alt_noise = NoiseModel {
            a: [3.5e-5, 2.4e-5, 4.0e-5],
            b: [7.0e-6, 5.5e-6, 8.0e-6],
        };

        let cached = RobustnessRef::new(&ref_bin);

        for &(exposure, extend_dr, texture_tolerance) in &[
            (1.0f64, false, 0.25f32),
            (0.25, true, 0.25),
            (1.0, false, 0.0),
        ] {
            let mut alt_rgb = Vec::with_capacity(n * 3);
            let mut alt_luma = Vec::with_capacity(n);
            let mut alt_hf = Vec::with_capacity(n);
            let mut alt_clipped = vec![false; n];
            let e = exposure as f32;
            for y in 0..h {
                for x in 0..w {
                    // Map alt binned coords back into reference binned coords
                    // (accounting for the constant translation + flow shift).
                    let (rx_raw, ry_raw) =
                        inv_global.apply((x * bin) as f64 + 0.5, (y * bin) as f64 + 0.5);
                    let rx = (rx_raw - 0.35 - 0.5) / bin as f64;
                    let ry = (ry_raw + 0.25 - 0.5) / bin as f64;
                    let mut px = eval_rgb(rx, ry).map(|v| v * e);
                    // Inject a strong moving object in the lower-left quadrant.
                    if (10.0..20.0).contains(&rx) && (18.0..28.0).contains(&ry) {
                        px = [0.75 * e, 0.12 * e, 0.10 * e];
                    }
                    if px[0] >= CLIP || px[1] >= CLIP || px[2] >= CLIP {
                        alt_clipped[y * w + x] = true;
                    }
                    alt_rgb.extend_from_slice(&px);
                    alt_luma.push(
                        (0.25 * px[0] * gains[0]
                            + 0.50 * px[1] * gains[1]
                            + 0.25 * px[2] * gains[2])
                            .max(0.0),
                    );
                    alt_hf.push(
                        (0.002 + 0.004 * ((rx as f32 * 0.8 + ry as f32 * 0.6).sin().powi(2)))
                            * e
                            * e,
                    );
                }
            }
            let alt_bin = BinnedPlane {
                width: w,
                height: h,
                bin,
                rgb: alt_rgb,
                luma: alt_luma,
                hf_var: alt_hf,
                clipped: alt_clipped,
            };

            let params = RobustnessParams {
                texture_tolerance,
                ..RobustnessParams::default()
            };

            let (got_map, got_mean) = compute_robustness_with_ref(
                &cached, &ref_bin, &alt_bin, &alignment, exposure, &ref_noise, &alt_noise, 1.0,
                extend_dr, params,
            );
            let (want_map, want_mean) = compute_robustness_reference(
                &ref_bin, &alt_bin, &alignment, exposure, &ref_noise, &alt_noise, 1.0, extend_dr,
                params,
            );

            assert_eq!(got_map.len(), want_map.len());
            for (i, (&g, &wt)) in got_map.iter().zip(&want_map).enumerate() {
                let diff = (g - wt).abs();
                assert!(
                    diff < 1e-6,
                    "robustness mismatch at ({}, {}) (e={exposure}, extend_dr={extend_dr}, \
                     tex={texture_tolerance}): got={g}, want={wt}, diff={diff:.2e}",
                    i % w,
                    i / w
                );
            }
            assert!((got_mean - want_mean).abs() < 1e-6);

            // Verify behavioral invariants: eroded border is 0, mover center is
            // strongly suppressed, and clipped reference highlight recovers on
            // darker `extend_dr = true` frames.
            assert_eq!(got_map[0], 0.0, "out-of-bounds top-left corner must be 0");
            assert!(
                got_map[23 * w + 15] < 0.05,
                "mover center must be suppressed: got {}",
                got_map[23 * w + 15]
            );
            if extend_dr {
                assert!(
                    got_map[8 * w + 37] > 0.9,
                    "clipped ref highlight should recover under extend_dr: got {}",
                    got_map[8 * w + 37]
                );
            }
        }
    }

    /// Unoptimized pure-`f64` reference for [`SplatAccumulator::add_frame`].
    #[allow(clippy::too_many_arguments)]
    fn splat_add_frame_reference(
        num: &mut [f64],
        den: &mut [f64],
        eff: &mut [f64],
        ow: usize,
        oh: usize,
        scale: f32,
        kernels: &KernelField,
        ref_mid_var: f32,
        prepared: &SignedPrepared,
        alignment: &FrameAlignment,
        robustness: Option<(&[f32], usize, usize, usize)>,
        exposure: f64,
        frame_weight: f32,
        frame_noise: &NoiseModel,
        extend_dr: bool,
        is_darkest: bool,
    ) {
        let inv_s = 1.0 / f64::from(scale);
        let (sw, sh) = (prepared.width, prepared.height);
        let (kw, kh, k_bin) = (kernels.width, kernels.height, kernels.bin);
        let k_half = (k_bin - 1) as f64 * 0.5;
        let e = exposure.max(1e-6);
        let inv_e = 1.0 / e;
        let e2_ref_var = e * e * f64::from(ref_mid_var);
        let hdr_clip_w = if is_darkest { 1e-3f64 } else { 0.0f64 };

        for oy in 0..oh {
            let py = (oy as f64 + 0.5) * inv_s - 0.5;
            for ox in 0..ow {
                let px = (ox as f64 + 0.5) * inv_s - 0.5;

                let r = if let Some((rob, rw, rh, r_bin)) = robustness
                    && rw > 0
                    && rh > 0
                {
                    let r_half = (r_bin - 1) as f64 * 0.5;
                    let hx = (px - r_half) / r_bin as f64;
                    let hy = (py - r_half) / r_bin as f64;
                    let rx_f = hx.clamp(0.0, (rw.saturating_sub(1) as f64 - 1e-4).max(0.0));
                    let ry_f = hy.clamp(0.0, (rh.saturating_sub(1) as f64 - 1e-4).max(0.0));
                    let x0 = rx_f.floor() as usize;
                    let y0 = ry_f.floor() as usize;
                    let x1 = (x0 + 1).min(rw - 1);
                    let y1 = (y0 + 1).min(rh - 1);
                    let ax = rx_f - x0 as f64;
                    let ay = ry_f - y0 as f64;
                    let v0 = f64::from(rob[y0 * rw + x0]) * (1.0 - ax)
                        + f64::from(rob[y0 * rw + x1]) * ax;
                    let v1 = f64::from(rob[y1 * rw + x0]) * (1.0 - ax)
                        + f64::from(rob[y1 * rw + x1]) * ax;
                    let rv = v0 * (1.0 - ay) + v1 * ay;
                    if rv < 1e-3 {
                        continue;
                    }
                    rv
                } else {
                    1.0
                };

                let base_w = r * f64::from(frame_weight);
                eff[oy * ow + ox] += base_w;

                let ki = (((py - k_half) / k_bin as f64).round() as isize).clamp(0, kh as isize - 1)
                    as usize;
                let kj = (((px - k_half) / k_bin as f64).round() as isize).clamp(0, kw as isize - 1)
                    as usize;
                let ic = kernels.inv_cov[ki * kw + kj];
                let packed_r = ellipse_radii_packed(ic);
                let rx = (packed_r >> 4) as isize;
                let ry = (packed_r & 0xF) as isize;

                let (qx, qy) = alignment.map_raw(px, py);
                let cx = (qx + 0.5).floor() as isize;
                let cy = (qy + 0.5).floor() as isize;
                let sy0 = (cy - ry).max(0);
                let sy1 = (cy + ry).min(sh as isize - 1);
                let sx0 = (cx - rx).max(0);
                let sx1 = (cx + rx).min(sw as isize - 1);
                if sy0 > sy1 || sx0 > sx1 {
                    continue;
                }

                let [ka, kb, kc] = ic.map(f64::from);
                let mut n_acc = [0.0f64; 3];
                let mut d_acc = [0.0f64; 3];
                let mut n_clip = [0.0f64; 3];
                let mut d_clip = [0.0f64; 3];
                for syu in sy0 as usize..=sy1 as usize {
                    let ddy = syu as f64 - qy;
                    for sxu in sx0 as usize..=sx1 as usize {
                        let ddx = sxu as f64 - qx;
                        let quad = ka * ddx * ddx + 2.0 * kb * ddx * ddy + kc * ddy * ddy;
                        if quad > 16.0 {
                            continue;
                        }
                        let gw = (-0.5 * quad).exp();
                        if let Some(pattern) = prepared.pattern.as_ref() {
                            let v_raw = prepared.samples[syu * sw + sxu];
                            if !v_raw.is_finite() {
                                continue;
                            }
                            let c = pattern.color_at(syu, sxu).rgb_index().unwrap_or(1);
                            let v = f64::from(v_raw);
                            if extend_dr && v_raw >= CLIP {
                                if hdr_clip_w > 0.0 {
                                    let w = gw * hdr_clip_w;
                                    n_clip[c] += w * v;
                                    d_clip[c] += w;
                                }
                            } else {
                                n_acc[c] += gw * v;
                                d_acc[c] += gw;
                            }
                        } else if prepared.monochrome {
                            let v_raw = prepared.samples[syu * sw + sxu];
                            if !v_raw.is_finite() {
                                continue;
                            }
                            let v = f64::from(v_raw);
                            if extend_dr && v_raw >= CLIP {
                                if hdr_clip_w > 0.0 {
                                    let w = gw * hdr_clip_w;
                                    for (nc, dc) in n_clip.iter_mut().zip(&mut d_clip) {
                                        *nc += w * v;
                                        *dc += w;
                                    }
                                }
                            } else {
                                for (n, d) in n_acc.iter_mut().zip(&mut d_acc) {
                                    *n += gw * v;
                                    *d += gw;
                                }
                            }
                        } else if prepared.channels == 3 {
                            let idx3 = (syu * sw + sxu) * 3;
                            let px_s = &prepared.samples[idx3..idx3 + 3];
                            if !px_s.iter().all(|v| v.is_finite()) {
                                continue;
                            }
                            let clipped = extend_dr
                                && (px_s[0] >= CLIP || px_s[1] >= CLIP || px_s[2] >= CLIP);
                            if clipped {
                                if hdr_clip_w > 0.0 {
                                    let w = gw * hdr_clip_w;
                                    for ((nc, dc), &v) in
                                        n_clip.iter_mut().zip(&mut d_clip).zip(px_s)
                                    {
                                        *nc += w * f64::from(v);
                                        *dc += w;
                                    }
                                }
                            } else {
                                for ((n, d), &v) in n_acc.iter_mut().zip(&mut d_acc).zip(px_s) {
                                    *n += gw * f64::from(v);
                                    *d += gw;
                                }
                            }
                        }
                    }
                }
                if extend_dr {
                    let mut lum_sum = 0.0f64;
                    let mut lum_cnt = 0.0f64;
                    if d_acc[0] > 1e-6 {
                        lum_sum += 0.25 * (n_acc[0] / d_acc[0]);
                        lum_cnt += 0.25;
                    }
                    if d_acc[1] > 1e-6 {
                        lum_sum += 0.50 * (n_acc[1] / d_acc[1]);
                        lum_cnt += 0.50;
                    }
                    if d_acc[2] > 1e-6 {
                        lum_sum += 0.25 * (n_acc[2] / d_acc[2]);
                        lum_cnt += 0.25;
                    }
                    let mu_local = if lum_cnt > 0.0 {
                        (lum_sum / lum_cnt).max(0.0)
                    } else {
                        0.0
                    };
                    let na_y = f64::from(frame_noise.a[1]);
                    let b_floor = f64::from(frame_noise.b[1])
                        .max(na_y * 0.002)
                        .max(f64::from(Noise::READ_FLOOR));
                    let thr_y = 4.0 * b_floor.sqrt();
                    let level = if mu_local < thr_y { 0.0 } else { mu_local };
                    let var_s = (na_y * level + b_floor).max(f64::from(Noise::READ_FLOOR));
                    let hdr_w = (e2_ref_var / var_s).clamp(1e-3, 1e3);
                    for c in 0..3 {
                        n_acc[c] = n_acc[c] * hdr_w + n_clip[c];
                        d_acc[c] = d_acc[c] * hdr_w + d_clip[c];
                    }
                }

                let num_scale = base_w * inv_e;
                let o3 = (oy * ow + ox) * 3;
                for ((n, d), (&na, &da)) in num[o3..o3 + 3]
                    .iter_mut()
                    .zip(&mut den[o3..o3 + 3])
                    .zip(n_acc.iter().zip(&d_acc))
                {
                    *n += na * num_scale;
                    *d += da * base_w;
                }
            }
        }
    }

    #[test]
    fn cpu_splat_fast_paths_match_reference() {
        // Explicitly verify the `k_bin == 1` kernel-index identities at 1x and 2x.
        for &kw in &[1usize, 2, 15, 16, 64, 513] {
            for ox in 0..kw + 4 {
                let px = (ox as f64 + 0.5) * 1.0 - 0.5;
                let ref_kj = (px.round() as isize).clamp(0, kw as isize - 1) as usize;
                assert_eq!(ox.min(kw - 1), ref_kj, "1x kernel index mismatch");
            }
            for ox in 0..kw * 2 + 4 {
                let px = (ox as f64 + 0.5) * 0.5 - 0.5;
                let ref_kj = (px.round() as isize).clamp(0, kw as isize - 1) as usize;
                assert_eq!(
                    (ox >> 1).min(kw - 1),
                    ref_kj,
                    "2x kernel index mismatch at kw={kw}, ox={ox}, px={px}"
                );
            }
        }

        let (sw, sh) = (24usize, 20usize);
        let gains = [1.85f32, 1.0, 1.55];
        let wb = monochrome_white_balance().expect("white balance");
        let ref_noise = NoiseModel {
            a: [2.5e-5, 1.8e-5, 3.0e-5],
            b: [5.0e-6, 4.0e-6, 6.0e-6],
        };
        let alt_noise = NoiseModel {
            a: [3.5e-5, 2.4e-5, 4.0e-5],
            b: [7.0e-6, 5.5e-6, 8.0e-6],
        };

        let make_kernels = |k_bin: usize| -> KernelField {
            let (kw, kh) = (sw / k_bin, sh / k_bin);
            let mut inv_cov = Vec::with_capacity(kw * kh);
            for ky in 0..kh {
                for kx in 0..kw {
                    let fx = kx as f32;
                    let fy = ky as f32;
                    let s1 = 0.22 + 0.56 * (0.5 + 0.5 * (fx * 0.53 + fy * 0.31 + 0.2).sin());
                    let s2 = s1 * (1.0 + 0.75 * (0.5 + 0.5 * (fx * 0.43 - fy * 0.61 + 0.1).cos()));
                    let theta = 0.7 * (fx * 0.37 - fy * 0.51 + 0.3).sin();
                    let (sin_t, cos_t) = theta.sin_cos();
                    let i1 = 1.0 / (s1 * s1);
                    let i2 = 1.0 / (s2 * s2);
                    inv_cov.push([
                        cos_t * cos_t * i1 + sin_t * sin_t * i2,
                        cos_t * sin_t * (i1 - i2),
                        sin_t * sin_t * i1 + cos_t * cos_t * i2,
                    ]);
                }
            }
            KernelField {
                inv_cov,
                width: kw,
                height: kh,
                bin: k_bin,
            }
        };

        let mut cfa_samples = Vec::with_capacity(sw * sh);
        for y in 0..sh {
            for x in 0..sw {
                let v = if x == 5 && y == 4 {
                    f32::NAN
                } else if x == 18 && y == 14 {
                    0.99
                } else if x == 3 && y == 3 {
                    -0.004
                } else {
                    0.08 + 0.35 * (0.5 + 0.5 * (x as f32 * 0.41 + y as f32 * 0.29).sin())
                        + 0.25 * (x as f32 / sw as f32)
                };
                cfa_samples.push(v);
            }
        }

        let (rw, rh, r_bin) = (sw / 2, sh / 2, 2usize);
        let mut rob_map = Vec::with_capacity(rw * rh);
        for y in 0..rh {
            for x in 0..rw {
                if (4..7).contains(&x) && (3..6).contains(&y) {
                    rob_map.push(0.0);
                } else {
                    rob_map
                        .push(0.35 + 0.65 * (0.5 + 0.5 * (x as f32 * 0.6 + y as f32 * 0.5).sin()));
                }
            }
        }

        let (tf_gw, tf_gh) = (4usize, 3usize);
        let mut flow = Vec::with_capacity(tf_gw * tf_gh);
        for gy in 0..tf_gh {
            for gx in 0..tf_gw {
                flow.push([
                    0.45 * (gx as f32 * 0.9 + gy as f32 * 0.7).sin(),
                    -0.35 * (gx as f32 * 0.6 - gy as f32 * 1.1).cos(),
                ]);
            }
        }
        let alt_alignment = FrameAlignment {
            global: Transform::similarity(1.003, 0.017, [12.0, 10.0], [1.35, -0.85]),
            homography: None,
            tile_flow: Some(TileFlowField {
                flow,
                confidence: vec![1.0; tf_gw * tf_gh],
                gw: tf_gw,
                gh: tf_gh,
                origin_x: 3.5,
                origin_y: 2.5,
                step: 7.0,
            }),
            corner_motion: 2.0,
            residual: 0.01,
            accepted: true,
        };
        let ref_alignment = FrameAlignment::identity();

        let verify_acc = |acc: &SplatAccumulator,
                          ref_num: &[f64],
                          ref_den: &[f64],
                          ref_eff: &[f64],
                          label: &str| {
            for (i, (&ge, &re)) in acc.eff_count.iter().zip(ref_eff).enumerate() {
                let diff = (f64::from(ge) - re).abs();
                assert!(
                    diff < 1e-5,
                    "{label}: eff_count mismatch at {i}: got={ge}, want={re}, diff={diff:.2e}"
                );
            }
            for (i, ((&gn, &gd), (&rn, &rd))) in acc
                .num
                .iter()
                .zip(&acc.den)
                .zip(ref_num.iter().zip(ref_den))
                .enumerate()
            {
                let den_err = (f64::from(gd) - rd).abs() / rd.max(1.0);
                let num_err = (f64::from(gn) - rn).abs() / rn.abs().max(1.0);
                assert!(
                    den_err < 1e-5 && num_err < 1e-5,
                    "{label}: raw num/den mismatch at {i}: got=({gn}, {gd}), want=({rn}, {rd}), \
                     rel_err=({num_err:.2e}, {den_err:.2e})"
                );
                if rd > 1e-6 {
                    let val_err = (f64::from(gn) / f64::from(gd) - rn / rd).abs();
                    assert!(
                        val_err < 1e-5,
                        "{label}: normalized value mismatch at {i}: diff={val_err:.2e}"
                    );
                }
            }
        };

        let bayer_prep = SignedPrepared {
            samples: cfa_samples.clone(),
            width: sw,
            height: sh,
            channels: 1,
            pattern: Some(CfaPattern::rggb()),
            gains,
            white_balance: wb,
            noise: alt_noise,
            monochrome: false,
            ca_stats: None,
        };

        for &scale in &[1.0f32, 1.5, 2.0] {
            for &k_bin in &[1usize, 2] {
                let kernels = make_kernels(k_bin);
                for &extend_dr in &[false, true] {
                    let exposure = if extend_dr { 0.5 } else { 1.0 };
                    let mut acc =
                        SplatAccumulator::new(sw, sh, scale, kernels.clone(), &ref_noise, gains);
                    let mut ref_num = vec![0.0f64; acc.num.len()];
                    let mut ref_den = vec![0.0f64; acc.den.len()];
                    let mut ref_eff = vec![0.0f64; acc.eff_count.len()];

                    // Frame 0: identity global transform, no TileFlow, no robustness.
                    acc.add_frame(
                        &bayer_prep,
                        &ref_alignment,
                        None,
                        1.0,
                        1.0,
                        &ref_noise,
                        extend_dr,
                        false,
                    );
                    splat_add_frame_reference(
                        &mut ref_num,
                        &mut ref_den,
                        &mut ref_eff,
                        acc.out_width,
                        acc.out_height,
                        scale,
                        &kernels,
                        acc.ref_mid_var,
                        &bayer_prep,
                        &ref_alignment,
                        None,
                        1.0,
                        1.0,
                        &ref_noise,
                        extend_dr,
                        false,
                    );

                    // Frame 1: global similarity + TileFlow + robustness.
                    let rob = Some((rob_map.as_slice(), rw, rh, r_bin));
                    acc.add_frame(
                        &bayer_prep,
                        &alt_alignment,
                        rob,
                        exposure,
                        0.85,
                        &alt_noise,
                        extend_dr,
                        extend_dr,
                    );
                    splat_add_frame_reference(
                        &mut ref_num,
                        &mut ref_den,
                        &mut ref_eff,
                        acc.out_width,
                        acc.out_height,
                        scale,
                        &kernels,
                        acc.ref_mid_var,
                        &bayer_prep,
                        &alt_alignment,
                        rob,
                        exposure,
                        0.85,
                        &alt_noise,
                        extend_dr,
                        extend_dr,
                    );

                    let label = format!("bayer scale={scale} k_bin={k_bin} extend_dr={extend_dr}");
                    verify_acc(&acc, &ref_num, &ref_den, &ref_eff, &label);
                }
            }
        }

        // Also cover shifted Bayer, 6x6 X-Trans, monochrome, and 3-channel linear paths.
        let linear_samples: Vec<f32> = cfa_samples
            .iter()
            .enumerate()
            .flat_map(|(i, &v)| {
                let s = (i % 7) as f32 * 0.015;
                [v, v + s, v + 2.0 * s]
            })
            .collect();
        let extra_cases: [(&str, SignedPrepared, bool); 4] = [
            (
                "bayer_shifted",
                SignedPrepared {
                    pattern: Some(CfaPattern::rggb().shifted(1, 0)),
                    ..bayer_prep.clone()
                },
                false,
            ),
            (
                "xtrans",
                SignedPrepared {
                    pattern: Some(CfaPattern::xtrans()),
                    ..bayer_prep.clone()
                },
                true,
            ),
            (
                "monochrome",
                SignedPrepared {
                    pattern: None,
                    monochrome: true,
                    ..bayer_prep.clone()
                },
                false,
            ),
            (
                "linear_rgb",
                SignedPrepared {
                    samples: linear_samples,
                    channels: 3,
                    pattern: None,
                    monochrome: false,
                    ..bayer_prep
                },
                false,
            ),
        ];

        let kernels_2x = make_kernels(1);
        for (name, prep, extend_dr) in &extra_cases {
            let mut acc = SplatAccumulator::new(sw, sh, 2.0, kernels_2x.clone(), &ref_noise, gains);
            let mut ref_num = vec![0.0f64; acc.num.len()];
            let mut ref_den = vec![0.0f64; acc.den.len()];
            let mut ref_eff = vec![0.0f64; acc.eff_count.len()];
            let rob = Some((rob_map.as_slice(), rw, rh, r_bin));
            let exposure = if *extend_dr { 0.5 } else { 1.0 };

            acc.add_frame(
                prep,
                &alt_alignment,
                rob,
                exposure,
                0.85,
                &alt_noise,
                *extend_dr,
                *extend_dr,
            );
            splat_add_frame_reference(
                &mut ref_num,
                &mut ref_den,
                &mut ref_eff,
                acc.out_width,
                acc.out_height,
                2.0,
                &kernels_2x,
                acc.ref_mid_var,
                prep,
                &alt_alignment,
                rob,
                exposure,
                0.85,
                &alt_noise,
                *extend_dr,
                *extend_dr,
            );
            verify_acc(&acc, &ref_num, &ref_den, &ref_eff, name);
        }
    }

    #[test]
    fn sharp_motion_guard_rejects_swaying_foliage_while_keeping_flat_sky_untouched() {
        let (w, h) = (32usize, 32usize);
        let noise = NoiseModel {
            a: [1e-5; 3],
            b: [1e-6; 3],
        };
        let make_bin = |phase: f32| {
            let mut luma = vec![0.0f32; w * h];
            let mut rgb = vec![0.0f32; w * h * 3];
            let hf_var = vec![1e-5f32; w * h];
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    // Top half: flat sky (0.30). Bottom half: high-contrast
                    // fine leaves/branches that sway by ~1.5 binned px.
                    let v = if y < h / 2 {
                        0.30
                    } else {
                        let s = (((x as f32 + phase) * 1.4).sin() * ((y as f32) * 1.1).cos())
                            * 0.14
                            + 0.25;
                        s.clamp(0.05, 0.6)
                    };
                    luma[i] = v;
                    rgb[i * 3] = v;
                    rgb[i * 3 + 1] = v;
                    rgb[i * 3 + 2] = v;
                }
            }
            BinnedPlane {
                luma,
                rgb,
                hf_var,
                clipped: vec![false; w * h],
                width: w,
                height: h,
                bin: 2,
            }
        };

        let ref_bin = make_bin(0.0);
        let alt_bin = make_bin(1.8);
        let align = FrameAlignment::identity();

        let p_off = RobustnessParams {
            sharp_motion_guard: false,
            ..RobustnessParams::default()
        };
        let p_on = RobustnessParams {
            sharp_motion_guard: true,
            ..RobustnessParams::default()
        };

        let cached = RobustnessRef::new(&ref_bin);
        let (r_off, _) = compute_robustness_with_ref(
            &cached, &ref_bin, &alt_bin, &align, 1.0, &noise, &noise, 1.0, false, p_off,
        );
        let (r_on, _) = compute_robustness_with_ref(
            &cached, &ref_bin, &alt_bin, &align, 1.0, &noise, &noise, 1.0, false, p_on,
        );

        // Flat sky must remain untouched (R ~ 1.0) in both modes.
        let sky_off: f32 = r_off[4 * w..12 * w].iter().sum::<f32>() / (8 * w) as f32;
        let sky_on: f32 = r_on[4 * w..12 * w].iter().sum::<f32>() / (8 * w) as f32;
        assert!(
            sky_off > 0.95 && sky_on > 0.95,
            "flat sky should keep full weight: off={sky_off}, on={sky_on}"
        );

        // Swaying foliage must be strongly rejected with sharp_motion_guard ON.
        let leaf_off: f32 = r_off[20 * w..28 * w].iter().sum::<f32>() / (8 * w) as f32;
        let leaf_on: f32 = r_on[20 * w..28 * w].iter().sum::<f32>() / (8 * w) as f32;
        assert!(
            leaf_on < leaf_off * 0.6 && leaf_on < 0.35,
            "sharp_motion_guard should strongly suppress swaying foliage: off={leaf_off}, on={leaf_on}"
        );
    }

    #[test]
    fn dark_anchor_hdr_deghosts_moving_highlight_on_second_dark_frame() {
        let (w, h) = (24usize, 24usize);
        let noise = NoiseModel {
            a: [1e-5; 3],
            b: [1e-6; 3],
        };
        // Reference frame is clipped in the bright center patch (`clipped=true`).
        let mut ref_luma = vec![0.20f32; w * h];
        let mut ref_clipped = vec![false; w * h];
        let mut dark_anchor = vec![0.20f32; w * h];
        let mut alt_luma = vec![0.20f32; w * h];
        for y in 6..18 {
            for x in 6..18 {
                let i = y * w + x;
                ref_luma[i] = 1.0;
                ref_clipped[i] = true;
                // Dark anchor sees true bright cloud (2.0 in ref units -> 0.5 at 0.25x exposure).
                dark_anchor[i] = 0.50;
                // Second dark frame has a moving dark bird crossing x in 10..15 (0.4 in ref units).
                alt_luma[i] = if (10..15).contains(&x) && (10..15).contains(&y) {
                    0.10 // 0.4 in ref units at exposure 0.25
                } else {
                    0.50 // 2.0 in ref units at exposure 0.25
                };
            }
        }
        let make_plane = |luma: Vec<f32>, clipped: Vec<bool>| {
            let rgb: Vec<f32> = luma.iter().flat_map(|&v| [v, v, v]).collect();
            BinnedPlane {
                luma,
                rgb,
                hf_var: vec![0.0; w * h],
                clipped,
                width: w,
                height: h,
                bin: 2,
            }
        };
        let ref_bin = make_plane(ref_luma, ref_clipped);
        let dark_bin = make_plane(dark_anchor, vec![false; w * h]);
        let alt_bin = make_plane(alt_luma, vec![false; w * h]);
        let params = RobustnessParams::default();
        let cached = RobustnessRef::new(&ref_bin);
        let dark_align = FrameAlignment::identity();
        let (r, _) = compute_robustness_with_ref_and_dark_anchor(
            &cached,
            &ref_bin,
            &alt_bin,
            &FrameAlignment::identity(),
            0.25,
            &noise,
            &noise,
            1.0,
            true,
            params,
            Some((&dark_bin, &dark_align, 0.25, &noise)),
        );
        // Static bright highlight matches dark_anchor -> keeps high weight.
        let static_r = r[7 * w + 7];
        // Moving bird inside clipped highlight disagrees with dark_anchor -> rejected!
        let mover_r = r[12 * w + 12];
        assert!(
            static_r > 0.85,
            "static HDR highlight should stay high: {static_r}"
        );
        assert!(
            mover_r < 0.15,
            "moving object in clipped HDR highlight should be rejected via dark_anchor: {mover_r}"
        );
    }

    #[test]
    fn sharp_motion_guard_keeps_static_half_pixel_shifted_edge_for_mfsr() {
        let (w, h) = (32usize, 32usize);
        let noise = NoiseModel {
            a: [1e-5; 3],
            b: [1e-6; 3],
        };
        // Realistic band-limited optical high-contrast static step edge shifted
        // by exactly 0.5 binned px (1.0 raw Bayer px — the ideal 2x MFSR shift).
        let make_edge = |shift: f32| {
            let mut luma = vec![0.0f32; w * h];
            for y in 0..h {
                for x in 0..w {
                    let t = (((x as f32 + shift) - 16.0) / 1.2).tanh();
                    luma[y * w + x] = 0.25 + 0.15 * t;
                }
            }
            let rgb: Vec<f32> = luma.iter().flat_map(|&v| [v, v, v]).collect();
            BinnedPlane {
                luma,
                rgb,
                hf_var: vec![1e-5; w * h],
                clipped: vec![false; w * h],
                width: w,
                height: h,
                bin: 2,
            }
        };
        let ref_bin = make_edge(0.0);
        // Frame 1 shifted by +1.0 raw px (+0.5 binned px) in image coordinates.
        let alt_bin = make_edge(-0.5);
        let align = FrameAlignment {
            global: crate::register::Transform::translation(1.0, 0.0),
            homography: None,
            tile_flow: None,
            corner_motion: 1.0,
            residual: 0.0,
            accepted: true,
        };
        let p_off = RobustnessParams {
            sharp_motion_guard: false,
            ..RobustnessParams::default()
        };
        let p_on = RobustnessParams {
            sharp_motion_guard: true,
            ..RobustnessParams::default()
        };
        let cached = RobustnessRef::new(&ref_bin);
        let (r_off, _) = compute_robustness_with_ref(
            &cached, &ref_bin, &alt_bin, &align, 1.0, &noise, &noise, 1.0, false, p_off,
        );
        let (r_on, _) = compute_robustness_with_ref(
            &cached, &ref_bin, &alt_bin, &align, 1.0, &noise, &noise, 1.0, false, p_on,
        );
        let edge_r_off: f32 = (6..26).map(|y| r_off[y * w + 16]).sum::<f32>() / 20.0;
        let edge_r_on: f32 = (6..26).map(|y| r_on[y * w + 16]).sum::<f32>() / 20.0;
        assert!(
            edge_r_on > 0.85 && edge_r_on >= edge_r_off * 0.95,
            "static 0.5-binned-px shifted edge must keep high MFSR weight with sharp_motion_guard: off={edge_r_off}, on={edge_r_on}"
        );
    }

    /// Regression test (6F2A3485 dark-shadow polka dots): when a sensor's
    /// estimated read-noise intercept is `0.0` (`READ_FLOOR = 1e-8`) and one
    /// dark Bayer photosite fluctuates down to `0.0`, `extend_dr` must NOT
    /// amplify that low sample by 100-1000x (inverse-observed-variance bias).
    #[test]
    fn extend_dr_zero_read_noise_has_no_dark_shadow_polka_dot_bias() {
        let (sw, sh) = (16usize, 16usize);
        let gains = [1.0f32; 3];
        let wb = monochrome_white_balance().expect("white balance");
        let zero_b_noise = NoiseModel {
            a: [2.67e-6; 3],
            b: [0.0; 3],
        };
        let mut samples = vec![0.008f32; sw * sh];
        // One isolated Red photosite dips to 0.0 (random downward dark-noise
        // excursion or cold pixel) inside a uniform 0.008 shadow patch.
        samples[8 * sw + 8] = 0.0;

        let prep = SignedPrepared {
            samples,
            width: sw,
            height: sh,
            channels: 1,
            pattern: Some(CfaPattern::rggb()),
            monochrome: false,
            white_balance: wb,
            gains,
            noise: zero_b_noise,
            ca_stats: None,
        };
        let kernels = KernelField {
            inv_cov: vec![[1.0 / (0.8 * 0.8), 0.0, 1.0 / (0.8 * 0.8)]; sw * sh],
            width: sw,
            height: sh,
            bin: 1,
        };
        let mut acc = SplatAccumulator::new(sw, sh, 1.0, kernels, &zero_b_noise, gains);
        acc.add_frame(
            &prep,
            &FrameAlignment::identity(),
            None,
            1.0,
            1.0,
            &zero_b_noise,
            true,
            false,
        );
        // Check a neighboring pixel (9, 8) whose Red kernel sees BOTH the zero
        // photosite at (8, 8) and the normal 0.008 Red photosite at (10, 8):
        // under unbiased local-mean HDR weighting they receive equal weight,
        // so R stays ~0.004 (never crushed down to ~0.0001 by 1000x weight!).
        let o3 = (8 * sw + 9) * 3;
        let r_val = acc.num[o3] / acc.den[o3].max(1e-12);
        assert!(
            r_val > 0.0035,
            "single zero photosite must not receive 1000x dark-noise bias weight: r_val={r_val}"
        );
    }

    #[test]
    fn kernel_params_for_burst_widens_sparse_hdr_bracket_but_not_uniform() {
        let uniform_exp = [1.0; 6];
        let uniform_wt = [1.0f32; 6];
        let (p_uni, n_uni) = kernel_params_for_burst(&uniform_exp, &uniform_wt, true, 2.0);
        assert_eq!(n_uni, 6);
        assert_eq!(p_uni.k_detail, KernelParams::default().k_detail);

        let bracket_exp = [0.25, 0.5, 1.0, 2.0, 4.0];
        let bracket_wt = [1.0f32; 5];
        let (p_hdr, n_hdr) = kernel_params_for_burst(&bracket_exp, &bracket_wt, true, 2.0);
        assert_eq!(n_hdr, 1);
        assert!(
            p_hdr.k_detail >= 0.60,
            "sparse 5-frame HDR bracket at 2x must widen k_detail to prevent Bayer holes, got {}",
            p_hdr.k_detail
        );
    }

    #[test]
    fn q25_self_calibration_resists_half_frame_motion_inflation() {
        let (w, h) = (64usize, 48usize);
        let noise = NoiseModel {
            a: [4e-5; 3],
            b: [2e-5; 3],
        };
        let mut ref_luma = vec![0.18f32; w * h];
        let mut ref_rgb = vec![0.18f32; w * h * 3];
        let mut alt_luma = vec![0.18f32; w * h];
        let mut alt_rgb = vec![0.18f32; w * h * 3];
        let hf_var = vec![1e-6f32; w * h];

        // Deterministic static noise on left half + strong moving curtain on
        // right 52% of the frame (which would inflate 50th-percentile calib to
        // 2.0, while Q25 stays anchored to the static half).
        let mut rng = 0x1234_5678_9ABC_DEF0u64;
        let mut next_norm = || -> f32 {
            let mut s = 0.0f32;
            for _ in 0..6 {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                s += (rng >> 40) as f32 * (1.0 / (1u32 << 24) as f32) - 0.5;
            }
            s * 2.0f32.sqrt()
        };
        let sd_r = (noise.variance(0, 0.18)).sqrt();
        let sd_g = (noise.variance(1, 0.18) * 0.5).sqrt();
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let nr0 = next_norm() * sd_r;
                let ng0 = next_norm() * sd_g;
                let nb0 = next_norm() * sd_r;
                ref_rgb[i * 3] = 0.18 + nr0;
                ref_rgb[i * 3 + 1] = 0.18 + ng0;
                ref_rgb[i * 3 + 2] = 0.18 + nb0;
                ref_luma[i] = 0.18 + ng0;

                let mut ar = 0.18 + next_norm() * sd_r;
                let mut ag = 0.18 + next_norm() * sd_g;
                let mut ab = 0.18 + next_norm() * sd_r;
                if x >= 30 {
                    // Large moving curtain covering >50% of the frame.
                    ar += 0.14;
                    ag -= 0.08;
                    ab += 0.10;
                } else if (10..18).contains(&x) && (12..36).contains(&y) {
                    // Subtle moving bar (~4.0 sigma in 3x3 mean) that Q25 must
                    // strongly reject without being loosened by the right half.
                    ar += 0.014;
                    ag += 0.011;
                    ab -= 0.012;
                }
                alt_rgb[i * 3] = ar;
                alt_rgb[i * 3 + 1] = ag;
                alt_rgb[i * 3 + 2] = ab;
                alt_luma[i] = ag;
            }
        }

        let ref_bin = BinnedPlane {
            width: w,
            height: h,
            bin: 2,
            rgb: ref_rgb,
            luma: ref_luma,
            hf_var: hf_var.clone(),
            clipped: vec![false; w * h],
        };
        let alt_bin = BinnedPlane {
            width: w,
            height: h,
            bin: 2,
            rgb: alt_rgb,
            luma: alt_luma,
            hf_var,
            clipped: vec![false; w * h],
        };
        let cached = RobustnessRef::new(&ref_bin);
        let (r_map, _) = compute_robustness_with_ref(
            &cached,
            &ref_bin,
            &alt_bin,
            &FrameAlignment::identity(),
            1.0,
            &noise,
            &noise,
            1.0,
            false,
            RobustnessParams::default(),
        );
        let r_slice = r_map.as_slice();
        let bar_r: f32 = (16..32)
            .flat_map(|y| (12..16).map(move |x| r_slice[y * w + x]))
            .sum::<f32>()
            / (16 * 4) as f32;
        let static_r: f32 = (8..40)
            .flat_map(|y| (20..26).map(move |x| r_slice[y * w + x]))
            .sum::<f32>()
            / (32 * 6) as f32;
        assert!(
            static_r > 0.90,
            "static background must keep high weight under Q25 calib: {static_r}"
        );
        assert!(
            bar_r < 0.20,
            "subtle mover must stay strongly rejected even when >50% of frame moves: {bar_r}"
        );
    }
}
