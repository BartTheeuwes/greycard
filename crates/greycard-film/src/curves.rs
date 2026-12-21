//! Developing: log exposure to density through a stock's
//! characteristic curves, the film's DIR couplers without their
//! spread, and the paper's curves from their model, a sum of normal
//! distribution functions.
//!
//! Ported from spektrafilm (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/utils/fast_interp.py` (`fast_interp`),
//! `model/density_curves.py` (`interpolate_exposure_to_density`),
//! `model/develop.py` (`develop`, `develop_simple`),
//! `model/couplers.py` (`compute_dir_couplers_matrix`,
//! `compute_density_curves_before_dir_couplers`,
//! `compute_exposure_correction_dir_couplers` without its spatial
//! diffusion; and, from `experimental` at `28bf883`,
//! `langmuir_donor_params`, `receiver_langmuir_params`,
//! `langmuir_donor`, `receiver_langmuir`),
//! `runtime/params_builder.py` (`_apply_film_specifics`),
//! and `utils/morph_curves.py` (`_evaluate_fitted_density`), copyright
//! 2026 Andrea Volpato, GPL-3.0-or-later as the project's CITATION.cff
//! states it.

use crate::pack::{CurvesModel, Polarity};

/// Linear interpolation along an increasing axis, the ends held: `ys`
/// at the first point below it, at the last above. Of repeated points
/// the later segment wins, as `np.searchsorted(side='right')` picks it.
/// Upstream's `fast_interp`, one channel.
///
/// Total: a NaN `x` gives NaN, as `np.interp` does (upstream's numba
/// loop reads past its table there); an infinite `x` is held at its
/// end like any other. An axis that is empty, shorter than `ys`, holds
/// a NaN, or does not increase gives NaN where it cannot answer.
pub fn interp(x: f64, xs: &[f64], ys: &[f64]) -> f64 {
    let k = xs.len();
    if x.is_nan() || k == 0 || ys.len() < k {
        return f64::NAN;
    }
    if x <= xs[0] {
        return ys[0];
    }
    if x >= xs[k - 1] {
        return ys[k - 1];
    }
    // The first index whose point is above x.
    let idx = xs.partition_point(|v| *v <= x);
    if idx == 0 || idx >= k {
        return f64::NAN;
    }
    let lo = idx - 1;
    let dx = xs[lo + 1] - xs[lo];
    let inv = if dx != 0.0 { 1.0 / dx } else { 0.0 };
    let t = (x - xs[lo]) * inv;
    ys[lo] + t * (ys[lo + 1] - ys[lo])
}

/// NumPy's `np.interp`: the same ends, the slope taken from the
/// segment's other end when one end's product is NaN. Total as
/// [`interp`] is.
pub fn np_interp(x: f64, xs: &[f64], ys: &[f64]) -> f64 {
    let k = xs.len();
    if x.is_nan() || k == 0 || ys.len() < k {
        return f64::NAN;
    }
    if x < xs[0] {
        return ys[0];
    }
    if x > xs[k - 1] {
        return ys[k - 1];
    }
    if x == xs[k - 1] {
        return ys[k - 1];
    }
    let idx = xs.partition_point(|v| *v <= x);
    if idx == 0 || idx >= k {
        return f64::NAN;
    }
    let j = idx - 1;
    let slope = (ys[j + 1] - ys[j]) / (xs[j + 1] - xs[j]);
    let mut r = slope * (x - xs[j]) + ys[j];
    if r.is_nan() {
        r = slope * (x - xs[j + 1]) + ys[j + 1];
        if r.is_nan() && ys[j] == ys[j + 1] {
            r = ys[j];
        }
    }
    r
}

/// A stock's curves channel by channel: each channel's density over a
/// log exposure axis divided by its gamma, the points where either is
/// not a number left out. A profile writes a NaN as `null`, and none
/// upstream ships has one in its curves; upstream once dropped such
/// points per channel (the loop `interpolate_exposure_to_density` keeps
/// commented out) and now reads them into NaN densities. We drop them,
/// so a channel's curve is its finite points.
#[derive(Debug, Clone)]
pub struct Curves {
    /// Per channel, the log exposures.
    pub x: [Vec<f64>; 3],
    /// Per channel, the densities.
    pub y: [Vec<f64>; 3],
}

impl Curves {
    /// `log_exposure` over `gamma`, and the curves' columns.
    pub fn new(log_exposure: &[f64], curves: &[[f64; 3]], gamma: f64) -> Self {
        let points = |c: usize| {
            log_exposure
                .iter()
                .zip(curves)
                .map(move |(l, r)| (l / gamma, r[c]))
                .filter(|(x, y)| x.is_finite() && y.is_finite())
        };
        Self {
            x: std::array::from_fn(|c| points(c).map(|p| p.0).collect()),
            y: std::array::from_fn(|c| points(c).map(|p| p.1).collect()),
        }
    }

    /// The fewest points a channel has.
    pub fn min_points(&self) -> usize {
        self.x.iter().map(Vec::len).min().unwrap_or(0)
    }

    /// Density per channel for a log exposure per channel; NaN in, NaN
    /// out, an infinity held at the curve's end.
    pub fn density(&self, log_e: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|c| interp(log_e[c], &self.x[c], &self.y[c]))
    }
}

/// The largest of each column, NaNs passed over, as `np.nanmax`.
pub fn nanmax(curves: &[[f64; 3]]) -> [f64; 3] {
    std::array::from_fn(|c| {
        curves
            .iter()
            .map(|r| r[c])
            .filter(|v| !v.is_nan())
            .fold(f64::NEG_INFINITY, f64::max)
    })
}

/// The least of each column, NaNs passed over, as `np.nanmin`.
pub fn nanmin(curves: &[[f64; 3]]) -> [f64; 3] {
    std::array::from_fn(|c| {
        curves
            .iter()
            .map(|r| r[c])
            .filter(|v| !v.is_nan())
            .fold(f64::INFINITY, f64::min)
    })
}

/// The curves less each column's least: density above the base and fog.
pub fn normalized(curves: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let min = nanmin(curves);
    curves
        .iter()
        .map(|r| std::array::from_fn(|c| r[c] - min[c]))
        .collect()
}

/// The DIR couplers' gammas: each layer's inhibition of itself and of
/// the other two. Rows are the donor layer, columns the receiver.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Couplers {
    pub amount: f64,
    pub samelayer: [f64; 3],
    pub r_to_gb: [f64; 2],
    pub g_to_rb: [f64; 2],
    pub b_to_rg: [f64; 2],
    pub inhibition_samelayer: f64,
    pub inhibition_interlayer: f64,
    /// Upstream `experimental` (`28bf883`, `model/couplers.py`) Langmuir
    /// saturation: unitless knee defaults `langmuir_donor_k_rgb =
    /// langmuir_receiver_k_rgb = [1.0; 3]`, scaled to `K = d_max` (at
    /// `D_ref = 0.5 * d_max`) donor-side for negatives and `Kr = 2 *
    /// c_ref` (at `c_ref = D_ref · M_unit`) receiver-side for positives.
    pub langmuir: bool,
}

impl Couplers {
    /// Upstream's gammas for a film: by polarity, then the two Fuji
    /// slides' own.
    pub fn for_film(id: &str, polarity: Polarity) -> Self {
        let (samelayer, r_to_gb, g_to_rb, b_to_rg) = match (id, polarity) {
            ("fujifilm_velvia_100", _) => (
                [0.108, 0.072, 0.054],
                [0.108, 0.054],
                [0.072, 0.054],
                [0.054, 0.054],
            ),
            ("fujifilm_provia_100f", _) => (
                [0.156, 0.104, 0.078],
                [0.156, 0.078],
                [0.104, 0.078],
                [0.078, 0.078],
            ),
            (_, Polarity::Positive) => {
                ([0.12, 0.08, 0.06], [0.12, 0.06], [0.08, 0.06], [0.06, 0.06])
            }
            (_, Polarity::Negative) => (
                [0.336, 0.319, 0.273],
                [0.353, 0.302],
                [0.154, 0.353],
                [0.168, 0.226],
            ),
        };
        Self {
            amount: 1.0,
            samelayer,
            r_to_gb,
            g_to_rb,
            b_to_rg,
            inhibition_samelayer: 1.0,
            inhibition_interlayer: 1.0,
            langmuir: false,
        }
    }

    /// A stock's gammas: [`Couplers::for_film`]'s, and for a black and
    /// white stock its one emulsion's ([`Couplers::single_emulsion`]).
    pub fn for_profile(p: &crate::pack::Profile) -> Self {
        let c = Self::for_film(&p.id, p.polarity);
        if p.is_bw() { c.single_emulsion() } else { c }
    }

    /// One emulsion widened to three identical channels: its own
    /// inhibition alone, the first layer's on each channel, nothing
    /// between them. Upstream models a black and white stock as one
    /// channel, whose coupler matrix is the 1 by 1 of
    /// `gamma_samelayer_rgb[0]` (`compute_dir_couplers_matrix` fills the
    /// interlayer terms only for three); read across three identical
    /// channels, a full matrix would give each the sum of its column,
    /// and the three would differ. As darktable's `spektra_sim.c` does
    /// for its widened B&W stock.
    pub fn single_emulsion(self) -> Self {
        Self {
            samelayer: [self.samelayer[0]; 3],
            r_to_gb: [0.0; 2],
            g_to_rb: [0.0; 2],
            b_to_rg: [0.0; 2],
            ..self
        }
    }

    /// The matrix before `amount` scaling (donor rows, receiver columns).
    pub fn unit_matrix(&self) -> [[f64; 3]; 3] {
        let s = self.inhibition_samelayer;
        let i = self.inhibition_interlayer;
        [
            [
                self.samelayer[0] * s,
                self.r_to_gb[0] * i,
                self.r_to_gb[1] * i,
            ],
            [
                self.g_to_rb[0] * i,
                self.samelayer[1] * s,
                self.g_to_rb[1] * i,
            ],
            [
                self.b_to_rg[0] * i,
                self.b_to_rg[1] * i,
                self.samelayer[2] * s,
            ],
        ]
    }

    /// The matrix, times the amount.
    pub fn matrix(&self) -> [[f64; 3]; 3] {
        self.unit_matrix().map(|r| r.map(|v| v * self.amount))
    }
}

/// Amplitude-matched Langmuir saturation per channel:
/// `S(x) = x * (k + x_ref) / (k + x)`. `S(x_ref) = x_ref`, so the
/// calibrated operating point is unchanged; non-positive or non-finite
/// `k` stays linear (`S(x) = x`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Langmuir {
    pub k: [f64; 3],
    pub x_ref: [f64; 3],
}

impl Langmuir {
    pub fn apply(&self, v: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|c| {
            let k = self.k[c];
            if k.is_finite() && k > 0.0 {
                v[c] * (k + self.x_ref[c]) / (k + v[c])
            } else {
                v[c]
            }
        })
    }
}

/// Silver density for density: the density itself for a negative, its
/// distance from the maximum for a positive, where the couplers act as
/// the silver develops.
fn silver(d: [f64; 3], dmax: [f64; 3], positive: bool) -> [f64; 3] {
    if positive {
        std::array::from_fn(|c| dmax[c] - d[c])
    } else {
        d
    }
}

/// How much each receiving layer's log exposure the couplers take, for
/// a silver density per donor layer.
fn correction(silver: [f64; 3], m: &[[f64; 3]; 3]) -> [f64; 3] {
    std::array::from_fn(|r| (0..3).map(|k| silver[k] * m[k][r]).sum())
}

/// The curves before the couplers: those that, with the couplers'
/// inhibition taken out of the exposure, give the profile's own curves
/// back on a grey ramp. With optional Langmuir saturation: donor-side
/// for negatives (`!positive`), receiver-side for positives. A NaN in
/// the curves stays NaN at its own point, and is left out of the other
/// channels' axes it would spoil (its row's inhibition is NaN for all
/// three), as [`Curves::new`] leaves such points out.
pub fn curves_before_couplers(
    log_exposure: &[f64],
    curves: &[[f64; 3]],
    m: &[[f64; 3]; 3],
    langmuir: Option<&Langmuir>,
    positive: bool,
) -> Vec<[f64; 3]> {
    let dmax = nanmax(curves);
    let n = log_exposure.len().min(curves.len());
    let le0: Vec<[f64; 3]> = (0..n)
        .map(|j| {
            let mut s = silver(curves[j], dmax, positive);
            if !positive && let Some(lm) = langmuir {
                s = lm.apply(s);
            }
            let mut c = correction(s, m);
            if positive && let Some(lm) = langmuir {
                c = lm.apply(c);
            }
            std::array::from_fn(|ch| log_exposure[j] - c[ch])
        })
        .collect();
    let mut out = vec![[0.0; 3]; n];
    for ch in 0..3 {
        let (xs, ys): (Vec<f64>, Vec<f64>) = (0..n)
            .map(|j| (le0[j][ch], curves[j][ch]))
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .unzip();
        let neg: Vec<f64> = ys.iter().map(|v| -v).collect();
        for j in 0..n {
            out[j][ch] = if !curves[j][ch].is_finite() {
                f64::NAN
            } else if positive {
                -np_interp(log_exposure[j], &xs, &neg)
            } else {
                np_interp(log_exposure[j], &xs, &ys)
            };
        }
    }
    out
}

#[derive(Debug, Clone)]
struct DevelopCouplers {
    before: Curves,
    matrix: [[f64; 3]; 3],
    dmax: [f64; 3],
    langmuir: Option<Langmuir>,
}

/// The film's development, per pixel: the density the normalized
/// curves give, the couplers' inhibition of it taken from the log
/// exposure, and the density the curves before couplers give there.
#[derive(Debug, Clone)]
pub struct FilmDevelop {
    curves: Curves,
    couplers: Option<DevelopCouplers>,
    positive: bool,
}

impl FilmDevelop {
    pub fn new(
        log_exposure: &[f64],
        curves: &[[f64; 3]],
        gamma: f64,
        couplers: Option<&Couplers>,
        polarity: Polarity,
    ) -> Self {
        let positive = polarity == Polarity::Positive;
        let norm = normalized(curves);
        let plain = Curves::new(log_exposure, &norm, gamma);
        let couplers = couplers.map(|c| {
            let dmax = nanmax(&norm);
            let m_unit = c.unit_matrix();
            let matrix = m_unit.map(|r| r.map(|v| v * c.amount));
            let langmuir = c.langmuir.then(|| {
                let d_ref = dmax.map(|d| 0.5 * d);
                if positive {
                    let c_ref: [f64; 3] = std::array::from_fn(|col| {
                        d_ref[0] * m_unit[0][col]
                            + d_ref[1] * m_unit[1][col]
                            + d_ref[2] * m_unit[2][col]
                    });
                    Langmuir {
                        k: c_ref.map(|r| 2.0 * r),
                        x_ref: c_ref,
                    }
                } else {
                    Langmuir {
                        k: dmax,
                        x_ref: d_ref,
                    }
                }
            });
            let before =
                curves_before_couplers(log_exposure, &norm, &matrix, langmuir.as_ref(), positive);
            DevelopCouplers {
                before: Curves::new(log_exposure, &before, gamma),
                matrix,
                dmax,
                langmuir,
            }
        });
        Self {
            curves: plain,
            couplers,
            positive,
        }
    }

    /// The development laid out for a twin elsewhere.
    pub(crate) fn baked(&self) -> crate::baked::Develop {
        crate::baked::Develop {
            plain: self.curves.clone(),
            couplers: self.couplers.as_ref().map(|c| crate::baked::Couplers {
                before: c.before.clone(),
                matrix: c.matrix,
                dmax: c.dmax,
                positive: self.positive,
                langmuir: c.langmuir,
            }),
        }
    }

    /// Density above the base for a log exposure: NaN in, NaN out; an
    /// infinity held at the curves' ends. The two steps below, one
    /// after the other.
    pub fn develop(&self, log_raw: [f64; 3]) -> [f64; 3] {
        self.develop_corrected(log_raw, self.correction(log_raw))
    }

    /// The couplers' inhibition of each layer's log exposure: the
    /// silver the plain curves develop at `log_raw` (with donor
    /// Langmuir saturation for negatives), through the coupler matrix.
    /// Zero without couplers. Upstream blurs this before taking it from
    /// the exposure (its spatial diffusion), so it is a step of its own.
    pub fn correction(&self, log_raw: [f64; 3]) -> [f64; 3] {
        match &self.couplers {
            None => [0.0; 3],
            Some(c) => {
                let d = self.curves.density(log_raw);
                let mut s = silver(d, c.dmax, self.positive);
                if !self.positive
                    && let Some(lm) = &c.langmuir
                {
                    s = lm.apply(s);
                }
                correction(s, &c.matrix)
            }
        }
    }

    /// The density the curves before couplers give at `log_raw` less
    /// the inhibition `correction` (with receiver Langmuir saturation
    /// for positives). Without couplers, the plain curves' density, the
    /// correction (zero) not read.
    pub fn develop_corrected(&self, log_raw: [f64; 3], correction: [f64; 3]) -> [f64; 3] {
        match &self.couplers {
            None => self.curves.density(log_raw),
            Some(c) => {
                let corr = if self.positive
                    && let Some(lm) = &c.langmuir
                {
                    lm.apply(correction)
                } else {
                    correction
                };
                c.before
                    .density(std::array::from_fn(|ch| log_raw[ch] - corr[ch]))
            }
        }
    }
}

/// The standard normal distribution function.
pub fn norm_cdf(z: f64) -> f64 {
    0.5 * libm::erfc(-z / std::f64::consts::SQRT_2)
}

/// A stock's curves from its model: per channel, the sum over layers of
/// each amplitude times the normal distribution function at the log
/// exposure's distance from its center over its sigma, mirrored for a
/// positive.
pub fn curves_from_model(
    model: &CurvesModel,
    log_exposure: &[f64],
    polarity: Polarity,
) -> Vec<[f64; 3]> {
    let sign = if polarity == Polarity::Positive {
        -1.0
    } else {
        1.0
    };
    let channels = model.centers.len();
    log_exposure
        .iter()
        .map(|&x| {
            std::array::from_fn(|c| {
                if c >= channels {
                    return 0.0;
                }
                (0..model.centers[c].len())
                    .map(|i| {
                        let z = (x - model.centers[c][i]) / model.sigmas[c][i];
                        model.amplitudes[c][i] * norm_cdf(sign * z)
                    })
                    .sum()
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interp_holds_the_ends_and_takes_the_later_repeat() {
        let xs = [0.0, 1.0, 1.0, 2.0];
        let ys = [0.0, 1.0, 5.0, 6.0];
        assert_eq!(interp(-1.0, &xs, &ys), 0.0);
        assert_eq!(interp(3.0, &xs, &ys), 6.0);
        assert_eq!(interp(0.5, &xs, &ys), 0.5);
        // At the repeated point the later segment answers.
        assert_eq!(interp(1.0, &xs, &ys), 5.0);
        assert_eq!(interp(1.5, &xs, &ys), 5.5);
        assert_eq!(np_interp(0.25, &xs, &ys), 0.25);
        assert_eq!(np_interp(2.0, &xs, &ys), 6.0);
    }

    #[test]
    fn interp_is_total() {
        let xs = [0.0, 1.0, 2.0];
        let ys = [0.0, 1.0, 4.0];
        for f in [interp, np_interp] {
            // NaN in is NaN out; infinities and the largest floats are
            // held at the ends; a negative below the axis is the first.
            assert!(f(f64::NAN, &xs, &ys).is_nan());
            assert_eq!(f(f64::INFINITY, &xs, &ys), 4.0);
            assert_eq!(f(f64::MAX, &xs, &ys), 4.0);
            assert_eq!(f(f64::NEG_INFINITY, &xs, &ys), 0.0);
            assert_eq!(f(-f64::MAX, &xs, &ys), 0.0);
            assert_eq!(f(-1.0, &xs, &ys), 0.0);
            // An axis that cannot answer gives NaN, never a panic: a NaN
            // first point, NaNs throughout, none at all, or too few ys.
            assert!(f(0.5, &[f64::NAN, 1.0, 2.0], &ys).is_nan());
            assert!(f(0.5, &[f64::NAN; 3], &ys).is_nan());
            assert!(f(0.5, &[], &[]).is_nan());
            assert!(f(0.5, &xs, &ys[..2]).is_nan());
            // A NaN density is NaN where it is read.
            assert!(f(1.5, &xs, &[0.0, 1.0, f64::NAN]).is_nan());
            // An axis that falls answers something.
            let _ = f(0.5, &[2.0, 1.0, 0.0], &ys);
        }
    }

    #[test]
    fn curves_leave_out_their_nans() {
        let le = [-1.0, 0.0, 1.0, 2.0];
        let curves = [
            [0.0, 0.0, 0.0],
            [f64::NAN, 1.0, 1.0],
            [2.0, f64::NAN, 2.0],
            [3.0, 3.0, 3.0],
        ];
        let c = Curves::new(&le, &curves, 1.0);
        assert_eq!(c.x[0], vec![-1.0, 1.0, 2.0]);
        assert_eq!(c.y[1], vec![0.0, 1.0, 3.0]);
        assert_eq!(c.min_points(), 3);
        // Between the points left, the line joins them.
        assert_eq!(c.density([0.0, 1.5, 0.5]), [1.0, 2.5, 1.5]);
        // The curves before couplers keep each NaN at its point and are
        // numbers elsewhere.
        let m = Couplers::for_film("x", Polarity::Negative).matrix();
        for positive in [false, true] {
            let before = curves_before_couplers(&le, &curves, &m, None, positive);
            assert!(before[1][0].is_nan() && before[2][1].is_nan());
            assert!(before[0].iter().all(|v| v.is_finite()), "{before:?}");
            assert!(before[3].iter().all(|v| v.is_finite()), "{before:?}");
            let dev = FilmDevelop::new(
                &le,
                &curves,
                1.0,
                Some(&Couplers::for_film("x", Polarity::Negative)),
                if positive {
                    Polarity::Positive
                } else {
                    Polarity::Negative
                },
            );
            for x in [-2.0, 0.0, 0.5, 3.0, f64::INFINITY, f64::NEG_INFINITY] {
                let d = dev.develop([x; 3]);
                assert!(d.iter().all(|v| v.is_finite()), "{x}: {d:?}");
            }
            assert!(dev.develop([f64::NAN; 3]).iter().all(|v| v.is_nan()));
        }
    }

    #[test]
    fn the_coupler_matrix_has_donor_rows() {
        let c = Couplers::for_film("x", Polarity::Negative);
        let m = c.matrix();
        assert_eq!(m[0], [0.336, 0.353, 0.302]);
        assert_eq!(m[1], [0.154, 0.319, 0.353]);
        assert_eq!(m[2], [0.168, 0.226, 0.273]);
        let mut half = c;
        half.amount = 0.5;
        assert_eq!(half.matrix()[2][2], 0.1365);
        let v = Couplers::for_film("fujifilm_velvia_100", Polarity::Positive);
        assert_eq!(v.matrix()[0][0], 0.108);
    }

    /// A film's curves: a toe, a straight line of gamma about 0.65,
    /// and a shoulder.
    fn film_curves(le: &[f64]) -> Vec<[f64; 3]> {
        le.iter()
            .map(|&x| std::array::from_fn(|c| 0.2 + 2.4 * norm_cdf((x - 0.1 * c as f64) / 1.5)))
            .collect()
    }

    #[test]
    fn the_couplers_give_the_profiles_curves_back_on_a_grey_ramp() {
        // On a grey ramp (equal log exposure in every layer) the curves
        // before couplers, inhibited, are the profile's curves again:
        // that is how they were made.
        let le: Vec<f64> = (0..256).map(|i| -3.0 + 7.0 * i as f64 / 255.0).collect();
        let curves = film_curves(&le);
        let c = Couplers::for_film("x", Polarity::Negative);
        let dev = FilmDevelop::new(&le, &curves, 1.0, Some(&c), Polarity::Negative);
        let plain = FilmDevelop::new(&le, &curves, 1.0, None, Polarity::Negative);
        for x in [-1.5, -0.5, 0.0, 0.7, 1.4] {
            let a = dev.develop([x; 3]);
            let b = plain.develop([x; 3]);
            for ch in 0..3 {
                assert!((a[ch] - b[ch]).abs() < 2e-3, "{x}: {a:?} {b:?}");
            }
        }
        // Off the grey ramp the couplers raise saturation: more red
        // exposure inhibits green and blue, so they come out thinner
        // than without couplers.
        let a = dev.develop([0.8, 0.0, 0.0]);
        let b = plain.develop([0.8, 0.0, 0.0]);
        assert!(a[1] < b[1] && a[2] < b[2], "{a:?} {b:?}");
        // The normalized curves start at zero density.
        assert!(plain.develop([-10.0; 3]).iter().all(|d| d.abs() < 1e-12));
    }

    #[test]
    fn one_emulsions_couplers_are_its_first_layers_alone() {
        for polarity in [Polarity::Negative, Polarity::Positive] {
            let c = Couplers::for_film("x", polarity);
            let m = c.single_emulsion().matrix();
            for (i, row) in m.iter().enumerate() {
                for (j, v) in row.iter().enumerate() {
                    let want = if i == j { c.samelayer[0] } else { 0.0 };
                    assert_eq!(*v, want, "{polarity:?} {i} {j}");
                }
            }
        }
        // A black and white profile takes them; a color one keeps its own.
        let pack = crate::testing::synthetic_pack_bw();
        let bw = Couplers::for_profile(&pack.profiles["test_bw"]);
        assert_eq!(bw.matrix()[0][1], 0.0);
        assert_eq!(bw.samelayer, [0.336; 3]);
        let color = Couplers::for_profile(&pack.profiles["test_film"]);
        assert_eq!(color, Couplers::for_film("test_film", Polarity::Negative));
    }

    #[test]
    fn a_positive_develops_thinner_with_light_and_its_couplers_hold_grey() {
        // A slide: density falls as exposure rises. Its couplers act on
        // silver (the maximum less the density), and give its curves
        // back on a grey ramp as a negative's do.
        let le: Vec<f64> = (0..256).map(|i| -3.0 + 7.0 * i as f64 / 255.0).collect();
        let curves: Vec<[f64; 3]> = le
            .iter()
            .map(|&x| std::array::from_fn(|c| 0.2 + 3.0 * norm_cdf(-(x - 0.1 * c as f64) / 0.8)))
            .collect();
        let c = Couplers::for_film("x", Polarity::Positive);
        let dev = FilmDevelop::new(&le, &curves, 1.0, Some(&c), Polarity::Positive);
        let plain = FilmDevelop::new(&le, &curves, 1.0, None, Polarity::Positive);
        let mut last = f64::INFINITY;
        for i in 0..60 {
            let x = -2.5 + 0.1 * i as f64;
            let a = dev.develop([x; 3]);
            let b = plain.develop([x; 3]);
            assert!(a[1] < last, "{x}: {a:?}");
            last = a[1];
            for ch in 0..3 {
                assert!((a[ch] - b[ch]).abs() < 2e-3, "{x}: {a:?} {b:?}");
            }
        }
        // Off the grey ramp the couplers pull the colors apart here too:
        // less light on red leaves more red dye and less red silver, so
        // less inhibition falls on green and blue, which take more
        // effective exposure and come out thinner than without.
        let a = dev.develop([-0.8, 0.0, 0.0]);
        let b = plain.develop([-0.8, 0.0, 0.0]);
        assert!(a[1] < b[1] && a[2] < b[2], "{a:?} {b:?}");
        // The normalized curves end at zero density under most light.
        assert!(plain.develop([10.0; 3]).iter().all(|d| d.abs() < 1e-12));
    }

    #[test]
    fn a_model_is_its_sum_of_normals() {
        let model = CurvesModel {
            centers: vec![vec![0.0, 1.0]; 3],
            amplitudes: vec![vec![1.0, 0.5]; 3],
            sigmas: vec![vec![0.5, 0.25]; 3],
        };
        let le = [-5.0, 0.0, 1.0, 5.0];
        let neg = curves_from_model(&model, &le, Polarity::Negative);
        assert!(neg[0][0].abs() < 1e-6);
        assert!((neg[1][0] - (0.5 + 0.5 * norm_cdf(-4.0))).abs() < 1e-12);
        assert!((neg[2][1] - (norm_cdf(2.0) + 0.25)).abs() < 1e-12);
        assert!((neg[3][2] - 1.5).abs() < 1e-6);
        let pos = curves_from_model(&model, &le, Polarity::Positive);
        assert!((pos[0][0] - 1.5).abs() < 1e-6 && pos[3][0].abs() < 1e-6);
        // The distribution function against its known values.
        assert!((norm_cdf(1.0) - 0.841_344_746_068_542_9).abs() < 1e-15);
        assert!((norm_cdf(-3.0) - 0.001_349_898_031_630_094_6).abs() < 1e-16);
    }

    #[test]
    fn langmuir_couplers_hold_the_grey_ramp_for_negatives_and_slides() {
        let lm = Langmuir {
            k: [2.0, 1.5, 3.0],
            x_ref: [1.0, 0.75, 1.5],
        };
        // Operating point is fixed: S(x_ref) == x_ref.
        let at_ref = lm.apply(lm.x_ref);
        for c in 0..3 {
            assert!((at_ref[c] - lm.x_ref[c]).abs() < 1e-12);
        }
        let le: Vec<f64> = (0..256).map(|i| -3.0 + 7.0 * i as f64 / 255.0).collect();
        // Negative (donor saturation) and positive (receiver saturation)
        // both reproduce the profile's own curves on a grey ramp.
        for pol in [Polarity::Negative, Polarity::Positive] {
            let curves: Vec<[f64; 3]> = le
                .iter()
                .map(|&x| {
                    let s = if pol == Polarity::Positive { -1.0 } else { 1.0 };
                    std::array::from_fn(|c| 0.2 + 2.5 * norm_cdf(s * (x - 0.1 * c as f64) / 0.9))
                })
                .collect();
            let mut c = Couplers::for_film("x", pol);
            c.langmuir = true;
            let dev = FilmDevelop::new(&le, &curves, 1.0, Some(&c), pol);
            let plain = FilmDevelop::new(&le, &curves, 1.0, None, pol);
            for i in 0..50 {
                let x = -2.0 + 0.1 * i as f64;
                let a = dev.develop([x; 3]);
                let b = plain.develop([x; 3]);
                for ch in 0..3 {
                    assert!((a[ch] - b[ch]).abs() < 3e-3, "{pol:?} {x}: {a:?} {b:?}");
                }
            }
            // Off the grey ramp, Langmuir saturation differs from linear.
            let mut lin = c;
            lin.langmuir = false;
            let dev_lin = FilmDevelop::new(&le, &curves, 1.0, Some(&lin), pol);
            let sat = dev.develop([-1.0, 0.2, 0.8]);
            let un = dev_lin.develop([-1.0, 0.2, 0.8]);
            assert!(
                (0..3).any(|ch| (sat[ch] - un[ch]).abs() > 1e-3),
                "{pol:?}: {sat:?} vs {un:?}"
            );
        }
    }
}
