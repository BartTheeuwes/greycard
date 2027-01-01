//! Whether each color of a raw's noise comes in clumps
//! (`greycard_core::develop::clumps`), and what each denoiser leaves of
//! the color noise with their level raised for it and without.
//!
//! `FILE...`: a row a frame, what the measure reads and whether it
//! raises. `--add FULL READ SIDE CORNER SIDE CORNER SIDE CORNER FILE...`:
//! the same with noise of FULL electrons at the white and READ of read
//! noise put on each frame first, red's, green's, and blue's smoothed
//! over their neighbors by those weights (0 for noise of its own a
//! photosite; green's are the four of the other green, SIDE alone).
//!
//! `--error [--force R G B]... --add ... FILE...`: the error against the
//! frame without the noise, in hundredths of L*, a*, and b*, after a box
//! average of 1, 4, 16, and 64 pixels, with the level as measured, as
//! raised, and by each `--force`.
//!
//! `--residue FILE`, or `FILE` alone with the networks packed behind the
//! program (for a run that may read nothing else): `name: count` lines,
//! the measure in hundredths, then for the flattest window of each of
//! three bands of level, darkest first, the spread in hundredths of a* and
//! b* after a box average, `was` with the level as measured, `now` as raised.
//! The Learned tiers run where `CLUMPS_FAST`, `CLUMPS_BALANCED`, and
//! `CLUMPS_BEST` name their files.

use greycard_ai::denoise::{Denoiser, Tiling};
use greycard_ai::runtime::Provider;
use greycard_core::develop::clumps::{self, Clumps};
use greycard_core::develop::denoise::{DenoiseOptions, Strength, denoise_picture};
use greycard_core::develop::noise::MID_GREY;
use greycard_core::develop::{DevelopSettings, Prepared, demosaic_prepared, prepare};
use greycard_core::raw::*;
use rayon::prelude::*;

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
    }
    fn uni(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        (-2.0 * (1.0 - self.uni()).ln()).sqrt() * (std::f64::consts::TAU * self.uni()).cos()
    }
    fn poisson(&mut self, mean: f64) -> f64 {
        if mean > 60.0 {
            return (mean + mean.sqrt() * self.gauss()).round().max(0.0);
        }
        let (l, mut k, mut p) = ((-mean).exp(), 0.0, self.uni());
        while p > l {
            k += 1.0;
            p *= self.uni();
        }
        k
    }
}

/// Noise on normalized levels, back to 14-bit codes at black 512.
fn noisy(clean: &[f32], width: usize, full: f64, read: f64, seed: u64) -> Vec<u16> {
    let mut out = vec![0u16; clean.len()];
    out.par_chunks_mut(width)
        .zip(clean.par_chunks(width))
        .enumerate()
        .for_each(|(y, (o, c))| {
            let mut rng = Rng::new(seed.wrapping_add(y as u64 * 7919));
            for (o, &c) in o.iter_mut().zip(c) {
                let e = rng.poisson(f64::from(c.max(0.0)) * full) + read * rng.gauss();
                *o = (512.0 + e / full * 14848.0).round().clamp(0.0, 16383.0) as u16;
            }
        });
    out
}

/// The noise of `codes` over `clean`, each color's smoothed over its
/// neighbors (`side`, `corner` to a center of 1: red's and blue's over
/// their own 3x3, green's over the other green's four) and put back at
/// its old variance: what a camera that filters its mosaic before it
/// writes it leaves.
fn correlate(
    codes: &mut [u16],
    clean: &[f32],
    width: usize,
    kernel: [(f32, f32); 3],
    layout: &SensorLayout,
) {
    let SensorLayout::Cfa(pattern) = layout else {
        return;
    };
    let height = codes.len() / width;
    let n: Vec<f32> = codes
        .iter()
        .zip(clean)
        .map(|(&v, &c)| f32::from(v) - (512.0 + c * 14848.0))
        .collect();
    codes
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, v) in row.iter_mut().enumerate() {
                let Some(c) = pattern.color_at(y, x).rgb_index() else {
                    continue;
                };
                let (s, e) = kernel[c];
                let mut sum = 0.0;
                for dy in 0..3usize {
                    for dx in 0..3usize {
                        let k = [1.0, s, e][usize::from(dy != 1) + usize::from(dx != 1)];
                        let at = |i: usize, d: usize, n: usize| {
                            (i + 2 * d).saturating_sub(2).min(n - 1 - (n - 1 - i) % 2)
                        };
                        sum += k * n[at(y, dy, height) * width + at(x, dx, width)];
                    }
                }
                let norm = (1.0 + 4.0 * s * s + 4.0 * e * e).sqrt();
                // Green's nearest are the other green's, on the diagonals.
                if c == 1 {
                    let (up, down) = (y.saturating_sub(1), (y + 1).min(height - 1));
                    let (left, right) = (x.saturating_sub(1), (x + 1).min(width - 1));
                    let near = n[up * width + left]
                        + n[up * width + right]
                        + n[down * width + left]
                        + n[down * width + right];
                    sum = n[y * width + x] + s * near;
                }
                *v = (512.0 + clean[y * width + x] * 14848.0 + sum / norm)
                    .round()
                    .clamp(0.0, 16383.0) as u16;
            }
        });
}

fn levels() -> Levels {
    Levels {
        black: LevelPattern::uniform(512.0, 1),
        white: LevelPattern::uniform(15360.0, 1),
        black_deltas: None,
        saturation: None,
    }
}

/// The part of a prepared mosaic at (x, y), even, w by h.
fn cut(p: &Prepared, (x, y, w, h): (usize, usize, usize, usize)) -> Prepared {
    let mut out = p.clone();
    out.samples = (y..y + h)
        .flat_map(|r| {
            p.samples[r * p.width + x..r * p.width + x + w]
                .iter()
                .copied()
        })
        .collect();
    (out.width, out.height) = (w, h);
    out
}

/// Interleaved camera RGB, box averaged by `s`, as Lab after the matrix.
fn lab(
    rgb: &[f32],
    width: usize,
    r: (usize, usize, usize, usize),
    s: usize,
    m: [[f32; 3]; 3],
    level: Option<f32>,
) -> (Vec<[f32; 3]>, usize) {
    let (x0, y0, w, h) = r;
    let (bw, bh) = (w / s, h / s);
    let f = |t: f32| {
        if t > 0.008856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let out = (0..bw * bh)
        .into_par_iter()
        .map(|i| {
            let (bx, by) = (i % bw, i / bw);
            let mut a = [0f64; 3];
            for y in 0..s {
                for x in 0..s {
                    let o = 3 * ((y0 + by * s + y) * width + x0 + bx * s + x);
                    for c in 0..3 {
                        a[c] += f64::from(rgb[o + c]);
                    }
                }
            }
            let a = a.map(|v| (v / (s * s) as f64) as f32);
            // The matrix by columns into Rec.2020, then XYZ over D65.
            let v: [f32; 3] =
                std::array::from_fn(|k| m[0][k] * a[0] + m[1][k] * a[1] + m[2][k] * a[2]);
            // At one luminance, so a surface of one color lit unevenly has
            // no spread.
            let v = match level {
                Some(l) => {
                    v.map(|c| c * l / (0.2627 * v[0] + 0.678 * v[1] + 0.0593 * v[2]).max(l / 8.0))
                }
                None => v,
            };
            let x = (0.63696 * v[0] + 0.14462 * v[1] + 0.16888 * v[2]) / 0.95046;
            let y = 0.2627 * v[0] + 0.678 * v[1] + 0.0593 * v[2];
            let z = (0.02807 * v[1] + 1.06099 * v[2]) / 1.08906;
            [
                116.0 * f(y) - 16.0,
                500.0 * (f(x) - f(y)),
                200.0 * (f(y) - f(z)),
            ]
        })
        .collect();
    (out, bw)
}

/// Root mean square of a* and b* (and of L*) about a quadratic surface,
/// or about nothing but the mean where the grid is small.
fn spread(v: &[[f32; 3]], w: usize, detrend: bool) -> [f64; 2] {
    let mut sum = [0f64; 3];
    for c in 0..3 {
        let z: Vec<f64> = v.iter().map(|p| f64::from(p[c])).collect();
        sum[c] = residual(&z, w, detrend);
    }
    [((sum[1] + sum[2]) / 2.0).sqrt(), sum[0].sqrt()]
}

/// Variance of `z`, a grid `w` wide, about its mean or its least-squares
/// quadratic, over the degrees of freedom left.
fn residual(z: &[f64], w: usize, detrend: bool) -> f64 {
    let h = z.len() / w;
    let terms = if detrend { 6 } else { 1 };
    let basis = |i: usize| {
        let x = (i % w) as f64 / w as f64 - 0.5;
        let y = (i / w) as f64 / h as f64 - 0.5;
        [1.0, x, y, x * x, x * y, y * y]
    };
    let mut q: Vec<Vec<f64>> = Vec::new();
    let mut r = z.to_vec();
    for t in 0..terms {
        let mut b: Vec<f64> = (0..z.len()).map(|i| basis(i)[t]).collect();
        for p in &q {
            let d: f64 = b.iter().zip(p).map(|(a, b)| a * b).sum();
            b.iter_mut().zip(p).for_each(|(b, p)| *b -= d * p);
        }
        let n = b.iter().map(|v| v * v).sum::<f64>().sqrt();
        b.iter_mut().for_each(|v| *v /= n);
        let d: f64 = r.iter().zip(&b).map(|(a, b)| a * b).sum();
        r.iter_mut().zip(&b).for_each(|(r, b)| *r -= d * b);
        q.push(b);
    }
    r.iter().map(|v| v * v).sum::<f64>() / (z.len() - terms) as f64
}

fn profiled(p: &Prepared, rgb: &[f32], strength: f32) -> Vec<f32> {
    let mut out = rgb.to_vec();
    let o = DenoiseOptions {
        strength: Strength::Fixed(strength),
        ..Default::default()
    };
    denoise_picture(
        &mut out,
        p.width,
        p.height,
        &p.noise_model().unwrap(),
        &p.denoise_options(&o),
        false,
    )
    .unwrap();
    out
}

/// Each denoiser's answer to a prepared window.
fn answers(
    p: &Prepared,
    s: &DevelopSettings,
    nets: &mut [(&'static str, Denoiser)],
) -> Vec<(&'static str, Vec<f32>)> {
    let (rgb, _, _) = demosaic_prepared(p, s).unwrap();
    let mut out = vec![("profiled", profiled(p, &rgb, 1.0)), ("none", rgb)];
    for (name, net) in nets {
        let (pattern, model) = (p.pattern.clone().unwrap(), p.noise_model().unwrap());
        let made = net
            .run(
                &p.samples,
                p.width,
                p.height,
                &pattern,
                &model,
                Tiling::default(),
            )
            .expect("the network runs");
        out.push((name, made));
    }
    out
}

fn nets() -> Vec<(&'static str, Denoiser)> {
    ["fast", "balanced", "best"]
        .into_iter()
        .filter_map(|n| {
            let path = std::env::var(format!("CLUMPS_{}", n.to_uppercase())).ok()?;
            Some((
                n,
                Denoiser::load(path.as_ref(), &[Provider::Cpu]).expect("the network loads"),
            ))
        })
        .collect()
}

/// A window's place, level, and how flat it is.
struct Window {
    at: (usize, usize),
    level: f32,
    /// Variance of the 16 px means of the balanced red less green, and
    /// blue less green, over what white noise of the frame's
    /// model gives.
    rough: f64,
}

const SIDE: usize = 512;

/// The block means of one color's sites in a window, `s` px a side,
/// and the sites' own variance about their four neighbors.
fn blocks(p: &Prepared, (x0, y0): (usize, usize), c: usize, s: usize) -> (Vec<f64>, f64) {
    let pattern = p.pattern.as_ref().unwrap();
    let n = SIDE / s;
    let (mut sum, mut count) = (vec![0f64; n * n], vec![0usize; n * n]);
    let (mut sq, mut sites) = (0f64, 0usize);
    let at = |y: usize, x: usize| f64::from(p.samples[y * p.width + x]);
    for y in y0..y0 + SIDE {
        for x in x0..x0 + SIDE {
            if pattern.color_at(y, x).rgb_index() != Some(c) {
                continue;
            }
            let i = ((y - y0) / s) * n + (x - x0) / s;
            sum[i] += at(y, x);
            count[i] += 1;
            let d = at(y, x) - (at(y - 2, x) + at(y + 2, x) + at(y, x - 2) + at(y, x + 2)) / 4.0;
            sq += d * d / 1.25;
            sites += 1;
        }
    }
    (
        sum.iter().zip(&count).map(|(s, &c)| s / c as f64).collect(),
        sq / sites as f64,
    )
}

/// The two color differences' block variance over what white noise of
/// the frame's own model gives there.
fn excess(p: &Prepared, at: (usize, usize), s: usize) -> f64 {
    let model = p.noise_model().unwrap();
    let (g, _) = blocks(p, at, 1, s);
    let sites = (s * s) as f64;
    let var = |c: usize, v: &[f64]| {
        let level = v.iter().sum::<f64>() / v.len() as f64;
        f64::from(model.variance(c, level as f32))
    };
    let vg = var(1, &g);
    let one = |c: usize| {
        let (v, _) = blocks(p, at, c, s);
        let d: Vec<f64> = v.iter().zip(&g).map(|(a, b)| a - b).collect();
        residual(&d, SIDE / s, true) / (var(c, &v) / (sites / 4.0) + vg / (sites / 2.0))
    };
    (one(0) + one(2)) / 2.0
}

fn windows(p: &Prepared) -> Vec<Window> {
    let step = SIDE / 2;
    let at: Vec<(usize, usize)> = (1..(p.height - SIDE - 4) / step)
        .flat_map(|y| (1..(p.width - SIDE - 4) / step).map(move |x| (x * step, y * step)))
        .collect();
    at.into_par_iter()
        .map(|at| {
            let (g, _) = blocks(p, at, 1, 16);
            let level = (g.iter().sum::<f64>() / g.len() as f64) as f32;
            Window {
                at,
                level,
                rough: excess(p, at, 16),
            }
        })
        .collect()
}

/// The flattest window in each band of green levels.
fn flattest(p: &Prepared) -> Vec<Window> {
    let mut all = windows(p);
    all.sort_by(|a, b| a.rough.total_cmp(&b.rough));
    let mut out = Vec::new();
    for band in [0.0f32..0.03, 0.03..0.1, 0.1..0.3, 0.3..0.7] {
        if let Some(i) = all.iter().position(|w| band.contains(&w.level)) {
            out.push(all.remove(i));
        }
    }
    out
}

/// The correlation of what the 8 px cells differ from those round them
/// by, over every unclipped cell of the frame: red with green, blue with
/// green, red with blue, and green with green.
fn across(p: &Prepared) -> [f64; 4] {
    let pattern = p.pattern.as_ref().unwrap();
    let (cw, ch) = (p.width / 8, p.height / 8);
    let mut at = [(0, 0); 4];
    let mut greens = 1;
    for (y, x) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let c = pattern.color_at(y, x).rgb_index().unwrap();
        let plane = [0, greens, 3][c];
        at[plane] = (y, x);
        greens += usize::from(c == 1);
    }
    let differs = at.map(|(dy, dx)| -> Vec<f64> {
        let mean = |i: usize| {
            let (x, y) = (i % cw * 8 + dx, i / cw * 8 + dy);
            let site = |k: usize| p.samples[(y + k / 4 * 2) * p.width + x + k % 4 * 2];
            let v = (0..16).map(site);
            if v.clone().any(|v| v >= 0.95) {
                f64::NAN
            } else {
                v.map(f64::from).sum::<f64>() / 16.0
            }
        };
        let m: Vec<f64> = (0..cw * ch).map(mean).collect();
        let inside = |i: usize| (1..cw - 1).contains(&(i % cw)) && (1..ch - 1).contains(&(i / cw));
        let off = |i: usize| m[i] - (m[i - 1] + m[i + 1] + m[i - cw] + m[i + cw]) / 4.0;
        (0..cw * ch).filter(|&i| inside(i)).map(off).collect()
    });
    [(0, 1), (3, 2), (0, 3), (1, 2)].map(|(a, b)| {
        let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
        for i in 0..differs[0].len() {
            if differs.iter().all(|d| d[i].is_finite()) {
                let (a, b) = (differs[a][i], differs[b][i]);
                (ab, aa, bb) = (ab + a * b, aa + a * a, bb + b * b);
            }
        }
        ab / (aa * bb).sqrt()
    })
}

fn count(name: &str, v: f64) {
    println!("{name}: {}", v.round().clamp(0.0, 999_999_999.0) as u64);
}

/// The frame, with noise of FULL and READ on it first, clumped by the
/// kernels' weights.
fn frame_of(path: &str, add: Option<[f64; 8]>) -> greycard_core::error::Result<RawFrame> {
    let mut frame = greycard_core::decode::decode_path(path)?;
    if let Some([full, read, k @ ..]) = add {
        let clean = greycard_core::develop::normalize_levels(&frame);
        let mut codes = noisy(&clean, frame.width, full, read, 2);
        if k != [0.0; 6] {
            let k = k.map(|v| v as f32);
            let kernel = [(k[0], k[1]), (k[2], k[3]), (k[4], k[5])];
            correlate(&mut codes, &clean, frame.width, kernel, &frame.layout);
        }
        frame.samples = Samples::U16(codes);
        frame.levels = levels();
    }
    Ok(frame)
}

fn plain_settings() -> DevelopSettings {
    DevelopSettings {
        chromatic_aberration: None,
        hot_pixels: None,
        ..Default::default()
    }
}

/// The measure on a frame, whatever its noise: the samples as the noise
/// measure had them, before the gains.
fn measured(p: &Prepared) -> Option<Clumps> {
    let pattern = p.pattern.as_ref()?;
    let raw: Vec<f32> = (0..p.samples.len())
        .into_par_iter()
        .map(|i| {
            let c = pattern.color_at(i / p.width, i % p.width).rgb_index();
            p.samples[i] / p.gains[c.expect("an RGB mosaic")]
        })
        .collect();
    clumps::measure(&raw, p.width, p.height, pattern)
}

fn survey(paths: &[String], add: Option<[f64; 8]>) {
    println!(
        "| frame | ISO | sigma R G B e4 | cells R G B | site R G B | together R G B | tiles | noisy | found | raised R G B |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    let (mut read, mut raised, mut found) = (0, 0, 0);
    for path in paths {
        let name = path.rsplit('/').next().unwrap();
        let frame = match frame_of(path, add) {
            Ok(f) => f,
            Err(e) => {
                println!("| {name} | not read: {e} |");
                continue;
            }
        };
        let iso = frame.shot.iso.map_or("?".into(), |i| i.to_string());
        let Ok(p) = prepare(&frame, &plain_settings(), true) else {
            println!("| {name} | {iso} | not prepared |");
            continue;
        };
        let (Some(noise), Some(c)) = (p.noise, measured(&p)) else {
            println!("| {name} | {iso} | no Bayer mosaic to read |");
            continue;
        };
        let m = noise.measured();
        let s = [0, 1, 2].map(|c| m.sigma(c, MID_GREY) * 1e4);
        read += 1;
        raised += usize::from(noise.raised != [1.0; 3]);
        // As on a frame of any noise at all.
        let clumped = c.raise(1.0).map(|r| r > 1.0);
        found += usize::from(clumped.contains(&true));
        println!(
            "| {name} | {iso} | {:.0} {:.0} {:.0} | {:.2} {:.2} {:.2} | {:.2} {:.2} {:.2} | {:.3} {:.3} {:.3} | {} | {} | {} | {:.2} {:.2} {:.2} |",
            s[0],
            s[1],
            s[2],
            c.coarse[0],
            c.coarse[1],
            c.coarse[2],
            c.site[0],
            c.site[1],
            c.site[2],
            c.together[0],
            c.together[1],
            c.together[2],
            c.tiles,
            clumps::is_noisy(&m),
            clumped
                .map(|f| if f { 'y' } else { 'n' })
                .iter()
                .collect::<String>(),
            noise.raised[0],
            noise.raised[1],
            noise.raised[2],
        );
    }
    println!("\nraised {raised} of {read} read; {found} would be at any noise");
}

/// The flattest windows' color residue, before and after.
fn residue(path: &str, add: Option<[f64; 8]>) {
    let frame = frame_of(path, add).unwrap();
    let s = plain_settings();
    let p = prepare(&frame, &s, true).unwrap();
    drop(frame);
    let (noise, m) = (p.noise.unwrap(), p.white_balance.matrix_f32());
    let yes = |name: &str, v: bool| println!("{name}: {}", if v { "yes" } else { "no" });
    let level = noise.measured();
    yes("noisy", clumps::is_noisy(&level));
    yes("raised", noise.raised != [1.0; 3]);
    let c = measured(&p).unwrap();
    count("tiles", c.tiles as f64);
    for (i, n) in ["r", "g", "b"].into_iter().enumerate() {
        // Moved up as `across` is, whose readings go under 0.
        count(
            &format!("together_{n}_from1000"),
            1000.0 + f64::from(c.together[i]) * 1000.0,
        );
        count(
            &format!("sigma_{n}_e5"),
            f64::from(level.sigma(i, MID_GREY)) * 1e5,
        );
        count(&format!("cells_{n}_pct"), f64::from(c.coarse[i]) * 100.0);
        count(&format!("site_{n}_pct"), f64::from(c.site[i]) * 100.0);
        count(
            &format!("raised_{n}_pct"),
            f64::from(noise.raised[i]) * 100.0,
        );
    }
    for (name, v) in ["r_g", "b_g", "r_b", "g_g"].into_iter().zip(across(&p)) {
        if !matches!(name, "r_b" | "g_g") {
            count(&format!("across_{name}_from1000"), 1000.0 + v * 1000.0);
        }
    }
    let mut was = p.clone();
    was.noise = Some(greycard_core::develop::noise::NoiseEstimate::of(
        level,
        noise.blocks,
        noise.bins,
    ));
    let mut nets = nets();
    // The windows by the level as measured, so they are the same ones
    // whatever the raise.
    for (i, w) in flattest(&was).iter().take(3).enumerate() {
        const M: usize = 128;
        let x = w.at.0.saturating_sub(M).min(p.width - SIDE - 2 * M);
        let y = w.at.1.saturating_sub(M).min(p.height - SIDE - 2 * M);
        let r = (w.at.0 - x, w.at.1 - y, SIDE, SIDE);
        count(&format!("w{i}_level_e4"), f64::from(w.level) * 1e4);
        for (kind, p) in [("was", &was), ("now", &p)] {
            let p = cut(p, (x, y, SIDE + 2 * M, SIDE + 2 * M));
            for (name, rgb) in answers(&p, &s, &mut nets) {
                if (name, kind) == ("none", "now") {
                    continue;
                }
                let y = lab(&rgb, p.width, r, SIDE, m, None).0[0][0];
                let level = ((y + 16.0) / 116.0).powi(3);
                // Few enough that three windows stay under 64 lines.
                let sizes: &[usize] = match name {
                    "best" => &[4, 16, 64],
                    "fast" => &[4, 64],
                    _ => &[4],
                };
                for &k in sizes {
                    let (v, bw) = lab(&rgb, p.width, r, k, m, Some(level));
                    let left = spread(&v, bw, true)[0];
                    count(&format!("w{i}_{kind}_{name}_{k}"), left * 100.0);
                }
            }
        }
    }
}

/// As a probe the program is alone: what it loads rides behind it, each
/// file as its bytes, its length, and a name of 16 bytes.
fn unpack() -> bool {
    let exe = std::fs::read("/proc/self/exe").unwrap();
    let dir = |name: &str| std::env::temp_dir().join(name).display().to_string();
    let (mut end, mut any) = (exe.len(), false);
    while end > 24 {
        let name = &exe[end - 16..end];
        let Some(var) = ["GREYCARD_ORT_DYLIB", "DAWN", "CLUMPS_FAST", "CLUMPS_BEST"]
            .iter()
            .find(|v| {
                name.starts_with(&v.as_bytes()[..v.len().min(12)]) && name.ends_with(b"#CLP")
            })
        else {
            break;
        };
        let len = u64::from_le_bytes(exe[end - 24..end - 16].try_into().unwrap()) as usize;
        let file = match *var {
            "GREYCARD_ORT_DYLIB" => dir("libonnxruntime.so"),
            "DAWN" => dir("libwebgpu_dawn.so"),
            v => dir(v),
        };
        std::fs::write(&file, &exe[end - 24 - len..end - 24]).unwrap();
        // Before any thread is started.
        unsafe { std::env::set_var(var, &file) };
        (end, any) = (end - 24 - len, true);
    }
    any
}

/// The error against the clean develop, in a window at the middle of the
/// frame, with the level as measured, as raised, and by `forced`.
fn error(path: &str, add: [f64; 8], forced: &[[f32; 3]]) {
    use greycard_core::develop::noise::NoiseEstimate;
    const W: usize = 1280;
    let s = plain_settings();
    let clean = prepare(&frame_of(path, None).unwrap(), &s, true).unwrap();
    let p = prepare(&frame_of(path, Some(add)).unwrap(), &s, true).unwrap();
    let at = (((p.width - W) / 2) & !1, ((p.height - W) / 2) & !1, W, W);
    let (truth, _, _) = demosaic_prepared(&cut(&clean, at), &s).unwrap();
    let m = clean.white_balance.matrix_f32();
    let (noise, c) = (p.noise.unwrap(), measured(&p).unwrap());
    println!(
        "{}: cells {:.2?} site {:.2?} raised {:.2?}",
        path.rsplit('/').next().unwrap(),
        c.coarse,
        c.site,
        noise.raised
    );
    let plain = noise.measured();
    let mut levels = vec![
        ("measured".to_string(), [1.0; 3]),
        ("raised".into(), noise.raised),
    ];
    levels.extend(forced.iter().map(|f| (format!("{f:.2?}"), *f)));
    let mut nets = nets();
    println!("| level | denoise | color 1 px | 4 | 16 | 64 | light 1 px | 4 | 16 | 64 |");
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for (level, factor) in levels {
        let mut q = cut(&p, at);
        let e = NoiseEstimate::of(plain, noise.blocks, noise.bins);
        q.noise = Some(e.raised_by(factor, c.share(factor)));
        for (name, rgb) in answers(&q, &s, &mut nets) {
            let r = (64, 64, W - 128, W - 128);
            let left = [1, 4, 16, 64].map(|k| {
                let (a, _) = lab(&rgb, W, r, k, m, None);
                let (b, _) = lab(&truth, W, r, k, m, None);
                let of = |c: usize| {
                    let sum: f64 = a
                        .iter()
                        .zip(&b)
                        .map(|(a, b)| f64::from(a[c] - b[c]).powi(2))
                        .sum();
                    sum / a.len() as f64
                };
                [((of(1) + of(2)) / 2.0).sqrt(), of(0).sqrt()]
            });
            print!("| {level} | {name} |");
            for k in 0..2 {
                for l in left {
                    print!(" {:.2} |", l[k]);
                }
            }
            println!();
        }
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let packed = unpack();
    let residue_of = args
        .iter()
        .position(|a| a == "--residue")
        .map(|i| args.remove(i));
    let add = args.iter().position(|a| a == "--add").map(|i| {
        let n: Vec<f64> = args
            .drain(i..i + 9)
            .skip(1)
            .map(|v| v.parse().expect("a number"))
            .collect();
        n.try_into().expect("eight numbers")
    });
    let mut forced = Vec::new();
    while let Some(i) = args.iter().position(|a| a == "--force") {
        let f: Vec<f32> = args
            .drain(i..i + 4)
            .skip(1)
            .map(|v| v.parse().expect("a number"))
            .collect();
        forced.push(f.try_into().expect("three numbers"));
    }
    let error_of = args
        .iter()
        .position(|a| a == "--error")
        .map(|i| args.remove(i));
    match &args[..] {
        [] => eprintln!("want a raw file, or several"),
        [one] if packed || residue_of.is_some() => residue(one, add),
        all if error_of.is_some() => {
            for path in all {
                error(path, add.expect("--add with --error"), &forced);
            }
        }
        _ => survey(&args, add),
    }
}
