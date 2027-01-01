//! Whether a mosaic's noise comes in clumps, color by color, and how
//! much louder it is at their scale than the noise measure reads.
//!
//! The noise measure ([`super::noise`]) and both denoisers take each
//! photosite's noise as its own. Some raws at the top of a camera's ISO
//! range are not so: a photosite shares some of its noise with the next
//! ones of its color, in soft clumps 4 to 16 pixels wide, in blue most.
//! The measure reads a site against those same neighbors, so what they
//! share cancels and it reads low; the denoisers then take the fine
//! grain and keep the clumps as detail, blotches of color (issue 1199).
//!
//! We read each color three ways, each on the scale where white noise
//! reads the same whatever its strength: a site against its four
//! neighbors of its color, as the noise measure has it; a site against
//! the four twice as far, where little is shared ([`Clumps::site`] is
//! the second over the first); and the mean of a cell of four by four
//! sites (8 pixels) against the four cells round it
//! ([`Clumps::coarse`], over the first).
//!
//! Clumps read more at the cells, and so does texture, which a raw
//! always has. What tells them apart on a noisy frame is the site: from
//! one neighbor to the next but one texture changes by little beside
//! the noise, and noise its neighbors share by much. So a color is
//! clumped where both read over what white noise and texture do, and
//! its excess at the cells is taken only as far as the site bears it
//! out ([`REACH`]). A repeating texture, stripes or a weave a few sites
//! wide, reads so too, but it moves the colors together, and noise does
//! not ([`Clumps::together`]). Only the flattest tiles of each level are
//! read, and a color's are chosen by the others: chosen by its own, or
//! by the other green, whose noise green shares, they would be the ones
//! whose noise happened to be low. Ours, not a port.

use rayon::prelude::*;

use super::noise::{CLIP, NoiseModel, level_bin};
use crate::raw::CfaPattern;

/// Each of what follows is a band, a reading that says no at one end and
/// yes at the other, and the raise comes in over it: a burst whose
/// frames fall on both sides of a step would change its grain from one
/// to the next.
type Band = [f32; 2];
/// The green noise at mid grey, before white balance, over which a frame
/// is looked at: fine texture passes for clumps where the noise is too
/// low to cover it. The first frame of issue 1199, at ISO 51200, reads
/// 0.037, and the quietest with clumps, at 12800, 0.0186.
pub const NOISY_SIGMA: Band = [0.012, 0.016];
/// What a clumped color reads at the site ...
pub const SITE_SHARES: Band = [1.03, 1.07];
/// ... and at the cells.
pub const CLUMPED: Band = [1.1, 1.2];
/// Where a color's cells move with the other colors' this much, what
/// they read is texture, and nothing is raised; under half of it,
/// everything is. The frame of issue 1199 reads 0.02 at most, and
/// stripes that pass the other readings 0.4 and more.
pub const TOGETHER: f32 = 0.2;
/// The most of an excess at the cells there is to one at the site: a
/// short, soft filter gives about four to five of it.
pub const REACH: f32 = 5.0;
/// The most a color's variance is raised by: past two and a half times
/// the denoisers were not tried, and flatten more than they clear.
pub const MOST_RAISED: f32 = 2.5;

/// A cell's side in sites of one color, and in pixels.
const CELL: usize = 4;
const CELL_PX: usize = 2 * CELL;
/// A tile's side in cells: 32 pixels.
const TILE: usize = 4;
/// The tiles of one level needed to read it: its flattest quarter is
/// then 512 cells or more, which read a variance to about 6%.
const MIN_TILES: usize = 128;
/// The level bins, the noise fit's.
const BINS: usize = super::noise::BINS;

/// What the mosaic's noise is at the scale of the clumps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clumps {
    /// Per channel: the noise's variance a site as the cells show it,
    /// over what the sites show against their neighbors. 1 for white
    /// noise.
    pub coarse: [f32; 3],
    /// Per channel: a site's own variance over the same. A little over
    /// 1 where its neighbors share its noise.
    pub site: [f32; 3],
    /// Per channel: how far its cells move with the other colors' or
    /// against them (the size of the correlation of what each cell
    /// differs from those round it by, red and blue against green, green
    /// against the two). About 0 for noise, and toward 1 for a texture
    /// that outweighs it, gray or of opposed colors.
    pub together: [f32; 3],
    /// The tiles read, over every level.
    pub tiles: usize,
}

impl Clumps {
    /// What each channel's variance is raised by on a frame whose green
    /// noise at mid grey is `sigma`.
    pub fn raise(&self, sigma: f32) -> [f32; 3] {
        std::array::from_fn(|c| {
            let borne = 1.0 + REACH * (self.site[c] - 1.0);
            let most = self.coarse[c].min(borne).min(MOST_RAISED);
            let sure = along(sigma, NOISY_SIGMA)
                * along(self.site[c], SITE_SHARES)
                * along(self.coarse[c], CLUMPED)
                * (1.0 - along(self.together[c], [TOGETHER / 2.0, TOGETHER]));
            1.0 + (most - 1.0).max(0.0) * sure
        })
    }

    /// The share a photosite has of each channel's variance `raised`:
    /// what an inverse transform is to correct for. All of it where
    /// nothing was raised.
    pub fn share(&self, raised: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|c| {
            if raised[c] > 1.0 {
                (self.site[c].max(1.0) / raised[c]).min(1.0)
            } else {
                1.0
            }
        })
    }
}

/// How far along `band` a reading is, 0 to 1.
fn along(v: f32, [no, yes]: Band) -> f32 {
    ((v - no) / (yes - no)).clamp(0.0, 1.0)
}

/// Whether a frame of this noise is looked at at all.
pub fn is_noisy(model: &NoiseModel) -> bool {
    model.sigma(1, super::noise::MID_GREY) > NOISY_SIGMA[0]
}

/// One cell of one of the mosaic's four planes: its mean, its sites'
/// summed squared residuals against their neighbors one and two sites
/// away, and whether anything in it is clipped (its mean is then NaN).
#[derive(Clone, Copy)]
struct Cell {
    mean: f32,
    near: f32,
    far: f32,
}

/// The planes of a Bayer quad as they are read: red, blue, and the two
/// greens from here.
const RED: usize = 0;
const BLUE: usize = 1;
const GREEN: usize = 2;

/// Read a Bayer mosaic's noise at two scales. `samples` as
/// [`super::noise::estimate_noise`] takes them. `None` for another
/// pattern, or a frame with no level of enough unclipped tiles.
pub fn measure(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
) -> Option<Clumps> {
    if !super::noise::is_bayer(pattern) {
        return None;
    }
    // Where each plane's first site lies in the quad.
    let mut at = [(0usize, 0usize); 4];
    let mut greens = 0;
    for (y, x) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        match pattern.color_at(y, x).rgb_index()? {
            0 => at[RED] = (y, x),
            2 => at[BLUE] = (y, x),
            _ => {
                at[GREEN + greens] = (y, x);
                greens += 1;
            }
        }
    }
    let (cw, ch) = (width / CELL_PX, height / CELL_PX);
    if cw < TILE + 2 || ch < TILE + 2 {
        return None;
    }
    let cell = |cx: usize, cy: usize| -> [Cell; 4] {
        std::array::from_fn(|p| {
            let (dy, dx) = at[p];
            let (mut sum, mut near, mut far) = (0f32, 0f32, 0f32);
            for y in (cy * CELL_PX + dy..(cy + 1) * CELL_PX).step_by(2) {
                for x in (cx * CELL_PX + dx..(cx + 1) * CELL_PX).step_by(2) {
                    let i = y * width + x;
                    let v = samples[i];
                    sum += if v >= CLIP { f32::NAN } else { v };
                    let off = |d: usize| {
                        let r = v
                            - (samples[i - d]
                                + samples[i + d]
                                + samples[i - d * width]
                                + samples[i + d * width])
                                * 0.25;
                        r * r
                    };
                    near += off(2);
                    far += off(4);
                }
            }
            Cell {
                mean: sum / (CELL * CELL) as f32,
                near,
                far,
            }
        })
    };
    // The cells off the frame's edge, a row of them at a time.
    let (iw, ih) = (cw - 2, ch - 2);
    let cells: Vec<[Cell; 4]> = (0..iw * ih)
        .into_par_iter()
        .with_min_len(iw)
        .map(|i| cell(i % iw + 1, i / iw + 1))
        .collect();

    // A tile: its level, per plane its summed squares at the sites, two
    // sites off, and at the cells, and the cells' summed products: red
    // with green, blue with green, and green with itself, the two greens
    // as one.
    type Tile = (f32, [[f64; 3]; 4], [f64; 3]);
    let tile = |tx: usize, ty: usize| -> Option<Tile> {
        let mut sums = [[0f64; 3]; 4];
        let mut with = [0f64; 3];
        let mut level = 0f32;
        for cy in ty..ty + TILE {
            for cx in tx..tx + TILE {
                let i = cy * iw + cx;
                level += cells[i][GREEN].mean + cells[i][GREEN + 1].mean;
                let mut off = [0f64; 4];
                for (p, sum) in sums.iter_mut().enumerate() {
                    let c = cells[i][p];
                    let r = c.mean
                        - (cells[i - 1][p].mean
                            + cells[i + 1][p].mean
                            + cells[i - iw][p].mean
                            + cells[i + iw][p].mean)
                            * 0.25;
                    sum[0] += f64::from(c.near);
                    sum[1] += f64::from(c.far);
                    off[p] = f64::from(r) * (CELL * CELL) as f64;
                    sum[2] += off[p] * off[p];
                }
                let green = (off[GREEN] + off[GREEN + 1]) / 2.0;
                with[0] += off[RED] * green;
                with[1] += off[BLUE] * green;
                with[2] += green * green;
            }
        }
        let level = level / (2 * TILE * TILE) as f32;
        // One clipped cell, in the tile or beside it, and it is not one.
        sums.iter()
            .all(|s| s[2].is_finite())
            .then_some((level, sums, with))
    };
    let (tw, th) = ((iw - 2) / TILE, (ih - 2) / TILE);
    let tiles: Vec<Tile> = (0..tw * th)
        .into_par_iter()
        .filter_map(|i| tile(i % tw * TILE + 1, i / tw * TILE + 1))
        .collect();

    let mut bins: Vec<Vec<Tile>> = vec![Vec::new(); BINS];
    for t in tiles {
        bins[level_bin(t.0)].push(t);
    }
    // Each level's reading at the cells, two sites off, and across the
    // colors, and how many tiles it rests on.
    type Level = ([[f32; 3]; 3], usize);
    let mut levels: Vec<Level> = Vec::new();
    for mut bin in bins {
        if bin.len() < MIN_TILES {
            continue;
        }
        let quiet = bin.len() / 4;
        // The flattest by `by`'s planes, read in `of`'s.
        let mut over = |by: [usize; 2], of: &[usize]| -> [f32; 3] {
            let rough = |t: &Tile| t.1[by[0]][2] + t.1[by[1]][2];
            bin.select_nth_unstable_by(quiet, |a, b| rough(a).total_cmp(&rough(b)));
            let sum = |k: usize| -> f64 {
                let tile = |t: &Tile| of.iter().map(|&p| t.1[p][k]).sum::<f64>();
                bin[..quiet].iter().map(tile).sum()
            };
            let near = sum(0);
            if near <= 0.0 {
                return [1.0, 1.0, 0.0];
            }
            let add = |f: &dyn Fn(&Tile) -> f64| bin[..quiet].iter().map(f).sum::<f64>();
            let green = add(&|t| t.2[2]);
            let with = |p: usize| {
                let own = add(&|t| t.1[p][2]);
                // Against each other is together too: red and cyan stripes.
                add(&|t| t.2[p]).abs() / (own * green).sqrt().max(f64::MIN_POSITIVE)
            };
            let together = match of {
                [p] => with(*p),
                _ => (with(RED) + with(BLUE)) / 2.0,
            };
            [sum(2) / near, sum(1) / near, together].map(|v| v as f32)
        };
        let greens = [GREEN, GREEN + 1];
        let (red, blue) = (over(greens, &[RED]), over(greens, &[BLUE]));
        let green = over([RED, BLUE], &greens);
        let read = |k: usize| [red[k], green[k], blue[k]];
        levels.push(([read(0), read(1), read(2)], quiet));
    }
    let tiles: usize = levels.iter().map(|l| l.1).sum();
    if tiles == 0 {
        return None;
    }
    // The level a quarter of the way up, by tiles: three quarters of what
    // the frame holds says as much or more. At some levels a frame is
    // texture in its flattest tiles too, and those say nothing of the
    // noise. For the site, which texture moves by little, and across the
    // colors, the middle one.
    let part = |of: &dyn Fn(&Level) -> f32, share: f64| {
        let mut v: Vec<(f32, usize)> = levels.iter().map(|l| (of(l), l.1)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut seen = 0;
        for &(r, n) in &v {
            seen += n;
            if seen as f64 >= share * tiles as f64 {
                return r;
            }
        }
        v[v.len() - 1].0
    };
    Some(Clumps {
        coarse: std::array::from_fn(|c| part(&|l| l.0[0][c], 0.25)),
        site: std::array::from_fn(|c| part(&|l| l.0[1][c], 0.5)),
        together: std::array::from_fn(|c| part(&|l| l.0[2][c], 0.5)),
        tiles,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::noise::tests::{Gauss, noisy};
    use super::super::noise::{MID_GREY, NoiseEstimate, estimate_noise};
    use super::*;

    /// A frame at ISO 51200's noise: 139 electrons at the white.
    pub const LOUD: NoiseModel = NoiseModel {
        a: [7.2e-3; 3],
        b: [6e-5; 3],
    };
    /// And 1000 at the white, about the least that is looked at.
    const FAINT: NoiseModel = NoiseModel {
        a: [1e-3; 3],
        b: [9e-6; 3],
    };
    /// Red's, green's, and blue's weights over their neighbors, side and
    /// corner, that read as the frame in issue 1199 does: 1.39, 1.33,
    /// and 1.77 at the cells, and 1.08, 1.12, and 1.15 at the site.
    /// Green's side is the other green's four, on the diagonals.
    const SOFT: [(f32, f32); 3] = [(0.03, 0.025), (0.2, 0.0), (0.055, 0.07)];
    pub const SIZE: (usize, usize) = (2048, 1536);

    fn at(i: usize) -> (usize, usize) {
        (i % SIZE.0, i / SIZE.0)
    }

    /// A scene of soft light, as a frame's plain walls are.
    pub fn plain() -> Vec<f32> {
        (0..SIZE.0 * SIZE.1)
            .map(|i| {
                let (x, y) = at(i);
                0.07 + 0.07 * x as f32 / SIZE.0 as f32 + 0.01 * (y as f32 / 90.0).sin()
            })
            .collect()
    }

    /// Detail over the whole frame: soft shapes 10 to 40 pixels across,
    /// hard edges, and fine threads, deeper in red and blue.
    fn detail(pattern: &CfaPattern) -> Vec<f32> {
        plain()
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let (x, y) = at(i);
                let (fx, fy) = (x as f32, y as f32);
                let c = pattern.color_at(y, x).rgb_index().unwrap();
                let deep = [1.3, 1.0, 1.3][c];
                let soft = (fx / 4.0).sin() * (fy / 5.0).cos() + (fx / 9.0 + fy / 7.0).sin();
                let edge = if (x / 37 + y / 29) % 2 == 0 { 0.5 } else { 0.0 };
                let thread = if (x + 2 * y) % 23 < 2 { 0.4 } else { 0.0 };
                v * (1.0 + deep * (0.12 * soft + edge + thread))
            })
            .collect()
    }

    /// [`plain`] under a gray texture, `by` of it at each pixel.
    fn under(by: impl Fn(usize, usize) -> f32) -> Vec<f32> {
        let plain = plain().into_iter().enumerate();
        plain
            .map(|(i, v)| v * (1.0 + by(at(i).0, at(i).1)))
            .collect()
    }

    /// The noise of `colors` in `cfa` over `truth` smoothed over their
    /// neighbors, at the strength it had.
    fn clump(cfa: &[f32], truth: &[f32], pattern: &CfaPattern, colors: [bool; 3]) -> Vec<f32> {
        clump_by(
            cfa,
            truth,
            pattern,
            colors.map(|on| if on { 1.0 } else { 0.0 }),
        )
    }

    /// [`clump`] at `strength` times the weights, color by color.
    pub fn clump_by(
        cfa: &[f32],
        truth: &[f32],
        pattern: &CfaPattern,
        strength: [f32; 3],
    ) -> Vec<f32> {
        let (w, h) = SIZE;
        let n: Vec<f32> = cfa.iter().zip(truth).map(|(v, t)| v - t).collect();
        (0..w * h)
            .map(|i| {
                let (x, y) = at(i);
                let c = pattern.color_at(y, x).rgb_index().unwrap();
                if strength[c] == 0.0 || x < 2 || y < 2 || x + 2 >= w || y + 2 >= h {
                    return cfa[i];
                }
                let (side, corner) = (SOFT[c].0 * strength[c], SOFT[c].1 * strength[c]);
                let diagonal = |d: usize| {
                    n[i - d * w - d] + n[i - d * w + d] + n[i + d * w - d] + n[i + d * w + d]
                };
                let sides = if c == 1 {
                    diagonal(1)
                } else {
                    n[i - 2] + n[i + 2] + n[i - 2 * w] + n[i + 2 * w]
                };
                let norm = (1.0 + 4.0 * side * side + 4.0 * corner * corner).sqrt();
                (truth[i] + (n[i] + side * sides + corner * diagonal(2)) / norm).max(0.0)
            })
            .collect()
    }

    fn patterns() -> [CfaPattern; 4] {
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| CfaPattern::rggb().shifted(x, y))
    }

    /// Noise of its own at each photosite leaves the measure as it was,
    /// to the bit, whatever the pattern.
    #[test]
    fn white_noise_is_not_raised() {
        for (k, pattern) in patterns().into_iter().enumerate() {
            let cfa = noisy(&plain(), &pattern, SIZE.0, &LOUD, 3 + k as u64);
            let found = measure(&cfa, SIZE.0, SIZE.1, &pattern).unwrap();
            let estimate = estimate_noise(&cfa, SIZE.0, SIZE.1, &pattern).unwrap();
            assert!(is_noisy(&estimate.model), "no test");
            assert_eq!(found.raise(1.0), [1.0; 3], "{found:?}");
            assert_eq!((estimate.raised, estimate.share), ([1.0; 3], [1.0; 3]));
            assert_eq!(estimate.measured(), estimate.model);
            for c in found.coarse.into_iter().chain(found.site) {
                assert!((c - 1.0).abs() < 0.12, "{found:?}");
            }
        }
    }

    /// A texture over the whole frame reads as much at the cells as
    /// clumps do and more, and stripes a few sites wide at the site too.
    /// Both move the colors together, or against each other where the
    /// stripes are dyed, and are left.
    #[test]
    fn texture_is_not_taken_for_clumps() {
        let wave = |v: f32| (std::f32::consts::TAU * v).sin();
        let stripe = |x: usize, y: usize| wave((x as f32 + 0.3 * y as f32) / 14.0);
        let weave = |x: usize, y: usize| wave(x as f32 / 12.0) * wave(y as f32 / 12.0);
        // A shade of its own for each 6 by 6 pixels.
        let mut g = Gauss(5);
        let wide = SIZE.0.div_ceil(6);
        let shades: Vec<f32> = (0..wide * SIZE.1.div_ceil(6)).map(|_| g.next()).collect();
        let blob = |x: usize, y: usize| shades[y / 6 * wide + x / 6].clamp(-2.0, 2.0);
        for (k, pattern) in patterns().into_iter().enumerate() {
            // Stripes that take red, green, and blue each its own way.
            let dyed = |ways: [f32; 3]| {
                under(|x, y| 0.3 * stripe(x, y) * ways[pattern.color_at(y, x).rgb_index().unwrap()])
            };
            let scenes = [
                ("magenta and green", dyed([1.0, -1.0, 1.0]), 3.0),
                ("red and cyan", dyed([1.0, -1.0, -1.0]), 3.0),
                ("blue and yellow", dyed([-1.0, -1.0, 1.0]), 3.0),
                ("detail", detail(&pattern), 1.7),
                ("faint stripes", under(|x, y| 0.15 * stripe(x, y)), 1.6),
                ("stripes", under(|x, y| 0.3 * stripe(x, y)), 3.0),
                ("weave", under(|x, y| 0.35 * weave(x, y)), 1.1),
                ("blobs", under(|x, y| 0.3 * blob(x, y)), 1.4),
            ];
            for (what, truth, cells) in scenes {
                for noise in [LOUD, FAINT] {
                    let cfa = noisy(&truth, &pattern, SIZE.0, &noise, 3 + k as u64);
                    let found = measure(&cfa, SIZE.0, SIZE.1, &pattern).unwrap();
                    let read = found.coarse.iter().all(|&c| c > cells);
                    assert!(read, "{what}, no test: {found:?}");
                    assert_eq!(found.raise(1.0), [1.0; 3], "{what}: {found:?}");
                }
            }
        }
    }

    /// One scene drawn over and over at two thirds of the clumps, where
    /// red's site is on its band: the raise is about the same in each,
    /// so a burst is denoised alike from frame to frame.
    #[test]
    fn a_burst_is_raised_alike() {
        let (pattern, truth) = (CfaPattern::rggb(), plain());
        let raises: Vec<[f32; 3]> = (0..24)
            .map(|seed| {
                let white = noisy(&truth, &pattern, SIZE.0, &LOUD, 100 + seed);
                let cfa = clump_by(&white, &truth, &pattern, [2.0 / 3.0; 3]);
                estimate_noise(&cfa, SIZE.0, SIZE.1, &pattern)
                    .unwrap()
                    .raised
            })
            .collect();
        for c in 0..3 {
            let of = |f: fn(f32, f32) -> f32| raises.iter().map(|r| r[c]).reduce(f).unwrap();
            let (least, most) = (of(f32::min), of(f32::max));
            println!("{c}: {least:.3} to {most:.3}");
            assert!(most - least < 0.2, "{c}: {least} to {most}");
        }
    }

    /// Clumps in all three colors are found over a plain scene and over
    /// one half detail, and each color's variance is raised past what its
    /// sites show, blue's most. The share a photosite has of the raised
    /// variance is what the noise had.
    #[test]
    fn clumps_are_raised_in_every_color() {
        for (k, pattern) in patterns().into_iter().enumerate() {
            let mut half = detail(&pattern);
            half.truncate(SIZE.0 * SIZE.1 / 2);
            half.extend_from_slice(&plain()[SIZE.0 * SIZE.1 / 2..]);
            for (what, truth) in [("plain", plain()), ("half detail", half)] {
                let white = noisy(&truth, &pattern, SIZE.0, &LOUD, 7 + k as u64);
                let cfa = clump(&white, &truth, &pattern, [true; 3]);
                let after = estimate_noise(&cfa, SIZE.0, SIZE.1, &pattern).unwrap();
                let [r, g, b] = after.raised;
                assert!((1.2..1.55).contains(&r), "{what}: {after:?}");
                assert!((1.2..1.55).contains(&g), "{what}: {after:?}");
                assert!((1.45..1.95).contains(&b), "{what}: {after:?}");
                if what == "plain" {
                    for c in 0..3 {
                        let site = after.model.variance(c, MID_GREY) * after.share[c];
                        let want = LOUD.variance(c, MID_GREY);
                        assert!((site / want - 1.0).abs() < 0.12, "{c}: {site} {want}");
                    }
                }
            }
        }
    }

    /// A color is raised for its own clumps alone: the others keep
    /// their level, to the bit.
    #[test]
    fn a_color_is_raised_on_its_own() {
        let (pattern, truth) = (CfaPattern::rggb(), plain());
        let white = noisy(&truth, &pattern, SIZE.0, &LOUD, 21);
        let before = estimate_noise(&white, SIZE.0, SIZE.1, &pattern).unwrap();
        for one in 0..3 {
            let cfa = clump(&white, &truth, &pattern, std::array::from_fn(|c| c == one));
            let after = estimate_noise(&cfa, SIZE.0, SIZE.1, &pattern).unwrap();
            for c in 0..3 {
                assert_eq!(after.raised[c] > 1.0, c == one, "{one}: {after:?}");
                if c != one {
                    let line = |e: &NoiseModel| (e.a[c], e.b[c]);
                    assert_eq!(line(&after.model), line(&before.model));
                }
            }
        }
    }

    /// The dual demosaic's threshold goes by the level before the raise.
    #[test]
    fn the_dual_threshold_takes_no_raise() {
        use super::super::{DevelopSettings, dual::DualContrast, dual_contrast};
        let raised = NoiseEstimate::of(LOUD, [1000; 3], [10; 3]).raised_by([2.0; 3], [0.5; 3]);
        assert_eq!(raised.model.a, LOUD.a.map(|v| v * 2.0));
        let settings = DevelopSettings {
            dual_contrast: DualContrast::Auto,
            ..Default::default()
        };
        match dual_contrast(&settings, Some(&raised), [1.0; 3]) {
            DualContrast::Noise(model) => assert_eq!(model, LOUD),
            other => panic!("{other:?}"),
        }
    }

    /// The same clumps on a quiet frame are left: under
    /// [`NOISY_SIGMA`] a frame is not looked at.
    #[test]
    fn a_quiet_frame_is_not_looked_at() {
        let quiet = NoiseModel {
            a: [2e-4; 3],
            b: [1e-6; 3],
        };
        let (pattern, truth) = (CfaPattern::rggb(), plain());
        let white = noisy(&truth, &pattern, SIZE.0, &quiet, 5);
        let cfa = clump(&white, &truth, &pattern, [true; 3]);
        let found = measure(&cfa, SIZE.0, SIZE.1, &pattern).unwrap();
        assert!(found.raise(1.0).iter().all(|&r| r > 1.2), "{found:?}");
        let estimate = estimate_noise(&cfa, SIZE.0, SIZE.1, &pattern).unwrap();
        assert_eq!(estimate.raised, [1.0; 3]);
    }

    /// Every reading has to be over, the cells are believed as far as
    /// the site goes, and the raise comes in over each band.
    #[test]
    fn every_reading_has_its_say() {
        let of = |coarse, site, together, sigma| {
            let read = Clumps {
                coarse: [coarse; 3],
                site: [site; 3],
                together: [together; 3],
                tiles: 1000,
            };
            let [raised, ..] = read.raise(sigma);
            (raised, read.share([raised; 3])[0])
        };
        // The site, the cells, the colors together, and the noise.
        for (coarse, site, together, sigma) in [
            (6.0, 1.03, 0.0, 0.04),
            (1.1, 1.3, 0.0, 0.04),
            (1.4, 1.1, 0.2, 0.04),
            (1.4, 1.1, 0.0, 0.012),
        ] {
            assert_eq!(of(coarse, site, together, sigma), (1.0, 1.0));
        }
        assert_eq!(of(1.4, 1.1, 0.0, 0.016), (1.4, 1.1 / 1.4));
        assert_eq!(of(1.4, 1.1, 0.1, 0.04).0, 1.4);
        assert!((of(6.0, 1.1, 0.0, 0.04).0 - 1.5).abs() < 1e-5);
        assert_eq!(of(9.0, 2.0, 0.0, 0.04).0, 2.5);
        for halfway in [of(1.4, 1.1, 0.0, 0.014), of(1.4, 1.1, 0.15, 0.04)] {
            assert!((halfway.0 - 1.2).abs() < 1e-4, "{halfway:?}");
        }
        assert!((of(1.2, 1.05, 0.0, 0.04).0 - 1.1).abs() < 1e-4);
        assert!((of(1.15, 1.1, 0.0, 0.04).0 - 1.075).abs() < 1e-4);
    }

    /// Two frames of issue 1199, by what was read on them, are raised in
    /// full: one at ISO 51200, and one at 12800, whose red is hardly
    /// clumped.
    #[test]
    fn issue_1199s_readings_are_raised_in_full() {
        let loud = Clumps {
            coarse: [1.39, 1.33, 1.77],
            site: [1.08, 1.12, 1.15],
            together: [0.001, 0.012, 0.023],
            tiles: 5000,
        };
        let quieter = Clumps {
            coarse: [1.14, 1.3, 1.44],
            site: [1.03, 1.1, 1.08],
            together: [0.022, 0.034, 0.037],
            tiles: 5000,
        };
        for (read, sigma, want) in [
            (loud, 0.0369, [1.39, 1.33, 1.75]),
            (quieter, 0.0186, [1.0, 1.3, 1.4]),
        ] {
            for (got, want) in read.raise(sigma).into_iter().zip(want) {
                assert!((got - want).abs() < 1e-4, "{got} {want}");
            }
        }
    }

    /// Another pattern, a frame too small, and one all clipped are not
    /// read.
    #[test]
    fn what_cannot_be_read_is_not() {
        let mut g = Gauss(1);
        let flat: Vec<f32> = (0..256 * 256).map(|_| 0.3 + 0.02 * g.next()).collect();
        let bayer = CfaPattern::rggb();
        assert!(measure(&flat, 256, 256, &CfaPattern::xtrans()).is_none());
        assert!(measure(&flat[..32 * 32], 32, 32, &bayer).is_none());
        assert!(measure(&vec![1.0; 512 * 512], 512, 512, &bayer).is_none());
    }
}
