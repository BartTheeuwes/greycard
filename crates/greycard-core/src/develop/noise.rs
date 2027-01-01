//! The noise model, and how it is estimated from the frame itself.
//!
//! A sensor's noise at a level `x` (levels normalized, before white
//! balance) has variance `a * x + b`: the `a` term is photon shot noise,
//! amplified by the ISO gain; the `b` term is read noise. darktable ships a
//! database of `a` and `b` per camera and ISO, measured from test shots.
//! greycard does not have that database yet, and there is no ISO on
//! [`crate::raw::RawFrame`], so the model is measured from the frame:
//! this estimator is ours, not a port.
//!
//! The frame is cut into 16x16 blocks. In each block, per filter color,
//! the residual of every sample against the mean of its four same-color
//! neighbors two pixels away is squared and averaged: for white noise
//! that is 1.25 times the variance, and texture only adds to it. On
//! X-Trans, whose sites of a color sit at no one offset, the residual is
//! against every same-color site in the 5x5, weighted to be exact on a
//! plane ([`super::sites::planar_weights`]), and each squared residual
//! is divided by its own `1 + sum w^2`: 1.2 at a red or blue site (five
//! neighbors), 1.06 to 1.08 at a green one (twelve to sixteen). Blocks
//! are binned by mean level, evenly in the square root of the level so
//! the shadows get as many bins as the highlights, and in each bin the
//! quietest quarter of the blocks is taken as the noise-only population,
//! corrected for the bias that picking the quietest quarter introduces.
//! A weighted straight line through the bins is the model. Clipped blocks
//! are left out.
//!
//! What this cannot tell apart is fine, uniform texture at the noise's
//! scale, foliage at a distance say, from noise; a textured frame with no
//! flat area at some level overstates the noise there. Where the bins
//! climb with level as texture does, the line is held under the quiet
//! ones ([`under_quiet_bins`]), which takes back most of that, not all.
//! The database, when it comes, replaces the estimate rather than the
//! interface.

use rayon::prelude::*;

use super::clumps;
use super::sites::{Phases, Tap, linear, of_color, planar_weights};
use crate::error::{Error, Result};
use crate::raw::CfaPattern;

pub use super::rcd::is_bayer;

/// Variance as a straight line in level, per RGB channel.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NoiseModel {
    /// Shot noise: variance per unit of level.
    pub a: [f32; 3],
    /// Read noise: variance at zero level.
    pub b: [f32; 3],
}

impl NoiseModel {
    /// The variance of channel `c` at `level`.
    pub fn variance(&self, c: usize, level: f32) -> f32 {
        (self.a[c] * level + self.b[c]).max(0.0)
    }

    /// The standard deviation of channel `c` at `level`.
    pub fn sigma(&self, c: usize, level: f32) -> f32 {
        self.variance(c, level).sqrt()
    }

    /// The model of the same data after each channel is multiplied by a
    /// gain: a level `y = g x` has variance `g^2 (a x + b) = g a y + g^2 b`.
    pub fn after_gains(&self, gains: [f32; 3]) -> NoiseModel {
        let mut out = *self;
        for (c, g) in gains.into_iter().enumerate() {
            out.a[c] = g * self.a[c];
            out.b[c] = g * g * self.b[c];
        }
        out
    }

    /// True when no channel has measurable noise.
    pub fn is_silent(&self) -> bool {
        (0..3).all(|c| self.sigma(c, MID_GREY) < SILENT_SIGMA)
    }
}

/// The level the estimate is summarized at.
pub const MID_GREY: f32 = 0.18;
/// Below this standard deviation at mid grey a channel counts as clean.
pub const SILENT_SIGMA: f32 = 1e-5;

/// An estimated model and how much evidence it rests on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseEstimate {
    pub model: NoiseModel,
    /// Unclipped blocks that went into each channel's line.
    pub blocks: [usize; 3],
    /// Level bins with enough blocks to vote, per channel.
    pub bins: [usize; 3],
    /// What each channel's variance in `model` was raised by over what
    /// its photosites show against their neighbors, for noise that
    /// comes in clumps ([`super::clumps`]). 1 on all but such frames.
    pub raised: [f32; 3],
    /// The share of `model`'s variance a photosite has: under 1 only
    /// where it was raised.
    pub share: [f32; 3],
    /// `model` before the raise, where there was one.
    before: Option<NoiseModel>,
}

impl NoiseEstimate {
    /// A model with no raise, resting on `blocks` in `bins`.
    pub fn of(model: NoiseModel, blocks: [usize; 3], bins: [usize; 3]) -> Self {
        NoiseEstimate {
            model,
            blocks,
            bins,
            raised: [1.0; 3],
            share: [1.0; 3],
            before: None,
        }
    }

    /// The model before any raise, as the photosites show it against
    /// their neighbors: what the hot-pixel repair and the dual
    /// demosaic's threshold go by, which read a site against them too.
    pub fn measured(&self) -> NoiseModel {
        self.before.unwrap_or(self.model)
    }

    /// This estimate with each channel's variance raised by `raised`
    /// over what was measured, of which a photosite has `share`.
    pub fn raised_by(self, raised: [f32; 3], share: [f32; 3]) -> Self {
        let before = self.measured();
        NoiseEstimate {
            model: NoiseModel {
                a: std::array::from_fn(|c| before.a[c] * raised[c]),
                b: std::array::from_fn(|c| before.b[c] * raised[c]),
            },
            raised,
            share,
            before: Some(before),
            ..self
        }
    }

    /// One model for all three channels: each channel's line weighted
    /// by the blocks it rests on. A monochrome plane measured as a
    /// mosaic measures one noise three times.
    pub fn pooled(&self) -> NoiseEstimate {
        let total: usize = self.blocks.iter().sum();
        if total == 0 {
            return *self;
        }
        let mean =
            |v: [f32; 3]| (0..3).map(|c| v[c] * self.blocks[c] as f32).sum::<f32>() / total as f32;
        NoiseEstimate::of(
            NoiseModel {
                a: [mean(self.model.a); 3],
                b: [mean(self.model.b); 3],
            },
            [total; 3],
            [self.bins.iter().copied().max().unwrap_or(0); 3],
        )
    }
}

const BLOCK: usize = 16;
/// Per channel, per level bin: each block's (mean level, noise variance,
/// samples).
type Bins = [Vec<Vec<(f32, f32, usize)>>; 3];
pub(super) const BINS: usize = 32;
/// Blocks a bin needs before its quietest quarter means anything.
const MIN_BLOCKS_PER_BIN: usize = 8;
/// Same-color samples a block needs to be counted.
const MIN_SAMPLES: usize = 32;
/// A sample at or above this is clipped; its block is left out.
pub(super) const CLIP: f32 = 0.98;
/// The residual against four neighbors has 1 + 4/16 of the variance.
const RESIDUAL_GAIN: f32 = 1.25;

/// Whether [`estimate_noise`] reads this pattern: 2x2 Bayer or X-Trans.
pub fn measures(pattern: &CfaPattern) -> bool {
    is_bayer(pattern) || pattern.is_xtrans()
}

/// Estimate the noise model of a Bayer or an X-Trans mosaic. `samples`
/// are levels normalized to 0..1, before white balance. A frame with no
/// unclipped blocks gives a silent model, not an error. A channel whose
/// levels show no shot noise takes the others' ([`share_shot_noise`]),
/// and a noisy Bayer frame has the variance of each color whose noise
/// comes in clumps raised to what the clumps show ([`super::clumps`]).
pub fn estimate_noise(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
) -> Result<NoiseEstimate> {
    let (fit, levels) = fit_mosaic(samples, width, height, pattern)?;
    let mut estimate = share_shot_noise(fit, levels);
    if clumps::is_noisy(&estimate.model)
        && let Some(found) = clumps::measure(samples, width, height, pattern)
    {
        let raised = found.raise(estimate.model.sigma(1, MID_GREY));
        log::debug!("noise: clumps {found:.2?}, raised by {raised:.2?}");
        if raised != [1.0; 3] {
            estimate = estimate.raised_by(raised, found.share(raised));
        }
    }
    Ok(estimate)
}

/// The noise of a monochrome sensor's plane, whose photosites are all
/// one color: read as a mosaic, one model for its three channels.
pub fn estimate_plane_noise(samples: &[f32], width: usize, height: usize) -> Result<NoiseEstimate> {
    let (fit, levels) = fit_mosaic(samples, width, height, &CfaPattern::rggb())?;
    Ok(share_shot_noise(fit, levels).pooled())
}

/// The least fraction of the sensor's slope a channel's may read
/// ([`share_shot_noise`]): a slope of half another's is still a star
/// stabilized within sqrt(2) of it, since the transform runs as
/// `2 sqrt(x / a)`.
const SHOT_FLOOR: f32 = 0.5;

/// A channel whose fit found no shot noise, or under [`SHOT_FLOOR`] of
/// the other two's (their mean, weighted by blocks: its levels sat too
/// close together, or too near black, to show a slope, as a night
/// sky's blue does), is raised to that floor of the block-weighted
/// mean slope of the channels above it. Before white balance every
/// photosite has the one conversion gain, so the slope is the
/// sensor's, not the color's. The raise is continuous: a channel just
/// under the floor is raised by a sliver, and one at or above it keeps
/// its line to the bit. Two channels under it leave the third alone to
/// say the slope; a model with no slope anywhere (a clean frame) is
/// left as it is. A channel with no bins at all takes the whole mean
/// slope and the read noise of those above.
///
/// Its read noise gives back what the raise adds at its own mean level,
/// `levels[c]`, so its variance there stays what its blocks measured,
/// but never below zero: where the blocks measured less than the raised
/// slope alone gives there, the channel reads noisier than it was
/// measured, which near black costs a little more smoothing and
/// nothing else. (The level is every bin's, weighted by blocks, not
/// only those the line kept: the line's kept bins are not handed out.)
///
/// Left near zero, the variance-stabilizing transform is linear for
/// that channel and a bright point in it stabilizes ten times past any
/// other: a star, to the learned denoiser, is then far outside anything
/// it was trained on.
fn share_shot_noise(mut estimate: NoiseEstimate, levels: [f32; 3]) -> NoiseEstimate {
    let weight = |c: usize| estimate.blocks[c].max(1) as f64;
    let a = estimate.model.a;
    let others = |c: usize| {
        let (o1, o2) = ((c + 1) % 3, (c + 2) % 3);
        ((a[o1] as f64 * weight(o1) + a[o2] as f64 * weight(o2)) / (weight(o1) + weight(o2))) as f32
    };
    let weak: Vec<bool> = (0..3).map(|c| a[c] < SHOT_FLOOR * others(c)).collect();
    if !weak.contains(&true) || !weak.contains(&false) {
        return estimate;
    }
    // The mean of the channels above the floor: with both others above
    // it, that is `others(c)`, so a channel crossing the floor moves
    // its slope by nothing.
    let sound: Vec<usize> = (0..3).filter(|&c| !weak[c]).collect();
    let total: f64 = sound.iter().map(|&c| weight(c)).sum();
    let mean =
        |v: [f32; 3]| (sound.iter().map(|&c| v[c] as f64 * weight(c)).sum::<f64>() / total) as f32;
    let (shared_a, shared_b) = (mean(a), mean(estimate.model.b));
    for c in (0..3).filter(|&c| weak[c]) {
        if estimate.bins[c] == 0 {
            estimate.model.a[c] = shared_a;
            estimate.model.b[c] = shared_b;
            continue;
        }
        let raised = a[c].max(SHOT_FLOOR * shared_a);
        estimate.model.b[c] = (estimate.model.b[c] - (raised - a[c]) * levels[c]).max(0.0);
        estimate.model.a[c] = raised;
    }
    estimate
}

/// [`estimate_noise`]'s fit, each channel's line as its bins drew it,
/// and each channel's mean level there ([`fit_bins_at`]).
fn fit_mosaic(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
) -> Result<(NoiseEstimate, [f32; 3])> {
    if !measures(pattern) {
        return Err(Error::Unsupported(format!(
            "noise estimation needs a 2x2 Bayer or an X-Trans pattern, got {pattern}"
        )));
    }
    if width < BLOCK + 4 || height < BLOCK + 4 {
        let silent = NoiseEstimate::of(NoiseModel::default(), [0; 3], [0; 3]);
        return Ok((silent, [0.0; 3]));
    }
    let at = |i: usize| samples[i];
    let rows = if is_bayer(pattern) {
        block_rows(samples, width, height, pattern, |i, v| {
            let neighbors = (at(i - 2) + at(i + 2) + at(i - 2 * width) + at(i + 2 * width)) * 0.25;
            let r = v - neighbors;
            r * r
        })
    } else {
        // Each site's taps, and the factor that puts its squared
        // residual on the scale the blocks divide by.
        let table = Phases::build(pattern, |y, x| {
            let color = pattern.color_at(y, x).rgb_index().expect("X-Trans is RGB");
            let offsets = of_color(pattern, y, x, color, 2);
            let weights = planar_weights(&offsets).expect("X-Trans sites span a plane");
            let gain = 1.0 + weights.iter().map(|w| w * w).sum::<f32>();
            let taps: Vec<Tap> = offsets
                .iter()
                .zip(weights)
                .map(|(&(dy, dx), w)| (dy, dx, w))
                .collect();
            (linear(&taps, width), RESIDUAL_GAIN / gain)
        });
        block_rows(samples, width, height, pattern, |i, v| {
            let (taps, scale) = table.at(i / width, i % width);
            let neighbors: f32 = taps
                .iter()
                .map(|&(o, w)| w * at((i as isize + o) as usize))
                .sum();
            let r = v - neighbors;
            r * r * scale
        })
    };
    Ok(fit_bins_at(rows, Line::Mosaic))
}

/// The noise of a developed picture, on the denoiser's luma and two
/// chroma axes ([`super::denoise`]'s orthonormal Y0U0V0): a picture's
/// grain is correlated between its channels (the demosaic's color
/// differences, the matrix, a denoise that cuts chroma harder than
/// luma), and only on these axes is it close to independent. Each
/// axis's variance is a line in the pixel's mean level, `(r+g+b)/3`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PictureNoise {
    /// Per axis (luma, then the two chroma): variance at a mean level.
    pub axes: NoiseModel,
    /// How coarse the grain is, on the luma and on the chroma, by
    /// level.
    pub shape: ShapeBins,
}

/// What a picture's [`GrainShape`] is read from: per level bin (the
/// fit's bins), per group (luma, chroma), the summed residual variances
/// at distance one and two of the blocks read for the shape, and how
/// many blocks went in.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShapeBins {
    sums: [[[f64; 2]; 2]; BINS],
    blocks: [[u32; 2]; BINS],
}

impl ShapeBins {
    /// The grain's shape at `level`, where the amplitude and the
    /// shortfall are read: pooled from the level's bin and its two
    /// neighbors, or from every bin when fewer than
    /// [`MIN_BLOCKS_PER_BIN`] of a group's blocks lie in those.
    pub fn at(&self, level: f32) -> GrainShape {
        let bin = level_bin(level);
        let pool = |g: usize, bins: std::ops::RangeInclusive<usize>| {
            bins.fold((0.0f64, 0.0f64, 0u32), |(n, f, c), b| {
                let [bn, bf] = self.sums[b][g];
                (n + bn, f + bf, c + self.blocks[b][g])
            })
        };
        GrainShape {
            ratio: std::array::from_fn(|g| {
                let (mut n, mut f, c) = pool(g, bin.saturating_sub(1)..=(bin + 1).min(BINS - 1));
                if (c as usize) < MIN_BLOCKS_PER_BIN {
                    (n, f, _) = pool(g, 0..=BINS - 1);
                }
                if f > 0.0 { (n / f).sqrt() as f32 } else { 1.0 }
            }),
        }
    }

    /// The same `ratio` at every level, from enough blocks.
    #[cfg(test)]
    fn uniform(ratio: [f32; 2]) -> Self {
        let r = ratio.map(|r| [f64::from(r * r), 1.0]);
        ShapeBins {
            sums: [r; BINS],
            blocks: [[MIN_BLOCKS_PER_BIN as u32; 2]; BINS],
        }
    }
}

/// The bin of the fit a block or a pixel of `level` falls in: evenly in
/// the square root of the level.
pub(super) fn level_bin(level: f32) -> usize {
    ((level.max(0.0).sqrt() * BINS as f32) as usize).min(BINS - 1)
}

/// How coarse a picture's grain is, on its luma and on its chroma: the
/// ratio of its residual spreads at distances one and two, 1 for white.
/// A demosaic leaves grain coarser than white, and a learned denoise
/// far coarser, its leftover in soft streaks; drawn white to the
/// amplitude at distance two, the grain would be finer than the
/// frame's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrainShape {
    /// The residual's spread at distance one over its spread at
    /// distance two: luma, chroma.
    pub ratio: [f32; 2],
}

impl Default for GrainShape {
    fn default() -> Self {
        GrainShape { ratio: [1.0; 2] }
    }
}

/// The widest Gaussian a grain is smoothed by, in pixels.
const MAX_GRAIN_WIDTH: f32 = 3.0;
/// A block whose residual at distance two is past this many times the
/// fit's at its level is taken for texture and left out of the shape.
const SHAPE_CEILING: f32 = 1.5;

/// The separable kernel of a grain of `width` ([`GrainShape`]): a
/// sampled Gaussian out to three widths, scaled so its squared taps sum
/// to one, so unit white noise through it along both axes keeps unit
/// variance. A width of 0 is the single tap 1.
pub fn grain_kernel(width: f32) -> Vec<f32> {
    if width <= 0.0 {
        return vec![1.0];
    }
    let r = (3.0 * width).ceil() as i32;
    let k: Vec<f32> = (-r..=r)
        .map(|x| (-((x * x) as f32) / (2.0 * width * width)).exp())
        .collect();
    let norm = k.iter().map(|v| v * v).sum::<f32>().sqrt();
    k.into_iter().map(|v| v / norm).collect()
}

/// The variance of the residual at distance `d`, the pixel less the
/// mean of its four neighbors `d` away, of unit white noise through
/// `kernel` along both axes: [`RESIDUAL_GAIN`] for white. With the
/// kernel's autocorrelation `a`, the field's correlation at (dx, dy)
/// is a(dx)·a(dy), and the residual's variance is
/// 1.25 − 2a(d) + a(2d)/4 + a(d)²/2.
fn residual_gain(kernel: &[f32], d: usize) -> f32 {
    let a = |lag: usize| -> f32 {
        kernel
            .iter()
            .zip(kernel.iter().skip(lag))
            .map(|(x, y)| x * y)
            .sum()
    };
    let (near, far) = (a(d), a(2 * d));
    RESIDUAL_GAIN - 2.0 * near + far / 4.0 + near * near / 2.0
}

/// The spread at distance one over distance two of white noise through
/// the kernel of `width`: 1 at 0, falling as the width grows.
fn shape_ratio(width: f32) -> f32 {
    let k = grain_kernel(width);
    (residual_gain(&k, 1) / residual_gain(&k, 2)).sqrt()
}

/// The width whose [`shape_ratio`] is `ratio`, by bisection. A ratio
/// of 1 or more (white, or finer, as a sharpening leaves it) is drawn
/// white.
fn width_for(ratio: f32) -> f32 {
    if ratio.is_nan() || ratio >= 1.0 {
        return 0.0;
    }
    if ratio <= shape_ratio(MAX_GRAIN_WIDTH) {
        return MAX_GRAIN_WIDTH;
    }
    let (mut lo, mut hi) = (0.0f32, MAX_GRAIN_WIDTH);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if shape_ratio(mid) > ratio {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

impl PictureNoise {
    /// The luma's standard deviation at `level`, per channel: the
    /// spread a grey's three channels share.
    pub fn luma_sigma(&self, level: f32) -> f32 {
        (self.axes.variance(0, level) / 3.0).sqrt()
    }

    pub fn is_silent(&self) -> bool {
        self.axes.is_silent()
    }

    /// The noise as the profiled denoise takes it: one line for all
    /// three channels, as if each had noise of its own. The luma axis's,
    /// since a rendered picture's grain is mostly shared by its channels
    /// (a camera smooths the color harder), and a channel's own variance
    /// is then as little as a third of what the luma carries; or the
    /// mean of the three axes', a channel's own, where the color is the
    /// noisier. For noise with no correlation the two are the same.
    ///
    /// Beside it, the share of that line's variance a channel really
    /// has, at mid grey: what the denoise's inverse is to correct for
    /// (`DenoiseOptions::kept`), or it lifts the shadows.
    pub fn per_channel(&self) -> (NoiseModel, f32) {
        let one = |of: &dyn Fn([f32; 3]) -> f32| NoiseModel {
            a: [of(self.axes.a); 3],
            b: [of(self.axes.b); 3],
        };
        let luma = one(&|v| v[0]);
        let mean = one(&|v| v.iter().sum::<f32>() / 3.0);
        let (own, shared) = (mean.variance(0, MID_GREY), luma.variance(0, MID_GREY));
        if own >= shared {
            (mean, 1.0)
        } else {
            (luma, own / shared)
        }
    }
}

/// The noise model of a rendered picture (a JPEG, a TIFF), which comes
/// with none: measured on the whole of it in linear values
/// ([`estimate_picture_noise`], by its quietest blocks:
/// [`Quiet::Least`]), for the profiled denoise, and the share of it
/// each channel has ([`PictureNoise::per_channel`]).
pub fn rendered_noise(data: &[f32], width: usize, height: usize) -> (NoiseModel, f32) {
    let known = vec![true; width * height];
    measure_picture(data, width, height, &known, Quiet::Least).per_channel()
}

/// Which of a bin's blocks a picture's noise is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quiet {
    /// The quietest quarter, as a mosaic's: a fill's, whose window may
    /// hold few blocks, and whose grain is to match its surround.
    Quarter,
    /// The quietest [`LEAST_SHARE`], of all the blocks or of the even
    /// ones ([`EVEN`]), whichever reads the lower. Where a frame is
    /// leaves or moss from edge to edge, a quarter of a bin's blocks is
    /// still leaves; a whole frame has blocks enough to ask for fewer.
    /// Texture only adds variance, so the lower reading is the nearer.
    /// Its shape is not read.
    Least,
}

/// The share of a bin's blocks [`Quiet::Least`] reads.
const LEAST_SHARE: f64 = 0.02;
/// The blocks it reads at least, where a quarter of the bin has them.
const LEAST_BLOCKS: usize = 8;
/// A block is even when none of its quarters has more than this many
/// times the variance of another: grain is as strong all over a block,
/// an edge or a leaf is not.
const EVEN: f64 = 1.7;
/// A picture with more than this share of its blocks perfectly still is
/// a drawing or a screenshot, whose other blocks are lettering and
/// edges, unless those are as alike as grain ([`GRAIN_SPREAD`]) and enough
/// of them even ([`EVEN_SHARE`]).
const STILL_SHARE: f64 = 0.05;
/// The share of a picture's blocks that are even where it is grain: a
/// fifth or more in camera JPEGs, a twentieth in lettering, and a
/// seventh in the most regular we drew.
const EVEN_SHARE: f64 = 0.18;
/// The most a level's middle block varies over its quarter one where
/// what it holds is grain, whose blocks are all about as noisy;
/// texture's are twice apart and more. Camera JPEGs of plain grain
/// mostly read 1.1 to 1.25.
const GRAIN_SPREAD: f32 = 1.35;
/// Where a level is grain, blocks this many times quieter than its
/// quarter one are another matter, a patch blurred or smoothed after,
const PATCH_UNDER: f32 = 4.0;
/// if they are no more than this share of the level.
const PATCH_SHARE: f64 = 0.1;
/// A block with this share of its pixels at black says nothing: its
/// noise is cut off there, or it is lettering on black.
const BLACK_SHARE: usize = 4;

/// Estimate the noise of a picture of three interleaved channels a
/// pixel, a demosaiced one in its own linear values, from the pixels
/// `known` marks, on the axes of [`PictureNoise`]. The same blocks,
/// residual, and quiet quarter of each bin as [`estimate_noise`], the
/// line through the bins drawn to their relative error and without
/// the bins of texture ([`Line::Relative`]): a fill's window may hold
/// no plain stretch at some levels; the neighbors are two
/// pixels away, as a mosaic's same-color ones are, past most of the
/// correlation a demosaic leaves between neighbors, so what is
/// measured is the noise's variance at high frequency. The residuals
/// at distance one and two are read on the luminance and the chroma
/// too, in the blocks whose residual at two is near the fit's at their
/// level, and their ratio, kept per level bin ([`ShapeBins`]), is the
/// grain's shape: noise drawn to the two ([`add_picture_noise`])
/// matches the picture's at both distances. A block is read when it
/// and the two pixels round it are all known.
///
/// A picture has no one clip, and its highlights may be made up
/// smooth (reconstructed past 1, or a clipped camera channel mixed
/// through the matrix), which would pass for the quietest blocks at
/// their level. So a block reaching the brightest value of a channel
/// is left out, and the line is fitted twice, the second time without
/// the blocks quieter than a sixteenth of what the first gave at their
/// level, among those reaching within two stops of a channel's
/// brightest value.
pub fn estimate_picture_noise(
    data: &[f32],
    width: usize,
    height: usize,
    known: &[bool],
) -> PictureNoise {
    measure_picture(data, width, height, known, Quiet::Quarter)
}

/// [`estimate_picture_noise`], from the blocks `quiet` names.
fn measure_picture(
    data: &[f32],
    width: usize,
    height: usize,
    known: &[bool],
    quiet: Quiet,
) -> PictureNoise {
    if width < BLOCK + 4 || height < BLOCK + 4 || data.len() != width * height * 3 {
        return PictureNoise::default();
    }
    // How many unknown pixels lie above and left of each corner.
    let stride = width + 1;
    let mut unknown = vec![0u32; stride * (height + 1)];
    let mut peak = [f32::MIN; 3];
    for y in 0..height {
        let mut row = 0u32;
        for x in 0..width {
            let i = y * width + x;
            row += u32::from(!known[i]);
            unknown[(y + 1) * stride + x + 1] = unknown[y * stride + x + 1] + row;
            if known[i] {
                for c in 0..3 {
                    peak[c] = peak[c].max(data[i * 3 + c]);
                }
            }
        }
    }
    let unknown_in = |x0: usize, y0: usize, x1: usize, y1: usize| {
        unknown[y1 * stride + x1] + unknown[y0 * stride + x0]
            - unknown[y0 * stride + x1]
            - unknown[y1 * stride + x0]
    };
    let near_peak = peak.map(|p| if p > 0.0 { p * PEAK_FRACTION } else { f32::MAX });
    let toward_peak = peak.map(|p| {
        if p > 0.0 {
            p * FLOOR_FRACTION
        } else {
            f32::MAX
        }
    });
    let yuv = |i: usize| super::denoise::to_yuv([data[i * 3], data[i * 3 + 1], data[i * 3 + 2]]);
    let block_rows: Vec<usize> = (2..height - 2 - BLOCK + 1).step_by(BLOCK).collect();
    let lum = |i: usize| {
        let p = &data[i * 3..i * 3 + 3];
        super::sharpen::LUMA[0] * p[0]
            + super::sharpen::LUMA[1] * p[1]
            + super::sharpen::LUMA[2] * p[2]
    };
    // Per block: its mean level, each axis's variance from the residual
    // at distance two and at distance one, the luminance's at one and
    // two, whether each axis is even across it ([`EVEN`]), and whether
    // it reaches toward a channel's peak.
    type Block = (f32, [f32; 3], [f32; 3], [f32; 2], [bool; 3], bool);
    let blocks: Vec<Block> = block_rows
        .par_iter()
        .flat_map_iter(|&by| {
            let mut out = Vec::new();
            'block: for bx in (2..width - 2 - BLOCK + 1).step_by(BLOCK) {
                if unknown_in(bx - 2, by - 2, bx + BLOCK + 2, by + BLOCK + 2) > 0 {
                    continue;
                }
                let mut sum = 0.0f64;
                let mut quarters = [[0.0f64; 4]; 3];
                let mut sq1 = [0.0f64; 3];
                let mut sql = [0.0f64; 2];
                let mut high = false;
                let mut black = 0;
                for y in by..by + BLOCK {
                    for x in bx..bx + BLOCK {
                        let i = y * width + x;
                        let quarter = (y - by) / (BLOCK / 2) * 2 + (x - bx) / (BLOCK / 2);
                        let p = &data[i * 3..i * 3 + 3];
                        if (0..3).any(|c| p[c] >= near_peak[c]) {
                            continue 'block;
                        }
                        high |= (0..3).any(|c| p[c] >= toward_peak[c]);
                        black += usize::from(p.iter().all(|&v| v <= 0.0));
                        sum += (p[0] + p[1] + p[2]) as f64 / 3.0;
                        let v = yuv(i);
                        let n = [
                            yuv(i - 2),
                            yuv(i + 2),
                            yuv(i - 2 * width),
                            yuv(i + 2 * width),
                        ];
                        let m = [yuv(i - 1), yuv(i + 1), yuv(i - width), yuv(i + width)];
                        for k in 0..3 {
                            let r = v[k] - (n[0][k] + n[1][k] + n[2][k] + n[3][k]) * 0.25;
                            quarters[k][quarter] += (r * r) as f64;
                            let r = v[k] - (m[0][k] + m[1][k] + m[2][k] + m[3][k]) * 0.25;
                            sq1[k] += (r * r) as f64;
                        }
                        let l = lum(i);
                        for (d, s) in [1, 2].into_iter().zip(sql.iter_mut()) {
                            let around =
                                lum(i - d) + lum(i + d) + lum(i - d * width) + lum(i + d * width);
                            let r = l - around * 0.25;
                            *s += (r * r) as f64;
                        }
                    }
                }
                if quiet == Quiet::Least && black * BLACK_SHARE >= BLOCK * BLOCK {
                    continue;
                }
                let n = (BLOCK * BLOCK) as f64;
                let var = |s: [f64; 3]| s.map(|s| (s / n) as f32 / RESIDUAL_GAIN);
                let sq = quarters.map(|q| q.iter().sum::<f64>());
                let even = quarters.map(|q| {
                    let most = q.iter().copied().fold(0.0, f64::max);
                    most <= EVEN * q.iter().copied().fold(f64::INFINITY, f64::min)
                });
                out.push((
                    (sum / n) as f32,
                    var(sq),
                    var(sq1),
                    sql.map(|s| (s / n) as f32),
                    even,
                    high,
                ));
            }
            out
        })
        .collect();
    let binned = |keep: &dyn Fn(usize, f32, f32, bool) -> bool, evens: bool| {
        let mut bins: Bins = std::array::from_fn(|_| vec![Vec::new(); BINS]);
        let mut counts = [0usize; 3];
        for &(level, var, _, _, even, high) in &blocks {
            let bin = level_bin(level);
            for k in 0..3 {
                if var[k] > STILL && (even[k] || !evens) && keep(k, level, var[k], high) {
                    bins[k][bin].push((level, var[k], BLOCK * BLOCK));
                    counts[k] += 1;
                }
            }
        }
        (bins, counts)
    };
    // A rendered picture has no made-up highlights, and a plain sky over
    // texture would fall under the floor below.
    if quiet == Quiet::Least {
        let (all, moving) = binned(&|_, _, _, _| true, false);
        let (even, evens) = binned(&|_, _, _, _| true, true);
        // Grain is even across a block too, as lettering is not.
        let alike = grain_share(&all[0]) > 0.5 && evens[0] as f64 > EVEN_SHARE * moving[0] as f64;
        let axes = fit_least(all, even);
        let still = blocks.iter().filter(|b| b.1[0] <= STILL).count();
        let drawn = still as f64 > STILL_SHARE * blocks.len() as f64 && !alike;
        return PictureNoise {
            axes: if drawn { NoiseModel::default() } else { axes },
            ..Default::default()
        };
    }
    // The floor is for made-up highlights, so it is held only where a
    // block reaches toward a channel's peak: below that, a picture all
    // texture lifts the first fit, and a dark bin's true quiet blocks
    // would fall under it. The first line is weighted by blocks, so
    // made-up highlights, a few bins far under the grain, cannot hold
    // it down to their own; the second by relative error, so a few
    // bins of texture far over it cannot lift it.
    let first = fit_bins(vec![binned(&|_, _, _, _| true, false)], Line::Counts).model;
    let kept = |k: usize, level: f32, var: f32, high: bool| {
        !high || var * QUIET_FLOOR >= first.variance(k, level.max(0.0))
    };
    let axes = fit_bins(vec![binned(&kept, false)], Line::Relative).model;
    // The shape from the blocks the second fit keeps that lie near
    // it, since texture reads coarser than grain, binned by level as
    // the fit is, so it is read where the hole is ([`ShapeBins::at`]):
    // the luma's from the luminance, which leans on the green, finer
    // than the red and the blue after a demosaic, as the eye does; the
    // chroma's from its two axes together.
    let mut shape = ShapeBins::default();
    for &(level, far, near, luminance, _, high) in &blocks {
        let bin = level_bin(level);
        for k in 0..3 {
            let l = level.max(0.0);
            let fit = axes.variance(k, l);
            let kept = kept(k, l, far[k], high);
            if fit > STILL && far[k] > STILL && kept && far[k] <= SHAPE_CEILING * fit {
                let g = usize::from(k > 0);
                let [n, f] = if k == 0 { luminance } else { [near[k], far[k]] };
                shape.sums[bin][g][0] += n as f64;
                shape.sums[bin][g][1] += f as f64;
                shape.blocks[bin][g] += 1;
            }
        }
    }
    PictureNoise { axes, shape }
}

/// A block with a value this close to a channel's brightest is left
/// out of a picture's estimate.
const PEAK_FRACTION: f32 = 0.99;
/// A block quieter than the first fit over this is made, not seen.
const QUIET_FLOOR: f32 = 16.0;
/// A block with a value past this fraction of a channel's brightest,
/// two stops under it, is near enough the peak to be held to the floor.
const FLOOR_FRACTION: f32 = 0.25;
/// A block whose variance is no more than this does not move at all.
const STILL: f32 = 1e-14;

/// Noise added to `data`, three interleaved channels a pixel `width`
/// wide whose top left lies at `origin` in the frame, where `mask` is
/// nonzero: per axis of [`PictureNoise`], at the pixel's own mean
/// level, the variance `model` gives less what `present` says it
/// carries already, drawn on those axes and rotated back. The shortfall
/// is taken at distances one and two alike ([`GrainShape`]), at the
/// masked pixels' mean level, so grain added over a fill with coarse
/// grain of its own is finer to make up the difference: each axis is
/// drawn white, smoothed by the Gaussian whose ratio is the
/// shortfall's, and scaled so its residual at distance two has the
/// shortfall's variance; at a width of 0 the draw is the white one.
/// Drawn from `seed` and the pixel's place in the frame alone, so the
/// same call gives the same noise wherever its window lies. Returns
/// the widths drawn, per axis.
pub fn add_picture_noise(
    data: &mut [f32],
    width: usize,
    origin: (usize, usize),
    mask: &[f32],
    model: &PictureNoise,
    present: &PictureNoise,
    seed: u64,
) -> [f32; 3] {
    let height = data.len() / 3 / width.max(1);
    if width == 0 || height == 0 {
        return [0.0; 3];
    }
    let widths = shortfall_widths(data, mask, model, present);
    let kernels: [Vec<f32>; 3] = widths.map(grain_kernel);
    let gains: [f32; 3] = std::array::from_fn(|k| draw_gain(&kernels[k]));
    let pad = kernels.iter().map(|k| k.len() / 2).max().unwrap_or(0);
    let (pw, ph) = (width + 2 * pad, height + 2 * pad);
    let white: Vec<[f32; 3]> = (0..pw * ph)
        .into_par_iter()
        .map(|i| {
            let x = origin.0 as i64 + (i % pw) as i64 - pad as i64;
            let y = origin.1 as i64 + (i / pw) as i64 - pad as i64;
            let (x, y) = (x as u32 as u64, y as u32 as u64);
            let mut state = seed ^ (y << 32 | x).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            std::array::from_fn(|_| gauss(&mut state))
        })
        .collect();
    let fields: Vec<Vec<f32>> = (0..3)
        .map(|k| {
            let kernel = &kernels[k];
            let skip = pad - kernel.len() / 2;
            // Along the rows, every padded row, then down the columns.
            let mut across = vec![0.0f32; width * ph];
            across
                .par_chunks_mut(width)
                .enumerate()
                .for_each(|(y, row)| {
                    let line = &white[y * pw + skip..];
                    for (x, out) in row.iter_mut().enumerate() {
                        *out = kernel
                            .iter()
                            .enumerate()
                            .map(|(j, t)| t * line[x + j][k])
                            .sum();
                    }
                });
            let mut field = vec![0.0f32; width * height];
            field
                .par_chunks_mut(width)
                .enumerate()
                .for_each(|(y, row)| {
                    for (j, t) in kernel.iter().enumerate() {
                        let line = &across[(y + skip + j) * width..][..width];
                        for (out, v) in row.iter_mut().zip(line) {
                            *out += t * v;
                        }
                    }
                });
            field
        })
        .collect();
    for (i, px) in data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        if mask[i] <= 0.0 {
            continue;
        }
        let level = ((px[0] + px[1] + px[2]) / 3.0).max(0.0);
        let draw: [f32; 3] = std::array::from_fn(|k| {
            let var = model.axes.variance(k, level) - present.axes.variance(k, level);
            if var > 0.0 {
                (var * gains[k]).sqrt() * fields[k][i]
            } else {
                0.0
            }
        });
        let add = super::denoise::from_yuv(draw);
        for c in 0..3 {
            px[c] += add[c];
        }
    }
    widths
}

/// The variance a unit of the draw through `kernel` is scaled by:
/// what white reads at distance two against what the smoothed draw
/// reads there, so the draw reads as the shortfall at two; but never
/// past 1, so it carries no more variance than the shortfall itself.
/// Past 1 the boost makes a wide draw, read small at two, into
/// blotches many times the grain: on a frame the denoiser smoothed,
/// whose residual is small because it was taken out, not because its
/// grain is wide, a draw of width 3 was scaled by 60 in variance. The
/// draw then reads short at two, which is the lesser wrong.
fn draw_gain(kernel: &[f32]) -> f32 {
    (RESIDUAL_GAIN / residual_gain(kernel, 2)).min(1.0)
}

/// The width each axis's added grain is smoothed by: at the masked
/// pixels' mean level, the variance `model` gives at distance two less
/// what `present` carries, and the same at distance one through each's
/// [`GrainShape`], their ratio solved for ([`width_for`]).
fn shortfall_widths(
    data: &[f32],
    mask: &[f32],
    model: &PictureNoise,
    present: &PictureNoise,
) -> [f32; 3] {
    let (mut sum, mut n) = (0.0f64, 0usize);
    for (px, &m) in data.as_chunks::<3>().0.iter().zip(mask) {
        if m > 0.0 {
            sum += f64::from(px[0] + px[1] + px[2]) / 3.0;
            n += 1;
        }
    }
    let level = if n > 0 {
        (sum / n as f64).max(0.0) as f32
    } else {
        0.0
    };
    std::array::from_fn(|k| {
        let g = usize::from(k > 0);
        let (far_m, far_p) = (
            model.axes.variance(k, level),
            present.axes.variance(k, level),
        );
        let far = far_m - far_p;
        if far <= 0.0 {
            return 0.0;
        }
        let (frame, fill) = (model.shape.at(level), present.shape.at(level));
        let near = far_m * frame.ratio[g].powi(2) - far_p * fill.ratio[g].powi(2);
        // The fill finer than the frame already (near below 0): the
        // widest draw. A shortfall finer than white (a ratio past 1):
        // white, short at one, since a draw cannot be finer.
        width_for((near.max(0.0) / far).sqrt())
    })
}

/// One standard normal sample from `state`, moved on (splitmix64 and
/// Box-Muller).
fn gauss(state: &mut u64) -> f32 {
    let mut next = || {
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        ((z >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let (u1, u2) = (next(), next());
    ((-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()) as f32
}

/// Per row of blocks, each channel's bins and its count of blocks.
type BlockRows = Vec<(Bins, [usize; 3])>;

/// Per channel, per bin: (mean level, noise variance estimate) per
/// block. Block rows in parallel, each with its own bins.
/// `residual(i, v)` is the squared residual of the sample `v` at index
/// `i` against its same-color neighbors, on the scale where white noise
/// reads [`RESIDUAL_GAIN`] times its variance; it reads up to two sites
/// out either way.
fn block_rows(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    residual: impl Fn(usize, f32) -> f32 + Sync,
) -> BlockRows {
    let block_rows: Vec<usize> = (2..height - 2 - BLOCK + 1).step_by(BLOCK).collect();
    block_rows
        .par_iter()
        .map(|&by| {
            let mut bins: Bins = std::array::from_fn(|_| vec![Vec::new(); BINS]);
            let mut blocks = [0usize; 3];
            for bx in (2..width - 2 - BLOCK + 1).step_by(BLOCK) {
                let mut sum = [0.0f64; 3];
                let mut sq = [0.0f64; 3];
                let mut n = [0usize; 3];
                let mut clipped = false;
                'block: for y in by..by + BLOCK {
                    for x in bx..bx + BLOCK {
                        let i = y * width + x;
                        let v = samples[i];
                        if v >= CLIP {
                            clipped = true;
                            break 'block;
                        }
                        let c = pattern
                            .color_at(y, x)
                            .rgb_index()
                            .expect("measured patterns are RGB");
                        sum[c] += v as f64;
                        sq[c] += residual(i, v) as f64;
                        n[c] += 1;
                    }
                }
                if clipped {
                    continue;
                }
                for c in 0..3 {
                    if n[c] < MIN_SAMPLES {
                        continue;
                    }
                    let mean = (sum[c] / n[c] as f64) as f32;
                    let var = (sq[c] / n[c] as f64) as f32 / RESIDUAL_GAIN;
                    let bin = ((mean.max(0.0).sqrt() * BINS as f32) as usize).min(BINS - 1);
                    bins[c][bin].push((mean, var, n[c]));
                    blocks[c] += 1;
                }
            }
            (bins, blocks)
        })
        .collect()
}

/// How [`fit_bins`] draws its line through the bins' quiet variances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    /// Least squares weighted by each bin's blocks: a picture's first
    /// pass, before its quiet blocks are sorted from its smooth ones.
    Counts,
    /// Weighted by each bin's blocks over the square of its variance,
    /// since a variance read from blocks scatters in proportion to
    /// itself, and fitted again without the bins past
    /// [`TEXTURE_BIN`] times the line: a picture's
    /// ([`estimate_picture_noise`]). A bin all texture, each of its
    /// blocks lettering or leaves, reads tens to thousands of times
    /// the grain; weighted by its blocks alone, one such bin tilts the
    /// line until it reads texture at every level.
    Relative,
    /// A mosaic's ([`estimate_noise`]): weighted by each bin's blocks
    /// over its variance, the first power where [`Line::Relative`]
    /// takes the second, fitted again past the bins of texture as that
    /// one is, and then again without the bins whose level is under
    /// the line's own sigma there, where the clamp at black has cut the
    /// noise short.
    ///
    /// Weighted by blocks alone, a band of levels that is texture from
    /// top to bottom (a mesh, a hedge) tilted the line until the denoise
    /// smoothed the whole frame. Weighted by blocks over variance
    /// squared, every block counts the same in relative error, so the
    /// shadows, where a frame's blocks crowd and where the black's own
    /// handling makes them quieter than the line, drew it: a panorama's
    /// red read half its grain, and a crushed black background a third.
    /// At the first power a bin's say grows with its level, between the
    /// two, and the line holds the midtones the denoise and the dual
    /// demosaic's threshold read it at. Chosen against frames with
    /// known noise added (high ISO, mild, clipped, a night frame) and
    /// 89 frames from a dozen bodies.
    Mosaic,
}

/// A bin whose quiet variance is past this many times the line is
/// texture, not grain, and is left out of a [`Line::Relative`] fit.
const TEXTURE_BIN: f64 = 3.0;
/// A [`Line::Relative`] fit's first weights treat no bin as quieter
/// than the bins' median over this.
const START_FLOOR: f64 = 16.0;

/// The model from the blocks: the rows' bins merged in order, then per
/// channel the quietest quarter of each bin and a line through the
/// bins, drawn as `line` says.
fn fit_bins(rows: BlockRows, line: Line) -> NoiseEstimate {
    fit_bins_at(rows, line).0
}

/// [`fit_bins`], with each channel's mean level: its bins', weighted
/// by their blocks, where the line was read.
fn fit_bins_at(rows: BlockRows, line: Line) -> (NoiseEstimate, [f32; 3]) {
    let mut levels = [0f32; 3];
    let mut model = NoiseModel::default();
    let mut blocks = [0usize; 3];
    let mut bins_used = [0usize; 3];
    let mut bins: Bins = std::array::from_fn(|_| vec![Vec::new(); BINS]);
    for (row_bins, row_blocks) in rows {
        for c in 0..3 {
            blocks[c] += row_blocks[c];
            for (bin, more) in bins[c].iter_mut().zip(row_bins[c].iter()) {
                bin.extend_from_slice(more);
            }
        }
    }

    for c in 0..3 {
        // Per bin: its quiet blocks' mean level and variance, and how
        // many blocks it holds.
        let mut points = Vec::new();
        for bin in bins[c].iter_mut() {
            if bin.len() < MIN_BLOCKS_PER_BIN {
                continue;
            }
            bin.sort_by(|a, b| a.1.total_cmp(&b.1));
            let quiet = &bin[..(bin.len() / 4).max(2)];
            let count = quiet.len() as f64;
            let mean = quiet.iter().map(|q| q.0 as f64).sum::<f64>() / count;
            let var = quiet.iter().map(|q| q.1 as f64).sum::<f64>() / count;
            let n = quiet.iter().map(|q| q.2).sum::<usize>() as f64 / count;
            // The quietest quarter of unbiased variance estimates with
            // relative spread sqrt(2/n) averages 1 - 1.271 sqrt(2/n) of
            // the truth (the mean of a normal's lowest quartile).
            let bias = 1.0 - 1.271 * (2.0 / n).sqrt();
            points.push((mean, var / bias.max(0.5), bin.len() as f64));
        }
        bins_used[c] = points.len();
        if points.is_empty() {
            continue;
        }
        let weight: f64 = points.iter().map(|p| p.2).sum();
        levels[c] = (points.iter().map(|p| p.0 * p.2).sum::<f64>() / weight) as f32;
        let (a, b) = match line {
            Line::Counts => weighted_line(&points),
            Line::Relative => relative_line(&points),
            Line::Mosaic => mosaic_line(&points),
        };
        model.a[c] = a as f32;
        model.b[c] = b as f32;
    }

    (NoiseEstimate::of(model, blocks, bins_used), levels)
}

/// [`Quiet::Least`]'s line per axis: per bin the quietest few of all
/// the blocks or of the `even` ones, whichever reads the lower, and
/// [`relative_line`] through them.
fn fit_least(all: Bins, even: Bins) -> NoiseModel {
    let mut model = NoiseModel::default();
    for (k, (all, even)) in all.into_iter().zip(even).enumerate() {
        let points: Vec<_> = all
            .into_iter()
            .zip(even)
            .filter_map(|(all, even)| {
                let blocks = all.len() as f64;
                let (level, var) = least_of(all)?;
                let even = least_of(even).map_or(var, |(_, v)| v);
                Some((level, var.min(even), blocks))
            })
            .collect();
        if points.is_empty() {
            continue;
        }
        let (a, b) = relative_line(&points);
        model.a[k] = a as f32;
        model.b[k] = b as f32;
    }
    model
}

/// Whether a bin's blocks, sorted by variance, are as alike as grain
/// ([`GRAIN_SPREAD`]).
fn is_grain(sorted: &[(f32, f32, usize)]) -> bool {
    let at = |of: usize| sorted[sorted.len() / of].1;
    at(2) <= GRAIN_SPREAD * at(4)
}

/// The share of the blocks of `bins` in bins that are grain
/// ([`is_grain`]).
fn grain_share(bins: &[Vec<(f32, f32, usize)>]) -> f64 {
    let (mut grain, mut all) = (0, 0);
    for bin in bins.iter().filter(|b| b.len() >= MIN_BLOCKS_PER_BIN) {
        let mut bin = bin.clone();
        bin.sort_by(|a, b| a.1.total_cmp(&b.1));
        all += bin.len();
        grain += if is_grain(&bin) { bin.len() } else { 0 };
    }
    grain as f64 / all.max(1) as f64
}

/// The mean level and the noise variance of a bin's quietest
/// [`LEAST_SHARE`] of blocks, or `None` for a bin of too few. Where the
/// bin is grain, a few blocks far under it are left out first
/// ([`PATCH_UNDER`]).
fn least_of(mut bin: Vec<(f32, f32, usize)>) -> Option<(f64, f64)> {
    if bin.len() < MIN_BLOCKS_PER_BIN {
        return None;
    }
    bin.sort_by(|a, b| a.1.total_cmp(&b.1));
    if is_grain(&bin) {
        let quarter = bin[bin.len() / 4].1;
        let patch = bin.partition_point(|b| b.1 * PATCH_UNDER < quarter);
        if patch as f64 <= PATCH_SHARE * bin.len() as f64 {
            bin.drain(..patch);
        }
    }
    let share = (bin.len() as f64 * LEAST_SHARE) as usize;
    let count = share.max(LEAST_BLOCKS.min(bin.len() / 4)).max(2);
    let of = |f: &dyn Fn(&(f32, f32, usize)) -> f64| {
        bin[..count].iter().map(f).sum::<f64>() / count as f64
    };
    let (level, var, n) = (
        of(&|q| q.0 as f64),
        of(&|q| q.1 as f64),
        of(&|q| q.2 as f64),
    );
    // The mean of a normal's lowest share p lies about
    // sqrt(-2 ln p) - 0.38 spreads under its mean, to 0.02 from a
    // quarter down to a hundredth; the quarter's 1.271 is `fit_bins`'s.
    let p = count as f64 / bin.len() as f64;
    let bias = 1.0 - ((-2.0 * p.ln()).sqrt() - 0.38) * (2.0 / n).sqrt();
    Some((level, var / bias.max(0.5)))
}

/// Least squares of variance on level through `points`, each (level,
/// variance, weight), held to a slope and a foot of 0 or more.
fn weighted_line(points: &[(f64, f64, f64)]) -> (f64, f64) {
    let (mut sw, mut swx, mut swy, mut swxx, mut swxy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for &(x, y, w) in points {
        sw += w;
        swx += w * x;
        swy += w * y;
        swxx += w * x * x;
        swxy += w * x * y;
    }
    if sw <= 0.0 {
        return (0.0, 0.0);
    }
    let det = sw * swxx - swx * swx;
    let (mut a, mut b) = if points.len() >= 2 && det.abs() > 1e-18 {
        (
            (sw * swxy - swx * swy) / det,
            (swxx * swy - swx * swxy) / det,
        )
    } else {
        (0.0, swy / sw)
    };
    if a < 0.0 {
        a = 0.0;
        b = swy / sw;
    }
    if b < 0.0 {
        b = 0.0;
        a = if swxx > 0.0 { swxy / swxx } else { 0.0 };
    }
    (a, b)
}

/// [`Line::Relative`]'s line through `points`: [`line_by`] at the
/// second power, the variance squared.
fn relative_line(points: &[(f64, f64, f64)]) -> (f64, f64) {
    line_by(points, 2)
}

/// [`Line::Mosaic`]'s line through `points`, each (level, variance,
/// blocks): [`line_by`] at the first power, then again, a few times
/// over or until the bins kept stop changing, without the bins whose
/// level is under the line's sigma there (each round read against all
/// the bins). Their noise reaches black, where the levels are clamped
/// at zero, and they read quieter than it, which tilts the line up past
/// them; in a night frame, whose every level is a few sigmas from
/// black, by half again. Last, a frame whose bins climb as texture does
/// has its line held under its quiet ones ([`under_quiet_bins`]).
fn mosaic_line(points: &[(f64, f64, f64)]) -> (f64, f64) {
    let (mut a, mut b) = line_by(points, 1);
    let mut kept = points.to_vec();
    for _ in 0..3 {
        let clear: Vec<_> = points
            .iter()
            .copied()
            .filter(|&(x, _, _)| x * x >= a * x + b)
            .collect();
        if clear.len() < 2 || clear == kept {
            break;
        }
        (a, b) = line_by(&clear, 1);
        kept = clear;
    }
    under_quiet_bins(points, a, b)
}

/// A bin whose level is this many of the line's sigmas clear of black
/// can bound the line ([`under_quiet_bins`]): its noise is not cut
/// short by the clamp at zero.
const BOUND_CLEAR: f64 = 3.0;
/// The blocks a bin needs to bound the line: a quarter of them, its
/// quiet ones, read its variance to a few percent.
const BOUND_BLOCKS: f64 = 32.0;
/// How far over a bounding bin's quiet variance the line may pass:
/// the scatter of that variance and of its bias correction.
const BOUND_SLACK: f64 = 0.10;
/// How far variance over level may climb across the upper half of the
/// bins, relative to its mean there, before those bins are taken for
/// texture ([`climb`]).
const TEXTURE_CLIMB: f64 = 0.3;
/// The least share of the free line's slope a held line keeps where
/// one under the bounds can: shot noise is never none, and texture was
/// seen raising a frame's slope 5.3 times at most, so a line held
/// under an eighth of it is the bounding bins' own fault (a flat run
/// of read-noise shadows).
const BOUND_SLOPE_FLOOR: f64 = 0.125;

/// `(a, b)`, the line through `points` (each level, variance, blocks,
/// in order of level), held under its quiet bins when its bins climb
/// as texture does.
///
/// Noise over level, `a + b / x`, cannot rise with the level; texture
/// of a fixed contrast adds `t x^2` to the variance and rises with it.
/// A frame that is texture at every level above its shadows (rock,
/// foliage, a sensor with no low-pass filter) has bins whose quietest
/// quarter climbs from the shadows to the highlights, and its line,
/// drawn through them all, read 1.8 to 2.2 times the grain its own
/// shadows show. Texture only adds to a bin's quiet variance, so a bin
/// clear of black, with enough blocks to read it, bounds the line from
/// above.
///
/// A bracket's crushed shadows read quieter than its grain too, from
/// the black's own handling, and a bound there would hold the line to
/// a third of it (`a_dense_black_background_does_not_draw_the_line`).
/// Those frames' bins step up out of the shadows and run flat above,
/// so the bound is drawn only where the upper half of the bins still
/// climbs past [`TEXTURE_CLIMB`]: the line nearest the bins, weighted
/// as [`Line::Mosaic`]'s first round, that passes no bounding bin by
/// more than [`BOUND_SLACK`].
fn under_quiet_bins(points: &[(f64, f64, f64)], a: f64, b: f64) -> (f64, f64) {
    let line = |a: f64, b: f64, x: f64| a * x + b;
    let clear = |&&(x, _, _): &&(f64, f64, f64)| x >= BOUND_CLEAR * line(a, b, x).max(0.0).sqrt();
    let clear_points: Vec<_> = points.iter().filter(clear).copied().collect();
    if climb(&clear_points) <= TEXTURE_CLIMB {
        return (a, b);
    }
    let bounds: Vec<(f64, f64)> = clear_points
        .iter()
        .filter(|&&(_, _, n)| n >= BOUND_BLOCKS)
        .map(|&(x, y, _)| (x, y * (1.0 + BOUND_SLACK)))
        .collect();
    let under = |a: f64, b: f64| {
        a >= 0.0
            && b >= 0.0
            && bounds
                .iter()
                .all(|&(x, y)| line(a, b, x) <= y * (1.0 + 1e-9))
    };
    if bounds.is_empty() || under(a, b) {
        return (a, b);
    }
    // Shot noise is never none: the slope stays at least a share of the
    // free line's, which texture only ever raised.
    let floor = a * BOUND_SLOPE_FLOOR;
    // The constrained least squares: its answer is the free line, or
    // a line through one bound fitted on its slope, or one through two,
    // or one at the floor. Judged on the bins the free line kept clear
    // of black, as `mosaic_line` drew it: the crushed ones, quiet from
    // the clamp, are not the noise.
    let weighted: Vec<_> = points
        .iter()
        .filter(|&&(x, _, _)| x * x >= line(a, b, x))
        .map(|&(x, y, n)| (x, y, n / y.max(1e-30)))
        .collect();
    let error = |a: f64, b: f64| -> f64 {
        weighted
            .iter()
            .map(|&(x, y, w)| w * (y - line(a, b, x)).powi(2))
            .sum()
    };
    let at_floor = bounds
        .iter()
        .map(|&(x, y)| y - floor * x)
        .fold(f64::INFINITY, f64::min);
    let mut lines = vec![(floor, at_floor)];
    for &(xi, yi) in &bounds {
        let (num, den) = weighted.iter().fold((0.0, 0.0), |(num, den), &(x, y, w)| {
            (num + w * (x - xi) * (y - yi), den + w * (x - xi) * (x - xi))
        });
        let slope = if den > 0.0 { (num / den).max(0.0) } else { 0.0 };
        if yi - slope * xi >= 0.0 {
            lines.push((slope, yi - slope * xi));
        }
        lines.push((yi / xi, 0.0));
    }
    for (i, &(x1, y1)) in bounds.iter().enumerate() {
        for &(x2, y2) in &bounds[i + 1..] {
            let slope = (y2 - y1) / (x2 - x1);
            lines.push((slope, y1 - slope * x1));
        }
    }
    // Above the floor if any line is; else the nearest with a slope,
    // which the line through the quietest bound and zero always is.
    let nearest = |keep: &dyn Fn(f64, f64) -> bool| {
        lines
            .iter()
            .copied()
            .filter(|&(a2, b2)| (a2 > 0.0 || a <= 0.0) && under(a2, b2) && keep(a2, b2))
            .min_by(|p, q| error(p.0, p.1).total_cmp(&error(q.0, q.1)))
    };
    nearest(&|a2, _| a2 >= floor)
        .or_else(|| nearest(&|_, _| true))
        .unwrap_or((a, b))
}

/// How far variance over level climbs across the upper half of
/// `points` (each level, variance, blocks, in order of level),
/// relative to its mean there: the slope of a line through it,
/// weighted by blocks, times the half's span of levels. Noise reads 0
/// or under; texture of a fixed contrast, the half's span over its mean
/// level and more.
fn climb(points: &[(f64, f64, f64)]) -> f64 {
    if points.len() < 4 {
        return 0.0;
    }
    let upper = &points[points.len() / 2..];
    let (mut sw, mut sx, mut sr, mut sxx, mut sxr) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for &(x, y, n) in upper {
        let r = y / x;
        sw += n;
        sx += n * x;
        sr += n * r;
        sxx += n * x * x;
        sxr += n * x * r;
    }
    let det = sw * sxx - sx * sx;
    if det <= 0.0 || sr <= 0.0 {
        return 0.0;
    }
    let slope = (sw * sxr - sx * sr) / det;
    let span = upper[upper.len() - 1].0 - upper[0].0;
    slope * span / (sr / sw)
}

/// The line through `points`, each (level, variance, blocks), weighted
/// by the blocks over the variance to `power`: first by the bin's own
/// variance, a bin far under the others counted as no quieter than
/// [`START_FLOOR`] under their median, then by the line's, a few times
/// over or until the bins kept stop changing, without the bins past
/// [`TEXTURE_BIN`] times the line or under it over [`QUIET_FLOOR`]:
/// crushed or clipped shadows, which relative error would let hold the
/// line's foot down. The weights are scaled to a mean of 1, which moves
/// no line, so the test for a line through one level reads as it does
/// weighted by blocks.
fn line_by(points: &[(f64, f64, f64)], power: i32) -> (f64, f64) {
    const TINY: f64 = 1e-30;
    let weigh = |mut p: Vec<(f64, f64, f64)>| {
        let mean = p.iter().map(|q| q.2).sum::<f64>() / p.len().max(1) as f64;
        if mean > 0.0 {
            for q in &mut p {
                q.2 /= mean;
            }
        }
        p
    };
    // A bin far under the others, smooth where the rest have grain,
    // weighs no more at first than one at [`START_FLOOR`] under their
    // median (the upper one, for an even count).
    let mut ys: Vec<f64> = points.iter().map(|p| p.1).collect();
    ys.sort_by(f64::total_cmp);
    let low = (ys[ys.len() / 2] / START_FLOOR).max(TINY);
    let first = weigh(
        points
            .iter()
            .map(|&(x, y, n)| (x, y, n / y.max(low).powi(power)))
            .collect(),
    );
    let (mut a, mut b) = weighted_line(&first);
    let mut was: Vec<bool> = Vec::new();
    for _ in 0..4 {
        let at = |x: f64| (a * x + b).max(TINY);
        let keep: Vec<bool> = points
            .iter()
            .map(|&(x, y, _)| y <= TEXTURE_BIN * at(x) && y * f64::from(QUIET_FLOOR) >= at(x))
            .collect();
        if keep == was || !keep.contains(&true) {
            break;
        }
        let kept: Vec<_> = points
            .iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .map(|(&(x, y, n), _)| (x, y, n / at(x).powi(power)))
            .collect();
        (a, b) = weighted_line(&weigh(kept));
        was = keep;
    }
    (a, b)
}

#[cfg(test)]
pub(crate) mod tests;
