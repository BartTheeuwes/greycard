//! Highlight reconstruction before the demosaic: "inpaint opposed".
//!
//! Ported from darktable's `src/iop/hlreconstruct/opposed.c` and the
//! shared `_calc_refavg` in `segbased.c` (darktable 4.0 onwards),
//! GPL-3.0-or-later, copyright the darktable developers. The algorithm
//! was developed by Hanno Schwalm with garagecoder and Iain of the G'MIC
//! team. The method and its constants are theirs; the buffers and the
//! threading are ours.
//!
//! The observation behind it: for a clipped photosite, the mean of the
//! two other colors in its 3x3 neighborhood (taken in cube-root space,
//! the "opposed" average) is a good estimate in most images, for small
//! speculars and large areas alike. A per-channel chrominance offset,
//! measured on unclipped photosites right next to the clipped ones, then
//! removes the color cast that plain averaging would leave.
//!
//! Runs on the white-balanced mosaic, where channel `c` saturates at its
//! gain times the frame's headroom over its white (one for most
//! cameras; see `crate::raw::Levels::headroom`). Nothing here decides
//! what to do with values above that afterwards; that is
//! [`super::develop`]'s ceiling.
//!
//! One departure: where every photosite in the 3x3 neighborhood is
//! clipped there is nothing to reconstruct from, and the opposed average
//! would leave a cast toward the highest-gain channel. The reference
//! leaves that to the tone mapper; this engine has none, so such
//! photosites go to neutral at the brightest channel's clip level.

use std::borrow::Cow;

use rayon::prelude::*;

use crate::error::{Error, Result};
use crate::raw::CfaPattern;

/// The reference treats a photosite this close to its clip level as
/// clipped, to catch sensors that soften just below saturation.
pub const CLIP_MAGIC: f32 = 0.987;
/// Photosites darker than this fraction of the clip level do not vote on
/// the chrominance offset.
const LOW_CLIP: f32 = 0.2;
/// Fewer votes than this and the offset is left at zero.
const MIN_VOTES: usize = 100;

/// What reconstruction found and did.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HighlightStats {
    /// Photosites at or above their channel's clip level.
    pub clipped: usize,
    /// The chrominance offset added to the opposed average, per channel.
    pub chrominance: [f32; 3],
    /// How many unclipped photosites near clipped ones voted, per channel.
    pub votes: [usize; 3],
}

/// Reconstruct clipped photosites. `samples` are one per pixel, levels
/// normalized and white balance applied; `clips` is the level at which
/// each channel is treated as saturated, normally the gains times
/// [`CLIP_MAGIC`]. Returns the new mosaic, or `samples` borrowed where
/// nothing is clipped, and what was measured.
pub fn inpaint_opposed<'a>(
    samples: &'a [f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    clips: [f32; 3],
) -> Result<(Cow<'a, [f32]>, HighlightStats)> {
    let mosaic = Mosaic::<false>::new(samples, width, height, pattern, clips, [f32::INFINITY; 3])?;
    let Some(measured) = mosaic.measure() else {
        return Ok((Cow::Borrowed(samples), HighlightStats::default()));
    };
    let mut out = vec![0.0f32; width * height];
    out.par_chunks_mut(width)
        .zip(samples.par_chunks(width))
        .enumerate()
        .for_each(|(y, (row, line))| {
            row.copy_from_slice(line);
            for (x, _) in mosaic.flagged(&measured.mask, y) {
                if let Some(v) = mosaic.filled(x, y, &measured) {
                    row[x] = v;
                }
            }
        });
    Ok((Cow::Owned(out), measured.stats))
}

/// [`inpaint_opposed`] of the mosaic each of whose photosites is cut
/// at `cut` for its color, given only where it rebuilds: each
/// photosite at or over its clip and the value it takes, in index
/// order. Every other photosite of that mosaic is the cut sample.
/// What the develop with headroom reads the reconstruction without it
/// by, with no second mosaic made: to the bit what
/// [`inpaint_opposed`] makes of the cut mosaic there.
pub fn opposed_sites(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    clips: [f32; 3],
    cut: [f32; 3],
) -> Result<(Vec<(u32, f32)>, HighlightStats)> {
    let mosaic = Mosaic::<true>::new(samples, width, height, pattern, clips, cut)?;
    let Some(measured) = mosaic.measure() else {
        return Ok((Vec::new(), HighlightStats::default()));
    };
    let rows: Vec<Vec<(u32, f32)>> = (0..height)
        .into_par_iter()
        .map(|y| {
            mosaic
                .flagged(&measured.mask, y)
                .filter_map(|(x, _)| {
                    let v = mosaic.filled(x, y, &measured)?;
                    Some(((y * width + x) as u32, v))
                })
                .collect()
        })
        .collect();
    Ok((rows.concat(), measured.stats))
}

/// The reference's dilation footprint: the full 3x3, then a ring out to
/// three blocks with the corners cut.
const DILATION: [(isize, isize); 45] = [
    (0, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
    (-2, -3),
    (-1, -3),
    (0, -3),
    (1, -3),
    (2, -3),
    (-3, -2),
    (-2, -2),
    (-1, -2),
    (0, -2),
    (1, -2),
    (2, -2),
    (3, -2),
    (-3, -1),
    (-2, -1),
    (2, -1),
    (3, -1),
    (-3, 0),
    (-2, 0),
    (2, 0),
    (3, 0),
    (-3, 1),
    (-2, 1),
    (2, 1),
    (3, 1),
    (-3, 2),
    (-2, 2),
    (-1, 2),
    (0, 2),
    (1, 2),
    (2, 2),
    (3, 2),
    (-2, 3),
    (-1, 3),
    (0, 3),
    (1, 3),
    (2, 3),
];

/// Dilate each channel's bit of a `mw` by `mh` block mask over
/// [`DILATION`]; the outer three blocks stay as they are.
fn dilate(mask: &[u8], mw: usize, mh: usize) -> Vec<u8> {
    let mut out = mask.to_vec();
    if mw <= 6 || mh <= 6 {
        return out;
    }
    out.par_chunks_mut(mw)
        .enumerate()
        .skip(3)
        .take(mh - 6)
        .for_each(|(by, row)| {
            let near = &mask[(by - 3) * mw..(by + 4) * mw];
            if near.iter().all(|&m| m == 0) {
                return;
            }
            let row = &mut row[3..mw - 3];
            // An offset at a time over the whole row, which vectorizes.
            for (dx, dy) in DILATION {
                let at = (by as isize + dy) as usize * mw + (3 + dx) as usize;
                for (o, m) in row.iter_mut().zip(&mask[at..]) {
                    *o |= m;
                }
            }
        });
    out
}

/// The color index of every photosite of a row, for each row of an RGB
/// pattern: a read a photosite, where [`CfaPattern::color_at`] divides
/// twice. Shared with [`super::segments`].
pub(crate) struct ColorRows {
    width: usize,
    period: usize,
    colors: Vec<u8>,
}

impl ColorRows {
    /// `pattern` must be RGB.
    pub(crate) fn new(pattern: &CfaPattern, width: usize) -> Self {
        let colors = (0..pattern.height)
            .flat_map(|y| (0..width).map(move |x| (y, x)))
            .map(|(y, x)| {
                let c = pattern.color_at(y, x).rgb_index();
                c.expect("RGB pattern checked by the caller") as u8
            })
            .collect();
        Self {
            width,
            period: pattern.height,
            colors,
        }
    }

    /// The colors along sensor row `y`.
    #[inline]
    pub(crate) fn row(&self, y: usize) -> &[u8] {
        &self.colors[(y % self.period) * self.width..][..self.width]
    }
}

/// The opposed average at photosite `(x, y)` of color `c` in cube-root
/// space: per-channel means of the 3x3 neighborhood, cube-rooted, the
/// mean of the two other channels. Shared with [`super::segments`].
pub(crate) fn opposed_root(
    samples: &[f32],
    width: usize,
    height: usize,
    colors: &ColorRows,
    x: usize,
    y: usize,
    c: usize,
) -> f32 {
    let mut sum = [0.0f32; 3];
    let mut cnt = [0u32; 3];
    for ny in y.saturating_sub(1)..(y + 2).min(height) {
        let colors = colors.row(ny);
        for nx in x.saturating_sub(1)..(x + 2).min(width) {
            let k = usize::from(colors[nx]);
            sum[k] += samples[ny * width + nx].max(0.0);
            cnt[k] += 1;
        }
    }
    let mean = |k: usize| {
        if cnt[k] > 0 {
            (sum[k] / cnt[k] as f32).cbrt()
        } else {
            0.0
        }
    };
    0.5 * (mean((c + 1) % 3) + mean((c + 2) % 3))
}

/// What [`Mosaic::measure`] found.
struct Measured {
    stats: HighlightStats,
    /// The level an all-clipped neighborhood takes.
    white: f32,
    /// A bit per channel for each 3x3 block of photosites: set where
    /// one of that channel is clipped.
    mask: Vec<u8>,
}

/// The mosaic with what the reconstruction needs to know about it.
/// `CUT` false reads the samples as they are, and the reads cost what
/// they did before there was a cut.
struct Mosaic<'a, const CUT: bool> {
    samples: &'a [f32],
    width: usize,
    height: usize,
    colors: ColorRows,
    clips: [f32; 3],
    /// Each color's sample is read cut here: infinite for the mosaic
    /// as it is.
    cut: [f32; 3],
}

impl<'a, const CUT: bool> Mosaic<'a, CUT> {
    fn new(
        samples: &'a [f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        clips: [f32; 3],
        cut: [f32; 3],
    ) -> Result<Self> {
        if !pattern.is_rgb() {
            return Err(Error::Unsupported(format!(
                "highlight reconstruction needs an RGB pattern, got {pattern:?}"
            )));
        }
        if samples.len() != width * height {
            return Err(Error::Unsupported(format!(
                "{width}x{height} mosaic with {} samples",
                samples.len()
            )));
        }
        Ok(Self {
            samples,
            width,
            height,
            colors: ColorRows::new(pattern, width),
            clips,
            cut,
        })
    }

    /// The sample `v`, of color `c`, cut. A NaN passes as it is.
    #[inline]
    fn read(&self, v: f32, c: usize) -> f32 {
        if CUT && v > self.cut[c] {
            self.cut[c]
        } else {
            v
        }
    }

    /// The photosites of row `y` whose own channel is set in their
    /// block of `grid`, left to right, each with its color.
    #[inline]
    fn flagged<'g>(
        &'g self,
        grid: &'g [u8],
        y: usize,
    ) -> impl Iterator<Item = (usize, usize)> + 'g {
        let mw = self.width.div_ceil(3);
        let colors = self.colors.row(y);
        grid[(y / 3) * mw..][..mw]
            .iter()
            .enumerate()
            .filter(|&(_, &bits)| bits != 0)
            .flat_map(move |(bx, &bits)| {
                (3 * bx..(3 * bx + 3).min(self.width))
                    .map(|x| (x, usize::from(colors[x])))
                    .filter(move |&(_, c)| bits >> c & 1 != 0)
            })
    }

    /// The clipped count, the votes, and the chrominance offset, the
    /// level an all-clipped neighborhood takes, and where the clipped
    /// photosites are; `None` when nothing is clipped.
    fn measure(&self) -> Option<Measured> {
        let (width, height, clips) = (self.width, self.height, self.clips);

        // Clipped mask per channel on a grid of 3x3 blocks.
        let mw = width.div_ceil(3);
        let mh = height.div_ceil(3);
        // A row of blocks at a time, in parallel; the count is a sum
        // of whole numbers, the same however the rows are shared.
        let mut mask = vec![0u8; mw * mh];
        let clipped: usize = mask
            .par_chunks_mut(mw)
            .enumerate()
            .map(|(by, row)| {
                let mut n = 0;
                for y in 3 * by..(3 * by + 3).min(height) {
                    let line = &self.samples[y * width..(y + 1) * width];
                    for (x, (&v, &c)) in line.iter().zip(self.colors.row(y)).enumerate() {
                        let c = usize::from(c);
                        if self.read(v, c) >= clips[c] {
                            row[x / 3] |= 1 << c;
                            n += 1;
                        }
                    }
                }
                n
            })
            .sum();
        if clipped == 0 {
            return None;
        }
        let mut stats = HighlightStats {
            clipped,
            ..Default::default()
        };

        // Dilate each channel's mask by about three blocks so the
        // photosites just outside the clipped area are found.
        let dilated = dilate(&mask, mw, mh);

        // Chrominance offset: unclipped photosites near clipped ones,
        // the difference between what they read and what the opposed
        // average would have guessed. Each row sums its own in parallel
        // and the rows are added in order, so the offset is the same to
        // the bit however the threads shared them.
        let lo = clips.map(|c| LOW_CLIP * c);
        let rows = (0..height).into_par_iter().map(|y| {
            let mut sums = [0.0f64; 3];
            let mut votes = [0usize; 3];
            for (x, c) in self.flagged(&dilated, y) {
                let v = self.read(self.samples[y * width + x], c);
                if v > lo[c] && v < clips[c] {
                    let (ref_avg, _) = self.refavg(x, y, c);
                    sums[c] += f64::from(v - ref_avg);
                    votes[c] += 1;
                }
            }
            (sums, votes)
        });
        let (sums, votes) = super::sum::in_order(
            rows,
            ([0.0f64; 3], [0usize; 3]),
            |(mut s, mut v), (row_sums, row_votes)| {
                for c in 0..3 {
                    s[c] += row_sums[c];
                    v[c] += row_votes[c];
                }
                (s, v)
            },
        );
        for c in 0..3 {
            stats.votes[c] = votes[c];
            stats.chrominance[c] = if votes[c] > MIN_VOTES {
                (sums[c] / votes[c] as f64) as f32
            } else {
                0.0
            };
        }
        let white = clips.iter().copied().fold(0.0f32, f32::max) / CLIP_MAGIC;
        Some(Measured { stats, white, mask })
    }

    /// The value the photosite at `(x, y)` is rebuilt at: never below
    /// what it reads, a neighborhood with nothing unclipped in it at
    /// neutral white; `None` for one under its clip, which stands.
    #[inline]
    fn filled(&self, x: usize, y: usize, measured: &Measured) -> Option<f32> {
        let c = usize::from(self.colors.row(y)[x]);
        let v = self.read(self.samples[y * self.width + x], c);
        if v >= self.clips[c] {
            let (ref_avg, all_clipped) = self.refavg(x, y, c);
            Some(if all_clipped {
                measured.white
            } else {
                v.max(ref_avg + measured.stats.chrominance[c])
            })
        } else {
            None
        }
    }

    /// The opposed average at a photosite of color `c`: per-channel
    /// means of the 3x3 neighborhood in cube-root space, the mean of
    /// the two other channels, cubed back. Also reports whether every
    /// photosite in the neighborhood was clipped.
    #[inline]
    fn refavg(&self, x: usize, y: usize, c: usize) -> (f32, bool) {
        let mut sum = [0.0f32; 3];
        let mut cnt = [0u32; 3];
        let mut all_clipped = true;
        for ny in y.saturating_sub(1)..(y + 2).min(self.height) {
            let near = x.saturating_sub(1)..(x + 2).min(self.width);
            let line = &self.samples[ny * self.width..][..self.width];
            for (&v, &k) in line[near.clone()].iter().zip(&self.colors.row(ny)[near]) {
                let k = usize::from(k);
                let v = self.read(v, k);
                all_clipped &= v >= self.clips[k];
                sum[k] += v.max(0.0);
                cnt[k] += 1;
            }
        }
        let mean = |k: usize| {
            if cnt[k] > 0 {
                (sum[k] / cnt[k] as f32).cbrt()
            } else {
                0.0
            }
        };
        let root = match c {
            0 => 0.5 * (mean(1) + mean(2)),
            1 => 0.5 * (mean(0) + mean(2)),
            _ => 0.5 * (mean(0) + mean(1)),
        };
        (root * root * root, all_clipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::CfaColor;

    fn mosaic(width: usize, height: usize, f: impl Fn(usize, usize, usize) -> f32) -> Vec<f32> {
        let p = CfaPattern::rggb();
        (0..width * height)
            .map(|i| {
                let (x, y) = (i % width, i / width);
                f(x, y, p.color_at(y, x).rgb_index().unwrap())
            })
            .collect()
    }

    /// The sites read through a cut are, to the bit, what the opposed
    /// rebuild makes of the mosaic cut there, and every other photosite
    /// of it is the cut sample: no second mosaic needed.
    #[test]
    fn the_sites_through_a_cut_are_the_cut_mosaics_rebuild() {
        let (w, h) = (90, 72);
        let cfa = mosaic(w, h, |x, y, c| {
            let ramp = 0.3 + 1.6 * x as f32 / w as f32 + 0.03 * ((x * 7 + y * 5) % 9) as f32;
            ramp * [1.9, 1.0, 2.6][c] * [0.6, 1.0, 0.4][c]
        });
        let gains = [1.9f32, 1.0, 2.6];
        let clips = gains.map(|g| g * CLIP_MAGIC);
        let p = CfaPattern::rggb();
        let cut: Vec<f32> = (0..w * h)
            .map(|i| {
                let c = p.color_at(i / w, i % w).rgb_index().unwrap();
                cfa[i].min(gains[c])
            })
            .collect();
        assert!(cfa.iter().zip(&cut).any(|(a, b)| a != b));
        let (want, want_stats) = inpaint_opposed(&cut, w, h, &p, clips).unwrap();
        let (sites, stats) = opposed_sites(&cfa, w, h, &p, clips, gains).unwrap();
        assert_eq!(stats, want_stats);
        assert!(sites.len() > 100, "{} sites", sites.len());
        assert!(stats.chrominance.iter().any(|&c| c != 0.0), "{stats:?}");
        let mut made = cut.clone();
        for &(i, v) in &sites {
            made[i as usize] = v;
        }
        assert!(
            made.iter()
                .zip(want.iter())
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
        assert!(sites.windows(2).all(|s| s[0].0 < s[1].0));
        // Nothing at the clip, no sites.
        let dim: Vec<f32> = cfa.iter().map(|v| v * 0.1).collect();
        assert!(
            opposed_sites(&dim, w, h, &p, clips, gains)
                .unwrap()
                .0
                .is_empty()
        );
    }

    #[test]
    fn dilation_footprint_matches_the_reference_shape() {
        assert_eq!(DILATION.len(), 45);
        let mut seen = std::collections::HashSet::new();
        for d in DILATION {
            assert!(seen.insert(d), "{d:?} twice");
            assert!(d.0.abs() <= 3 && d.1.abs() <= 3);
            assert!(d.0.abs() + d.1.abs() < 6, "corner {d:?} should be cut");
        }
    }

    /// The row at a time dilation is the footprint read block by block,
    /// the three channels apart, down to grids too small to dilate.
    #[test]
    fn dilation_is_the_footprint_block_by_block() {
        for (mw, mh) in [(31, 23), (7, 7), (6, 9), (9, 6), (2, 2)] {
            let mask: Vec<u8> = (0..mw * mh)
                .map(|i| match i * 37 % 101 {
                    0 => 1,
                    1 => 2,
                    2 => 6,
                    _ => 0,
                })
                .collect();
            let want: Vec<u8> = (0..mw * mh)
                .map(|i| {
                    let (x, y) = ((i % mw) as isize, (i / mw) as isize);
                    let inside = |v: isize, n: usize| v >= 3 && v < n as isize - 3;
                    if !inside(x, mw) || !inside(y, mh) {
                        return mask[i];
                    }
                    DILATION.iter().fold(0, |bits, (dx, dy)| {
                        bits | mask[(y + dy) as usize * mw + (x + dx) as usize]
                    })
                })
                .collect();
            assert_eq!(dilate(&mask, mw, mh), want, "{mw}x{mh}");
        }
    }

    #[test]
    fn unclipped_images_pass_through() {
        let cfa = mosaic(30, 30, |x, _, c| {
            [0.6, 0.9, 0.4][c] * (0.5 + x as f32 / 60.0)
        });
        let (out, stats) =
            inpaint_opposed(&cfa, 30, 30, &CfaPattern::rggb(), [2.0, 1.0, 2.0]).unwrap();
        assert!(matches!(out, Cow::Borrowed(_)), "a copy of the frame");
        assert_eq!(out, cfa);
        assert_eq!(stats.clipped, 0);
    }

    #[test]
    fn clipped_green_takes_the_opposed_average() {
        // Gains (2, 1, 2): red and blue at 1.2 are unclipped, green sits at
        // its clip of 1.0. No unclipped green anywhere, so no offset.
        let cfa = mosaic(30, 30, |_, _, c| [1.2, 1.0, 1.2][c]);
        let (out, stats) =
            inpaint_opposed(&cfa, 30, 30, &CfaPattern::rggb(), [2.0, 1.0, 2.0]).unwrap();
        assert_eq!(stats.clipped, 450);
        assert_eq!(stats.chrominance, [0.0; 3]);
        for (i, v) in out.iter().enumerate() {
            assert!((v - 1.2).abs() < 1e-4, "{i}: {v}");
        }
    }

    #[test]
    fn fully_clipped_neighborhoods_go_to_neutral_at_the_ceiling() {
        let gains = [2.0f32, 1.0, 4.0];
        let clips = gains.map(|g| g * CLIP_MAGIC);
        let cfa = mosaic(30, 30, |_, _, c| gains[c]);
        let (out, _) = inpaint_opposed(&cfa, 30, 30, &CfaPattern::rggb(), clips).unwrap();
        assert!(
            out.iter().all(|v| (v - 4.0).abs() < 1e-5),
            "{:?}",
            &out[..8]
        );
        let cfa = mosaic(4, 4, |_, _, c| gains[c]);
        let (out, _) = inpaint_opposed(&cfa, 4, 4, &CfaPattern::rggb(), clips).unwrap();
        assert!(out.iter().all(|v| (v - 4.0).abs() < 1e-5), "{out:?}");
    }

    #[test]
    fn chrominance_offset_is_measured_next_to_the_clipped_area() {
        // A ramp in red and blue; green is always red minus 0.1 but clips
        // at 1.0 on the right. The offset should come out near -0.1 and the
        // reconstructed green should follow the ramp.
        let (w, h) = (120, 60);
        let ramp = |x: usize| 0.6 + 0.8 * x as f32 / (w - 1) as f32;
        let cfa = mosaic(w, h, |x, _, c| match c {
            1 => (ramp(x) - 0.1).min(1.0),
            _ => ramp(x),
        });
        let (out, stats) =
            inpaint_opposed(&cfa, w, h, &CfaPattern::rggb(), [2.0, 1.0, 2.0]).unwrap();
        assert!(stats.votes[1] > MIN_VOTES, "{:?}", stats.votes);
        assert!(
            (stats.chrominance[1] + 0.1).abs() < 0.02,
            "{:?}",
            stats.chrominance
        );
        let p = CfaPattern::rggb();
        for y in 10..h - 10 {
            for x in w - 20..w - 5 {
                if p.color_at(y, x) != CfaColor::Green {
                    continue;
                }
                let want = ramp(x) - 0.1;
                let got = out[y * w + x];
                assert!((got - want).abs() < 0.03, "({x},{y}) got {got} want {want}");
            }
        }
    }
}
