//! Depth: how far each part of the picture is, for the Depth mask
//! now and a lens blur later. Depth Anything 3 Metric Large
//! ([`DEPTH`]) on the picture the learned masks see, then a map
//! normalized for a range over it.
//!
//! The stages, each a function with a CPU reference and a test:
//!
//! 1. **The input** ([`prepare`]): the picture to 504 on its long side,
//!    each side to the nearest multiple of 14 ([`input_size`]), as
//!    DA3's own processor sizes it, by an area average (its
//!    `INTER_AREA`; we resample once, where it resizes and then rounds
//!    in two steps), ImageNet-normalized.
//! 2. **The model** ([`Depth::run`]): depth at the input's size,
//!    positive and far large, and a sky score, about 0 to 1.3 ([`Raw`]).
//!    The depth is "canonical": metres are `focal_px * depth / 300`
//!    ([`Raw::metric`]), which a lens blur wants and a mask does not.
//! 3. **The map** ([`Raw::normalized`]): near 0, far 1. Log depth
//!    between the 1st and 99th percentiles of the ground (the pixels
//!    DA3 does not call sky), clamped, and the sky blended to 1 over a
//!    sky score of 0.2 to 0.4. Log depth, not rank: a rank spreads a
//!    flat wall's few millimetres of noise over its whole share of the
//!    frame, so a feathered range would cut through it; log keeps one
//!    depth one value, and is blind to the unknown scale (the focal
//!    length) a percentile span divides out anyway. Not 1/depth, whose
//!    span one near object takes over, squeezing the rest into "far"
//!    (the trial's foliage frame). The sky's blend is soft because
//!    DA3's own clamp is a threshold at 0.3, which flips sky-edge
//!    pixels between fp16 and fp32 (the trial). The span is floored at
//!    a depth ratio of 1.4 ([`MIN_SPAN`]), widened about its own middle
//!    (so it always holds the span), so a nearly flat scene (a copy stand, a face against a
//!    wall, a facade) is a narrow band about the middle rather than its
//!    noise stretched over 0 to 1. The map is per frame: a slider's
//!    value is relative to that frame's own range, not a distance.
//! 4. **The edge** ([`upsample`]): the map brought to the raster's size
//!    and snapped to the picture's edges by the guided filter against
//!    its luma ([`crate::refine`]), the window 8 texels at 2048 as the
//!    trial measured, which doubles the model's edge band to about 20
//!    px: a feather for a mask. A lens blur wants an edge that does not
//!    mix and will need its own step.
//!
//! The design and the trial are in the notes, the Depth mask's
//! sections.

use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

use crate::image::{IMAGENET_MEAN, IMAGENET_STD, Mask, Rgb8};
use crate::registry::{DEPTH, core_ml_file};
use crate::runtime::{self, Error, Loaded, Provider, Result};
use crate::store::Store;

/// The input's long side, DA3's `process_res`.
pub const LONG_SIDE: usize = 504;
/// The ViT's patch: both sides are multiples of it.
pub const PATCH: usize = 14;
/// The sky score DA3 calls sky, and the span the map blends it over.
pub const SKY: f32 = 0.3;
pub const SKY_FROM: f32 = 0.2;
pub const SKY_TO: f32 = 0.4;
/// The ground's percentiles the map spans.
pub const NEAR_PERCENTILE: f32 = 0.01;
pub const FAR_PERCENTILE: f32 = 0.99;
/// DA3 Metric's canonical focal length: metres are `focal_px * depth /
/// METRIC_FOCAL`.
pub const METRIC_FOCAL: f32 = 300.0;
/// The guided filter's window and regularizer at a 2048 long side.
pub const EDGE_RADIUS: f32 = 8.0;
pub const EDGE_EPS: f32 = 1e-3;
/// Fewer ground pixels than this and the map spans every pixel: a
/// frame the model calls all sky (DA3's own rule is ten).
const MIN_GROUND: usize = 10;
/// The narrowest span the map takes, in log depth: a ratio of 1.4.
/// Over a flat field DA3's log depth wanders a few percent, which
/// stays under a tenth of this band, while a subject an arm's length
/// before a wall a metre or so behind (a ratio of 1.4 or more) still
/// gets the whole range. ln 1.3 would let a flat facade's noise fill a
/// fifth of it; ln 1.5 would start to flatten a head-and-shoulders
/// portrait against a near backdrop.
pub const MIN_SPAN: f32 = 0.336_472_2; // ln 1.4

/// The model's input size for a picture `width` by `height`, as
/// `(width, height)`: the long side scaled to [`LONG_SIDE`] and each
/// side rounded half to even (Python's `round`), then each to the
/// nearest multiple of [`PATCH`] (up on a tie), as DA3's
/// `upper_bound_resize` does.
pub fn input_size(width: usize, height: usize) -> (usize, usize) {
    let long = width.max(height).max(1) as f64;
    let scale = LONG_SIDE as f64 / long;
    let side = |v: usize| {
        let v = ((v as f64 * scale).round_ties_even() as usize).max(1);
        let down = v / PATCH * PATCH;
        let up = down + PATCH;
        if up - v <= v - down {
            up
        } else {
            down.max(PATCH)
        }
    };
    (side(width), side(height))
}

/// A picture made ready for the model.
pub struct Input {
    /// `3 × height × width`, channels planar, ImageNet-normalized.
    pub planes: Vec<f32>,
    pub width: usize,
    pub height: usize,
}

/// `image` as the model wants it ([`input_size`], an area average down,
/// linear up, then `(v / 255 - mean) / std`). `image` is 8-bit sRGB as
/// encoded, the default display render the learned masks see: never
/// the linear working space, and never a buffer through the monitor's
/// profile. The model was trained on such pictures.
pub fn prepare(image: &Rgb8) -> Input {
    let (width, height) = input_size(image.width, image.height);
    let resized = resample(&image.data, image.width, image.height, width, height);
    let n = width * height;
    let mut planes = vec![0.0f32; 3 * n];
    for (i, px) in resized.as_chunks::<3>().0.iter().enumerate() {
        for c in 0..3 {
            planes[c * n + i] = (px[c] / 255.0 - IMAGENET_MEAN[c]) / IMAGENET_STD[c];
        }
    }
    Input {
        planes,
        width,
        height,
    }
}

/// Each output sample's source samples and weights along one axis of
/// `from` samples resized to `to`: the area each output sample covers
/// when shrinking, the two nearest when growing.
fn taps(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = from as f64 / to as f64;
    (0..to)
        .map(|o| {
            if scale >= 1.0 {
                let (a, b) = (o as f64 * scale, (o + 1) as f64 * scale);
                let lo = a.floor() as usize;
                let hi = (b.ceil() as usize).min(from);
                let weights: Vec<f32> = (lo..hi)
                    .map(|i| ((b.min(i as f64 + 1.0) - a.max(i as f64)) / scale) as f32)
                    .collect();
                (lo, weights)
            } else {
                let c = ((o as f64 + 0.5) * scale - 0.5).clamp(0.0, (from - 1) as f64);
                let lo = c.floor() as usize;
                let t = (c - lo as f64) as f32;
                if lo + 1 < from {
                    (lo, vec![1.0 - t, t])
                } else {
                    (lo, vec![1.0])
                }
            }
        })
        .collect()
}

/// Three-channel interleaved `src` (`w` × `h`) resized to `nw` × `nh`,
/// rows then columns ([`taps`]). Bytes are read as they are, so a
/// full-resolution frame is never copied to floats whole.
fn resample<T: Copy + Into<f32>>(src: &[T], w: usize, h: usize, nw: usize, nh: usize) -> Vec<f32> {
    let xt = taps(w, nw);
    let yt = taps(h, nh);
    let mut rows = vec![0.0f32; h * nw * 3];
    for y in 0..h {
        let row = &src[y * w * 3..(y + 1) * w * 3];
        for (x, (lo, weights)) in xt.iter().enumerate() {
            let out = &mut rows[(y * nw + x) * 3..(y * nw + x) * 3 + 3];
            for (k, wt) in weights.iter().enumerate() {
                for c in 0..3 {
                    out[c] += row[(lo + k) * 3 + c].into() * wt;
                }
            }
        }
    }
    let mut out = vec![0.0f32; nh * nw * 3];
    for (y, (lo, weights)) in yt.iter().enumerate() {
        let line = &mut out[y * nw * 3..(y + 1) * nw * 3];
        for (k, wt) in weights.iter().enumerate() {
            let row = &rows[(lo + k) * nw * 3..(lo + k + 1) * nw * 3];
            for (o, v) in line.iter_mut().zip(row) {
                *o += v * wt;
            }
        }
    }
    out
}

/// The model's answer for one picture, at the input's size.
#[derive(Debug, Clone, PartialEq)]
pub struct Raw {
    pub width: usize,
    pub height: usize,
    /// Positive, far large, DA3's canonical depth.
    pub depth: Vec<f32>,
    /// The sky score, about 0 to 1.3; [`SKY`] and over is sky.
    pub sky: Vec<f32>,
}

impl Raw {
    /// The answer when it can be one: a card out of memory answers with
    /// nothing rather than an error (the denoiser's lesson), so a depth
    /// that is not finite and positive, or a sky that is not finite, is
    /// refused.
    pub fn plausible(self) -> Result<Self> {
        if self.depth.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return Err(Error::Implausible(
                "the depth is not finite and positive".into(),
            ));
        }
        if self.sky.iter().any(|v| !v.is_finite()) {
            return Err(Error::Implausible("the sky score is not finite".into()));
        }
        Ok(self)
    }

    /// Metres, for a focal length of `focal_px` pixels at the input's
    /// size (the lens's focal length over the sensor's width, times
    /// [`Raw::width`]).
    pub fn metric(&self, focal_px: f32) -> Vec<f32> {
        self.depth
            .iter()
            .map(|d| focal_px * d / METRIC_FOCAL)
            .collect()
    }

    /// How much of each pixel the map takes as sky: 0 below
    /// [`SKY_FROM`], 1 from [`SKY_TO`], smoothly between.
    pub fn sky_weight(&self) -> Vec<f32> {
        self.sky.iter().map(|&s| sky_weight(s)).collect()
    }

    /// The map for a range: near 0, far 1 (see the module's notes). An
    /// empty answer gives an empty map.
    pub fn normalized(&self) -> Mask {
        let n = self.width * self.height;
        if n == 0 || self.depth.len() != n || self.sky.len() != n {
            return Mask::new(0, 0, Vec::new());
        }
        let log: Vec<f32> = self.depth.iter().map(|d| d.max(1e-6).ln()).collect();
        let mut ground: Vec<f32> = log
            .iter()
            .zip(&self.sky)
            .filter(|(_, s)| **s < SKY)
            .map(|(l, _)| *l)
            .collect();
        if ground.len() < MIN_GROUND {
            ground = log.clone();
        }
        ground.sort_unstable_by(f32::total_cmp);
        let mut near = quantile(&ground, NEAR_PERCENTILE);
        let mut far = quantile(&ground, FAR_PERCENTILE);
        if far - near < MIN_SPAN {
            // The middle of the span, not the median: the band then
            // holds the whole span, and meets the unfloored map at the
            // floor.
            let middle = (near + far) / 2.0;
            near = middle - MIN_SPAN / 2.0;
            far = middle + MIN_SPAN / 2.0;
        }
        let span = far - near;
        let data = log
            .iter()
            .zip(&self.sky)
            .map(|(l, &s)| {
                let n = ((l - near) / span).clamp(0.0, 1.0);
                n + (1.0 - n) * sky_weight(s)
            })
            .collect();
        Mask::new(self.width, self.height, data)
    }

    /// The answer as half floats keep it: each depth and sky score
    /// rounded to the nearest `f16`, so an answer just made and one read
    /// back from the cache ([`Raw::to_f16_bits`]) are the same bits, and
    /// a lens blur on the one is the blur on the other. A depth past
    /// `f16`'s range clamps to its largest; one below its smallest
    /// normal to that, so a positive depth stays positive.
    pub fn through_f16(&self) -> Self {
        let depth = |v: f32| {
            if v.is_finite() && v > 0.0 {
                half::f16::from_f32(v.clamp(F16_LEAST, F16_MOST)).to_f32()
            } else {
                v
            }
        };
        let sky = |v: f32| half::f16::from_f32(v).to_f32();
        Self {
            width: self.width,
            height: self.height,
            depth: self.depth.iter().map(|&v| depth(v)).collect(),
            sky: self.sky.iter().map(|&v| sky(v)).collect(),
        }
    }

    /// The answer as `f16` bit patterns, the depth's rows then the sky's:
    /// `2 × height` rows of `width`, for a 16-bit raster on disk. A
    /// misshapen answer gives none.
    pub fn to_f16_bits(&self) -> Option<Vec<u16>> {
        let n = self.width * self.height;
        if n == 0 || self.depth.len() != n || self.sky.len() != n {
            return None;
        }
        let kept = self.through_f16();
        Some(
            kept.depth
                .iter()
                .chain(&kept.sky)
                .map(|&v| half::f16::from_f32(v).to_bits())
                .collect(),
        )
    }

    /// [`Raw::to_f16_bits`] read back: `width` by `rows / 2`, or none
    /// where the bits are not two whole planes.
    pub fn from_f16_bits(width: usize, rows: usize, bits: &[u16]) -> Option<Self> {
        if width == 0 || rows == 0 || !rows.is_multiple_of(2) || bits.len() != width * rows {
            return None;
        }
        let height = rows / 2;
        let n = width * height;
        let value = |b: &u16| half::f16::from_bits(*b).to_f32();
        Some(Self {
            width,
            height,
            depth: bits[..n].iter().map(value).collect(),
            sky: bits[n..].iter().map(value).collect(),
        })
    }

    /// Disparity for a lens blur: `q = z_near / z`, 1 at the near plane
    /// and falling to 0 at infinity, where `z_near` is the
    /// [`NEAR_PERCENTILE`] of the ground's depths (the pixels DA3 does
    /// not call sky), and the sky taken to infinity by its weight
    /// ([`sky_weight`]): `q · (1 − w)`. Inverse depth, not the Depth
    /// mask's log: a circle of confusion is linear in it, and the scale
    /// the model does not know (the focal length) divides out.
    ///
    /// The edges, each defined: a pixel nearer than `z_near` (under the
    /// percentile) clamps to 1; a flat wall, one depth over the frame,
    /// is 1 everywhere; a depth that is not finite and positive (NaN,
    /// zero, negative, infinite: never a model's answer, which
    /// [`Raw::plausible`] refuses, but a cache or a test may hold one)
    /// is taken as unknown, left out of the percentile, and given 0, as
    /// far as the sky; a sky score that is not finite counts as ground.
    /// Fewer than ten ground pixels (a frame the model calls all sky)
    /// and `z_near` is every valid pixel's percentile, the sky's weight
    /// then taking the frame to 0; no valid pixel at all, and every `q`
    /// is 0. An empty or misshapen answer gives an empty map.
    pub fn disparity(&self) -> Mask {
        let n = self.width * self.height;
        if n == 0 || self.depth.len() != n || self.sky.len() != n {
            return Mask::new(0, 0, Vec::new());
        }
        let valid = |d: f32| d.is_finite() && d > 0.0;
        let weight = |s: f32| if s.is_finite() { sky_weight(s) } else { 0.0 };
        let mut ground: Vec<f32> = self
            .depth
            .iter()
            .zip(&self.sky)
            .filter(|(d, s)| valid(**d) && !(s.is_finite() && **s >= SKY))
            .map(|(d, _)| *d)
            .collect();
        if ground.len() < MIN_GROUND {
            ground = self.depth.iter().copied().filter(|d| valid(*d)).collect();
        }
        if ground.is_empty() {
            return Mask::new(self.width, self.height, vec![0.0; n]);
        }
        ground.sort_unstable_by(f32::total_cmp);
        let near = quantile(&ground, NEAR_PERCENTILE);
        let data = self
            .depth
            .iter()
            .zip(&self.sky)
            .map(|(&d, &s)| {
                if !valid(d) {
                    return 0.0;
                }
                (near / d).min(1.0) * (1.0 - weight(s))
            })
            .collect();
        Mask::new(self.width, self.height, data)
    }
}

/// The least and the most depth `f16` keeps as a positive normal number.
const F16_LEAST: f32 = 6.103_515_6e-5;
const F16_MOST: f32 = 65504.0;

/// [`Raw::sky_weight`] for one score.
pub fn sky_weight(score: f32) -> f32 {
    let t = ((score - SKY_FROM) / (SKY_TO - SKY_FROM)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The `q` quantile of `sorted`, linear between ranks as numpy's
/// default.
fn quantile(sorted: &[f32], q: f32) -> f32 {
    let at = (sorted.len() - 1) as f32 * q;
    let lo = at.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (at - lo as f32)
}

/// `map` at `width` × `height`, snapped to the edges of `guide` (a luma
/// plane that size, [`Rgb8::luma`]): bilinear, then the guided filter
/// with its window scaled from [`EDGE_RADIUS`] at a 2048 long side. A
/// guide of another size is refused.
pub fn upsample(map: &Mask, guide: &[f32], width: usize, height: usize) -> Result<Mask> {
    if guide.len() != width * height || map.data.is_empty() {
        return Err(Error::Shape(format!(
            "a guide of {} values for {width} by {height}, a map of {}",
            guide.len(),
            map.data.len()
        )));
    }
    let long = width.max(height) as f32;
    let radius = (EDGE_RADIUS * long / 2048.0).round().max(1.0) as usize;
    Ok(crate::refine(map, guide, width, height, radius, EDGE_EPS))
}

/// The map in 16 bits, 0 to 65535, for a raster: a fade of 0.02 over
/// 8 bits would be five levels and band.
pub fn to_u16(map: &Mask) -> Vec<u16> {
    map.data
        .iter()
        .map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16)
        .collect()
}

/// The DA3 session.
pub struct Depth {
    runs: Runs,
    /// The input size a Core ML session was compiled for; `None` on a
    /// provider that takes any.
    fixed: Option<(usize, usize)>,
    /// The pixels of the largest input run, the warm-up's to begin with
    /// ([`Depth::largest`]).
    largest: usize,
}

/// What answers a picture: the model, or in a test nothing but the
/// provider it was loaded on ([`load_by_test`]).
enum Runs {
    Model(Loaded),
    #[cfg(any(test, feature = "testing"))]
    ByTest(Provider),
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// The providers each load of a test's thread was given, once it
    /// loads no model ([`load_by_test`]).
    static LOADS_BY_TEST: std::cell::RefCell<Option<Vec<Vec<Provider>>>> =
        const { std::cell::RefCell::new(None) };
}

/// From here on [`Depth::load`] on this thread loads no model and takes
/// the first provider it is given, its answers a flat wall: for a test
/// of where the model is loaded, and when.
#[cfg(any(test, feature = "testing"))]
pub fn load_by_test() {
    LOADS_BY_TEST.with(|l| *l.borrow_mut() = Some(Vec::new()));
}

/// Whether this thread's loads load no model ([`load_by_test`]).
#[cfg(any(test, feature = "testing"))]
pub fn loads_are_by_test() -> bool {
    LOADS_BY_TEST.with(|l| l.borrow().is_some())
}

/// The providers each load since this was last asked was given.
#[cfg(any(test, feature = "testing"))]
pub fn take_loads_by_test() -> Vec<Vec<Provider>> {
    LOADS_BY_TEST.with(|l| {
        l.borrow_mut()
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    })
}

impl Depth {
    /// Load from the store on the first provider that runs it. `size`
    /// is the input's ([`input_size`]): Core ML compiles for it alone
    /// (opening the fp16 file where the store has it, as the denoiser
    /// does), every other provider takes any size, and the warm run is
    /// at it on each.
    pub fn load(store: &Store, providers: &[Provider], size: (usize, usize)) -> Result<Self> {
        if !store.have(&DEPTH) {
            return Err(Error::Missing(DEPTH.name));
        }
        #[cfg(any(test, feature = "testing"))]
        if LOADS_BY_TEST.with(|l| {
            let mut l = l.borrow_mut();
            l.as_mut().map(|l| l.push(providers.to_vec())).is_some()
        }) {
            return Ok(Self {
                runs: Runs::ByTest(providers[0]),
                fixed: None,
                largest: size.0 * size.1,
            });
        }
        let fp16 = core_ml_file(&DEPTH).zip(store.core_ml_path(&DEPTH));
        let (core_ml, hash) = crate::denoise::core_ml_plan(
            DEPTH.files[0].sha256,
            fp16,
            providers.contains(&Provider::CoreMl),
            |both| runtime::remembered_failure(store.root(), both, Provider::CoreMl, providers),
        );
        let remember = runtime::Remembered {
            store_root: store.root(),
            model: DEPTH.id,
            hash: &hash,
        };
        let (w, h) = size;
        let loaded = runtime::open_fixed(
            &store.path(&DEPTH, &DEPTH.files[0]),
            core_ml.as_deref(),
            GraphOptimizationLevel::Level3,
            providers,
            Some(remember),
            &[("height", h as i64), ("width", w as i64)],
            |s| {
                let zeros = Tensor::from_array(([1usize, 3, h, w], vec![0.0f32; 3 * h * w]))?;
                s.run(ort::inputs!["image" => zeros])?;
                Ok(())
            },
        )?;
        let fixed = (loaded.provider == Provider::CoreMl).then_some(size);
        Ok(Self {
            runs: Runs::Model(loaded),
            fixed,
            largest: w * h,
        })
    }

    pub fn provider(&self) -> Provider {
        match &self.runs {
            Runs::Model(loaded) => loaded.provider,
            #[cfg(any(test, feature = "testing"))]
            Runs::ByTest(provider) => *provider,
        }
    }

    /// The pixels of the largest input the session has run, its warm-up's
    /// before any: one no larger finds its buffers made.
    pub fn largest(&self) -> usize {
        self.largest
    }

    /// Whether this session runs an input `size` (`(width, height)`):
    /// any on every provider but Core ML, whose session is compiled for
    /// one. A caller with another loads again.
    pub fn takes(&self, size: (usize, usize)) -> bool {
        self.fixed.is_none_or(|f| f == size)
    }

    /// The model on a prepared input.
    pub fn run(&mut self, input: Input) -> Result<Raw> {
        let (w, h) = (input.width, input.height);
        if input.planes.len() != 3 * w * h || w % PATCH != 0 || h % PATCH != 0 {
            return Err(Error::Shape(format!(
                "{} input values at {w} by {h}",
                input.planes.len()
            )));
        }
        if !self.takes((w, h)) {
            return Err(Error::Shape(format!(
                "{w} by {h}, on a session compiled for {:?}",
                self.fixed
            )));
        }
        self.largest = self.largest.max(w * h);
        // One arm only outside tests and without `testing`: with either there is
        // a second to match.
        #[allow(clippy::infallible_destructuring_match)]
        let loaded = match &mut self.runs {
            Runs::Model(loaded) => loaded,
            #[cfg(any(test, feature = "testing"))]
            Runs::ByTest(_) => {
                return Ok(Raw {
                    width: w,
                    height: h,
                    depth: vec![1.0; w * h],
                    sky: vec![0.0; w * h],
                });
            }
        };
        let tensor = Tensor::from_array(([1usize, 3, h, w], input.planes))?;
        let outputs = loaded.session.run(ort::inputs!["image" => tensor])?;
        let (shape, depth) = outputs["depth"].try_extract_tensor::<f32>()?;
        if depth.len() != w * h {
            return Err(Error::Shape(format!("depth {shape}")));
        }
        let (shape, sky) = outputs["sky"].try_extract_tensor::<f32>()?;
        if sky.len() != w * h {
            return Err(Error::Shape(format!("sky {shape}")));
        }
        Raw {
            width: w,
            height: h,
            depth: depth.to_vec(),
            sky: sky.to_vec(),
        }
        .plausible()
    }

    /// The model's answer for `image` ([`prepare`], then [`Depth::run`]).
    pub fn raw(&mut self, image: &Rgb8) -> Result<Raw> {
        self.run(prepare(image))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_input_is_504_long_in_multiples_of_14() {
        // 3:2 both ways, 4:3, 16:9, square, as the model code sizes them.
        assert_eq!(input_size(2048, 1365), (504, 336));
        assert_eq!(input_size(1365, 2048), (336, 504));
        assert_eq!(input_size(6000, 4000), (504, 336));
        assert_eq!(input_size(2048, 1536), (504, 378));
        assert_eq!(input_size(1920, 1080), (504, 280));
        assert_eq!(input_size(1000, 1000), (504, 504));
        // A tie goes up: 504 x 0.5 = 252 = 18 x 14 exactly; 259 is a
        // tie between 252 and 266.
        assert_eq!(input_size(504, 252), (504, 252));
        assert_eq!(input_size(504, 259), (504, 266));
        // Never below one patch, and a small picture is enlarged.
        assert_eq!(input_size(4000, 10), (504, 14));
        assert_eq!(input_size(252, 168), (504, 336));
        // Half to even, as Python's round: 41 halved is 20.5, which is
        // 20 there (then 14), where half away from zero gives 21 (28).
        assert_eq!(input_size(1008, 41), (504, 14));
        // The masks' preview widths land where they did.
        assert_eq!(input_size(4096, 2731), (504, 336));
        assert_eq!(input_size(4096, 3072), (504, 378));
        assert_eq!(input_size(2730, 4096), (336, 504));
        for (w, h) in [(7008, 4672), (5184, 3888), (8256, 5504), (3, 2)] {
            let (iw, ih) = input_size(w, h);
            assert!(iw % PATCH == 0 && ih % PATCH == 0 && iw.max(ih) == LONG_SIDE);
        }
    }

    /// The area average is the mean over each output pixel's footprint:
    /// a 2x2 checker of 0 and 255 halved is flat grey, a ramp keeps its
    /// mean, and a flat picture enlarged stays flat.
    #[test]
    fn the_resample_averages_each_footprint() {
        let (w, h) = (8usize, 4usize);
        let checker: Vec<f32> = (0..w * h)
            .flat_map(|i| {
                let v = if (i % w + i / w) % 2 == 0 { 0.0 } else { 255.0 };
                [v, v, v]
            })
            .collect();
        let half = resample(&checker, w, h, 4, 2);
        assert!(half.iter().all(|v| (v - 127.5).abs() < 1e-3), "{half:?}");
        // A third: footprints of 2.67 pixels, fractional weights.
        let ramp: Vec<f32> = (0..8).flat_map(|x| [x as f32; 3]).collect();
        let third = resample(&ramp, 8, 1, 3, 1);
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        assert!((mean(&third) - mean(&ramp)).abs() < 1e-4);
        assert!((third[0] - (0.0 + 1.0 + 2.0 * (2.0 / 3.0)) / (8.0 / 3.0)).abs() < 1e-4);
        let flat = vec![40.0f32; 3 * 3 * 2];
        assert!(
            resample(&flat, 3, 2, 7, 5)
                .iter()
                .all(|v| (v - 40.0).abs() < 1e-4)
        );
    }

    #[test]
    fn the_input_is_planar_and_imagenet_normalized() {
        // A red half and a blue half, 1008 x 672: halved to 504 x 336.
        let (w, h) = (1008usize, 672usize);
        let data: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                if i % w < w / 2 {
                    [255, 0, 0]
                } else {
                    [0, 0, 255]
                }
            })
            .collect();
        let input = prepare(&Rgb8::new(w, h, data));
        assert_eq!((input.width, input.height), (504, 336));
        let n = 504 * 336;
        assert_eq!(input.planes.len(), 3 * n);
        let at = |c: usize, x: usize, y: usize| input.planes[c * n + y * 504 + x];
        let norm = |v: f32, c: usize| (v - IMAGENET_MEAN[c]) / IMAGENET_STD[c];
        assert!((at(0, 10, 5) - norm(1.0, 0)).abs() < 1e-5);
        assert!((at(2, 10, 5) - norm(0.0, 2)).abs() < 1e-5);
        assert!((at(0, 400, 300) - norm(0.0, 0)).abs() < 1e-5);
        assert!((at(2, 400, 300) - norm(1.0, 2)).abs() < 1e-5);
    }

    /// A made-up answer: a ground plane receding up the frame from 1 to
    /// 50 (log-even), a near box at 0.5 over a tenth of it, and sky
    /// above a horizon, its score ramping across 0.1 to 0.5 over three
    /// rows the model puts at middle distance, as at a hazy skyline.
    fn scene() -> Raw {
        let (w, h) = (40usize, 30usize);
        let mut depth = vec![0.0f32; w * h];
        let mut sky = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let t = 1.0 - y as f32 / (h - 1) as f32;
                depth[i] = 50f32.powf(t);
                if (5..8).contains(&y) {
                    depth[i] = 50f32.sqrt();
                }
                if (14..26).contains(&x) && y >= 20 {
                    depth[i] = 0.5;
                }
                sky[i] = match y {
                    0..5 => 1.1,
                    5 => 0.5,
                    6 => 0.3,
                    7 => 0.1,
                    _ => 0.0,
                };
            }
        }
        Raw {
            width: w,
            height: h,
            depth,
            sky,
        }
    }

    #[test]
    fn the_map_is_near_0_far_1_and_the_sky_farthest() {
        let raw = scene();
        let map = raw.normalized();
        let (w, h) = (raw.width, raw.height);
        assert_eq!((map.width, map.height), (w, h));
        assert!(map.data.iter().all(|v| (0.0..=1.0).contains(v)));
        // Sky is 1; the near box is 0; the ground in between grows
        // with its depth.
        for y in 0..5 {
            assert_eq!(map.at(3, y), 1.0);
        }
        assert_eq!(map.at(20, 25), 0.0);
        for y in 9..h - 1 {
            assert!(map.at(3, y) >= map.at(3, y + 1), "row {y}");
        }
        // Log depth: equal ratios of depth are equal steps of the map,
        // on the ground away from the clamps.
        let step = |y: usize| map.at(3, y) - map.at(3, y + 1);
        assert!(
            (step(12) - step(22)).abs() < 1e-4,
            "{} {}",
            step(12),
            step(22)
        );
        // One depth, one value: the box is flat.
        assert!((14..26).all(|x| map.at(x, 22) == map.at(14, 22)));
    }

    /// The sky's blend is soft: the score's ramp gives a ramp in the
    /// map, not a jump at DA3's 0.3; and a score a hair either side of
    /// the threshold moves the map a hair, where DA3's own clamp would
    /// move it to the far end.
    #[test]
    fn the_sky_clamp_is_soft() {
        assert_eq!(sky_weight(0.0), 0.0);
        assert_eq!(sky_weight(SKY_FROM), 0.0);
        assert_eq!(sky_weight(SKY_TO), 1.0);
        assert_eq!(sky_weight(1.3), 1.0);
        assert!((sky_weight(SKY) - 0.5).abs() < 1e-6);
        let mut a = scene();
        let mut b = scene();
        let i = 20 * a.width + 3;
        a.sky[i] = SKY - 1e-3;
        b.sky[i] = SKY + 1e-3;
        let (ma, mb) = (a.normalized(), b.normalized());
        assert!((mb.data[i] - ma.data[i]).abs() < 0.01);
        assert!(ma.data[i] > 0.3 && ma.data[i] < 0.95, "{}", ma.data[i]);
        // The horizon's rows: 0.5 sky, 0.3 half, 0.1 none.
        let map = scene().normalized();
        let (r5, r6, r7) = (map.at(3, 5), map.at(3, 6), map.at(3, 7));
        assert_eq!(r5, 1.0);
        assert!(r7 < r6 && r6 < r5, "{r7} {r6} {r5}");
    }

    /// The span is the ground's: a few nearer pixels than the 1st
    /// percentile clamp to 0 without squeezing the rest, and the sky's
    /// depth, however far, does not stretch it.
    #[test]
    fn the_span_is_the_grounds_percentiles() {
        let mut raw = scene();
        let before = raw.normalized();
        // Three pixels very near (under 1 percent of 1200), and the sky
        // a thousand times farther.
        for i in [600, 601, 602] {
            raw.depth[i] = 1e-3;
        }
        for v in raw.depth[..5 * raw.width].iter_mut() {
            *v = 5e4;
        }
        let after = raw.normalized();
        assert_eq!(after.data[600], 0.0);
        let moved = (0..raw.depth.len())
            .filter(|i| ![600, 601, 602].contains(i))
            .map(|i| (after.data[i] - before.data[i]).abs())
            .fold(0.0f32, f32::max);
        assert!(moved < 0.02, "{moved}");
        // All sky: the span is every pixel's.
        let all = Raw {
            sky: vec![1.0; 1200],
            ..scene()
        };
        assert!(all.normalized().data.iter().all(|v| *v == 1.0));
    }

    /// A nearly flat frame, every depth within 1 percent of 2 (a copy
    /// stand, a facade), is a narrow band about the middle, not its
    /// noise stretched over 0 to 1; and its order is kept.
    #[test]
    fn a_flat_scene_is_a_narrow_band_about_the_middle() {
        let (w, h) = (40usize, 30usize);
        let depth: Vec<f32> = (0..w * h)
            .map(|i| 2.0 * (1.0 + 0.01 * ((i * 37 % 201) as f32 / 100.0 - 1.0)))
            .collect();
        let raw = Raw {
            width: w,
            height: h,
            depth,
            sky: vec![0.0; w * h],
        };
        let map = raw.normalized();
        let (lo, hi) = map
            .data
            .iter()
            .fold((1.0f32, 0.0f32), |(a, b), &v| (a.min(v), b.max(v)));
        // ln(1.01 / 0.99) over ln 1.4 is 6 percent of the range.
        assert!(lo > 0.45 && hi < 0.55, "{lo} {hi}");
        assert!(hi - lo > 0.05 && hi - lo < 0.07, "{}", hi - lo);
        let mut order: Vec<usize> = (0..w * h).collect();
        order.sort_by(|&i, &j| raw.depth[i].total_cmp(&raw.depth[j]));
        assert!(order.windows(2).all(|p| map.data[p[0]] <= map.data[p[1]]));
        // A frame just wider than the floor spans 0 to 1 as before.
        let wide = Raw {
            depth: (0..w * h)
                .map(|i| 2.0 * 1.5f32.powf(i as f32 / (w * h - 1) as f32))
                .collect(),
            ..raw.clone()
        };
        let m = wide.normalized();
        assert!(m.data[5] < 0.01 && m.data[w * h - 5] > 0.99);
    }

    /// A frame mostly one depth (a wall over 70 percent) with the rest
    /// receding behind it: just over and just under the floor, the
    /// maps are nearly the same, the wall near 0 in both, the far end
    /// near 1, nothing jumping as the floor takes over.
    #[test]
    fn the_floor_meets_the_unfloored_map() {
        let (w, h) = (40usize, 30usize);
        let frame = |span: f32| Raw {
            width: w,
            height: h,
            depth: (0..w * h)
                .map(|i| {
                    let t = i as f32 / (w * h - 1) as f32;
                    2.0 * (span * ((t - 0.7) / 0.3).max(0.0)).exp()
                })
                .collect(),
            sky: vec![0.0; w * h],
        };
        let over = frame(MIN_SPAN * 1.08).normalized();
        let under = frame(MIN_SPAN).normalized();
        let worst = over
            .data
            .iter()
            .zip(&under.data)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 0.05, "{worst}");
        for map in [&over, &under] {
            assert!(map.data[100] < 0.02, "the wall is near: {}", map.data[100]);
            assert!(map.data[w * h - 20] > 0.95);
        }
    }

    #[test]
    fn an_empty_or_misshapen_answer_is_an_empty_map() {
        let raw = Raw {
            width: 0,
            height: 0,
            depth: Vec::new(),
            sky: Vec::new(),
        };
        assert!(raw.normalized().data.is_empty());
        let short = Raw {
            sky: vec![0.0; 5],
            ..scene()
        };
        assert!(short.normalized().data.is_empty());
        let mut long = scene();
        long.depth.push(1.0);
        assert!(long.normalized().data.is_empty());
    }

    #[test]
    fn metric_depth_is_focal_times_depth_over_300() {
        let raw = scene();
        let m = raw.metric(600.0);
        for (d, m) in raw.depth.iter().zip(&m) {
            assert!((m - 2.0 * d).abs() <= 1e-5 * m.abs().max(1.0));
        }
    }

    #[test]
    fn an_answer_that_cannot_be_one_is_refused() {
        assert!(scene().plausible().is_ok());
        let mut nan = scene();
        nan.depth[3] = f32::NAN;
        assert!(matches!(nan.plausible(), Err(Error::Implausible(_))));
        let mut zero = scene();
        zero.depth[3] = 0.0;
        assert!(matches!(zero.plausible(), Err(Error::Implausible(_))));
        let mut sky = scene();
        sky.sky[3] = f32::INFINITY;
        assert!(matches!(sky.plausible(), Err(Error::Implausible(_))));
    }

    /// The map at the raster's size follows the picture's edge: a step
    /// in depth, a 32-texel ramp once enlarged, is steep again where
    /// the picture has its edge; and a flat map stays flat.
    #[test]
    fn the_map_is_upsampled_onto_the_pictures_edges() {
        // The model's map, 64 x 2: near left of texel 32, far right.
        let map = Mask::new(
            64,
            2,
            (0..128)
                .map(|i| if i % 64 < 32 { 0.0 } else { 1.0 })
                .collect(),
        );
        // The picture at 2048 x 64, its edge where the step lands.
        let (w, h) = (2048usize, 64usize);
        let guide: Vec<f32> = (0..w * h)
            .map(|i| if i % w < 1024 { 0.2 } else { 0.8 })
            .collect();
        let up = upsample(&map, &guide, w, h).unwrap();
        assert_eq!((up.width, up.height), (w, h));
        assert!(up.data.iter().all(|v| (0.0..=1.0).contains(v)));
        let plain = map.resampled(w, h);
        let before = plain.at(1028, 32) - plain.at(1019, 32);
        let after = up.at(1028, 32) - up.at(1019, 32);
        assert!(after > before + 0.1, "before {before} after {after}");
        let flat = Mask::new(64, 2, vec![0.4; 128]);
        assert!(
            upsample(&flat, &guide, w, h)
                .unwrap()
                .data
                .iter()
                .all(|v| (v - 0.4).abs() < 1e-3)
        );
        // A guide of another size, or no map, is refused, not a panic.
        assert!(matches!(
            upsample(&map, &guide[1..], w, h),
            Err(Error::Shape(_))
        ));
        assert!(matches!(
            upsample(&Mask::new(0, 0, Vec::new()), &guide, w, h),
            Err(Error::Shape(_))
        ));
    }

    /// Disparity is the near plane over the depth: the near box at the
    /// 1st percentile is 1, a ground twice as far is a half, the sky 0,
    /// and the horizon's soft sky blends toward 0 by its weight.
    #[test]
    fn disparity_is_the_near_plane_over_the_depth() {
        let raw = scene();
        let q = raw.disparity();
        assert_eq!((q.width, q.height), (raw.width, raw.height));
        assert!(q.data.iter().all(|v| (0.0..=1.0).contains(v)));
        // The box at 0.5 is the nearest tenth: the 1st percentile.
        assert_eq!(q.at(20, 25), 1.0);
        for y in 0..5 {
            assert_eq!(q.at(3, y), 0.0, "sky row {y}");
        }
        // The ground: 0.5 over its depth, inverse, so twice the depth is
        // half the disparity.
        for y in 9..20 {
            let want = 0.5 / raw.depth[y * raw.width + 3];
            assert!((q.at(3, y) - want).abs() < 1e-6, "row {y}");
        }
        // The horizon: 0.5 sky (weight 1) is 0, 0.3 half way, 0.1 none.
        let ground = 0.5 / 50f32.sqrt();
        assert_eq!(q.at(3, 5), 0.0);
        assert!((q.at(3, 6) - ground * 0.5).abs() < 1e-6);
        assert!((q.at(3, 7) - ground).abs() < 1e-6);
    }

    /// The edges of the disparity, each as the doc says: all sky is 0, a
    /// flat wall 1, a depth that is not finite and positive 0 and left
    /// out of the percentile, a sky score that is not finite ground, and
    /// an empty or misshapen answer an empty map.
    #[test]
    fn disparity_s_edges_are_defined() {
        let all_sky = Raw {
            sky: vec![1.0; 1200],
            ..scene()
        };
        assert!(all_sky.disparity().data.iter().all(|v| *v == 0.0));
        let wall = Raw {
            depth: vec![2.5; 1200],
            sky: vec![0.0; 1200],
            ..scene()
        };
        assert!(wall.disparity().data.iter().all(|v| *v == 1.0));
        // Bad depths are 0 and do not move the near plane: the rest is
        // as before, the box still 1.
        let mut bad = scene();
        let before = bad.disparity();
        let spots = [600, 601, 602, 603];
        for (i, v) in spots.iter().zip([f32::NAN, 0.0, -1.0, f32::INFINITY]) {
            bad.depth[*i] = v;
        }
        bad.sky[700] = f32::NAN;
        let after = bad.disparity();
        for i in spots {
            assert_eq!(after.data[i], 0.0, "{i}");
        }
        assert_eq!(after.at(20, 25), 1.0);
        let moved = (0..1200)
            .filter(|i| !spots.contains(i) && *i != 700)
            .map(|i| (after.data[i] - before.data[i]).abs())
            .fold(0.0f32, f32::max);
        assert!(moved < 1e-6, "{moved}");
        assert_eq!(after.data[700], 0.5 / bad.depth[700], "NaN sky is ground");
        // Nothing valid at all: 0 everywhere, no panic.
        let none = Raw {
            depth: vec![f32::NAN; 1200],
            ..scene()
        };
        assert!(none.disparity().data.iter().all(|v| *v == 0.0));
        let empty = Raw {
            width: 0,
            height: 0,
            depth: Vec::new(),
            sky: Vec::new(),
        };
        assert!(empty.disparity().data.is_empty());
        let short = Raw {
            sky: vec![0.0; 5],
            ..scene()
        };
        assert!(short.disparity().data.is_empty());
    }

    /// Disparity is blind to the model's unknown scale: every depth
    /// times a focal length is the same map.
    #[test]
    fn disparity_is_blind_to_scale() {
        let raw = scene();
        let scaled = Raw {
            depth: raw.depth.iter().map(|d| d * 7.3).collect(),
            ..raw.clone()
        };
        let (a, b) = (raw.disparity(), scaled.disparity());
        let worst = a
            .data
            .iter()
            .zip(&b.data)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-5, "{worst}");
    }

    /// Half floats: the bits read back are the answer through `f16`, to
    /// the bit, so the disparity of an answer just made is the one read
    /// from the cache; a depth outside `f16`'s range stays positive and
    /// finite; misshapen bits are refused.
    #[test]
    fn the_answer_round_trips_through_half_floats() {
        let mut raw = scene();
        raw.depth[0] = 1e6;
        raw.depth[1] = 1e-9;
        let bits = raw.to_f16_bits().unwrap();
        assert_eq!(bits.len(), 2 * raw.width * raw.height);
        let back = Raw::from_f16_bits(raw.width, 2 * raw.height, &bits).unwrap();
        let kept = raw.through_f16();
        assert_eq!(back, kept);
        assert_eq!(back.disparity(), kept.disparity());
        assert!(back.depth[..2].iter().all(|d| d.is_finite() && *d > 0.0));
        assert!(back.plausible().is_ok());
        // Within f16's precision of the answer.
        for (a, b) in raw.depth[2..].iter().zip(&kept.depth[2..]) {
            assert!((a - b).abs() <= a * 1e-3, "{a} {b}");
        }
        assert!(Raw::from_f16_bits(raw.width, 2 * raw.height - 1, &bits[1..]).is_none());
        assert!(Raw::from_f16_bits(raw.width, 2 * raw.height, &bits[1..]).is_none());
        assert!(Raw::from_f16_bits(0, 0, &[]).is_none());
        let empty = Raw {
            width: 0,
            height: 0,
            depth: Vec::new(),
            sky: Vec::new(),
        };
        assert!(empty.to_f16_bits().is_none());
    }

    #[test]
    fn the_raster_is_16_bits() {
        let map = Mask::new(4, 1, vec![0.0, 0.5, 1.0, 1.5]);
        assert_eq!(to_u16(&map), vec![0, 32768, 65535, 65535]);
        // A fade of 0.02 is over a thousand levels.
        let a = to_u16(&Mask::new(1, 1, vec![0.40]))[0];
        let b = to_u16(&Mask::new(1, 1, vec![0.42]))[0];
        assert!(b - a > 1000);
    }
}
