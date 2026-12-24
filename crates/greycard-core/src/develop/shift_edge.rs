//! A mask's edge moved by the picture: grown over what looks like the
//! masked side or shrunk off what looks like the other, up to a reach.
//!
//! At each place near the edge the colors on its two sides are taken
//! from a window round it, the masked side's from the mask and the
//! other's from past the reach, so that what the reach is still to
//! decide on counts for neither. A texel within the reach is then
//! placed between the two by Fisher's linear discriminant (the two
//! means' difference seen through their shared covariance): at the
//! masked side's mean it is taken whole, at the other's not at all, and
//! a texel that is part of each, a hair against the sky, by its part.
//! So loose hair is taken up and the sky between it is not, however far
//! the reach. Where the two sides cannot be told apart the edge stays
//! where it is, since any move of it there would be a guess.
//!
//! The masked side's own soft edge is taken up the same way, so that what
//! is grown onto joins what was there without a seam.
//!
//! Shrinking is growing the other side: the mask inverted, grown, and
//! inverted back.
//!
//! The windows' sums are made on blocks of texels and read back up
//! bilinearly, as [`super::refine_edge::refine_edge_fast`]'s are: they
//! carry nothing finer than the window, and the detail comes from the
//! texel's own color. They are made only near the edge, which is all
//! that is read of them. How far a texel is from the edge is the exact
//! distance transform of P. Felzenszwalb and D. Huttenlocher, "Distance
//! Transforms of Sampled Functions", Theory of Computing 8 (2012).

use super::near::{Kept, around, box_mean};
use super::refine_edge::solve;
use rayon::prelude::*;

/// The window's radius is twice the reach and this many texels more: far
/// enough past the reach to see the other side, and wide enough at a
/// small one to see more than the edge's own softness.
const PAST: f32 = 8.0;
/// About how many blocks there are in the window's radius, and the
/// least a block is across: at one texel, the whole grid, a small reach
/// takes several times what a large one does and looks no better.
const BLOCKS: f32 = 6.0;
const LEAST_BLOCK: usize = 2;
/// How much a texel the reach is still to decide on counts for the
/// other side: nothing beside one that is past it, and all there is
/// where a mask leaves none past it.
const UNDECIDED: f32 = 0.02;
/// The two sides' separation, squared and in their own spreads, under
/// which they are taken for one and over which for two, a ramp between.
const APART: (f32, f32) = (2.0, 8.0);
/// The part of the masked side under which a texel is the other's, and
/// over which it is the masked side's: a noisy sky is never quite its
/// own mean.
const PART: (f32, f32) = (0.1, 0.9);
/// The sums kept for each of the two sides.
const SIDE: usize = 10;

/// `mask` (`w` by `h`, 0 to 1) with its edge moved out by up to `reach`
/// texels onto what looks like the masked side in the three-channel
/// `guide`, or in where `reach` is under zero. `eps`, on the
/// covariance's diagonal, is the difference in the guide's units,
/// squared, under which colors are one color. What the edge takes, a
/// value from 0 to 1 of a mask's, goes through `read` before it meets the
/// mask, for a caller whose mask has been through it already. A reach of
/// nothing leaves the mask as it is, to the bit.
pub fn shift_edge(
    guide: &[[f32; 3]],
    mask: &[f32],
    w: usize,
    h: usize,
    reach: f32,
    eps: f32,
    read: impl Fn(f32) -> f32 + Sync,
) -> Vec<f32> {
    if reach > 0.0 {
        let more = alike(guide, mask, w, h, reach, eps);
        mask.par_iter()
            .zip(more)
            .map(|(&m, a)| m.max(read(a)))
            .collect()
    } else if reach < 0.0 {
        let out: Vec<f32> = mask.par_iter().map(|m| 1.0 - m).collect();
        let less = alike(guide, &out, w, h, -reach, eps);
        mask.par_iter()
            .zip(less)
            .map(|(&m, a)| m.min(read(1.0 - a)))
            .collect()
    } else {
        mask.to_vec()
    }
}

/// How much of each texel within `reach` outside `mask`'s edge (its half)
/// the edge takes when it grows, 0 to 1: its likeness to the masked side,
/// let go over the last quarter of the reach. The same inside the edge,
/// as deep as a soft edge goes. Nothing past either.
fn alike(guide: &[[f32; 3]], mask: &[f32], w: usize, h: usize, reach: f32, eps: f32) -> Vec<f32> {
    let n = w * h;
    assert_eq!(guide.len(), n);
    assert_eq!(mask.len(), n);
    let mut out = vec![0.0f32; n];
    if n == 0 || reach <= 0.0 {
        return out;
    }
    let radius = 2.0 * reach + PAST;
    let deep = radius.min(4.0 * reach);
    let inside: Vec<bool> = mask.par_iter().map(|&m| m >= 0.5).collect();
    let (far, within) = rayon::join(
        || distance(&inside, true, w, h, reach.ceil() as usize + 2),
        || distance(&inside, false, w, h, deep.ceil() as usize + 1),
    );
    // Whole near the edge, and let go over the last quarter of `most`.
    let band = |far: f32, most: f32| ((most + 0.5 - far) / (most / 4.0).max(1.0)).min(1.0);
    let taken = |i: usize| {
        if inside[i] {
            band(within[i], deep)
        } else {
            band(far[i], reach)
        }
    };
    let s = ((radius / BLOCKS) as usize).max(LEAST_BLOCK);
    let (sw, sh) = (w.div_ceil(s), h.div_ceil(s));
    // The blocks with a texel that is taken. A texel reads the next block's
    // line too, that is a mean of the lines next to it, and a line is made
    // of the window's sums.
    let mut near = vec![false; sw * sh];
    near.par_chunks_mut(sw).enumerate().for_each(|(by, near)| {
        for y in by * s..((by + 1) * s).min(h) {
            for x in 0..w {
                near[x / s] |= taken(y * w + x) > 0.0;
            }
        }
    });
    let blocks = ((radius / s as f32).round() as usize).max(1);
    let kept = |by: usize| Kept::new(&around(&near, sw, sh, by, by), sw, sh);
    let (read, lined, summed) = (kept(1), kept(2), kept(2 + blocks));
    let weigh = |i: usize| match mask[i] {
        m if m >= 0.5 => (0, m),
        m if far[i] > reach + 1.0 => (SIDE, 1.0 - m),
        m => (SIDE, (1.0 - m) * UNDECIDED),
    };
    // Per block, for each side: its weight, and that by the guide and by
    // the guide's products [ll, la, lb, aa, ab, bb].
    let sums = summed.plane(|bx, by| {
        let mut sums = [0.0f32; 2 * SIDE];
        for y in by * s..((by + 1) * s).min(h) {
            let row = y * w + bx * s..y * w + ((bx + 1) * s).min(w);
            for (i, &[l, a, b]) in row.clone().zip(&guide[row]) {
                let (side, k) = weigh(i);
                let v = [1.0, l, a, b, l * l, l * a, l * b, a * a, a * b, b * b];
                for (o, v) in sums[side..side + SIDE].iter_mut().zip(v) {
                    *o += k * v;
                }
            }
        }
        sums
    });
    let sums = box_mean(&sums, &summed, &lined, blocks);
    // A side is there when it is a ten-thousandth of the window.
    let least = 1e-4 * (s * s) as f32;
    let lines: Vec<[f32; 5]> = sums.par_iter().map(|v| line(v, least, eps)).collect();
    let lines = box_mean(&lines, &lined, &read, 1);
    let tap = |v: usize, len: usize| {
        let c = ((v as f32 + 0.5) / s as f32 - 0.5).max(0.0);
        let i0 = (c.floor() as usize).min(len - 1);
        (i0, (i0 + 1).min(len - 1), c - i0 as f32)
    };
    out.par_chunks_mut(w).enumerate().for_each(|(y, line)| {
        let (y0, y1, fy) = tap(y, sh);
        let near = &near[y / s * sw..];
        for (x, o) in line.iter_mut().enumerate().filter(|(x, _)| near[x / s]) {
            let i = y * w + x;
            let band = taken(i);
            if band <= 0.0 {
                continue;
            }
            let (x0, x1, fx) = tap(x, sw);
            let at = |x, y| read.at(&lines, x, y).expect("kept");
            let (top, bottom) = ([at(x0, y0), at(x1, y0)], [at(x0, y1), at(x1, y1)]);
            let c: [f32; 5] = std::array::from_fn(|k| {
                let t = top[0][k] * (1.0 - fx) + top[1][k] * fx;
                let b = bottom[0][k] * (1.0 - fx) + bottom[1][k] * fx;
                t * (1.0 - fy) + b * fy
            });
            if c[4] <= 1e-6 {
                continue;
            }
            let g = guide[i];
            let part = (c[0] * g[0] + c[1] * g[1] + c[2] * g[2] + c[3]) / c[4];
            let part = ((part - PART.0) / (PART.1 - PART.0)).clamp(0.0, 1.0);
            *o = band * c[4].min(1.0) * part;
        }
    });
    out
}

/// The line from a color to its part of the masked side, `[a_l, a_a, a_b,
/// b]`, and how surely the two sides are two, 0 to 1, from a window's
/// `sums`; the line already scaled by it, so a mean of these is a mean by
/// it. Nothing where a side weighs under `least`.
fn line(sums: &[f32; 2 * SIDE], least: f32, eps: f32) -> [f32; 5] {
    let (inside, outside) = sums.split_at(SIDE);
    if inside[0] < least || outside[0] < least {
        return [0.0; 5];
    }
    let (mi, ci) = moments(inside);
    let (mo, co) = moments(outside);
    let d: [f32; 3] = std::array::from_fn(|k| mi[k] - mo[k]);
    let mut c: [f32; 6] = std::array::from_fn(|k| (ci[k] + co[k]) / 2.0);
    for k in [0, 3, 5] {
        c[k] += eps;
    }
    let a = solve(c, d);
    let apart = a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
    let sure = ((apart - APART.0) / (APART.1 - APART.0)).clamp(0.0, 1.0);
    if sure <= 0.0 {
        return [0.0; 5];
    }
    let a = a.map(|v| v / apart * sure);
    [
        a[0],
        a[1],
        a[2],
        -(a[0] * mo[0] + a[1] * mo[1] + a[2] * mo[2]),
        sure,
    ]
}

/// A side's mean and covariance `[ll, la, lb, aa, ab, bb]` from its sums.
fn moments(v: &[f32]) -> ([f32; 3], [f32; 6]) {
    let m = [v[1] / v[0], v[2] / v[0], v[3] / v[0]];
    let pairs = [(0, 0), (0, 1), (0, 2), (1, 1), (1, 2), (2, 2)];
    let c = std::array::from_fn(|k| {
        let (i, j) = pairs[k];
        v[4 + k] / v[0] - m[i] * m[j]
    });
    (m, c)
}

/// How far each texel where `side` is not `is` is from where it is, in
/// texels: from the nearest of those, less the half of one the edge itself
/// is off that texel's center. Exact to `most`, and more than it past
/// that; nothing where it is.
fn distance(side: &[bool], is: bool, w: usize, h: usize, most: usize) -> Vec<f32> {
    let past = (most + 1) as f32;
    let mut out = vec![past; w * h];
    if out.is_empty() {
        return out;
    }
    // Some rows at a time, side by side: what is past `most` rows off them
    // is past `most` from all of them.
    let rows = (2 * most).max(64);
    out.par_chunks_mut(rows * w)
        .enumerate()
        .for_each(|(c, out)| {
            let (first, last) = (c * rows, c * rows + out.len() / w);
            let mut run = vec![past; w];
            let step = |run: &mut [f32], y: usize| {
                for (o, &side) in run.iter_mut().zip(&side[y * w..]) {
                    *o = if side == is {
                        0.0
                    } else {
                        (*o + 1.0).min(past)
                    };
                }
            };
            // Down each column and back up it, to the nearest in the column.
            for y in first.saturating_sub(most)..last {
                step(&mut run, y);
                if y >= first {
                    out[(y - first) * w..][..w].copy_from_slice(&run);
                }
            }
            run.fill(past);
            for y in (first..(last + most).min(h)).rev() {
                step(&mut run, y);
                if y < last {
                    for (o, &below) in out[(y - first) * w..].iter_mut().zip(&run) {
                        *o = o.min(below);
                    }
                }
            }
            let (mut lowest, mut from) = (Vec::new(), Vec::new());
            for line in out.chunks_mut(w) {
                along_row(line, past, &mut lowest, &mut from);
            }
        });
    out
}

/// [`distance`] along a row, from each texel's to the nearest in its own
/// column: that nearest is so far from a texel of the row by a parabola
/// over the row, and the nearest of all is the lowest of the parabolas
/// there. `lowest` and `from` are those and where each starts to be the
/// lowest, kept between rows for their room.
fn along_row(line: &mut [f32], past: f32, lowest: &mut Vec<(f32, f32)>, from: &mut Vec<f32>) {
    lowest.clear();
    from.clear();
    for (x, &d) in line.iter().enumerate().filter(|(_, d)| **d < past) {
        let (x, d) = (x as f32, d * d);
        let mut at = f32::NEG_INFINITY;
        while let (Some(&(lx, ld)), Some(&start)) = (lowest.last(), from.last()) {
            at = ((d + x * x) - (ld + lx * lx)) / (2.0 * (x - lx));
            if at > start {
                break;
            }
            lowest.pop();
            from.pop();
            at = f32::NEG_INFINITY;
        }
        lowest.push((x, d));
        from.push(at);
    }
    if lowest.is_empty() {
        return;
    }
    let mut k = 0;
    for (x, o) in line.iter_mut().enumerate() {
        let x = x as f32;
        while from.get(k + 1).is_some_and(|&at| at < x) {
            k += 1;
        }
        let (lx, d) = lowest[k];
        *o = (((x - lx) * (x - lx) + d).sqrt() - 0.5).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 200;
    const H: usize = 120;
    /// The guide's colors: a subject's, and a sky's.
    const HAIR: [f32; 3] = [0.35, 0.04, 0.05];
    const SKY: [f32; 3] = [0.8, -0.03, -0.08];
    const EPS: f32 = 4e-4;

    /// A picture that is `part` subject at each texel and the rest sky,
    /// with a little noise.
    fn picture(part: impl Fn(usize, usize) -> f32) -> Vec<[f32; 3]> {
        (0..W * H)
            .map(|i| {
                let t = part(i % W, i / W);
                let noise = ((i * 7919) % 101) as f32 / 101.0 - 0.5;
                std::array::from_fn(|k| SKY[k] + (HAIR[k] - SKY[k]) * t + 0.01 * noise)
            })
            .collect()
    }

    /// A mask of the columns up to `edge`.
    fn left_of(edge: usize) -> Vec<f32> {
        (0..W * H)
            .map(|i| if i % W < edge { 1.0 } else { 0.0 })
            .collect()
    }

    fn shifted(guide: &[[f32; 3]], mask: &[f32], reach: f32) -> Vec<f32> {
        shift_edge(guide, mask, W, H, reach, EPS, |v| v)
    }

    /// The columns of the middle row `mask` is over a half in.
    fn across(mask: &[f32]) -> usize {
        mask[H / 2 * W..][..W].iter().filter(|&&v| v >= 0.5).count()
    }

    #[test]
    fn nothing_asked_is_nothing_done() {
        let guide = picture(|x, _| if x < 100 { 1.0 } else { 0.0 });
        let mask: Vec<f32> = (0..W * H).map(|i| (i % 97) as f32 / 96.0).collect();
        assert_eq!(shifted(&guide, &mask, 0.0), mask);
        assert_eq!(shifted(&guide, &mask, f32::NAN), mask);
        assert!(shift_edge(&[], &[], 0, 0, 5.0, EPS, |v| v).is_empty());
        // A mask with no edge has nowhere to move it.
        for all in [0.0, 1.0] {
            let mask = vec![all; W * H];
            for reach in [-20.0, 20.0] {
                assert_eq!(shifted(&guide, &mask, reach), mask);
            }
        }
    }

    /// A mask short of its subject grows to the subject's edge, one over
    /// it shrinks to that edge, and neither goes past it however far the
    /// reach.
    #[test]
    fn the_edge_stops_at_the_pictures() {
        let guide = picture(|x, _| if x < 100 { 1.0 } else { 0.0 });
        for reach in [16.0, 25.0, 50.0] {
            for (from, reach) in [(90, reach), (110, -reach)] {
                let out = shifted(&guide, &left_of(from), reach);
                assert_eq!(across(&out), 100, "from {from} by {reach}");
                let row = &out[H / 2 * W..][..W];
                assert!(row[..100].iter().all(|&v| v > 0.95), "{reach}");
                assert!(row[100..].iter().all(|&v| v < 0.05), "{reach}");
            }
        }
        // Where it is already, there is nothing to take either way.
        for reach in [-30.0, 30.0] {
            assert_eq!(across(&shifted(&guide, &left_of(100), reach)), 100);
        }
    }

    /// No farther than asked: along a lock of hair reaching far past the
    /// mask, what is taken ends at the reach, and farther with more.
    #[test]
    fn the_reach_is_the_most_the_edge_moves() {
        let lock = |y: usize| (57..63).contains(&y);
        let guide = picture(|x, y| if x < 60 || lock(y) { 1.0 } else { 0.0 });
        for reach in [6.0f32, 15.0, 30.0, 60.0] {
            let out = shifted(&guide, &left_of(60), reach);
            let to = across(&out) as f32 - 60.0;
            assert!(to <= reach + 1.0 && to >= 0.8 * reach, "{to} of {reach}");
            let past = |i: usize| (i % W) as f32 > 60.0 + reach + 1.0;
            assert!((0..W * H).all(|i| !past(i) || out[i] == 0.0));
        }
    }

    /// Loose hairs, each a part of its texels, are taken by about that
    /// part, and the sky between them is not.
    #[test]
    fn hair_is_taken_by_its_part_and_the_sky_between_it_is_not() {
        let hair = |y: usize| y.is_multiple_of(8);
        let part = 0.5;
        let guide = picture(|x, y| match x {
            0..80 => 1.0,
            80..110 if hair(y) => part,
            _ => 0.0,
        });
        let out = shifted(&guide, &left_of(80), 40.0);
        for y in 20..100 {
            for x in 81..108 {
                let v = out[y * W + x];
                if hair(y) {
                    assert!((v - part).abs() < 0.15, "{v} at {x}, {y}");
                } else {
                    assert!(v < 0.05, "{v} between at {x}, {y}");
                }
            }
        }
    }

    /// A mask in the middle of one texture stays where it is.
    #[test]
    fn sides_that_look_alike_are_left_alone() {
        let guide = picture(|x, y| if (x / 3 + y / 3) % 2 == 0 { 1.0 } else { 0.0 });
        let mask = left_of(100);
        for reach in [-30.0, -5.0, 5.0, 30.0] {
            assert_eq!(shifted(&guide, &mask, reach), mask, "{reach}");
        }
    }

    /// A soft edge short of the subject's is taken up whole, not grown
    /// past and left as a seam; one over the sky is let go the same way.
    #[test]
    fn a_soft_edge_leaves_no_seam() {
        let guide = picture(|x, _| if x < 100 { 1.0 } else { 0.0 });
        let soft = |middle: f32| -> Vec<f32> {
            (0..W * H)
                .map(|i| (0.5 - ((i % W) as f32 + 0.5 - middle) / 16.0).clamp(0.0, 1.0))
                .collect()
        };
        let row = |mask: &[f32]| mask[H / 2 * W..][..W].to_vec();
        let grown = row(&shifted(&guide, &soft(90.0), 20.0));
        assert!(grown[..100].iter().all(|&v| v > 0.95), "{grown:?}");
        let shrunk = row(&shifted(&guide, &soft(110.0), -20.0));
        assert!(shrunk[100..].iter().all(|&v| v < 0.05), "{shrunk:?}");
    }

    /// Growing lowers nothing and shrinking raises nothing, on a mask of
    /// any values; and what is taken goes through `read`.
    #[test]
    fn growing_only_adds_and_shrinking_only_takes() {
        let wave = |x: f32, y: f32| 0.5 + 0.5 * (x / 17.0).sin() * (y / 11.0).cos();
        // The subject is a little to the side of where the mask has it.
        let guide = picture(|x, y| {
            if wave(x as f32 + 6.0, y as f32) > 0.5 {
                1.0
            } else {
                0.0
            }
        });
        let mask: Vec<f32> = (0..W * H)
            .map(|i| wave((i % W) as f32, (i / W) as f32))
            .collect();
        for reach in [3.0, 12.0, 40.0] {
            let more = shifted(&guide, &mask, reach);
            assert!(more.iter().zip(&mask).all(|(a, m)| a >= m && *a <= 1.0));
            assert!(more != mask);
            let less = shifted(&guide, &mask, -reach);
            assert!(less.iter().zip(&mask).all(|(a, m)| a <= m && *a >= 0.0));
            assert!(less != mask);
        }
        let kept = shift_edge(&guide, &mask, W, H, 12.0, EPS, |_| 0.0);
        assert_eq!(kept, mask, "nothing read of what is taken");
    }

    /// The distance is the nearest texel's, less a half, as far as asked.
    #[test]
    fn the_distance_is_to_the_nearest_texel() {
        let (w, h) = (37usize, 23usize);
        let side: Vec<bool> = (0..w * h).map(|i| i % 211 == 5).collect();
        let other: Vec<bool> = side.iter().map(|v| !v).collect();
        for most in [1, 4, 9, 60] {
            let got = distance(&side, true, w, h, most);
            assert_eq!(got, distance(&other, false, w, h, most));
            for (i, &got) in got.iter().enumerate() {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let near = (0..w * h)
                    .filter(|&k| side[k])
                    .map(|k| (x - (k % w) as f32).hypot(y - (k / w) as f32))
                    .fold(f32::MAX, f32::min);
                let want = (near - 0.5).max(0.0);
                if near <= most as f32 {
                    assert!((got - want).abs() < 1e-3, "{got} for {want}");
                } else {
                    assert!(got > most as f32 - 0.5, "{got} for {want}");
                }
            }
        }
    }
}
