use super::*;

/// Deterministic standard normal samples.
pub(crate) struct Gauss(pub u64);

impl Gauss {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    pub(crate) fn uniform_public(&mut self) -> f64 {
        self.uniform()
    }

    pub(crate) fn next(&mut self) -> f32 {
        let (u1, u2) = (self.uniform(), self.uniform());
        ((-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()) as f32
    }
}

/// A mosaic of `truth` (one value per pixel) with the model's noise.
pub(crate) fn noisy(
    truth: &[f32],
    pattern: &CfaPattern,
    w: usize,
    model: &NoiseModel,
    seed: u64,
) -> Vec<f32> {
    let mut g = Gauss(seed);
    truth
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let c = pattern.color_at(i / w, i % w).rgb_index().unwrap();
            (v + g.next() * model.sigma(c, v)).max(0.0)
        })
        .collect()
}

fn ramp(w: usize, h: usize) -> Vec<f32> {
    (0..w * h)
        .map(|i| 0.02 + 0.8 * (i % w) as f32 / w as f32)
        .collect()
}

#[test]
fn model_follows_gains() {
    let m = NoiseModel {
        a: [1e-4, 2e-4, 3e-4],
        b: [1e-6, 2e-6, 3e-6],
    };
    let g = m.after_gains([2.0, 1.0, 4.0]);
    assert_eq!(g.a, [2e-4, 2e-4, 12e-4]);
    assert_eq!(g.b, [4e-6, 2e-6, 48e-6]);
    // The variance of a gained level agrees with the gained variance.
    let level = 0.3;
    let want = 4.0 * m.variance(0, level);
    assert!((g.variance(0, 2.0 * level) - want).abs() < 1e-9);
    assert!(NoiseModel::default().is_silent() && !m.is_silent());
}

#[test]
fn recovers_a_known_model_from_a_ramp() {
    let (w, h) = (512, 384);
    let pattern = CfaPattern::rggb();
    let truth = NoiseModel {
        a: [4e-4, 2e-4, 6e-4],
        b: [4e-6, 2e-6, 8e-6],
    };
    let cfa = noisy(&ramp(w, h), &pattern, w, &truth, 7);
    let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
    for c in 0..3 {
        assert!(est.bins[c] >= 8, "{est:?}");
        for level in [0.02, 0.1, 0.3, 0.7] {
            let (got, want) = (est.model.sigma(c, level), truth.sigma(c, level));
            assert!(
                (got / want - 1.0).abs() < 0.12,
                "channel {c} at {level}: sigma {got} vs {want}; {est:?}"
            );
        }
    }
}

/// The sensor's noise in the night frames: one slope, blue's read
/// noise twice red's and green's, as a channel's own may be.
const NIGHT: NoiseModel = NoiseModel {
    a: [7e-5; 3],
    b: [4e-8, 4e-8, 8e-8],
};

/// A night frame: red and green on a dim ramp with [`NIGHT`]'s
/// noise, blue at `blue(x)` of the frame's width, near black, with
/// `noise`'s.
fn night(
    w: usize,
    h: usize,
    pattern: &CfaPattern,
    blue: impl Fn(f32) -> f32,
    noise: &NoiseModel,
) -> Vec<f32> {
    let truth: Vec<f32> = (0..w * h)
        .map(|i| {
            let (y, x) = (i / w, i % w);
            let at = x as f32 / w as f32;
            match pattern.color_at(y, x).rgb_index().unwrap() {
                2 => blue(at),
                _ => 0.005 + 0.3 * at,
            }
        })
        .collect();
    let sensor = noisy(&truth, pattern, w, &NIGHT, 5);
    let own = noisy(&truth, pattern, w, noise, 6);
    (0..w * h)
        .map(|i| match pattern.color_at(i / w, i % w).rgb_index() {
            Some(2) => own[i],
            _ => sensor[i],
        })
        .collect()
}

/// The fallback's model: red's and green's lines as they were,
/// blue's variance at its own level within a fifth of `truth`'s,
/// and a clipped star stabilizing in blue where it does in red.
fn shares_the_slope(
    pattern: &CfaPattern,
    samples: &[f32],
    (w, h): (usize, usize),
    truth: &NoiseModel,
) {
    use super::super::denoise::Vst;
    let (fit, levels) = fit_mosaic(samples, w, h, pattern).unwrap();
    let est = estimate_noise(samples, w, h, pattern).unwrap();
    assert_eq!(est.model.a[..2], fit.model.a[..2]);
    assert_eq!(est.model.b[..2], fit.model.b[..2]);
    assert!(
        est.model.a[2] >= 0.45 * est.model.a[0],
        "{pattern}: {est:?}"
    );
    let level = levels[2];
    let ratio = est.model.variance(2, level) / truth.variance(2, level);
    assert!(
        (ratio - 1.0).abs() < 0.2,
        "{pattern}: blue's variance at {level} is {ratio} of the truth; {est:?}"
    );
    let gains = [1.9, 1.0, 1.85];
    let model = est.model.after_gains(gains);
    let star = |c: usize| Vst::of(&model, c).forward(gains[c]);
    let (red, blue) = (star(0), star(2));
    assert!(
        blue < 1.5 * red && blue > red / 1.5,
        "{pattern}: a clipped star stabilizes at {blue} in blue, {red} in red"
    );
}

#[test]
fn a_channel_with_no_slope_takes_the_sensors() {
    let (w, h) = (768, 576);
    for pattern in [CfaPattern::rggb(), CfaPattern::xtrans()] {
        let samples = night(w, h, &pattern, |_| 0.003, &NIGHT);
        let (fit, _) = fit_mosaic(&samples, w, h, &pattern).unwrap();
        assert_eq!(fit.model.a[2], 0.0, "blue shows a slope: {fit:?}");
        shares_the_slope(&pattern, &samples, (w, h), &NIGHT);
    }
}

#[test]
fn a_channel_with_a_sliver_of_a_slope_takes_the_sensors() {
    // Blue over a few bins near black whose noise reads all but
    // flat: the sensor's variance at its middle, a hundredth of
    // the slope.
    let flat = NoiseModel {
        a: [7e-7; 3],
        b: [8e-8 + 7e-5 * 0.003; 3],
    };
    let (w, h) = (768, 576);
    for pattern in [CfaPattern::rggb(), CfaPattern::xtrans()] {
        let samples = night(w, h, &pattern, |at| 0.0005 + 0.006 * at, &flat);
        let (fit, _) = fit_mosaic(&samples, w, h, &pattern).unwrap();
        assert!(
            fit.model.a[2] > 0.0 && fit.model.a[2] < SHOT_FLOOR * fit.model.a[0],
            "{pattern}: blue's slope is not a sliver: {fit:?}"
        );
        shares_the_slope(&pattern, &samples, (w, h), &flat);
    }
}

/// A fit of slopes `a` and read noises `b`, each channel resting
/// on the same blocks over `bins` bins.
fn fitted(a: [f32; 3], b: [f32; 3], bins: [usize; 3]) -> NoiseEstimate {
    NoiseEstimate::of(NoiseModel { a, b }, bins.map(|n| n * 100), bins)
}

const LEVELS: [f32; 3] = [0.02, 0.02, 0.003];

#[test]
fn a_channel_with_no_bins_takes_the_whole_slope_and_read_noise() {
    let fit = fitted([7e-5, 6e-5, 0.0], [4e-8, 6e-8, 0.0], [10, 10, 0]);
    let est = share_shot_noise(fit, [0.02, 0.02, 0.0]);
    assert_eq!(est.model.a[2], (7e-5 + 6e-5) / 2.0);
    assert!((est.model.b[2] - 5e-8).abs() < 1e-14, "{est:?}");
    assert_eq!(est.model.a[..2], fit.model.a[..2]);
}

#[test]
fn read_noise_gives_back_no_more_than_it_has() {
    // Blue measured 2e-7 at 0.01; half the sensor's slope alone
    // gives 3.5e-7 there.
    let fit = fitted([7e-5, 7e-5, 0.0], [4e-8, 4e-8, 2e-7], [10, 10, 1]);
    let est = share_shot_noise(fit, [0.02, 0.02, 0.01]);
    assert_eq!(est.model.a[2], 3.5e-5);
    assert_eq!(est.model.b[2], 0.0);
}

#[test]
fn two_channels_under_the_floor_leave_the_third_to_say_the_slope() {
    let fit = fitted([1e-4, 1e-5, 1e-5], [2e-7; 3], [10; 3]);
    let est = share_shot_noise(fit, [0.02, 0.003, 0.003]);
    assert_eq!(est.model.a, [1e-4, 5e-5, 5e-5]);
    // Each gives back its raise at its level.
    let given = 2e-7 - (5e-5 - 1e-5) * 0.003;
    assert!((est.model.b[1] - given).abs() < 1e-12, "{est:?}");
}

#[test]
fn the_raise_is_continuous_across_the_floor() {
    let slope = |ratio: f32| {
        let fit = fitted([7e-5, 7e-5, ratio * 7e-5], [4e-8, 4e-8, 1e-7], [10; 3]);
        (share_shot_noise(fit, LEVELS), fit)
    };
    let ((under, _), (over, over_fit)) = (slope(0.49), slope(0.51));
    assert_eq!(
        over, over_fit,
        "a channel over the floor is kept to the bit"
    );
    let step = under.model.a[2] / over.model.a[2];
    assert!((step - 1.0).abs() < 0.03, "{under:?} against {over:?}");
}

#[test]
fn a_star_stabilizes_within_the_floors_bound() {
    use super::super::denoise::Vst;
    let gains = [1.9, 1.0, 1.85];
    for ratio in [0.0, 0.1, 0.3, 0.49] {
        let fit = fitted([7e-5, 7e-5, ratio * 7e-5], [4e-8, 4e-8, 1e-7], [10; 3]);
        let model = share_shot_noise(fit, LEVELS).model.after_gains(gains);
        let star = |c: usize| Vst::of(&model, c).forward(gains[c]);
        let (red, blue) = (star(0), star(2));
        assert!(
            blue / red <= SHOT_FLOOR.recip().sqrt() * 1.03 && blue >= red,
            "at {ratio}: a clipped star stabilizes at {blue} in blue, {red} in red"
        );
    }
}

#[test]
fn channels_with_slopes_of_their_own_are_kept_to_the_bit() {
    let (w, h) = (512, 384);
    // Each slope above the floor of the others', green the closest:
    // 4.8e-4 against red's and blue's 7.6e-4, a ratio of 0.63.
    let truth = NoiseModel {
        a: [7e-4, 4.8e-4, 8.2e-4],
        b: [4e-6, 2e-6, 8e-6],
    };
    for pattern in [CfaPattern::rggb(), CfaPattern::xtrans()] {
        let cfa = noisy(&ramp(w, h), &pattern, w, &truth, 7);
        let (fit, _) = fit_mosaic(&cfa, w, h, &pattern).unwrap();
        assert!(fit.model.a.iter().all(|&a| a > 0.0), "{fit:?}");
        assert_eq!(estimate_noise(&cfa, w, h, &pattern).unwrap(), fit);
    }
    // Nor does a frame with no slope anywhere take one.
    let pattern = CfaPattern::rggb();
    let clean = ramp(w, h);
    assert_eq!(
        estimate_noise(&clean, w, h, &pattern).unwrap(),
        fit_mosaic(&clean, w, h, &pattern).unwrap().0
    );
}

#[test]
fn a_clean_frame_is_silent_and_texture_is_survivable() {
    let (w, h) = (256, 192);
    let pattern = CfaPattern::rggb();
    let est = estimate_noise(&ramp(w, h), w, h, &pattern).unwrap();
    assert!(est.model.is_silent(), "{est:?}");

    // Fine texture on a third of the frame, noise everywhere: the
    // quiet blocks still carry the estimate.
    let truth = NoiseModel {
        a: [3e-4; 3],
        b: [3e-6; 3],
    };
    let textured: Vec<f32> = ramp(w, h)
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let (x, y) = (i % w, i / w);
            if y < h / 3 {
                v * (1.0 + 0.3 * (((x / 2) + (y / 2)) % 2) as f32)
            } else {
                v
            }
        })
        .collect();
    let cfa = noisy(&textured, &pattern, w, &truth, 11);
    let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
    for c in 0..3 {
        let (got, want) = (est.model.sigma(c, 0.3), truth.sigma(c, 0.3));
        assert!(
            (got / want - 1.0).abs() < 0.25,
            "channel {c}: sigma {got} vs {want}; {est:?}"
        );
    }
}

/// A ramp with noise, and a band of its levels texture from top to
/// bottom (a mesh, a hedge, a tiled wall), every block of those bins
/// texture, so their quiet quarter is texture too; the estimate's
/// worst error, signed, over the channels at `levels`.
fn textured_band_error(band: (f32, f32), seed: u64, levels: &[f32]) -> f32 {
    let (w, h) = (768, 384);
    let pattern = CfaPattern::rggb();
    let truth = NoiseModel {
        a: [1e-4; 3],
        b: [1e-6; 3],
    };
    let textured: Vec<f32> = ramp(w, h)
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let (x, y) = (i % w, i / w);
            if (band.0..band.1).contains(&v) {
                v * (1.0 + 0.25 * (((x / 3) + (y / 3)) % 2) as f32)
            } else {
                v
            }
        })
        .collect();
    let cfa = noisy(&textured, &pattern, w, &truth, seed);
    let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
    worst_error(&est.model, &truth, levels)
}

/// The signed error of `model` against `truth` farthest from zero
/// over the channels and `levels`.
fn worst_error(model: &NoiseModel, truth: &NoiseModel, levels: &[f32]) -> f32 {
    let mut worst = 0.0f32;
    for c in 0..3 {
        for &level in levels {
            let e = model.sigma(c, level) / truth.sigma(c, level) - 1.0;
            if e.abs() > worst.abs() {
                worst = e;
            }
        }
    }
    worst
}

/// The line goes past bins of texture and through the flat ones,
/// rather than being tilted up by them in proportion to their
/// blocks: weighted by blocks alone, it read the noise at 0.1
/// several times over, and the denoise at its lowest strength
/// smoothed such a frame as if it were stops noisier.
#[test]
fn bins_of_texture_do_not_tilt_the_line() {
    for seed in [13, 1, 7] {
        let e = textured_band_error((0.25, 0.6), seed, &[0.05, 0.1, 0.7]);
        assert!(e.abs() < 0.15, "seed {seed}: {e:+.3}");
    }
}

/// Drawn through every bin, this frame's line reads +0.94 at worst.
#[test]
fn texture_above_the_shadows_is_held_to_their_grain() {
    // Every level textured at one contrast, white at the photosite
    // as a sensor with no low-pass filter sees foliage: the shadows
    // show the grain, and the bins above climb with the texture.
    let (w, h) = (1024, 512);
    let pattern = CfaPattern::rggb();
    let truth = NoiseModel {
        a: [3e-4; 3],
        b: [4e-7; 3],
    };
    for seed in [5, 1, 9] {
        let mut g = Gauss(seed + 100);
        let level: Vec<f32> = (0..w * h)
            .map(|i| {
                let t = (i % w) as f32 / w as f32;
                let v = 0.003 + 0.6 * t * t;
                v * (1.0 + 0.05 * g.next())
            })
            .collect();
        let cfa = noisy(&level, &pattern, w, &truth, seed);
        let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
        let e = worst_error(&est.model, &truth, &[0.03, 0.18, 0.4]);
        assert!((-0.1..0.25).contains(&e), "seed {seed}: {e:+.3}; {est:?}");
    }
}

#[test]
fn noise_does_not_climb_and_texture_does() {
    let bins = |variance: &dyn Fn(f64) -> f64| -> Vec<(f64, f64, f64)> {
        (1..20)
            .map(|k| {
                let x = (k as f64 / 20.0).powi(2);
                (x, variance(x), 100.0)
            })
            .collect()
    };
    let noise = bins(&|x| 3e-4 * x + 4e-7);
    assert!(climb(&noise) <= 0.0, "{}", climb(&noise));
    let texture = bins(&|x| 3e-4 * x + 4e-7 + 2e-3 * x * x);
    assert!(climb(&texture) > TEXTURE_CLIMB, "{}", climb(&texture));
    // A step out of crushed shadows, flat above: not texture, and
    // the line stays where its bins drew it.
    let crushed = bins(&|x| if x < 0.05 { 0.25 } else { 1.0 } * (3e-4 * x + 4e-7));
    assert!(climb(&crushed) <= TEXTURE_CLIMB, "{}", climb(&crushed));
    assert_eq!(under_quiet_bins(&crushed, 3e-4, 4e-7), (3e-4, 4e-7));
    // Texture's line comes down to its quiet shadows'.
    let (a, b) = under_quiet_bins(&texture, 1.5e-3, 0.0);
    assert!(a < 6e-4 && b >= 0.0, "{a} {b}");
    // Shadows flat at their read noise under textured levels: the
    // line through the lowest bound alone, with no slope, passes
    // under them all, and the slope is held to its floor instead.
    let flat_shadows = bins(&|x| if x < 0.1 { 2e-5 } else { 2e-5 + 2e-3 * x * x });
    assert!(climb(&flat_shadows) > TEXTURE_CLIMB);
    let (a, b) = under_quiet_bins(&flat_shadows, 1.5e-3, 0.0);
    assert!(a >= 1.5e-3 * BOUND_SLOPE_FLOOR && b >= 0.0, "{a} {b}");
}

/// A frame most of whose blocks are a black background under a
/// fiftieth of white, quieter than its grain (a twentieth of the
/// variance in the deepest of them, a quarter above), as a frame
/// with crushed blacks reads: its deep bins hold most of the
/// blocks, and weighted by them over their variance squared they
/// drew the line, every bin above read as texture, and the red came
/// out at a third of its grain. Weighted by the first power, the
/// levels above them hold the line, and it does not read short.
/// A guard against the relative line: the line by blocks alone
/// passes it too.
#[test]
fn a_dense_black_background_does_not_draw_the_line() {
    let (w, h) = (1024, 512);
    let pattern = CfaPattern::rggb();
    let truth = NoiseModel {
        a: [2.4e-5; 3],
        b: [1e-8; 3],
    };
    let split = w * 6 / 10;
    for seed in [29, 1, 7] {
        let mut g = Gauss(seed);
        let cfa: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let c = pattern.color_at(y, x).rgb_index().unwrap();
                if x < split {
                    // Levels packed toward black, the deepest the
                    // quietest.
                    let t = (y * split + x) as f32 / (h * split) as f32;
                    let v = 0.0003 + 0.02 * t * t * t;
                    let quiet = if v < 0.003 { 0.22 } else { 0.5 };
                    v + g.next() * quiet * truth.sigma(c, v)
                } else {
                    let v = 0.02 + 0.6 * (x - split) as f32 / (w - split) as f32;
                    v + g.next() * truth.sigma(c, v)
                }
            })
            .collect();
        let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
        let e = worst_error(&est.model, &truth, &[0.1, 0.18, 0.5]);
        assert!(e.abs() < 0.1, "seed {seed}: {e:+.3}; {est:?}");
    }
}

/// A night frame: every level under a sixtieth of white, read noise
/// the most of its grain, and the levels clamped at black as the
/// develop clamps them. The bins whose noise reaches black read
/// short and tilted the line up past them, until it read a fifth
/// short at the frame's own levels; left out, the line holds them.
#[test]
fn a_night_frame_reads_its_own_levels() {
    let (w, h) = (768, 512);
    let pattern = CfaPattern::rggb();
    for (a, b) in [(1e-4, 1e-5), (4e-4, 4e-6)] {
        let truth = NoiseModel {
            a: [a; 3],
            b: [b; 3],
        };
        for seed in [3, 11] {
            let mut g = Gauss(seed);
            let cfa: Vec<f32> = (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let c = pattern.color_at(y, x).rgb_index().unwrap();
                    // Mostly near black, as a night sky is.
                    let t = (x as f32 / w as f32).powi(2);
                    let v = 0.0005 + 0.0155 * t;
                    (v + g.next() * truth.sigma(c, v)).max(0.0)
                })
                .collect();
            let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
            let e = worst_error(&est.model, &truth, &[0.004, 0.008, 0.012]);
            assert!(e.abs() < 0.1, "a {a}, b {b}, seed {seed}: {e:+.3}; {est:?}");
        }
    }
}

/// The X-Trans estimate at several of the pattern's phases: a known
/// model comes back from a noisy ramp, and the ramp without noise is
/// silent, which a plain mean of a site's lopsided neighbors would
/// not give (it reads the ramp a fraction of a pixel away).
#[test]
fn recovers_a_known_model_on_x_trans() {
    let (w, h) = (512, 384);
    let truth = NoiseModel {
        a: [4e-4, 2e-4, 6e-4],
        b: [4e-6, 2e-6, 8e-6],
    };
    for (dx, dy) in [(0, 0), (2, 2), (5, 1), (3, 4)] {
        let pattern = CfaPattern::xtrans().shifted(dx, dy);
        let clean = estimate_noise(&ramp(w, h), w, h, &pattern).unwrap();
        assert!(clean.model.is_silent(), "({dx}, {dy}): {clean:?}");
        let cfa = noisy(&ramp(w, h), &pattern, w, &truth, 7 + dx as u64);
        let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
        // Red and blue are two sites in nine, against one in four
        // on Bayer, so the line's intercept, which carries the
        // estimate at the bottom of the ramp, scatters more there:
        // up to 20% over these phases and seeds, within 6% from
        // 0.1 up.
        for c in 0..3 {
            assert!(est.bins[c] >= 8, "{est:?}");
            for (level, within) in [(0.02, 0.25), (0.1, 0.12), (0.3, 0.12), (0.7, 0.12)] {
                let (got, want) = (est.model.sigma(c, level), truth.sigma(c, level));
                assert!(
                    (got / want - 1.0).abs() < within,
                    "({dx}, {dy}) channel {c} at {level}: sigma {got} vs {want}; {est:?}"
                );
            }
        }
    }
}

#[test]
fn other_patterns_are_refused() {
    let quad = CfaPattern::new(
        4,
        4,
        [0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 2, 2, 1, 1, 2, 2]
            .map(|c| match c {
                0 => crate::raw::CfaColor::Red,
                1 => crate::raw::CfaColor::Green,
                _ => crate::raw::CfaColor::Blue,
            })
            .to_vec(),
    )
    .unwrap();
    assert!(!measures(&quad));
    assert!(estimate_noise(&vec![0.5; 64 * 64], 64, 64, &quad).is_err());
}

#[test]
fn clipped_blocks_are_left_out() {
    let (w, h) = (128, 96);
    let pattern = CfaPattern::rggb();
    let cfa = vec![1.0f32; w * h];
    let est = estimate_noise(&cfa, w, h, &pattern).unwrap();
    assert_eq!(est.blocks, [0; 3]);
    assert!(est.model.is_silent());
}

/// A picture of `level` (one value a pixel, the same in its three
/// channels) with noise drawn on the luma and chroma axes to
/// `truth`: grain correlated between the channels.
fn noisy_picture(level: &[f32], truth: &PictureNoise, seed: u64) -> Vec<f32> {
    let mut g = Gauss(seed);
    level
        .iter()
        .flat_map(|&v| {
            let n: [f32; 3] = std::array::from_fn(|k| g.next() * truth.axes.sigma(k, v));
            let add = super::super::denoise::from_yuv(n);
            [v + add[0], v + add[1], v + add[2]]
        })
        .collect()
}

/// Luma well above chroma, as a denoised frame has it.
fn picture_truth() -> PictureNoise {
    PictureNoise {
        axes: NoiseModel {
            a: [9e-4, 1e-4, 2e-4],
            b: [9e-6, 1e-6, 2e-6],
        },
        ..Default::default()
    }
}

/// The noise on each axis, as a straight variance over the pixels
/// `pick` names.
pub(crate) fn axis_spread(data: &[f32], pick: impl Fn(usize) -> bool) -> [f32; 3] {
    let yuv: Vec<[f32; 3]> = (0..data.len() / 3)
        .filter(|&i| pick(i))
        .map(|i| super::super::denoise::to_yuv([data[i * 3], data[i * 3 + 1], data[i * 3 + 2]]))
        .collect();
    let n = yuv.len() as f32;
    std::array::from_fn(|k| {
        let mean = yuv.iter().map(|p| p[k]).sum::<f32>() / n;
        yuv.iter().map(|p| (p[k] - mean).powi(2)).sum::<f32>() / n
    })
}

/// A picture's model comes back on each axis from a noisy ramp
/// whose grain is correlated between its channels, read round a
/// hole that is left out; the clean ramp is silent.
#[test]
fn recovers_a_known_model_from_a_picture_round_a_hole() {
    let (w, h) = (384, 256);
    let truth = picture_truth();
    let level = ramp(w, h);
    let mut data = noisy_picture(&level, &truth, 3);
    // The hole holds nonsense, which must not be read.
    let known: Vec<bool> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 - 192.0, (i / w) as f32 - 128.0);
            x * x + y * y > 60.0 * 60.0
        })
        .collect();
    for (i, k) in known.iter().enumerate() {
        if !k {
            data[i * 3..i * 3 + 3].copy_from_slice(&[5.0, -1.0, 0.0]);
        }
    }
    let est = estimate_picture_noise(&data, w, h, &known);
    for k in 0..3 {
        for level in [0.1, 0.3, 0.7] {
            let (got, want) = (est.axes.sigma(k, level), truth.axes.sigma(k, level));
            assert!(
                (got / want - 1.0).abs() < 0.12,
                "axis {k} at {level}: sigma {got} vs {want}; {est:?}"
            );
        }
    }
    let clean: Vec<f32> = level.iter().flat_map(|&v| [v; 3]).collect();
    assert!(estimate_picture_noise(&clean, w, h, &known).is_silent());
}

/// The profiled denoise's line for a picture: the luma's where the
/// grain is shared by the channels, a channel's own where the color
/// is noisier, and the same either way for uncorrelated noise.
#[test]
fn a_pictures_line_a_channel_follows_the_noisier_reading() {
    let of = |a: [f32; 3]| {
        let axes = NoiseModel { a, b: a };
        PictureNoise {
            axes,
            ..Default::default()
        }
        .per_channel()
    };
    let near = |(model, kept): (NoiseModel, f32), a: f32, k: f32| {
        assert!((model.a[1] / a - 1.0).abs() < 1e-5, "{model:?}");
        assert!((kept / k - 1.0).abs() < 1e-5, "{kept}");
    };
    near(of([3e-4, 0.0, 0.0]), 3e-4, 1.0 / 3.0);
    near(of([2e-4; 3]), 2e-4, 1.0);
    near(of([1e-4, 4e-4, 4e-4]), 3e-4, 1.0);
}

/// A frame of leaves from edge to edge, in clumps with a few
/// plain blocks between them: the denoise's line reads the grain,
/// where a quarter of each bin reads the leaves. On a frame with no
/// texture the two agree.
#[test]
fn a_frame_of_texture_is_read_by_its_plain_blocks() {
    let (w, h) = (768, 512);
    let truth = picture_truth();
    let plain = ramp(w, h);
    let leaves: Vec<f32> = plain
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let (x, y) = (i % w, i / w);
            if ((x / 48) * 7 + (y / 48) * 11) % 7 == 0 {
                return v;
            }
            let cell = ((x / 3) * 7919 + (y / 3) * 104729) % 97;
            v * (1.0 + 0.5 * (cell as f32 / 97.0 - 0.5))
        })
        .collect();
    let read = |level: &[f32]| {
        let data = noisy_picture(level, &truth, 41);
        let known = vec![true; w * h];
        [Quiet::Quarter, Quiet::Least]
            .map(|q| measure_picture(&data, w, h, &known, q).axes.sigma(0, 0.3))
            .map(|s| s / truth.axes.sigma(0, 0.3))
    };
    let [quarter, least] = read(&leaves);
    assert!(quarter > 1.5, "the scene is no test: {quarter}");
    assert!((least - 1.0).abs() < 0.15, "{least}");
    for of_plain in read(&plain) {
        assert!((of_plain - 1.0).abs() < 0.08, "{of_plain}");
    }
}

/// Lettering on flat grey, as a screenshot has it, and on black, is
/// not noise: the still blocks round it say there is none. A mat
/// round a grainy picture does not hide its grain.
#[test]
fn lettering_is_not_noise_and_a_mat_hides_none() {
    let (w, h) = (768, 512);
    let page = |ground: f32, ink: f32| -> Vec<f32> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let written = y % 24 < 14 && (y / 24) % 7 != 6 && x % 300 > 20;
                let stroke = ((x / 9) * 7919 + (y / 24) * 104729) % 13;
                let on = written && stroke > 0 && x % 9 == 2 + stroke % 5;
                [if on { ink } else { ground }; 3]
            })
            .collect()
    };
    for (ground, ink) in [(0.6, 0.05), (0.05, 0.5), (0.0, 0.5)] {
        let mut data = page(ground, ink);
        // The page's brightest, away from the lettering.
        data[..3].fill(1.0);
        let (model, _) = rendered_noise(&data, w, h);
        assert!(model.is_silent(), "{ground}: {model:?}");
    }
    let truth = picture_truth();
    let mut data = noisy_picture(&ramp(w, h), &truth, 5);
    for (i, px) in data.chunks_mut(3).enumerate() {
        if !(96..w - 96).contains(&(i % w)) {
            px.fill(0.4);
        }
    }
    let known = vec![true; w * h];
    let axes = measure_picture(&data, w, h, &known, Quiet::Least).axes;
    let of = axes.sigma(0, 0.3) / truth.axes.sigma(0, 0.3);
    assert!((of - 1.0).abs() < 0.12, "{of}");
}

/// A strip blurred after the fact does not pass for the noise of a
/// grainy frame.
#[test]
fn a_blurred_strip_does_not_hide_the_grain() {
    let (w, h) = (768, 512);
    let truth = picture_truth();
    let level = ramp(w, h);
    let mut data = noisy_picture(&level, &truth, 17);
    for y in 200..224 {
        for x in 0..w {
            let i = y * w + x;
            for v in &mut data[i * 3..i * 3 + 3] {
                *v = level[i] + 0.1 * (*v - level[i]);
            }
        }
    }
    let known = vec![true; w * h];
    let axes = measure_picture(&data, w, h, &known, Quiet::Least).axes;
    let of = axes.sigma(0, 0.3) / truth.axes.sigma(0, 0.3);
    assert!((of - 1.0).abs() < 0.12, "{of}");
}

/// A plain bright sky over texture is where the noise is read, not
/// taken for made-up highlights and left out.
#[test]
fn a_bright_sky_over_texture_is_read() {
    let (w, h) = (768, 512);
    let truth = PictureNoise {
        axes: NoiseModel {
            a: [2e-5; 3],
            b: [2e-7; 3],
        },
        ..Default::default()
    };
    let level: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let across = x as f32 / w as f32;
            if y < 128 {
                return 0.35 + 0.45 * across;
            }
            let cell = ((x / 2) * 7919 + (y / 2) * 104729) % 97;
            (0.04 + 0.6 * across) * (1.0 + 0.6 * (cell as f32 / 97.0 - 0.5))
        })
        .collect();
    let data = noisy_picture(&level, &truth, 23);
    let known = vec![true; w * h];
    let axes = measure_picture(&data, w, h, &known, Quiet::Least).axes;
    let of = axes.sigma(0, 0.5) / truth.axes.sigma(0, 0.5);
    assert!((0.8..1.25).contains(&of), "{of}");
}

/// Smooth highlights past 1 in a third of the window, as a
/// reconstruction makes them, do not pass for the quietest blocks
/// and pull the mid tones' noise down.
#[test]
fn smooth_highlights_past_one_leave_the_mid_tones_alone() {
    let (w, h) = (384, 256);
    let truth = picture_truth();
    let level: Vec<f32> = (0..w * h)
        .map(|i| {
            let x = (i % w) as f32 / w as f32;
            if x < 2.0 / 3.0 {
                0.02 + 1.3 * x
            } else {
                // From 0.9 to 3, curved, so its residual is not 0.
                let t = (x - 2.0 / 3.0) * 3.0;
                0.9 + 2.1 * t * t
            }
        })
        .collect();
    let mut data = noisy_picture(&level, &truth, 5);
    for (i, &v) in level.iter().enumerate() {
        if v >= 0.9 && (i % w) as f32 / w as f32 >= 2.0 / 3.0 {
            data[i * 3..i * 3 + 3].copy_from_slice(&[v, v * 0.98, v * 1.01]);
        }
    }
    let est = estimate_picture_noise(&data, w, h, &vec![true; w * h]);
    for k in 0..3 {
        for level in [0.2, 0.5] {
            let (got, want) = (est.axes.sigma(k, level), truth.axes.sigma(k, level));
            assert!(
                (got / want - 1.0).abs() < 0.15,
                "axis {k} at {level}: sigma {got} vs {want}; {est:?}"
            );
        }
    }
}

/// The noise added has the model's spread less what is there on
/// each axis, only under the mask, and is the same on a second
/// call whatever the window.
#[test]
fn added_noise_has_the_models_spread_and_repeats() {
    let (w, h) = (200, 200);
    let model = PictureNoise {
        axes: NoiseModel {
            a: [0.0; 3],
            b: [9e-4, 1e-4, 2e-4],
        },
        ..Default::default()
    };
    let present = PictureNoise {
        axes: NoiseModel {
            a: [0.0; 3],
            b: [3e-4, 0.0, 5e-4],
        },
        ..Default::default()
    };
    let mask: Vec<f32> = (0..w * h).map(|i| (i % w >= 100) as u8 as f32).collect();
    let mut data = vec![0.5f32; w * h * 3];
    add_picture_noise(&mut data, w, (10, 20), &mask, &model, &present, 9);
    let var = axis_spread(&data, |i| mask[i] > 0.0);
    for k in 0..3 {
        let want = (model.axes.b[k] - present.axes.b[k]).max(0.0);
        assert!(
            (var[k] - want).abs() <= 0.05 * want + 1e-9,
            "axis {k}: {var:?}"
        );
    }
    assert!(
        (0..w * h)
            .filter(|&i| mask[i] == 0.0)
            .all(|i| data[i * 3..i * 3 + 3] == [0.5; 3])
    );
    // The right half again, as a window of its own.
    let mut half = vec![0.5f32; 100 * h * 3];
    add_picture_noise(
        &mut half,
        100,
        (110, 20),
        &vec![1.0; 100 * h],
        &model,
        &present,
        9,
    );
    for y in 0..h {
        for x in 0..100 {
            let (a, b) = ((y * w + 100 + x) * 3, (y * 100 + x) * 3);
            assert_eq!(data[a..a + 3], half[b..b + 3]);
        }
    }
}

/// The width solved for a ratio gives that ratio back, and white
/// or finer than white is drawn white.
#[test]
fn a_grain_width_gives_its_ratio_back() {
    for ratio in [0.95, 0.8, 0.6, 0.45, 0.35] {
        let width = width_for(ratio);
        assert!(
            (shape_ratio(width) - ratio).abs() < 1e-3,
            "{ratio}: width {width}"
        );
    }
    assert_eq!(width_for(1.0), 0.0);
    assert_eq!(width_for(1.3), 0.0);
    assert_eq!(width_for(f32::NAN), 0.0);
    let k = grain_kernel(1.2);
    assert!((k.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-5);
    assert_eq!(residual_gain(&grain_kernel(0.0), 2), RESIDUAL_GAIN);
}

/// Three unit axes of grain 360 square, white noise from `seed`
/// smoothed `passes` times by the binomial [1, 2, 1] / 4 along both
/// axes.
fn grain_axes(passes: usize, seed: u64) -> Vec<Vec<f32>> {
    let (w, h) = (360usize, 360usize);
    let mut g = Gauss(seed);
    let mut axes: Vec<Vec<f32>> = (0..3)
        .map(|_| (0..w * h).map(|_| g.next()).collect())
        .collect();
    for axis in axes.iter_mut() {
        for _ in 0..passes {
            for along in [1usize, w] {
                let src = axis.clone();
                for i in 0..w * h {
                    let (x, y) = (i % w, i / w);
                    let edge = if along == 1 {
                        x == 0 || x == w - 1
                    } else {
                        y == 0 || y == h - 1
                    };
                    if !edge {
                        axis[i] = (src[i - along] + 2.0 * src[i] + src[i + along]) / 4.0;
                    }
                }
            }
        }
        let n = axis.len() as f32;
        let mean = axis.iter().sum::<f32>() / n;
        let sd = (axis.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt();
        axis.iter_mut().for_each(|v| *v = (*v - mean) / sd);
    }
    axes
}

/// A picture of grain at a level, three axes of `sigma`, smoothed
/// `passes` times ([`grain_axes`]), with a disc of radius 80 in the
/// middle holding grain of its own, `inside` (passes and a fraction
/// of `sigma`), as a fill's; and that disc.
fn grain_round_a_hole(
    passes: usize,
    sigma: [f32; 3],
    inside: (usize, f32),
) -> (Vec<f32>, Vec<bool>) {
    let w = 360usize;
    let (out, within) = (grain_axes(passes, 11), grain_axes(inside.0, 23));
    let hole: Vec<bool> = (0..w * w)
        .map(|i| {
            let (x, y) = ((i % w) as f32 - 180.0, (i / w) as f32 - 180.0);
            x * x + y * y < 80.0 * 80.0
        })
        .collect();
    let data = (0..w * w)
        .flat_map(|i| {
            let (axes, scale) = if hole[i] {
                (&within, inside.1)
            } else {
                (&out, 1.0)
            };
            let n = std::array::from_fn(|k| scale * sigma[k] * axes[k][i]);
            let add = super::super::denoise::from_yuv(n);
            [0.3 + add[0], 0.3 + add[1], 0.3 + add[2]]
        })
        .collect();
    (data, hole)
}

/// The residual's spread at distance `d` on each axis, over the
/// pixels `pick` names, of a picture 360 wide.
fn residual_spread(data: &[f32], d: usize, pick: impl Fn(f32) -> bool) -> [f32; 3] {
    let w = 360usize;
    let yuv =
        |i: usize| super::super::denoise::to_yuv([data[i * 3], data[i * 3 + 1], data[i * 3 + 2]]);
    let mut sq = [0.0f64; 3];
    let mut n = 0usize;
    for y in 8..w - 8 {
        for x in 8..w - 8 {
            let r = ((x as f32 - 180.0).powi(2) + (y as f32 - 180.0).powi(2)).sqrt();
            if !pick(r) {
                continue;
            }
            let i = y * w + x;
            let (v, a, b, c, e) = (
                yuv(i),
                yuv(i - d),
                yuv(i + d),
                yuv(i - d * w),
                yuv(i + d * w),
            );
            for k in 0..3 {
                let res = v[k] - (a[k] + b[k] + c[k] + e[k]) / 4.0;
                sq[k] += (res * res) as f64;
            }
            n += 1;
        }
    }
    sq.map(|s| (s / n as f64).sqrt() as f32)
}

/// Grain drawn into the hole matches its surround's residual at the
/// distances `at`, on the luma and the chroma, within `tolerance`.
fn grain_in_the_hole_matches(passes: usize, inside: (usize, f32), at: &[usize], tolerance: f32) {
    let (mut data, hole) = grain_round_a_hole(passes, [0.02, 0.006, 0.008], inside);
    let w = 360;
    let known: Vec<bool> = hole.iter().map(|&h| !h).collect();
    let model = estimate_picture_noise(&data, w, w, &known);
    let present = estimate_picture_noise(&data, w, w, &hole);
    let mask: Vec<f32> = hole.iter().map(|&h| f32::from(u8::from(h))).collect();
    let widths = add_picture_noise(&mut data, w, (0, 0), &mask, &model, &present, 5);
    for &d in at {
        let inside = residual_spread(&data, d, |r| r < 72.0);
        let outside = residual_spread(&data, d, |r| r > 90.0);
        for k in 0..3 {
            let ratio = inside[k] / outside[k];
            assert!(
                (ratio - 1.0).abs() < tolerance,
                "{passes} passes, axis {k} at {d}: {ratio} ({inside:?} against {outside:?}); {:?} {widths:?}",
                model.shape.at(0.3)
            );
        }
    }
}

/// Correlated grain round a smooth hole, as a learned denoise
/// leaves it, is drawn as coarse as it is: the draw's spread at
/// one over two is the surround's. Its amount is the shortfall's
/// variance, no more ([`draw_gain`]), so it reads short of the
/// surround at every distance, never past it.
#[test]
fn correlated_grain_is_drawn_as_coarse_as_its_surround() {
    let (mut data, hole) = grain_round_a_hole(2, [0.02, 0.006, 0.008], (0, 0.0));
    let w = 360;
    let known: Vec<bool> = hole.iter().map(|&h| !h).collect();
    let model = estimate_picture_noise(&data, w, w, &known);
    let present = estimate_picture_noise(&data, w, w, &hole);
    let mask: Vec<f32> = hole.iter().map(|&h| f32::from(u8::from(h))).collect();
    let widths = add_picture_noise(&mut data, w, (0, 0), &mask, &model, &present, 5);
    assert!(widths.iter().all(|&v| v > 1.0), "{widths:?}");
    let (in1, in2) = (
        residual_spread(&data, 1, |r| r < 72.0),
        residual_spread(&data, 2, |r| r < 72.0),
    );
    let (out1, out2) = (
        residual_spread(&data, 1, |r| r > 90.0),
        residual_spread(&data, 2, |r| r > 90.0),
    );
    for k in 0..3 {
        let (inside, outside) = (in1[k] / in2[k], out1[k] / out2[k]);
        assert!(
            (inside / outside - 1.0).abs() < 0.15,
            "axis {k}: shape {inside} against {outside}"
        );
        assert!(
            in2[k] < out2[k] * 1.05,
            "axis {k}: {} past {}",
            in2[k],
            out2[k]
        );
    }
}

/// The draw's gain: 1 for white, and 1 for any smoothed draw, since
/// the boost that would make it read as white at two is past 1 for
/// every width.
#[test]
fn a_smoothed_draw_is_never_louder_than_the_shortfall() {
    assert!((draw_gain(&grain_kernel(0.0)) - 1.0).abs() < 1e-6);
    for width in [0.3, 0.5, 1.0, 2.0, MAX_GRAIN_WIDTH] {
        let k = grain_kernel(width);
        assert!(RESIDUAL_GAIN / residual_gain(&k, 2) > 1.0, "{width}");
        assert!((draw_gain(&k) - 1.0).abs() < 1e-6, "{width}");
    }
}

/// White grain round a smooth hole is drawn white.
#[test]
fn white_grain_is_drawn_white() {
    let (data, hole) = grain_round_a_hole(0, [0.02, 0.006, 0.008], (0, 0.0));
    let known: Vec<bool> = hole.iter().map(|&h| !h).collect();
    let shape = estimate_picture_noise(&data, 360, 360, &known)
        .shape
        .at(0.3);
    assert!(shape.ratio.iter().all(|&r| r > 0.97), "{shape:?}");
    grain_in_the_hole_matches(0, (0, 0.0), &[1, 2, 4], 0.15);
}

/// A fill carrying coarse grain of its own, as a model's answer
/// does, is given finer grain on top, so the sum matches its
/// surround at distances one and two within 12 percent: 9 short at
/// one, where the draw's gain is held to 1 ([`draw_gain`]). (Drawn
/// to the frame's own shape it measured 14 percent short at one.)
#[test]
fn grain_over_a_fills_coarse_grain_makes_up_the_fine_scale() {
    grain_in_the_hole_matches(1, (4, 1.5), &[1, 2], 0.12);
}

/// The shortfall's two edges: a fill with more energy at distance
/// one than the frame has to spare is given the widest draw, and a
/// shortfall finer than white is drawn white.
#[test]
fn a_shortfall_past_either_edge_is_drawn_at_that_edge() {
    let flat = |b: f32, ratio: f32| PictureNoise {
        axes: NoiseModel {
            a: [0.0; 3],
            b: [b; 3],
        },
        shape: ShapeBins::uniform([ratio; 2]),
    };
    let data = vec![0.3f32; 3 * 16];
    let mask = vec![1.0f32; 16];
    // Frame 1 at two and 0.25 at one; the fill 0.5 at both.
    let widths = shortfall_widths(&data, &mask, &flat(1e-4, 0.5), &flat(5e-5, 1.0));
    assert_eq!(widths, [MAX_GRAIN_WIDTH; 3]);
    // Frame 1 at both; the fill 0.5 at two and 0.125 at one: the
    // shortfall's ratio is past 1.
    let widths = shortfall_widths(&data, &mask, &flat(1e-4, 1.0), &flat(5e-5, 0.5));
    assert_eq!(widths, [0.0; 3]);
}

/// The shape is read at the hole's level: a frame whose dark half
/// is coarse and bright half white gives each its own.
#[test]
fn the_shape_is_read_at_its_level() {
    let mut bins = ShapeBins::uniform([1.0; 2]);
    for sum in &mut bins.sums[..BINS / 2] {
        *sum = [[0.25, 1.0]; 2];
    }
    assert!((bins.at(0.02).ratio[0] - 0.5).abs() < 1e-6);
    assert!((bins.at(0.8).ratio[0] - 1.0).abs() < 1e-6);
    // Too few blocks near the level: every bin's, half coarse and
    // half white.
    bins.blocks = [[0; 2]; BINS];
    bins.blocks[0] = [100; 2];
    assert!((bins.at(0.8).ratio[0] - 0.625f32.sqrt()).abs() < 1e-6);
}

/// A picture all texture above two stops under its peak lifts the
/// first fit; a dark stretch of plain grain below that is kept by
/// the second, not taken for made-up highlights.
#[test]
fn a_textured_picture_keeps_its_quiet_shadows() {
    let (w, h) = (384, 256);
    let truth = picture_truth();
    let level: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if x < w / 3 {
                0.02 + 0.15 * x as f32 / (w / 3) as f32
            } else {
                // Fine texture, a level of its own every few pixels.
                let base = 0.3 + 0.6 * (x - w / 3) as f32 / (2 * w / 3) as f32;
                let cell = ((x / 3) * 7919 + (y / 3) * 104729) % 97;
                base + 0.3 * (cell as f32 / 97.0 - 0.5)
            }
        })
        .collect();
    let data = noisy_picture(&level, &truth, 37);
    let est = estimate_picture_noise(&data, w, h, &vec![true; w * h]);
    // The texture's luma lifts the line, but the shadows hold its
    // foot down: a floor everywhere dropped them, and read 0.64 of
    // the texture's variance at 0.05 against 0.1 here.
    let (shadow, texture) = (est.axes.variance(0, 0.05), est.axes.variance(0, 0.6));
    assert!(shadow < 0.2 * texture, "{shadow} against {texture}");
    for k in 1..3 {
        let (got, want) = (est.axes.sigma(k, 0.05), truth.axes.sigma(k, 0.05));
        assert!((got / want - 1.0).abs() < 0.1, "axis {k}: {got} vs {want}");
    }
}

/// A window as a fill's over lettering has it: plain grain in the
/// shadows, and above them bins of nothing but strong texture. The
/// grain comes back at the shadows' levels as it does with no
/// texture at all; weighted by blocks, the texture's bins tilted
/// the line to several times the grain there. A clean tile is
/// silent.
#[test]
fn bins_of_texture_leave_the_grain_alone() {
    let (w, h) = (384, 256);
    let truth = picture_truth();
    let plain = |x: usize| 0.01 + 0.14 * x as f32 / (2 * w / 3) as f32;
    let level: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if x < 2 * w / 3 {
                plain(x)
            } else {
                // Strokes two pixels wide, from 0.25 to 0.9 and
                // half again as bright on every other stroke.
                let base = 0.25 + 0.4 * (x - 2 * w / 3) as f32 / (w / 3) as f32;
                let stroke = ((x / 2) + (y / 3)) % 2 == 0;
                if stroke { base * 1.5 } else { base }
            }
        })
        .collect();
    let only_grain: Vec<f32> = (0..w * h)
        .map(|i| 0.01 + 0.14 * (i % w) as f32 / w as f32)
        .collect();
    let all = vec![true; w * h];
    let textured = estimate_picture_noise(&noisy_picture(&level, &truth, 41), w, h, &all);
    let grain = estimate_picture_noise(&noisy_picture(&only_grain, &truth, 41), w, h, &all);
    for k in 0..3 {
        for at in [0.03, 0.08, 0.13] {
            let want = truth.axes.sigma(k, at);
            for (what, est) in [("textured", &textured), ("grain", &grain)] {
                let got = est.axes.sigma(k, at);
                assert!(
                    (got / want - 1.0).abs() < 0.15,
                    "{what}, axis {k} at {at}: sigma {got} vs {want}; {est:?}"
                );
            }
        }
    }
    let clean: Vec<f32> = only_grain.iter().flat_map(|&v| [v; 3]).collect();
    assert!(estimate_picture_noise(&clean, w, h, &all).is_silent());
}

/// Crushed shadows, a third of the window at the bottom of the
/// range with a twentieth of the grain, far under the line where
/// the rest has its grain: weighted by relative error the line's
/// foot would follow them down, and a fill in the shadows above
/// them would get too little grain.
#[test]
fn crushed_shadows_leave_the_grain_alone() {
    let (w, h) = (384, 256);
    let truth = picture_truth();
    let level: Vec<f32> = (0..w * h)
        .map(|i| {
            let x = i % w;
            if x < w / 3 {
                0.003
            } else {
                0.02 + 0.28 * (x - w / 3) as f32 / (2 * w / 3) as f32
            }
        })
        .collect();
    let mut data = noisy_picture(&level, &truth, 43);
    for (i, &v) in level.iter().enumerate() {
        if i % w < w / 3 {
            for c in 0..3 {
                data[i * 3 + c] = v + 0.05 * (data[i * 3 + c] - v);
            }
        }
    }
    let est = estimate_picture_noise(&data, w, h, &vec![true; w * h]);
    for k in 0..3 {
        for at in [0.03, 0.1, 0.25] {
            let (got, want) = (est.axes.sigma(k, at), truth.axes.sigma(k, at));
            assert!(
                (got / want - 1.0).abs() < 0.15,
                "axis {k} at {at}: sigma {got} vs {want}; {est:?}"
            );
        }
    }
}
