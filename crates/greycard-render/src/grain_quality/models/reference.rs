//! A reference grain built to meet every band, and the flaws put into it
//! on purpose so a measurement can be seen to catch each.

use super::PEAK_SD;
use super::noise::blurred;
use crate::grain_quality::measure::{Case, FRAME, GrainColor, Model, Window, luma};
use greycard_core::color::srgb_decode;

/// A flaw put into the reference on purpose, each for the measurement
/// that must catch it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flaw {
    None,
    /// Uniform: the grain's strength rises and falls over a field eight
    /// times its size: clumps and thin patches, as issue 594 has them.
    Clumps,
    /// Uniform: a field eight times the grain's size added to it: blotches.
    Blotches,
    /// Gaussian: the field cubed: mostly near nothing, now and then a spike.
    Spikes,
    /// Shapeless: half as large again down as across.
    Stretched,
    /// Shapeless: the noise repeats every 32 pixels.
    Tiled,
    /// Shapeless: the field's sign alone: blobs with hard edges.
    HardEdges,
    /// Tonal: as strong at every tone.
    FlatTone,
    /// Mean: without the offset that keeps the mean light, as today's
    /// grain is: the encoding's bend lifts the light of a grained
    /// shadow.
    Encoded,
    /// Scale: drawn at each output pixel's middle, at any size of output.
    PointSampled,
    /// Color, where color grain is asked for: one grain for all three
    /// channels.
    Mono,
    /// Color, where monochrome grain is asked for: color grain, partly
    /// shared, which puts color in it.
    Colored,
    /// Color, whatever is asked for: three grains, one a channel.
    IndependentColorChannels,
    /// Color, whatever is asked for: the grain asked for, stronger in
    /// red and weaker in blue by a twentieth.
    Unbalanced,
}

/// What a grain built to every requirement could look like, for the tests to
/// pass on, so a band is known to be one a grain can meet with all the
/// others: Gaussian white noise on the frame's full-size pixels,
/// blurred by a Gaussian of the Size; the sum of three at sizes apart
/// by the Roughness; partly shared by the channels where color grain is
/// asked for, one for all three where monochrome; averaged over each
/// output pixel; added to the encoded value at a strength that
/// follows the tone, less the offset that keeps the patch's mean light
/// ([`mean_keeping`]). Not a design: it is slow, and it knows nothing
/// of crystals.
#[derive(Debug, Clone, Copy)]
pub struct Reference {
    pub amount: f32,
    /// Thousandths of the frame's width, as [`greycard_edit::Grain::size`].
    pub size: f32,
    /// 0 to 1: how far apart the three sizes are.
    pub roughness: f32,
    pub flaw: Flaw,
}

impl Default for Reference {
    fn default() -> Self {
        Self {
            amount: 1.0,
            size: 0.5,
            roughness: 0.5,
            flaw: Flaw::None,
        }
    }
}

/// The tone weight's rise and fall: `t^RISE (1 - t)^FALL`, peaking
/// at `RISE / (RISE + FALL)`, 0.41, and a third of its peak at 0.1
/// and at 0.8, in the middle of film printed (`greycard-film`'s
/// `tests/grain_tone.rs`); none at black and white, as a print's paper.
const RISE: f32 = 1.4;
const FALL: f32 = 2.0;
/// The channels' correlation of color grain: the middle of the color
/// negatives'.
const RHO: f64 = 0.4;
const TILE: i64 = 32;

impl Reference {
    /// The blur's deviation at full size, pixels.
    fn sigma(&self) -> f64 {
        self.size as f64 * FRAME.0 as f64 / 1000.0 * 0.25
    }

    fn weight(&self, t: f32) -> f32 {
        if self.flaw == Flaw::FlatTone {
            return 1.0;
        }
        let p = RISE / (RISE + FALL);
        let t = t.clamp(0.0, 1.0);
        (t / p).powf(RISE) * ((1.0 - t) / (1.0 - p)).powf(FALL)
    }

    /// Layer `seed` over the full-size pixels `[x0, x0 + n)` by
    /// `[y0, y0 + n)`: white noise blurred by `sigma` across and down,
    /// to a deviation of one.
    fn layer(&self, seed: u32, x0: i64, y0: i64, n: usize, sigma: (f64, f64)) -> Vec<f64> {
        let tile = (self.flaw == Flaw::Tiled).then_some(TILE);
        blurred(seed, x0, y0, n, sigma, tile)
    }

    /// One grain, of deviation one: the Roughness's three sizes summed.
    fn grain(&self, id: u32, x0: i64, y0: i64, n: usize) -> Vec<f64> {
        let a = 0.7 * self.roughness as f64;
        let scales = if a == 0.0 {
            vec![1.0]
        } else {
            vec![(-a).exp(), 1.0, a.exp()]
        };
        let stretch = if self.flaw == Flaw::Stretched {
            1.5
        } else {
            1.0
        };
        let mut sum = vec![0.0; n * n];
        for (j, sc) in scales.iter().enumerate() {
            let sd = self.sigma() * sc;
            let l = self.layer(id * 8 + j as u32, x0, y0, n, (sd, sd * stretch));
            for (s, v) in sum.iter_mut().zip(l) {
                *s += v;
            }
        }
        let norm = (scales.len() as f64).sqrt();
        sum.into_iter().map(|v| v / norm).collect()
    }

    /// The three channels' grain over the full-size pixels, of the
    /// `color` asked for.
    fn field(&self, x0: i64, y0: i64, n: usize, color: GrainColor) -> [Vec<f64>; 3] {
        let rho = match (self.flaw, color) {
            (Flaw::IndependentColorChannels, _) => 0.0,
            (Flaw::Mono, _) => 1.0,
            (Flaw::Colored, _) => RHO,
            (_, GrainColor::Shared) => RHO,
            (_, GrainColor::Mono) => 1.0,
        };
        let shared = self.grain(0, x0, y0, n);
        let mut f = [1, 2, 3].map(|id| {
            if rho == 1.0 {
                shared.clone()
            } else {
                let own = self.grain(id, x0, y0, n);
                shared
                    .iter()
                    .zip(own)
                    .map(|(s, o)| rho.sqrt() * s + (1.0 - rho).sqrt() * o)
                    .collect()
            }
        });
        let slow = || {
            let sd = 8.0 * self.sigma();
            self.layer(100, x0, y0, n, (sd, sd))
        };
        match self.flaw {
            Flaw::Clumps => {
                let slow = slow();
                for c in f.iter_mut() {
                    for (v, s) in c.iter_mut().zip(&slow) {
                        *v *= (1.0 + 0.8 * s) / 1.64f64.sqrt();
                    }
                }
            }
            Flaw::Blotches => {
                let slow = slow();
                for c in f.iter_mut() {
                    for (v, s) in c.iter_mut().zip(&slow) {
                        *v = (*v + 0.6 * s) / 1.36f64.sqrt();
                    }
                }
            }
            Flaw::Spikes => f
                .iter_mut()
                .flatten()
                .for_each(|v| *v = v.powi(3) / 15f64.sqrt()),
            Flaw::HardEdges => f.iter_mut().flatten().for_each(|v| *v = v.signum()),
            Flaw::Unbalanced => {
                for (c, k) in f.iter_mut().zip([1.05, 1.0, 0.95]) {
                    c.iter_mut().for_each(|v| *v *= k);
                }
            }
            _ => {}
        }
        f
    }
}

impl Model for Reference {
    fn name(&self) -> String {
        format!(
            "reference{}: amount {} size {} roughness {}",
            if self.flaw == Flaw::None {
                String::new()
            } else {
                format!(" with {:?} put in", self.flaw)
            },
            self.amount,
            self.size,
            self.roughness
        )
    }

    fn render(&self, w: &Window, tones: &[[f32; 3]], case: Case) -> Vec<Vec<[f32; 3]>> {
        let k = (FRAME.0 / w.frame.0) as usize;
        assert_eq!(
            k as u32 * w.frame.0,
            FRAME.0,
            "a frame a whole fraction of the full one"
        );
        let s = w.side;
        let n = s * k;
        let f = self.field(
            w.x0 as i64 * k as i64,
            w.y0 as i64 * k as i64,
            n,
            case.color,
        );
        let point = self.flaw == Flaw::PointSampled;
        let px: Vec<[f64; 3]> = (0..s * s)
            .map(|i| {
                let (x, y) = (i % s, i / s);
                [0, 1, 2].map(|c| {
                    if point {
                        f[c][(y * k + k / 2) * n + x * k + k / 2]
                    } else {
                        let mut sum = 0.0;
                        for dy in 0..k {
                            for dx in 0..k {
                                sum += f[c][(y * k + dy) * n + x * k + dx];
                            }
                        }
                        sum / (k * k) as f64
                    }
                })
            })
            .collect();
        tones
            .iter()
            .map(|t| {
                let tl = luma(t.map(|v| v as f64)) as f32;
                let sd = PEAK_SD * self.amount * self.weight(tl);
                let offset = t.map(|e| {
                    if self.flaw == Flaw::Encoded {
                        0.0
                    } else {
                        mean_keeping(e, sd)
                    }
                });
                px.iter()
                    .map(|g| {
                        [0, 1, 2].map(|c| (t[c] - offset[c] + sd * g[c] as f32).clamp(0.0, 1.0))
                    })
                    .collect()
            })
            .collect()
    }
}

/// The offset `b` that keeps the mean light of `e - b + sd n`, `n`
/// standard normal and the sum held to 0 to 1, at the light of `e`:
/// the sRGB curve bends up, so a grain even about an encoded value is
/// brighter on average than the value, by half the bend times the
/// variance, more where it clips at black. Newton on a sum over `n`.
fn mean_keeping(e: f32, sd: f32) -> f32 {
    if sd <= 0.0 {
        return 0.0;
    }
    let (e, sd) = (e as f64, sd as f64);
    let steps = 480;
    let lit = |b: f64| {
        let mut sum = 0.0;
        let mut weight = 0.0;
        for i in 0..=steps {
            let n = -6.0 + 12.0 * i as f64 / steps as f64;
            let w = (-0.5 * n * n).exp();
            sum += w * srgb_decode((e - b + sd * n).clamp(0.0, 1.0) as f32) as f64;
            weight += w;
        }
        sum / weight
    };
    let want = srgb_decode(e as f32) as f64;
    let mut b = 0.0;
    for _ in 0..30 {
        let miss = lit(b) - want;
        let h = 1e-4;
        let slope = (lit(b + h) - lit(b - h)) / (2.0 * h);
        if slope.abs() < 1e-12 {
            break;
        }
        let step = miss / slope;
        b -= step;
        if step.abs() < 1e-9 {
            break;
        }
    }
    b as f32
}
