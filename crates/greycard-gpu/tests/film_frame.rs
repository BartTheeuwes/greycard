//! The film's spatial passes and whole print on the GPU against their
//! CPU references in greycard-film: each blur greycard-film makes
//! (`Mixture::apply`), each stage of `Film` alone (`halation`,
//! `develop`, `grain`, `scan` on the folded path), and the whole print
//! (`Film::render` on `Path::Folded`) on a made frame at two sizes.
//!
//! The GPU reads the reference's own kernels, tables, and random
//! streams, so where the two differ it is f32 arithmetic against f64
//! (the per-pixel model's and the draws'), and the order a device may
//! fuse a multiply and an add in. Each test states its tolerance and
//! why beside it. The grain is the one random pass: the GPU's field is
//! the reference's (the same pcg3d of the same key, pixel, and
//! counter), but its draws run in f32, so a grain count can tip by one
//! where a draw lands within f32's rounding of a boundary. Its tests
//! hold the share of pixels so touched and how far, beside the field's
//! statistics.
//!
//! The made pack's cases run wherever there is an adapter; without one
//! each test says so and returns, and with `GREYCARD_REQUIRE_GPU` set
//! it fails instead. The real pack's case is ignored and wants
//! `GREYCARD_FILM_DATA`.

use std::path::PathBuf;

use greycard_core::image::WorkingImage;
use greycard_film::frame::{Image as FilmImage, pixel_um};
use greycard_film::grain::GlareParams;
use greycard_film::spatial::{Mixture, Plane, Rect};
use greycard_film::{DATA_ENV, Film, Pack, Params, Path, SpatialParams};
use greycard_gpu::{Context, FilmStage};

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            assert!(
                std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "the GPU film print has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is set"
            );
            eprintln!("SKIPPED: the GPU film print has nothing to run on ({e})");
            println!("SKIPPED: the GPU film print has nothing to run on ({e})");
            None
        }
    }
}

/// A made frame of three planes: a ramp, a little noise from a hash,
/// a lamp far brighter than the rest, and a hard edge.
fn planes(w: usize, h: usize, scale: f32, floor: f32) -> [Plane; 3] {
    let rect = Rect::new(0, 0, w, h);
    std::array::from_fn(|c| {
        let mut p = Plane::zeros(rect);
        for y in 0..h {
            for x in 0..w {
                let hash = ((x * 73_856_093) ^ (y * 19_349_663) ^ (c * 83_492_791)) % 1000;
                let mut v = floor
                    + scale * (0.2 + 0.6 * x as f32 / w as f32)
                    + scale * 0.05 * hash as f32 / 1000.0;
                if x > w * 2 / 3 {
                    v += scale * 0.4;
                }
                if (x as i64 - w as i64 / 3).abs() < 3 && (y as i64 - h as i64 / 2).abs() < 3 {
                    v += scale * (60.0 + 10.0 * c as f32);
                }
                p.data[y * w + x] = v;
            }
        }
        p
    })
}

fn to_working(p: &[Plane; 3]) -> WorkingImage {
    let r = p[0].rect;
    let mut img = WorkingImage::new(r.w, r.h);
    for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        *px = [p[0].data[i], p[1].data[i], p[2].data[i]];
    }
    img
}

fn from_working(img: &WorkingImage) -> [Plane; 3] {
    let rect = Rect::new(0, 0, img.width, img.height);
    std::array::from_fn(|c| Plane {
        rect,
        data: img.data.iter().skip(c).step_by(3).copied().collect(),
    })
}

/// The GPU's planes after `run` on `input`.
fn on_gpu(
    ctx: &Context,
    input: &[Plane; 3],
    run: impl Fn(&greycard_gpu::Image) -> greycard_gpu::Result<greycard_gpu::Image>,
) -> [Plane; 3] {
    let up = ctx.upload(&to_working(input)).unwrap();
    let out = run(&up).unwrap();
    from_working(&ctx.download(&out).unwrap())
}

/// The worst difference of two sets of planes, over the largest
/// magnitude of the reference's: (worst, at which channel and pixel,
/// largest magnitude).
fn worst(gpu: &[Plane; 3], cpu: &[Plane; 3]) -> (f64, (usize, usize), f64) {
    let mut w = (0.0f64, (0, 0), 0.0f64);
    for c in 0..3 {
        assert_eq!(gpu[c].rect, cpu[c].rect);
        for (i, (a, b)) in gpu[c].data.iter().zip(&cpu[c].data).enumerate() {
            let d = (*a as f64 - *b as f64).abs();
            assert!(!d.is_nan(), "channel {c} at {i}: {a} against {b}");
            w.2 = w.2.max((*b as f64).abs());
            if d > w.0 {
                w.0 = d;
                w.1 = (c, i);
            }
        }
    }
    w
}

fn pack() -> Pack {
    greycard_film::testing::synthetic_pack_for_frames()
}

fn film(pack: &Pack, film: &str, params: &Params, sp: &SpatialParams) -> Film {
    Film::new(pack, film, "test_paper", params, sp).unwrap()
}

/// Every kind of blur greycard-film makes, on frames whose sides are
/// not a multiple of any cell: the truncated Gaussian under 3 pixels,
/// the recursion's response to 6, the coarse grid past it (cells of 2
/// to 32 pixels, and the stretched shape past 24), the exponential's
/// three Gaussians, and the blends the halation and the couplers make.
///
/// Tolerance: 2e-6 of the frame's largest value. The GPU sums the same
/// taps in the same order as the reference; what is left is a device
/// fusing a multiply into an add, about an ulp a tap, and the lamp is
/// 300 times the background, so the background's error is a few ulps
/// of the lamp's.
#[test]
fn the_blurs_meet_the_reference() {
    let Some(ctx) = context() else { return };
    let mixtures: Vec<(String, Mixture)> =
        [0.4, 0.65, 1.5, 2.9, 3.0, 4.5, 6.0, 7.0, 13.0, 30.0, 61.0]
            .into_iter()
            .map(|s| (format!("Gaussian {s}"), Mixture::gaussian(s)))
            .chain([
                ("exponential 5".to_string(), Mixture::exponential(5.0)),
                (
                    "the couplers' at 6 µm".to_string(),
                    Mixture::blend(
                        0.94,
                        &Mixture::gaussian(20.0 / 6.0),
                        0.06,
                        &Mixture::exponential(200.0 / 6.0),
                    ),
                ),
                (
                    "weights of none".to_string(),
                    Mixture::blend(0.0, &Mixture::gaussian(2.0), 0.0, &Mixture::gaussian(9.0)),
                ),
            ])
            .collect();
    for (w, h) in [(97, 61), (203, 131)] {
        let src = planes(w, h, 1.0, 0.0);
        let up = ctx.upload(&to_working(&src)).unwrap();
        for (name, mix) in &mixtures {
            let gpu = from_working(&ctx.download(&ctx.film_mixture(&up, mix).unwrap()).unwrap());
            let cpu: [Plane; 3] = std::array::from_fn(|c| mix.apply(&src[c], w, h, src[c].rect, 2));
            let (d, at, peak) = worst(&gpu, &cpu);
            println!("{name} on {w}x{h}: {d:.2e} of {peak:.1} at {at:?}");
            assert!(d <= 2e-6 * peak, "{name} on {w}x{h}: {d:.2e} at {at:?}");
        }
    }
}

/// The halation and the scatter on a linear exposure with a lamp, at
/// a pitch where the bounces run on the coarse grid.
///
/// Tolerance: 2e-6 of the largest value, the blurs' (it is blurs and a
/// blend of two).
#[test]
fn the_halation_meets_the_reference() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    let (w, h) = (160, 107);
    let raw = planes(w, h, 0.5, 0.0);
    // At the film's own amount, and at half and twice it.
    for (px, amount) in [(2.0, 1.0), (6.0, 1.0), (6.0, 0.5), (6.0, 2.0)] {
        let mut sp = SpatialParams::off(px);
        let mut hal = greycard_film::frame::Halation::for_film(&pack.profiles["test_film"]);
        hal.strength = [0.3, 0.1, 0.02];
        sp.halation = Some(hal.at(amount));
        let f = film(&pack, "test_film", &Params::new(), &sp);
        let passes = ctx.film_passes(&f).unwrap();
        let gpu = on_gpu(&ctx, &raw, |i| {
            ctx.film_stage(i, &passes, FilmStage::Halation)
        });
        let cpu = f.halation(&raw, w, h, Rect::new(0, 0, w, h), 2);
        let (d, at, peak) = worst(&gpu, &cpu);
        println!("halation at {amount}, {px} µm: {d:.2e} of {peak:.1} at {at:?}");
        assert!(d <= 2e-6 * peak, "{amount}, {px} µm: {d:.2e} at {at:?}");
    }
}

/// A log exposure from a scene's: a ramp of nine stops with a lamp.
fn log_exposure(w: usize, h: usize) -> [Plane; 3] {
    let mut p = planes(w, h, 1.0, 0.0);
    for plane in &mut p {
        for v in &mut plane.data {
            *v = (0.01 * 2f32.powf(9.0 * *v / 1.5)).log10().min(3.0);
        }
    }
    p
}

/// The couplers' correction, spread by their diffusion, and the
/// density developed from it, with the grain off: a negative and a
/// slide, couplers on and off.
///
/// Tolerance: 1e-5 in density. The curves are read in f32 where the
/// reference reads them in f64, about 1e-7 of a density of 3; the
/// couplers' correction is a curve and a matrix ahead of a curve, and
/// its spread a blur, which keeps that.
#[test]
fn the_development_meets_the_reference() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    let (w, h) = (150, 100);
    let log = log_exposure(w, h);
    for (name, stock, couplers) in [
        ("a negative", "test_film", true),
        ("a negative without couplers", "test_film", false),
        ("a slide", "test_slide", true),
    ] {
        let params = Params {
            couplers,
            ..Params::new()
        };
        let sp = SpatialParams {
            coupler_diffusion: Some(Default::default()),
            ..SpatialParams::off(6.0)
        };
        let f = film(&pack, stock, &params, &sp);
        let passes = ctx.film_passes(&f).unwrap();
        let gpu = on_gpu(&ctx, &log, |i| {
            ctx.film_stage(i, &passes, FilmStage::Develop)
        });
        let cpu = f.develop(&log, w, h, Rect::new(0, 0, w, h), 2);
        let (d, at, peak) = worst(&gpu, &cpu);
        println!("{name}: {d:.2e} of {peak:.2} at {at:?}");
        assert!(d <= 1e-5, "{name}: {d:.2e} at {at:?}");
    }
}

/// A density for the grain: flat patches of six greys and a ramp.
fn density(w: usize, h: usize) -> [Plane; 3] {
    let rect = Rect::new(0, 0, w, h);
    std::array::from_fn(|c| {
        let mut p = Plane::zeros(rect);
        for y in 0..h {
            for x in 0..w {
                let band = (6 * y / h) as f32;
                p.data[y * w + x] = if x < w / 2 {
                    0.05 + 0.45 * band + 0.1 * c as f32
                } else {
                    3.0 * (x - w / 2) as f32 / (w / 2) as f32
                };
            }
        }
        p
    })
}

/// What a grain's comparison found: the share of values off by more
/// than rounding, the worst of them, and the means and variances of the
/// two fields.
struct Compared {
    tipped: f64,
    worst: f64,
    means: (f64, f64),
    vars: (f64, f64),
}

fn compare_grain(gpu: &[Plane; 3], cpu: &[Plane; 3], rounding: f64) -> Compared {
    let (mut tipped, mut n, mut worst) = (0usize, 0usize, 0.0f64);
    let (mut sg, mut sc, mut qg, mut qc) = (0.0, 0.0, 0.0, 0.0);
    for c in 0..3 {
        for (a, b) in gpu[c].data.iter().zip(&cpu[c].data) {
            let (a, b) = (*a as f64, *b as f64);
            assert!(a.is_finite() && b.is_finite(), "{a} against {b}");
            let d = (a - b).abs();
            n += 1;
            if d > rounding {
                tipped += 1;
                worst = worst.max(d);
            }
            sg += a;
            sc += b;
            qg += a * a;
            qc += b * b;
        }
    }
    let n = n as f64;
    let (mg, mc) = (sg / n, sc / n);
    Compared {
        tipped: tipped as f64 / n,
        worst,
        means: (mg, mc),
        vars: (qg / n - mg * mg, qc / n - mc * mc),
    }
}

/// The most of any one row's or column's values, in any plane, off by
/// more than `rounding`: tipped grains land anywhere, and a pass wrong
/// along an edge or a band piles its errors up there.
fn planes_most_in_a_line(gpu: &[Plane; 3], cpu: &[Plane; 3], rounding: f64) -> f64 {
    let r = cpu[0].rect;
    let mut most = 0.0f64;
    for c in 0..3 {
        let off = |x: usize, y: usize| {
            let i = y * r.w + x;
            (gpu[c].data[i] as f64 - cpu[c].data[i] as f64).abs() > rounding
        };
        for y in 0..r.h {
            most = most.max((0..r.w).filter(|&x| off(x, y)).count() as f64 / r.w as f64);
        }
        for x in 0..r.w {
            most = most.max((0..r.h).filter(|&y| off(x, y)).count() as f64 / r.h as f64);
        }
    }
    most
}

/// A print's interleaved values against the reference's: the worst
/// difference, the share past 1e-4, the mean difference, and the most
/// of a row's or a column's values past 1e-4 in any channel.
fn print_apart(gpu: &[f32], cpu: &[f32], w: usize, h: usize) -> (f64, f64, f64, f64) {
    let (mut worst, mut past, mut sum) = (0.0f64, 0usize, 0.0f64);
    for (a, b) in gpu.iter().zip(cpu) {
        let d = *a as f64 - *b as f64;
        assert!(d.is_finite(), "{a} against {b}");
        worst = worst.max(d.abs());
        past += usize::from(d.abs() > 1e-4);
        sum += d;
    }
    let planes: Vec<Plane> = (0..6)
        .map(|k| {
            let src = if k < 3 { gpu } else { cpu };
            Plane {
                rect: Rect::new(0, 0, w, h),
                data: src.iter().skip(k % 3).step_by(3).copied().collect(),
            }
        })
        .collect();
    let [g0, g1, g2, c0, c1, c2]: [Plane; 6] = planes.try_into().ok().unwrap();
    let line = planes_most_in_a_line(&[g0, g1, g2], &[c0, c1, c2], 1e-4);
    let n = gpu.len() as f64;
    (worst, past as f64 / n, sum / n, line)
}

/// The grain on a density of flat greys and a ramp, at three pitches:
/// coarse and fine, and one fine enough for the micro-structure.
///
/// The GPU draws the reference's field: the same hash of the same key,
/// pixel, and counter, the same Poisson algorithm (Knuth's under a mean
/// of 12, Hörmann's PTRS above) on the same uniforms. The draws are f32
/// against f64, so a draw tips where a uniform, the PTRS candidate's
/// floor, or its acceptance lands within f32's rounding of the
/// boundary: a floor or a Knuth product moves the count by one, but an
/// acceptance taken on one side and not the other draws the next
/// candidate afresh, which may land many grains away. So a tipped value
/// is bounded by what a fresh draw of the same grain moves any value
/// ([`fresh_draw`]'s argument), not by one grain: the reference's grain
/// from another seed against its own, worst over the frame.
/// Held: values within 2e-5 of the reference (f32 through the draw and
/// the blurs of densities to 3) everywhere but under 1% of them (0.46%
/// on lavapipe at 6 µm, 0.70% on an RTX 5070 Ti); none of those further
/// than the fresh draw moves any value; no row or column of a channel
/// with half its values past 2e-5, where a pass wrong along an edge or
/// a line would pile them up (12.8% at most measured, along the ramp's
/// densest columns, where the draws' means are largest); and the two
/// fields' means within 1e-4 and variances within 0.5%.
#[test]
fn the_grain_is_the_references_field() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    let (w, h) = (240, 180);
    let d = density(w, h);
    for px in [6.0, 2.0, 0.4] {
        let sp = SpatialParams {
            grain: Some(Default::default()),
            seed: 9,
            ..SpatialParams::off(px)
        };
        let f = film(&pack, "test_film", &Params::new(), &sp);
        let passes = ctx.film_passes(&f).unwrap();
        let gpu = on_gpu(&ctx, &d, |i| ctx.film_stage(i, &passes, FilmStage::Grain));
        let cpu = f.grain(&d, w, h, Rect::new(0, 0, w, h), 2);
        let m = compare_grain(&gpu, &cpu, 2e-5);
        let again = greycard_film::testing::with_seed(&f, sp.seed + 1).grain(
            &d,
            w,
            h,
            Rect::new(0, 0, w, h),
            2,
        );
        let fresh = compare_grain(&again, &cpu, 0.0).worst;
        let line = planes_most_in_a_line(&gpu, &cpu, 2e-5);
        println!(
            "grain at {px} µm: {:.3}% tipped, the worst {:.2e} against a fresh draw's {fresh:.2e}, \
             {:.1}% at most in a line; means {:.5} {:.5}, variances {:.4e} {:.4e}",
            100.0 * m.tipped,
            m.worst,
            100.0 * line,
            m.means.0,
            m.means.1,
            m.vars.0,
            m.vars.1
        );
        assert!(m.tipped < 0.01, "{px} µm: {:.3}% tipped", 100.0 * m.tipped);
        assert!(m.worst <= fresh, "{px} µm: {} against {fresh}", m.worst);
        assert!(line <= 0.5, "{px} µm: {line}");
        assert!((m.means.0 - m.means.1).abs() < 1e-4, "{px} µm");
        assert!((m.vars.0 / m.vars.1 - 1.0).abs() < 0.005, "{px} µm");
        // The seed moves it: a different field, not the same one.
        let other = film(
            &pack,
            "test_film",
            &Params::new(),
            &SpatialParams { seed: 10, ..sp },
        );
        let passes = ctx.film_passes(&other).unwrap();
        let moved = on_gpu(&ctx, &d, |i| ctx.film_stage(i, &passes, FilmStage::Grain));
        assert!(compare_grain(&moved, &cpu, 2e-5).tipped > 0.5, "{px} µm");
    }
}

/// A black and white film's grain and halation on the GPU, on a
/// density and an exposure alike on the three channels: the reference's
/// field as for color (the bounds of [`the_grain_is_the_references_field`]),
/// and its three channels alike to the bit, as the reference's are: one
/// random stream and the first channel's numbers on all three.
#[test]
fn black_and_white_grain_and_halation_are_one_channels() {
    let Some(ctx) = context() else { return };
    let pack = greycard_film::testing::synthetic_pack_bw();
    let (w, h) = (240, 180);
    let rect = Rect::new(0, 0, w, h);
    let alike = |p: [Plane; 3]| {
        let [a, ..] = &p;
        [a.clone(), a.clone(), a.clone()]
    };
    let d = alike(density(w, h));
    let raw = alike(planes(w, h, 0.5, 0.0));
    let same = |p: &[Plane; 3]| p[0].data == p[1].data && p[1].data == p[2].data;
    for px in [6.0, 2.0] {
        let sp = SpatialParams {
            grain: Some(Default::default()),
            halation: Some(greycard_film::frame::Halation::for_film(
                &pack.profiles["test_bw"],
            )),
            seed: 9,
            ..SpatialParams::off(px)
        };
        let f = Film::new(&pack, "test_bw", "test_bw_print", &Params::new(), &sp).unwrap();
        let passes = ctx.film_passes(&f).unwrap();
        let gpu = on_gpu(&ctx, &d, |i| ctx.film_stage(i, &passes, FilmStage::Grain));
        let cpu = f.grain(&d, w, h, rect, 2);
        assert!(same(&cpu), "{px} µm: the reference's channels part");
        assert!(same(&gpu), "{px} µm: the GPU's channels part");
        let m = compare_grain(&gpu, &cpu, 2e-5);
        let fresh = compare_grain(
            &greycard_film::testing::with_seed(&f, sp.seed + 1).grain(&d, w, h, rect, 2),
            &cpu,
            0.0,
        )
        .worst;
        println!(
            "black and white grain at {px} µm: {:.3}% tipped, the worst {:.2e} against a fresh \
             draw's {fresh:.2e}; means {:.5} {:.5}",
            100.0 * m.tipped,
            m.worst,
            m.means.0,
            m.means.1
        );
        assert!(m.tipped < 0.01, "{px} µm: {:.3}% tipped", 100.0 * m.tipped);
        assert!(m.worst <= fresh, "{px} µm: {} against {fresh}", m.worst);
        assert!((m.means.0 - m.means.1).abs() < 1e-4, "{px} µm");

        let gpu = on_gpu(&ctx, &raw, |i| {
            ctx.film_stage(i, &passes, FilmStage::Halation)
        });
        let cpu = f.halation(&raw, w, h, rect, 2);
        assert!(
            same(&cpu) && same(&gpu),
            "{px} µm: the halation's channels part"
        );
        let (d, at, peak) = worst(&gpu, &cpu);
        println!("black and white halation at {px} µm: {d:.2e} of {peak:.1} at {at:?}");
        assert!(d <= 2e-6 * peak, "{px} µm: {d:.2e} at {at:?}");
    }
}

/// The grain at half and twice the film's own amount, the blend and the
/// wider swing: the reference's field, by the bounds of
/// [`the_grain_is_the_references_field`]; and at 1 the film's own print
/// on the device to the bit.
#[test]
fn the_grains_amounts_are_the_references_field() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    let (w, h) = (240, 180);
    let d = density(w, h);
    let own = greycard_film::grain::GrainParams::default();
    let at = |px: f64, grain| {
        let sp = SpatialParams {
            grain: Some(grain),
            seed: 9,
            ..SpatialParams::off(px)
        };
        let f = film(&pack, "test_film", &Params::new(), &sp);
        let passes = ctx.film_passes(&f).unwrap();
        let gpu = on_gpu(&ctx, &d, |i| ctx.film_stage(i, &passes, FilmStage::Grain));
        (f, gpu)
    };
    for px in [6.0, 2.0] {
        for amount in [0.5, 2.0] {
            let (f, gpu) = at(px, own.at(amount));
            let rect = Rect::new(0, 0, w, h);
            let cpu = f.grain(&d, w, h, rect, 2);
            let m = compare_grain(&gpu, &cpu, 2e-5);
            let again = greycard_film::testing::with_seed(&f, 10).grain(&d, w, h, rect, 2);
            let fresh = compare_grain(&again, &cpu, 0.0).worst;
            let line = planes_most_in_a_line(&gpu, &cpu, 2e-5);
            println!(
                "grain at {amount}, {px} µm: {:.3}% tipped, the worst {:.2e} against {fresh:.2e}, \
                 {:.1}% at most in a line",
                100.0 * m.tipped,
                m.worst,
                100.0 * line
            );
            assert!(m.tipped < 0.01, "{amount}, {px} µm: {}", m.tipped);
            assert!(m.worst <= fresh, "{amount}, {px} µm: {}", m.worst);
            assert!(line <= 0.5, "{amount}, {px} µm: {line}");
            assert!((m.means.0 - m.means.1).abs() < 1e-4, "{amount}, {px} µm");
            assert!((m.vars.0 / m.vars.1 - 1.0).abs() < 0.005, "{amount}");
        }
        let (_, plain) = at(px, own);
        let (_, one) = at(px, own.at(1.0));
        for c in 0..3 {
            assert!(plain[c].data == one[c].data, "{px} µm");
        }
    }
}

/// The grain's brightness and its color at amounts of their own, on
/// each side of the film's and none: the reference's field, by the
/// bounds of [`the_grain_is_the_references_field`] but one. A layer's
/// rounding reaches the others through the neutral the brightness is
/// laid on as, so the 2e-5 is times its largest part (six, for the made
/// paper).
#[test]
fn the_split_grain_is_the_references_field() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    let (w, h) = (240, 180);
    let d = density(w, h);
    let rect = Rect::new(0, 0, w, h);
    let own = greycard_film::grain::GrainParams::default();
    for px in [6.0, 0.4] {
        for (brightness, color) in [
            (1.0, 0.0),
            (0.0, 1.0),
            (0.5, 0.25),
            (0.5, 1.5),
            (2.0, 0.0),
            (1.5, 2.0),
        ] {
            let sp = SpatialParams {
                grain: Some(own.split(brightness, color)),
                seed: 9,
                ..SpatialParams::off(px)
            };
            let f = film(&pack, "test_film", &Params::new(), &sp);
            let split = f.plans().grain.unwrap().color.unwrap();
            let within = 2e-5 * f64::from(split.neutral.into_iter().fold(1.0, f32::max));
            let passes = ctx.film_passes(&f).unwrap();
            let gpu = on_gpu(&ctx, &d, |i| ctx.film_stage(i, &passes, FilmStage::Grain));
            let cpu = f.grain(&d, w, h, rect, 2);
            let m = compare_grain(&gpu, &cpu, within);
            let again = greycard_film::testing::with_seed(&f, 10).grain(&d, w, h, rect, 2);
            let fresh = compare_grain(&again, &cpu, 0.0).worst;
            let line = planes_most_in_a_line(&gpu, &cpu, within);
            println!(
                "brightness {brightness}, color {color}, {px} µm: {:.3}% tipped, the worst \
                 {:.2e} against {fresh:.2e}, {:.1}% at most in a line",
                100.0 * m.tipped,
                m.worst,
                100.0 * line
            );
            let at = format!("{brightness} {color}, {px} µm");
            assert!(m.tipped < 0.01, "{at}: {}", m.tipped);
            assert!(m.worst <= fresh, "{at}: {}", m.worst);
            assert!(line <= 0.5, "{at}: {line}");
            assert!((m.means.0 - m.means.1).abs() < 1e-4, "{at}");
            assert!((m.vars.0 / m.vars.1 - 1.0).abs() < 0.005, "{at}");
        }
    }
}

/// Printing and the folded scan with the glare and the unsharp mask,
/// printed and scanned, and a slide scanned.
///
/// Tolerance: 4e-5 in the linear output. The per-pixel model against
/// its reference is within 2e-5 (the film test's bound); the unsharp
/// mask's 0.7 amount adds up to 1.7 times that, and the glare is three
/// ten-thousandths of white, its f32 draw a millionth of that.
#[test]
fn the_scan_meets_the_reference() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    let (w, h) = (130, 90);
    let d = density(w, h);
    for (name, stock, params) in [
        ("printed", "test_film", Params::new()),
        (
            "a slide scanned",
            "test_slide",
            Params {
                scan_film: true,
                ..Params::new()
            },
        ),
    ] {
        let sp = SpatialParams {
            glare: Some(GlareParams::default()),
            unsharp: Some((0.7, 0.7)),
            seed: 3,
            ..SpatialParams::off(6.0)
        };
        let f = film(&pack, stock, &params, &sp);
        let passes = ctx.film_passes(&f).unwrap();
        let gpu = on_gpu(&ctx, &d, |i| ctx.film_stage(i, &passes, FilmStage::Scan));
        let cpu = f.scan(&d, w, h, Rect::new(0, 0, w, h), Path::Folded, 2);
        let (diff, at, peak) = worst(&gpu, &cpu);
        println!("{name}: {diff:.2e} of {peak:.3} at {at:?}");
        assert!(diff <= 4e-5, "{name}: {diff:.2e} at {at:?}");
    }
}

/// A scene: a ramp of stops across, colors down, and a lamp.
fn scene(w: usize, h: usize) -> FilmImage {
    let mut img = FilmImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            let g = 0.18 * 2f32.powf(-6.0 + 10.0 * x as f32 / w as f32);
            let t = y as f32 / h as f32;
            img.data[i] = g * (0.6 + 0.8 * t);
            img.data[i + 1] = g;
            img.data[i + 2] = g * (1.4 - 0.8 * t);
            if (x as i64 - w as i64 / 2).abs() < 3 && (y as i64 - h as i64 / 3).abs() < 3 {
                img.data[i..i + 3].copy_from_slice(&[40.0, 30.0, 20.0]);
            }
        }
    }
    img
}

fn print_on_gpu(ctx: &Context, f: &Film, img: &FilmImage) -> Vec<f32> {
    let mut work = WorkingImage::new(img.w, img.h);
    work.data.copy_from_slice(&img.data);
    ctx.film_print_image(&mut work, f).unwrap();
    work.data
}

/// The whole print on a made frame at two sizes of one 35 mm frame,
/// each pass at the editor's defaults, its pitch the frame's: every
/// pass sized in microns as the editor's develop sizes it.
///
/// With the grain off, held to 1e-4 in the linear output everywhere:
/// the per-pixel model's f32 against f64 (2e-5) ahead of the passes,
/// carried through the halation's exposure (a log) and the couplers,
/// the curves' slopes, and the unsharp mask (8e-7 to 9e-7 measured on
/// lavapipe). With it on, as the grain's own test: within that but at
/// under 1% of the values (0.03% to 0.26% measured); none further from
/// the reference than its own grain drawn afresh moves any value
/// ([`fresh_draw`]; 1.27e-3 and 8.4e-4 measured against 4.3e-3 and
/// 8.5e-3); no row or column with half its values past 1e-4; and the
/// mean output within 1e-4.
#[test]
fn the_whole_print_meets_the_reference_at_two_sizes() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    for (w, h) in [(120, 80), (330, 220)] {
        let img = scene(w, h);
        let pitch = pixel_um(35.0, w, h);
        for grain in [false, true] {
            let mut sp = SpatialParams::for_film(&pack.profiles["test_film"], pitch, 0x5EED);
            if !grain {
                sp.grain = None;
            }
            let f = film(&pack, "test_film", &Params::new(), &sp);
            let cpu = f.render(&img, Path::Folded, 4);
            let gpu = print_on_gpu(&ctx, &f, &img);
            let (worst, share, mean, line) = print_apart(&gpu, &cpu.data, w, h);
            match fresh_draw(&f, &img, &cpu.data) {
                Some(fresh) => {
                    println!(
                        "{w}x{h} at {pitch:.1} µm, grain: the worst {worst:.2e} against a fresh \
                         draw's {fresh:.2e}, {:.3}% past 1e-4, {:.1}% at most in a line, mean \
                         {mean:.2e}",
                        100.0 * share,
                        100.0 * line
                    );
                    assert!(share < 0.01, "{w}x{h}: {:.3}%", 100.0 * share);
                    assert!(worst <= fresh, "{w}x{h}: {worst} against {fresh}");
                    assert!(line <= 0.5, "{w}x{h}: {line}");
                    assert!(mean.abs() < 1e-4, "{w}x{h}: {mean}");
                }
                None => {
                    println!("{w}x{h} at {pitch:.1} µm, no grain: the worst {worst:.2e}");
                    assert!(worst <= 1e-4, "{w}x{h}: {worst:.2e}");
                }
            }
        }
    }
}

/// The whole print meets the reference at the pitch each film format
/// gives a 24 megapixel frame, 35 mm to 8 × 10 inches: from blurs on the
/// coarse grids to ones under a pixel. Held as
/// [`the_whole_print_meets_the_reference_at_two_sizes`] holds it.
#[test]
fn the_whole_print_meets_the_reference_at_every_formats_pitch() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    let (w, h) = (330, 220);
    let img = scene(w, h);
    for mm in [35.0, 56.0, 70.0, 84.0, 120.0, 245.0] {
        let pitch = pixel_um(mm, 6000, 4000);
        for grain in [false, true] {
            let mut sp = SpatialParams::for_film(&pack.profiles["test_film"], pitch, 0x5EED);
            if !grain {
                sp.grain = None;
            }
            let f = film(&pack, "test_film", &Params::new(), &sp);
            let cpu = f.render(&img, Path::Folded, 4);
            let gpu = print_on_gpu(&ctx, &f, &img);
            assert!(ctx.film_print_held() <= Context::film_print_bytes(w, h));
            let (worst, share, mean, line) = print_apart(&gpu, &cpu.data, w, h);
            println!(
                "{mm} mm, {pitch:.1} µm, grain {grain}: the worst {worst:.2e}, {:.3}% past 1e-4",
                100.0 * share
            );
            match fresh_draw(&f, &img, &cpu.data) {
                Some(fresh) => {
                    assert!(share < 0.01, "{mm}: {:.3}%", 100.0 * share);
                    assert!(worst <= fresh, "{mm}: {worst} against {fresh}");
                    assert!(line <= 0.5, "{mm}: {line}");
                    assert!(mean.abs() < 1e-4, "{mm}: {mean}");
                }
                None => assert!(worst <= 1e-4, "{mm}: {worst:.2e}"),
            }
        }
    }
}

/// A filter in front of the lens on the GPU: the whole print of a
/// black and white film through each filter, on a pack whose colors
/// are their own light, meets the reference as the unfiltered print
/// does (the bound of [`the_whole_print_meets_the_reference_at_two_sizes`]
/// without grain). The filter is in the exposing table the device
/// reads, so no shader knows of it; each filter's print differs from
/// the unfiltered one, so the check is not of one print five times.
#[test]
fn a_filtered_print_meets_the_reference() {
    use greycard_film::LensFilter;
    let Some(ctx) = context() else { return };
    let pack = greycard_film::testing::synthetic_pack_bw_plausible();
    let (w, h) = (120, 80);
    let img = scene(w, h);
    let mut sp = SpatialParams::for_film(&pack.profiles["test_bw"], pixel_um(35.0, w, h), 0x5EED);
    sp.grain = None;
    let print = |filter| {
        let params = Params {
            lens_filter: filter,
            ..Params::new()
        };
        Film::new(&pack, "test_bw", "test_bw_print", &params, &sp).unwrap()
    };
    let plain = print(LensFilter::None).render(&img, Path::Folded, 4);
    for filter in LensFilter::ALL {
        let f = print(filter);
        let cpu = f.render(&img, Path::Folded, 4);
        let gpu = print_on_gpu(&ctx, &f, &img);
        let (worst, ..) = print_apart(&gpu, &cpu.data, w, h);
        println!("{filter:?}: the worst {worst:.2e}");
        assert!(worst <= 1e-4, "{filter:?}: {worst:.2e}");
        if filter != LensFilter::None {
            assert_ne!(cpu.data, plain.data, "{filter:?}");
        }
    }
}

/// A black and white negative printed on a color paper on the GPU: its
/// filters our solve's and its print's chroma dropped, both in the
/// tables the device reads, so it meets the reference as any print
/// does (the bound of [`the_whole_print_meets_the_reference_at_two_sizes`]
/// without grain), and its output is grey on both.
#[test]
fn a_black_and_white_negative_on_color_paper_meets_the_reference() {
    let Some(ctx) = context() else { return };
    let pack = greycard_film::testing::synthetic_pack_bw_on_color();
    let (w, h) = (120, 80);
    let img = scene(w, h);
    let mut sp = SpatialParams::for_film(&pack.profiles["test_bw"], pixel_um(35.0, w, h), 0x5EED);
    sp.grain = None;
    let f = Film::new(&pack, "test_bw", "test_color_paper", &Params::new(), &sp).unwrap();
    let cpu = f.render(&img, Path::Folded, 4);
    let gpu = print_on_gpu(&ctx, &f, &img);
    let (worst, ..) = print_apart(&gpu, &cpu.data, w, h);
    let spread = |d: &[f32]| {
        d.chunks(3)
            .map(|v| {
                v.iter().fold(f32::MIN, |a, b| a.max(*b))
                    - v.iter().fold(f32::MAX, |a, b| a.min(*b))
            })
            .fold(0.0f32, f32::max)
    };
    let (sc, sg) = (spread(&cpu.data), spread(&gpu));
    println!("the worst {worst:.2e}; the most apart within a pixel {sc:.2e} and {sg:.2e}");
    assert!(worst <= 1e-4, "{worst:.2e}");
    assert!(sc < 2e-3 && sg < 2e-3, "{sc} {sg}");
}

/// How far the reference's own grain moves a print when drawn afresh:
/// the most any value of its print `cpu` of `img` moves under another
/// seed. A tipped draw is at worst a fresh draw of that pixel's grain:
/// one grain more or less where a floor or a product lands within f32's
/// rounding of its boundary, and, at a coarse pitch whose pixels hold
/// thousands of grains, a PTRS candidate accepted on one side and not
/// the other, after which the next candidate is drawn afresh. None
/// without grain.
fn fresh_draw(f: &Film, img: &FilmImage, cpu: &[f32]) -> Option<f64> {
    f.plans().grain?;
    let other = greycard_film::testing::with_seed(f, f.plans().seed + 1);
    let again = other.render(img, Path::Folded, 4);
    Some(
        again
            .data
            .iter()
            .zip(cpu)
            .map(|(a, b)| (*a as f64 - *b as f64).abs())
            .fold(0.0, f64::max),
    )
}

/// A print whose every dispatch is cut into bands of one row of
/// workgroups, each its own submission, is the print left whole to the
/// bit: no kernel reads what its own dispatch writes.
#[test]
fn banded_prints_are_the_whole_to_the_bit() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    let (w, h) = (90, 70);
    let img = scene(w, h);
    let sp = SpatialParams::for_film(&pack.profiles["test_film"], pixel_um(35.0, w, h), 1);
    let f = film(&pack, "test_film", &Params::new(), &sp);
    let run = |rows: u32| {
        ctx.film_print_rows_a_submission(Some(rows));
        let _ = ctx.take_film_print_run();
        let out = print_on_gpu(&ctx, &f, &img);
        ctx.film_print_rows_a_submission(None);
        (out, ctx.take_film_print_run().submits)
    };
    let (whole, whole_submits) = run(u32::MAX);
    let (banded, submits) = run(1);
    assert!(submits > whole_submits, "{submits} against {whole_submits}");
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&banded), bits(&whole));
}

/// The print written for the viewport beside the one handed back is, to
/// the bit, that one's halves, and holds no more of the card than a print
/// asks for.
#[test]
fn a_print_shown_is_the_halves_of_the_print() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    for (w, h) in [(331, 219), (640, 427)] {
        let img = scene(w, h);
        let sp = SpatialParams::for_film(&pack.profiles["test_film"], pixel_um(35.0, w, h), 1);
        let f = film(&pack, "test_film", &Params::new(), &sp);
        let passes = ctx.film_passes(&f).unwrap();
        let mut work = WorkingImage::new(w, h);
        work.data.copy_from_slice(&img.data);
        let up = ctx.upload(&work).unwrap();
        let (print, shown) = ctx.film_print_shown(up, &passes, &|| false).unwrap();
        let held = ctx.film_print_held();
        assert!(held <= 38 * (w * h) as u64, "{w}x{h}: {held} held");
        let print = ctx.download(&print).unwrap();
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&print.data), bits(&print_on_gpu(&ctx, &f, &img)));
        let bytes = ctx.read_viewport_rows(&shown, 0, h as u32).unwrap();
        let want: Vec<u8> = (print.data.as_chunks::<3>().0.iter())
            .flat_map(|p| [p[0], p[1], p[2], 0.0])
            .flat_map(|v| half::f16::from_f32(greycard_core::image::admit(v)).to_le_bytes())
            .collect();
        assert!(bytes == want, "{w}x{h}");
    }
}

/// The bytes a print asks the card's room for cover the most it holds
/// at once, its pictures and its planes, the grain and the halation on
/// and off, at sizes whose coarse grids round differently.
#[test]
fn a_print_holds_no_more_than_it_asks_room_for() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    for (w, h) in [
        (120, 80),
        (331, 219),
        (640, 427),
        (2400, 1600),
        (3500, 2333),
    ] {
        let img = scene(w, h);
        // The grain blended (under its own amount) keeps the density
        // before it a while longer; its brightness and color apart, the
        // longest.
        let every = [
            (0.5, 0.5, true),
            (1.0, 1.0, true),
            (0.5, 1.5, true),
            (2.0, 2.0, true),
            (0.5, 0.0, true),
            (1.5, 0.5, false),
            (0.0, 0.0, true),
            (1.0, 1.0, false),
            (0.5, 0.5, false),
            (0.0, 0.0, false),
        ];
        let cases = if w > 1000 { &every[..3] } else { &every[..] };
        for &(grain, color, halation) in cases {
            let mut sp =
                SpatialParams::for_film(&pack.profiles["test_film"], pixel_um(35.0, w, h), 1);
            sp.grain = sp
                .grain
                .filter(|_| grain > 0.0)
                .map(|g| g.split(grain, color));
            if !halation {
                sp.halation = None;
            }
            let f = film(&pack, "test_film", &Params::new(), &sp);
            let _ = print_on_gpu(&ctx, &f, &img);
            let px = (w * h) as u64;
            let held = ctx.film_print_held();
            let asked = Context::film_print_bytes(w, h);
            println!(
                "{w}x{h}, grain {grain} {color}, halation {halation}: {:.1} bytes a pixel held, {:.1} asked",
                held as f64 / px as f64,
                asked as f64 / px as f64
            );
            assert!(held <= asked, "{w}x{h}: {held} held, {asked} asked");
            // Nine planes, and a small frame's grids: not the input too.
            assert!(held <= 38 * px, "{w}x{h}: {held} held");
        }
    }
}

/// An encoded output's scan is the CPU's table path: declined.
#[test]
fn an_encoded_output_is_declined() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    let f = film(
        &pack,
        "test_film",
        &Params::upstream(),
        &SpatialParams::off(6.0),
    );
    assert!(matches!(
        ctx.film_passes(&f),
        Err(greycard_gpu::Error::Unsupported(_))
    ));
}

/// The real pack's stocks, the whole print at the editor's defaults on
/// a 600 by 400 frame, held as the made pack's: with the grain off to
/// 1e-4 everywhere, and with it on within that but at under 1% of the
/// values. A real stock's density axis is not quite in order, which the
/// grain's search must read as the reference does.
#[test]
#[ignore = "needs GREYCARD_FILM_DATA"]
fn the_whole_print_meets_the_reference_on_the_real_pack() {
    let Some(ctx) = context() else { return };
    let dir =
        std::env::var_os(DATA_ENV).unwrap_or_else(|| panic!("{DATA_ENV} names no pack directory"));
    let pack = Pack::open(&PathBuf::from(dir)).unwrap();
    let (w, h) = (600, 400);
    let img = scene(w, h);
    for (stock, paper) in [
        ("kodak_portra_400", "kodak_portra_endura"),
        ("fujifilm_pro_400h", "kodak_portra_endura"),
        ("kodak_gold_200", "fujifilm_crystal_archive_typeii"),
    ] {
        let sp = SpatialParams::for_film(&pack.profiles[stock], pixel_um(35.0, w, h), 7);
        let quiet = Film::new(
            &pack,
            stock,
            paper,
            &Params::new(),
            &SpatialParams {
                grain: None,
                ..sp.clone()
            },
        )
        .unwrap();
        let cpu = quiet.render(&img, Path::Folded, 8);
        let gpu = print_on_gpu(&ctx, &quiet, &img);
        let worst = gpu
            .iter()
            .zip(&cpu.data)
            .map(|(a, b)| (*a as f64 - *b as f64).abs())
            .fold(0.0, f64::max);
        println!("{stock} on {paper}, no grain: the worst {worst:.2e}");
        assert!(worst <= 1e-4, "{stock}: {worst:.2e}");
        let f = Film::new(&pack, stock, paper, &Params::new(), &sp).unwrap();
        let cpu = f.render(&img, Path::Folded, 8);
        let gpu = print_on_gpu(&ctx, &f, &img);
        let (worst, share, mean, line) = print_apart(&gpu, &cpu.data, w, h);
        let fresh = fresh_draw(&f, &img, &cpu.data).unwrap();
        println!(
            "{stock} on {paper}: the worst {worst:.2e} against a fresh draw's {fresh:.2e}, {:.3}% \
             past 1e-4, {:.1}% at most in a line, mean difference {mean:.2e}",
            100.0 * share,
            100.0 * line
        );
        assert!(share < 0.01, "{stock}");
        assert!(worst <= fresh, "{stock}: {worst} against {fresh}");
        assert!(line <= 0.5, "{stock}: {line}");
        assert!(mean.abs() < 1e-4, "{stock}");
    }
}

/// What a 24 MP print costs, and that it is paced: a 6000 by 4000
/// frame at the editor's defaults, three runs in one context (the first
/// builds the pipelines and learns the kernels' rates), each run's wall
/// time with the upload and the read back, its submissions, and its
/// longest, which is held to [`PACED_LONGEST`]. A hash of each print
/// says whether two builds print the same to the bit, and
/// `GREYCARD_PRINT_SIZE` (`8736x11648`) another size. Run on a card:
/// `cargo test --release -p greycard-gpu --test film_frame print_timing
/// -- --ignored --nocapture`.
#[test]
#[ignore]
fn print_timing() {
    let Some(ctx) = context() else { return };
    let pack = pack();
    let (w, h) = std::env::var("GREYCARD_PRINT_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((6000, 4000));
    let img = scene(w, h);
    let sp = SpatialParams::for_film(&pack.profiles["test_film"], pixel_um(35.0, w, h), 1);
    let f = film(&pack, "test_film", &Params::new(), &sp);
    let passes = ctx.film_passes(&f).unwrap();
    let mut work = WorkingImage::new(w, h);
    work.data.copy_from_slice(&img.data);
    let _ = ctx.take_film_print_run();
    for round in 0..3 {
        let t = std::time::Instant::now();
        let up = ctx.upload(&work).unwrap();
        let out = ctx.film_print(up, &passes).unwrap();
        let print = ctx.download(&out).unwrap();
        let took = t.elapsed().as_secs_f64();
        let hash = print.data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
            (h ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3)
        });
        let run = ctx.take_film_print_run();
        println!(
            "{} run {round}: {took:.2} s, print {hash:016x}, {} submissions, the longest {:.0} ms, {:.1} bytes a pixel held",
            ctx.name(),
            run.submits,
            run.longest.as_secs_f64() * 1e3,
            ctx.film_print_held() as f64 / (w * h) as f64
        );
        let held = ctx.film_print_held();
        assert!(held <= 38 * (w * h) as u64, "{held}");
        assert!(run.submits > 1, "{run:?}");
        assert!(run.longest <= PACED_LONGEST, "{run:?}");
    }
}

/// The longest submission a paced print may wait for, as the effects'
/// test holds theirs: eight times [`greycard_gpu::SUBMIT_BUDGET`], room
/// for a machine whose load changes between a submission measured and
/// the next.
const PACED_LONGEST: std::time::Duration = std::time::Duration::from_secs(2);

/// The film's blurs, for a measurement: each kernel's taps, and the
/// pixels to a cell where it runs on the coarse grid.
fn taps(f: &Film) -> String {
    use greycard_film::spatial::Blur;
    let one = |b: &Blur| match b {
        Blur::None => "none".to_string(),
        Blur::Fir(k) => format!("{}", k.len()),
        Blur::Coarse { block, kernel } => format!("{} by {block}", kernel.len()),
    };
    let mix = |m: &Mixture| {
        let parts: Vec<String> = m.parts.iter().map(|(_, b)| one(b)).collect();
        format!("[{}]", parts.join(", "))
    };
    let plans = f.plans();
    let halation = plans.halation;
    let scatter = halation.and_then(|h| h.scatter.as_ref());
    let halo = halation.and_then(|h| h.halo.as_ref());
    format!(
        "taps: scatter {}, bounces {}, couplers {}, clouds {}, last {}, unsharp {}",
        scatter.map_or(String::new(), |(_, m)| m.each_ref().map(mix).join(" ")),
        halo.map_or(String::new(), |(_, m, _)| m.each_ref().map(mix).join(" ")),
        plans.couplers.map_or(String::new(), mix),
        plans.grain.map_or(String::new(), |g| format!(
            "{:?}",
            g.clouds.each_ref().map(|r| r.each_ref().map(one))
        )),
        plans.grain.map_or(String::new(), |g| one(&g.last)),
        plans.unsharp.map_or(String::new(), |(b, _)| one(b)),
    )
}

/// What each part of a print costs, the card waited for after each, on
/// the real pack in `GREYCARD_FILM_DATA` (a negative on its paper and a
/// slide), or without one on the made pack's film, at the sizes
/// `GREYCARD_PRINT_SIZES` lists (`1500x1000`, comma between them), each
/// reduced by the factor after an `/` where it has one, as a held
/// slider's is. Run on a card as `print_timing` is.
#[test]
#[ignore = "a measurement"]
fn print_parts() {
    let Some(ctx) = context() else { return };
    let (pack, paper, stocks) = match std::env::var_os(DATA_ENV) {
        Some(dir) => {
            let pack = Pack::open(&PathBuf::from(dir)).unwrap();
            let slide = (pack.films().find(|p| p.is_slide()))
                .map(|p| p.id.clone())
                .expect("a slide");
            let stocks = vec![("kodak_portra_400".to_string(), false), (slide, true)];
            (pack, "kodak_portra_endura", stocks)
        }
        None => (pack(), "test_paper", vec![("test_film".into(), false)]),
    };
    let sizes = std::env::var("GREYCARD_PRINT_SIZES").unwrap_or("1200x800/5,3000x2000/2".into());
    for size in sizes.split(',') {
        let (size, k) = size.split_once('/').unwrap_or((size, "1"));
        let k: u32 = k.parse().unwrap();
        let (w, h) = size.split_once('x').unwrap();
        let (w, h): (usize, usize) = (w.parse().unwrap(), h.parse().unwrap());
        let img = scene(w, h);
        let mut work = WorkingImage::new(w, h);
        work.data.copy_from_slice(&img.data);
        for (stock, scan) in &stocks {
            let (stock, scan) = (stock.as_str(), *scan);
            let params = Params {
                scan_film: scan,
                ..Params::new()
            };
            let sp = SpatialParams::for_film(&pack.profiles[stock], pixel_um(35.0, w, h), 1)
                .reduced_by(k);
            let f = Film::new(&pack, stock, paper, &params, &sp).unwrap();
            println!("{size}/{k} {stock}: {}", taps(&f));
            let passes = ctx.film_passes(&f).unwrap();
            for _ in 0..2 {
                let _ = ctx.film_print(ctx.upload(&work).unwrap(), &passes).unwrap();
            }
            // Each part's least of a few rounds.
            let mut least: Vec<(&str, f64)> = Vec::new();
            let (mut sent, mut back) = (f64::MAX, f64::MAX);
            for _ in 0..5 {
                let t = std::time::Instant::now();
                let up = ctx.upload(&work).unwrap();
                sent = sent.min(t.elapsed().as_secs_f64());
                let (print, parts) = ctx.film_print_parts(up, &passes).unwrap();
                let t = std::time::Instant::now();
                let _ = ctx.download(&print).unwrap();
                back = back.min(t.elapsed().as_secs_f64());
                if least.is_empty() {
                    least = parts;
                } else {
                    for (a, b) in least.iter_mut().zip(parts) {
                        a.1 = a.1.min(b.1);
                    }
                }
            }
            let whole: f64 = least.iter().map(|(_, s)| s).sum();
            let said: Vec<String> = (least.iter())
                .map(|(n, s)| format!("{n} {:.1} ms ({:.0}%)", s * 1e3, 100.0 * s / whole))
                .collect();
            println!(
                "{w}x{h}/{k} {stock}: upload {:.1} ms, {}, all {:.1} ms, read back {:.1} ms",
                sent * 1e3,
                said.join(", "),
                whole * 1e3,
                back * 1e3
            );
        }
    }
}
