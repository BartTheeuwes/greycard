//! Exposing the film: a scene color's spectrum, found by its
//! chromaticity in Hanatos's table of irradiance spectra, weighed by
//! the film's three sensitivities. The weighing is done once per film
//! into a 2D table over the chromaticity (`TcTable`), and a pixel is a
//! lookup in it scaled by the color's X + Y + Z.
//!
//! Ported from spektrafilm (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/utils/spectral_upsampling.py` (`_tri2quad`,
//! `_quad2tri`, `_illuminant_to_xy`, `_rgb_to_tc_b`,
//! `eval_erf4_spectral_bandpass`, `compute_hanatos2025_tc_lut`,
//! `rgb_to_raw_hanatos2025`), `utils/gamut_compression.py`
//! (`remap_tc_lut_for_compression`), and `utils/fast_interp_lut.py`
//! (`mitchell_weight`, `safe_index`, `cubic_coordinate_base_fraction`,
//! `_cubic_interp_lut_at_2d`), copyright 2026 Andrea Volpato,
//! GPL-3.0-or-later as the project's CITATION.cff states it.

use crate::color::{self, M3, RgbSpace};
use crate::gamut::{self, Knee};
use crate::pack::SpectraTable;
use crate::spectra::{self, BANDS, Spectrum};

/// Triangular chromaticity to the table's square coordinates, each
/// clamped to [0, 1].
pub fn tri2quad(xy: [f64; 2]) -> [f64; 2] {
    let [tx, ty] = xy;
    let y = ty / (1.0 - tx).max(1e-10);
    let x = (1.0 - tx) * (1.0 - tx);
    [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)]
}

/// The table's square coordinates to triangular chromaticity.
pub fn quad2tri(q: [f64; 2]) -> [f64; 2] {
    let s = q[0].sqrt();
    [1.0 - s, q[1] * s]
}

/// A spectrum's chromaticity on the bands.
pub fn spectrum_xy(s: &Spectrum) -> [f64; 2] {
    spectra::xy(s)
}

/// The film's band-pass window, the same for each layer: an error
/// function rising at `c_uv` and one falling at `c_ir`, their widths
/// standard deviations, nm.
pub fn window_erf4(params: [f64; 4]) -> Spectrum {
    let [c_uv, s_uv, c_ir, s_ir] = params;
    let r2 = std::f64::consts::SQRT_2;
    std::array::from_fn(|i| {
        let l = spectra::wavelength(i);
        let uv = 0.5 * (1.0 + libm::erf((l - c_uv) / (s_uv * r2)));
        let ir = 0.5 * (1.0 - libm::erf((l - c_ir) / (s_ir * r2)));
        uv * ir
    })
}

/// The film's sensitivity through the window, the window scaled per
/// layer so the film's reference illuminant exposes each layer as much
/// as without it.
pub fn windowed_sensitivity(
    sensitivity: &[[f64; 3]; BANDS],
    window: &Spectrum,
    illuminant: &Spectrum,
) -> [[f64; 3]; BANDS] {
    let mut with = [0.0; 3];
    let mut without = [0.0; 3];
    for i in 0..BANDS {
        for c in 0..3 {
            with[c] += sensitivity[i][c] * illuminant[i] * window[i];
            without[c] += sensitivity[i][c] * illuminant[i];
        }
    }
    std::array::from_fn(|i| {
        std::array::from_fn(|c| sensitivity[i][c] * window[i] / (with[c] / without[c]))
    })
}

/// The film's response over the chromaticity: per table cell, the
/// three layers' exposure to the cell's spectrum, per unit X + Y + Z.
#[derive(Debug, Clone)]
pub(crate) struct TcTable {
    pub(crate) side: usize,
    pub(crate) data: Vec<[f64; 3]>,
}

impl TcTable {
    /// The table for a film's (windowed) sensitivity. With `compress`,
    /// the input gamut compression is baked in: the cell at a
    /// chromaticity holds what the plain table answers at its
    /// compressed chromaticity, bilinear, toward `white`.
    pub(crate) fn new(
        spectra: &SpectraTable,
        sensitivity: &[[f64; 3]; BANDS],
        compress: Option<(Knee, [f64; 2])>,
    ) -> Self {
        let side = spectra.side;
        let mut data = vec![[0.0; 3]; side * side];
        for i in 0..side {
            for j in 0..side {
                let s = spectra.at(i, j);
                let mut r = [0.0; 3];
                for (b, v) in s.iter().enumerate() {
                    let v = *v as f64;
                    for c in 0..3 {
                        r[c] += v * sensitivity[b][c];
                    }
                }
                data[i * side + j] = r;
            }
        }
        let plain = Self { side, data };
        match compress {
            None => plain,
            Some((knee, white)) => plain.remapped(knee, white),
        }
    }

    fn at(&self, i: usize, j: usize) -> [f64; 3] {
        self.data[i * self.side + j]
    }

    /// Every cell times `k`: its lookups, linear in the cells, too.
    pub(crate) fn scaled(mut self, k: f64) -> Self {
        for v in &mut self.data {
            *v = v.map(|c| c * k);
        }
        self
    }

    /// Bilinear at fractional indices, clamped to the table.
    fn bilinear(&self, ci: f64, cj: f64) -> [f64; 3] {
        let top = (self.side - 1) as f64;
        let ci = ci.clamp(0.0, top);
        let cj = cj.clamp(0.0, top);
        let i0 = (ci.floor() as usize).min(self.side - 1);
        let j0 = (cj.floor() as usize).min(self.side - 1);
        let i1 = (i0 + 1).min(self.side - 1);
        let j1 = (j0 + 1).min(self.side - 1);
        let (fi, fj) = (ci - i0 as f64, cj - j0 as f64);
        let (a, b, c, d) = (
            self.at(i0, j0),
            self.at(i0, j1),
            self.at(i1, j0),
            self.at(i1, j1),
        );
        std::array::from_fn(|k| {
            (1.0 - fi) * ((1.0 - fj) * a[k] + fj * b[k]) + fi * ((1.0 - fj) * c[k] + fj * d[k])
        })
    }

    fn remapped(&self, knee: Knee, white: [f64; 2]) -> Self {
        let locus = gamut::spectral_locus();
        let top = (self.side - 1) as f64;
        let mut data = vec![[0.0; 3]; self.side * self.side];
        for i in 0..self.side {
            for j in 0..self.side {
                let xy = quad2tri([i as f64 / top, j as f64 / top]);
                let xy = gamut::compress_xy_radial(xy, white, knee, &locus);
                let q = tri2quad(xy);
                data[i * self.side + j] = self.bilinear(q[0] * top, q[1] * top);
            }
        }
        Self {
            side: self.side,
            data,
        }
    }

    /// The Mitchell-Netravali cubic (B = C = 1/3) at square coordinates
    /// in [0, 1], the border reflected, the weights normalized. Not an
    /// interpolation: it smooths the cells it reads, as upstream's
    /// lookup does.
    pub(crate) fn lookup(&self, q: [f64; 2]) -> [f64; 3] {
        let n = self.side;
        let scale = (n - 1) as f64;
        let (xb, xf) = base_fraction(q[0] * scale, n);
        let (yb, yf) = base_fraction(q[1] * scale, n);
        let wx = [
            mitchell(xf + 1.0),
            mitchell(xf),
            mitchell(xf - 1.0),
            mitchell(xf - 2.0),
        ];
        let wy = [
            mitchell(yf + 1.0),
            mitchell(yf),
            mitchell(yf - 1.0),
            mitchell(yf - 2.0),
        ];
        let mut out = [0.0; 3];
        let mut sum = 0.0;
        for (i, wxi) in wx.iter().enumerate() {
            let xi = reflect(xb as i64 - 1 + i as i64, n);
            for (j, wyj) in wy.iter().enumerate() {
                let yj = reflect(yb as i64 - 1 + j as i64, n);
                let w = wxi * wyj;
                sum += w;
                let v = self.at(xi, yj);
                for c in 0..3 {
                    out[c] += w * v[c];
                }
            }
        }
        if sum != 0.0 {
            for o in &mut out {
                *o /= sum;
            }
        }
        out
    }
}

/// The Mitchell-Netravali kernel with B = C = 1/3.
fn mitchell(t: f64) -> f64 {
    const B: f64 = 1.0 / 3.0;
    const C: f64 = 1.0 / 3.0;
    let x = t.abs();
    if x < 1.0 {
        (1.0 / 6.0)
            * ((12.0 - 9.0 * B - 6.0 * C) * x.powi(3)
                + (-18.0 + 12.0 * B + 6.0 * C) * x.powi(2)
                + (6.0 - 2.0 * B))
    } else if x < 2.0 {
        (1.0 / 6.0)
            * ((-B - 6.0 * C) * x.powi(3)
                + (6.0 * B + 30.0 * C) * x.powi(2)
                + (-12.0 * B - 48.0 * C) * x
                + (8.0 * B + 24.0 * C))
    } else {
        0.0
    }
}

/// An index reflected into the table, about its first and last cells.
fn reflect(i: i64, n: usize) -> usize {
    let n = n as i64;
    let r = if i < 0 {
        -i
    } else if i >= n {
        2 * (n - 1) - i
    } else {
        i
    };
    r as usize
}

/// A coordinate's cell and fraction, clamped so the last cell's far
/// edge is the cell before it at 1. A NaN reads the first cell.
pub(crate) fn base_fraction(coord: f64, n: usize) -> (usize, f64) {
    let top = (n - 1) as f64;
    let c = if coord.is_nan() || coord <= 0.0 {
        0.0
    } else {
        coord.min(top)
    };
    if c >= top {
        return (n - 2, 1.0);
    }
    let b = c.floor();
    (b as usize, c - b)
}

/// The input's RGB to XYZ, adapted by CAT16 from its white to the
/// film's reference illuminant's chromaticity.
pub fn input_matrix(space: RgbSpace, film_white: [f64; 2]) -> M3 {
    color::mul(
        &color::adaptation(&color::CAT16, space.white(), film_white),
        &space.to_xyz(),
    )
}

/// A scene color's square coordinates and its X + Y + Z, `matrix`
/// from [`input_matrix`].
pub fn rgb_to_tc_b(matrix: &M3, rgb: [f64; 3]) -> ([f64; 2], f64) {
    let xyz = color::mulv(matrix, rgb);
    let b = xyz[0] + xyz[1] + xyz[2];
    let d = b.max(1e-10);
    let tc = tri2quad([xyz[0] / d, xyz[1] / d]);
    let b = if b.is_nan() {
        0.0
    } else if b.is_infinite() {
        b.signum() * f64::MAX
    } else {
        b
    };
    (tc, b)
}

/// The film's linear exposure to a scene color.
pub(crate) fn rgb_to_raw(table: &TcTable, matrix: &M3, rgb: [f64; 3]) -> [f64; 3] {
    let (tc, b) = rgb_to_tc_b(matrix, rgb);
    table.lookup(tc).map(|v| v * b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tri_and_quad_undo_each_other_in_the_triangle() {
        for (x, y) in [(0.3, 0.3), (0.1, 0.8), (0.7, 0.29), (0.01, 0.01)] {
            let q = tri2quad([x, y]);
            let back = quad2tri(q);
            assert!((back[0] - x).abs() < 1e-12 && (back[1] - y).abs() < 1e-12);
        }
        // Outside the triangle the coordinates clamp.
        let q = tri2quad([0.6, 0.6]);
        assert_eq!(q[1], 1.0);
    }

    #[test]
    fn the_mitchell_weights_sum_to_one_and_smooth() {
        for f in [0.0, 0.25, 0.5, 0.9] {
            let s: f64 = [f + 1.0, f, f - 1.0, f - 2.0]
                .iter()
                .map(|t| mitchell(*t))
                .sum();
            assert!((s - 1.0).abs() < 1e-12);
        }
        // At a cell it is not that cell: a sixth goes to each neighbor.
        assert!((mitchell(0.0) - 8.0 / 9.0).abs() < 1e-12);
        assert!((mitchell(1.0) - 1.0 / 18.0).abs() < 1e-12);
    }

    fn table_of(side: usize, f: impl Fn(usize, usize) -> [f64; 3]) -> TcTable {
        TcTable {
            side,
            data: (0..side * side).map(|k| f(k / side, k % side)).collect(),
        }
    }

    #[test]
    fn the_lookup_keeps_a_linear_table_and_reflects_its_border() {
        // A table linear in both coordinates comes back exactly inside;
        // the kernel is symmetric, so it keeps linear functions.
        let t = table_of(9, |i, j| [i as f64, j as f64, (i + 2 * j) as f64]);
        for q in [[0.3, 0.6], [0.5, 0.5], [0.42, 0.13]] {
            let v = t.lookup(q);
            assert!((v[0] - q[0] * 8.0).abs() < 1e-12, "{q:?} {v:?}");
            assert!((v[1] - q[1] * 8.0).abs() < 1e-12);
        }
        // At the border, reflection folds the line: at the first cell
        // the neighbors on both sides are the second cell.
        let v = t.lookup([0.0, 0.5]);
        assert!((v[0] - 1.0 / 9.0).abs() < 1e-12, "{v:?}");
        // A constant table is that constant everywhere.
        let c = table_of(5, |_, _| [2.0, 3.0, 4.0]);
        for q in [[0.0, 0.0], [1.0, 1.0], [0.7, 0.1]] {
            let v = c.lookup(q);
            assert!((v[2] - 4.0).abs() < 1e-12);
        }
    }

    #[test]
    fn the_window_keeps_the_illuminants_exposure() {
        let sens: [[f64; 3]; BANDS] =
            std::array::from_fn(|i| [1.0, (i as f64 / 80.0).powi(2), 1.0 - i as f64 / 81.0]);
        let illuminant = [1.0; BANDS];
        let w = window_erf4([410.0, 10.0, 680.0, 15.0]);
        assert!(w[0] < 0.01 && w[40] > 0.99 && w[80] < 0.01);
        let ws = windowed_sensitivity(&sens, &w, &illuminant);
        for c in 0..3 {
            let a: f64 = (0..BANDS).map(|i| sens[i][c]).sum();
            let b: f64 = (0..BANDS).map(|i| ws[i][c]).sum();
            assert!((a - b).abs() < 1e-9 * a);
        }
    }

    #[test]
    fn the_table_weighs_each_cell_by_the_sensitivity() {
        // A synthetic spectral table: each cell's spectrum is flat at
        // its index, so each layer's exposure is the index times the
        // layer's total sensitivity.
        let side = 4;
        let values: Vec<f32> = (0..side * side)
            .flat_map(|k| std::iter::repeat_n(k as f32, BANDS))
            .collect();
        let bytes = crate::npy::write_f16(&[side, side, BANDS], &values);
        let st = SpectraTable::from_npy(&bytes).unwrap();
        let sens: [[f64; 3]; BANDS] = std::array::from_fn(|_| [1.0, 2.0, 0.5]);
        let t = TcTable::new(&st, &sens, None);
        assert_eq!(t.at(2, 3), [11.0 * 81.0, 22.0 * 81.0, 5.5 * 81.0]);
        // A grey's raw is the white cell's value times X + Y + Z.
        let m = input_matrix(RgbSpace::Rec2020, color::D65_XY);
        let (tc, b) = rgb_to_tc_b(&m, [0.5; 3]);
        let white = color::xy_to_xyz(color::D65_XY);
        assert!((b - 0.5 * (white[0] + white[1] + white[2])).abs() < 1e-12);
        let want = tri2quad(color::D65_XY);
        assert!((tc[0] - want[0]).abs() < 1e-12 && (tc[1] - want[1]).abs() < 1e-12);
        // Black has no exposure.
        assert_eq!(rgb_to_raw(&t, &m, [0.0; 3]), [0.0; 3]);
    }

    #[test]
    fn the_compression_remap_leaves_the_film_white_alone() {
        let side = 33;
        let t = table_of(side, |i, j| [i as f64, j as f64, 1.0]);
        let white = [0.3324, 0.3474];
        let r = t.remapped(gamut::INPUT_KNEE, white);
        // Near white, the knee from zero barely moves a point: d / (1 +
        // d^6)^(1/6). At white's own cell, nothing moves.
        let q = tri2quad(white);
        let a = t.bilinear(q[0] * 32.0, q[1] * 32.0);
        let b = r.bilinear(q[0] * 32.0, q[1] * 32.0);
        for k in 0..3 {
            assert!((a[k] - b[k]).abs() < 0.05, "{a:?} {b:?}");
        }
        // A cell far outside the locus reads from inside it.
        let far = r.at(0, 0);
        assert!(far != t.at(0, 0));
    }

    #[test]
    fn the_compression_remap_reads_the_kneed_point() {
        // A point half way from white to the locus, along +x, is kneed
        // to 0.5 / (1 + 0.5^6)^(1/6) of the way: 0.498710.
        let locus = gamut::spectral_locus();
        let white = [0.3324, 0.3474];
        let boundary = gamut::ray_polygon_distance(white, [1.0, 0.0], &locus);
        let half = [white[0] + 0.5 * boundary, white[1]];
        let got = gamut::compress_xy_radial(half, white, gamut::INPUT_KNEE, &locus);
        let want = white[0] + 0.498_710 * boundary;
        assert!((got[0] - want).abs() < 1e-6 * boundary, "{got:?} {want}");
        assert!((got[1] - white[1]).abs() < 1e-15);
        // On a table linear in its square coordinates (which bilinear
        // keeps), each remapped cell holds the line at its chromaticity
        // compressed: here at a cell near that point and one outside the
        // locus.
        let side = 33;
        let line = |q: [f64; 2]| [q[0] * 32.0, q[1] * 32.0, 2.0 * q[0] - q[1]];
        let t = table_of(side, |i, j| line([i as f64 / 32.0, j as f64 / 32.0]));
        let r = t.remapped(gamut::INPUT_KNEE, white);
        for (i, j) in [(14, 17), (2, 30), (30, 1)] {
            let xy = quad2tri([i as f64 / 32.0, j as f64 / 32.0]);
            let q = tri2quad(gamut::compress_xy_radial(
                xy,
                white,
                gamut::INPUT_KNEE,
                &locus,
            ));
            let want = line(q);
            let got = r.at(i, j);
            for k in 0..3 {
                assert!((got[k] - want[k]).abs() < 1e-9, "{i} {j}: {got:?} {want:?}");
            }
        }
    }
}
