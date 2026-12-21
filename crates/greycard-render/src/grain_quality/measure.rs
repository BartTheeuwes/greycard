//! The measurements: a model's grain drawn over flat patches at a set
//! of tones, the patch without grain taken off, and the remainder
//! measured the ways the requirements ask.

use super::fft::{C, fft2};
use greycard_core::color::{srgb_decode, srgb_encode};
use rayon::prelude::*;

/// The frame the patches are windows of, at 1:1: a 24-megapixel
/// three-by-two, where the default Size of 0.5 thousandths is a cell
/// of three pixels.
pub const FRAME: (u32, u32) = (6000, 4000);

/// The grey tones, encoded: the ends and the steps between.
pub const GREYS: [f32; 11] = [0.05, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 0.95];

/// Mid grey's place in [`GREYS`]: where the texture is measured.
pub const MID: usize = 5;

/// Two colors, for the mean's channels: a face and a sky.
pub const COLORS: [[f32; 3]; 2] = [[0.75, 0.55, 0.45], [0.3, 0.45, 0.65]];

/// What the grain is drawn on: its patches' tones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    Color,
    BlackWhite,
}

impl Picture {
    pub fn name(self) -> &'static str {
        match self {
            Picture::Color => "Color image",
            Picture::BlackWhite => "B&W image",
        }
    }

    /// The patches: the greys, then the colors, which a black and
    /// white picture has as their luminance, encoded, as
    /// `finish::encoded_luma` reads it.
    pub fn tones(self) -> Vec<[f32; 3]> {
        let greys = GREYS.iter().map(|&g| [g; 3]);
        match self {
            Picture::Color => greys.chain(COLORS).collect(),
            Picture::BlackWhite => greys
                .chain(COLORS.map(|c| {
                    let y = luma(c.map(|v| srgb_decode(v) as f64)) as f32;
                    [srgb_encode(y.clamp(0.0, 1.0)); 3]
                }))
                .collect(),
        }
    }
}

/// The grain's color, as the edit asks for it (issue 772): partly shared
/// by the channels, as a color negative's dye layers are, or one grain
/// for all three, which adds no color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrainColor {
    Shared,
    Mono,
}

/// What a grain is measured as: the picture it is drawn on and the
/// grain's color the edit asks for there. A black and white picture
/// asks for one grain; a color one for either, as the user chooses.
/// Its color is what a model is told, and what the color band is
/// chosen by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Case {
    pub picture: Picture,
    pub color: GrainColor,
}

impl Case {
    /// A color picture with color grain: the default.
    pub const COLOR_IMAGE_COLOR_GRAIN: Case = Case {
        picture: Picture::Color,
        color: GrainColor::Shared,
    };
    /// A color picture with monochrome grain, as the user may choose.
    pub const COLOR_IMAGE_MONO_GRAIN: Case = Case {
        picture: Picture::Color,
        color: GrainColor::Mono,
    };
    /// A black and white picture, whose grain is one for all channels.
    pub const MONO_IMAGE_MONO_GRAIN: Case = Case {
        picture: Picture::BlackWhite,
        color: GrainColor::Mono,
    };
    pub const ALL: [Case; 3] = [
        Case::COLOR_IMAGE_COLOR_GRAIN,
        Case::COLOR_IMAGE_MONO_GRAIN,
        Case::MONO_IMAGE_MONO_GRAIN,
    ];

    pub fn name(self) -> String {
        let grain = match self.color {
            GrainColor::Shared => "color",
            GrainColor::Mono => "mono",
        };
        format!("{}, {grain} grain", self.picture.name())
    }

    pub fn tones(self) -> Vec<[f32; 3]> {
        self.picture.tones()
    }
}

/// Rec. 709 luma weights, the ones `Grain::apply` reads.
pub fn luma(c: [f64; 3]) -> f64 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// A square window of a frame `frame` pixels across, at `(x0, y0)`.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub frame: (u32, u32),
    pub x0: u32,
    pub y0: u32,
    pub side: usize,
}

/// A grain under test: what it draws over a flat patch.
pub trait Model: Sync {
    fn name(&self) -> String;

    /// A flat patch at each of `tones` (encoded RGB) with the grain on
    /// it, over `window`, as `case` asks: one `side²` image a tone,
    /// row-major, encoded, as the export writes it before quantizing.
    fn render(&self, window: &Window, tones: &[[f32; 3]], case: Case) -> Vec<Vec<[f32; 3]>>;
}

/// How many patches, and how large.
#[derive(Debug, Clone, Copy)]
pub struct Plan {
    pub patches: usize,
    pub side: usize,
}

impl Plan {
    /// For `cargo test`: about a hundred thousand pixels a tone.
    pub const QUICK: Plan = Plan {
        patches: 8,
        side: 128,
    };
    /// For a report: a million pixels a tone.
    pub const FULL: Plan = Plan {
        patches: 16,
        side: 256,
    };

    /// Patch `i` of a frame `frame` across: on a grid four across, far
    /// enough apart that no two share a crystal, a lattice cell or a
    /// hash.
    pub fn window(&self, i: usize, frame: (u32, u32)) -> Window {
        assert!(
            self.fits(frame),
            "{} patches of {} fall off a {}×{} frame",
            self.patches,
            self.side,
            frame.0,
            frame.1
        );
        let rows = self.patches.div_ceil(4) as u32;
        Window {
            frame,
            x0: (i % 4) as u32 * (frame.0 / 4) + frame.0 / 64,
            y0: (i / 4) as u32 * (frame.1 / rows) + frame.1 / 64,
            side: self.side,
        }
    }

    /// Whether every patch is inside a frame `frame` across.
    pub fn fits(&self, frame: (u32, u32)) -> bool {
        let rows = self.patches.div_ceil(4) as u32;
        let s = self.side as u32;
        frame.0 / 4 >= frame.0 / 64 + s && frame.1 / rows >= frame.1 / 64 + s
    }
}

/// What the measurements found. Texture (uniform, Gaussian, shapeless, color, controls) at mid
/// grey, on the luma of the grain unless said otherwise; tone (tonal, mean)
/// at every tone.
#[derive(Debug, Clone)]
pub struct Measures {
    pub name: String,
    /// What the grain was measured as, which sets the color band.
    pub case: Case,
    /// The grain's standard deviation at mid grey, encoded.
    pub rms: f64,
    /// Where the autocorrelation falls to 1/e, pixels.
    pub length: f64,
    /// Uniform: the local energy's correlation with itself, far past the
    /// grain (4 to 16 lengths, fewer for coarse grain): a clump or a thin
    /// patch shows as one.
    pub energy_corr: f64,
    /// Uniform: the grain's own correlation over the same lags: blotches
    /// show as one. Selwyn's law, a variance that falls as the area it
    /// is averaged over grows, holds when this is nothing.
    pub far_corr: f64,
    /// Gaussian: excess kurtosis, 0 for a Gaussian.
    pub kurtosis: f64,
    /// Gaussian: the share of pixels within a twentieth of a standard
    /// deviation of no grain at all (4% for a Gaussian).
    pub near_zero: f64,
    /// Shapeless: the spectrum's energy in its strongest direction over its
    /// weakest, of four; and the standard error of that ratio's log.
    pub isotropy: f64,
    pub isotropy_se: f64,
    /// Shapeless: the strongest frequency over its ring's mean, and what
    /// chance allows of it at this many patches.
    pub peak: f64,
    pub peak_limit: f64,
    /// Shapeless: excess kurtosis of the grain's differences between
    /// neighbors: a hard edge is a rare large step.
    pub edge_kurtosis: f64,
    /// Tonal: the grain's standard deviation at each of [`GREYS`].
    pub tone_rms: Vec<f64>,
    /// Mean: at each of [`tones`], per channel, the patch's mean light
    /// with the grain against without, as a difference of encoded
    /// values; and its standard error from patch to patch, since a
    /// coarse grain's own mean over a patch is not quite zero.
    pub mean_shift: Vec<[f64; 3]>,
    pub mean_shift_se: Vec<[f64; 3]>,
    /// Color: correlations between the channels' grain: red and green,
    /// green and blue, red and blue.
    pub channel_corr: [f64; 3],
    /// Color: each channel's deviation over the three's mean, red, green
    /// and blue, at mid grey; and its standard error from patch to patch.
    pub channel_balance: [f64; 3],
    pub channel_balance_se: [f64; 3],
    /// Controls: the spectrum's spread about its mean frequency, over that
    /// mean.
    pub spread: f64,
    /// The patches' side, which grows past the plan's for a coarse
    /// grain ([`measure`]).
    pub side: usize,
}

/// One patch's sums at one tone.
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    n: f64,
    y: f64,
    yy: f64,
    light: [f64; 3],
}

impl Sums {
    fn add(&mut self, o: &Sums) {
        self.n += o.n;
        self.y += o.y;
        self.yy += o.yy;
        for c in 0..3 {
            self.light[c] += o.light[c];
        }
    }
}

/// What one patch gives: its sums at every tone, and its grain at mid
/// grey, luma and channels.
struct Patch {
    sums: Vec<Sums>,
    luma: Vec<f64>,
    channels: [Vec<f64>; 3],
}

fn patch(model: &dyn Model, window: &Window, tones: &[[f32; 3]], case: Case) -> Patch {
    let drawn = model.render(window, tones, case);
    assert_eq!(drawn.len(), tones.len());
    let mut sums = vec![Sums::default(); tones.len()];
    let mut mid = Vec::new();
    let mut channels: [Vec<f64>; 3] = Default::default();
    for (t, (tone, image)) in tones.iter().zip(&drawn).enumerate() {
        assert_eq!(image.len(), window.side * window.side);
        let s = &mut sums[t];
        for px in image {
            let d = [0, 1, 2].map(|c| px[c] as f64 - tone[c] as f64);
            let y = luma(d);
            s.n += 1.0;
            s.y += y;
            s.yy += y * y;
            for c in 0..3 {
                s.light[c] += srgb_decode(px[c]) as f64;
            }
            if t == MID {
                mid.push(y);
                for c in 0..3 {
                    channels[c].push(d[c]);
                }
            }
        }
    }
    Patch {
        sums,
        luma: mid,
        channels,
    }
}

/// How many grain lengths a patch is across at least: enough rings in
/// the spectrum for its shape, and lags for the far ones uniformity is read at.
const LENGTHS_A_PATCH: f64 = 24.0;

/// `model` measured over `plan`'s patches, made larger (to 1024) where
/// the grain is too coarse for them ([`LENGTHS_A_PATCH`]).
pub fn measure(model: &dyn Model, plan: Plan) -> Measures {
    measure_on(model, plan, Case::COLOR_IMAGE_COLOR_GRAIN)
}

/// [`measure`] as `case` asks.
pub fn measure_on(model: &dyn Model, plan: Plan, case: Case) -> Measures {
    let mut plan = plan;
    loop {
        let m = measure_once(model, plan, case);
        let larger = Plan {
            side: 2 * plan.side,
            ..plan
        };
        if !m.length.is_finite()
            || m.length * LENGTHS_A_PATCH <= plan.side as f64
            || !larger.fits(FRAME)
        {
            return m;
        }
        plan.side *= 2;
    }
}

fn measure_once(model: &dyn Model, plan: Plan, case: Case) -> Measures {
    let tones = case.tones();
    let patches: Vec<Patch> = (0..plan.patches)
        .into_par_iter()
        .map(|i| patch(model, &plan.window(i, FRAME), &tones, case))
        .collect();
    let s = plan.side;

    let mut sums = vec![Sums::default(); tones.len()];
    for p in &patches {
        for (a, b) in sums.iter_mut().zip(&p.sums) {
            a.add(b);
        }
    }
    let sd = |s: &Sums| (s.yy / s.n - (s.y / s.n).powi(2)).max(0.0).sqrt();
    let tone_rms: Vec<f64> = sums[..GREYS.len()].iter().map(sd).collect();
    let shift = |s: &Sums, t: usize, c: usize| {
        let lit = (s.light[c] / s.n) as f32;
        srgb_encode(lit) as f64 - srgb_encode(srgb_decode(tones[t][c])) as f64
    };
    let mean_shift = (0..tones.len())
        .map(|t| [0, 1, 2].map(|c| shift(&sums[t], t, c)))
        .collect();
    let n = patches.len() as f64;
    let mean_shift_se = (0..tones.len())
        .map(|t| {
            [0, 1, 2].map(|c| {
                let each: Vec<f64> = patches.iter().map(|p| shift(&p.sums[t], t, c)).collect();
                let m = each.iter().sum::<f64>() / n;
                (each.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (n - 1.0) / n).sqrt()
            })
        })
        .collect();

    let luma: Vec<Vec<f64>> = patches.iter().map(|p| centered(&p.luma)).collect();
    let rms = tone_rms[MID];
    let (kurtosis, near_zero) = shape(luma.iter().flatten().copied());
    let edges = luma.iter().flat_map(|p| {
        let across =
            (0..s).flat_map(move |y| (0..s - 1).map(move |x| p[y * s + x + 1] - p[y * s + x]));
        let down =
            (0..s - 1).flat_map(move |y| (0..s).map(move |x| p[(y + 1) * s + x] - p[y * s + x]));
        across.chain(down)
    });
    let (edge_kurtosis, _) = shape(edges);

    let max_lag = s / 4;
    let acov = radial_acov(&luma, s, max_lag);
    let length = one_over_e(&acov);

    // The local energy: each pixel's grain squared, about its patch's
    // mean. Gaussian grain's energy is correlated only as far as the
    // grain itself (its square, by Isserlis), so past a few lengths
    // anything left is a clump.
    let energy: Vec<Vec<f64>> = luma
        .iter()
        .map(|p| centered(&p.iter().map(|v| v * v).collect::<Vec<_>>()))
        .collect();
    let eacov = radial_acov(&energy, s, max_lag);
    let (near, far) = far_lags(length, max_lag);
    let mean_over =
        |a: &[f64]| (near..=far).map(|r| a[r]).sum::<f64>() / ((far - near + 1) as f64 * a[0]);
    let energy_corr = mean_over(&eacov);
    let far_corr = mean_over(&acov);

    let power = psd(&luma, s);
    let (isotropy, isotropy_se, peak, spread) = spectrum(&power, s);
    let peak_limit = peak_limit(plan.patches);

    let channels: [Vec<f64>; 3] = [0, 1, 2].map(|c| {
        patches
            .iter()
            .flat_map(|p| centered(&p.channels[c]))
            .collect()
    });
    let channel_corr = [(0, 1), (1, 2), (0, 2)].map(|(a, b)| pearson(&channels[a], &channels[b]));
    let channel_balance = balance(&channels);
    let each: Vec<[f64; 3]> = patches
        .iter()
        .map(|p| balance(&p.channels.each_ref().map(|c| centered(c))))
        .collect();
    let channel_balance_se = [0, 1, 2].map(|c| {
        let m = each.iter().map(|b| b[c]).sum::<f64>() / n;
        (each.iter().map(|b| (b[c] - m).powi(2)).sum::<f64>() / (n - 1.0) / n).sqrt()
    });

    Measures {
        name: format!("[{}] {}", case.name(), model.name()),
        case,
        rms,
        length,
        energy_corr,
        far_corr,
        kurtosis,
        near_zero,
        isotropy,
        isotropy_se,
        peak,
        peak_limit,
        edge_kurtosis,
        tone_rms,
        mean_shift,
        mean_shift_se,
        channel_corr,
        channel_balance,
        channel_balance_se,
        spread,
        side: s,
    }
}

/// Scale: the grain at mid grey written at `1/k` of the frame's size,
/// against the frame at full size made `k` times smaller by
/// averaging, as an eye at the distance that makes them the same size
/// sees it: their standard deviations, small over large, and their
/// correlation lengths. The first is Selwyn's law at work: a grain
/// averaged over `k²` times the area keeps `1/k` of its deviation once
/// the area is many grains. Of monochrome grain, a quarter of color
/// grain's drawing: the scale is read on the luma, which the grain's
/// color does not change.
/// The case the scale is read in.
pub const SCALE_CASE: Case = Case::COLOR_IMAGE_MONO_GRAIN;

pub fn at_scale(model: &dyn Model, plan: Plan, k: u32) -> (f64, f64, f64, f64) {
    let small_frame = (FRAME.0 / k, FRAME.1 / k);
    assert_eq!((small_frame.0 * k, small_frame.1 * k), FRAME);
    let mid = [[GREYS[MID]; 3]];
    // As large as the smaller frame has room for.
    let mut plan = plan;
    while !plan.fits(small_frame) {
        plan.side /= 2;
    }
    let s = plan.side;
    let k_ = k as usize;
    let pairs: Vec<(Vec<f64>, Vec<f64>)> = (0..plan.patches)
        .into_par_iter()
        .map(|i| {
            let small = plan.window(i, small_frame);
            let large = Window {
                frame: FRAME,
                x0: small.x0 * k,
                y0: small.y0 * k,
                side: s * k_,
            };
            let grain = |image: &[[f32; 3]]| -> Vec<f64> {
                image
                    .iter()
                    .map(|p| luma(p.map(|v| v as f64 - GREYS[MID] as f64)))
                    .collect()
            };
            let a = grain(&model.render(&small, &mid, SCALE_CASE)[0]);
            let full = grain(&model.render(&large, &mid, SCALE_CASE)[0]);
            let b: Vec<f64> = (0..s * s)
                .map(|i| {
                    let (x, y) = (i % s, i / s);
                    let mut sum = 0.0;
                    for dy in 0..k_ {
                        for dx in 0..k_ {
                            sum += full[(y * k_ + dy) * s * k_ + x * k_ + dx];
                        }
                    }
                    sum / (k_ * k_) as f64
                })
                .collect();
            (centered(&a), centered(&b))
        })
        .collect();
    let rms = |v: &mut dyn Iterator<Item = f64>| {
        let (n, ss) = v.fold((0.0, 0.0), |(n, ss), x| (n + 1.0, ss + x * x));
        (ss / n).sqrt()
    };
    let small: Vec<Vec<f64>> = pairs.iter().map(|p| p.0.clone()).collect();
    let large: Vec<Vec<f64>> = pairs.iter().map(|p| p.1.clone()).collect();
    let (ls, ll) = (
        one_over_e(&radial_acov(&small, s, s / 4)),
        one_over_e(&radial_acov(&large, s, s / 4)),
    );
    (
        rms(&mut small.iter().flatten().copied()),
        rms(&mut large.iter().flatten().copied()),
        ls,
        ll,
    )
}

fn centered(v: &[f64]) -> Vec<f64> {
    let m = v.iter().sum::<f64>() / v.len() as f64;
    v.iter().map(|x| x - m).collect()
}

/// Excess kurtosis, and the share within a twentieth of a standard
/// deviation of the mean.
fn shape(values: impl Iterator<Item = f64> + Clone) -> (f64, f64) {
    let (n, s1) = values
        .clone()
        .fold((0.0, 0.0), |(n, s), v| (n + 1.0, s + v));
    let m = s1 / n;
    let (m2, m4) = values.clone().fold((0.0, 0.0), |(a, b), v| {
        let d = (v - m) * (v - m);
        (a + d, b + d * d)
    });
    let (m2, m4) = (m2 / n, m4 / n);
    let sd = m2.sqrt();
    let near = values.filter(|v| (v - m).abs() < 0.05 * sd).count() as f64 / n;
    (m4 / (m2 * m2) - 3.0, near)
}

/// Each channel's deviation over the three's mean, of grain centered
/// already.
fn balance(channels: &[Vec<f64>; 3]) -> [f64; 3] {
    let sd = channels
        .each_ref()
        .map(|c| (c.iter().map(|v| v * v).sum::<f64>() / c.len() as f64).sqrt());
    let mean = sd.iter().sum::<f64>() / 3.0;
    sd.map(|v| v / mean)
}

fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    ab / (aa * bb).sqrt()
}

/// The patches' autocovariance against lag length, pooled, lags `0..=max`
/// rounded to the nearest whole pixel: each lag over the pairs a patch
/// has of it (zero-padded, so nothing wraps).
fn radial_acov(patches: &[Vec<f64>], s: usize, max: usize) -> Vec<f64> {
    let n = 2 * s;
    let raw = patches
        .par_iter()
        .map(|p| {
            let mut a = vec![C::default(); n * n];
            for y in 0..s {
                for x in 0..s {
                    a[y * n + x] = C::new(p[y * s + x], 0.0);
                }
            }
            fft2(&mut a, n, false);
            for v in a.iter_mut() {
                *v = C::new(v.norm_sqr(), 0.0);
            }
            fft2(&mut a, n, true);
            a.into_iter()
                .map(|v| v.re / (n * n) as f64)
                .collect::<Vec<_>>()
        })
        .reduce(
            || vec![0.0; n * n],
            |a, b| a.iter().zip(&b).map(|(x, y)| x + y).collect(),
        );
    let (mut sum, mut count) = (vec![0.0; max + 1], vec![0.0; max + 1]);
    let m = max as i64;
    for hy in -m..=m {
        for hx in -m..=m {
            let r = ((hx * hx + hy * hy) as f64).sqrt().round() as usize;
            if r > max {
                continue;
            }
            let i = hy.rem_euclid(n as i64) as usize * n + hx.rem_euclid(n as i64) as usize;
            let pairs = (s - hx.unsigned_abs() as usize) * (s - hy.unsigned_abs() as usize);
            sum[r] += raw[i] / pairs as f64;
            count[r] += 1.0;
        }
    }
    sum.iter()
        .zip(&count)
        .map(|(s, c)| s / (c * patches.len() as f64))
        .collect()
}

/// Where a radial autocovariance first falls to 1/e of its value at no
/// lag, between whole lags by a straight line.
fn one_over_e(acov: &[f64]) -> f64 {
    let target = acov[0] / std::f64::consts::E;
    for r in 1..acov.len() {
        if acov[r] <= target {
            let (a, b) = (acov[r - 1], acov[r]);
            return (r - 1) as f64 + (a - target) / (a - b);
        }
    }
    acov.len() as f64
}

/// The lags uniformity is read over: 4 to 16 lengths, at least four
/// pixels out and eight wide, inside the patch's quarter. A patch grows
/// only until [`LENGTHS_A_PATCH`] fit, so coarse grain's is 24 to 48
/// lengths across and its lags 3 to 6 out to 6 to 12.
fn far_lags(length: f64, max: usize) -> (usize, usize) {
    let near = ((4.0 * length).round() as usize).max(4).min(max / 2);
    let far = ((16.0 * length).round() as usize).max(near + 8).min(max);
    (near, far)
}

/// The patches' power spectrum: each through a Hann window, so its
/// edges leak nothing along the axes, averaged. `s` by `s`, row-major,
/// unshifted.
fn psd(patches: &[Vec<f64>], s: usize) -> Vec<f64> {
    let hann: Vec<f64> = (0..s)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * (i as f64 + 0.5) / s as f64).cos())
        .collect();
    let sum = patches
        .par_iter()
        .map(|p| {
            let mut a: Vec<C> = (0..s * s)
                .map(|i| C::new(p[i] * hann[i % s] * hann[i / s], 0.0))
                .collect();
            fft2(&mut a, s, false);
            a.into_iter().map(C::norm_sqr).collect::<Vec<_>>()
        })
        .reduce(
            || vec![0.0; s * s],
            |a, b| a.iter().zip(&b).map(|(x, y)| x + y).collect(),
        );
    sum.into_iter().map(|v| v / patches.len() as f64).collect()
}

/// Rings this far under the strongest (30 dB) carry nothing an eye
/// sees, only the window's leakage and the floats' rounding: left out
/// of the spectrum's shape.
const AUDIBLE: f64 = 1e-3;

/// A square grid of pixels is round only well under its Nyquist
/// frequency: past seven tenths of it, any grain drawn on pixels is
/// squarer than it is.
const GRID_ISOTROPIC: f64 = 0.7;

/// From the spectrum: the strongest direction over the weakest (four
/// directions, each a quarter turn of a half circle wide), each bin
/// over its ring's mean so every ring counts alike, and that ratio's
/// log's standard error; the strongest frequency over its ring's mean,
/// read between rings at its own radius; and the spread of frequency
/// about its mean, over the mean. Rings out to the Nyquist frequency,
/// the corners left out; for the first three, only rings from the
/// fourth (the lowest the window smears) that carry power
/// ([`AUDIBLE`]), and under [`GRID_ISOTROPIC`].
fn spectrum(power: &[f64], s: usize) -> (f64, f64, f64, f64) {
    let signed = |k: usize| {
        if k < s / 2 {
            k as f64
        } else {
            k as f64 - s as f64
        }
    };
    let half = s / 2;
    let mut ring = vec![(0.0, 0.0); half];
    let (mut w, mut wf, mut wff) = (0.0, 0.0, 0.0);
    let bins = || {
        (0..s * s).filter_map(move |i| {
            let (fx, fy) = (signed(i % s), signed(i / s));
            let f = (fx * fx + fy * fy).sqrt();
            (f >= 0.5 && f < half as f64 - 0.5).then_some((i, fx, fy, f))
        })
    };
    for (i, _, _, f) in bins() {
        let p = power[i];
        let r = f.round() as usize;
        ring[r].0 += p;
        ring[r].1 += 1.0;
        w += p;
        wf += p * f;
        wff += p * f * f;
    }
    let mean: Vec<f64> = ring
        .iter()
        .map(|(p, n)| if *n > 0.0 { p / n } else { 0.0 })
        .collect();
    let strongest = mean.iter().cloned().fold(0.0, f64::max);
    let carries = |r: usize| {
        r >= 4
            && (r as f64) < GRID_ISOTROPIC * half as f64
            && mean[r].min(mean[r + 1]) >= AUDIBLE * strongest
    };
    let mut peak: f64 = 0.0;
    let mut sector = [(0.0, 0.0); 4];
    for (i, fx, fy, f) in bins() {
        let (r, t) = (f.floor() as usize, f.fract());
        if !carries(r) {
            continue;
        }
        let expected = (mean[r].ln() * (1.0 - t) + mean[r + 1].ln() * t).exp();
        let ratio = power[i] / expected;
        peak = peak.max(ratio);
        let angle = fy.atan2(fx).rem_euclid(std::f64::consts::PI);
        let k = (angle / (std::f64::consts::PI / 4.0)).round() as usize % 4;
        sector[k].0 += ratio;
        sector[k].1 += ratio * ratio;
    }
    // Each sector's sum is of bins about exponential, each twice over
    // (a real field's spectrum is even) and each a neighbor's through
    // the window: its relative error is twice the plain sum's.
    let se = |(p, pp): (f64, f64)| 2.0 * pp.sqrt() / p;
    let by_bins = |k: usize| sector[k].0;
    let most = (0..4)
        .max_by(|&a, &b| by_bins(a).total_cmp(&by_bins(b)))
        .unwrap();
    let least = (0..4)
        .min_by(|&a, &b| by_bins(a).total_cmp(&by_bins(b)))
        .unwrap();
    // Sectors of a ring hold as many bins as each other only near
    // enough: each sector's mean ratio, not its sum.
    let count = |k: usize| {
        bins()
            .filter(|&(_, fx, fy, f)| {
                let angle = fy.atan2(fx).rem_euclid(std::f64::consts::PI);
                carries(f.floor() as usize)
                    && (angle / (std::f64::consts::PI / 4.0)).round() as usize % 4 == k
            })
            .count() as f64
    };
    let isotropy = (sector[most].0 / count(most)) / (sector[least].0 / count(least));
    let isotropy_se = (se(sector[most]).powi(2) + se(sector[least]).powi(2)).sqrt();
    let mean_f = wf / w;
    let spread = (wff / w - mean_f * mean_f).max(0.0).sqrt() / mean_f;
    (isotropy, isotropy_se, peak, spread)
}

/// What chance allows the strongest of tens of thousands of
/// frequencies over its ring's mean, `n` periodograms averaged: a mean
/// of `n` exponentials is a chi-squared of `2n` degrees over `2n`;
/// its point that one in ten million passes (Wilson and Hilferty's
/// approximation, z of 5.2), with a fifth more for the window's
/// smearing of a ring's mean.
pub fn peak_limit(n: usize) -> f64 {
    let k = 2.0 * n as f64;
    let z = 5.2;
    let a = 2.0 / (9.0 * k);
    1.2 * (1.0 - a + z * a.sqrt()).powi(3)
}
