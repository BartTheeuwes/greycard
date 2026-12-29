//! Pure-CPU reference driver for `Merge to denoise` (`clean-1x` `KernelSplat`)
//! in `greycard-core`.
//!
//! Consumers that stream large RAW files from disk (`greycard-engine`) call
//! the stage primitives (`prepare`, `align`, `tileflow`, `splat`) one frame at
//! a time with bounded memory. [`merge_burst`] composes the exact same
//! primitives over in-memory [`RawFrame`] slices for unit tests and single-call
//! CPU usage.

use super::align::{self, AlignmentRef, FrameAlignment};
use super::prepare::{
    BinnedPlane, SignedPrepared, bin_prepared, brightest_sample, demosaic_signed, frame_sharpness,
    prepare_signed, prepare_signed_with_noise, reconstruct_highlights_signed, select_reference,
};
use super::splat::{
    RobustnessParams, RobustnessRef, SplatAccumulator, compute_robustness_with_ref_and_dark_anchor,
    estimate_kernels_full, kernel_params_for_burst,
};
use super::{BurstOptions, FusionMode};
use crate::develop::DemosaicMethod;
use crate::develop::noise::NoiseModel;
use crate::error::{Error, Result};
use crate::image::CameraImage;
use crate::merge::{self, Noise};
use crate::raw::RawFrame;

/// Per-frame diagnostics produced by a burst denoise merge.
#[derive(Debug, Clone)]
pub struct BurstFrameReport {
    pub index: usize,
    pub sharpness: f32,
    pub weight: f32,
    pub exposure: f64,
    pub alignment: FrameAlignment,
    pub noise: Noise,
    /// Mean robustness `R in [0, 1]` for `KernelSplat`.
    pub mean_robustness: Option<f32>,
}

/// Output of the pure-CPU burst denoise driver.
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
    pub effective_frames: f32,
    pub frames: Vec<BurstFrameReport>,
    pub ca_applied: bool,
}

/// Run the 1x `KernelSplat` burst denoise pipeline on `frames` using `options`
/// and `demosaic` (used for reference kernel estimation and motion-region
/// fallback).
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

    let frame_weights = vec![1.0f32; n];
    let exposures = vec![1.0f64; n];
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

    let mut alignments: Vec<FrameAlignment> = vec![FrameAlignment::identity(); n];
    let mut mean_robustness: Vec<Option<f32>> = vec![None; n];

    let align_ref = AlignmentRef::new(
        options.alignment,
        &binned[reference],
        ref_width,
        ref_height,
        &ref_model,
        ref_gains,
        options.tile_size,
    )
    .with_homography(options.allow_homography);

    for k in 0..n {
        if k == reference {
            continue;
        }
        alignments[k] = align::fit_alignment_with_ref(
            &align_ref,
            &binned[reference],
            &binned[k],
            1.0,
            &ref_model,
            ref_gains,
        );
    }

    // Reconstruct partially clipped highlights on each frame (after `binned`
    // recorded raw clip flags) so single-RAW highlight headroom is preserved.
    let mut max_top = 1.0f32;
    for prep in &mut prepared {
        reconstruct_highlights_signed(prep)?;
        max_top = max_top.max(brightest_sample(prep));
    }

    let FusionMode::KernelSplat = options.fusion;
    let ref_rgb = demosaic_signed(&prepared[reference], demosaic)?;
    let (k_params, k_frames) =
        kernel_params_for_burst(&exposures, &frame_weights, false, options.scale);
    let kernels = estimate_kernels_full(
        &ref_rgb,
        ref_width,
        ref_height,
        &ref_model,
        ref_gains,
        k_frames,
        options.scale,
        k_params,
    );
    let mut acc = SplatAccumulator::new(
        ref_width,
        ref_height,
        options.scale,
        kernels,
        &ref_model,
        ref_gains,
    );
    acc.add_frame(
        &prepared[reference],
        &alignments[reference],
        None,
        1.0,
        1.0,
        &frame_models[reference],
        false,
        false,
    );
    mean_robustness[reference] = Some(1.0);

    let (rw, rh, rbin) = (
        binned[reference].width,
        binned[reference].height,
        binned[reference].bin,
    );
    let rob_ref = RobustnessRef::new(&binned[reference]);
    let rob_params = RobustnessParams {
        sharp_motion_guard: options.sharp_motion_guard,
        ..RobustnessParams::default()
    };
    for k in 0..n {
        if k == reference {
            continue;
        }
        let (r_map, mean_r) = compute_robustness_with_ref_and_dark_anchor(
            &rob_ref,
            &binned[reference],
            &binned[k],
            &alignments[k],
            1.0,
            &ref_model,
            &frame_models[k],
            options.robustness,
            false,
            rob_params,
            None,
        );
        mean_robustness[k] = Some(mean_r);
        acc.add_frame(
            &prepared[k],
            &alignments[k],
            Some((&r_map, rw, rh, rbin)),
            1.0,
            1.0,
            &frame_models[k],
            false,
            false,
        );
    }

    let mut image = acc.finish_with_fallback(&ref_rgb, ref_width, ref_height);
    merge::hold_to(&mut image, max_top.max(1.0));

    let headroom = merge::headroom(&image, ref_gains);
    let noise_inputs: Vec<(f64, Noise)> = (0..n).map(|k| (1.0, frame_noises[k])).collect();
    let noise_profile = merge::noise_profile(&noise_inputs, headroom);

    let frame_reports: Vec<BurstFrameReport> = (0..n)
        .map(|k| BurstFrameReport {
            index: k,
            sharpness: scores[k],
            weight: 1.0,
            exposure: 1.0,
            alignment: alignments[k].clone(),
            noise: frame_noises[k],
            mean_robustness: mean_robustness[k],
        })
        .collect();

    Ok(BurstResult {
        image,
        reference,
        gains: ref_gains,
        white_balance: ref_wb,
        headroom,
        noise_profile,
        effective_frames: n as f32,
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
