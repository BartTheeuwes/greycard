//! The profiled denoise on the GPU against its CPU reference, on the
//! same noisy pictures.
//!
//! Without a GPU adapter each test says so and returns; it does not
//! pass in silence. (`cargo test` shows the line with `--nocapture`.)

use greycard_core::develop::denoise::{DenoiseMethod, DenoiseOptions, Strength, denoise_profiled};
use greycard_core::develop::noise::NoiseModel;
use greycard_gpu::{Context, DenoiseTerms, Error};

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            assert!(
                std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "the GPU denoise has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is set"
            );
            eprintln!("SKIPPED: the GPU denoise has nothing to run on ({e})");
            println!("SKIPPED: the GPU denoise has nothing to run on ({e})");
            None
        }
    }
}

/// Shot and read noise of a high-ISO frame, a little more in blue.
fn model() -> NoiseModel {
    NoiseModel {
        a: [4e-4, 3e-4, 6e-4],
        b: [2e-5, 1.5e-5, 3e-5],
    }
}

/// A scene of gradients, hard edges, fine texture and a patch past one,
/// with the model's noise on it.
fn noisy(w: usize, h: usize, seed: u64) -> Vec<f32> {
    noisy_under(&model(), w, h, seed)
}

/// [`noisy`] with the noise of `m`.
fn noisy_under(m: &NoiseModel, w: usize, h: usize, seed: u64) -> Vec<f32> {
    let mut state = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let mut gauss = move || {
        let mut u = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 40) as f64 + 0.5) / (1u64 << 24) as f64
        };
        let (a, b) = (u(), u());
        ((-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32
    };
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut v = 0.05 + 0.4 * fx + 0.1 * (fy * 9.0).sin();
            if (x / 23 + y / 31) % 2 == 0 {
                v *= 0.5;
            }
            if x > w / 2 && y < h / 3 {
                v += 0.08 * ((x as f32 * 1.3).sin() * (y as f32 * 0.7).cos());
            }
            if x > 3 * w / 4 && y > 2 * h / 3 {
                v = 1.3;
            }
            for (c, tint) in [1.0f32, 0.9, 0.7].into_iter().enumerate() {
                let clean = (v * tint).max(0.0);
                let sigma = m.variance(c, clean).sqrt();
                out.push((clean + sigma * gauss()).max(0.0));
            }
        }
    }
    out
}

/// The largest difference, and the share of values past `step`.
fn apart(cpu: &[f32], gpu: &[f32], step: f32) -> (f32, f64) {
    assert_eq!(cpu.len(), gpu.len());
    let mut worst = 0f32;
    let mut over = 0usize;
    for (i, (&a, &b)) in cpu.iter().zip(gpu).enumerate() {
        assert!(b.is_finite(), "value {i}: {a} against {b}");
        let d = (a - b).abs();
        worst = worst.max(d);
        if d > step {
            over += 1;
        }
    }
    (worst, over as f64 / cpu.len() as f64)
}

fn options(method: DenoiseMethod) -> DenoiseOptions {
    DenoiseOptions {
        method,
        ..DenoiseOptions::default()
    }
}

/// Every method, on frames with partial tiles at the right and the
/// bottom and one of only three wavelet scales, is the reference's to
/// rounding: a weight's last bits can differ (the reference sums its
/// patches with running sums and its tiles' variances in double).
/// On an RX 9070 XT the largest difference is 4.4e-6; none may reach
/// 1e-4.
#[test]
fn the_denoise_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    for (w, h) in [(333, 251), (640, 480), (90, 70)] {
        for method in DenoiseMethod::ALL {
            let input = noisy(w, h, (w * 7 + h) as u64);
            let mut cpu = input.clone();
            let mut gpu = input.clone();
            let o = options(method);
            let want = denoise_profiled(&mut cpu, w, h, &model(), &o).unwrap();
            let got = ctx
                .denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default())
                .unwrap();
            assert_eq!(want, got, "{w}x{h} {method:?}: the stats");
            let (worst, share) = apart(&cpu, &gpu, 1e-4);
            let (moved, _) = apart(&cpu, &input, 0.0);
            println!(
                "{w}x{h} {method:?}: largest {worst:e}, {:.2e} of the values past 1e-4; \
                 the denoise moved them up to {moved:.3}",
                share
            );
            assert!(
                moved > 0.01,
                "{w}x{h} {method:?}: the reference did something"
            );
            assert!(
                worst < 1e-4 && share == 0.0,
                "{w}x{h} {method:?}: largest {worst}, {share} past 1e-4"
            );
        }
    }
}

/// With the shares of the noise a Bayer demosaic and an X-Trans one
/// keep, whose inverse corrects for less of it, every method is still
/// the reference's to rounding, and the share moves the answer.
#[test]
fn the_denoise_after_a_demosaic_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (333, 251);
    for kept in [[0.64, 0.49, 0.65], [0.98, 0.79, 0.97]] {
        for method in DenoiseMethod::ALL {
            let input = noisy(w, h, 0x6b65_7074);
            let o = options(method).with_kept(kept);
            let (mut cpu, mut gpu, mut whole) = (input.clone(), input.clone(), input.clone());
            denoise_profiled(&mut cpu, w, h, &model(), &o).unwrap();
            ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default())
                .unwrap();
            denoise_profiled(&mut whole, w, h, &model(), &options(method)).unwrap();
            let (worst, share) = apart(&cpu, &gpu, 1e-4);
            assert!(
                worst < 1e-4 && share == 0.0,
                "{kept:?} {method:?}: largest {worst}, {share} past 1e-4"
            );
            let (moved, _) = apart(&cpu, &whole, 0.0);
            assert!(moved > 1e-5, "{kept:?} {method:?}: the share did nothing");
        }
    }
}

/// [`noisy_under`] `m` with its left third at `dark`, denoised by every
/// method on both sides: every value a number, the GPU's the
/// reference's, and the dark well under a level.
fn dark_third_at_the_pole(ctx: &Context, m: &NoiseModel, dark: f32) {
    let (w, h) = (160, 120);
    let mut input = noisy_under(m, w, h, 5);
    for (i, v) in input.iter_mut().enumerate() {
        if (i / 3) % w < w / 3 {
            *v = dark;
        }
    }
    for method in DenoiseMethod::ALL {
        let mut cpu = input.clone();
        let mut gpu = input.clone();
        let o = options(method);
        denoise_profiled(&mut cpu, w, h, m, &o).unwrap();
        ctx.denoise_profiled(&mut gpu, w, h, m, &o, &DenoiseTerms::default())
            .unwrap();
        assert!(cpu.iter().all(|v| v.is_finite()), "{method:?}: the CPU's");
        // `apart` holds every GPU value to a number.
        let (worst, share) = apart(&cpu, &gpu, 1e-4);
        println!("{method:?} at the pole: largest {worst:e}");
        assert!(worst < 1e-4 && share == 0.0, "{method:?}: {worst}");
        let darkest = cpu
            .iter()
            .enumerate()
            .filter(|(i, _)| (i / 3) % w < w / 3 - 8)
            .map(|(_, v)| v.abs())
            .fold(0.0f32, f32::max);
        assert!(darkest < 1e-3, "{method:?}: the dark came out at {darkest}");
    }
}

/// A profile as one ships, read noise over zero, and a dark whose
/// transform is a hair over the unbiased inverse's pole, `-2 s0 / a`,
/// where the series' cube made millions, a white pixel. The develop
/// hands the denoise nothing under zero, and a denoised value from
/// such input was not seen to go that far down (an edge to 200 at
/// strengths to 8, by every method, undershot by nothing), so the
/// value is put there through the transform, by a sample a hair over
/// `-s0^2 / a`, which the inverse sees as a denoised value would be.
#[test]
fn a_shipped_profiles_value_at_the_pole_comes_back_dark() {
    use greycard_core::develop::denoise::{POLE_REACH, Vst};
    let Some(ctx) = context() else {
        return;
    };
    let (a, b) = (4e-4f32, 2e-8f32);
    let vst = Vst::new(a, b);
    // The first sample up from the floor whose transform is past the
    // pole, toward zero.
    let mut x = -vst.s0() * vst.s0() / a;
    while a * vst.forward(x) + 2.0 * vst.s0() <= 0.0 {
        x = f32::from_bits(x.to_bits() - 1);
    }
    let below = a * vst.forward(x) + 2.0 * vst.s0();
    assert!(below <= a * POLE_REACH, "{x}: {below}");
    let m = NoiseModel {
        a: [a; 3],
        b: [b; 3],
    };
    dark_third_at_the_pole(&ctx, &m, x);
}

/// Under a model whose `s0` is a hair over zero (its read noise all but
/// the shot noise's bias), black transforms to a hair over the unbiased
/// inverse's pole, where the series' cube made a billion times `a`, a
/// white pixel: every method gives a number there, the reference's,
/// near the black it was given.
#[test]
fn a_dark_at_the_inverses_pole_is_the_references_and_finite() {
    let Some(ctx) = context() else {
        return;
    };
    // A high ISO's shot noise, and `3 a^2 / 8 + b` two ulps of `b` over
    // zero: `s0` is about 1.2e-7, `2 s0` under `a / 1024`.
    let a = 4e-4f32;
    let b = f32::from_bits((-3.0 / 8.0 * a * a).to_bits() - 2);
    let s0 = (3.0 / 8.0 * a * a + b).sqrt();
    assert!(s0 > 0.0 && 2.0 * s0 <= a / 1024.0, "{s0}");
    let m = NoiseModel {
        a: [a; 3],
        b: [b; 3],
    };
    dark_third_at_the_pole(&ctx, &m, 0.0);
}

/// A fixed strength and no chroma boost go through as the reference
/// takes them, to 1e-5 (3.6e-6 on lavapipe); a strength of nothing
/// leaves the picture as it was.
#[test]
fn the_options_reach_the_device() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (300, 200);
    let input = noisy(w, h, 5);
    for o in [
        DenoiseOptions {
            strength: Strength::Fixed(2.5),
            chroma: 1.0,
            ..options(DenoiseMethod::Wavelets)
        },
        DenoiseOptions {
            hybrid_from: 0,
            ..DenoiseOptions::default()
        },
    ] {
        let mut cpu = input.clone();
        let mut gpu = input.clone();
        denoise_profiled(&mut cpu, w, h, &model(), &o).unwrap();
        ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default())
            .unwrap();
        let (worst, share) = apart(&cpu, &gpu, 1e-4);
        assert!(worst < 1e-5 && share == 0.0, "{o:?}: {worst}, {share}");
    }
    let mut gpu = input.clone();
    let off = DenoiseOptions {
        strength: Strength::Fixed(0.0),
        ..options(DenoiseMethod::Wavelets)
    };
    ctx.denoise_profiled(&mut gpu, w, h, &model(), &off, &DenoiseTerms::default())
        .unwrap();
    assert!(gpu == input);
}

/// The run cut into bands of rows, the means' and the wavelets', as a
/// large frame is cut within its bytes, is the whole frame's run to the
/// bit: every value a band keeps is worked from the frame's rows alone.
#[test]
fn the_bands_are_the_whole_frame_s() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (333, 251);
    let input = noisy(w, h, 11);
    for method in DenoiseMethod::ALL {
        let o = options(method);
        let run = |rows: Option<u32>| {
            ctx.limit_denoise_bands(rows);
            let mut gpu = input.clone();
            ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default())
                .unwrap();
            gpu
        };
        let whole = run(None);
        for rows in [16, 48, 100] {
            assert!(run(Some(rows)) == whole, "{method:?} in bands of {rows}");
        }
        ctx.limit_denoise_bands(None);
    }
}

/// The card is asked for the run's bytes before anything is made: a
/// card without them leaves the picture as it was, for the CPU.
#[test]
fn a_card_without_the_room_is_asked_first() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (300, 200);
    let input = noisy(w, h, 7);
    let asked = std::cell::Cell::new(0u64);
    let short = |need: u64| {
        asked.set(need);
        Some("short, as the test has it".to_string())
    };
    let mut gpu = input.clone();
    let got = ctx.denoise_profiled(
        &mut gpu,
        w,
        h,
        &model(),
        &DenoiseOptions::default(),
        &DenoiseTerms {
            room: &short,
            ..DenoiseTerms::default()
        },
    );
    assert!(matches!(got, Err(Error::Unsupported(_))), "{got:?}");
    assert!(gpu == input);
    // A frame this small is one band: its picture, the band's two
    // pictures and its sums, and the staging.
    let px = (w * h) as u64;
    let asked = asked.get() - (96 << 20);
    assert!(asked >= 4 * 12 * px && asked < 5 * 12 * px, "{asked}");
}

/// Frames with little or no noise, as a DNG denoised before it came
/// here: green's noise at mid grey from 1e-2 down to 1e-4, alone (red
/// and blue as noisy as the model's) and with the others as clean.
/// Each is the reference's to the bound the noisy ones are held to, or,
/// where the reference's running sums round past what the device can
/// follow, the CPU's, the picture left as it was. The cleanest are the
/// CPU's, and a frame a little cleaner than the noisy is the device's.
#[test]
fn a_clean_frame_is_the_reference_s() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (333, 251);
    let noisy_green = model().variance(1, 0.18);
    let mut declined = Vec::new();
    for sigma in [1e-2f32, 3e-3, 1e-3, 5e-4, 3e-4, 1e-4] {
        let k = sigma * sigma / noisy_green;
        let m = model();
        let alone = NoiseModel {
            a: [m.a[0], m.a[1] * k, m.a[2]],
            b: [m.b[0], m.b[1] * k, m.b[2]],
        };
        let all = NoiseModel {
            a: m.a.map(|a| a * k),
            b: m.b.map(|b| b * k),
        };
        for (which, m) in [("green alone", alone), ("every channel", all)] {
            for method in DenoiseMethod::ALL {
                let input = noisy_under(&m, w, h, 3);
                let mut cpu = input.clone();
                let mut gpu = input.clone();
                let o = options(method);
                denoise_profiled(&mut cpu, w, h, &m, &o).unwrap();
                match ctx.denoise_profiled(&mut gpu, w, h, &m, &o, &DenoiseTerms::default()) {
                    Err(Error::Unsupported(why)) => {
                        assert!(gpu == input, "{which} at {sigma:e} {method:?}");
                        println!("{which} clean at {sigma:e}, {method:?}: the CPU's ({why})");
                        declined.push((which, sigma, method));
                    }
                    got => {
                        got.unwrap();
                        let (worst, share) = apart(&cpu, &gpu, 1e-4);
                        println!("{which} clean at {sigma:e}, {method:?}: largest {worst:e}");
                        assert!(
                            worst < 1e-4 && share == 0.0,
                            "{which} at {sigma:e} {method:?}: largest {worst}, {share} past 1e-4"
                        );
                    }
                }
            }
        }
    }
    for which in ["green alone", "every channel"] {
        assert!(
            declined.contains(&(which, 1e-4, DenoiseMethod::Hybrid)),
            "{which}"
        );
    }
    assert!(!declined.iter().any(|&(_, sigma, _)| sigma >= 3e-3));
    assert!(
        !declined
            .iter()
            .any(|&(_, _, method)| method == DenoiseMethod::Wavelets)
    );
}

/// The passes cut into submissions of a few rows each, as a slow device
/// or a short budget cuts them, are the run in as few as the budget
/// holds to the bit, under the full budget and the background's.
#[test]
fn the_submissions_are_the_whole_run_s() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (161, 203);
    let input = noisy(w, h, 11);
    for method in DenoiseMethod::ALL {
        let o = options(method);
        let run = |rows: Option<u32>, budget| {
            ctx.denoise_rows_a_submission(rows);
            let mut gpu = input.clone();
            let terms = DenoiseTerms {
                budget,
                ..DenoiseTerms::default()
            };
            ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &terms)
                .unwrap();
            (gpu, ctx.denoise_submissions())
        };
        let (whole, paced) = run(None, greycard_gpu::SUBMIT_BUDGET);
        for rows in [8, 16, 40] {
            for budget in [greycard_gpu::SUBMIT_BUDGET, greycard_gpu::BACKGROUND_BUDGET] {
                let (got, submits) = run(Some(rows), budget);
                assert!(got == whole, "{method:?}, {rows} rows a submission");
                // The paced run's count is the clock's: a CI runner slow
                // enough cuts it as fine as the forced one.
                if std::env::var_os("CI").is_none_or(|v| v.is_empty()) {
                    assert!(submits > paced, "{method:?}: {submits} against {paced}");
                }
            }
        }
        let (got, _) = run(None, greycard_gpu::BACKGROUND_BUDGET);
        assert!(got == whole, "{method:?} in the background");
    }
    ctx.denoise_rows_a_submission(None);
}

/// Means the shader's tile does not hold are refused before the picture
/// is touched, for the CPU to run.
#[test]
fn a_window_past_the_tile_is_the_cpu_s() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (120, 100);
    let input = noisy(w, h, 9);
    let mut gpu = input.clone();
    let mut o = DenoiseOptions::default();
    o.nlm.search_radius = 10;
    assert!(matches!(
        ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default()),
        Err(Error::Unsupported(_))
    ));
    assert!(gpu == input);
}

/// Each raw in `GREYCARD_SAMPLES` (or only `GREYCARD_FRAME` in it),
/// prepared with its noise measured and demosaicked as the develop does,
/// through the default denoise: the device's answer is the reference's
/// to a part in ten thousand of the frame's largest value.
#[test]
#[ignore]
fn the_real_frames_match_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let Some(dir) = std::env::var_os("GREYCARD_SAMPLES") else {
        println!("SKIPPED: GREYCARD_SAMPLES is not set");
        return;
    };
    let only = std::env::var("GREYCARD_FRAME").ok();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("read GREYCARD_SAMPLES")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| greycard_core::decode::is_raw_path(p))
        .filter(|p| {
            only.as_deref()
                .is_none_or(|o| p.file_name().is_some_and(|n| n == o))
        })
        .collect();
    files.sort();
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let Ok(frame) = greycard_core::decode::decode_path(&path) else {
            println!("{name}: passed over, it does not decode");
            continue;
        };
        let settings = greycard_core::develop::DevelopSettings {
            denoise: None,
            ..Default::default()
        };
        let prepared = greycard_core::develop::prepare(&frame, &settings, true).expect("prepares");
        let Some(model) = prepared.noise_model() else {
            println!("{name}: passed over, no noise measured");
            continue;
        };
        if prepared.monochrome {
            println!("{name}: passed over, monochrome");
            continue;
        }
        let (rgb, _, _) =
            greycard_core::develop::demosaic_prepared(&prepared, &settings).expect("demosaics");
        let (w, h) = (prepared.width, prepared.height);
        let o = DenoiseOptions::default();
        let mut cpu = rgb.clone();
        let started = std::time::Instant::now();
        denoise_profiled(&mut cpu, w, h, &model, &o).unwrap();
        let cpu_s = started.elapsed().as_secs_f64();
        let mut gpu = rgb;
        let started = std::time::Instant::now();
        match ctx.denoise_profiled(&mut gpu, w, h, &model, &o, &DenoiseTerms::default()) {
            Err(Error::Unsupported(why)) => {
                println!("{name} {w}x{h}: the CPU's ({why})");
                continue;
            }
            got => {
                got.unwrap();
            }
        }
        let gpu_s = started.elapsed().as_secs_f64();
        let scale = cpu.iter().copied().fold(0f32, f32::max).max(1e-6);
        let (worst, share) = apart(&cpu, &gpu, 1e-4 * scale);
        println!(
            "{name} {w}x{h}: largest {worst:e} (scale {scale:.3}), {share:.2e} past 1e-4 of it; \
             the CPU {cpu_s:.2} s, the GPU {gpu_s:.2} s"
        );
        assert!(worst <= 1e-4 * scale, "{name}: {worst}");
    }
}

/// Asked between its submissions, a run gives way where the caller
/// says, as the sharpen does: [`Error::GaveWay`], after as many asks as
/// it took, and the picture as it was. A run never asked to runs whole.
#[test]
fn a_run_gives_way_between_its_submissions() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (161, 203);
    let input = noisy(w, h, 11);
    for method in DenoiseMethod::ALL {
        let o = options(method);
        // Small submissions, so a run has several to give way between.
        ctx.denoise_rows_a_submission(Some(16));
        let asks = std::cell::Cell::new(0);
        let at_third = || {
            asks.set(asks.get() + 1);
            asks.get() == 3
        };
        let mut gpu = input.clone();
        let terms = DenoiseTerms {
            give_way: &at_third,
            ..DenoiseTerms::default()
        };
        match ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &terms) {
            Err(Error::GaveWay) => {}
            other => panic!("{method:?}: expected a give-way, got {other:?}"),
        }
        assert_eq!(asks.get(), 3, "{method:?}");
        assert!(gpu == input, "{method:?}: the picture was touched");
        ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default())
            .expect("a whole run");
        assert!(ctx.denoise_submissions() > 3, "{method:?}");
    }
    ctx.denoise_rows_a_submission(None);
}

/// The means alone on the device, timed: a measurement, not a test.
///
/// ```text
/// GREYCARD_RAW=path/to/frame.NEF GREYCARD_RUNS=7 \
///     cargo test --release -p greycard-gpu --test denoise -- --ignored --nocapture means_timed
/// ```
///
/// The frame is prepared and demosaicked as the develop does, then run
/// through the device's means `GREYCARD_RUNS` times after one run that
/// builds the pipelines and is not counted. Each run's time covers the
/// upload and the read back, which do not change with the kernel; each
/// prints a digest of the answer's bits, so two kernels can be seen to
/// agree or not.
#[test]
#[ignore = "a measurement, not a test"]
fn means_timed() {
    let Some(ctx) = context() else {
        return;
    };
    let path = std::env::var("GREYCARD_RAW").expect("GREYCARD_RAW names the frame to time on");
    let runs: usize = std::env::var("GREYCARD_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(7);
    let frame = greycard_core::decode::decode_path(&path).expect("the frame decodes");
    let settings = greycard_core::develop::DevelopSettings {
        denoise: None,
        ..Default::default()
    };
    let prepared = greycard_core::develop::prepare(&frame, &settings, true).expect("prepares");
    let model = prepared.noise_model().expect("a noise model");
    let (rgb, _, _) =
        greycard_core::develop::demosaic_prepared(&prepared, &settings).expect("demosaics");
    let (w, h) = (prepared.width, prepared.height);
    // `GREYCARD_SEARCH`, a search radius other than the default: at 1
    // the kernel's share is small, and the time is mostly what does not
    // change with it.
    let mut o = options(DenoiseMethod::Nlm);
    if let Some(s) = std::env::var("GREYCARD_SEARCH")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        o.nlm.search_radius = s;
    }
    let digest = |v: &[f32]| {
        v.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, x| {
            (h ^ u64::from(x.to_bits())).wrapping_mul(0x0100_0000_01b3)
        })
    };
    let mut cpu = rgb.clone();
    denoise_profiled(&mut cpu, w, h, &model, &o).unwrap();
    let scale = cpu.iter().copied().fold(0f32, f32::max).max(1e-6);
    let info = ctx.device().adapter_info();
    println!(
        "frame {w}x{h}, search {} on {} ({:?})",
        o.nlm.search_radius, info.name, info.backend
    );
    let mut times = Vec::new();
    for i in 0..=runs {
        let mut gpu = rgb.clone();
        let started = std::time::Instant::now();
        ctx.denoise_profiled(&mut gpu, w, h, &model, &o, &DenoiseTerms::default())
            .expect("the device runs the means");
        let t = started.elapsed().as_secs_f64();
        let (worst, _) = apart(&cpu, &gpu, 1e-4 * scale);
        println!(
            "run {i}: {t:.4} s  bits {:016x}  from the CPU's {:.2e} of the scale",
            digest(&gpu),
            worst / scale
        );
        if i > 0 {
            times.push(t);
        }
    }
    times.sort_by(f64::total_cmp);
    println!(
        "means on the device: min {:.4} s  median {:.4} s  over {runs}",
        times[0],
        times[runs / 2]
    );
}
