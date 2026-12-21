//! The published grain of Zhang et al., read the same way as the others.

use super::PEAK_SD;
use super::noise::blurred;
use crate::grain_quality::measure::{Case, FRAME, Model, Window};

/// The grain of Zhang, Wang, Tian and Pappas, "Film Grain Rendering and
/// Parameter Estimation" (ACM Transactions on Graphics 42, 4, 2023): the
/// Boolean model of Newson et al. read through its statistics where
/// the grains are too small to see. Gaussian white noise on each output
/// pixel, its variance the filtered Boolean model's at the pixel's
/// value (their eq. 13, every grain of one radius), blurred by a
/// sampled Gaussian `h` of the filter's deviation `σ` with `Σh² = 1`,
/// added to the value and held to 0 to 1 (their Algorithm 1).
///
/// As the paper has it, where it says: on the encoded value, which it
/// takes as the grey level; each channel its own grain, its first way
/// to color (§8); no offset for the mean. Where it does not, as Newson
/// et al. have it: the grain's radius in the frame's units, the filter
/// in the output's pixels. Below a `σ` of one pixel the paper fits
/// `h` by Adam to the correlation `e^(-d²/4σ²)`; this samples the
/// Gaussian, as it does above one.
///
/// Greycard's controls on its two parameters: the Size sets `σ` at full
/// size as it does the reference's blur; the Amount the radius, as a
/// share of `σ` that gives a full Amount the reference's deviation at
/// its peak tone ([`PEAK_SD`]), so the Size does not move the
/// deviation. The radius is 0.13 of `σ` at a full Amount and 0.26 at
/// 200%, inside the paper's `σ ≥ 3μr`. The paper has no Roughness: the radii's
/// spread hardly moves the statistics there (its Fig. 7), so this
/// takes the setting and draws the same grain.
#[derive(Debug, Clone, Copy)]
pub struct Analytic {
    pub amount: f32,
    /// Thousandths of the frame's width, as [`greycard_edit::Grain::size`].
    pub size: f32,
    /// Taken and not used.
    pub roughness: f32,
}

impl Default for Analytic {
    fn default() -> Self {
        Self {
            amount: 1.0,
            size: 0.5,
            roughness: 0.5,
        }
    }
}

/// The Boolean model's covariance at a distance of `x` radii, every
/// grain of radius one, at the coverage `u` (their eq. 4):
/// `(1-u)² (e^(λγ) - 1)`, with `λ = -ln(1-u)/π` and `γ` the area two
/// unit disks `x` apart share, written `(1-u)^(2 - γ/π) - (1-u)²`.
fn boolean_covariance(u: f64, x: f64) -> f64 {
    if x >= 2.0 || u <= 0.0 {
        return 0.0;
    }
    let u = u.min(1.0 - 1e-12);
    let gamma = 2.0 * (x / 2.0).acos() - x / 2.0 * (4.0 - x * x).sqrt();
    (1.0 - u).powf(2.0 - gamma / std::f64::consts::PI) - (1.0 - u).powi(2)
}

/// `∫₀² e^(-r²x²/4) C(u, x) x dx`: the filtered Boolean model's
/// variance at the coverage `u` is `r²/2` times this, `r` the grains'
/// radius over the filter's deviation (their eq. 13, its variable
/// changed as their eq. 30 does): the ratio alone sets it, not the
/// sizes.
fn boolean_integral(u: f64, r: f64) -> f64 {
    let steps = 400;
    let mut sum = 0.0;
    for i in 0..=steps {
        let x = 2.0 * i as f64 / steps as f64;
        let w = if i == 0 || i == steps { 0.5 } else { 1.0 };
        sum += w * (-(r * r * x * x) / 4.0).exp() * boolean_covariance(u, x) * x;
    }
    sum * 2.0 / steps as f64
}

impl Analytic {
    /// The filter's deviation, in the output's pixels at any size.
    fn sigma(&self) -> f64 {
        self.size as f64 * FRAME.0 as f64 / 1000.0 * 0.25
    }

    /// The radius over `σ` at a full Amount: what gives [`PEAK_SD`] at
    /// the strongest tone, where the radius is small enough that the
    /// integral's fall is one (their eq. 32).
    fn radius_share() -> f64 {
        let peak = (1..100)
            .map(|i| boolean_integral(i as f64 / 100.0, 0.0))
            .fold(0.0, f64::max);
        PEAK_SD as f64 / (peak / 2.0).sqrt()
    }
}

impl Model for Analytic {
    fn name(&self) -> String {
        format!(
            "zhang et al.: amount {} size {} roughness {}",
            self.amount, self.size, self.roughness
        )
    }

    fn render(&self, w: &Window, tones: &[[f32; 3]], _: Case) -> Vec<Vec<[f32; 3]>> {
        let k = FRAME.0 as f64 / w.frame.0 as f64;
        let sigma = self.sigma();
        // The radius in the frame's units: a k times smaller output has
        // grains k times smaller in its pixels.
        let r = self.amount as f64 * Self::radius_share() / k;
        let s = w.side;
        let noise = [0u32, 1, 2]
            .map(|c| blurred(200 + c, w.x0 as i64, w.y0 as i64, s, (sigma, sigma), None));
        tones
            .iter()
            .map(|t| {
                let sd = t.map(|u| (r * r / 2.0 * boolean_integral(u as f64, r)).sqrt() as f32);
                (0..s * s)
                    .map(|i| [0, 1, 2].map(|c| (t[c] + sd[c] * noise[c][i] as f32).clamp(0.0, 1.0)))
                    .collect()
            })
            .collect()
    }
}
