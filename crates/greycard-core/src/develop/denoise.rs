//! Profiled noise reduction: wavelet shrinkage in a variance-stabilized
//! space, from a noise model.
//!
//! Ported from darktable's `src/iop/denoiseprofile.c` and
//! `src/common/eaw.c` (copyright 2012-2024 darktable developers, the
//! wavelet path by Johannes Hanika and the profiled transform work by
//! Rawfiner; GPL-3.0-or-later), the "wavelets auto" mode in its Y0U0V0
//! color mode. The transform, the à trous wavelet with its edge guard,
//! the per-band BayesShrink threshold with its empirical constants, and
//! the scale count are theirs. The buffer layout, the threading and the
//! local variance measurement are ours, and two things are simplified,
//! below.
//!
//! The idea: with the model `var = a x + b` per channel, the generalized
//! Anscombe transform `2 sqrt(x/a + 3/8 + b/a^2)` turns every channel into
//! one whose noise has standard deviation 1 everywhere. In that space the
//! image is rotated into a luma and two chroma channels, decomposed with
//! an undecimated 5-tap B3 spline wavelet into detail bands, each band
//! soft-thresholded by a BayesShrink rule from the band's measured
//! variance and the known noise variance at that scale, summed back, and
//! rotated and transformed back with a closed-form unbiased inverse
//! (Mäkitalo and Foi).
//!
//! **Departures.** darktable uses one profile, the green channel's, for
//! all three channels and adapts it with the white balance coefficients,
//! which is why its luma/chroma matrix is white-balance-adaptive and why
//! its thresholds carry empirical multipliers (a 2.5 on the assumed
//! noise, an 8 on the shrink, tuned against that matrix). greycard has a
//! model per channel, so the transform is applied per channel and the
//! rotation is the plain orthonormal Y0U0V0 of Lebrun, Colom and Morel:
//! noise stays white with unit variance in every channel, exactly, and
//! the threshold is the textbook BayesShrink, the band's noise variance
//! (computed from the kernel, not approximated) over the band's signal
//! deviation, times [`DenoiseOptions::strength`], set on the benchmark
//! and, by default, following the measured noise. darktable's newer transform with its "preserve
//! shadows" exponent and "bias correction" sliders is not ported either:
//! the classic transform with the unbiased inverse has no knobs and no
//! bias to correct.

use rayon::prelude::*;

use super::cpu::CpuCopy;
use super::noise::NoiseModel;
use crate::error::{Error, Result};

/// How hard to denoise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DenoiseOptions {
    /// Wavelet shrinkage or non-local means.
    pub method: DenoiseMethod,
    /// Multiplier on the BayesShrink thresholds: 1.0 is the textbook
    /// rule, more smooths more. For non-local means it divides the
    /// patch dissimilarity instead, to the same effect.
    pub strength: Strength,
    /// Further multiplier on the two chrominance channels' thresholds.
    /// Color noise has no fine detail worth keeping, so it can be
    /// shrunk harder than luminance without softening the picture.
    pub chroma: f32,
    /// Settings for the non-local means method.
    pub nlm: super::nlm::NlmOptions,
    /// For the hybrid: the first wavelet scale shrunk after the means.
    pub hybrid_from: usize,
    /// The share of the model's variance a pixel keeps after the
    /// demosaic, per channel ([`kept_variance`]): a fact of the frame,
    /// not a setting, which the develop fills in for the demosaic it
    /// ran. 1 where nothing averaged the samples (a monochrome sensor,
    /// a demosaiced file), and the default.
    pub kept: [f32; 3],
}

impl Default for DenoiseOptions {
    fn default() -> Self {
        Self {
            method: DenoiseMethod::Hybrid,
            strength: Strength::Auto,
            chroma: DEFAULT_CHROMA,
            nlm: super::nlm::NlmOptions::default(),
            hybrid_from: DEFAULT_HYBRID_FROM,
            kept: [1.0; 3],
        }
    }
}

impl DenoiseOptions {
    /// These options for a frame whose pixels keep `kept` of the
    /// model's variance.
    pub fn with_kept(self, kept: [f32; 3]) -> Self {
        Self { kept, ..self }
    }
}

/// Which denoiser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DenoiseMethod {
    /// À trous wavelets with locally adaptive BayesShrink, this module.
    Wavelets,
    /// Non-local means, [`super::nlm`].
    Nlm,
    /// Non-local means, then the wavelets from
    /// [`DenoiseOptions::hybrid_from`] up: the means for the fine grain
    /// and the specks, the wavelets for the coarse mottling a small
    /// search window cannot see. The default: best on the benchmark
    /// from moderate noise up and by eye at every ISO (notes §13r).
    #[default]
    Hybrid,
}

impl DenoiseMethod {
    pub const ALL: [DenoiseMethod; 3] = [
        DenoiseMethod::Wavelets,
        DenoiseMethod::Nlm,
        DenoiseMethod::Hybrid,
    ];

    pub fn name(self) -> &'static str {
        match self {
            DenoiseMethod::Wavelets => "wavelets",
            DenoiseMethod::Nlm => "nlm",
            DenoiseMethod::Hybrid => "hybrid",
        }
    }
}

impl std::str::FromStr for DenoiseMethod {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|m| m.name() == s)
            .ok_or_else(|| format!("{s}: want wavelets, nlm or hybrid"))
    }
}

/// The threshold multiplier, chosen or left to the noise.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Strength {
    /// From the model's noise at mid grey: [`STRENGTH_LOW`] up to a
    /// sigma of [`SIGMA_LOW`], [`STRENGTH_HIGH`] from [`SIGMA_HIGH`],
    /// a straight line between. The bench put the optimum at 1.5 for
    /// noise 0.01 and at 2.5 for 0.05, with a tie at 0.03 (notes §13n).
    #[default]
    Auto,
    Fixed(f32),
}

impl Strength {
    /// The multiplier for a model.
    pub fn resolve(self, model: &NoiseModel) -> f32 {
        match self {
            Strength::Fixed(s) => s,
            Strength::Auto => {
                let sigma = model.sigma(1, super::noise::MID_GREY);
                let t = ((sigma - SIGMA_LOW) / (SIGMA_HIGH - SIGMA_LOW)).clamp(0.0, 1.0);
                STRENGTH_LOW + (STRENGTH_HIGH - STRENGTH_LOW) * t
            }
        }
    }
}

impl std::str::FromStr for Strength {
    type Err = String;

    /// `auto` or a number.
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        if s.eq_ignore_ascii_case("auto") {
            return Ok(Strength::Auto);
        }
        s.parse::<f32>()
            .map(Strength::Fixed)
            .map_err(|_| format!("{s}: want auto or a number"))
    }
}

/// What the denoise did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DenoiseStats {
    pub method: DenoiseMethod,
    /// Wavelet scales processed; 0 when the model was silent, the
    /// image too small, or the method not wavelets.
    pub scales: usize,
    /// The wavelets' strength; the means' is in `nlm`.
    pub strength: f32,
    /// What non-local means did, when it ran.
    pub nlm: Option<super::nlm::NlmStats>,
}

/// The most wavelet scales darktable processes.
pub(crate) const MAX_BANDS: usize = 7;

/// The strength the benchmark chose for quiet frames (notes §13g, §13l).
pub const STRENGTH_LOW: f32 = 1.5;
/// The strength the benchmark chose for very noisy frames (notes §13n).
pub const STRENGTH_HIGH: f32 = 2.5;
/// Green-channel sigma at mid grey up to which [`STRENGTH_LOW`] applies.
pub const SIGMA_LOW: f32 = 0.03;
/// Green-channel sigma at mid grey from which [`STRENGTH_HIGH`] applies.
pub const SIGMA_HIGH: f32 = 0.05;
/// The chrominance multiplier the benchmark chose (notes §13k).
pub const DEFAULT_CHROMA: f32 = 2.0;
/// The hybrid's first shrunk wavelet scale (notes §13r).
pub const DEFAULT_HYBRID_FROM: usize = 2;

const FILTER: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];

/// The variance of unit white noise in each detail band: the squared
/// norm of the difference between consecutive à trous smoothing
/// kernels, which are separable products of the dilated 5-tap filter.
pub(crate) fn band_variances() -> [f32; MAX_BANDS] {
    // 1D kernel after s levels, centered in a buffer wide enough for all.
    let span = 2 * (2usize << MAX_BANDS);
    let center = span / 2;
    let mut prev = vec![0.0f64; 2 * span + 1];
    prev[center] = 1.0;
    let mut out = [0.0f32; MAX_BANDS];
    for (s, v) in out.iter_mut().enumerate() {
        let mult = 1usize << s;
        let mut next = vec![0.0f64; prev.len()];
        for (i, &p) in prev.iter().enumerate() {
            if p == 0.0 {
                continue;
            }
            for (t, &f) in FILTER.iter().enumerate() {
                let j = i as isize + mult as isize * (t as isize - 2);
                if j >= 0 && (j as usize) < next.len() {
                    next[j as usize] += p * f as f64;
                }
            }
        }
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let (pp, pn, nn) = (dot(&prev, &prev), dot(&prev, &next), dot(&next, &next));
        *v = (pp * pp - 2.0 * pn * pn + nn * nn) as f32;
        prev = next;
    }
    out
}

/// What a denoise of a frame runs, resolved from its size, its noise
/// and the options before a pixel is read: the CPU's run below takes
/// its settings from here, and so does a device's, so the two cannot
/// drift apart.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// What the run reports.
    pub stats: DenoiseStats,
    /// Each channel's transform into the stabilized space and back; none
    /// where nothing runs and the picture is left as it is. With
    /// neither the means nor the wavelets the picture still goes through
    /// it both ways, as the reference does.
    pub vst: Option<[Vst; 3]>,
    /// The green noise at mid grey the means' automatic settings follow,
    /// with a silent channel's floor.
    pub sigma: f32,
    /// The non-local means on the three channels, first.
    pub means: Option<super::nlm::Kernel>,
    /// The wavelets on luma and the two chromas, after.
    pub wavelets: Option<Wavelets>,
}

/// The wavelets' part of a [`Plan`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wavelets {
    pub scales: usize,
    /// The BayesShrink multiplier of luma and of the two chromas.
    pub gain: [f32; 3],
    /// The first scale shrunk; the means cleaned the ones below.
    pub first_scale: usize,
    /// What the means leave in each band, as a fraction of white noise.
    pub band_left: [f32; MAX_BANDS],
}

impl Wavelets {
    /// Scale `scale`'s shrink.
    pub fn band(&self, scale: usize) -> Band<3> {
        band(scale, self.gain, self.first_scale, &self.band_left)
    }
}

/// One scale's shrink: its gain a plane (zero below the first scale
/// shrunk, where the detail passes as it is), the band's noise variance
/// after the means, and the floor of what a tile's variance must clear
/// to count as signal. The edge guard of the scale's blur reads
/// `noise` too.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band<const C: usize> {
    pub gain: [f32; C],
    pub noise: f32,
    pub floor: f32,
}

/// Scale `scale` of a chain at `gain` from `first_scale` up, against
/// `band_left` of the white noise.
pub fn band<const C: usize>(
    scale: usize,
    gain: [f32; C],
    first_scale: usize,
    band_left: &[f32; MAX_BANDS],
) -> Band<C> {
    // Scales the means already cleaned pass through unshrunk, and the
    // others are shrunk against the noise the means left.
    let gain = if scale < first_scale { [0.0; C] } else { gain };
    let noise = band_variances()[scale] * band_left[scale];
    // BayesShrink per channel and per place: threshold = noise variance
    // over the signal's standard deviation, the latter from the band's
    // variance around here less the noise's. A tile of pure noise
    // measures the noise variance give or take sqrt(2/N) of it; only
    // what clears that margin counts as signal, so flat areas get an
    // infinite threshold rather than one drawn from the estimate's own
    // scatter.
    let floor = noise * (1.0 + 2.0 * (2.0 / Tiles::SAMPLES as f32).sqrt());
    Band { gain, noise, floor }
}

/// The variance grids' tile, in coefficients at every scale.
pub const VARIANCE_TILE: usize = Tiles::TILE;

/// The edge guard's floor, [`FLOOR`], for a device's blur.
pub const GUARD_FLOOR: f32 = FLOOR;

impl Plan {
    /// The plan for interleaved RGB `width` by `height` whose noise is
    /// `model`, as [`denoise_profiled`] runs it.
    pub fn new(width: usize, height: usize, model: &NoiseModel, options: &DenoiseOptions) -> Self {
        // Each method has its own automatic ramp (§13n, §13r).
        let strength = match (options.method, options.strength) {
            (DenoiseMethod::Nlm | DenoiseMethod::Hybrid, Strength::Auto) => {
                super::nlm::auto_strength(model.sigma(1, super::noise::MID_GREY))
            }
            (_, strength) => strength.resolve(model),
        };
        let nothing = DenoiseStats {
            method: options.method,
            scales: 0,
            strength,
            nlm: None,
        };
        let none = Self {
            stats: nothing,
            vst: None,
            sigma: 0.0,
            means: None,
            wavelets: None,
        };
        if strength <= 0.0 || strength.is_nan() || model.is_silent() {
            return none;
        }
        // A channel with no noise of its own still has to go through
        // the transform; give it a floor so the transform is finite.
        let mut model = *model;
        for c in 0..3 {
            if model.sigma(c, super::noise::MID_GREY) < super::noise::SILENT_SIGMA {
                model.b[c] = super::noise::SILENT_SIGMA * super::noise::SILENT_SIGMA;
            }
        }
        let sigma = model.sigma(1, super::noise::MID_GREY);
        let scales = scale_count(width, height);
        let room = scales > 0 && width >= 2 << (scales - 1) && height >= 2 << (scales - 1);
        let vst = Some(std::array::from_fn(|c| {
            Vst::demosaiced(model.a[c], model.b[c], options.kept[c])
        }));
        let mut first_scale = 0;
        let mut band_left = [1.0f32; MAX_BANDS];
        let mut means = None;
        if options.method != DenoiseMethod::Wavelets {
            let kernel = super::nlm::Kernel::new::<3>(sigma, strength, &options.nlm);
            if options.method == DenoiseMethod::Nlm || !room {
                return Self {
                    stats: DenoiseStats {
                        nlm: Some(kernel.stats),
                        ..nothing
                    },
                    vst,
                    sigma,
                    means: Some(kernel),
                    wavelets: None,
                };
            }
            band_left =
                super::nlm::residual_band_ratios::<3>(&kernel.stats, options.nlm.search_radius);
            first_scale = options.hybrid_from;
            means = Some(kernel);
        } else if !room {
            return Self { vst, sigma, ..none };
        }
        // The hybrid's wavelet strength is the wavelets' own ramp; the
        // strength given applies to the means.
        let strength = match options.method {
            DenoiseMethod::Hybrid => Strength::Auto.resolve(&model),
            _ => strength,
        };
        let chroma = strength * options.chroma.max(0.0);
        Self {
            stats: DenoiseStats {
                scales,
                strength,
                nlm: means.as_ref().map(|k: &super::nlm::Kernel| k.stats),
                ..nothing
            },
            vst,
            sigma,
            means,
            wavelets: Some(Wavelets {
                scales,
                gain: [strength, chroma, chroma],
                first_scale,
                band_left,
            }),
        }
    }
}

/// Denoise interleaved RGB in place. `model` is the noise of `rgb` as it
/// is (after white balance, so see [`NoiseModel::after_gains`]).
///
/// Two passes. The first measures each band's local variance on a
/// decimated pyramid ([`variance_grids`]); the second runs the à trous
/// chain over three planes, luma and the two chromas, a band of rows at
/// a time, and collects the shrunk detail in the caller's buffer. The
/// planes are the one other frame this allocates. What runs is the
/// frame's [`Plan`].
pub fn denoise_profiled(
    rgb: &mut [f32],
    width: usize,
    height: usize,
    model: &NoiseModel,
    options: &DenoiseOptions,
) -> Result<DenoiseStats> {
    if rgb.len() != width * height * 3 {
        return Err(Error::Unsupported(
            "denoise: RGB buffer size mismatch".into(),
        ));
    }
    let plan = Plan::new(width, height, model, options);
    let Some(vst) = plan.vst else {
        return Ok(plan.stats);
    };
    let clock = std::time::Instant::now();
    let mut mark = clock;
    let mut lap = |what: &str| {
        let now = std::time::Instant::now();
        log::debug!("denoise: {what} {:.0} ms", (now - mark).as_secs_f64() * 1e3);
        mark = now;
    };

    // Into the stabilized space once, for both the means and the
    // wavelets, and out once at the end: a second pass through the
    // unbiased inverse shifts every level by a fraction of the noise
    // (notes §13u).
    rgb.par_chunks_mut(3).for_each(|px| {
        for c in 0..3 {
            px[c] = vst[c].forward(px[c]);
        }
    });
    let unstabilize = |rgb: &mut [f32]| {
        rgb.par_chunks_mut(3).for_each(|px| {
            for c in 0..3 {
                px[c] = vst[c].inverse(px[c]);
            }
        });
    };

    lap("forward transform");
    if let Some(means) = &plan.means {
        super::nlm::denoise_stabilized::<3>(
            rgb,
            width,
            height,
            plan.sigma,
            means.stats.strength,
            &options.nlm,
        );
        lap("non-local means");
    }
    let Some(wavelets) = plan.wavelets else {
        unstabilize(rgb);
        return Ok(plan.stats);
    };

    let n = width * height;

    // The chain runs on three planes rather than the interleaved
    // triples, so a tap of the blur is a loop over contiguous floats.
    // The rotation to luma and chroma reads the caller's buffer into
    // them, and from then on that buffer is the accumulator for the
    // shrunk detail; the answer goes back into it at the end.
    let mut planes = vec![0.0f32; 3 * n];
    to_planes(rgb, &mut planes);
    lap("rotation to luma and chroma");
    let acc = rgb;
    wavelet_chain(
        &mut planes,
        acc,
        (width, height, wavelets.scales),
        wavelets.gain,
        wavelets.first_scale,
        &wavelets.band_left,
        &mut lap,
    );

    // Residue plus detail, then rotated back and unstabilized into the
    // caller's buffer. Two passes: the detail lives in that buffer as
    // planes, and its interleaved rows land on planar rows not yet read.
    planes
        .par_chunks_mut(CHUNK)
        .zip(acc.par_chunks(CHUNK))
        .for_each(|(p, a)| {
            for (p, a) in p.iter_mut().zip(a) {
                *p += *a;
            }
        });
    from_planes(&planes, acc, &vst);
    lap("sum, rotation back and inverse transform");
    log::debug!(
        "denoise: {:.0} ms in all",
        clock.elapsed().as_secs_f64() * 1e3
    );
    Ok(plan.stats)
}

/// Denoise a developed picture in place: interleaved RGB through
/// [`denoise_profiled`], or, for a monochrome frame (`monochrome`), its
/// one plane, held in three equal channels, through [`denoise_plane`]
/// and copied back to the three. The plane is worked in `rgb` itself:
/// its first third holds the plane and the second the wavelets' sums,
/// so a monochrome frame takes no more memory than the means' answer.
pub fn denoise_picture(
    rgb: &mut [f32],
    width: usize,
    height: usize,
    model: &NoiseModel,
    options: &DenoiseOptions,
    monochrome: bool,
) -> Result<DenoiseStats> {
    if !monochrome {
        return denoise_profiled(rgb, width, height, model, options);
    }
    let n = width * height;
    if rgb.len() != n * 3 {
        return Err(Error::Unsupported(
            "denoise: RGB buffer size mismatch".into(),
        ));
    }
    // The green of each pixel to the front, in order: pixel `i` comes
    // from `3i + 1`, which no earlier step has written.
    for i in 0..n {
        rgb[i] = rgb[3 * i + 1];
    }
    let (plane, rest) = rgb.split_at_mut(n);
    let stats = denoise_plane_with(plane, &mut rest[..n], width, height, model, options)?;
    // And back to three, from the end: pixel `i` goes to `3i..3i + 3`,
    // which no later step reads.
    for i in (0..n).rev() {
        let v = rgb[i];
        rgb[3 * i..3 * i + 3].fill(v);
    }
    Ok(stats)
}

/// Denoise a rendered picture (a JPEG, a TIFF) in place: interleaved
/// linear RGB through [`denoise_profiled`], its noise measured on the
/// picture itself ([`super::noise::rendered_noise`]). A picture with no
/// noise to measure is left as it is. What lies below zero, a color
/// outside the working space, is held out and put back
/// ([`take_below_zero`]).
pub fn denoise_rendered(
    rgb: &mut [f32],
    width: usize,
    height: usize,
    options: &DenoiseOptions,
) -> Result<DenoiseStats> {
    if rgb.len() != width * height * 3 {
        return Err(Error::Unsupported(
            "denoise: RGB buffer size mismatch".into(),
        ));
    }
    let (model, kept) = super::noise::rendered_noise(rgb, width, height);
    let below = take_below_zero(rgb);
    let options = options.with_kept([kept; 3]);
    let stats = denoise_profiled(rgb, width, height, &model, &options);
    put_below_zero(rgb, &below);
    stats
}

/// The samples of `rgb` below zero, by place, each left at zero. A
/// raw's camera RGB has none, but a rendered picture's color outside
/// the working space does, and [`Vst`] does not come back from far
/// below zero: such a sample would come out bright.
pub fn take_below_zero(rgb: &mut [f32]) -> Vec<(usize, f32)> {
    rgb.par_iter_mut()
        .enumerate()
        .filter_map(|(i, v)| (*v < 0.0).then(|| (i, std::mem::take(v))))
        .collect()
}

/// What [`take_below_zero`] took, added back.
pub fn put_below_zero(rgb: &mut [f32], below: &[(usize, f32)]) {
    for &(i, v) in below {
        rgb[i] += v;
    }
}

/// The à trous chain over `C` stabilized planes (luma and the two
/// chromas of a color picture, or a monochrome one's single plane):
/// each scale's detail soft-thresholded by BayesShrink at `gain` a
/// plane, from `first_scale` up (the means cleaned the scales below),
/// against the noise `band_left` says is left in each band, and
/// collected in `acc`, which it zeroes first. The planes are left the
/// residue.
fn wavelet_chain<const C: usize>(
    planes: &mut [f32],
    acc: &mut [f32],
    (width, height, scales): (usize, usize, usize),
    gain: [f32; C],
    first_scale: usize,
    band_left: &[f32; MAX_BANDS],
    lap: &mut dyn FnMut(&str),
) {
    let grids = variance_grids::<C>(planes, width, height, scales);
    lap("variance grids");
    acc.par_chunks_mut(CHUNK).for_each(|c| c.fill(0.0));
    let mut bands = Bands::new(width, height, scales, C);
    lap("accumulator and band buffers");
    for (scale, grid) in grids.iter().enumerate().take(scales) {
        let Band { gain, noise, floor } = band(scale, gain, first_scale, band_left);
        let shrink = Shrink {
            grid,
            noise_floor: floor,
            gain,
            sb2: noise,
        };
        atrous_level(
            planes,
            acc,
            (width, height),
            scale,
            noise,
            &shrink,
            &mut bands,
        );
        lap(&format!("scale {scale}"));
    }
}

/// Denoise one plane in place: a monochrome sensor's, its photosites
/// one channel with `model`'s first line for their noise. The same
/// methods as [`denoise_profiled`], each made for one channel:
///
/// - the transform and its unbiased inverse are the plane's own, at
///   its true noise;
/// - the means compare patches of the one channel, over a patch of
///   about three times the pixels ([`plane_patch_radius`]), so the
///   dissimilarity rests on as many independent differences as a color
///   frame's three channels give it;
/// - the hybrid's wavelets shrink against what the one-channel means
///   leave in each band, measured as they ran;
/// - the wavelets shrink the plane as the luma it is, at unit noise.
pub fn denoise_plane(
    plane: &mut [f32],
    width: usize,
    height: usize,
    model: &NoiseModel,
    options: &DenoiseOptions,
) -> Result<DenoiseStats> {
    let mut acc = vec![0.0f32; plane.len()];
    denoise_plane_with(plane, &mut acc, width, height, model, options)
}

/// [`denoise_plane`] with the wavelets' sums in `acc`, the plane's size.
fn denoise_plane_with(
    plane: &mut [f32],
    acc: &mut [f32],
    width: usize,
    height: usize,
    model: &NoiseModel,
    options: &DenoiseOptions,
) -> Result<DenoiseStats> {
    if plane.len() != width * height || acc.len() != plane.len() {
        return Err(Error::Unsupported("denoise: plane size mismatch".into()));
    }
    let model = NoiseModel {
        a: [model.a[0]; 3],
        b: [model.b[0]; 3],
    };
    let strength = match (options.method, options.strength) {
        (DenoiseMethod::Nlm | DenoiseMethod::Hybrid, Strength::Auto) => {
            super::nlm::auto_strength(model.sigma(0, super::noise::MID_GREY))
        }
        (_, strength) => strength.resolve(&model),
    };
    let nothing = DenoiseStats {
        method: options.method,
        scales: 0,
        strength,
        nlm: None,
    };
    if strength <= 0.0 || strength.is_nan() || model.is_silent() {
        return Ok(nothing);
    }
    let scales = scale_count(width, height);
    let room = scales > 0 && width >= 2 << (scales - 1) && height >= 2 << (scales - 1);
    let vst = Vst::new(model.a[0], model.b[0]);
    let mut lap = |what: &str| log::debug!("denoise, one plane: {what}");
    plane.par_iter_mut().for_each(|v| *v = vst.forward(*v));
    let unstabilize = |plane: &mut [f32]| plane.par_iter_mut().for_each(|v| *v = vst.inverse(*v));

    let mut nlm_stats = None;
    let mut first_scale = 0;
    let mut band_left = [1.0f32; MAX_BANDS];
    if options.method != DenoiseMethod::Wavelets {
        let radius = options.nlm.patch_radius.unwrap_or_else(|| {
            super::nlm::auto_patch_radius(model.sigma(0, super::noise::MID_GREY))
        });
        let nlm = super::nlm::NlmOptions {
            patch_radius: Some(plane_patch_radius(radius)),
            ..options.nlm
        };
        let stats = super::nlm::denoise_stabilized::<1>(
            plane,
            width,
            height,
            model.sigma(0, super::noise::MID_GREY),
            strength,
            &nlm,
        );
        lap("non-local means");
        if options.method == DenoiseMethod::Nlm || !room {
            unstabilize(plane);
            return Ok(DenoiseStats {
                nlm: Some(stats),
                ..nothing
            });
        }
        band_left = super::nlm::residual_band_ratios::<1>(&stats, nlm.search_radius);
        nlm_stats = Some(stats);
        first_scale = options.hybrid_from;
    } else if !room {
        unstabilize(plane);
        return Ok(nothing);
    }
    let strength = match options.method {
        DenoiseMethod::Hybrid => Strength::Auto.resolve(&model),
        _ => strength,
    };
    wavelet_chain::<1>(
        plane,
        acc,
        (width, height, scales),
        [strength],
        first_scale,
        &band_left,
        &mut lap,
    );
    plane
        .par_iter_mut()
        .zip(acc.par_iter())
        .for_each(|(v, a)| *v = vst.inverse(*v + a));
    Ok(DenoiseStats {
        scales,
        nlm: nlm_stats,
        strength,
        ..nothing
    })
}

/// The patch radius the means take on one plane for `radius` on three
/// channels: the square nearest three times its pixels (3x3 to 5x5,
/// 5x5 to 9x9), no larger than the means allow.
pub fn plane_patch_radius(radius: usize) -> usize {
    let side = (2 * radius + 1) as f32 * 3f32.sqrt();
    (((side - 1.0) / 2.0).round() as usize).min(super::nlm::MAX_PATCH)
}

/// darktable's scale count: as many as fit a filter a fifth of the
/// image's larger side, at most [`MAX_BANDS`].
fn scale_count(width: usize, height: usize) -> usize {
    let largest = (2 * (2u32 << (MAX_BANDS - 1)) + 1) as f32;
    let supp0 = largest.min(width.max(height) as f32 * 0.2);
    let i0 = ((supp0 - 1.0) * 0.5).log2();
    (0..MAX_BANDS)
        .take_while(|&s| 1.0 - (s as f32 + 0.5) / i0 >= 0.0)
        .count()
}

/// One channel's transform, arranged so a model with `a` near or at zero
/// (read noise only) stays finite in single precision.
///
/// The generalized Anscombe transform is `2 sqrt(x/a + 3/8 + b/a^2)`;
/// shifted to be zero at `x = 0` and multiplied through by `a` it is
/// `2x / (sqrt(a x + s0^2) + s0)` with `s0 = sqrt(3a^2/8 + b)`, which is
/// `x / sqrt(b)` when `a` is zero. The shift changes nothing the
/// wavelets see.
///
/// Public because the learned denoiser (in `greycard-ai`) sees and
/// predicts values in this space, with the same closed forms.
///
/// **After a demosaic.** A demosaiced pixel is mostly made of its
/// neighbors, so it keeps only a share `k` of the model's variance
/// ([`kept_variance`]): 0.5 to 0.65 on a Bayer frame's flat areas.
/// Its transform is then the one for the model times `k`, scaled by
/// `sqrt k` so the denoisers see the same values as before, which
/// comes to the same form with `s0 = sqrt(3 k a^2 / 8 + b)`; and its
/// unbiased inverse is that model's, which corrects for `k` of the
/// noise ([`Vst::inverse`]). Correcting for all of it, as the plain
/// transform does, lifts every level, the shadows most: at a sigma of
/// 0.05 at mid grey, 1% there and a fifth at a level of 0.01.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vst {
    a: f32,
    s0: f32,
    /// The share of the model's variance the sample kept.
    k: f32,
}

/// How near the unbiased inverse's pole, `a d + 2 s0` as a share of
/// `a`, it gives way to the algebraic inverse ([`Vst::inverse`]): a
/// stop against an infinity or a NaN, not against the large values
/// just past it. The shader's `POLE_REACH`.
pub const POLE_REACH: f32 = 1.0 / 1024.0;

impl Vst {
    pub fn new(a: f32, b: f32) -> Self {
        Self::demosaiced(a, b, 1.0)
    }

    /// The transform for samples that kept `k` of the model's variance
    /// (the struct's notes); [`Vst::new`] is `k` at 1, to the bit.
    pub fn demosaiced(a: f32, b: f32, k: f32) -> Self {
        Self {
            a,
            s0: (3.0 / 8.0 * a * a * k + b).sqrt(),
            k,
        }
    }

    /// The shot noise this transform is for.
    pub fn a(&self) -> f32 {
        self.a
    }

    /// `sqrt(3 k a^2 / 8 + b)`, the shift the transform is written with.
    pub fn s0(&self) -> f32 {
        self.s0
    }

    /// The share of the model's variance the samples kept.
    pub fn kept(&self) -> f32 {
        self.k
    }

    /// The model's read noise, `b`, from the shift.
    pub fn b(&self) -> f32 {
        self.s0 * self.s0 - 3.0 / 8.0 * self.a * self.a * self.k
    }

    /// The transform of channel `c` of a model.
    pub fn of(model: &NoiseModel, c: usize) -> Self {
        Self::new(model.a[c], model.b[c])
    }

    #[inline]
    pub fn forward(&self, x: f32) -> f32 {
        2.0 * x / ((self.a * x + self.s0 * self.s0).max(0.0).sqrt() + self.s0)
    }

    /// The algebraic inverse, `a d^2 / 4 + d s0`: exact for a value that
    /// is the transform of a clean signal, which is what a denoiser
    /// trained against transformed clean targets estimates. For the
    /// transform of a noisy sample use [`Vst::inverse`], which takes
    /// the noise's bias out.
    #[inline]
    pub fn inverse_clean(&self, d: f32) -> f32 {
        self.a * d * d / 4.0 + d * self.s0
    }

    /// The closed-form unbiased inverse (Mäkitalo and Foi), in terms of
    /// the shifted value `d`: with `D = d + 2 s0 / a` the inverse is
    /// `a (D^2/4 + c1/D - c2/D^2 + c3/D^3 - 1/8 - b/a^2)`, and `a/D` is
    /// `a^2 / (a d + 2 s0)`, finite for every `a`. For samples that
    /// kept `k` of the variance it is the model-times-`k` inverse of
    /// `d / sqrt k`: the same algebraic part, and the series' terms,
    /// `a/4` and the ones in `r = a/D`, with `k a` for `a` and
    /// `sqrt(k) r` for `r`.
    ///
    /// The series has a pole where `a d + 2 s0` is zero, at
    /// `d = -2 s0 / a`, the transform of `-s0^2 / a`, and means nothing
    /// past it; with `a` and `b` both zero it is `0 / 0`. At or past it
    /// we take the algebraic inverse, which meets the floor of
    /// [`Vst::forward`]'s range there.
    ///
    /// Short of it the series runs away with its cube, and a `D` under
    /// 1e-13 of `a` overflows to an infinity or a NaN. Within
    /// [`POLE_REACH`] of `a` we take the algebraic inverse too, which
    /// stops those. It is a stop and not a cure: just past the reach
    /// the series is still huge (about 8e8 `a` at `a / 1024`, some
    /// hundreds of `a` at `a / 10`), as it always was; reaching further
    /// would change values that are finite, and is a process change.
    /// The develop hands the denoise nothing below zero, whose
    /// transform is at least zero, where `D` is at least `2 s0`, over
    /// `1.2 a` with `b` at or over zero; only a denoised value can come
    /// near.
    #[inline]
    pub fn inverse(&self, d: f32) -> f32 {
        let (a, s0) = (self.a, self.s0);
        let sqrt_3_2 = 1.5f32.sqrt();
        let below = a * d + 2.0 * s0;
        if below <= a * POLE_REACH {
            return self.inverse_clean(d);
        }
        // At `k` 1 both products are exact, so the plain transform's
        // inverse is the same to the bit.
        let r = a / below * self.k.sqrt();
        let ka = self.k * a;
        a * d * d / 4.0
            + d * s0
            + ka / 4.0
            + ka * (0.25 * sqrt_3_2 * r - 11.0 / 8.0 * r * r + 5.0 / 8.0 * sqrt_3_2 * r * r * r)
    }
}

/// The share of the noise model's variance each channel's pixels keep
/// after `method` demosaics a mosaic of `pattern`'s, in flat areas,
/// where a level shift shows ([`Vst`]'s notes): measured once a pattern
/// and method, on a flat field of white noise through the demosaic
/// itself, and kept. Ours, not a port.
///
/// A bilinear demosaic keeps 9/16 of red and blue and 5/8 of green; the
/// default AMaZE with VNG4 in flat areas about 0.64, 0.49 and 0.65 on a
/// Bayer frame; X-Trans's Markesteijn, which builds red and blue from
/// green and their differences, 0.98, 0.79 and 0.97. Bayer's textured
/// areas, which the dual demosaic gives AMaZE,
/// keep more (0.8 to 0.9) and are read as flat here: there the
/// correction is a little more than the noise asks, where a level shift
/// is least seen. A dual demosaic at a fixed threshold (`contrast`) is
/// measured at it: at 0, its detail demosaic everywhere, it keeps what
/// that keeps. Any other `contrast` is read as the noise-led one. A
/// method no mosaic of the pattern takes keeps all.
pub fn kept_variance(
    pattern: &crate::raw::CfaPattern,
    method: super::DemosaicMethod,
    contrast: super::dual::DualContrast,
) -> [f32; 3] {
    use std::sync::Mutex;
    // Only a dual demosaic reads the threshold, and only a fixed one
    // moves the share off the noise-led one's.
    let fixed = match contrast {
        super::dual::DualContrast::Fixed(t) if method.is_dual() => Some(t.to_bits()),
        _ => None,
    };
    type Key = (crate::raw::CfaPattern, super::DemosaicMethod, Option<u32>);
    static KEPT: Mutex<Vec<(Key, [f32; 3])>> = Mutex::new(Vec::new());
    let key = (pattern.clone(), method, fixed);
    if let Some((_, kept)) = KEPT
        .lock()
        .expect("the kept variances")
        .iter()
        .find(|(k, _)| *k == key)
    {
        return *kept;
    }
    let kept = measure_kept(pattern, method, fixed.map(f32::from_bits)).unwrap_or_else(|e| {
        log::debug!("denoise: no kept variance for {}: {e}", method.name());
        [1.0; 3]
    });
    log::debug!("denoise: {} keeps {kept:?} of the variance", method.name());
    let mut cache = KEPT.lock().expect("the kept variances");
    if !cache.iter().any(|(k, _)| *k == key) {
        cache.push((key, kept));
    }
    kept
}

/// [`kept_variance`]'s measurement: a flat mosaic at half scale with
/// white noise of a hundredth, demosaiced, and each channel's variance
/// over the interior by the noise's. The demosaic is near linear on a
/// field this flat, so neither the level nor the noise moves the share.
/// A dual demosaic's threshold is `fixed`, or with none the noise's.
fn measure_kept(
    pattern: &crate::raw::CfaPattern,
    method: super::DemosaicMethod,
    fixed: Option<f32>,
) -> Result<[f32; 3]> {
    const SIDE: usize = 288;
    const MARGIN: usize = 24;
    const LEVEL: f32 = 0.5;
    const SIGMA: f32 = 0.01;
    let cfa: Vec<f32> = super::nlm::unit_noise(SIDE * SIDE, 0x2545_F491_4F6C_DD1D)
        .into_iter()
        .map(|n| LEVEL + SIGMA * n)
        .collect();
    let model = NoiseModel {
        a: [SIGMA * SIGMA / LEVEL; 3],
        b: [0.0; 3],
    };
    let (rgb, _) = super::demosaic_cfa_with(
        &cfa,
        SIDE,
        SIDE,
        pattern,
        method,
        fixed.map_or(
            super::dual::DualContrast::Noise(model),
            super::dual::DualContrast::Fixed,
        ),
    )?;
    let mut sums = [[0.0f64; 2]; 3];
    let mut n = 0.0f64;
    for y in MARGIN..SIDE - MARGIN {
        for x in MARGIN..SIDE - MARGIN {
            for (c, s) in sums.iter_mut().enumerate() {
                let v = ((rgb[(y * SIDE + x) * 3 + c] - LEVEL) / SIGMA) as f64;
                s[0] += v;
                s[1] += v * v;
            }
            n += 1.0;
        }
    }
    Ok(sums.map(|[s, s2]| (s2 / n - (s / n).powi(2)).clamp(0.05, 1.0) as f32))
}

/// Orthonormal luma and two chroma axes: `(r+g+b)/sqrt3`, `(r-b)/sqrt2`,
/// `(r-2g+b)/sqrt6`.
#[inline]
pub(crate) fn to_yuv([r, g, b]: [f32; 3]) -> [f32; 3] {
    [
        (r + g + b) / 3f32.sqrt(),
        (r - b) / 2f32.sqrt(),
        (r - 2.0 * g + b) / 6f32.sqrt(),
    ]
}

#[inline]
pub(crate) fn from_yuv([y, u, v]: [f32; 3]) -> [f32; 3] {
    let (s3, s2, s6) = (3f32.sqrt(), 2f32.sqrt(), 6f32.sqrt());
    [
        y / s3 + u / s2 + v / s6,
        y / s3 - 2.0 * v / s6,
        y / s3 - u / s2 + v / s6,
    ]
}

/// Elements per task of the flat passes over the frame.
const CHUNK: usize = 1 << 16;

/// The rotation into luma and chroma, interleaved `rgb` into the three
/// planes of `planes`.
fn to_planes(rgb: &[f32], planes: &mut [f32]) {
    let n = rgb.len() / 3;
    let (p0, rest) = planes.split_at_mut(n);
    let (p1, p2) = rest.split_at_mut(n);
    p0.par_chunks_mut(CHUNK)
        .zip(p1.par_chunks_mut(CHUNK))
        .zip(p2.par_chunks_mut(CHUNK))
        .zip(rgb.par_chunks(3 * CHUNK))
        .for_each(|(((p0, p1), p2), rgb)| {
            for (i, px) in rgb.as_chunks::<3>().0.iter().enumerate() {
                let [y, u, v] = to_yuv(*px);
                p0[i] = y;
                p1[i] = u;
                p2[i] = v;
            }
        });
}

/// The three planes rotated back and taken out of the stabilized space
/// into interleaved `rgb`.
fn from_planes(planes: &[f32], rgb: &mut [f32], vst: &[Vst; 3]) {
    let n = rgb.len() / 3;
    rgb.par_chunks_mut(3 * CHUNK)
        .zip(planes[..n].par_chunks(CHUNK))
        .zip(planes[n..2 * n].par_chunks(CHUNK))
        .zip(planes[2 * n..].par_chunks(CHUNK))
        .for_each(|(((rgb, p0), p1), p2)| {
            for (i, px) in rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let v = from_yuv([p0[i], p1[i], p2[i]]);
                *px = std::array::from_fn(|c| vst[c].inverse(v[c]));
            }
        });
}

/// The soft threshold of one band, from its local variance grid.
struct Shrink<'a, const C: usize> {
    grid: &'a LocalVariance<C>,
    noise_floor: f32,
    gain: [f32; C],
    sb2: f32,
}

impl<const C: usize> Shrink<'_, C> {
    /// Add the shrunk detail `input - coarse` to `acc`, over a run of
    /// row `y` starting at `x0`: `input`, `coarse` and `acc` are that
    /// run in each plane.
    ///
    /// The grid's vertical interpolation is the row's and is taken
    /// once; its four corner values are a tile column's and are taken
    /// once per column, so the loop over a column's pixels is plain
    /// floats and vectorizes. The interpolation itself is the same
    /// arithmetic per pixel as before, and gives the same bits.
    fn row(
        &self,
        y: usize,
        x0: usize,
        input: [&[f32]; C],
        coarse: [&[f32]; C],
        mut acc: [&mut [f32]; C],
    ) {
        let g = self.grid;
        let n = coarse[0].len();
        let tile = g.tile as f32;
        let fy = ((y as f32 + 0.5) / tile - 0.5).max(0.0);
        let ty = (fy as usize).min(g.tiles_y - 1);
        let ty1 = (ty + 1).min(g.tiles_y - 1);
        let ay = (fy - ty as f32).min(1.0);
        let row0 = &g.values[ty * g.tiles_x..(ty + 1) * g.tiles_x];
        let row1 = &g.values[ty1 * g.tiles_x..(ty1 + 1) * g.tiles_x];
        // Position in tile units, measured from the first tile's
        // center; the tile column it falls in.
        let column = |x: usize| {
            let fx = ((x as f32 + 0.5) / tile - 0.5).max(0.0);
            (fx as usize).min(g.tiles_x - 1)
        };
        let mut i = 0;
        while i < n {
            let tx = column(x0 + i);
            let tx1 = (tx + 1).min(g.tiles_x - 1);
            // The run of the block in this column. Tile widths are even
            // and `x + 0.5` exact, so the column changes exactly where
            // the integer form says, and the last column runs on.
            let end = if tx + 1 == g.tiles_x {
                n
            } else {
                ((tx + 1) * g.tile + g.tile / 2 - x0).min(n)
            };
            debug_assert!(end > i && column(x0 + end - 1) == tx);
            debug_assert!(end == n || column(x0 + end) == tx + 1);
            let (v00, v10, v01, v11) = (row0[tx], row0[tx1], row1[tx], row1[tx1]);
            let txf = tx as f32;
            for (c, a) in acc.iter_mut().enumerate() {
                let (input, coarse, a) = (&input[c][i..end], &coarse[c][i..end], &mut a[i..end]);
                let (v00, v10, v01, v11) = (v00[c], v10[c], v01[c], v11[c]);
                let (gain, sb2, floor) = (self.gain[c], self.sb2, self.noise_floor);
                for (j, a) in a.iter_mut().enumerate() {
                    let fx = ((x0 + i + j) as f32 + 0.5) / tile - 0.5;
                    let ax = (fx.max(0.0) - txf).min(1.0);
                    let top = v00 + (v10 - v00) * ax;
                    let bottom = v01 + (v11 - v01) * ax;
                    let var = top + (bottom - top) * ay;
                    let std_x = (var - floor).max(1e-12).sqrt();
                    let t = gain * sb2 / std_x;
                    let d = input[j] - coarse[j];
                    *a += (d - t).max(0.0) + (d + t).min(0.0);
                }
            }
            i = end;
        }
    }
}

/// Rows per band of the in-place chain. The coarse rows of a band are
/// held back until no later band reads the rows they replace, so this
/// must be at least the blur's reach, `2^(scale+1)` rows.
const BAND_ROWS: usize = 256;

/// Pixels per block of a row in the blur. A block's sums and weights
/// and the five tap rows' stretch of it are what the tap loops stream,
/// and at this size they stay in the first-level cache.
const BLOCK: usize = 512;

/// The coarse rows of the band being blurred and of the band before it,
/// planar, `rows` rows a plane: one pair for every level of the chain.
struct Bands {
    this: Vec<f32>,
    prev: Vec<f32>,
    rows: usize,
}

impl Bands {
    fn new(width: usize, height: usize, scales: usize, planes: usize) -> Self {
        let rows = BAND_ROWS.max(1 << scales).min(height);
        Self {
            this: vec![0.0; planes * rows * width],
            prev: vec![0.0; planes * rows * width],
            rows,
        }
    }
}

/// Per-worker scratch for the blur: a block's stretch of the five tap
/// rows in each plane, its weighted sums, one per plane, and its
/// summed weights.
struct Scratch<const C: usize> {
    /// The tap rows' stretch of the block with the blur's reach either
    /// side, the row's ends repeated past them: `[tap][plane][pixel]`.
    rows: Vec<f32>,
    sum: [Vec<f32>; C],
    wgt: Vec<f32>,
}

impl<const C: usize> Default for Scratch<C> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            sum: std::array::from_fn(|_| Vec::new()),
            wgt: Vec::new(),
        }
    }
}

/// One à trous level in place: `cur` holds the level's input in `C`
/// planes and, on return, its coarse (the 5x5 B3 spline blur at spacing
/// `2^scale`, edge-guarded so that pixels many sigmas apart in color do
/// not mix); the detail `input - coarse`, shrunk, is added to the
/// planes of `acc`.
///
/// The blur of a band of rows reads `reach` rows beyond it, so a row of
/// `cur` may only be replaced once the band after the one it belongs to
/// has been blurred. Each band's coarse goes to a band buffer, and its
/// detail is shrunk into `acc` in the same sweep; after the next band
/// is blurred, the rows nothing later reads are copied into `cur`, from
/// the previous buffer's tail and this one's head.
fn atrous_level<const C: usize>(
    cur: &mut [f32],
    acc: &mut [f32],
    (width, height): (usize, usize),
    scale: usize,
    band_variance: f32,
    shrink: &Shrink<C>,
    bands: &mut Bands,
) {
    let n = width * height;
    let mult = 1usize << scale;
    let reach = 2 * mult;
    let band = BAND_ROWS.max(reach).min(height);
    debug_assert!(band <= bands.rows, "the band buffers fit every level");
    let stride = bands.rows * width;
    // darktable's guard: exp2(-max(0, distance^2 * 0.02 / sigma_band^2 - 9)).
    let inv_sigma2 = 0.02 / band_variance;

    let mut prev_y0 = 0;
    let mut committed = 0;
    let mut y0 = 0;
    let mut blur_time = std::time::Duration::ZERO;
    let mut commit_time = std::time::Duration::ZERO;
    while y0 < height {
        let y1 = (y0 + band).min(height);
        let rows = y1 - y0;
        let t = std::time::Instant::now();
        {
            let cur = &*cur;
            let input: [&[f32]; C] = std::array::from_fn(|c| &cur[c * n..(c + 1) * n]);
            // Row `i` of the band in each plane, of its coarse and of
            // the detail's sums, gathered a row at a time.
            let span = y0 * width..y1 * width;
            let mut coarse = bands
                .this
                .chunks_mut(stride)
                .map(|plane| plane[..rows * width].chunks_mut(width));
            let mut coarse: [_; C] = std::array::from_fn(|_| coarse.next().expect("a plane"));
            let mut sums = acc
                .chunks_mut(n)
                .map(|plane| plane[span.clone()].chunks_mut(width));
            let mut sums: [_; C] = std::array::from_fn(|_| sums.next().expect("a plane"));
            let mut lines: Vec<Line<C>> = (0..rows)
                .map(|_| {
                    (
                        std::array::from_fn(|c| coarse[c].next().expect("a row")),
                        std::array::from_fn(|c| sums[c].next().expect("a row")),
                    )
                })
                .collect();
            lines.par_iter_mut().enumerate().for_each_init(
                Scratch::<C>::default,
                |scratch, (i, line)| {
                    blur_row(
                        input,
                        (width, height),
                        y0 + i,
                        (mult, inv_sigma2),
                        shrink,
                        scratch,
                        line,
                    );
                },
            );
        }
        blur_time += t.elapsed();
        let t = std::time::Instant::now();
        let until = if y1 == height { height } else { y1 - reach };
        let coarse_row = |p: usize, r: usize| -> &[f32] {
            let (buf, base) = if r < y0 {
                (&bands.prev, prev_y0)
            } else {
                (&bands.this, y0)
            };
            &buf[(p * bands.rows + r - base) * width..][..width]
        };
        for (p, plane) in cur.chunks_exact_mut(n).enumerate() {
            plane[committed * width..until * width]
                .par_chunks_mut(width)
                .enumerate()
                .for_each(|(i, row)| row.copy_from_slice(coarse_row(p, committed + i)));
        }
        commit_time += t.elapsed();
        committed = until;
        std::mem::swap(&mut bands.this, &mut bands.prev);
        prev_y0 = y0;
        y0 = y1;
    }
    log::debug!(
        "denoise: scale {scale}: blur and shrink {:.0} ms, commit {:.0} ms",
        blur_time.as_secs_f64() * 1e3,
        commit_time.as_secs_f64() * 1e3
    );
}

/// Row `y` of the guarded blur of `input` at spacing `mult` into `out`,
/// and the detail it leaves, shrunk, into `acc`; `out` and `acc` are
/// the row in each plane. `inv_sigma2` is the level's edge guard.
///
/// The row goes in blocks of [`BLOCK`] pixels. A block's stretch of each
/// of the five tap rows, with the blur's reach either side and the
/// row's ends repeated past them, is copied into the scratch first: one
/// plain copy per stretch, which the memory system streams, where the
/// taps reading the frame directly stalled on fifteen short runs a
/// block from a spacing of four up. Then each of the 25 taps is a loop
/// over the block's contiguous run of every plane, floats in and floats
/// out with no index arithmetic or clamp per pixel, so the vectorizer
/// takes it. The taps come in the order the per-pixel form took them,
/// so the sums are the same to the bit.
/// One row of each plane: its coarse, and its detail's sums.
type Line<'a, const C: usize> = ([&'a mut [f32]; C], [&'a mut [f32]; C]);

fn blur_row<const C: usize>(
    input: [&[f32]; C],
    (width, height): (usize, usize),
    y: usize,
    (mult, inv_sigma2): (usize, f32),
    shrink: &Shrink<C>,
    scratch: &mut Scratch<C>,
    (out, acc): &mut Line<C>,
) {
    let m = mult as isize;
    let reach = 2 * mult;
    let tap_rows: [usize; 5] = std::array::from_fn(|jj| {
        (y as isize + m * (jj as isize - 2)).clamp(0, height as isize - 1) as usize
    });
    // A stretch is the block and the reach either side.
    let ew = BLOCK + 2 * reach;
    scratch.rows.resize(5 * C * ew, 0.0);
    for s in &mut scratch.sum {
        s.resize(BLOCK, 0.0);
    }
    scratch.wgt.resize(BLOCK, 0.0);
    let mut x0 = 0;
    while x0 < width {
        let x1 = (x0 + BLOCK).min(width);
        let n = x1 - x0;
        let len = n + 2 * reach;
        for (jj, &yy) in tap_rows.iter().enumerate() {
            for (c, plane) in input.iter().enumerate() {
                let row = &plane[yy * width..(yy + 1) * width];
                let dst = &mut scratch.rows[(jj * C + c) * ew..][..len];
                // Pixels `x0 - reach .. x1 + reach`, clamped to the row.
                let start = x0 as isize - reach as isize;
                let left = (-start).max(0) as usize;
                let right = (start + len as isize - width as isize).max(0) as usize;
                let middle = len - left - right;
                dst[..left].fill(row[0]);
                let from = (start + left as isize) as usize;
                dst[left..left + middle].copy_from_slice(&row[from..from + middle]);
                dst[left + middle..].fill(row[width - 1]);
            }
        }
        for s in &mut scratch.sum {
            s[..n].fill(0.0);
        }
        scratch.wgt[..n].fill(0.0);
        let stretch = |jj: usize, c: usize, off: isize| -> &[f32] {
            let at = (reach as isize + off) as usize;
            &scratch.rows[(jj * C + c) * ew + at..][..n]
        };
        let p: [&[f32]; C] = std::array::from_fn(|c| stretch(2, c, 0));
        for (jj, fy) in FILTER.iter().enumerate() {
            for (ii, fx) in FILTER.iter().enumerate() {
                let off = m * (ii as isize - 2);
                let q: [&[f32]; C] = std::array::from_fn(|c| stretch(jj, c, off));
                tap(
                    p,
                    q,
                    fy * fx,
                    inv_sigma2,
                    &mut scratch.sum,
                    &mut scratch.wgt,
                );
            }
        }
        for (c, o) in out.iter_mut().enumerate() {
            let o = &mut o[x0..x1];
            let (s, w) = (&scratch.sum[c][..n], &scratch.wgt[..n]);
            for i in 0..n {
                o[i] = s[i] / w[i];
            }
        }
        let coarse: [&[f32]; C] = std::array::from_fn(|c| &out[c][x0..x1]);
        let mut acc = acc.iter_mut();
        shrink.row(
            y,
            x0,
            p,
            coarse,
            std::array::from_fn(|_| &mut acc.next().expect("a plane")[x0..x1]),
        );
        x0 = x1;
    }
}

/// The guard's floor: the exponent past which a tap weighs no less.
///
/// The means' weight bottoms out at `2^-126`, which is right for them,
/// since their weights are never scaled down. Here a tap's weight is
/// the guard times a filter weight as small as `1/256`, and that times
/// the pixel: at the coarse scales, where the band's noise variance is
/// small and the guard is engaged nearly everywhere and far past its
/// floor, those products are subnormal, and subnormal arithmetic is
/// microcode at a hundred cycles an operation. That, and not the
/// memory, was the difference between scale 0 and scale 6: a flat
/// frame, whose guard never engages, ran every scale at the speed of
/// scale 0, and a frame of pure noise ran every scale at twice that.
/// Nor does a select help, since both its sides are computed. So the
/// guard is floored at `2^-60` before the filter weight: against the
/// center tap's own `36/256` a weight that small could change no sum
/// by as much as a last bit, and every value the loop makes is normal.
const FLOOR: f32 = 60.0;

/// One tap of the blur over a block: `p` is the block's run of the
/// center row in each plane, `q` the tap's pixels for it, and `f` the
/// tap's filter weight before the guard.
///
/// Runs the widest copy the processor has ([`CpuCopy`]), as the means'
/// `accumulate` does.
fn tap<const C: usize>(
    p: [&[f32]; C],
    q: [&[f32]; C],
    f: f32,
    inv_sigma2: f32,
    sum: &mut [Vec<f32>; C],
    wgt: &mut [f32],
) {
    tap_on::<C>(CpuCopy::best(), p, q, f, inv_sigma2, sum, wgt);
}

/// [`tap`] by the copy given.
///
/// Out of line so the loop holds no `&mut` into the frame: the sums go
/// to the scratch and the frame is only read (notes §128).
#[inline(never)]
fn tap_on<const C: usize>(
    copy: CpuCopy,
    p: [&[f32]; C],
    q: [&[f32]; C],
    f: f32,
    inv_sigma2: f32,
    sum: &mut [Vec<f32>; C],
    wgt: &mut [f32],
) {
    copy.run(
        #[inline(always)]
        || tap_body::<C>(p, q, f, inv_sigma2, sum, wgt),
    );
}

/// [`tap`] itself, inlined into each copy.
#[inline(always)]
fn tap_body<const C: usize>(
    p: [&[f32]; C],
    q: [&[f32]; C],
    f: f32,
    inv_sigma2: f32,
    sum: &mut [Vec<f32>; C],
    wgt: &mut [f32],
) {
    let k = p[0].len();
    let p: [&[f32]; C] = std::array::from_fn(|c| &p[c][..k]);
    let q: [&[f32]; C] = std::array::from_fn(|c| &q[c][..k]);
    let mut sum = sum.iter_mut();
    let s: [&mut [f32]; C] = std::array::from_fn(|_| &mut sum.next().expect("a plane")[..k]);
    let wg = &mut wgt[..k];
    for i in 0..k {
        // The planes summed in order, as three were.
        let mut dist = sq(p[0][i] - q[0][i]);
        for c in 1..C {
            dist += sq(p[c][i] - q[c][i]);
        }
        let e = (dist * inv_sigma2 - 9.0).min(FLOOR);
        let w = f * super::nlm::weight(e);
        wg[i] += w;
        for c in 0..C {
            s[c][i] += w * q[c][i];
        }
    }
}

#[inline(always)]
fn sq(x: f32) -> f32 {
    x * x
}

/// A detail band's variance around each pixel: the mean square over
/// tiles of [`Self::TILE`] times `2^scale` (the coefficients are
/// correlated over the filter's spacing, so the window grows with it),
/// interpolated bilinearly between tile centers so thresholds do not
/// step at tile edges.
///
/// Measured on the critically sampled coefficients: the band at
/// spacing `2^scale` evaluated every `2^scale` pixels, which is the
/// level of a plain decimated pyramid, so every tile at every scale is
/// [`Self::SAMPLES`] coefficients. The guard is left out of the
/// measurement; it only differs from the plain blur at strong edges,
/// where the variance is large and the threshold small either way.
pub(crate) struct LocalVariance<const C: usize> {
    tiles_x: usize,
    tiles_y: usize,
    tile: usize,
    pub(crate) values: Vec<[f32; C]>,
}

/// The tile constants, which are no plane count's.
type Tiles = LocalVariance<1>;

impl<const C: usize> LocalVariance<C> {
    /// Tile side at scale 0, in pixels; at every scale, in coefficients.
    const TILE: usize = 8;
    /// Coefficients averaged per full tile.
    const SAMPLES: usize = Self::TILE * Self::TILE;
}

/// The local variance of every band, from a decimated pyramid of the
/// `C` planes of `planes`: each level is the previous blurred with
/// the 5-tap filter and taken every other pixel, which is the unguarded
/// à trous chain on the lattice of its scale. Costs a third of one plain
/// blur of the image over all levels, and a quarter of the image in
/// memory.
pub(crate) fn variance_grids<const C: usize>(
    planes: &[f32],
    width: usize,
    height: usize,
    scales: usize,
) -> Vec<LocalVariance<C>> {
    let mut grids = Vec::with_capacity(scales);
    let mut level: Vec<f32> = Vec::new();
    let (mut w, mut h) = (width, height);
    for scale in 0..scales {
        let src = if scale == 0 { planes } else { &level };
        let (grid, next) = pyramid_level::<C>(src, w, h, scale);
        grids.push(grid);
        level = next;
        w = w.div_ceil(2);
        h = h.div_ceil(2);
    }
    grids
}

/// One pyramid level: the tile variances of `src` minus its blur, and
/// the blur decimated by two for the next level, plane by plane.
fn pyramid_level<const C: usize>(
    src: &[f32],
    w: usize,
    h: usize,
    scale: usize,
) -> (LocalVariance<C>, Vec<f32>) {
    let tile = Tiles::TILE;
    let tiles_x = w.div_ceil(tile);
    let tiles_y = h.div_ceil(tile);
    let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
    let mut next = vec![0.0f32; C * nw * nh];
    let mut values = vec![[0.0f32; C]; tiles_x * tiles_y];
    for (c, (plane, next)) in src
        .chunks_exact(w * h)
        .zip(next.chunks_exact_mut(nw * nh))
        .enumerate()
    {
        let sums = pyramid_plane(plane, w, h, next);
        debug_assert_eq!(sums.len(), values.len());
        for (v, s) in values.iter_mut().zip(sums) {
            v[c] = s;
        }
    }
    (
        LocalVariance {
            tiles_x,
            tiles_y,
            tile: tile << scale,
            values,
        },
        next,
    )
}

/// One plane of a pyramid level: the tile variances of `src` minus its
/// blur, and the blur decimated by two into `next`.
fn pyramid_plane(src: &[f32], w: usize, h: usize, next: &mut [f32]) -> Vec<f32> {
    // Rows per task: a multiple of two and of the tile.
    const CHUNK: usize = 8 * Tiles::TILE;
    let tile = Tiles::TILE;
    let tiles_x = w.div_ceil(tile);
    let nw = w.div_ceil(2);
    next.par_chunks_mut(CHUNK / 2 * nw)
        .enumerate()
        .flat_map_iter(|(k, nrows)| {
            let y0 = k * CHUNK;
            let y1 = (y0 + CHUNK).min(h);
            // The rows blurred along x: the chunk's and two beyond it.
            let ha = y0.saturating_sub(2);
            let hb = (y1 + 2).min(h);
            let mut hrows = vec![0.0f32; (hb - ha) * w];
            for (i, hrow) in hrows.chunks_exact_mut(w).enumerate() {
                blur_row_h(&src[(ha + i) * w..(ha + i + 1) * w], hrow);
            }
            let hrow = |y: isize| (y.clamp(0, h as isize - 1) as usize - ha) * w;

            let tile_rows = (y1 - y0).div_ceil(tile);
            let mut sums = vec![0.0f64; tile_rows * tiles_x];
            let mut counts = vec![0u32; tile_rows * tiles_x];
            let mut blur = vec![0.0f32; w];
            for y in y0..y1 {
                let taps: [&[f32]; 5] = std::array::from_fn(|j| {
                    let at = hrow(y as isize + j as isize - 2);
                    &hrows[at..at + w]
                });
                for (x, b) in blur.iter_mut().enumerate() {
                    let mut s = 0.0f32;
                    for (f, tap) in FILTER.iter().zip(taps) {
                        s += f * tap[x];
                    }
                    *b = s;
                }
                let srow = &src[y * w..(y + 1) * w];
                let ty = (y - y0) / tile;
                for tx in 0..tiles_x {
                    let xs = tx * tile..((tx + 1) * tile).min(w);
                    let t = ty * tiles_x + tx;
                    counts[t] += xs.len() as u32;
                    let mut s = sums[t];
                    for (&v, &b) in srow[xs.clone()].iter().zip(&blur[xs]) {
                        let d = v - b;
                        s += (d * d) as f64;
                    }
                    sums[t] = s;
                }
                if y % 2 == 0 {
                    let nrow = &mut nrows[(y - y0) / 2 * nw..][..nw];
                    for (nb, b) in nrow.iter_mut().zip(blur.iter().step_by(2)) {
                        *nb = *b;
                    }
                }
            }
            sums.iter()
                .zip(counts)
                .map(|(s, n)| (s / n as f64) as f32)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// One row blurred along x with the 5-tap filter, edges clamped.
fn blur_row_h(src: &[f32], out: &mut [f32]) {
    let w = src.len();
    let inner = 2..w.saturating_sub(2);
    for (x, o) in out.iter_mut().enumerate() {
        if inner.contains(&x) {
            continue;
        }
        let mut s = 0.0f32;
        for (i, f) in FILTER.iter().enumerate() {
            let xx = (x as isize + i as isize - 2).clamp(0, w as isize - 1) as usize;
            s += f * src[xx];
        }
        *o = s;
    }
    if inner.is_empty() {
        return;
    }
    let n = inner.len();
    let out = &mut out[inner];
    let (s0, s1, s2, s3, s4) = (
        &src[..n],
        &src[1..1 + n],
        &src[2..2 + n],
        &src[3..3 + n],
        &src[4..4 + n],
    );
    for i in 0..n {
        let mut s = 0.0f32;
        s += FILTER[0] * s0[i];
        s += FILTER[1] * s1[i];
        s += FILTER[2] * s2[i];
        s += FILTER[3] * s3[i];
        s += FILTER[4] * s4[i];
        out[i] = s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::noise::tests::Gauss;

    #[test]
    fn clean_inverse_undoes_the_forward_exactly() {
        for (a, b) in [(3e-4, 5e-8), (1e-2, 1e-4), (0.0, 1e-4), (0.05, 0.0)] {
            let vst = Vst::new(a, b);
            for i in 0..=120 {
                let x = i as f32 / 100.0;
                let back = vst.inverse_clean(vst.forward(x));
                assert!((back - x).abs() < 2e-6, "a {a} b {b}: {x} -> {back}");
            }
        }
    }

    /// The unbiased inverse at and past its pole, `a d + 2 s0 = 0`, is
    /// the algebraic one, finite; short of it, the series to the bit.
    /// `b` is chosen so `s0` is exactly 1 and the pole exactly at
    /// `d = -2 / a`, which a value under `-1 / a` is transformed to;
    /// with `a` and `b` both zero the series is `0 / 0` everywhere.
    #[test]
    fn the_unbiased_inverse_has_no_pole() {
        let series = |vst: &Vst, d: f32| {
            let (a, s0) = (vst.a, vst.s0);
            let sqrt_3_2 = 1.5f32.sqrt();
            let r = a / (a * d + 2.0 * s0);
            a * d * d / 4.0
                + d * s0
                + a / 4.0
                + a * (0.25 * sqrt_3_2 * r - 11.0 / 8.0 * r * r + 5.0 / 8.0 * sqrt_3_2 * r * r * r)
        };
        for a in [1.0f32, 0.5, 0.25] {
            let vst = Vst::new(a, 1.0 - 3.0 / 8.0 * a * a);
            assert_eq!(vst.s0, 1.0);
            let pole = -2.0 / a;
            assert_eq!(vst.forward(-1.0 / a), pole);
            assert!(vst.inverse(pole).is_finite(), "a {a}: at the pole");
            assert_eq!(vst.inverse(pole), vst.inverse_clean(pole));
            for i in 0..=400 {
                let d = pole - 4.0 + i as f32 / 40.0;
                let got = vst.inverse(d);
                assert!(got.is_finite(), "a {a}: {d} -> {got}");
                if a * d + 2.0 > 0.0 {
                    assert_eq!(got.to_bits(), series(&vst, d).to_bits(), "a {a}: {d}");
                }
            }
        }
        let silent = Vst::new(0.0, 0.0);
        for d in [-1.0, 0.0, 1.0] {
            assert_eq!(silent.inverse(d), 0.0, "{d}");
        }
    }

    /// A profile as one ships, read noise over zero, and a denoised
    /// value driven down to just short of the pole, `-2 s0 / a`: the
    /// inverse is a number at the floor of the transform's range, dark,
    /// where the series' cube made 4e13.
    #[test]
    fn a_denoised_value_driven_to_the_pole_comes_back_dark() {
        for (a, b) in [(4e-4f32, 2e-5f32), (6e-4, 3e-5), (2e-3, 1e-4)] {
            let vst = Vst::new(a, b);
            let floor = -vst.s0 * vst.s0 / a;
            let pole = -2.0 * vst.s0 / a;
            let mut d = pole;
            let mut tried = 0;
            for _ in 0..4 {
                // A step up, toward zero.
                d = f32::from_bits(d.to_bits() - 1);
                let below = a * d + 2.0 * vst.s0;
                if below <= 0.0 {
                    continue;
                }
                assert!(below <= a * POLE_REACH, "{a} {b}: {below}");
                let got = vst.inverse(d);
                assert!(
                    got.is_finite() && got >= 1.001 * floor && got <= 0.0,
                    "{a} {b}: {d} -> {got} (floor {floor})"
                );
                tried += 1;
            }
            assert!(tried >= 2, "{a} {b}");
        }
    }

    /// Just short of the pole the unbiased inverse is the algebraic
    /// one, a number at the floor of the transform's range, where the
    /// series' cube ran to a billion times `a` and, nearer, to an
    /// infinity: a `D` a ulp over zero at `s0` of one, and a value a
    /// hair over zero under a model whose `s0` is exactly zero.
    #[test]
    fn the_unbiased_inverse_is_finite_just_short_of_its_pole() {
        let vst = Vst::new(1.0, 1.0 - 3.0 / 8.0);
        assert_eq!(vst.s0, 1.0);
        let d = f32::from_bits((-2.0f32).to_bits() - 1);
        assert!(d + 2.0 > 0.0);
        let got = vst.inverse(d);
        assert!((-1.0..=0.0).contains(&got), "{d} -> {got}");
        // A model with no read noise left over the shot noise's bias.
        let vst = Vst::new(0.25, -3.0 / 128.0);
        assert_eq!(vst.s0, 0.0);
        for d in [1e-15f32, 1e-12, 1e-9] {
            let got = vst.inverse(d);
            assert!(got.is_finite() && got.abs() < 1e-6, "{d} -> {got}");
        }
        // Where the transform of a sample at or over zero lands, the
        // series is untouched.
        for (a, b) in [(4e-4f32, 2e-5f32), (1e-2, 0.0), (0.25, -3.0 / 128.0)] {
            let vst = Vst::new(a, b);
            for x in [0.001f32, 0.18, 1.0] {
                let d = vst.forward(x);
                assert!(a * d + 2.0 * vst.s0 > a * POLE_REACH, "{a} {b} {x}");
            }
        }
    }

    #[test]
    fn transform_round_trips_and_rotation_is_orthonormal() {
        for (a, b) in [(2e-4f32, 3e-6f32), (2e-4, 0.0), (0.0, 3e-6), (1e-9, 1e-6)] {
            let vst = Vst::new(a, b);
            for x in [0.001, 0.02, 0.18, 0.7, 1.5] {
                let back = vst.inverse(vst.forward(x));
                // The unbiased inverse of a noiseless value sits a quarter
                // of a Poisson count high, which is a quarter of `a`.
                assert!(
                    (back - x).abs() < 0.3 * a + 1e-6,
                    "{x} -> {back} with a {a} b {b}"
                );
                // Unit noise: the slope is one over the model's sigma.
                let h = 1e-4;
                let slope = (vst.forward(x + h) - vst.forward(x - h)) / (2.0 * h);
                let want = 1.0 / (a * x + 3.0 / 8.0 * a * a + b).sqrt();
                assert!(
                    (slope / want - 1.0).abs() < 0.02,
                    "slope {slope} vs {want} at {x} with a {a} b {b}"
                );
            }
        }
        let v = [0.3, -0.7, 1.1];
        let back = from_yuv(to_yuv(v));
        for c in 0..3 {
            assert!((back[c] - v[c]).abs() < 1e-6);
        }
        let y = to_yuv(v);
        let norm = |p: [f32; 3]| p.iter().map(|q| q * q).sum::<f32>();
        assert!((norm(y) - norm(v)).abs() < 1e-5, "length preserved");
    }

    /// The chain over `scales` levels with nothing shrunk, on planes.
    fn keep_everything(cur: &mut [f32], acc: &mut [f32], w: usize, h: usize, scales: usize) {
        let want = band_variances();
        let keep = LocalVariance {
            tiles_x: 1,
            tiles_y: 1,
            tile: w,
            values: vec![[1.0; 3]],
        };
        let mut bands = Bands::new(w, h, scales, 3);
        for (scale, &sb2) in want.iter().enumerate().take(scales) {
            let shrink = Shrink {
                grid: &keep,
                noise_floor: 0.0,
                gain: [0.0; 3],
                sb2,
            };
            atrous_level(cur, acc, (w, h), scale, sb2, &shrink, &mut bands);
        }
    }

    #[test]
    fn band_variances_are_measured_right() {
        // Unit white noise: each band's variance on the pyramid must
        // match the kernel norm, and the in-place chain with nothing
        // shrunk must give back the input as bands plus residue.
        let (w, h) = (512, 512);
        let mut g = Gauss(99);
        let input: Vec<f32> = (0..w * h * 3).map(|_| g.next()).collect();
        let want = band_variances();
        assert!((want[0] - 0.79).abs() < 0.02, "{want:?}");
        let grids = variance_grids::<3>(&input, w, h, 4);
        for (scale, (grid, &want_var)) in grids.iter().zip(&want).enumerate() {
            // The three planes are independent draws of the same unit
            // noise, so their mean is the same estimate on three times
            // the samples. That matters at scale 3, where a plane is 64
            // tiles of 64 coefficients and lands several percent off on
            // its own (channel 0 alone was within 6 percent in the
            // interleaved layout and is 7.5 percent over in this one).
            let per: [f32; 3] = std::array::from_fn(|c| {
                grid.values.iter().map(|v| v[c]).sum::<f32>() / grid.values.len() as f32
            });
            let got = (per[0] + per[1] + per[2]) / 3.0;
            assert!(
                (got / want_var - 1.0).abs() < 0.06,
                "scale {scale}: {got} ({per:?}) vs {want_var}"
            );
            assert_eq!(grid.tile, 8 << scale);
            assert_eq!(grid.tiles_x, w.div_ceil(8 << scale));
        }

        let mut cur = input.clone();
        let mut acc = vec![0.0f32; w * h * 3];
        keep_everything(&mut cur, &mut acc, w, h, 4);
        for ((a, r), i) in acc.iter().zip(&cur).zip(&input) {
            assert!((a + r - i).abs() < 1e-4);
        }
    }

    /// The guarded blur in its plain per-pixel form, on planes: the
    /// reference the blocked, vectorized one is checked against.
    fn plain_blur(input: &[f32], w: usize, h: usize, mult: usize, inv_sigma2: f32) -> Vec<f32> {
        let n = w * h;
        let mut out = vec![0.0f32; 3 * n];
        for y in 0..h {
            for x in 0..w {
                let px: [f32; 3] = std::array::from_fn(|c| input[c * n + y * w + x]);
                let mut sum = [0.0f32; 3];
                let mut wgt = 0.0f32;
                for (jj, fy) in FILTER.iter().enumerate() {
                    let yy = (y as isize + mult as isize * (jj as isize - 2))
                        .clamp(0, h as isize - 1) as usize;
                    for (ii, fx) in FILTER.iter().enumerate() {
                        let xx = (x as isize + mult as isize * (ii as isize - 2))
                            .clamp(0, w as isize - 1) as usize;
                        let q: [f32; 3] = std::array::from_fn(|c| input[c * n + yy * w + xx]);
                        let dist = sq(px[0] - q[0]) + sq(px[1] - q[1]) + sq(px[2] - q[2]);
                        let guard = super::super::nlm::weight(dist * inv_sigma2 - 9.0);
                        let w = fy * fx * guard;
                        wgt += w;
                        for c in 0..3 {
                            sum[c] += w * q[c];
                        }
                    }
                }
                for c in 0..3 {
                    out[c * n + y * w + x] = sum[c] / wgt;
                }
            }
        }
        out
    }

    fn chain_matches_the_plain_one(w: usize, h: usize, scales: usize) {
        let mut g = Gauss(7);
        // Rows of a slow wave, noise, and a bright bar to bring the
        // guard in.
        let input: Vec<f32> = (0..w * h * 3)
            .map(|i| {
                let (x, y) = (i % w, i / w % h);
                let bar = if y % 40 == 7 && x > 3 { 20.0 } else { 0.0 };
                (y as f32 * 0.01).sin() + 0.3 * g.next() + bar
            })
            .collect();
        let want = band_variances();
        let keep = LocalVariance {
            tiles_x: 1,
            tiles_y: 1,
            tile: w,
            values: vec![[1.0; 3]],
        };
        let mut cur = input.clone();
        let mut acc = vec![0.0f32; w * h * 3];
        let mut plain = input.clone();
        let mut bands = Bands::new(w, h, scales, 3);
        for (scale, &sb2) in want.iter().enumerate().take(scales) {
            let shrink = Shrink {
                grid: &keep,
                noise_floor: 0.0,
                gain: [0.0; 3],
                sb2,
            };
            atrous_level(&mut cur, &mut acc, (w, h), scale, sb2, &shrink, &mut bands);
            plain = plain_blur(&plain, w, h, 1 << scale, 0.02 / sb2);
            assert_eq!(cur, plain, "coarse after scale {scale} at {w}x{h}");
        }
        for ((a, r), i) in acc.iter().zip(&cur).zip(&input) {
            assert!((a + r - i).abs() < 1e-4);
        }
    }

    /// The taps of a block added up by the base target's code and by the
    /// AVX2 copy, on differences from under the guard to far past its
    /// floor, compared to the bit. The lengths leave every remainder a
    /// step of four or eight can, and a whole block.
    fn avx2_taps_match_the_base_ones<const C: usize>(avx2: CpuCopy) {
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let mut g = Gauss(11);
        for n in (0..=33).chain([BLOCK - 1, BLOCK]) {
            let mut planes = |spread: f32| -> [Vec<f32>; C] {
                std::array::from_fn(|_| (0..n).map(|_| spread * g.next()).collect())
            };
            let center = planes(1.0);
            let taps = [0.0, 0.1, 1.0, 10.0, 1e3].map(&mut planes);
            let p: [&[f32]; C] = std::array::from_fn(|c| &center[c][..]);
            let zeros = || -> [Vec<f32>; C] { std::array::from_fn(|_| vec![0.0; n]) };
            let (mut base, mut base_wgt) = (zeros(), vec![0.0; n]);
            let (mut wide, mut wide_wgt) = (zeros(), vec![0.0; n]);
            for (k, tap) in taps.iter().enumerate() {
                let q: [&[f32]; C] = std::array::from_fn(|c| &tap[c][..]);
                let f = FILTER[k] * FILTER[1];
                tap_on(CpuCopy::BASE, p, q, f, 2.5, &mut base, &mut base_wgt);
                tap_on(avx2, p, q, f, 2.5, &mut wide, &mut wide_wgt);
            }
            assert_eq!(bits(&base_wgt), bits(&wide_wgt), "weights, {C} by {n}");
            for c in 0..C {
                assert_eq!(bits(&base[c]), bits(&wide[c]), "plane {c}, {C} by {n}");
            }
        }
    }

    #[test]
    fn the_avx2_tap_gives_the_base_ones_bits() {
        let Some(avx2) = CpuCopy::avx2() else {
            eprintln!("no AVX2 on this processor, nothing compared");
            return;
        };
        avx2_taps_match_the_base_ones::<3>(avx2);
        avx2_taps_match_the_base_ones::<1>(avx2);
    }

    #[test]
    fn in_place_chain_matches_a_plain_one() {
        // A tall, thin image so the chain runs over several bands at
        // every scale, and a two-band scale whose reach is a whole
        // band's worth of rows; then a wide, short one so a row goes in
        // several blocks and the coarse taps clamp at both ends of it.
        chain_matches_the_plain_one(24, 3 * BAND_ROWS + 37, 4);
        chain_matches_the_plain_one(2 * BLOCK + 37, 40, 4);
    }

    #[test]
    fn scale_count_matches_the_reference() {
        assert_eq!(scale_count(6000, 4000), 7);
        assert_eq!(scale_count(768, 512), 6);
        assert_eq!(scale_count(64, 64), 3);
    }

    /// A flat plane and a color frame of the same noise, through one
    /// method, over a few noise draws: the plane's and a color
    /// channel's mean shift from their own input's mean (the draw's
    /// own mean is no shift of the denoise's), and their residual
    /// spreads; and whether the plane came back in three equal channels.
    fn plane_against_color(
        method: DenoiseMethod,
        level: f32,
        model: &NoiseModel,
    ) -> ([f32; 2], [f32; 2], bool) {
        let (w, h) = (192, 128);
        let sigma = model.sigma(0, level);
        let options = DenoiseOptions {
            method,
            ..DenoiseOptions::default()
        };
        let mean = |v: &[f32]| (v.iter().map(|&x| x as f64).sum::<f64>() / v.len() as f64) as f32;
        let spread = |v: &[f32]| {
            let m = mean(v);
            (v.iter().map(|x| sq(x - m)).sum::<f32>() / v.len() as f32).sqrt()
        };
        let green = |v: &[f32]| v.iter().skip(1).step_by(3).copied().collect::<Vec<f32>>();
        let (mut shift, mut left, mut equal) = ([0.0f32; 2], [0.0f32; 2], true);
        const DRAWS: u64 = 4;
        for draw in 0..DRAWS {
            let mut g = Gauss(7 + draw);
            let plane: Vec<f32> = (0..w * h).map(|_| level + sigma * g.next()).collect();
            let color: Vec<f32> = (0..w * h * 3).map(|_| level + sigma * g.next()).collect();
            let mut mono: Vec<f32> = plane.iter().flat_map(|&v| [v; 3]).collect();
            denoise_picture(&mut mono, w, h, model, &options, true).unwrap();
            let mut out = color.clone();
            denoise_picture(&mut out, w, h, model, &options, false).unwrap();
            equal &= mono.chunks(3).all(|px| px[0] == px[1] && px[1] == px[2]);
            let (m, c) = (green(&mono), green(&out));
            shift[0] += (mean(&m) / mean(&plane) - 1.0) / DRAWS as f32;
            shift[1] += (mean(&c) / mean(&green(&color)) - 1.0) / DRAWS as f32;
            left[0] += spread(&m) / DRAWS as f32;
            left[1] += spread(&c) / DRAWS as f32;
        }
        (shift, left, equal)
    }

    /// A monochrome plane through each method, against a color frame
    /// of the same noise model. A color channel's denoised value is
    /// mostly its luma's, which averages three photosites' noise, so one
    /// channel's best is about sqrt(3) of a color channel's residual
    /// spread; the plane is held under 1.75 of it. It gives 1.36 to 1.37
    /// through the wavelets, 1.61 through the means, and 1.69 through
    /// the hybrid; three equal channels through the color path gave 1.95
    /// and 2.07 on the last two. Its mean shift in the shadows: the
    /// wavelets' within a color frame's (-0.025% against +0.116% at
    /// 0.004); the means' and the hybrid's 1.43 and 1.34 times it, held
    /// under 1.5 and 1.4, the unbiased inverse's bias growing with the
    /// noise left, of which one channel keeps more. And the three
    /// channels are equal.
    #[test]
    fn a_monochrome_plane_denoises_as_one_channel() {
        let model = NoiseModel {
            a: [2e-4; 3],
            b: [4e-6; 3],
        };
        for method in DenoiseMethod::ALL {
            for level in [0.004f32, 0.007, 0.011] {
                let (shift, left, equal) = plane_against_color(method, level, &model);
                let at = format!(
                    "{method:?} at {level}: shift {:+.4}% against {:+.4}%, spread {:.3e} against {:.3e}",
                    100.0 * shift[0],
                    100.0 * shift[1],
                    left[0],
                    left[1]
                );
                assert!(equal, "{at}");
                assert!(left[0] < 1.75 * left[1], "{at}");
                assert!(left[0] < 0.35 * model.sigma(0, level), "{at}");
                let bound = match method {
                    DenoiseMethod::Wavelets => 1.0,
                    DenoiseMethod::Nlm => 1.5,
                    DenoiseMethod::Hybrid => 1.4,
                };
                assert!(shift[0].abs() <= bound * shift[1].abs(), "{at}");
            }
        }
    }

    /// Left half flat, right half a mosaic of 12-pixel tiles at random
    /// levels, so the wavelet bands carry signal the way a photograph's
    /// do; a gentle gradient over everything.
    fn noisy_scene(w: usize, h: usize, model: &NoiseModel, seed: u64) -> (Vec<f32>, Vec<f32>) {
        let mut tiles = Gauss(seed ^ 0xABCD);
        let levels: Vec<f32> = (0..(w / 12 + 1) * (h / 12 + 1))
            .map(|_| 0.1 + 0.4 * (tiles.uniform_public() as f32))
            .collect();
        let truth: Vec<f32> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let base = if x < w / 2 {
                    0.12
                } else {
                    levels[(y / 12) * (w / 12 + 1) + x / 12]
                };
                let v = base + 0.05 * y as f32 / h as f32;
                [v, v * 0.9, v * 0.8]
            })
            .collect();
        let mut g = Gauss(seed);
        let noisy: Vec<f32> = truth
            .iter()
            .enumerate()
            .map(|(i, &v)| (v + g.next() * model.sigma(i % 3, v)).max(0.0))
            .collect();
        (truth, noisy)
    }

    fn mse(a: &[f32], b: &[f32], w: usize, h: usize, x0: usize, x1: usize) -> f32 {
        let mut e = 0.0;
        let mut n = 0;
        for y in 8..h - 8 {
            for x in x0..x1 {
                for c in 0..3 {
                    e += sq(a[(y * w + x) * 3 + c] - b[(y * w + x) * 3 + c]);
                    n += 1;
                }
            }
        }
        e / n as f32
    }

    /// The panel's Strength from its lowest, 0.1, up past its default:
    /// every step down leaves more noise in the flat half and moves
    /// the textured half less, so the low end is a gentler denoise and
    /// not a cliff; and 0.1 is finite and still does something.
    #[test]
    fn a_lower_strength_denoises_less() {
        let (w, h) = (192, 128);
        let model = NoiseModel {
            a: [6e-4; 3],
            b: [1e-5; 3],
        };
        let (truth, noisy) = noisy_scene(w, h, &model, 5);
        let at: Vec<(f32, f32, f32)> = [0.1f32, 0.25, 0.5, 1.0, 1.5]
            .into_iter()
            .map(|s| {
                let mut out = noisy.clone();
                let options = DenoiseOptions {
                    strength: Strength::Fixed(s),
                    ..DenoiseOptions::default()
                };
                denoise_profiled(&mut out, w, h, &model, &options).unwrap();
                assert!(out.iter().all(|v| v.is_finite()), "strength {s}");
                let left = mse(&out, &truth, w, h, 8, w / 2 - 8);
                let moved = mse(&out, &noisy, w, h, w / 2 + 8, w - 8);
                (s, left, moved)
            })
            .collect();
        let input = mse(&noisy, &truth, w, h, 8, w / 2 - 8);
        assert!(at[0].1 < input, "0.1 leaves the noise as it was: {at:?}");
        for pair in at.windows(2) {
            let ((s0, left0, moved0), (s1, left1, moved1)) = (pair[0], pair[1]);
            assert!(left1 < left0, "{s1} leaves no less than {s0}: {at:?}");
            assert!(moved1 > moved0, "{s1} moves no more than {s0}: {at:?}");
        }
    }

    #[test]
    fn removes_the_noise_from_flat_areas_and_improves_the_rest() {
        let (w, h) = (192, 128);
        let model = NoiseModel {
            a: [6e-4; 3],
            b: [1e-5; 3],
        };
        let (truth, noisy) = noisy_scene(w, h, &model, 3);
        let mut out = noisy.clone();
        let stats = denoise_profiled(&mut out, w, h, &model, &DenoiseOptions::default()).unwrap();
        // The default is the hybrid: the means, then the wavelets.
        assert!(stats.scales >= 4, "{stats:?}");
        assert_eq!(stats.method, DenoiseMethod::Hybrid);
        assert!(stats.nlm.is_some_and(|n| n.patch_radius == 1), "{stats:?}");
        let flat_before = mse(&noisy, &truth, w, h, 8, w / 2 - 16);
        let flat_after = mse(&out, &truth, w, h, 8, w / 2 - 16);
        assert!(
            flat_after < 0.1 * flat_before,
            "flat {flat_before} -> {flat_after}"
        );
        let tiles_before = mse(&noisy, &truth, w, h, w / 2 + 8, w - 8);
        let tiles_after = mse(&out, &truth, w, h, w / 2 + 8, w - 8);
        assert!(
            tiles_after < tiles_before,
            "tiles {tiles_before} -> {tiles_after}"
        );
        // Flat areas keep their mean.
        let mean = |img: &[f32], x0: usize, x1: usize| {
            let mut s = 0.0;
            let mut n = 0;
            for y in 8..h - 8 {
                for x in x0..x1 {
                    s += img[(y * w + x) * 3];
                    n += 1;
                }
            }
            s / n as f32
        };
        let (mt, mo) = (mean(&truth, 8, w / 2 - 8), mean(&out, 8, w / 2 - 8));
        assert!((mo / mt - 1.0).abs() < 0.02, "mean {mt} -> {mo}");
        // Tile edges survive: across the boundary between two tiles that
        // differ a lot, most of the true difference is still there.
        let y = h / 2 + 6;
        let mut checked = 0;
        for tx in (w / 2 + 12..w - 12).step_by(12) {
            let want = truth[(y * w + tx) * 3] - truth[(y * w + tx - 1) * 3];
            if want.abs() < 0.15 {
                continue;
            }
            let got = out[(y * w + tx + 1) * 3] - out[(y * w + tx - 2) * 3];
            assert!(got / want > 0.6, "edge at {tx}: {got} of {want}");
            checked += 1;
        }
        assert!(checked >= 2, "the scene must have big edges to check");
    }

    /// The synthetic frame the golden test runs: the noisy scene, with
    /// an edge strong enough to bring the blur's guard into play.
    fn golden_frame() -> (usize, usize, NoiseModel, Vec<f32>) {
        let (w, h) = (203, 131);
        let model = NoiseModel {
            a: [2e-3, 1.5e-3, 2.5e-3],
            b: [1e-5, 2e-5, 1.5e-5],
        };
        let (_, mut noisy) = noisy_scene(w, h, &model, 11);
        // A bright bar across the middle: the guard's case.
        for y in h / 2 - 5..h / 2 + 5 {
            for x in 20..w - 20 {
                for c in 0..3 {
                    noisy[(y * w + x) * 3 + c] += 0.6;
                }
            }
        }
        (w, h, model, noisy)
    }

    /// The values the wavelets and the hybrid gave on the golden frame
    /// before the speed work on the chain, when the blur's guard was
    /// `f32::exp2` and the chain ran per pixel over interleaved RGB.
    /// The tolerance is 1e-5, under a 16-bit sample's own step; the
    /// polynomial guard moves a 45 MP frame's worst sample by 4.2e-7.
    #[test]
    fn the_chain_holds_the_values_it_had_before_the_speed_work() {
        const WAVELETS: [f32; 24] = [
            1.17342725e-1,
            9.625273e-2,
            1.1002353e-1,
            1.2120184e-1,
            9.925471e-2,
            1.0319633e-1,
            4.7045967e-1,
            2.4791166e-1,
            1.378571e-1,
            3.8701472e-1,
            1.8551075e-1,
            1.1701198e-1,
            1.2624949e-1,
            1.0397324e-1,
            1.17351e-1,
            1.315554e-1,
            3.188896e-1,
            2.514307e-1,
            2.649147e-1,
            2.9115e-1,
            1.7451216e-1,
            1.3788058e-1,
            1.1207844e-1,
            1.20419584e-1,
        ];
        const WAVELETS_MEAN: f64 = 0.249_760_404;
        const HYBRID: [f32; 24] = [
            1.2006721e-1,
            9.753793e-2,
            1.1058618e-1,
            1.12879835e-1,
            1.00722715e-1,
            1.1340004e-1,
            4.9413782e-1,
            2.550038e-1,
            1.449193e-1,
            3.9810595e-1,
            2.0375985e-1,
            1.1476959e-1,
            1.3018292e-1,
            1.0514216e-1,
            1.19627886e-1,
            1.309233e-1,
            3.1801692e-1,
            2.4102746e-1,
            2.4581566e-1,
            2.892357e-1,
            1.7671259e-1,
            1.3548045e-1,
            1.1304262e-1,
            1.2111085e-1,
        ];
        const HYBRID_MEAN: f64 = 0.250_059_453;
        for (method, golden, golden_mean) in [
            (DenoiseMethod::Wavelets, WAVELETS, WAVELETS_MEAN),
            (DenoiseMethod::Hybrid, HYBRID, HYBRID_MEAN),
        ] {
            let (w, h, model, mut rgb) = golden_frame();
            let stats = denoise_profiled(
                &mut rgb,
                w,
                h,
                &model,
                &DenoiseOptions {
                    method,
                    ..DenoiseOptions::default()
                },
            )
            .unwrap();
            assert_eq!(stats.scales, 4, "{stats:?}");
            for (k, &want) in golden.iter().enumerate() {
                let got = rgb[(k * 1277) % (w * h * 3)];
                assert!(
                    (got - want).abs() < 1e-5,
                    "{method:?} sample {k}: {got} vs {want}"
                );
            }
            let mean = rgb.iter().map(|&v| v as f64).sum::<f64>() / rgb.len() as f64;
            assert!((mean - golden_mean).abs() < 1e-7, "{method:?} mean {mean}");
        }
    }

    /// A rendered picture brings no model: its noise, shared by the
    /// channels, gamma-coded, and rounded to 8 bits as a JPEG's is, is
    /// measured on it and mostly goes; a color below zero stays below
    /// zero, and a clean picture is left to the bit.
    #[test]
    fn a_rendered_picture_is_denoised_by_its_own_noise() {
        let (w, h) = (256, 256);
        let clean: Vec<f32> = (0..w * h)
            .flat_map(|i| [0.05 + 0.5 * (i % w) as f32 / w as f32; 3])
            .collect();
        let mut g = Gauss(11);
        let mut noisy: Vec<f32> = clean
            .chunks(3)
            .flat_map(|px| {
                let shared = 0.03 * g.next();
                let v = px[0].powf(1.0 / 2.2) + shared;
                [((v * 255.0).round() / 255.0).max(0.0).powf(2.2); 3]
            })
            .collect();
        // A patch of blue out of the working space.
        for y in 100..108 {
            for x in 100..108 {
                noisy[(y * w + x) * 3] = -0.05;
            }
        }
        let options = DenoiseOptions {
            strength: Strength::Fixed(1.0),
            ..Default::default()
        };
        let mut out = noisy.clone();
        denoise_rendered(&mut out, w, h, &options).unwrap();
        let (before, after) = (
            mse(&noisy, &clean, w, h, 120, 250),
            mse(&out, &clean, w, h, 120, 250),
        );
        assert!(after < before / 4.0, "{before:e} to {after:e}");
        // The level holds, shadows too: the inverse corrects for the
        // noise a channel has, not for all the luma's.
        let shift = |x0: usize, x1: usize| {
            let (mut d, mut n) = (0.0f64, 0.0f64);
            for y in 120..250 {
                for x in x0..x1 {
                    let i = (y * w + x) * 3;
                    d += f64::from(out[i] - noisy[i]);
                    n += f64::from(noisy[i]);
                }
            }
            d / n
        };
        for (x0, x1) in [(8, 40), (120, 160), (210, 248)] {
            let s = shift(x0, x1);
            assert!(s.abs() < 4e-3, "{x0}..{x1}: {s}");
        }
        let blue = out[(104 * w + 104) * 3];
        assert!((-0.06..0.0).contains(&blue), "{blue}");

        let mut same = clean.clone();
        denoise_rendered(&mut same, w, h, &options).unwrap();
        assert_eq!(same, clean);
    }

    #[test]
    fn chroma_multiplier_shrinks_color_noise_harder() {
        let (w, h) = (192, 128);
        let model = NoiseModel {
            a: [6e-4; 3],
            b: [1e-5; 3],
        };
        // Tiles colored independently per channel on the right, so the
        // chrominance bands carry real signal there and get finite
        // thresholds; a flat neutral left half, which is recognized as
        // noise and cleared whatever the multiplier.
        let mut tiles = Gauss(0x5EED);
        let levels: Vec<[f32; 3]> = (0..(w / 12 + 1) * (h / 12 + 1))
            .map(|_| std::array::from_fn(|_| 0.1 + 0.4 * tiles.uniform_public() as f32))
            .collect();
        let truth: Vec<f32> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                if x < w / 2 {
                    [0.12, 0.11, 0.1]
                } else {
                    levels[(y / 12) * (w / 12 + 1) + x / 12]
                }
            })
            .collect();
        let mut g = Gauss(7);
        let noisy: Vec<f32> = truth
            .iter()
            .enumerate()
            .map(|(i, &v)| (v + g.next() * model.sigma(i % 3, v)).max(0.0))
            .collect();
        // Chrominance taken out of the tiles, relative to the input.
        let chroma_removed = |img: &[f32]| {
            let mut s = 0.0f64;
            let mut n = 0;
            for y in 8..h - 8 {
                for x in w / 2 + 8..w - 8 {
                    let i = (y * w + x) * 3;
                    let d: Vec<f64> = (0..3).map(|c| (img[i + c] - noisy[i + c]) as f64).collect();
                    s += (d[0] - d[2]).powi(2) + (d[0] - 2.0 * d[1] + d[2]).powi(2);
                    n += 1;
                }
            }
            s / n as f64
        };
        let run = |chroma: f32| {
            let mut out = noisy.clone();
            denoise_profiled(
                &mut out,
                w,
                h,
                &model,
                &DenoiseOptions {
                    method: DenoiseMethod::Wavelets,
                    strength: Strength::Fixed(STRENGTH_LOW),
                    chroma,
                    ..DenoiseOptions::default()
                },
            )
            .unwrap();
            (chroma_removed(&out), mse(&out, &truth, w, h, 8, w / 2 - 8))
        };
        let (removed_1, flat_1) = run(1.0);
        let (removed_3, flat_3) = run(3.0);
        assert!(
            removed_3 > 1.2 * removed_1,
            "removed {removed_1} -> {removed_3}"
        );
        // The flat half was already clear.
        assert!(flat_3 <= flat_1 * 1.01, "flat {flat_1} -> {flat_3}");
    }

    #[test]
    fn auto_strength_follows_the_noise() {
        let model = |sigma: f32| NoiseModel {
            a: [0.0; 3],
            b: [sigma * sigma; 3],
        };
        assert_eq!(Strength::Auto.resolve(&model(0.005)), STRENGTH_LOW);
        assert_eq!(Strength::Auto.resolve(&model(SIGMA_LOW)), STRENGTH_LOW);
        let mid = Strength::Auto.resolve(&model((SIGMA_LOW + SIGMA_HIGH) / 2.0));
        assert!(
            (mid - (STRENGTH_LOW + STRENGTH_HIGH) / 2.0).abs() < 1e-5,
            "{mid}"
        );
        assert_eq!(Strength::Auto.resolve(&model(0.1)), STRENGTH_HIGH);
        assert_eq!(Strength::Fixed(0.7).resolve(&model(0.1)), 0.7);
        assert_eq!("auto".parse::<Strength>().unwrap(), Strength::Auto);
        assert_eq!("2.5".parse::<Strength>().unwrap(), Strength::Fixed(2.5));
        assert!("loud".parse::<Strength>().is_err());
    }

    #[test]
    fn silent_model_and_zero_strength_leave_the_image_alone() {
        let (w, h) = (64, 48);
        let model = NoiseModel {
            a: [6e-4; 3],
            b: [1e-5; 3],
        };
        let (_, noisy) = noisy_scene(w, h, &model, 5);
        let mut out = noisy.clone();
        let stats = denoise_profiled(
            &mut out,
            w,
            h,
            &NoiseModel::default(),
            &DenoiseOptions::default(),
        )
        .unwrap();
        assert_eq!(stats.scales, 0);
        assert_eq!(out, noisy);
        let stats = denoise_profiled(
            &mut out,
            w,
            h,
            &model,
            &DenoiseOptions {
                method: DenoiseMethod::Wavelets,
                strength: Strength::Fixed(0.0),
                chroma: 1.0,
                ..DenoiseOptions::default()
            },
        )
        .unwrap();
        assert_eq!(stats.scales, 0);
        assert!(denoise_profiled(&mut out, w, h + 1, &model, &DenoiseOptions::default()).is_err());
    }

    /// A Poisson count of mean `mean` (Knuth's, in slices of 30).
    fn poisson(g: &mut Gauss, mut mean: f64) -> f64 {
        let mut count = 0u64;
        while mean > 0.0 {
            let slice = mean.min(30.0);
            mean -= slice;
            let limit = (-slice).exp();
            let mut p = g.uniform_public();
            while p > limit {
                count += 1;
                p *= g.uniform_public();
            }
        }
        count as f64
    }

    /// The inverse for samples that kept `k` of the variance is
    /// unbiased for them: the mean of `n` Poisson-Gaussian samples
    /// keeps a share `1/n`, and the mean of its transform, which is
    /// what an ideal denoiser estimates, comes back to the level within
    /// a few tenths of a percent, the closed form's own error. The plain
    /// inverse, correcting for all the noise, brings it back bright, the
    /// more so the darker.
    #[test]
    fn the_inverse_for_a_kept_share_is_unbiased() {
        // A sigma of 0.05 at mid grey, read noise a tenth of it.
        let a = 0.05f64 * 0.05 / 0.18;
        let b = (0.005f64).powi(2);
        let mut g = Gauss(0x5DEE_CE66_D1CE_4E5B);
        for n in [2usize, 4] {
            let k = 1.0 / n as f32;
            let kept = Vst::demosaiced(a as f32, b as f32, k);
            let plain = Vst::new(a as f32, b as f32);
            for level in [0.02f64, 0.05, 0.18] {
                let draws = 400_000;
                let (mut sum_kept, mut sum_plain) = (0.0f64, 0.0f64);
                for _ in 0..draws {
                    let mut z = 0.0;
                    for _ in 0..n {
                        z += poisson(&mut g, level / a) * a + b.sqrt() * g.next() as f64;
                    }
                    let z = (z / n as f64) as f32;
                    sum_kept += kept.forward(z) as f64;
                    sum_plain += plain.forward(z) as f64;
                }
                let back = kept.inverse((sum_kept / draws as f64) as f32) as f64;
                let bright = plain.inverse((sum_plain / draws as f64) as f32) as f64;
                let off = back / level - 1.0;
                // The closed form's own error at a level of 0.02, 1.4
                // photons a sample, is half a percent.
                let within = if level < 0.03 { 0.008 } else { 0.003 };
                assert!(
                    off.abs() < within,
                    "n {n} level {level}: {:+.3}%",
                    100.0 * off
                );
                if level < 0.1 {
                    assert!(
                        bright / level - 1.0 > 0.02,
                        "n {n} level {level}: the plain inverse at {bright}"
                    );
                }
            }
        }
    }

    /// At a kept share of 1 the transform is the plain one, to the bit.
    #[test]
    fn a_whole_share_is_the_plain_transform() {
        for (a, b) in [(3e-4, 5e-8), (1e-2, 1e-4), (0.0, 1e-4), (0.05, 0.0)] {
            let (one, plain) = (Vst::demosaiced(a, b, 1.0), Vst::new(a, b));
            for i in 0..=120 {
                let d = i as f32 / 10.0 - 1.0;
                assert_eq!(one.inverse(d).to_bits(), plain.inverse(d).to_bits());
                assert_eq!(one.forward(d).to_bits(), plain.forward(d).to_bits());
            }
            assert!((one.b() - b).abs() <= 1e-6 * (b + a * a), "a {a} b {b}");
        }
    }

    /// A bilinear demosaic keeps what its averages say: a red or blue
    /// value is its own sample at a quarter of the sites, the mean of
    /// two at half, of four at the last quarter, 9/16 in all; green is
    /// its own at half and the mean of four at the rest, 5/8. Each
    /// pattern's default keeps some and at most all of each: on Bayer
    /// about 0.64, 0.49 and 0.65; on X-Trans, whose Markesteijn builds
    /// red and blue from green and their differences, 0.98, 0.79, 0.97.
    #[test]
    fn the_kept_share_is_the_demosaics() {
        use crate::develop::{DemosaicMethod, dual::DualContrast};
        use crate::raw::{CfaColor, CfaPattern};
        let bayer = CfaPattern::new(
            2,
            2,
            vec![
                CfaColor::Red,
                CfaColor::Green,
                CfaColor::Green,
                CfaColor::Blue,
            ],
        )
        .unwrap();
        let [r, g, b] = kept_variance(&bayer, DemosaicMethod::Bilinear, DualContrast::Auto);
        for (got, want) in [(r, 9.0 / 16.0), (g, 5.0 / 8.0), (b, 9.0 / 16.0)] {
            assert!((got - want).abs() < 0.02, "bilinear: {got} for {want}");
        }
        // A dual demosaic held at a threshold of 0 runs its detail
        // demosaic everywhere, and keeps what that keeps, more than the
        // noise-led threshold's flat areas do; a threshold is nothing
        // to a method that is not dual.
        let amaze = kept_variance(&bayer, DemosaicMethod::Amaze, DualContrast::Auto);
        let held = kept_variance(&bayer, DemosaicMethod::AmazeVng4, DualContrast::Fixed(0.0));
        let led = kept_variance(&bayer, DemosaicMethod::AmazeVng4, DualContrast::Auto);
        for c in 0..3 {
            assert!((held[c] - amaze[c]).abs() < 0.01, "{held:?} for {amaze:?}");
        }
        assert!(held[1] > led[1] + 0.1, "{held:?} against {led:?}");
        assert_eq!(
            kept_variance(&bayer, DemosaicMethod::Amaze, DualContrast::Fixed(0.0)),
            amaze
        );
        for pattern in [bayer, CfaPattern::xtrans()] {
            let method = DemosaicMethod::default_for(&pattern);
            let kept = kept_variance(&pattern, method, DualContrast::Auto);
            assert!(
                kept.iter().all(|&k| k > 0.2 && k <= 1.0),
                "{}: {kept:?}",
                method.name()
            );
            // Measured once: the second answer is the first.
            assert_eq!(kept_variance(&pattern, method, DualContrast::Auto), kept);
        }
    }

    /// The level a flat noisy frame comes back at, through the default
    /// demosaic and the hybrid, at a sigma of 0.05 at mid grey: with
    /// the share the demosaic kept, the denoise moves a grey's mean by
    /// at most a percent and a half of it; as if the demosaic kept all
    /// the noise, it lifts it, 3% at a level of 0.05 and 10% at 0.01.
    /// Measured against the demosaic's own mean, so the demosaic's
    /// clamp below black is not counted.
    #[test]
    fn the_denoise_keeps_a_greys_level() {
        use crate::develop::{DemosaicMethod, demosaic_cfa_with, dual::DualContrast};
        use crate::raw::{CfaColor, CfaPattern};
        let bayer = CfaPattern::new(
            2,
            2,
            vec![
                CfaColor::Red,
                CfaColor::Green,
                CfaColor::Green,
                CfaColor::Blue,
            ],
        )
        .unwrap();
        let (w, h) = (192, 192);
        let a = 0.05f64 * 0.05 / 0.18;
        let read = 0.005f64;
        let model = NoiseModel {
            a: [a as f32; 3],
            b: [(read * read) as f32; 3],
        };
        let method = DemosaicMethod::AmazeVng4;
        let mean = |v: &[f32]| {
            let m = 16;
            let (mut s, mut n) = (0.0f64, 0.0f64);
            for y in m..h - m {
                for px in &v[(y * w + m) * 3..(y * w + w - m) * 3] {
                    s += *px as f64;
                    n += 1.0;
                }
            }
            s / n
        };
        // Each level, and the least the plain transform lifts it by.
        for (level, lifted) in [(0.01f64, 0.07), (0.05, 0.02)] {
            let mut g = Gauss(0x0123_4567_89AB_CDEF);
            let cfa: Vec<f32> = (0..w * h)
                .map(|_| (poisson(&mut g, level / a) * a + read * g.next() as f64) as f32)
                .collect();
            let (rgb, _) =
                demosaic_cfa_with(&cfa, w, h, &bayer, method, DualContrast::Noise(model)).unwrap();
            let before = mean(&rgb);
            let shift = |kept: [f32; 3]| {
                let mut out = rgb.clone();
                let options = DenoiseOptions::default().with_kept(kept);
                denoise_profiled(&mut out, w, h, &model, &options).unwrap();
                mean(&out) / before - 1.0
            };
            let kept = shift(kept_variance(&bayer, method, DualContrast::Auto));
            let whole = shift([1.0; 3]);
            assert!(
                kept.abs() < 0.015,
                "{level}: with the kept share {:+.2}%",
                100.0 * kept
            );
            assert!(
                whole > lifted,
                "{level}: as if all were kept {:+.2}%",
                100.0 * whole
            );
        }
    }
}
