use super::*;

/// The log's line of a removal's calls has each one's time, the
/// first's slower load of its shaders with them.
#[test]
fn the_log_says_each_unet_calls_time() {
    assert_eq!(
        calls_said(1024, 24, &[5.5, 0.414], Some("a card: 1.00 GiB free")),
        "2 of 24 UNet calls at 1024, seconds each: 5.50 0.41; after the first, a card: 1.00 GiB free"
    );
    assert_eq!(
        calls_said(512, 3, &[0.1], None),
        "1 of 3 UNet calls at 512, seconds each: 0.10; after the first, the card's memory not known"
    );
}

/// A window is taken down to the side it runs at when past it: at
/// [`MAX`] however far, at 512 by [`FACTOR`] at most; a side past
/// [`MAX`] is [`MAX`].
#[test]
fn a_window_is_taken_to_its_side() {
    assert_eq!(taken_to(400, 300, 512).unwrap(), None);
    assert_eq!(taken_to(1000, 800, 512).unwrap(), Some(512));
    assert_eq!(taken_to(1000, 800, MAX).unwrap(), None);
    assert_eq!(taken_to(800, 2048, 512).unwrap(), Some(512));
    assert!(taken_to(800, 2049, 512).is_err());
    assert_eq!(taken_to(4096, 3000, MAX).unwrap(), Some(MAX));
    assert_eq!(taken_to(4096, 3000, 2 * MAX).unwrap(), Some(MAX));
    assert_eq!(taken_to(6928, 4856, MAX).unwrap(), Some(MAX));
    assert!(taken_to(0, 300, 512).is_err());
}

/// diffusers' `EulerDiscreteScheduler` from RORem's own config,
/// `set_timesteps(25)` and the inpainting pipeline's cut at
/// strength 0.99, dumped in float32 by diffusers 0.41.0 (the config
/// was written by 0.30.0).
const TIMESTEPS: [f32; 24] = [
    921.0, 881.0, 841.0, 801.0, 761.0, 721.0, 681.0, 641.0, 601.0, 561.0, 521.0, 481.0, 441.0,
    401.0, 361.0, 321.0, 281.0, 241.0, 201.0, 161.0, 121.0, 81.0, 41.0, 1.0,
];
const SIGMAS: [f32; 25] = [
    9.338_079,
    7.562_391,
    6.197_038,
    5.134_433,
    4.297_55,
    3.630_654_3,
    3.093_010_2,
    2.654_545,
    2.292_854_8,
    1.991_091_8,
    1.736_474_4,
    1.519_217_6,
    1.331_763_6,
    1.168_216_5,
    1.023_925_8,
    0.895_172_36,
    0.778_923_8,
    0.672_633_2,
    0.574_050_8,
    0.481_003_28,
    0.391_038_36,
    0.300_580_95,
    0.201_793_57,
    0.041_314_48,
    0.0,
];

#[test]
fn the_schedule_is_diffusers_own() {
    let (ts, sigmas) = schedule(STEPS, STRENGTH);
    assert_eq!(ts, TIMESTEPS);
    assert_eq!(sigmas.len(), SIGMAS.len());
    for (i, (a, b)) in sigmas.iter().zip(SIGMAS).enumerate() {
        assert!(
            (a - b).abs() <= 1e-6 * b.max(1.0),
            "sigma {i}: {a} against {b}"
        );
    }
    // At full strength the whole schedule runs.
    assert_eq!(schedule(STEPS, 1.0).0.len(), STEPS);
}

/// diffusers' `LCMScheduler` from RORem's Euler config,
/// `set_timesteps(4)` and the cut at strength 0.99 (diffusers
/// 0.41.0, float32): the timesteps and their cumulative alphas.
const LCM_ALL: [usize; 4] = [999, 759, 499, 259];
const LCM_ALPHAS: [f64; 4] = [
    4.660_095_088e-3,
    5.221_289_024e-2,
    2.776_694_298e-1,
    6.589_752_436e-1,
];

#[test]
fn the_lcm_schedule_is_diffusers_own() {
    let lcm = Lcm::new(LCM_STEPS, STRENGTH);
    assert_eq!(lcm.timesteps, LCM_ALL[1..]);
    assert_eq!(Lcm::new(LCM_STEPS, 1.0).timesteps, LCM_ALL);
    let all = Lcm::new(LCM_STEPS, 1.0);
    for (i, want) in LCM_ALPHAS.iter().enumerate() {
        let got = all.alpha(i);
        assert!(
            (got - want).abs() <= 1e-6 * want,
            "{i}: {got} against {want}"
        );
    }
    assert_eq!(Steps::Lcm4.noises(), 3);
    assert_eq!(Steps::Euler25.noises(), 1);
}

/// One LCM step on a known input, sin(0.7 i) for the latents and
/// cos(0.3 i) for the UNet's noise, i from 0 to 15, against
/// diffusers' `LCMScheduler.step`: at 759 with the noise its
/// generator drew (torch's seed 0), and at 259, the last, with none.
#[test]
fn an_lcm_step_is_diffusers_own() {
    let sample: Vec<f32> = (0..16).map(|i| (i as f32 * 0.7).sin()).collect();
    let eps: Vec<f32> = (0..16).map(|i| (i as f32 * 0.3).cos()).collect();
    let noise = [
        -1.125_839_8,
        -1.152_360_2,
        -0.250_578_58,
        -0.433_878_8,
        0.848_710_36,
        0.692_009_15,
        -0.316_012_77,
        -2.115_219_4,
        0.322_274_92,
        -1.263_334_8,
        0.349_983_2,
        0.308_133_93,
        0.119_841_51,
        1.237_657_9,
        1.116_777_2,
        -0.247_278_15,
    ];
    let next = [
        -3.201_925,
        -1.638_571_9,
        0.206_624_18,
        0.226_319_94,
        0.680_310_6,
        -0.379_607_08,
        -1.768_420_6,
        -2.929_927_3,
        0.473_650_7,
        0.994_773_5,
        4.035_123_3,
        4.757_647,
        4.085_919_4,
        3.417_526_2,
        1.204_688_2,
        -1.765_562_3,
    ];
    let last = [
        -0.719_38,
        0.106_343_45,
        0.620_217_56,
        0.616_189_4,
        0.151_989_56,
        -0.483_006_83,
        -0.910_224_6,
        -0.847_079_16,
        -0.247_173_19,
        0.671_083_7,
        1.521_503_9,
        1.927_669_5,
        1.697_866_4,
        0.915_309_97,
        -0.098_771_8,
        -0.932_03,
    ];
    let lcm = Lcm::new(LCM_STEPS, STRENGTH);
    for (i, noise, want) in [(0, Some(&noise[..]), next), (2, None, last)] {
        let mut x = sample.clone();
        lcm.step(i, &mut x, &eps, noise);
        for (k, (a, b)) in x.iter().zip(want).enumerate() {
            assert!(
                (a - b).abs() <= 1e-5 * b.abs().max(1.0),
                "step {i}, {k}: {a} against {b}"
            );
        }
    }
}

/// Four steps on a stand-in UNet that answers its input as the
/// noise: the same seed makes the same latents, another seed others,
/// and every call sees one of the schedule's timesteps.
#[test]
fn four_steps_are_the_seeds() {
    let n = 4 * 8 * 8;
    let latents: Vec<f32> = (0..n).map(|i| (i as f32 * 0.37).sin()).collect();
    let run = |seed| {
        let mut seen = Vec::new();
        let noise = normals(Steps::Lcm4.noises() * n, seed);
        let x = sample(Steps::Lcm4, &latents, &noise, |input, t| {
            seen.push(t);
            Ok(input.to_vec())
        })
        .unwrap();
        (x, seen)
    };
    let (a, seen) = run(7);
    assert_eq!(seen, [759.0, 499.0, 259.0]);
    assert!(a.iter().all(|v| v.is_finite()));
    assert_eq!(a, run(7).0);
    assert_ne!(a, run(8).0);
    // Too little noise is refused.
    assert!(matches!(
        sample(Steps::Lcm4, &latents, &normals(n, 7), |i, _| Ok(i.to_vec())),
        Err(Error::Shape(_))
    ));
}

/// A load runs 25 steps whatever the store holds; four are taken
/// only with the four-step files beside the remove's, and refused
/// as missing otherwise. Nothing is opened: the files are blanks
/// of their published sizes.
#[test]
fn four_steps_are_asked_for_and_want_their_files() {
    let root = std::env::temp_dir().join(format!(
        "greycard-remove-steps-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    greycard_core::testing::remove_dir_retry(&root);
    let store = Store::at(&root);
    let lay = |m: &crate::Model| {
        for f in m.files {
            let path = store.path(m, f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::File::create(&path)
                .unwrap()
                .set_len(f.bytes)
                .unwrap();
        }
    };
    lay(&REMOVE);
    let mut remove = Remove::load(&store, &[Provider::WebGpu]).expect("load");
    assert_eq!(remove.steps(), Steps::Euler25);
    assert!(!remove.has_fast());
    assert!(matches!(
        remove.set_steps(Steps::Lcm4),
        Err(Error::Missing(_))
    ));
    assert_eq!(remove.steps(), Steps::Euler25);
    lay(&REMOVE_FAST);
    let mut remove = Remove::load(&store, &[Provider::WebGpu]).expect("load");
    assert_eq!(remove.steps(), Steps::Euler25, "not chosen by the store");
    assert!(remove.has_fast());
    remove.set_steps(Steps::Lcm4).expect("four steps");
    assert_eq!(remove.steps(), Steps::Lcm4);
    remove.set_steps(Steps::Euler25).expect("25 steps");
    assert_eq!(remove.steps(), Steps::Euler25);
    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn the_steps_are_read_from_the_environment() {
    assert_eq!(Steps::from_env(None), None);
    assert_eq!(Steps::from_env(Some("4")), Some(Steps::Lcm4));
    assert_eq!(Steps::from_env(Some("25")), Some(Steps::Euler25));
    assert_eq!(Steps::from_env(Some("8")), None);
}

#[test]
fn the_window_is_run_at_the_smaller_square_that_holds_it() {
    assert_eq!(size_for(1, 1), Some(512));
    assert_eq!(size_for(512, 300), Some(512));
    assert_eq!(size_for(513, 8), Some(1024));
    assert_eq!(size_for(300, 900), Some(1024));
    assert_eq!(size_for(1024, 1024), Some(1024));
    assert_eq!(size_for(1025, 10), None);
    assert_eq!(size_for(0, 10), None);
    assert_eq!(run_size(300, 200), Some(512));
    assert_eq!(run_size(600, 200), Some(1024));
    assert_eq!(run_size(1800, 900), Some(1024));
    assert_eq!(run_size(FACTOR * MAX + 1, 10), Some(1024));
    assert_eq!(run_size(15000, 10000), Some(1024));
    assert_eq!(run_size(0, 10), None);
}

#[test]
fn the_noise_is_the_seeds_and_standard() {
    let a = normals(65_536, 7);
    assert_eq!(a, normals(65_536, 7));
    assert_ne!(a, normals(65_536, 8));
    let mean = a.iter().map(|&v| f64::from(v)).sum::<f64>() / a.len() as f64;
    let var = a
        .iter()
        .map(|&v| (f64::from(v) - mean).powi(2))
        .sum::<f64>()
        / a.len() as f64;
    assert!(mean.abs() < 0.02, "{mean}");
    assert!((var - 1.0).abs() < 0.03, "{var}");
}

#[test]
fn a_thin_stroke_reaches_the_latents() {
    // A stroke 3 pixels wide at rows 10 to 12: no block's top left
    // pixel is in it, but every block it crosses is in the hole.
    let size = 512;
    let hole: Vec<bool> = (0..size * size)
        .map(|i| (10..13).contains(&(i / size)))
        .collect();
    let any = latent_mask(&hole, size, Pool::Any);
    let top = latent_mask(&hole, size, Pool::TopLeft);
    assert_eq!(any.len(), 64 * 64);
    assert!(top.iter().all(|&v| v == 0.0));
    assert!(any[64..128].iter().all(|&v| v == 1.0));
    assert_eq!(any.iter().sum::<f32>(), 64.0);
    // A block wholly in the hole is in it either way.
    let hole: Vec<bool> = (0..size * size)
        .map(|i| (16..24).contains(&(i / size)))
        .collect();
    assert_eq!(
        latent_mask(&hole, size, Pool::Any),
        latent_mask(&hole, size, Pool::TopLeft)
    );
}

#[test]
fn a_small_window_is_mirrored_out_with_its_hole() {
    let (w, h) = (5, 3);
    let image = Rgbf::new(
        w,
        h,
        (0..w * h * 3).map(|i| (i / 3) as f32 / 20.0).collect(),
    );
    let mut hole = vec![0.0; w * h];
    hole[w + 4] = 1.0;
    let (picture, masked, mask) = squared(&image, &hole, 512);
    let n = 512 * 512;
    // Pixel (4, 1) is the hole, and its mirror at (4, 3) and (4,
    // 5), and (4 + 8 = 12, 1) on the next fold.
    for (x, y) in [(4, 1), (4, 3), (12, 1)] {
        assert!(mask[y * 512 + x], "({x}, {y})");
        assert_eq!(masked[y * 512 + x], 0.0);
    }
    assert!(!mask[0]);
    // Mirrored: column 5 is column 3, row 3 is row 1.
    assert_eq!(picture[512 + 5], picture[512 + 3]);
    assert_eq!(picture[3 * 512], picture[512]);
    // In -1 to 1.
    assert_eq!(picture[0], -1.0);
    assert!((picture[2 * n + 2 * 512 + 3] - ((13.0 / 20.0) * 2.0 - 1.0)).abs() < 1e-6);
}

/// What the sampler starts from: ours has nothing of an orange
/// object under the hole in it, not in the window nor in its
/// mirrored copies past the window's edges, which the object runs
/// off; the reference's has it. The conditioning, the hole blanked,
/// is the same either way, and outside the hole so is the start.
#[test]
fn the_start_has_nothing_of_what_the_hole_covers() {
    let (w, h) = (300, 200);
    let orange = [0.95f32, 0.42, 0.06];
    // Water: blue-green with a ripple, no red past 0.35.
    let water = |x: usize, y: usize| {
        let r = 0.05 * ((x as f32 * 0.21).sin() + (y as f32 * 0.13).cos());
        [0.2 + r, 0.4 + r, 0.5 + r]
    };
    // An object in the bottom right corner, off both edges, and a
    // hole well past it.
    let inside = |x: usize, y: usize, r: f32| {
        let (dx, dy) = ((x as f32 - 280.0) / r, (y as f32 - 185.0) / (0.6 * r));
        dx * dx + dy * dy <= 1.0
    };
    let mut data = Vec::with_capacity(w * h * 3);
    let mut hole = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&if inside(x, y, 120.0) {
                orange
            } else {
                water(x, y)
            });
            hole.push(f32::from(u8::from(inside(x, y, 150.0))));
        }
    }
    let image = Rgbf::new(w, h, data);
    let size = size_for(w, h).expect("a size");
    let (ours, masked, square) = inputs(&image, &hole, size, Pipeline::Ours);
    let (theirs, reference_masked, reference_square) =
        inputs(&image, &hole, size, Pipeline::Reference);
    assert_eq!((&masked, &square), (&reference_masked, &reference_square));
    let n = size * size;
    let red = |planes: &[f32], d: usize| (planes[d] + 1.0) / 2.0;
    let (mut most, mut orange_in_theirs, mut mirrored) = (0.0f32, 0, 0);
    for (d, &m) in square.iter().enumerate() {
        if !m {
            for c in 0..3 {
                assert_eq!(ours[c * n + d], theirs[c * n + d]);
            }
            continue;
        }
        most = most.max(red(&ours, d));
        orange_in_theirs += usize::from(red(&theirs, d) > 0.9);
        let (x, y) = (d % size, d / size);
        mirrored += usize::from(x >= w || y >= h);
    }
    assert!(mirrored > 0, "the hole runs off the window into its mirror");
    assert!(orange_in_theirs > 0);
    assert!(most < 0.35, "red up to {most} in the start under the hole");
}

fn flat(w: usize, h: usize, v: f32) -> Rgbf {
    Rgbf::new(w, h, vec![v; w * h * 3])
}

#[test]
fn the_answer_is_the_picture_outside_and_the_removal_under_the_hole() {
    let (w, h) = (16, 16);
    let image = Rgbf::new(w, h, (0..w * h * 3).map(|i| (i % 7) as f32 / 6.0).collect());
    let mut hole = vec![0.0; w * h];
    hole[5 * w + 5] = 1.0;
    hole[5 * w + 6] = 0.5;
    // The decoder the picture outside, 0.9 inside (one off by a
    // level is matched first: the test above).
    let mut decoded = image.clone();
    for c in 0..3 {
        decoded.data[(5 * w + 5) * 3 + c] = 0.9;
        decoded.data[(5 * w + 6) * 3 + c] = 0.9;
    }
    let out = composite(&image, &hole, &decoded).unwrap();
    assert_eq!(out.at(0, 0), image.at(0, 0));
    for v in out.at(5, 5) {
        assert!((v - 0.9).abs() < 1e-5, "{v}");
    }
    // Half way where the hole is half.
    let p = image.at(6, 5);
    for (got, p) in out.at(6, 5).iter().zip(p) {
        assert!((got - (p + 0.9) / 2.0).abs() < 1e-5);
    }
    // Past 1 outside: clamped, as the fill gives it.
    let bright = flat(w, h, 1.5);
    let out = composite(&bright, &hole, &flat(w, h, 1.0)).unwrap();
    assert_eq!(out.at(0, 0), [1.0; 3]);
}

#[test]
fn a_decoder_answer_far_from_the_picture_is_refused() {
    let (w, h) = (16, 16);
    let image = flat(w, h, 0.5);
    let hole: Vec<f32> = (0..w * h).map(|i| if i < 20 { 1.0 } else { 0.0 }).collect();
    assert!(matches!(
        composite(&image, &hole, &flat(w, h, 0.9)),
        Err(Error::Implausible(_))
    ));
    let mut nan = flat(w, h, 0.5);
    nan.data[0] = f32::NAN;
    assert!(matches!(
        composite(&image, &hole, &nan),
        Err(Error::Implausible(_))
    ));
    // Near the picture is a removal.
    assert!(composite(&image, &hole, &flat(w, h, 0.51)).is_ok());
    // A busy window may stray further: stripes a pixel wide, 0.2
    // apart, have a detail of 0.1 and allow 0.22.
    let stripes = Rgbf::new(
        w,
        h,
        (0..w * h * 3)
            .map(|i| if (i / 3) % 2 == 0 { 0.4 } else { 0.6 })
            .collect(),
    );
    let d = drift(&stripes, &hole, &flat(w, h, 0.5));
    assert!((d.off - 0.1).abs() < 1e-5, "{d:?}");
    assert!((d.detail - 0.1).abs() < 0.01, "{d:?}");
    // Stripes a pixel wide are grain to the latents' grid: their
    // blocks are flat, so a smooth answer is not asked to follow.
    assert_eq!(d.correlation, None);
    assert!(composite(&stripes, &hole, &flat(w, h, 0.5)).is_ok());
    assert!(composite(&image, &hole, &flat(w, h, 0.6)).is_err());
    assert_eq!(drift(&image, &hole, &flat(w, h, 0.51)).correlation, None);
}

/// Stripes 8 pixels wide under a fine checker: the drift bound
/// passes a flat answer on them and the stripes shifted a stripe
/// over, both off by about 0.1 where the checker allows 0.4; the
/// correlation of the blocks refuses both, and passes the stripes
/// smoothed of their checker.
#[test]
fn an_answer_that_does_not_follow_the_picture_is_refused() {
    let (w, h) = (32, 32);
    let hole: Vec<f32> = (0..w * h).map(|i| if i < 20 { 1.0 } else { 0.0 }).collect();
    let picture = |shift: usize, checker: f32| {
        Rgbf::new(
            w,
            h,
            (0..w * h * 3)
                .map(|i| {
                    let (x, y) = ((i / 3) % w, (i / 3) / w);
                    let stripe = if ((x + shift) / 8).is_multiple_of(2) {
                        0.4
                    } else {
                        0.6
                    };
                    stripe + if (x + y) % 2 == 0 { checker } else { -checker }
                })
                .collect(),
        )
    };
    let stripes = picture(0, 0.15);
    let d = drift(&stripes, &hole, &flat(w, h, 0.5));
    assert!(d.off < 0.02 + 2.0 * d.detail, "inside the bound: {d:?}");
    assert_eq!(d.correlation, Some(0.0), "{d:?}");
    assert!(matches!(
        composite(&stripes, &hole, &flat(w, h, 0.5)),
        Err(Error::Implausible(_))
    ));
    let shifted = picture(8, 0.15);
    let d = drift(&stripes, &hole, &shifted);
    assert!(d.off < 0.02 + 2.0 * d.detail, "inside the bound: {d:?}");
    assert!(d.correlation.is_some_and(|r| r < -0.9), "{d:?}");
    assert!(composite(&stripes, &hole, &shifted).is_err());
    let smooth = picture(0, 0.0);
    assert!(
        drift(&stripes, &hole, &smooth)
            .correlation
            .is_some_and(|r| r > 0.99)
    );
    assert!(composite(&stripes, &hole, &smooth).is_ok());
}

/// A flat sky with grain: structure of 0.002 under grain of 0.005,
/// and the VAE's smooth answer. Taken pixel by pixel the two
/// correlate at about 0.37, grain against none; on the blocks the
/// picture is flat and no correlation is asked. A gentle gradient
/// under the same grain is asked, and the smooth answer follows it.
#[test]
fn a_smooth_answer_on_a_grainy_sky_is_taken() {
    let (w, h) = (256, 256);
    let mut state = 0x5ca1_ab1e_u64;
    let mut gauss = move || {
        let mut u = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 11) as f32 + 0.5) / (1u64 << 53) as f32
        };
        let (u1, u2) = (u(), u());
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    };
    let hole: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            f32::from(u8::from((96..160).contains(&x) && (96..160).contains(&y)))
        })
        .collect();
    for (slope, asked) in [(0.002f32 * 3.46, false), (0.05, true)] {
        // A ramp from top to bottom whose standard deviation is
        // about `slope` / 3.46.
        let smooth = |y: usize| 0.5 + slope * (y as f32 / h as f32 - 0.5);
        let mut grainy = Vec::with_capacity(w * h * 3);
        let mut answer = Vec::with_capacity(w * h * 3);
        for i in 0..w * h {
            let v = smooth(i / w);
            let g = 0.005 * gauss();
            grainy.extend([v + g; 3]);
            answer.extend([v; 3]);
        }
        let (grainy, answer) = (Rgbf::new(w, h, grainy), Rgbf::new(w, h, answer));
        let d = drift(&grainy, &hole, &answer);
        assert_eq!(d.correlation.is_some(), asked, "{slope}: {d:?}");
        assert!(d.correlation.is_none_or(|r| r > 0.9), "{slope}: {d:?}");
        assert!(composite(&grainy, &hole, &answer).is_ok(), "{slope}: {d:?}");
    }
}

#[test]
fn it_is_not_offered_without_webgpu() {
    let store = Store::at("/nonexistent/greycard-models");
    assert!(matches!(
        Remove::load(&store, &[Provider::Cpu]),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        Remove::load(&store, &[Provider::WebGpu, Provider::Cpu]),
        Err(Error::Missing(_))
    ));
}

#[test]
fn the_tiles_cover_the_square_and_overlap() {
    assert_eq!(starts(1024, TILE, OVERLAP), [0, 256, 512]);
    assert_eq!(starts(1024, TILE, 0), [0, 512]);
    assert_eq!(starts(1024, TILE, 384), [0, 128, 256, 384, 512]);
    assert_eq!(starts(512, TILE, OVERLAP), [0]);
    // On the latents' grid even where the spacing is not.
    let at = starts(1000, 512, 100);
    assert_eq!((at[0], *at.last().unwrap()), (0, 488));
    assert!(at.iter().all(|s| s % 8 == 0));
    assert!(at.windows(2).all(|p| p[0] + 512 - p[1] >= 100));
}

#[test]
fn the_ramps_sum_to_one_across_an_overlap() {
    let at = starts(1024, TILE, OVERLAP);
    for p in 0..1024 {
        let sum: f32 = at
            .iter()
            .enumerate()
            .filter(|(_, s)| (**s..**s + TILE).contains(&p))
            .map(|(k, s)| ramp(&at, k, TILE, p - s))
            .sum();
        assert!((sum - 1.0).abs() < 1e-6, "{p}: {sum}");
    }
    // Outside any overlap a tile is itself.
    assert_eq!(ramp(&at, 0, TILE, 100), 1.0);
    assert_eq!(ramp(&at, 2, TILE, 500), 1.0);
}

/// Tiles cut from a square and blended back give the square, to
/// rounding; tiles that each answer a constant of their own blend
/// with no step between them.
#[test]
fn the_blend_puts_tiles_back_together() {
    let (side, tile, channels) = (64, 32, 2);
    let square: Vec<f32> = (0..channels * side * side)
        .map(|i| ((i * 37) % 101) as f32 / 100.0)
        .collect();
    let at = starts(side, tile, 16);
    assert_eq!(at, [0, 16, 32]);
    let back = blend(side, channels, tile, &at, &at, |x, y| {
        Ok(crop(&square, channels, side, x, y, tile))
    })
    .unwrap();
    for (a, b) in back.iter().zip(&square) {
        assert!((a - b).abs() < 1e-5, "{a} against {b}");
    }
    let steps = blend(side, 1, tile, &at, &at, |x, y| {
        Ok(vec![(x + y) as f32; tile * tile])
    })
    .unwrap();
    for row in steps.chunks(side) {
        assert!(row.windows(2).all(|p| (p[1] - p[0]).abs() <= 1.0 + 1e-4));
    }
    // Tiles kept only as far as a narrower window leave the rest
    // empty and the window whole.
    let back = blend(side, channels, tile, &at[..2], &at, |x, y| {
        Ok(crop(&square, channels, side, x, y, tile))
    })
    .unwrap();
    for y in 0..side {
        for x in 0..side {
            let i = y * side + x;
            if x < 48 {
                assert!((back[i] - square[i]).abs() < 1e-5);
            } else {
                assert_eq!(back[i], 0.0);
            }
        }
    }
}

/// A `w` × `h` picture of `f` at each pixel's place, the same in
/// every channel, a hole of radius 40 in its middle, and the
/// decoder's answer the picture times `gain` plus `offset`.
fn leveled_case(
    f: impl Fn(f32, f32, usize) -> f32,
    gain: f32,
    offset: f32,
) -> (Rgbf, Vec<f32>, Rgbf) {
    let (w, h) = (256, 192);
    let image = Rgbf::new(
        w,
        h,
        (0..w * h)
            .flat_map(|i| [f((i % w) as f32, (i / w) as f32, i); 3])
            .collect(),
    );
    let hole = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 - 120.0, (i / w) as f32 - 90.0);
            f32::from(u8::from(x * x + y * y < 40.0 * 40.0))
        })
        .collect();
    let decoded = Rgbf::new(
        w,
        h,
        image.data.iter().map(|&v| v * gain + offset).collect(),
    );
    (image, hole, decoded)
}

/// The mean of `d` less `image` over the ring round `hole`.
fn ring_off(image: &Rgbf, hole: &[f32], d: &Rgbf) -> [f64; 3] {
    let ring = ring(hole, image.width, image.height, RING);
    let n = ring.iter().filter(|&&r| r).count() as f64;
    let mut s = [0.0f64; 3];
    for (i, _) in ring.iter().enumerate().filter(|(_, r)| **r) {
        for (c, v) in s.iter_mut().enumerate() {
            *v += f64::from(d.data[i * 3 + c] - image.data[i * 3 + c]) / n;
        }
    }
    s
}

/// The composite of `decoded` is the picture to the bit outside
/// the hole and within `inside` of it under the hole after the
/// ring's match alone, within `under` after the match across the
/// hole's edge too (which reads the texture at the edge, so is
/// looser on a picture of strong patches).
fn composite_within(image: &Rgbf, hole: &[f32], decoded: &Rgbf, inside: f32, under: f32) {
    let ringed = level(image, hole, decoded).apply(decoded);
    let out = composite(image, hole, decoded).expect("an honest answer");
    for (i, &m) in hole.iter().enumerate() {
        for c in 0..3 {
            let (a, b) = (out.data[i * 3 + c], image.data[i * 3 + c]);
            if m <= 0.0 {
                assert_eq!(a.to_bits(), b.to_bits());
            } else {
                let r = ringed.data[i * 3 + c];
                assert!((r - b).abs() < inside, "{r} against {b}");
                assert!((a - b).abs() < under, "{a} against {b}");
            }
        }
    }
}

/// A decoder's answer a little dark and flat, the picture times
/// 0.99 less 0.003, on a ring of grain round a flat grey: too
/// even for a gain, so the offset alone, which brings the ring's
/// mean back and leaves under the hole a hundredth of the grain.
#[test]
fn an_even_ring_is_matched_by_its_offset() {
    let grain = |i: usize| ((i * 7919) % 101) as f32 / 101.0 * 0.04;
    let (image, hole, decoded) = leveled_case(|_, _, i| 0.4 + grain(i), 0.99, -0.003);
    assert!(
        ring_off(&image, &hole, &decoded)
            .iter()
            .all(|v| *v < -0.006)
    );
    let l = level(&image, &hole, &decoded);
    assert_eq!(l.gain, [1.0; 3]);
    for o in l.offset {
        assert!((o - (0.01 * 0.42 + 0.003)).abs() < 2e-4, "{o}");
    }
    for v in ring_off(&image, &hole, &l.apply(&decoded)) {
        assert!(v.abs() < 1e-4, "{v}");
    }
    composite_within(&image, &hole, &decoded, 5e-4, 2e-3);
    // No hole, or nothing round it: nothing to match by.
    let (w, h) = (image.width, image.height);
    assert_eq!(level(&image, &vec![0.0; w * h], &decoded), Level::NONE);
    assert_eq!(level(&image, &vec![1.0; w * h], &decoded), Level::NONE);
}

/// The same answer on a ring of wide range, light and dark
/// patches: the gain is fitted, 1 / 0.99, and the ring and the hole
/// come back to the picture.
#[test]
fn a_wide_ring_is_matched_by_a_gain() {
    let patches = |x: f32, y: f32, _| 0.5 + 0.4 * (x / 10.0).sin() * (y / 12.0).sin();
    let (image, hole, decoded) = leveled_case(patches, 0.99, -0.003);
    let l = level(&image, &hole, &decoded);
    for (g, o) in l.gain.iter().zip(l.offset) {
        assert!((g - 1.0 / 0.99).abs() < 1e-3, "{g}");
        assert!((o - 0.003 / 0.99).abs() < 1e-3, "{o}");
    }
    for v in ring_off(&image, &hole, &l.apply(&decoded)) {
        assert!(v.abs() < 1e-4, "{v}");
    }
    composite_within(&image, &hole, &decoded, 1e-4, 5e-3);
    // A gain past what a decoder gives is a bad fit: the offset
    // alone.
    let (image, hole, decoded) = leveled_case(patches, 0.8, 0.0);
    let l = level(&image, &hole, &decoded);
    assert_eq!(l.gain, [1.0; 3]);
    for v in ring_off(&image, &hole, &l.apply(&decoded)) {
        assert!(v.abs() < 1e-3, "{v}");
    }
}

#[test]
fn the_ring_is_the_band_round_the_hole() {
    let (w, h) = (20, 10);
    let hole: Vec<f32> = (0..w * h)
        .map(|i| f32::from(u8::from(i % w == 5 && i / w == 5)))
        .collect();
    let r = ring(&hole, w, h, 2);
    assert_eq!(r.iter().filter(|&&v| v).count(), 24);
    assert!(!r[5 * w + 5] && r[3 * w + 3] && r[7 * w + 7] && !r[2 * w + 5]);
}

/// A machine of `gib` GiB as the system reports it: a Mac's
/// `hw.memsize` is the GiB it is sold as, a Linux box's a little
/// under.
fn machine(gib: f64, unified: bool) -> Option<Machine> {
    Some(Machine {
        memory: Some((gib * (1u64 << 30) as f64) as u64),
        unified: Some(unified),
        source: (!unified).then_some("Vulkan's largest device-local heap"),
    })
}

fn chosen(machine: Option<Machine>) -> (Memory, Vae) {
    let p = policy(machine, None, None);
    (p.memory, p.vae)
}

#[test]
fn unified_memory_keeps_more_open_as_it_grows() {
    let one = (Memory::OneAtATime, Vae::Tiled);
    let unet = (Memory::UnetResident, Vae::Tiled);
    let whole = (Memory::UnetResident, Vae::Whole);
    let all = (Memory::Resident, Vae::Whole);
    assert_eq!(chosen(machine(8.0, true)), one);
    assert_eq!(chosen(machine(14.0, true)), one);
    assert_eq!(chosen(machine(15.4, true)), unet);
    assert_eq!(chosen(machine(16.0, true)), unet);
    assert_eq!(chosen(machine(18.0, true)), unet);
    assert_eq!(chosen(machine(22.4, true)), unet);
    assert_eq!(chosen(machine(22.6, true)), whole);
    assert_eq!(chosen(machine(24.0, true)), whole);
    assert_eq!(chosen(machine(31.2, true)), all);
    assert_eq!(chosen(machine(36.0, true)), all);
    assert_eq!(chosen(machine(128.0, true)), all);
}

#[test]
fn a_discrete_card_read_or_misread_keeps_to_one_at_a_time() {
    let one = (Memory::OneAtATime, Vae::Tiled);
    let card = |memory: Option<u64>| {
        Some(Machine {
            memory,
            unified: Some(false),
            source: memory.map(|_| "DXGI's dedicated video memory"),
        })
    };
    for memory in [
        None,
        Some(0),
        Some(1),
        Some(12 << 30),
        Some(24 << 30),
        Some(u64::MAX),
    ] {
        assert_eq!(chosen(card(memory)), one, "{memory:?}");
    }
    assert_eq!(
        policy(card(None), None, None).why,
        "a discrete card, its memory not known"
    );
    assert_eq!(
        policy(card(Some(0)), None, None).why,
        "a discrete card's 0.0 GiB from DXGI's dedicated video memory, held to one at a time"
    );
    // A card's memory with no source still names one.
    let bare = Some(Machine {
        memory: Some(12 << 30),
        unified: Some(false),
        source: None,
    });
    assert_eq!(
        policy(bare, None, None).why,
        "a discrete card's 12.0 GiB from the backend, held to one at a time"
    );
}

#[test]
fn a_discrete_card_or_an_unknown_machine_keeps_to_one_at_a_time() {
    let one = (Memory::OneAtATime, Vae::DEFAULT);
    assert_eq!(chosen(machine(64.0, false)), one);
    assert_eq!(chosen(None), one);
    let silent = Some(Machine {
        memory: None,
        unified: Some(true),
        source: None,
    });
    assert_eq!(chosen(silent), one);
    let no_adapter = Some(Machine {
        memory: Some(64 << 30),
        unified: None,
        source: None,
    });
    assert_eq!(chosen(no_adapter), one);
}

#[test]
fn the_environment_wins_over_the_machine() {
    let big = machine(64.0, true);
    let small = machine(8.0, false);
    let p = policy(big, Some("0"), None);
    assert_eq!((p.memory, p.vae), (Memory::OneAtATime, Vae::Whole));
    assert_eq!(policy(big, Some("unet"), None).memory, Memory::UnetResident);
    assert_eq!(policy(big, None, Some("1")).vae, Vae::Tiled);
    let p = policy(small, Some("1"), Some("0"));
    assert_eq!((p.memory, p.vae), (Memory::Resident, Vae::Whole));
    assert_eq!(
        policy(small, Some("unet"), None).memory,
        Memory::UnetResident
    );
    // Anything else leaves it to the machine.
    assert_eq!(policy(big, Some("yes"), Some("")).memory, Memory::Resident);
    assert_eq!(policy(big, Some("yes"), Some("")).vae, Vae::Whole);
}

#[test]
fn the_log_says_what_chose() {
    assert_eq!(
        policy(machine(24.0, true), None, None).why,
        "24 GiB unified"
    );
    assert_eq!(
        policy(machine(24.0, true), Some("1"), None).why,
        "24 GiB unified, GREYCARD_REMOVE_RESIDENT=1"
    );
    assert_eq!(
        policy(machine(15.9, false), None, Some("0")).why,
        "a discrete card's 15.9 GiB from Vulkan's largest device-local heap, held to one at a time, GREYCARD_REMOVE_TILED=0"
    );
    let unread = Some(Machine {
        memory: None,
        unified: Some(false),
        source: None,
    });
    assert_eq!(
        policy(unread, Some("unet"), None).why,
        "a discrete card, its memory not known, GREYCARD_REMOVE_RESIDENT=unet"
    );
    let no_adapter = Some(Machine {
        memory: Some(64 << 30),
        unified: None,
        source: None,
    });
    assert_eq!(
        policy(no_adapter, None, None).why,
        "no GPU adapter named, its memory not known"
    );
}

#[test]
fn each_mode_keeps_its_parts() {
    let parts = [Part::Encoder, Part::Unet, Part::Decoder];
    let kept = |m: Memory| parts.map(|p| m.keeps(p));
    assert_eq!(kept(Memory::Resident), [true; 3]);
    assert_eq!(kept(Memory::UnetResident), [false, true, false]);
    assert_eq!(kept(Memory::OneAtATime), [false; 3]);
    // A queue keeps the UNet in every mode up to its size, and
    // nothing more.
    let queued = |m: Memory, size| parts.map(|p| m.keeps_queued(p, true, size, 512));
    assert_eq!(queued(Memory::Resident, 512), [true; 3]);
    assert_eq!(queued(Memory::UnetResident, 512), [false, true, false]);
    assert_eq!(queued(Memory::OneAtATime, 512), [false, true, false]);
    assert_eq!(queued(Memory::OneAtATime, 1024), [false; 3]);
    assert_eq!(queued(Memory::UnetResident, 1024), [false, true, false]);
    let none = |size| parts.map(|p| Memory::OneAtATime.keeps_queued(p, true, size, 0));
    assert_eq!(none(512), [false; 3]);
    let all = |size| parts.map(|p| Memory::OneAtATime.keeps_queued(p, true, size, 1024));
    assert_eq!(all(1024), [false, true, false]);
    for m in [Memory::Resident, Memory::UnetResident, Memory::OneAtATime] {
        for size in SIZES {
            assert_eq!(parts.map(|p| m.keeps_queued(p, false, size, 1024)), kept(m));
        }
    }
}

/// A queue keeps the UNet at 512 from a card of 12 GB and never at
/// 1024 on a card, however large; on unified memory at 512 from 16
/// GB and at 1024 from 24; and never where the memory is not known.
#[test]
fn a_queue_holds_its_unet_by_the_machines_memory() {
    assert_eq!(queued_up_to(machine(7.8, false)), 0);
    assert_eq!(queued_up_to(machine(11.4, false)), 0);
    assert_eq!(queued_up_to(machine(11.8, false)), 512);
    assert_eq!(queued_up_to(machine(13.6, false)), 512);
    assert_eq!(queued_up_to(machine(15.9, false)), 512);
    assert_eq!(queued_up_to(machine(31.5, false)), 512);
    assert_eq!(queued_up_to(machine(47.5, false)), 512);
    assert_eq!(queued_up_to(machine(14.0, true)), 0);
    assert_eq!(queued_up_to(machine(15.6, true)), 512);
    assert_eq!(queued_up_to(machine(23.4, true)), 1024);
    assert_eq!(queued_up_to(None), 0);
    let unread = Some(Machine {
        memory: None,
        unified: Some(false),
        source: None,
    });
    assert_eq!(queued_up_to(unread), 0);
    let no_adapter = Some(Machine {
        memory: Some(64 << 30),
        unified: None,
        source: None,
    });
    assert_eq!(queued_up_to(no_adapter), 0);
}

/// On unified memory the way steps down from the machine's to the
/// first that fits the room at the run's side, down to one session at
/// a time where the machine's way runs the decoder whole, never under
/// the UNet kept where it runs it in tiles, never above the machine's;
/// off it, unknown, or chosen by the environment, it is the
/// machine's whatever the room. A run at 512 takes less of every
/// way, so it steps down less.
#[test]
fn the_way_fits_the_room_on_unified_memory() {
    const GIB: u64 = 1 << 30;
    let [all, whole, tiled, one] = Way::LADDER;
    assert_eq!(one, Way::FRUGAL);
    for pair in Way::LADDER.windows(2) {
        assert!(pair[0].peak(MAX) > pair[1].peak(MAX), "{pair:?}");
        // At 512 the decoder is one tile, whole or not.
        assert!(pair[0].peak(512) >= pair[1].peak(512), "{pair:?}");
    }
    for way in Way::LADDER {
        assert!(way.peak(512) < way.peak(MAX), "{way:?}");
    }
    for size in SIZES {
        for machine in Way::LADDER {
            let fit = |room| fitted(machine, true, false, room, size);
            assert_eq!(fit(Some(64 * GIB)), machine);
            assert_eq!(fit(Some(machine.peak(size))), machine);
            assert_eq!(fit(None), machine);
            let lowest = if machine == tiled { tiled } else { one };
            assert_eq!(fit(Some(0)).peak(size), lowest.peak(size));
            for room in [0, 7 * GIB, 9 * GIB, 64 * GIB] {
                assert_eq!(fitted(machine, false, false, Some(room), size), machine);
                assert_eq!(fitted(machine, true, true, Some(room), size), machine);
                let way = fit(Some(room));
                let at = |w| Way::LADDER.iter().position(|&l| l == w).unwrap();
                assert!(at(way) >= at(machine), "{machine:?} at {room}: {way:?}");
                // The UNet goes only where keeping it does not fit.
                assert!(
                    !machine.memory.keeps(Part::Unet)
                        || way.memory.keeps(Part::Unet)
                        || tiled.peak(size) > room,
                    "{machine:?} at {room}: {way:?}"
                );
            }
        }
    }
    assert_eq!(
        fitted(all, true, false, Some(all.peak(MAX) - 1), MAX),
        whole
    );
    assert_eq!(
        fitted(all, true, false, Some(whole.peak(MAX) - 1), MAX),
        tiled
    );
    assert_eq!(
        fitted(all, true, false, Some(tiled.peak(MAX) - 1), MAX),
        one
    );
    // 8 GiB free: at 1024 the UNet in tiles is past it, at 512 the
    // machine's own way fits.
    assert_eq!(fitted(whole, true, false, Some(8 * GIB), MAX), one);
    assert_eq!(fitted(tiled, true, false, Some(8 * GIB), MAX), tiled);
    assert_eq!(fitted(whole, true, false, Some(8 * GIB), 512), whole);
    let odd = Way {
        memory: Memory::OneAtATime,
        vae: Vae::Whole,
    };
    assert_eq!(fitted(odd, true, false, Some(0), MAX), odd);
}

/// The room is fitted on unified memory, a Mac's or an integrated
/// GPU's elsewhere; a discrete card and an adapter that will not say
/// keep the machine's way.
#[test]
fn the_room_is_fitted_on_unified_memory() {
    assert!(fits_room(Some(true)));
    assert!(!fits_room(Some(false)));
    assert!(!fits_room(None));
    assert_eq!(APPLE, cfg!(target_vendor = "apple"));
}

/// The UNet is opened ahead of its removal on unified memory only
/// while the system could give its weights; on a card, or with no
/// adapter asked, as before.
#[test]
fn the_unet_opens_ahead_on_unified_memory_only_with_room() {
    let need = UNET_ON_CARD + CARD_MARGIN;
    assert!(opens_ahead(Some(true), Some(need)));
    assert!(opens_ahead(Some(true), None));
    assert!(!opens_ahead(Some(true), Some(need - 1)));
    for unified in [Some(false), None] {
        assert!(opens_ahead(unified, Some(0)), "{unified:?}");
    }
}

/// What a machine counts as the GPU's for the remove, and the way and
/// the queue's bound that follow, as `Machine::here` reads each: the
/// memory as the system reports it (a little under what was sold off
/// a Mac). A discrete card, a Mac, and a machine no adapter answered
/// for are what they were before the share; unified memory off
/// Apple's is sized from half of it, compared with the bounds as it
/// is, not rounded up to them.
#[test]
fn a_machine_s_way_before_and_after_the_share() {
    const G: f64 = (1u64 << 30) as f64;
    let b = |gib: f64| (gib * G) as u64;
    let one = (Memory::OneAtATime, Vae::Tiled);
    let unet = (Memory::UnetResident, Vae::Tiled);
    let whole = (Memory::UnetResident, Vae::Whole);
    let all = (Memory::Resident, Vae::Whole);
    let way = |m: Machine| {
        let p = policy(Some(m), None, None);
        ((p.memory, p.vae), queued_up_to(Some(m)))
    };
    // The whole machine as the remove read it before.
    let before = |gib: f64, unified: Option<bool>| Machine {
        memory: Some(b(gib)),
        unified,
        source: None,
    };
    // (reported GiB, before, after)
    let unified: [(f64, _, _); 7] = [
        (7.6, (one, 0), (one, 0)),
        (15.3, (unet, 512), (one, 0)),
        // A 32 GB machine whose firmware keeps 2 GB or more for its
        // integrated GPU: a share of 14.65 or 14.45 GiB, under 15.
        (29.3, (whole, 1024), (one, 0)),
        (28.9, (whole, 1024), (one, 0)),
        (30.0, (all, 1024), (unet, 512)),
        (30.5, (all, 1024), (unet, 512)),
        (62.5, (all, 1024), (all, 1024)),
    ];
    for (gib, was, now) in unified {
        assert_eq!(way(before(gib, Some(true))), was, "{gib} before");
        let m = Machine::sized(Some(b(gib)), Some(true), false);
        assert_eq!(m.memory, Some(b(gib) / 2), "{gib}");
        assert_eq!(m.share(), m.memory);
        assert_eq!(way(m), now, "{gib} after");
    }
    // A Mac, 8 to 64 GB: the whole, as before; its way is fitted to
    // the room at each fill instead.
    for gib in [8.0, 16.0, 24.0, 32.0, 64.0] {
        let mac = Machine::sized(Some(b(gib)), Some(true), true);
        assert_eq!(mac, before(gib, Some(true)), "{gib}");
        assert_eq!(mac.share(), None);
    }
    // 16 GB of memory beside a discrete card of 8 or 16 GB: the
    // card's own memory, as `Machine::here` reads it, and its way,
    // untouched by the share.
    for card in [7.8, 15.9] {
        let m = Machine {
            memory: Some(b(card)),
            unified: Some(false),
            source: Some("Vulkan's largest device-local heap"),
        };
        assert_eq!(m.share(), None);
        assert_eq!(way(m).0, one, "{card}");
        assert_eq!(way(m).1, if card > 12.0 { 512 } else { 0 }, "{card}");
        assert_eq!(
            Machine::sized(Some(b(card)), Some(false), false),
            before(card, Some(false))
        );
    }
    // No adapter: the whole, as before.
    assert_eq!(
        Machine::sized(Some(b(16.0)), None, false),
        before(16.0, None)
    );
    assert_eq!(Machine::sized(None, Some(true), false).memory, None);
    // The log names the share, as it is.
    let m = Machine::sized(Some(b(30.5)), Some(true), false);
    assert_eq!(
        policy(Some(m), None, None).why,
        format!("15.2 GiB unified ({UNIFIED_SHARE_SAID})")
    );
}

/// The environment wins over the share as over the whole machine:
/// a forced way is the way, and a fill's room leaves it alone.
#[test]
fn the_environment_wins_over_the_share() {
    const GIB: u64 = 1 << 30;
    let m = Machine::sized(Some(16 * GIB), Some(true), false);
    assert_eq!(policy(Some(m), None, None).memory, Memory::OneAtATime);
    let p = policy(Some(m), Some("1"), Some("0"));
    assert_eq!((p.memory, p.vae), (Memory::Resident, Vae::Whole));
    assert!(
        p.why
            .ends_with("GREYCARD_REMOVE_RESIDENT=1, GREYCARD_REMOVE_TILED=0")
    );
    let mut forced = Remove::for_test(Some(m), false);
    forced.memory = Memory::Resident;
    forced.vae = Vae::Whole;
    forced.forced = true;
    forced.fit_to(Some(0), MAX);
    assert_eq!((forced.memory, forced.vae), (Memory::Resident, Vae::Whole));
}

/// What the last removal left counts against the next only where
/// the next runs other graphs: all of its peak for another sampler,
/// all but the UNet's weights for another side; and nothing once the
/// context is known gone.
#[test]
fn what_the_last_removal_left_is_counted_for_other_graphs() {
    let mut r = Remove::for_test(machine(16.0, true), false);
    assert_eq!(r.left_for_other(Steps::Lcm4, MAX), None);
    let tiled = Way::LADDER[2];
    r.set_ran_by_test(Steps::Euler25, MAX, tiled);
    assert_eq!(r.left_for_other(Steps::Euler25, MAX), None);
    assert_eq!(r.left_for_other(Steps::Lcm4, MAX), Some(tiled.peak(MAX)));
    assert_eq!(r.left_for_other(Steps::Lcm4, 512), Some(tiled.peak(MAX)));
    assert_eq!(
        r.left_for_other(Steps::Euler25, 512),
        Some(tiled.peak(MAX) - UNET_ON_CARD)
    );
    r.forget_ran();
    assert_eq!(r.left_for_other(Steps::Lcm4, MAX), None);
}

/// Best, then Fast chosen, then the Fast fill, through the opening
/// ahead: on unified memory the Fast UNet is not opened ahead beside
/// the Best one held (nor one being opened or lent), so it is never
/// in memory beside it; the fill's fit lets the Best one go and then
/// opens the Fast one. On a card the opening ahead lets the Best one
/// go before it opens, as before. Short of what the system could
/// give, nothing is opened ahead on unified memory.
#[test]
fn the_unet_is_not_opened_ahead_beside_another_on_unified_memory() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    #[derive(Default)]
    struct Held {
        now: AtomicU64,
        peak: AtomicU64,
    }
    struct Fake(u64, Arc<Held>);
    impl Drop for Fake {
        fn drop(&mut self) {
            self.1.now.fetch_sub(self.0, Ordering::SeqCst);
        }
    }
    let opener = |held: &Arc<Held>, bytes: u64| {
        let held = held.clone();
        move || {
            let now = held.now.fetch_add(bytes, Ordering::SeqCst) + bytes;
            held.peak.fetch_max(now, Ordering::SeqCst);
            Ok::<_, ()>(Fake(bytes, held))
        }
    };
    let best = std::path::Path::new("unet-1024.onnx");
    let fast = std::path::Path::new("unet-lcm-1024.onnx");
    let plenty = Some(64u64 << 30);
    let (euler, lcm) = (UNET_ON_CARD, UNET_ON_CARD + (UNET_ON_CARD / 12));
    for unified in [Some(true), Some(false)] {
        let held = Arc::new(Held::default());
        let slot: held::Slot<Fake> = held::Slot::new();
        // The Best fill's UNet, opened ahead and kept.
        let first = ahead_in(&slot, best, unified, plenty, opener(&held, euler));
        assert_eq!(first, Ok(Ahead::Opened));
        drop(slot.acquire(best, opener(&held, euler)).unwrap());
        // Fast chosen: opened ahead on a card only.
        let ahead = ahead_in(&slot, fast, unified, plenty, opener(&held, lcm));
        if unified == Some(true) {
            assert_eq!(ahead, Ok(Ahead::Other));
            assert!(slot.holds(best) && !slot.holds(fast));
            // The fill's fit lets the Best one go, then the removal
            // opens its own.
            assert!(slot.let_go_unless(|_| false));
            drop(slot.acquire(fast, opener(&held, lcm)).unwrap());
        } else {
            assert_eq!(ahead, Ok(Ahead::Opened));
        }
        assert!(slot.holds(fast) && !slot.holds(best));
        assert_eq!(held.now.load(Ordering::SeqCst), lcm, "{unified:?}");
        assert_eq!(held.peak.load(Ordering::SeqCst), lcm, "{unified:?}");
        // Held or being opened at the same path: nothing more.
        let again = ahead_in(&slot, fast, unified, plenty, opener(&held, lcm));
        assert_eq!(again, Ok(Ahead::Already));
    }
    // Lent for a removal: not opened ahead beside it on unified
    // memory.
    let held = Arc::new(Held::default());
    let slot: held::Slot<Fake> = held::Slot::new();
    let lease = slot.acquire(best, opener(&held, euler)).unwrap();
    let ahead = ahead_in(&slot, fast, Some(true), plenty, opener(&held, lcm));
    assert_eq!(ahead, Ok(Ahead::Other));
    drop(lease);
    // Short of the weights on unified memory: nothing opened.
    let empty: held::Slot<Fake> = held::Slot::new();
    let short = ahead_in(&empty, fast, Some(true), Some(0), opener(&held, lcm));
    assert_eq!(short, Ok(Ahead::Short));
    assert!(!empty.holds_any());
}

/// The held UNet's slot lets the one held go before it opens
/// another, so a Best fill's UNet then a Fast fill's, of the
/// registry's sizes, are never both in memory: the peak is the
/// larger of the two, never their sum.
#[test]
fn the_slot_lets_the_held_unet_go_before_the_next_opens() {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NOW: AtomicU64 = AtomicU64::new(0);
    static PEAK: AtomicU64 = AtomicU64::new(0);
    struct Fake(u64);
    impl Drop for Fake {
        fn drop(&mut self) {
            NOW.fetch_sub(self.0, Ordering::SeqCst);
        }
    }
    let open = |bytes: u64| {
        let now = NOW.fetch_add(bytes, Ordering::SeqCst) + bytes;
        PEAK.fetch_max(now, Ordering::SeqCst);
        Ok::<_, ()>(Fake(bytes))
    };
    let size = |model: &crate::registry::Model, name: &str| {
        model.files.iter().find(|f| f.name == name).unwrap().bytes
    };
    let euler = size(&REMOVE, "unet.onnx_data");
    let lcm = euler + size(&REMOVE_FAST, "unet-lora.onnx_data");
    let slot: held::Slot<Fake> = held::Slot::new();
    let best = std::path::Path::new("unet-1024.onnx");
    let fast = std::path::Path::new("unet-lcm-1024.onnx");
    drop(slot.acquire(best, || open(euler)).unwrap());
    assert!(slot.holds(best));
    assert_eq!(NOW.load(Ordering::SeqCst), euler);
    drop(slot.acquire(fast, || open(lcm)).unwrap());
    assert!(slot.holds(fast) && !slot.holds(best));
    assert_eq!(NOW.load(Ordering::SeqCst), lcm);
    assert_eq!(PEAK.load(Ordering::SeqCst), euler.max(lcm));
    assert!(slot.let_go_unless(|_| false));
    assert_eq!(NOW.load(Ordering::SeqCst), 0);
}

/// A fill's room sets the way on unified memory, held to the models'
/// share off Apple's hardware, and nothing on a discrete card, an
/// unknown machine, or where the environment chose; the room back, the machine's way
/// returns; the VAE's sessions go where the new way does not keep
/// them; the queue's bound is the machine's throughout; what is held
/// after is the peak of the way and side last run.
#[test]
fn a_fill_s_room_sets_the_way() {
    const GIB: u64 = 1 << 30;
    let mut mac = Remove::for_test(machine(24.0, true), true);
    assert!(mac.fits());
    assert_eq!(mac.way(), Way::LADDER[1]);
    mac.fit_to(Some(9 * GIB), MAX);
    assert_eq!(mac.way(), Way::LADDER[2]);
    assert_eq!(mac.held(), Way::LADDER[2].peak(MAX));
    assert!(!mac.lets_unet_go());
    mac.fit_to(Some(5 * GIB), MAX);
    assert_eq!(mac.way(), Way::FRUGAL);
    assert!(mac.lets_unet_go());
    assert_eq!(mac.queued_up_to, 1024);
    mac.fit_to(Some(64 * GIB), MAX);
    assert_eq!(mac.way(), Way::LADDER[1]);
    mac.fit_to(Some(5 * GIB), MAX);
    mac.fit_to(None, MAX);
    assert_eq!(mac.way(), Way::LADDER[1]);
    // A run at 512 with 7 GiB free keeps the machine's way.
    mac.fit_to(Some(7 * GIB), 512);
    assert_eq!(mac.way(), Way::LADDER[1]);
    assert_eq!(mac.held(), Way::LADDER[1].peak(512));

    // A 16 GB Mac keeps its UNet however short.
    let mut small = Remove::for_test(machine(16.0, true), true);
    small.fit_to(Some(0), MAX);
    assert_eq!((small.way(), small.queued_up_to), (Way::LADDER[2], 512));
    let mut least = Remove::for_test(machine(8.0, true), true);
    least.fit_to(Some(0), MAX);
    assert_eq!((least.way(), least.queued_up_to), (Way::FRUGAL, 0));

    let mut big = Remove::for_test(machine(32.0, true), true);
    big.resident = Some(Resident {
        size: 1024,
        encoder: None,
        decoder: None,
    });
    big.fit_to(Some(Way::LADDER[0].peak(MAX)), MAX);
    assert!(big.resident.is_some());
    big.fit_to(Some(Way::LADDER[1].peak(MAX)), MAX);
    assert_eq!(big.way(), Way::LADDER[1]);
    assert!(big.resident.is_none());

    let mut forced = Remove::for_test(machine(24.0, true), true);
    forced.forced = true;
    forced.fit_to(Some(0), MAX);
    assert_eq!(forced.way(), Way::LADDER[1]);

    // Unified memory off Apple's hardware: fitted as a Mac's, and
    // never past the models' share, here the 12 GiB its machine was
    // sized to.
    let mut shared = Remove::for_test(machine(12.0, true), false);
    assert!(shared.fits());
    assert_eq!(shared.share(), Some(12 * GIB));
    assert_eq!(shared.way(), Way::FRUGAL);
    shared.fit_to(Some(64 * GIB), MAX);
    assert_eq!(shared.way(), Way::FRUGAL);
    let mut wide = Remove::for_test(machine(31.0, true), false);
    assert_eq!(wide.way(), Way::LADDER[0]);
    wide.fit_to(Some(64 * GIB), MAX);
    assert_eq!(wide.way(), Way::LADDER[0]);
    // A room past the share is fitted to the share.
    let mut capped = Remove::for_test(machine(31.0, true), false);
    capped.share = Some(10 * GIB);
    capped.fit_to(Some(64 * GIB), MAX);
    assert_eq!(capped.way(), Way::LADDER[1]);
    capped.fit_to(None, MAX);
    assert_eq!(capped.way(), Way::LADDER[1]);
    // A Mac's has no share: the room alone.
    let mut mac = Remove::for_test(machine(31.0, true), true);
    assert_eq!(mac.share(), None);
    mac.fit_to(Some(64 * GIB), MAX);
    assert_eq!(mac.way(), Way::LADDER[0]);

    // A discrete card, and an unknown machine: their way, untouched.
    let cases = [
        (machine(16.0, false), true),
        (machine(64.0, false), true),
        (machine(16.0, false), false),
        (None, true),
        (None, false),
    ];
    for (m, apple) in cases {
        let mut card = Remove::for_test(m, apple);
        assert!(!card.fits());
        let before = (card.way(), card.queued_up_to);
        for room in [Some(0), Some(64 * GIB), None] {
            for size in SIZES {
                card.fit_to(room, size);
                assert_eq!((card.way(), card.queued_up_to), before, "{m:?}");
            }
        }
    }
}

/// The UNet is not opened ahead where a removal at 1024 would let it
/// go, though the last ran at 512, whose own UNet the room keeps; a
/// machine whose way keeps none, or keeps it however short, says
/// nothing of it.
#[test]
fn a_small_fill_does_not_open_a_large_unet_ahead_without_room() {
    const GIB: u64 = 1 << 30;
    let [all, whole, tiled, one] = Way::LADDER;
    let room = Some(7 * GIB);
    assert!(
        fitted(whole, true, false, room, 512)
            .memory
            .keeps(Part::Unet)
    );
    assert!(no_room_ahead(whole, room));
    assert!(no_room_ahead(all, room));
    assert!(!no_room_ahead(whole, Some(tiled.peak(MAX))));
    assert!(!no_room_ahead(whole, None));
    assert!(!no_room_ahead(tiled, Some(0)));
    assert!(!no_room_ahead(one, Some(0)));
}

/// A UNet being opened ahead at 1024 as a removal at 512 begins with
/// no room to keep one: waited for and let go before the encoder,
/// never left open beside the removal's own.
#[test]
fn a_unet_opening_at_another_side_goes_before_a_short_removal() {
    use std::sync::{Arc, Mutex, mpsc};
    let image = Rgbf::new(400, 300, vec![0.461; 400 * 300 * 3]);
    let mut hole = vec![0.0; 400 * 300];
    hole[150 * 400 + 200] = 1.0;
    let slot_held = Arc::new(Mutex::new(Vec::new()));
    let seen = slot_held.clone();
    let mut remove =
        Remove::for_test(machine(24.0, true), true).loading_by_test(Arc::new(move |_| {
            seen.lock().unwrap().push(unet_slot().holds_any());
            Box::new(())
        }));
    let slot = unet_slot();
    let ahead = unet_path(&remove.store, Steps::Euler25, PREPARED);
    let (opening, begun) = mpsc::channel();
    let opener = std::thread::spawn(move || {
        slot.prepare(&ahead, || {
            opening.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            Ok::<Loaded, ()>(Box::new(Flat {
                part: Part::Unet,
                varying: None,
                _held: Box::new(()),
            }))
        })
    });
    begun.recv().unwrap();
    remove.fit_to(Some(0), 512);
    assert!(remove.lets_unet_go());
    remove.remove_window(&image, &hole, 1).expect("made");
    assert_eq!(opener.join().unwrap(), Ok(true));
    assert_eq!(*slot_held.lock().unwrap(), [false; 3]);
    assert!(!slot.holds_any());
}

/// A removal's progress counts the UNet calls its sampler makes.
#[test]
fn the_calls_counted_are_the_samplers_own() {
    for steps in [Steps::Euler25, Steps::Lcm4] {
        let latents = vec![0.5f32; 16];
        let noise = vec![0.1f32; 16 * steps.noises()];
        let mut made = 0;
        sample(steps, &latents, &noise, |x, _| {
            made += 1;
            Ok(vec![0.0; x.len()])
        })
        .unwrap();
        assert_eq!(steps.calls(), made, "{steps:?}");
    }
    assert_eq!(Steps::Euler25.calls(), 24);
    assert_eq!(Steps::Lcm4.calls(), 3);
}

/// A removal nobody asks for any more ends between its UNet calls,
/// in [`Error::Stopped`], its decoder never loaded; one after it,
/// told of no stop, runs through.
#[test]
fn a_removal_told_to_stop_ends_at_the_next_unet_call() {
    use std::sync::{Arc, Mutex};
    let image = Rgbf::new(600, 520, vec![0.461; 600 * 520 * 3]);
    let mut hole = vec![0.0; 600 * 520];
    hole[260 * 600 + 300] = 1.0;
    let loads = Arc::new(Mutex::new(Vec::new()));
    let seen = loads.clone();
    let mut remove = Remove::for_test(None, true).loading_by_test(Arc::new(move |load: Load| {
        seen.lock().unwrap().push(load.part);
        Box::new(())
    }));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let made = calls.clone();
    remove.stop_when(Some(Box::new(move || {
        made.load(std::sync::atomic::Ordering::SeqCst) >= 3
    })));
    let out = remove.remove_window_told(&image, &hole, 1, &mut |n, _| {
        calls.store(n, std::sync::atomic::Ordering::SeqCst)
    });
    assert!(matches!(out, Err(Error::Stopped)), "{:?}", out.map(|_| ()));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    assert_eq!(*loads.lock().unwrap(), [Part::Encoder, Part::Unet]);
    remove.stop_when(None);
    remove.remove_window(&image, &hole, 1).expect("made");
}

/// Whatever a removal's answer is made from makes it another one to go
/// on with: a value of the window or the hole by its last bit, the
/// window's shape, the seed, the sampler, the side, the store, the
/// pipeline, and the provider.
#[test]
fn a_removal_is_known_by_all_its_answer_is_made_from() {
    let image = Rgbf::new(6, 4, vec![0.25; 72]);
    let hole = vec![0.5; 24];
    let noise = normals(64, 1);
    let store = Store::at("models");
    let unet = unet_path(&store, Steps::Euler25, 512);
    let gpu = Provider::WebGpu;
    let ours = Pipeline::Ours;
    let mut prints = vec![print_of(&image, &hole, &noise, ours, &unet, gpu)];
    assert_eq!(prints[0], print_of(&image, &hole, &noise, ours, &unet, gpu));
    let up = |v: f32| f32::from_bits(v.to_bits() + 1);
    for at in [0, 71] {
        let mut moved = image.clone();
        moved.data[at] = up(moved.data[at]);
        prints.push(print_of(&moved, &hole, &noise, ours, &unet, gpu));
    }
    let mut moved = hole.clone();
    moved[23] = up(moved[23]);
    prints.push(print_of(&image, &moved, &noise, ours, &unet, gpu));
    let turned = Rgbf::new(4, 6, image.data.clone());
    prints.push(print_of(&turned, &hole, &noise, ours, &unet, gpu));
    prints.push(print_of(&image, &hole, &normals(64, 2), ours, &unet, gpu));
    for other in [
        unet_path(&store, Steps::Lcm4, 512),
        unet_path(&store, Steps::Euler25, 1024),
        unet_path(&Store::at("others"), Steps::Euler25, 512),
    ] {
        prints.push(print_of(&image, &hole, &noise, ours, &other, gpu));
    }
    let reference = Pipeline::Reference;
    prints.push(print_of(&image, &hole, &noise, reference, &unet, gpu));
    prints.push(print_of(&image, &hole, &noise, ours, &unet, Provider::Cpu));
    let all: std::collections::HashSet<_> = prints.iter().collect();
    assert_eq!(all.len(), prints.len());
}

/// A removal put aside after any of its UNet calls, and again after
/// each one from there, ends as one never put aside to the bit, by
/// either sampler and with the window taken down; the encoder is not
/// run again, nor the UNet opened for one with its decode alone left.
/// Another picture's, seed's, or sampler's passes it by, and it is
/// still there after.
#[test]
fn a_removal_put_aside_goes_on_to_the_same_bits() {
    use std::sync::{Arc, Mutex, atomic::AtomicUsize, atomic::Ordering::SeqCst};
    // Put aside after so many calls: the ends and the middle, and one
    // with the window taken down.
    let cases: [(Steps, (usize, usize), &[usize]); 3] = [
        (Steps::Euler25, (300, 260), &[0, 1, 12, 24]),
        (Steps::Lcm4, (300, 260), &[0, 1, 2, 3]),
        (Steps::Lcm4, (1100, 700), &[1]),
    ];
    for (steps, (w, h), ats) in cases {
        let wave = |i: usize| ((i % w) as f32 * 0.05).sin() * ((i / w) as f32 * 0.07).cos();
        let data = (0..w * h).flat_map(|i| [0.46 + 0.2 * wave(i); 3]).collect();
        let image = Rgbf::new(w, h, data);
        let mut hole = vec![0.0; w * h];
        for y in h / 2 - 20..h / 2 + 20 {
            hole[y * w + w / 2 - 20..y * w + w / 2 + 20].fill(1.0);
        }
        let loads = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let (seen, made) = (loads.clone(), calls.clone());
        let mut remove = Remove::for_test(None, true)
            .loading_by_test(Arc::new(move |load: Load| {
                seen.lock().unwrap().push(load.part);
                Box::new(())
            }))
            .varying_by_test(Arc::new(move || {
                made.fetch_add(1, SeqCst);
            }));
        remove.steps = steps;
        let bits = |out: Rgbf| out.data.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        let whole = bits(remove.remove_window(&image, &hole, 1).expect("made"));
        assert!(whole != bits(remove.remove_window(&image, &hole, 2).expect("made")));
        let of = steps.calls();

        for &at in ats {
            calls.store(0, SeqCst);
            loads.lock().unwrap().clear();
            remove.pause_when(Some(Box::new(move |made| made >= at)));
            let mut told = Vec::new();
            let mut tell = |n: usize, _: usize| told.push(n);
            let out = remove.remove_window_told(&image, &hole, 1, &mut tell);
            assert!(matches!(out, Err(Error::Stopped)), "{steps:?} {at}");
            assert_eq!(calls.load(SeqCst), at);
            assert!(!loads.lock().unwrap().contains(&Part::Decoder));
            let aside = remove.take_partway().expect("put aside");
            assert_eq!(aside.calls(), (at, of));
            remove.pause_when(None);

            // Others pass it by.
            remove.set_partway(Some(aside));
            assert!(bits(remove.remove_window(&image, &hole, 2).expect("made")) != whole);
            let mut moved = image.clone();
            moved.data[0] += 1.0 / 255.0;
            remove.remove_window(&moved, &hole, 1).expect("made");
            assert_eq!(remove.partway.as_ref().map(Partway::calls), Some((at, of)));

            calls.store(0, SeqCst);
            loads.lock().unwrap().clear();
            let mut tell = |n: usize, _: usize| told.push(n);
            let out = remove.remove_window_told(&image, &hole, 1, &mut tell);
            assert!(bits(out.expect("made")) == whole, "{steps:?} after {at}");
            assert_eq!(calls.load(SeqCst), of - at);
            assert_eq!(told, (0..=at).chain(at..=of).collect::<Vec<_>>());
            assert_eq!(loads.lock().unwrap().contains(&Part::Unet), at < of);
            assert!(!loads.lock().unwrap().contains(&Part::Encoder));
            assert!(remove.partway.is_none(), "gone on with");
        }

        // Put aside after every call.
        calls.store(0, SeqCst);
        remove.pause_when(Some(Box::new(|made| made > 0)));
        let mut runs = 0;
        let out = loop {
            runs += 1;
            match remove.remove_window(&image, &hole, 1) {
                Err(Error::Stopped) => assert!(runs <= of),
                out => break out.expect("made"),
            }
        };
        assert_eq!((runs, calls.load(SeqCst)), (of + 1, of));
        assert!(bits(out) == whole, "{steps:?} after every call");

        // One nobody wants any more leaves nothing to go on with.
        remove.stop_when(Some(Box::new(|| true)));
        let out = remove.remove_window(&image, &hole, 1);
        assert!(matches!(out, Err(Error::Stopped)));
        assert!(remove.partway.is_none());
    }
}

/// Every graph is asked for right before it is loaded, by its part
/// and side, and one refused is not loaded: the VAE's sessions kept
/// open are let go and it is asked once more, then the removal ends.
#[test]
fn a_graph_refused_is_not_loaded() {
    use std::sync::{Arc, Mutex};
    let image = Rgbf::new(600, 520, vec![0.461; 600 * 520 * 3]);
    let mut hole = vec![0.0; 600 * 520];
    hole[260 * 600 + 300] = 1.0;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let run = |machine, refuse: Option<Part>| {
        seen.lock().unwrap().clear();
        let (loads, asks) = (seen.clone(), seen.clone());
        let mut remove =
            Remove::for_test(machine, true).loading_by_test(Arc::new(move |load: Load| {
                loads.lock().unwrap().push(("load", load));
                Box::new(())
            }));
        let out = remove.remove_window_asking(&image, &hole, 1, MAX, &mut |_, _| {}, &mut |l| {
            asks.lock().unwrap().push(("ask", l));
            if Some(l.part) == refuse {
                Err("short".into())
            } else {
                Ok(())
            }
        });
        (out, remove.holds_vae(), seen.lock().unwrap().clone())
    };
    let of = |part, graph| Load {
        part,
        size: MAX,
        graph,
    };
    let (encoder, unet, decoder) = (
        of(Part::Encoder, MAX),
        of(Part::Unet, MAX),
        of(Part::Decoder, TILE),
    );
    let (out, _, all) = run(machine(8.0, false), None);
    out.expect("made");
    assert_eq!(
        all,
        [encoder, unet, decoder]
            .into_iter()
            .flat_map(|l| [("ask", l), ("load", l)])
            .collect::<Vec<_>>()
    );
    let (out, _, all) = run(machine(8.0, false), Some(Part::Unet));
    assert!(matches!(out, Err(Error::Short(why)) if why == "short"));
    assert_eq!(all, [("ask", encoder), ("load", encoder), ("ask", unet)]);
    // All three kept open: the encoder goes before the second ask.
    let (out, held, all) = run(machine(64.0, true), Some(Part::Unet));
    assert!(matches!(out, Err(Error::Short(_))));
    assert_eq!(
        all,
        [
            ("ask", encoder),
            ("load", encoder),
            ("ask", unet),
            ("ask", unet)
        ]
    );
    assert!(!held);
}

#[test]
fn every_graph_is_a_registered_file() {
    for size in SIZES {
        for part in [Part::Encoder, Part::Unet, Part::Decoder] {
            assert!(Remove::graph(part, size).name.ends_with(".onnx"));
        }
    }
    for name in [
        "prompt_embeds.f16",
        "text_embeds.f16",
        "time_ids.f16",
        "unet.onnx_data",
    ] {
        file(name);
    }
    assert_eq!(file("prompt_embeds.f16").bytes, 2 * PROMPT as u64);
    assert_eq!(file("text_embeds.f16").bytes, 2 * POOLED as u64);
    assert_eq!(file("time_ids.f16").bytes, 12);
}
