//! The GPU X-Trans blend against its CPU reference, both blending into
//! the same detail result (the reference's Markesteijn), so what is
//! held is the blend's alone; and Markesteijn with the blend whole,
//! its result kept on the device, against both.
//!
//! Without a GPU adapter each test says so and returns; it does not
//! pass in silence. (`cargo test` shows the line with `--nocapture`.)

use greycard_core::develop::dual::{
    DualContrast, blend_mimizan_bilinear, blend_xtrans_bilinear, demosaic_markesteijn_bilinear,
};
use greycard_core::develop::noise::NoiseModel;
use greycard_core::develop::xtrans::{Passes, demosaic_markesteijn};
use greycard_core::raw::CfaPattern;
use greycard_gpu::{Context, Error};

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            assert!(
                std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "the GPU X-Trans blend has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is set"
            );
            eprintln!("SKIPPED: the GPU X-Trans blend has nothing to run on ({e})");
            println!("SKIPPED: the GPU X-Trans blend has nothing to run on ({e})");
            None
        }
    }
}

/// A flat mid grey under noise of `noise` with a hard edge and a
/// grating across its right third: flat ground for the blend to take,
/// a flat tile for the automatic threshold, and detail beside them.
fn mosaic(w: usize, h: usize, pattern: &CfaPattern, noise: f32, seed: u64) -> Vec<f32> {
    let mut state = seed | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0
    };
    (0..w * h)
        .map(|i| {
            let (y, x) = (i / w, i % w);
            let c = pattern.color_at(y, x).rgb_index().unwrap();
            let detail = if x > 2 * w / 3 {
                0.3 * f32::from(u8::from((x + y) % 9 < 4))
                    + 0.08 * (x as f32 * 0.7 + y as f32 * 0.4).sin()
            } else {
                0.0
            };
            ((0.25 + detail) * [0.9, 1.0, 0.75][c] + noise * next()).max(0.0)
        })
        .collect()
}

fn model() -> NoiseModel {
    NoiseModel {
        a: [4e-4, 2e-4, 5e-4],
        b: [2e-6, 1e-6, 3e-6],
    }
}

/// The mask's cube root, square root and division, and a lightness on
/// a half unit of L* taking the next entry of the threshold table, as
/// for the Bayer dual (`tests/demosaic.rs`), times how far the detail
/// and bilinear are apart at the pixel; bilinear's own division a few
/// ULP besides.
const TOLERANCE: f32 = 1e-4;

/// The most a value may step where a lightness took the table's next
/// entry, and the share of values that may.
const STEP: f32 = 0.05;
const STEPPED: f64 = 1e-3;

fn holds(cpu: &[f32], gpu: &[f32], w: usize, what: &str) {
    assert_eq!(cpu.len(), gpu.len());
    let mut worst = (0f32, (0, 0));
    let mut over = 0usize;
    for (i, (a, b)) in cpu.iter().zip(gpu).enumerate() {
        let d = (a - b).abs();
        assert!(d.is_finite(), "{what}: value {i}: {a} against {b}");
        if d > worst.0 {
            worst = (d, ((i / 3) % w, (i / 3) / w));
        }
        if d > TOLERANCE {
            over += 1;
        }
    }
    println!(
        "{what}: largest {:e} at {:?}, {over} past {TOLERANCE:e}",
        worst.0, worst.1
    );
    let budget = (cpu.len() as f64 * STEPPED).max(75.0);
    assert!(
        worst.0 <= STEP && over as f64 <= budget,
        "{what}: {over} values past {TOLERANCE:e}, the largest {} at {:?}",
        worst.0,
        worst.1
    );
}

/// Both blends, with Mimizan's floor and without, at every phase of
/// the pattern and under every threshold, against the reference.
#[test]
fn the_blend_matches_the_reference_under_every_threshold() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (200, 180);
    for (k, (dx, dy)) in [(0, 0), (1, 0), (2, 3), (5, 5)].into_iter().enumerate() {
        let p = CfaPattern::xtrans().shifted(dx, dy);
        for contrast in [
            DualContrast::Fixed(0.2),
            DualContrast::Noise(model()),
            DualContrast::Tiles,
        ] {
            let m = mosaic(w, h, &p, 0.01, 31 + k as u64);
            let detail = demosaic_markesteijn(&m, w, h, &p, Passes::Three).unwrap();
            for mimizan in [false, true] {
                let mut cpu = detail.clone();
                let stats = if mimizan {
                    blend_mimizan_bilinear(&mut cpu, &m, w, h, &p, contrast)
                } else {
                    blend_xtrans_bilinear(&mut cpu, &m, w, h, &p, contrast)
                }
                .unwrap();
                assert!(
                    stats.flat_fraction > 0.05,
                    "({dx}, {dy}) {contrast:?} blends: {stats:?}"
                );
                let mut gpu = detail.clone();
                if mimizan {
                    ctx.blend_mimizan_bilinear(&mut gpu, &m, w, h, &p, contrast)
                } else {
                    ctx.blend_xtrans_bilinear(&mut gpu, &m, w, h, &p, contrast)
                }
                .unwrap();
                let what = if mimizan {
                    "Mimizan's"
                } else {
                    "Markesteijn's"
                };
                holds(
                    &cpu,
                    &gpu,
                    w,
                    &format!("{what} blend ({dx}, {dy}) {contrast:?}"),
                );
            }
        }
    }
}

/// A threshold of zero is the detail alone, on both.
#[test]
fn a_zero_threshold_leaves_the_detail() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (64, 48);
    let p = CfaPattern::xtrans();
    let m = mosaic(w, h, &p, 0.01, 3);
    let detail = demosaic_markesteijn(&m, w, h, &p, Passes::Three).unwrap();
    let mut gpu = detail.clone();
    ctx.blend_xtrans_bilinear(&mut gpu, &m, w, h, &p, DualContrast::Fixed(0.0))
        .unwrap();
    assert!(gpu == detail);
}

/// A frame worked in bands is the frame worked whole, to the bit, on
/// widths and heights that are no multiple of the pattern's six, with
/// the bands' halos reaching back over results already written.
#[test]
fn bands_are_the_whole_frame_to_the_bit() {
    let Some(ctx) = context() else {
        return;
    };
    let p = CfaPattern::xtrans().shifted(1, 2);
    for ((w, h), contrast) in [
        ((72, 301), DualContrast::Fixed(0.15)),
        ((73, 299), DualContrast::Noise(model())),
    ] {
        let m = mosaic(w, h, &p, 0.01, 5);
        let detail = demosaic_markesteijn(&m, w, h, &p, Passes::Three).unwrap();
        let run = || {
            let mut a = detail.clone();
            ctx.blend_xtrans_bilinear(&mut a, &m, w, h, &p, contrast)
                .unwrap();
            let mut b = detail.clone();
            ctx.blend_mimizan_bilinear(&mut b, &m, w, h, &p, contrast)
                .unwrap();
            [a, b]
        };
        let whole = run();
        assert!(whole[0] != detail, "{contrast:?} blends at all");
        for rows in [65, 66, 80, 131, 220] {
            ctx.limit_demosaic_bands(Some(rows));
            let banded = run();
            ctx.limit_demosaic_bands(None);
            for (what, (a, b)) in ["Markesteijn's", "Mimizan's"]
                .iter()
                .zip(whole.iter().zip(&banded))
            {
                assert!(
                    a == b,
                    "{what} blend {w}x{h} {contrast:?} in bands of {rows}"
                );
            }
        }
    }
}

/// A Bayer mosaic, a frame too small, and a detail of the wrong size
/// are the CPU's, and the detail comes back as it went.
#[test]
fn what_it_does_not_take_is_unsupported() {
    let Some(ctx) = context() else {
        return;
    };
    let unsupported = |r: greycard_gpu::Result<()>| matches!(r, Err(Error::Unsupported(_)));
    let contrast = DualContrast::Fixed(0.2);
    let (w, h) = (40, 40);
    let bayer = CfaPattern::rggb();
    let m = mosaic(w, h, &bayer, 0.01, 7);
    let mut rgb = vec![0.5f32; w * h * 3];
    assert!(unsupported(
        ctx.blend_xtrans_bilinear(&mut rgb, &m, w, h, &bayer, contrast)
    ));
    let p = CfaPattern::xtrans();
    let (w, h) = (12, 40);
    let m = mosaic(w, h, &p, 0.01, 7);
    let mut rgb = vec![0.5f32; w * h * 3];
    assert!(unsupported(
        ctx.blend_xtrans_bilinear(&mut rgb, &m, w, h, &p, contrast)
    ));
    assert!(rgb.iter().all(|&v| v == 0.5));
    let mut short = vec![0.5f32; w * h];
    assert!(unsupported(
        ctx.blend_xtrans_bilinear(&mut short, &m, w, h, &p, contrast)
    ));
}

/// The blend on the GPU against the CPU's, both into the same
/// Markesteijn, at the 40 MP of an X-T5 under the noise model: best of
/// three warm on the GPU, once on the CPU over every thread rayon has.
/// A measurement, not a test.
#[test]
#[ignore]
fn timing() {
    let Some(ctx) = context() else {
        return;
    };
    println!(
        "on {}, CPU on {} threads",
        ctx.name(),
        rayon::current_num_threads()
    );
    let (w, h) = (7728, 5152);
    let p = CfaPattern::xtrans();
    let m = mosaic(w, h, &p, 0.01, 3);
    let detail = demosaic_markesteijn(&m, w, h, &p, Passes::Three).unwrap();
    let contrast = DualContrast::Noise(model());
    let best = |run: &dyn Fn()| {
        (0..4)
            .map(|_| {
                let t = std::time::Instant::now();
                run();
                t.elapsed().as_secs_f64()
            })
            .skip(1)
            .fold(f64::INFINITY, f64::min)
    };
    let blend = best(&|| {
        let mut rgb = detail.clone();
        ctx.blend_xtrans_bilinear(&mut rgb, &m, w, h, &p, contrast)
            .unwrap();
    });
    let apart = best(&|| {
        let mut rgb = ctx
            .demosaic_markesteijn(&m, w, h, &p, Passes::Three)
            .unwrap();
        ctx.blend_xtrans_bilinear(&mut rgb, &m, w, h, &p, contrast)
            .unwrap();
    });
    let kept = best(&|| {
        ctx.demosaic_markesteijn_bilinear(&m, w, h, &p, contrast)
            .unwrap();
    });
    let mut rgb = detail.clone();
    let t = std::time::Instant::now();
    blend_xtrans_bilinear(&mut rgb, &m, w, h, &p, contrast).unwrap();
    let cpu = t.elapsed().as_secs_f64();
    println!(
        "{w}x{h}: the blend: GPU {blend:.3} s (the detail's clone with it), CPU {cpu:.3} s; \
         Markesteijn and the blend on the GPU: read back between {apart:.3} s, kept {kept:.3} s"
    );
}

/// Markesteijn and the blend whole, Markesteijn's result kept on the
/// device and its border sent up beside it: the device's Markesteijn
/// read back and blended from the host to the bit, the same kernels on
/// the same values, and so the reference's within the blend's
/// tolerance. In bands and in a frame of several buffers alike; the
/// automatic search and a zero threshold take their own ways.
#[test]
fn markesteijn_and_the_blend_kept_on_the_device_are_the_host_s() {
    let Some(ctx) = context() else {
        return;
    };
    for ((w, h), (dx, dy), contrast) in [
        ((200, 180), (0, 0), DualContrast::Fixed(0.2)),
        ((131, 203), (2, 3), DualContrast::Noise(model())),
        ((200, 180), (5, 1), DualContrast::Tiles),
        ((64, 48), (0, 0), DualContrast::Fixed(0.0)),
    ] {
        let p = CfaPattern::xtrans().shifted(dx, dy);
        let m = mosaic(w, h, &p, 0.01, 41);
        let mut host = ctx
            .demosaic_markesteijn(&m, w, h, &p, Passes::Three)
            .unwrap();
        ctx.blend_xtrans_bilinear(&mut host, &m, w, h, &p, contrast)
            .unwrap();
        let what = format!("{w}x{h} ({dx}, {dy}) {contrast:?}");
        let kept = ctx
            .demosaic_markesteijn_bilinear(&m, w, h, &p, contrast)
            .unwrap();
        assert!(kept == host, "{what}");
        for (rows, frame_rows) in [(66, None), (80, Some(37)), (131, Some(100))] {
            ctx.limit_demosaic_bands(Some(rows));
            ctx.limit_demosaic_frame_buffers(frame_rows);
            let banded = ctx.demosaic_markesteijn_bilinear(&m, w, h, &p, contrast);
            ctx.limit_demosaic_bands(None);
            ctx.limit_demosaic_frame_buffers(None);
            assert!(banded.unwrap() == host, "{what} in bands of {rows}");
        }
        let (cpu, _) = demosaic_markesteijn_bilinear(&m, w, h, &p, contrast).unwrap();
        holds(&cpu, &kept, w, &format!("Markesteijn and the blend {what}"));
    }
}

/// A blend the device fails, out of memory or reading back half way,
/// leaves the detail as it came, for the reference's blend to take.
#[test]
fn a_failed_blend_leaves_the_detail_as_it_came() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (73, 299);
    let p = CfaPattern::xtrans();
    let m = mosaic(w, h, &p, 0.01, 9);
    let detail = demosaic_markesteijn(&m, w, h, &p, Passes::Three).unwrap();
    let contrast = DualContrast::Noise(model());
    // In bands, so the read back fails after the first band landed.
    ctx.limit_demosaic_bands(Some(80));
    for fail in [
        |c: &Context| c.fail_memory_next(1),
        |c: &Context| c.fail_read_backs(2),
    ] {
        fail(&ctx);
        let mut rgb = detail.clone();
        let failed = ctx.blend_mimizan_bilinear(&mut rgb, &m, w, h, &p, contrast);
        assert!(
            matches!(failed, Err(Error::OutOfMemory { .. } | Error::ReadBack(_))),
            "{failed:?}"
        );
        assert!(rgb == detail, "the detail was touched");
    }
    ctx.limit_demosaic_bands(None);
}

/// Markesteijn kept on the device for the blend, failing there short of
/// a lost device, out of memory before it starts or reading back after
/// Markesteijn has run, takes the read-back way and gives its result.
#[test]
fn markesteijn_kept_on_the_device_falls_back_to_the_host() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (200, 180);
    let p = CfaPattern::xtrans();
    let m = mosaic(w, h, &p, 0.01, 13);
    let contrast = DualContrast::Fixed(0.2);
    let mut host = ctx
        .demosaic_markesteijn(&m, w, h, &p, Passes::Three)
        .unwrap();
    ctx.blend_xtrans_bilinear(&mut host, &m, w, h, &p, contrast)
        .unwrap();
    for fail in [
        |c: &Context| c.fail_memory_next(1),
        |c: &Context| c.fail_read_backs(1),
    ] {
        fail(&ctx);
        let got = ctx
            .demosaic_markesteijn_bilinear(&m, w, h, &p, contrast)
            .unwrap();
        assert!(got == host);
    }
}
