//! Mimizan's carrier separation for Fujifilm's 6x6 X-Trans mosaic.
//!
//! Ported from Mimizan by Dragan Bojovic, Copyright (C) 2026 Dragan
//! Bojovic, GPL-3.0-or-later: <https://github.com/Draganito/mimizan>,
//! `crates/mimizan-lab-xtrans/src/xtrans.rs`, `filter.rs` and
//! `convert.rs` at commit 3211a064 (Mimizan 0.99.21, 2026-12-14), and
//! its paper `docs/PAPER-XTRANS.md` ("Dragan Bojovic, December 2026",
//! which describes 0.99.18 and defers to the code where they differ).
//! The method is his: the signal model, the 36x36 solve per set of
//! tied frequencies, the prior and its search, the bank of 21 priors
//! weighed by local evidence, the slow means held, the second step at
//! color edges, the means lifted in light, and every constant below.
//!
//! Modified for greycard, 2026-12-14. What differs from Mimizan's code:
//!
//! - It is a demosaic of the engine's balanced, normalized samples,
//!   not a RAF-to-DNG converter: no file, levels or balance of its own
//!   are read, and the result is camera RGB in the samples' units. The
//!   balance is given by the caller ([`demosaic_mimizan`]'s `gains`);
//!   without it the noise is one for all colors and the lift in light
//!   ([`hold_means`]) does not run, as in Mimizan with a balance of one.
//! - The separation runs on the largest sub-frame whose edges are
//!   mirror lines of the tile, as Mimizan's `frame` finds it; the at
//!   most seven rows and columns it leaves out, which Mimizan crops,
//!   take the engine's bilinear demosaic. Highlights are kept (the
//!   prior is searched on the cut mosaic, as Mimizan does either way).
//! - One straightforward CPU path, the reference (greycard-gpu's is held
//!   to it, and shares [`Taken`] and [`Bank`]): lanes only in the
//!   search and the factors, which take four sets side by side, no
//!   staged sets, and the weights of the bank by logarithms and
//!   exponentials (Mimizan's `Weigher::Logs`), its running sums held as
//!   `select` has them. Each window's spectrum is taken once for the
//!   whole bank and two windows' `G⁻¹m` go back in one transform, as
//!   Mimizan's do.
//!   Each set's covariance is filled in its lower triangle only,
//!   in a plain order; Mimizan's lists give the same sums in another
//!   order, so the covariances agree to rounding, not to the bit.
//! - The evidence that weighs the bank is smoothed over the whole
//!   separated frame. Mimizan smooths it in each window, margin and all
//!   (its `bank_by_columns` and `bank_by_planes`). So the weights
//!   differ within 18 pixels, the smoothing's reach, of a window's seam
//!   and of the frame's edge.
//! - A set's covariance and factor are real. That they can be is from
//!   darktable's port of Mimizan, by piratenpanda
//!   (<https://github.com/darktable-org/darktable/pull/23454>,
//!   GPL-3.0-or-later), which turns each bin by a phase for it; here
//!   the windows start on the tile's symmetry lines and no turn is
//!   needed ([`carriers`]). The code is our own.
//! - The bank's spectra, solves and transforms are in single precision,
//!   its factors made in double and rounded; Mimizan's processor path
//!   is in double. On a 24-megapixel frame this moves 0.018 % of the
//!   16-bit output by one step. A pivot lost to rounding is floored at
//!   half the least noise, not at 10⁻³⁰⁰, which single precision makes
//!   zero.
//! - The per-photosite color counts of the slow means are the Gaussian
//!   of the indicator, taken once per place in the tile where the tile
//!   mirrors at the frame's edges (the same numbers, to the bit).
//! - The result is clamped to `0..=max(1, largest sample)`, as the
//!   engine's other demosaics are. A sample that is not a number is
//!   taken as 0, or as the brightest of the rest when it is +∞.
//!
//! # The method, in brief
//!
//! With `g = 5/9` the share of green, the mosaic is
//! `m = L + C1·pg + C2·pd`, `L = g·G + (1 − g)·(R + B)/2`,
//! `C1 = G − (R + B)/2`, `C2 = (R − B)/2`, `pg` the green indicator less
//! `g` and `pd` red less blue. `pg` has eight carriers on the 6x6 tile
//! and `pd` four. The 36 frequencies that differ by multiples of 1/6 are
//! tied by the tile and to nothing else, so under a prior of power laws
//! for luminance and color, white noise and a Gaussian lens, the most
//! probable luminance and color of each such set is one 36x36 solve
//! ([`Ready`]). The prior is searched on the mosaic itself (Whittle's
//! likelihood, Nelder–Mead from four starts: [`fit_prior`]); 21 priors
//! around it, some with a direction, are weighed per pixel by how well
//! each explains the mosaic around it ([`separate_bank`]). What is slow
//! in the picture is held out and put back ([`separate_held`]); a second
//! step lays each photosite on the color line of its window where that
//! leaves the luminance smoother ([`refine`]). All of it runs under the
//! sRGB curve, and the channels are taken back to light.

use std::f64::consts::PI;
use std::sync::Arc;

use rayon::prelude::*;
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftNum, FftPlanner};

use super::cpu::CpuCopy;
use crate::error::{Error, Result};
use crate::raw::CfaPattern;

type C64 = Complex<f64>;
const ZERO: C64 = C64::new(0.0, 0.0);

/// The bank's precision: its spectra, solves and transforms. The
/// factors are made in double and rounded to it; the search, the
/// weights and everything after the bank stay in double.
type B = f32;
type CB = Complex<B>;
const ZB: CB = CB::new(0.0, 0.0);

// ---------------------------------------------------------------- planes

/// One channel, row-major, in `f64` as Mimizan works.
#[derive(Clone, Debug, PartialEq)]
struct Plane {
    width: usize,
    height: usize,
    data: Vec<f64>,
}

impl Plane {
    fn zeros(width: usize, height: usize) -> Plane {
        Plane {
            width,
            height,
            data: vec![0.0; width * height],
        }
    }

    fn row(&self, y: usize) -> &[f64] {
        &self.data[y * self.width..(y + 1) * self.width]
    }

    fn map(&self, f: impl Fn(f64) -> f64 + Sync) -> Plane {
        Plane {
            width: self.width,
            height: self.height,
            data: self.data.par_iter().map(|v| f(*v)).collect(),
        }
    }
}

/// Red, green and blue planes.
#[derive(Clone, Debug)]
struct Rgb([Plane; 3]);

// ---------------------------------------------------------------- filters

/// Normalized Gaussian of standard deviation `sigma` px, radius
/// `ceil(3σ)`, at least 1. A sigma that is not a positive finite number
/// gives the identity tap.
pub fn gaussian_kernel(sigma: f64) -> Vec<f64> {
    if !(sigma.is_finite() && sigma > 0.0) {
        return vec![1.0];
    }
    let r = (3.0 * sigma).ceil().max(1.0) as usize;
    let k: Vec<f64> = (0..=2 * r)
        .map(|i| {
            let d = i as f64 - r as f64;
            (-d * d / (2.0 * sigma * sigma)).exp()
        })
        .collect();
    let s: f64 = k.iter().sum();
    k.into_iter().map(|v| v / s).collect()
}

/// Reflect-101 index: `… 2 1 | 0 1 2 … n−1 | n−2 …`.
fn reflect(i: isize, n: usize) -> usize {
    let n = n as isize;
    if n <= 1 {
        return 0;
    }
    let period = 2 * (n - 1);
    let mut j = i.rem_euclid(period);
    if j >= n {
        j = period - j;
    }
    j as usize
}

/// Separable convolution with `k` along rows and then columns,
/// reflect-101 borders. Each output sums its taps in index order.
fn lowpass(src: &Plane, k: &[f64]) -> Plane {
    let mut rows = Plane::zeros(src.width, src.height);
    lowpass_rows(src, k, &mut rows);
    let mut out = Plane::zeros(src.width, src.height);
    out.data
        .par_chunks_mut(src.width)
        .enumerate()
        .for_each(|(y, orow)| lowpass_column(&rows, k, y, orow));
    out
}

/// The first half of [`lowpass`]: along the rows, into `rows`, whatever
/// it held.
fn lowpass_rows(src: &Plane, k: &[f64], rows: &mut Plane) {
    let w = src.width;
    let half = k.len() / 2;
    rows.data
        .par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, out)| {
            let row = src.row(y);
            let pad: Vec<f64> = (0..w + 2 * half)
                .map(|i| row[reflect(i as isize - half as isize, w)])
                .collect();
            // A tap at a time over the whole row, which the compiler can
            // vectorize: a pixel's sum still takes its taps in index order.
            // It starts at -0.0, the zero that changes no term's sign.
            out.fill(-0.0);
            for (t, &kv) in k.iter().enumerate() {
                for (o, v) in out.iter_mut().zip(&pad[t..]) {
                    *o += kv * v;
                }
            }
        });
}

/// The second half of [`lowpass`] for row `y` alone, from what
/// [`lowpass_rows`] made, into `out`.
fn lowpass_column(rows: &Plane, k: &[f64], y: usize, out: &mut [f64]) {
    let half = k.len() / 2;
    out.fill(0.0);
    for (t, &kv) in k.iter().enumerate() {
        let from = rows.row(reflect(
            y as isize + t as isize - half as isize,
            rows.height,
        ));
        for (o, v) in out.iter_mut().zip(from) {
            *o += kv * v;
        }
    }
}

// ---------------------------------------------------------------- the tile

/// Index of red, green and blue in an RGB triple.
const R: usize = 0;
const G: usize = 1;
const B: usize = 2;

/// A 6x6 color tile, `[y][x]`, of color indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tile([[usize; 6]; 6]);

impl Tile {
    /// The tile of a 6x6 RGB pattern.
    fn of(pattern: &CfaPattern) -> Option<Tile> {
        if pattern.width != 6 || pattern.height != 6 {
            return None;
        }
        let mut t = [[G; 6]; 6];
        for (y, row) in t.iter_mut().enumerate() {
            for (x, c) in row.iter_mut().enumerate() {
                *c = pattern.color_at(y, x).rgb_index()?;
            }
        }
        Some(Tile(t))
    }

    fn at(&self, x: isize, y: isize) -> usize {
        self.0[y.rem_euclid(6) as usize][x.rem_euclid(6) as usize]
    }

    /// The tile seen from an origin moved by `(dx, dy)`.
    fn shifted(&self, dx: isize, dy: isize) -> Tile {
        let mut t = [[G; 6]; 6];
        for (y, row) in t.iter_mut().enumerate() {
            for (x, c) in row.iter_mut().enumerate() {
                *c = self.at(x as isize + dx, y as isize + dy);
            }
        }
        Tile(t)
    }

    /// Whether mirroring a `w × h` frame at its edges (reflect-101)
    /// continues the tile: the first and last column and row must be
    /// symmetry lines of it.
    fn mirrors(&self, w: usize, h: usize) -> bool {
        let (w1, h1) = (w as isize - 1, h as isize - 1);
        (0..6).all(|y| {
            (1..6).all(|d| {
                self.at(-d, y) == self.at(d, y) && self.at(w1 + d, y) == self.at(w1 - d, y)
            })
        }) && (0..6).all(|x| {
            (1..6).all(|d| {
                self.at(x, -d) == self.at(x, d) && self.at(x, h1 + d) == self.at(x, h1 - d)
            })
        })
    }

    /// The modulation patterns and their Fourier coefficients.
    fn pattern(&self) -> Pattern {
        let g = self.0.iter().flatten().filter(|c| **c == G).count() as f64 / 36.0;
        let mut pg = [[0.0; 6]; 6];
        let mut pd = [[0.0; 6]; 6];
        for y in 0..6 {
            for x in 0..6 {
                let c = self.0[y][x];
                pg[y][x] = if c == G { 1.0 - g } else { -g };
                pd[y][x] = match c {
                    R => 1.0,
                    B => -1.0,
                    _ => 0.0,
                };
            }
        }
        let dft = |p: &[[f64; 6]; 6]| {
            let mut a = [[ZERO; 6]; 6];
            for (l, row) in a.iter_mut().enumerate() {
                for (k, v) in row.iter_mut().enumerate() {
                    for (y, line) in p.iter().enumerate() {
                        for (x, value) in line.iter().enumerate() {
                            let ph = -2.0 * PI * ((k * x + l * y) % 6) as f64 / 6.0;
                            *v += C64::from_polar(value / 36.0, ph);
                        }
                    }
                }
            }
            a
        };
        Pattern {
            g,
            a: [dft(&pg), dft(&pd)],
            pg,
            pd,
        }
    }
}

/// `m = L + C1·pg + C2·pd`, and the coefficients of `pg` and `pd` on
/// the carriers `(k/6, l/6)`, indexed `[l][k]`.
#[derive(Clone, Debug)]
struct Pattern {
    /// Share of green photosites.
    g: f64,
    pg: [[f64; 6]; 6],
    pd: [[f64; 6]; 6],
    /// Of `pg`, then of `pd`.
    a: [[[C64; 6]; 6]; 2],
}

/// The carriers of `C1` and of `C2`: `(k, l, coefficient)`.
type Carriers = [Vec<(usize, usize, f64)>; 2];

/// The carriers of a tile whose first column and row are symmetry lines
/// of it, as they are at a [`frame`]'s corner and at every window's. The
/// tile is then the same turned by half about its origin, so the
/// coefficients are real, and with them a set's covariance and its
/// factor.
fn carriers(pat: &Pattern) -> Carriers {
    pat.a.map(|a| {
        let mut v = Vec::new();
        for (l, row) in a.iter().enumerate() {
            for (k, c) in row.iter().enumerate() {
                if c.norm() > 1e-12 {
                    debug_assert!(c.im.abs() < 1e-12, "a tile from off its symmetry lines");
                    v.push((k, l, c.re));
                }
            }
        }
        v
    })
}

/// The bin of a set that carrier `(k, l)` leads to from bin `(a, b)`.
fn reached(b: usize, a: usize, k: usize, l: usize) -> usize {
    ((b + l) % 6) * 6 + (a + k) % 6
}

// ---------------------------------------------------------------- the prior

/// The spectra the least-squares demultiplexer assumes, as power against
/// frequency `f` (c/px): luminance `((f0² + f²)/(f0² + 1/16))^(−α/2)`,
/// each chrominance the same law with its own exponent and share, white
/// noise beside them, all behind a Gaussian lens.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Prior {
    /// Exponent of the luminance power law.
    alpha: f64,
    /// Exponent of the chrominance power law.
    alpha_c: f64,
    /// Knee of both laws, c/px.
    f0: f64,
    /// Power of `C1` and of `C2` against the luminance's at one frequency.
    chroma: [f64; 2],
    /// White noise against the luminance's power at 0.25 c/px.
    noise: f64,
    /// Gaussian σ (px) of the lens; 0 = none.
    lens: f64,
    /// The noise of the red and of the blue photosites against the green
    /// ones', as variances. Given to [`fit_prior`] it is the balance, and
    /// what comes back is the power of it the mosaic is most probable
    /// with.
    noise_rb: [f64; 2],
    /// A picture that varies along one direction only: its angle
    /// (radians, 0 = along x) and the exponent of `cos²` that holds the
    /// spectrum to it, above [`ORIENTED_FROM`].
    oriented: Option<(f64, f64)>,
}

impl Default for Prior {
    fn default() -> Self {
        Self {
            alpha: 3.0,
            alpha_c: 3.0,
            f0: 0.01,
            chroma: [0.05, 0.05],
            noise: 1e-4,
            lens: 0.0,
            noise_rb: [1.0, 1.0],
            oriented: None,
        }
    }
}

/// Frequency (c/px) from which an oriented prior holds its direction:
/// the level of a flat area has none.
const ORIENTED_FROM: f64 = 0.03;

impl Prior {
    /// Luminance power and the common factor of the chrominance powers
    /// at a frequency, with the log of the laws' base there
    /// ([`Falls`]).
    #[inline(always)]
    fn power(&self, fu: f64, fv: f64, fall: f64) -> (f64, f64) {
        let r2 = fu * fu + fv * fv;
        let lens = -4.0 * PI * PI * self.lens * self.lens * r2;
        let dir = match self.oriented {
            Some((theta, k)) if r2 > 0.0 => {
                let c = (fu * theta.cos() + fv * theta.sin()) / r2.sqrt();
                let d = (c * c).powf(k).max(1e-3);
                let detail = r2 / (r2 + ORIENTED_FROM * ORIENTED_FROM);
                detail * d + (1.0 - detail)
            }
            _ => 1.0,
        };
        (
            dir * (lens - self.alpha / 2.0 * fall).exp(),
            dir * (lens - self.alpha_c / 2.0 * fall).exp(),
        )
    }

    /// The powers at bin `(u, v)` of a `tw × th` transform. A bin at half
    /// the sampling rate stands for `+½` and `−½` alike, which an oriented
    /// prior tells apart: it gets the mean of the two, so the estimate is
    /// a real picture.
    #[inline(always)]
    fn bin_power(&self, u: usize, v: usize, tw: usize, th: usize, fall: f64) -> (f64, f64) {
        let (fu, fv) = (bin_freq(u, tw), bin_freq(v, th));
        let p = self.power(fu, fv, fall);
        if self.oriented.is_none() || (2 * u != tw && 2 * v != th) {
            return p;
        }
        let q = if 2 * u == tw {
            self.power(-fu, fv, fall)
        } else {
            self.power(fu, -fv, fall)
        };
        (0.5 * (p.0 + q.0), 0.5 * (p.1 + q.1))
    }
}

/// The log of what the power laws raise to their exponents,
/// `(f0² + f²)/(f0² + 1/16)`, at the 36 bins of a set: the same for every
/// prior with that knee, so a prior's powers are an exponential each.
type Falls = [f64; 36];

fn falls(f0: f64, (tw, th): (usize, usize), u0: usize, v0: usize) -> Falls {
    let (qw, qh) = (tw / 6, th / 6);
    std::array::from_fn(|i| {
        let fu = bin_freq(u0 + i % 6 * qw, tw);
        let fv = bin_freq(v0 + i / 6 * qh, th);
        ((f0 * f0 + fu * fu + fv * fv) / (f0 * f0 + 0.0625)).ln()
    })
}

/// Signed frequency of bin `i` of `n`, c/px.
#[inline(always)]
fn bin_freq(i: usize, n: usize) -> f64 {
    if 2 * i <= n {
        i as f64 / n as f64
    } else {
        i as f64 / n as f64 - 1.0
    }
}

/// The 21 priors weighed against each other around the one found: it,
/// four with more and less color, eight with four times the color and
/// a direction, and eight priors of lines (luminance falling with `f¹`
/// at most, color flat, little noise, half the lens) at the same eight
/// angles.
fn bank(prior: Prior) -> Vec<Prior> {
    let color = |f: f64| Prior {
        chroma: [prior.chroma[0] * f, prior.chroma[1] * f],
        ..prior
    };
    let towards = |q: Prior| {
        (0..8).map(move |j| Prior {
            oriented: Some((PI * j as f64 / 8.0, 8.0)),
            ..q
        })
    };
    let lines = Prior {
        alpha: prior.alpha.min(1.0),
        alpha_c: 0.0,
        chroma: [0.0625; 2],
        noise: prior.noise / 16.0,
        lens: prior.lens / 2.0,
        ..prior
    };
    let mut priors = vec![prior];
    priors.extend([0.0625, 0.25, 4.0, 16.0].map(color));
    priors.extend(towards(color(4.0)));
    priors.extend(towards(lines));
    priors
}

// ---------------------------------------------------------------- FFT

/// A 2-D transform of `w × h`, forward unscaled and inverse scaled by
/// `1/(w·h)`.
struct Fft2<T: FftNum = f64> {
    w: usize,
    h: usize,
    fw: Arc<dyn Fft<T>>,
    fh: Arc<dyn Fft<T>>,
    iw: Arc<dyn Fft<T>>,
    ih: Arc<dyn Fft<T>>,
}

impl<T: FftNum> Fft2<T> {
    fn new(w: usize, h: usize) -> Fft2<T> {
        let mut pl = FftPlanner::<T>::new();
        Fft2 {
            w,
            h,
            fw: pl.plan_fft_forward(w),
            fh: pl.plan_fft_forward(h),
            iw: pl.plan_fft_inverse(w),
            ih: pl.plan_fft_inverse(h),
        }
    }

    fn run(&self, buf: &mut [Complex<T>], inverse: bool) {
        let mut cols = vec![Complex::new(T::zero(), T::zero()); buf.len()];
        self.run_with(buf, &mut cols, inverse, None);
    }

    /// [`run`](Self::run) with the caller's scratch for the columns, the
    /// size of `buf`. The columns are turned over in strips, so a strip
    /// reads its rows' runs whole and writes as many columns at once.
    /// With `keep`, the columns and rows wanted, only those are right in
    /// `buf` afterwards: every row is transformed, but only the columns
    /// kept, and only the rows kept are turned back. What is kept is the
    /// same number as without it.
    fn run_with(
        &self,
        buf: &mut [Complex<T>],
        cols: &mut [Complex<T>],
        inverse: bool,
        keep: Option<[std::ops::Range<usize>; 2]>,
    ) {
        let (w, h) = (self.w, self.h);
        let [xs, ys] = keep.unwrap_or([0..w, 0..h]);
        let (fx, fy) = if inverse {
            (&self.iw, &self.ih)
        } else {
            (&self.fw, &self.fh)
        };
        const ROWS: usize = 16;
        const STRIP: usize = 16;
        let lines = |fft: &Arc<dyn Fft<T>>, data: &mut [Complex<T>], n: usize| {
            data.par_chunks_mut(n * ROWS).for_each_init(
                || vec![Complex::new(T::zero(), T::zero()); fft.get_inplace_scratch_len()],
                |scratch, rows| fft.process_with_scratch(rows, scratch),
            );
        };
        lines(fx, buf, w);
        let cols = &mut cols[xs.start * h..xs.end * h];
        cols.par_chunks_mut(h * STRIP)
            .enumerate()
            .for_each(|(s, strip)| {
                let (x0, n) = (xs.start + s * STRIP, strip.len() / h);
                for y in 0..h {
                    for (dx, v) in buf[y * w + x0..][..n].iter().enumerate() {
                        strip[dx * h + y] = *v;
                    }
                }
            });
        lines(fy, cols, h);
        let scale = T::from_f64(if inverse { 1.0 / (w * h) as f64 } else { 1.0 }).expect("a scale");
        buf[ys.start * w..ys.end * w]
            .par_chunks_mut(w * STRIP)
            .enumerate()
            .for_each(|(s, strip)| {
                let (y0, n) = (ys.start + s * STRIP, strip.len() / w);
                for x in xs.clone() {
                    let col = &cols[(x - xs.start) * h + y0..][..n];
                    for (dy, v) in col.iter().enumerate() {
                        strip[dy * w + x] = *v * scale;
                    }
                }
            });
    }
}

impl Fft2<f64> {
    /// The spectrum of the window of `m` at `(ox, oy)`, mirrored outside
    /// the frame.
    fn spectrum(&self, m: &Plane, ox: isize, oy: isize) -> Vec<C64> {
        let (tw, th) = (self.w, self.h);
        let mut spec = vec![ZERO; tw * th];
        spec.par_chunks_mut(tw).enumerate().for_each(|(y, out)| {
            let row = m.row(reflect(oy + y as isize, m.height));
            for (x, o) in out.iter_mut().enumerate() {
                *o = C64::new(row[reflect(ox + x as isize, m.width)], 0.0);
            }
        });
        self.run(&mut spec, false);
        spec
    }
}

// ---------------------------------------------------------------- one set

/// The bins of a set that its covariance ties to one another: the
/// covariance is zero between blocks, and each is factored and solved
/// by itself, the same numbers as the whole less the sums over zeros.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Blocks {
    /// The bins of each block, in rising order.
    bins: Vec<Vec<usize>>,
    /// Per bin its block, and its place in it.
    at: [(usize, usize); 36],
}

impl Blocks {
    fn of(nz: &Carriers, prior: &Prior) -> Blocks {
        fn top(head: &mut [usize; 36], mut i: usize) -> usize {
            while head[i] != i {
                head[i] = head[head[i]];
                i = head[i];
            }
            i
        }
        let mut head: [usize; 36] = std::array::from_fn(|i| i);
        let mut tie = |i: usize, j: usize| {
            let (a, b) = (top(&mut head, i), top(&mut head, j));
            head[a.max(b)] = a.min(b);
        };
        for list in nz {
            if let Some(&(k0, l0, _)) = list.first() {
                for b in 0..6 {
                    for a in 0..6 {
                        for &(k, l, _) in list {
                            tie(reached(b, a, k0, l0), reached(b, a, k, l));
                        }
                    }
                }
            }
        }
        let [wr, wb] = prior.noise_rb;
        if wr != 1.0 || wb != 1.0 {
            let (s, d) = ((wr + wb) / 2.0 - 1.0, (wr - wb) / 2.0);
            for (list, weight) in [(&nz[0], -s), (&nz[1], d)] {
                if weight == 0.0 {
                    continue;
                }
                for &(k, l, _) in list {
                    for b in 0..6 {
                        for a in 0..6 {
                            tie(b * 6 + a, reached(b, a, k, l));
                        }
                    }
                }
            }
        }
        let mut bins: Vec<Vec<usize>> = Vec::new();
        let mut at = [(0, 0); 36];
        let mut block_of_top = [usize::MAX; 36];
        for (i, place) in at.iter_mut().enumerate() {
            let t = top(&mut head, i);
            if block_of_top[t] == usize::MAX {
                block_of_top[t] = bins.len();
                bins.push(Vec::new());
            }
            let block = block_of_top[t];
            *place = (block, bins[block].len());
            bins[block].push(i);
        }
        Blocks { bins, at }
    }

    /// Entries of the lower triangles of all blocks.
    fn packed(&self) -> usize {
        self.bins.iter().map(|b| b.len() * (b.len() + 1) / 2).sum()
    }

    /// The bins of `i`'s block that come before it.
    #[inline(always)]
    fn before(&self, i: usize) -> &[usize] {
        let (block, place) = self.at[i];
        &self.bins[block][..place]
    }
}

/// What a set's covariance is summed from, the same for every set: the
/// entries on and below its diagonal, by their place in the matrix, that
/// each bin's chrominance powers and the colors' noise reach, with what
/// they are multiplied by there.
struct Terms {
    /// Per chrominance, per bin of a set.
    powers: [Vec<Vec<(usize, f64)>>; 2],
    /// Per chrominance, what its carriers tie.
    noise: [Vec<(usize, f64)>; 2],
    /// The share of red and blue photosites.
    red_blue: f64,
}

impl Terms {
    fn of(nz: &Carriers) -> Terms {
        let bins = || (0..6).flat_map(|b| (0..6).map(move |a| (b, a)));
        let lower = |i: usize, j: usize, v: f64| (j <= i).then_some((i * 36 + j, v));
        Terms {
            powers: [0, 1].map(|kind| {
                let list = &nz[kind];
                bins()
                    .map(|(b, a)| {
                        list.iter()
                            .flat_map(|&(k, l, ak)| {
                                let i = reached(b, a, k, l);
                                list.iter().filter_map(move |&(k2, l2, ak2)| {
                                    lower(i, reached(b, a, k2, l2), ak * ak2)
                                })
                            })
                            .collect()
                    })
                    .collect()
            }),
            noise: [0, 1].map(|kind| {
                nz[kind]
                    .iter()
                    .flat_map(|&(k, l, ak)| {
                        bins().filter_map(move |(b, a)| lower(reached(b, a, k, l), b * 6 + a, ak))
                    })
                    .collect()
            }),
            red_blue: nz[1].iter().map(|c| c.2 * c.2).sum(),
        }
    }
}

/// Sets factored side by side, for the search and the bank: the doubles
/// an AVX2 register holds. Eight gave the search no steady gain from six
/// cores up.
const SIDE_BY_SIDE: usize = 4;

/// The covariance of the mosaic's spectrum at the 36 tied bins of the
/// sets at `(u0, v0)` under `prior`, on and below its diagonal, in `g`;
/// the chrominance powers at the bins in the return. `falls` are the
/// sets', for the prior's knee. `L` sets of one row side by side, each
/// with the operations and the order it has alone.
#[inline(always)]
fn set_matrix<const L: usize>(
    tw: usize,
    th: usize,
    terms: &Terms,
    prior: &Prior,
    (u0, v0): ([usize; L], usize),
    falls: [&Falls; L],
    g: &mut [[f64; L]; 1296],
) -> [[[f64; L]; 36]; 2] {
    let (qw, qh) = (tw / 6, th / 6);
    let mut sl = [[0.0; L]; 36];
    let mut sc = [[[0.0; L]; 36]; 2];
    for b in 0..6 {
        for a in 0..6 {
            let i = b * 6 + a;
            for n in 0..L {
                let (u, v) = (u0[n] + a * qw, v0 + b * qh);
                let (l, c) = prior.bin_power(u, v, tw, th, falls[n][i]);
                sl[i][n] = l;
                sc[0][i][n] = c * prior.chroma[0];
                sc[1][i][n] = c * prior.chroma[1];
            }
        }
    }
    g.fill([0.0; L]);
    for (i, l) in sl.iter().enumerate() {
        for (o, l) in g[i * 36 + i].iter_mut().zip(l) {
            *o = l + prior.noise;
        }
    }
    // Noise that is not the same on every color: its variance is the
    // pattern `1 + (1 − g)·s − s·pg + d·pd` of the tile, which ties the
    // bins as a carrier does.
    let [wr, wb] = prior.noise_rb;
    if wr != 1.0 || wb != 1.0 {
        let (s, d) = ((wr + wb) / 2.0 - 1.0, (wr - wb) / 2.0);
        for i in 0..36 {
            for o in &mut g[i * 36 + i] {
                *o += prior.noise * terms.red_blue * s;
            }
        }
        for (list, weight) in terms.noise.iter().zip([-s, d]) {
            for &(at, ak) in list {
                for o in &mut g[at] {
                    *o += ak * (prior.noise * weight);
                }
            }
        }
    }
    // A chrominance's power at a bin reaches every pair of bins two of
    // its carriers lead to from there.
    for (powers, lists) in sc.iter().zip(&terms.powers) {
        for (s, list) in powers.iter().zip(lists) {
            for &(at, v) in list {
                for (o, s) in g[at].iter_mut().zip(s) {
                    *o += v * s;
                }
            }
        }
    }
    sc
}

/// Mimizan's least pivot squared: a pivot that is not positive is
/// taken as this. The bank floors its pivots higher ([`Ready::new`]).
const PIVOT_LEAST: f64 = 1e-300;

/// The Cholesky factors of the `L` covariances in `g` (lower triangles),
/// block by block. A pivot squared below `least` is taken as `least`.
#[inline(always)]
fn cholesky_blocks<const L: usize>(g: &mut [[f64; L]; 1296], blocks: &Blocks, least: f64) {
    const N: usize = 36;
    // A block in rows of its own, and the column being taken out of the
    // rest: the same differences in the same order as entry by entry,
    // along rows a vector unit takes.
    let mut rows = [[[0.0; L]; N]; N];
    for block in &blocks.bins {
        for (row, &i) in rows.iter_mut().zip(block) {
            for (o, &j) in row.iter_mut().zip(block) {
                *o = g[i * N + j];
            }
        }
        let n = block.len();
        for j in 0..n {
            let mut d = rows[j][j];
            for d in &mut d {
                *d = d.max(least).sqrt();
            }
            rows[j][j] = d;
            let mut column = [[0.0; L]; N];
            for i in j + 1..n {
                let mut v = rows[i][j];
                for (v, d) in v.iter_mut().zip(&d) {
                    *v /= d;
                }
                rows[i][j] = v;
                column[i] = v;
                for (o, c) in rows[i][j + 1..=i].iter_mut().zip(&column[j + 1..=i]) {
                    for ((o, v), c) in o.iter_mut().zip(&v).zip(c) {
                        *o -= v * c;
                    }
                }
            }
        }
        for (row, &i) in rows.iter().zip(block) {
            for (v, &j) in row.iter().zip(block).filter(|(_, j)| **j <= i) {
                g[i * N + j] = *v;
            }
        }
    }
}

/// The noise the red and blue photosites have beyond the green ones', as
/// `C2` takes it, so the grain left in the luminance is the same on every
/// photosite: `s`, `d` and `d·(1 − g)` of the covariances `(w − √w)·noise`
/// asked for on red and blue.
fn own_noise(prior: &Prior, nz: &Carriers) -> [f64; 3] {
    let [er, eb] = prior
        .noise_rb
        .map(|w| prior.noise * (w - w.sqrt()).max(0.0));
    let red_blue: f64 = nz[1].iter().map(|c| c.2 * c.2).sum();
    let (s, d) = ((er + eb) / 2.0, (er - eb) / 2.0);
    [s, d, d * red_blue]
}

/// The row of sets that holds the conjugates of row `v0` of `qh`: none
/// for the two rows that hold their own.
fn mirrored(v0: usize, qh: usize) -> Option<usize> {
    (v0 != 0 && 2 * v0 != qh).then(|| qh - v0)
}

/// The [`Falls`] of every set held of a `tw × th` window, for the knee
/// `f0`.
fn set_falls(f0: f64, (tw, th): (usize, usize)) -> Vec<Falls> {
    let (qw, qh) = (tw / 6, th / 6);
    (0..(qh / 2 + 1) * qw)
        .into_par_iter()
        .map(|set| falls(f0, (tw, th), set % qw, set / qw))
        .collect()
}

/// Factors every set held of a `tw × th` window under `prior`, rows
/// `0..=qh/2`: per set its packed factor ([`Blocks::packed`] entries)
/// into `factors`, and the powers of its chrominances into
/// `powers`. `falls` are the sets' ([`set_falls`]). The return is
/// `log det G` per pixel of the window.
fn factor(
    prior: &Prior,
    nz: &Carriers,
    blocks: &Blocks,
    (tw, th): (usize, usize),
    falls: &[Falls],
    factors: &mut [B],
    powers: &mut [[[B; 36]; 2]],
) -> f64 {
    let (qw, qh) = (tw / 6, th / 6);
    // No pivot squared of G comes below its least eigenvalue, and
    // the noise alone puts that at `noise` times the least of the
    // colors' weights. One below half that is rounding, which the
    // bank's single precision would take to zero and divide by.
    let least =
        (0.5 * prior.noise * prior.noise_rb.into_iter().fold(1.0, f64::min)).max(PIVOT_LEAST);
    let per = blocks.packed();
    let terms = Terms::of(nz);
    let rows: Vec<f64> = factors
        .par_chunks_mut(qw * per)
        .zip(powers.par_chunks_mut(qw))
        .enumerate()
        .map(|(v0, (factors, powers))| {
            const L: usize = SIDE_BY_SIDE;
            let falls = &falls[v0 * qw..][..qw];
            let mut g = [[0.0; L]; 1296];
            let mut logdet = 0.0;
            for first in (0..qw).step_by(L) {
                // A last group that is not full repeats the row's last
                // set, and the repeats are not kept.
                let sets: [usize; L] = std::array::from_fn(|k| (first + k).min(qw - 1));
                let falls_of = sets.map(|u0| &falls[u0]);
                let sc = set_matrix(tw, th, &terms, prior, (sets, v0), falls_of, &mut g);
                cholesky_blocks(&mut g, blocks, least);
                for k in 0..L.min(qw - first) {
                    let u0 = first + k;
                    powers[u0] = sc.map(|bins| bins.map(|v| v[k] as B));
                    let mut out = factors[u0 * per..][..per].iter_mut();
                    for block in &blocks.bins {
                        for (place, &i) in block.iter().enumerate() {
                            for (&j, o) in block[..=place].iter().zip(&mut out) {
                                *o = g[i * 36 + j][k] as B;
                            }
                        }
                    }
                    logdet += (0..36).map(|i| 2.0 * g[i * 36 + i][k].ln()).sum::<f64>();
                }
            }
            // A row stands for its mirror as well, unless it is its own.
            let times = if mirrored(v0, qh).is_some() { 2.0 } else { 1.0 };
            times * logdet
        })
        .collect();
    rows.iter().sum::<f64>() / (tw * th) as f64
}

/// A prior made ready for every window of one size and one place in the
/// color tile: a set's covariance does not depend on the picture, so it
/// is factored once. Half the sets are held, rows `0..=qh/2`; the others
/// hold the conjugates.
struct Ready {
    tw: usize,
    th: usize,
    blocks: Blocks,
    /// Per set held, the packed factor ([`Blocks::packed`] entries).
    factors: Vec<B>,
    /// Per set held, the powers of `C1` and of `C2` at its bins.
    powers: Vec<[[B; 36]; 2]>,
    own: [B; 3],
    /// `log det G` per pixel of the window.
    logdet: f64,
    /// Per chrominance, per bin of a set, the bins it is summed from with
    /// their coefficients.
    from: [Vec<Vec<(usize, B)>>; 2],
    /// Per column of a window, its share of the place of its bin in a
    /// solved window ([`held`](Self::held)): as it is, and mirrored.
    places: [Vec<usize>; 2],
}

impl Ready {
    /// `tile` is the color tile at the window's origin.
    fn new(prior: &Prior, tile: &Tile, tw: usize, th: usize) -> Ready {
        let (qw, qh) = (tw / 6, th / 6);
        let nz = carriers(&tile.pattern());
        let blocks = Blocks::of(&nz, prior);
        let from = [0, 1].map(|kind| {
            (0..36)
                .map(|bin| {
                    let (b, a) = (bin / 6, bin % 6);
                    nz[kind]
                        .iter()
                        .map(|&(k, l, ak)| (reached(b, a, k, l), ak as B))
                        .collect()
                })
                .collect()
        });
        let sets = (qh / 2 + 1) * qw;
        let mut factors = vec![0.0; sets * blocks.packed()];
        let mut powers = vec![[[0.0; 36]; 2]; sets];
        let falls = set_falls(prior.f0, (tw, th));
        let size = (tw, th);
        let logdet = factor(prior, &nz, &blocks, size, &falls, &mut factors, &mut powers);
        let place = |u: usize| (u % qw) * 36 + u / qw;
        Ready {
            tw,
            th,
            own: own_noise(prior, &nz).map(|v| v as B),
            blocks,
            factors,
            powers,
            logdet,
            from,
            places: [
                (0..tw).map(place).collect(),
                (0..tw).map(|u| place((tw - u) % tw)).collect(),
            ],
        }
    }

    /// `G⁻¹y` for the set held at `set`, in place.
    fn solve(&self, set: usize, y: &mut [CB; 36]) {
        let per = self.blocks.packed();
        let l = &self.factors[set * per..(set + 1) * per];
        // L·z = y, each block by itself.
        let mut at = 0;
        for block in &self.blocks.bins {
            for (place, &i) in block.iter().enumerate() {
                let row = &l[at..at + place + 1];
                let mut v = y[i];
                for (c, &k) in row[..place].iter().zip(block) {
                    v -= y[k] * c;
                }
                y[i] = v / row[place];
                at += place + 1;
            }
        }
        // Lᵀ·x = z, from the last unknown of each block up.
        for block in self.blocks.bins.iter().rev() {
            for (place, &i) in block.iter().enumerate().rev() {
                at -= place + 1;
                let row = &l[at..at + place + 1];
                let x = y[i] / row[place];
                y[i] = x;
                for (c, &k) in row[..place].iter().zip(block) {
                    y[k] -= x * c;
                }
            }
        }
    }

    /// One window's sets solved, from its spectrum gathered by set
    /// ([`gathered`]): per set held, per bin, `(Ĉ1, Ĉ2, G⁻¹m)`, into
    /// `out`.
    fn solve_window(&self, sets: &[[CB; 36]], out: &mut [(CB, CB, CB)]) {
        out.par_chunks_mut(36)
            .zip(sets.par_iter())
            .enumerate()
            .for_each(|(set, (out, y))| {
                let mut y = *y;
                self.solve(set, &mut y);
                let sc = &self.powers[set];
                for (bin, o) in out.iter_mut().enumerate() {
                    let sum = |kind: usize| -> CB {
                        self.from[kind][bin].iter().map(|&(i, ak)| y[i] * ak).sum()
                    };
                    let (s1, s2) = (sum(0), sum(1));
                    let c1 = s1 * sc[0][bin];
                    let c2 =
                        s2 * (sc[1][bin] + self.own[0]) - s1 * self.own[1] + y[bin] * self.own[2];
                    *o = (c1, c2, y[bin]);
                }
            });
    }

    /// Where row `v` of a window's spectrum is held in a solved window
    /// ([`solve_window`](Self::solve_window)): the start its columns'
    /// [`places`](Self::places) are added to, and whether the row is the
    /// conjugate of what is there. A row of sets past `qh/2` is the
    /// mirror of a held one, so every bin has one place.
    fn held(&self, v: usize) -> (usize, bool) {
        let (qw, qh) = (self.tw / 6, self.th / 6);
        let (v, conj) = if v % qh <= qh / 2 {
            (v, false)
        } else {
            ((self.th - v) % self.th, true)
        };
        ((v % qh) * qw * 36 + (v / qh) * 6, conj)
    }

    /// The spectrum of `Ĉ1 + i·Ĉ2` of a solved window, into `z`.
    fn chroma(&self, solved: &[(CB, CB, CB)], z: &mut [CB]) {
        z.par_chunks_mut(self.tw).enumerate().for_each(|(v, row)| {
            let (start, conj) = self.held(v);
            let places = &self.places[usize::from(conj)];
            for (o, &place) in row.iter_mut().zip(places) {
                let (c1, c2, _) = solved[start + place];
                *o = if conj {
                    c1.conj() + CB::i() * c2.conj()
                } else {
                    c1 + CB::i() * c2
                };
            }
        });
    }

    /// The spectra of `G⁻¹m` of two solved windows as one, the first's
    /// real and the second's imaginary: each is the spectrum of a real
    /// picture, so one transform back gives both.
    fn energies(&self, first: &[(CB, CB, CB)], second: Option<&[(CB, CB, CB)]>, e: &mut [CB]) {
        e.par_chunks_mut(self.tw).enumerate().for_each(|(v, row)| {
            let (start, conj) = self.held(v);
            let places = &self.places[usize::from(conj)];
            for (o, &place) in row.iter_mut().zip(places) {
                let i = start + place;
                let take = |s: &[(CB, CB, CB)]| if conj { s[i].2.conj() } else { s[i].2 };
                *o = match second {
                    Some(s) => take(first) + CB::i() * take(s),
                    None => take(first),
                };
            }
        });
    }
}

/// A window's spectrum gathered by set ([`gathered`]).
type Gathered = Vec<[CB; 36]>;

/// A window's spectrum gathered by set: the 36 bins of each set held,
/// rows `0..=qh/2`, in the order [`Ready::solve`] takes them.
fn gathered(spec: &[CB], tw: usize, th: usize) -> Gathered {
    let (qw, qh) = (tw / 6, th / 6);
    (0..(qh / 2 + 1) * qw)
        .into_par_iter()
        .map(|set| {
            let (v0, u0) = (set / qw, set % qw);
            std::array::from_fn(|bin| {
                let (b, a) = (bin / 6, bin % 6);
                spec[(v0 + b * qh) * tw + u0 + a * qw]
            })
        })
        .collect()
}
// ---------------------------------------------------------------- geometry

fn up6(n: usize) -> usize {
    n.div_ceil(6) * 6
}

/// Core size and margin of the transform's windows, px.
pub const TILE: usize = 960;
pub const MARGIN: usize = 48;

/// The windows a frame of `w × h` is worked in: the step and the
/// transform's size each way.
pub fn windows(w: usize, h: usize) -> (usize, usize, usize, usize) {
    let (sx, sy) = (TILE.min(up6(w)), TILE.min(up6(h)));
    (sx, sy, up6(sx + 2 * MARGIN), up6(sy + 2 * MARGIN))
}

// ---------------------------------------------------------------- search

/// Rows of sets the search counts, every `stride`-th set of each window.
struct Samples {
    tw: usize,
    th: usize,
    stride: usize,
    windows: usize,
    nz: Carriers,
    terms: Terms,
    /// The rows of sets counted, and how often each: a row and its
    /// mirror count the same, and where the stride takes both one is
    /// counted twice.
    rows: Vec<(usize, f64)>,
    /// Per row, per set the stride takes, per bin, its value in every
    /// window.
    bins: Vec<Vec<C64>>,
    /// Per row, per set the stride takes, its [`Falls`] for the knee the
    /// search keeps.
    falls: Vec<Vec<Falls>>,
}

impl Samples {
    fn of(
        specs: &[Vec<C64>],
        (tw, th): (usize, usize),
        nz: Carriers,
        stride: usize,
        f0: f64,
    ) -> Samples {
        let (qw, qh) = (tw / 6, th / 6);
        let both = qw.is_multiple_of(stride) && qh.is_multiple_of(stride);
        let rows: Vec<(usize, f64)> = (0..qh)
            .step_by(stride)
            .filter_map(|v0| match mirrored(v0, qh) {
                Some(v) if both => (v0 < v).then_some((v0, 2.0)),
                _ => Some((v0, 1.0)),
            })
            .collect();
        let bins = rows
            .iter()
            .map(|&(v0, _)| {
                let mut row = Vec::new();
                for u0 in (0..qw).step_by(stride) {
                    for b in 0..6 {
                        for a in 0..6 {
                            let at = (v0 + b * qh) * tw + u0 + a * qw;
                            row.extend(specs.iter().map(|spec| spec[at]));
                        }
                    }
                }
                row
            })
            .collect();
        let falls = rows
            .iter()
            .map(|&(v0, _)| {
                (0..qw)
                    .step_by(stride)
                    .map(|u0| falls(f0, (tw, th), u0, v0))
                    .collect()
            })
            .collect();
        Samples {
            tw,
            th,
            stride,
            windows: specs.len(),
            terms: Terms::of(&nz),
            nz,
            rows,
            bins,
            falls,
        }
    }
}

/// How probable the samples are under `prior` (Whittle's likelihood of
/// the mosaic's spectrum, the overall level left free): larger is better.
fn evidence(samples: &Samples, prior: &Prior) -> f64 {
    let blocks = Blocks::of(&samples.nz, prior);
    let (q, d, n) = samples
        .rows
        .par_iter()
        .enumerate()
        .map(|(row, &(_, times))| {
            let (q, d, n) = evidence_row(samples, prior, &blocks, row);
            (times * q, times * d, times * n)
        })
        .reduce(|| (0.0, 0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2));
    -(n * (q / n).ln() + d) / n
}

/// What one row of sets, by its place in [`Samples::rows`], adds to the
/// [`evidence`]: `|L⁻¹y|²` over its sets and windows, their `log det G`,
/// and the count of values.
///
/// Runs the widest copy the processor has ([`CpuCopy`]): the AVX2 one
/// takes four doubles a step where the base target takes two.
fn evidence_row(samples: &Samples, prior: &Prior, blocks: &Blocks, row: usize) -> (f64, f64, f64) {
    evidence_row_on(CpuCopy::best(), samples, prior, blocks, row)
}

/// [`evidence_row`] by the copy given.
#[inline(never)]
fn evidence_row_on(
    copy: CpuCopy,
    samples: &Samples,
    prior: &Prior,
    blocks: &Blocks,
    row: usize,
) -> (f64, f64, f64) {
    copy.run(
        #[inline(always)]
        || evidence_row_body(samples, prior, blocks, row),
    )
}

/// [`evidence_row`] itself, inlined into each copy, and so is all it
/// calls in its loops.
#[inline(always)]
fn evidence_row_body(
    samples: &Samples,
    prior: &Prior,
    blocks: &Blocks,
    row: usize,
) -> (f64, f64, f64) {
    const L: usize = SIDE_BY_SIDE;
    let (tw, th, windows) = (samples.tw, samples.th, samples.windows);
    let (v0, _) = samples.rows[row];
    let (bins, falls) = (&samples.bins[row], &samples.falls[row]);
    let mut g = [[0.0; L]; 1296];
    let (mut q, mut d, mut n) = (0.0, 0.0, 0.0);
    // The values' real and imaginary parts, each of the sets side by side.
    let mut y = vec![[[0.0; L]; 2]; 36 * windows];
    // The set at (0, 0) holds the picture's mean and is not counted.
    let from = usize::from(v0 == 0);
    for first in (from..falls.len()).step_by(L) {
        // A last group that is not full repeats the row's last set, and
        // the repeats are not summed.
        let sets: [usize; L] = std::array::from_fn(|k| (first + k).min(falls.len() - 1));
        let at = (sets.map(|s| s * samples.stride), v0);
        let falls_of = sets.map(|s| &falls[s]);
        set_matrix(tw, th, &samples.terms, prior, at, falls_of, &mut g);
        cholesky_blocks(&mut g, blocks, PIVOT_LEAST);
        // |L⁻¹y|² in each window, a bin's windows next to each other.
        let values = sets.map(|s| &bins[s * 36 * windows..][..36 * windows]);
        for (i, [re, im]) in y.iter_mut().enumerate() {
            for k in 0..L {
                re[k] = values[k][i].re;
                im[k] = values[k][i].im;
            }
        }
        for i in 0..36 {
            let (before, rest) = y.split_at_mut(i * windows);
            let own = &mut rest[..windows];
            for &j in blocks.before(i) {
                let l = g[i * 36 + j];
                for (v, z) in own.iter_mut().zip(&before[j * windows..][..windows]) {
                    for (v, z) in v.iter_mut().zip(z) {
                        for k in 0..L {
                            v[k] -= z[k] * l[k];
                        }
                    }
                }
            }
            let d = g[i * 36 + i];
            for v in own.iter_mut().flatten() {
                for k in 0..L {
                    v[k] /= d[k];
                }
            }
        }
        for [re, im] in &mut y {
            for k in 0..L {
                re[k] = re[k] * re[k] + im[k] * im[k];
            }
        }
        // Summed set after set, in the order of the row.
        for k in 0..L.min(falls.len() - first) {
            for w in 0..windows {
                for i in 0..36 {
                    q += y[i * windows + w][0][k];
                }
            }
            let logdet: f64 = (0..36).map(|i| 2.0 * g[i * 36 + i][k].ln()).sum();
            d += logdet * windows as f64;
            n += (36 * windows) as f64;
        }
    }
    (q, d, n)
}

/// The highest noise the search may find, as the log of [`Prior::noise`].
const NOISE_TOP: f64 = 8.0;
/// Usual logs of the two color shares, and the weight of the squared
/// distance from there in what the search minimizes.
const SHARES_USUAL: [f64; 2] = [-3.8, -2.2];
const SHARES_HOLD: f64 = 3e-4;
/// What the color's exponent usually is beside the luminance's, and
/// the weight of the squared distance from there.
const EXPONENTS_USUAL: f64 = -0.7;
const EXPONENTS_HOLD: f64 = 3e-4;
/// Rounds of the search from one start, at most.
const ROUNDS: usize = 400;
/// Every how many sets of a window the search counts.
const STRIDE: usize = 8;

/// The prior under which the mosaic itself is most probable, searched by
/// Nelder–Mead over the two exponents, the two color shares, the noise,
/// the lens and, where there is a balance, the power of it the red and
/// blue noise has, from `start` and from three more starts with more
/// noise, a wider lens and both. Up to nine windows are looked at.
fn fit_prior(m: &Plane, tile: &Tile, start: Prior) -> Prior {
    let (w, h) = (m.width, m.height);
    let (sx, sy, tw, th) = windows(w, h);
    let mg = MARGIN as isize;
    let pick = |n: usize, s: usize| -> Vec<usize> {
        let all: Vec<usize> = (0..n).step_by(s).collect();
        match all.len() {
            0..=3 => all,
            k => vec![all[0], all[k / 2], all[k - 1]],
        }
    };
    let fft = Fft2::new(tw, th);
    let specs: Vec<Vec<C64>> = pick(h, sy)
        .into_iter()
        .flat_map(|y0| pick(w, sx).into_iter().map(move |x0| (x0, y0)))
        .map(|(x0, y0)| fft.spectrum(m, x0 as isize - mg, y0 as isize - mg))
        .collect();
    let nz = carriers(&tile.shifted(-mg, -mg).pattern());
    let samples = Samples::of(&specs, (tw, th), nz, STRIDE, start.f0);
    drop(specs);
    let x0 = [
        start.alpha,
        start.alpha_c,
        start.chroma[0].ln(),
        start.chroma[1].ln(),
        start.noise.ln(),
        start.lens,
        1.0,
    ];
    let power = start.noise_rb != [1.0, 1.0];
    let dims: Vec<usize> = (0..6).chain(power.then_some(6)).collect();
    let nd = dims.len();
    let full = |z: &[f64]| {
        let mut x = x0;
        for (v, i) in z.iter().zip(&dims) {
            x[*i] = *v;
        }
        x
    };
    let to_prior = |z: &[f64]| {
        let x = full(z);
        Prior {
            alpha: x[0].clamp(1.0, 8.0),
            alpha_c: x[1].clamp(1.0, 8.0),
            chroma: [x[2].clamp(-14.0, 5.0).exp(), x[3].clamp(-14.0, 5.0).exp()],
            noise: x[4].clamp(-25.0, NOISE_TOP).exp(),
            lens: x[5].abs().min(4.0),
            noise_rb: start.noise_rb.map(|w| w.powf(x[6].clamp(0.0, 2.0))),
            ..start
        }
    };
    let cost = |z: &[f64]| {
        let x = full(z);
        let off = |i: usize| x[2 + i].clamp(-14.0, 5.0) - SHARES_USUAL[i];
        let between = x[1].clamp(1.0, 8.0) - x[0].clamp(1.0, 8.0) - EXPONENTS_USUAL;
        -evidence(&samples, &to_prior(z))
            + SHARES_HOLD * (off(0) * off(0) + off(1) * off(1))
            + EXPONENTS_HOLD * between * between
    };
    let steps = [0.6, 0.6, 1.0, 1.0, 2.0, 0.35, 0.5];
    let z_start: Vec<f64> = dims.iter().map(|i| x0[*i]).collect();
    let starts = [(0.0, 0.0), (6.0, 0.0), (0.0, 0.5), (6.0, 0.5)];
    let from = |(more_noise, more_lens): (f64, f64)| -> (Vec<f64>, f64) {
        let mut z0 = z_start.clone();
        for (v, i) in z0.iter_mut().zip(&dims) {
            match *i {
                4 => *v += more_noise,
                5 => *v += more_lens,
                _ => {}
            }
        }
        let mut simplex: Vec<(Vec<f64>, f64)> = vec![(z0.clone(), cost(&z0))];
        for (k, i) in dims.iter().enumerate() {
            let mut z = z0.clone();
            z[k] += steps[*i];
            let c = cost(&z);
            simplex.push((z, c));
        }
        for _ in 0..ROUNDS {
            simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
            if simplex[nd].1 - simplex[0].1 < 2e-6 {
                break;
            }
            let mut centre = vec![0.0; nd];
            for (z, _) in &simplex[..nd] {
                for (c, v) in centre.iter_mut().zip(z) {
                    *c += v / nd as f64;
                }
            }
            let worst = simplex[nd].clone();
            let along = |t: f64| -> (Vec<f64>, f64) {
                let z: Vec<f64> = centre
                    .iter()
                    .zip(&worst.0)
                    .map(|(c, v)| c + t * (v - c))
                    .collect();
                let c = cost(&z);
                (z, c)
            };
            let reflected = along(-1.0);
            if reflected.1 < simplex[0].1 {
                let expanded = along(-2.0);
                simplex[nd] = if expanded.1 < reflected.1 {
                    expanded
                } else {
                    reflected
                };
            } else if nd > 1 && reflected.1 < simplex[nd - 1].1 {
                simplex[nd] = reflected;
            } else {
                let contracted = along(if reflected.1 < worst.1 { -0.5 } else { 0.5 });
                if contracted.1 < worst.1.min(reflected.1) {
                    simplex[nd] = contracted;
                } else {
                    let best = simplex[0].0.clone();
                    for v in simplex.iter_mut().skip(1) {
                        for (x, b) in v.0.iter_mut().zip(&best) {
                            *x = b + 0.5 * (*x - b);
                        }
                        v.1 = cost(&v.0);
                    }
                }
            }
        }
        simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
        simplex.swap_remove(0)
    };
    let mut ends: Vec<(Vec<f64>, f64)> = starts.into_par_iter().map(from).collect();
    ends.sort_by(|a, b| a.1.total_cmp(&b.1));
    to_prior(&ends[0].0)
}

// ---------------------------------------------------------------- the bank

/// How the priors are weighed against each other.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Selection {
    /// Gaussian σ (px) of the window the evidence is gathered in.
    sigma: f64,
    /// How many pixels' worth of evidence the weight is given.
    sharp: f64,
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            sigma: 6.0,
            sharp: 20.0,
        }
    }
}

/// Past this exponent a prior's weight against the best is nothing
/// (`exp(−42)` is below one part in 10¹⁸).
const WEIGHT_GONE: f64 = 42.0;

/// The windows of a frame, each with its spectrum gathered by set: a
/// window's spectrum does not depend on the prior, so it is taken once
/// for the whole bank.
struct Windows {
    /// The step and the transform's size each way ([`windows`]).
    sx: usize,
    sy: usize,
    tw: usize,
    th: usize,
    fft: Fft2<B>,
    /// Per window, its core's corner in the frame and its sets.
    each: Vec<((usize, usize), Gathered)>,
}

impl Windows {
    fn of(m: &Plane) -> Windows {
        let (w, h) = (m.width, m.height);
        let (sx, sy, tw, th) = windows(w, h);
        let mg = MARGIN as isize;
        let fft = Fft2::<B>::new(tw, th);
        let mut cols = vec![ZB; tw * th];
        let mut each = Vec::new();
        for y0 in (0..h).step_by(sy) {
            for x0 in (0..w).step_by(sx) {
                let mut spec = vec![ZB; tw * th];
                spec.par_chunks_mut(tw).enumerate().for_each(|(y, out)| {
                    let row = m.row(reflect(y0 as isize - mg + y as isize, h));
                    for (x, o) in out.iter_mut().enumerate() {
                        *o = CB::new(row[reflect(x0 as isize - mg + x as isize, w)] as B, 0.0);
                    }
                });
                fft.run_with(&mut spec, &mut cols, false, None);
                each.push(((x0, y0), gathered(&spec, tw, th)));
            }
        }
        Windows {
            sx,
            sy,
            tw,
            th,
            fft,
            each,
        }
    }
}

/// What one prior makes of the whole frame, and the scratch it is made
/// in: a prior writes it over the last one's, so the bank asks for it
/// once. Every value is written before it is read, so nothing is cleared
/// in between.
struct Hypothesis {
    c1: Plane,
    c2: Plane,
    /// When asked for: `m·(G⁻¹m)` per pixel, and room for its lowpass
    /// along the rows.
    energy: Option<[Plane; 2]>,
    /// Two windows solved ([`Ready::solve_window`]).
    solved: [Vec<(CB, CB, CB)>; 2],
    /// A window's spectrum and then its picture, and the transform's
    /// columns.
    z: Vec<CB>,
    cols: Vec<CB>,
}

impl Hypothesis {
    /// Room for a frame of `w × h` in the windows `win`.
    fn room(win: &Windows, w: usize, h: usize, energy: bool) -> Hypothesis {
        let held = win.each.first().map_or(0, |(_, s)| s.len()) * 36;
        let window = win.tw * win.th;
        Hypothesis {
            c1: Plane::zeros(w, h),
            c2: Plane::zeros(w, h),
            energy: energy.then(|| [Plane::zeros(w, h), Plane::zeros(w, h)]),
            solved: [vec![(ZB, ZB, ZB); held], vec![(ZB, ZB, ZB); held]],
            z: vec![ZB; window],
            cols: vec![ZB; window],
        }
    }
}

/// Copies a window's core, `(x0, y0)` in the frame, from the picture
/// `src` the size of its transform into `dst`, through `f(value,
/// frame index)`.
fn put(
    dst: &mut Plane,
    (x0, y0): (usize, usize),
    (sx, sy, tw): (usize, usize, usize),
    src: &[CB],
    f: impl Fn(CB, usize) -> f64 + Sync,
) {
    let (w, h) = (dst.width, dst.height);
    let (nx, ny) = (sx.min(w - x0), sy.min(h - y0));
    let mg = MARGIN;
    dst.data
        .par_chunks_mut(w)
        .enumerate()
        .skip(y0)
        .take(ny)
        .for_each(|(y, row)| {
            let from = &src[(y - y0 + mg) * tw + mg..][..nx];
            for (x, (o, v)) in row[x0..x0 + nx].iter_mut().zip(from).enumerate() {
                *o = f(*v, y * w + x0 + x);
            }
        });
}

/// [`put`] for `Ĉ1 + i·Ĉ2`: its real part into `c1` and its imaginary
/// into `c2`, in one pass.
fn put_chroma(
    c1: &mut Plane,
    c2: &mut Plane,
    (x0, y0): (usize, usize),
    (sx, sy, tw): (usize, usize, usize),
    src: &[CB],
) {
    let (w, h) = (c1.width, c1.height);
    let (nx, ny) = (sx.min(w - x0), sy.min(h - y0));
    let mg = MARGIN;
    c1.data
        .par_chunks_mut(w)
        .zip(c2.data.par_chunks_mut(w))
        .enumerate()
        .skip(y0)
        .take(ny)
        .for_each(|(y, (r1, r2))| {
            let from = &src[(y - y0 + mg) * tw + mg..][..nx];
            for ((o1, o2), v) in r1[x0..x0 + nx]
                .iter_mut()
                .zip(&mut r2[x0..x0 + nx])
                .zip(from)
            {
                *o1 = f64::from(v.re);
                *o2 = f64::from(v.im);
            }
        });
}

/// The columns and rows of a window's picture that [`put`] reads for
/// the windows at `corners`: their cores, past the margin.
fn kept(
    corners: impl Iterator<Item = (usize, usize)>,
    (w, h): (usize, usize),
    (sx, sy): (usize, usize),
) -> [std::ops::Range<usize>; 2] {
    let (mut nx, mut ny) = (0, 0);
    for (x0, y0) in corners {
        nx = nx.max(sx.min(w - x0));
        ny = ny.max(sy.min(h - y0));
    }
    [MARGIN..MARGIN + nx, MARGIN..MARGIN + ny]
}

/// The least-squares estimate under `prior`, window by window, two
/// windows at a time so their `G⁻¹m` go back in one transform, into
/// `out`. The return is `log det G` per pixel.
fn hypothesis(m: &Plane, tile: &Tile, prior: &Prior, win: &Windows, out: &mut Hypothesis) -> f64 {
    let (w, h) = (m.width, m.height);
    let (sx, sy, tw, th) = (win.sx, win.sy, win.tw, win.th);
    let mg = MARGIN as isize;
    let ready = Ready::new(prior, &tile.shifted(-mg, -mg), tw, th);
    let Hypothesis {
        c1,
        c2,
        energy,
        solved,
        z,
        cols,
    } = out;
    for pair in win.each.chunks(2) {
        for ((at, sets), out) in pair.iter().zip(solved.iter_mut()) {
            ready.solve_window(sets, out);
            ready.chroma(out, z);
            let keep = kept(std::iter::once(*at), (w, h), (sx, sy));
            win.fft.run_with(z, cols, true, Some(keep));
            put_chroma(c1, c2, *at, (sx, sy, tw), z);
        }
        if let Some([e, _]) = energy {
            let [first, second] = &*solved;
            let second = (pair.len() == 2).then_some(second.as_slice());
            ready.energies(first, second, z);
            let keep = kept(pair.iter().map(|(at, _)| *at), (w, h), (sx, sy));
            win.fft.run_with(z, cols, true, Some(keep));
            let part: [fn(CB) -> f64; 2] = [|v| f64::from(v.re), |v| f64::from(v.im)];
            for ((at, _), part) in pair.iter().zip(part) {
                put(e, *at, (sx, sy, tw), z, |v, i| part(v) * m.data[i]);
            }
        }
    }
    ready.logdet
}

/// The separation's two chrominances under several priors at once,
/// chosen between per pixel by the local evidence: the local mean of
/// `m·G⁻¹m` is the level the prior would need there, and
/// `log level + log det G` is what that costs, the score; a prior's
/// weight is `exp(−½·sharp·(score − best))`. The sums are held against
/// the best score so far and scaled when a better one arrives.
fn separate_bank(
    m: &Plane,
    tile: &Tile,
    priors: &[Prior],
    sel: &Selection,
    give_way: &dyn Fn() -> bool,
) -> Option<(Plane, Plane)> {
    let win = Windows::of(m);
    if let [only] = priors {
        let mut held = Hypothesis::room(&win, m.width, m.height, false);
        hypothesis(m, tile, only, &win, &mut held);
        return Some((held.c1, held.c2));
    }
    weighed(m, tile, priors, sel, &win, |_| give_way())
}

/// [`separate_bank`] for more than one prior. `give_way` is handed what
/// the prior before left, which the next writes over.
fn weighed(
    m: &Plane,
    tile: &Tile,
    priors: &[Prior],
    sel: &Selection,
    win: &Windows,
    mut give_way: impl FnMut(&mut Hypothesis) -> bool,
) -> Option<(Plane, Plane)> {
    let (w, h) = (m.width, m.height);
    let kernel = gaussian_kernel(sel.sigma);
    let n = w * h;
    // Per pixel: the best score, and the weighted sums of C1, C2 and
    // the weights against it.
    let mut best = vec![f64::INFINITY; n];
    let mut sums = vec![[0.0f64; 3]; n];
    let mut held = Hypothesis::room(win, w, h, true);
    for prior in priors {
        if give_way(&mut held) {
            return None;
        }
        let logdet = hypothesis(m, tile, prior, win, &mut held);
        let Hypothesis { c1, c2, energy, .. } = &mut held;
        let [e, rows] = energy.as_mut().expect("energy was asked for");
        // The lowpass along the columns is taken a row at a time and
        // weighed at once, so the level is never a plane of its own.
        lowpass_rows(e, &kernel, rows);
        let half = 0.5 * sel.sharp;
        best.par_chunks_mut(w)
            .zip(sums.par_chunks_mut(w))
            .enumerate()
            .for_each_init(
                || vec![0.0; w],
                |level, (y, (best, sums))| {
                    lowpass_column(rows, &kernel, y, level);
                    let (c1, c2) = (c1.row(y), c2.row(y));
                    for (x, (best, sum)) in best.iter_mut().zip(sums).enumerate() {
                        let s = level[x].max(1e-30).ln() + logdet;
                        if s < *best {
                            let drop = half * (*best - s);
                            let scale = if drop > WEIGHT_GONE || !drop.is_finite() {
                                0.0
                            } else {
                                (-drop).exp()
                            };
                            for v in sum.iter_mut() {
                                *v *= scale;
                            }
                            *best = s;
                            sum[0] += c1[x];
                            sum[1] += c2[x];
                            sum[2] += 1.0;
                        } else {
                            let exponent = half * (s - *best);
                            if exponent <= WEIGHT_GONE {
                                let wt = (-exponent).exp();
                                sum[0] += wt * c1[x];
                                sum[1] += wt * c2[x];
                                sum[2] += wt;
                            }
                        }
                    }
                },
            );
    }
    // The result goes where the last prior's chroma was.
    let Hypothesis { mut c1, mut c2, .. } = held;
    c1.data
        .par_iter_mut()
        .zip(c2.data.par_iter_mut())
        .zip(sums.par_iter())
        .for_each(|((o1, o2), s)| {
            *o1 = s[0] / s[2];
            *o2 = s[1] / s[2];
        });
    Some((c1, c2))
}

// ---------------------------------------------------------------- the separation

/// Luminance and the two chrominances.
#[derive(Clone, Debug)]
struct Separation {
    lum: Plane,
    c1: Plane,
    c2: Plane,
    /// Share of green photosites.
    g: f64,
}

impl Separation {
    /// The separation that goes with a chrominance: `L̂ = m − Ĉ1·pg − Ĉ2·pd`.
    fn from_chroma(m: &Plane, tile: &Tile, c1: Plane, c2: Plane) -> Separation {
        let pat = tile.pattern();
        let w = m.width;
        let mut lum = Plane::zeros(w, m.height);
        lum.data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let (mr, r1, r2) = (m.row(y), c1.row(y), c2.row(y));
            let (pg, pd) = (&pat.pg[y % 6], &pat.pd[y % 6]);
            for x in 0..w {
                row[x] = mr[x] - r1[x] * pg[x % 6] - r2[x] * pd[x % 6];
            }
        });
        Separation {
            lum,
            c1,
            c2,
            g: pat.g,
        }
    }

    /// The three channels.
    fn rgb(&self) -> Rgb {
        let g = self.g;
        let ch = |k1: f64, k2: f64| Plane {
            width: self.lum.width,
            height: self.lum.height,
            data: (0..self.lum.data.len())
                .into_par_iter()
                .map(|i| self.lum.data[i] + k1 * self.c1.data[i] + k2 * self.c2.data[i])
                .collect(),
        };
        Rgb([ch(-g, 1.0), ch(1.0 - g, 0.0), ch(-g, -1.0)])
    }

    /// The same picture with each channel passed through `f`.
    fn mapped(&self, f: impl Fn(f64) -> f64 + Sync) -> Separation {
        let Rgb([r, gr, b]) = self.rgb();
        let (r, gr, b) = (r.map(&f), gr.map(&f), b.map(&f));
        let g = self.g;
        let plane = |of: &(dyn Fn(f64, f64, f64) -> f64 + Sync)| Plane {
            width: r.width,
            height: r.height,
            data: (0..r.data.len())
                .into_par_iter()
                .map(|i| of(r.data[i], gr.data[i], b.data[i]))
                .collect(),
        };
        Separation {
            lum: plane(&|r, gr, b| g * gr + (1.0 - g) * (r + b) / 2.0),
            c1: plane(&|r, gr, b| gr - (r + b) / 2.0),
            c2: plane(&|r, _, b| (r - b) / 2.0),
            g,
        }
    }
}

/// Gaussian σ (px) under which what is slow in the picture is taken.
pub const SLOW: f64 = 24.0;

/// Each color's photosites averaged under a Gaussian of [`SLOW`] px:
/// red, green and blue at every pixel.
fn color_means(m: &Plane, tile: &Tile) -> [Plane; 3] {
    let (w, h) = (m.width, m.height);
    let k = gaussian_kernel(SLOW);
    [R, G, B].map(|c| {
        let mut on = Plane::zeros(w, h);
        on.data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, o) in row.iter_mut().enumerate() {
                if tile.at(x as isize, y as isize) == c {
                    *o = m.data[y * w + x];
                }
            }
        });
        let mut mean = lowpass(&on, &k);
        drop(on);
        let count = counts(tile, w, h, c, &k);
        mean.data
            .par_iter_mut()
            .zip(count.data.par_iter())
            .for_each(|(a, b)| *a /= b);
        mean
    })
}

/// The lowpass of the indicator of color `c`'s photosites under `k`,
/// what [`lowpass`] makes of it. Where the tile mirrors at the frame's
/// edges the indicator reflected there is the tile repeated, so the sum
/// at a pixel depends only on its place in the tile: the 36 sums are
/// taken once, term by term as [`lowpass`] takes them.
fn counts(tile: &Tile, w: usize, h: usize, c: usize, k: &[f64]) -> Plane {
    if !tile.mirrors(w, h) {
        let mut on = Plane::zeros(w, h);
        on.data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, o) in row.iter_mut().enumerate() {
                if tile.at(x as isize, y as isize) == c {
                    *o = 1.0;
                }
            }
        });
        return lowpass(&on, k);
    }
    let table = count_table(tile, c, k);
    let mut out = Plane::zeros(w, h);
    out.data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            *o = table[y % 6][x % 6];
        }
    });
    out
}

/// The 36 sums of [`counts`] where the tile mirrors at the frame's
/// edges, `[y][x]`.
fn count_table(tile: &Tile, c: usize, k: &[f64]) -> [[f64; 6]; 6] {
    let half = k.len() as isize / 2;
    let on = |x: isize, y: isize| if tile.at(x, y) == c { 1.0 } else { 0.0 };
    let rows: [[f64; 6]; 6] = std::array::from_fn(|y| {
        std::array::from_fn(|x| {
            k.iter()
                .enumerate()
                .map(|(t, kv)| kv * on(x as isize + t as isize - half, y as isize))
                .sum()
        })
    });
    std::array::from_fn(|y| {
        std::array::from_fn(|x| {
            let mut o = 0.0;
            for (t, &kv) in k.iter().enumerate() {
                o += kv * rows[(y as isize + t as isize - half).rem_euclid(6) as usize][x];
            }
            o
        })
    })
}

/// The bank with what is slow in the picture held: every photosite less
/// the mean of its own color's photosites around it is separated, and
/// the three means are put back as color, whatever the prior.
fn separate_held(
    m: &Plane,
    tile: &Tile,
    priors: &[Prior],
    sel: &Selection,
    give_way: &dyn Fn() -> bool,
) -> Option<Separation> {
    let [r, g, b] = color_means(m, tile);
    let w = m.width;
    let mut rest = m.clone();
    rest.data
        .par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let means = [r.row(y), g.row(y), b.row(y)];
            for (x, v) in row.iter_mut().enumerate() {
                *v -= means[tile.at(x as isize, y as isize)][x];
            }
        });
    let (mut c1, mut c2) = separate_bank(&rest, tile, priors, sel, give_way)?;
    drop(rest);
    c1.data
        .par_iter_mut()
        .enumerate()
        .for_each(|(i, v)| *v += g.data[i] - (r.data[i] + b.data[i]) / 2.0);
    c2.data
        .par_iter_mut()
        .enumerate()
        .for_each(|(i, v)| *v += (r.data[i] - b.data[i]) / 2.0);
    Some(Separation::from_chroma(m, tile, c1, c2))
}

// ---------------------------------------------------------------- the second step

/// The second step: where a window's picture lies along one line in
/// RGB, every photosite measures the same scalar through its own gain,
/// and the color can be as sharp as the mosaic.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Refine {
    /// Gaussian σ (px) of the blur that takes the pattern out of the
    /// first step's channels.
    pre: f64,
    /// Gaussian σ (px) of the window the line is fitted in.
    window: f64,
    /// Weight of the first step's own position on the line beside the
    /// photosite's.
    hold: f64,
    /// Standard deviation along the line below which there is no line.
    floor: f64,
    /// Exponent on how much of the variance lies on the line.
    power: f64,
    /// Exponent of the keep test on the luminance's roughness; 0 = none.
    check: f64,
    /// Gaussian σ (px) of the window the roughness is taken in.
    check_window: f64,
}

impl Default for Refine {
    fn default() -> Self {
        Self {
            pre: 1.0,
            window: 2.0,
            hold: 0.15,
            floor: 0.001,
            power: 0.5,
            check: 4.0,
            check_window: 1.0,
        }
    }
}

/// What the luminance has between neighbors, squared, in a window of
/// Gaussian σ `sigma`: the tile's pattern shows here first.
fn roughness(lum: &Plane, sigma: f64) -> Plane {
    let (w, h) = (lum.width, lum.height);
    let mut e = Plane::zeros(w, h);
    e.data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let (up, mid, down) = (
            lum.row(reflect(y as isize - 1, h)),
            lum.row(y),
            lum.row(reflect(y as isize + 1, h)),
        );
        for x in 0..w {
            let (l, r) = (reflect(x as isize - 1, w), reflect(x as isize + 1, w));
            let v = mid[x] - (mid[l] + mid[r] + up[x] + down[x]) / 4.0;
            row[x] = v * v;
        }
    });
    lowpass(&e, &gaussian_kernel(sigma))
}

/// One round of the second step on a separation of `m`.
fn refine(m: &Plane, tile: &Tile, sep: &Separation, r: &Refine) -> Separation {
    let (w, h) = (m.width, m.height);
    let Rgb(first) = sep.rgb();
    let pre = gaussian_kernel(r.pre);
    let blurred: Vec<Plane> = first.iter().map(|p| lowpass(p, &pre)).collect();
    let win = gaussian_kernel(r.window);
    let mean: Vec<Plane> = blurred.iter().map(|p| lowpass(p, &win)).collect();
    // Second moments in the window: rr, gg, bb, rg, rb, gb.
    let pairs = [(0, 0), (1, 1), (2, 2), (0, 1), (0, 2), (1, 2)];
    let second: Vec<Plane> = pairs
        .par_iter()
        .map(|&(i, j)| {
            let prod = Plane {
                width: w,
                height: h,
                data: blurred[i]
                    .data
                    .iter()
                    .zip(&blurred[j].data)
                    .map(|(x, y)| x * y)
                    .collect(),
            };
            lowpass(&prod, &win)
        })
        .collect();
    let mut c1 = Plane::zeros(w, h);
    let mut c2 = Plane::zeros(w, h);
    c1.data
        .par_chunks_mut(w)
        .zip(c2.data.par_chunks_mut(w))
        .enumerate()
        .for_each(|(y, (row1, row2))| {
            for x in 0..w {
                let i = y * w + x;
                let (old1, old2) = (sep.c1.data[i], sep.c2.data[i]);
                let mu = [mean[0].data[i], mean[1].data[i], mean[2].data[i]];
                let cov = |k: usize, a: usize, b: usize| second[k].data[i] - mu[a] * mu[b];
                let s = [
                    [cov(0, 0, 0), cov(3, 0, 1), cov(4, 0, 2)],
                    [cov(3, 0, 1), cov(1, 1, 1), cov(5, 1, 2)],
                    [cov(4, 0, 2), cov(5, 1, 2), cov(2, 2, 2)],
                ];
                let trace = s[0][0] + s[1][1] + s[2][2];
                if trace <= 1e-18 {
                    row1[x] = old1;
                    row2[x] = old2;
                    continue;
                }
                // The line's direction: the largest eigenvector, by twelve
                // rounds of power iteration from the row with the largest
                // diagonal (the later one on a tie).
                let start = (0..3)
                    .max_by(|&a, &b| s[a][a].total_cmp(&s[b][b]))
                    .unwrap_or(0);
                let mut d = s[start];
                let mut lambda = 0.0;
                for _ in 0..12 {
                    let norm = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-300);
                    let u = [d[0] / norm, d[1] / norm, d[2] / norm];
                    let next = [
                        s[0][0] * u[0] + s[0][1] * u[1] + s[0][2] * u[2],
                        s[1][0] * u[0] + s[1][1] * u[1] + s[1][2] * u[2],
                        s[2][0] * u[0] + s[2][1] * u[1] + s[2][2] * u[2],
                    ];
                    lambda = next[0] * u[0] + next[1] * u[1] + next[2] * u[2];
                    d = next;
                }
                let norm = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-300);
                let d = [d[0] / norm, d[1] / norm, d[2] / norm];
                // How much of the picture lies on the line, how much of its
                // color does, and whether that color is more than noise.
                let on_line = ((3.0 * lambda / trace - 1.0) / 2.0).clamp(0.0, 1.0);
                let dc = [d[1] - (d[0] + d[2]) / 2.0, (d[0] - d[2]) / 2.0];
                let line_color = lambda * (dc[0] * dc[0] + dc[1] * dc[1]);
                let color = s[1][1] + (s[0][0] + s[2][2] + 2.0 * s[0][2]) / 4.0
                    - (s[0][1] + s[1][2])
                    + (s[0][0] + s[2][2] - 2.0 * s[0][2]) / 4.0;
                let color_on_line = (line_color / color.max(1e-30)).clamp(0.0, 1.0);
                let trust = (on_line * color_on_line).powf(r.power) * line_color
                    / (line_color + r.floor * r.floor);
                // Where on the line: the photosite, and the first step
                // where the photosite does not see the line.
                let here = [first[0].data[i], first[1].data[i], first[2].data[i]];
                let t_first: f64 = (0..3).map(|k| d[k] * (here[k] - mu[k])).sum();
                let c = tile.at(x as isize, y as isize);
                let t =
                    (r.hold * t_first + d[c] * (m.data[i] - mu[c])) / (r.hold + d[c] * d[c] + 1e-9);
                let p = [mu[0] + d[0] * t, mu[1] + d[1] * t, mu[2] + d[2] * t];
                let new1 = p[1] - (p[0] + p[2]) / 2.0;
                let new2 = (p[0] - p[2]) / 2.0;
                row1[x] = old1 + trust * (new1 - old1);
                row2[x] = old2 + trust * (new2 - old2);
            }
        });
    let next = Separation::from_chroma(m, tile, c1, c2);
    if r.check <= 0.0 {
        return next;
    }
    // Kept where the luminance comes out smoother than it went in.
    let (before, after) = (
        roughness(&sep.lum, r.check_window),
        roughness(&next.lum, r.check_window),
    );
    let keep: Vec<f64> = before
        .data
        .par_iter()
        .zip(after.data.par_iter())
        .map(|(b, a)| 1.0 / (1.0 + (a / b.max(1e-30)).powf(r.check)))
        .collect();
    let blend = |new: &Plane, old: &Plane| Plane {
        width: w,
        height: h,
        data: (0..w * h)
            .into_par_iter()
            .map(|i| old.data[i] + keep[i] * (new.data[i] - old.data[i]))
            .collect(),
    };
    Separation::from_chroma(m, tile, blend(&next.c1, &sep.c1), blend(&next.c2, &sep.c2))
}

// ---------------------------------------------------------------- the curve

/// The sRGB curve, its straight foot continued below zero and its power
/// above one: from light to the curve.
pub fn srgb_to(v: f64) -> f64 {
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// From the sRGB curve back to light.
fn srgb_back(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

// ---------------------------------------------------------------- the means in light

/// Side (px) of the blocks [`hold_means`] compares the means over.
pub const BLOCK: usize = 48;
/// The share of blocks with the least scatter at whose end the scatter
/// is taken for the photosites' own.
const FLATTEST: f64 = 0.05;
/// A block with a photosite this near the brightest of its color is
/// burnt, and left out of the scatter.
const BURNT: f64 = 0.9;

/// In light: every color, where it stands between its own photosites,
/// lifted by what the frame says it lacks of its photosites' mean. A
/// mean under a bent curve comes back the darker the less it scatters,
/// and a color between its photosites scatters less than they do. `m`
/// is the mosaic in light. The return is what was found for red, green
/// and blue.
fn hold_means(rgb: &mut Rgb, m: &Plane, tile: &Tile) -> [f64; 3] {
    let w = m.width;
    let mut found = [0.0; 3];
    let mut gains = Plane::zeros(w, m.height);
    for (c, plane) in rgb.0.iter_mut().enumerate() {
        gains
            .data
            .par_chunks_mut(w)
            .zip(plane.data.par_chunks(w))
            .enumerate()
            .for_each(|(y, (gains, row))| {
                for (x, (g, v)) in gains.iter_mut().zip(row).enumerate() {
                    if tile.at(x as isize, y as isize) != c {
                        *g = gain(*v);
                    }
                }
            });
        let Some((lacks, has)) = lacking(plane, &gains, m, tile, c) else {
            continue;
        };
        let lacks = lacks.clamp(0.0, has);
        if lacks > 0.0 {
            plane
                .data
                .par_chunks_mut(w)
                .zip(gains.data.par_chunks(w))
                .enumerate()
                .for_each(|(y, (row, gains))| {
                    for (x, (v, g)) in row.iter_mut().zip(gains).enumerate() {
                        if tile.at(x as isize, y as isize) != c {
                            *v += lacks * g;
                        }
                    }
                });
        }
        found[c] = lacks;
    }
    found
}

/// What a value gains in light where the variance it scatters with in
/// light is the light itself: half the second derivative of the way back
/// from the curve, times the square of the curve's slope, times the light.
fn gain(light: f64) -> f64 {
    let (y, step) = (srgb_to(light), 0.02);
    let (below, above) = (srgb_back(y - step), srgb_back(y + step));
    let bend = ((below + above) / 2.0 - light) / (step * step);
    let slope = 2.0 * step / (above - below);
    bend * slope * slope * light.max(0.0)
}

/// For [`hold_means`], of color `c`: the variance it lacks between its
/// photosites as the blocks say it, and the variance its photosites
/// themselves have where the frame is flattest. Nothing where no block
/// says it.
fn lacking(plane: &Plane, gained: &Plane, m: &Plane, tile: &Tile, c: usize) -> Option<(f64, f64)> {
    let (w, h) = (m.width, m.height);
    let (bw, bh) = (w / BLOCK, h / BLOCK);
    let area = (BLOCK * BLOCK) as f64;
    let top = (0..h)
        .into_par_iter()
        .map(|y| {
            m.row(y)
                .iter()
                .enumerate()
                .filter(|(x, _)| tile.at(*x as isize, y as isize) == c)
                .fold(0.0f64, |a, (_, v)| a.max(*v))
        })
        .reduce(|| 0.0, f64::max);
    let blocks: Vec<Block> = (0..bh)
        .into_par_iter()
        .flat_map_iter(|by| {
            (0..bw).map(move |bx| {
                let (mut own, mut count, mut all, mut gains) = (0.0, 0.0, 0.0, 0.0);
                let (mut squares, mut peak) = (0.0, 0.0f64);
                for y in by * BLOCK..(by + 1) * BLOCK {
                    let (row, sites, gained) = (plane.row(y), m.row(y), gained.row(y));
                    for x in bx * BLOCK..(bx + 1) * BLOCK {
                        if tile.at(x as isize, y as isize) == c {
                            own += sites[x];
                            squares += sites[x] * sites[x];
                            peak = peak.max(sites[x]);
                            count += 1.0;
                        } else {
                            gains += gained[x];
                        }
                        all += row[x];
                    }
                }
                let mean = own / count;
                let scatter = if mean > 0.0 && peak < BURNT * top {
                    (squares / count - mean * mean).max(0.0) / mean
                } else {
                    f64::INFINITY
                };
                (mean - all / area, gains / area, scatter)
            })
        })
        .collect();
    judged(blocks)
}

/// What [`lacking`] takes of a block: its photosites' mean less the
/// block's, the mean of the gains there, and its photosites' variance
/// against their mean, infinite where the block is burnt or dark.
type Block = (f64, f64, f64);

/// What the blocks of a color say between them ([`lacking`]).
fn judged(mut blocks: Vec<Block>) -> Option<(f64, f64)> {
    blocks.retain(|(_, gains, _)| *gains > 0.0);
    let mut scatters: Vec<f64> = blocks
        .iter()
        .map(|b| b.2)
        .filter(|v| v.is_finite())
        .collect();
    scatters.sort_by(f64::total_cmp);
    let has = scatters
        .get((scatters.len() as f64 * FLATTEST) as usize)
        .copied()
        .unwrap_or(0.0);
    // The median of what the blocks say, each weighed by its gain.
    blocks.sort_by(|a, b| (a.0 / a.1).total_cmp(&(b.0 / b.1)));
    let half = blocks.iter().map(|b| b.1).sum::<f64>() / 2.0;
    let mut run = 0.0;
    let lacks = blocks.iter().find(|b| {
        run += b.1;
        run >= half
    })?;
    Some((lacks.0 / lacks.1, has))
}

// ---------------------------------------------------------------- the frame

/// Below this either way there is no frame to separate.
pub const MIN_SIZE: usize = 24;

/// The largest frame inside `w × h` whose first and last column and row
/// are symmetry lines of the tile, so that mirroring its edges continues
/// the mosaic: `(x, y, width, height)`. At most seven columns and seven
/// rows are left out.
fn frame(tile: &Tile, w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
    if w < MIN_SIZE || h < MIN_SIZE {
        return None;
    }
    for y in 0..6 {
        for x in 0..6 {
            let (fw, fh) = ((w - x - 1) / 3 * 3 + 1, (h - y - 1) / 3 * 3 + 1);
            if tile.shifted(x as isize, y as isize).mirrors(fw, fh) {
                return Some((x, y, fw, fh));
            }
        }
    }
    None
}

/// The prior found on a balanced mosaic `m` in light, cut at `ceiling`.
fn searched(m: &Plane, tile: &Tile, balance: [f64; 2], ceiling: f64) -> Prior {
    // The prior is that of the cut mosaic: a burnt area has the
    // balance's color and a hard edge, and says nothing about the
    // picture around it. The separation keeps the highlights.
    let cut = m.map(|v| srgb_to(v.min(ceiling)));
    let start = Prior {
        lens: 0.3,
        noise_rb: balance,
        ..Prior::default()
    };
    let prior = fit_prior(&cut, tile, start);
    log::debug!("mimizan: prior {prior:?}");
    prior
}

/// The separation of a balanced mosaic `m` (light, 1 at white) whose
/// color tile at the origin is `tile`, with the balance `balance` the
/// red and blue photosites were multiplied by against green: red,
/// green and blue in light.
/// `give_way` is asked after the search, before each prior of the
/// bank, and before and after the second step; None once it says yes.
fn separate(
    m: &Plane,
    tile: &Tile,
    balance: [f64; 2],
    ceiling: f64,
    give_way: &dyn Fn() -> bool,
) -> Option<Rgb> {
    let prior = searched(m, tile, balance, ceiling);
    if give_way() {
        return None;
    }
    let curved = m.map(srgb_to);
    let sep = separate_held(&curved, tile, &bank(prior), &Selection::default(), give_way)?;
    if give_way() {
        return None;
    }
    let sep = refine(&curved, tile, &sep, &Refine::default());
    drop(curved);
    if give_way() {
        return None;
    }
    let mut rgb = sep.mapped(srgb_back).rgb();
    // Where the noise differs between the colors, a color between its
    // photosites lacks what makes its mean in light theirs.
    if prior.noise_rb != [1.0, 1.0] {
        let found = hold_means(&mut rgb, m, tile);
        log::debug!("mimizan: means lifted by {found:?}");
    }
    Some(rgb)
}

/// A mosaic as [`demosaic_mimizan`] takes it: its samples checked, the
/// frame to separate found in it, and what the balance says. What a
/// device version shares with the reference is asked of it, so the two
/// differ in nothing but the arithmetic of the bank and what follows.
pub struct Taken<'a> {
    samples: std::borrow::Cow<'a, [f32]>,
    width: usize,
    height: usize,
    pattern: &'a CfaPattern,
    /// The frame's corner and size; none where the picture is too small
    /// to hold one.
    frame: Option<(usize, usize, usize, usize)>,
    /// The color tile at the frame's corner.
    tile: Tile,
    /// The balance of red and blue against green.
    balance: [f64; 2],
    /// Where the search cuts the highlights.
    ceiling: f64,
}

impl<'a> Taken<'a> {
    /// [`demosaic_mimizan`]'s arguments; a pattern that is not X-Trans
    /// or a buffer of another size is an error.
    pub fn new(
        samples: &'a [f32],
        width: usize,
        height: usize,
        pattern: &'a CfaPattern,
        gains: Option<[f32; 3]>,
    ) -> Result<Taken<'a>> {
        let tile = Tile::of(pattern).filter(|_| pattern.is_xtrans());
        let Some(tile) = tile else {
            return Err(Error::Unsupported(format!(
                "Mimizan needs the 6x6 X-Trans pattern, got {pattern}"
            )));
        };
        if samples.len() != width * height {
            return Err(Error::Unsupported(format!(
                "{width}x{height} mosaic with {} samples",
                samples.len()
            )));
        }
        // A sample that is not a number would reach every bin of its
        // window's spectrum, and the whole window with it: it is taken as
        // dark, and one past every number as the brightest of the rest.
        let samples = if samples.iter().all(|v| v.is_finite()) {
            samples.into()
        } else {
            let brightest = samples
                .iter()
                .copied()
                .filter(|v| v.is_finite())
                .fold(1.0f32, f32::max);
            samples
                .iter()
                .map(|&v| match v {
                    v if v.is_finite() => v,
                    f32::INFINITY => brightest,
                    _ => 0.0,
                })
                .collect::<Vec<_>>()
                .into()
        };
        let frame = frame(&tile, width, height);
        let gains = gains
            .filter(|g| g.iter().all(|v| v.is_finite() && *v > 0.0))
            .map(|g| g.map(f64::from));
        let (balance, ceiling) = match gains {
            Some(g) => (
                [g[0] / g[1], g[2] / g[1]],
                g.iter().copied().fold(f64::INFINITY, f64::min),
            ),
            None => ([1.0, 1.0], 1.0),
        };
        let (fx, fy) = frame.map_or((0, 0), |f| (f.0, f.1));
        Ok(Taken {
            samples,
            width,
            height,
            pattern,
            frame,
            tile: tile.shifted(fx as isize, fy as isize),
            balance,
            ceiling,
        })
    }

    /// The samples, every one a number.
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// The frame separated: its left, top, width, and height. The rest is
    /// [`edges`](Self::edges)' alone; none where all of it is.
    pub fn frame(&self) -> Option<(usize, usize, usize, usize)> {
        self.frame
    }

    /// The color of the photosite at `(x, y)` of the frame: 0 red, 1
    /// green, 2 blue.
    pub fn color(&self, x: usize, y: usize) -> usize {
        self.tile.0[y % 6][x % 6]
    }

    /// The picture, interleaved RGB, bilinear where the frame leaves it
    /// out and zero inside the frame; all bilinear without a frame.
    pub fn edges(&self) -> Vec<f32> {
        let (w, h) = (self.width, self.height);
        let Some((fx, fy, fw, fh)) = self.frame else {
            return super::demosaic_bilinear(&self.samples, w, h, self.pattern);
        };
        let mut out = vec![0.0f32; w * h * 3];
        out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
            let inside = if (fy..fy + fh).contains(&y) {
                fx..fx + fw
            } else {
                0..0
            };
            let (row, _) = row.as_chunks_mut::<3>();
            for x in (0..inside.start).chain(inside.end..w) {
                row[x] = super::bilinear_pixel(&self.samples, w, h, self.pattern, y, x);
            }
        });
        out
    }

    /// The result held to what the demosaics give: `0..=max(1, largest
    /// sample)`.
    pub fn clamp(&self, out: &mut [f32]) {
        let top = super::xtrans::ceiling(&self.samples);
        out.par_iter_mut().for_each(|v| *v = v.clamp(0.0, top));
    }

    /// The frame's samples in light.
    fn light(&self) -> Option<Plane> {
        let (fx, fy, fw, fh) = self.frame?;
        let mut m = Plane::zeros(fw, fh);
        for (y, row) in m.data.chunks_mut(fw).enumerate() {
            let from = &self.samples[(fy + y) * self.width + fx..][..fw];
            for (o, v) in row.iter_mut().zip(from) {
                *o = f64::from(*v);
            }
        }
        Some(m)
    }

    /// The bank around the prior found on the frame; none without a
    /// frame.
    pub fn search(&self) -> Option<Bank> {
        let (_, _, fw, fh) = self.frame?;
        let prior = searched(&self.light()?, &self.tile, self.balance, self.ceiling);
        let (_, _, tw, th) = windows(fw, fh);
        Some(Bank {
            falls: set_falls(prior.f0, (tw, th)),
            priors: bank(prior),
            nz: carriers(&self.tile.pattern()),
            tw,
            th,
        })
    }

    /// For the slow means: what a color's photosites sum to under the
    /// Gaussian of [`SLOW`] px, `[color][y][x]` by the place in the
    /// frame's tile.
    pub fn slow_counts(&self) -> [[[f64; 6]; 6]; 3] {
        let k = gaussian_kernel(SLOW);
        [R, G, B].map(|c| count_table(&self.tile, c, &k))
    }

    /// What color `c` is lifted by where it stands between its
    /// photosites, a share of each value's [gain](Lift), from the
    /// frame's blocks of [`BLOCK`] px.
    pub fn lift(&self, c: usize, blocks: &[Lift]) -> f64 {
        let Some((fx, fy, fw, fh)) = self.frame else {
            return 0.0;
        };
        let top = (0..fh)
            .into_par_iter()
            .map(|y| {
                let row = &self.samples[(fy + y) * self.width + fx..][..fw];
                (0..fw)
                    .filter(|&x| self.color(x, y) == c)
                    .fold(0.0f64, |a, x| a.max(f64::from(row[x])))
            })
            .reduce(|| 0.0, f64::max);
        let blocks = blocks
            .iter()
            .map(|b| {
                let scatter = if b.mean > 0.0 && b.peak < BURNT * top {
                    b.variance.max(0.0) / b.mean
                } else {
                    f64::INFINITY
                };
                (b.above, b.gain, scatter)
            })
            .collect();
        judged(blocks).map_or(0.0, |(lacks, has)| lacks.clamp(0.0, has))
    }
}

/// What a block of [`BLOCK`] px says of one color, in light, for
/// [`Taken::lift`].
#[derive(Clone, Copy, Debug)]
pub struct Lift {
    /// The mean of the color's photosites.
    pub mean: f64,
    /// That mean less the mean of the color over the whole block.
    pub above: f64,
    /// What the color between its photosites gains, over the block's
    /// area: each value's `gain`.
    pub gain: f64,
    /// The photosites' variance.
    pub variance: f64,
    /// The brightest photosite.
    pub peak: f64,
}

/// The priors weighed against each other, for a device version: the
/// search and the factors are made here, in double.
pub struct Bank {
    priors: Vec<Prior>,
    nz: Carriers,
    tw: usize,
    th: usize,
    /// The [`Falls`] of the sets held: the priors share one knee.
    falls: Vec<Falls>,
}

/// How a prior's sets are laid out, for a device version.
pub struct Sets {
    /// The 36 bins of a set (`6·b + a`) in the order of the packed
    /// factor's rows, block by block.
    pub order: [usize; 36],
    /// Per row of the packed factor, the first row of its block: the
    /// row's entries are those of the rows from there to itself.
    pub start: [usize; 36],
    /// Entries of a packed factor.
    pub packed: usize,
    /// The noise of red and blue beyond green's, as `C2` takes it.
    pub own: [f32; 3],
}

impl Bank {
    /// The priors in the bank.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.priors.len()
    }

    /// Sets held of a window: those of the first half of its rows.
    pub fn sets(&self) -> usize {
        (self.th / 6 / 2 + 1) * (self.tw / 6)
    }

    /// The carriers of `C1` and of `C2`: `(k, l, coefficient)`.
    pub fn carriers(&self) -> [Vec<(usize, usize, f32)>; 2] {
        [0, 1].map(|kind| {
            self.nz[kind]
                .iter()
                .map(|&(k, l, a)| (k, l, a as f32))
                .collect()
        })
    }

    /// Whether the colors' noise was found different, so the means are
    /// lifted in light.
    pub fn lifts(&self) -> bool {
        self.priors[0].noise_rb != [1.0, 1.0]
    }

    /// How prior `k`'s sets are laid out.
    pub fn layout(&self, k: usize) -> Sets {
        let blocks = Blocks::of(&self.nz, &self.priors[k]);
        let (mut order, mut start) = ([0; 36], [0; 36]);
        let mut at = 0;
        for block in &blocks.bins {
            let first = at;
            for &bin in block {
                order[at] = bin;
                start[at] = first;
                at += 1;
            }
        }
        Sets {
            order,
            start,
            packed: blocks.packed(),
            own: own_noise(&self.priors[k], &self.nz).map(|v| v as f32),
        }
    }

    /// Prior `k`'s factors, the sets' one after another, into `factors`
    /// ([`Sets::packed`] a set), and the powers of `C1` and `C2` at
    /// their bins into `powers`. The return is `log det G` per pixel.
    pub fn factor(&self, k: usize, factors: &mut [f32], powers: &mut [[[f32; 36]; 2]]) -> f64 {
        let blocks = Blocks::of(&self.nz, &self.priors[k]);
        assert_eq!(factors.len(), self.sets() * blocks.packed());
        assert_eq!(powers.len(), self.sets());
        factor(
            &self.priors[k],
            &self.nz,
            &blocks,
            (self.tw, self.th),
            &self.falls,
            factors,
            powers,
        )
    }
}

/// Demosaic an X-Trans mosaic with Mimizan's carrier separation.
/// `samples` are one per pixel, levels normalized and white balance
/// applied; `pattern` is X-Trans as seen from the samples' origin;
/// `gains` are the white balance multipliers the samples carry, which
/// tell the search how much more noise red and blue have than green.
/// Without them the noise is taken as one for all colors.
pub fn demosaic_mimizan(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    gains: Option<[f32; 3]>,
) -> Result<Vec<f32>> {
    demosaic_mimizan_until(samples, width, height, pattern, gains, &|| false)
        .map(|rgb| rgb.expect("never asked to give way"))
}

/// [`demosaic_mimizan`], asking `give_way` between its parts: after the
/// search, before each prior of the bank, where most of its time goes,
/// and before and after the second step. A yes drops what was made and returns None.
/// Run through, it is [`demosaic_mimizan`]'s to the bit. It is asked on
/// the calling thread alone.
pub fn demosaic_mimizan_until(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    gains: Option<[f32; 3]>,
    give_way: &dyn Fn() -> bool,
) -> Result<Option<Vec<f32>>> {
    let taken = Taken::new(samples, width, height, pattern, gains)?;
    // The edges the frame leaves out, and a frame too small to have one.
    let mut out = taken.edges();
    if let (Some((fx, fy, fw, fh)), Some(m)) = (taken.frame, taken.light()) {
        let Some(rgb) = separate(&m, &taken.tile, taken.balance, taken.ceiling, give_way) else {
            return Ok(None);
        };
        out.par_chunks_mut(width * 3)
            .enumerate()
            .skip(fy)
            .take(fh)
            .for_each(|(y, row)| {
                for x in 0..fw {
                    for (c, plane) in rgb.0.iter().enumerate() {
                        row[(fx + x) * 3 + c] = plane.data[(y - fy) * fw + x] as f32;
                    }
                }
            });
    }
    taken.clamp(&mut out);
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The X-Trans tile at a frame's corner.
    fn xtrans_tile() -> Tile {
        let tile = Tile::of(&CfaPattern::xtrans()).expect("tile");
        let (x, y, ..) = frame(&tile, 48, 48).expect("a frame");
        tile.shifted(x as isize, y as isize)
    }

    /// At a frame's corner, whatever the pattern's phase, the real
    /// coefficients give the tile back.
    #[test]
    fn the_carriers_are_real_at_every_phase_s_frame() {
        for dy in 0..6 {
            for dx in 0..6 {
                let tile = Tile::of(&CfaPattern::xtrans().shifted(dx, dy)).expect("tile");
                let (x, y, ..) = frame(&tile, 61, 50).expect("a frame");
                let pat = tile.shifted(x as isize, y as isize).pattern();
                for (list, plane) in carriers(&pat).iter().zip([&pat.pg, &pat.pd]) {
                    for (y, row) in plane.iter().enumerate() {
                        for (x, want) in row.iter().enumerate() {
                            let got: f64 = list
                                .iter()
                                .map(|&(k, l, a)| {
                                    a * (2.0 * PI * ((k * x + l * y) % 6) as f64 / 6.0).cos()
                                })
                                .sum();
                            assert!((got - want).abs() < 1e-12, "({x}, {y}) at ({dx}, {dy})");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_tile_has_the_carriers_the_header_names() {
        let pat = xtrans_tile().pattern();
        assert!((pat.g - 5.0 / 9.0).abs() < 1e-12);
        let nz = carriers(&pat);
        // C1: eight carriers, 2/9 on the diagonals and 1/9 on the axes.
        assert_eq!(nz[0].len(), 8);
        for &(k, l, a) in &nz[0] {
            let want = if k != 0 && l != 0 {
                2.0 / 9.0
            } else {
                1.0 / 9.0
            };
            assert!(k % 2 == 0 && l % 2 == 0, "({k}, {l})");
            assert!((a.abs() - want).abs() < 1e-12, "({k}, {l}): {a}");
        }
        // C2: four, 1/3 beside the Nyquist axes.
        assert_eq!(nz[1].len(), 4);
        let mut at: Vec<(usize, usize)> = nz[1].iter().map(|c| (c.0, c.1)).collect();
        at.sort();
        assert_eq!(at, vec![(1, 3), (3, 1), (3, 5), (5, 3)]);
        for &(_, _, a) in &nz[1] {
            assert!((a.abs() - 1.0 / 3.0).abs() < 1e-12);
        }
    }

    /// The powers made from the table of logs are the laws as they are
    /// written, at every bin.
    #[test]
    fn the_powers_are_the_laws_at_every_bin() {
        let (tw, th) = (72, 60);
        let prior = Prior {
            alpha: 3.3,
            alpha_c: 2.1,
            lens: 0.6,
            ..Prior::default()
        };
        let (qw, qh) = (tw / 6, th / 6);
        for (set, falls) in set_falls(prior.f0, (tw, th)).iter().enumerate() {
            for (i, fall) in falls.iter().enumerate() {
                let (u, v) = (set % qw + i % 6 * qw, set / qw + i / 6 * qh);
                let r2 = bin_freq(u, tw).powi(2) + bin_freq(v, th).powi(2);
                let f0 = prior.f0 * prior.f0;
                let lens = (-4.0 * (PI * prior.lens).powi(2) * r2).exp();
                let law = |alpha: f64| lens * ((f0 + r2) / (f0 + 0.0625)).powf(-alpha / 2.0);
                let (l, c) = prior.bin_power(u, v, tw, th, *fall);
                for (found, law) in [(l, law(prior.alpha)), (c, law(prior.alpha_c))] {
                    assert!(
                        (found / law - 1.0).abs() < 1e-13,
                        "({u}, {v}): {found} for {law}"
                    );
                }
            }
        }
    }

    /// A prior with a direction has the powers of the one without along
    /// it, and a thousandth of their detail across it.
    #[test]
    fn a_direction_keeps_its_own_frequencies_and_takes_those_across() {
        let plain = Prior::default();
        let along = Prior {
            oriented: Some((0.0, 8.0)),
            ..plain
        };
        let f = 0.3;
        let (l, c) = plain.power(f, 0.0, 0.7);
        assert_eq!(along.power(f, 0.0, 0.7), (l, c));
        let detail = f * f / (f * f + ORIENTED_FROM * ORIENTED_FROM);
        let left = detail * 1e-3 + (1.0 - detail);
        let across = along.power(0.0, f, 0.7);
        for (found, law) in [(across.0, l * left), (across.1, c * left)] {
            assert!((found / law - 1.0).abs() < 1e-13, "{found} for {law}");
        }
    }

    /// What red and blue have beyond green's noise, from numbers worked
    /// out by hand: red's variance four times green's, blue's the same.
    /// Four ninths of the photosites are red or blue.
    #[test]
    fn the_noise_of_red_and_blue_is_taken_by_their_share() {
        let nz = carriers(&xtrans_tile().pattern());
        let share = 4.0 / 9.0;
        assert!((Terms::of(&nz).red_blue - share).abs() < 1e-12);
        let prior = Prior {
            noise: 0.01,
            noise_rb: [4.0, 1.0],
            ..Prior::default()
        };
        // (4 − √4)·0.01 on red and nothing on blue.
        let found = own_noise(&prior, &nz);
        for (found, want) in found.into_iter().zip([0.01, 0.01, 0.01 * share]) {
            assert!((found - want).abs() < 1e-12, "{found} for {want}");
        }
    }

    #[test]
    fn the_blocks_solve_as_the_whole_does() {
        let tile = xtrans_tile();
        let nz = carriers(&tile.pattern());
        for prior in [
            Prior::default(),
            Prior {
                noise_rb: [2.1, 1.4],
                oriented: Some((0.4, 8.0)),
                lens: 0.6,
                ..Prior::default()
            },
        ] {
            let blocks = Blocks::of(&nz, &prior);
            let mut g = [[0.0]; 1296];
            let falls = falls(prior.f0, (96, 96), 3, 5);
            set_matrix(96, 96, &Terms::of(&nz), &prior, ([3], 5), [&falls], &mut g);
            // The whole matrix, from its lower triangle.
            let mut full = [0.0; 1296];
            for i in 0..36 {
                for j in 0..=i {
                    full[i * 36 + j] = g[i * 36 + j][0];
                    full[j * 36 + i] = g[i * 36 + j][0];
                }
            }
            // Nothing between blocks.
            for i in 0..36 {
                for j in 0..36 {
                    if blocks.at[i].0 != blocks.at[j].0 {
                        assert_eq!(full[i * 36 + j], 0.0, "({i}, {j})");
                    }
                }
            }
            let y: [C64; 36] =
                std::array::from_fn(|i| C64::new((i as f64 * 0.37).sin(), (i as f64).cos()));
            cholesky_blocks(&mut g, &blocks, PIVOT_LEAST);
            let ready_like = |y: &mut [C64; 36]| {
                // Forward and back through the dense factor.
                for i in 0..36 {
                    let mut v = y[i];
                    for &k in blocks.before(i) {
                        v -= y[k] * g[i * 36 + k][0];
                    }
                    y[i] = v / g[i * 36 + i][0];
                }
                for i in (0..36).rev() {
                    let (block, place) = blocks.at[i];
                    let mut v = y[i];
                    for &k in &blocks.bins[block][place + 1..] {
                        v -= y[k] * g[k * 36 + i][0];
                    }
                    y[i] = v / g[i * 36 + i][0];
                }
            };
            let mut x = y;
            ready_like(&mut x);
            // G·x = y.
            for i in 0..36 {
                let gx: C64 = (0..36).map(|j| x[j] * full[i * 36 + j]).sum();
                assert!((gx - y[i]).norm() < 1e-9, "{i}: {gx} for {}", y[i]);
            }
        }
    }

    #[test]
    fn a_ready_prior_solves_each_set_as_its_factor_says() {
        let tile = xtrans_tile();
        let prior = Prior {
            noise_rb: [1.8, 1.3],
            ..Prior::default()
        };
        let (tw, th) = (72, 60);
        let ready = Ready::new(&prior, &tile, tw, th);
        let nz = carriers(&tile.pattern());
        let qw = tw / 6;
        let (u0, v0) = (4, 3);
        let mut g = [[0.0]; 1296];
        let falls = falls(prior.f0, (tw, th), u0, v0);
        set_matrix(
            tw,
            th,
            &Terms::of(&nz),
            &prior,
            ([u0], v0),
            [&falls],
            &mut g,
        );
        let y: [C64; 36] = std::array::from_fn(|i| C64::new(i as f64 - 17.0, 0.5 * i as f64));
        let mut x = y.map(|v| CB::new(v.re as B, v.im as B));
        ready.solve(v0 * qw + u0, &mut x);
        let x = x.map(|v| C64::new(f64::from(v.re), f64::from(v.im)));
        // The bank solves in single precision, so the residual is held
        // against the right side's size, not to double's rounding.
        let size = y.iter().map(|v| v.norm_sqr()).sum::<f64>().sqrt();
        let mut worst = 0.0f64;
        for i in 0..36 {
            let mut gx = ZERO;
            for j in 0..36 {
                let [gij] = if j <= i { g[i * 36 + j] } else { g[j * 36 + i] };
                gx += x[j] * gij;
            }
            worst = worst.max((gx - y[i]).norm() / size);
        }
        assert!(worst < 1e-6, "residual {worst:e}");
    }

    /// At the search's edge, the steepest laws over the least noise and
    /// the widest balance, every set of every prior the bank holds, on a
    /// window of the size a frame is separated in, solves to finite
    /// values.
    #[test]
    fn the_bank_at_the_search_s_edge_solves_finite() {
        let tile = xtrans_tile();
        let found = Prior {
            alpha: 8.0,
            alpha_c: 8.0,
            chroma: [5.0f64.exp(); 2],
            noise: (-25.0f64).exp(),
            noise_rb: [4.0f64.powi(2), 0.25f64.powi(2)],
            ..Prior::default()
        };
        let side = TILE + 2 * MARGIN;
        for (k, prior) in bank(found).iter().enumerate() {
            let ready = Ready::new(prior, &tile, side, side);
            let per = ready.blocks.packed();
            for set in 0..ready.factors.len() / per {
                let mut x: [CB; 36] = std::array::from_fn(|i| CB::new(i as B - 17.0, 0.5 * i as B));
                ready.solve(set, &mut x);
                assert!(
                    x.iter().all(|v| v.re.is_finite() && v.im.is_finite()),
                    "prior {k}, set {set}"
                );
            }
        }
    }

    /// A pivot lost to rounding is floored where single precision still
    /// holds it, and not at 10⁻³⁰⁰, which it would take to zero.
    #[test]
    fn a_lost_pivot_is_floored_where_single_precision_holds_it() {
        let tile = xtrans_tile();
        let prior = Prior {
            noise_rb: [1.8, 1.3],
            ..Prior::default()
        };
        let blocks = Blocks::of(&carriers(&tile.pattern()), &prior);
        let least = 1e-14;
        let mut g = [[0.0]; 1296];
        cholesky_blocks(&mut g, &blocks, least);
        for i in 0..36 {
            assert_eq!(g[i * 36 + i][0] as B, least.sqrt() as B, "{i}");
        }
        let mut g = [[0.0]; 1296];
        cholesky_blocks(&mut g, &blocks, PIVOT_LEAST);
        assert_eq!(g[0][0] as B, 0.0);
    }

    #[test]
    fn the_bank_holds_twenty_one_priors_around_the_one_found() {
        let found = Prior {
            alpha: 3.4,
            chroma: [0.02, 0.1],
            noise: 0.3,
            lens: 0.8,
            noise_rb: [1.5, 1.2],
            ..Prior::default()
        };
        let priors = bank(found);
        assert_eq!(priors.len(), 21);
        assert_eq!(priors[0], found);
        assert_eq!(priors[4].chroma, [0.02 * 16.0, 0.1 * 16.0]);
        for (prior, times) in priors[1..5].iter().zip([0.0625, 0.25, 4.0, 16.0]) {
            assert_eq!(prior.chroma, [0.02 * times, 0.1 * times]);
        }
        for (j, prior) in priors[5..13].iter().enumerate() {
            assert_eq!(prior.chroma, [0.02 * 4.0, 0.1 * 4.0]);
            assert_eq!(prior.oriented, Some((PI * j as f64 / 8.0, 8.0)));
        }
        let line = priors[20];
        assert_eq!(line.alpha, 1.0);
        assert_eq!(line.alpha_c, 0.0);
        assert_eq!(line.chroma, [0.0625; 2]);
        assert_eq!(line.noise, 0.3 / 16.0);
        assert_eq!(line.lens, 0.4);
        assert_eq!(line.oriented, Some((PI * 7.0 / 8.0, 8.0)));
    }

    #[test]
    fn the_frame_mirrors_the_tile_at_every_phase() {
        let tile = xtrans_tile();
        for dy in 0..6 {
            for dx in 0..6 {
                let t = tile.shifted(dx, dy);
                for (w, h) in [(48, 40), (101, 77)] {
                    let (x, y, fw, fh) = frame(&t, w, h).expect("a frame");
                    assert!(t.shifted(x as isize, y as isize).mirrors(fw, fh));
                    assert!(x + fw <= w && y + fh <= h);
                    assert!(w - fw <= 7 && h - fh <= 7, "{w}x{h}: {fw}x{fh}");
                }
            }
        }
        assert_eq!(frame(&tile, 20, 40), None);
    }

    #[test]
    fn the_srgb_curve_goes_and_comes_back() {
        for v in [-0.2, 0.0, 0.001, 0.003_130_8, 0.2, 0.9, 1.0, 3.5] {
            assert!((srgb_back(srgb_to(v)) - v).abs() < 1e-12, "{v}");
        }
    }

    /// The counts of a mirroring frame, taken per place in the tile, are
    /// the lowpass of the indicator to the last bit; a frame that does
    /// not mirror takes the lowpass itself.
    #[test]
    fn the_counts_are_the_lowpass_of_the_photosites() {
        let tile = xtrans_tile();
        let k = gaussian_kernel(SLOW);
        for (dx, dy, w, h) in [(0, 0, 0, 0), (2, 3, 0, 0), (0, 0, 1, 2)] {
            let t = tile.shifted(dx, dy);
            let (x, y, fw, fh) = frame(&t, 101 + w, 77 + h).expect("a frame");
            let (t, fw, fh) = if w == 0 {
                (t.shifted(x as isize, y as isize), fw, fh)
            } else {
                (t, 101 + w, 77 + h)
            };
            assert_eq!(t.mirrors(fw, fh), w == 0);
            for c in [R, G, B] {
                let mut on = Plane::zeros(fw, fh);
                for yy in 0..fh {
                    for xx in 0..fw {
                        if t.at(xx as isize, yy as isize) == c {
                            on.data[yy * fw + xx] = 1.0;
                        }
                    }
                }
                assert_eq!(counts(&t, fw, fh, c, &k).data, lowpass(&on, &k).data);
            }
        }
    }

    /// A transform back that keeps a window's core is the whole
    /// transform's there, to the bit.
    #[test]
    fn a_transform_keeping_the_core_is_the_whole_one_there() {
        let (tw, th) = (66, 54);
        let fft = Fft2::new(tw, th);
        let spec: Vec<C64> = (0..tw * th)
            .map(|i| C64::new((i as f64 * 0.37).sin(), (i as f64 * 0.11).cos()))
            .collect();
        let mut whole = spec.clone();
        fft.run(&mut whole, true);
        let (xs, ys) = (5..47, 9..31);
        let mut kept = spec;
        let mut cols = vec![ZERO; tw * th];
        fft.run_with(&mut kept, &mut cols, true, Some([xs.clone(), ys.clone()]));
        for y in ys {
            for x in xs.clone() {
                assert_eq!(kept[y * tw + x], whole[y * tw + x], "({x}, {y})");
            }
        }
    }

    #[test]
    fn the_lowpass_keeps_a_flat_plane_and_its_sum() {
        let k = gaussian_kernel(2.0);
        assert_eq!(k.len(), 13);
        assert!((k.iter().sum::<f64>() - 1.0).abs() < 1e-15);
        let flat = Plane {
            width: 9,
            height: 7,
            data: vec![0.3; 63],
        };
        let out = lowpass(&flat, &k);
        assert!(out.data.iter().all(|v| (v - 0.3).abs() < 1e-15));
        assert_eq!(reflect(-1, 5), 1);
        assert_eq!(reflect(5, 5), 3);
        assert_eq!(reflect(0, 1), 0);
    }

    /// The rows' lowpass, a tap at a time over the row, is the sum of a
    /// pixel's taps in index order to the last bit, a zero's sign with it.
    #[test]
    fn the_rows_lowpass_sums_each_pixel_s_taps_in_order() {
        let one_at_a_time = |src: &Plane, k: &[f64]| -> Vec<u64> {
            let half = k.len() as isize / 2;
            let mut out = Vec::new();
            for y in 0..src.height {
                let row = src.row(y);
                for x in 0..src.width as isize {
                    let taps = k.iter().zip(x - half..);
                    let sum: f64 = taps.map(|(kv, i)| kv * row[reflect(i, src.width)]).sum();
                    out.push(sum.to_bits());
                }
            }
            out
        };
        for sigma in [1.0, 2.0, 6.0, SLOW] {
            let k = gaussian_kernel(sigma);
            // Shorter than every kernel, than the longer ones, and longer
            // than all of them.
            for width in [1, 5, 31, 1031] {
                // Magnitudes far apart and both signs, so a sum taken in
                // another order rounds to other bits. The last row is all
                // negative zeros.
                let height = 4;
                let mut data: Vec<f64> = (0..width * height)
                    .map(|i| (i as f64 * 1.7).sin() * 10f64.powi((i * 7 % 13) as i32 - 6))
                    .collect();
                data[width * (height - 1)..].fill(-0.0);
                let src = Plane {
                    width,
                    height,
                    data,
                };
                // Whatever the plane held is written over.
                let mut rows = Plane {
                    width,
                    height,
                    data: vec![f64::NAN; width * height],
                };
                lowpass_rows(&src, &k, &mut rows);
                let bits: Vec<u64> = rows.data.iter().map(|v| v.to_bits()).collect();
                assert_eq!(bits, one_at_a_time(&src, &k), "sigma {sigma}, {width} wide");
                assert_eq!(bits[width * (height - 1)], (-0.0f64).to_bits());
            }
        }
    }

    /// The rows of sets the search reads stand for every row the stride
    /// takes, a row left out counted at its mirror.
    #[test]
    fn a_row_the_search_leaves_out_is_counted_at_its_mirror() {
        let nz = carriers(&xtrans_tile().pattern());
        for (side, stride) in [(1056, STRIDE), (144, STRIDE), (144, 5)] {
            let samples = Samples::of(&[], (side, side), nz.clone(), stride, 0.01);
            let counted: f64 = samples.rows.iter().map(|(_, times)| times).sum();
            assert_eq!(counted, (side / 6).div_ceil(stride) as f64, "{side}");
        }
    }

    /// The gains reach the search as they are given: red's photosites,
    /// with the larger gain, are taken to have the more noise.
    #[test]
    fn the_color_with_the_larger_gain_is_found_the_noisier() {
        let (w, h) = (96, 96);
        let pattern = CfaPattern::xtrans();
        let gains = [2.0f32, 1.0, 1.2];
        let mut seed = 7u64;
        // One light for all, whose noise the gains multiply.
        let mosaic: Vec<f32> = (0..w * h)
            .map(|i| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let noise = ((seed >> 33) as f32 / (1u64 << 31) as f32 - 0.5) * 0.05;
                let c = pattern.color_at(i / w, i % w).rgb_index().expect("rgb");
                0.3 + noise * gains[c].sqrt()
            })
            .collect();
        let taken = Taken::new(&mosaic, w, h, &pattern, Some(gains)).expect("X-Trans");
        let [red, blue] = taken.search().expect("a frame").priors[0].noise_rb;
        assert!(red > blue && blue > 1.0, "red {red}, blue {blue}");
    }

    #[test]
    fn the_search_finds_a_prior_more_probable_than_its_start() {
        let tile = xtrans_tile();
        let (w, h) = (48, 48);
        let mut m = Plane::zeros(w, h);
        let mut seed = 7u64;
        for y in 0..h {
            for x in 0..w {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let noise = ((seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 0.02;
                let c = tile.at(x as isize, y as isize);
                let base = 0.3 + 0.1 * (x as f64 * 0.3).sin() + 0.05 * c as f64;
                m.data[y * w + x] = srgb_to(base + noise);
            }
        }
        let (sx, sy, tw, th) = windows(w, h);
        assert_eq!((sx, sy, tw, th), (48, 48, 144, 144));
        let start = Prior {
            lens: 0.3,
            ..Prior::default()
        };
        let found = fit_prior(&m, &tile, start);
        let fft = Fft2::new(tw, th);
        let spec = fft.spectrum(&m, -(MARGIN as isize), -(MARGIN as isize));
        let nz = carriers(
            &tile
                .shifted(-(MARGIN as isize), -(MARGIN as isize))
                .pattern(),
        );
        let samples = Samples::of(&[spec], (tw, th), nz, STRIDE, Prior::default().f0);
        // Far more than the holds the search minimizes with it weigh.
        let gained = evidence(&samples, &found) - evidence(&samples, &start);
        assert!(gained > 0.1, "{gained}");
        assert_eq!(found.noise_rb, [1.0, 1.0]);
    }

    /// [`set_matrix`] of one set, written out.
    fn plain_matrix(
        tw: usize,
        th: usize,
        terms: &Terms,
        prior: &Prior,
        (u0, v0): (usize, usize),
        falls: &Falls,
        g: &mut [f64; 1296],
    ) -> [[f64; 36]; 2] {
        let (qw, qh) = (tw / 6, th / 6);
        let mut sl = [0.0; 36];
        let mut sc = [[0.0; 36]; 2];
        for b in 0..6 {
            for a in 0..6 {
                let i = b * 6 + a;
                let (l, c) = prior.bin_power(u0 + a * qw, v0 + b * qh, tw, th, falls[i]);
                sl[i] = l;
                sc[0][i] = c * prior.chroma[0];
                sc[1][i] = c * prior.chroma[1];
            }
        }
        g.fill(0.0);
        for (i, l) in sl.iter().enumerate() {
            g[i * 36 + i] = l + prior.noise;
        }
        // Noise that is not the same on every color: its variance is the
        // pattern `1 + (1 − g)·s − s·pg + d·pd` of the tile, which ties the
        // bins as a carrier does.
        let [wr, wb] = prior.noise_rb;
        if wr != 1.0 || wb != 1.0 {
            let (s, d) = ((wr + wb) / 2.0 - 1.0, (wr - wb) / 2.0);
            for i in 0..36 {
                g[i * 36 + i] += prior.noise * terms.red_blue * s;
            }
            for (list, weight) in terms.noise.iter().zip([-s, d]) {
                for &(at, ak) in list {
                    g[at] += ak * (prior.noise * weight);
                }
            }
        }
        // A chrominance's power at a bin reaches every pair of bins two of
        // its carriers lead to from there.
        for (powers, lists) in sc.iter().zip(&terms.powers) {
            for (s, list) in powers.iter().zip(lists) {
                for &(at, v) in list {
                    g[at] += v * s;
                }
            }
        }
        sc
    }

    /// [`cholesky_blocks`] of one set, written out.
    fn plain_cholesky(g: &mut [f64; 1296], blocks: &Blocks, least: f64) {
        const N: usize = 36;
        // A block in rows of its own, and the column being taken out of the
        // rest: the same differences in the same order as entry by entry,
        // along rows a vector unit takes.
        let mut rows = [[0.0; N]; N];
        for block in &blocks.bins {
            for (row, &i) in rows.iter_mut().zip(block) {
                for (o, &j) in row.iter_mut().zip(block) {
                    *o = g[i * N + j];
                }
            }
            let n = block.len();
            for j in 0..n {
                let d = rows[j][j].max(least).sqrt();
                rows[j][j] = d;
                let mut column = [0.0; N];
                for i in j + 1..n {
                    let v = rows[i][j] / d;
                    rows[i][j] = v;
                    column[i] = v;
                    for (o, c) in rows[i][j + 1..=i].iter_mut().zip(&column[j + 1..=i]) {
                        *o -= v * c;
                    }
                }
            }
            for (row, &i) in rows.iter().zip(block) {
                for (v, &j) in row.iter().zip(block).filter(|(_, j)| **j <= i) {
                    g[i * N + j] = *v;
                }
            }
        }
    }

    /// [`evidence_row`] a set at a time and an entry at a time: the plain
    /// arithmetic its copies are held to.
    fn plain_row(samples: &Samples, prior: &Prior, blocks: &Blocks, row: usize) -> (f64, f64, f64) {
        let (tw, th, windows) = (samples.tw, samples.th, samples.windows);
        let (v0, _) = samples.rows[row];
        let mut g = [0.0; 1296];
        let (mut q, mut d, mut n) = (0.0, 0.0, 0.0);
        let sets = samples.bins[row].chunks(36 * windows);
        for (k, (set, falls)) in sets.zip(&samples.falls[row]).enumerate() {
            let u0 = k * samples.stride;
            if u0 == 0 && v0 == 0 {
                continue;
            }
            plain_matrix(tw, th, &samples.terms, prior, (u0, v0), falls, &mut g);
            plain_cholesky(&mut g, blocks, PIVOT_LEAST);
            let mut y = set.to_vec();
            for w in 0..windows {
                for i in 0..36 {
                    for &k in blocks.before(i) {
                        let z = y[k * windows + w];
                        y[i * windows + w] -= z * g[i * 36 + k];
                    }
                    y[i * windows + w] /= g[i * 36 + i];
                }
            }
            for w in 0..windows {
                for i in 0..36 {
                    q += y[i * windows + w].norm_sqr();
                }
            }
            let logdet: f64 = (0..36).map(|i| 2.0 * g[i * 36 + i].ln()).sum();
            d += logdet * windows as f64;
            n += (36 * windows) as f64;
        }
        (q, d, n)
    }

    /// The sets side by side, in the base target's code and in the AVX2
    /// copy, give each row of the evidence the bits of a set at a time:
    /// under one noise for all colors, one for red and blue, and one for
    /// each, under a prior with a direction and one at the search's edge,
    /// on rows of one set to nine, so the last group holds every count,
    /// and with the set the evidence leaves out.
    #[test]
    fn the_sets_side_by_side_give_the_bits_of_one_at_a_time() {
        let mut copies = vec![CpuCopy::BASE];
        match CpuCopy::avx2() {
            Some(avx2) => copies.push(avx2),
            None => eprintln!("no AVX2 on this processor, its copy is not compared"),
        }
        let nz = carriers(&xtrans_tile().pattern());
        let usual = |noise_rb| Prior {
            noise_rb,
            lens: 0.6,
            ..Prior::default()
        };
        let priors = [
            usual([1.0, 1.0]),
            usual([1.7, 1.7]),
            usual([2.1, 1.4]),
            Prior {
                oriented: Some((0.4, 8.0)),
                ..usual([1.0, 1.0])
            },
            // The search's edge, where rounding loses pivots.
            Prior {
                alpha: 8.0,
                alpha_c: 8.0,
                chroma: [5.0f64.exp(); 2],
                noise: (-25.0f64).exp(),
                ..usual([16.0, 0.0625])
            },
        ];
        let mut seed = 11u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5
        };
        for (sets, stride, windows) in (1..=9).flat_map(|n| [(n, 1, 1), (n, 2, 3)]) {
            // The narrowest window with that many sets in a row.
            let (tw, th) = (6 * (sets * stride - (stride - 1)), 6 * 5);
            let specs: Vec<Vec<C64>> = (0..windows)
                .map(|_| (0..tw * th).map(|_| C64::new(next(), next())).collect())
                .collect();
            let samples = Samples::of(&specs, (tw, th), nz.clone(), stride, Prior::default().f0);
            for prior in &priors {
                let blocks = Blocks::of(&nz, prior);
                for row in 0..samples.rows.len() {
                    assert_eq!(samples.falls[row].len(), sets);
                    let bits = |(q, d, n): (f64, f64, f64)| [q, d, n].map(f64::to_bits);
                    let plain = plain_row(&samples, prior, &blocks, row);
                    assert!(plain.0.is_finite() && plain.1.is_finite(), "{plain:?}");
                    assert_eq!(plain.2 == 0.0, sets == 1 && samples.rows[row].0 == 0);
                    for &copy in &copies {
                        assert_eq!(
                            bits(evidence_row_on(copy, &samples, prior, &blocks, row)),
                            bits(plain),
                            "{copy:?}, {sets} sets by {stride}, {windows} windows, row {row}, noise {:?}",
                            prior.noise_rb
                        );
                    }
                }
            }
        }
    }

    /// The bank's factors, powers, and `log det G`, made side by side,
    /// have the bits of a set at a time, whatever the count of sets in a
    /// row leaves for its last group.
    #[test]
    fn the_factors_side_by_side_have_the_bits_of_one_at_a_time() {
        let nz = carriers(&xtrans_tile().pattern());
        let terms = Terms::of(&nz);
        for noise_rb in [[1.0, 1.0], [2.1, 1.4]] {
            let prior = Prior {
                noise_rb,
                oriented: Some((0.4, 8.0)),
                ..Prior::default()
            };
            let blocks = Blocks::of(&nz, &prior);
            let per = blocks.packed();
            let least = 0.5 * prior.noise;
            for qw in 1..=9 {
                let (tw, th, qh) = (6 * qw, 6 * 5, 5);
                let sets = (qh / 2 + 1) * qw;
                let falls = set_falls(prior.f0, (tw, th));
                let mut factors = vec![0.0; sets * per];
                let mut powers = vec![[[0.0; 36]; 2]; sets];
                let size = (tw, th);
                let sum = factor(
                    &prior,
                    &nz,
                    &blocks,
                    size,
                    &falls,
                    &mut factors,
                    &mut powers,
                );
                let mut rows = [0.0; 3];
                for set in 0..sets {
                    let (u0, v0) = (set % qw, set / qw);
                    let mut g = [0.0; 1296];
                    let sc = plain_matrix(tw, th, &terms, &prior, (u0, v0), &falls[set], &mut g);
                    plain_cholesky(&mut g, &blocks, least);
                    let bits = |v: &[B]| v.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
                    for kind in 0..2 {
                        let plain = sc[kind].map(|v| v as B);
                        assert_eq!(
                            bits(&powers[set][kind]),
                            bits(&plain),
                            "{qw} sets, set {set}"
                        );
                    }
                    let mut plain: Vec<B> = Vec::new();
                    for block in &blocks.bins {
                        for (place, i) in block.iter().enumerate() {
                            plain.extend(block[..=place].iter().map(|j| g[i * 36 + j] as B));
                        }
                    }
                    let made = &factors[set * per..][..per];
                    assert_eq!(bits(made), bits(&plain), "{qw} sets, set {set}");
                    rows[v0] += (0..36).map(|i| 2.0 * g[i * 36 + i].ln()).sum::<f64>();
                }
                // Rows 1 and 2 stand for their mirrors as well.
                let plain = [rows[0], 2.0 * rows[1], 2.0 * rows[2]].iter().sum::<f64>();
                assert_eq!(
                    sum.to_bits(),
                    (plain / (tw * th) as f64).to_bits(),
                    "{qw} sets"
                );
            }
        }
    }

    /// A smooth colored picture with luminance detail, and its mosaic.
    fn scene(w: usize, h: usize, pattern: &CfaPattern) -> (Vec<[f32; 3]>, Vec<f32>) {
        let mut rgb = Vec::with_capacity(w * h);
        let mut mosaic = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32, y as f32);
                let lum = 0.35 + 0.15 * (fx * 0.45).sin() * (fy * 0.2).cos();
                let px = [
                    lum * (1.0 + 0.25 * (fy * 0.05).sin()),
                    lum,
                    lum * (1.0 + 0.25 * (fx * 0.06).cos()),
                ];
                let c = pattern.color_at(y, x).rgb_index().expect("rgb");
                mosaic.push(px[c]);
                rgb.push(px);
            }
        }
        (rgb, mosaic)
    }

    fn error(out: &[f32], truth: &[[f32; 3]], w: usize, h: usize, border: usize) -> f64 {
        let mut sum = 0.0;
        let mut n = 0.0;
        for y in border..h - border {
            for x in border..w - border {
                for c in 0..3 {
                    let d = f64::from(out[(y * w + x) * 3 + c] - truth[y * w + x][c]);
                    sum += d * d;
                    n += 1.0;
                }
            }
        }
        sum / n
    }

    #[test]
    fn it_keeps_the_photosites_and_beats_bilinear_on_a_colored_picture() {
        let (w, h) = (54, 50);
        let pattern = CfaPattern::xtrans().shifted(2, 1);
        let (truth, mosaic) = scene(w, h, &pattern);
        let out = demosaic_mimizan(&mosaic, w, h, &pattern, None).expect("mimizan");
        let tile = Tile::of(&pattern).expect("tile");
        let (fx, fy, fw, fh) = frame(&tile, w, h).expect("frame");
        // Inside the frame, each photosite's own channel is its sample.
        for y in fy..fy + fh {
            for x in fx..fx + fw {
                let c = tile.at(x as isize, y as isize);
                let d = (out[(y * w + x) * 3 + c] - mosaic[y * w + x]).abs();
                assert!(d < 1e-5, "({x}, {y}): {d}");
            }
        }
        let bilinear = super::super::demosaic_bilinear(&mosaic, w, h, &pattern);
        let (ours, theirs) = (
            error(&out, &truth, w, h, 8),
            error(&bilinear, &truth, w, h, 8),
        );
        assert!(
            ours < 0.5 * theirs,
            "mimizan {ours:e} against bilinear {theirs:e}"
        );
    }

    /// A frame of two windows one under the other: the rows each window
    /// gives are held to the same rows of the picture.
    #[test]
    fn the_lower_window_is_its_own_part_of_the_picture() {
        let (w, h) = (42, TILE + 60);
        let pattern = CfaPattern::xtrans();
        let (truth, mosaic) = scene(w, h, &pattern);
        let out = demosaic_mimizan(&mosaic, w, h, &pattern, None).expect("mimizan");
        let bilinear = super::super::demosaic_bilinear(&mosaic, w, h, &pattern);
        for rows in [0..TILE, TILE..h] {
            let part = |rgb: &[f32]| {
                let rgb = &rgb[rows.start * w * 3..rows.end * w * 3];
                error(rgb, &truth[rows.start * w..], w, rows.len(), 8)
            };
            let (ours, theirs) = (part(&out), part(&bilinear));
            assert!(
                ours < 0.5 * theirs,
                "{rows:?}: mimizan {ours:e} against bilinear {theirs:e}"
            );
        }
    }

    #[test]
    fn a_flat_grey_stays_flat() {
        let (w, h) = (40, 40);
        let pattern = CfaPattern::xtrans();
        let mosaic = vec![0.25f32; w * h];
        let out = demosaic_mimizan(&mosaic, w, h, &pattern, Some([1.8, 1.0, 1.4])).expect("flat");
        assert!(
            out.iter().all(|v| (v - 0.25).abs() < 1e-4),
            "{:?}",
            &out[..9]
        );
    }

    /// A sample that is not a number spoils nothing: the frame comes out
    /// finite, as it does with that sample dark, or the brightest for one
    /// past every number.
    #[test]
    fn samples_that_are_not_numbers_are_taken_as_dark_or_bright() {
        let (w, h) = (48, 42);
        let pattern = CfaPattern::xtrans();
        let (_, mut mosaic) = scene(w, h, &pattern);
        // Past white, so the brightest is not white itself.
        mosaic[8 * w + 9] = 1.3;
        let gains = Some([1.9, 1.0, 1.5]);
        let brightest = mosaic[8 * w + 9];
        let (mut bad, mut cleaned) = (mosaic.clone(), mosaic);
        for (at, v, as_) in [
            (20 * w + 20, f32::NAN, 0.0),
            (21 * w + 22, f32::INFINITY, brightest),
            (22 * w + 19, f32::NEG_INFINITY, 0.0),
        ] {
            bad[at] = v;
            cleaned[at] = as_;
        }
        let out = demosaic_mimizan(&bad, w, h, &pattern, gains).expect("bad");
        assert!(out.iter().all(|v| v.is_finite()));
        let expected = demosaic_mimizan(&cleaned, w, h, &pattern, gains).expect("cleaned");
        assert_eq!(out, expected);
    }

    /// Asked after the search, before each of the bank's priors, and
    /// before and after the second step, it stops at the first yes and
    /// asks no more; run through, it is the
    /// whole demosaic to the bit.
    #[test]
    fn it_gives_way_between_the_bank_s_priors() {
        let (w, h) = (48, 42);
        let pattern = CfaPattern::xtrans();
        let (_, mosaic) = scene(w, h, &pattern);
        let gains = Some([1.9, 1.0, 1.5]);
        let until = |stop_at: usize| {
            let asks = std::cell::Cell::new(0);
            let out = demosaic_mimizan_until(&mosaic, w, h, &pattern, gains, &|| {
                asks.set(asks.get() + 1);
                asks.get() == stop_at
            })
            .expect("mimizan");
            (out, asks.get())
        };
        for at in [1, 5, 23, 24] {
            assert_eq!(until(at), (None, at));
        }
        let (out, asks) = until(usize::MAX);
        assert_eq!(asks, bank(Prior::default()).len() + 3);
        let whole = demosaic_mimizan(&mosaic, w, h, &pattern, gains).expect("whole");
        assert_eq!(out, Some(whole));
    }

    /// What a prior leaves in the bank's buffers does not reach the next:
    /// filled with NaN between the priors, or asked for anew for each,
    /// they give the bank's result to the bit.
    #[test]
    fn a_prior_reads_nothing_the_one_before_left() {
        let tile = xtrans_tile();
        let priors: Vec<Prior> = bank(Prior::default()).into_iter().step_by(7).collect();
        assert_eq!(priors.len(), 3);
        let sel = Selection::default();
        // An odd number of windows, whose last goes back without a second,
        // and an even one, each with a last window cut by the frame. One
        // window alone never writes the second's room.
        for (w, h, count) in [(2 * TILE + 34, 42, 3), (42, TILE + 34, 2), (44, 38, 1)] {
            let m = Plane {
                width: w,
                height: h,
                data: (0..w * h)
                    .map(|i| 0.4 + 0.2 * (i as f64 * 0.7).sin() + (i % 13) as f64 * 0.01)
                    .collect(),
            };
            let win = Windows::of(&m);
            assert_eq!(win.each.len(), count);
            let bits = |planes: Option<(Plane, Plane)>| -> Vec<u64> {
                let (c1, c2) = planes.expect("never told to give way");
                c1.data
                    .iter()
                    .chain(&c2.data)
                    .map(|v| v.to_bits())
                    .collect()
            };
            let kept = bits(separate_bank(&m, &tile, &priors, &sel, &|| false));
            let fresh = weighed(&m, &tile, &priors, &sel, &win, |held| {
                *held = Hypothesis::room(&win, w, h, true);
                false
            });
            assert!(
                kept == bits(fresh),
                "{count} windows, buffers asked for anew"
            );
            let fouled = weighed(&m, &tile, &priors, &sel, &win, |held| {
                let nan = CB::new(B::NAN, B::NAN);
                let [e, rows] = held.energy.as_mut().expect("energy");
                for plane in [&mut held.c1, &mut held.c2, e, rows] {
                    plane.data.fill(f64::NAN);
                }
                for solved in &mut held.solved {
                    solved.fill((nan, nan, nan));
                }
                held.z.fill(nan);
                held.cols.fill(nan);
                false
            });
            assert!(kept == bits(fouled), "{count} windows, buffers of NaN");
            assert!(kept.iter().all(|v| f64::from_bits(*v).is_finite()));
        }
    }

    #[test]
    fn it_refuses_a_bayer_pattern_and_a_short_buffer() {
        let samples = vec![0.5f32; 48 * 48];
        assert!(demosaic_mimizan(&samples, 48, 48, &CfaPattern::rggb(), None).is_err());
        assert!(demosaic_mimizan(&samples[1..], 48, 48, &CfaPattern::xtrans(), None).is_err());
    }

    /// The engine's demosaic runs it as a method, and hands it the
    /// balance: with gains it is what this file gives with them.
    #[test]
    fn the_engine_s_demosaic_runs_it_with_the_gains() {
        use super::super::{DemosaicMethod, demosaic_cfa_balanced, dual::DualContrast};
        let (w, h) = (48, 42);
        let pattern = CfaPattern::xtrans().shifted(1, 4);
        let (_, mosaic) = scene(w, h, &pattern);
        let gains = [1.9, 1.0, 1.5];
        let (out, stats) = demosaic_cfa_balanced(
            &mosaic,
            w,
            h,
            &pattern,
            DemosaicMethod::Mimizan,
            DualContrast::Auto,
            Some(gains),
        )
        .expect("the method");
        assert!(stats.is_none());
        let direct = demosaic_mimizan(&mosaic, w, h, &pattern, Some(gains)).expect("direct");
        assert_eq!(out, direct);
        assert!(
            super::super::demosaic_cfa(&mosaic, w, h, &CfaPattern::rggb(), DemosaicMethod::Mimizan)
                .is_err()
        );
    }

    #[test]
    fn the_edges_are_bilinear_outside_the_frame_alone() {
        let mut left_out = [false; 4];
        for (dx, dy, w, h) in [
            (0, 0, 48, 42),
            (1, 0, 54, 50),
            (2, 3, 61, 97),
            (5, 4, 98, 40),
        ] {
            let pattern = CfaPattern::xtrans().shifted(dx, dy);
            let samples: Vec<f32> = (0..w * h).map(|i| (i * 31 % 101) as f32 / 100.0).collect();
            let taken = Taken::new(&samples, w, h, &pattern, None).expect("X-Trans");
            let (fx, fy, fw, fh) = taken.frame().expect("a frame");
            for (seen, out) in left_out
                .iter_mut()
                .zip([fx > 0, fy > 0, fx + fw < w, fy + fh < h])
            {
                *seen |= out;
            }
            let whole = super::super::demosaic_bilinear(&samples, w, h, &pattern);
            for (i, (got, whole)) in taken.edges().chunks(3).zip(whole.chunks(3)).enumerate() {
                let (x, y) = (i % w, i / w);
                let inside = (fx..fx + fw).contains(&x) && (fy..fy + fh).contains(&y);
                let want = if inside { &[0.0; 3][..] } else { whole };
                assert_eq!(got, want, "({x}, {y}) of {w}x{h}");
            }
        }
        assert_eq!(left_out, [true; 4], "a side never left out");
    }

    #[test]
    fn a_frame_too_small_to_separate_is_bilinear() {
        let pattern = CfaPattern::xtrans();
        let samples: Vec<f32> = (0..18 * 18).map(|i| (i % 7) as f32 / 10.0).collect();
        let out = demosaic_mimizan(&samples, 18, 18, &pattern, None).expect("small");
        assert_eq!(
            out,
            super::super::demosaic_bilinear(&samples, 18, 18, &pattern)
        );
    }

    /// Nothing under black and nothing over the brightest sample.
    #[test]
    fn the_result_is_held_between_black_and_the_brightest_sample() {
        let (w, h) = (48, 42);
        let mut samples = vec![0.5f32; w * h];
        samples[7] = 1.3;
        let pattern = CfaPattern::xtrans();
        let taken = Taken::new(&samples, w, h, &pattern, None).expect("X-Trans");
        let mut out = [-0.1, 0.0, 0.7, 1.2, 1.4];
        taken.clamp(&mut out);
        assert_eq!(out, [0.0, 0.0, 0.7, 1.2, 1.3]);
    }

    /// A color made darker between its photosites by a share of the gain
    /// is lifted back by that share, and its photosites stay.
    #[test]
    fn the_means_in_light_are_lifted_by_what_they_lack() {
        let tile = xtrans_tile();
        let (w, h) = (4 * BLOCK, 2 * BLOCK);
        let own = |c: usize, i: usize| tile.at((i % w) as isize, (i / w) as isize) == c;
        // The first block is the brightest, so it counts as burnt. In the
        // others the tiles are 0.01 above and below 0.2 in turn, as many
        // of each in a block.
        let light = |i: usize| {
            if i % w < BLOCK && i / w < BLOCK {
                0.5
            } else {
                0.2
            }
        };
        let site = |i: usize| match light(i) {
            v if v > 0.2 => v,
            v if (i % w / 6 + i / w / 6) % 2 == 0 => v + 0.01,
            v => v - 0.01,
        };
        let plane = |at: &dyn Fn(usize) -> f64| Plane {
            width: w,
            height: h,
            data: (0..w * h).map(at).collect(),
        };
        let m = plane(&site);
        // Under the scatter the photosites have, 0.01²/0.2.
        let lacks = 0.4 * 0.01 * 0.01 / 0.2;
        let mut rgb = Rgb([R, G, B].map(|c| {
            plane(&|i| match own(c, i) {
                true => site(i),
                false => light(i) - lacks * gain(light(i)),
            })
        }));
        let found = hold_means(&mut rgb, &m, &tile);
        for (c, plane) in rgb.0.iter().enumerate() {
            assert!((found[c] / lacks - 1.0).abs() < 0.01, "{c}: {}", found[c]);
            for (i, v) in plane.data.iter().enumerate() {
                let want = if own(c, i) { site(i) } else { light(i) };
                assert!((v - want).abs() < 1e-6, "{c} at {i}: {v} for {want}");
            }
        }
    }

    #[test]
    fn the_means_in_light_are_lifted_only_up_to_what_the_photosites_scatter() {
        // A flat frame: the photosites have no scatter, so nothing is
        // lifted whatever the blocks say.
        let tile = xtrans_tile();
        let (w, h) = (96, 96);
        let m = Plane {
            width: w,
            height: h,
            data: vec![0.2; w * h],
        };
        let mut rgb = Rgb([m.map(|v| v * 0.9), m.clone(), m.map(|v| v * 0.95)]);
        let found = hold_means(&mut rgb, &m, &tile);
        assert_eq!(found, [0.0; 3]);
        assert!(rgb.0[0].data.iter().all(|v| (v - 0.18).abs() < 1e-12));
    }
}
