//! The X-Trans demosaics side by side, with and without a blend into a
//! flat half where the picture is flat: how much of the maze each
//! leaves in flat noise, what each costs in detail, and how long each
//! takes.
//!
//! `synth` mosaics scenes made here, whose truth is known, at a few
//! noise levels. The maze is the share of the error's power within 15
//! degrees of the axes over the share within 15 degrees of the
//! diagonals, between 0.1 and 0.5 cycles a pixel: 1 for noise with no
//! direction, above it for strokes along the rows and columns. Detail
//! is CPSNR in sRGB against the scene.
//!
//! Given raws, it develops each as far as the demosaic and reads the
//! same maze on the frame's flattest tiles (its luminance, high-passed),
//! the high-frequency energy of its busiest tiles against
//! Markesteijn's, and the time. With `--dump DIR` it writes the
//! flattest and the busiest tile of each frame, every method side by
//! side, three times enlarged.
//!
//! ```text
//! cargo run --release -p greycard-core --example xtrans_blend -- synth
//! cargo run --release -p greycard-core --example xtrans_blend -- [--no-mimizan] [--dump DIR] FILE...
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use greycard_core::DemosaicMethod;
use greycard_core::decode::decode_path;
use greycard_core::develop::dual::{DualContrast, blend_xtrans_bilinear_tuned};
use greycard_core::develop::noise::NoiseModel;
use greycard_core::develop::{DevelopSettings, demosaic_cfa_balanced, dual_contrast, prepare};
use greycard_core::raw::CfaPattern;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

#[derive(Clone, Copy, PartialEq)]
enum Method {
    /// A method of the engine's, as it runs.
    Engine(DemosaicMethod),
    /// Mimizan, then the X-Trans blend into it with its threshold
    /// times `scale` and at least `floor` of Mimizan kept where flat.
    Tuned { scale: f32, floor: f32 },
}

impl Method {
    fn name(self) -> String {
        match self {
            Method::Engine(m) => m.name().to_string(),
            Method::Tuned { scale, floor } => format!("mim+bil t{scale} f{floor}"),
        }
    }
}

/// Whether `--no-mimizan` leaves it out.
fn slow(m: Method) -> bool {
    matches!(
        m,
        Method::Engine(DemosaicMethod::Mimizan | DemosaicMethod::MimizanBilinear)
            | Method::Tuned { .. }
    )
}

/// Markesteijn's three passes first: the real frames' tiles are chosen
/// on its result.
const ALL: [Method; 5] = [
    Method::Engine(DemosaicMethod::Markesteijn3),
    Method::Engine(DemosaicMethod::Markesteijn1),
    Method::Engine(DemosaicMethod::Mimizan),
    Method::Engine(DemosaicMethod::Markesteijn3Bilinear),
    Method::Engine(DemosaicMethod::MimizanBilinear),
];

/// `--tune`: mimizan-bilinear's threshold lowered, a floor of Mimizan
/// on flat ground, and both, beside the methods they come between.
const TUNE: [Method; 10] = [
    Method::Engine(DemosaicMethod::Markesteijn3),
    Method::Engine(DemosaicMethod::Markesteijn3Bilinear),
    Method::Engine(DemosaicMethod::Mimizan),
    Method::Tuned {
        scale: 1.0,
        floor: 0.0,
    },
    Method::Tuned {
        scale: 0.75,
        floor: 0.0,
    },
    Method::Tuned {
        scale: 0.5,
        floor: 0.0,
    },
    Method::Tuned {
        scale: 1.0,
        floor: 0.25,
    },
    Method::Tuned {
        scale: 1.0,
        floor: 0.5,
    },
    Method::Tuned {
        scale: 0.75,
        floor: 0.25,
    },
    Method::Tuned {
        scale: 0.75,
        floor: 0.5,
    },
];

/// The demosaic, and the flat fraction a blend reports. A tuned blend
/// takes Mimizan from `mimizan`, made there the first time.
#[allow(clippy::too_many_arguments)]
fn run(
    m: Method,
    s: &[f32],
    w: usize,
    h: usize,
    p: &CfaPattern,
    contrast: DualContrast,
    gains: Option<[f32; 3]>,
    mimizan: &mut Option<Vec<f32>>,
) -> (Vec<f32>, f32) {
    let demosaic = |m| demosaic_cfa_balanced(s, w, h, p, m, contrast, gains).expect("demosaic");
    match m {
        Method::Engine(m) => {
            let (rgb, stats) = demosaic(m);
            if m == DemosaicMethod::Mimizan {
                *mimizan = Some(rgb.clone());
            }
            (rgb, stats.map_or(0.0, |s| s.flat_fraction))
        }
        Method::Tuned { scale, floor } => {
            let mut rgb = mimizan
                .get_or_insert_with(|| demosaic(DemosaicMethod::Mimizan).0)
                .clone();
            let stats = blend_xtrans_bilinear_tuned(&mut rgb, s, w, h, p, contrast, scale, floor)
                .expect("blend");
            (rgb, stats.flat_fraction)
        }
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let no_mimizan = take_flag(&mut args, "--no-mimizan");
    let tune = take_flag(&mut args, "--tune");
    let dump = take_value(&mut args, "--dump").map(PathBuf::from);
    let methods: Vec<Method> = (if tune { &TUNE[..] } else { &ALL[..] })
        .iter()
        .copied()
        .filter(|m| !(no_mimizan && slow(*m)))
        .collect();
    if args.first().map(String::as_str) == Some("synth") {
        synth(&methods);
    } else {
        if let Some(dir) = &dump {
            std::fs::create_dir_all(dir).expect("dump folder");
        }
        for file in &args {
            real(Path::new(file), &methods, dump.as_deref());
        }
    }
}

fn take_flag(args: &mut Vec<String>, flag: &str) -> bool {
    let had = args.iter().any(|a| a == flag);
    args.retain(|a| a != flag);
    had
}

fn take_value(args: &mut Vec<String>, flag: &str) -> Option<String> {
    let i = args.iter().position(|a| a == flag)?;
    let v = args.get(i + 1).cloned();
    args.drain(i..(i + 2).min(args.len()));
    v
}

// ---- synthetic scenes ----

const N: usize = 384;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn gauss(&mut self) -> f32 {
        let u = self.next().max(1e-7);
        let v = self.next();
        (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos()
    }
}

fn scene(name: &str) -> Vec<f32> {
    let mut rgb = vec![0.0f32; N * N * 3];
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    // Random sinusoids for the texture, amplitude falling as 1/f.
    let waves: Vec<(f32, f32, f32, f32, [f32; 3])> = (0..240)
        .map(|_| {
            let f = 0.004 * (0.45f32 / 0.004).powf(rng.next());
            let a = rng.next() * std::f32::consts::PI;
            let ph = rng.next() * std::f32::consts::TAU;
            let tint = [
                1.0 + 0.6 * (rng.next() - 0.5),
                1.0,
                1.0 + 0.6 * (rng.next() - 0.5),
            ];
            (f, a, ph, 0.05 / (f / 0.004).sqrt(), tint)
        })
        .collect();
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32, y as f32);
            let px: [f32; 3] = match name {
                "flat-grey" => [0.18; 3],
                "flat-sky" => [0.10, 0.16, 0.30],
                "zone" => {
                    let (cx, cy) = (fx - N as f32 / 2.0, fy - N as f32 / 2.0);
                    let r2 = cx * cx + cy * cy;
                    let t = (std::f32::consts::PI * r2 / (2.0 * N as f32)).cos();
                    [
                        0.18 * (1.0 + 0.7 * t),
                        0.18 * (1.0 + 0.7 * t),
                        0.15 * (1.0 + 0.5 * t),
                    ]
                }
                "edges" => {
                    let a = 5f32.to_radians();
                    let u = fx * a.cos() + fy * a.sin();
                    let v = -fx * a.sin() + fy * a.cos();
                    let cell = ((u / 48.0).floor() + (v / 48.0).floor()) as i32;
                    if cell.rem_euclid(2) == 0 {
                        [0.6, 0.5, 0.35]
                    } else {
                        [0.04, 0.06, 0.09]
                    }
                }
                _ => {
                    let mut t = [0.0f32; 3];
                    for &(f, a, ph, amp, tint) in &waves {
                        let s = (std::f32::consts::TAU * f * (fx * a.cos() + fy * a.sin()) + ph)
                            .sin()
                            * amp;
                        for c in 0..3 {
                            t[c] += s * tint[c];
                        }
                    }
                    [0.15 * t[0].exp(), 0.18 * t[1].exp(), 0.12 * t[2].exp()]
                }
            };
            rgb[(y * N + x) * 3..][..3].copy_from_slice(&px);
        }
    }
    rgb
}

fn synth(methods: &[Method]) {
    let pattern = CfaPattern::xtrans().shifted(2, 2);
    let scenes = ["flat-grey", "flat-sky", "texture", "zone", "edges"];
    println!("scene,noise_mid,method,cpsnr_srgb,maze,flat_fraction,ms");
    for name in scenes {
        let truth = scene(name);
        for sigma in [0.0f32, 0.005, 0.01, 0.02, 0.04] {
            let a = sigma * sigma / 0.18 * 0.99;
            let b = (0.1 * sigma) * (0.1 * sigma);
            let model = NoiseModel {
                a: [a; 3],
                b: [b; 3],
            };
            let mut rng = Rng(0x2545_f491_4f6c_dd1d ^ (sigma.to_bits() as u64));
            let samples: Vec<f32> = (0..N * N)
                .map(|i| {
                    let (y, x) = (i / N, i % N);
                    let c = pattern.color_at(y, x).rgb_index().unwrap();
                    let v = truth[i * 3 + c];
                    v + model.sigma(c, v) * rng.gauss()
                })
                .collect();
            // The threshold a develop would take: from the noise, or
            // the reference's search when there is none to measure.
            let contrast = if sigma > 0.0 {
                DualContrast::Noise(model)
            } else {
                DualContrast::Tiles
            };
            let mut mimizan = None;
            for &m in methods {
                let t = Instant::now();
                let (rgb, flat) = run(m, &samples, N, N, &pattern, contrast, None, &mut mimizan);
                let ms = t.elapsed().as_secs_f64() * 1e3;
                let err: Vec<f32> = rgb.iter().zip(&truth).map(|(o, t)| o - t).collect();
                let maze = if name.starts_with("flat") && sigma > 0.0 {
                    let l = luma(&err, N, 8, 8, N - 16);
                    format!("{:.3}", axis_ratio(&l, N - 16))
                } else {
                    String::new()
                };
                println!(
                    "{name},{sigma},{},{:.2},{maze},{flat:.3},{ms:.0}",
                    m.name(),
                    cpsnr(&rgb, &truth, N, N, 8)
                );
            }
        }
    }
}

fn srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn cpsnr(a: &[f32], b: &[f32], w: usize, h: usize, border: usize) -> f64 {
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for y in border..h - border {
        for x in border..w - border {
            for c in 0..3 {
                let i = (y * w + x) * 3 + c;
                let d = (srgb(a[i]) - srgb(b[i])) as f64;
                sum += d * d;
                n += 1;
            }
        }
    }
    10.0 * (1.0 / (sum / n as f64)).log10()
}

/// Luminance of a `size` square at (`x0`, `y0`) of interleaved RGB.
fn luma(rgb: &[f32], w: usize, x0: usize, y0: usize, size: usize) -> Vec<f32> {
    let mut l = Vec::with_capacity(size * size);
    for y in y0..y0 + size {
        for x in x0..x0 + size {
            let p = &rgb[(y * w + x) * 3..][..3];
            l.push(0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]);
        }
    }
    l
}

/// The two color differences, red and blue less green, of a `size`
/// square at (`x0`, `y0`) of interleaved RGB, over its luminance's mean
/// so a dark tile counts as a bright one.
fn chroma(rgb: &[f32], w: usize, x0: usize, y0: usize, size: usize) -> [Vec<f32>; 2] {
    let l = luma(rgb, w, x0, y0, size);
    let mean = (l.iter().sum::<f32>() / l.len() as f32).max(1e-4);
    let mut out = [
        Vec::with_capacity(size * size),
        Vec::with_capacity(size * size),
    ];
    for y in y0..y0 + size {
        for x in x0..x0 + size {
            let p = &rgb[(y * w + x) * 3..][..3];
            out[0].push((p[0] - p[1]) / mean);
            out[1].push((p[2] - p[1]) / mean);
        }
    }
    out
}

/// The mean power within 15 degrees of the axes over that within 15
/// degrees of the diagonals, from 0.1 to 0.5 cycles a pixel, of a
/// `size` square, its mean taken out and a Hann window over it.
fn axis_ratio(l: &[f32], size: usize) -> f64 {
    let mean = l.iter().sum::<f32>() / l.len() as f32;
    let hann = |i: usize| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos();
    let mut buf: Vec<Complex32> = (0..size * size)
        .map(|i| Complex32::new((l[i] - mean) * hann(i / size) * hann(i % size), 0.0))
        .collect();
    let fft = FftPlanner::new().plan_fft_forward(size);
    for row in buf.chunks_exact_mut(size) {
        fft.process(row);
    }
    let mut col = vec![Complex32::default(); size];
    for x in 0..size {
        for y in 0..size {
            col[y] = buf[y * size + x];
        }
        fft.process(&mut col);
        for y in 0..size {
            buf[y * size + x] = col[y];
        }
    }
    let (mut axis, mut na, mut diag, mut nd) = (0.0f64, 0usize, 0.0f64, 0usize);
    for v in 0..size {
        for u in 0..size {
            let fu = if u <= size / 2 {
                u as f32
            } else {
                u as f32 - size as f32
            } / size as f32;
            let fv = if v <= size / 2 {
                v as f32
            } else {
                v as f32 - size as f32
            } / size as f32;
            let r = (fu * fu + fv * fv).sqrt();
            if !(0.1..=0.5).contains(&r) {
                continue;
            }
            let theta = fv.abs().atan2(fu.abs()).to_degrees();
            let p = buf[v * size + u].norm_sqr() as f64;
            if theta < 15.0 || theta > 75.0 {
                axis += p;
                na += 1;
            } else if (theta - 45.0).abs() < 15.0 {
                diag += p;
                nd += 1;
            }
        }
    }
    (axis / na as f64) / (diag / nd as f64)
}

// ---- real frames ----

const TILE: usize = 128;

fn real(path: &Path, methods: &[Method], dump: Option<&Path>) {
    let frame = match decode_path(path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            return;
        }
    };
    let settings = DevelopSettings::default();
    let prepared = prepare(&frame, &settings, true).expect("prepare");
    let Some(pattern) = prepared.pattern.clone() else {
        eprintln!("{}: no mosaic", path.display());
        return;
    };
    if !pattern.is_xtrans() {
        eprintln!("{}: not X-Trans", path.display());
        return;
    }
    let (w, h) = (prepared.width, prepared.height);
    let contrast = dual_contrast(&settings, prepared.noise.as_ref(), prepared.gains);
    let name = path.file_name().unwrap().to_string_lossy().into_owned();

    let mut outs: Vec<(Method, Arc<Vec<f32>>, f32, f64)> = Vec::new();
    let mut mimizan = None;
    for &m in methods {
        let t = Instant::now();
        let (rgb, flat) = run(
            m,
            &prepared.samples,
            w,
            h,
            &pattern,
            contrast,
            Some(prepared.gains),
            &mut mimizan,
        );
        outs.push((m, Arc::new(rgb), flat, t.elapsed().as_secs_f64()));
    }
    // The tiles are chosen on Markesteijn's result, the same for all.
    let base = &outs[0].1;
    let tiles = rank_tiles(base, w, h);
    let flats: Vec<(usize, usize)> = tiles.iter().take(6).map(|t| (t.1, t.2)).collect();
    let busy: Vec<(usize, usize)> = tiles.iter().rev().take(6).map(|t| (t.1, t.2)).collect();
    let busy_energy = |rgb: &[f32]| -> f64 {
        busy.iter()
            .map(|&(x, y)| hf_energy(&luma(rgb, w, x, y, TILE), TILE))
            .sum()
    };
    let flat_noise = |rgb: &[f32]| -> f64 {
        flats
            .iter()
            .map(|&(x, y)| hf_energy(&luma(rgb, w, x, y, TILE), TILE).sqrt())
            .sum()
    };
    let flat_chroma = |rgb: &[f32]| -> f64 {
        flats
            .iter()
            .map(|&(x, y)| {
                let [rg, bg] = chroma(rgb, w, x, y, TILE);
                (hf_energy(&rg, TILE) + hf_energy(&bg, TILE)).sqrt()
            })
            .sum()
    };
    let (base_busy, base_flat) = (busy_energy(base), flat_noise(base));
    let base_chroma = flat_chroma(base);
    for (m, rgb, flat, secs) in &outs {
        let maze: f64 = flats
            .iter()
            .map(|&(x, y)| axis_ratio(&highpass(&luma(rgb, w, x, y, TILE), TILE), TILE))
            .sum::<f64>()
            / flats.len() as f64;
        println!(
            "{name},{w}x{h},{},{secs:.2}s,flat {flat:.3},maze {maze:.3},flat-noise {:.3},chroma-noise {:.3},busy-detail {:.3}",
            m.name(),
            flat_noise(rgb) / base_flat,
            flat_chroma(rgb) / base_chroma,
            busy_energy(rgb) / base_busy
        );
    }
    if let Some(dir) = dump {
        for (what, at) in [("flat", flats[0]), ("busy", busy[0])] {
            let out = dir.join(format!("{name}-{what}.png"));
            save_strip(&out, &outs, w, at, what == "flat");
        }
    }
}

/// Every tile's high-frequency energy, least first: (energy, x, y).
fn rank_tiles(rgb: &[f32], w: usize, h: usize) -> Vec<(f64, usize, usize)> {
    let mut tiles = Vec::new();
    let margin = 64;
    let mut y = margin;
    while y + TILE + margin <= h {
        let mut x = margin;
        while x + TILE + margin <= w {
            let l = luma(rgb, w, x, y, TILE);
            let mean = l.iter().sum::<f32>() as f64 / l.len() as f64;
            // Mid tones only, where the noise and the maze show.
            if (0.03..0.5).contains(&mean) {
                tiles.push((hf_energy(&l, TILE) / mean.max(1e-4), x, y));
            }
            x += TILE;
        }
        y += TILE;
    }
    tiles.sort_by(|a, b| a.0.total_cmp(&b.0));
    tiles
}

/// The tile less a 9x9 box mean of itself: what is finer than a few
/// pixels, the slow shading of a real flat area gone.
fn highpass(l: &[f32], size: usize) -> Vec<f32> {
    let r = 4isize;
    let mut out = vec![0.0f32; size * size];
    for y in 0..size {
        for x in 0..size {
            let (mut s, mut n) = (0.0f32, 0);
            for dy in -r..=r {
                for dx in -r..=r {
                    let (yy, xx) = (y as isize + dy, x as isize + dx);
                    if yy >= 0 && xx >= 0 && (yy as usize) < size && (xx as usize) < size {
                        s += l[yy as usize * size + xx as usize];
                        n += 1;
                    }
                }
            }
            out[y * size + x] = l[y * size + x] - s / n as f32;
        }
    }
    out
}

/// Mean squared neighbor difference, along and across.
fn hf_energy(l: &[f32], size: usize) -> f64 {
    let mut sum = 0.0f64;
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = l[y * size + x];
            let dx = (l[y * size + x + 1] - c) as f64;
            let dy = (l[(y + 1) * size + x] - c) as f64;
            sum += dx * dx + dy * dy;
        }
    }
    sum / ((size - 1) * (size - 1)) as f64
}

/// The tile at `at` of each method, side by side, three times enlarged;
/// `boost` stretches the contrast about the tile's mean to show noise.
fn save_strip(
    out: &Path,
    outs: &[(Method, Arc<Vec<f32>>, f32, f64)],
    w: usize,
    at: (usize, usize),
    boost: bool,
) {
    const S: usize = 3;
    let gap = 6;
    let tw = TILE * S;
    let mut img =
        image::RgbImage::new((tw * outs.len() + gap * (outs.len() - 1)) as u32, tw as u32);
    let base = &outs[0].1;
    let l = luma(base, w, at.0, at.1, TILE);
    let mean = (l.iter().sum::<f32>() / l.len() as f32).max(1e-4);
    let gain = 0.2 / mean;
    for (k, (_, rgb, _, _)) in outs.iter().enumerate() {
        for y in 0..TILE {
            for x in 0..TILE {
                let p = &rgb[((at.1 + y) * w + at.0 + x) * 3..][..3];
                let mut px = [0u8; 3];
                for c in 0..3 {
                    let mut v = srgb(p[c] * gain);
                    if boost {
                        v = 0.5 + 5.0 * (v - srgb(0.2));
                    }
                    px[c] = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
                for sy in 0..S {
                    for sx in 0..S {
                        img.put_pixel(
                            (k * (tw + gap) + x * S + sx) as u32,
                            (y * S + sy) as u32,
                            image::Rgb(px),
                        );
                    }
                }
            }
        }
    }
    img.save(out).expect("write strip");
}
