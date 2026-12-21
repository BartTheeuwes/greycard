//! Stage 4 Backend B: HDR+ frequency-domain overlapping tile Wiener merge
//! (`FusionMode::TileWiener`).
//!
//! Clean-room implementation following Hasinoff et al. (SIGGRAPH Asia 2016)
//! and Monod et al. (IPOL 2021), using `rustfft`:
//! - On 2x2 Bayer mosaics, decomposes the signed raw mosaic into its four
//!   quarter-resolution CFA sub-planes (`R`, `Gr`, `Gb`, `B`), merges
//!   overlapping `T x T` tiles (50% overlap, `T = tile_size`) in the 2-D DFT
//!   domain using noise-calibrated Wiener shrinkage with exact modified-Hann
//!   overlap-add synthesis (zero block seams), and passes the denoised signed
//!   mosaic once through Greycard's demosaic.
//! - On 6x6 X-Trans, monochrome, or linear frames, runs the identical
//!   overlapping 2-D DFT Wiener merge on signed camera-space planes.
//! - Streams one frame at a time: only the reference spectra and per-tile
//!   running frequency accumulators live in memory (O(1) in frame count `N`,
//!   actually a small constant multiple of 1 frame's FFT coefficients!).

use std::f32::consts::TAU;
use std::sync::Arc;

use rayon::prelude::*;
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

use super::align::FrameAlignment;
use super::prepare::{SignedPrepared, demosaic_signed};
use crate::develop::DemosaicMethod;
use crate::develop::noise::NoiseModel;
use crate::error::Result;
use crate::image::CameraImage;
use crate::merge::{CLIP, Noise};

type C32 = Complex<f32>;

/// Hasinoff et al. (2016) base temporal Wiener regularization constant `c`.
const BASE_WIENER_C: f32 = 8.0;

/// Streaming 2-D FFT tile Wiener merger over `P` equal-size signed planes
/// (`P = 4` Bayer sub-planes, `P = 3` RGB planes, or `P = 1` monochrome).
pub struct TileWienerAccumulator {
    plane_w: usize,
    plane_h: usize,
    planes: usize,
    tile: usize,
    step: usize,
    tiles_x: usize,
    tiles_y: usize,
    /// 1-D modified raised-cosine window `w_1d`, length `tile`.
    w1: Vec<f32>,
    /// Analysis/synthesis window `sqrt(w_1d(x) * w_1d(y))`, length `tile * tile`.
    sqrt_win: Vec<f32>,
    /// Reference plane samples (signed, in reference units) per plane.
    ref_planes: Vec<Vec<f32>>,
    /// Reference tile spectra `T_0^T(omega)` stored in transposed frequency
    /// order per plane, flattened `[plane][tile_idx * tile * tile + bin]`.
    ref_fft: Vec<Vec<C32>>,
    /// Running weighted sum of merged tile spectra (transposed frequency order)
    /// per plane.
    acc_fft: Vec<Vec<C32>>,
    /// Running weight sum per `(plane, tile_idx)` (scalar per tile).
    acc_wt: Vec<Vec<f32>>,
    /// Per-tile reference noise variance (in plane pixel units) per plane.
    ref_tile_var: Vec<Vec<f32>>,
    /// Per-plane RGB color channel index (0=R, 1=G, 2=B) for noise lookup.
    plane_colors: Vec<usize>,
    /// Coordinate scale from plane pixel `(px, py)` to raw pixel `(rx, ry)`:
    /// `rx = coord_scale * px + plane_offsets[p].0`.
    coord_scale: f64,
    plane_offsets: Vec<(f64, f64)>,
    /// Reference mid-grey variance for normalizing HDR weights.
    ref_mid_var: f32,
    /// Robustness multiplier (`c = BASE_WIENER_C / robustness^2`).
    wiener_c: f32,
    fft_fwd: Arc<dyn Fft<f32>>,
    fft_inv: Arc<dyn Fft<f32>>,
}

impl TileWienerAccumulator {
    /// Initialize the streaming tile Wiener merger from the reference frame's
    /// signed planes.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        plane_w: usize,
        plane_h: usize,
        ref_planes: Vec<Vec<f32>>,
        plane_colors: Vec<usize>,
        coord_scale: f64,
        plane_offsets: Vec<(f64, f64)>,
        tile_size: usize,
        ref_noise: &NoiseModel,
        ref_weight: f32,
        robustness: f32,
    ) -> Self {
        let planes = ref_planes.len();
        assert!(planes > 0 && plane_colors.len() == planes && plane_offsets.len() == planes);
        let tile = tile_size.next_power_of_two().clamp(8, 64);
        let step = tile / 2;
        let tiles_x = tile_count(plane_w, tile, step);
        let tiles_y = tile_count(plane_h, tile, step);
        let n_tiles = tiles_x * tiles_y;
        let t2 = tile * tile;

        // Separable modified raised-cosine window whose 50%-shifted sum is
        // identically 1.0: w_1d(n) = 0.5 - 0.5 * cos(TAU * (n + 0.5) / T).
        let w1: Vec<f32> = (0..tile)
            .map(|n| (0.5 - 0.5 * (TAU * (n as f32 + 0.5) / tile as f32).cos()).max(0.0))
            .collect();
        let mut sqrt_win = Vec::with_capacity(t2);
        for &wy in &w1 {
            for &wx in &w1 {
                sqrt_win.push((wy * wx).sqrt());
            }
        }

        let mut planner = FftPlanner::<f32>::new();
        let fft_fwd = planner.plan_fft_forward(tile);
        let fft_inv = planner.plan_fft_inverse(tile);

        let ref_mid_var = ref_noise.variance(1, 0.18).max(Noise::READ_FLOOR);
        let w0 = ref_weight.max(1e-3);

        let mut ref_fft = Vec::with_capacity(planes);
        let mut acc_fft = Vec::with_capacity(planes);
        let mut acc_wt = Vec::with_capacity(planes);
        let mut ref_tile_var = Vec::with_capacity(planes);

        let fwd_scratch_len = fft_fwd.get_inplace_scratch_len();
        for (&color, src) in plane_colors.iter().zip(&ref_planes) {
            let mut p_ref = vec![C32::new(0.0, 0.0); n_tiles * t2];
            let mut p_acc = vec![C32::new(0.0, 0.0); n_tiles * t2];
            let mut p_var = vec![0.0f32; n_tiles];

            p_ref
                .par_chunks_mut(t2)
                .zip(p_acc.par_chunks_mut(t2))
                .zip(p_var.par_iter_mut())
                .enumerate()
                .for_each_init(
                    || vec![C32::new(0.0, 0.0); fwd_scratch_len],
                    |scratch, (tidx, ((ref_tile, acc_tile), var_slot))| {
                        let ty = tidx / tiles_x;
                        let tx = tidx % tiles_x;
                        let ox = tx * step;
                        let oy = ty * step;
                        let mut mean_pos = 0.0f64;
                        for dy in 0..tile {
                            let sy = (oy + dy).min(plane_h - 1);
                            let row = &src[sy * plane_w..];
                            let w_row = &sqrt_win[dy * tile..(dy + 1) * tile];
                            let r_row = &mut ref_tile[dy * tile..(dy + 1) * tile];
                            for (dx, (r_slot, &sw)) in r_row.iter_mut().zip(w_row).enumerate() {
                                let sx = (ox + dx).min(plane_w - 1);
                                let v = row[sx];
                                let vf = if v.is_finite() { v } else { 0.0 };
                                mean_pos += f64::from(vf.max(0.0));
                                *r_slot = C32::new(vf * sw, 0.0);
                            }
                        }
                        fft2d_fwd_transposed(ref_tile, tile, &fft_fwd, scratch);
                        for (dst, &c) in acc_tile.iter_mut().zip(ref_tile.iter()) {
                            *dst = c * w0;
                        }
                        let tile_mean = (mean_pos / t2 as f64) as f32;
                        *var_slot = ref_noise.variance(color, tile_mean).max(Noise::READ_FLOOR);
                    },
                );

            ref_fft.push(p_ref);
            acc_fft.push(p_acc);
            acc_wt.push(vec![w0; n_tiles]);
            ref_tile_var.push(p_var);
        }

        let wiener_c = BASE_WIENER_C / (robustness * robustness).max(0.04);

        Self {
            plane_w,
            plane_h,
            planes,
            tile,
            step,
            tiles_x,
            tiles_y,
            w1,
            sqrt_win,
            ref_planes,
            ref_fft,
            acc_fft,
            acc_wt,
            ref_tile_var,
            plane_colors,
            coord_scale,
            plane_offsets,
            ref_mid_var,
            wiener_c,
            fft_fwd,
            fft_inv,
        }
    }

    /// Merge one aligned alternate frame's signed planes into the running
    /// frequency-domain Wiener accumulators.
    #[allow(clippy::too_many_arguments)]
    pub fn add_alternate(
        &mut self,
        alt_planes: &[Vec<f32>],
        alignment: &FrameAlignment,
        exposure: f64,
        frame_weight: f32,
        alt_noise: &NoiseModel,
        extend_dr: bool,
    ) {
        if frame_weight <= 0.0 || alt_planes.len() != self.planes {
            return;
        }
        let t = self.tile;
        let t2 = t * t;
        let step = self.step;
        let (pw, ph) = (self.plane_w, self.plane_h);
        let tiles_x = self.tiles_x;
        let e = exposure.max(1e-6) as f32;
        let inv_e = 1.0 / e;
        let inv_e2 = inv_e * inv_e;
        let e2_ref_var = e * e * self.ref_mid_var;
        // Parseval energy of analysis window sqrt(W): sum W = T^2 / 4.
        let parseval = (t2 as f32) * 0.25;
        let wiener_c = self.wiener_c;
        let coord_scale = self.coord_scale;
        let inv_coord_scale = 1.0 / coord_scale;
        let global = &alignment.global;
        let tile_flow = alignment.tile_flow.as_ref();
        let identity_fast = alignment.corner_motion < 1e-4 && tile_flow.is_none();

        for (p, alt_src) in alt_planes.iter().enumerate().take(self.planes) {
            let color = self.plane_colors[p];
            let (off_x, off_y) = self.plane_offsets[p];
            let ref_src = &self.ref_planes[p];
            let ref_spec_all = &self.ref_fft[p];
            let ref_vars = &self.ref_tile_var[p];
            let sqrt_win = &self.sqrt_win;
            let fft_fwd = &self.fft_fwd;

            // Empirical robust pair-difference read-noise floor from the
            // quietest differences between ref and alt (handles scenes where
            // single-frame noise estimation lacked enough flat dark blocks).
            let pair_diff_var =
                estimate_pair_diff_var(ref_src, alt_src, pw, ph, e, identity_fast, global);

            let fwd_scratch_len = fft_fwd.get_inplace_scratch_len();
            self.acc_fft[p]
                .par_chunks_mut(t2)
                .zip(self.acc_wt[p].par_iter_mut())
                .enumerate()
                .for_each_init(
                    || {
                        (
                            vec![C32::new(0.0, 0.0); t2],
                            vec![C32::new(0.0, 0.0); fwd_scratch_len],
                        )
                    },
                    |(buf, scratch), (tidx, (acc_tile, wt_slot))| {
                        let ty = tidx / tiles_x;
                        let tx = tidx % tiles_x;
                        let ox = tx * step;
                        let oy = ty * step;

                        // Compute per-tile displacement at tile center in plane coordinates.
                        let (dx_p, dy_p) = if identity_fast {
                            (0.0f64, 0.0f64)
                        } else {
                            let cx_p = ox as f64 + (t as f64 - 1.0) * 0.5;
                            let cy_p = oy as f64 + (t as f64 - 1.0) * 0.5;
                            let rx = coord_scale * cx_p + off_x;
                            let ry = coord_scale * cy_p + off_y;
                            let (qx, qy) = if let Some(tf) = tile_flow {
                                tf.map_raw(global, rx, ry)
                            } else {
                                global.apply(rx, ry)
                            };
                            let ax_p = (qx - off_x) * inv_coord_scale;
                            let ay_p = (qy - off_y) * inv_coord_scale;
                            (ax_p - cx_p, ay_p - cy_p)
                        };

                        // Extract aligned alternate tile (with exact copy when shift is tiny
                        // to avoid unnecessary interpolation blur on tripod frames).
                        let use_nearest = dx_p.fract().abs().min(1.0 - dx_p.fract().abs()) < 0.03
                            && dy_p.fract().abs().min(1.0 - dy_p.fract().abs()) < 0.03;
                        let idx_x = dx_p.round() as isize;
                        let idx_y = dy_p.round() as isize;

                        let mut mean_alt_pos = 0.0f64;
                        let mut out_of_bounds = 0usize;
                        let mut alt_clipped_cnt = 0usize;
                        let mut ref_clipped_cnt = 0usize;

                        let fx0 = ox as f64 + dx_p;
                        let fy0 = oy as f64 + dy_p;
                        let ref_interior = ox + t <= pw && oy + t <= ph;
                        let ax0_i = ox as isize + idx_x;
                        let ay0_i = oy as isize + idx_y;
                        let nearest_interior = use_nearest
                            && ref_interior
                            && ax0_i >= 0
                            && ay0_i >= 0
                            && (ax0_i as usize + t) <= pw
                            && (ay0_i as usize + t) <= ph
                            && fx0 >= 0.0
                            && fy0 >= 0.0
                            && (fx0 + (t - 1) as f64) <= (pw - 1) as f64
                            && (fy0 + (t - 1) as f64) <= (ph - 1) as f64;
                        let bilinear_interior = !use_nearest
                            && ref_interior
                            && pw >= 2
                            && ph >= 2
                            && fx0 >= 0.0
                            && fy0 >= 0.0
                            && (fx0 + (t - 1) as f64) <= (pw - 2) as f64
                            && (fy0 + (t - 1) as f64) <= (ph - 2) as f64;

                        if nearest_interior {
                            let ax0 = ax0_i as usize;
                            let ay0 = ay0_i as usize;
                            for dy in 0..t {
                                let r_row = &ref_src[(oy + dy) * pw + ox..(oy + dy) * pw + ox + t];
                                let a_row =
                                    &alt_src[(ay0 + dy) * pw + ax0..(ay0 + dy) * pw + ax0 + t];
                                let w_row = &sqrt_win[dy * t..(dy + 1) * t];
                                let b_row = &mut buf[dy * t..(dy + 1) * t];
                                for (((&r_val, &sample_raw), &sw), b_slot) in
                                    r_row.iter().zip(a_row).zip(w_row).zip(b_row.iter_mut())
                                {
                                    let r_clip = !r_val.is_finite() || r_val >= CLIP;
                                    if r_clip {
                                        ref_clipped_cnt += 1;
                                    }
                                    let a_clip = !sample_raw.is_finite() || sample_raw >= CLIP;
                                    if a_clip {
                                        alt_clipped_cnt += 1;
                                    }
                                    let scaled = if a_clip && !r_clip {
                                        r_val
                                    } else if sample_raw.is_finite() {
                                        sample_raw * inv_e
                                    } else {
                                        r_val
                                    };
                                    mean_alt_pos += f64::from(sample_raw.max(0.0));
                                    *b_slot = C32::new(scaled * sw, 0.0);
                                }
                            }
                        } else if bilinear_interior {
                            let ix0 = fx0.floor() as usize;
                            let iy0 = fy0.floor() as usize;
                            let ax = (fx0 - ix0 as f64) as f32;
                            let ay = (fy0 - iy0 as f64) as f32;
                            let w00 = (1.0 - ax) * (1.0 - ay);
                            let w10 = ax * (1.0 - ay);
                            let w01 = (1.0 - ax) * ay;
                            let w11 = ax * ay;
                            for dy in 0..t {
                                let r_row = &ref_src[(oy + dy) * pw + ox..(oy + dy) * pw + ox + t];
                                let a0 =
                                    &alt_src[(iy0 + dy) * pw + ix0..(iy0 + dy) * pw + ix0 + t + 1];
                                let a1 = &alt_src
                                    [(iy0 + dy + 1) * pw + ix0..(iy0 + dy + 1) * pw + ix0 + t + 1];
                                let w_row = &sqrt_win[dy * t..(dy + 1) * t];
                                let b_row = &mut buf[dy * t..(dy + 1) * t];
                                for dx in 0..t {
                                    let r_val = r_row[dx];
                                    let r_clip = !r_val.is_finite() || r_val >= CLIP;
                                    if r_clip {
                                        ref_clipped_cnt += 1;
                                    }
                                    let sample_raw = w00 * a0[dx]
                                        + w10 * a0[dx + 1]
                                        + w01 * a1[dx]
                                        + w11 * a1[dx + 1];
                                    let a_clip = !sample_raw.is_finite() || sample_raw >= CLIP;
                                    if a_clip {
                                        alt_clipped_cnt += 1;
                                    }
                                    let scaled = if a_clip && !r_clip {
                                        r_val
                                    } else if sample_raw.is_finite() {
                                        sample_raw * inv_e
                                    } else {
                                        r_val
                                    };
                                    mean_alt_pos += f64::from(sample_raw.max(0.0));
                                    b_row[dx] = C32::new(scaled * w_row[dx], 0.0);
                                }
                            }
                        } else {
                            for dy in 0..t {
                                let rsy = (oy + dy).min(ph - 1);
                                let fy = oy as f64 + dy as f64 + dy_p;
                                for dx in 0..t {
                                    let rsx = (ox + dx).min(pw - 1);
                                    let r_val = ref_src[rsy * pw + rsx];
                                    let r_clip = !r_val.is_finite() || r_val >= CLIP;
                                    if r_clip {
                                        ref_clipped_cnt += 1;
                                    }
                                    let fx = ox as f64 + dx as f64 + dx_p;
                                    let in_bounds = fx >= 0.0
                                        && fy >= 0.0
                                        && fx <= (pw - 1) as f64
                                        && fy <= (ph - 1) as f64;
                                    let sample_raw = if !in_bounds {
                                        out_of_bounds += 1;
                                        r_val * e
                                    } else if use_nearest {
                                        let sx = (ox as isize + dx as isize + idx_x)
                                            .clamp(0, pw as isize - 1)
                                            as usize;
                                        let sy = (oy as isize + dy as isize + idx_y)
                                            .clamp(0, ph as isize - 1)
                                            as usize;
                                        alt_src[sy * pw + sx]
                                    } else {
                                        sample_plane_bilinear(alt_src, pw, ph, fx, fy)
                                    };
                                    let a_clip = !sample_raw.is_finite() || sample_raw >= CLIP;
                                    if a_clip {
                                        alt_clipped_cnt += 1;
                                    }
                                    let scaled = if a_clip && !r_clip {
                                        // Clipped alternate sample: substitute reference so
                                        // this clipped highlight does not corrupt the tile
                                        // spectrum.
                                        r_val
                                    } else if sample_raw.is_finite() {
                                        sample_raw * inv_e
                                    } else {
                                        r_val
                                    };
                                    mean_alt_pos += f64::from(sample_raw.max(0.0));
                                    buf[dy * t + dx] =
                                        C32::new(scaled * sqrt_win[dy * t + dx], 0.0);
                                }
                            }
                        }

                        // Skip tile if mostly outside the alternate frame or mostly clipped
                        // when the reference itself is unclipped.
                        if out_of_bounds > t2 / 4 {
                            return;
                        }
                        if extend_dr && alt_clipped_cnt > t2 / 3 && ref_clipped_cnt == 0 {
                            return;
                        }

                        fft2d_fwd_transposed(buf, t, fft_fwd, scratch);

                        let mean_alt = (mean_alt_pos / t2 as f64) as f32;
                        let var_alt_ref =
                            alt_noise.variance(color, mean_alt).max(Noise::READ_FLOOR) * inv_e2;
                        let var_ref = ref_vars[tidx];
                        let noise_pow = (var_ref + var_alt_ref).max(pair_diff_var) * parseval;
                        let c_noise = wiener_c * noise_pow;

                        // HDR highlight override: where the reference tile clipped and
                        // this darker frame did not, trust this darker frame directly!
                        let ref_clipped_hdr = extend_dr
                            && ref_clipped_cnt > t2 / 8
                            && alt_clipped_cnt == 0
                            && e < 1.0;

                        let w_tile = if extend_dr {
                            let var_s = alt_noise.variance(color, mean_alt).max(Noise::READ_FLOOR);
                            frame_weight * (e2_ref_var / var_s).clamp(1e-3, 1e3)
                        } else {
                            frame_weight
                        };

                        let ref_spec = &ref_spec_all[tidx * t2..(tidx + 1) * t2];
                        if ref_clipped_hdr {
                            // Replace clipped reference spectrum contribution with clean darker frame.
                            for (dst, &tz) in acc_tile.iter_mut().zip(buf.iter()) {
                                *dst = tz * w_tile;
                            }
                            *wt_slot = w_tile;
                        } else {
                            for ((dst, &t0), &tz) in
                                acc_tile.iter_mut().zip(ref_spec).zip(buf.iter())
                            {
                                let diff = t0 - tz;
                                let d2 = diff.norm_sqr();
                                // Wiener shrinkage factor A_z(w) in [0, 1].
                                let a_w = d2 / (d2 + c_noise).max(1e-20);
                                let merged = tz + diff * a_w;
                                *dst += merged * w_tile;
                            }
                            *wt_slot += w_tile;
                        }
                    },
                );
        }
    }

    /// Invert every tile's merged 2-D spectrum and overlap-add with exact
    /// raised-cosine window normalization, returning the `planes` denoised
    /// signed buffers.
    pub fn finish(self) -> Vec<Vec<f32>> {
        let Self {
            plane_w: pw,
            plane_h: ph,
            planes,
            tile: t,
            step,
            tiles_x,
            tiles_y,
            w1,
            sqrt_win,
            ref_planes,
            ref_fft,
            acc_fft,
            acc_wt,
            ref_tile_var,
            fft_inv,
            ..
        } = self;
        drop(ref_planes);
        drop(ref_fft);
        drop(ref_tile_var);

        let t2 = t * t;
        let inv_t2 = 1.0 / t2 as f32;
        let n_tiles = tiles_x * tiles_y;
        let w1 = &w1;
        let sqrt_win = &sqrt_win;
        let fft_inv = &fft_inv;
        let inv_scratch_len = fft_inv.get_inplace_scratch_len();

        let mut out_planes = Vec::with_capacity(planes);
        for p in 0..planes {
            let acc_p = &acc_fft[p];
            let wts_p = &acc_wt[p];

            // Inverse 2-D FFT every tile in parallel into one flat buffer,
            // reusing per-thread tile + rustfft scratch buffers.
            let mut spatial_tiles = vec![0.0f32; n_tiles * t2];
            spatial_tiles.par_chunks_mut(t2).enumerate().for_each_init(
                || {
                    (
                        vec![C32::new(0.0, 0.0); t2],
                        vec![C32::new(0.0, 0.0); inv_scratch_len],
                    )
                },
                |(buf, scratch), (tidx, tile_out)| {
                    let wt = wts_p[tidx].max(1e-12);
                    let inv_scale = inv_t2 / wt;
                    let src = &acc_p[tidx * t2..(tidx + 1) * t2];
                    for (dst, &c) in buf.iter_mut().zip(src) {
                        *dst = c * inv_scale;
                    }
                    fft2d_inv_from_transposed(buf, t, fft_inv, scratch);
                    for ((out_px, c), &sw) in tile_out.iter_mut().zip(buf.iter()).zip(sqrt_win) {
                        *out_px = c.re * sw;
                    }
                },
            );

            // Parallel row-gather overlap-add and exact raised-cosine window
            // normalization (1.0 in interior, exact normalization at borders),
            // reusing one row-local weight buffer per Rayon worker.
            let mut sum = vec![0.0f32; pw * ph];
            sum.par_chunks_mut(pw).enumerate().for_each_init(
                || vec![0.0f32; pw],
                |wrow, (y, row)| {
                    wrow.fill(0.0);
                    let ty_lo = y.saturating_sub(t - 1).div_ceil(step);
                    let ty_hi = (y / step).min(tiles_y - 1);
                    for ty in ty_lo..=ty_hi {
                        let dy = y - ty * step;
                        let wy = w1[dy];
                        let tile_row_base = ty * tiles_x;
                        let src_row = dy * t;
                        for tx in 0..tiles_x {
                            let ox = tx * step;
                            let x_lim = t.min(pw.saturating_sub(ox));
                            let tile_off = (tile_row_base + tx) * t2 + src_row;
                            let tile_px = &spatial_tiles[tile_off..tile_off + x_lim];
                            let dst_s = &mut row[ox..ox + x_lim];
                            let dst_w = &mut wrow[ox..ox + x_lim];
                            let wx = &w1[..x_lim];
                            for (((s, w), &px), &wx_val) in
                                dst_s.iter_mut().zip(dst_w.iter_mut()).zip(tile_px).zip(wx)
                            {
                                *s += px;
                                *w += wy * wx_val;
                            }
                        }
                    }
                    for (v, &w) in row.iter_mut().zip(wrow.iter()) {
                        if w > 1e-6 {
                            *v /= w;
                        }
                    }
                },
            );
            out_planes.push(sum);
        }
        out_planes
    }
}

/// Quarter-resolution Bayer planes plus their RGB channel index and raw offset.
pub type BayerPlanes = (usize, usize, Vec<Vec<f32>>, Vec<usize>, Vec<(f64, f64)>);

/// Split a 2x2 Bayer signed mosaic (`w x h`) into 4 quarter-res sub-planes
/// `(0,0), (0,1), (1,0), (1,1)` plus their RGB color indices and offsets.
pub fn split_bayer_planes(prepared: &SignedPrepared) -> Option<BayerPlanes> {
    let pattern = prepared.pattern.as_ref()?;
    if pattern.width != 2 || pattern.height != 2 || !pattern.is_rgb() {
        return None;
    }
    let pw = prepared.width / 2;
    let ph = prepared.height / 2;
    if pw < 8 || ph < 8 {
        return None;
    }
    let mut planes = vec![vec![0.0f32; pw * ph]; 4];
    let mut colors = Vec::with_capacity(4);
    let mut offsets = Vec::with_capacity(4);
    for (p, &(dy, dx)) in [(0usize, 0usize), (0, 1), (1, 0), (1, 1)]
        .iter()
        .enumerate()
    {
        colors.push(pattern.color_at(dy, dx).rgb_index().unwrap_or(1));
        offsets.push((dx as f64, dy as f64));
        let dst = &mut planes[p];
        dst.par_chunks_mut(pw).enumerate().for_each(|(y, row)| {
            let srow = &prepared.samples[(2 * y + dy) * prepared.width..];
            for x in 0..pw {
                row[x] = srow[2 * x + dx];
            }
        });
    }
    Some((pw, ph, planes, colors, offsets))
}

/// Reassemble 4 quarter-res Bayer sub-planes back into a full signed mosaic
/// (`w x h`, preserving odd trailing row/col from `ref_samples` if any).
pub fn join_bayer_planes(
    planes: &[Vec<f32>],
    pw: usize,
    ph: usize,
    ref_samples: &[f32],
    width: usize,
    height: usize,
) -> Vec<f32> {
    let mut out = ref_samples.to_vec();
    out.par_chunks_mut(width)
        .enumerate()
        .take(ph * 2)
        .for_each(|(y, row)| {
            let py = y / 2;
            let dy = y & 1;
            let p0 = &planes[dy * 2][py * pw..];
            let p1 = &planes[dy * 2 + 1][py * pw..];
            for x in 0..pw {
                row[2 * x] = p0[x];
                row[2 * x + 1] = p1[x];
            }
        });
    let _ = height;
    out
}

/// Split interleaved 3-channel camera RGB into 3 separate planes for X-Trans
/// or linear `TileWiener` merging.
pub fn split_rgb_planes(rgb: &[f32], width: usize, height: usize) -> Vec<Vec<f32>> {
    let n = width * height;
    assert_eq!(rgb.len(), n * 3);
    if n == 0 {
        return vec![Vec::new(); 3];
    }
    let mut r = vec![0.0f32; n];
    let mut g = vec![0.0f32; n];
    let mut b = vec![0.0f32; n];
    r.par_chunks_mut(width)
        .zip(g.par_chunks_mut(width))
        .zip(b.par_chunks_mut(width))
        .zip(rgb.par_chunks(width * 3))
        .for_each(|(((r_row, g_row), b_row), rgb_row)| {
            let (pixels, _) = rgb_row.as_chunks::<3>();
            for (((r_s, g_s), b_s), &[rv, gv, bv]) in r_row
                .iter_mut()
                .zip(g_row.iter_mut())
                .zip(b_row.iter_mut())
                .zip(pixels)
            {
                *r_s = rv;
                *g_s = gv;
                *b_s = bv;
            }
        });
    vec![r, g, b]
}

/// Interleave 3 separate planes back into a [`CameraImage`].
pub fn join_rgb_planes(planes: &[Vec<f32>], width: usize, height: usize) -> CameraImage {
    let n = width * height;
    assert!(planes.len() >= 3);
    assert_eq!(planes[0].len(), n);
    assert_eq!(planes[1].len(), n);
    assert_eq!(planes[2].len(), n);
    if n == 0 {
        return CameraImage::from_data(width, height, Vec::new()).expect("valid joined RGB image");
    }
    let mut out = vec![0.0f32; n * 3];
    let p0 = &planes[0];
    let p1 = &planes[1];
    let p2 = &planes[2];
    out.par_chunks_mut(width * 3)
        .zip(p0.par_chunks(width))
        .zip(p1.par_chunks(width))
        .zip(p2.par_chunks(width))
        .for_each(|(((row, r_row), g_row), b_row)| {
            let (dst, _) = row.as_chunks_mut::<3>();
            for (((px, &rv), &gv), &bv) in dst.iter_mut().zip(r_row).zip(g_row).zip(b_row) {
                *px = [rv, gv, bv];
            }
        });
    CameraImage::from_data(width, height, out).expect("valid joined RGB image")
}

/// Convenience helper: extract planes for `TileWiener` from one
/// [`SignedPrepared`] frame (native Bayer 4-plane fast path, or signed-demosaic
/// 3-plane path for X-Trans / linear / monochrome).
pub fn extract_wiener_planes(
    prepared: &SignedPrepared,
    use_bayer_raw: bool,
    demosaic: DemosaicMethod,
) -> Result<Vec<Vec<f32>>> {
    if use_bayer_raw && let Some((_, _, planes, _, _)) = split_bayer_planes(prepared) {
        return Ok(planes);
    }
    let rgb = demosaic_signed(prepared, demosaic)?;
    Ok(split_rgb_planes(&rgb, prepared.width, prepared.height))
}

fn tile_count(side: usize, tile: usize, step: usize) -> usize {
    if side <= tile {
        return 1;
    }
    // Enough overlapping tiles so the final tile reaches or passes `side - 1`.
    (side - tile).div_ceil(step) + 1
}

/// Robust estimate of `Var(ref - alt / e)` from the median squared difference
/// across subsampled static pixels (chi-square(1) median = 0.454936). Guards
/// `TileWiener` when single-frame noise estimation under-reads the noise floor
/// on small or highly textured images.
fn estimate_pair_diff_var(
    ref_src: &[f32],
    alt_src: &[f32],
    pw: usize,
    ph: usize,
    e: f32,
    identity_fast: bool,
    global: &crate::register::Transform,
) -> f32 {
    const CHI2_1_MEDIAN: f32 = 0.454_936;
    if !identity_fast && global.corner_distance(&crate::register::Transform::IDENTITY, pw, ph) > 0.5
    {
        return 0.0;
    }
    let n = pw * ph;
    let stride = (n / 4096).max(1);
    let mut d2: Vec<f32> = (0..n)
        .step_by(stride)
        .filter_map(|i| {
            let r = ref_src[i];
            let a = alt_src[i];
            if r.is_finite() && a.is_finite() && r < CLIP && a < CLIP {
                let d = r - a / e;
                Some(d * d)
            } else {
                None
            }
        })
        .collect();
    if d2.len() < 64 {
        return 0.0;
    }
    let mid = d2.len() / 2;
    d2.select_nth_unstable_by(mid, f32::total_cmp);
    (d2[mid] / CHI2_1_MEDIAN).max(0.0)
}

/// Separable in-place forward 2-D FFT on a `t x t` row-major buffer, leaving
/// the spectrum in transposed frequency order (`rows -> transpose -> rows`,
/// eliminating the second transpose).
///
/// Paired with [`fft2d_inv_from_transposed`] (`P^T * P = I`), the spatial
/// output is mathematically identical to a two-transpose 2-D FFT pair because
/// Wiener shrinkage is strictly element-wise per frequency bin.
fn fft2d_fwd_transposed(
    buf: &mut [C32],
    t: usize,
    fft_fwd: &Arc<dyn Fft<f32>>,
    scratch: &mut [C32],
) {
    fft2d_single_transpose(buf, t, fft_fwd, scratch);
}

/// Separable in-place inverse 2-D FFT from a `t x t` spectrum stored in
/// transposed frequency order back into row-major spatial order (`rows ->
/// transpose -> rows`, eliminating the second transpose).
fn fft2d_inv_from_transposed(
    buf: &mut [C32],
    t: usize,
    fft_inv: &Arc<dyn Fft<f32>>,
    scratch: &mut [C32],
) {
    fft2d_single_transpose(buf, t, fft_inv, scratch);
}

fn fft2d_single_transpose(buf: &mut [C32], t: usize, fft: &Arc<dyn Fft<f32>>, scratch: &mut [C32]) {
    for row in buf.chunks_exact_mut(t) {
        fft.process_with_scratch(row, scratch);
    }
    for y in 0..t {
        for x in (y + 1)..t {
            buf.swap(y * t + x, x * t + y);
        }
    }
    for row in buf.chunks_exact_mut(t) {
        fft.process_with_scratch(row, scratch);
    }
}

#[inline]
fn sample_plane_bilinear(src: &[f32], w: usize, h: usize, x: f64, y: f64) -> f32 {
    let x = x.clamp(0.0, (w - 1) as f64 - 1e-4);
    let y = y.clamp(0.0, (h - 1) as f64 - 1e-4);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let ax = (x - x0 as f64) as f32;
    let ay = (y - y0 as f64) as f32;
    let v0 = src[y0 * w + x0] * (1.0 - ax) + src[y0 * w + x1] * ax;
    let v1 = src[y1 * w + x0] * (1.0 - ax) + src[y1 * w + x1] * ax;
    v0 * (1.0 - ay) + v1 * ay
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::burst::tileflow::TileFlowField;
    use crate::register::Transform;

    fn reference_fft2d_in_place(
        buf: &mut [C32],
        t: usize,
        fft: &Arc<dyn Fft<f32>>,
        scratch: &mut [C32],
    ) {
        for row in buf.chunks_exact_mut(t) {
            fft.process_with_scratch(row, scratch);
        }
        for y in 0..t {
            for x in (y + 1)..t {
                buf.swap(y * t + x, x * t + y);
            }
        }
        for row in buf.chunks_exact_mut(t) {
            fft.process_with_scratch(row, scratch);
        }
        for y in 0..t {
            for x in (y + 1)..t {
                buf.swap(y * t + x, x * t + y);
            }
        }
    }

    struct ReferenceAlt<'a> {
        planes: &'a [Vec<f32>],
        alignment: &'a FrameAlignment,
        exposure: f64,
        frame_weight: f32,
        noise: &'a NoiseModel,
    }

    #[allow(clippy::too_many_arguments)]
    fn reference_tile_wiener(
        pw: usize,
        ph: usize,
        ref_planes: &[Vec<f32>],
        plane_colors: &[usize],
        coord_scale: f64,
        plane_offsets: &[(f64, f64)],
        tile_size: usize,
        ref_noise: &NoiseModel,
        ref_weight: f32,
        robustness: f32,
        extend_dr: bool,
        alts: &[ReferenceAlt<'_>],
    ) -> Vec<Vec<f32>> {
        let planes = ref_planes.len();
        let t = tile_size.next_power_of_two().clamp(8, 64);
        let step = t / 2;
        let tiles_x = tile_count(pw, t, step);
        let tiles_y = tile_count(ph, t, step);
        let n_tiles = tiles_x * tiles_y;
        let t2 = t * t;

        let w1: Vec<f32> = (0..t)
            .map(|n| (0.5 - 0.5 * (TAU * (n as f32 + 0.5) / t as f32).cos()).max(0.0))
            .collect();
        let mut sqrt_win = Vec::with_capacity(t2);
        for &wy in &w1 {
            for &wx in &w1 {
                sqrt_win.push((wy * wx).sqrt());
            }
        }

        let mut planner = FftPlanner::<f32>::new();
        let fft_fwd = planner.plan_fft_forward(t);
        let fft_inv = planner.plan_fft_inverse(t);
        let mut fwd_scratch = vec![C32::new(0.0, 0.0); fft_fwd.get_inplace_scratch_len()];
        let mut inv_scratch = vec![C32::new(0.0, 0.0); fft_inv.get_inplace_scratch_len()];

        let ref_mid_var = ref_noise.variance(1, 0.18).max(Noise::READ_FLOOR);
        let w0 = ref_weight.max(1e-3);
        let wiener_c = BASE_WIENER_C / (robustness * robustness).max(0.04);
        let parseval = (t2 as f32) * 0.25;
        let inv_coord_scale = 1.0 / coord_scale;

        let mut ref_fft = Vec::with_capacity(planes);
        let mut acc_fft = Vec::with_capacity(planes);
        let mut acc_wt = Vec::with_capacity(planes);
        let mut ref_tile_var = Vec::with_capacity(planes);

        for (&color, src) in plane_colors.iter().zip(ref_planes) {
            let mut p_ref = vec![C32::new(0.0, 0.0); n_tiles * t2];
            let mut p_acc = vec![C32::new(0.0, 0.0); n_tiles * t2];
            let mut p_var = vec![0.0f32; n_tiles];
            for tidx in 0..n_tiles {
                let ty = tidx / tiles_x;
                let tx = tidx % tiles_x;
                let ox = tx * step;
                let oy = ty * step;
                let ref_tile = &mut p_ref[tidx * t2..(tidx + 1) * t2];
                let mut mean_pos = 0.0f64;
                for dy in 0..t {
                    let sy = (oy + dy).min(ph - 1);
                    for dx in 0..t {
                        let sx = (ox + dx).min(pw - 1);
                        let v = src[sy * pw + sx];
                        let vf = if v.is_finite() { v } else { 0.0 };
                        mean_pos += f64::from(vf.max(0.0));
                        ref_tile[dy * t + dx] = C32::new(vf * sqrt_win[dy * t + dx], 0.0);
                    }
                }
                reference_fft2d_in_place(ref_tile, t, &fft_fwd, &mut fwd_scratch);
                let acc_tile = &mut p_acc[tidx * t2..(tidx + 1) * t2];
                for (dst, &c) in acc_tile.iter_mut().zip(ref_tile.iter()) {
                    *dst = c * w0;
                }
                let tile_mean = (mean_pos / t2 as f64) as f32;
                p_var[tidx] = ref_noise.variance(color, tile_mean).max(Noise::READ_FLOOR);
            }
            ref_fft.push(p_ref);
            acc_fft.push(p_acc);
            acc_wt.push(vec![w0; n_tiles]);
            ref_tile_var.push(p_var);
        }

        let mut buf = vec![C32::new(0.0, 0.0); t2];
        for alt in alts {
            if alt.frame_weight <= 0.0 || alt.planes.len() != planes {
                continue;
            }
            let e = alt.exposure.max(1e-6) as f32;
            let inv_e = 1.0 / e;
            let inv_e2 = inv_e * inv_e;
            let e2_ref_var = e * e * ref_mid_var;
            let global = &alt.alignment.global;
            let tile_flow = alt.alignment.tile_flow.as_ref();
            let identity_fast = alt.alignment.corner_motion < 1e-4 && tile_flow.is_none();

            for (p, alt_src) in alt.planes.iter().enumerate().take(planes) {
                let color = plane_colors[p];
                let (off_x, off_y) = plane_offsets[p];
                let ref_src = &ref_planes[p];
                let pair_diff_var =
                    estimate_pair_diff_var(ref_src, alt_src, pw, ph, e, identity_fast, global);

                for tidx in 0..n_tiles {
                    let ty = tidx / tiles_x;
                    let tx = tidx % tiles_x;
                    let ox = tx * step;
                    let oy = ty * step;

                    let (dx_p, dy_p) = if identity_fast {
                        (0.0f64, 0.0f64)
                    } else {
                        let cx_p = ox as f64 + (t as f64 - 1.0) * 0.5;
                        let cy_p = oy as f64 + (t as f64 - 1.0) * 0.5;
                        let rx = coord_scale * cx_p + off_x;
                        let ry = coord_scale * cy_p + off_y;
                        let (qx, qy) = if let Some(tf) = tile_flow {
                            tf.map_raw(global, rx, ry)
                        } else {
                            global.apply(rx, ry)
                        };
                        let ax_p = (qx - off_x) * inv_coord_scale;
                        let ay_p = (qy - off_y) * inv_coord_scale;
                        (ax_p - cx_p, ay_p - cy_p)
                    };

                    let use_nearest = dx_p.fract().abs().min(1.0 - dx_p.fract().abs()) < 0.03
                        && dy_p.fract().abs().min(1.0 - dy_p.fract().abs()) < 0.03;
                    let idx_x = dx_p.round() as isize;
                    let idx_y = dy_p.round() as isize;

                    let mut mean_alt_pos = 0.0f64;
                    let mut out_of_bounds = 0usize;
                    let mut alt_clipped_cnt = 0usize;
                    let mut ref_clipped_cnt = 0usize;

                    for dy in 0..t {
                        let rsy = (oy + dy).min(ph - 1);
                        let fy = oy as f64 + dy as f64 + dy_p;
                        for dx in 0..t {
                            let rsx = (ox + dx).min(pw - 1);
                            let r_val = ref_src[rsy * pw + rsx];
                            let r_clip = !r_val.is_finite() || r_val >= CLIP;
                            if r_clip {
                                ref_clipped_cnt += 1;
                            }
                            let fx = ox as f64 + dx as f64 + dx_p;
                            let in_bounds = fx >= 0.0
                                && fy >= 0.0
                                && fx <= (pw - 1) as f64
                                && fy <= (ph - 1) as f64;
                            let sample_raw = if !in_bounds {
                                out_of_bounds += 1;
                                r_val * e
                            } else if use_nearest {
                                let sx = (ox as isize + dx as isize + idx_x)
                                    .clamp(0, pw as isize - 1)
                                    as usize;
                                let sy = (oy as isize + dy as isize + idx_y)
                                    .clamp(0, ph as isize - 1)
                                    as usize;
                                alt_src[sy * pw + sx]
                            } else {
                                sample_plane_bilinear(alt_src, pw, ph, fx, fy)
                            };
                            let a_clip = !sample_raw.is_finite() || sample_raw >= CLIP;
                            if a_clip {
                                alt_clipped_cnt += 1;
                            }
                            let scaled = if a_clip && !r_clip {
                                r_val
                            } else if sample_raw.is_finite() {
                                sample_raw * inv_e
                            } else {
                                r_val
                            };
                            mean_alt_pos += f64::from(sample_raw.max(0.0));
                            buf[dy * t + dx] = C32::new(scaled * sqrt_win[dy * t + dx], 0.0);
                        }
                    }

                    if out_of_bounds > t2 / 4 {
                        continue;
                    }
                    if extend_dr && alt_clipped_cnt > t2 / 3 && ref_clipped_cnt == 0 {
                        continue;
                    }

                    reference_fft2d_in_place(&mut buf, t, &fft_fwd, &mut fwd_scratch);

                    let mean_alt = (mean_alt_pos / t2 as f64) as f32;
                    let var_alt_ref =
                        alt.noise.variance(color, mean_alt).max(Noise::READ_FLOOR) * inv_e2;
                    let var_ref = ref_tile_var[p][tidx];
                    let noise_pow = (var_ref + var_alt_ref).max(pair_diff_var) * parseval;
                    let c_noise = wiener_c * noise_pow;

                    let ref_clipped_hdr =
                        extend_dr && ref_clipped_cnt > t2 / 8 && alt_clipped_cnt == 0 && e < 1.0;

                    let w_tile = if extend_dr {
                        let var_s = alt.noise.variance(color, mean_alt).max(Noise::READ_FLOOR);
                        alt.frame_weight * (e2_ref_var / var_s).clamp(1e-3, 1e3)
                    } else {
                        alt.frame_weight
                    };

                    let ref_spec = &ref_fft[p][tidx * t2..(tidx + 1) * t2];
                    let acc_tile = &mut acc_fft[p][tidx * t2..(tidx + 1) * t2];
                    if ref_clipped_hdr {
                        for (dst, &tz) in acc_tile.iter_mut().zip(buf.iter()) {
                            *dst = tz * w_tile;
                        }
                        acc_wt[p][tidx] = w_tile;
                    } else {
                        for ((dst, &t0), &tz) in acc_tile.iter_mut().zip(ref_spec).zip(buf.iter()) {
                            let diff = t0 - tz;
                            let d2 = diff.norm_sqr();
                            let a_w = d2 / (d2 + c_noise).max(1e-20);
                            let merged = tz + diff * a_w;
                            *dst += merged * w_tile;
                        }
                        acc_wt[p][tidx] += w_tile;
                    }
                }
            }
        }

        let inv_t2 = 1.0 / t2 as f32;
        let mut out_planes = Vec::with_capacity(planes);
        for (acc_p, wts_p) in acc_fft.iter().zip(&acc_wt) {
            let mut spatial_tiles = vec![0.0f32; n_tiles * t2];
            for tidx in 0..n_tiles {
                let wt = wts_p[tidx].max(1e-12);
                let inv_scale = inv_t2 / wt;
                let src = &acc_p[tidx * t2..(tidx + 1) * t2];
                for (dst, &c) in buf.iter_mut().zip(src) {
                    *dst = c * inv_scale;
                }
                reference_fft2d_in_place(&mut buf, t, &fft_inv, &mut inv_scratch);
                let tile_out = &mut spatial_tiles[tidx * t2..(tidx + 1) * t2];
                for ((out_px, c), &sw) in tile_out.iter_mut().zip(buf.iter()).zip(&sqrt_win) {
                    *out_px = c.re * sw;
                }
            }

            let mut sum = vec![0.0f32; pw * ph];
            let mut wsum = vec![0.0f32; pw * ph];
            for ty in 0..tiles_y {
                let oy = ty * step;
                let y_lim = t.min(ph.saturating_sub(oy));
                for tx in 0..tiles_x {
                    let ox = tx * step;
                    let x_lim = t.min(pw.saturating_sub(ox));
                    let tile_px = &spatial_tiles[(ty * tiles_x + tx) * t2..];
                    for dy in 0..y_lim {
                        let dst_row = (oy + dy) * pw + ox;
                        let src_row = dy * t;
                        for dx in 0..x_lim {
                            sum[dst_row + dx] += tile_px[src_row + dx];
                            let w = sqrt_win[src_row + dx];
                            wsum[dst_row + dx] += w * w;
                        }
                    }
                }
            }
            for (v, &w) in sum.iter_mut().zip(&wsum) {
                if w > 1e-6 {
                    *v /= w;
                }
            }
            out_planes.push(sum);
        }
        out_planes
    }

    #[test]
    fn fft2d_transposed_round_trips_impulse_and_random_tile() {
        let mut planner = FftPlanner::<f32>::new();
        for t in [8usize, 16, 32] {
            let fft_fwd = planner.plan_fft_forward(t);
            let fft_inv = planner.plan_fft_inverse(t);
            let scratch_len = fft_fwd
                .get_inplace_scratch_len()
                .max(fft_inv.get_inplace_scratch_len());
            let mut scratch = vec![C32::new(0.0, 0.0); scratch_len];
            let inv_t2 = 1.0 / (t * t) as f32;

            // Off-center impulse and non-symmetric pseudo-random tile.
            let mut impulse = vec![C32::new(0.0, 0.0); t * t];
            impulse[5 * t + 3] = C32::new(1.0, 0.0);

            let mut state = 0x5EED_CAFE_1234_5678u64;
            let mut random_tile = Vec::with_capacity(t * t);
            for _ in 0..(t * t) {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let u = ((state >> 40) as f32) / ((1u32 << 24) as f32);
                random_tile.push(C32::new(u * 2.0 - 0.5, 0.0));
            }

            for orig in [impulse, random_tile] {
                let mut fast = orig.clone();
                let mut full = orig.clone();
                fft2d_fwd_transposed(&mut fast, t, &fft_fwd, &mut scratch);
                reference_fft2d_in_place(&mut full, t, &fft_fwd, &mut scratch);

                // Forward transposed spectrum must match transpose of full 2-D DFT.
                for y in 0..t {
                    for x in 0..t {
                        let diff = (fast[x * t + y] - full[y * t + x]).norm();
                        assert!(diff < 1e-4, "t={t} ({x},{y}) forward transpose diff {diff}");
                    }
                }

                // Inverse from transposed spectrum must recover the exact spatial tile.
                fft2d_inv_from_transposed(&mut fast, t, &fft_inv, &mut scratch);
                for (i, (&got, &want)) in fast.iter().zip(&orig).enumerate() {
                    let err = (got * inv_t2 - want).norm();
                    assert!(err < 1e-5, "t={t} idx={i} round-trip error {err}");
                }
            }
        }
    }

    #[test]
    fn border_overlap_add_matches_constant_plane_on_odd_size() {
        let (pw, ph) = (67usize, 53usize);
        let values = [0.37f32, -0.012, 0.81];
        let ref_planes: Vec<Vec<f32>> = values.iter().map(|&v| vec![v; pw * ph]).collect();
        let noise = NoiseModel {
            a: [2e-5; 3],
            b: [1e-5; 3],
        };

        // Reference-only pass verifies window overlap-add unity across interior and borders.
        let acc_ref = TileWienerAccumulator::new(
            pw,
            ph,
            ref_planes.clone(),
            vec![0, 1, 2],
            1.0,
            vec![(0.0, 0.0); 3],
            16,
            &noise,
            1.0,
            1.0,
        );
        let out_ref = acc_ref.finish();
        for (p, &val) in values.iter().enumerate() {
            let max_err = out_ref[p]
                .iter()
                .map(|&v| (v - val).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_err < 5e-6,
                "plane {p} reference constant max error {max_err}"
            );
        }

        // Shifted multi-frame pass with exposure scaling preserves the constant plane identically.
        let mut acc = TileWienerAccumulator::new(
            pw,
            ph,
            ref_planes,
            vec![0, 1, 2],
            1.0,
            vec![(0.0, 0.0); 3],
            16,
            &noise,
            1.0,
            1.0,
        );
        let alt_planes: Vec<Vec<f32>> = values.iter().map(|&v| vec![v * 0.5; pw * ph]).collect();
        let alignment = FrameAlignment {
            global: Transform::translation(1.35, -0.72),
            tile_flow: None,
            corner_motion: 1.53,
            residual: 0.001,
            accepted: true,
        };
        acc.add_alternate(&alt_planes, &alignment, 0.5, 1.0, &noise, true);
        let out = acc.finish();
        for (p, &val) in values.iter().enumerate() {
            let max_err = out[p]
                .iter()
                .map(|&v| (v - val).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_err < 2e-5,
                "plane {p} shifted constant max error {max_err}"
            );
        }
    }

    #[test]
    fn shifted_odd_size_extend_dr_matches_reference_implementation() {
        let (pw, ph) = (67usize, 53usize);
        let scene = |p: usize, x: f64, y: f64| -> f32 {
            // Clipped highlight patch spanning multiple interior tiles.
            if (26.0..42.0).contains(&x) && (18.0..34.0).contains(&y) {
                return 1.08;
            }
            let phase = p as f64 * 0.7;
            let v = 0.24
                + 0.18 * (x * 0.19 + phase).sin() * (y * 0.17 - phase).cos()
                + 0.11 * (x * 0.31 - y * 0.23 + phase).cos()
                - 0.08 * (x * 0.07 + y * 0.13).sin();
            v as f32
        };

        let mut ref_planes = vec![vec![0.0f32; pw * ph]; 3];
        for (p, plane) in ref_planes.iter_mut().enumerate() {
            for y in 0..ph {
                for x in 0..pw {
                    plane[y * pw + x] = scene(p, x as f64, y as f64);
                }
            }
        }

        let make_alt = |dx: f64, dy: f64, exposure: f64, seed: u64| -> Vec<Vec<f32>> {
            let mut state = seed;
            let mut planes = vec![vec![0.0f32; pw * ph]; 3];
            for (p, plane) in planes.iter_mut().enumerate() {
                for y in 0..ph {
                    for x in 0..pw {
                        state = state
                            .wrapping_mul(6_364_136_223_846_793_005)
                            .wrapping_add(1_442_695_040_888_963_407);
                        let n = (((state >> 40) as f32) / ((1u32 << 24) as f32) - 0.5) * 0.006;
                        // Sample at (x - dx, y - dy) so mapping ref (x, y) -> alt (x + dx, y + dy)
                        // recovers the scene.
                        let base = scene(p, x as f64 - dx, y as f64 - dy);
                        plane[y * pw + x] = base * exposure as f32 + n;
                    }
                }
            }
            planes
        };

        // Frame 1: sub-pixel shift (exercises hoisted bilinear interior + border fallback).
        let alt1 = make_alt(1.35, -0.72, 1.0, 0x1111_2222_3333_4444);
        let align1 = FrameAlignment {
            global: Transform::translation(1.35, -0.72),
            tile_flow: None,
            corner_motion: 1.53,
            residual: 0.002,
            accepted: true,
        };

        // Frame 2: near-integer shift and darker HDR exposure (exercises nearest interior +
        // border fallback + ref_clipped_hdr highlight override).
        let alt2 = make_alt(-2.01, 1.01, 0.5, 0x5555_6666_7777_8888);
        let align2 = FrameAlignment {
            global: Transform::translation(-2.01, 1.01),
            tile_flow: None,
            corner_motion: 2.25,
            residual: 0.002,
            accepted: true,
        };

        // Frame 3: local tile flow and brighter HDR exposure (exercises alt highlight clipping).
        let alt3 = make_alt(0.65, 0.42, 2.0, 0x9999_AAAA_BBBB_CCCC);
        let align3 = FrameAlignment {
            global: Transform::translation(0.5, 0.35),
            tile_flow: Some(TileFlowField {
                flow: vec![[0.15, 0.07]; 4 * 3],
                confidence: vec![1.0; 4 * 3],
                gw: 4,
                gh: 3,
                origin_x: 8.0,
                origin_y: 8.0,
                step: 16.0,
            }),
            corner_motion: 0.77,
            residual: 0.003,
            accepted: true,
        };

        let ref_noise = NoiseModel {
            a: [2e-5; 3],
            b: [1.5e-5; 3],
        };
        let alt_noise_dark = NoiseModel {
            a: [2e-5; 3],
            b: [1.5e-5; 3],
        };
        let alt_noise_bright = NoiseModel {
            a: [4e-5; 3],
            b: [3.0e-5; 3],
        };

        let mut acc = TileWienerAccumulator::new(
            pw,
            ph,
            ref_planes.clone(),
            vec![0, 1, 2],
            1.0,
            vec![(0.0, 0.0); 3],
            16,
            &ref_noise,
            1.0,
            1.0,
        );
        acc.add_alternate(&alt1, &align1, 1.0, 1.0, &ref_noise, true);
        acc.add_alternate(&alt2, &align2, 0.5, 0.85, &alt_noise_dark, true);
        acc.add_alternate(&alt3, &align3, 2.0, 0.9, &alt_noise_bright, true);
        let got = acc.finish();

        let expected = reference_tile_wiener(
            pw,
            ph,
            &ref_planes,
            &[0, 1, 2],
            1.0,
            &[(0.0, 0.0); 3],
            16,
            &ref_noise,
            1.0,
            1.0,
            true,
            &[
                ReferenceAlt {
                    planes: &alt1,
                    alignment: &align1,
                    exposure: 1.0,
                    frame_weight: 1.0,
                    noise: &ref_noise,
                },
                ReferenceAlt {
                    planes: &alt2,
                    alignment: &align2,
                    exposure: 0.5,
                    frame_weight: 0.85,
                    noise: &alt_noise_dark,
                },
                ReferenceAlt {
                    planes: &alt3,
                    alignment: &align3,
                    exposure: 2.0,
                    frame_weight: 0.9,
                    noise: &alt_noise_bright,
                },
            ],
        );

        assert_eq!(got.len(), expected.len());
        for (p, (g_plane, e_plane)) in got.iter().zip(&expected).enumerate() {
            assert_eq!(g_plane.len(), e_plane.len());
            let mut max_err = 0.0f32;
            for (&g, &e) in g_plane.iter().zip(e_plane) {
                max_err = max_err.max((g - e).abs());
            }
            assert!(
                max_err < 1e-5,
                "plane {p} parity mismatch vs reference: max_err={max_err}"
            );
        }
    }

    #[test]
    fn split_and_join_rgb_planes_round_trip_odd_size() {
        let (w, h) = (67usize, 53usize);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for i in 0..(w * h) {
            let f = i as f32 * 0.001 - 0.25;
            rgb.push(f);
            rgb.push(f * 0.5 + 0.1);
            rgb.push(-f * 0.25 + 0.3);
        }
        let planes = split_rgb_planes(&rgb, w, h);
        assert_eq!(planes.len(), 3);
        assert_eq!(planes[0].len(), w * h);
        let joined = join_rgb_planes(&planes, w, h);
        assert_eq!(joined.width, w);
        assert_eq!(joined.height, h);
        assert_eq!(joined.data, rgb);
    }
}
