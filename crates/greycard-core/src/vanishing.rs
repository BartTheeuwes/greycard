//! Where a picture's upright and level lines meet, for a perspective
//! set from the picture itself.
//!
//! The straight edges are the ones the one-click level reads
//! ([`crate::horizon`]). Those within 30° of the picture's x axis are
//! taken as one family, those within 30° of its y axis as the other,
//! and each family's vanishing point is found on its own: every pair
//! of the longest edges proposes the point where they meet, the point
//! that the most length of the family runs through wins, and it is then
//! refit on the edges that run through it, by least squares on the sine
//! of the angle each edge misses it by. A family whose edges do not
//! agree on one point — two facades turned different ways, trees, a
//! single edge — has none.

use crate::horizon::{Segment, Shrunk, shrunk_segments};

/// How far from an axis an edge may lean and still be of its family,
/// degrees. Past it an edge is neither.
const FAMILY: f32 = 30.0;
/// The longest edges of a family whose pairs propose a point.
const PROPOSERS: usize = 40;
/// How far an edge may miss a point and still run through it: the
/// angle a pixel and a half across its length makes, within these
/// bounds, degrees. A long edge's angle is good to a few hundredths of
/// a degree, a short one's to a degree or two.
const MISS: (f32, f32) = (0.25, 2.0);
/// For a point to count: the length of the edges through it, a
/// fraction of the long edge, and the share of its family's length.
const LONG_ENOUGH: f32 = 0.25;
const SHARE: f32 = 0.6;
/// How far apart the edges through a point must lie, a fraction of the
/// long edge, for it to be two lines and not one edge in pieces.
const SPREAD: f32 = 0.03;

/// A family's vanishing point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Homogeneous, in the picture's pixels: `(x, y, z)` is the point
    /// `(x / z, y / z)`, or the direction `(x, y)` when `z` is zero and
    /// the lines are parallel. Its length is one.
    pub at: [f64; 3],
    /// The edges that run through it, and their length, pixels of the
    /// picture.
    pub lines: usize,
    pub length: f32,
}

impl Point {
    /// The angle, degrees, between the line from `p` toward the point
    /// and the line along `direction`, both through `p`: the sine of it
    /// is what the fit makes least.
    pub fn misses(&self, p: (f64, f64), direction: (f64, f64)) -> f64 {
        let [x, y, z] = self.at;
        let (dx, dy) = (x - p.0 * z, y - p.1 * z);
        let cross = dx * direction.1 - dy * direction.0;
        let dot = dx * direction.0 + dy * direction.1;
        // Lines have no sign.
        cross.abs().atan2(dot.abs()).to_degrees()
    }
}

/// The two families' vanishing points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vanishing {
    /// Of the edges near the picture's x axis, level as it stands.
    pub along_x: Option<Point>,
    /// Of the edges near its y axis, upright as it stands.
    pub along_y: Option<Point>,
}

/// The vanishing points of a `w` by `h` gray picture's straight edges,
/// in its own pixels. The gray wants a perceptual scale, as for
/// [`crate::horizon::horizon`].
pub fn vanishing(gray: &[f32], w: usize, h: usize) -> Vanishing {
    let Some(Shrunk {
        segments,
        w,
        h,
        factor,
    }) = shrunk_segments(gray, w, h)
    else {
        return Vanishing::default();
    };
    let long = w.max(h) as f64;
    // About the shrunk picture's center, in half its long edge.
    let center = ((w as f64 - 1.0) / 2.0, (h as f64 - 1.0) / 2.0);
    let scale = long / 2.0;
    let edges = |near_x: bool| -> Vec<Edge> {
        segments
            .iter()
            .filter(|s| {
                let off = s.angle.rem_euclid(180.0);
                if near_x {
                    off.min(180.0 - off) <= FAMILY
                } else {
                    (off - 90.0).abs() <= FAMILY
                }
            })
            .map(|s| Edge::of(s, center, scale))
            .collect()
    };
    // Back to the picture's own pixels: a shrunk pixel's center is the
    // middle of the block it averaged.
    let f = f64::from(factor);
    let unshrunk = |found: Found| {
        let [a, b, c] = found.at;
        let (x, y) = (scale * a + center.0 * c, scale * b + center.1 * c);
        let at = [f * x + (0.5 * f - 0.5) * c, f * y + (0.5 * f - 0.5) * c, c];
        let n = (at[0] * at[0] + at[1] * at[1] + at[2] * at[2]).sqrt();
        Point {
            at: at.map(|v| v / n),
            lines: found.lines,
            length: (found.length * f) as f32,
        }
    };
    let found = Vanishing {
        along_x: family(&edges(true), w, h, scale, "level").map(unshrunk),
        along_y: family(&edges(false), w, h, scale, "upright").map(unshrunk),
    };
    log::debug!("vanishing: {found:?}");
    found
}

/// An edge as a line about the picture's center, in half its long edge.
struct Edge {
    /// The line `l · (x, y, 1) = 0`, its first two parts a unit normal.
    line: [f64; 3],
    /// Its middle.
    at: (f64, f64),
    /// Its length, pixels of the picture shrunk.
    length: f64,
    /// The sine of the most it may miss a point by.
    miss: f64,
}

impl Edge {
    fn of(s: &Segment, center: (f64, f64), scale: f64) -> Self {
        // Counter-clockwise on a screen whose y runs down: the edge runs
        // along (cos, -sin) and (sin, cos) is square to it.
        let (sin, cos) = f64::from(s.angle).to_radians().sin_cos();
        let at = (
            (f64::from(s.at.0) - center.0) / scale,
            (f64::from(s.at.1) - center.1) / scale,
        );
        let length = f64::from(s.length);
        let miss = (1.5 / length)
            .atan()
            .clamp(
                f64::from(MISS.0).to_radians(),
                f64::from(MISS.1).to_radians(),
            )
            .sin();
        Self {
            line: [sin, cos, -(sin * at.0 + cos * at.1)],
            at,
            length,
            miss,
        }
    }

    /// The sine of the angle the edge misses a point by; one where the
    /// point is the edge's own middle.
    fn misses(&self, v: [f64; 3]) -> f64 {
        let d = (v[0] - self.at.0 * v[2], v[1] - self.at.1 * v[2]);
        let n = d.0.hypot(d.1);
        if n < 1e-12 {
            return 1.0;
        }
        (self.line[0] * d.0 + self.line[1] * d.1).abs() / n
    }
}

/// A family's point, about the shrunk picture's center in half its
/// long edge.
#[derive(Debug)]
struct Found {
    at: [f64; 3],
    lines: usize,
    length: f64,
}

/// The point most of a family's edges run through, refit on them;
/// `None` when no point holds enough of them.
fn family(edges: &[Edge], w: usize, h: usize, scale: f64, name: &str) -> Option<Found> {
    let long = w.max(h) as f64;
    let total: f64 = edges.iter().map(|e| e.length).sum();
    let mut by_length: Vec<&Edge> = edges.iter().collect();
    by_length.sort_by(|a, b| b.length.total_cmp(&a.length));
    by_length.truncate(PROPOSERS);
    let through = |v: [f64; 3]| -> f64 {
        edges
            .iter()
            .filter(|e| e.misses(v) <= e.miss)
            .map(|e| e.length)
            .sum()
    };
    let mut best: Option<([f64; 3], f64)> = None;
    for (i, a) in by_length.iter().enumerate() {
        for b in &by_length[i + 1..] {
            let Some(v) = unit(cross(a.line, b.line)) else {
                continue;
            };
            let held = through(v);
            if best.is_none_or(|(_, most)| held > most) {
                best = Some((v, held));
            }
        }
    }
    let (mut v, _) = best?;
    // Refit on the edges through it, each weighed by its length and by
    // how far its middle is from the point, so what is made least is
    // the sine each edge misses by; then the edges through the refit
    // point, and again.
    for _ in 0..3 {
        let inliers: Vec<&Edge> = edges.iter().filter(|e| e.misses(v) <= e.miss).collect();
        if inliers.len() < 2 {
            return None;
        }
        for _ in 0..4 {
            let mut m = [[0.0f64; 3]; 3];
            for e in &inliers {
                let d = (v[0] - e.at.0 * v[2], v[1] - e.at.1 * v[2]);
                let reach = (d.0 * d.0 + d.1 * d.1).max(1e-12);
                let wt = e.length / reach;
                for (r, row) in m.iter_mut().enumerate() {
                    for (c, cell) in row.iter_mut().enumerate() {
                        *cell += wt * e.line[r] * e.line[c];
                    }
                }
            }
            v = least(m);
        }
    }
    let inliers: Vec<&Edge> = edges.iter().filter(|e| e.misses(v) <= e.miss).collect();
    let length: f64 = inliers.iter().map(|e| e.length).sum();
    // Two lines, not one edge in pieces: how far the others' middles lie
    // from the longest one's line.
    let spread = inliers
        .iter()
        .max_by(|a, b| a.length.total_cmp(&b.length))
        .map_or(0.0, |longest| {
            inliers
                .iter()
                .map(|e| {
                    (longest.line[0] * e.at.0 + longest.line[1] * e.at.1 + longest.line[2]).abs()
                })
                .fold(0.0, f64::max)
                * scale
        });
    // A point inside the picture is a tilt past any lens's reach, and
    // more likely lines that radiate from something in it.
    let inside = v[2].abs() > 1e-12 && {
        let (x, y) = (v[0] / v[2] * scale, v[1] / v[2] * scale);
        x.abs() <= w as f64 / 2.0 && y.abs() <= h as f64 / 2.0
    };
    if length < f64::from(LONG_ENOUGH) * long
        || length < f64::from(SHARE) * total
        || spread < f64::from(SPREAD) * long
        || inside
    {
        log::debug!(
            "vanishing: no {name} point ({length:.0} px through {v:.4?} of {total:.0} px in {} edges, \
             {spread:.0} px apart{})",
            edges.len(),
            if inside { ", inside the picture" } else { "" }
        );
        return None;
    }
    Some(Found {
        at: v,
        lines: inliers.len(),
        length,
    })
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// `v` scaled to a length of one; `None` when it has next to none, as
/// the meeting of an edge with itself has.
fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (n.is_finite() && n > 1e-9).then(|| v.map(|x| x / n))
}

/// The unit vector a symmetric 3×3 matrix takes least far: the
/// eigenvector of its least eigenvalue, by Jacobi's rotations.
fn least(mut a: [[f64; 3]; 3]) -> [f64; 3] {
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..50 {
        let off = a[0][1].abs() + a[0][2].abs() + a[1][2].abs();
        if off < 1e-30 {
            break;
        }
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q].abs() < 1e-300 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            // A ← Jᵀ A J, with J the rotation in the (p, q) plane.
            for row in &mut a {
                let (akp, akq) = (row[p], row[q]);
                row[p] = c * akp - s * akq;
                row[q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
            for row in &mut v {
                let (vp, vq) = (row[p], row[q]);
                row[p] = c * vp - s * vq;
                row[q] = s * vp + c * vq;
            }
        }
    }
    let k = (0..3)
        .min_by(|&i, &j| a[i][i].total_cmp(&a[j][j]))
        .unwrap_or(0);
    [v[0][k], v[1][k], v[2][k]]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bar's two ends.
    type Bar = ((f64, f64), (f64, f64));

    /// A gray picture of dark bars three pixels wide, each from one
    /// point to another, over a light ground with a little grain: the
    /// edges of a facade's uprights and courses.
    fn bars(w: usize, h: usize, lines: &[Bar]) -> Vec<f32> {
        let mut seed = 3u32;
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f64, (i / w) as f64);
                let mut v = 0.8f64;
                for &((x0, y0), (x1, y1)) in lines {
                    let (dx, dy) = (x1 - x0, y1 - y0);
                    let t = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    let d = (x - x0 - t * dx).hypot(y - y0 - t * dy);
                    v -= 0.5 / (1.0 + ((d - 1.5) / 0.4).exp());
                }
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let grain = f64::from(seed >> 8) / f64::from(1u32 << 24) - 0.5;
                (v.max(0.05) + 0.01 * grain) as f32
            })
            .collect()
    }

    /// Bars from points in the picture toward a point `vp` beyond it,
    /// as far as the picture's edge.
    fn toward(vp: (f64, f64), from: &[(f64, f64)]) -> Vec<Bar> {
        from.iter().map(|&p| (p, vp)).collect()
    }

    /// The angle the found point is off a true one by, as seen from
    /// points across the picture: the most of them.
    fn off(found: &Point, truth: (f64, f64), w: usize, h: usize) -> f64 {
        let mut most = 0.0f64;
        for p in [(0.2, 0.2), (0.8, 0.2), (0.5, 0.5), (0.2, 0.8), (0.8, 0.8)] {
            let p = (p.0 * w as f64, p.1 * h as f64);
            let along = (truth.0 - p.0, truth.1 - p.1);
            most = most.max(found.misses(p, along));
        }
        most
    }

    #[test]
    fn converging_uprights_and_courses_meet_where_they_were_drawn() {
        let (w, h) = (900usize, 600usize);
        let up = (480.0, -2600.0);
        let side = (5200.0, 250.0);
        let mut lines = toward(
            up,
            &[
                (80.0, 600.0),
                (260.0, 600.0),
                (430.0, 600.0),
                (640.0, 600.0),
                (820.0, 600.0),
            ],
        );
        lines.extend(toward(
            side,
            &[(0.0, 90.0), (0.0, 230.0), (0.0, 380.0), (0.0, 520.0)],
        ));
        let found = vanishing(&bars(w, h, &lines), w, h);
        let y = found.along_y.expect("an upright point");
        let x = found.along_x.expect("a level point");
        assert!(off(&y, up, w, h) < 0.05, "{y:?}: {}", off(&y, up, w, h));
        assert!(off(&x, side, w, h) < 0.05, "{x:?}: {}", off(&x, side, w, h));
        assert!(y.lines >= 5 && x.lines >= 4, "{found:?}");
    }

    /// Uprights already parallel meet at infinity, straight up.
    #[test]
    fn parallel_uprights_meet_at_infinity() {
        let (w, h) = (600usize, 400usize);
        let lines: Vec<_> = [60.0, 190.0, 330.0, 470.0]
            .iter()
            .map(|&x| ((x, 0.0), (x + 7.0, 400.0)))
            .collect();
        let found = vanishing(&bars(w, h, &lines), w, h);
        let y = found.along_y.expect("an upright point");
        // A lean of 7 in 400, whichever bar it is seen from.
        let truth = (7.0e6, 400.0e6);
        for p in [(60.0, 200.0), (470.0, 200.0)] {
            let along = (truth.0, truth.1);
            let missed = y.misses(p, along);
            assert!(missed < 0.05, "{y:?}: {missed}");
        }
        assert!(y.at[2].abs() < 1e-3, "{y:?}");
        assert_eq!(found.along_x, None);
    }

    /// A picture larger than the detector reads is read shrunk and the
    /// point given back in its own pixels.
    #[test]
    fn a_large_picture_is_read_in_its_own_pixels() {
        let (w, h) = (2400usize, 1600usize);
        let up = (1300.0, -7000.0);
        let lines = toward(
            up,
            &[
                (200.0, 1600.0),
                (700.0, 1600.0),
                (1500.0, 1600.0),
                (2200.0, 1600.0),
            ],
        );
        let found = vanishing(&bars(w, h, &lines), w, h);
        let y = found.along_y.expect("an upright point");
        assert!(off(&y, up, w, h) < 0.05, "{y:?}: {}", off(&y, up, w, h));
    }

    /// One edge alone, however long, says nothing of where its family
    /// meets.
    #[test]
    fn one_line_has_no_point() {
        let (w, h) = (600usize, 400usize);
        let found = vanishing(&bars(w, h, &[((300.0, 0.0), (310.0, 400.0))]), w, h);
        assert_eq!(found.along_y, None);
    }

    /// Two facades turned different ways: their courses split between
    /// two points and neither holds the family.
    #[test]
    fn courses_split_between_two_points_have_none() {
        let (w, h) = (900usize, 600usize);
        // Each facade on its own side of the corner, at the middle.
        let mut lines = toward(
            (2400.0, 150.0),
            &[(450.0, 100.0), (450.0, 300.0), (450.0, 500.0)],
        );
        lines.extend(toward(
            (-1500.0, 380.0),
            &[(450.0, 120.0), (450.0, 320.0), (450.0, 520.0)],
        ));
        let found = vanishing(&bars(w, h, &lines), w, h);
        assert_eq!(found.along_x, None, "{found:?}");
    }

    #[test]
    fn noise_and_a_flat_frame_have_no_points() {
        let (w, h) = (600usize, 400usize);
        let mut seed = 7u32;
        let noise: Vec<f32> = (0..w * h)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1u32 << 24) as f32
            })
            .collect();
        assert_eq!(vanishing(&noise, w, h), Vanishing::default());
        assert_eq!(vanishing(&vec![0.5; w * h], w, h), Vanishing::default());
        assert_eq!(vanishing(&[], 0, 0), Vanishing::default());
    }

    #[test]
    fn the_least_eigenvector_of_a_symmetric_matrix() {
        // diag(3, 1, 2) turned: its least is the second axis, turned.
        let (s, c) = 0.3f64.sin_cos();
        let r = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
        let d = [3.0, 1.0, 2.0];
        let mut a = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                a[i][j] = (0..3).map(|k| r[i][k] * d[k] * r[j][k]).sum();
            }
        }
        let v = least(a);
        let want = [r[0][1], r[1][1], r[2][1]];
        let dot: f64 = (0..3).map(|i| v[i] * want[i]).sum();
        assert!((dot.abs() - 1.0).abs() < 1e-12, "{v:?}");
    }
}
