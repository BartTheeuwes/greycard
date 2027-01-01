//! The film's grain: in each layer of each dye, silver halide grains
//! that develop or not, counted per pixel, their dye clouds blurred,
//! and the layers summed into the pixel's density. The random numbers
//! are a counter hash of the edit's seed, the stream, and the pixel's
//! place in the frame.
//!
//! What is guaranteed: given the same density in, the grain (and the
//! glare) are bit for bit the same whichever tile or thread computes
//! them, and on every platform. Every step is integer hashing, IEEE
//! arithmetic and square roots (exact everywhere), or a transcendental
//! from the `libm` crate (the same code everywhere, not the platform's
//! own library), so no last bit of a logarithm can tip a count. The
//! per-pixel model ahead of the grain uses the platform's library and
//! may differ in its last bits between platforms, so a whole render is
//! not promised bit-identical across them. A GPU twin shares the hash;
//! its transcendentals would have to be these algorithms to match bit
//! for bit. A grain whose color has a strength of its own
//! ([`GrainParams::split`]) is held to the same over tiles and threads;
//! over platforms only as the model is, since it is weighed by numbers
//! read from the model. It draws the streams it draws without.
//!
//! Upstream's particle model per layer (`layer_particle_model`, method
//! `poisson_binomial`): with `p` the density's share of the layer's
//! maximum, held within [1e-6, 1 - 1e-6], `n` grains a pixel, `u` the
//! uniformity, and `s = 1 - p u (1 - 1e-6)`, the seeds are Poisson of
//! mean `n / s`, the developed grains binomial of those seeds and `p`,
//! and the density their count times `s Dmax / n`. A binomial thinning
//! of a Poisson count is Poisson of the thinned mean, so we draw the
//! developed count as Poisson of `n p / s` directly: the same
//! distribution, one draw. Its mean is the density, `p Dmax`, and its
//! variance `Dmax² p s / n`.
//!
//! Ported from spektrafilm (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/model/grain.py` (`layer_particle_model`,
//! `add_micro_structure`, `apply_grain_to_density_layers`, `apply_grain`),
//! `model/density_curves.py` (`interp_density_cmy_layers`),
//! `utils/fast_stats.py` (`fast_lognormal_from_mean_std`),
//! `model/glare.py` (`compute_random_glare_amount`), and
//! `runtime/params_schema.py` (`GrainParams`, `GlareParams`), copyright
//! 2026 Andrea Volpato, GPL-3.0-or-later as the project's CITATION.cff
//! states it. The hash is pcg3d (Jarzynski and Olano, "Hash Functions
//! for GPU Rendering", JCGT 9(3), 2020); the Poisson draw past small
//! means is Hörmann's PTRS ("The transformed rejection method for
//! generating Poisson random variables", 1993).

/// pcg3d: three words to three words.
pub fn pcg3d(v: [u32; 3]) -> [u32; 3] {
    let mut v = v.map(|x| x.wrapping_mul(1664525).wrapping_add(1013904223));
    v[0] = v[0].wrapping_add(v[1].wrapping_mul(v[2]));
    v[1] = v[1].wrapping_add(v[2].wrapping_mul(v[0]));
    v[2] = v[2].wrapping_add(v[0].wrapping_mul(v[1]));
    v = v.map(|x| x ^ (x >> 16));
    v[0] = v[0].wrapping_add(v[1].wrapping_mul(v[2]));
    v[1] = v[1].wrapping_add(v[2].wrapping_mul(v[0]));
    v[2] = v[2].wrapping_add(v[0].wrapping_mul(v[1]));
    v
}

/// The random streams: each spatial effect's own, so turning one off
/// leaves the others' numbers as they were.
pub mod stream {
    /// A grain layer: `GRAIN + 3 * channel + sublayer`; a black and
    /// white stock's every channel draws channel 0's.
    pub const GRAIN: u32 = 1;
    /// The micro-structure: `MICRO + channel`, channel 0's for a black
    /// and white stock.
    pub const MICRO: u32 = 16;
    pub const GLARE: u32 = 32;
}

/// The random numbers of one pixel in one stream: a counter, hashed
/// with the seed, the stream, and the pixel.
#[derive(Debug, Clone)]
pub struct Rng {
    key: u32,
    x: u32,
    y: u32,
    counter: u32,
}

impl Rng {
    pub fn new(seed: u64, stream: u32, x: usize, y: usize) -> Self {
        Self::keyed(Self::key(seed, stream), x, y)
    }

    /// A seed and a stream as one word: [`Rng::keyed`]'s, made once.
    pub fn key(seed: u64, stream: u32) -> u32 {
        let s = pcg3d([seed as u32, (seed >> 32) as u32, stream]);
        s[0] ^ s[1].rotate_left(13) ^ s[2].rotate_left(26)
    }

    /// [`Rng::new`] with its key made ahead.
    pub fn keyed(key: u32, x: usize, y: usize) -> Self {
        Self {
            key,
            x: x as u32,
            y: y as u32,
            counter: 0,
        }
    }

    fn hash(&mut self) -> [u32; 3] {
        let h = pcg3d([
            self.x,
            self.y,
            self.key ^ self.counter.wrapping_mul(0x9E37_79B9),
        ]);
        self.counter = self.counter.wrapping_add(1);
        h
    }

    /// The next 32 random bits.
    pub fn next_u32(&mut self) -> u32 {
        let h = self.hash();
        h[0] ^ h[2]
    }

    /// A uniform in (0, 1), 53 bits of one hash, never 0 or 1.
    pub fn uniform(&mut self) -> f64 {
        let h = self.hash();
        let (a, b) = (h[0] as u64, h[1] as u64);
        let bits = (a << 21) | (b >> 11);
        (bits as f64 + 0.5) * (1.0 / (1u64 << 53) as f64)
    }

    /// A standard normal, by Box and Muller.
    pub fn normal(&mut self) -> f64 {
        let u1 = self.uniform();
        let u2 = self.uniform();
        (-2.0 * libm::log(u1)).sqrt() * libm::cos(2.0 * std::f64::consts::PI * u2)
    }

    /// A Poisson count of mean `lambda`, as an f64. Zero for a mean that
    /// is not a positive number, infinite for an infinite one; past 1e8
    /// the normal approximation.
    pub fn poisson(&mut self, lambda: f64) -> f64 {
        if lambda.is_nan() || lambda <= 0.0 {
            return 0.0;
        }
        if lambda.is_infinite() {
            return lambda;
        }
        if lambda < 12.0 {
            // Knuth's product of uniforms.
            let l = libm::exp(-lambda);
            let mut p = 1.0;
            let mut k = 0.0;
            loop {
                p *= self.uniform();
                if p <= l || k >= 1000.0 {
                    return k;
                }
                k += 1.0;
            }
        }
        if lambda < 1e8 {
            let slam = lambda.sqrt();
            let loglam = libm::log(lambda);
            let b = 0.931 + 2.53 * slam;
            let a = -0.059 + 0.02483 * b;
            let invalpha = 1.1239 + 1.1328 / (b - 3.4);
            let vr = 0.9277 - 3.6224 / (b - 2.0);
            for _ in 0..64 {
                let u = self.uniform() - 0.5;
                let v = self.uniform();
                let us = 0.5 - u.abs();
                let k = ((2.0 * a / us + b) * u + lambda + 0.43).floor();
                if us >= 0.07 && v <= vr {
                    return k;
                }
                if k < 0.0 || (us < 0.013 && v > us) {
                    continue;
                }
                if libm::log(v) + libm::log(invalpha) - libm::log(a / (us * us) + b)
                    <= -lambda + k * loglam - libm::lgamma(k + 1.0)
                {
                    return k;
                }
            }
        }
        (lambda + lambda.sqrt() * self.normal()).round().max(0.0)
    }

    /// A lognormal of linear mean `m` and standard deviation `s`:
    /// upstream's `fast_lognormal_from_mean_std`, which takes a mean of
    /// zero or less as mu = sigma = 0, so 1.
    pub fn lognormal(&mut self, m: f64, s: f64) -> f64 {
        let (mu, sigma) = if m > 0.0 {
            let s2 = libm::log(1.0 + (s * s) / (m * m));
            (libm::log(m) - s2 / 2.0, s2.sqrt())
        } else {
            (0.0, 0.0)
        };
        libm::exp(mu + sigma * self.normal())
    }
}

/// `GrainParams`: upstream's defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrainParams {
    /// One grain's area, µm².
    pub particle_area_um2: f64,
    /// Per dye layer, red, green, blue: the area's scale.
    pub particle_scale: [f64; 3],
    /// Per sublayer, fast to slow: the area's scale.
    pub particle_scale_layers: [f64; 3],
    /// The density each dye has below its curve, its base fog's share.
    pub density_min: [f64; 3],
    pub uniformity: [f64; 3],
    /// The last blur, in pixels of the frame being rendered. Upstream's
    /// unit, kept: it is not scale-free. A frame rendered at a coarser
    /// pitch (a viewport, a preview) is blurred by the same 0.65 pixels,
    /// so its grain reads smoother than the full-resolution render seen
    /// at the same size: about 0.45 times its RMS where the grain is
    /// white at that pitch.
    pub blur: f64,
    /// The dye clouds' blur, times the square root of one grain's
    /// density, in pixels.
    pub blur_dye_clouds: f64,
    /// The micro-structure: its blur, µm, and its spread, nm.
    pub micro_structure: (f64, f64),
    /// The share of the grained density in the film's, up to one: ours,
    /// not upstream's ([`GrainParams::at`]). The rest is the density as
    /// it was before the grain.
    pub share: f64,
    /// How far a draw lies from its mean, times the film's own: one or
    /// more, and ours likewise.
    pub swing: f64,
    /// The strength of the grain's color where it is not that of its
    /// brightness, `share` and `swing` then the brightness's alone:
    /// ours too ([`GrainParams::split`]). None, the default, is one
    /// strength for both, upstream's grain. One emulsion has no color
    /// in its grain, and reads nothing of it.
    pub color: Option<Strength>,
}

/// How strong a grain is: [`GrainParams::share`] and
/// [`GrainParams::swing`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strength {
    pub share: f64,
    pub swing: f64,
}

impl Strength {
    /// This strength times `amount` ([`GrainParams::at`]).
    fn at(self, amount: f64) -> Self {
        Self {
            share: self.share * amount.min(1.0),
            swing: self.swing * amount.max(1.0),
        }
    }
}

impl Default for GrainParams {
    fn default() -> Self {
        Self {
            particle_area_um2: 0.2,
            particle_scale: [1.6, 1.6, 3.2],
            particle_scale_layers: [2.0, 1.0, 0.5],
            density_min: [0.03; 3],
            uniformity: [0.97, 0.99, 0.97],
            blur: 0.65,
            blur_dye_clouds: 1.0,
            micro_structure: (0.2, 30.0),
            share: 1.0,
            swing: 1.0,
            color: None,
        }
    }
}

impl GrainParams {
    /// The grain at `amount` of its strength (its RMS), 1 as it is, to
    /// the bit.
    ///
    /// Under 1, the density blended with its grained self, so the noise
    /// and the softening the grain brings (the density is blurred with
    /// its crystals) both ease in from nothing. Over 1 a blend would
    /// take the sharp density away from the soft one, and turn the
    /// finest detail over; there each draw swings further from its own
    /// mean instead ([`Layer::sample`]), before any blur: the same
    /// pattern, stronger, on a picture as soft as at 1. Crystals drawn
    /// larger would give the same strength, but other counts at every
    /// amount, a pattern that crawls as the amount moves.
    pub fn at(self, amount: f64) -> Self {
        let Strength { share, swing } = self.strength().at(amount);
        Self {
            share,
            swing,
            color: self.color.map(|c| c.at(amount)),
            ..self
        }
    }

    fn strength(&self) -> Strength {
        Strength {
            share: self.share,
            swing: self.swing,
        }
    }

    /// The grain with its brightness at `brightness` of its strength and
    /// its color at `color`, each as [`GrainParams::at`] takes it: the
    /// brightness of the picture grained at the one and the color of the
    /// picture grained at the other, both off the same draws. Alike,
    /// they are [`GrainParams::at`], to the bit.
    pub fn split(self, brightness: f64, color: f64) -> Self {
        if brightness == color {
            return self.at(brightness);
        }
        let own = self.color.unwrap_or(self.strength());
        Self {
            color: Some(own.at(color)),
            ..self.at(brightness)
        }
    }

    /// One emulsion widened to three identical channels, a black and
    /// white stock's: the first channel's numbers on each, as
    /// upstream's `match_channels` reads a one-channel stock's.
    pub fn single_emulsion(self) -> Self {
        Self {
            particle_scale: [self.particle_scale[0]; 3],
            density_min: [self.density_min[0]; 3],
            uniformity: [self.uniformity[0]; 3],
            ..self
        }
    }
}

/// One sublayer of one dye, resolved for a pixel pitch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    /// Its maximum density, with its share of the fog.
    pub dmax: f64,
    /// Its share of the fog.
    pub dmin: f64,
    /// Grains a pixel.
    pub n: f64,
    pub uniformity: f64,
    /// Its dye clouds' blur, pixels.
    pub cloud_sigma: f64,
    /// [`GrainParams::swing`].
    pub swing: f64,
}

impl Layer {
    /// The layer's density for its share `d` of the pixel's density
    /// (its fog not yet added), with a uniform stream: upstream's
    /// particle count, less nothing (the caller takes the fog off the
    /// sum), its distance from the mean times the swing. A share that is
    /// not a number is passed through.
    pub fn sample(&self, d: f64, rng: &mut Rng) -> f64 {
        let d = d + self.dmin;
        if !d.is_finite()
            || self.n.is_nan()
            || self.n <= 0.0
            || self.dmax.is_nan()
            || self.dmax <= 0.0
        {
            return d;
        }
        let p = (d / self.dmax).clamp(1e-6, 1.0 - 1e-6);
        let sat = 1.0 - p * self.uniformity * (1.0 - 1e-6);
        let od = self.dmax / self.n;
        let drawn = rng.poisson(self.n * p / sat) * od * sat;
        // Left alone at one, so the film's own is to the bit.
        if self.swing == 1.0 {
            return drawn;
        }
        let mean = p * self.dmax;
        mean + self.swing * (drawn - mean)
    }

    /// The variance [`Layer::sample`] has at a share `d`: Dmax² p s / n,
    /// times the swing squared.
    #[cfg(test)]
    pub(crate) fn variance(&self, d: f64) -> f64 {
        let p = ((d + self.dmin) / self.dmax).clamp(1e-6, 1.0 - 1e-6);
        let sat = 1.0 - p * self.uniformity * (1.0 - 1e-6);
        self.swing * self.swing * self.dmax * self.dmax * p * sat / self.n
    }

    /// Its mean at `d`: the density with its fog, where the share lies
    /// within the clamp.
    #[cfg(test)]
    pub(crate) fn mean(&self, d: f64) -> f64 {
        let p = ((d + self.dmin) / self.dmax).clamp(1e-6, 1.0 - 1e-6);
        p * self.dmax
    }
}

/// The nine layers of a film for a pixel pitch, `[sublayer][dye]`, from
/// its sublayer curves' maxima (`density_curves_layers`'s, NaNs passed
/// over): upstream's `apply_grain_to_density_layers` set-up.
pub fn layers(dmax_layers: [[f64; 3]; 3], params: &GrainParams, pixel_um: f64) -> [[Layer; 3]; 3] {
    let area = pixel_um * pixel_um;
    std::array::from_fn(|sl| {
        std::array::from_fn(|ch| {
            let total: f64 = (0..3).map(|k| dmax_layers[k][ch]).sum();
            let frac = dmax_layers[sl][ch] / total;
            let dmin = frac * params.density_min[ch];
            let dmax = dmax_layers[sl][ch] + dmin;
            let grain_area = params.particle_area_um2
                * params.particle_scale[ch]
                * params.particle_scale_layers[sl];
            let n = area * frac / grain_area;
            let od = dmax / n;
            Layer {
                dmax,
                dmin,
                n,
                uniformity: params.uniformity[ch],
                cloud_sigma: params.blur_dye_clouds * od.sqrt(),
                swing: params.swing,
            }
        })
    })
}

/// The micro-structure's lognormal spread and blur, both in pixels, as
/// upstream reads them: none (zero) until the spread passes 0.05,
/// which at the default 30 nm is a pitch under 0.6 µm; the blur only
/// past 0.4 pixels.
pub fn micro_structure(params: &GrainParams, pixel_um: f64) -> (f64, f64) {
    let blur = params.micro_structure.0 / pixel_um;
    let sigma = params.micro_structure.1 * 0.001 / pixel_um;
    if sigma > 0.05 {
        (sigma, if blur > 0.4 { blur } else { 0.0 })
    } else {
        (0.0, 0.0)
    }
}

/// `GlareParams`: a veil of a few hundredths of a percent of the
/// viewing light, rough from pixel to pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlareParams {
    /// Its mean, percent of the viewing light.
    pub percent: f64,
    /// Its standard deviation over its mean.
    pub roughness: f64,
    /// Its blur, in pixels of the frame being rendered: upstream's unit,
    /// kept, and not scale-free (the glare is three ten-thousandths of
    /// white, so a coarser frame's smoother veil is beyond seeing).
    pub blur: f64,
}

impl Default for GlareParams {
    fn default() -> Self {
        Self {
            percent: 0.03,
            roughness: 0.7,
            blur: 0.5,
        }
    }
}

impl GlareParams {
    /// The glare's share of the viewing light at a pixel, unblurred.
    pub fn sample(&self, rng: &mut Rng) -> f64 {
        rng.lognormal(self.percent, self.roughness * self.percent) / 100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(v: &[f64]) -> (f64, f64) {
        let n = v.len() as f64;
        let m = v.iter().sum::<f64>() / n;
        (
            m,
            v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1.0),
        )
    }

    #[test]
    fn pcg3d_has_its_published_values() {
        // The hash of zero, by its definition: one round of the LCG on
        // each word, then two mixes around the xorshift.
        let v = pcg3d([0, 0, 0]);
        let mut w = [1013904223u32; 3];
        w[0] = w[0].wrapping_add(w[1].wrapping_mul(w[2]));
        w[1] = w[1].wrapping_add(w[2].wrapping_mul(w[0]));
        w[2] = w[2].wrapping_add(w[0].wrapping_mul(w[1]));
        let w = w.map(|x| x ^ (x >> 16));
        let mut z = w;
        z[0] = z[0].wrapping_add(z[1].wrapping_mul(z[2]));
        z[1] = z[1].wrapping_add(z[2].wrapping_mul(z[0]));
        z[2] = z[2].wrapping_add(z[0].wrapping_mul(z[1]));
        assert_eq!(v, z);
        assert_ne!(pcg3d([1, 0, 0]), pcg3d([0, 1, 0]));
    }

    #[test]
    fn the_numbers_are_the_pixels_and_uniform() {
        let a: Vec<u32> = (0..4).map(|_| Rng::new(7, 1, 10, 20).next_u32()).collect();
        assert!(a.windows(2).all(|w| w[0] == w[1]));
        assert_ne!(
            Rng::new(7, 1, 10, 20).next_u32(),
            Rng::new(7, 1, 11, 20).next_u32()
        );
        assert_ne!(
            Rng::new(7, 1, 10, 20).next_u32(),
            Rng::new(7, 2, 10, 20).next_u32()
        );
        assert_ne!(
            Rng::new(7, 1, 10, 20).next_u32(),
            Rng::new(8, 1, 10, 20).next_u32()
        );
        let u: Vec<f64> = (0..100_000)
            .map(|i| Rng::new(3, 1, i % 300, i / 300).uniform())
            .collect();
        let (m, v) = stats(&u);
        assert!(
            (m - 0.5).abs() < 0.005 && (v - 1.0 / 12.0).abs() < 0.002,
            "{m} {v}"
        );
        assert!(u.iter().all(|x| *x > 0.0 && *x < 1.0));
    }

    #[test]
    fn the_same_seed_gives_the_same_numbers_on_every_platform() {
        // Golden bits, made with the `libm` transcendentals the draws
        // use: a platform whose own library differs in a last bit still
        // gives these. (On this one its library may agree; the values
        // are what CI's other platforms are held to.)
        let mut r = Rng::new(0x5EED, 3, 17, 42);
        let got = [
            r.uniform().to_bits(),
            r.normal().to_bits(),
            r.poisson(5.5).to_bits(),
            r.poisson(37.0).to_bits(),
            r.poisson(5000.0).to_bits(),
            r.lognormal(0.03, 0.021).to_bits(),
        ];
        assert_eq!(got, GOLDEN);
    }

    const GOLDEN: [u64; 6] = [
        4605693687576879408,
        4605755680926734352,
        4617315517961601024,
        4630544841867001856,
        4662251458677178368,
        4581428828889034032,
    ];

    #[test]
    fn poisson_draws_have_their_mean_and_variance() {
        for lambda in [0.3, 4.0, 11.9, 12.0, 40.0, 900.0, 2e8] {
            let v: Vec<f64> = (0..40_000)
                .map(|i| Rng::new(5, 1, i, 0).poisson(lambda))
                .collect();
            let (m, var) = stats(&v);
            assert!(
                (m - lambda).abs() < 4.0 * (lambda / 40_000.0).sqrt() + 1e-9,
                "{lambda}: mean {m}"
            );
            assert!((var / lambda - 1.0).abs() < 0.05, "{lambda}: var {var}");
            assert!(v.iter().all(|k| *k >= 0.0 && k.fract() == 0.0));
        }
        let mut r = Rng::new(0, 0, 0, 0);
        for bad in [0.0, -1.0, f64::NAN, f64::NEG_INFINITY] {
            assert_eq!(r.poisson(bad), 0.0);
        }
        assert_eq!(r.poisson(f64::INFINITY), f64::INFINITY);
    }

    #[test]
    fn a_layer_meets_its_variance_law() {
        let l = Layer {
            dmax: 1.2,
            dmin: 0.01,
            n: 25.0,
            uniformity: 0.97,
            cloud_sigma: 0.2,
            swing: 1.0,
        };
        let twice = Layer { swing: 2.0, ..l };
        for (l, d) in [l, twice]
            .into_iter()
            .flat_map(|l| [0.05, 0.3, 0.6, 1.0].map(|d| (l, d)))
        {
            let v: Vec<f64> = (0..60_000)
                .map(|i| l.sample(d, &mut Rng::new(9, 1, i, 1)))
                .collect();
            let (m, var) = stats(&v);
            assert!((m - l.mean(d)).abs() < 0.01 * l.mean(d), "{d}: mean {m}");
            assert!(
                (var / l.variance(d) - 1.0).abs() < 0.03,
                "{d}: var {var} vs {}",
                l.variance(d)
            );
        }
        // The law: more grains, less variance; a denser layer, more.
        let more = Layer { n: 100.0, ..l };
        assert!((l.variance(0.5) / more.variance(0.5) - 4.0).abs() < 1e-9);
        // Nothing to sample passes the density through.
        assert!(
            (Layer { n: 0.0, ..l }.sample(0.4, &mut Rng::new(0, 0, 0, 0)) - 0.41).abs() < 1e-12
        );
        assert!(l.sample(f64::NAN, &mut Rng::new(0, 0, 0, 0)).is_nan());
    }

    #[test]
    fn layers_split_the_fog_and_the_grains_by_share() {
        let p = GrainParams::default();
        let ls = layers([[1.0, 1.0, 1.0], [0.5, 0.5, 0.5], [0.5, 0.5, 0.5]], &p, 6.0);
        assert!((ls[0][0].dmin - 0.015).abs() < 1e-12);
        assert!((ls[1][0].dmax - 0.5075).abs() < 1e-12);
        // n = 36 µm² * 0.5 / (0.2 * 1.6 * 2).
        assert!((ls[0][0].n - 18.0 / 0.64).abs() < 1e-9);
        // Halving the pitch quarters the grains a pixel and doubles a
        // cloud's blur in pixels: the same cloud in µm.
        let half = layers([[1.0, 1.0, 1.0], [0.5, 0.5, 0.5], [0.5, 0.5, 0.5]], &p, 3.0);
        assert!((ls[0][0].n / half[0][0].n - 4.0).abs() < 1e-9);
        assert!((half[0][0].cloud_sigma / ls[0][0].cloud_sigma - 2.0).abs() < 1e-9);
    }

    #[test]
    fn micro_structure_waits_for_fine_pitches() {
        let p = GrainParams::default();
        assert_eq!(micro_structure(&p, 6.0), (0.0, 0.0));
        let (s, b) = micro_structure(&p, 0.3);
        assert!((s - 0.1).abs() < 1e-12 && (b - 2.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn glare_has_its_mean() {
        let g = GlareParams::default();
        let v: Vec<f64> = (0..50_000)
            .map(|i| g.sample(&mut Rng::new(1, 32, i, 0)))
            .collect();
        let (m, var) = stats(&v);
        assert!((m - 3e-4).abs() < 3e-6, "{m}");
        assert!((var.sqrt() / m - 0.7).abs() < 0.03);
    }
}
