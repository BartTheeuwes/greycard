//! Stage 2: pluggable alignment field (`None`, `Global`, and `TileFlow`).
//!
//! Coordinates follow [`crate::register`]: pixel centers at integer `(x, y)`.
//! A frame alignment maps reference raw coordinates `(x, y)` to the alternate
//! frame's raw coordinates `(u, v)`.

use rayon::prelude::*;

use super::AlignmentMode;
use super::prepare::{BinnedPlane, bin_to_raw_transform};
use super::tileflow::{
    TileFlowField, TileFlowParams, TileFlowRef, estimate_tile_flow, estimate_tile_flow_with_ref,
};
use crate::develop::noise::NoiseModel;
use crate::image::CameraImage;
use crate::merge::{self, KNEE, LOW};
use crate::register::{self, Edge, Kernel, Model, Transform};

/// Estimated geometric alignment of one frame onto the reference frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameAlignment {
    /// Global affine transform mapping reference raw coordinates to this
    /// frame's raw coordinates (`ref -> alt`).
    pub global: Transform,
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
            tile_flow: None,
            corner_motion: 0.0,
            residual: 0.0,
            accepted: true,
        }
    }

    /// Map a reference raw pixel coordinate `(px, py)` into this frame's raw
    /// coordinates using the global transform composed with any local tile flow.
    #[inline]
    pub fn map_raw(&self, px: f64, py: f64) -> (f64, f64) {
        if let Some(tf) = &self.tile_flow {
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
        if mode == AlignmentMode::None {
            return Self {
                mode,
                raw_width,
                raw_height,
                tile_size,
                finest_level: 0,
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

        let tile_flow_ref = if mode == AlignmentMode::TileFlow {
            let params = TileFlowParams {
                tile_size,
                ..TileFlowParams::default()
            };
            TileFlowRef::new(ref_bin, noise, gains, params)
        } else {
            None
        };

        Self {
            mode,
            raw_width,
            raw_height,
            tile_size,
            finest_level,
            ref_clamped_1x,
            cond_1x,
            prepared_ref,
            tile_flow_ref,
        }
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
                estimate_tile_flow_with_ref(
                    tf_ref,
                    ref_bin,
                    alt_bin,
                    &global.global,
                    exposure,
                    noise,
                    gains,
                    params,
                )
            } else {
                estimate_tile_flow(
                    ref_bin,
                    alt_bin,
                    &global.global,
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
            global.tile_flow = estimate_tile_flow(
                ref_bin,
                alt_bin,
                &global.global,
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
/// exposure.
pub fn fit_luma_planes(ref_luma: &[f32], alt_luma: &[f32], exposure: f64) -> (Vec<f32>, Vec<f32>) {
    let e = exposure.max(1e-6) as f32;
    let lo = LOW * (1.0 / e).max(1.0);
    let hi = KNEE * (1.0 / e).min(1.0);
    let hold = |v: f32| if v.is_finite() { v.clamp(lo, hi) } else { hi };
    let a = ref_luma.par_iter().map(|&v| hold(v)).collect();
    let b = alt_luma.par_iter().map(|&v| hold(v / e)).collect();
    (a, b)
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

fn fit_global_with_ref(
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
        let lo = LOW * (1.0 / e).max(1.0);
        let hi = KNEE * (1.0 / e).min(1.0);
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
        );
    }

    fit_global_binned_with_finest(
        ref_bin,
        alt_bin,
        cached.raw_width,
        cached.raw_height,
        exposure,
        cached.finest_level,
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
    )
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
) -> FrameAlignment {
    // Fit pure translation first, then try refining to a similarity transform
    // on the same precomputed pyramids. Keeping translation unless similarity
    // meaningfully lowers the standardized residual prevents scale/rotation
    // drift on radially or periodically symmetric targets while still capturing
    // genuine handheld roll and focus breathing.
    let (trans_opts, sim_opts) = global_options(finest_level);
    let fit = match register::fit_pair_with_reference(prepared_ref, b, &trans_opts, &sim_opts) {
        Ok((tf, Some(sf))) => {
            let s = sf.transform.scale();
            let ang = sf.transform.rotation().abs();
            let sim_sane = (0.92..=1.08).contains(&s) && ang <= 0.25;
            if sim_sane && sf.residual < tf.residual * 0.985 {
                sf
            } else {
                tf
            }
        }
        Ok((tf, None)) => tf,
        Err(_) => {
            log::debug!("burst align: global fit failed; keeping identity");
            return FrameAlignment {
                accepted: false,
                ..FrameAlignment::identity()
            };
        }
    };

    let raw_t = bin_to_raw_transform(&fit.transform, bin);
    let corner_motion = raw_t.corner_distance(&Transform::IDENTITY, raw_width, raw_height);

    // Reject spurious motion on degenerate 1-D scenes or fits that worsen the
    // residual compared to identity, using a single bilinear warp for the
    // winning transform.
    let warped = register::warp_plane(
        b,
        bw,
        bh,
        bw,
        bh,
        &fit.transform,
        Edge::Fill(f32::NAN),
        Kernel::Bilinear,
    );
    let after = merge::residual(a, &warped);
    let before = merge::residual(a, b);

    let believable = if corner_motion > 1.5 {
        cond >= merge::MIN_CONDITION && after <= before * 0.995
    } else {
        cond >= merge::MIN_CONDITION * 0.5 && after <= before * 1.005
    };

    if !believable {
        log::debug!(
            "burst align: rejected global move {:.3} px (cond {cond:.3}, res {after:.4} vs \
             {before:.4})",
            corner_motion
        );
        return FrameAlignment {
            global: Transform::IDENTITY,
            tile_flow: None,
            corner_motion: 0.0,
            residual: fit.residual,
            accepted: false,
        };
    }

    FrameAlignment {
        global: raw_t,
        tile_flow: None,
        corner_motion,
        residual: fit.residual,
        accepted: true,
    }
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
    let range = register::sample_range(rgb);
    let image = CameraImage {
        width,
        height,
        data: rgb.to_vec(),
    };
    let mut warped =
        register::warp_camera_image(&image, transform, Edge::Fill(f32::NAN), kernel).data;
    drop(image);
    if kernel == Kernel::Bilinear {
        let mask = merge::clip_mask(&warped, width, height);
        return (warped, mask);
    }
    register::clamp_samples(&mut warped, range);
    let mask = merge::grow(
        &merge::clip_mask(&warped, width, height),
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
    assert_eq!(rgb.len(), width * height * 3);
    if alignment.tile_flow.is_none() {
        return warp_rgb_signed(rgb, width, height, &alignment.global, kernel);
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
    if kernel == Kernel::Bilinear {
        let mask = merge::clip_mask(&warped, width, height);
        return (warped, mask);
    }
    register::clamp_samples(&mut warped, range);
    let mask = merge::grow(
        &merge::clip_mask(&warped, width, height),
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
}
