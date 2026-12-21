//! Stage 4 Backend C: linear-space temporal fusion modes (`Mean`,
//! `RemoveMovers`, and `Max`).
//!
//! All modes operate in signed camera sensor units (never clamping negative
//! read noise to zero before fusing) and work uniformly on:
//! - Single-channel signed CFA mosaics (`channels = 1`, when
//!   `AlignmentMode::None` — demosaiced once after stacking), or
//! - Interleaved 3-channel camera RGB (`channels = 3`, when aligned via
//!   `AlignmentMode::Global` or linear inputs).
//!
//! Memory discipline:
//! - `Mean` and `Max` stream in `O(1)` frames of RAM.
//! - `RemoveMovers` (`Median` and Winsorized sigma-clipped mean) processes in
//!   horizontal strips bounded by a configurable memory budget (default
//!   [`crate::merge::ghost::BUDGET`] = 512 MiB).

use rayon::prelude::*;

use super::MoverMethod;
use crate::error::Result;
use crate::merge::{self, CLIP, Noise, ghost};

/// Metadata for one frame participating in temporal fusion.
#[derive(Debug, Clone, Copy)]
pub struct TemporalFrameMeta {
    /// Exposure relative to the reference frame (`1.0` for reference).
    pub exposure: f64,
    /// Sensor noise in this frame's own units.
    pub noise: Noise,
    /// Frame-level Lucky Imaging multiplier (`1.0` when disabled; `0.0` drops
    /// the frame).
    pub weight: f32,
    /// When true (HDR bracket), weight samples by inverse variance evaluated
    /// at an exposure-scaled prior rather than uniform temporal weighting.
    /// When false (Virtual ND / uniform burst), frames receive uniform
    /// exposure-independent weights (`weight / noise.read_rel`), preventing
    /// both dark-noise bias and suppression of bright moving trails/foam.
    pub extend_dr: bool,
}

/// One frame's pixel buffer and metadata for streaming `Mean` / `Max` fusion.
pub struct TemporalFrame<'a> {
    /// `width * height * channels` signed samples in the frame's own sensor units.
    pub data: &'a [f32],
    /// `width * height` clip / out-of-bounds mask (`true` = ignore sample).
    pub mask: &'a [bool],
    pub meta: TemporalFrameMeta,
    /// Optional binned sharpness map for per-tile Lucky Imaging modulation
    /// (`tile_width * tile_height`).
    pub tile_weights: Option<(&'a [f32], usize, usize, usize)>,
}

/// Build a per-photosite clip mask for a single-channel CFA mosaic (without
/// demosaic dilation, since CFA stacking has not demosaiced yet).
pub fn cfa_clip_mask(samples: &[f32]) -> Vec<bool> {
    samples
        .par_iter()
        .map(|&v| !v.is_finite() || v >= CLIP)
        .collect()
}

/// Streaming `O(1)` inverse-variance weighted mean accumulator (Virtual ND,
/// low-light tripod stacking, and HDR mean).
///
/// Works for both `channels = 1` (signed CFA mosaic) and `channels = 3`
/// (signed camera RGB).
pub struct MeanAccumulator {
    pub width: usize,
    pub height: usize,
    pub channels: usize,
    sum: Vec<f32>,
    weight: Vec<f32>,
    frames: Vec<(f64, Noise, f32)>,
}

impl MeanAccumulator {
    pub fn new(width: usize, height: usize, channels: usize) -> Self {
        assert!(channels == 1 || channels == 3);
        Self {
            width,
            height,
            channels,
            sum: vec![0.0; width * height * channels],
            weight: vec![0.0; width * height],
            frames: Vec::new(),
        }
    }

    pub fn bytes(&self) -> usize {
        (self.sum.len() + self.weight.len()) * std::mem::size_of::<f32>()
    }

    pub fn frames(&self) -> &[(f64, Noise, f32)] {
        &self.frames
    }

    /// Add one frame to the running weighted sums.
    pub fn add(&mut self, frame: &TemporalFrame<'_>) {
        if frame.meta.weight <= 0.0 {
            return;
        }
        let w = self.width;
        let ch = self.channels;
        assert_eq!(frame.data.len(), w * self.height * ch);
        assert_eq!(frame.mask.len(), w * self.height);
        let e = frame.meta.exposure;
        let noise = frame.meta.noise;
        let f_wt = frame.meta.weight;
        let tile = frame.tile_weights;

        self.sum
            .par_chunks_mut(w * ch)
            .zip(self.weight.par_chunks_mut(w))
            .zip(frame.data.par_chunks(w * ch))
            .zip(frame.mask.par_chunks(w))
            .enumerate()
            .for_each(|(y, (((sum, weight), data), mask))| {
                for x in 0..w {
                    if mask[x] || weight[x] < 0.0 {
                        continue;
                    }
                    let px = &data[x * ch..(x + 1) * ch];
                    if !px.iter().all(|v| v.is_finite()) {
                        continue;
                    }
                    let mut wt = if frame.meta.extend_dr {
                        // In HDR mode, evaluate variance at a brightness-stable
                        // floor so negative read-noise fluctuations do not earn
                        // higher weight than positive fluctuations.
                        let est = if ch == 3 {
                            merge::luma(px).max(0.0)
                        } else {
                            px[0].max(0.0)
                        };
                        // Quantize/floor dark region below 4*read_sigma to 0 so
                        // zero-mean dark read noise receives symmetric weights.
                        let read_floor = 4.0 * noise.read.max(Noise::READ_FLOOR).sqrt();
                        let level = if est < read_floor { 0.0 } else { est };
                        (e * e / f64::from(noise.variance(level))) as f32 * f_wt
                    } else {
                        // Uniform burst / Virtual ND: equal physical photon
                        // integration per frame (scaled only by frame weight
                        // and relative noise variance at mid-grey for ISO diffs).
                        let inv_iso = 1.0 / f64::from(noise.variance(0.18));
                        (e * e * inv_iso) as f32 * f_wt
                    };
                    if let Some((tmap, tw, th, bin)) = tile {
                        let tx = (x / bin).min(tw - 1);
                        let ty = (y / bin).min(th - 1);
                        wt *= tmap[ty * tw + tx].max(1e-3);
                    }
                    if wt <= 0.0 || !wt.is_finite() {
                        continue;
                    }
                    for c in 0..ch {
                        sum[x * ch + c] += wt * (f64::from(px[c]) / e) as f32;
                    }
                    weight[x] += wt;
                }
            });
        self.frames.push((e, noise, f_wt));
    }

    /// Fill pixels that every frame clipped with `darkest`'s scaled values.
    pub fn fill_clipped(&mut self, darkest: &TemporalFrame<'_>) -> usize {
        let w = self.width;
        let ch = self.channels;
        let e = darkest.meta.exposure;
        self.sum
            .par_chunks_mut(w * ch)
            .zip(self.weight.par_chunks_mut(w))
            .zip(darkest.data.par_chunks(w * ch))
            .map(|((sum, weight), data)| {
                let mut set = 0;
                for x in 0..w {
                    if weight[x] != 0.0 {
                        continue;
                    }
                    for c in 0..ch {
                        let v = data[x * ch + c];
                        sum[x * ch + c] = if v.is_finite() {
                            (f64::from(v) / e) as f32
                        } else {
                            0.0
                        };
                    }
                    weight[x] = -1.0;
                    set += 1;
                }
                set
            })
            .sum()
    }

    /// Finalize into a signed `width * height * channels` linear buffer.
    pub fn finish(self) -> Vec<f32> {
        let Self {
            channels: ch,
            mut sum,
            weight,
            ..
        } = self;
        sum.par_chunks_mut(ch).zip(&weight).for_each(|(p, &wt)| {
            if wt > 0.0 {
                for v in p.iter_mut() {
                    *v /= wt;
                }
            } else if wt == 0.0 {
                p.fill(0.0);
            }
        });
        sum
    }
}

/// Streaming `O(1)` linear-space peak radiance accumulator with a 3x3
/// spatial outlier / hot-pixel guard (fireworks, light painting, star trails).
pub struct MaxAccumulator {
    pub width: usize,
    pub height: usize,
    pub channels: usize,
    best: Vec<f32>,
    has: Vec<bool>,
}

impl MaxAccumulator {
    pub fn new(width: usize, height: usize, channels: usize) -> Self {
        assert!(channels == 1 || channels == 3);
        Self {
            width,
            height,
            channels,
            best: vec![f32::NEG_INFINITY; width * height * channels],
            has: vec![false; width * height],
        }
    }

    /// Add one frame, keeping the peak linear radiance at every pixel while
    /// rejecting isolated single-pixel hot-pixel spikes via a 3x3 neighborhood
    /// consistency guard.
    pub fn add(&mut self, frame: &TemporalFrame<'_>) {
        if frame.meta.weight <= 0.0 {
            return;
        }
        let (w, h, ch) = (self.width, self.height, self.channels);
        assert_eq!(frame.data.len(), w * h * ch);
        assert_eq!(frame.mask.len(), w * h);
        let e = frame.meta.exposure as f32;
        let noise = frame.meta.noise;
        // For a 2x2 Bayer mosaic, same-color neighbors sit at stride 2; for
        // RGB they sit at stride 1.
        let step: isize = if ch == 1 { 2 } else { 1 };
        let data = frame.data;
        let mask = frame.mask;

        self.best
            .par_chunks_mut(w * ch)
            .zip(self.has.par_chunks_mut(w))
            .enumerate()
            .for_each(|(y, (best_row, has_row))| {
                for x in 0..w {
                    let i = y * w + x;
                    let px = &data[i * ch..(i + 1) * ch];
                    if !px.iter().all(|v| v.is_finite()) {
                        continue;
                    }
                    // For Peak Light, clipped samples in a brighter frame are
                    // skipped ONLY if we already have an unclipped sample; an
                    // unclipped darker frame can exceed 1.0 after dividing by e.
                    if mask[i] && has_row[x] {
                        continue;
                    }

                    // 3x3 neighborhood hot-pixel guard: find the brightest
                    // neighbor in the 3x3 ring. A real light trail, firework,
                    // or lens-sampled star lights adjacent pixels; an isolated
                    // sensor defect or cosmic ray does not.
                    let mut is_impulse = false;
                    for c in 0..ch {
                        let v = px[c];
                        let mut nb_max = f32::NEG_INFINITY;
                        let mut nb_count = 0u32;
                        for dy in [-step, 0, step] {
                            let ny = y as isize + dy;
                            if ny < 0 || ny >= h as isize {
                                continue;
                            }
                            for dx in [-step, 0, step] {
                                if dx == 0 && dy == 0 {
                                    continue;
                                }
                                let nx = x as isize + dx;
                                if nx < 0 || nx >= w as isize {
                                    continue;
                                }
                                let nv = data[(ny as usize * w + nx as usize) * ch + c];
                                if nv.is_finite() {
                                    nb_max = nb_max.max(nv);
                                    nb_count += 1;
                                }
                            }
                        }
                        if nb_count >= 4 {
                            let sigma = noise.variance(nb_max.max(0.0)).sqrt();
                            // Reject only dramatic single-pixel positive spikes.
                            if v > nb_max + (6.0 * sigma).max(0.03)
                                && v > nb_max.max(0.0) * 1.8 + 0.03
                            {
                                is_impulse = true;
                                break;
                            }
                        }
                    }
                    if is_impulse {
                        continue;
                    }

                    if !has_row[x] {
                        for c in 0..ch {
                            best_row[x * ch + c] = px[c] / e;
                        }
                        has_row[x] = true;
                    } else {
                        // Compare by luminance so color channels stay paired
                        // from the same peak frame (avoids chromatic mixing of
                        // two different movers/trails at the same pixel).
                        let cand_l = if ch == 3 {
                            merge::luma(px) / e
                        } else {
                            px[0] / e
                        };
                        let cur_l = if ch == 3 {
                            merge::luma(&best_row[x * ch..x * ch + 3])
                        } else {
                            best_row[x]
                        };
                        if cand_l > cur_l {
                            for c in 0..ch {
                                best_row[x * ch + c] = px[c] / e;
                            }
                        }
                    }
                }
            });
    }

    pub fn finish(self) -> Vec<f32> {
        let ch = self.channels;
        let mut out = self.best;
        out.par_chunks_mut(ch).zip(&self.has).for_each(|(p, &ok)| {
            if !ok {
                p.fill(0.0);
            }
        });
        out
    }
}

/// Strip-based `RemoveMovers` fusion (`Median` or iterative Winsorized
/// sigma-clipped mean), strictly bounded by `budget_bytes` (default
/// [`ghost::BUDGET`] = 512 MiB).
///
/// `read_strip(frame_idx, y0, y1)` supplies the `(samples, mask)` slices for
/// rows `y0..y1` of frame `frame_idx`. Because this never locks to a
/// reference frame, movers present in frame 0 (or the reference frame) are
/// cleanly removed alongside movers in any other frame.
pub fn fuse_remove_movers_strips<F>(
    width: usize,
    height: usize,
    channels: usize,
    frames: &[TemporalFrameMeta],
    method: MoverMethod,
    budget_bytes: usize,
    mut read_strip: F,
) -> Result<Vec<f32>>
where
    F: FnMut(usize, usize, usize) -> Result<(Vec<f32>, Vec<bool>)>,
{
    assert!(channels == 1 || channels == 3);
    let n = frames.len();
    assert!(n > 0);
    let budget = budget_bytes.max(1 << 20);
    // Bytes per row across all N frames (f32 samples + 1-byte mask).
    let bytes_per_row = n
        .saturating_mul(width)
        .saturating_mul(channels * std::mem::size_of::<f32>() + 1)
        .max(1);
    let strip_rows = (budget / bytes_per_row).clamp(16, height.max(1));

    let darkest = (0..n)
        .min_by(|&a, &b| frames[a].exposure.total_cmp(&frames[b].exposure))
        .unwrap_or(0);

    let mut out = vec![0.0f32; width * height * channels];
    let mut y0 = 0;
    while y0 < height {
        let y1 = (y0 + strip_rows).min(height);
        let sh = y1 - y0;
        let mut strips_data: Vec<Vec<f32>> = Vec::with_capacity(n);
        let mut strips_mask: Vec<Vec<bool>> = Vec::with_capacity(n);
        for k in 0..n {
            let (d, m) = read_strip(k, y0, y1)?;
            assert_eq!(d.len(), width * sh * channels);
            assert_eq!(m.len(), width * sh);
            strips_data.push(d);
            strips_mask.push(m);
        }

        let out_strip = &mut out[y0 * width * channels..y1 * width * channels];
        out_strip
            .par_chunks_mut(width * channels)
            .enumerate()
            .for_each(|(sy, row_out)| {
                let mut vals = Vec::with_capacity(n);
                let mut wts = Vec::with_capacity(n);
                let mut sigmas = Vec::with_capacity(n);
                for x in 0..width {
                    let pix = sy * width + x;
                    for c in 0..channels {
                        vals.clear();
                        wts.clear();
                        sigmas.clear();
                        for k in 0..n {
                            let meta = frames[k];
                            if meta.weight <= 0.0 || strips_mask[k][pix] {
                                continue;
                            }
                            let raw_v = strips_data[k][pix * channels + c];
                            if !raw_v.is_finite() {
                                continue;
                            }
                            let e = meta.exposure as f32;
                            // Symmetric noise floor in deep shadows (< 4 read
                            // sigma) so negative read-noise samples never get
                            // higher weights than positive ones.
                            let read_sigma = meta.noise.read.max(Noise::READ_FLOOR).sqrt();
                            let level = if raw_v < 4.0 * read_sigma { 0.0 } else { raw_v };
                            let var_frame = meta.noise.variance(level);
                            let var_ref = var_frame / (e * e);
                            vals.push(raw_v / e);
                            wts.push((1.0 / var_ref) * meta.weight);
                            sigmas.push(var_ref.sqrt());
                        }
                        row_out[x * channels + c] = if vals.is_empty() {
                            // All frames clipped: fall back to darkest frame.
                            let dv = strips_data[darkest][pix * channels + c];
                            if dv.is_finite() {
                                dv / frames[darkest].exposure as f32
                            } else {
                                0.0
                            }
                        } else {
                            fuse_pixel_movers(&vals, &wts, &sigmas, method)
                        };
                    }
                }
            });

        y0 = y1;
    }
    Ok(out)
}

/// Robust statistical fusion at a single pixel/channel across `vals`.
fn fuse_pixel_movers(vals: &[f32], wts: &[f32], sigmas: &[f32], method: MoverMethod) -> f32 {
    let m = vals.len();
    if m == 1 {
        return vals[0];
    }
    if m == 2 {
        let wsum = wts[0] + wts[1];
        return if wsum > 0.0 {
            (vals[0] * wts[0] + vals[1] * wts[1]) / wsum
        } else {
            0.5 * (vals[0] + vals[1])
        };
    }

    let mut sorted = vals.to_vec();
    sorted.sort_unstable_by(f32::total_cmp);
    let med = if m % 2 == 1 {
        sorted[m / 2]
    } else {
        0.5 * (sorted[m / 2 - 1] + sorted[m / 2])
    };

    let MoverMethod::SigmaClip { sigma_tenths } = method else {
        return med;
    };

    // Iterative Winsorized sigma-clipped mean (clean-room Huber 1981).
    let k_sigma = f32::from(sigma_tenths) / 10.0;
    // Expected noise floor across frames so quantized flat patches never
    // collapse MAD to zero and falsely clip normal read noise.
    let mut s_sorted = sigmas.to_vec();
    s_sorted.sort_unstable_by(f32::total_cmp);
    let noise_floor = s_sorted[m / 2].max(1e-6);

    let mut active: Vec<usize> = (0..m).collect();
    let mut buf = Vec::with_capacity(m);

    for _iter in 0..5 {
        let na = active.len();
        if na <= 2 {
            break;
        }
        buf.clear();
        for &idx in &active {
            buf.push(vals[idx]);
        }
        buf.sort_unstable_by(f32::total_cmp);
        let cur_med = if na % 2 == 1 {
            buf[na / 2]
        } else {
            0.5 * (buf[na / 2 - 1] + buf[na / 2])
        };
        let mut devs: Vec<f32> = buf.iter().map(|&v| (v - cur_med).abs()).collect();
        devs.sort_unstable_by(f32::total_cmp);
        let mad = if na % 2 == 1 {
            devs[na / 2]
        } else {
            0.5 * (devs[na / 2 - 1] + devs[na / 2])
        };
        let mut s = (1.4826 * mad).max(noise_floor);
        let mut mu = cur_med;

        // Inner Winsorization loop (Huber 1.5*sigma clamp, consistency factor 1.134).
        for _w in 0..3 {
            let lo = mu - 1.5 * s;
            let hi = mu + 1.5 * s;
            let mut sum = 0.0f64;
            let mut sq = 0.0f64;
            for &v in &buf {
                let c = f64::from(v.clamp(lo, hi));
                sum += c;
                sq += c * c;
            }
            let mean = sum / na as f64;
            let var = (sq / na as f64 - mean * mean).max(0.0);
            mu = mean as f32;
            s = (1.134 * var.sqrt() as f32).max(noise_floor);
        }

        let thresh = k_sigma * s;
        let prev_len = active.len();
        active.retain(|&idx| (vals[idx] - mu).abs() <= thresh);
        if active.is_empty() {
            return med;
        }
        if active.len() == prev_len {
            break;
        }
    }

    let mut num = 0.0f64;
    let mut den = 0.0f64;
    for &idx in &active {
        let wt = f64::from(wts[idx]);
        num += wt * f64::from(vals[idx]);
        den += wt;
    }
    if den > 0.0 { (num / den) as f32 } else { med }
}

/// Default memory budget for strip-based temporal modes (matches
/// [`ghost::BUDGET`]).
pub const DEFAULT_STRIP_BUDGET: usize = ghost::BUDGET;
