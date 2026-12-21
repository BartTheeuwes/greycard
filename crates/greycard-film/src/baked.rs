//! The per-pixel model's tables and constants, as a twin elsewhere (the
//! GPU's, in `greycard-gpu`) reads them: everything [`Model::render`]
//! reads on [`Path::Folded`], laid out plainly, so the twin samples the
//! very tables the CPU does and differs from it only by its arithmetic.
//!
//! The chain, as [`Model`] runs it: the scene color taken in
//! ([`crate::pixel::scene_entry`]); through [`Baked::input`] to XYZ,
//! its chromaticity looked up in [`Baked::tc`] (Mitchell-Netravali,
//! the border reflected) and scaled by X + Y + Z and [`Baked::gain`];
//! the log; the film developed ([`Develop`]); the enlarger's table
//! plus [`Print::log_factor`], times [`Print::print_exposure`], and the
//! paper's curves ([`Print`]), unless the film is scanned; and the
//! folded scanner's table ([`Baked::scan`]), BT.2020's curve taken
//! back out where [`Baked::scan_shaped`] says so.

use crate::curves::{Curves, Langmuir};

#[cfg(doc)]
use crate::pixel::{Model, Path};

/// A baked 3D table: a function of three inputs on `n` points per axis
/// from `min` to `max`, the first axis slowest, read by monotone cubic
/// Hermite with its result held to its cell's corners.
#[derive(Debug, Clone)]
pub struct Table3 {
    pub n: usize,
    pub min: [f64; 3],
    pub max: [f64; 3],
    /// The nodes, at `(i * n + j) * n + k`.
    pub values: Vec<[f64; 3]>,
    /// The slopes along each axis, at the nodes.
    pub slopes: [Vec<[f64; 3]>; 3],
    /// Each cell's least and most corner, at `(i * (n - 1) + j) *
    /// (n - 1) + k`.
    pub cell_min: Vec<[f64; 3]>,
    pub cell_max: Vec<[f64; 3]>,
}

/// The film's development: the density the plain curves give, and with
/// the couplers, their inhibition of the log exposure and the curves
/// before them.
#[derive(Debug, Clone)]
pub struct Develop {
    pub plain: Curves,
    pub couplers: Option<Couplers>,
}

/// The couplers as the development applies them: the silver the plain
/// curves develop (for a positive, its distance from `dmax`), through
/// `matrix` (rows the donor layer, columns the receiver), taken from
/// the log exposure, and the density `before` gives there. With
/// `langmuir`, negatives saturate the donor silver before `matrix` and
/// positives saturate the arrived inhibitor after diffusion.
#[derive(Debug, Clone)]
pub struct Couplers {
    pub before: Curves,
    pub matrix: [[f64; 3]; 3],
    pub dmax: [f64; 3],
    pub positive: bool,
    pub langmuir: Option<Langmuir>,
}

/// The print half.
#[derive(Debug, Clone)]
pub struct Print {
    /// The log10 of the enlarger's light over the film's density.
    pub enlarger: Table3,
    /// log10 of the mid-grey factor, added to the enlarger's log.
    pub log_factor: f64,
    /// The light times this before its log.
    pub print_exposure: f64,
    pub curves: Curves,
}

/// What the model reads per pixel on [`Path::Folded`].
#[derive(Debug, Clone)]
pub struct Baked {
    /// The film's response over the chromaticity's square coordinates,
    /// `tc_side` a side, at `i * tc_side + j` for the first coordinate's
    /// `i`.
    pub tc_side: usize,
    pub tc: Vec<[f64; 3]>,
    /// The input's linear RGB to XYZ, adapted to the film's light.
    pub input: [[f64; 3]; 3],
    /// The film's exposure, a factor on its linear exposure.
    pub gain: f64,
    pub develop: Develop,
    /// None when the film is scanned.
    pub print: Option<Print>,
    /// The folded scanner: density to the output.
    pub scan: Table3,
    /// Whether the scanner's table holds a linear output through
    /// BT.2020's curve, to be decoded after the lookup.
    pub scan_shaped: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curves::interp;
    use crate::pixel::{Model, Params, Path};
    use crate::testing::{synthetic_pack, synthetic_pack_in_color};

    /// A cell and the fraction in it, as the tables take a coordinate.
    fn cell(c: f64, n: usize) -> (usize, f64) {
        let top = (n - 1) as f64;
        let c = if c > 0.0 { c.min(top) } else { 0.0 };
        if c >= top {
            return (n - 2, 1.0);
        }
        (c.floor() as usize, c - c.floor())
    }

    fn hermite(y0: f64, y1: f64, m0: f64, m1: f64, t: f64) -> f64 {
        let (t2, t3) = (t * t, t * t * t);
        (2.0 * t3 - 3.0 * t2 + 1.0) * y0
            + (t3 - 2.0 * t2 + t) * m0
            + (-2.0 * t3 + 3.0 * t2) * y1
            + (t3 - t2) * m1
    }

    fn lerp(a: f64, b: f64, t: f64) -> f64 {
        a + t * (b - a)
    }

    fn table(t: &Table3, x: [f64; 3]) -> [f64; 3] {
        let n = t.n;
        let at = |a: usize| {
            // An axis with no span reads its first point, as
            // `Lut3::eval` does.
            let span = t.max[a] - t.min[a];
            let c = if span > 0.0 && span.is_finite() {
                (x[a] - t.min[a]) / span * (n - 1) as f64
            } else {
                0.0
            };
            cell(c, n)
        };
        let ((i, tr), (j, tg), (k, tb)) = (at(0), at(1), at(2));
        let idx = |i: usize, j: usize, k: usize| (i * n + j) * n + k;
        let ci = (i * (n - 1) + j) * (n - 1) + k;
        let (v, [sx, sy, sz]) = (&t.values, &t.slopes);
        std::array::from_fn(|c| {
            let hx = |j, k| {
                hermite(
                    v[idx(i, j, k)][c],
                    v[idx(i + 1, j, k)][c],
                    sx[idx(i, j, k)][c],
                    sx[idx(i + 1, j, k)][c],
                    tr,
                )
            };
            let my = |j, k| lerp(sy[idx(i, j, k)][c], sy[idx(i + 1, j, k)][c], tr);
            let mz = |k| {
                lerp(
                    lerp(sz[idx(i, j, k)][c], sz[idx(i + 1, j, k)][c], tr),
                    lerp(sz[idx(i, j + 1, k)][c], sz[idx(i + 1, j + 1, k)][c], tr),
                    tg,
                )
            };
            let z0 = hermite(hx(j, k), hx(j + 1, k), my(j, k), my(j + 1, k), tg);
            let z1 = hermite(
                hx(j, k + 1),
                hx(j + 1, k + 1),
                my(j, k + 1),
                my(j + 1, k + 1),
                tg,
            );
            hermite(z0, z1, mz(k), mz(k + 1), tb)
                .max(t.cell_min[ci][c])
                .min(t.cell_max[ci][c])
        })
    }

    fn mitchell(t: f64) -> f64 {
        let x = t.abs();
        if x < 1.0 {
            (7.0 * x.powi(3) - 12.0 * x.powi(2) + 16.0 / 3.0) / 6.0
        } else if x < 2.0 {
            (-7.0 / 3.0 * x.powi(3) + 12.0 * x.powi(2) - 20.0 * x + 32.0 / 3.0) / 6.0
        } else {
            0.0
        }
    }

    fn density(c: &Curves, le: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|ch| interp(le[ch], &c.x[ch], &c.y[ch]))
    }

    fn log_floor(v: f64) -> f64 {
        (v.max(0.0) + 1e-10).log10()
    }

    /// The model from its baked parts alone, the order of the GPU's
    /// shader.
    fn render(b: &Baked, rgb: [f64; 3]) -> [f64; 3] {
        let m = &b.input;
        let xyz: [f64; 3] = std::array::from_fn(|r| (0..3).map(|c| m[r][c] * rgb[c]).sum());
        let sum = xyz[0] + xyz[1] + xyz[2];
        let d = sum.max(1e-10);
        let (tx, ty) = (xyz[0] / d, xyz[1] / d);
        let q = [
            ((1.0 - tx) * (1.0 - tx)).clamp(0.0, 1.0),
            (ty / (1.0 - tx).max(1e-10)).clamp(0.0, 1.0),
        ];
        let n = b.tc_side;
        let (xb, xf) = cell(q[0] * (n - 1) as f64, n);
        let (yb, yf) = cell(q[1] * (n - 1) as f64, n);
        let reflect = |i: i64| {
            let top = n as i64 - 1;
            (if i < 0 {
                -i
            } else if i > top {
                2 * top - i
            } else {
                i
            }) as usize
        };
        let (mut acc, mut wsum) = ([0.0; 3], 0.0);
        for a in 0..4 {
            for c in 0..4 {
                let w = mitchell(xf + 1.0 - a as f64) * mitchell(yf + 1.0 - c as f64);
                let v = b.tc[reflect(xb as i64 - 1 + a) * n + reflect(yb as i64 - 1 + c)];
                for k in 0..3 {
                    acc[k] += w * v[k];
                }
                wsum += w;
            }
        }
        let le = acc.map(|v| log_floor(v / wsum * sum * b.gain));
        let cmy = match &b.develop.couplers {
            None => density(&b.develop.plain, le),
            Some(c) => {
                let d = density(&b.develop.plain, le);
                let s: [f64; 3] =
                    std::array::from_fn(|k| if c.positive { c.dmax[k] - d[k] } else { d[k] });
                let corr: [f64; 3] =
                    std::array::from_fn(|r| (0..3).map(|k| s[k] * c.matrix[k][r]).sum());
                density(&c.before, std::array::from_fn(|k| le[k] - corr[k]))
            }
        };
        let scanned = match &b.print {
            None => cmy,
            Some(p) => {
                let l = table(&p.enlarger, cmy)
                    .map(|l| log_floor(10f64.powf(l + p.log_factor) * p.print_exposure));
                density(&p.curves, l)
            }
        };
        let out = table(&b.scan, scanned);
        // BT.2020's decode, as film.wgsl's `bt2020_decode` hard-codes
        // it: this test fails if `parts::fold_unshape` leaves it.
        if b.scan_shaped {
            out.map(|v| crate::color::RgbSpace::Rec2020.decode(v))
        } else {
            out
        }
    }

    /// The baked parts are all the folded path reads: rendered from them
    /// alone, the model's own render comes back to rounding, printed or
    /// scanned, with or without couplers, linear or encoded.
    #[test]
    fn the_baked_parts_render_the_folded_path() {
        for (pack, film) in [
            (synthetic_pack(), "test_film"),
            (synthetic_pack_in_color(), "test_film"),
            (synthetic_pack_in_color(), "test_slide"),
        ] {
            the_baked_parts_render(&pack, film);
        }
    }

    fn the_baked_parts_render(pack: &crate::Pack, film: &str) {
        for p in [
            Params::new(),
            Params {
                exposure_ev: 1.3,
                print_exposure: 0.6,
                ..Params::new()
            },
            Params {
                couplers: false,
                ..Params::new()
            },
            Params {
                scan_film: true,
                ..Params::new()
            },
            Params::upstream(),
        ] {
            let m = Model::new(pack, film, "test_paper", &p).unwrap();
            let b = m.baked().unwrap();
            for rgb in [
                [0.0; 3],
                [1e-5, 2e-5, 1e-5],
                [0.18; 3],
                [0.9, 0.2, 0.05],
                [-0.05, 0.3, 0.1],
                [40.0, 30.0, 20.0],
            ] {
                let want = m.render(rgb, Path::Folded);
                let got = render(&b, rgb);
                for c in 0..3 {
                    assert!(
                        (got[c] - want[c]).abs() < 1e-9,
                        "{p:?} {rgb:?}: {got:?} {want:?}"
                    );
                }
            }
        }
        // Unfolded, there is nothing to bake.
        let unfolded = Params {
            fold_output: false,
            ..Params::new()
        };
        let m = Model::new(pack, film, "test_paper", &unfolded).unwrap();
        assert!(m.baked().is_none());
    }
}
