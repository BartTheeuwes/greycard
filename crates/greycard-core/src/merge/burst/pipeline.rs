//! Pure-CPU reference driver for the five-stage burst pipeline in
//! `greycard-core`.
//!
//! Consumers that stream large RAW files from disk (`greycard-engine`) call
//! the stage primitives (`prepare`, `align`, `tileflow`, `flicker`, `splat`,
//! `wiener`, `temporal`) one frame at a time with bounded memory.
//! [`merge_burst`] composes the exact same primitives over in-memory
//! [`RawFrame`] slices for unit tests, synthetic benchmarks, and single-call
//! CPU usage.

use super::align::{self, AlignmentRef, FrameAlignment};
use super::flicker;
use super::prepare::{
    BinnedPlane, SignedPrepared, bin_prepared, demosaic_signed, frame_sharpness, lucky_weights,
    neutralize_clipped_highlights, prepare_signed, prepare_signed_with_noise,
    refine_exposure_binned, select_reference, tile_sharpness,
};
use super::splat::{
    KernelParams, RobustnessParams, RobustnessRef, SplatAccumulator, compute_robustness_with_ref,
    estimate_kernels_full,
};
use super::temporal::{
    DEFAULT_STRIP_BUDGET, MaxAccumulator, MeanAccumulator, TemporalFrame, TemporalFrameMeta,
    cfa_clip_mask, fuse_remove_movers_strips,
};
use super::wiener::{
    TileWienerAccumulator, extract_wiener_planes, join_bayer_planes, join_rgb_planes,
    split_bayer_planes, split_rgb_planes,
};
use super::{AlignmentMode, BurstOptions, FusionMode};
use crate::develop::DemosaicMethod;
use crate::develop::noise::NoiseModel;
use crate::error::{Error, Result};
use crate::image::CameraImage;
use crate::merge::{self, Measured, Noise};
use crate::raw::RawFrame;
use crate::register::Kernel;

/// Per-frame diagnostics produced by a burst merge.
#[derive(Debug, Clone)]
pub struct BurstFrameReport {
    pub index: usize,
    pub sharpness: f32,
    pub weight: f32,
    pub dropped_blur: bool,
    pub exif_exposure: Option<f64>,
    pub measured_exposure: Option<Measured>,
    pub exposure: f64,
    pub alignment: FrameAlignment,
    pub noise: Noise,
    /// Mean robustness `R in [0, 1]` for `KernelSplat`; `None` for other modes.
    pub mean_robustness: Option<f32>,
    /// Detected row-wise LED flicker RMS amplitude when `suppress_flicker` ran.
    pub flicker_rms: Option<f32>,
}

/// Output of the pure-CPU burst merge driver.
#[derive(Debug, Clone)]
pub struct BurstResult {
    /// Linear camera-space RGB on the reference frame's scale. Signed negative
    /// read noise may remain in deep shadows; [`crate::dng::write_merged_dng`]
    /// clamps only at final DNG encode.
    pub image: CameraImage,
    pub reference: usize,
    pub gains: [f32; 3],
    pub white_balance: rawcolor::WhiteBalance,
    pub headroom: f32,
    pub noise_profile: [f64; 2],
    pub all_clipped: usize,
    pub effective_frames: f32,
    pub frames: Vec<BurstFrameReport>,
    pub ca_applied: bool,
}

/// Run the full five-stage burst pipeline on `frames` using `options` and
/// `demosaic` (used for single-pass post-stack demosaicing and `KernelSplat`
/// motion-region fallback).
pub fn merge_burst(
    frames: &[RawFrame],
    options: &BurstOptions,
    demosaic: DemosaicMethod,
) -> Result<BurstResult> {
    options.validate()?;
    let n = frames.len();
    if n < 2 {
        return Err(Error::Unsupported(format!(
            "burst merge requires at least 2 frames; got {n}"
        )));
    }
    let (w0, h0) = (frames[0].width, frames[0].height);
    for (k, f) in frames.iter().enumerate().skip(1) {
        if (f.width, f.height) != (w0, h0) {
            return Err(Error::Unsupported(format!(
                "frame {k} is {}x{}, expected {w0}x{h0}",
                f.width, f.height
            )));
        }
        if f.make != frames[0].make || f.model != frames[0].model {
            return Err(Error::Unsupported(
                "burst merge requires frames from one camera body".into(),
            ));
        }
    }

    // Stage 0 + Stage 1 pass: prepare signed frames (before CA), bin, and score.
    let exif_abs: Vec<Option<f64>> = frames
        .iter()
        .map(|f| merge::exif_exposure(&f.shot))
        .collect();
    let mut prepared: Vec<SignedPrepared> = Vec::with_capacity(n);
    let mut binned: Vec<BinnedPlane> = Vec::with_capacity(n);
    let mut scores: Vec<f32> = Vec::with_capacity(n);

    for frame in frames {
        let (prep, _) = prepare_signed(frame, None, false, true, true)?;
        let bin = bin_prepared(&prep);
        let score = frame_sharpness(&bin);
        prepared.push(prep);
        binned.push(bin);
        scores.push(score);
    }

    let reference = select_reference(&scores, &exif_abs, options)?;
    let ref_width = prepared[reference].width;
    let ref_height = prepared[reference].height;
    let ref_gains = prepared[reference].gains;
    let ref_wb = prepared[reference].white_balance;

    // Fit CA once on the reference and apply to every frame.
    let (ref_prep_ca, ca_fit) = prepare_signed_with_noise(
        &frames[reference],
        None,
        true,
        true,
        true,
        Some(prepared[reference].noise),
    )?;
    let ca_applied = ca_fit.is_some();
    if ca_applied {
        prepared[reference] = ref_prep_ca;
        binned[reference] = bin_prepared(&prepared[reference]);
        if let Some(fit) = ca_fit.as_ref() {
            for k in 0..n {
                if k == reference {
                    continue;
                }
                let (p, _) = prepare_signed_with_noise(
                    &frames[k],
                    Some(fit),
                    false,
                    true,
                    true,
                    Some(prepared[k].noise),
                )?;
                binned[k] = bin_prepared(&p);
                prepared[k] = p;
            }
        }
    }

    // Lucky Imaging frame weights.
    let frame_weights = if options.lucky_imaging {
        lucky_weights(&scores, reference, options.lucky_cutoff)
    } else {
        vec![1.0; n]
    };

    // Relative EXIF exposures, ISO scaling, and noise models.
    let ref_exif = exif_abs[reference];
    let exif_rel: Vec<Option<f64>> = exif_abs.iter().map(|e| Some((*e)? / ref_exif?)).collect();
    let ref_iso = frames[reference].shot.iso;
    let iso_rel: Vec<f64> = frames
        .iter()
        .map(|f| match (f.shot.iso, ref_iso) {
            (Some(a), Some(b)) if a > 0 && b > 0 => f64::from(a) / f64::from(b),
            _ => 1.0,
        })
        .collect();

    let ref_model = prepared[reference].noise;
    let frame_models: Vec<NoiseModel> = (0..n)
        .map(|k| scale_noise_model(&ref_model, iso_rel[k] as f32))
        .collect();
    let ref_noise = prepared[reference].scalar_noise();
    let frame_noises: Vec<Noise> = (0..n)
        .map(|k| ref_noise.at_iso(iso_rel[k] as f32))
        .collect();

    let mut measured: Vec<Option<Measured>> = vec![None; n];
    let mut exposures = vec![1.0f64; n];
    let mut alignments: Vec<FrameAlignment> = vec![FrameAlignment::identity(); n];
    let mut flicker_rms: Vec<Option<f32>> = vec![None; n];
    let mut mean_robustness: Vec<Option<f32>> = vec![None; n];

    // Precompute reference-frame alignment pyramids and tile Hessians once.
    let align_ref = AlignmentRef::new(
        options.alignment,
        &binned[reference],
        ref_width,
        ref_height,
        &ref_model,
        ref_gains,
        options.tile_size,
    );

    // Stage 2 (alignment) + Stage 3 (exposure refinement + optional flicker removal).
    for k in 0..n {
        if k == reference {
            continue;
        }
        let m = if options.extend_dr {
            refine_exposure_binned(&binned[reference], &binned[k])
        } else {
            None
        };
        measured[k] = m;
        let rough_e = if options.extend_dr {
            m.map(|x| x.ratio).or(exif_rel[k]).unwrap_or(1.0)
        } else {
            1.0
        };
        exposures[k] = rough_e;

        let mut al = align::fit_alignment_with_ref(
            &align_ref,
            &binned[reference],
            &binned[k],
            rough_e,
            &ref_model,
            ref_gains,
        );

        if options.suppress_flicker
            && let Some(curve) = flicker::estimate_row_flicker(
                &binned[reference],
                &binned[k],
                &al,
                rough_e,
                ref_height,
            )
        {
            flicker_rms[k] = Some(curve.rms_amplitude);
            flicker::apply_row_flicker(&mut prepared[k], &curve);
            binned[k] = bin_prepared(&prepared[k]);
            // Re-fit local tile flow cleanly now that horizontal flicker banding is gone.
            if options.alignment == AlignmentMode::TileFlow {
                al = align::fit_alignment_with_ref(
                    &align_ref,
                    &binned[reference],
                    &binned[k],
                    rough_e,
                    &ref_model,
                    ref_gains,
                );
            }
        }

        alignments[k] = al;
    }

    let metas: Vec<TemporalFrameMeta> = (0..n)
        .map(|k| TemporalFrameMeta {
            exposure: exposures[k],
            noise: frame_noises[k],
            weight: frame_weights[k],
            extend_dr: options.extend_dr,
        })
        .collect();

    let tile_maps: Option<Vec<Vec<f32>>> = if options.lucky_imaging {
        let raw_maps: Vec<Vec<f32>> = binned
            .iter()
            .map(|b| tile_sharpness(b, options.tile_size))
            .collect();
        let len = raw_maps[0].len();
        let mut peaks = vec![1e-6f32; len];
        for (k, m) in raw_maps.iter().enumerate() {
            if frame_weights[k] <= 0.0 {
                continue;
            }
            for (p, &v) in peaks.iter_mut().zip(m) {
                *p = p.max(v);
            }
        }
        let norm: Vec<Vec<f32>> = raw_maps
            .into_iter()
            .map(|m| {
                m.into_iter()
                    .zip(&peaks)
                    .map(|(v, &p)| {
                        let r = (v / p).clamp(0.0, 1.0);
                        r * r
                    })
                    .collect()
            })
            .collect();
        Some(norm)
    } else {
        None
    };

    let darkest = (0..n)
        .filter(|&k| frame_weights[k] > 0.0)
        .min_by(|&a, &b| exposures[a].total_cmp(&exposures[b]).then(a.cmp(&b)))
        .unwrap_or(reference);

    let (mut image, all_clipped) = match options.fusion {
        FusionMode::KernelSplat => {
            let ref_rgb = demosaic_signed(&prepared[reference], demosaic)?;
            let kernels = estimate_kernels_full(
                &ref_rgb,
                ref_width,
                ref_height,
                &ref_model,
                ref_gains,
                n,
                options.scale,
                KernelParams::default(),
            );
            let mut acc = SplatAccumulator::new(
                ref_width,
                ref_height,
                options.scale,
                kernels,
                &ref_model,
                ref_gains,
            );
            // Reference frame contributes with R = 1.0 everywhere.
            acc.add_frame(
                &prepared[reference],
                &alignments[reference],
                None,
                1.0,
                frame_weights[reference],
                &frame_models[reference],
                options.extend_dr,
            );
            mean_robustness[reference] = Some(1.0);

            let (rw, rh, rbin) = (
                binned[reference].width,
                binned[reference].height,
                binned[reference].bin,
            );
            let rob_ref = RobustnessRef::new(&binned[reference]);
            for k in 0..n {
                if k == reference || frame_weights[k] <= 0.0 {
                    continue;
                }
                let (r_map, mean_r) = compute_robustness_with_ref(
                    &rob_ref,
                    &binned[reference],
                    &binned[k],
                    &alignments[k],
                    exposures[k],
                    &ref_model,
                    &frame_models[k],
                    options.robustness,
                    options.extend_dr,
                    RobustnessParams::default(),
                );
                mean_robustness[k] = Some(mean_r);
                acc.add_frame(
                    &prepared[k],
                    &alignments[k],
                    Some((&r_map, rw, rh, rbin)),
                    exposures[k],
                    frame_weights[k],
                    &frame_models[k],
                    options.extend_dr,
                );
            }
            (acc.finish_with_fallback(&ref_rgb, ref_width, ref_height), 0)
        }
        FusionMode::TileWiener => {
            let img = fuse_tile_wiener(
                &prepared,
                &alignments,
                &exposures,
                &frame_weights,
                &frame_models,
                reference,
                options,
                demosaic,
            )?;
            (img, 0)
        }
        FusionMode::Mean => {
            let (rgb, all_clipped) = fuse_mean(
                &prepared,
                &binned,
                &metas,
                &alignments,
                tile_maps.as_deref(),
                reference,
                darkest,
                options,
                demosaic,
            )?;
            (
                CameraImage::from_data(ref_width, ref_height, rgb)?,
                all_clipped,
            )
        }
        FusionMode::Max => {
            let (rgb, all_clipped) =
                fuse_max(&prepared, &metas, &alignments, reference, options, demosaic)?;
            (
                CameraImage::from_data(ref_width, ref_height, rgb)?,
                all_clipped,
            )
        }
        FusionMode::RemoveMovers(method) => {
            let (rgb, all_clipped) = fuse_remove_movers(
                &prepared,
                &metas,
                &alignments,
                reference,
                method,
                options,
                demosaic,
            )?;
            (
                CameraImage::from_data(ref_width, ref_height, rgb)?,
                all_clipped,
            )
        }
    };

    let min_exposure = if options.extend_dr {
        let m = (0..n)
            .filter(|&k| frame_weights[k] > 0.0)
            .map(|k| exposures[k])
            .fold(f64::INFINITY, f64::min)
            .min(1.0);
        if m < 0.98 { m } else { 1.0 }
    } else {
        1.0
    };
    neutralize_clipped_highlights(&mut image, ref_gains, min_exposure);

    let headroom = merge::headroom(&image, ref_gains);
    let noise_inputs: Vec<(f64, Noise)> = (0..n)
        .filter(|&k| frame_weights[k] > 0.0)
        .map(|k| (exposures[k], frame_noises[k]))
        .collect();
    let noise_profile = merge::noise_profile(&noise_inputs, headroom);

    // Effective frame count (Kish's N_eff = (sum w)^2 / sum(w^2)).
    let w_sum: f32 = frame_weights.iter().sum();
    let w_sq: f32 = frame_weights.iter().map(|w| w * w).sum();
    let effective_frames = if w_sq > 0.0 {
        (w_sum * w_sum) / w_sq
    } else {
        1.0
    };

    let frame_reports: Vec<BurstFrameReport> = (0..n)
        .map(|k| BurstFrameReport {
            index: k,
            sharpness: scores[k],
            weight: frame_weights[k],
            dropped_blur: options.lucky_imaging && frame_weights[k] <= 0.0,
            exif_exposure: exif_rel[k],
            measured_exposure: measured[k],
            exposure: exposures[k],
            alignment: alignments[k].clone(),
            noise: frame_noises[k],
            mean_robustness: mean_robustness[k],
            flicker_rms: flicker_rms[k],
        })
        .collect();

    Ok(BurstResult {
        image,
        reference,
        gains: ref_gains,
        white_balance: ref_wb,
        headroom,
        noise_profile,
        all_clipped,
        effective_frames,
        frames: frame_reports,
        ca_applied,
    })
}

pub fn scale_noise_model(model: &NoiseModel, iso_ratio: f32) -> NoiseModel {
    NoiseModel {
        a: model.a.map(|v| v * iso_ratio),
        b: model.b.map(|v| v * iso_ratio * iso_ratio),
    }
}

#[allow(clippy::too_many_arguments)]
fn fuse_tile_wiener(
    prepared: &[SignedPrepared],
    alignments: &[FrameAlignment],
    exposures: &[f64],
    frame_weights: &[f32],
    frame_models: &[NoiseModel],
    reference: usize,
    options: &BurstOptions,
    demosaic: DemosaicMethod,
) -> Result<CameraImage> {
    let ref_p = &prepared[reference];
    let (w, h) = (ref_p.width, ref_p.height);

    if let Some((pw, ph, ref_planes, colors, offsets)) = split_bayer_planes(ref_p) {
        let mut acc = TileWienerAccumulator::new(
            pw,
            ph,
            ref_planes,
            colors,
            2.0,
            offsets,
            options.tile_size,
            &frame_models[reference],
            frame_weights[reference],
            options.robustness,
        );
        for k in 0..prepared.len() {
            if k == reference || frame_weights[k] <= 0.0 {
                continue;
            }
            let alt_planes = extract_wiener_planes(&prepared[k], true, demosaic)?;
            acc.add_alternate(
                &alt_planes,
                &alignments[k],
                exposures[k],
                frame_weights[k],
                &frame_models[k],
                options.extend_dr,
            );
        }
        let merged_planes = acc.finish();
        let merged_cfa = join_bayer_planes(&merged_planes, pw, ph, &ref_p.samples, w, h);
        let merged_prep = SignedPrepared {
            samples: merged_cfa,
            ..ref_p.clone()
        };
        let rgb = demosaic_signed(&merged_prep, demosaic)?;
        return CameraImage::from_data(w, h, rgb);
    }

    // X-Trans, monochrome, or linear RGB: run 2-D FFT Wiener merge on signed RGB planes.
    let ref_rgb = demosaic_signed(ref_p, demosaic)?;
    let ref_planes = split_rgb_planes(&ref_rgb, w, h);
    let mut acc = TileWienerAccumulator::new(
        w,
        h,
        ref_planes,
        vec![0, 1, 2],
        1.0,
        vec![(0.0, 0.0); 3],
        options.tile_size,
        &frame_models[reference],
        frame_weights[reference],
        options.robustness,
    );
    for k in 0..prepared.len() {
        if k == reference || frame_weights[k] <= 0.0 {
            continue;
        }
        let alt_planes = extract_wiener_planes(&prepared[k], false, demosaic)?;
        acc.add_alternate(
            &alt_planes,
            &alignments[k],
            exposures[k],
            frame_weights[k],
            &frame_models[k],
            options.extend_dr,
        );
    }
    let merged_planes = acc.finish();
    Ok(join_rgb_planes(&merged_planes, w, h))
}

#[allow(clippy::too_many_arguments)]
fn fuse_mean(
    prepared: &[SignedPrepared],
    binned: &[BinnedPlane],
    metas: &[TemporalFrameMeta],
    alignments: &[FrameAlignment],
    tile_maps: Option<&[Vec<f32>]>,
    reference: usize,
    darkest: usize,
    options: &BurstOptions,
    demosaic: DemosaicMethod,
) -> Result<(Vec<f32>, usize)> {
    let ref_p = &prepared[reference];
    let (w, h) = (ref_p.width, ref_p.height);
    let (tw, th, bin) = (
        binned[reference].width,
        binned[reference].height,
        binned[reference].bin,
    );

    if options.alignment == AlignmentMode::None && ref_p.pattern.is_some() {
        let mut acc = MeanAccumulator::new(w, h, 1);
        for k in 0..prepared.len() {
            if metas[k].weight <= 0.0 {
                continue;
            }
            let mask = cfa_clip_mask(&prepared[k].samples);
            let tile = tile_maps.map(|maps| (maps[k].as_slice(), tw, th, bin));
            acc.add(&TemporalFrame {
                data: &prepared[k].samples,
                mask: &mask,
                meta: metas[k],
                tile_weights: tile,
            });
        }
        let darkest_mask = vec![false; w * h];
        let all_clipped = acc.fill_clipped(&TemporalFrame {
            data: &prepared[darkest].samples,
            mask: &darkest_mask,
            meta: metas[darkest],
            tile_weights: None,
        });
        let merged_cfa = acc.finish();
        let merged_prep = SignedPrepared {
            samples: merged_cfa,
            ..ref_p.clone()
        };
        return Ok((demosaic_signed(&merged_prep, demosaic)?, all_clipped));
    }

    let mut acc = MeanAccumulator::new(w, h, 3);
    let mut darkest_rgb: Option<Vec<f32>> = None;
    for k in 0..prepared.len() {
        if metas[k].weight <= 0.0 {
            continue;
        }
        let rgb = demosaic_signed(&prepared[k], demosaic)?;
        let (rgb, mask) = if k != reference
            && (alignments[k].corner_motion >= 1e-4 || alignments[k].tile_flow.is_some())
        {
            align::warp_rgb_signed_aligned(&rgb, w, h, &alignments[k], Kernel::Lanczos3)
        } else {
            let m = merge::clip_mask(&rgb, w, h);
            (rgb, m)
        };
        let tile = tile_maps.map(|maps| (maps[k].as_slice(), tw, th, bin));
        acc.add(&TemporalFrame {
            data: &rgb,
            mask: &mask,
            meta: metas[k],
            tile_weights: tile,
        });
        if k == darkest {
            darkest_rgb = Some(rgb);
        }
    }
    let all_clipped = if let Some(drgb) = darkest_rgb {
        let none = vec![false; w * h];
        acc.fill_clipped(&TemporalFrame {
            data: &drgb,
            mask: &none,
            meta: metas[darkest],
            tile_weights: None,
        })
    } else {
        0
    };
    Ok((acc.finish(), all_clipped))
}

fn fuse_max(
    prepared: &[SignedPrepared],
    metas: &[TemporalFrameMeta],
    alignments: &[FrameAlignment],
    reference: usize,
    options: &BurstOptions,
    demosaic: DemosaicMethod,
) -> Result<(Vec<f32>, usize)> {
    let ref_p = &prepared[reference];
    let (w, h) = (ref_p.width, ref_p.height);

    if options.alignment == AlignmentMode::None && ref_p.pattern.is_some() {
        let mut acc = MaxAccumulator::new(w, h, 1);
        for k in 0..prepared.len() {
            if metas[k].weight <= 0.0 {
                continue;
            }
            let mask = cfa_clip_mask(&prepared[k].samples);
            acc.add(&TemporalFrame {
                data: &prepared[k].samples,
                mask: &mask,
                meta: metas[k],
                tile_weights: None,
            });
        }
        let merged_cfa = acc.finish();
        let merged_prep = SignedPrepared {
            samples: merged_cfa,
            ..ref_p.clone()
        };
        return Ok((demosaic_signed(&merged_prep, demosaic)?, 0));
    }

    let mut acc = MaxAccumulator::new(w, h, 3);
    for k in 0..prepared.len() {
        if metas[k].weight <= 0.0 {
            continue;
        }
        let rgb = demosaic_signed(&prepared[k], demosaic)?;
        let (rgb, mask) = if k != reference
            && (alignments[k].corner_motion >= 1e-4 || alignments[k].tile_flow.is_some())
        {
            align::warp_rgb_signed_aligned(&rgb, w, h, &alignments[k], Kernel::Lanczos3)
        } else {
            let m = merge::clip_mask(&rgb, w, h);
            (rgb, m)
        };
        acc.add(&TemporalFrame {
            data: &rgb,
            mask: &mask,
            meta: metas[k],
            tile_weights: None,
        });
    }
    Ok((acc.finish(), 0))
}

fn fuse_remove_movers(
    prepared: &[SignedPrepared],
    metas: &[TemporalFrameMeta],
    alignments: &[FrameAlignment],
    reference: usize,
    method: super::MoverMethod,
    options: &BurstOptions,
    demosaic: DemosaicMethod,
) -> Result<(Vec<f32>, usize)> {
    let ref_p = &prepared[reference];
    let (w, h) = (ref_p.width, ref_p.height);

    if options.alignment == AlignmentMode::None && ref_p.pattern.is_some() {
        let masks: Vec<Vec<bool>> = prepared.iter().map(|p| cfa_clip_mask(&p.samples)).collect();
        let merged_cfa = fuse_remove_movers_strips(
            w,
            h,
            1,
            metas,
            method,
            DEFAULT_STRIP_BUDGET,
            |k, y0, y1| {
                let d = prepared[k].samples[y0 * w..y1 * w].to_vec();
                let m = masks[k][y0 * w..y1 * w].to_vec();
                Ok((d, m))
            },
        )?;
        let merged_prep = SignedPrepared {
            samples: merged_cfa,
            ..ref_p.clone()
        };
        return Ok((demosaic_signed(&merged_prep, demosaic)?, 0));
    }

    let mut aligned_frames: Vec<(Vec<f32>, Vec<bool>)> = Vec::with_capacity(prepared.len());
    for k in 0..prepared.len() {
        let rgb = demosaic_signed(&prepared[k], demosaic)?;
        let pair = if k != reference
            && (alignments[k].corner_motion >= 1e-4 || alignments[k].tile_flow.is_some())
        {
            align::warp_rgb_signed_aligned(&rgb, w, h, &alignments[k], Kernel::Lanczos3)
        } else {
            let m = merge::clip_mask(&rgb, w, h);
            (rgb, m)
        };
        aligned_frames.push(pair);
    }

    let merged_rgb =
        fuse_remove_movers_strips(w, h, 3, metas, method, DEFAULT_STRIP_BUDGET, |k, y0, y1| {
            let d = aligned_frames[k].0[y0 * w * 3..y1 * w * 3].to_vec();
            let m = aligned_frames[k].1[y0 * w..y1 * w].to_vec();
            Ok((d, m))
        })?;
    Ok((merged_rgb, 0))
}
