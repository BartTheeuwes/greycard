//! The GPU Mimizan against its CPU reference, on the same mosaics.
//!
//! The two differ in rounding: the reference's weights and second step
//! are in double, the device's in single. They are held to
//! [`MOST`] at the worst sample and [`USUAL`] on average.
//!
//! Without a GPU adapter each test says so and returns; it does not
//! pass in silence. (`cargo test` shows the line with `--nocapture`.)

use greycard_core::develop::mimizan::demosaic_mimizan;
use greycard_core::raw::CfaPattern;
use greycard_gpu::Context;

/// The most a sample may be apart, in light with white at 1; of itself
/// where it is past white, since the way back from the curve steepens
/// there.
const MOST: f32 = 2e-4;
/// On a real raw, the share of samples that may be past [`MOST`], and how
/// far. In a blown area the second step decides between estimates the
/// rounding alone tells apart: on a 40-megapixel raw 93 of 120 million
/// samples are past it, by up to 2.3e-3, and the reference against itself
/// has about 10, up to 7e-4, when its input moves by a ten-millionth.
const STRAYS: f64 = 1e-5;
const STRAY: f32 = 5e-3;
/// The mean a picture may be apart: a tenth of a 16-bit step.
const USUAL: f64 = 1.5e-6;

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            assert!(
                std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "the GPU Mimizan has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is set"
            );
            eprintln!("SKIPPED: the GPU Mimizan has nothing to run on ({e})");
            println!("SKIPPED: the GPU Mimizan has nothing to run on ({e})");
            None
        }
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn mosaic(
    w: usize,
    h: usize,
    pattern: &CfaPattern,
    mut rgb: impl FnMut(f32, f32) -> [f32; 3],
) -> Vec<f32> {
    (0..w * h)
        .map(|i| {
            let (y, x) = (i / w, i % w);
            rgb(x as f32, y as f32)[pattern.color_at(y, x).rgb_index().unwrap()]
        })
        .collect()
}

/// The scenes, by name: flat but for its noise, colored detail with
/// noise, edges at every angle, a zone plate, and a dark picture with a
/// burnt patch and samples below zero.
fn scenes(w: usize, h: usize, pattern: &CfaPattern) -> Vec<(&'static str, Vec<f32>)> {
    let (wf, hf) = (w as f32, h as f32);
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let flat = mosaic(w, h, pattern, |_, _| {
        let v = 0.18 + 0.01 * (rng.next() - 0.5);
        [v; 3]
    });
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let detail = mosaic(w, h, pattern, |x, y| {
        let lum = 0.35 + 0.15 * (x * 0.45).sin() * (y * 0.2).cos();
        let noise = 0.02 * (rng.next() - 0.5);
        [
            lum * (1.0 + 0.25 * (y * 0.05).sin()) + 1.5 * noise,
            lum + noise,
            lum * (1.0 + 0.25 * (x * 0.06).cos()) + 1.3 * noise,
        ]
    });
    let edges = mosaic(w, h, pattern, |x, y| {
        let a = (y - hf / 2.0).atan2(x - wf / 2.0);
        let k = ((a / std::f32::consts::PI * 8.0).floor() as i32).rem_euclid(2);
        if k == 0 {
            [0.8, 0.6, 0.3]
        } else {
            [0.1, 0.2, 0.35]
        }
    });
    let zone = mosaic(w, h, pattern, |x, y| {
        let (dx, dy) = (x - wf / 2.0, y - hf / 2.0);
        let k = std::f32::consts::PI / wf.max(hf);
        let v = 0.5 + 0.4 * (k * (dx * dx + dy * dy)).cos();
        [v * 0.9, v, v * 0.7]
    });
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let dark = mosaic(w, h, pattern, |x, y| {
        let noise = 0.004 * (rng.next() - 0.5);
        if (wf / 2.0..wf / 2.0 + 14.0).contains(&x) && (hf / 3.0..hf / 3.0 + 12.0).contains(&y) {
            return [1.9, 1.0, 1.5];
        }
        let v = 0.001 + 0.01 * (x / 17.0).sin().max(0.0) + noise;
        [1.2 * v, v, 0.8 * v]
    });
    vec![
        ("flat", flat),
        ("detail", detail),
        ("edges", edges),
        ("zone plate", zone),
        ("dark", dark),
    ]
}

/// Holds one to the other, and says how far apart they are.
fn held(what: &str, cpu: &[f32], gpu: &[f32], w: usize) {
    let (worst, _, line) = measured(what, cpu, gpu, w);
    assert!(worst <= MOST, "{line}");
}

/// The most two results are apart and the samples past [`MOST`], their
/// mean held to [`USUAL`], and a line that says it all.
fn measured(what: &str, cpu: &[f32], gpu: &[f32], w: usize) -> (f32, usize, String) {
    assert_eq!(cpu.len(), gpu.len());
    assert!(gpu.iter().all(|v| v.is_finite()), "{what}: not a number");
    let apart = |i: usize| (cpu[i] - gpu[i]).abs() / cpu[i].max(1.0);
    let worst = (0..cpu.len())
        .max_by(|&a, &b| apart(a).total_cmp(&apart(b)))
        .expect("samples");
    let mean = (0..cpu.len()).map(|i| f64::from(apart(i))).sum::<f64>() / cpu.len() as f64;
    let steps = (0..cpu.len())
        .filter(|&i| (cpu[i] * 65535.0).round() != (gpu[i] * 65535.0).round())
        .count();
    let past = (0..cpu.len()).filter(|&i| apart(i) > MOST).count();
    let line = format!(
        "{what}: mean {mean:.2e}, most {:.2e} at ({}, {}) channel {} ({} against {}), \
         {:.3} % of samples a 16-bit step or more, {past} past {MOST:e}",
        apart(worst),
        (worst / 3) % w,
        (worst / 3) / w,
        worst % 3,
        cpu[worst],
        gpu[worst],
        100.0 * steps as f64 / cpu.len() as f64
    );
    println!("{line}");
    assert!(mean <= USUAL, "{line}");
    (apart(worst), past, line)
}

const GAINS: Option<[f32; 3]> = Some([1.9, 1.0, 1.5]);

#[test]
fn every_scene_is_the_reference_s() {
    let Some(ctx) = context() else {
        return;
    };
    // No smaller: at 84x72 the edges, which have no noise, are past
    // USUAL in the reference itself when its input moves by 1e-7.
    let (w, h) = (120, 96);
    let pattern = CfaPattern::xtrans();
    for (scene, samples) in scenes(w, h, &pattern) {
        for gains in [None, GAINS] {
            let cpu = demosaic_mimizan(&samples, w, h, &pattern, gains).unwrap();
            let gpu = ctx
                .demosaic_mimizan(&samples, w, h, &pattern, gains)
                .unwrap();
            held(&format!("{scene}, gains {gains:?}"), &cpu, &gpu, w);
        }
    }
}

/// Phases of the pattern, sizes whose frames leave out different edges,
/// and a transform with an odd prime.
#[test]
fn every_phase_and_size_is_the_reference_s() {
    let Some(ctx) = context() else {
        return;
    };
    for (dx, dy, w, h) in [
        (1, 0, 54, 50),
        (2, 3, 61, 97),
        (5, 4, 98, 40),
        (3, 1, 24, 27),
    ] {
        let pattern = CfaPattern::xtrans().shifted(dx, dy);
        let (_, samples) = scenes(w, h, &pattern).swap_remove(1);
        let cpu = demosaic_mimizan(&samples, w, h, &pattern, GAINS).unwrap();
        let gpu = ctx
            .demosaic_mimizan(&samples, w, h, &pattern, GAINS)
            .unwrap();
        held(&format!("{w}x{h} at ({dx}, {dy})"), &cpu, &gpu, w);
    }
}

/// Frames larger than a window, which take the full transform of 1056:
/// a pair of windows, two pairs, and a pair one under the other. The
/// cores meet without a seam.
#[test]
fn a_frame_of_several_windows_is_the_reference_s() {
    let Some(ctx) = context() else {
        return;
    };
    let pattern = CfaPattern::xtrans();
    for (w, h) in [(1000, 28), (2960, 28), (28, 1000)] {
        let (_, samples) = scenes(w, h, &pattern).swap_remove(1);
        let cpu = demosaic_mimizan(&samples, w, h, &pattern, GAINS).unwrap();
        let gpu = ctx
            .demosaic_mimizan(&samples, w, h, &pattern, GAINS)
            .unwrap();
        held(&format!("{w}x{h}"), &cpu, &gpu, w);
    }
}

#[test]
fn samples_that_are_not_numbers_and_small_frames_are_taken_as_the_reference_does() {
    let Some(ctx) = context() else {
        return;
    };
    let pattern = CfaPattern::xtrans();
    let (w, h) = (48, 42);
    let (_, mut samples) = scenes(w, h, &pattern).swap_remove(1);
    samples[20 * w + 20] = f32::NAN;
    samples[21 * w + 22] = f32::INFINITY;
    let cpu = demosaic_mimizan(&samples, w, h, &pattern, GAINS).unwrap();
    let gpu = ctx
        .demosaic_mimizan(&samples, w, h, &pattern, GAINS)
        .unwrap();
    held("not numbers", &cpu, &gpu, w);
    // Too small to hold a frame: bilinear, the same to the bit.
    let small = &samples[..18 * 18];
    assert_eq!(
        demosaic_mimizan(&vec![0.3; 18 * 18], 18, 18, &pattern, None).unwrap(),
        ctx.demosaic_mimizan(&vec![0.3; small.len()], 18, 18, &pattern, None)
            .unwrap()
    );
}

/// Asked where the reference asks (after the search, before each of the
/// bank's 21 priors, and before and after the second step), it gives way
/// at the first yes and asks no more, so no prior runs past it; the
/// context it gave way on then runs a whole demosaic as the reference's.
#[test]
fn it_gives_way_where_the_reference_does_and_runs_again_after() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (120, 96);
    let pattern = CfaPattern::xtrans();
    let (_, samples) = scenes(w, h, &pattern).swap_remove(1);
    let until = |stop_at: usize| {
        let asks = std::cell::Cell::new(0);
        let out = ctx.demosaic_mimizan_until(&samples, w, h, &pattern, GAINS, &|| {
            asks.set(asks.get() + 1);
            asks.get() == stop_at
        });
        (out, asks.get())
    };
    // After the search, before the first prior, after it, before the
    // last, before the second step, and after it.
    for at in [1, 2, 3, 22, 23, 24] {
        let (out, asks) = until(at);
        assert!(
            matches!(out, Err(greycard_gpu::Error::GaveWay)),
            "at {at}: {:?}",
            out.map(|_| ())
        );
        assert_eq!(asks, at, "asked no more after the yes");
    }
    let (out, asks) = until(usize::MAX);
    assert_eq!(asks, 24);
    let cpu = demosaic_mimizan(&samples, w, h, &pattern, GAINS).unwrap();
    held("after giving way", &cpu, &out.unwrap(), w);
}

/// A Bayer pattern, and a small frame whose window has a prime factor
/// the transform does not take, are declined for the CPU to take.
#[test]
fn what_the_device_does_not_take_is_declined() {
    let Some(ctx) = context() else {
        return;
    };
    let declined = |w: usize, h: usize, pattern: &CfaPattern| {
        let err = ctx
            .demosaic_mimizan(&vec![0.5; w * h], w, h, pattern, None)
            .unwrap_err();
        assert!(matches!(err, greycard_gpu::Error::Unsupported(_)), "{err}");
    };
    declined(64, 64, &CfaPattern::rggb());
    // 126 and the margins' 96: 222 is 6 times 37.
    declined(124, 64, &CfaPattern::xtrans());
}

/// The two on a frame the size of a 26 MP X-Trans sensor's, timed:
/// `cargo test --release -p greycard-gpu --test mimizan -- --ignored
/// --nocapture`.
#[test]
#[ignore]
fn a_full_frame_matches_and_is_timed() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (6240, 4160);
    let pattern = CfaPattern::xtrans();
    let (_, samples) = scenes(w, h, &pattern).swap_remove(1);
    // Once to build the pipelines.
    ctx.demosaic_mimizan(&samples, w, h, &pattern, GAINS)
        .unwrap();
    let started = std::time::Instant::now();
    let gpu = ctx
        .demosaic_mimizan(&samples, w, h, &pattern, GAINS)
        .unwrap();
    let on_gpu = started.elapsed();
    let started = std::time::Instant::now();
    let cpu = demosaic_mimizan(&samples, w, h, &pattern, GAINS).unwrap();
    let on_cpu = started.elapsed();
    println!(
        "{w}x{h} on {}: GPU {:.2} s, CPU {:.2} s",
        ctx.name(),
        on_gpu.as_secs_f64(),
        on_cpu.as_secs_f64()
    );
    held("a full frame", &cpu, &gpu, w);
}

/// The two on real X-Trans raws, the paths in `GREYCARD_MIMIZAN_RAWS`
/// separated as the system's `PATH` is, prepared as a develop prepares
/// them: run as the full frame's test is.
#[test]
#[ignore]
fn real_raws_match_and_are_timed() {
    let Some(ctx) = context() else {
        return;
    };
    let Some(raws) = std::env::var_os("GREYCARD_MIMIZAN_RAWS") else {
        println!("SKIPPED: GREYCARD_MIMIZAN_RAWS names no raw");
        return;
    };
    for path in std::env::split_paths(&raws) {
        let frame = greycard_core::decode::decode_path(&path).unwrap();
        let p = greycard_core::develop::prepare(&frame, &Default::default(), false).unwrap();
        let (w, h) = (p.width, p.height);
        let pattern = p.pattern.as_ref().expect("a mosaic");
        let started = std::time::Instant::now();
        let gpu = ctx
            .demosaic_mimizan(&p.samples, w, h, pattern, Some(p.gains))
            .unwrap();
        let on_gpu = started.elapsed();
        let started = std::time::Instant::now();
        let cpu = demosaic_mimizan(&p.samples, w, h, pattern, Some(p.gains)).unwrap();
        let on_cpu = started.elapsed();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        println!(
            "{name}, {w}x{h}: GPU {:.2} s, CPU {:.2} s",
            on_gpu.as_secs_f64(),
            on_cpu.as_secs_f64()
        );
        let (worst, past, line) = measured(&name, &cpu, &gpu, w);
        assert!(
            worst <= STRAY && past as f64 <= STRAYS * cpu.len() as f64,
            "{line}"
        );
    }
}
