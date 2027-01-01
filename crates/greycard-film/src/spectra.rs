//! Spectra on the film model's grid: the CIE illuminants, light sources, a black
//! body, the enlarger's lamp (a black body through a Schott KG3 heat
//! filter), and its dichroic color filters.
//!
//! Ported from spektrafilm (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/config.py` (the grid), `model/illuminants.py`
//! (`standard_illuminant`, `black_body_spectrum`), `model/color_filters.py`
//! (`create_combined_dichroic_filter`, `DichroicFilters.apply` and
//! `apply_cc`, `GenericFilter.apply`), and `utils/io.py` (`load_filter`),
//! copyright 2026 Andrea Volpato, GPL-3.0-or-later as the project's CITATION.cff
//! states it (its LICENSE is the GPLv3 text). Upstream builds its
//! illuminants with the colour-science library; the D series here is
//! the CIE's method on the CIE's basis ([`crate::cie`]) and meets the
//! tables colour-science carries, and the filter curves are resampled
//! by the Akima spline scipy's `Akima1DInterpolator` computes, which we
//! wrote from Akima's method (J. ACM 17, 1970) as scipy states it.

use crate::Error;
use crate::{cie, light_sources};

/// The bands: 380 to 780 nm in 5 nm steps.
pub const BANDS: usize = 81;
/// The first band's wavelength, nm.
pub const FIRST_NM: f64 = 380.0;
/// The step between bands, nm.
pub const STEP_NM: f64 = 5.0;

/// A quantity per band.
pub type Spectrum = [f64; BANDS];

/// Band `i`'s wavelength, nm.
pub fn wavelength(i: usize) -> f64 {
    FIRST_NM + STEP_NM * i as f64
}

/// The grid's wavelengths, nm.
pub fn wavelengths() -> Spectrum {
    std::array::from_fn(wavelength)
}

/// A spectrum scaled to a mean of one over the bands, as upstream
/// normalizes every illuminant.
pub fn normalized(mut s: Spectrum) -> Spectrum {
    let mean = s.iter().sum::<f64>() / BANDS as f64;
    if mean != 0.0 && mean.is_finite() {
        for v in &mut s {
            *v /= mean;
        }
    }
    s
}

/// A spectrum's tristimulus values under the CIE 1931 2 degree
/// observer, unweighted by the band width.
pub fn xyz(s: &Spectrum) -> [f64; 3] {
    let mut out = [0.0; 3];
    for (v, cmf) in s.iter().zip(cie::CMF_1931_2.iter()) {
        for c in 0..3 {
            out[c] += v * cmf[c];
        }
    }
    out
}

/// A spectrum's chromaticity, x and y.
pub fn xy(s: &Spectrum) -> [f64; 2] {
    let [x, y, z] = xyz(s);
    let sum = x + y + z;
    [x / sum, y / sum]
}

/// A CIE daylight illuminant at a correlated color temperature, by
/// CIE 15's method: the chromaticity from the temperature, M1 and M2
/// rounded to three places as the CIE rounds them for its tables, the
/// basis summed at 10 nm, and the 5 nm bands between interpolated
/// linearly. Relative, as the CIE's tables are (near 100 at 560 nm).
/// Valid from 4000 to 25000 K.
pub fn daylight(cct: f64) -> Spectrum {
    let t = cct.clamp(4000.0, 25000.0);
    let x = if t <= 7000.0 {
        -4.6070e9 / t.powi(3) + 2.9678e6 / t.powi(2) + 0.09911e3 / t + 0.244063
    } else {
        -2.0064e9 / t.powi(3) + 1.9018e6 / t.powi(2) + 0.24748e3 / t + 0.237040
    };
    let y = -3.0 * x * x + 2.870 * x - 0.275;
    let m = 0.0241 + 0.2562 * x - 0.7341 * y;
    let round3 = |v: f64| (v * 1000.0).round() / 1000.0;
    let m1 = round3((-1.3515 - 1.7703 * x + 5.9114 * y) / m);
    let m2 = round3((0.0300 - 31.4424 * x + 30.0717 * y) / m);
    let at10 = |k: usize| cie::S0[k] + m1 * cie::S1[k] + m2 * cie::S2[k];
    std::array::from_fn(|i| {
        if i % 2 == 0 {
            at10(i / 2)
        } else {
            0.5 * (at10(i / 2) + at10(i / 2 + 1))
        }
    })
}

/// A daylight illuminant named by its nominal temperature, D50 for
/// 5000: the CIE's tables are made at the nominal temperature times
/// 1.4388 / 1.4380, for the change in the second radiation constant
/// since they were defined.
pub fn daylight_nominal(nominal: f64) -> Spectrum {
    daylight(nominal * 1.4388 / 1.4380)
}

/// A black body's spectral radiance at a temperature, unnormalized,
/// by Planck's law. Upstream calls colour-science's
/// `blackbody_spectral_radiance`, whose second radiation constant is
/// 1.4388e-2 m K, the value of ITS-90 and the CIE, not the 1.43877e-2
/// of the SI's exact constants; we use the same, which moves the 380
/// nm band by 6e-5 after normalization. The first constant is a scale
/// the normalization removes.
pub fn black_body(kelvin: f64) -> Spectrum {
    const C2: f64 = 1.4388e-2;
    std::array::from_fn(|i| {
        let l = wavelength(i) * 1e-9;
        l.powi(-5) / ((C2 / (l * kelvin)).exp() - 1.0)
    })
}

/// The illuminants a profile names, by upstream's labels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Illuminant {
    /// A CIE daylight illuminant by nominal temperature: `D50`, `D55`,
    /// `D65`, `D75`.
    Daylight(u32),
    /// A black body, `BB3400`.
    BlackBody(f64),
    /// `TH-KG3`: a tungsten halogen lamp, a 3400 K black body, through
    /// a Schott KG3 heat-absorbing filter. The enlarger's lamp.
    TungstenKg3,
    /// `T`: the Incandescent source for tungsten-balanced films.
    Incandescent,
    /// `K75P`: the Kinoton 75P projector for viewing cine prints.
    Kinoton75P,
}

impl Illuminant {
    /// The illuminant upstream's label names.
    pub fn parse(label: &str) -> Result<Self, Error> {
        let unknown = || Error::Illuminant(label.into());
        Ok(match label {
            "TH-KG3" => Self::TungstenKg3,
            "T" => Self::Incandescent,
            "K75P" => Self::Kinoton75P,
            _ => {
                if let Some(t) = label.strip_prefix("BB") {
                    let t: f64 = t.parse().map_err(|_| unknown())?;
                    if !(500.0..=50000.0).contains(&t) {
                        return Err(unknown());
                    }
                    Self::BlackBody(t)
                } else if let Some(n) = label.strip_prefix('D') {
                    match n {
                        "50" | "55" | "65" | "75" => {
                            Self::Daylight(n.parse::<u32>().map_err(|_| unknown())? * 100)
                        }
                        _ => return Err(unknown()),
                    }
                } else {
                    return Err(unknown());
                }
            }
        })
    }

    /// The label upstream writes.
    pub fn label(&self) -> String {
        match self {
            Self::Daylight(t) => format!("D{}", t / 100),
            Self::BlackBody(t) => format!("BB{t}"),
            Self::TungstenKg3 => "TH-KG3".into(),
            Self::Incandescent => "T".into(),
            Self::Kinoton75P => "K75P".into(),
        }
    }

    /// The spectrum, normalized to a mean of one as upstream's
    /// `standard_illuminant` returns it. Only the enlarger's lamp needs
    /// the KG3 filter's transmittance from the pack.
    pub fn spectrum(&self, kg3: Option<&Spectrum>) -> Result<Spectrum, Error> {
        let s = match *self {
            Self::Daylight(6500) => cie::D65,
            Self::Daylight(t) => daylight_nominal(t as f64),
            Self::BlackBody(t) => black_body(t),
            Self::TungstenKg3 => {
                let kg3 = kg3.ok_or_else(|| Error::IlluminantData(self.label()))?;
                let bb = black_body(3400.0);
                filter_apply(&bb, kg3, 1.0)
            }
            Self::Incandescent => light_sources::INCANDESCENT,
            Self::Kinoton75P => light_sources::KINOTON_75P,
        };
        Ok(normalized(s))
    }
}

/// A filter's transmittance applied to a light at a strength from 0
/// (no filter) to 1 (the whole filter): upstream's
/// `GenericFilter.apply`.
pub fn filter_apply(light: &Spectrum, transmittance: &Spectrum, strength: f64) -> Spectrum {
    std::array::from_fn(|i| light[i] * (1.0 - (1.0 - transmittance[i]) * strength))
}

/// Three dichroic filters, cyan, magenta, and yellow, as
/// transmittance per band.
#[derive(Debug, Clone, PartialEq)]
pub struct Dichroics {
    pub cmy: [Spectrum; 3],
}

impl Dichroics {
    /// The filters upstream's enlarger uses: its `custom` set, edges
    /// as error functions (`create_combined_dichroic_filter` with
    /// edges 516, 500, 610, and 607 nm and transitions 12, 8, 8, and
    /// 8 nm). Not a vendor's measured curves.
    pub fn enlarger() -> Self {
        Self::from_edges([516.0, 500.0, 610.0, 607.0], [12.0, 8.0, 8.0, 8.0])
    }

    /// Filters from their edges and transition widths, nm: yellow's
    /// rising edge, magenta's falling and rising edges (the falling one
    /// up to 550 nm), and cyan's falling edge.
    pub fn from_edges(edges: [f64; 4], transitions: [f64; 4]) -> Self {
        let mut cmy = [[0.0; BANDS]; 3];
        for i in 0..BANDS {
            let l = wavelength(i);
            let y = libm::erf((l - edges[0]) / transitions[0]);
            let m = if l <= 550.0 {
                -libm::erf((l - edges[1]) / transitions[1])
            } else {
                libm::erf((l - edges[2]) / transitions[2])
            };
            let c = -libm::erf((l - edges[3]) / transitions[3]);
            cmy[0][i] = c / 2.0 + 0.5;
            cmy[1][i] = m / 2.0 + 0.5;
            cmy[2][i] = y / 2.0 + 0.5;
        }
        Self { cmy }
    }

    /// A light through the three filters, each dialed in by its
    /// transmittance at full strength (1 is no filter): upstream's
    /// `DichroicFilters.apply`.
    pub fn apply(&self, light: &Spectrum, transmittance: [f64; 3]) -> Spectrum {
        std::array::from_fn(|i| {
            let mut total = 1.0;
            for (f, t) in self.cmy.iter().zip(transmittance) {
                total *= 1.0 - (1.0 - f[i]) * (1.0 - t);
            }
            light[i] * total
        })
    }

    /// A light through the filters dialed in Kodak CC units, cyan,
    /// magenta, and yellow: 100 units are a density of 1.0.
    pub fn apply_cc(&self, light: &Spectrum, cc: [f64; 3]) -> Spectrum {
        self.apply(light, cc.map(|v| 10f64.powf(-v / 100.0)))
    }
}

/// Measured points of a curve resampled to the grid by the Akima
/// spline, as upstream's `load_filter` does: repeated wavelengths keep
/// their first value, the points are sorted, and `scale` divides the
/// values (100 for a curve in percent). The points must span the grid;
/// scipy would answer NaN outside them, and we refuse the curve rather
/// than carry a NaN.
pub fn akima_resample(points: &[(f64, f64)], scale: f64) -> Result<Spectrum, String> {
    let mut pts: Vec<(f64, f64)> = points.to_vec();
    if pts.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return Err("a point is not a finite number".into());
    }
    // Stable, so of repeated wavelengths the first stays first, as
    // numpy's `unique(return_index=True)` keeps it.
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    pts.dedup_by(|later, earlier| later.0 == earlier.0);
    let n = pts.len();
    if n < 3 {
        return Err(format!("{n} distinct points, at least 3 wanted"));
    }
    if pts[0].0 > FIRST_NM || pts[n - 1].0 < wavelength(BANDS - 1) {
        return Err(format!(
            "the points span {} to {} nm, short of {} to {} nm",
            pts[0].0,
            pts[n - 1].0,
            FIRST_NM,
            wavelength(BANDS - 1)
        ));
    }
    let x: Vec<f64> = pts.iter().map(|p| p.0).collect();
    let y: Vec<f64> = pts.iter().map(|p| p.1 / scale).collect();
    let t = akima_slopes(&x, &y);
    let mut out = [0.0; BANDS];
    let mut k = 0;
    for (i, o) in out.iter_mut().enumerate() {
        let l = wavelength(i);
        while k + 2 < n && x[k + 1] <= l {
            k += 1;
        }
        let h = x[k + 1] - x[k];
        let m = (y[k + 1] - y[k]) / h;
        let c2 = (3.0 * m - 2.0 * t[k] - t[k + 1]) / h;
        let c3 = (t[k] + t[k + 1] - 2.0 * m) / (h * h);
        let d = l - x[k];
        *o = y[k] + d * (t[k] + d * (c2 + d * c3));
    }
    if out.iter().any(|v| !v.is_finite()) {
        return Err("the spline is not finite".into());
    }
    Ok(out)
}

/// The Akima slope at each point, as scipy's `Akima1DInterpolator`
/// (method "akima") sets it: two slopes extrapolated past each end,
/// each point's slope the weighted mean of its neighbors' segment
/// slopes, and the plain mean where the weights vanish.
fn akima_slopes(x: &[f64], y: &[f64]) -> Vec<f64> {
    let n = x.len();
    let mut m = Vec::with_capacity(n + 3);
    let seg: Vec<f64> = (0..n - 1)
        .map(|i| (y[i + 1] - y[i]) / (x[i + 1] - x[i]))
        .collect();
    let mm = 2.0 * seg[0] - seg[1];
    let mmm = 2.0 * mm - seg[0];
    let mp = 2.0 * seg[n - 2] - seg[n - 3];
    let mpp = 2.0 * mp - seg[n - 2];
    m.push(mmm);
    m.push(mm);
    m.extend_from_slice(&seg);
    m.push(mp);
    m.push(mpp);
    let dm: Vec<f64> = m.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
    let f1 = &dm[2..];
    let f2 = &dm[..n];
    let f12: Vec<f64> = f1.iter().zip(f2).map(|(a, b)| a + b).collect();
    let big = f12.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    (0..n)
        .map(|i| {
            if f12[i] > 1e-9 * big {
                (f1[i] * m[i + 1] + f2[i] * m[i + 2]) / f12[i]
            } else {
                0.5 * (m[i + 3] + m[i])
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The CIE's own D50 and D55 tables, 380 to 780 nm at 5 nm, as
    /// colour-science and the CIE publish them (D50 to three places, as
    /// vkdt's `cie1931.h` copies it; D55 to the four places colord's
    /// copy keeps, times 100). Here only to check [`daylight`].
    const D50_CIE: [f64; BANDS] = [
        24.488, 27.179, 29.871, 39.589, 49.308, 52.910, 56.513, 58.273, 60.034, 58.926, 57.818,
        66.321, 74.825, 81.036, 87.247, 88.930, 90.612, 90.990, 91.368, 93.238, 95.109, 93.536,
        91.963, 93.843, 95.724, 96.169, 96.613, 96.871, 97.129, 99.614, 102.099, 101.427, 100.755,
        101.536, 102.317, 101.159, 100.000, 98.868, 97.735, 98.327, 98.918, 96.208, 93.499, 95.593,
        97.688, 98.478, 99.269, 99.155, 99.042, 97.382, 95.722, 97.290, 98.857, 97.262, 95.667,
        96.929, 98.190, 100.597, 103.003, 101.068, 99.133, 93.257, 87.381, 89.492, 91.604, 92.246,
        92.889, 84.872, 76.854, 81.683, 86.511, 89.546, 92.580, 85.405, 78.230, 67.961, 57.692,
        70.307, 82.923, 80.599, 78.274,
    ];
    const D55_CIE: [f64; BANDS] = [
        32.58, 35.34, 38.09, 49.52, 60.95, 64.75, 68.55, 70.07, 71.58, 69.75, 67.91, 76.76, 85.61,
        91.80, 97.99, 99.23, 100.46, 100.19, 99.91, 101.33, 102.74, 100.41, 98.08, 99.38, 100.68,
        100.69, 100.70, 100.34, 99.99, 102.10, 104.21, 103.16, 102.10, 102.53, 102.97, 101.48,
        100.00, 98.61, 97.22, 97.48, 97.75, 94.59, 91.43, 92.93, 94.42, 94.78, 95.14, 94.68, 94.22,
        92.33, 90.45, 91.39, 92.33, 90.59, 88.85, 89.59, 90.32, 92.13, 93.95, 91.95, 89.96, 84.82,
        79.68, 81.26, 82.84, 83.84, 84.84, 77.54, 70.24, 74.77, 79.30, 82.15, 84.99, 78.44, 71.88,
        62.34, 52.79, 64.36, 75.93, 73.87, 71.82,
    ];

    #[test]
    fn the_daylight_basis_rebuilds_the_cie_tables() {
        let d50 = daylight_nominal(5000.0);
        let d55 = daylight_nominal(5500.0);
        for i in 0..BANDS {
            // Each table is rounded to its last place: half a unit.
            assert!(
                (d50[i] - D50_CIE[i]).abs() <= 0.0005 + 1e-9,
                "D50 at {} nm",
                wavelength(i)
            );
            assert!(
                (d55[i] - D55_CIE[i]).abs() <= 0.005 + 1e-9,
                "D55 at {} nm",
                wavelength(i)
            );
        }
    }

    #[test]
    fn illuminants_have_a_mean_of_one_and_their_white_points() {
        // xy of the CIE's white points, 2 degree observer.
        for (label, want) in [
            ("D50", [0.3457, 0.3585]),
            ("D55", [0.3324, 0.3474]),
            ("D65", [0.3127, 0.3290]),
            ("D75", [0.2990, 0.3149]),
        ] {
            let s = Illuminant::parse(label).unwrap().spectrum(None).unwrap();
            let mean = s.iter().sum::<f64>() / BANDS as f64;
            assert!((mean - 1.0).abs() < 1e-12, "{label} mean {mean}");
            let got = xy(&s);
            // The 5 nm sum over 380 to 780 nm against the 1 nm white
            // points: within a few parts in ten thousand.
            assert!((got[0] - want[0]).abs() < 5e-4, "{label} x {}", got[0]);
            assert!((got[1] - want[1]).abs() < 5e-4, "{label} y {}", got[1]);
        }
    }

    #[test]
    fn equal_energy_sits_at_a_third() {
        let got = xy(&[1.0; BANDS]);
        assert!((got[0] - 1.0 / 3.0).abs() < 1e-3 && (got[1] - 1.0 / 3.0).abs() < 1e-3);
    }

    #[test]
    fn a_black_body_sits_on_the_planckian_locus() {
        for t in [2856.0, 3400.0, 5000.0, 6500.0] {
            let s = Illuminant::BlackBody(t).spectrum(None).unwrap();
            let got = xy(&s);
            let want = rawcolor::cct::planckian_locus(t);
            assert!(
                (got[0] - want.x).abs() < 1e-3,
                "{t} K x {} vs {}",
                got[0],
                want.x
            );
            assert!(
                (got[1] - want.y).abs() < 1e-3,
                "{t} K y {} vs {}",
                got[1],
                want.y
            );
        }
    }

    #[test]
    fn the_lamp_is_the_black_body_through_its_filter() {
        // A filter passing everything leaves the 3400 K black body.
        let open = [1.0; BANDS];
        let lamp = Illuminant::TungstenKg3.spectrum(Some(&open)).unwrap();
        let bb = Illuminant::BlackBody(3400.0).spectrum(None).unwrap();
        for i in 0..BANDS {
            assert!((lamp[i] - bb[i]).abs() < 1e-12);
        }
        // A filter cutting the red half moves the lamp toward blue and
        // keeps its mean at one.
        let kg3: Spectrum = std::array::from_fn(|i| if wavelength(i) < 650.0 { 0.9 } else { 0.2 });
        let lamp = Illuminant::TungstenKg3.spectrum(Some(&kg3)).unwrap();
        assert!((lamp.iter().sum::<f64>() / BANDS as f64 - 1.0).abs() < 1e-12);
        assert!(xy(&lamp)[0] < xy(&bb)[0]);
        assert!(matches!(
            Illuminant::TungstenKg3.spectrum(None),
            Err(Error::IlluminantData(_))
        ));
    }

    #[test]
    fn labels_parse_and_round_trip() {
        for label in ["D50", "D55", "D65", "D75", "TH-KG3", "T", "K75P", "BB3400"] {
            assert_eq!(Illuminant::parse(label).unwrap().label(), label);
        }
        for bad in ["", "D", "D51", "BB", "BBx", "BB1e9", "TH-KG3-L", "d50"] {
            assert!(Illuminant::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn tungsten_and_projector_lights_have_their_measured_white_points() {
        // Colour's 1931 2° observer summed against its aligned light sources.
        for (light, expected) in [
            (Illuminant::Incandescent, [0.4507325976, 0.4080496034]),
            (Illuminant::Kinoton75P, [0.3152468589, 0.3328584711]),
        ] {
            let s = light.spectrum(None).unwrap();
            assert!(s.iter().all(|v| v.is_finite() && *v >= 0.0));
            assert!((s.iter().sum::<f64>() / BANDS as f64 - 1.0).abs() < 1e-12);
            for (got, want) in xy(&s).into_iter().zip(expected) {
                assert!((got - want).abs() < 1e-8, "{light:?}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn the_enlarger_filters_pass_and_cut_their_bands() {
        let d = Dichroics::enlarger();
        for f in &d.cmy {
            assert!(f.iter().all(|t| (0.0..=1.0).contains(t)));
        }
        let at = |nm: f64| ((nm - FIRST_NM) / STEP_NM) as usize;
        // Cyan cuts red, magenta cuts green, yellow cuts blue.
        assert!(d.cmy[0][at(450.0)] > 0.99 && d.cmy[0][at(700.0)] < 0.01);
        assert!(d.cmy[1][at(450.0)] > 0.99 && d.cmy[1][at(550.0)] < 0.01);
        assert!(d.cmy[1][at(700.0)] > 0.99);
        assert!(d.cmy[2][at(450.0)] < 0.01 && d.cmy[2][at(600.0)] > 0.99);
        // No filter dialed in is no change; 100 CC of yellow takes a
        // density of 1.0, 90%, out of the blue it cuts and leaves red.
        let light = [1.0; BANDS];
        assert_eq!(d.apply_cc(&light, [0.0; 3]), light);
        let y = d.apply_cc(&light, [0.0, 0.0, 100.0]);
        assert!((y[at(420.0)] - 0.1).abs() < 1e-3);
        assert!((y[at(700.0)] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn akima_reproduces_a_line_where_every_weight_vanishes() {
        // On a line every segment slope is the same, so every weight
        // |m[i+1] - m[i]| is zero and each slope comes from the fill
        // branch, the plain mean.
        let line: Vec<(f64, f64)> = (0..30)
            .map(|i| (300.0 + 20.0 * i as f64, 0.5 + 0.001 * i as f64))
            .collect();
        let s = akima_resample(&line, 1.0).unwrap();
        for (i, v) in s.iter().enumerate() {
            let want = 0.5 + 0.001 * (wavelength(i) - 300.0) / 20.0;
            assert!((v - want).abs() < 1e-12);
        }
    }

    #[test]
    fn akima_weighs_the_neighbors_slopes_as_the_method_says() {
        // Points every 40 nm from 280 to 840 nm, flat at 0, a rise
        // through 1, 3, and 6 to 7 at 400 to 520 nm, flat at 7 after.
        // The segment slopes, per nm, with s2 the 360-400 nm segment:
        // s2 = 0, s3 = 1/40, s4 = 2/40, s5 = 3/40, s6 = 1/40, s7 = 0.
        // Akima's slope at point i is
        //   t_i = (|s_{i+1} - s_i| s_{i-1} + |s_{i-1} - s_{i-2}| s_i)
        //         / (|s_{i+1} - s_i| + |s_{i-1} - s_{i-2}|).
        // At 400 nm: weights 1/40 and 0, so t = s2 = 0.
        // At 440 nm: weights 1/40 and 1/40, so t = (s3 + s4) / 2 = 0.0375.
        // At 480 nm: weights 2/40 and 1/40, so
        //   t = (2 s4 + s5) / 3 = 7/120.
        // On a segment from x0 the Hermite cubic is
        //   y = y0 + d t0 + d^2 (3m - 2 t0 - t1) / h + d^3 (t0 + t1 - 2m) / h^2
        // with m the segment's slope, h = 40, and d = x - x0.
        // 420 nm, on 400-440 (y0 0, m 1/40, t0 0, t1 0.0375), d 20:
        //   400 (0.075 - 0.0375) / 40 + 8000 (0.0375 - 0.05) / 1600 = 0.3125.
        // 450 nm, on 440-480 (y0 1, m 2/40, t0 0.0375, t1 7/120), d 10:
        //   1 + 0.375 + 100 (1/60) / 40 - 1000 (1/240) / 1600
        //   = 1 + 0.375 + 1/24 - 1/384 = 1 + 159/384.
        // 460 nm, d 20: 1 + 0.75 + 400 (1/60) / 40 - 8000 (1/240) / 1600
        //   = 1.75 + 1/6 - 1/48 = 1.75 + 7/48.
        let ys = [
            0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 6.0, 7.0, 7.0, 7.0, 7.0, 7.0, 7.0, 7.0, 7.0,
        ];
        let pts: Vec<(f64, f64)> = ys
            .iter()
            .enumerate()
            .map(|(i, y)| (280.0 + 40.0 * i as f64, *y))
            .collect();
        let s = akima_resample(&pts, 1.0).unwrap();
        let at = |nm: f64| s[((nm - FIRST_NM) / STEP_NM) as usize];
        for (nm, want) in [
            (400.0, 0.0),
            (420.0, 0.3125),
            (440.0, 1.0),
            (450.0, 1.0 + 159.0 / 384.0),
            (460.0, 1.75 + 7.0 / 48.0),
            (480.0, 3.0),
        ] {
            assert!(
                (at(nm) - want).abs() < 1e-12,
                "{nm} nm: {} vs {want}",
                at(nm)
            );
        }
    }

    #[test]
    fn akima_keeps_the_first_of_a_repeated_wavelength() {
        // As numpy's `unique(return_index=True)` keeps it, whatever the
        // order the rest comes in.
        let line: Vec<(f64, f64)> = (0..30)
            .filter(|i| *i != 5)
            .map(|i| (300.0 + 20.0 * i as f64, 0.5 + 0.001 * i as f64))
            .collect();
        let mut first_on_line = line.clone();
        first_on_line.reverse();
        first_on_line.insert(3, (400.0, 0.505));
        first_on_line.push((400.0, 99.0));
        let mut first_off_line = line.clone();
        first_off_line.insert(3, (400.0, 99.0));
        first_off_line.push((400.0, 0.505));
        let on = akima_resample(&first_on_line, 1.0).unwrap();
        let off = akima_resample(&first_off_line, 1.0).unwrap();
        let band = ((400.0 - FIRST_NM) / STEP_NM) as usize;
        assert!((on[band] - 0.505).abs() < 1e-12);
        assert!((off[band] - 99.0).abs() < 1e-12);
    }

    #[test]
    fn akima_refuses_short_or_broken_curves() {
        assert!(akima_resample(&[(380.0, 1.0), (780.0, 1.0)], 1.0).is_err());
        let short: Vec<(f64, f64)> = (0..10).map(|i| (400.0 + 40.0 * i as f64, 1.0)).collect();
        assert!(akima_resample(&short, 1.0).is_err());
        let nan = [(300.0, 1.0), (500.0, f64::NAN), (900.0, 1.0)];
        assert!(akima_resample(&nan, 1.0).is_err());
    }
}
