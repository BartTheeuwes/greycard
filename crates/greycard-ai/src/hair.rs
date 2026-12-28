//! Hair in a matte of BiRefNet's.
//!
//! The model draws on 1024 cells, whatever the picture's size. The edge of
//! something solid comes out clean at that, a filter over it only blurs it,
//! and it is left as it is. Hair and fur are finer than a cell: there the
//! matte is a wide band of blots, undecided all over. In such a band, and
//! nowhere else ([`undecided`]), the picture draws the mask:
//!
//! - The matte held to the picture's color edges ([`refine_color`]), which
//!   puts the blots back on the strands they stand for.
//! - Then, where the subject and what is behind it differ in color, how much
//!   of each pixel is the subject: how far its color lies along the way from
//!   the background's to the subject's ([`Sides::cover`]). The two are the
//!   means of what the matte is sure of near by. This is what gives a hair
//!   the contrast it has in the picture.
//! - The matte still says how much there is of the subject in a place, and
//!   the color only where in it: where the two do not agree on the first,
//!   the color is not heeded ([`AGREED`]). A dark chin before a dark wood is
//!   not the color of the fur over it, and stays the matte's.
//!
//! Where the ideas are from: a pixel's share of the subject as its place
//! between two colors known near by is Ruzon and Tomasi's (Alpha Estimation
//! in Natural Images, CVPR 2000), with the spread of each color counted as
//! in Chuang et al. (A Bayesian Approach to Digital Matting, CVPR 2001); the
//! filter is He, Sun and Tang's. No code of theirs is here.

use greycard_core::guided::box_means;
use rayon::prelude::*;

use crate::image::{Mask, Rgb8};
use crate::refine::{oklab, refine_color};

/// The making's number, for the masks kept on disk: one more makes them
/// again.
pub const VERSION: u32 = 1;

/// The longer side the lengths below are measured at: two pixels a cell of
/// the model's.
const MEASURED_AT: f32 = 2048.0;

/// What the matte is undecided on, and the window its share is taken in.
/// The edge of something solid is two or three pixels of it across a window
/// of seventeen, and hair most of the window.
const UNDECIDED: (f32, f32) = (0.1, 0.9);
const WINDOW: f32 = 8.0;
const WIDE: (f32, f32) = (0.15, 0.5);

/// [`refine_color`]'s window and regularizer.
const FILTER: (f32, f32) = (6.0, 9e-4);

/// What the matte is sure is the background, and is the subject.
const SURE: (f32, f32) = (0.04, 0.96);

/// How far off the two colors are taken from: the nearer where it holds
/// enough of both, of the least share of the window to the whole of it.
const NEAR_BY: [f32; 2] = [24.0, 48.0];
const ENOUGH: (f32, f32) = (0.01, 0.05);

/// How far apart the two colors are, in their own spread, for the first
/// word of them and for the last.
const APART: (f32, f32) = (1.5, 4.0);

/// What a color varies by with nothing in it but noise, in Oklab squared.
const NOISE: [f32; 3] = [4e-4, 1.5e-4, 1.5e-4];

/// How much the two may differ on how much of the subject there is in a
/// [`WINDOW`]: heeded in full to the first, and not at all from the second.
const AGREED: (f32, f32) = (0.1, 0.3);

/// The side of the cells the two colors are summed over.
const CELL: usize = 4;

fn ramp(v: f32, (from, to): (f32, f32)) -> f32 {
    ((v - from) / (to - from)).clamp(0.0, 1.0)
}

/// `matte`, of `picture` and at its size, with its hair drawn from the
/// picture. A matte with none is given back as it is.
pub fn drawn(matte: Mask, picture: &Rgb8) -> Mask {
    let (w, h) = (matte.width, matte.height);
    assert_eq!((w, h), (picture.width, picture.height), "one size");
    let unit = w.max(h) as f32 / MEASURED_AT;
    let radius = |r: f32| ((r * unit).round() as usize).max(2);
    let hair = undecided(&matte, radius(WINDOW));
    if hair.iter().all(|v| *v == 0.0) {
        return matte;
    }
    let filtered = refine_color(&matte, picture, radius(FILTER.0), FILTER.1).data;
    let lab = oklab(picture);
    let sides = NEAR_BY.map(|r| Sides::of(&matte, &lab, r * unit));
    // How much of a pixel is the subject by its color, and how far that is
    // to be heeded.
    let by_color: Vec<[f32; 2]> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            if hair[i] == 0.0 {
                return [matte.data[i], 0.0];
            }
            let (mut cover, mut heed) = (0.0, 0.0);
            for sides in &sides {
                let (c, k) = sides.cover(lab[i], (i % w, i / w));
                cover += (1.0 - heed) * k * c;
                heed += (1.0 - heed) * k;
            }
            if heed > 0.0 {
                [cover / heed, heed]
            } else {
                [matte.data[i], 0.0]
            }
        })
        .collect();
    let off = box_means(
        |i| [by_color[i][0] - matte.data[i]],
        w,
        h,
        radius(WINDOW),
        |_, [v]| v.abs(),
    );
    let data = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let ([cover, heed], held) = (by_color[i], matte.data[i]);
            let heed = heed * (1.0 - ramp(off[i], AGREED));
            let made = held + (filtered[i] - held) * hair[i];
            (made + (cover - made) * hair[i] * heed).clamp(0.0, 1.0)
        })
        .collect();
    Mask::new(w, h, data)
}

/// How far each pixel is in hair, 0 to 1: how much of what is about it the
/// matte is undecided on.
fn undecided(matte: &Mask, radius: usize) -> Vec<f32> {
    let (low, high) = UNDECIDED;
    box_means(
        |i| [f32::from(matte.data[i] > low && matte.data[i] < high)],
        matte.width,
        matte.height,
        radius,
        |_, [share]| ramp(share, WIDE),
    )
}

/// The subject's color and the background's about each cell: how much of
/// the window is surely each, and its color and that color's square, all
/// means over the window.
struct Sides {
    cw: usize,
    ch: usize,
    cells: Vec<[f32; 14]>,
}

impl Sides {
    fn of(matte: &Mask, lab: &[[f32; 3]], reach: f32) -> Self {
        let (w, h) = (matte.width, matte.height);
        let (cw, ch) = (w.div_ceil(CELL), h.div_ceil(CELL));
        let sums: Vec<[f32; 14]> = (0..cw * ch)
            .into_par_iter()
            .map(|c| {
                let mut sum = [0.0f32; 14];
                let (x, y) = (c % cw * CELL, c / cw * CELL);
                for y in y..(y + CELL).min(h) {
                    for i in y * w + x..y * w + (x + CELL).min(w) {
                        let at = match matte.data[i] {
                            v if v > SURE.1 => 0,
                            v if v < SURE.0 => 7,
                            _ => continue,
                        };
                        sum[at] += 1.0;
                        for k in 0..3 {
                            sum[at + 1 + k] += lab[i][k];
                            sum[at + 4 + k] += lab[i][k] * lab[i][k];
                        }
                    }
                }
                sum.map(|v| v / (CELL * CELL) as f32)
            })
            .collect();
        let r = ((reach / CELL as f32).round() as usize).max(1);
        let cells = box_means(|c| sums[c], cw, ch, r, |_, v| v);
        Self { cw, ch, cells }
    }

    /// How much of a pixel of this color is the subject, and how far that
    /// is to be heeded: as far as the two colors are told apart, and there
    /// is enough of both to know them by.
    fn cover(&self, color: [f32; 3], (x, y): (usize, usize)) -> (f32, f32) {
        let of = self.at(x, y);
        let (subject, behind) = (of[0], of[7]);
        let enough = ramp(subject.min(behind), ENOUGH);
        if enough == 0.0 {
            return (0.0, 0.0);
        }
        let (mut along, mut apart) = (0.0, 0.0);
        for k in 0..3 {
            let (s, b) = (of[1 + k] / subject, of[8 + k] / behind);
            let spread = (of[4 + k] / subject - s * s).max(0.0);
            let spread = 0.5 * (spread + (of[11 + k] / behind - b * b).max(0.0)) + NOISE[k];
            along += (color[k] - b) * (s - b) / spread;
            apart += (s - b) * (s - b) / spread;
        }
        let heed = ramp(apart.sqrt(), APART) * enough;
        ((along / apart.max(1e-6)).clamp(0.0, 1.0), heed)
    }

    /// The cells' means between their middles.
    fn at(&self, x: usize, y: usize) -> [f32; 14] {
        let along = |v: usize, n: usize| {
            let at = ((v as f32 + 0.5) / CELL as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            let from = at as usize;
            (from, (from + 1).min(n - 1), at - from as f32)
        };
        let ((x0, x1, tx), (y0, y1, ty)) = (along(x, self.cw), along(y, self.ch));
        let cell = |x: usize, y: usize| &self.cells[y * self.cw + x];
        let (a, b, c, d) = (cell(x0, y0), cell(x1, y0), cell(x0, y1), cell(x1, y1));
        std::array::from_fn(|k| {
            let (top, foot) = (a[k] + (b[k] - a[k]) * tx, c[k] + (d[k] - c[k]) * tx);
            top + (foot - top) * ty
        })
    }
}

#[cfg(test)]
mod tests;
