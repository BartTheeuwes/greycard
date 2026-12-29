//! Stage 0 (signed pre-demosaic preparation) and Stage 1 (binned proxy,
//! sharpness scoring, reference selection, exposure refinement, and Lucky
//! Imaging weights).
//!
//! Critical invariant: black-level-subtracted raw samples keep their signed
//! negative read noise all the way through normalization, bad/hot-pixel
//! repair, DNG mosaic opcodes, optional lateral CA correction, and
//! signed-safe demosaicing. Clamping negatives to zero before stacking
//! rectifies zero-mean read noise into a positive shadow bias
//! (`+sigma / sqrt(2*pi)`) that produces purple/green lifted shadows.

use rayon::prelude::*;

use super::BurstOptions;
use crate::color::{self, WhitePoint};
use crate::develop::ca::{self, CaFit, CaOptions, CaStats};
use crate::develop::dual::DualContrast;
use crate::develop::highlights;
use crate::develop::noise::{self, NoiseModel};
use crate::develop::{self, DemosaicMethod, bad_pixels, hotpixels, remap};
use crate::error::{Error, Result};
use crate::merge::{self, CLIP, KNEE, LOW, MIN_SAMPLES, Measured, Noise};
use crate::opcodes::{BadPixels, GainMap, MosaicOp, OpcodeList};
use crate::raw::{BlackDeltas, CfaPattern, RawFrame, Rect, Samples, SensorLayout};
use crate::register::Transform;
use crate::sharpness;

/// A frame prepared before demosaicing with signed, unclamped sensor samples.
#[derive(Debug, Clone)]
pub struct SignedPrepared {
    /// Cropped normalized samples in camera sensor units (before white
    /// balance gains), with zero-mean negative read noise preserved.
    /// Length is `width * height * channels` (`1` for CFA/monochrome, `3` for
    /// linear RGB).
    pub samples: Vec<f32>,
    pub width: usize,
    pub height: usize,
    pub channels: usize,
    /// Active CFA pattern shifted to the crop origin; `None` for linear or
    /// monochrome frames.
    pub pattern: Option<CfaPattern>,
    /// As-shot white balance gains `[R, G, B]` (green = 1).
    pub gains: [f32; 3],
    pub white_balance: rawcolor::WhiteBalance,
    /// Per-channel Poisson-Gaussian noise model in pre-WB sensor units.
    pub noise: NoiseModel,
    pub monochrome: bool,
    pub ca_stats: Option<CaStats>,
}

impl SignedPrepared {
    /// Scalar noise summary matching [`crate::merge::Noise`].
    pub fn scalar_noise(&self) -> Noise {
        Noise::of_model(&self.noise)
    }
}

/// Prevent single-frame spatial noise estimation from exploding on frames
/// covered wall-to-wall in fine high-frequency texture (dense foliage, brick,
/// fabrics, or resolution targets with no flat 16x16 blocks).
///
/// Even tiny smartphone sensors have full-well capacities above ~2000 e- and
/// base-ISO read noise well below 2% of saturation, so capping `(a, b)` at a
/// generous ISO-scaled physical envelope leaves every real sensor untouched
/// while stopping texture-only scenes from pretending to have `sigma = 0.35`.
fn clamp_texture_inflated_noise(mut model: NoiseModel, iso: Option<u32>) -> NoiseModel {
    let iso_ratio = iso
        .filter(|&v| v > 0)
        .map_or(4.0, |v| (v as f32 / 100.0).clamp(0.5, 1024.0));
    let max_a = (6e-4 * iso_ratio).min(0.06);
    let max_b = (4e-4 * iso_ratio * iso_ratio).min(0.025);
    for c in 0..3 {
        model.a[c] = model.a[c].clamp(0.0, max_a);
        model.b[c] = model.b[c].clamp(0.0, max_b);
    }
    model
}

/// Subtract black level and divide by `(white - black)` WITHOUT clamping
/// negative values to zero.
pub fn normalize_levels_signed(frame: &RawFrame) -> Vec<f32> {
    normalize_cropped_signed(
        frame,
        Rect {
            x: 0,
            y: 0,
            width: frame.width,
            height: frame.height,
        },
    )
}

/// Subtract black level, divide by `(white - black)` WITHOUT clamping negative
/// values to zero, and crop to `crop` in a single parallel pass directly from
/// `frame.samples`.
pub fn normalize_cropped_signed(frame: &RawFrame, crop: Rect) -> Vec<f32> {
    if crop.width == 0 || crop.height == 0 || frame.channels == 0 {
        return Vec::new();
    }
    match &frame.samples {
        Samples::U16(src) => normalize_cropped_impl(frame, crop, src, f32::from),
        Samples::F32(src) => normalize_cropped_impl(frame, crop, src, |v| v),
    }
}

fn normalize_cropped_impl<T, F>(frame: &RawFrame, crop: Rect, src: &[T], to_f32: F) -> Vec<f32>
where
    T: Copy + Sync,
    F: Fn(T) -> f32 + Sync,
{
    if let Some(deltas) = &frame.levels.black_deltas {
        return normalize_cropped_deltas(frame, crop, deltas, src, to_f32);
    }
    let cpp = frame.channels;
    let full_w = frame.width;
    let (cw, ch) = (crop.width, crop.height);
    let black = &frame.levels.black;
    let white = &frame.levels.white;
    let mut out = vec![0.0f32; cw * ch * cpp];

    if cpp == 1 && black.width <= 2 && white.width <= 2 {
        out.par_chunks_mut(cw)
            .enumerate()
            .for_each(|(oy, dst_row)| {
                let sy = crop.y + oy;
                let b0 = black.at(sy, crop.x, 0);
                let inv0 = 1.0 / (white.at(sy, crop.x, 0) - b0).max(f32::EPSILON);
                let b1 = black.at(sy, crop.x + 1, 0);
                let inv1 = 1.0 / (white.at(sy, crop.x + 1, 0) - b1).max(f32::EPSILON);
                let src_row = &src[sy * full_w + crop.x..sy * full_w + crop.x + cw];
                let (dst_pairs, dst_rem) = dst_row.as_chunks_mut::<2>();
                let (src_pairs, src_rem) = src_row.as_chunks::<2>();
                for (d, s) in dst_pairs.iter_mut().zip(src_pairs) {
                    // Preserve signed negative read noise; cap above declared
                    // linear white (1.0) where sensors like Canon go non-linear.
                    d[0] = ((to_f32(s[0]) - b0) * inv0).min(1.0);
                    d[1] = ((to_f32(s[1]) - b1) * inv1).min(1.0);
                }
                if let (Some(d), Some(&s)) = (dst_rem.first_mut(), src_rem.first()) {
                    *d = ((to_f32(s) - b0) * inv0).min(1.0);
                }
            });
        return out;
    }

    out.par_chunks_mut(cw * cpp)
        .enumerate()
        .for_each(|(oy, dst_row)| {
            let sy = crop.y + oy;
            let src_row = &src[(sy * full_w + crop.x) * cpp..(sy * full_w + crop.x + cw) * cpp];
            for (ox, (dst_px, src_px)) in dst_row
                .chunks_exact_mut(cpp)
                .zip(src_row.chunks_exact(cpp))
                .enumerate()
            {
                let sx = crop.x + ox;
                for (ch_idx, (d, &s)) in dst_px.iter_mut().zip(src_px).enumerate() {
                    let b = black.at(sy, sx, ch_idx);
                    let range = (white.at(sy, sx, ch_idx) - b).max(f32::EPSILON);
                    *d = ((to_f32(s) - b) / range).min(1.0);
                }
            }
        });
    out
}

fn normalize_cropped_deltas<T, F>(
    frame: &RawFrame,
    crop: Rect,
    deltas: &BlackDeltas,
    src: &[T],
    to_f32: F,
) -> Vec<f32>
where
    T: Copy + Sync,
    F: Fn(T) -> f32 + Sync,
{
    let cpp = frame.channels;
    let full_w = frame.width;
    let (cw, ch) = (crop.width, crop.height);
    let black = &frame.levels.black;
    let white = &frame.levels.white;
    let columns: Vec<f32> = (0..cw).map(|ox| deltas.column(crop.x + ox)).collect();
    let column_ceilings = deltas.column_ceilings(black.width);
    let row_ceilings = deltas.row_ceilings(black.height);
    let mut out = vec![0.0f32; cw * ch * cpp];
    out.par_chunks_mut(cw * cpp)
        .enumerate()
        .for_each(|(oy, dst_row)| {
            let sy = crop.y + oy;
            let row_delta = deltas.row(sy);
            let row_ceiling = row_ceilings[sy % black.height];
            let src_row = &src[(sy * full_w + crop.x) * cpp..(sy * full_w + crop.x + cw) * cpp];
            for (ox, (dst_px, src_px)) in dst_row
                .chunks_exact_mut(cpp)
                .zip(src_row.chunks_exact(cpp))
                .enumerate()
            {
                let sx = crop.x + ox;
                let delta = columns[ox] + row_delta;
                let ceiling = column_ceilings[sx % black.width] + row_ceiling;
                for (ch_idx, (d, &s)) in dst_px.iter_mut().zip(src_px).enumerate() {
                    let b = black.at(sy, sx, ch_idx);
                    let range = (white.at(sy, sx, ch_idx) - b - ceiling).max(f32::EPSILON);
                    *d = ((to_f32(s) - b - delta) / range).min(1.0);
                }
            }
        });
    out
}

/// Stage 0: prepare one raw frame before demosaicing while keeping signed
/// negative read noise intact.
///
/// - When `fit_ca` is true (typically on the reference frame), fits a
///   mosaic-domain [`CaFit`] and returns it so subsequent frames can reuse
///   the exact same correction via `ca_fit`.
/// - When `ca_fit` is `Some(fit)`, applies that fit without re-fitting.
pub fn prepare_signed(
    frame: &RawFrame,
    ca_fit: Option<&CaFit>,
    fit_ca: bool,
    hot_pixels: bool,
    shading: bool,
) -> Result<(SignedPrepared, Option<CaFit>)> {
    prepare_signed_with_noise(frame, ca_fit, fit_ca, hot_pixels, shading, None)
}

/// Like [`prepare_signed`], but allows reusing a pre-estimated [`NoiseModel`]
/// (for example from the reference frame at the same ISO) when the frame does
/// not carry an embedded DNG `NoiseProfile`, skipping redundant full-frame
/// spatial noise estimation.
pub fn prepare_signed_with_noise(
    frame: &RawFrame,
    ca_fit: Option<&CaFit>,
    fit_ca: bool,
    hot_pixels: bool,
    shading: bool,
    known_noise: Option<NoiseModel>,
) -> Result<(SignedPrepared, Option<CaFit>)> {
    frame.validate()?;
    if let SensorLayout::Cfa(pattern) = &frame.layout
        && !develop::demosaics(pattern)
    {
        return Err(Error::Unsupported(format!(
            "burst merge does not support a {pattern} mosaic"
        )));
    }
    let profile = color::profile_from_frame(frame)?;
    let white_balance = color::resolve_white_balance(frame, &profile, WhitePoint::AsShot)?;
    let gains = white_balance.coefficients_f32();

    let crop = frame.effective_crop();
    let (width, height) = (crop.width, crop.height);
    let mut samples = normalize_cropped_signed(frame, crop);

    apply_dng_mosaic_signed(frame, &mut samples, (width, height), crop, shading);

    let assumed_model = NoiseModel {
        a: [Noise::ASSUMED.shot; 3],
        b: [Noise::ASSUMED.read; 3],
    };
    let known = known_noise.filter(|m| !m.is_silent());

    let (pattern, noise_model, monochrome) = match &frame.layout {
        SensorLayout::Cfa(p) => {
            let pattern = p.shifted(crop.x, crop.y);
            if !pattern.is_rgb() {
                return Err(Error::Unsupported(format!(
                    "CFA with non-RGB filters: {pattern:?}"
                )));
            }
            let dng_profile = frame.dng.noise_profile.filter(|m| !m.is_silent());
            let measured = if dng_profile.is_some() {
                dng_profile
            } else if known.is_some() {
                known
            } else if noise::measures(&pattern) {
                noise::estimate_noise(&samples, width, height, &pattern)
                    .ok()
                    .map(|e| clamp_texture_inflated_noise(e.model, frame.shot.iso))
                    .filter(|m| !m.is_silent())
            } else {
                None
            };
            let model = measured.unwrap_or(assumed_model);
            if hot_pixels && hotpixels::repairs(&pattern) {
                let _ = hotpixels::fix_hot_pixels(
                    &mut samples,
                    width,
                    height,
                    &pattern,
                    &model,
                    &hotpixels::HotPixelOptions::default(),
                );
            }
            (Some(pattern), model, false)
        }
        SensorLayout::Linear => {
            let model = frame
                .dng
                .noise_profile
                .filter(|m| !m.is_silent())
                .or(known)
                .unwrap_or(assumed_model);
            (None, model, false)
        }
        SensorLayout::Monochrome => {
            let plane = CfaPattern::rggb();
            let model = known
                .or_else(|| {
                    noise::estimate_noise(&samples, width, height, &plane)
                        .ok()
                        .map(|e| e.pooled().model)
                        .filter(|m| !m.is_silent())
                })
                .unwrap_or(assumed_model);
            if hot_pixels {
                let _ = hotpixels::fix_hot_pixels(
                    &mut samples,
                    width,
                    height,
                    &plane,
                    &model,
                    &hotpixels::HotPixelOptions::default(),
                );
            }
            (None, model, true)
        }
    };

    let mut fitted_ca = None;
    let mut ca_stats = None;
    if let Some(pattern) = &pattern
        && ca::corrects(pattern)
        && !frame.dng.warps_each_color()
        && (fit_ca || ca_fit.is_some())
    {
        if !fit_ca
            && let Some(fit) = ca_fit
            && fit.is_noop()
        {
            ca_stats = Some(fit.stats);
        } else {
            // Fit/apply CA on a non-negative white-balanced copy, then transfer
            // only the correction delta back onto the signed mosaic so zero-mean
            // negative read noise in deep shadows is never clamped.
            let mut nonneg_bal = vec![0.0f32; samples.len()];
            let is_bayer_2x2 = pattern.width == 2 && pattern.height == 2;
            let bayer_gains = is_bayer_2x2.then(|| {
                let g = |r, c| {
                    gains[pattern
                        .color_at(r, c)
                        .rgb_index()
                        .expect("RGB CFA checked above")]
                };
                [[g(0, 0), g(0, 1)], [g(1, 0), g(1, 1)]]
            });
            nonneg_bal
                .par_chunks_mut(width)
                .zip(samples.par_chunks(width))
                .enumerate()
                .for_each(|(y, (dst_row, src_row))| {
                    if let Some(bg) = bayer_gains {
                        let [g0, g1] = bg[y & 1];
                        let (dst_pairs, dst_rem) = dst_row.as_chunks_mut::<2>();
                        let (src_pairs, src_rem) = src_row.as_chunks::<2>();
                        for (d, s) in dst_pairs.iter_mut().zip(src_pairs) {
                            d[0] = s[0].max(0.0) * g0;
                            d[1] = s[1].max(0.0) * g1;
                        }
                        if let (Some(d), Some(&s)) = (dst_rem.first_mut(), src_rem.first()) {
                            *d = s.max(0.0) * g0;
                        }
                    } else {
                        for (x, (d, &v)) in dst_row.iter_mut().zip(src_row).enumerate() {
                            let c = pattern
                                .color_at(y, x)
                                .rgb_index()
                                .expect("RGB CFA checked above");
                            *d = v.max(0.0) * gains[c];
                        }
                    }
                });

            let corrected = if fit_ca {
                let noise_bal = noise_model.after_gains(gains);
                match ca::fit_ca_knowing(
                    &nonneg_bal,
                    width,
                    height,
                    pattern,
                    &CaOptions::default(),
                    Some(&noise_bal),
                ) {
                    Ok((out, fit)) => {
                        ca_stats = Some(fit.stats);
                        let noop = fit.is_noop();
                        fitted_ca = Some(fit);
                        (!noop).then_some(out)
                    }
                    Err(_) => None,
                }
            } else if let Some(fit) = ca_fit {
                match ca::apply_ca(&nonneg_bal, width, height, pattern, fit) {
                    Ok(out) => {
                        ca_stats = Some(fit.stats);
                        Some(out)
                    }
                    Err(_) => None,
                }
            } else {
                None
            };
            if let Some(corr) = corrected {
                let inv_gains = gains.map(|g| 1.0 / g);
                let bayer_inv = is_bayer_2x2.then(|| {
                    let ig = |r, c| {
                        inv_gains[pattern
                            .color_at(r, c)
                            .rgb_index()
                            .expect("RGB CFA checked above")]
                    };
                    [[ig(0, 0), ig(0, 1)], [ig(1, 0), ig(1, 1)]]
                });
                samples
                    .par_chunks_mut(width)
                    .zip(nonneg_bal.par_chunks(width))
                    .zip(corr.par_chunks(width))
                    .enumerate()
                    .for_each(|(y, ((s_row, b_row), c_row))| {
                        if let Some(bi) = bayer_inv {
                            let [ig0, ig1] = bi[y & 1];
                            let (s_pairs, s_rem) = s_row.as_chunks_mut::<2>();
                            let (b_pairs, b_rem) = b_row.as_chunks::<2>();
                            let (c_pairs, c_rem) = c_row.as_chunks::<2>();
                            for ((s, b), c) in s_pairs.iter_mut().zip(b_pairs).zip(c_pairs) {
                                s[0] += (c[0] - b[0]) * ig0;
                                s[1] += (c[1] - b[1]) * ig1;
                            }
                            if let (Some(s), Some(&b), Some(&c)) =
                                (s_rem.first_mut(), b_rem.first(), c_rem.first())
                            {
                                *s += (c - b) * ig0;
                            }
                        } else {
                            for x in 0..width {
                                let c = pattern
                                    .color_at(y, x)
                                    .rgb_index()
                                    .expect("RGB CFA checked above");
                                s_row[x] += (c_row[x] - b_row[x]) * inv_gains[c];
                            }
                        }
                    });
            }
        }
    }

    Ok((
        SignedPrepared {
            samples,
            width,
            height,
            channels: frame.channels,
            pattern,
            gains,
            white_balance,
            noise: noise_model,
            monochrome,
            ca_stats,
        },
        fitted_ca,
    ))
}

/// Apply DNG mosaic opcodes (`GainMap`, `Remap`, `BadPixels`) while preserving
/// signed negative read noise.
fn apply_dng_mosaic_signed(
    frame: &RawFrame,
    samples: &mut [f32],
    (width, height): (usize, usize),
    crop: Rect,
    shading: bool,
) {
    if frame.dng.mosaic.is_empty() {
        return;
    }
    let area = frame.dng.opcode_area.unwrap_or(Rect {
        x: 0,
        y: 0,
        width: frame.width,
        height: frame.height,
    });
    let inside = crop.x >= area.x && crop.y >= area.y;
    let at = develop::gain_map::MapPlacement {
        x: crop.x.saturating_sub(area.x),
        y: crop.y.saturating_sub(area.y),
        image_width: area.width,
        image_height: area.height,
    };
    for op in &frame.dng.mosaic {
        match op {
            MosaicOp::GainMap(map) if inside && shading => {
                apply_gain_map_signed(samples, width, frame.channels, at, map);
            }
            MosaicOp::Remap(map) if inside => {
                let mut nonneg: Vec<f32> = samples.par_iter().map(|v| v.max(0.0)).collect();
                let before = nonneg.clone();
                remap::apply_remap(&mut nonneg, width, frame.channels, at, map);
                samples
                    .par_iter_mut()
                    .zip(before.par_iter().zip(nonneg.par_iter()))
                    .for_each(|(s, (&b, &a))| *s += a - b);
            }
            MosaicOp::BadPixels(OpcodeList::One, fix) => {
                fix_bad_pixels_signed(
                    frame,
                    samples,
                    (width, height),
                    crop,
                    (crop.x, crop.y),
                    true,
                    fix,
                );
            }
            MosaicOp::BadPixels(_, fix) if inside => {
                fix_bad_pixels_signed(
                    frame,
                    samples,
                    (width, height),
                    crop,
                    (at.x, at.y),
                    false,
                    fix,
                );
            }
            _ => {}
        }
    }
}

fn apply_gain_map_signed(
    samples: &mut [f32],
    width: usize,
    cpp: usize,
    at: develop::gain_map::MapPlacement,
    map: &GainMap,
) {
    if width == 0 || cpp == 0 || at.image_width == 0 || at.image_height == 0 {
        return;
    }
    let (top, left) = (map.top as usize, map.left as usize);
    let (bottom, right) = (map.bottom as usize, map.right as usize);
    let (row_pitch, col_pitch) = (map.row_pitch as usize, map.col_pitch as usize);
    let planes = (map.plane as usize)..(map.plane as usize + map.planes as usize).min(cpp);
    if planes.is_empty() || row_pitch == 0 || col_pitch == 0 {
        return;
    }
    let axis = |rel: f64, origin: f64, spacing: f64, points: u32| -> (usize, usize, f32) {
        let last = points.saturating_sub(1) as usize;
        let f = if points > 1 {
            (rel - origin) / spacing
        } else {
            0.0
        };
        if !f.is_finite() || f <= 0.0 {
            (0, 0, 0.0)
        } else if f >= last as f64 {
            (last, last, 0.0)
        } else {
            let i0 = f.floor() as usize;
            (i0, (i0 + 1).min(last), (f - i0 as f64) as f32)
        }
    };
    let lerp = |a: f32, b: f32, t: f32| a + t * (b - a);
    let columns: Vec<(usize, (usize, usize, f32))> = (0..width)
        .filter_map(|x| {
            let c = x + at.x;
            (c >= left && c < right && (c - left).is_multiple_of(col_pitch)).then(|| {
                let rel = (c as f64 + 0.5) / at.image_width as f64;
                (x, axis(rel, map.origin_h, map.spacing_h, map.points_h))
            })
        })
        .collect();
    if columns.is_empty() {
        return;
    }
    samples
        .par_chunks_mut(width * cpp)
        .enumerate()
        .for_each(|(y, row)| {
            let r = y + at.y;
            if r < top || r >= bottom || !(r - top).is_multiple_of(row_pitch) {
                return;
            }
            let rel = (r as f64 + 0.5) / at.image_height as f64;
            let (vi0, vi1, vt) = axis(rel, map.origin_v, map.spacing_v, map.points_v);
            for plane in planes.clone() {
                let mp = (plane - map.plane as usize).min(map.map_planes as usize - 1);
                for &(x, (hi0, hi1, ht)) in &columns {
                    let gain = lerp(
                        lerp(map.point(vi0, hi0, mp), map.point(vi0, hi1, mp), ht),
                        lerp(map.point(vi1, hi0, mp), map.point(vi1, hi1, mp), ht),
                        vt,
                    )
                    .max(0.0);
                    let s = &mut row[x * cpp + plane];
                    *s = (*s * gain).min(1.0);
                }
            }
        });
}

fn fix_bad_pixels_signed(
    frame: &RawFrame,
    samples: &mut [f32],
    (width, height): (usize, usize),
    crop: Rect,
    at: (usize, usize),
    stored: bool,
    fix: &BadPixels,
) {
    let pattern = match &frame.layout {
        SensorLayout::Cfa(pattern) => Some(pattern.shifted(crop.x, crop.y)),
        SensorLayout::Monochrome => None,
        SensorLayout::Linear => return,
    };
    let mut bad = vec![false; width * height];
    match fix {
        BadPixels::List { .. } => bad_pixels::mark_listed(&mut bad, width, height, at.0, at.1, fix),
        BadPixels::Constant { value, .. } => {
            let value = *value as f32;
            for (i, b) in bad.iter_mut().enumerate() {
                let seen = if stored {
                    let (cx, cy) = (crop.x + i % width, crop.y + i / width);
                    match &frame.samples {
                        Samples::U16(v) => f32::from(v[cy * frame.width + cx]),
                        Samples::F32(v) => v[cy * frame.width + cx],
                    }
                } else {
                    (samples[i] * 65535.0).round()
                };
                *b = seen == value;
            }
        }
    }
    bad_pixels::repair(samples, width, height, pattern.as_ref(), &bad);
}

/// Reconstruct clipped CFA photosites in-place using Greycard's
/// `inpaint_opposed` highlight reconstruction while preserving signed negative
/// read noise in deep shadows.
///
/// Called on the darkest frame of a multi-exposure HDR bracket (`extend_dr`)
/// *after* [`bin_prepared`] has recorded raw sensor clips. Unclipped photosites
/// below [`highlights::CLIP_MAGIC`] are untouched; partially clipped highlights
/// recover color from their unclipped neighbors, and wholly clipped 3x3
/// neighborhoods go cleanly neutral at `max(gains)` with zero magenta cast.
pub fn reconstruct_highlights_signed(prepared: &mut SignedPrepared) -> Result<bool> {
    let Some(pattern) = prepared.pattern.as_ref() else {
        return Ok(false);
    };
    if prepared.channels != 1 || prepared.width == 0 || prepared.height == 0 {
        return Ok(false);
    }
    let has_clipped = prepared
        .samples
        .par_iter()
        .any(|&v| v.is_finite() && v >= highlights::CLIP_MAGIC);
    if !has_clipped {
        return Ok(false);
    }
    let (w, h) = (prepared.width, prepared.height);
    let gains = prepared.gains;
    let clips = gains.map(|g| g * highlights::CLIP_MAGIC);

    let mut balanced = vec![0.0f32; w * h];
    let is_bayer_2x2 = pattern.width == 2 && pattern.height == 2;
    let bayer_gains = is_bayer_2x2.then(|| {
        let g = |r, c| gains[pattern.color_at(r, c).rgb_index().unwrap_or(1)];
        [[g(0, 0), g(0, 1)], [g(1, 0), g(1, 1)]]
    });
    balanced
        .par_chunks_mut(w)
        .zip(prepared.samples.par_chunks(w))
        .enumerate()
        .for_each(|(y, (dst, src))| {
            if let Some(bg) = bayer_gains {
                let [g0, g1] = bg[y & 1];
                let (d_pairs, d_rem) = dst.as_chunks_mut::<2>();
                let (s_pairs, s_rem) = src.as_chunks::<2>();
                for (d, s) in d_pairs.iter_mut().zip(s_pairs) {
                    d[0] = s[0].max(0.0) * g0;
                    d[1] = s[1].max(0.0) * g1;
                }
                if let (Some(d), Some(&s)) = (d_rem.first_mut(), s_rem.first()) {
                    *d = s.max(0.0) * g0;
                }
            } else {
                for x in 0..w {
                    let c = pattern.color_at(y, x).rgb_index().unwrap_or(1);
                    dst[x] = src[x].max(0.0) * gains[c];
                }
            }
        });

    let (rebuilt, stats) = highlights::inpaint_opposed(&balanced, w, h, pattern, clips)?;
    if stats.clipped == 0 {
        return Ok(false);
    }
    let inv_gains = gains.map(|g| 1.0 / g.max(1e-6));
    let bayer_inv = is_bayer_2x2.then(|| {
        let ig = |r, c| inv_gains[pattern.color_at(r, c).rgb_index().unwrap_or(1)];
        [[ig(0, 0), ig(0, 1)], [ig(1, 0), ig(1, 1)]]
    });
    prepared
        .samples
        .par_chunks_mut(w)
        .zip(balanced.par_chunks(w))
        .zip(rebuilt.par_chunks(w))
        .enumerate()
        .for_each(|(y, ((s_row, b_row), r_row))| {
            if let Some(bi) = bayer_inv {
                let [ig0, ig1] = bi[y & 1];
                let (s_pairs, s_rem) = s_row.as_chunks_mut::<2>();
                let (b_pairs, b_rem) = b_row.as_chunks::<2>();
                let (r_pairs, r_rem) = r_row.as_chunks::<2>();
                for ((s, b), r) in s_pairs.iter_mut().zip(b_pairs).zip(r_pairs) {
                    let d0 = r[0] - b[0];
                    if d0 != 0.0 {
                        s[0] += d0 * ig0;
                    }
                    let d1 = r[1] - b[1];
                    if d1 != 0.0 {
                        s[1] += d1 * ig1;
                    }
                }
                if let (Some(s), Some(&b), Some(&r)) =
                    (s_rem.first_mut(), b_rem.first(), r_rem.first())
                {
                    let d0 = r - b;
                    if d0 != 0.0 {
                        *s += d0 * ig0;
                    }
                }
            } else {
                for x in 0..w {
                    let delta = r_row[x] - b_row[x];
                    if delta != 0.0 {
                        let c = pattern.color_at(y, x).rgb_index().unwrap_or(1);
                        s_row[x] += delta * inv_gains[c];
                    }
                }
            }
        });
    Ok(true)
}

/// Mask every photosite within `radius` pixels of a clipped sample (`>= CLIP`)
/// as `NaN` so non-darkest frames in a multi-exposure HDR `KernelSplat` never
/// contribute one unclipped color channel (for example, red at a bright window
/// edge) where its neighboring green or blue photosites have already saturated.
pub fn mask_clipped_neighborhood(prepared: &mut SignedPrepared, radius: usize) {
    let (w, h, ch) = (prepared.width, prepared.height, prepared.channels);
    if w == 0 || h == 0 || ch == 0 {
        return;
    }
    let hit: Vec<bool> = if ch == 1 {
        prepared
            .samples
            .par_iter()
            .map(|&v| !v.is_finite() || v >= CLIP)
            .collect()
    } else {
        prepared
            .samples
            .par_chunks_exact(ch)
            .map(|px| px.iter().any(|&v| !v.is_finite() || v >= CLIP))
            .collect()
    };
    if !hit.par_iter().any(|&c| c) {
        return;
    }
    let grown = merge::grow(&hit, w, h, radius);
    if ch == 1 {
        prepared
            .samples
            .par_iter_mut()
            .zip(grown.par_iter())
            .for_each(|(s, &c)| {
                if c {
                    *s = f32::NAN;
                }
            });
    } else {
        prepared
            .samples
            .par_chunks_exact_mut(ch)
            .zip(grown.par_iter())
            .for_each(|(px, &c)| {
                if c {
                    px.fill(f32::NAN);
                }
            });
    }
}

/// Brightest finite sample in `prepared`, floored at `1.0` (used to bound HDR
/// arithmetic overshoot via [`crate::merge::hold_to`] without clamping genuine
/// unclipped highlights).
pub fn brightest_sample(prepared: &SignedPrepared) -> f32 {
    prepared
        .samples
        .par_iter()
        .copied()
        .filter(|v| v.is_finite())
        .reduce(|| 1.0f32, f32::max)
        .max(1.0)
}

/// Enforce Greycard's balanced highlight ceiling (`min(gains) / e_min`) on the
/// merged camera-native RGB, matching `HighlightMode::Clip` on single RAWs and
/// `greycard merge hdr` / `focus`.
///
/// On a uniform-exposure burst (`min_exposure == 1.0`), this caps every
/// white-balanced channel at `min(gains)` (normally `1.0`), eliminating magenta
/// casts on clipped lamps and their 1-pixel splatted halos and preventing fake
/// `BaselineExposure` headroom from sub-clip high-gain channels. On a true
/// multi-exposure HDR bracket (`min_exposure < 1.0`), full highlight headroom
/// up to `min(gains) / min_exposure` is preserved while pixels saturated even
/// in the darkest exposure stay cleanly neutral.
pub fn neutralize_clipped_highlights(
    image: &mut crate::image::CameraImage,
    gains: [f32; 3],
    min_exposure: f64,
) {
    let e_min = min_exposure.max(1e-6) as f32;
    let min_gain = gains[0].min(gains[1]).min(gains[2]).max(1e-6);
    let clip_bal = min_gain / e_min;
    let cap = gains.map(|g| clip_bal / g.max(1e-6));

    image.data.par_chunks_exact_mut(3).for_each(|px| {
        for c in 0..3 {
            if px[c].is_finite() && px[c] > cap[c] {
                px[c] = cap[c];
            }
        }
    });
}

/// Demosaic a [`SignedPrepared`] frame to un-white-balanced camera RGB while
/// preserving zero-mean negative read noise.
///
/// Greycard's demosaics (`RCD`, `AMaZE`, `VNG4`, `Markesteijn`, `Bilinear`)
/// operate on linear color differences and gradients in white-balanced space,
/// which are invariant to adding a uniform neutral pedestal `+P` across all
/// three channels. Adding `P` keeps every noisy dark sample strictly positive
/// through the demosaic's internal `clamp(0.0, ceiling)`, and subtracting `P`
/// afterwards restores exact zero-mean signed shadows.
pub fn demosaic_signed(prepared: &SignedPrepared, method: DemosaicMethod) -> Result<Vec<f32>> {
    let (w, h) = (prepared.width, prepared.height);
    if prepared.monochrome {
        let mut out = Vec::with_capacity(w * h * 3);
        for &v in &prepared.samples {
            out.extend_from_slice(&[v, v, v]);
        }
        return Ok(out);
    }
    let Some(pattern) = &prepared.pattern else {
        return Ok(prepared.samples.clone());
    };
    let method = method.for_mosaic(pattern);
    let gains = prepared.gains;
    let max_gain = gains.iter().copied().fold(1.0f32, f32::max);
    let min_val = prepared
        .samples
        .par_iter()
        .copied()
        .filter(|v| v.is_finite())
        .reduce(|| 0.0f32, f32::min);
    // Neutral pedestal large enough that even the most negative balanced
    // photosite sits comfortably above zero.
    let pedestal = (-min_val * max_gain).max(0.0) + 0.05;

    let mut balanced = vec![0.0f32; w * h];
    let is_bayer_2x2 = pattern.width == 2 && pattern.height == 2;
    let bayer_gains = is_bayer_2x2.then(|| {
        let g = |r, c| gains[pattern.color_at(r, c).rgb_index().expect("RGB CFA pattern")];
        [[g(0, 0), g(0, 1)], [g(1, 0), g(1, 1)]]
    });
    balanced
        .par_chunks_mut(w)
        .zip(prepared.samples.par_chunks(w))
        .enumerate()
        .for_each(|(y, (dst, src))| {
            if let Some(bg) = bayer_gains {
                let [g0, g1] = bg[y & 1];
                let (d_pairs, d_rem) = dst.as_chunks_mut::<2>();
                let (s_pairs, s_rem) = src.as_chunks::<2>();
                for (d, s) in d_pairs.iter_mut().zip(s_pairs) {
                    d[0] = s[0] * g0 + pedestal;
                    d[1] = s[1] * g1 + pedestal;
                }
                if let (Some(d), Some(&s)) = (d_rem.first_mut(), s_rem.first()) {
                    *d = s * g0 + pedestal;
                }
            } else {
                for x in 0..w {
                    let c = pattern.color_at(y, x).rgb_index().expect("RGB CFA pattern");
                    dst[x] = src[x] * gains[c] + pedestal;
                }
            }
        });

    let noise_bal = prepared.noise.after_gains(gains);
    let (mut rgb, _) = develop::demosaic_cfa_balanced(
        &balanced,
        w,
        h,
        pattern,
        method,
        DualContrast::Noise(noise_bal),
        Some(gains),
    )?;
    let inv = gains.map(|g| 1.0 / g);
    rgb.par_chunks_mut(3).for_each(|px| {
        for c in 0..3 {
            px[c] = (px[c] - pedestal) * inv[c];
        }
    });
    Ok(rgb)
}

/// Binned proxy plane for Stage 1 scoring, exposure refinement, and Stage 2
/// alignment.
///
/// Exact coordinate convention: binned cell `(bx, by)` has its center at raw
/// pixel coordinate `(bin * bx + (bin - 1) * 0.5, bin * by + (bin - 1) * 0.5)`.
/// - 2x2 Bayer: `bin = 2`, center `(2*bx + 0.5, 2*by + 0.5)`
/// - 6x6 X-Trans: `bin = 3` (every 3x3 block has 5G + 2R + 2B), center
///   `(3*bx + 1.0, 3*by + 1.0)`
#[derive(Debug, Clone)]
pub struct BinnedPlane {
    pub width: usize,
    pub height: usize,
    pub bin: usize,
    /// Interleaved un-white-balanced signed RGB mean per cell (`width * height * 3`).
    pub rgb: Vec<f32>,
    /// White-balanced non-negative luminance proxy (`width * height`).
    pub luma: Vec<f32>,
    /// Intra-cell balanced photosite variance (`width * height`): high where
    /// Nyquist/sub-cell detail aliases across CFA colors, near zero on flat
    /// regions and smooth moving objects.
    pub hf_var: Vec<f32>,
    /// True if any photosite in the cell reached [`CLIP`].
    pub clipped: Vec<bool>,
}

impl BinnedPlane {
    /// Raw pixel center `(x, y)` corresponding to binned pixel `(bx, by)`.
    #[inline]
    pub fn raw_center(&self, bx: f64, by: f64) -> (f64, f64) {
        let s = self.bin as f64;
        let o = (self.bin - 1) as f64 * 0.5;
        (s * bx + o, s * by + o)
    }
}

/// Convert an affine transform in binned coordinates (`ref_bin -> alt_bin`)
/// into exact raw pixel-center coordinates (`ref_raw -> alt_raw`) via
/// `S * T_bin * S^-1` with `S(u) = bin * u + (bin - 1) / 2`.
pub fn bin_to_raw_transform(t_bin: &Transform, bin: usize) -> Transform {
    let s = bin as f64;
    let o = (bin - 1) as f64 * 0.5;
    let to_raw = Transform {
        m: [s, 0.0, o, 0.0, s, o],
    };
    let to_bin = Transform {
        m: [1.0 / s, 0.0, -o / s, 0.0, 1.0 / s, -o / s],
    };
    to_raw.compose(t_bin).compose(&to_bin)
}

/// Convert a raw pixel-center transform (`ref_raw -> alt_raw`) into binned
/// coordinates (`ref_bin -> alt_bin`).
pub fn raw_to_bin_transform(t_raw: &Transform, bin: usize) -> Transform {
    let s = bin as f64;
    let o = (bin - 1) as f64 * 0.5;
    let to_raw = Transform {
        m: [s, 0.0, o, 0.0, s, o],
    };
    let to_bin = Transform {
        m: [1.0 / s, 0.0, -o / s, 0.0, 1.0 / s, -o / s],
    };
    to_bin.compose(t_raw).compose(&to_raw)
}

/// Convert a binned-grid homography (`ref_bin -> alt_bin`) into raw
/// pixel-center coordinates (`ref_raw -> alt_raw`).
pub fn bin_to_raw_homography(
    h_bin: &crate::register::Homography,
    bin: usize,
) -> crate::register::Homography {
    let s = bin as f64;
    let o = (bin - 1) as f64 * 0.5;
    let to_raw = crate::register::Homography::from(Transform {
        m: [s, 0.0, o, 0.0, s, o],
    });
    let to_bin = crate::register::Homography::from(Transform {
        m: [1.0 / s, 0.0, -o / s, 0.0, 1.0 / s, -o / s],
    });
    to_raw.compose(h_bin).compose(&to_bin)
}

/// Convert a raw pixel-center homography (`ref_raw -> alt_raw`) into binned
/// coordinates (`ref_bin -> alt_bin`).
pub fn raw_to_bin_homography(
    h_raw: &crate::register::Homography,
    bin: usize,
) -> crate::register::Homography {
    let s = bin as f64;
    let o = (bin - 1) as f64 * 0.5;
    let to_raw = crate::register::Homography::from(Transform {
        m: [s, 0.0, o, 0.0, s, o],
    });
    let to_bin = crate::register::Homography::from(Transform {
        m: [1.0 / s, 0.0, -o / s, 0.0, 1.0 / s, -o / s],
    });
    to_bin.compose(h_raw).compose(&to_raw)
}

/// Build the binned proxy plane from a [`SignedPrepared`] frame.
pub fn bin_prepared(prepared: &SignedPrepared) -> BinnedPlane {
    let bin = match &prepared.pattern {
        Some(p) if p.is_xtrans() => 3,
        _ => 2,
    };
    let bw = (prepared.width / bin).max(1);
    let bh = (prepared.height / bin).max(1);
    let gains = prepared.gains;

    let mut rgb = vec![0.0f32; bw * bh * 3];
    let mut luma = vec![0.0f32; bw * bh];
    let mut hf_var = vec![0.0f32; bw * bh];
    let mut clipped = vec![false; bw * bh];

    // Fast 2x2 Bayer path: hoist channel indices and gains outside the row and
    // column loops, fuse the 2x2 RGB/hf_var reduction with the separable 4-tap
    // `[1, 3, 3, 1] / 8` anti-aliased luminance pass (reading raw rows once
    // while hot in cache), and split interior rows/columns to eliminate per-tap
    // `.clamp()` branches.
    if bin == 2
        && prepared.width >= 2
        && prepared.height >= 2
        && let Some(pattern) = &prepared.pattern
        && pattern.width == 2
        && pattern.height == 2
    {
        const W4: [f32; 4] = [0.125, 0.375, 0.375, 0.125];
        let (sw, sh) = (prepared.width, prepared.height);
        let samples = &prepared.samples;

        let c00 = pattern.color_at(0, 0).rgb_index().unwrap_or(1);
        let c01 = pattern.color_at(0, 1).rgb_index().unwrap_or(1);
        let c10 = pattern.color_at(1, 0).rgb_index().unwrap_or(1);
        let c11 = pattern.color_at(1, 1).rgb_index().unwrap_or(1);
        let g00 = gains[c00];
        let g01 = gains[c01];
        let g10 = gains[c10];
        let g11 = gains[c11];
        let row_gains = [[g00, g01], [g10, g11]];

        let mut full_cnt = [0u32; 3];
        full_cnt[c00] += 1;
        full_cnt[c01] += 1;
        full_cnt[c10] += 1;
        full_cnt[c11] += 1;
        let inv_cnt = full_cnt.map(|n| if n > 0 { 1.0 / n as f32 } else { 0.0 });

        let fin_or_zero = |v: f32| if v.is_finite() { v } else { 0.0 };

        let max_x = (sw - 1) as isize;
        let max_y = (sh - 1) as isize;

        rgb.par_chunks_mut(bw * 3)
            .zip(luma.par_chunks_mut(bw))
            .zip(hf_var.par_chunks_mut(bw))
            .zip(clipped.par_chunks_mut(bw))
            .enumerate()
            .for_each_init(
                || vec![0.0f32; sw],
                |vrow, (by, (((rgb_row, luma_row), hf_row), clip_row))| {
                    let y0 = by * 2;
                    let row_a = &samples[y0 * sw..y0 * sw + bw * 2];
                    let row_b = &samples[(y0 + 1) * sw..(y0 + 1) * sw + bw * 2];
                    let (rgb_px, _) = rgb_row.as_chunks_mut::<3>();
                    let (a_pairs, _) = row_a.as_chunks::<2>();
                    let (b_pairs, _) = row_b.as_chunks::<2>();

                    for ((((dst_rgb, dst_hf), dst_clip), pa), pb) in rgb_px
                        .iter_mut()
                        .zip(hf_row.iter_mut())
                        .zip(clip_row.iter_mut())
                        .zip(a_pairs)
                        .zip(b_pairs)
                    {
                        let (v00, v01) = (pa[0], pa[1]);
                        let (v10, v11) = (pb[0], pb[1]);
                        if v00.is_finite() && v01.is_finite() && v10.is_finite() && v11.is_finite()
                        {
                            *dst_clip = v00 >= CLIP || v01 >= CLIP || v10 >= CLIP || v11 >= CLIP;
                            let mut sum = [0.0f32; 3];
                            sum[c00] += v00;
                            sum[c01] += v01;
                            sum[c10] += v10;
                            sum[c11] += v11;
                            *dst_rgb = [
                                sum[0] * inv_cnt[0],
                                sum[1] * inv_cnt[1],
                                sum[2] * inv_cnt[2],
                            ];
                            let bv00 = v00 * g00;
                            let bv01 = v01 * g01;
                            let bv10 = v10 * g10;
                            let bv11 = v11 * g11;
                            let bal_sum = bv00 + bv01 + bv10 + bv11;
                            let bal_sq = bv00 * bv00 + bv01 * bv01 + bv10 * bv10 + bv11 * bv11;
                            let m = bal_sum * 0.25;
                            *dst_hf = (bal_sq * 0.25 - m * m).max(0.0);
                        } else {
                            *dst_clip = true;
                            let mut sum = [0.0f32; 3];
                            let mut cnt = [0u32; 3];
                            let mut bal_sum = 0.0f32;
                            let mut bal_sq = 0.0f32;
                            let mut bal_cnt = 0u32;
                            for (v, c, g) in [
                                (v00, c00, g00),
                                (v01, c01, g01),
                                (v10, c10, g10),
                                (v11, c11, g11),
                            ] {
                                if v.is_finite() {
                                    sum[c] += v;
                                    cnt[c] += 1;
                                    let bv = v * g;
                                    bal_sum += bv;
                                    bal_sq += bv * bv;
                                    bal_cnt += 1;
                                }
                            }
                            *dst_rgb = [0, 1, 2].map(|c| {
                                if cnt[c] > 0 {
                                    sum[c] / cnt[c] as f32
                                } else {
                                    0.0
                                }
                            });
                            *dst_hf = if bal_cnt > 1 {
                                let m = bal_sum / bal_cnt as f32;
                                (bal_sq / bal_cnt as f32 - m * m).max(0.0)
                            } else {
                                0.0
                            };
                        }
                    }

                    // Separable 4-tap `[1, 3, 3, 1] / 8` anti-aliased luminance
                    // centered at `(2*bx + 0.5, 2*by + 0.5)`.
                    let (sy0, sy1, sy2, sy3) = if by > 0 && by + 1 < bh {
                        let top = by * 2 - 1;
                        (top, top + 1, top + 2, top + 3)
                    } else {
                        let cy0 = (by * 2) as isize - 1;
                        (
                            cy0.clamp(0, max_y) as usize,
                            (cy0 + 1).clamp(0, max_y) as usize,
                            (cy0 + 2).clamp(0, max_y) as usize,
                            (cy0 + 3).clamp(0, max_y) as usize,
                        )
                    };

                    let r0 = &samples[sy0 * sw..(sy0 + 1) * sw];
                    let r1 = &samples[sy1 * sw..(sy1 + 1) * sw];
                    let r2 = &samples[sy2 * sw..(sy2 + 1) * sw];
                    let r3 = &samples[sy3 * sw..(sy3 + 1) * sw];
                    let gr0 = row_gains[sy0 & 1];
                    let gr1 = row_gains[sy1 & 1];
                    let gr2 = row_gains[sy2 & 1];
                    let gr3 = row_gains[sy3 & 1];
                    let (w0e, w0o) = (W4[0] * gr0[0], W4[0] * gr0[1]);
                    let (w1e, w1o) = (W4[1] * gr1[0], W4[1] * gr1[1]);
                    let (w2e, w2o) = (W4[2] * gr2[0], W4[2] * gr2[1]);
                    let (w3e, w3o) = (W4[3] * gr3[0], W4[3] * gr3[1]);

                    let (v_pairs, v_rem) = vrow.as_chunks_mut::<2>();
                    let (r0_pairs, r0_rem) = r0.as_chunks::<2>();
                    let (r1_pairs, r1_rem) = r1.as_chunks::<2>();
                    let (r2_pairs, r2_rem) = r2.as_chunks::<2>();
                    let (r3_pairs, r3_rem) = r3.as_chunks::<2>();
                    for (vp, (((p0, p1), p2), p3)) in v_pairs
                        .iter_mut()
                        .zip(r0_pairs.iter().zip(r1_pairs).zip(r2_pairs).zip(r3_pairs))
                    {
                        vp[0] = w0e * fin_or_zero(p0[0])
                            + w1e * fin_or_zero(p1[0])
                            + w2e * fin_or_zero(p2[0])
                            + w3e * fin_or_zero(p3[0]);
                        vp[1] = w0o * fin_or_zero(p0[1])
                            + w1o * fin_or_zero(p1[1])
                            + w2o * fin_or_zero(p2[1])
                            + w3o * fin_or_zero(p3[1]);
                    }
                    if let Some(vp) = v_rem.first_mut() {
                        *vp = w0e * fin_or_zero(r0_rem[0])
                            + w1e * fin_or_zero(r1_rem[0])
                            + w2e * fin_or_zero(r2_rem[0])
                            + w3e * fin_or_zero(r3_rem[0]);
                    }

                    let h_clamped = |bx: usize| -> f32 {
                        let cx0 = (bx * 2) as isize - 1;
                        let x0 = cx0.clamp(0, max_x) as usize;
                        let x1 = (cx0 + 1).clamp(0, max_x) as usize;
                        let x2 = (cx0 + 2).clamp(0, max_x) as usize;
                        let x3 = (cx0 + 3).clamp(0, max_x) as usize;
                        (W4[0] * vrow[x0] + W4[1] * vrow[x1] + W4[2] * vrow[x2] + W4[3] * vrow[x3])
                            .max(0.0)
                    };

                    luma_row[0] = h_clamped(0);
                    if bw > 2 {
                        for (i, slot) in luma_row[1..bw - 1].iter_mut().enumerate() {
                            let cx0 = 2 * i + 1;
                            *slot = (W4[0] * vrow[cx0]
                                + W4[1] * vrow[cx0 + 1]
                                + W4[2] * vrow[cx0 + 2]
                                + W4[3] * vrow[cx0 + 3])
                                .max(0.0);
                        }
                    }
                    if bw > 1 {
                        luma_row[bw - 1] = h_clamped(bw - 1);
                    }
                },
            );

        return BinnedPlane {
            width: bw,
            height: bh,
            bin,
            rgb,
            luma,
            hf_var,
            clipped,
        };
    }

    rgb.par_chunks_mut(bw * 3)
        .zip(luma.par_chunks_mut(bw))
        .zip(hf_var.par_chunks_mut(bw))
        .zip(clipped.par_chunks_mut(bw))
        .enumerate()
        .for_each(|(by, (((rgb_row, luma_row), hf_row), clip_row))| {
            let y0 = by * bin;
            let y1 = (y0 + bin).min(prepared.height);
            for bx in 0..bw {
                let x0 = bx * bin;
                let x1 = (x0 + bin).min(prepared.width);
                let mut sum = [0.0f32; 3];
                let mut cnt = [0u32; 3];
                let mut bal_sum = 0.0f32;
                let mut bal_sq = 0.0f32;
                let mut bal_cnt = 0u32;
                let mut is_clip = false;
                if let Some(pattern) = &prepared.pattern {
                    for y in y0..y1 {
                        let srow = &prepared.samples[y * prepared.width..];
                        for (x, &v) in srow.iter().enumerate().take(x1).skip(x0) {
                            if !v.is_finite() || v >= CLIP {
                                is_clip = true;
                            }
                            let c = pattern.color_at(y, x).rgb_index().unwrap_or(1);
                            if v.is_finite() {
                                sum[c] += v;
                                cnt[c] += 1;
                                let bv = v * gains[c];
                                bal_sum += bv;
                                bal_sq += bv * bv;
                                bal_cnt += 1;
                            }
                        }
                    }
                } else if prepared.monochrome {
                    for y in y0..y1 {
                        let srow = &prepared.samples[y * prepared.width..];
                        for &v in srow.iter().take(x1).skip(x0) {
                            if !v.is_finite() || v >= CLIP {
                                is_clip = true;
                            }
                            if v.is_finite() {
                                for c in 0..3 {
                                    sum[c] += v;
                                    cnt[c] += 1;
                                }
                                bal_sum += v;
                                bal_sq += v * v;
                                bal_cnt += 1;
                            }
                        }
                    }
                } else {
                    // Interleaved Linear RGB.
                    for y in y0..y1 {
                        let srow = &prepared.samples[y * prepared.width * 3..];
                        for x in x0..x1 {
                            let px = &srow[x * 3..x * 3 + 3];
                            let mut pl = 0.0f32;
                            for c in 0..3 {
                                let v = px[c];
                                if !v.is_finite() || v >= CLIP {
                                    is_clip = true;
                                }
                                if v.is_finite() {
                                    sum[c] += v;
                                    cnt[c] += 1;
                                    pl += v * gains[c] * [0.25, 0.5, 0.25][c];
                                }
                            }
                            bal_sum += pl;
                            bal_sq += pl * pl;
                            bal_cnt += 1;
                        }
                    }
                }
                let mean = [0, 1, 2].map(|c| {
                    if cnt[c] > 0 {
                        sum[c] / cnt[c] as f32
                    } else {
                        0.0
                    }
                });
                rgb_row[bx * 3..bx * 3 + 3].copy_from_slice(&mean);
                let lum = 0.25 * mean[0] * gains[0]
                    + 0.50 * mean[1] * gains[1]
                    + 0.25 * mean[2] * gains[2];
                luma_row[bx] = lum.max(0.0);
                hf_row[bx] = if bal_cnt > 1 {
                    let m = bal_sum / bal_cnt as f32;
                    (bal_sq / bal_cnt as f32 - m * m).max(0.0)
                } else {
                    0.0
                };
                clip_row[bx] = is_clip;
            }
        });

    // On 2x2 Bayer, compute anti-aliased luminance using the separable 4-tap
    // `[1, 3, 3, 1] / 8` filter centered at `(2*bx + 0.5, 2*by + 0.5)`.
    // Its center of mass is exact, its even/odd sums are both 0.5 (exact
    // 25% R, 50% G, 25% B balance with zero CFA ripple), and its cos^3(pi*f)
    // frequency response suppresses near-Nyquist aliasing by 11-34x so global
    // and tile alignment never lock onto backwards-moving moire beat waves.
    if bin == 2
        && let Some(pattern) = &prepared.pattern
    {
        const W4: [f32; 4] = [0.125, 0.375, 0.375, 0.125];
        let (sw, sh) = (prepared.width, prepared.height);
        let samples = &prepared.samples;
        luma.par_chunks_mut(bw)
            .enumerate()
            .for_each(|(by, luma_row)| {
                let cy0 = (by * 2) as isize - 1;
                for (bx, slot) in luma_row.iter_mut().enumerate().take(bw) {
                    let cx0 = (bx * 2) as isize - 1;
                    let mut acc = 0.0f32;
                    for (dy, &wy) in W4.iter().enumerate() {
                        let sy = (cy0 + dy as isize).clamp(0, sh as isize - 1) as usize;
                        let srow = &samples[sy * sw..];
                        let mut rx = 0.0f32;
                        for (dx, &wx) in W4.iter().enumerate() {
                            let sx = (cx0 + dx as isize).clamp(0, sw as isize - 1) as usize;
                            let v = srow[sx];
                            if v.is_finite() {
                                let c = pattern.color_at(sy, sx).rgb_index().unwrap_or(1);
                                rx += wx * v * gains[c];
                            }
                        }
                        acc += wy * rx;
                    }
                    *slot = acc.max(0.0);
                }
            });
    }

    BinnedPlane {
        width: bw,
        height: bh,
        bin,
        rgb,
        luma,
        hf_var,
        clipped,
    }
}

/// Exposure-invariant frame sharpness score computed from the binned
/// log-luminance Laplacian energy (99.5th percentile square root, matching
/// [`crate::sharpness::focus_score`]'s quantile).
pub fn frame_sharpness(binned: &BinnedPlane) -> f32 {
    sharpness_from_luma(&binned.luma, binned.width, binned.height)
}

fn sharpness_from_luma(luma: &[f32], width: usize, height: usize) -> f32 {
    if width < 3 || height < 3 {
        return 0.0;
    }
    let mut map = sharpness::map(luma, width, height, 14.0, 2);
    let k = ((map.len() - 1) as f32 * sharpness::SCORE_QUANTILE).round() as usize;
    let (_, top, _) = map.select_nth_unstable_by(k, f32::total_cmp);
    top.max(0.0).sqrt()
}

/// Fast Stage 1 sharpness score directly from raw `frame.samples` (`U16` or
/// `F32`) over `frame.effective_crop()`.
///
/// Builds the same 2x2-binned (or 3x3 for X-Trans) white-balanced luminance
/// plane as [`bin_prepared`] without allocating a full-resolution `f32` buffer
/// or running noise estimation, hot-pixel repair, or DNG mosaic opcodes, then
/// evaluates the same log-Laplacian 99.5th percentile score as
/// [`frame_sharpness`].
pub fn score_raw_fast(frame: &RawFrame) -> Result<f32> {
    frame.validate()?;
    if let SensorLayout::Cfa(pattern) = &frame.layout
        && !develop::demosaics(pattern)
    {
        return Err(Error::Unsupported(format!(
            "burst merge does not support a {pattern} mosaic"
        )));
    }
    let profile = color::profile_from_frame(frame)?;
    let white_balance = color::resolve_white_balance(frame, &profile, WhitePoint::AsShot)?;
    let gains = white_balance.coefficients_f32();
    let crop = frame.effective_crop();
    let (width, height) = (crop.width, crop.height);

    let pattern = match &frame.layout {
        SensorLayout::Cfa(p) => {
            let shifted = p.shifted(crop.x, crop.y);
            if !shifted.is_rgb() {
                return Err(Error::Unsupported(format!(
                    "CFA with non-RGB filters: {shifted:?}"
                )));
            }
            Some(shifted)
        }
        SensorLayout::Linear | SensorLayout::Monochrome => None,
    };

    let bin = match &pattern {
        Some(p) if p.is_xtrans() => 3,
        _ => 2,
    };
    let bw = (width / bin).max(1);
    let bh = (height / bin).max(1);
    if bw < 3 || bh < 3 {
        return Ok(0.0);
    }

    let luma = match &frame.samples {
        Samples::U16(src) => bin_luma_direct(
            frame,
            crop,
            pattern.as_ref(),
            gains,
            bin,
            bw,
            bh,
            src,
            f32::from,
        ),
        Samples::F32(src) => bin_luma_direct(
            frame,
            crop,
            pattern.as_ref(),
            gains,
            bin,
            bw,
            bh,
            src,
            |v| v,
        ),
    };
    Ok(sharpness_from_luma(&luma, bw, bh))
}

#[allow(clippy::too_many_arguments)]
fn bin_luma_direct<T, F>(
    frame: &RawFrame,
    crop: Rect,
    pattern: Option<&CfaPattern>,
    gains: [f32; 3],
    bin: usize,
    bw: usize,
    bh: usize,
    src: &[T],
    to_f32: F,
) -> Vec<f32>
where
    T: Copy + Sync,
    F: Fn(T) -> f32 + Sync,
{
    let full_w = frame.width;
    let cpp = frame.channels;
    let (cw, ch) = (crop.width, crop.height);
    let black = &frame.levels.black;
    let white = &frame.levels.white;
    let deltas = frame.levels.black_deltas.as_ref();
    let col_ceil = deltas.map(|d| d.column_ceilings(black.width));
    let row_ceil = deltas.map(|d| d.row_ceilings(black.height));

    let norm_at = |sy: usize, sx: usize, ch_idx: usize| -> f32 {
        let raw = to_f32(src[(sy * full_w + sx) * cpp + ch_idx]);
        let b = black.at(sy, sx, ch_idx);
        if let (Some(d), Some(cc), Some(rc)) = (deltas, col_ceil.as_deref(), row_ceil.as_deref()) {
            let delta = d.column(sx) + d.row(sy);
            let ceiling = cc[sx % black.width] + rc[sy % black.height];
            let range = (white.at(sy, sx, ch_idx) - b - ceiling).max(f32::EPSILON);
            ((raw - b - delta) / range).min(1.0)
        } else {
            let range = (white.at(sy, sx, ch_idx) - b).max(f32::EPSILON);
            ((raw - b) / range).min(1.0)
        }
    };

    let mut luma = vec![0.0f32; bw * bh];

    // Fast 2x2 Bayer path: exact separable 4-tap `[1, 3, 3, 1] / 8`
    // anti-aliased luminance directly from raw samples, matching
    // `bin_prepared` without allocating a full-res `f32` plane.
    if bin == 2
        && let Some(pat) = pattern
        && pat.width == 2
        && pat.height == 2
    {
        const W4: [f32; 4] = [0.125, 0.375, 0.375, 0.125];
        let fast_levels = deltas.is_none() && black.width <= 2 && white.width <= 2 && cpp == 1;
        let pat_gains: [[f32; 2]; 2] = [
            [
                gains[pat.color_at(0, 0).rgb_index().unwrap_or(1)],
                gains[pat.color_at(0, 1).rgb_index().unwrap_or(1)],
            ],
            [
                gains[pat.color_at(1, 0).rgb_index().unwrap_or(1)],
                gains[pat.color_at(1, 1).rgb_index().unwrap_or(1)],
            ],
        ];

        luma.par_chunks_mut(bw).enumerate().for_each_init(
            || vec![0.0f32; cw],
            |vrow, (by, luma_row)| {
                let cy0 = (by * 2) as isize - 1;
                for (dy, &wy) in W4.iter().enumerate() {
                    let y_crop = (cy0 + dy as isize).clamp(0, ch as isize - 1) as usize;
                    let sy = crop.y + y_crop;
                    let g_row = pat_gains[y_crop & 1];
                    if fast_levels {
                        let b0 = black.at(sy, crop.x, 0);
                        let inv0 = 1.0 / (white.at(sy, crop.x, 0) - b0).max(f32::EPSILON);
                        let b1 = black.at(sy, crop.x + 1, 0);
                        let inv1 = 1.0 / (white.at(sy, crop.x + 1, 0) - b1).max(f32::EPSILON);
                        let s_row = &src[sy * full_w + crop.x..sy * full_w + crop.x + cw];
                        let (v_pairs, v_rem) = vrow.as_chunks_mut::<2>();
                        let (s_pairs, s_rem) = s_row.as_chunks::<2>();
                        if dy == 0 {
                            for (vp, sp) in v_pairs.iter_mut().zip(s_pairs) {
                                let r0 = to_f32(sp[0]);
                                let r1 = to_f32(sp[1]);
                                let v0 = if r0.is_finite() {
                                    ((r0 - b0) * inv0).min(1.0) * g_row[0]
                                } else {
                                    0.0
                                };
                                let v1 = if r1.is_finite() {
                                    ((r1 - b1) * inv1).min(1.0) * g_row[1]
                                } else {
                                    0.0
                                };
                                vp[0] = wy * v0;
                                vp[1] = wy * v1;
                            }
                            if let (Some(vp), Some(&sp)) = (v_rem.first_mut(), s_rem.first()) {
                                let r0 = to_f32(sp);
                                let v0 = if r0.is_finite() {
                                    ((r0 - b0) * inv0).min(1.0) * g_row[0]
                                } else {
                                    0.0
                                };
                                *vp = wy * v0;
                            }
                        } else {
                            for (vp, sp) in v_pairs.iter_mut().zip(s_pairs) {
                                let r0 = to_f32(sp[0]);
                                let r1 = to_f32(sp[1]);
                                let v0 = if r0.is_finite() {
                                    ((r0 - b0) * inv0).min(1.0) * g_row[0]
                                } else {
                                    0.0
                                };
                                let v1 = if r1.is_finite() {
                                    ((r1 - b1) * inv1).min(1.0) * g_row[1]
                                } else {
                                    0.0
                                };
                                vp[0] += wy * v0;
                                vp[1] += wy * v1;
                            }
                            if let (Some(vp), Some(&sp)) = (v_rem.first_mut(), s_rem.first()) {
                                let r0 = to_f32(sp);
                                let v0 = if r0.is_finite() {
                                    ((r0 - b0) * inv0).min(1.0) * g_row[0]
                                } else {
                                    0.0
                                };
                                *vp += wy * v0;
                            }
                        }
                    } else {
                        for (x_crop, slot) in vrow.iter_mut().enumerate().take(cw) {
                            let v = norm_at(sy, crop.x + x_crop, 0);
                            let val = if v.is_finite() {
                                v * g_row[x_crop & 1]
                            } else {
                                0.0
                            };
                            if dy == 0 {
                                *slot = wy * val;
                            } else {
                                *slot += wy * val;
                            }
                        }
                    }
                }

                let last_x = cw - 1;
                luma_row[0] = (W4[0] * vrow[0]
                    + W4[1] * vrow[0]
                    + W4[2] * vrow[last_x.min(1)]
                    + W4[3] * vrow[last_x.min(2)])
                .max(0.0);
                for (i, slot) in luma_row[1..bw - 1].iter_mut().enumerate() {
                    let cx0 = 2 * (i + 1) - 1;
                    *slot = (W4[0] * vrow[cx0]
                        + W4[1] * vrow[cx0 + 1]
                        + W4[2] * vrow[cx0 + 2]
                        + W4[3] * vrow[cx0 + 3])
                        .max(0.0);
                }
                let cx_last = (bw - 1) * 2 - 1;
                luma_row[bw - 1] = (W4[0] * vrow[cx_last]
                    + W4[1] * vrow[(cx_last + 1).min(last_x)]
                    + W4[2] * vrow[(cx_last + 2).min(last_x)]
                    + W4[3] * vrow[(cx_last + 3).min(last_x)])
                .max(0.0);
            },
        );
        return luma;
    }

    // General path: X-Trans (3x3), non-Bayer RGB CFA (2x2), monochrome (2x2),
    // or 3-channel Linear RGB (2x2).
    let mono = matches!(frame.layout, SensorLayout::Monochrome);
    let mono_gain = 0.25 * gains[0] + 0.50 * gains[1] + 0.25 * gains[2];
    luma.par_chunks_mut(bw)
        .enumerate()
        .for_each(|(by, luma_row)| {
            let y0 = by * bin;
            let y1 = (y0 + bin).min(ch);
            for (bx, slot) in luma_row.iter_mut().enumerate().take(bw) {
                let x0 = bx * bin;
                let x1 = (x0 + bin).min(cw);
                if let Some(pat) = pattern {
                    let mut sum = [0.0f32; 3];
                    let mut cnt = [0u32; 3];
                    for y in y0..y1 {
                        let sy = crop.y + y;
                        for x in x0..x1 {
                            let v = norm_at(sy, crop.x + x, 0);
                            if v.is_finite() {
                                let c = pat.color_at(y, x).rgb_index().unwrap_or(1);
                                sum[c] += v;
                                cnt[c] += 1;
                            }
                        }
                    }
                    let mean = [0, 1, 2].map(|c| {
                        if cnt[c] > 0 {
                            sum[c] / cnt[c] as f32
                        } else {
                            0.0
                        }
                    });
                    let lum = 0.25 * mean[0] * gains[0]
                        + 0.50 * mean[1] * gains[1]
                        + 0.25 * mean[2] * gains[2];
                    *slot = lum.max(0.0);
                } else if mono {
                    let mut sum = 0.0f32;
                    let mut cnt = 0u32;
                    for y in y0..y1 {
                        let sy = crop.y + y;
                        for x in x0..x1 {
                            let v = norm_at(sy, crop.x + x, 0);
                            if v.is_finite() {
                                sum += v;
                                cnt += 1;
                            }
                        }
                    }
                    let mean = if cnt > 0 { sum / cnt as f32 } else { 0.0 };
                    *slot = (mean * mono_gain).max(0.0);
                } else {
                    let mut sum = [0.0f32; 3];
                    let mut cnt = [0u32; 3];
                    for y in y0..y1 {
                        let sy = crop.y + y;
                        for x in x0..x1 {
                            let sx = crop.x + x;
                            for c in 0..3 {
                                let v = norm_at(sy, sx, c);
                                if v.is_finite() {
                                    sum[c] += v;
                                    cnt[c] += 1;
                                }
                            }
                        }
                    }
                    let mean = [0, 1, 2].map(|c| {
                        if cnt[c] > 0 {
                            sum[c] / cnt[c] as f32
                        } else {
                            0.0
                        }
                    });
                    let lum = 0.25 * mean[0] * gains[0]
                        + 0.50 * mean[1] * gains[1]
                        + 0.25 * mean[2] * gains[2];
                    *slot = lum.max(0.0);
                }
            }
        });
    luma
}

/// Per-binned-pixel smoothed sharpness map for tile-level Lucky Imaging.
pub fn tile_sharpness(binned: &BinnedPlane, tile_size: usize) -> Vec<f32> {
    if binned.width < 3 || binned.height < 3 {
        return vec![1.0; binned.width * binned.height];
    }
    let radius = (tile_size / 2).max(2);
    let map = sharpness::map(&binned.luma, binned.width, binned.height, 14.0, radius);
    map.into_par_iter().map(|v| v.max(0.0).sqrt()).collect()
}

/// Select the reference frame index according to `options`:
/// - Explicit `options.reference` if given.
/// - Sharpest frame otherwise.
pub fn select_reference(
    scores: &[f32],
    _exif: &[Option<f64>],
    options: &BurstOptions,
) -> Result<usize> {
    let n = scores.len();
    if n == 0 {
        return Err(Error::Unsupported(
            "burst merge needs at least one frame".into(),
        ));
    }
    if let Some(r) = options.reference {
        if r >= n {
            return Err(Error::Unsupported(format!(
                "reference frame {r} is out of range for {n} frames"
            )));
        }
        return Ok(r);
    }
    Ok((0..n)
        .max_by(|&a, &b| scores[a].total_cmp(&scores[b]).then(b.cmp(&a)))
        .unwrap_or(0))
}

/// Compute per-frame Lucky Imaging weights from frame sharpness scores.
///
/// Frames whose sharpness is below `cutoff * max_score` are rejected
/// (`weight = 0.0`), except the reference frame which always keeps a positive
/// weight. Surviving frames receive weight `(score / max_score)^2`.
pub fn lucky_weights(scores: &[f32], reference: usize, cutoff: f32) -> Vec<f32> {
    let peak = scores.iter().copied().fold(0.0f32, f32::max);
    if peak <= 0.0 {
        return vec![1.0; scores.len()];
    }
    scores
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let rel = (s / peak).clamp(0.0, 1.0);
            if i == reference {
                (rel * rel).max(0.25)
            } else if rel < cutoff {
                0.0
            } else {
                rel * rel
            }
        })
        .collect()
}

/// Measure exposure ratio `alt / ref` from two binned proxy planes using the
/// median ratio over unclipped midtone pixels in `(LOW, KNEE)`.
pub fn refine_exposure_binned(ref_bin: &BinnedPlane, alt_bin: &BinnedPlane) -> Option<Measured> {
    if (ref_bin.width, ref_bin.height) != (alt_bin.width, alt_bin.height) {
        return None;
    }
    let n = ref_bin.width * ref_bin.height;
    let stride = if n > 200_000 { 5 } else { 1 };
    let min_samples = MIN_SAMPLES.min(n / 8).max(32);
    let mut ratios: Vec<f32> = (0..n)
        .into_par_iter()
        .step_by(stride)
        .filter_map(|i| {
            if ref_bin.clipped[i] || alt_bin.clipped[i] {
                return None;
            }
            let a = merge::luma(&ref_bin.rgb[i * 3..i * 3 + 3]);
            let b = merge::luma(&alt_bin.rgb[i * 3..i * 3 + 3]);
            (a > LOW && b > LOW && a < KNEE && b < KNEE).then(|| b / a)
        })
        .collect();
    if ratios.len() < min_samples {
        return None;
    }
    let mid = ratios.len() / 2;
    ratios.select_nth_unstable_by(mid, f32::total_cmp);
    let ratio = f64::from(ratios[mid]);
    (ratio.is_finite() && ratio > 0.0).then_some(Measured {
        ratio,
        samples: ratios.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::monochrome_white_balance;

    fn bin_bayer_reference(prepared: &SignedPrepared) -> BinnedPlane {
        let pattern = prepared.pattern.as_ref().expect("Bayer pattern");
        let bin = 2usize;
        let bw = (prepared.width / bin).max(1);
        let bh = (prepared.height / bin).max(1);
        let gains = prepared.gains;

        let mut rgb = vec![0.0f32; bw * bh * 3];
        let mut luma = vec![0.0f32; bw * bh];
        let mut hf_var = vec![0.0f32; bw * bh];
        let mut clipped = vec![false; bw * bh];

        for by in 0..bh {
            let y0 = by * bin;
            let y1 = (y0 + bin).min(prepared.height);
            for bx in 0..bw {
                let x0 = bx * bin;
                let x1 = (x0 + bin).min(prepared.width);
                let mut sum = [0.0f32; 3];
                let mut cnt = [0u32; 3];
                let mut bal_sum = 0.0f32;
                let mut bal_sq = 0.0f32;
                let mut bal_cnt = 0u32;
                let mut is_clip = false;
                for y in y0..y1 {
                    let srow = &prepared.samples[y * prepared.width..];
                    for (x, &v) in srow.iter().enumerate().take(x1).skip(x0) {
                        if !v.is_finite() || v >= CLIP {
                            is_clip = true;
                        }
                        let c = pattern.color_at(y, x).rgb_index().unwrap_or(1);
                        if v.is_finite() {
                            sum[c] += v;
                            cnt[c] += 1;
                            let bv = v * gains[c];
                            bal_sum += bv;
                            bal_sq += bv * bv;
                            bal_cnt += 1;
                        }
                    }
                }
                let mean = [0, 1, 2].map(|c| {
                    if cnt[c] > 0 {
                        sum[c] / cnt[c] as f32
                    } else {
                        0.0
                    }
                });
                let idx = by * bw + bx;
                rgb[idx * 3..idx * 3 + 3].copy_from_slice(&mean);
                hf_var[idx] = if bal_cnt > 1 {
                    let m = bal_sum / bal_cnt as f32;
                    (bal_sq / bal_cnt as f32 - m * m).max(0.0)
                } else {
                    0.0
                };
                clipped[idx] = is_clip;
            }
        }

        const W4: [f32; 4] = [0.125, 0.375, 0.375, 0.125];
        let (sw, sh) = (prepared.width, prepared.height);
        for by in 0..bh {
            let cy0 = (by * 2) as isize - 1;
            for bx in 0..bw {
                let cx0 = (bx * 2) as isize - 1;
                let mut acc = 0.0f32;
                for (dy, &wy) in W4.iter().enumerate() {
                    let sy = (cy0 + dy as isize).clamp(0, sh as isize - 1) as usize;
                    let srow = &prepared.samples[sy * sw..];
                    let mut rx = 0.0f32;
                    for (dx, &wx) in W4.iter().enumerate() {
                        let sx = (cx0 + dx as isize).clamp(0, sw as isize - 1) as usize;
                        let v = srow[sx];
                        if v.is_finite() {
                            let c = pattern.color_at(sy, sx).rgb_index().unwrap_or(1);
                            rx += wx * v * gains[c];
                        }
                    }
                    acc += wy * rx;
                }
                luma[by * bw + bx] = acc.max(0.0);
            }
        }

        BinnedPlane {
            width: bw,
            height: bh,
            bin,
            rgb,
            luma,
            hf_var,
            clipped,
        }
    }

    #[test]
    fn bayer_fast_path_bin_prepared_matches_reference() {
        let gains = [2.05, 1.0, 1.65];
        let patterns = [
            CfaPattern::rggb(),
            CfaPattern::rggb().shifted(1, 0),
            CfaPattern::rggb().shifted(0, 1),
            CfaPattern::rggb().shifted(1, 1),
        ];

        for &(sw, sh) in &[(24usize, 18usize), (25, 19), (2, 2), (4, 4), (5, 3)] {
            for pattern in &patterns {
                let mut samples = vec![0.0f32; sw * sh];
                for y in 0..sh {
                    for x in 0..sw {
                        let v = -0.02
                            + 0.45 * ((x as f32 * 0.37 + y as f32 * 0.29).sin() * 0.5 + 0.5)
                            + if (x + y).is_multiple_of(11) {
                                0.60
                            } else {
                                0.0
                            };
                        samples[y * sw + x] = v.min(1.0);
                    }
                }
                if sw >= 5 && sh >= 3 {
                    samples[sw + 2] = f32::NAN;
                    samples[2 * sw + 3] = f32::INFINITY;
                }
                let prep = SignedPrepared {
                    samples,
                    width: sw,
                    height: sh,
                    channels: 1,
                    pattern: Some(pattern.clone()),
                    gains,
                    white_balance: monochrome_white_balance().expect("white balance"),
                    noise: NoiseModel {
                        a: [2e-5; 3],
                        b: [4e-6; 3],
                    },
                    monochrome: false,
                    ca_stats: None,
                };

                let got = bin_prepared(&prep);
                let want = bin_bayer_reference(&prep);
                assert_eq!(
                    (got.width, got.height, got.bin),
                    (want.width, want.height, want.bin)
                );
                assert_eq!(got.clipped, want.clipped);
                for (i, (&g, &w)) in got.rgb.iter().zip(&want.rgb).enumerate() {
                    assert!((g - w).abs() < 1e-6, "rgb mismatch at {i}: {g} vs {w}");
                }
                for (i, (&g, &w)) in got.luma.iter().zip(&want.luma).enumerate() {
                    assert!(
                        (g - w).abs() < 1e-6,
                        "luma mismatch at {i} ({sw}x{sh}): {g} vs {w}"
                    );
                }
                for (i, (&g, &w)) in got.hf_var.iter().zip(&want.hf_var).enumerate() {
                    assert!((g - w).abs() < 1e-6, "hf_var mismatch at {i}: {g} vs {w}");
                }
            }
        }
    }
}
