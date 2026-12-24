//! A mask's narrow gaps filled: a grayscale closing by a disk. Where
//! the mask is interrupted for no more than so many texels, by a slit
//! between two parts of it or a hole inside one, the gap takes the
//! value of what flanks it; everything else keeps its own value, and
//! no edge that faces open ground moves.
//!
//! The value at a texel becomes the least, over every place the disk
//! can lie that covers the texel, of the greatest value the disk covers
//! there: a texel stays out only if the disk fits beside it on ground
//! that is out altogether. That is the closing as it is always written
//! (a dilation, then an erosion), in one sentence. It works on the
//! values as they are, so a soft edge stays as soft as it was, and a
//! gap between two half-selected parts is filled to a half.
//!
//! The disk is [`close_gaps`]'s `gap` and one more texel across, so it
//! cannot lie in a gap of `gap` texels: a gap that wide is filled and
//! a wider one is left. At the frame's edge the picture is taken to go
//! on as it ends: a strip left out between the mask and the edge is
//! flanked on one side only and stays out, and a slit that runs off the
//! picture is filled to the edge (one that leaves it aslant is, there, as
//! wide as it is along the edge).

use rayon::prelude::*;

/// `mask` (`w` by `h`) with its gaps of up to `gap` texels filled. None
/// leaves the mask as it is, to the bit.
pub fn close_gaps(mask: &[u8], w: usize, h: usize, gap: usize) -> Vec<u8> {
    assert_eq!(mask.len(), w * h);
    if gap == 0 || w == 0 || h == 0 {
        return mask.to_vec();
    }
    let runs = disk(gap + 1);
    // The mask with the disk's reach of it repeated past each edge.
    let (pw, ph) = (w + 2 * gap, h + 2 * gap);
    let mut padded = vec![0u8; pw * ph];
    padded.par_chunks_mut(pw).enumerate().for_each(|(y, out)| {
        let y = y.saturating_sub(gap).min(h - 1);
        let row = &mask[y * w..(y + 1) * w];
        out[..gap].fill(row[0]);
        out[gap..gap + w].copy_from_slice(row);
        out[gap + w..].fill(row[w - 1]);
    });
    // The greatest value under the disk at every place it can lie: at
    // (x, y) with its box's corner there, `gap` texels fewer each way.
    let (dw, dh) = (w + gap, h + gap);
    let most = under(&padded, pw, &runs, (dw, dh), 0, u8::max);
    drop(padded);
    // The least of those over the places that cover a texel, the corner
    // from `gap` before it up to it. The disk is the same turned half
    // round, so its runs are read as they stand.
    under(&most, dw, &runs, (w, h), u8::MAX, u8::min)
}

/// A disk `d` texels across, centered in a box of its size: each row's
/// first texel and how many follow. Every row has one, and the disk is
/// the same mirrored either way.
fn disk(d: usize) -> Vec<(usize, usize)> {
    let middle = (d as f32 - 1.0) / 2.0;
    let radius = d as f32 / 2.0;
    (0..d)
        .map(|j| {
            let y = j as f32 - middle;
            let half = (radius * radius - y * y).max(0.0).sqrt();
            // The first texel whose center the circle covers.
            let first = (middle - half).ceil().max(0.0) as usize;
            (first, d - 2 * first)
        })
        .collect()
}

/// `of` (`u8::max` or `u8::min`) over the disk's `runs` with its box's
/// corner at each texel of an image `w` by `h`, from `src`, `sw` across
/// and larger than that by the disk's reach. `start` is what `of`
/// leaves every value as.
///
/// A run of any length is two that overlap of the power of two under
/// it, so the rows are first made into the results over runs of 1, 2,
/// 4... texels, and a disk of `d` rows costs two reads a row.
fn under(
    src: &[u8],
    sw: usize,
    runs: &[(usize, usize)],
    (w, h): (usize, usize),
    start: u8,
    of: impl Fn(u8, u8) -> u8 + Sync,
) -> Vec<u8> {
    let longest = runs.iter().map(|r| r.1).max().unwrap_or(1);
    let mut doubled: Vec<Vec<u8>> = vec![src.to_vec()];
    let mut len = 1;
    while len * 2 <= longest {
        let last = &doubled[doubled.len() - 1];
        let mut next = last.clone();
        next.par_chunks_mut(sw)
            .zip(last.par_chunks(sw))
            .for_each(|(out, row)| {
                for (o, &v) in out.iter_mut().zip(&row[len.min(sw)..]) {
                    *o = of(*o, v);
                }
            });
        doubled.push(next);
        len *= 2;
    }
    let mut out = vec![start; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
        for (j, &(first, len)) in runs.iter().enumerate() {
            let level = len.ilog2() as usize;
            let row = &doubled[level][(y + j) * sw..(y + j + 1) * sw];
            let a = &row[first..first + w];
            let b = &row[first + len - (1 << level)..][..w];
            for ((o, &a), &b) in out.iter_mut().zip(a).zip(b) {
                *o = of(*o, of(a, b));
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The closing by its definition: over every place the disk covers
    /// the texel from, the least of the greatest value it covers, the
    /// picture going on past its edges as it ends.
    fn slowly(mask: &[u8], w: usize, h: usize, gap: usize) -> Vec<u8> {
        let runs = disk(gap + 1);
        let at = |x: i64, y: i64| {
            mask[y.clamp(0, h as i64 - 1) as usize * w + x.clamp(0, w as i64 - 1) as usize]
        };
        let cells: Vec<(i64, i64)> = runs
            .iter()
            .enumerate()
            .flat_map(|(j, &(first, len))| (first..first + len).map(move |i| (i as i64, j as i64)))
            .collect();
        (0..w * h)
            .map(|k| {
                let (x, y) = ((k % w) as i64, (k / w) as i64);
                cells
                    .iter()
                    .map(|&(i, j)| {
                        let corner = (x - i, y - j);
                        cells
                            .iter()
                            .map(|&(i, j)| at(corner.0 + i, corner.1 + j))
                            .max()
                            .unwrap()
                    })
                    .min()
                    .unwrap()
            })
            .collect()
    }

    /// Values with runs of nothing in them, from a counter's hash.
    fn speckled(w: usize, h: usize, seed: u64) -> Vec<u8> {
        (0..(w * h) as u64)
            .map(|k| {
                let mut z = (k + seed * 1_000_003).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z ^= z >> 27;
                if z % 5 < 3 { 0 } else { (z >> 32) as u8 }
            })
            .collect()
    }

    fn from(w: usize, h: usize, on: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        (0..w * h).map(|k| on(k % w, k / w)).collect()
    }

    /// The quick way is the definition, at odd and even disks, on
    /// pictures wider and narrower than the disk.
    #[test]
    fn it_is_the_closing_by_its_definition() {
        for (w, h) in [(23, 17), (5, 19), (1, 9), (9, 1)] {
            for gap in 1..=9 {
                let mask = speckled(w, h, (w * 31 + gap) as u64);
                assert_eq!(
                    close_gaps(&mask, w, h, gap),
                    slowly(&mask, w, h, gap),
                    "{w} by {h}, a gap of {gap}"
                );
            }
        }
    }

    #[test]
    fn none_leaves_the_mask_to_the_bit() {
        let mask = speckled(40, 30, 7);
        assert_eq!(close_gaps(&mask, 40, 30, 0), mask);
        assert!(close_gaps(&[], 0, 0, 5).is_empty());
    }

    /// A slit as wide as asked is filled, upright, lying, and on the
    /// diagonal; one a texel wider is left as it was.
    #[test]
    fn a_gap_flanked_by_mask_is_filled_up_to_its_width() {
        let (w, h) = (80usize, 70usize);
        for gap in [1usize, 2, 3, 4, 7, 10] {
            let slit = |width: usize| {
                from(w, h, |x, _| {
                    if (30..30 + width).contains(&x) {
                        0
                    } else {
                        255
                    }
                })
            };
            let lying = |width: usize| {
                from(w, h, |_, y| {
                    if (30..30 + width).contains(&y) {
                        0
                    } else {
                        255
                    }
                })
            };
            for (name, made) in [
                ("upright", &slit as &dyn Fn(usize) -> Vec<u8>),
                ("lying", &lying),
            ] {
                let filled = close_gaps(&made(gap), w, h, gap);
                assert!(filled.iter().all(|&v| v == 255), "{name}, {gap}");
                let wider = made(gap + 1);
                assert_eq!(close_gaps(&wider, w, h, gap), wider, "{name}, {gap}");
            }
            // Across the diagonal, texels a and b of a slit are
            // (a - b) / sqrt 2 apart.
            let across = (gap as f32 * std::f32::consts::SQRT_2).floor() as usize;
            let leaning = from(w, h, |x, y| {
                if (60..60 + across).contains(&(x + y)) {
                    0
                } else {
                    255
                }
            });
            let filled = close_gaps(&leaning, w, h, gap);
            // Clear of the frame's edge, which it leaves aslant.
            let inside = |k: usize| {
                let (x, y) = (k % w, k / w);
                x.min(w - 1 - x).min(y).min(h - 1 - y) >= 2 * gap
            };
            let filled = (0..w * h).all(|k| !inside(k) || filled[k] == 255);
            assert!(filled, "leaning, {gap}");
        }
    }

    /// A hole inside the mask is filled, and one the disk fits in is not.
    #[test]
    fn a_hole_is_filled_when_the_disk_does_not_fit_in_it() {
        let hole = |r: f32| {
            from(60, 60, |x, y| {
                let d = (x as f32 - 29.5).hypot(y as f32 - 29.5);
                if d < r { 0 } else { 255 }
            })
        };
        assert!(close_gaps(&hole(4.0), 60, 60, 10).iter().all(|&v| v == 255));
        let large = close_gaps(&hole(12.0), 60, 60, 10);
        assert_eq!(large[30 * 60 + 30], 0, "its middle is still out");
    }

    /// An edge on open ground stays where it was, soft or hard, and a
    /// part alone does not grow.
    #[test]
    fn an_edge_on_open_ground_stays_where_it_is() {
        let ramp = from(60, 20, |x, _| ((x.clamp(20, 40) - 20) * 255 / 20) as u8);
        assert_eq!(close_gaps(&ramp, 60, 20, 12), ramp);
        let disc = from(60, 60, |x, y| {
            let d = (x as f32 - 29.5).hypot(y as f32 - 29.5);
            ((14.0 - d).clamp(0.0, 1.0) * 255.0) as u8
        });
        let grown = close_gaps(&disc, 60, 60, 6);
        let apart = disc.iter().zip(&grown).filter(|(a, b)| a != b).count();
        // The disk rolls round a circle drawn on texels, and fills the
        // corners of its steps.
        assert!(disc.iter().zip(&grown).all(|(a, b)| b >= a));
        assert!(apart < 90, "{apart} texels of its outline moved");
        assert_eq!(grown[30 * 60 + 10], 0, "nothing past it");
    }

    /// A gap takes what flanks it: between two parts at a half and at
    /// the whole it is filled to the lesser.
    #[test]
    fn a_gap_takes_the_lesser_of_what_flanks_it() {
        let mask = from(50, 9, |x, _| match x {
            0..=19 => 128,
            20..=24 => 0,
            _ => 255,
        });
        let filled = close_gaps(&mask, 50, 9, 5);
        assert!(
            (20..25).all(|x| filled[4 * 50 + x] == 128),
            "{:?}",
            &filled[4 * 50 + 18..4 * 50 + 28]
        );
    }

    /// At the frame's edge: a strip between the mask and the edge is
    /// not flanked by mask and stays out, and a slit running off the
    /// picture is filled all the way.
    #[test]
    fn the_frames_edge_does_not_flank_a_gap() {
        let strip = from(40, 40, |x, _| if x < 4 { 0 } else { 255 });
        assert_eq!(close_gaps(&strip, 40, 40, 8), strip);
        let slit = from(40, 40, |x, _| if (18..22).contains(&x) { 0 } else { 255 });
        assert!(close_gaps(&slit, 40, 40, 4).iter().all(|&v| v == 255));
    }
}
