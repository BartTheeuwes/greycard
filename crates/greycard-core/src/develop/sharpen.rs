//! Capture sharpening: Richardson–Lucy deconvolution of the luminance
//! under a Gaussian point spread, blended in by local contrast so that
//! flat areas keep their noise as it was, with the point spread's
//! width measured on the mosaic.
//!
//! A port of RawTherapee's capture sharpening: `CaptureDeconvSharpening`
//! and `calcRadiusBayer` in `rtengine/capturesharpening.cc` and
//! `buildBlendMask`, `calcContrastThreshold` and `calcBlendFactor` in
//! `rtengine/rt_algo.cc`, copyright 2019 Ingo Weyrich, GPL-3.0-or-later.
//! Differences: the Gaussian is applied as two one-dimensional passes,
//! which its truncated square kernel is exactly; tiles at the picture's
//! edge clamp their reads so every pixel is sharpened; the clip mask is
//! taken on the working image; and units are the working space's
//! (luminance relative to one, L* out of a hundred) rather than
//! RawTherapee's scaled integers, with the thresholds converted. And
//! the deconvolution runs on the luminance clipped at zero and raised
//! by [`BLACK_PEDESTAL`], the channels scaled about the pedestal's
//! negative and the early stop's floor read under the pedestal
//! ([`stop_floor`]): RawTherapee divides camera values that are never
//! negative, but the working image is after the camera matrix, where
//! the noise at black goes below zero, and there Richardson–Lucy and
//! the division by the old luminance both blew single pixels up into
//! full-brightness colored dots. And what is flat (the L* that the
//! automatic threshold and the blend mask read) can be read off a
//! guide, the picture before the Detail section's Texture, Clarity,
//! and Structure, while the deconvolution runs on the picture after
//! them: RawTherapee's capture sharpening runs on the demosaiced raw,
//! before any local contrast, so the grain those lift never reaches
//! its threshold; ours runs after them, and without the guide Texture
//! lifted the flattest patch's grain until the threshold fell to zero
//! and the grain was sharpened as detail.
//!
//! The pieces marked as shared (`LUMA`, `BLACK_PEDESTAL`,
//! `FLOOR_PEDESTAL`, `stop_floor`, `l_star`, `contrast`,
//! `blend_factor`, `kernel`, `tile_for`, `border_for`, `tile_index`,
//! `contrast_threshold` and the tile constants) are public so that a
//! GPU implementation reads the same numbers this reference does; a
//! difference between the two is then rounding, not a constant.

use crate::image::WorkingImage;
use crate::raw::{CfaColor, CfaPattern};
use rayon::prelude::*;

/// Luminance weights of the working space, Rec.2020. Shared.
pub const LUMA: [f32; 3] = [0.2627, 0.6780, 0.0593];

/// What the deconvolution adds to the luminance, clipped at zero,
/// before it starts, relative to white at one. Shared.
///
/// The working image is after the camera matrix, so the noise at
/// black goes below zero. Richardson–Lucy divides by its blurred
/// estimate and multiplies by the ratio: on a luminance that is noise
/// about zero the divisor crosses zero, the ratio runs to hundreds and
/// changes sign, and the estimate with it; and the channels were then
/// scaled by the sharpened luminance over an old one of a ten
/// thousandth or less. At ISO 10000 the two together made hundreds of
/// isolated magenta, blue and white dots in the blacks, one pixel at a
/// time. On a luminance that is never under the pedestal the ratios
/// stay near one, and the channels are scaled about the pedestal's
/// negative, `(c + k) · new / old − k`, so a factor never meets a
/// luminance smaller than the pedestal.
///
/// Small, because under it the sharpen changes character: the
/// deconvolution there is nearer linear than Richardson–Lucy's
/// multiplicative steps, which go slowly in the dark, and a channel's
/// change there is nearer an equal step in every channel than a gain.
/// At a thousandth of white the frame that showed the dots shows none,
/// and no pixel in its blacks rises by a hundredth of white, at the
/// editor's settings and at the panel's strongest; it stays so with
/// the pedestal at a thirtieth of that frame's noise at black, so a
/// frame many times noisier is covered too, and the pedestal need not
/// follow the noise. A base-ISO frame's pixels well above the pedestal
/// move by under a level of 255 at the 99.9th percentile.
pub const BLACK_PEDESTAL: f32 = 0.001;

/// A sample this many times brighter than every same-color neighbor
/// two away is a spike, not an edge, and says nothing about the lens.
const SPIKE_RATIO: f32 = 4.0;

/// The narrowest and widest point spread the deconvolution will assume,
/// in pixels of standard deviation; RawTherapee's range.
pub const MIN_RADIUS: f32 = 0.4;
pub const MAX_RADIUS: f32 = 2.0;
/// The width assumed when the mosaic cannot say: a frame with no edge
/// above the dark limit and clear of the clip, or a mosaic neither
/// Bayer nor X-Trans. RawTherapee's default, and about what the
/// measurement reads on sharp Bayer frames (0.73 to 0.74 on two ISO
/// 125 and 200 frames), so a frame that cannot be measured is
/// sharpened as a typical one is.
pub const DEFAULT_RADIUS: f32 = 0.75;
/// The Richardson–Lucy iterations by default: at twenty, fine random
/// texture (wool, a knit, dry brush) is lifted four to five times and
/// reads crunchy at 400% on either mosaic; at ten, about three times.
pub const DEFAULT_ITERATIONS: usize = 10;

/// The point spread's standard deviation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Radius {
    /// Measured on the mosaic from its sharpest point.
    Auto,
    Fixed(f32),
}

/// The local contrast below which a pixel is left alone, in
/// RawTherapee's units: a fraction, 0 to 2, its panel's 0 to 200
/// percent over a hundred, and ours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Threshold {
    /// Set from the flattest patch in the picture, so that its noise
    /// falls under it.
    Auto,
    Fixed(f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharpenOptions {
    pub radius: Radius,
    /// Richardson–Lucy iterations; more is sharper and, past a point,
    /// haloed.
    pub iterations: usize,
    pub contrast: Threshold,
    /// Stop a patch's iterations when any pixel's luminance in it drops
    /// under half its blended start, before a halo goes dark.
    pub stop_early: bool,
    /// Deconvolve only the tiles this part of the picture touches,
    /// every other left as it was; none for the whole picture.
    pub part: Option<Part>,
    /// What the picture's levels are multiplied by to read as the
    /// scene was exposed: what the threshold's and the blend's L* and
    /// the pedestal are taken at. One for every file but a merge of
    /// ours with headroom, which stores its samples that many times
    /// under its reference frame's ([`SharpenOptions::at_headroom`]);
    /// read at its own levels, a merge's shadows were taken for darker
    /// than its reference's and sharpened less.
    pub level_scale: f32,
    /// The picture's pixels a unit of a fixed radius: a camera merge's
    /// pixels a photosite (`raw::Shot::pixels_per_site`), whose lens
    /// blur is that much wider in pixels than the single frame's; one
    /// for every other frame. A measured radius is the picture's own
    /// and takes none of it.
    pub pixels_per_site: f32,
}

impl SharpenOptions {
    /// These options on a frame of `pixels_per_site` pixels a
    /// photosite: a camera merge's scale, one for any other frame,
    /// which keeps the options as they are.
    pub fn at_pixels_per_site(self, pixels_per_site: f32) -> Self {
        Self {
            pixels_per_site,
            ..self
        }
    }

    /// The point spread the deconvolution assumes, in the picture's
    /// pixels, `measured` the mosaic's own when it could be measured.
    /// Auto takes the measurement, or [`DEFAULT_RADIUS`], held to
    /// [`MIN_RADIUS`]..[`MAX_RADIUS`]. A fixed radius is in the
    /// sensor's pixels: held to the range there, so a merge reaches as
    /// far as its single frame does, and never under [`MIN_RADIUS`] of
    /// the picture's; on a frame of one pixel a photosite, the radius
    /// held to the range. Shared.
    pub fn sigma(&self, measured: Option<f32>) -> f32 {
        match self.radius {
            Radius::Auto => measured
                .unwrap_or(DEFAULT_RADIUS)
                .clamp(MIN_RADIUS, MAX_RADIUS),
            Radius::Fixed(r) => {
                let s = self.pixels_per_site;
                (r * s).clamp(MIN_RADIUS, MAX_RADIUS * s)
            }
        }
    }

    /// The deconvolution's kernel at [`Self::sigma`]. A fixed radius's
    /// reaches as many sigmas as its single frame's: [`kernel`]'s
    /// half-width at the radius in the sensor's pixels, times the
    /// pixels a photosite, rounded up, so a merge's spread is truncated
    /// where its single frame's is and never sooner. On a frame of one
    /// pixel a photosite, and for Auto, [`kernel`] itself. Shared.
    pub fn kernel(&self, measured: Option<f32>) -> Vec<f32> {
        let sigma = self.sigma(measured);
        match self.radius {
            Radius::Fixed(r) if self.pixels_per_site != 1.0 => {
                let s = self.pixels_per_site;
                let half = (half_for(r.clamp(MIN_RADIUS / s, MAX_RADIUS)) as f32 * s).ceil();
                kernel_of(sigma, (half as usize).min(MOST_HALF))
            }
            _ => kernel(sigma),
        }
    }

    /// These options on a file whose samples are `stops` under the
    /// scene's exposure: a merge's headroom, zero for any other file,
    /// which keeps the options as they are.
    pub fn at_headroom(self, stops: f32) -> Self {
        Self {
            level_scale: stops.exp2(),
            ..self
        }
    }

    /// The pedestal in the picture's own levels: [`BLACK_PEDESTAL`] at
    /// the exposed scale. Shared.
    pub fn pedestal(&self) -> f32 {
        BLACK_PEDESTAL / self.level_scale
    }
}

impl Default for SharpenOptions {
    fn default() -> Self {
        Self {
            radius: Radius::Auto,
            iterations: DEFAULT_ITERATIONS,
            contrast: Threshold::Auto,
            stop_early: true,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        }
    }
}

/// A rectangle of the picture, pixels, its far ends exclusive: what a
/// sharpen deconvolves when a view shows only so much of the picture.
///
/// The deconvolution works in tiles that read only their own padded
/// square of the luminance and the blend mask, so a tile the part
/// touches is the whole picture's sharpen of that tile, to the bit.
/// The luminance, the clip mask, the threshold, and the blend mask are
/// still the whole picture's, and so are the stats. Every tile the part
/// misses is left unsharpened. Shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

impl Part {
    /// The columns and the rows (bands) of `tile`-pixel tiles of a
    /// `w` by `h` picture that the part touches: none for a part off
    /// the picture or of no area.
    pub fn tiles(
        &self,
        w: usize,
        h: usize,
        tile: usize,
    ) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let (x1, y1) = (self.x1.min(w), self.y1.min(h));
        if self.x0 >= x1 || self.y0 >= y1 {
            return (0..0, 0..0);
        }
        (
            self.x0 / tile..x1.div_ceil(tile),
            self.y0 / tile..y1.div_ceil(tile),
        )
    }

    /// Whether the part touches every tile of a `w` by `h` picture, so
    /// that it is the whole picture's sharpen.
    pub fn covers(&self, w: usize, h: usize, tile: usize) -> bool {
        let (cols, bands) = self.tiles(w, h, tile);
        cols == (0..w.div_ceil(tile)) && bands == (0..h.div_ceil(tile))
    }
}

/// How small, at the finest detail a view shows, the part of the blur
/// a shortened deconvolution has not yet taken back may be: the
/// residual of [`iterations_seen_at`]'s model.
const SEEN_RESIDUAL: f64 = 0.004;

/// The fewest iterations [`iterations_seen_at`] gives: under it the
/// early stop and the halos it guards against, which the linear model
/// does not see, show at a fit view (measured by greycard-gpu's
/// `held_apart` example: at six, fine synthetic texture at a 0.3 view
/// had 0.12 % of its samples a level or more apart; at eight, about
/// 0.001 %).
const SEEN_FLOOR: usize = 8;

/// How many of `iterations` a view at `zoom` (view pixels a picture
/// pixel) needs to show what all of them would, for a point spread of
/// `sigma`: all of them at 1:1 and above; below it, the finest detail
/// the view shows is `zoom / 2` cycles a picture pixel, where the
/// Gaussian keeps `H = exp(-2 pi^2 sigma^2 f^2)` of it, and
/// Richardson–Lucy takes back the rest at about `1 - H^2` an iteration
/// left; enough for [`SEEN_RESIDUAL`] of it to be left, and never
/// fewer than [`SEEN_FLOOR`].
///
/// Measured on four frames from 24 to 102 MP and on fine synthetic
/// texture, the viewport's minify at 0.15 to 0.7 against twenty
/// iterations in 8-bit sRGB levels: at the counts this gives, about
/// 0.01 % of the samples or fewer a level or more apart.
pub fn iterations_seen_at(zoom: f32, sigma: f32, iterations: usize) -> usize {
    if !(zoom > 0.0 && zoom < 1.0) {
        return iterations;
    }
    let f = f64::from(zoom) / 2.0;
    let s = f64::from(sigma.max(MIN_RADIUS));
    let pi = std::f64::consts::PI;
    let kept = (-2.0 * pi * pi * s * s * f * f).exp();
    let left = 1.0 - kept * kept;
    if left <= 0.0 {
        return SEEN_FLOOR.min(iterations);
    }
    let needed = (SEEN_RESIDUAL.ln() / left.ln()).ceil();
    let needed = if needed.is_finite() && needed < iterations as f64 {
        needed as usize
    } else {
        iterations
    };
    needed.max(SEEN_FLOOR).min(iterations)
}

/// What a sharpen did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharpenStats {
    /// The point spread deconvolved, in the picture's pixels
    /// ([`SharpenOptions::sigma`]).
    pub radius: f32,
    /// The contrast threshold used; zero means everything unclipped.
    pub threshold: f32,
    /// Mean of the blend mask: how much of the picture was sharpened.
    pub blend_mean: f32,
    /// Pixels excluded as clipped, as a fraction.
    pub clipped: f32,
    pub iterations: usize,
}

/// The point spread's width from a Bayer mosaic: the sharpest pair of
/// diagonal green neighbors, taken as a point source under a Gaussian,
/// gives its standard deviation as `sqrt(1 / ln(ratio))`. Samples below
/// `lower` are too dark to trust; a pair with a neighbor at or above
/// `upper` is clipped and skipped. None on a mosaic with no edge at all,
/// or that is neither Bayer nor X-Trans. A heuristic, RawTherapee's: it
/// reads the sharpest edge in the picture, and an isolated wide star
/// would fool it; the caller clamps the answer. An X-Trans mosaic is
/// read the same way ([`measure_radius_xtrans`]).
pub fn measure_radius(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    lower: f32,
    upper: f32,
) -> Option<f32> {
    if pattern.is_xtrans() {
        return measure_radius_xtrans(samples, width, height, pattern, lower, upper);
    }
    if pattern.width != 2 || pattern.height != 2 || width < 10 || height < 10 {
        return None;
    }
    let at = |row: usize, col: usize| samples[row * width + col];
    let max_ratio = (4..height - 4)
        .into_par_iter()
        .map(|row| {
            let mut best = 1.0f32;
            for col in 5..width - 4 {
                if pattern.color_at(row, col) != CfaColor::Green {
                    continue;
                }
                let center = at(row, col);
                if center <= 0.0 {
                    continue;
                }
                for (dc, others) in [
                    (
                        -1isize,
                        [
                            (row - 1, col - 1),
                            (row - 1, col + 1),
                            (row + 1, col + 1),
                            (row, col - 2),
                            (row + 2, col - 2),
                            (row + 2, col),
                        ],
                    ),
                    (
                        1,
                        [
                            (row - 1, col - 1),
                            (row - 1, col + 1),
                            (row + 1, col - 1),
                            (row, col + 2),
                            (row + 2, col),
                            (row + 2, col + 2),
                        ],
                    ),
                ] {
                    let other = at(row + 1, (col as isize + dc) as usize);
                    if other <= 0.0 {
                        continue;
                    }
                    let (hi, lo) = if center > other {
                        (center, other)
                    } else {
                        (other, center)
                    };
                    if hi <= lower || hi <= best * lo {
                        continue;
                    }
                    // Nothing clipped in reach of the pair, and the bright
                    // one not a spike on its own: a hot photosite would
                    // otherwise set the radius for the whole picture.
                    let clipped = others.iter().any(|&(r, c)| at(r, c) >= upper) || hi >= upper;
                    let (hr, hc) = if center > other {
                        (row, col)
                    } else {
                        (row + 1, (col as isize + dc) as usize)
                    };
                    let spike = [(hr - 2, hc), (hr + 2, hc), (hr, hc - 2), (hr, hc + 2)]
                        .iter()
                        .all(|&(r, c)| at(r, c) * SPIKE_RATIO < hi);
                    if !clipped && !spike {
                        best = hi / lo;
                    }
                }
            }
            best
        })
        .reduce(|| 1.0f32, f32::max);
    if max_ratio <= 1.0 {
        return None;
    }
    let radius = (1.0 / max_ratio.ln()).sqrt();
    radius.is_finite().then_some(radius)
}

/// [`measure_radius`] on an X-Trans mosaic, ours. The pairs are the
/// same, diagonal greens one row and one column apart: those within a
/// 2x2 block of greens and those from a solitary green to a corner of
/// a block, which between them span every column step at every phase,
/// as Bayer's do. The guards are Bayer's, read where X-Trans has its
/// sites: a pair with any green of the 4x4 around it at or above
/// `upper` (green's clip, as on Bayer, whose neighbors read are all
/// green) is clipped, and a bright site [`SPIKE_RATIO`] times every
/// green two sites out (its 5x5's ring) is a spike. On one scene
/// mosaicked both ways the two read the same blur to a few percent.
/// On nine real X-Trans frames it reads 0.57 to 0.78. RawTherapee
/// measures X-Trans too, by other pairs, and reads 0.57 to 0.64 on
/// four of them where this reads 0.65 to 0.70, while both read 0.73
/// to 0.75 on Bayer; we kept the reading that agrees with our Bayer
/// one.
fn measure_radius_xtrans(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    lower: f32,
    upper: f32,
) -> Option<f32> {
    if width < 12 || height < 12 {
        return None;
    }
    let green: [[bool; 6]; 6] =
        std::array::from_fn(|r| std::array::from_fn(|c| pattern.color_at(r, c) == CfaColor::Green));
    let is_green = |row: usize, col: usize| green[row % 6][col % 6];
    let at = |row: usize, col: usize| samples[row * width + col];
    let max_ratio = (4..height - 4)
        .into_par_iter()
        .map(|row| {
            let mut best = 1.0f32;
            for col in 5..width - 5 {
                if !is_green(row, col) {
                    continue;
                }
                let center = at(row, col);
                if center <= 0.0 {
                    continue;
                }
                for other_col in [col - 1, col + 1] {
                    if !is_green(row + 1, other_col) {
                        continue;
                    }
                    let other = at(row + 1, other_col);
                    if other <= 0.0 {
                        continue;
                    }
                    let (hi, lo, hr, hc) = if center > other {
                        (center, other, row, col)
                    } else {
                        (other, center, row + 1, other_col)
                    };
                    if hi <= lower || hi <= best * lo {
                        continue;
                    }
                    let left = col.min(other_col) - 1;
                    // Greens only, as Bayer's guard reads: red and blue
                    // carry their own gains, and `upper` is green's clip.
                    let clipped = (row - 1..=row + 2)
                        .any(|r| (left..left + 4).any(|c| is_green(r, c) && at(r, c) >= upper));
                    if clipped {
                        continue;
                    }
                    let mut spike = true;
                    'ring: for r in hr - 2..=hr + 2 {
                        for c in hc - 2..=hc + 2 {
                            let ring = r.abs_diff(hr) == 2 || c.abs_diff(hc) == 2;
                            if ring && is_green(r, c) && at(r, c) * SPIKE_RATIO >= hi {
                                spike = false;
                                break 'ring;
                            }
                        }
                    }
                    if !spike {
                        best = hi / lo;
                    }
                }
            }
            best
        })
        .reduce(|| 1.0f32, f32::max);
    if max_ratio <= 1.0 {
        return None;
    }
    let radius = (1.0 / max_ratio.ln()).sqrt();
    radius.is_finite().then_some(radius)
}

/// Sharpen the working image in place. `measured` is the mosaic's own
/// point spread when it could be measured; `clip_level` is the value at
/// or above which a channel counts as clipped, and its neighborhood is
/// left alone.
pub fn sharpen(
    image: &mut WorkingImage,
    options: &SharpenOptions,
    measured: Option<f32>,
    clip_level: f32,
) -> SharpenStats {
    sharpen_with_mask(image, None, options, measured, clip_level).0
}

/// [`sharpen`], and the blend mask it worked under: one plane, a
/// value in 0 to 1 a pixel, how far the sharpen went in there; zero
/// where the picture was flat or clipped. For showing where it acts.
///
/// `guide`, a picture of `image`'s size, is what the sharpen reads
/// what is flat from, in place of `image` (see [`deconvolved`]); the
/// deconvolution and the clip mask stay `image`'s.
pub fn sharpen_with_mask(
    image: &mut WorkingImage,
    guide: Option<&WorkingImage>,
    options: &SharpenOptions,
    measured: Option<f32>,
    clip_level: f32,
) -> (SharpenStats, Vec<f32>) {
    let d = deconvolved(image, guide, options, measured, clip_level);
    scale(image, &d.luminance, &d.sharpened, d.pedestal);
    (d.stats, d.blend)
}

/// [`sharpen_with_mask`], and what the sharpen did as a plane:
/// [`delta`] at each pixel, in stops, which [`apply_delta`] puts on a
/// pixel once more or takes off it.
pub fn sharpen_with_delta(
    image: &mut WorkingImage,
    guide: Option<&WorkingImage>,
    options: &SharpenOptions,
    measured: Option<f32>,
    clip_level: f32,
) -> (SharpenStats, Vec<f32>, Vec<f32>) {
    let d = deconvolved(image, guide, options, measured, clip_level);
    scale(image, &d.luminance, &d.sharpened, d.pedestal);
    let deltas = d.deltas();
    (d.stats, d.blend, deltas)
}

/// The plane [`sharpen_with_delta`] makes, with the picture left as
/// it was: what the sharpen would have done.
pub fn sharpen_delta(
    image: &WorkingImage,
    guide: Option<&WorkingImage>,
    options: &SharpenOptions,
    measured: Option<f32>,
    clip_level: f32,
) -> (SharpenStats, Vec<f32>, Vec<f32>) {
    let d = deconvolved(image, guide, options, measured, clip_level);
    let deltas = d.deltas();
    (d.stats, d.blend, deltas)
}

/// The sharpen's change to a pixel, in stops: the sharpened luminance
/// over the old, both on the pedestal. Shared.
#[inline]
pub fn delta(old: f32, new: f32) -> f32 {
    (new / old).log2()
}

/// `stops` of a sharpen's [`delta`] put on a pixel as the sharpen puts
/// its factor on, every channel scaled about the negative of
/// `pedestal`, the sharpen's ([`SharpenOptions::pedestal`]): one of
/// them on the picture before the sharpen is the sharpen, minus one on
/// the sharpened picture is the picture before it. Shared.
#[inline]
pub fn apply_delta(px: [f32; 3], stops: f32, pedestal: f32) -> [f32; 3] {
    let k = pedestal;
    let factor = stops.exp2();
    px.map(|c| (c + k) * factor - k)
}

/// The deconvolution's inputs and answer, before any channel moves.
struct Deconvolved {
    stats: SharpenStats,
    blend: Vec<f32>,
    /// The luminance on its pedestal, before and after.
    luminance: Vec<f32>,
    sharpened: Vec<f32>,
    /// The pedestal they are on, in the picture's levels.
    pedestal: f32,
}

impl Deconvolved {
    fn deltas(&self) -> Vec<f32> {
        self.luminance
            .par_iter()
            .zip(self.sharpened.par_iter())
            .map(|(&old, &new)| delta(old, new))
            .collect()
    }
}

fn deconvolved(
    image: &WorkingImage,
    guide: Option<&WorkingImage>,
    options: &SharpenOptions,
    measured: Option<f32>,
    clip_level: f32,
) -> Deconvolved {
    let radius = options.sigma(measured);
    let (w, h) = (image.width, image.height);
    let n = w * h;

    // Luminance on its pedestal, which is what the deconvolution works
    // on; the L* of the luminance itself, which is what the threshold
    // and the blend read; and the clip mask. The L* is the guide's
    // when there is one: what is flat is decided there, the rest here.
    if let Some(g) = guide {
        assert_eq!(
            (g.width, g.height),
            (w, h),
            "a guide of another size than the picture"
        );
    }
    let k = options.pedestal();
    let e = options.level_scale;
    let mut luminance = vec![0f32; n];
    let mut lstar = vec![0f32; n];
    let mut clip = vec![1f32; n];
    let reads = guide.unwrap_or(image);
    luminance
        .par_iter_mut()
        .zip(lstar.par_iter_mut())
        .zip(clip.par_iter_mut())
        .zip(image.data.par_chunks(3))
        .zip(reads.data.par_chunks(3))
        .for_each(|((((y, l), c), px), at)| {
            let raw = LUMA[0] * px[0] + LUMA[1] * px[1] + LUMA[2] * px[2];
            *y = raw.max(0.0) + k;
            *l = l_star((LUMA[0] * at[0] + LUMA[1] * at[1] + LUMA[2] * at[2]) * e);
            if px[0] >= clip_level || px[1] >= clip_level || px[2] >= clip_level {
                *c = 0.0;
            }
        });
    let clipped = 1.0 - mean(&clip);
    dilate_zeros(&mut clip, w, h, 2);

    let threshold = match options.contrast {
        Threshold::Fixed(t) => t.max(0.0),
        Threshold::Auto => auto_threshold(&lstar, w, h),
    };
    let blend = blend_mask(&lstar, &clip, w, h, threshold);
    let blend_mean = mean(&blend);

    let sharpened = deconvolve(&luminance, &blend, w, h, &options.kernel(measured), options);
    Deconvolved {
        stats: SharpenStats {
            radius,
            threshold,
            blend_mean,
            clipped,
            iterations: options.iterations,
        },
        blend,
        luminance,
        sharpened,
        pedestal: k,
    }
}

/// Every channel scaled about the pedestal's negative: a gain, so a
/// color keeps its ratios, wherever the pedestal is small beside the
/// channel, and an equal step in each channel where it is not. A
/// channel under the pedestal's negative stays there, scaled away from
/// it by a factor that the pedestal keeps near one.
fn scale(image: &mut WorkingImage, luminance: &[f32], sharpened: &[f32], k: f32) {
    image
        .data
        .par_chunks_mut(3)
        .zip(luminance.par_iter())
        .zip(sharpened.par_iter())
        .for_each(|((px, &old), &new)| {
            let factor = new / old;
            px[0] = (px[0] + k) * factor - k;
            px[1] = (px[1] + k) * factor - k;
            px[2] = (px[2] + k) * factor - k;
        });
}

/// The mean of a plane, summed in double so a large picture does not
/// saturate a single-precision total, and in a fixed order so a busy
/// machine gets the same threshold out of it.
fn mean(plane: &[f32]) -> f32 {
    (super::sum::sum_f64(plane, |&v| v as f64) / plane.len() as f64) as f32
}

/// CIE L* of a luminance relative to white at one. Shared.
pub fn l_star(y: f32) -> f32 {
    let f = if y > 0.008856 {
        y.max(0.0).cbrt()
    } else {
        7.787 * y + 16.0 / 116.0
    };
    116.0 * f - 16.0
}

/// Local contrast as RawTherapee measures it: the root of the summed
/// squares of the central differences at one and two pixels, in L*,
/// over sixteen. Shared.
#[inline]
pub fn contrast(l: &[f32], w: usize, x: usize, y: usize) -> f32 {
    let at = |xx: usize, yy: usize| l[yy * w + xx];
    let dx1 = at(x + 1, y) - at(x - 1, y);
    let dy1 = at(x, y + 1) - at(x, y - 1);
    let dx2 = at(x + 2, y) - at(x - 2, y);
    let dy2 = at(x, y + 2) - at(x, y - 2);
    (dx1 * dx1 + dy1 * dy1 + dx2 * dx2 + dy2 * dy2).sqrt() * 0.0625
}

/// RawTherapee's sigmoid: half at the threshold, near one at twice it.
/// Shared.
#[inline]
pub fn blend_factor(contrast: f32, threshold: f32) -> f32 {
    let x = -16.0 + (16.0 / threshold) * contrast;
    0.5 * (1.0 + x / (1.0 + x * x).sqrt())
}

/// The blur that softens the blend mask's edges, in pixels of sigma.
/// Shared.
pub const BLEND_BLUR_SIGMA: f32 = 2.0;

/// The blend mask: the clip mask times the sigmoid of local contrast,
/// blurred so its edges are soft. A zero threshold blends everything
/// unclipped in full.
fn blend_mask(lstar: &[f32], clip: &[f32], w: usize, h: usize, threshold: f32) -> Vec<f32> {
    if threshold <= 0.0 || w < 5 || h < 5 {
        return clip.to_vec();
    }
    let mut blend = vec![0f32; w * h];
    blend.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let yy = y.clamp(2, h - 3);
        for (x, b) in row.iter_mut().enumerate() {
            let xx = x.clamp(2, w - 3);
            *b = clip[y * w + x] * blend_factor(contrast(lstar, w, xx, yy), threshold);
        }
    });
    super::dual::gaussian_blur(&mut blend, w, h, BLEND_BLUR_SIGMA);
    blend
}

/// Widen the zeros of a mask by `by` pixels each way.
fn dilate_zeros(mask: &mut [f32], w: usize, h: usize, by: usize) {
    let source = mask.to_vec();
    mask.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, m) in row.iter_mut().enumerate() {
            if *m == 0.0 {
                continue;
            }
            let y0 = y.saturating_sub(by);
            let y1 = (y + by).min(h - 1);
            let x0 = x.saturating_sub(by);
            let x1 = (x + by).min(w - 1);
            'search: for yy in y0..=y1 {
                for xx in x0..=x1 {
                    if source[yy * w + xx] == 0.0 {
                        *m = 0.0;
                        break 'search;
                    }
                }
            }
        }
    });
}

// RawTherapee's tile statistics are in L* times 327.68; these are the
// same limits in L*. All shared.
/// A tile whose mean L* is under this is too dark to read noise from.
pub const MIN_TILE_L: f32 = 2000.0 / 327.68;
/// A tile whose mean L* is over this is too bright to read noise from.
pub const MAX_TILE_L: f32 = 20000.0 / 327.68;
/// A tile whose variance over its mean is under this is suspiciously
/// flat (a blown or a black patch) and does not count.
pub const MIN_TILE_VARIANCE: f32 = 0.5 / 327.68;
/// The coarse pass takes its flattest tile when its index is at most
/// this; otherwise the fine pass runs.
pub const FLAT_ENOUGH: f32 = 1.0 / 327.68;
/// The fine pass takes its flattest tile when its index is at most
/// this; otherwise the threshold is zero.
pub const FLAT_ENOUGH_SECOND_PASS: f32 = 8.0 / 327.68;
/// The automatic threshold's coarse first pass: tiles of this side on
/// a grid of the same step. Shared.
pub const COARSE_TILE: usize = 80;
/// The finer second pass's tile. Shared.
pub const FINE_TILE: usize = 40;
/// The step of the second pass's grid, and how far around its best
/// tile every offset is then tried. Shared.
pub const FINE_SKIP: usize = FINE_TILE / 4;

/// The variance-over-mean of a tile of L*, or infinity when the tile
/// is too dark, too bright or suspiciously flat. Shared.
pub fn tile_index(lstar: &[f32], w: usize, x0: usize, y0: usize, size: usize) -> f32 {
    let n = (size * size) as f32;
    let mut sum = 0.0f32;
    for y in y0..y0 + size {
        sum += lstar[y * w + x0..y * w + x0 + size].iter().sum::<f32>();
    }
    let avg = sum / n;
    if !(MIN_TILE_L..=MAX_TILE_L).contains(&avg) {
        return f32::INFINITY;
    }
    let mut var = 0.0f32;
    for y in y0..y0 + size {
        var += lstar[y * w + x0..y * w + x0 + size]
            .iter()
            .map(|v| (v - avg) * (v - avg))
            .sum::<f32>();
    }
    let index = var / (n * avg);
    if index < MIN_TILE_VARIANCE {
        f32::INFINITY
    } else {
        index
    }
}

/// The flattest tile among those at `origins`, by index, when any
/// qualifies.
fn flattest(
    lstar: &[f32],
    w: usize,
    size: usize,
    origins: &[(usize, usize)],
) -> Option<((usize, usize), f32)> {
    origins
        .par_iter()
        .map(|&(x, y)| ((x, y), tile_index(lstar, w, x, y, size)))
        .filter(|(_, v)| v.is_finite())
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// RawTherapee's automatic contrast threshold: find the flattest patch
/// of the picture in two passes (coarse tiles of 80, then tiles of 40
/// on a finer grid and around the best), and set the threshold so that
/// at most one pixel in a hundred of that patch would be sharpened.
/// Zero when no patch is flat enough to trust.
fn auto_threshold(lstar: &[f32], w: usize, h: usize) -> f32 {
    let grid = |size: usize, skip: usize, trim: usize| -> Vec<(usize, usize)> {
        let nx = (w / skip).saturating_sub(trim);
        let ny = (h / skip).saturating_sub(trim);
        (0..ny)
            .flat_map(|j| (0..nx).map(move |i| (i * skip, j * skip)))
            .filter(|&(x, y)| x + size <= w && y + size <= h)
            .collect()
    };
    // First pass: coarse.
    let size = COARSE_TILE;
    if let Some(((x, y), index)) = flattest(lstar, w, size, &grid(size, size, 0))
        && index <= FLAT_ENOUGH
    {
        return contrast_threshold(lstar, w, x, y, size);
    }
    // Second pass: finer, then every offset around the best.
    let size = FINE_TILE;
    let skip = FINE_SKIP;
    let Some(((bx, by), _)) = flattest(lstar, w, size, &grid(size, skip, 3)) else {
        return 0.0;
    };
    let x0 = bx.saturating_sub(skip);
    let y0 = by.saturating_sub(skip);
    let x1 = (bx + skip).min(w.saturating_sub(size));
    let y1 = (by + skip).min(h.saturating_sub(size));
    let around: Vec<(usize, usize)> = (y0..=y1)
        .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
        .collect();
    match flattest(lstar, w, size, &around) {
        Some(((x, y), index)) if index <= FLAT_ENOUGH_SECOND_PASS => {
            contrast_threshold(lstar, w, x, y, size)
        }
        _ => 0.0,
    }
}

/// The smallest threshold, in hundredths, at which the sigmoid over a
/// tile's contrasts sums to at most one percent of its pixels. Reads
/// the tile alone, so a copy of it with `w = size` gives the same
/// answer. Shared.
pub fn contrast_threshold(lstar: &[f32], w: usize, x0: usize, y0: usize, size: usize) -> f32 {
    let inner = size - 4;
    let contrasts: Vec<f32> = (y0 + 2..y0 + size - 2)
        .flat_map(|y| (x0 + 2..x0 + size - 2).map(move |x| contrast(lstar, w, x, y)))
        .collect();
    let limit = (inner * inner) as f32 / 100.0;
    let mut c = 1;
    while c < 100 {
        let t = c as f32 / 100.0;
        let sum: f32 = contrasts.iter().map(|&v| blend_factor(v, t)).sum();
        if sum <= limit {
            break;
        }
        c += 1;
    }
    c as f32 / 100.0
}

/// A truncated Gaussian, one dimension, normalized. RawTherapee's
/// kernel sizes by sigma. Shared.
pub fn kernel(sigma: f32) -> Vec<f32> {
    kernel_of(sigma, half_for(sigma))
}

/// The half-width RawTherapee's kernel takes at `sigma`, in taps: at
/// most [`HALF_CAP`].
fn half_for(sigma: f32) -> usize {
    if sigma < 0.6 {
        1
    } else if sigma <= 0.84 {
        2
    } else if sigma <= 1.15 {
        3
    } else if sigma <= 1.5 {
        4
    } else {
        HALF_CAP
    }
}

/// The widest half-width [`kernel`] takes, at a sigma of 1.5 and over.
pub const HALF_CAP: usize = 6;

/// The widest half-width any sharpen takes: [`HALF_CAP`] on a frame
/// of [`MOST_PIXELS_PER_SITE`] pixels a photosite. What the GPU's
/// tiles are sized to reach. Shared.
pub const MOST_HALF: usize = 12;

const _: () = assert!(MOST_HALF as f32 >= HALF_CAP as f32 * crate::raw::MOST_PIXELS_PER_SITE);

/// [`kernel`] at `sigma`, `half` taps each side.
fn kernel_of(sigma: f32, half: usize) -> Vec<f32> {
    let half = half as i32;
    let mut k: Vec<f32> = (-half..=half)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    k
}

/// The square worked on at a time. A tile carries a border of context
/// it computes and throws away, so a wider tile wastes less: at 32 the
/// deconvolution computed 1.7 pixels for every one it kept, at 128 it
/// is 1.16. Shared.
pub const TILE: usize = 128;

/// The grain at which a tile decides it has gone far enough: the old
/// tile, so that one dark halo does not stop the iterations over a
/// whole wide tile. `TILE` is a multiple of it, so these blocks sit on
/// the same grid whatever the tile. Shared.
pub const BLOCK: usize = 32;

/// A block whose blend never reaches this is left as it is. Shared.
pub const SETTLED_BLEND: f32 = 0.01;

/// Rows of tiles are what the work is handed round in, so a short
/// picture — a downsized export's output sharpening — takes a narrower
/// tile rather than leaving most of the machine idle. Halving keeps
/// the tile a multiple of `BLOCK`, and it depends on the picture and
/// not on the machine, so the answer is the same on any of them.
/// Shared.
pub fn tile_for(h: usize) -> usize {
    let mut tile = TILE;
    while tile > BLOCK && h.div_ceil(tile) < 32 {
        tile /= 2;
    }
    tile
}

/// How much of the pedestal the early stop's floor keeps under a
/// pixel; see [`stop_floor`]. Shared.
pub const FLOOR_PEDESTAL: f32 = 0.9;

/// The estimate under which a pixel stops its block's iterations, for
/// a start of `luminance` on the pedestal and a blend of `blend`.
///
/// RawTherapee's rule is half the blended start. Here it is read
/// nearly on the luminance rather than on the pedestal under it: where
/// the blend is full, a pixel stops its block when its estimate's
/// luminance falls under half its start less a tenth of the pedestal;
/// where the blend is nothing it stops nothing, as before. Taken on
/// the pedestal whole, half of it would come off the floor too, and a
/// pixel at black would have to fall half the pedestal under black:
/// the deconvolution on a pedestal, nearer linear in the dark than it
/// was, then left two thirds more dark halos on a base-ISO frame than
/// before, and moved the frame's export twice as much. Held to the
/// luminance exactly, a pixel resting at black (a flat patch whose
/// luminance is under zero, its estimate the pedestal to the last few
/// bits) would sit on its floor, and which side of it is the rounding:
/// the viewport and the export could stop a block an iteration apart.
/// A tenth of the pedestal is far past any rounding and leaves a
/// quarter more halos than before. Shared.
#[inline]
pub fn stop_floor(luminance: f32, blend: f32, pedestal: f32) -> f32 {
    ((luminance - pedestal) * 0.5 + pedestal * FLOOR_PEDESTAL) * blend
}

/// Richardson–Lucy on the luminance, in tiles with a border, each
/// blended into the old luminance by the mask.
fn deconvolve(
    luminance: &[f32],
    blend: &[f32],
    w: usize,
    h: usize,
    k: &[f32],
    options: &SharpenOptions,
) -> Vec<f32> {
    deconvolve_in_tiles(luminance, blend, w, h, k, options, tile_for(h))
}

/// [`deconvolve`] with the tile named, for the test that the tiling
/// does not decide the answer.
fn deconvolve_in_tiles(
    luminance: &[f32],
    blend: &[f32],
    w: usize,
    h: usize,
    k: &[f32],
    options: &SharpenOptions,
    tile: usize,
) -> Vec<f32> {
    let half = k.len() / 2;
    let border = border_for(half, options.iterations);
    let full = tile + 2 * border;
    let pedestal = options.pedestal();
    let mut out = luminance.to_vec();
    // The tiles worked: every one, or those the part touches.
    let (cols, bands) = match options.part {
        Some(part) => part.tiles(w, h, tile),
        None => (0..w.div_ceil(tile), 0..h.div_ceil(tile)),
    };
    out.par_chunks_mut(w * tile)
        .enumerate()
        .filter(|(band, _)| bands.contains(band))
        .for_each(|(band, rows)| {
            let y0 = band * tile;
            let rows_here = rows.len() / w;
            let mut estimate = vec![0f32; full * full];
            let mut original = vec![0f32; full * full];
            let mut ratio = vec![0f32; full * full];
            let mut scratch = vec![0f32; full * full];
            let mut floor = vec![0f32; tile * tile];
            let mut settled = Vec::new();
            let down = rows_here.div_ceil(BLOCK);
            for x0 in (0..w)
                .step_by(tile)
                .filter(|x0| cols.contains(&(x0 / tile)))
            {
                let cols_here = tile.min(w - x0);
                let across = cols_here.div_ceil(BLOCK);
                // The rows and columns a block covers, and the floor
                // under which its iterations stop.
                let rows_of = |j: usize| j * BLOCK..((j + 1) * BLOCK).min(rows_here);
                let cols_of = |i: usize| i * BLOCK..((i + 1) * BLOCK).min(cols_here);
                // Anything to do in each block of the tile?
                settled.clear();
                settled.resize(across * down, false);
                let mut left = 0;
                for j in 0..down {
                    for i in 0..across {
                        let mut max_blend = 0.0f32;
                        for ty in rows_of(j) {
                            for tx in cols_of(i) {
                                let b = blend[(y0 + ty) * w + x0 + tx];
                                max_blend = max_blend.max(b);
                                floor[ty * tile + tx] =
                                    stop_floor(luminance[(y0 + ty) * w + x0 + tx], b, pedestal);
                            }
                        }
                        if max_blend < SETTLED_BLEND {
                            settled[j * across + i] = true;
                        } else {
                            left += 1;
                        }
                    }
                }
                if left == 0 {
                    continue;
                }
                // Blend a block's share of the estimate into the answer.
                let commit = |rows: &mut [f32], estimate: &[f32], i: usize, j: usize| {
                    for ty in rows_of(j) {
                        for tx in cols_of(i) {
                            let at = ty * w + x0 + tx;
                            let b = blend[(y0 + ty) * w + x0 + tx];
                            let new = estimate[(ty + border) * full + tx + border];
                            rows[at] += b * (new - rows[at]);
                        }
                    }
                };
                // Fill the tile and its border, clamped at the picture's edge.
                for ty in 0..full {
                    let sy = (y0 + ty).saturating_sub(border).min(h - 1);
                    for tx in 0..full {
                        let sx = (x0 + tx).saturating_sub(border).min(w - 1);
                        let v = luminance[sy * w + sx];
                        original[ty * full + tx] = v;
                        estimate[ty * full + tx] = v;
                    }
                }
                for iteration in 0..options.iterations {
                    // ratio = original / blur(estimate); estimate *= blur(ratio).
                    blur_rows(&estimate, &mut scratch, full, k);
                    blur_columns(&scratch, &mut ratio, full, k);
                    for i in 0..full * full {
                        ratio[i] = original[i] / ratio[i].max(1e-6);
                    }
                    blur_rows(&ratio, &mut scratch, full, k);
                    blur_columns(&scratch, &mut ratio, full, k);
                    for i in 0..full * full {
                        estimate[i] *= ratio[i];
                    }
                    if options.stop_early && iteration + 1 < options.iterations {
                        for j in 0..down {
                            for i in 0..across {
                                if settled[j * across + i] {
                                    continue;
                                }
                                let cols = cols_of(i);
                                let mut stop = false;
                                for ty in rows_of(j) {
                                    let at = (ty + border) * full + border + cols.start;
                                    let here = &estimate[at..at + cols.len()];
                                    let under =
                                        &floor[ty * tile + cols.start..ty * tile + cols.end];
                                    // A minimum, not a search for the
                                    // first one under: the row vectorizes,
                                    // and a block this size seldom stops.
                                    let worst = here
                                        .iter()
                                        .zip(under)
                                        .fold(f32::INFINITY, |m, (e, f)| m.min(e - f));
                                    if worst < 0.0 {
                                        stop = true;
                                        break;
                                    }
                                }
                                if stop {
                                    commit(rows, &estimate, i, j);
                                    settled[j * across + i] = true;
                                    left -= 1;
                                }
                            }
                        }
                        if left == 0 {
                            break;
                        }
                    }
                }
                for j in 0..down {
                    for i in 0..across {
                        if !settled[j * across + i] {
                            commit(rows, &estimate, i, j);
                        }
                    }
                }
            }
        });
    out
}

/// The context a tile carries around its edge for `half` taps each
/// side of the kernel and this many iterations: RawTherapee's sizes,
/// and past [`HALF_CAP`] (a merge's kernel) its 8 scaled with the
/// half-width, so a merge's tile carries as many of its sigmas of
/// context as its single frame's. Shared.
pub fn border_for(half: usize, iterations: usize) -> usize {
    if half <= 3 {
        if iterations <= 30 { 5 } else { 7 }
    } else if half <= HALF_CAP {
        8
    } else {
        (8 * half).div_ceil(HALF_CAP)
    }
}

/// The widest border [`border_for`] gives: a tile's at [`MOST_HALF`].
/// Shared.
pub const MOST_BORDER: usize = (8 * MOST_HALF).div_ceil(HALF_CAP);

/// One pass of a separable blur over a square tile, along its rows,
/// reads clamped at the edge.
///
/// Each of [`kernel`]'s widths gets a copy of the loop with the number
/// of taps known when it is compiled. The compiler then works several
/// pixels at a time and adds each one's taps in the same order, so the
/// bits are the same. With the number known only at run time it works
/// one pixel at a time. A merge's other widths take that loop.
fn blur_rows(src: &[f32], out: &mut [f32], size: usize, k: &[f32]) {
    match k.len() {
        3 => blur_rows_with(src, out, size, &k[..3]),
        5 => blur_rows_with(src, out, size, &k[..5]),
        7 => blur_rows_with(src, out, size, &k[..7]),
        9 => blur_rows_with(src, out, size, &k[..9]),
        13 => blur_rows_with(src, out, size, &k[..13]),
        _ => blur_rows_with(src, out, size, k),
    }
}

/// [`blur_rows`]'s loop. Always inlined, for the length of `k` at each
/// call to reach it.
#[inline(always)]
fn blur_rows_with(src: &[f32], out: &mut [f32], size: usize, k: &[f32]) {
    let half = k.len() / 2;
    for (row, orow) in src.chunks_exact(size).zip(out.chunks_exact_mut(size)) {
        let clamped = |x: usize| {
            let mut acc = 0.0;
            for (i, &kv) in k.iter().enumerate() {
                let sx = (x + i).saturating_sub(half).min(size - 1);
                acc += kv * row[sx];
            }
            acc
        };
        let lo = half.min(size);
        let hi = size.saturating_sub(half).max(lo);
        for (x, o) in orow.iter_mut().enumerate().take(lo) {
            *o = clamped(x);
        }
        for (o, win) in orow[lo..hi].iter_mut().zip(row.windows(k.len())) {
            *o = k.iter().zip(win).map(|(a, b)| a * b).sum();
        }
        for (x, o) in orow.iter_mut().enumerate().skip(hi) {
            *o = clamped(x);
        }
    }
}

/// The other pass, down the columns: each output row is a weighted sum
/// of whole source rows. [`kernel`]'s widths take
/// [`blur_columns_of`], a merge's others one pass over the row a tap.
fn blur_columns(src: &[f32], out: &mut [f32], size: usize, k: &[f32]) {
    if let Some(k) = k.as_array::<3>() {
        return blur_columns_of(src, out, size, k);
    }
    if let Some(k) = k.as_array::<5>() {
        return blur_columns_of(src, out, size, k);
    }
    if let Some(k) = k.as_array::<7>() {
        return blur_columns_of(src, out, size, k);
    }
    if let Some(k) = k.as_array::<9>() {
        return blur_columns_of(src, out, size, k);
    }
    if let Some(k) = k.as_array::<13>() {
        return blur_columns_of(src, out, size, k);
    }
    let half = k.len() / 2;
    for (y, orow) in out.chunks_exact_mut(size).enumerate() {
        orow.fill(0.0);
        for (i, &kv) in k.iter().enumerate() {
            let sy = (y + i).saturating_sub(half).min(size - 1);
            let srow = &src[sy * size..(sy + 1) * size];
            for (o, s) in orow.iter_mut().zip(srow) {
                *o += kv * s;
            }
        }
    }
}

/// [`blur_columns`] for `K` taps: one pass over the output row, each
/// pixel's taps added in the same order from the same zero.
fn blur_columns_of<const K: usize>(src: &[f32], out: &mut [f32], size: usize, k: &[f32; K]) {
    for (y, orow) in out.chunks_exact_mut(size).enumerate() {
        let taps: [&[f32]; K] = std::array::from_fn(|i| {
            let sy = (y + i).saturating_sub(K / 2).min(size - 1);
            &src[sy * size..][..size]
        });
        for (x, o) in orow.iter_mut().enumerate() {
            let mut acc = 0.0;
            for (kv, srow) in k.iter().zip(&taps) {
                acc += kv * srow[x];
            }
            *o = acc;
        }
    }
}

#[cfg(test)]
mod tests;
