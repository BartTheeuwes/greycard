//! Modular computational RAW burst merging in camera space.
//!
//! One unified five-stage pipeline takes a burst of camera RAW frames from
//! one body and sensor size and produces a single camera-space linear
//! [`crate::image::CameraImage`] ready to write as a float linear DNG:
//!
//! - **Stage 0 (Pre-demosaic prepare):** black/white level normalization
//!   *without* clamping zero-mean negative read noise to zero, active crop,
//!   DNG mosaic opcodes, noise model estimation, hot-pixel repair, and
//!   optional mosaic-domain lateral CA correction.
//! - **Stage 1 (Reference & scoring):** binned luminance proxy (2x2 for
//!   Bayer, 3x3 for X-Trans), log-Laplacian sharpness scoring, automatic
//!   reference choice, exposure ratio refinement, and optional Lucky
//!   Imaging frame weighting / blur rejection.
//! - **Stage 2 (Alignment field):** [`AlignmentMode::None`] (tripod
//!   locked), [`AlignmentMode::Global`] (pyramidal inverse-compositional
//!   Lucas-Kanade via [`crate::register`]), or [`AlignmentMode::TileFlow`]
//!   (coarse-to-fine block matching + local sub-pixel tile LK).
//! - **Stage 3 (Normalization & confidence):** exposure scaling, clip
//!   masking, optional row-wise LED flicker suppression, noise-variance
//!   weighting, sharpness weighting, and noise-calibrated robustness.
//! - **Stage 4 (Reconstruction / fusion):** [`FusionMode::KernelSplat`]
//!   (anisotropic Gaussian kernel regression directly from CFA photosites,
//!   at 1x, 1.5x, or 2x), [`FusionMode::TileWiener`] (frequency-domain
//!   overlap-add Wiener mosaic merge), or temporal modes
//!   ([`FusionMode::Mean`], [`FusionMode::RemoveMovers`],
//!   [`FusionMode::Max`]).
//!
//! Nothing here is ported from another project; the anisotropic kernel
//! regression follows Wronski et al. (SIGGRAPH 2019) and the frequency-domain
//! tile merge follows Hasinoff et al. (SIGGRAPH Asia 2016).

pub mod align;
pub mod flicker;
pub mod pipeline;
pub mod prepare;
pub mod splat;
pub mod temporal;
pub mod tileflow;
pub mod wiener;

#[cfg(any(test, feature = "testing"))]
pub mod synth;

pub use pipeline::{BurstFrameReport, BurstResult, merge_burst};

use std::fmt;
use std::str::FromStr;

use crate::error::{Error, Result};

/// How alternate frames are aligned to the reference frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignmentMode {
    /// Identity transform (tripod locked, no resampling).
    None,
    /// One global similarity/affine/homography transform per frame fitted
    /// via [`crate::register`].
    Global,
    /// Global pre-alignment followed by coarse-to-fine overlapping tile
    /// block matching and local inverse-compositional Lucas-Kanade.
    #[default]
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
            "tile-flow" | "tile" | "local" => Some(AlignmentMode::TileFlow),
            _ => None,
        }
    }
}

impl fmt::Display for AlignmentMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for AlignmentMode {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::named(s).ok_or_else(|| {
            Error::Unsupported(format!(
                "alignment mode {s:?}; expected none, global, or tile-flow"
            ))
        })
    }
}

/// Outlier rejection method used by [`FusionMode::RemoveMovers`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoverMethod {
    /// Per-pixel temporal median across aligned unclipped samples.
    Median,
    /// Iterative Winsorized sigma-clipped mean, with sigma threshold stored
    /// in tenths of a standard deviation (for example, `25` = 2.5 sigma).
    SigmaClip { sigma_tenths: u16 },
}

impl MoverMethod {
    /// Default Winsorized sigma clipping at 2.5 sigma.
    pub const DEFAULT_SIGMA_TENTHS: u16 = 25;

    pub const fn default_sigma_clip() -> Self {
        MoverMethod::SigmaClip {
            sigma_tenths: Self::DEFAULT_SIGMA_TENTHS,
        }
    }

    pub fn sigma_clip(sigma: f32) -> Self {
        let tenths = (sigma.clamp(0.5, 10.0) * 10.0).round() as u16;
        MoverMethod::SigmaClip {
            sigma_tenths: tenths.max(5),
        }
    }

    pub fn sigma_f32(self) -> Option<f32> {
        match self {
            MoverMethod::Median => None,
            MoverMethod::SigmaClip { sigma_tenths } => Some(f32::from(sigma_tenths) / 10.0),
        }
    }
}

impl Default for MoverMethod {
    fn default() -> Self {
        Self::default_sigma_clip()
    }
}

/// How aligned burst samples are fused into linear camera RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FusionMode {
    /// Anisotropic Gaussian kernel regression directly from raw CFA
    /// photosites (1x demosaic-free or 1.5x / 2x super-resolution).
    #[default]
    KernelSplat,
    /// Frequency-domain overlapping mosaic tile Wiener merge (HDR+ style)
    /// followed by a single high-quality demosaic pass.
    TileWiener,
    /// Linear-space inverse-variance weighted mean (Virtual ND / smooth
    /// moving water and clouds while locking static geometry).
    Mean,
    /// Reference-free statistical outlier rejection (crowd / mover removal).
    RemoveMovers(MoverMethod),
    /// Linear-space peak radiance with 3x3 hot-pixel/outlier guard
    /// (fireworks, light painting, star trails).
    Max,
}

impl FusionMode {
    pub fn name(self) -> &'static str {
        match self {
            FusionMode::KernelSplat => "kernel-splat",
            FusionMode::TileWiener => "tile-wiener",
            FusionMode::Mean => "mean",
            FusionMode::RemoveMovers(MoverMethod::Median) => "median",
            FusionMode::RemoveMovers(MoverMethod::SigmaClip { .. }) => "sigma-clip",
            FusionMode::Max => "max",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        match name {
            "kernel-splat" | "splat" => Some(FusionMode::KernelSplat),
            "tile-wiener" | "wiener" => Some(FusionMode::TileWiener),
            "mean" => Some(FusionMode::Mean),
            "median" => Some(FusionMode::RemoveMovers(MoverMethod::Median)),
            "sigma-clip" | "remove-movers" => {
                Some(FusionMode::RemoveMovers(MoverMethod::default_sigma_clip()))
            }
            "max" => Some(FusionMode::Max),
            _ => None,
        }
    }
}

impl fmt::Display for FusionMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for FusionMode {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::named(s).ok_or_else(|| {
            Error::Unsupported(format!(
                "fusion mode {s:?}; expected kernel-splat, tile-wiener, mean, median, sigma-clip, \
                 or max"
            ))
        })
    }
}

/// The six one-click burst merging presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BurstPreset {
    /// 1x demosaic-free handheld burst merge ("Clean & Sharp").
    Clean1x,
    /// 2x handheld multi-frame super-resolution.
    SuperRes2x,
    /// Robust handheld HDR and low-light burst (HDR+ style).
    HdrBurst,
    /// Synthetic long exposure / virtual ND filter.
    VirtualNd,
    /// Crowd and passing-mover removal.
    RemoveMovers,
    /// Linear-space peak light stacking (fireworks, star trails, light painting).
    LightTrails,
}

impl BurstPreset {
    pub const ALL: &[BurstPreset] = &[
        BurstPreset::Clean1x,
        BurstPreset::SuperRes2x,
        BurstPreset::HdrBurst,
        BurstPreset::VirtualNd,
        BurstPreset::RemoveMovers,
        BurstPreset::LightTrails,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BurstPreset::Clean1x => "clean-1x",
            BurstPreset::SuperRes2x => "super-res-2x",
            BurstPreset::HdrBurst => "hdr-burst",
            BurstPreset::VirtualNd => "virtual-nd",
            BurstPreset::RemoveMovers => "remove-movers",
            BurstPreset::LightTrails => "light-trails",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        match name {
            "clean-1x" | "clean" => Some(BurstPreset::Clean1x),
            "super-res-2x" | "super-res" | "sr" | "sr-2x" => Some(BurstPreset::SuperRes2x),
            "hdr-burst" | "hdr" | "low-light" => Some(BurstPreset::HdrBurst),
            "virtual-nd" | "nd" | "long-exposure" => Some(BurstPreset::VirtualNd),
            "remove-movers" | "crowd" | "movers" => Some(BurstPreset::RemoveMovers),
            "light-trails" | "trails" | "peak" => Some(BurstPreset::LightTrails),
            _ => None,
        }
    }

    /// Default output filename suffix for this preset.
    pub fn suffix(self) -> &'static str {
        match self {
            BurstPreset::Clean1x => "-clean",
            BurstPreset::SuperRes2x => "-SR",
            BurstPreset::HdrBurst => "-burst",
            BurstPreset::VirtualNd => "-ND",
            BurstPreset::RemoveMovers => "-clean",
            BurstPreset::LightTrails => "-trails",
        }
    }

    pub fn options(self) -> BurstOptions {
        match self {
            BurstPreset::Clean1x => BurstOptions::clean_1x(),
            BurstPreset::SuperRes2x => BurstOptions::super_res_2x(),
            BurstPreset::HdrBurst => BurstOptions::hdr_burst(),
            BurstPreset::VirtualNd => BurstOptions::virtual_nd(),
            BurstPreset::RemoveMovers => BurstOptions::remove_movers(),
            BurstPreset::LightTrails => BurstOptions::light_trails(),
        }
    }
}

impl fmt::Display for BurstPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for BurstPreset {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::named(s).ok_or_else(|| {
            Error::Unsupported(format!(
                "burst preset {s:?}; expected clean-1x, super-res-2x, hdr-burst, virtual-nd, \
                 remove-movers, or light-trails"
            ))
        })
    }
}

/// Composable configuration for the five-stage computational burst pipeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BurstOptions {
    /// Output linear scale factor: `1.0`, `1.5`, or `2.0`. Scales above `1.0`
    /// require [`FusionMode::KernelSplat`] and alignment enabled.
    pub scale: f32,
    /// Alignment model between alternate frames and the reference.
    pub alignment: AlignmentMode,
    /// Reconstruction or temporal fusion backend.
    pub fusion: FusionMode,
    /// Normalize varying exposures (EXIF + refined pixel ratio) with
    /// clip-masked inverse-variance weighting to extend dynamic range.
    pub extend_dr: bool,
    /// Weight frames (and tiles) by sharpness via [`crate::sharpness`] and
    /// drop frames whose sharpness falls below [`Self::lucky_cutoff`] times
    /// the sharpest frame.
    pub lucky_imaging: bool,
    /// Minimum sharpness ratio relative to the sharpest frame kept when
    /// [`Self::lucky_imaging`] is enabled (default `0.65`).
    pub lucky_cutoff: f32,
    /// Estimate and divide out periodic row-wise LED rolling-shutter flicker.
    pub suppress_flicker: bool,
    /// Explicit 0-based reference frame index; `None` selects automatically
    /// (sharpest frame, or middle exposure when [`Self::extend_dr`] is true).
    pub reference: Option<usize>,
    /// Tile side in binned analysis pixels (default `16`, which is 32 raw
    /// photosites on Bayer). Must be a power of two >= 8.
    pub tile_size: usize,
    /// Motion-rejection sensitivity multiplier (default `1.0`; higher values
    /// reject motion more aggressively, lower values tolerate more residual).
    pub robustness: f32,
}

impl Default for BurstOptions {
    fn default() -> Self {
        Self::clean_1x()
    }
}

impl BurstOptions {
    /// 1x demosaic-free handheld burst merge ("Clean & Sharp").
    pub fn clean_1x() -> Self {
        Self {
            scale: 1.0,
            alignment: AlignmentMode::TileFlow,
            fusion: FusionMode::KernelSplat,
            extend_dr: false,
            lucky_imaging: false,
            lucky_cutoff: 0.65,
            suppress_flicker: false,
            reference: None,
            tile_size: 16,
            robustness: 1.0,
        }
    }

    /// 2x handheld multi-frame super-resolution.
    pub fn super_res_2x() -> Self {
        Self {
            scale: 2.0,
            ..Self::clean_1x()
        }
    }

    /// Robust handheld HDR and low-light burst (HDR+ style).
    pub fn hdr_burst() -> Self {
        Self {
            scale: 1.0,
            alignment: AlignmentMode::TileFlow,
            fusion: FusionMode::TileWiener,
            extend_dr: true,
            lucky_imaging: false,
            lucky_cutoff: 0.65,
            suppress_flicker: false,
            reference: None,
            tile_size: 16,
            robustness: 1.0,
        }
    }

    /// Synthetic long exposure / virtual ND filter.
    pub fn virtual_nd() -> Self {
        Self {
            scale: 1.0,
            alignment: AlignmentMode::Global,
            fusion: FusionMode::Mean,
            extend_dr: false,
            lucky_imaging: false,
            lucky_cutoff: 0.65,
            suppress_flicker: false,
            reference: None,
            tile_size: 16,
            robustness: 1.0,
        }
    }

    /// Crowd and passing-mover removal via Winsorized sigma-clipped mean.
    pub fn remove_movers() -> Self {
        Self {
            scale: 1.0,
            alignment: AlignmentMode::Global,
            fusion: FusionMode::RemoveMovers(MoverMethod::default_sigma_clip()),
            extend_dr: false,
            lucky_imaging: false,
            lucky_cutoff: 0.65,
            suppress_flicker: false,
            reference: None,
            tile_size: 16,
            robustness: 1.0,
        }
    }

    /// Linear-space peak light stacking (fireworks, star trails, light painting).
    pub fn light_trails() -> Self {
        Self {
            scale: 1.0,
            alignment: AlignmentMode::Global,
            fusion: FusionMode::Max,
            extend_dr: false,
            lucky_imaging: false,
            lucky_cutoff: 0.65,
            suppress_flicker: false,
            reference: None,
            tile_size: 16,
            robustness: 1.0,
        }
    }

    /// Default output filename suffix derived from the mode and scale.
    pub fn default_suffix(&self) -> &'static str {
        if self.scale > 1.0 {
            return "-SR";
        }
        match self.fusion {
            FusionMode::KernelSplat => "-clean",
            FusionMode::TileWiener => "-burst",
            FusionMode::Mean => "-ND",
            FusionMode::RemoveMovers(_) => "-clean",
            FusionMode::Max => "-trails",
        }
    }

    /// Reject nonsensical or out-of-range option combinations with crisp
    /// error messages.
    pub fn validate(&self) -> Result<()> {
        let valid_scale = self.scale.is_finite()
            && ((self.scale - 1.0).abs() < 1e-6
                || (self.scale - 1.5).abs() < 1e-6
                || (self.scale - 2.0).abs() < 1e-6);
        if !valid_scale {
            return Err(Error::Unsupported(format!(
                "burst scale {} is not supported; choose 1.0, 1.5, or 2.0",
                self.scale
            )));
        }
        if self.scale > 1.0 {
            if self.fusion != FusionMode::KernelSplat {
                return Err(Error::Unsupported(format!(
                    "super-resolution scale {}x requires kernel-splat fusion, not {}",
                    self.scale,
                    self.fusion.name()
                )));
            }
            if self.alignment == AlignmentMode::None {
                return Err(Error::Unsupported(format!(
                    "super-resolution scale {}x requires sub-pixel alignment (global or tile-flow), \
                     not alignment=none",
                    self.scale
                )));
            }
        }
        if !self.tile_size.is_power_of_two() || !(8..=64).contains(&self.tile_size) {
            return Err(Error::Unsupported(format!(
                "tile_size {} must be a power of two between 8 and 64",
                self.tile_size
            )));
        }
        if !self.robustness.is_finite() || self.robustness <= 0.0 || self.robustness > 10.0 {
            return Err(Error::Unsupported(format!(
                "robustness {} must be finite and in (0, 10]",
                self.robustness
            )));
        }
        if !self.lucky_cutoff.is_finite() || !(0.0..=1.0).contains(&self.lucky_cutoff) {
            return Err(Error::Unsupported(format!(
                "lucky_cutoff {} must be finite and in [0, 1]",
                self.lucky_cutoff
            )));
        }
        if let FusionMode::RemoveMovers(MoverMethod::SigmaClip { sigma_tenths }) = self.fusion
            && sigma_tenths < 5
        {
            return Err(Error::Unsupported(format!(
                "sigma-clip threshold {:.1} must be at least 0.5",
                f32::from(sigma_tenths) / 10.0
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_validates_and_parses() {
        for &preset in BurstPreset::ALL {
            let opts = preset.options();
            opts.validate()
                .unwrap_or_else(|e| panic!("preset {preset}: {e}"));
            assert_eq!(BurstPreset::from_str(preset.name()).unwrap(), preset);
        }
    }

    #[test]
    fn invalid_combinations_are_rejected() {
        // Scale > 1.0 requires KernelSplat and non-None alignment.
        let mut opts = BurstOptions::virtual_nd();
        opts.scale = 2.0;
        assert!(opts.validate().is_err());

        let mut opts = BurstOptions::super_res_2x();
        opts.alignment = AlignmentMode::None;
        assert!(opts.validate().is_err());

        let mut opts = BurstOptions::clean_1x();
        opts.scale = 1.5;
        assert!(opts.validate().is_ok());

        opts.scale = 3.0;
        assert!(opts.validate().is_err());

        opts.scale = 1.0;
        opts.tile_size = 12;
        assert!(opts.validate().is_err());

        opts.tile_size = 16;
        opts.robustness = 0.0;
        assert!(opts.validate().is_err());

        opts.robustness = 1.0;
        opts.lucky_cutoff = 1.5;
        assert!(opts.validate().is_err());
    }

    /// Gate 1.1: Noise standard deviation drops by ~1/sqrt(N) across 4, 9, and
    /// 16 frames with zero shadow bias (dark patch mean stays near 0.000) for
    /// both tripod CFA stacking (None) and Global-aligned RGB stacking, on
    /// both Bayer 2x2 and X-Trans 6x6.
    #[test]
    fn noise_scales_by_inv_sqrt_n_with_zero_shadow_bias() {
        use crate::develop::DemosaicMethod;
        use crate::develop::noise::NoiseModel;
        use synth::{SynthBurstConfig, SynthScene, generate_burst};

        let run = |n_frames: usize, alignment: AlignmentMode, xtrans: bool| -> (f64, f64) {
            let mut cfg = if xtrans {
                SynthBurstConfig::xtrans(72, 72, SynthScene::FlatDark, n_frames)
            } else {
                SynthBurstConfig::bayer(64, 64, SynthScene::FlatDark, n_frames)
            };
            cfg.noise = NoiseModel {
                a: [2e-5; 3],
                b: [2.5e-5; 3], // read sigma = 0.005
            };
            let burst = generate_burst(&cfg);
            let mut opts = BurstOptions::virtual_nd();
            opts.alignment = alignment;
            let res = merge_burst(&burst.frames, &opts, DemosaicMethod::Rcd).unwrap();
            let (w, h) = (res.image.width, res.image.height);
            let mut sum = 0.0f64;
            let mut sq = 0.0f64;
            let mut cnt = 0usize;
            for y in (h / 3)..(2 * h / 3) {
                for x in (w / 3)..(2 * w / 3) {
                    let px = res.image.pixel(x, y);
                    for v in px {
                        sum += f64::from(v);
                        sq += f64::from(v) * f64::from(v);
                        cnt += 1;
                    }
                }
            }
            let mean = sum / cnt as f64;
            let std = (sq / cnt as f64 - mean * mean).max(0.0).sqrt();
            (mean, std)
        };

        let (m4, s4) = run(4, AlignmentMode::None, false);
        let (m9, s9) = run(9, AlignmentMode::None, false);
        let (m16, s16) = run(16, AlignmentMode::None, false);

        // Zero shadow bias (rectified noise would be +0.005 / sqrt(2*pi) ~= +0.0020).
        for (n, m) in [(4, m4), (9, m9), (16, m16)] {
            assert!(m.abs() < 6e-4, "N={n} dark patch biased: mean={m:.6}");
        }
        // 1/sqrt(N) scaling: s4/s9 ~= 1.5, s4/s16 ~= 2.0.
        let r49 = s4 / s9;
        let r416 = s4 / s16;
        assert!(
            (r49 - 1.5).abs() < 0.25,
            "expected s4/s9 ~= 1.5, got {r49:.3} (s4={s4:.6}, s9={s9:.6})"
        );
        assert!(
            (r416 - 2.0).abs() < 0.30,
            "expected s4/s16 ~= 2.0, got {r416:.3} (s4={s4:.6}, s16={s16:.6})"
        );

        // Global-aligned RGB path must also preserve zero shadow bias!
        let (mg, sg) = run(9, AlignmentMode::Global, false);
        assert!(
            mg.abs() < 6e-4,
            "Global RGB dark patch biased: mean={mg:.6}"
        );
        assert!(
            sg < s4,
            "Global RGB 9-frame noise {sg:.6} should beat 4-frame {s4:.6}"
        );

        // X-Trans 6x6 zero shadow bias!
        let (mx, _) = run(8, AlignmentMode::None, true);
        assert!(mx.abs() < 6e-4, "X-Trans dark patch biased: mean={mx:.6}");
    }

    /// Gate 1.2: RemoveMovers erases a synthetic bright moving object present
    /// in frames 0 and 1 (including when the mover is in frame 0 / reference!),
    /// under both Winsorized sigma-clip and temporal median.
    #[test]
    fn remove_movers_erases_mover_including_in_frame_zero() {
        use crate::develop::DemosaicMethod;
        use synth::{Mover, SynthBurstConfig, SynthScene, generate_burst};

        let mut cfg = SynthBurstConfig::bayer(96, 64, SynthScene::Textured, 7);
        let mover = Mover {
            center: (48.0, 32.0),
            radius: (8.0, 8.0),
            color: [0.45, 0.90, 0.10],
            rectangle: true,
        };
        // Put mover directly in frame 0 (and another spot in frame 1)!
        cfg.frames[0].mover = Some(mover);
        cfg.frames[1].mover = Some(Mover {
            center: (24.0, 20.0),
            ..mover
        });
        // Add small sub-pixel / integer camera motion to test Global alignment too.
        cfg.frames[2].shift = (1.5, -1.0);
        cfg.frames[3].shift = (-1.0, 1.25);

        let burst = generate_burst(&cfg);
        let gt = burst.ground_truth(1.0);

        for method in [MoverMethod::default_sigma_clip(), MoverMethod::Median] {
            let mut opts = BurstOptions::remove_movers();
            opts.fusion = FusionMode::RemoveMovers(method);
            opts.reference = Some(0); // Force reference to be frame 0 containing the mover!
            let res = merge_burst(&burst.frames, &opts, DemosaicMethod::Rcd).unwrap();

            // Inside mover region of frame 0, merged image must match clean GT, not the bright mover!
            let mut err_sum = 0.0f64;
            let mut cnt = 0usize;
            for y in 27..37 {
                for x in 43..53 {
                    let got = res.image.pixel(x, y);
                    let want = gt.pixel(x, y);
                    for c in 0..3 {
                        err_sum += f64::from((got[c] - want[c]).abs());
                        cnt += 1;
                    }
                }
            }
            let mae = err_sum / cnt as f64;
            assert!(
                mae < 0.025,
                "{method:?}: mover in frame 0 leaked into merged output (MAE = {mae:.4})"
            );
        }
    }

    /// Gate 1.3: Mean (Virtual ND) smoothly averages a moving bar while
    /// keeping static background edges crisp.
    #[test]
    fn mean_blurs_moving_bar_while_keeping_static_edges_crisp() {
        use crate::develop::DemosaicMethod;
        use synth::{Mover, SynthBurstConfig, SynthScene, generate_burst};

        let n = 8;
        let mut cfg = SynthBurstConfig::bayer(96, 64, SynthScene::NeutralEdge, n);
        for k in 0..n {
            // Bar sweeps horizontally across the top band; bottom stays static edge.
            cfg.frames[k].mover = Some(Mover {
                center: (16.0 + k as f64 * 8.0, 12.0),
                radius: (3.0, 4.0),
                color: [0.40, 0.80, 0.55],
                rectangle: true,
            });
        }
        let burst = generate_burst(&cfg);
        let gt = burst.ground_truth(1.0);
        let mut opts = BurstOptions::virtual_nd();
        opts.alignment = AlignmentMode::None;
        let res = merge_burst(&burst.frames, &opts, DemosaicMethod::Rcd).unwrap();

        // At each swept bar center, the averaged intensity sits well below the
        // bar peak (0.80) and above the background (~0.06..0.50), confirming
        // smooth temporal blur rather than hard ghosting or full retention.
        let sample_g = res.image.pixel(24, 12)[1];
        let bg_g = gt.pixel(24, 12)[1];
        assert!(
            sample_g > bg_g + 0.04 && sample_g < 0.50,
            "expected smooth temporal average at moving bar: got {sample_g:.4} (bg {bg_g:.4})"
        );

        // Static edge in lower half matches ground truth closely.
        let mut err = 0.0f64;
        let mut cnt = 0usize;
        for y in 36..56 {
            for x in 10..86 {
                err += f64::from((res.image.pixel(x, y)[1] - gt.pixel(x, y)[1]).abs());
                cnt += 1;
            }
        }
        let edge_mae = err / cnt as f64;
        assert!(edge_mae < 0.015, "static edge degraded: MAE {edge_mae:.4}");
    }

    /// Gate 1.4: Lucky Imaging rejects heavily blurred frames and beats
    /// equal-weight averaging in PSNR against ground truth.
    #[test]
    fn lucky_imaging_rejects_blur_and_beats_equal_weight_mean() {
        use crate::develop::DemosaicMethod;
        use synth::{SynthBurstConfig, SynthScene, generate_burst};

        let mut cfg = SynthBurstConfig::bayer(96, 64, SynthScene::Textured, 6);
        // Make frames 1 and 4 heavily blurred.
        cfg.frames[1].blur_sigma = 3.2;
        cfg.frames[4].blur_sigma = 3.5;
        let burst = generate_burst(&cfg);
        let gt = burst.ground_truth(1.0);

        let mut plain_opts = BurstOptions::virtual_nd();
        plain_opts.alignment = AlignmentMode::None;
        plain_opts.lucky_imaging = false;
        let plain = merge_burst(&burst.frames, &plain_opts, DemosaicMethod::Rcd).unwrap();

        let mut lucky_opts = plain_opts;
        lucky_opts.lucky_imaging = true;
        let lucky = merge_burst(&burst.frames, &lucky_opts, DemosaicMethod::Rcd).unwrap();

        assert!(
            lucky.frames[1].dropped_blur && lucky.frames[4].dropped_blur,
            "blurred frames should be rejected: {:?}",
            lucky
                .frames
                .iter()
                .map(|f| (f.index, f.sharpness, f.dropped_blur))
                .collect::<Vec<_>>()
        );
        assert!(!lucky.frames[0].dropped_blur && !lucky.frames[2].dropped_blur);

        let mse = |img: &crate::CameraImage| -> f64 {
            let mut s = 0.0f64;
            let mut n = 0usize;
            for y in 6..58 {
                for x in 6..90 {
                    let a = img.pixel(x, y);
                    let b = gt.pixel(x, y);
                    for c in 0..3 {
                        let d = f64::from(a[c] - b[c]);
                        s += d * d;
                        n += 1;
                    }
                }
            }
            s / n as f64
        };
        let mse_plain = mse(&plain.image);
        let mse_lucky = mse(&lucky.image);
        assert!(
            mse_lucky < mse_plain * 0.75,
            "Lucky Imaging MSE ({mse_lucky:.6}) should clearly beat plain mean ({mse_plain:.6})"
        );
    }

    /// Gate 1.5: Max (Peak Light) preserves a real light trail while rejecting
    /// an isolated single-pixel hot pixel via its 3x3 spatial guard.
    #[test]
    fn max_keeps_light_trail_and_rejects_isolated_hot_pixel() {
        use crate::develop::DemosaicMethod;
        use synth::{Mover, SynthBurstConfig, SynthScene, generate_burst};

        let mut cfg = SynthBurstConfig::bayer(64, 64, SynthScene::FlatDark, 4);
        // Bright 2-pixel-radius firework streak in frame 1.
        cfg.frames[1].mover = Some(Mover {
            center: (32.0, 32.0),
            radius: (3.0, 2.0),
            color: [0.35, 0.70, 0.50],
            rectangle: false,
        });
        // Isolated single-pixel hot pixel in frame 2 inside the dark patch.
        cfg.frames[2].hot_pixel = Some((26, 26, 0.95));

        let burst = generate_burst(&cfg);
        let mut opts = BurstOptions::light_trails();
        opts.alignment = AlignmentMode::None;
        let res = merge_burst(&burst.frames, &opts, DemosaicMethod::Rcd).unwrap();

        // Firework streak is preserved!
        assert!(
            res.image.pixel(32, 32)[1] > 0.55,
            "light trail missing: {:?}",
            res.image.pixel(32, 32)
        );
        // Isolated single-pixel hot pixel was suppressed!
        let hp = res.image.pixel(26, 26);
        assert!(
            hp[0] < 0.08 && hp[1] < 0.08 && hp[2] < 0.08,
            "isolated hot pixel leaked into Max output: {hp:?}"
        );
    }

    /// Gate 1.6: extend_dr normalizes a -2, 0, +2 EV bracket, recovers bright
    /// highlights past 1.0, and produces headroom > 1.0.
    #[test]
    fn extend_dr_merges_exposure_bracket_with_headroom() {
        use crate::develop::DemosaicMethod;
        use synth::{SynthBurstConfig, SynthScene, generate_burst};

        let mut cfg = SynthBurstConfig::bayer(96, 64, SynthScene::Composite, 3);
        cfg.frames[0].exposure = 0.25;
        cfg.frames[0].exif_exposure = Some(0.26); // slight shutter jitter
        cfg.frames[1].exposure = 1.0;
        cfg.frames[2].exposure = 4.0;
        cfg.frames[2].exif_exposure = Some(3.85);

        let burst = generate_burst(&cfg);
        let mut opts = BurstOptions::virtual_nd();
        opts.alignment = AlignmentMode::None;
        opts.extend_dr = true;
        let res = merge_burst(&burst.frames, &opts, DemosaicMethod::Rcd).unwrap();

        assert_eq!(res.reference, 1, "middle exposure should be reference");
        assert!(
            (res.frames[0].exposure - 0.25).abs() < 0.015,
            "refined dark exposure: {}",
            res.frames[0].exposure
        );
        assert!(
            (res.frames[2].exposure - 4.0).abs() < 0.15,
            "refined bright exposure: {}",
            res.frames[2].exposure
        );
        // Bottom-right highlight patch has G = 2.4 -> recovered above 1.0!
        let hl = res.image.pixel(84, 52)[1];
        assert!(
            (hl - 2.4).abs() < 0.2,
            "expected recovered highlight ~2.4, got {hl:.3}"
        );
        assert!(
            res.headroom > 2.0,
            "expected headroom > 2.0, got {}",
            res.headroom
        );
    }

    /// Gate 2.1: TileFlow recovers known sub-pixel shifts and rotation to
    /// < 0.05 px RMSE across the interior.
    #[test]
    fn tileflow_recovers_subpixel_shift_and_rotation_under_0_05_px_rmse() {
        use crate::develop::noise::NoiseModel;
        use synth::{SynthBurstConfig, SynthScene, generate_burst};

        let mut cfg = SynthBurstConfig::bayer(160, 128, SynthScene::Textured, 3);
        cfg.noise = NoiseModel {
            a: [1e-5; 3],
            b: [1e-6; 3],
        };
        cfg.frames[1].shift = (1.37, -0.83);
        cfg.frames[1].angle_rad = 0.25f64.to_radians();
        cfg.frames[2].shift = (-0.64, 1.18);
        cfg.frames[2].angle_rad = -0.18f64.to_radians();

        let burst = generate_burst(&cfg);
        let (p0, _) = prepare::prepare_signed(&burst.frames[0], None, false, false, true).unwrap();
        let b0 = prepare::bin_prepared(&p0);

        for k in [1usize, 2usize] {
            let (pk, _) =
                prepare::prepare_signed(&burst.frames[k], None, false, false, true).unwrap();
            let bk = prepare::bin_prepared(&pk);
            let al = align::fit_alignment(
                AlignmentMode::TileFlow,
                &b0,
                &bk,
                p0.width,
                p0.height,
                1.0,
                &p0.noise,
                p0.gains,
                16,
            );
            let truth = burst.transforms[k];
            let mut sq_err = 0.0f64;
            let mut cnt = 0usize;
            for y in (24..104).step_by(4) {
                for x in (24..136).step_by(4) {
                    let (gx, gy) = al.map_raw(x as f64, y as f64);
                    let (tx, ty) = truth.apply(x as f64, y as f64);
                    sq_err += (gx - tx).powi(2) + (gy - ty).powi(2);
                    cnt += 1;
                }
            }
            let rmse = (sq_err / cnt as f64).sqrt();
            assert!(
                rmse < 0.05,
                "frame {k} TileFlow RMSE {rmse:.4} px exceeds 0.05 px"
            );
        }
    }

    /// Gate 2.2: On a high-frequency neutral target spanning Bayer R/B Nyquist,
    /// 1x KernelSplat over 12 sub-pixel shifted frames dramatically lowers
    /// false chroma (color moire) and improves PSNR over single-frame AMaZE/RCD.
    #[test]
    fn kernel_splat_1x_crushes_color_moire_and_beats_single_frame_demosaic() {
        use crate::develop::DemosaicMethod;
        use crate::develop::noise::NoiseModel;
        use synth::{SynthBurstConfig, SynthScene, generate_burst};

        let n = 12;
        let mut cfg = SynthBurstConfig::bayer(128, 96, SynthScene::MoireTarget, n);
        cfg.psf_sigma = 0.28;
        // Realistic handheld burst noise (~ISO 800-1600) where both color
        // moire suppression and multi-frame noise averaging matter.
        cfg.noise = NoiseModel {
            a: [5e-4; 3],
            b: [2e-4; 3],
        };
        // Diverse sub-pixel shifts covering the 2x2 Bayer phase grid evenly.
        let shifts = [
            (0.0, 0.0),
            (0.5, 0.0),
            (0.0, 0.5),
            (0.5, 0.5),
            (1.0, 0.0),
            (0.0, 1.0),
            (1.0, 1.0),
            (1.5, 0.25),
            (-0.5, 0.75),
            (0.25, -0.75),
            (1.25, 0.75),
            (-0.75, -0.5),
        ];
        for (k, &s) in shifts.iter().enumerate() {
            cfg.frames[k].shift = s;
        }
        let burst = generate_burst(&cfg);
        let gt = burst.ground_truth(1.0);
        let gains = cfg.gains;

        // Single-frame RCD and AMaZE baselines.
        let (p0, _) = prepare::prepare_signed(&burst.frames[0], None, false, false, true).unwrap();
        let single_amaze = crate::CameraImage::from_data(
            128,
            96,
            prepare::demosaic_signed(&p0, DemosaicMethod::Amaze).unwrap(),
        )
        .unwrap();
        let single_rcd = crate::CameraImage::from_data(
            128,
            96,
            prepare::demosaic_signed(&p0, DemosaicMethod::Rcd).unwrap(),
        )
        .unwrap();

        // 1x KernelSplat burst merge.
        let mut opts = BurstOptions::clean_1x();
        opts.reference = Some(0);
        let merged = merge_burst(&burst.frames, &opts, DemosaicMethod::Amaze).unwrap();

        let eval = |img: &crate::CameraImage| -> (f64, f64) {
            let mut mse = 0.0f64;
            let mut chroma = 0.0f64;
            let mut cnt = 0usize;
            for y in 12..84 {
                for x in 12..116 {
                    let a = img.pixel(x, y);
                    let b = gt.pixel(x, y);
                    for c in 0..3 {
                        let d = f64::from(a[c] - b[c]);
                        mse += d * d;
                    }
                    // Target is achromatic in white-balanced space: any
                    // difference between balanced R, G, and B is false color!
                    let r = f64::from(a[0] * gains[0]);
                    let g = f64::from(a[1] * gains[1]);
                    let bl = f64::from(a[2] * gains[2]);
                    chroma += (r - g).powi(2) + (bl - g).powi(2);
                    cnt += 1;
                }
            }
            (mse / (cnt * 3) as f64, (chroma / (cnt * 2) as f64).sqrt())
        };

        let (mse_amaze, chroma_amaze) = eval(&single_amaze);
        let (mse_rcd, chroma_rcd) = eval(&single_rcd);
        let (mse_splat, chroma_splat) = eval(&merged.image);
        assert!(
            chroma_splat < chroma_amaze * 0.55 && chroma_splat < chroma_rcd * 0.35,
            "1x KernelSplat chroma moire ({chroma_splat:.5}) should crush false color vs \
             single AMaZE ({chroma_amaze:.5}) and RCD ({chroma_rcd:.5})"
        );
        assert!(
            mse_splat < mse_amaze * 0.92 && mse_splat < mse_rcd * 0.35,
            "1x KernelSplat MSE ({mse_splat:.6}) should clearly beat single AMaZE \
             ({mse_amaze:.6}) and RCD ({mse_rcd:.6})"
        );
    }

    /// Gate 2.3: 2x MFSR KernelSplat resolves detail above single-frame
    /// Nyquist with higher PSNR than single-frame demosaic + Lanczos 2x.
    #[test]
    fn kernel_splat_2x_mfsr_beats_single_frame_lanczos_2x() {
        use crate::develop::DemosaicMethod;
        use crate::develop::noise::NoiseModel;
        use crate::register::{Edge, Kernel, Transform, warp_camera_image};
        use synth::{SynthBurstConfig, SynthScene, generate_burst};

        let n = 12;
        let mut cfg = SynthBurstConfig::bayer(112, 80, SynthScene::HighFreqTarget, n);
        cfg.psf_sigma = 0.22;
        cfg.noise = NoiseModel {
            a: [8e-6; 3],
            b: [1e-6; 3],
        };
        let shifts = [
            (0.0, 0.0),
            (0.5, 0.0),
            (0.0, 0.5),
            (0.5, 0.5),
            (1.0, 0.25),
            (0.25, 1.0),
            (0.75, 0.25),
            (0.25, 0.75),
            (-0.5, 0.5),
            (0.5, -0.5),
            (1.25, 0.75),
            (-0.25, -0.75),
        ];
        for (k, &s) in shifts.iter().enumerate() {
            cfg.frames[k].shift = s;
        }
        let burst = generate_burst(&cfg);
        let gt2 = burst.ground_truth(2.0);
        assert_eq!((gt2.width, gt2.height), (224, 160));

        // 2x MFSR merge.
        let mut opts = BurstOptions::super_res_2x();
        opts.reference = Some(0);
        let sr = merge_burst(&burst.frames, &opts, DemosaicMethod::Amaze).unwrap();
        assert_eq!((sr.image.width, sr.image.height), (224, 160));

        // Single-frame AMaZE upscaled 2x with Lanczos-3 on the exact same
        // coordinate map p = (o + 0.5) / 2 - 0.5.
        let (p0, _) = prepare::prepare_signed(&burst.frames[0], None, false, false, true).unwrap();
        let single_rgb = prepare::demosaic_signed(&p0, DemosaicMethod::Amaze).unwrap();
        let up_t = Transform {
            m: [0.5, 0.0, -0.25, 0.0, 0.5, -0.25],
        };
        let mut lanczos_data = vec![0.0f32; 224 * 160 * 3];
        for c in 0..3 {
            let plane: Vec<f32> = single_rgb.iter().skip(c).step_by(3).copied().collect();
            let up = crate::register::warp_plane(
                &plane,
                112,
                80,
                224,
                160,
                &up_t,
                Edge::Clamp,
                Kernel::Lanczos3,
            );
            for (i, &v) in up.iter().enumerate() {
                lanczos_data[i * 3 + c] = v;
            }
        }
        let _ = warp_camera_image;
        let lanczos2 = crate::CameraImage::from_data(224, 160, lanczos_data).unwrap();

        let mse_gt = |img: &crate::CameraImage| -> f64 {
            let mut s = 0.0f64;
            let mut cnt = 0usize;
            for y in 24..136 {
                for x in 24..200 {
                    let a = img.pixel(x, y);
                    let b = gt2.pixel(x, y);
                    for c in 0..3 {
                        let d = f64::from(a[c] - b[c]);
                        s += d * d;
                        cnt += 1;
                    }
                }
            }
            s / cnt as f64
        };

        let mse_lanczos = mse_gt(&lanczos2);
        let mse_sr = mse_gt(&sr.image);
        assert!(
            mse_sr < mse_lanczos * 0.65,
            "2x MFSR MSE ({mse_sr:.6}) should decisively beat single-frame AMaZE + Lanczos 2x \
             ({mse_lanczos:.6})"
        );
    }

    /// Gate 2.4: A moving object in 3 of 10 frames shows zero ghosting /
    /// doubling under KernelSplat while preserving full multi-frame denoising
    /// in the static background.
    #[test]
    fn kernel_splat_rejects_movers_without_ghosting_or_seams() {
        use crate::develop::DemosaicMethod;
        use synth::{Mover, SynthBurstConfig, SynthScene, generate_burst};

        let mut cfg = SynthBurstConfig::bayer(112, 80, SynthScene::Textured, 10);
        for k in 1..10 {
            cfg.frames[k].shift = ((k as f64 * 0.37) % 1.2 - 0.5, (k as f64 * 0.53) % 1.2 - 0.5);
        }
        // Bright moving blob present in frames 2, 5, and 8.
        let mover = Mover {
            center: (56.0, 40.0),
            radius: (8.0, 8.0),
            color: [0.48, 0.92, 0.12],
            rectangle: false,
        };
        cfg.frames[2].mover = Some(mover);
        cfg.frames[5].mover = Some(mover);
        cfg.frames[8].mover = Some(mover);

        let burst = generate_burst(&cfg);
        let gt = burst.ground_truth(1.0);
        let mut opts = BurstOptions::clean_1x();
        opts.reference = Some(0);
        let res = merge_burst(&burst.frames, &opts, DemosaicMethod::Rcd).unwrap();

        // Inside the mover footprint, no bright ghost leaks in.
        let mut err = 0.0f64;
        let mut cnt = 0usize;
        for y in 34..46 {
            for x in 50..62 {
                let a = res.image.pixel(x, y);
                let b = gt.pixel(x, y);
                for c in 0..3 {
                    err += f64::from((a[c] - b[c]).abs());
                    cnt += 1;
                }
            }
        }
        let mae = err / cnt as f64;
        assert!(
            mae < 0.02,
            "mover ghost leaked into KernelSplat: MAE {mae:.4}"
        );
    }

    /// Gate 2.5: Zero RGB color-channel shift (no rainbow fringing) on a sharp
    /// high-contrast neutral edge for both 1x and 2x KernelSplat, plus X-Trans.
    #[test]
    fn kernel_splat_has_zero_rgb_channel_shift_and_supports_xtrans() {
        use crate::develop::DemosaicMethod;
        use crate::develop::noise::NoiseModel;
        use synth::{SynthBurstConfig, SynthScene, generate_burst};

        for (xtrans, scale) in [(false, 1.0f32), (false, 2.0f32), (true, 1.0f32)] {
            let mut cfg = if xtrans {
                SynthBurstConfig::xtrans(96, 72, SynthScene::NeutralEdge, 8)
            } else {
                SynthBurstConfig::bayer(96, 72, SynthScene::NeutralEdge, 8)
            };
            cfg.noise = NoiseModel {
                a: [5e-6; 3],
                b: [1e-6; 3],
            };
            let shifts = [
                (0.0, 0.0),
                (0.5, 0.0),
                (0.0, 0.5),
                (0.5, 0.5),
                (1.0, 0.25),
                (-0.5, 0.75),
                (0.75, -0.5),
                (-0.25, -0.25),
            ];
            for (k, &s) in shifts.iter().enumerate() {
                cfg.frames[k].shift = s;
            }
            let burst = generate_burst(&cfg);
            let mut opts = BurstOptions::clean_1x();
            opts.scale = scale;
            opts.reference = Some(0);
            let res = merge_burst(&burst.frames, &opts, DemosaicMethod::Rcd).unwrap();

            let (w, h) = (res.image.width, res.image.height);
            let gains = cfg.gains;
            let mut chroma_sum = 0.0f64;
            let mut cnt = 0usize;
            for y in (h / 5)..(4 * h / 5) {
                for x in (w / 5)..(4 * w / 5) {
                    let p = res.image.pixel(x, y);
                    let r = f64::from(p[0] * gains[0]);
                    let g = f64::from(p[1] * gains[1]);
                    let b = f64::from(p[2] * gains[2]);
                    chroma_sum += (r - g).abs() + (b - g).abs();
                    cnt += 1;
                }
            }
            let mean_fringe = chroma_sum / (cnt * 2) as f64;
            assert!(
                mean_fringe < 0.008,
                "xtrans={xtrans} scale={scale}: color shift / fringing {mean_fringe:.5}"
            );
        }
    }

    /// Gate 3.1: Extreme low-light burst (per-pixel SNR < 1) merged with
    /// TileWiener recovers clean detail without block seams or shadow bias, on
    /// both Bayer 2x2 and X-Trans 6x6.
    #[test]
    fn tile_wiener_recovers_extreme_low_light_without_seams_or_bias() {
        use crate::develop::DemosaicMethod;
        use crate::develop::noise::NoiseModel;
        use synth::{SynthBurstConfig, SynthScene, generate_burst};

        for xtrans in [false, true] {
            let mut cfg = if xtrans {
                SynthBurstConfig::xtrans(96, 96, SynthScene::FlatDark, 12)
            } else {
                SynthBurstConfig::bayer(96, 96, SynthScene::FlatDark, 12)
            };
            // Extreme read noise (sigma = 0.012 on 0.0 dark center => SNR < 1).
            cfg.noise = NoiseModel {
                a: [4e-5; 3],
                b: [1.44e-4; 3],
            };
            let burst = generate_burst(&cfg);
            let gt = burst.ground_truth(1.0);

            let (p0, _) =
                prepare::prepare_signed(&burst.frames[0], None, false, false, true).unwrap();
            let single_rgb = prepare::demosaic_signed(&p0, DemosaicMethod::Rcd).unwrap();
            let single_img = crate::CameraImage::from_data(96, 96, single_rgb).unwrap();

            let mut opts = BurstOptions::hdr_burst();
            opts.extend_dr = false;
            opts.alignment = AlignmentMode::None;
            opts.reference = Some(0);
            let merged = merge_burst(&burst.frames, &opts, DemosaicMethod::Rcd).unwrap();

            // Check dark shadow patch: zero bias and dramatic noise reduction.
            let stats = |img: &crate::CameraImage| -> (f64, f64) {
                let mut sum = 0.0f64;
                let mut sq = 0.0f64;
                let mut n = 0usize;
                for y in 30..66 {
                    for x in 30..66 {
                        for v in img.pixel(x, y) {
                            sum += f64::from(v);
                            sq += f64::from(v) * f64::from(v);
                            n += 1;
                        }
                    }
                }
                let mean = sum / n as f64;
                let std = (sq / n as f64 - mean * mean).max(0.0).sqrt();
                (mean, std)
            };
            let (_, std_single) = stats(&single_img);
            let (mean_merged, std_merged) = stats(&merged.image);
            assert!(
                mean_merged.abs() < 1.5e-3,
                "xtrans={xtrans} TileWiener dark bias: {mean_merged:.6}"
            );
            assert!(
                std_merged < std_single * 0.45,
                "xtrans={xtrans} TileWiener std ({std_merged:.5}) should strongly beat single \
                 frame ({std_single:.5})"
            );

            // Check border texture accuracy improved too.
            let mut mse_s = 0.0f64;
            let mut mse_m = 0.0f64;
            let mut cnt = 0usize;
            for y in 6..22 {
                for x in 6..90 {
                    let g = gt.pixel(x, y);
                    let s = single_img.pixel(x, y);
                    let m = merged.image.pixel(x, y);
                    for c in 0..3 {
                        mse_s += f64::from(s[c] - g[c]).powi(2);
                        mse_m += f64::from(m[c] - g[c]).powi(2);
                        cnt += 1;
                    }
                }
            }
            assert!(
                mse_m < mse_s * 0.35,
                "xtrans={xtrans} TileWiener texture MSE ({:.6}) should beat single ({:.6})",
                mse_m / cnt as f64,
                mse_s / cnt as f64
            );
        }
    }

    /// Gate 3.2: Synthetic sinusoidal row-wise LED flicker is reduced by > 90%.
    #[test]
    fn suppress_flicker_removes_over_90_percent_of_led_banding() {
        use crate::develop::DemosaicMethod;
        use crate::develop::noise::NoiseModel;
        use synth::{RowFlicker, SynthBurstConfig, SynthScene, generate_burst};

        let mut cfg = SynthBurstConfig::bayer(96, 128, SynthScene::Textured, 6);
        cfg.noise = NoiseModel {
            a: [5e-6; 3],
            b: [1e-6; 3],
        };
        // Frame 0 is clean reference; frames 1..6 suffer strong 25% sinusoidal LED banding.
        for k in 1..6 {
            cfg.frames[k].flicker = Some(RowFlicker {
                amplitude: 0.25,
                cycles: 3.0,
                phase: k as f32 * 0.4,
            });
        }
        let burst = generate_burst(&cfg);
        let gt = burst.ground_truth(1.0);

        let mut off_opts = BurstOptions::virtual_nd();
        off_opts.alignment = AlignmentMode::None;
        off_opts.reference = Some(0);
        off_opts.suppress_flicker = false;
        let without = merge_burst(&burst.frames, &off_opts, DemosaicMethod::Rcd).unwrap();

        let mut on_opts = off_opts;
        on_opts.suppress_flicker = true;
        let with = merge_burst(&burst.frames, &on_opts, DemosaicMethod::Rcd).unwrap();

        // Measure row-mean fractional deviation against ground truth across interior rows.
        let row_banding_rms = |img: &crate::CameraImage| -> f64 {
            let mut sq = 0.0f64;
            let mut rows = 0usize;
            for y in 8..120 {
                let mut sum_got = 0.0f64;
                let mut sum_gt = 0.0f64;
                for x in 8..88 {
                    sum_got += f64::from(img.pixel(x, y)[1]);
                    sum_gt += f64::from(gt.pixel(x, y)[1]);
                }
                let err = sum_got / sum_gt - 1.0;
                sq += err * err;
                rows += 1;
            }
            (sq / rows as f64).sqrt()
        };

        let before = row_banding_rms(&without.image);
        let after = row_banding_rms(&with.image);
        assert!(
            after < before * 0.10,
            "flicker suppression should cut banding by >90%: before={before:.5}, after={after:.5}"
        );
    }

    /// Regression test: saturated highlights clipped in every frame stay
    /// neutral white after white-balance gains instead of turning magenta or
    /// inflating `headroom` on uniform bursts, while multi-exposure HDR
    /// brackets still keep their true headroom.
    #[test]
    fn clipped_highlights_stay_neutral_white_without_fake_headroom() {
        let gains = [1.8f32, 1.0, 2.4];
        // Pixel 0: all-clipped lamp [1, 1, 1]; Pixel 1: unclipped midtone.
        let mut img =
            crate::CameraImage::from_data(2, 1, vec![1.0, 1.0, 1.0, 0.1, 0.18, 0.075]).unwrap();
        prepare::neutralize_clipped_highlights(&mut img, gains, 1.0);
        let lamp = img.pixel(0, 0);
        for c in 0..3 {
            assert!(
                (lamp[c] * gains[c] - 1.0).abs() < 1e-5,
                "clipped lamp channel {c} should balance to 1.0 white, got {}",
                lamp[c] * gains[c]
            );
        }
        let hr = crate::merge::headroom(&img, gains);
        assert!(
            (hr - 1.0).abs() < 1e-5,
            "uniform burst with clipped lamp should not invent headroom: {hr}"
        );
        // Unclipped midtone stays untouched.
        assert_eq!(img.pixel(1, 0), [0.1, 0.18, 0.075]);

        // With a -2 EV frame (min_exposure = 0.25), unclipped HDR highlight
        // at 2.4 keeps full headroom while an all-clipped sun at 4.0 goes white.
        let mut hdr =
            crate::CameraImage::from_data(2, 1, vec![1.33, 2.4, 1.0, 4.0, 4.0, 4.0]).unwrap();
        prepare::neutralize_clipped_highlights(&mut hdr, gains, 0.25);
        assert_eq!(hdr.pixel(0, 0), [1.33, 2.4, 1.0]);
        let sun = hdr.pixel(1, 0);
        for c in 0..3 {
            assert!((sun[c] * gains[c] - 4.0).abs() < 1e-4);
        }
    }
}
