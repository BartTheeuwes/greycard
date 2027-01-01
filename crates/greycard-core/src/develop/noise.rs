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
pub(crate) mod tests {
    use super::*;

    /// Deterministic standard normal samples.
    pub(crate) struct Gauss(pub u64);

    impl Gauss {
        fn uniform(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }

        pub(crate) fn uniform_public(&mut self) -> f64 {
            self.uniform()
        }

        pub(crate) fn next(&mut self) -> f32 {
            let (u1, u2) = (self.uniform(), self.uniform());
            ((-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()) as f32
        }
    }

    /// A mosaic of `truth` (one value per pixel) with the model's noise.
    pub(crate) fn noisy(
        truth: &[f32],
        pattern: &CfaPattern,
        w: usize,
        model: &NoiseModel,
        seed: u64,
    ) -> Vec<f32> {
        let mut g = Gauss(seed);
        truth
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let c = pattern.color_at(i / w, i % w).rgb_index().unwrap();
                (v + g.next() * model.sigma(c, v)).max(0.0)
            })
            .collect()
    }

    fn ramp(w: usize, h: usize) -> Vec<f32> {
        (0..w * h)
            .map(|i| 0.02 + 0.8 * (i % w) as f32 / w as f32)
            .collect()
    }

    #[test]
    fn model_follows_gains() {
        let m = NoiseModel {
            a: [1e-4, 2e-4, 3e-4],
            b: [1e-6, 2e-6, 3e-6],
        };
        let g = m.after_gains([2.0, 1.0, 4.0]);
        assert_eq!(g.a, [2e-4, 2e-4, 12e-4]);
        assert_eq!(g.b, [4e-6, 2e-6, 48e-6]);
        // The variance of a gained level agrees with the gained variance.
        let level = 0.3;
        let want = 4.0 * m.variance(0, level);
        assert!((g.variance(0, 2.0 * level) - want).abs() < 1e-9);
        assert!(NoiseModel::default().is_silent() && !m.is_silent());
    }

    #[test]
    fn recovers_a_known_model_from_a_ramp() {
        let (w, h) = (512, 384);
        let pattern = CfaPattern::rggb();
        let truth = NoiseModel {
            a: [4e-4, 2e-4, 6e-4],
            b: [4e-6, 2e-6, 8e-6],
        };
        let cfa = noisy(&ramp(w, h), &pattern, w, &truth, 7);
        let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
        for c in 0..3 {
            assert!(est.bins[c] >= 8, "{est:?}");
            for level in [0.02, 0.1, 0.3, 0.7] {
                let (got, want) = (est.model.sigma(c, level), truth.sigma(c, level));
                assert!(
                    (got / want - 1.0).abs() < 0.12,
                    "channel {c} at {level}: sigma {got} vs {want}; {est:?}"
                );
            }
        }
    }

    /// The sensor's noise in the night frames: one slope, blue's read
    /// noise twice red's and green's, as a channel's own may be.
    const NIGHT: NoiseModel = NoiseModel {
        a: [7e-5; 3],
        b: [4e-8, 4e-8, 8e-8],
    };

    /// A night frame: red and green on a dim ramp with [`NIGHT`]'s
    /// noise, blue at `blue(x)` of the frame's width, near black, with
    /// `noise`'s.
    fn night(
        w: usize,
        h: usize,
        pattern: &CfaPattern,
        blue: impl Fn(f32) -> f32,
        noise: &NoiseModel,
    ) -> Vec<f32> {
        let truth: Vec<f32> = (0..w * h)
            .map(|i| {
                let (y, x) = (i / w, i % w);
                let at = x as f32 / w as f32;
                match pattern.color_at(y, x).rgb_index().unwrap() {
                    2 => blue(at),
                    _ => 0.005 + 0.3 * at,
                }
            })
            .collect();
        let sensor = noisy(&truth, pattern, w, &NIGHT, 5);
        let own = noisy(&truth, pattern, w, noise, 6);
        (0..w * h)
            .map(|i| match pattern.color_at(i / w, i % w).rgb_index() {
                Some(2) => own[i],
                _ => sensor[i],
            })
            .collect()
    }

    /// The fallback's model: red's and green's lines as they were,
    /// blue's variance at its own level within a fifth of `truth`'s,
    /// and a clipped star stabilizing in blue where it does in red.
    fn shares_the_slope(
        pattern: &CfaPattern,
        samples: &[f32],
        (w, h): (usize, usize),
        truth: &NoiseModel,
    ) {
        use super::super::denoise::Vst;
        let (fit, levels) = fit_mosaic(samples, w, h, pattern).unwrap();
        let est = estimate_noise(samples, w, h, pattern).unwrap();
        assert_eq!(est.model.a[..2], fit.model.a[..2]);
        assert_eq!(est.model.b[..2], fit.model.b[..2]);
        assert!(
            est.model.a[2] >= 0.45 * est.model.a[0],
            "{pattern}: {est:?}"
        );
        let level = levels[2];
        let ratio = est.model.variance(2, level) / truth.variance(2, level);
        assert!(
            (ratio - 1.0).abs() < 0.2,
            "{pattern}: blue's variance at {level} is {ratio} of the truth; {est:?}"
        );
        let gains = [1.9, 1.0, 1.85];
        let model = est.model.after_gains(gains);
        let star = |c: usize| Vst::of(&model, c).forward(gains[c]);
        let (red, blue) = (star(0), star(2));
        assert!(
            blue < 1.5 * red && blue > red / 1.5,
            "{pattern}: a clipped star stabilizes at {blue} in blue, {red} in red"
        );
    }

    #[test]
    fn a_channel_with_no_slope_takes_the_sensors() {
        let (w, h) = (768, 576);
        for pattern in [CfaPattern::rggb(), CfaPattern::xtrans()] {
            let samples = night(w, h, &pattern, |_| 0.003, &NIGHT);
            let (fit, _) = fit_mosaic(&samples, w, h, &pattern).unwrap();
            assert_eq!(fit.model.a[2], 0.0, "blue shows a slope: {fit:?}");
            shares_the_slope(&pattern, &samples, (w, h), &NIGHT);
        }
    }

    #[test]
    fn a_channel_with_a_sliver_of_a_slope_takes_the_sensors() {
        // Blue over a few bins near black whose noise reads all but
        // flat: the sensor's variance at its middle, a hundredth of
        // the slope.
        let flat = NoiseModel {
            a: [7e-7; 3],
            b: [8e-8 + 7e-5 * 0.003; 3],
        };
        let (w, h) = (768, 576);
        for pattern in [CfaPattern::rggb(), CfaPattern::xtrans()] {
            let samples = night(w, h, &pattern, |at| 0.0005 + 0.006 * at, &flat);
            let (fit, _) = fit_mosaic(&samples, w, h, &pattern).unwrap();
            assert!(
                fit.model.a[2] > 0.0 && fit.model.a[2] < SHOT_FLOOR * fit.model.a[0],
                "{pattern}: blue's slope is not a sliver: {fit:?}"
            );
            shares_the_slope(&pattern, &samples, (w, h), &flat);
        }
    }

    /// A fit of slopes `a` and read noises `b`, each channel resting
    /// on the same blocks over `bins` bins.
    fn fitted(a: [f32; 3], b: [f32; 3], bins: [usize; 3]) -> NoiseEstimate {
        NoiseEstimate::of(NoiseModel { a, b }, bins.map(|n| n * 100), bins)
    }

    const LEVELS: [f32; 3] = [0.02, 0.02, 0.003];

    #[test]
    fn a_channel_with_no_bins_takes_the_whole_slope_and_read_noise() {
        let fit = fitted([7e-5, 6e-5, 0.0], [4e-8, 6e-8, 0.0], [10, 10, 0]);
        let est = share_shot_noise(fit, [0.02, 0.02, 0.0]);
        assert_eq!(est.model.a[2], (7e-5 + 6e-5) / 2.0);
        assert!((est.model.b[2] - 5e-8).abs() < 1e-14, "{est:?}");
        assert_eq!(est.model.a[..2], fit.model.a[..2]);
    }

    #[test]
    fn read_noise_gives_back_no_more_than_it_has() {
        // Blue measured 2e-7 at 0.01; half the sensor's slope alone
        // gives 3.5e-7 there.
        let fit = fitted([7e-5, 7e-5, 0.0], [4e-8, 4e-8, 2e-7], [10, 10, 1]);
        let est = share_shot_noise(fit, [0.02, 0.02, 0.01]);
        assert_eq!(est.model.a[2], 3.5e-5);
        assert_eq!(est.model.b[2], 0.0);
    }

    #[test]
    fn two_channels_under_the_floor_leave_the_third_to_say_the_slope() {
        let fit = fitted([1e-4, 1e-5, 1e-5], [2e-7; 3], [10; 3]);
        let est = share_shot_noise(fit, [0.02, 0.003, 0.003]);
        assert_eq!(est.model.a, [1e-4, 5e-5, 5e-5]);
        // Each gives back its raise at its level.
        let given = 2e-7 - (5e-5 - 1e-5) * 0.003;
        assert!((est.model.b[1] - given).abs() < 1e-12, "{est:?}");
    }

    #[test]
    fn the_raise_is_continuous_across_the_floor() {
        let slope = |ratio: f32| {
            let fit = fitted([7e-5, 7e-5, ratio * 7e-5], [4e-8, 4e-8, 1e-7], [10; 3]);
            (share_shot_noise(fit, LEVELS), fit)
        };
        let ((under, _), (over, over_fit)) = (slope(0.49), slope(0.51));
        assert_eq!(
            over, over_fit,
            "a channel over the floor is kept to the bit"
        );
        let step = under.model.a[2] / over.model.a[2];
        assert!((step - 1.0).abs() < 0.03, "{under:?} against {over:?}");
    }

    #[test]
    fn a_star_stabilizes_within_the_floors_bound() {
        use super::super::denoise::Vst;
        let gains = [1.9, 1.0, 1.85];
        for ratio in [0.0, 0.1, 0.3, 0.49] {
            let fit = fitted([7e-5, 7e-5, ratio * 7e-5], [4e-8, 4e-8, 1e-7], [10; 3]);
            let model = share_shot_noise(fit, LEVELS).model.after_gains(gains);
            let star = |c: usize| Vst::of(&model, c).forward(gains[c]);
            let (red, blue) = (star(0), star(2));
            assert!(
                blue / red <= SHOT_FLOOR.recip().sqrt() * 1.03 && blue >= red,
                "at {ratio}: a clipped star stabilizes at {blue} in blue, {red} in red"
            );
        }
    }

    #[test]
    fn channels_with_slopes_of_their_own_are_kept_to_the_bit() {
        let (w, h) = (512, 384);
        // Each slope above the floor of the others', green the closest:
        // 4.8e-4 against red's and blue's 7.6e-4, a ratio of 0.63.
        let truth = NoiseModel {
            a: [7e-4, 4.8e-4, 8.2e-4],
            b: [4e-6, 2e-6, 8e-6],
        };
        for pattern in [CfaPattern::rggb(), CfaPattern::xtrans()] {
            let cfa = noisy(&ramp(w, h), &pattern, w, &truth, 7);
            let (fit, _) = fit_mosaic(&cfa, w, h, &pattern).unwrap();
            assert!(fit.model.a.iter().all(|&a| a > 0.0), "{fit:?}");
            assert_eq!(estimate_noise(&cfa, w, h, &pattern).unwrap(), fit);
        }
        // Nor does a frame with no slope anywhere take one.
        let pattern = CfaPattern::rggb();
        let clean = ramp(w, h);
        assert_eq!(
            estimate_noise(&clean, w, h, &pattern).unwrap(),
            fit_mosaic(&clean, w, h, &pattern).unwrap().0
        );
    }

    #[test]
    fn a_clean_frame_is_silent_and_texture_is_survivable() {
        let (w, h) = (256, 192);
        let pattern = CfaPattern::rggb();
        let est = estimate_noise(&ramp(w, h), w, h, &pattern).unwrap();
        assert!(est.model.is_silent(), "{est:?}");

        // Fine texture on a third of the frame, noise everywhere: the
        // quiet blocks still carry the estimate.
        let truth = NoiseModel {
            a: [3e-4; 3],
            b: [3e-6; 3],
        };
        let textured: Vec<f32> = ramp(w, h)
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let (x, y) = (i % w, i / w);
                if y < h / 3 {
                    v * (1.0 + 0.3 * (((x / 2) + (y / 2)) % 2) as f32)
                } else {
                    v
                }
            })
            .collect();
        let cfa = noisy(&textured, &pattern, w, &truth, 11);
        let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
        for c in 0..3 {
            let (got, want) = (est.model.sigma(c, 0.3), truth.sigma(c, 0.3));
            assert!(
                (got / want - 1.0).abs() < 0.25,
                "channel {c}: sigma {got} vs {want}; {est:?}"
            );
        }
    }

    /// A ramp with noise, and a band of its levels texture from top to
    /// bottom (a mesh, a hedge, a tiled wall), every block of those bins
    /// texture, so their quiet quarter is texture too; the estimate's
    /// worst error, signed, over the channels at `levels`.
    fn textured_band_error(band: (f32, f32), seed: u64, levels: &[f32]) -> f32 {
        let (w, h) = (768, 384);
        let pattern = CfaPattern::rggb();
        let truth = NoiseModel {
            a: [1e-4; 3],
            b: [1e-6; 3],
        };
        let textured: Vec<f32> = ramp(w, h)
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let (x, y) = (i % w, i / w);
                if (band.0..band.1).contains(&v) {
                    v * (1.0 + 0.25 * (((x / 3) + (y / 3)) % 2) as f32)
                } else {
                    v
                }
            })
            .collect();
        let cfa = noisy(&textured, &pattern, w, &truth, seed);
        let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
        worst_error(&est.model, &truth, levels)
    }

    /// The signed error of `model` against `truth` farthest from zero
    /// over the channels and `levels`.
    fn worst_error(model: &NoiseModel, truth: &NoiseModel, levels: &[f32]) -> f32 {
        let mut worst = 0.0f32;
        for c in 0..3 {
            for &level in levels {
                let e = model.sigma(c, level) / truth.sigma(c, level) - 1.0;
                if e.abs() > worst.abs() {
                    worst = e;
                }
            }
        }
        worst
    }

    /// The line goes past bins of texture and through the flat ones,
    /// rather than being tilted up by them in proportion to their
    /// blocks: weighted by blocks alone, it read the noise at 0.1
    /// several times over, and the denoise at its lowest strength
    /// smoothed such a frame as if it were stops noisier.
    #[test]
    fn bins_of_texture_do_not_tilt_the_line() {
        for seed in [13, 1, 7] {
            let e = textured_band_error((0.25, 0.6), seed, &[0.05, 0.1, 0.7]);
            assert!(e.abs() < 0.15, "seed {seed}: {e:+.3}");
        }
    }

    /// Drawn through every bin, this frame's line reads +0.94 at worst.
    #[test]
    fn texture_above_the_shadows_is_held_to_their_grain() {
        // Every level textured at one contrast, white at the photosite
        // as a sensor with no low-pass filter sees foliage: the shadows
        // show the grain, and the bins above climb with the texture.
        let (w, h) = (1024, 512);
        let pattern = CfaPattern::rggb();
        let truth = NoiseModel {
            a: [3e-4; 3],
            b: [4e-7; 3],
        };
        for seed in [5, 1, 9] {
            let mut g = Gauss(seed + 100);
            let level: Vec<f32> = (0..w * h)
                .map(|i| {
                    let t = (i % w) as f32 / w as f32;
                    let v = 0.003 + 0.6 * t * t;
                    v * (1.0 + 0.05 * g.next())
                })
                .collect();
            let cfa = noisy(&level, &pattern, w, &truth, seed);
            let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
            let e = worst_error(&est.model, &truth, &[0.03, 0.18, 0.4]);
            assert!((-0.1..0.25).contains(&e), "seed {seed}: {e:+.3}; {est:?}");
        }
    }

    #[test]
    fn noise_does_not_climb_and_texture_does() {
        let bins = |variance: &dyn Fn(f64) -> f64| -> Vec<(f64, f64, f64)> {
            (1..20)
                .map(|k| {
                    let x = (k as f64 / 20.0).powi(2);
                    (x, variance(x), 100.0)
                })
                .collect()
        };
        let noise = bins(&|x| 3e-4 * x + 4e-7);
        assert!(climb(&noise) <= 0.0, "{}", climb(&noise));
        let texture = bins(&|x| 3e-4 * x + 4e-7 + 2e-3 * x * x);
        assert!(climb(&texture) > TEXTURE_CLIMB, "{}", climb(&texture));
        // A step out of crushed shadows, flat above: not texture, and
        // the line stays where its bins drew it.
        let crushed = bins(&|x| if x < 0.05 { 0.25 } else { 1.0 } * (3e-4 * x + 4e-7));
        assert!(climb(&crushed) <= TEXTURE_CLIMB, "{}", climb(&crushed));
        assert_eq!(under_quiet_bins(&crushed, 3e-4, 4e-7), (3e-4, 4e-7));
        // Texture's line comes down to its quiet shadows'.
        let (a, b) = under_quiet_bins(&texture, 1.5e-3, 0.0);
        assert!(a < 6e-4 && b >= 0.0, "{a} {b}");
        // Shadows flat at their read noise under textured levels: the
        // line through the lowest bound alone, with no slope, passes
        // under them all, and the slope is held to its floor instead.
        let flat_shadows = bins(&|x| if x < 0.1 { 2e-5 } else { 2e-5 + 2e-3 * x * x });
        assert!(climb(&flat_shadows) > TEXTURE_CLIMB);
        let (a, b) = under_quiet_bins(&flat_shadows, 1.5e-3, 0.0);
        assert!(a >= 1.5e-3 * BOUND_SLOPE_FLOOR && b >= 0.0, "{a} {b}");
    }

    /// A frame most of whose blocks are a black background under a
    /// fiftieth of white, quieter than its grain (a twentieth of the
    /// variance in the deepest of them, a quarter above), as a frame
    /// with crushed blacks reads: its deep bins hold most of the
    /// blocks, and weighted by them over their variance squared they
    /// drew the line, every bin above read as texture, and the red came
    /// out at a third of its grain. Weighted by the first power, the
    /// levels above them hold the line, and it does not read short.
    /// A guard against the relative line: the line by blocks alone
    /// passes it too.
    #[test]
    fn a_dense_black_background_does_not_draw_the_line() {
        let (w, h) = (1024, 512);
        let pattern = CfaPattern::rggb();
        let truth = NoiseModel {
            a: [2.4e-5; 3],
            b: [1e-8; 3],
        };
        let split = w * 6 / 10;
        for seed in [29, 1, 7] {
            let mut g = Gauss(seed);
            let cfa: Vec<f32> = (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let c = pattern.color_at(y, x).rgb_index().unwrap();
                    if x < split {
                        // Levels packed toward black, the deepest the
                        // quietest.
                        let t = (y * split + x) as f32 / (h * split) as f32;
                        let v = 0.0003 + 0.02 * t * t * t;
                        let quiet = if v < 0.003 { 0.22 } else { 0.5 };
                        v + g.next() * quiet * truth.sigma(c, v)
                    } else {
                        let v = 0.02 + 0.6 * (x - split) as f32 / (w - split) as f32;
                        v + g.next() * truth.sigma(c, v)
                    }
                })
                .collect();
            let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
            let e = worst_error(&est.model, &truth, &[0.1, 0.18, 0.5]);
            assert!(e.abs() < 0.1, "seed {seed}: {e:+.3}; {est:?}");
        }
    }

    /// A night frame: every level under a sixtieth of white, read noise
    /// the most of its grain, and the levels clamped at black as the
    /// develop clamps them. The bins whose noise reaches black read
    /// short and tilted the line up past them, until it read a fifth
    /// short at the frame's own levels; left out, the line holds them.
    #[test]
    fn a_night_frame_reads_its_own_levels() {
        let (w, h) = (768, 512);
        let pattern = CfaPattern::rggb();
        for (a, b) in [(1e-4, 1e-5), (4e-4, 4e-6)] {
            let truth = NoiseModel {
                a: [a; 3],
                b: [b; 3],
            };
            for seed in [3, 11] {
                let mut g = Gauss(seed);
                let cfa: Vec<f32> = (0..w * h)
                    .map(|i| {
                        let (x, y) = (i % w, i / w);
                        let c = pattern.color_at(y, x).rgb_index().unwrap();
                        // Mostly near black, as a night sky is.
                        let t = (x as f32 / w as f32).powi(2);
                        let v = 0.0005 + 0.0155 * t;
                        (v + g.next() * truth.sigma(c, v)).max(0.0)
                    })
                    .collect();
                let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
                let e = worst_error(&est.model, &truth, &[0.004, 0.008, 0.012]);
                assert!(e.abs() < 0.1, "a {a}, b {b}, seed {seed}: {e:+.3}; {est:?}");
            }
        }
    }

    /// The X-Trans estimate at several of the pattern's phases: a known
    /// model comes back from a noisy ramp, and the ramp without noise is
    /// silent, which a plain mean of a site's lopsided neighbors would
    /// not give (it reads the ramp a fraction of a pixel away).
    #[test]
    fn recovers_a_known_model_on_x_trans() {
        let (w, h) = (512, 384);
        let truth = NoiseModel {
            a: [4e-4, 2e-4, 6e-4],
            b: [4e-6, 2e-6, 8e-6],
        };
        for (dx, dy) in [(0, 0), (2, 2), (5, 1), (3, 4)] {
            let pattern = CfaPattern::xtrans().shifted(dx, dy);
            let clean = estimate_noise(&ramp(w, h), w, h, &pattern).unwrap();
            assert!(clean.model.is_silent(), "({dx}, {dy}): {clean:?}");
            let cfa = noisy(&ramp(w, h), &pattern, w, &truth, 7 + dx as u64);
            let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
            // Red and blue are two sites in nine, against one in four
            // on Bayer, so the line's intercept, which carries the
            // estimate at the bottom of the ramp, scatters more there:
            // up to 20% over these phases and seeds, within 6% from
            // 0.1 up.
            for c in 0..3 {
                assert!(est.bins[c] >= 8, "{est:?}");
                for (level, within) in [(0.02, 0.25), (0.1, 0.12), (0.3, 0.12), (0.7, 0.12)] {
                    let (got, want) = (est.model.sigma(c, level), truth.sigma(c, level));
                    assert!(
                        (got / want - 1.0).abs() < within,
                        "({dx}, {dy}) channel {c} at {level}: sigma {got} vs {want}; {est:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn other_patterns_are_refused() {
        let quad = CfaPattern::new(
            4,
            4,
            [0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 2, 2, 1, 1, 2, 2]
                .map(|c| match c {
                    0 => crate::raw::CfaColor::Red,
                    1 => crate::raw::CfaColor::Green,
                    _ => crate::raw::CfaColor::Blue,
                })
                .to_vec(),
        )
        .unwrap();
        assert!(!measures(&quad));
        assert!(estimate_noise(&vec![0.5; 64 * 64], 64, 64, &quad).is_err());
    }

    #[test]
    fn clipped_blocks_are_left_out() {
        let (w, h) = (128, 96);
        let pattern = CfaPattern::rggb();
        let cfa = vec![1.0f32; w * h];
        let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
        assert_eq!(est.blocks, [0; 3]);
        assert!(est.model.is_silent());
    }

    /// A picture of `level` (one value a pixel, the same in its three
    /// channels) with noise drawn on the luma and chroma axes to
    /// `truth`: grain correlated between the channels.
    fn noisy_picture(level: &[f32], truth: &PictureNoise, seed: u64) -> Vec<f32> {
        let mut g = Gauss(seed);
        level
            .iter()
            .flat_map(|&v| {
                let n: [f32; 3] = std::array::from_fn(|k| g.next() * truth.axes.sigma(k, v));
                let add = super::super::denoise::from_yuv(n);
                [v + add[0], v + add[1], v + add[2]]
            })
            .collect()
    }

    /// Luma well above chroma, as a denoised frame has it.
    fn picture_truth() -> PictureNoise {
        PictureNoise {
            axes: NoiseModel {
                a: [9e-4, 1e-4, 2e-4],
                b: [9e-6, 1e-6, 2e-6],
            },
            ..Default::default()
        }
    }

    /// The noise on each axis, as a straight variance over the pixels
    /// `pick` names.
    pub(crate) fn axis_spread(data: &[f32], pick: impl Fn(usize) -> bool) -> [f32; 3] {
        let yuv: Vec<[f32; 3]> = (0..data.len() / 3)
            .filter(|&i| pick(i))
            .map(|i| super::super::denoise::to_yuv([data[i * 3], data[i * 3 + 1], data[i * 3 + 2]]))
            .collect();
        let n = yuv.len() as f32;
        std::array::from_fn(|k| {
            let mean = yuv.iter().map(|p| p[k]).sum::<f32>() / n;
            yuv.iter().map(|p| (p[k] - mean).powi(2)).sum::<f32>() / n
        })
    }

    /// A picture's model comes back on each axis from a noisy ramp
    /// whose grain is correlated between its channels, read round a
    /// hole that is left out; the clean ramp is silent.
    #[test]
    fn recovers_a_known_model_from_a_picture_round_a_hole() {
        let (w, h) = (384, 256);
        let truth = picture_truth();
        let level = ramp(w, h);
        let mut data = noisy_picture(&level, &truth, 3);
        // The hole holds nonsense, which must not be read.
        let known: Vec<bool> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 - 192.0, (i / w) as f32 - 128.0);
                x * x + y * y > 60.0 * 60.0
            })
            .collect();
        for (i, k) in known.iter().enumerate() {
            if !k {
                data[i * 3..i * 3 + 3].copy_from_slice(&[5.0, -1.0, 0.0]);
            }
        }
        let est = estimate_picture_noise(&data, w, h, &known);
        for k in 0..3 {
            for level in [0.1, 0.3, 0.7] {
                let (got, want) = (est.axes.sigma(k, level), truth.axes.sigma(k, level));
                assert!(
                    (got / want - 1.0).abs() < 0.12,
                    "axis {k} at {level}: sigma {got} vs {want}; {est:?}"
                );
            }
        }
        let clean: Vec<f32> = level.iter().flat_map(|&v| [v; 3]).collect();
        assert!(estimate_picture_noise(&clean, w, h, &known).is_silent());
    }

    /// The profiled denoise's line for a picture: the luma's where the
    /// grain is shared by the channels, a channel's own where the color
    /// is noisier, and the same either way for uncorrelated noise.
    #[test]
    fn a_pictures_line_a_channel_follows_the_noisier_reading() {
        let of = |a: [f32; 3]| {
            let axes = NoiseModel { a, b: a };
            PictureNoise {
                axes,
                ..Default::default()
            }
            .per_channel()
        };
        let near = |(model, kept): (NoiseModel, f32), a: f32, k: f32| {
            assert!((model.a[1] / a - 1.0).abs() < 1e-5, "{model:?}");
            assert!((kept / k - 1.0).abs() < 1e-5, "{kept}");
        };
        near(of([3e-4, 0.0, 0.0]), 3e-4, 1.0 / 3.0);
        near(of([2e-4; 3]), 2e-4, 1.0);
        near(of([1e-4, 4e-4, 4e-4]), 3e-4, 1.0);
    }

    /// A frame of leaves from edge to edge, in clumps with a few
    /// plain blocks between them: the denoise's line reads the grain,
    /// where a quarter of each bin reads the leaves. On a frame with no
    /// texture the two agree.
    #[test]
    fn a_frame_of_texture_is_read_by_its_plain_blocks() {
        let (w, h) = (768, 512);
        let truth = picture_truth();
        let plain = ramp(w, h);
        let leaves: Vec<f32> = plain
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let (x, y) = (i % w, i / w);
                if ((x / 48) * 7 + (y / 48) * 11) % 7 == 0 {
                    return v;
                }
                let cell = ((x / 3) * 7919 + (y / 3) * 104729) % 97;
                v * (1.0 + 0.5 * (cell as f32 / 97.0 - 0.5))
            })
            .collect();
        let read = |level: &[f32]| {
            let data = noisy_picture(level, &truth, 41);
            let known = vec![true; w * h];
            [Quiet::Quarter, Quiet::Least]
                .map(|q| measure_picture(&data, w, h, &known, q).axes.sigma(0, 0.3))
                .map(|s| s / truth.axes.sigma(0, 0.3))
        };
        let [quarter, least] = read(&leaves);
        assert!(quarter > 1.5, "the scene is no test: {quarter}");
        assert!((least - 1.0).abs() < 0.15, "{least}");
        for of_plain in read(&plain) {
            assert!((of_plain - 1.0).abs() < 0.08, "{of_plain}");
        }
    }

    /// Lettering on flat grey, as a screenshot has it, and on black, is
    /// not noise: the still blocks round it say there is none. A mat
    /// round a grainy picture does not hide its grain.
    #[test]
    fn lettering_is_not_noise_and_a_mat_hides_none() {
        let (w, h) = (768, 512);
        let page = |ground: f32, ink: f32| -> Vec<f32> {
            (0..w * h)
                .flat_map(|i| {
                    let (x, y) = (i % w, i / w);
                    let written = y % 24 < 14 && (y / 24) % 7 != 6 && x % 300 > 20;
                    let stroke = ((x / 9) * 7919 + (y / 24) * 104729) % 13;
                    let on = written && stroke > 0 && x % 9 == 2 + stroke % 5;
                    [if on { ink } else { ground }; 3]
                })
                .collect()
        };
        for (ground, ink) in [(0.6, 0.05), (0.05, 0.5), (0.0, 0.5)] {
            let mut data = page(ground, ink);
            // The page's brightest, away from the lettering.
            data[..3].fill(1.0);
            let (model, _) = rendered_noise(&data, w, h);
            assert!(model.is_silent(), "{ground}: {model:?}");
        }
        let truth = picture_truth();
        let mut data = noisy_picture(&ramp(w, h), &truth, 5);
        for (i, px) in data.chunks_mut(3).enumerate() {
            if !(96..w - 96).contains(&(i % w)) {
                px.fill(0.4);
            }
        }
        let known = vec![true; w * h];
        let axes = measure_picture(&data, w, h, &known, Quiet::Least).axes;
        let of = axes.sigma(0, 0.3) / truth.axes.sigma(0, 0.3);
        assert!((of - 1.0).abs() < 0.12, "{of}");
    }

    /// A strip blurred after the fact does not pass for the noise of a
    /// grainy frame.
    #[test]
    fn a_blurred_strip_does_not_hide_the_grain() {
        let (w, h) = (768, 512);
        let truth = picture_truth();
        let level = ramp(w, h);
        let mut data = noisy_picture(&level, &truth, 17);
        for y in 200..224 {
            for x in 0..w {
                let i = y * w + x;
                for v in &mut data[i * 3..i * 3 + 3] {
                    *v = level[i] + 0.1 * (*v - level[i]);
                }
            }
        }
        let known = vec![true; w * h];
        let axes = measure_picture(&data, w, h, &known, Quiet::Least).axes;
        let of = axes.sigma(0, 0.3) / truth.axes.sigma(0, 0.3);
        assert!((of - 1.0).abs() < 0.12, "{of}");
    }

    /// A plain bright sky over texture is where the noise is read, not
    /// taken for made-up highlights and left out.
    #[test]
    fn a_bright_sky_over_texture_is_read() {
        let (w, h) = (768, 512);
        let truth = PictureNoise {
            axes: NoiseModel {
                a: [2e-5; 3],
                b: [2e-7; 3],
            },
            ..Default::default()
        };
        let level: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let across = x as f32 / w as f32;
                if y < 128 {
                    return 0.35 + 0.45 * across;
                }
                let cell = ((x / 2) * 7919 + (y / 2) * 104729) % 97;
                (0.04 + 0.6 * across) * (1.0 + 0.6 * (cell as f32 / 97.0 - 0.5))
            })
            .collect();
        let data = noisy_picture(&level, &truth, 23);
        let known = vec![true; w * h];
        let axes = measure_picture(&data, w, h, &known, Quiet::Least).axes;
        let of = axes.sigma(0, 0.5) / truth.axes.sigma(0, 0.5);
        assert!((0.8..1.25).contains(&of), "{of}");
    }

    /// Smooth highlights past 1 in a third of the window, as a
    /// reconstruction makes them, do not pass for the quietest blocks
    /// and pull the mid tones' noise down.
    #[test]
    fn smooth_highlights_past_one_leave_the_mid_tones_alone() {
        let (w, h) = (384, 256);
        let truth = picture_truth();
        let level: Vec<f32> = (0..w * h)
            .map(|i| {
                let x = (i % w) as f32 / w as f32;
                if x < 2.0 / 3.0 {
                    0.02 + 1.3 * x
                } else {
                    // From 0.9 to 3, curved, so its residual is not 0.
                    let t = (x - 2.0 / 3.0) * 3.0;
                    0.9 + 2.1 * t * t
                }
            })
            .collect();
        let mut data = noisy_picture(&level, &truth, 5);
        for (i, &v) in level.iter().enumerate() {
            if v >= 0.9 && (i % w) as f32 / w as f32 >= 2.0 / 3.0 {
                data[i * 3..i * 3 + 3].copy_from_slice(&[v, v * 0.98, v * 1.01]);
            }
        }
        let est = estimate_picture_noise(&data, w, h, &vec![true; w * h]);
        for k in 0..3 {
            for level in [0.2, 0.5] {
                let (got, want) = (est.axes.sigma(k, level), truth.axes.sigma(k, level));
                assert!(
                    (got / want - 1.0).abs() < 0.15,
                    "axis {k} at {level}: sigma {got} vs {want}; {est:?}"
                );
            }
        }
    }

    /// The noise added has the model's spread less what is there on
    /// each axis, only under the mask, and is the same on a second
    /// call whatever the window.
    #[test]
    fn added_noise_has_the_models_spread_and_repeats() {
        let (w, h) = (200, 200);
        let model = PictureNoise {
            axes: NoiseModel {
                a: [0.0; 3],
                b: [9e-4, 1e-4, 2e-4],
            },
            ..Default::default()
        };
        let present = PictureNoise {
            axes: NoiseModel {
                a: [0.0; 3],
                b: [3e-4, 0.0, 5e-4],
            },
            ..Default::default()
        };
        let mask: Vec<f32> = (0..w * h).map(|i| (i % w >= 100) as u8 as f32).collect();
        let mut data = vec![0.5f32; w * h * 3];
        add_picture_noise(&mut data, w, (10, 20), &mask, &model, &present, 9);
        let var = axis_spread(&data, |i| mask[i] > 0.0);
        for k in 0..3 {
            let want = (model.axes.b[k] - present.axes.b[k]).max(0.0);
            assert!(
                (var[k] - want).abs() <= 0.05 * want + 1e-9,
                "axis {k}: {var:?}"
            );
        }
        assert!(
            (0..w * h)
                .filter(|&i| mask[i] == 0.0)
                .all(|i| data[i * 3..i * 3 + 3] == [0.5; 3])
        );
        // The right half again, as a window of its own.
        let mut half = vec![0.5f32; 100 * h * 3];
        add_picture_noise(
            &mut half,
            100,
            (110, 20),
            &vec![1.0; 100 * h],
            &model,
            &present,
            9,
        );
        for y in 0..h {
            for x in 0..100 {
                let (a, b) = ((y * w + 100 + x) * 3, (y * 100 + x) * 3);
                assert_eq!(data[a..a + 3], half[b..b + 3]);
            }
        }
    }

    /// The width solved for a ratio gives that ratio back, and white
    /// or finer than white is drawn white.
    #[test]
    fn a_grain_width_gives_its_ratio_back() {
        for ratio in [0.95, 0.8, 0.6, 0.45, 0.35] {
            let width = width_for(ratio);
            assert!(
                (shape_ratio(width) - ratio).abs() < 1e-3,
                "{ratio}: width {width}"
            );
        }
        assert_eq!(width_for(1.0), 0.0);
        assert_eq!(width_for(1.3), 0.0);
        assert_eq!(width_for(f32::NAN), 0.0);
        let k = grain_kernel(1.2);
        assert!((k.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-5);
        assert_eq!(residual_gain(&grain_kernel(0.0), 2), RESIDUAL_GAIN);
    }

    /// Three unit axes of grain 360 square, white noise from `seed`
    /// smoothed `passes` times by the binomial [1, 2, 1] / 4 along both
    /// axes.
    fn grain_axes(passes: usize, seed: u64) -> Vec<Vec<f32>> {
        let (w, h) = (360usize, 360usize);
        let mut g = Gauss(seed);
        let mut axes: Vec<Vec<f32>> = (0..3)
            .map(|_| (0..w * h).map(|_| g.next()).collect())
            .collect();
        for axis in axes.iter_mut() {
            for _ in 0..passes {
                for along in [1usize, w] {
                    let src = axis.clone();
                    for i in 0..w * h {
                        let (x, y) = (i % w, i / w);
                        let edge = if along == 1 {
                            x == 0 || x == w - 1
                        } else {
                            y == 0 || y == h - 1
                        };
                        if !edge {
                            axis[i] = (src[i - along] + 2.0 * src[i] + src[i + along]) / 4.0;
                        }
                    }
                }
            }
            let n = axis.len() as f32;
            let mean = axis.iter().sum::<f32>() / n;
            let sd = (axis.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt();
            axis.iter_mut().for_each(|v| *v = (*v - mean) / sd);
        }
        axes
    }

    /// A picture of grain at a level, three axes of `sigma`, smoothed
    /// `passes` times ([`grain_axes`]), with a disc of radius 80 in the
    /// middle holding grain of its own, `inside` (passes and a fraction
    /// of `sigma`), as a fill's; and that disc.
    fn grain_round_a_hole(
        passes: usize,
        sigma: [f32; 3],
        inside: (usize, f32),
    ) -> (Vec<f32>, Vec<bool>) {
        let w = 360usize;
        let (out, within) = (grain_axes(passes, 11), grain_axes(inside.0, 23));
        let hole: Vec<bool> = (0..w * w)
            .map(|i| {
                let (x, y) = ((i % w) as f32 - 180.0, (i / w) as f32 - 180.0);
                x * x + y * y < 80.0 * 80.0
            })
            .collect();
        let data = (0..w * w)
            .flat_map(|i| {
                let (axes, scale) = if hole[i] {
                    (&within, inside.1)
                } else {
                    (&out, 1.0)
                };
                let n = std::array::from_fn(|k| scale * sigma[k] * axes[k][i]);
                let add = super::super::denoise::from_yuv(n);
                [0.3 + add[0], 0.3 + add[1], 0.3 + add[2]]
            })
            .collect();
        (data, hole)
    }

    /// The residual's spread at distance `d` on each axis, over the
    /// pixels `pick` names, of a picture 360 wide.
    fn residual_spread(data: &[f32], d: usize, pick: impl Fn(f32) -> bool) -> [f32; 3] {
        let w = 360usize;
        let yuv = |i: usize| {
            super::super::denoise::to_yuv([data[i * 3], data[i * 3 + 1], data[i * 3 + 2]])
        };
        let mut sq = [0.0f64; 3];
        let mut n = 0usize;
        for y in 8..w - 8 {
            for x in 8..w - 8 {
                let r = ((x as f32 - 180.0).powi(2) + (y as f32 - 180.0).powi(2)).sqrt();
                if !pick(r) {
                    continue;
                }
                let i = y * w + x;
                let (v, a, b, c, e) = (
                    yuv(i),
                    yuv(i - d),
                    yuv(i + d),
                    yuv(i - d * w),
                    yuv(i + d * w),
                );
                for k in 0..3 {
                    let res = v[k] - (a[k] + b[k] + c[k] + e[k]) / 4.0;
                    sq[k] += (res * res) as f64;
                }
                n += 1;
            }
        }
        sq.map(|s| (s / n as f64).sqrt() as f32)
    }

    /// Grain drawn into the hole matches its surround's residual at the
    /// distances `at`, on the luma and the chroma, within `tolerance`.
    fn grain_in_the_hole_matches(
        passes: usize,
        inside: (usize, f32),
        at: &[usize],
        tolerance: f32,
    ) {
        let (mut data, hole) = grain_round_a_hole(passes, [0.02, 0.006, 0.008], inside);
        let w = 360;
        let known: Vec<bool> = hole.iter().map(|&h| !h).collect();
        let model = estimate_picture_noise(&data, w, w, &known);
        let present = estimate_picture_noise(&data, w, w, &hole);
        let mask: Vec<f32> = hole.iter().map(|&h| f32::from(u8::from(h))).collect();
        let widths = add_picture_noise(&mut data, w, (0, 0), &mask, &model, &present, 5);
        for &d in at {
            let inside = residual_spread(&data, d, |r| r < 72.0);
            let outside = residual_spread(&data, d, |r| r > 90.0);
            for k in 0..3 {
                let ratio = inside[k] / outside[k];
                assert!(
                    (ratio - 1.0).abs() < tolerance,
                    "{passes} passes, axis {k} at {d}: {ratio} ({inside:?} against {outside:?}); {:?} {widths:?}",
                    model.shape.at(0.3)
                );
            }
        }
    }

    /// Correlated grain round a smooth hole, as a learned denoise
    /// leaves it, is drawn as coarse as it is: the draw's spread at
    /// one over two is the surround's. Its amount is the shortfall's
    /// variance, no more ([`draw_gain`]), so it reads short of the
    /// surround at every distance, never past it.
    #[test]
    fn correlated_grain_is_drawn_as_coarse_as_its_surround() {
        let (mut data, hole) = grain_round_a_hole(2, [0.02, 0.006, 0.008], (0, 0.0));
        let w = 360;
        let known: Vec<bool> = hole.iter().map(|&h| !h).collect();
        let model = estimate_picture_noise(&data, w, w, &known);
        let present = estimate_picture_noise(&data, w, w, &hole);
        let mask: Vec<f32> = hole.iter().map(|&h| f32::from(u8::from(h))).collect();
        let widths = add_picture_noise(&mut data, w, (0, 0), &mask, &model, &present, 5);
        assert!(widths.iter().all(|&v| v > 1.0), "{widths:?}");
        let (in1, in2) = (
            residual_spread(&data, 1, |r| r < 72.0),
            residual_spread(&data, 2, |r| r < 72.0),
        );
        let (out1, out2) = (
            residual_spread(&data, 1, |r| r > 90.0),
            residual_spread(&data, 2, |r| r > 90.0),
        );
        for k in 0..3 {
            let (inside, outside) = (in1[k] / in2[k], out1[k] / out2[k]);
            assert!(
                (inside / outside - 1.0).abs() < 0.15,
                "axis {k}: shape {inside} against {outside}"
            );
            assert!(
                in2[k] < out2[k] * 1.05,
                "axis {k}: {} past {}",
                in2[k],
                out2[k]
            );
        }
    }

    /// The draw's gain: 1 for white, and 1 for any smoothed draw, since
    /// the boost that would make it read as white at two is past 1 for
    /// every width.
    #[test]
    fn a_smoothed_draw_is_never_louder_than_the_shortfall() {
        assert!((draw_gain(&grain_kernel(0.0)) - 1.0).abs() < 1e-6);
        for width in [0.3, 0.5, 1.0, 2.0, MAX_GRAIN_WIDTH] {
            let k = grain_kernel(width);
            assert!(RESIDUAL_GAIN / residual_gain(&k, 2) > 1.0, "{width}");
            assert!((draw_gain(&k) - 1.0).abs() < 1e-6, "{width}");
        }
    }

    /// White grain round a smooth hole is drawn white.
    #[test]
    fn white_grain_is_drawn_white() {
        let (data, hole) = grain_round_a_hole(0, [0.02, 0.006, 0.008], (0, 0.0));
        let known: Vec<bool> = hole.iter().map(|&h| !h).collect();
        let shape = estimate_picture_noise(&data, 360, 360, &known)
            .shape
            .at(0.3);
        assert!(shape.ratio.iter().all(|&r| r > 0.97), "{shape:?}");
        grain_in_the_hole_matches(0, (0, 0.0), &[1, 2, 4], 0.15);
    }

    /// A fill carrying coarse grain of its own, as a model's answer
    /// does, is given finer grain on top, so the sum matches its
    /// surround at distances one and two within 12 percent: 9 short at
    /// one, where the draw's gain is held to 1 ([`draw_gain`]). (Drawn
    /// to the frame's own shape it measured 14 percent short at one.)
    #[test]
    fn grain_over_a_fills_coarse_grain_makes_up_the_fine_scale() {
        grain_in_the_hole_matches(1, (4, 1.5), &[1, 2], 0.12);
    }

    /// The shortfall's two edges: a fill with more energy at distance
    /// one than the frame has to spare is given the widest draw, and a
    /// shortfall finer than white is drawn white.
    #[test]
    fn a_shortfall_past_either_edge_is_drawn_at_that_edge() {
        let flat = |b: f32, ratio: f32| PictureNoise {
            axes: NoiseModel {
                a: [0.0; 3],
                b: [b; 3],
            },
            shape: ShapeBins::uniform([ratio; 2]),
        };
        let data = vec![0.3f32; 3 * 16];
        let mask = vec![1.0f32; 16];
        // Frame 1 at two and 0.25 at one; the fill 0.5 at both.
        let widths = shortfall_widths(&data, &mask, &flat(1e-4, 0.5), &flat(5e-5, 1.0));
        assert_eq!(widths, [MAX_GRAIN_WIDTH; 3]);
        // Frame 1 at both; the fill 0.5 at two and 0.125 at one: the
        // shortfall's ratio is past 1.
        let widths = shortfall_widths(&data, &mask, &flat(1e-4, 1.0), &flat(5e-5, 0.5));
        assert_eq!(widths, [0.0; 3]);
    }

    /// The shape is read at the hole's level: a frame whose dark half
    /// is coarse and bright half white gives each its own.
    #[test]
    fn the_shape_is_read_at_its_level() {
        let mut bins = ShapeBins::uniform([1.0; 2]);
        for sum in &mut bins.sums[..BINS / 2] {
            *sum = [[0.25, 1.0]; 2];
        }
        assert!((bins.at(0.02).ratio[0] - 0.5).abs() < 1e-6);
        assert!((bins.at(0.8).ratio[0] - 1.0).abs() < 1e-6);
        // Too few blocks near the level: every bin's, half coarse and
        // half white.
        bins.blocks = [[0; 2]; BINS];
        bins.blocks[0] = [100; 2];
        assert!((bins.at(0.8).ratio[0] - 0.625f32.sqrt()).abs() < 1e-6);
    }

    /// A picture all texture above two stops under its peak lifts the
    /// first fit; a dark stretch of plain grain below that is kept by
    /// the second, not taken for made-up highlights.
    #[test]
    fn a_textured_picture_keeps_its_quiet_shadows() {
        let (w, h) = (384, 256);
        let truth = picture_truth();
        let level: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                if x < w / 3 {
                    0.02 + 0.15 * x as f32 / (w / 3) as f32
                } else {
                    // Fine texture, a level of its own every few pixels.
                    let base = 0.3 + 0.6 * (x - w / 3) as f32 / (2 * w / 3) as f32;
                    let cell = ((x / 3) * 7919 + (y / 3) * 104729) % 97;
                    base + 0.3 * (cell as f32 / 97.0 - 0.5)
                }
            })
            .collect();
        let data = noisy_picture(&level, &truth, 37);
        let est = estimate_picture_noise(&data, w, h, &vec![true; w * h]);
        // The texture's luma lifts the line, but the shadows hold its
        // foot down: a floor everywhere dropped them, and read 0.64 of
        // the texture's variance at 0.05 against 0.1 here.
        let (shadow, texture) = (est.axes.variance(0, 0.05), est.axes.variance(0, 0.6));
        assert!(shadow < 0.2 * texture, "{shadow} against {texture}");
        for k in 1..3 {
            let (got, want) = (est.axes.sigma(k, 0.05), truth.axes.sigma(k, 0.05));
            assert!((got / want - 1.0).abs() < 0.1, "axis {k}: {got} vs {want}");
        }
    }

    /// A window as a fill's over lettering has it: plain grain in the
    /// shadows, and above them bins of nothing but strong texture. The
    /// grain comes back at the shadows' levels as it does with no
    /// texture at all; weighted by blocks, the texture's bins tilted
    /// the line to several times the grain there. A clean tile is
    /// silent.
    #[test]
    fn bins_of_texture_leave_the_grain_alone() {
        let (w, h) = (384, 256);
        let truth = picture_truth();
        let plain = |x: usize| 0.01 + 0.14 * x as f32 / (2 * w / 3) as f32;
        let level: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                if x < 2 * w / 3 {
                    plain(x)
                } else {
                    // Strokes two pixels wide, from 0.25 to 0.9 and
                    // half again as bright on every other stroke.
                    let base = 0.25 + 0.4 * (x - 2 * w / 3) as f32 / (w / 3) as f32;
                    let stroke = ((x / 2) + (y / 3)) % 2 == 0;
                    if stroke { base * 1.5 } else { base }
                }
            })
            .collect();
        let only_grain: Vec<f32> = (0..w * h)
            .map(|i| 0.01 + 0.14 * (i % w) as f32 / w as f32)
            .collect();
        let all = vec![true; w * h];
        let textured = estimate_picture_noise(&noisy_picture(&level, &truth, 41), w, h, &all);
        let grain = estimate_picture_noise(&noisy_picture(&only_grain, &truth, 41), w, h, &all);
        for k in 0..3 {
            for at in [0.03, 0.08, 0.13] {
                let want = truth.axes.sigma(k, at);
                for (what, est) in [("textured", &textured), ("grain", &grain)] {
                    let got = est.axes.sigma(k, at);
                    assert!(
                        (got / want - 1.0).abs() < 0.15,
                        "{what}, axis {k} at {at}: sigma {got} vs {want}; {est:?}"
                    );
                }
            }
        }
        let clean: Vec<f32> = only_grain.iter().flat_map(|&v| [v; 3]).collect();
        assert!(estimate_picture_noise(&clean, w, h, &all).is_silent());
    }

    /// Crushed shadows, a third of the window at the bottom of the
    /// range with a twentieth of the grain, far under the line where
    /// the rest has its grain: weighted by relative error the line's
    /// foot would follow them down, and a fill in the shadows above
    /// them would get too little grain.
    #[test]
    fn crushed_shadows_leave_the_grain_alone() {
        let (w, h) = (384, 256);
        let truth = picture_truth();
        let level: Vec<f32> = (0..w * h)
            .map(|i| {
                let x = i % w;
                if x < w / 3 {
                    0.003
                } else {
                    0.02 + 0.28 * (x - w / 3) as f32 / (2 * w / 3) as f32
                }
            })
            .collect();
        let mut data = noisy_picture(&level, &truth, 43);
        for (i, &v) in level.iter().enumerate() {
            if i % w < w / 3 {
                for c in 0..3 {
                    data[i * 3 + c] = v + 0.05 * (data[i * 3 + c] - v);
                }
            }
        }
        let est = estimate_picture_noise(&data, w, h, &vec![true; w * h]);
        for k in 0..3 {
            for at in [0.03, 0.1, 0.25] {
                let (got, want) = (est.axes.sigma(k, at), truth.axes.sigma(k, at));
                assert!(
                    (got / want - 1.0).abs() < 0.15,
                    "axis {k} at {at}: sigma {got} vs {want}; {est:?}"
                );
            }
        }
    }
}
