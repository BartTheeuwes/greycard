//! Optional row-wise LED rolling-shutter flicker suppression.
//!
//! Electronic shutters scan sensor rows sequentially over ~10-40 ms; under
//! 100/120 Hz or PWM LED lighting this impresses a smooth horizontal banding
//! pattern `g(y) ~= 1 + A * sin(2*pi*f*y/H + phi)` whose phase shifts from
//! frame to frame across a rapid burst.
//!
//! For each alternate frame, [`estimate_row_flicker`] computes the robust
//! per-row median luminance ratio against the aligned reference over unclipped
//! midtone pixels, smooths out row-to-row noise while preserving periodic
//! banding, and returns a per-raw-row gain curve `g[y]` that
//! [`apply_row_flicker`] divides out before fusion.

use rayon::prelude::*;

use super::align::FrameAlignment;
use super::prepare::{BinnedPlane, SignedPrepared, raw_to_bin_transform};
use crate::merge::{KNEE, LOW};

/// Estimated per-raw-row flicker gain curve (`len == raw_height`).
#[derive(Debug, Clone)]
pub struct RowFlickerCurve {
    /// Multiplicative gain `g[y]` present in the frame at raw row `y`
    /// (normalized so its median is `1.0`). Dividing row `y` by `g[y]`
    /// removes the periodic banding.
    pub gain: Vec<f32>,
    /// Root-mean-square fractional banding amplitude (`rms(g - 1.0)`).
    pub rms_amplitude: f32,
}

/// Minimum RMS row-banding amplitude (0.4%) before flicker correction is
/// applied so clean frames are left untouched.
const MIN_FLICKER_RMS: f32 = 0.004;

/// Estimate periodic row-wise LED flicker of `alt_bin` relative to `ref_bin`.
///
/// Returns `None` if too few midtone rows are available or if the detected
/// banding amplitude is below [`MIN_FLICKER_RMS`].
pub fn estimate_row_flicker(
    ref_bin: &BinnedPlane,
    alt_bin: &BinnedPlane,
    alignment: &FrameAlignment,
    exposure: f64,
    raw_height: usize,
) -> Option<RowFlickerCurve> {
    let (bw, bh) = (ref_bin.width, ref_bin.height);
    if (bw, bh) != (alt_bin.width, alt_bin.height) || bh < 8 || bw < 8 || raw_height == 0 {
        return None;
    }
    let e = exposure.max(1e-6) as f32;
    let t_bin = raw_to_bin_transform(&alignment.global, ref_bin.bin);
    let min_row_samples = (bw / 16).max(6);

    // Step 1: robust per-row median ratio alt_aligned / ref over unclipped midtones.
    let row_ratios: Vec<Option<f32>> = (0..bh)
        .into_par_iter()
        .map(|by| {
            let mut vals = Vec::with_capacity(bw / 2);
            for bx in 0..bw {
                let ri = by * bw + bx;
                if ref_bin.clipped[ri] {
                    continue;
                }
                let r_lum = ref_bin.luma[ri];
                if !(r_lum > LOW && r_lum < KNEE) {
                    continue;
                }
                let (ux, uy) = t_bin.apply(bx as f64, by as f64);
                let ax = ux.round() as isize;
                let ay = uy.round() as isize;
                if ax < 0 || ay < 0 || ax >= bw as isize || ay >= bh as isize {
                    continue;
                }
                let ai = ay as usize * bw + ax as usize;
                if alt_bin.clipped[ai] {
                    continue;
                }
                let a_lum = alt_bin.luma[ai] / e;
                if !(a_lum > LOW * 0.5 && a_lum < KNEE * 1.3) {
                    continue;
                }
                let ratio = a_lum / r_lum;
                if ratio.is_finite() && (0.3..=3.0).contains(&ratio) {
                    vals.push(ratio);
                }
            }
            if vals.len() < min_row_samples {
                return None;
            }
            let mid = vals.len() / 2;
            vals.select_nth_unstable_by(mid, f32::total_cmp);
            Some(vals[mid])
        })
        .collect();

    let valid_count = row_ratios.iter().filter(|r| r.is_some()).count();
    if valid_count < bh / 3 {
        return None;
    }

    // Fill missing rows by linear interpolation from nearest valid rows.
    let mut filled = vec![1.0f32; bh];
    let mut prev: Option<(usize, f32)> = None;
    for y in 0..bh {
        if let Some(v) = row_ratios[y] {
            if let Some((py, pv)) = prev {
                let span = (y - py) as f32;
                for (offset, slot) in filled[(py + 1)..y].iter_mut().enumerate() {
                    let t = (offset + 1) as f32 / span;
                    *slot = pv + t * (v - pv);
                }
            } else {
                for slot in &mut filled[..y] {
                    *slot = v;
                }
            }
            filled[y] = v;
            prev = Some((y, v));
        }
    }
    if let Some((py, pv)) = prev {
        for slot in &mut filled[py + 1..] {
            *slot = pv;
        }
    }

    // Normalize by global median so overall exposure stays untouched.
    let mut sorted = filled.clone();
    let mid = sorted.len() / 2;
    sorted.select_nth_unstable_by(mid, f32::total_cmp);
    let global_med = sorted[mid].max(1e-4);
    let delta: Vec<f32> = filled.iter().map(|&v| v / global_med - 1.0).collect();

    // Step 2: smooth 1-D vertical Gaussian filter to remove per-row noise while
    // preserving smooth periodic rolling-shutter LED banding (1..20 cycles).
    let sigma = (bh as f32 / 90.0).clamp(1.0, 5.0);
    let smooth = gaussian_1d(&delta, sigma);

    let rms = (smooth
        .iter()
        .map(|&d| f64::from(d) * f64::from(d))
        .sum::<f64>()
        / smooth.len() as f64)
        .sqrt() as f32;
    if rms < MIN_FLICKER_RMS {
        return None;
    }

    // Step 3: upsample binned row gain curve linearly onto raw sensor rows.
    let bin = ref_bin.bin as f64;
    let half = (ref_bin.bin - 1) as f64 * 0.5;
    let gain: Vec<f32> = (0..raw_height)
        .map(|y| {
            let bf = ((y as f64 - half) / bin).clamp(0.0, (bh - 1) as f64);
            let i0 = (bf.floor() as usize).min(bh - 1);
            let i1 = (i0 + 1).min(bh - 1);
            let t = (bf - i0 as f64) as f32;
            let d = smooth[i0] * (1.0 - t) + smooth[i1] * t;
            (1.0 + d).clamp(0.4, 2.5)
        })
        .collect();

    Some(RowFlickerCurve {
        gain,
        rms_amplitude: rms,
    })
}

/// Divide out an estimated [`RowFlickerCurve`] in-place from a
/// [`SignedPrepared`] frame (preserving signed negative read noise).
pub fn apply_row_flicker(prepared: &mut SignedPrepared, curve: &RowFlickerCurve) {
    if curve.gain.len() != prepared.height {
        return;
    }
    let row_len = prepared.width * prepared.channels;
    prepared
        .samples
        .par_chunks_mut(row_len)
        .zip(&curve.gain)
        .for_each(|(row, &g)| {
            let inv = 1.0 / g.max(1e-4);
            for v in row.iter_mut() {
                *v *= inv;
            }
        });
}

fn gaussian_1d(src: &[f32], sigma: f32) -> Vec<f32> {
    let n = src.len();
    let r = (3.0 * sigma).ceil().max(1.0) as isize;
    let k: Vec<f32> = (-r..=r)
        .map(|d| (-(d as f32).powi(2) / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    let kn: Vec<f32> = k.into_iter().map(|v| v / sum).collect();

    (0..n)
        .map(|i| {
            let mut acc = 0.0f32;
            for (j, &w) in kn.iter().enumerate() {
                // Reflect-101 border handling preserves wave peaks at top/bottom edges.
                let idx = reflect_101(i as isize + j as isize - r, n);
                acc += w * src[idx];
            }
            acc
        })
        .collect()
}

fn reflect_101(i: isize, n: usize) -> usize {
    let n = n as isize;
    if n <= 1 {
        return 0;
    }
    let period = 2 * (n - 1);
    let mut j = i.rem_euclid(period);
    if j >= n {
        j = period - j;
    }
    j as usize
}
