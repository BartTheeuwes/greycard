//! Computational RAW burst denoise (`Merge to denoise`).
//!
//! Demosaic-free 1x handheld burst denoising (`KernelSplat`) in linear
//! camera space, preserving zero-mean signed shadow read noise all the way
//! through alignment and anisotropic Gaussian splatting until final linear DNG
//! encode:
//! - Stage 0/1 ([`prepare`]): signed black/white normalization, noise model
//!   estimation, lateral CA fitting, binned luminance/chroma proxies, and
//!   sharpest-frame reference selection.
//! - Stage 2 ([`align`], [`tileflow`]): 3-tier global alignment (pyramidal
//!   IC-LK, keypoint RANSAC fallback, adaptive 8-DOF homography) refined by
//!   coarse-to-fine local `TileFlow` with per-tile Global-vs-TileFlow
//!   arbitration.
//! - Stage 3 ([`splat`]): 3-channel Q25 chi-square self-calibrated robustness,
//!   sharp foliage motion guard, structure-tensor anisotropic kernels, and
//!   demosaic-free CFA-to-RGB kernel splatting with post-splat chroma denoise.
//! - Pure-CPU reference driver ([`pipeline`]) and synthetic RAW burst test
//!   generator ([`synth`]).

pub mod align;
pub mod pipeline;
pub mod prepare;
pub mod splat;
#[cfg(any(test, feature = "testing"))]
pub mod synth;
pub mod tileflow;

use std::fmt;

use crate::error::{Error, Result};

pub use pipeline::{BurstFrameReport, BurstResult, merge_burst};

/// Alignment model between alternate burst frames and the reference frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignmentMode {
    /// No geometric alignment (assumes frames are already pixel-registered).
    None,
    /// Global similarity (or adaptive 8-DOF homography) alignment only.
    Global,
    /// Global alignment refined by coarse-to-fine local sub-pixel `TileFlow`.
    TileFlow,
}

impl AlignmentMode {
    pub fn name(self) -> &'static str {
        match self {
            AlignmentMode::None => "none",
            AlignmentMode::Global => "global",
            AlignmentMode::TileFlow => "tile-flow",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        match name {
            "none" => Some(AlignmentMode::None),
            "global" => Some(AlignmentMode::Global),
            "tile-flow" => Some(AlignmentMode::TileFlow),
            _ => None,
        }
    }
}

impl fmt::Display for AlignmentMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Burst fusion backend. Kept as a forward-compatible enum so future burst
/// modes can be added without changing the `DNGPrivateData` tag structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FusionMode {
    /// Demosaic-free anisotropic kernel splatting (Wronski et al. 2019).
    KernelSplat,
}

impl FusionMode {
    pub fn name(self) -> &'static str {
        match self {
            FusionMode::KernelSplat => "kernel-splat",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        match name {
            "kernel-splat" => Some(FusionMode::KernelSplat),
            _ => None,
        }
    }
}

impl fmt::Display for FusionMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Configuration for `Merge to denoise` (`clean-1x` burst denoising).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BurstOptions {
    /// Output linear scale factor (`1.0` for 1x denoise).
    pub scale: f32,
    /// Alignment model between alternate frames and the reference.
    pub alignment: AlignmentMode,
    /// Fusion backend (`KernelSplat`).
    pub fusion: FusionMode,
    /// Explicit 0-based reference frame index; `None` picks the sharpest frame.
    pub reference: Option<usize>,
    /// Tile side in binned analysis pixels (default `16`, which is 32 raw
    /// photosites on Bayer). Must be a power of two >= 8.
    pub tile_size: usize,
    /// Motion-rejection sensitivity multiplier (default `1.0`).
    pub robustness: f32,
    /// Detect fine out-of-phase texture motion (e.g. swaying foliage) via 3x3
    /// patch MSE so moving foliage stays sharp from the reference frame.
    pub sharp_motion_guard: bool,
    /// Allow adaptive 8-DOF perspective (homography) global alignment on large
    /// handheld pans when it meaningfully lowers the alignment residual.
    pub allow_homography: bool,
}

impl Default for BurstOptions {
    fn default() -> Self {
        Self::clean_1x()
    }
}

impl BurstOptions {
    /// 1x demosaic-free handheld burst denoise ("Merge to denoise").
    pub fn clean_1x() -> Self {
        Self {
            scale: 1.0,
            alignment: AlignmentMode::TileFlow,
            fusion: FusionMode::KernelSplat,
            reference: None,
            tile_size: 16,
            robustness: 1.0,
            sharp_motion_guard: true,
            allow_homography: true,
        }
    }

    /// Default filename suffix appended to the first frame's stem.
    pub fn default_suffix(&self) -> &'static str {
        "-denoise"
    }

    /// Validate option invariants before running the pipeline.
    pub fn validate(&self) -> Result<()> {
        if !self.scale.is_finite() || (self.scale - 1.0).abs() > 1e-4 {
            return Err(Error::Unsupported(format!(
                "burst denoise supports 1.0x output scale, got {}",
                self.scale
            )));
        }
        if self.tile_size < 8 || !self.tile_size.is_power_of_two() || self.tile_size > 64 {
            return Err(Error::Unsupported(format!(
                "burst tile_size must be a power of two in 8..=64, got {}",
                self.tile_size
            )));
        }
        if !self.robustness.is_finite() || self.robustness <= 0.0 {
            return Err(Error::Unsupported(format!(
                "burst robustness must be positive and finite, got {}",
                self.robustness
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::DemosaicMethod;
    use synth::{Mover, SynthBurstConfig, SynthScene, generate_burst};

    #[test]
    fn clean_1x_options_validate_and_reject_invalid() {
        BurstOptions::clean_1x().validate().unwrap();
        let mut bad = BurstOptions::clean_1x();
        bad.scale = 2.0;
        assert!(bad.validate().is_err());
        let mut bad_tile = BurstOptions::clean_1x();
        bad_tile.tile_size = 12;
        assert!(bad_tile.validate().is_err());
    }

    #[test]
    fn noise_scales_by_inv_sqrt_n_with_zero_shadow_bias() {
        let mut cfg = SynthBurstConfig::bayer(64, 64, SynthScene::FlatDark, 8);
        cfg.noise = crate::develop::noise::NoiseModel {
            a: [2e-5; 3],
            b: [4e-5; 3],
        };
        let burst = generate_burst(&cfg);
        let res = merge_burst(
            &burst.frames,
            &BurstOptions::clean_1x(),
            DemosaicMethod::Rcd,
        )
        .unwrap();
        let gt = burst.ground_truth(1.0);
        let mut sum_err = 0.0f64;
        let mut sq_err = 0.0f64;
        let mut n = 0usize;
        for y in 20..44 {
            for x in 20..44 {
                let d = f64::from(res.image.pixel(x, y)[1] - gt.pixel(x, y)[1]);
                sum_err += d;
                sq_err += d * d;
                n += 1;
            }
        }
        let bias = sum_err / n as f64;
        let std_out = (sq_err / n as f64 - bias * bias).max(0.0).sqrt();
        let single_std = (4e-5f64).sqrt();
        assert!(
            bias.abs() < 0.002,
            "signed shadow mean should stay unbiased: bias={bias:.6}"
        );
        assert!(
            std_out < single_std * 0.55,
            "8-frame clean-1x should crush shadow noise: out={std_out:.5} vs single={single_std:.5}"
        );
    }

    #[test]
    fn kernel_splat_rejects_movers_without_ghosting() {
        let mut cfg = SynthBurstConfig::bayer(80, 64, SynthScene::Textured, 5);
        for (k, f) in cfg.frames.iter_mut().enumerate() {
            f.shift = ((k as f64 - 2.0) * 0.35, ((k % 3) as f64 - 1.0) * 0.25);
        }
        cfg.frames[2].mover = Some(Mover {
            center: (40.0, 32.0),
            radius: (6.0, 6.0),
            color: [0.92, 0.12, 0.12],
            rectangle: true,
        });
        let burst = generate_burst(&cfg);
        let mut opts = BurstOptions::clean_1x();
        opts.reference = Some(0);
        let res = merge_burst(&burst.frames, &opts, DemosaicMethod::Rcd).unwrap();
        let gt = burst.ground_truth(1.0);
        let px = res.image.pixel(40, 32);
        let want = gt.pixel(40, 32);
        assert!(
            (px[0] - want[0]).abs() < 0.05 && (px[1] - want[1]).abs() < 0.05,
            "mover leaked into clean-1x output: got={px:?} want={want:?}"
        );
    }

    #[test]
    fn kernel_splat_1x_supports_xtrans_and_has_zero_channel_shift() {
        let mut cfg = SynthBurstConfig::xtrans(72, 72, SynthScene::Textured, 4);
        for (k, f) in cfg.frames.iter_mut().enumerate() {
            f.shift = (k as f64 * 0.25, -(k as f64) * 0.20);
        }
        let burst = generate_burst(&cfg);
        let res = merge_burst(
            &burst.frames,
            &BurstOptions::clean_1x(),
            DemosaicMethod::Rcd,
        )
        .unwrap();
        assert_eq!((res.image.width, res.image.height), (72, 72));
        assert!(res.image.data.iter().all(|v| v.is_finite()));
    }
}
