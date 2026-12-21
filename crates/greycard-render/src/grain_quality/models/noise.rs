//! Gaussian noise from the grain's hash, blurred: what the reference and
//! the paper's grain are drawn from.

use greycard_edit::grain::hash;

/// A standard normal from the grain's hash: Box and Muller.
pub(super) fn gauss(x: i64, y: i64, seed: u32) -> f64 {
    let (x, y) = (x as u32, y as u32);
    let h1 = hash(x, y, seed.wrapping_mul(2).wrapping_add(1));
    let h2 = hash(x, y, seed.wrapping_mul(2).wrapping_add(2));
    let u1 = ((h1 >> 8) as f64 + 0.5) / 16_777_216.0;
    let u2 = (h2 >> 8) as f64 / 16_777_216.0;
    (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
}

pub(super) fn kernel(sigma: f64) -> (usize, Vec<f64>) {
    let r = (3.5 * sigma).ceil().max(1.0) as i64;
    let g: Vec<f64> = (-r..=r)
        .map(|i| (-((i * i) as f64) / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f64 = g.iter().sum();
    (r as usize, g.into_iter().map(|v| v / sum).collect())
}

/// Noise `seed` over the pixels `[x0, x0 + n)` by `[y0, y0 + n)`:
/// white, blurred by a sampled Gaussian of `sigma` across and down, to
/// a deviation of one; repeating every `tile` pixels if given.
pub(super) fn blurred(
    seed: u32,
    x0: i64,
    y0: i64,
    n: usize,
    sigma: (f64, f64),
    tile: Option<i64>,
) -> Vec<f64> {
    let (rx, gx) = kernel(sigma.0);
    let (ry, gy) = kernel(sigma.1);
    let (w, h) = (n + 2 * rx, n + 2 * ry);
    let white: Vec<f64> = (0..w * h)
        .map(|i| {
            let x = x0 - rx as i64 + (i % w) as i64;
            let y = y0 - ry as i64 + (i / w) as i64;
            match tile {
                Some(t) => gauss(x.rem_euclid(t), y.rem_euclid(t), seed),
                None => gauss(x, y, seed),
            }
        })
        .collect();
    let mut rows = vec![0.0; n * h];
    for y in 0..h {
        for x in 0..n {
            rows[y * n + x] = gx
                .iter()
                .enumerate()
                .map(|(i, g)| g * white[y * w + x + i])
                .sum();
        }
    }
    let mut out = vec![0.0; n * n];
    for y in 0..n {
        for x in 0..n {
            out[y * n + x] = gy
                .iter()
                .enumerate()
                .map(|(j, g)| g * rows[(y + j) * n + x])
                .sum();
        }
    }
    let norm =
        (gx.iter().map(|g| g * g).sum::<f64>() * gy.iter().map(|g| g * g).sum::<f64>()).sqrt();
    out.into_iter().map(|v| v / norm).collect()
}
