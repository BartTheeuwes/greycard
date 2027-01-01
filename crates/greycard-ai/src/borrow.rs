//! Fine detail for a fill made small, borrowed from the picture round
//! it. LaMa's fill of a deep hole is taken back up from a smaller
//! scale and comes back without the detail finer than that scale: over
//! grass, water, or stone it is a blur. Here the fill keeps its own
//! coarse colors and takes what is finer from the window's known
//! pixels: patch by patch, from the hole's edge in, the known patch
//! whose coarse colors are most like the fill's there and whose detail
//! goes on best from what is laid already, its detail alone added
//! under a soft window. It is an image quilting (Efros and Freeman,
//! 2001) of the detail alone.
//!
//! Detail is borrowed only from texture. A patch crossed by thin lines
//! (a joint in paving, a branch on snow) would scatter pieces of them
//! over the fill, so it is not taken from; nor are the pixels along an
//! edge (a brick's side, a beam's), where what is finer than the coarse
//! colors is the edge's own outline. And each patch laid is trusted
//! less where the colors under it differ, where the fill has structure
//! the source has not, or where the source is much finer than the
//! picture by the hole, as beside a blurred foreground. The caller puts
//! the frame's grain where the trust ends.
//!
//! The generative remove's fill is soft too, but what it draws is of the
//! place: it keeps its own detail, and only the strength it lacks beside
//! the source's is borrowed ([`Own`]).
//!
//! And nothing is borrowed where the picture round the hole is smooth
//! but for its noise: snow, a clear sky, a plain wall, a background out
//! of focus. The least mark shows there, and the grain is enough.

use crate::image::Rgbf;
use crate::runtime::{Error, Result};
use rayon::prelude::*;

/// A patch's side, and how far apart they are laid, in pixels.
const PATCH: usize = 64;
const STEP: usize = 32;

/// How far apart the patches that may be taken from start.
const STRIDE: usize = 8;

/// How many of them are tried for each patch laid, and in all: past
/// 4,000 patches laid, a hole of 4 megapixels, each has fewer, so the
/// time goes no faster than the hole.
const TRIES: usize = 1500;
const TRIES_IN_ALL: usize = 6_000_000;

/// A patch is texture when the liveliest of its cells, [`CELLS`] a
/// side, holds under [`UNEVEN`] times the middle one's detail, and the
/// liveliest twentieth of its pixels under [`SPARSE`] of all of it.
/// That twentieth holds about 0.3 in grass and 0.31 in water, up to
/// 0.42, and 0.54 to 0.66 in paving where a joint crosses it.
const CELLS: usize = 4;
const UNEVEN: f64 = 5.0;
const SPARSE: f32 = 0.4;

/// How a laid patch's trust falls, whole at the first and none at the
/// second: by the coarse colors' difference, by how much rougher the
/// fill's coarse picture is than the source's (both encoded), and by
/// how many times the detail's power is that of the picture near by.
const COLORS: (f32, f32) = (0.05, 0.10);
const ROUGHER: (f32, f32) = (0.03, 0.08);
const FINER: (f32, f32) = (2.0, 4.0);

/// How a source's pixel is taken less along an edge, whole at the first
/// and none at the second: the outline a step of its coarse colors'
/// slope leaves in the detail, over the patch's own detail.
const OUTLINE: (f32, f32) = (0.75, 1.5);

/// How lively the picture round the hole is, by its detail's power over
/// the noise's: smooth to the first, texture from the second. Under a
/// noisy sky it reads 1.
const LIVELY: (f32, f32) = (1.4, 2.2);

/// How strong a patch's coarser shapes are for its detail
/// ([`coarser`]): under the first it has none and is grain, which may be
/// [`GRAIN`] times the frame's in power, as a vignette's correction
/// leaves it in the corners. Past the second it is texture.
const COARSER: (f32, f32) = (0.4, 1.0);
const GRAIN: f32 = 8.0;

/// The least a picture's noise is taken to be, encoded: one level of
/// eight bits. A blur's or a denoise's leftovers are no texture.
const QUIET: f32 = 1.0 / 255.0;

/// What share of the surround has to be texture before any detail is
/// borrowed at a place, and before all of it is: of the surround near
/// it, and near its colors by [`ALIKE`], encoded.
const TEXTURED: (f32, f32) = (0.3, 0.7);
const ALIKE: f32 = 0.05;

/// How many patches beside the hole that is read from, at the most.
const ROUND: usize = 4096;

/// The nearest known patches the picture's own detail is read from.
const NEAR: usize = 48;

/// How many patches are looked at to be taken from, at the most, spread
/// evenly over the window's known ones: ten times and more what is tried
/// for one patch laid. A window of 2 megapixels has about as many.
const POOL: usize = 20_000;

/// The steps a patch's coarse colors, and its detail, are compared at;
/// both go into [`STRIDE`], so a source's samples lie on one grid.
const COARSE: usize = STRIDE;
const FINE: usize = 4;

/// What becomes of the detail a fill has of its own, by who made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    /// What is borrowed takes its place: LaMa's, which is a blur.
    Dropped,
    /// It stays, and what is borrowed makes up the strength it is short
    /// of the source's: the remove's, which draws leaves and folds that
    /// are only too soft.
    Kept,
}

impl Own {
    /// The blur what is finer than is borrowed, for a fill made `factor`
    /// times smaller. The remove's is soft in coarser shapes than its
    /// scale alone would leave it, half as strong as the picture's at
    /// ten pixels across when made at half size; as its own stays, the
    /// blur can be wide enough to make those up too.
    fn radius(self, factor: f32) -> usize {
        let by = match self {
            Own::Dropped => 0.75,
            Own::Kept => 1.5,
        };
        (factor * by).round().clamp(2.0, 8.0) as usize
    }
}

/// A known patch: its corner, and its detail's mean power.
type Known = (usize, usize, f32);

/// `fill`, a window whose `hole` (nonzero is in it) was made up
/// `factor` times smaller, with detail borrowed from outside the hole,
/// how far each pixel's is to be taken, 0 to 1, and how much of the
/// frame's grain, put under the fill by the caller, is to stay with it,
/// 0 to 1: what is borrowed brings the grain of where it is from, so
/// none where it is whole, and nothing at all for [`Own::Dropped`],
/// where it always is. The same for the same `seed`. `noise` gives the variance of the picture's noise at a
/// color, both as `fill` is encoded: where the surround is smooth but
/// for it, nothing is to be taken, exactly. The picture outside the hole
/// is as it was. `stop` is asked before each patch laid: a yes ends it
/// in [`Error::Stopped`].
pub fn borrowed(
    fill: &Rgbf,
    hole: &[f32],
    factor: f32,
    own: Own,
    seed: u64,
    noise: &(dyn Fn([f32; 3]) -> f32 + Sync),
    stop: &dyn Fn() -> bool,
) -> Result<(Rgbf, Vec<f32>, Vec<f32>)> {
    let (w, h) = (fill.width, fill.height);
    let none = || Ok((fill.clone(), vec![0.0; w * h], Vec::new()));
    if w < PATCH || h < PATCH || hole.len() != w * h {
        return none();
    }
    let radius = own.radius(factor);
    let low = blurred(fill, radius);
    let mut detail: Vec<f32> = fill.data.par_iter().zip(&low).map(|(a, b)| a - b).collect();
    let holes = Blocks::of(w, h, |i| f32::from(u8::from(hole[i] > 0.0)));
    let powers = Blocks::of(w, h, |i| power(&detail, i));
    let known: Vec<Known> = (0..=h - PATCH)
        .step_by(STRIDE)
        .flat_map(|y| (0..=w - PATCH).step_by(STRIDE).map(move |x| (x, y)))
        .filter(|&(x, y)| holes.sum(x, y, PATCH) < 0.5)
        .map(|(x, y)| {
            let mean = powers.sum(x, y, PATCH) / (PATCH * PATCH) as f64;
            (x, y, mean as f32)
        })
        .collect();
    // The nearest known patches to any in the hole lie beside it.
    let beside: Vec<Known> = known
        .iter()
        .copied()
        .filter(|&(x, y, _)| {
            let (x0, y0) = (x.saturating_sub(PATCH), y.saturating_sub(PATCH));
            let (x1, y1) = ((x + 2 * PATCH).min(w), (y + 2 * PATCH).min(h));
            holes.over(x0, y0, x1, y1) > 0.5
        })
        .collect();
    let near = if beside.len() < NEAR {
        known.clone()
    } else {
        beside
    };
    let round = Round::of(&near, &powers, (&low, radius), w, noise);
    if round.is_smooth() {
        return none();
    }
    let looked = known.len().min(POOL);
    // Each with the detail of its middle cell, the texture's own.
    let texture: Vec<(Known, f32)> = (0..looked)
        .into_par_iter()
        .map(|i| known[i * known.len() / looked])
        .filter_map(|k| Some((k, texture(&powers, &detail, (k.0, k.1), w)?)))
        .collect();
    if texture.is_empty() {
        return none();
    }
    let (coarse, coarse_w) = every(&low, w, h, COARSE, COARSE / 2);
    let (fine, fine_w) = every(&detail, w, h, FINE, 0);

    // The patches to lay, those with the least hole in them first,
    // which goes from the picture inward.
    let starts = |n: usize| (0..n - PATCH).step_by(STEP).chain([n - PATCH]);
    let mut places: Vec<(usize, usize, usize)> = starts(h)
        .flat_map(|y| starts(w).map(move |x| (x, y)))
        .map(|(x, y)| {
            let row = |j: usize| (y + j) * w + x..(y + j) * w + x + PATCH;
            let holed = (0..PATCH)
                .map(|j| hole[row(j)].iter().filter(|v| **v > 0.0).count())
                .sum();
            (x, y, holed)
        })
        .filter(|p| p.2 > 0)
        .collect();
    places.sort_by_key(|p| p.2);
    let tried = (TRIES_IN_ALL / places.len().max(1)).clamp(1, TRIES);
    let locals: Vec<(f32, f32)> = places
        .par_iter()
        .map(
            |&(x, y, _)| match round.textured((x, y), colors(&low, w, (x, y))) {
                0.0 => (0.0, 0.0),
                t => (t, near_power(&near, (x, y))),
            },
        )
        .collect();

    let ease: Vec<f32> = (0..PATCH)
        .map(|i| {
            (std::f32::consts::PI * (i as f32 + 0.5) / PATCH as f32)
                .sin()
                .powi(2)
        })
        .collect();
    // A step in the coarse colors leaves half its height in the detail,
    // and slopes by its height over the blur's width.
    let step = {
        let side = (2 * radius + 1) as f32;
        let sigma = ((side * side - 1.0) / 4.0).sqrt();
        (std::f32::consts::PI / 2.0).sqrt() * sigma
    };
    let mut laid: Vec<bool> = hole.iter().map(|&v| v <= 0.0).collect();
    for (d, l) in detail.as_chunks_mut::<3>().0.iter_mut().zip(&laid) {
        if !l {
            *d = [0.0; 3];
        }
    }
    // Under the hole `detail` is the weighted sum of what is laid. The
    // weights' squares: laid patches' detail is unlike, so their blend
    // is brought back to one patch's strength by the root of it.
    let mut squares = vec![0.0f32; w * h];
    let strength = |s: f32| if s > 0.0 { 1.0 / s.sqrt() } else { 1.0 };
    // The trust, the weight it is of, and the weight with no edges.
    let mut shares = vec![[0.0f32; 3]; w * h];
    // The sources' power, to which the fill's own detail is made up.
    let mut wanted = vec![0.0f32; if own == Own::Kept { w * h } else { 0 }];
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    for ((x, y, _), (textured, local)) in places.into_iter().zip(locals) {
        if stop() {
            return Err(Error::Stopped);
        }
        // In a smooth place nothing is laid, and what its neighbors lay
        // fades out over it.
        if textured == 0.0 {
            for j in 0..PATCH {
                for i in 0..PATCH {
                    let a = (y + j) * w + x + i;
                    let plain = ease[i] * ease[j] + 1e-4;
                    shares[a][1] += plain;
                    shares[a][2] += plain;
                }
            }
            continue;
        }
        let tries: Vec<(Known, f32)> = (0..tried)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                texture[(state % texture.len() as u64) as usize]
            })
            .collect();
        let colors: Vec<f32> = samples((x, y), w)
            .flat_map(|i| [low[i * 3], low[i * 3 + 1], low[i * 3 + 2]])
            .collect();
        let apart = |(sx, sy): (usize, usize)| {
            let side = PATCH / COARSE * 3;
            let off: f32 = (0..PATCH / COARSE)
                .map(|j| {
                    let from = ((sy / COARSE + j) * coarse_w + sx / COARSE) * 3;
                    let a = &colors[j * side..(j + 1) * side];
                    let b = &coarse[from..from + side];
                    a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>()
                })
                .sum();
            off / colors.len() as f32
        };
        // What is laid already, on the fine grid.
        let mut under: Vec<(usize, [f32; 3])> = Vec::new();
        for j in 0..PATCH / FINE {
            for i in 0..PATCH / FINE {
                let a = (y + j * FINE) * w + x + i * FINE;
                if laid[a] {
                    let k = strength(squares[a]);
                    let d = std::array::from_fn(|c| detail[a * 3 + c] * k);
                    under.push(((j * fine_w + i) * 3, d));
                }
            }
        }
        // The cheap part of each one's cost first; the rest, how its
        // detail goes on from what is laid, only while it may win.
        let far =
            |sx: usize, sy: usize| 1.0 + (x.abs_diff(sx) + y.abs_diff(sy)) as f32 / (w + h) as f32;
        let mut costs: Vec<(f32, Known, f32)> = tries
            .par_iter()
            .with_min_len(256)
            .map(|&(k, own)| {
                let finer = (k.2 - 1.5 * local).max(0.0);
                ((apart((k.0, k.1)) + finer) * far(k.0, k.1), k, own)
            })
            .collect();
        costs.sort_unstable_by(|a, b| {
            let at = |k: &Known| (k.1, k.0);
            a.0.total_cmp(&b.0).then(at(&a.1).cmp(&at(&b.1)))
        });
        let cost = |&(least, k, own): &(f32, Known, f32)| {
            let from = (k.1 / FINE * fine_w + k.0 / FINE) * 3;
            let mut off = 0.0f32;
            for (at, d) in &under {
                let b = &fine[from + at..from + at + 3];
                off += (d[0] - b[0]).powi(2) + (d[1] - b[1]).powi(2) + (d[2] - b[2]).powi(2);
            }
            let off = off / (3 * (PATCH / FINE).pow(2)) as f32;
            (least + off * far(k.0, k.1), k, own)
        };
        let mut best = (f32::INFINITY, costs[0].1, costs[0].2);
        for some in costs.chunks(256) {
            if some[0].0 >= best.0 {
                break;
            }
            let found = some.par_iter().with_min_len(32).map(cost).min_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then((a.1.1, a.1.0).cmp(&(b.1.1, b.1.0)))
            });
            if let Some(f) = found.filter(|f| f.0 < best.0) {
                best = f;
            }
        }
        let (_, (sx, sy, power), middle) = best;
        let rougher = roughness(&low, w, (x, y)) - roughness(&low, w, (sx, sy));
        let t = textured
            * fall(COLORS, apart((sx, sy)).sqrt())
            * fall(ROUGHER, rougher)
            * fall(FINER, power / local);
        for j in 0..PATCH {
            for i in 0..PATCH {
                let (a, b) = ((y + j) * w + x + i, (sy + j) * w + sx + i);
                if hole[a] <= 0.0 {
                    continue;
                }
                let plain = ease[i] * ease[j] + 1e-4;
                let outline = step * slope(&low, w, h, (sx + i, sy + j)) / middle;
                let v = plain * fall(OUTLINE, outline).max(1e-3);
                let share = &mut shares[a];
                share[0] += v * t;
                share[1] += v;
                share[2] += plain;
                squares[a] += v * v;
                if own == Own::Kept {
                    wanted[a] += v * power;
                }
                laid[a] = true;
                for k in 0..3 {
                    detail[a * 3 + k] += v * detail[b * 3 + k];
                }
            }
        }
    }
    let added = match own {
        Own::Dropped => Vec::new(),
        Own::Kept => {
            for (p, [_, v, _]) in wanted.iter_mut().zip(&shares) {
                *p /= v.max(1e-9);
            }
            let laid = |a: usize, c: usize| detail[a * 3 + c] * strength(squares[a]);
            let has = |a: usize, c: usize| fill.data[a * 3 + c] - low[a * 3 + c];
            let grain = |a: usize| noise(std::array::from_fn(|c| low[a * 3 + c]));
            made_up((w, h), hole, &wanted, &grain, &has, &laid)
        }
    };
    let block = |i: usize| i / w / STRIDE * w.div_ceil(STRIDE) + i % w / STRIDE;
    let mut data = detail;
    data.par_chunks_mut(3).enumerate().for_each(|(i, px)| {
        let k = strength(squares[i]);
        for (c, v) in px.iter_mut().enumerate() {
            *v = if hole[i] > 0.0 {
                match own {
                    Own::Dropped => low[i * 3 + c] + *v * k,
                    Own::Kept => fill.data[i * 3 + c] + *v * k * added[block(i)],
                }
                .clamp(0.0, 1.0)
            } else {
                fill.data[i * 3 + c]
            };
        }
    });
    // Where every patch laid had an edge, none of it is to be taken.
    let share = shares
        .iter()
        .map(|&[t, v, plain]| {
            if plain > 0.0 {
                t / v * (2.0 * v / plain).min(1.0)
            } else {
                0.0
            }
        })
        .collect();
    // Of two unlike grains, their powers add up.
    let grain = match own {
        Own::Dropped => Vec::new(),
        Own::Kept => (0..w * h)
            .map(|i| (1.0 - added[block(i)].powi(2)).sqrt())
            .collect(),
    };
    Ok((Rgbf::new(w, h, data), share, grain))
}

/// How much of the detail `laid` is to be added to what the fill `has`
/// for the two to have the power `wanted`, 0 to 1, for each block of
/// [`STRIDE`]: read over a patch's width round it, in the hole alone.
/// The two may be alike, as in a weave, and add up to more than two
/// unlike ones would, so how alike they are counts. So does the frame's
/// `grain`, its power at a pixel: what is laid has it, the fill has not,
/// and what the first leaves out of it the caller puts back.
fn made_up(
    (w, h): (usize, usize),
    hole: &[f32],
    wanted: &[f32],
    grain: &(dyn Fn(usize) -> f32 + Sync),
    has: &(dyn Fn(usize, usize) -> f32 + Sync),
    laid: &(dyn Fn(usize, usize) -> f32 + Sync),
) -> Vec<f32> {
    let of = |v: &(dyn Fn(usize) -> f32 + Sync)| {
        Blocks::of(w, h, |a| if hole[a] > 0.0 { v(a) } else { 0.0 })
    };
    let mut out = Vec::new();
    let product = |x: &(dyn Fn(usize, usize) -> f32 + Sync),
                   y: &(dyn Fn(usize, usize) -> f32 + Sync),
                   a: usize| (0..3).map(|c| x(a, c) * y(a, c)).sum::<f32>() / 3.0;
    let wanted = of(&|a| wanted[a]);
    let own = of(&|a| product(has, has, a));
    let both = of(&|a| product(has, laid, a));
    let new = of(&|a| product(laid, laid, a));
    let holed = of(&|_| 1.0);
    let round = (PATCH - STRIDE) / 2;
    for y in (0..h).step_by(STRIDE) {
        for x in (0..w).step_by(STRIDE) {
            let (x0, y0) = (x.saturating_sub(round), y.saturating_sub(round));
            let (x1, y1) = ((x + STRIDE + round).min(w), (y + STRIDE + round).min(h));
            let at = |b: &Blocks| b.over(x0, y0, x1, y1);
            // One color for the block, as near as the grain is known.
            let grain = match at(&holed) {
                n if n > 0.0 => {
                    let middle = |v: usize, n: usize| (v + STRIDE / 2).min(n - 1);
                    n * f64::from(grain(middle(y, h) * w + middle(x, w)))
                }
                _ => 0.0,
            };
            let (short, both) = (at(&wanted) - at(&own) - grain, at(&both));
            let new = at(&new) - grain;
            // own + 2 k both + k k new + (1 - k k) grain = wanted.
            out.push(if short > 0.0 && new > 0.0 {
                (((both * both + new * short).sqrt() - both) / new).clamp(0.0, 1.0) as f32
            } else {
                0.0
            });
        }
    }
    out
}

/// 1 up to the first of `range`, 0 from the second.
fn fall(range: (f32, f32), x: f32) -> f32 {
    ((range.1 - x) / (range.1 - range.0)).clamp(0.0, 1.0)
}

/// A pixel's detail, squared, the mean of its three channels.
fn power(detail: &[f32], i: usize) -> f32 {
    detail[i * 3..i * 3 + 3].iter().map(|v| v * v).sum::<f32>() / 3.0
}

/// The detail of the patch at a corner where it is texture ([`CELLS`]):
/// its middle cell's, the root of its mean power.
fn texture(powers: &Blocks, detail: &[f32], (x, y): (usize, usize), w: usize) -> Option<f32> {
    let side = PATCH / CELLS;
    let cells = cells(powers, (x, y));
    let middle = middle(&cells);
    if cells[cells.len() - 1] >= UNEVEN * middle {
        return None;
    }
    let mut each: Vec<f32> = (0..PATCH * PATCH)
        .map(|i| power(detail, (y + i / PATCH) * w + x + i % PATCH))
        .collect();
    let all: f32 = each.iter().sum();
    let top = each.len() / 20;
    each.select_nth_unstable_by(top, |a, b| b.total_cmp(a));
    (each[..top].iter().sum::<f32>() < SPARSE * all.max(1e-12))
        .then(|| (middle / (side * side) as f64).sqrt() as f32)
}

/// A patch's mean color, and its coarse colors' variance round it.
type Colors = ([f32; 3], f32);

/// The picture beside the hole: where it is texture, and where smooth.
struct Round {
    /// Of each patch: its corner, its colors, and how far it is
    /// texture, 0 to 1 ([`LIVELY`]).
    patches: Vec<((usize, usize), Colors, f32)>,
}

impl Round {
    fn of(
        near: &[Known],
        powers: &Blocks,
        (low, radius): (&[f32], usize),
        w: usize,
        noise: &(dyn Fn([f32; 3]) -> f32 + Sync),
    ) -> Self {
        let n = near.len().min(ROUND);
        let patches = (0..n)
            .into_par_iter()
            .map(|i| {
                let (x, y, _) = near[i * near.len() / n];
                let color = mean(low, w, (x, y));
                let side = PATCH / CELLS;
                let own = middle(&cells(powers, (x, y))) / (side * side) as f64;
                let noise = noise(color).max(QUIET * QUIET);
                let grain =
                    1.0 + (GRAIN - 1.0) * fall(COARSER, coarser(low, powers, radius, w, (x, y)));
                let times = own as f32 / (noise * grain);
                ((x, y), colors(low, w, (x, y)), 1.0 - fall(LIVELY, times))
            })
            .collect();
        Self { patches }
    }

    fn is_smooth(&self) -> bool {
        self.patches.iter().all(|p| p.2 == 0.0)
    }

    /// How much detail the patch at a corner, of `colors`, is to be
    /// given, 0 to 1, by the surround near it and like it. A patch half
    /// snow and half rock has the grey of neither: its variance tells.
    fn textured(&self, (x, y): (usize, usize), colors: Colors) -> f32 {
        let unlike = |c: &Colors| -> f32 {
            let mean = c.0.iter().zip(colors.0).map(|(a, b)| (a - b).powi(2));
            mean.sum::<f32>() / 3.0 + (c.1 - colors.1).abs()
        };
        // Some of it is always like enough: the likest is.
        let least = self
            .patches
            .iter()
            .map(|p| unlike(&p.1))
            .fold(f32::INFINITY, f32::min);
        let (mut sum, mut all) = (0.0f32, 0.0f32);
        for ((px, py), c, lively) in &self.patches {
            let far = (px.abs_diff(x).pow(2) + py.abs_diff(y).pow(2) + PATCH * PATCH) as f32
                / (PATCH * PATCH) as f32;
            let v = (-(unlike(c) - least) / (2.0 * ALIKE * ALIKE)).exp() / (far * far);
            sum += v * lively;
            all += v;
        }
        1.0 - fall(TEXTURED, sum / all.max(f32::MIN_POSITIVE))
    }
}

fn colors(low: &[f32], w: usize, at: (usize, usize)) -> Colors {
    (mean(low, w, at), roughness(low, w, at).powi(2))
}

/// How strong the shapes a blur of `radius` leaves in a patch are for
/// its detail. Noise is blurred away and reads near 0.15; texture has
/// shapes of every size and reads past 1. Told by each place against
/// those a blur's width to its sides, so a slope counts for nothing.
fn coarser(low: &[f32], powers: &Blocks, radius: usize, w: usize, (x, y): (usize, usize)) -> f32 {
    let d = 2 * radius + 1;
    let (mut sum, mut n) = (0.0f32, 0.0f32);
    for j in (0..PATCH).step_by(FINE) {
        for i in (d..PATCH - d).step_by(FINE) {
            for (a, d) in [((y + j) * w + x + i, d), ((y + i) * w + x + j, d * w)] {
                for k in 0..3 {
                    let at = |a: usize| low[a * 3 + k];
                    sum += (at(a) - (at(a - d) + at(a + d)) / 2.0).powi(2);
                    n += 1.0;
                }
            }
        }
    }
    let own = powers.sum(x, y, PATCH) as f32 / (PATCH * PATCH) as f32;
    sum / n / 1.5 * (d * d) as f32 / own.max(1e-9)
}

/// A patch's mean color.
fn mean(low: &[f32], w: usize, at: (usize, usize)) -> [f32; 3] {
    let n = samples(at, w).count() as f32;
    let sum = samples(at, w).fold([0.0f32; 3], |sum, i| {
        std::array::from_fn(|k| sum[k] + low[i * 3 + k])
    });
    sum.map(|v| v / n)
}

/// The detail in each of a patch's [`CELLS`], least first.
fn cells(powers: &Blocks, (x, y): (usize, usize)) -> Vec<f64> {
    let side = PATCH / CELLS;
    let mut cells: Vec<f64> = (0..CELLS * CELLS)
        .map(|i| powers.sum(x + i % CELLS * side, y + i / CELLS * side, side))
        .collect();
    cells.sort_by(f64::total_cmp);
    cells
}

/// The middle one of them.
fn middle(cells: &[f64]) -> f64 {
    cells[cells.len() / 2].max(1e-9)
}

/// The middle one's detail, of the known patches nearest a corner.
fn near_power(near: &[Known], (x, y): (usize, usize)) -> f32 {
    let mut by: Vec<(usize, f32)> = near
        .iter()
        .map(|&(nx, ny, p)| (nx.abs_diff(x).pow(2) + ny.abs_diff(y).pow(2), p))
        .collect();
    let n = by.len().min(NEAR);
    by.select_nth_unstable_by_key(n - 1, |c| c.0);
    let mut powers: Vec<f32> = by[..n].iter().map(|c| c.1).collect();
    powers.sort_by(f32::total_cmp);
    powers[n / 2].max(1e-7)
}

/// The samples a patch's coarse colors are read at.
fn samples((x, y): (usize, usize), w: usize) -> impl Iterator<Item = usize> {
    let at = || (COARSE / 2..PATCH).step_by(COARSE);
    at().flat_map(move |j| at().map(move |i| (y + j) * w + x + i))
}

/// `image`'s pixels at every `step`, from `first`, and how many a row.
fn every(image: &[f32], w: usize, h: usize, step: usize, first: usize) -> (Vec<f32>, usize) {
    let at = |n: usize| (first..n).step_by(step);
    let data = at(h)
        .flat_map(|y| at(w).map(move |x| (y * w + x) * 3))
        .flat_map(|i| [image[i], image[i + 1], image[i + 2]])
        .collect();
    (data, at(w).count())
}

/// The spread of a patch's coarse colors about their mean.
fn roughness(low: &[f32], w: usize, at: (usize, usize)) -> f32 {
    let (mut sum, mut squares, mut n) = ([0.0f32; 3], 0.0f32, 0.0f32);
    for i in samples(at, w) {
        for k in 0..3 {
            sum[k] += low[i * 3 + k];
            squares += low[i * 3 + k].powi(2);
        }
        n += 1.0;
    }
    let means = sum.iter().map(|s| (s / n).powi(2)).sum::<f32>();
    ((squares / n - means).max(0.0) / 3.0).sqrt()
}

/// How much the coarse colors change over a pixel, at `x`, `y`.
fn slope(low: &[f32], w: usize, h: usize, (x, y): (usize, usize)) -> f32 {
    let (l, r) = (x.saturating_sub(1), (x + 1).min(w - 1));
    let (t, b) = (y.saturating_sub(1), (y + 1).min(h - 1));
    let sum: f32 = (0..3)
        .map(|k| {
            let at = |x: usize, y: usize| low[(y * w + x) * 3 + k];
            let across = (at(r, y) - at(l, y)) / (r - l) as f32;
            let down = (at(x, b) - at(x, t)) / (b - t) as f32;
            across * across + down * down
        })
        .sum();
    (sum / 3.0).sqrt()
}

/// A summed-area table over a window's blocks of [`STRIDE`] a side.
struct Blocks {
    stride: usize,
    sums: Vec<f64>,
}

impl Blocks {
    fn of(w: usize, h: usize, v: impl Fn(usize) -> f32 + Sync) -> Self {
        let (bw, bh) = (w.div_ceil(STRIDE), h.div_ceil(STRIDE));
        let stride = bw + 1;
        let mut sums = vec![0.0f64; stride * (bh + 1)];
        sums[stride..]
            .par_chunks_mut(stride)
            .enumerate()
            .for_each(|(b, row)| {
                for y in b * STRIDE..((b + 1) * STRIDE).min(h) {
                    for x in 0..w {
                        row[x / STRIDE + 1] += f64::from(v(y * w + x));
                    }
                }
                for x in 1..stride {
                    row[x] += row[x - 1];
                }
            });
        for i in stride * 2..sums.len() {
            sums[i] += sums[i - stride];
        }
        Self { stride, sums }
    }

    /// The sum over `x0..x1`, `y0..y1`, out to whole blocks.
    fn over(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> f64 {
        let (x0, y0) = (x0 / STRIDE, y0 / STRIDE);
        let (x1, y1) = (x1.div_ceil(STRIDE), y1.div_ceil(STRIDE));
        let at = |x: usize, y: usize| self.sums[y * self.stride + x];
        at(x1, y1) + at(x0, y0) - at(x1, y0) - at(x0, y1)
    }

    /// The sum over the square of `side` at `x`, `y`, all of them
    /// multiples of [`STRIDE`].
    fn sum(&self, x: usize, y: usize, side: usize) -> f64 {
        self.over(x, y, x + side, y + side)
    }
}

/// `image` low-passed by three box blurs of radius `r`, mirrored at its
/// border.
fn blurred(image: &Rgbf, r: usize) -> Vec<f32> {
    let (w, h) = (image.width, image.height);
    let mut data = image.data.clone();
    data.par_chunks_mut(w * 3).for_each(|row| {
        let px = row.as_chunks_mut::<3>().0;
        let line = boxed(px.to_vec(), r);
        px.copy_from_slice(&line);
    });
    let columns: Vec<Vec<[f32; 3]>> = (0..w)
        .into_par_iter()
        .map(|x| {
            let column = (0..h)
                .map(|y| std::array::from_fn(|c| data[(y * w + x) * 3 + c]))
                .collect();
            boxed(column, r)
        })
        .collect();
    data.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        for (px, column) in row.as_chunks_mut::<3>().0.iter_mut().zip(&columns) {
            *px = column[y];
        }
    });
    data
}

/// A line through three box blurs of radius `r`.
fn boxed(mut line: Vec<[f32; 3]>, r: usize) -> Vec<[f32; 3]> {
    let n = line.len() as isize;
    let r = r as isize;
    let fold = |i: isize| {
        let i = if i < 0 { -i - 1 } else { i };
        (if i >= n { 2 * n - 1 - i } else { i }).clamp(0, n - 1) as usize
    };
    for _ in 0..3 {
        let mut sum = [0.0f32; 3];
        for i in -r..=r {
            for (s, v) in sum.iter_mut().zip(line[fold(i)]) {
                *s += v;
            }
        }
        line = (0..n)
            .map(|i| {
                let out = sum.map(|s| s / (2 * r + 1) as f32);
                let (come, go) = (line[fold(i + r + 1)], line[fold(i - r)]);
                for k in 0..3 {
                    sum[k] += come[k] - go[k];
                }
                out
            })
            .collect();
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 512;
    const H: usize = 384;

    fn hash(i: usize) -> f32 {
        let mut z = (i as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32 - 0.5
    }

    /// The top 120 rows, as a turned frame's edge leaves them.
    fn hole() -> Vec<f32> {
        (0..W * H)
            .map(|i| f32::from(u8::from(i / W < 120)))
            .collect()
    }

    /// `f(x, y)` over the window, and it with the hole filled flat.
    fn window(f: impl Fn(usize, usize) -> f32) -> (Rgbf, Rgbf) {
        let truth = Rgbf::new(
            W,
            H,
            (0..W * H).flat_map(|i| [f(i % W, i / W); 3]).collect(),
        );
        let mut fill = truth.clone();
        for (i, _) in hole().iter().enumerate().filter(|(_, m)| **m > 0.0) {
            fill.data[i * 3..i * 3 + 3].fill(0.4);
        }
        (truth, fill)
    }

    fn lent(fill: &Rgbf) -> (Rgbf, Vec<f32>, Vec<f32>) {
        borrowed(fill, &hole(), 4.0, Own::Dropped, 3, &|_| 0.0, &|| false).unwrap()
    }

    /// The mean share taken under the hole's rows.
    fn taken(share: &[f32], rows: usize) -> f32 {
        share[..W * rows].iter().sum::<f32>() / (W * rows) as f32
    }

    /// A ground that is no texture, a thin line every 40 pixels, as
    /// strong in its detail as `strong`.
    fn lined(x: usize, y: usize, strong: f32) -> f32 {
        if (x + 2 * y) % 40 < 2 { strong } else { 0.0 }
    }

    fn spread(image: &Rgbf, rows: std::ops::Range<usize>) -> f32 {
        let v: Vec<f32> = rows
            .flat_map(|y| (0..W).map(move |x| (x, y)))
            .map(|(x, y)| image.at(x, y)[1])
            .collect();
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt()
    }

    /// Grass, or gravel: a fill made smooth in it gets as much detail
    /// as the picture has, the same on a second run.
    #[test]
    fn a_smooth_fill_in_texture_gets_the_textures_detail() {
        let blade = |x: usize, y: usize| hash((x + y / 5) / 2 + 977 * (y / 6));
        let (truth, fill) = window(|x, y| 0.4 + 0.2 * blade(x, y));
        let (out, share, _) = lent(&fill);
        let ratio = spread(&out, 0..110) / spread(&truth, 130..H);
        assert!((0.7..1.3).contains(&ratio), "{ratio}");
        let taken = taken(&share, 110);
        assert!(taken > 0.95, "{taken}");
        assert_eq!(out.data[W * 120 * 3..], fill.data[W * 120 * 3..]);
        assert_eq!(lent(&fill).0.data, out.data);
    }

    /// The remove's fill, the picture itself but soft: what it drew
    /// stays, and it is brought to the picture's strength. One as strong
    /// already is left as it is, and in a smooth surround so is any.
    #[test]
    fn a_soft_fills_own_detail_stays_and_is_made_up() {
        let scene = |x: usize, y: usize| 0.4 + 0.2 * blade(x, y);
        let (truth, _) = window(scene);
        let soft = Rgbf::new(W, H, blurred(&truth, 1));
        let made = |from: &Rgbf| {
            let mut fill = truth.clone();
            fill.data[..W * 120 * 3].copy_from_slice(&from.data[..W * 120 * 3]);
            fill
        };
        let kept = |fill: &Rgbf| {
            let none = |_| 0.0;
            borrowed(fill, &hole(), 2.0, Own::Kept, 3, &none, &|| false).unwrap()
        };
        let fill = made(&soft);
        let (out, share, _) = kept(&fill);
        assert!(taken(&share, 110) > 0.95, "{}", taken(&share, 110));
        let want = spread(&truth, 4..110);
        let (before, after) = (spread(&fill, 4..110) / want, spread(&out, 4..110) / want);
        assert!(before < 0.6, "{before}");
        assert!((0.85..1.15).contains(&after), "{after}");
        // Its own is still there, which what replaces it has not.
        let replaced = borrowed(&fill, &hole(), 2.0, Own::Dropped, 3, &|_| 0.0, &|| false);
        let (alike, without) = (like(&out, scene), like(&replaced.unwrap().0, scene));
        assert!(alike > 0.25 && alike > without + 0.15, "{alike}, {without}");

        let (out, _, _) = kept(&truth);
        let off = out
            .data
            .iter()
            .zip(&truth.data)
            .map(|(a, b)| (a - b).powi(2));
        let off = (off.sum::<f32>() / out.data.len() as f32).sqrt();
        assert!(off < 0.3 * want, "{off} of {want}");

        for sigma in [0.002, 0.01, 0.04] {
            for factor in [1.1, 2.0, 4.0, 7.0] {
                let (_, sky) = window(|x, y| 0.4 + sigma * gauss(x, y));
                let noise = move |_| sigma * sigma;
                let out = borrowed(&sky, &hole(), factor, Own::Kept, 3, &noise, &|| false);
                let share = out.unwrap().1;
                assert!(share.iter().all(|&s| s == 0.0), "{sigma} at {factor}");
            }
        }
    }

    /// The frame's grain stays with a fill as strong as the picture,
    /// which is lent nothing that has it, and most of its power goes
    /// from a flat one, which is lent it with the detail: not all, as
    /// patches laid over each other come out a little strong and are
    /// added at less than whole.
    #[test]
    fn the_grain_stays_where_nothing_brings_it() {
        let (truth, flat) = window(|x, y| 0.4 + 0.2 * blade(x, y) + 0.01 * gauss(x, y));
        let stays = |fill: &Rgbf| {
            let noise = |_| 0.01f32.powi(2);
            let lent = borrowed(fill, &hole(), 2.0, Own::Kept, 3, &noise, &|| false).unwrap();
            assert!(taken(&lent.1, 110) > 0.9, "{}", taken(&lent.1, 110));
            taken(&lent.2, 110)
        };
        assert!(stays(&truth) > 0.95, "{}", stays(&truth));
        assert!(stays(&flat).powi(2) < 0.35, "{}", stays(&flat));
    }

    /// Paving: a plain ground crossed by thin joints. No piece of a
    /// joint is scattered over the fill.
    #[test]
    fn lines_are_not_borrowed() {
        let line = |x: usize, y: usize| (x + 2 * y) % 90 < 2;
        let (_, fill) = window(|x, y| if line(x, y) { 0.1 } else { 0.4 });
        let (out, share, _) = lent(&fill);
        for y in 0..100 {
            for x in 0..W {
                let off = (out.at(x, y)[1] - 0.4).abs() * share[y * W + x];
                assert!(off < 0.03, "{off} at {x}, {y}");
            }
        }
    }

    /// A blurred foreground beside the hole, and the only texture far
    /// sharper than it: it is not laid there. As sharp a foreground
    /// takes it.
    #[test]
    fn a_blurred_foreground_gets_no_sharp_detail() {
        let share = |strong: f32| {
            let (_, fill) = window(|x, y| {
                0.4 + if y > 260 {
                    0.2 * hash(y * W + x)
                } else {
                    lined(x, y, strong)
                }
            });
            taken(&lent(&fill).1, 90)
        };
        assert!(share(0.06) < 0.05, "{}", share(0.06));
        assert!(share(0.3) > 0.95, "{}", share(0.3));
    }

    /// Texture of another color than the fill lends it nothing.
    #[test]
    fn another_colors_detail_is_not_taken() {
        let share = |ground: f32| {
            let (_, fill) = window(|x, y| {
                if y > 260 {
                    ground + 0.2 * hash(y * W + x)
                } else {
                    0.4 + lined(x, y, 0.3)
                }
            });
            taken(&lent(&fill).1, 90)
        };
        assert!(share(0.55) < 0.05, "{}", share(0.55));
        assert!(share(0.42) > 0.95, "{}", share(0.42));
    }

    /// Where the fill has shapes of its own and the texture none, less
    /// of it is taken: it would lie flat across them.
    #[test]
    fn flat_texture_is_not_laid_over_shapes() {
        let share = |shapes: f32| {
            let (_, mut fill) = window(|x, y| 0.4 + 0.1 * hash(y * W + x));
            for (i, _) in hole().iter().enumerate().filter(|(_, m)| **m > 0.0) {
                let wave = ((i % W) as f32 / 12.0).sin() * ((i / W) as f32 / 12.0).sin();
                fill.data[i * 3..i * 3 + 3].fill(0.4 + shapes * wave);
            }
            taken(&lent(&fill).1, 90)
        };
        assert!(share(0.0) > 0.95, "{}", share(0.0));
        assert!(share(0.12) < 0.5, "{}", share(0.12));
    }

    /// Bricks: texture crossed by the edges of light and dark courses.
    /// The fill, plain here, gets the texture and no course's outline.
    #[test]
    fn an_edges_outline_is_not_borrowed() {
        let grain = |x: usize, y: usize| 0.06 * hash(y * W + x);
        let course = |y: usize| {
            if (y / 40).is_multiple_of(2) {
                0.36
            } else {
                0.44
            }
        };
        let (_, fill) = window(|x, y| course(y) + grain(x, y));
        let (out, share, _) = lent(&fill);
        // The mean of a row has the outline and next to no grain.
        let outline = (0..90 * W)
            .collect::<Vec<_>>()
            .chunks(W)
            .map(|row| {
                let off = |&i: &usize| (out.data[i * 3 + 1] - 0.4) * share[i];
                (row.iter().map(off).sum::<f32>() / W as f32).powi(2)
            })
            .sum::<f32>()
            / 90.0;
        assert!(outline.sqrt() < 0.005, "{}", outline.sqrt());
        assert!(taken(&share, 90) > 0.4, "{}", taken(&share, 90));
    }

    /// A noise of standard deviation 1, as even as a sensor's.
    fn gauss(x: usize, y: usize) -> f32 {
        let i = (y * W + x) * 12;
        (i..i + 12).map(hash).sum()
    }

    fn blade(x: usize, y: usize) -> f32 {
        hash((x + y / 5) / 2 + 977 * (y / 6))
    }

    /// A sky under grain, light or heavy, and heavier in a corner than
    /// the frame's: not a pixel is given any detail. Texture as strong
    /// as the heavy grain is.
    #[test]
    fn a_smooth_surround_lends_nothing() {
        let share = |sigma: f32, f: &dyn Fn(usize, usize) -> f32| {
            let (_, fill) = window(|x, y| 0.4 + 0.1 * (x + y) as f32 / (W + H) as f32 + f(x, y));
            let noise = move |_| sigma * sigma;
            let (_, share, _) =
                borrowed(&fill, &hole(), 4.0, Own::Dropped, 3, &noise, &|| false).unwrap();
            share
        };
        for sigma in [0.0, 0.002, 0.01, 0.04] {
            let sky = share(sigma, &|x, y| sigma * gauss(x, y));
            assert!(sky.iter().all(|&s| s == 0.0), "{sigma}");
        }
        let corner = share(0.01, &|x, y| {
            0.01 * (1.0 + x as f32 / W as f32) * gauss(x, y)
        });
        assert!(corner.iter().all(|&s| s == 0.0));
        let grass = share(0.01, &|x, y| 0.15 * blade(x, y));
        assert!(taken(&grass, 110) > 0.9, "{}", taken(&grass, 110));
    }

    /// A hole half in a sky and half in grass, of two colors or of one:
    /// the sky's half is left as it was, the grass's borrows, and
    /// between them the detail comes in over many pixels.
    #[test]
    fn a_hole_half_in_texture_has_no_border() {
        for sky in [0.6, 0.4] {
            let ground = |x: usize| if x < W / 2 { sky } else { 0.4 };
            let (_, mut fill) = window(|x, y| {
                let own = if x < W / 2 {
                    0.01 * gauss(x, y)
                } else {
                    0.2 * blade(x, y)
                };
                ground(x) + own
            });
            for i in 0..W * 120 {
                fill.data[i * 3..i * 3 + 3].fill(ground(i % W));
            }
            let noise = |_| 0.01f32.powi(2);
            let (out, share, _) =
                borrowed(&fill, &hole(), 4.0, Own::Dropped, 3, &noise, &|| false).unwrap();
            let columns: Vec<f32> = (0..W)
                .map(|x| (0..110).map(|y| share[y * W + x]).sum::<f32>() / 110.0)
                .collect();
            let zero = |x: usize| (0..120).all(|y| share[y * W + x] == 0.0);
            assert!((0..W / 2 - 2 * PATCH).all(zero), "{sky}");
            let grass = &columns[W / 2 + 2 * PATCH..];
            assert!(grass.iter().all(|&c| c > 0.8), "{sky}: {grass:?}");
            // Up to the edge the sky is given no more than its own grain.
            let (mut sum, mut n) = (0.0f32, 0.0f32);
            for y in 0..110 {
                for x in 0..W / 2 - 4 {
                    let given = (out.at(x, y)[1] - fill.at(x, y)[1]) * share[y * W + x];
                    sum += given * given;
                    n += f32::from(u8::from(given != 0.0));
                }
            }
            let given = (sum / n.max(1.0)).sqrt();
            assert!(given < 0.012, "{sky}: {given}");
            // Of one color, there is no edge but the texture's.
            if sky == 0.4 {
                let step = columns
                    .windows(2)
                    .map(|c| (c[1] - c[0]).abs())
                    .fold(0.0, f32::max);
                assert!(step < 0.06, "{step}");
            }
        }
    }

    /// Rocks in snow round the hole: a fill of the snow's color is left
    /// smooth though rock lies as near, and one of the rock's borrows.
    #[test]
    fn snow_among_rocks_stays_smooth() {
        let share = |ground: f32| {
            let (_, mut fill) = window(|x, y| {
                if x / 100 % 2 == 0 {
                    0.7 + 0.004 * gauss(x, y)
                } else {
                    0.3 + 0.2 * blade(x, y)
                }
            });
            fill.data[..W * 120 * 3].fill(ground);
            let noise = |_| 0.004f32.powi(2);
            let (_, share, _) =
                borrowed(&fill, &hole(), 4.0, Own::Dropped, 3, &noise, &|| false).unwrap();
            taken(&share, 90)
        };
        assert!(share(0.7) < 0.01, "{}", share(0.7));
        assert!(share(0.3) > 0.8, "{}", share(0.3));
    }

    /// How alike the detail made up is to `f`'s, -1 to 1.
    fn like(out: &Rgbf, f: impl Fn(usize, usize) -> f32) -> f32 {
        let (mut with, mut a, mut b) = (0.0f32, 0.0f32, 0.0f32);
        for y in 4..110 {
            for x in 4..W - 4 {
                let v = out.at(x, y)[1] - (out.at(x - 4, y)[1] + out.at(x + 4, y)[1]) / 2.0;
                let t = f(x, y) - (f(x - 4, y) + f(x + 4, y)) / 2.0;
                with += v * t;
                a += v * v;
                b += t * t;
            }
        }
        with / (a * b).sqrt()
    }

    /// Of two textures the one of the fill's color is laid: upright
    /// bars under a fill as light as them, though the other lies nearer.
    #[test]
    fn the_patch_of_the_fills_color_is_chosen() {
        let up = |fill: f32| {
            let (_, mut image) = window(|x, y| {
                if y < 240 {
                    0.47 + 0.2 * hash(y / 3)
                } else {
                    0.4 + 0.2 * hash(x / 3)
                }
            });
            image.data[..W * 120 * 3].fill(fill);
            let out = lent(&image).0;
            let (mut across, mut down) = (0.0f32, 0.0f32);
            for y in 4..90 {
                for x in 4..W - 4 {
                    across += (out.at(x, y)[1] - out.at(x + 3, y)[1]).powi(2);
                    down += (out.at(x, y)[1] - out.at(x, y + 3)[1]).powi(2);
                }
            }
            across / (across + down)
        };
        assert!(up(0.4) > 0.8, "{}", up(0.4));
        assert!(up(0.47) < 0.2, "{}", up(0.47));
    }

    /// Bars no two of which are alike run on into the hole: of all the
    /// patches of their color, those that go on from the picture beside
    /// them are laid.
    #[test]
    fn the_patch_that_goes_on_is_chosen() {
        let bars = |x: usize, _: usize| 0.4 + 0.07 * hash(x / 3).signum();
        let (_, fill) = window(bars);
        let alike = like(&lent(&fill).0, bars);
        assert!(alike > 0.4, "{alike}");
    }

    /// Of two textures alike but for their strength, the one as strong
    /// as the picture beside the hole is laid.
    #[test]
    fn the_patch_as_strong_as_its_surround_is_chosen() {
        let strong = |y: usize| if y < 200 { 0.1 } else { 0.2 };
        let (truth, fill) = window(|x, y| 0.4 + strong(y) * hash(y * W + x));
        let (out, share, _) = lent(&fill);
        let ratio = spread(&out, 0..90) / spread(&truth, 124..196);
        assert!((0.8..1.2).contains(&ratio), "{ratio}");
        assert!(taken(&share, 90) > 0.95, "{}", taken(&share, 90));
    }

    /// Asked to stop, it stops there.
    #[test]
    fn it_stops_when_told() {
        let (_, fill) = window(|x, y| 0.4 + 0.1 * hash(y * W + x));
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() > 2
        };
        let out = borrowed(&fill, &hole(), 4.0, Own::Dropped, 3, &|_| 0.0, &stop);
        assert!(matches!(out, Err(Error::Stopped)));
        assert_eq!(asked.get(), 3);
    }
}
