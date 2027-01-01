use super::*;
use crate::develop::noise::tests::Gauss;

#[test]
fn clean_inverse_undoes_the_forward_exactly() {
    for (a, b) in [(3e-4, 5e-8), (1e-2, 1e-4), (0.0, 1e-4), (0.05, 0.0)] {
        let vst = Vst::new(a, b);
        for i in 0..=120 {
            let x = i as f32 / 100.0;
            let back = vst.inverse_clean(vst.forward(x));
            assert!((back - x).abs() < 2e-6, "a {a} b {b}: {x} -> {back}");
        }
    }
}

/// The unbiased inverse at and past its pole, `a d + 2 s0 = 0`, is
/// the algebraic one, finite; short of it, the series to the bit.
/// `b` is chosen so `s0` is exactly 1 and the pole exactly at
/// `d = -2 / a`, which a value under `-1 / a` is transformed to;
/// with `a` and `b` both zero the series is `0 / 0` everywhere.
#[test]
fn the_unbiased_inverse_has_no_pole() {
    let series = |vst: &Vst, d: f32| {
        let (a, s0) = (vst.a, vst.s0);
        let sqrt_3_2 = 1.5f32.sqrt();
        let r = a / (a * d + 2.0 * s0);
        a * d * d / 4.0
            + d * s0
            + a / 4.0
            + a * (0.25 * sqrt_3_2 * r - 11.0 / 8.0 * r * r + 5.0 / 8.0 * sqrt_3_2 * r * r * r)
    };
    for a in [1.0f32, 0.5, 0.25] {
        let vst = Vst::new(a, 1.0 - 3.0 / 8.0 * a * a);
        assert_eq!(vst.s0, 1.0);
        let pole = -2.0 / a;
        assert_eq!(vst.forward(-1.0 / a), pole);
        assert!(vst.inverse(pole).is_finite(), "a {a}: at the pole");
        assert_eq!(vst.inverse(pole), vst.inverse_clean(pole));
        for i in 0..=400 {
            let d = pole - 4.0 + i as f32 / 40.0;
            let got = vst.inverse(d);
            assert!(got.is_finite(), "a {a}: {d} -> {got}");
            if a * d + 2.0 > 0.0 {
                assert_eq!(got.to_bits(), series(&vst, d).to_bits(), "a {a}: {d}");
            }
        }
    }
    let silent = Vst::new(0.0, 0.0);
    for d in [-1.0, 0.0, 1.0] {
        assert_eq!(silent.inverse(d), 0.0, "{d}");
    }
}

/// A profile as one ships, read noise over zero, and a denoised
/// value driven down to just short of the pole, `-2 s0 / a`: the
/// inverse is a number at the floor of the transform's range, dark,
/// where the series' cube made 4e13.
#[test]
fn a_denoised_value_driven_to_the_pole_comes_back_dark() {
    for (a, b) in [(4e-4f32, 2e-5f32), (6e-4, 3e-5), (2e-3, 1e-4)] {
        let vst = Vst::new(a, b);
        let floor = -vst.s0 * vst.s0 / a;
        let pole = -2.0 * vst.s0 / a;
        let mut d = pole;
        let mut tried = 0;
        for _ in 0..4 {
            // A step up, toward zero.
            d = f32::from_bits(d.to_bits() - 1);
            let below = a * d + 2.0 * vst.s0;
            if below <= 0.0 {
                continue;
            }
            assert!(below <= a * POLE_REACH, "{a} {b}: {below}");
            let got = vst.inverse(d);
            assert!(
                got.is_finite() && got >= 1.001 * floor && got <= 0.0,
                "{a} {b}: {d} -> {got} (floor {floor})"
            );
            tried += 1;
        }
        assert!(tried >= 2, "{a} {b}");
    }
}

/// Just short of the pole the unbiased inverse is the algebraic
/// one, a number at the floor of the transform's range, where the
/// series' cube ran to a billion times `a` and, nearer, to an
/// infinity: a `D` a ulp over zero at `s0` of one, and a value a
/// hair over zero under a model whose `s0` is exactly zero.
#[test]
fn the_unbiased_inverse_is_finite_just_short_of_its_pole() {
    let vst = Vst::new(1.0, 1.0 - 3.0 / 8.0);
    assert_eq!(vst.s0, 1.0);
    let d = f32::from_bits((-2.0f32).to_bits() - 1);
    assert!(d + 2.0 > 0.0);
    let got = vst.inverse(d);
    assert!((-1.0..=0.0).contains(&got), "{d} -> {got}");
    // A model with no read noise left over the shot noise's bias.
    let vst = Vst::new(0.25, -3.0 / 128.0);
    assert_eq!(vst.s0, 0.0);
    for d in [1e-15f32, 1e-12, 1e-9] {
        let got = vst.inverse(d);
        assert!(got.is_finite() && got.abs() < 1e-6, "{d} -> {got}");
    }
    // Where the transform of a sample at or over zero lands, the
    // series is untouched.
    for (a, b) in [(4e-4f32, 2e-5f32), (1e-2, 0.0), (0.25, -3.0 / 128.0)] {
        let vst = Vst::new(a, b);
        for x in [0.001f32, 0.18, 1.0] {
            let d = vst.forward(x);
            assert!(a * d + 2.0 * vst.s0 > a * POLE_REACH, "{a} {b} {x}");
        }
    }
}

#[test]
fn transform_round_trips_and_rotation_is_orthonormal() {
    for (a, b) in [(2e-4f32, 3e-6f32), (2e-4, 0.0), (0.0, 3e-6), (1e-9, 1e-6)] {
        let vst = Vst::new(a, b);
        for x in [0.001, 0.02, 0.18, 0.7, 1.5] {
            let back = vst.inverse(vst.forward(x));
            // The unbiased inverse of a noiseless value sits a quarter
            // of a Poisson count high, which is a quarter of `a`.
            assert!(
                (back - x).abs() < 0.3 * a + 1e-6,
                "{x} -> {back} with a {a} b {b}"
            );
            // Unit noise: the slope is one over the model's sigma.
            let h = 1e-4;
            let slope = (vst.forward(x + h) - vst.forward(x - h)) / (2.0 * h);
            let want = 1.0 / (a * x + 3.0 / 8.0 * a * a + b).sqrt();
            assert!(
                (slope / want - 1.0).abs() < 0.02,
                "slope {slope} vs {want} at {x} with a {a} b {b}"
            );
        }
    }
    let v = [0.3, -0.7, 1.1];
    let back = from_yuv(to_yuv(v));
    for c in 0..3 {
        assert!((back[c] - v[c]).abs() < 1e-6);
    }
    let y = to_yuv(v);
    let norm = |p: [f32; 3]| p.iter().map(|q| q * q).sum::<f32>();
    assert!((norm(y) - norm(v)).abs() < 1e-5, "length preserved");
}

/// The chain over `scales` levels with nothing shrunk, on planes.
fn keep_everything(cur: &mut [f32], acc: &mut [f32], w: usize, h: usize, scales: usize) {
    let want = band_variances();
    let keep = LocalVariance {
        tiles_x: 1,
        tiles_y: 1,
        tile: w,
        values: vec![[1.0; 3]],
    };
    let mut bands = Bands::new(w, h, scales, 3);
    for (scale, &sb2) in want.iter().enumerate().take(scales) {
        let shrink = Shrink {
            grid: &keep,
            noise_floor: 0.0,
            gain: [0.0; 3],
            sb2,
        };
        atrous_level(cur, acc, (w, h), scale, sb2, &shrink, &mut bands);
    }
}

#[test]
fn band_variances_are_measured_right() {
    // Unit white noise: each band's variance on the pyramid must
    // match the kernel norm, and the in-place chain with nothing
    // shrunk must give back the input as bands plus residue.
    let (w, h) = (512, 512);
    let mut g = Gauss(99);
    let input: Vec<f32> = (0..w * h * 3).map(|_| g.next()).collect();
    let want = band_variances();
    assert!((want[0] - 0.79).abs() < 0.02, "{want:?}");
    let grids = variance_grids::<3>(&input, w, h, 4);
    for (scale, (grid, &want_var)) in grids.iter().zip(&want).enumerate() {
        // The three planes are independent draws of the same unit
        // noise, so their mean is the same estimate on three times
        // the samples. That matters at scale 3, where a plane is 64
        // tiles of 64 coefficients and lands several percent off on
        // its own (channel 0 alone was within 6 percent in the
        // interleaved layout and is 7.5 percent over in this one).
        let per: [f32; 3] = std::array::from_fn(|c| {
            grid.values.iter().map(|v| v[c]).sum::<f32>() / grid.values.len() as f32
        });
        let got = (per[0] + per[1] + per[2]) / 3.0;
        assert!(
            (got / want_var - 1.0).abs() < 0.06,
            "scale {scale}: {got} ({per:?}) vs {want_var}"
        );
        assert_eq!(grid.tile, 8 << scale);
        assert_eq!(grid.tiles_x, w.div_ceil(8 << scale));
    }

    let mut cur = input.clone();
    let mut acc = vec![0.0f32; w * h * 3];
    keep_everything(&mut cur, &mut acc, w, h, 4);
    for ((a, r), i) in acc.iter().zip(&cur).zip(&input) {
        assert!((a + r - i).abs() < 1e-4);
    }
}

/// The guarded blur in its plain per-pixel form, on planes: the
/// reference the blocked, vectorized one is checked against.
fn plain_blur(input: &[f32], w: usize, h: usize, mult: usize, inv_sigma2: f32) -> Vec<f32> {
    let n = w * h;
    let mut out = vec![0.0f32; 3 * n];
    for y in 0..h {
        for x in 0..w {
            let px: [f32; 3] = std::array::from_fn(|c| input[c * n + y * w + x]);
            let mut sum = [0.0f32; 3];
            let mut wgt = 0.0f32;
            for (jj, fy) in FILTER.iter().enumerate() {
                let yy = (y as isize + mult as isize * (jj as isize - 2)).clamp(0, h as isize - 1)
                    as usize;
                for (ii, fx) in FILTER.iter().enumerate() {
                    let xx = (x as isize + mult as isize * (ii as isize - 2))
                        .clamp(0, w as isize - 1) as usize;
                    let q: [f32; 3] = std::array::from_fn(|c| input[c * n + yy * w + xx]);
                    let dist = sq(px[0] - q[0]) + sq(px[1] - q[1]) + sq(px[2] - q[2]);
                    let guard = super::super::nlm::weight(dist * inv_sigma2 - 9.0);
                    let w = fy * fx * guard;
                    wgt += w;
                    for c in 0..3 {
                        sum[c] += w * q[c];
                    }
                }
            }
            for c in 0..3 {
                out[c * n + y * w + x] = sum[c] / wgt;
            }
        }
    }
    out
}

fn chain_matches_the_plain_one(w: usize, h: usize, scales: usize) {
    let mut g = Gauss(7);
    // Rows of a slow wave, noise, and a bright bar to bring the
    // guard in.
    let input: Vec<f32> = (0..w * h * 3)
        .map(|i| {
            let (x, y) = (i % w, i / w % h);
            let bar = if y % 40 == 7 && x > 3 { 20.0 } else { 0.0 };
            (y as f32 * 0.01).sin() + 0.3 * g.next() + bar
        })
        .collect();
    let want = band_variances();
    let keep = LocalVariance {
        tiles_x: 1,
        tiles_y: 1,
        tile: w,
        values: vec![[1.0; 3]],
    };
    let mut cur = input.clone();
    let mut acc = vec![0.0f32; w * h * 3];
    let mut plain = input.clone();
    let mut bands = Bands::new(w, h, scales, 3);
    for (scale, &sb2) in want.iter().enumerate().take(scales) {
        let shrink = Shrink {
            grid: &keep,
            noise_floor: 0.0,
            gain: [0.0; 3],
            sb2,
        };
        atrous_level(&mut cur, &mut acc, (w, h), scale, sb2, &shrink, &mut bands);
        plain = plain_blur(&plain, w, h, 1 << scale, 0.02 / sb2);
        assert_eq!(cur, plain, "coarse after scale {scale} at {w}x{h}");
    }
    for ((a, r), i) in acc.iter().zip(&cur).zip(&input) {
        assert!((a + r - i).abs() < 1e-4);
    }
}

/// The taps of a block added up by the base target's code and by the
/// AVX2 copy, on differences from under the guard to far past its
/// floor, compared to the bit. The lengths leave every remainder a
/// step of four or eight can, and a whole block.
fn avx2_taps_match_the_base_ones<const C: usize>(avx2: CpuCopy) {
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    let mut g = Gauss(11);
    for n in (0..=33).chain([BLOCK - 1, BLOCK]) {
        let mut planes = |spread: f32| -> [Vec<f32>; C] {
            std::array::from_fn(|_| (0..n).map(|_| spread * g.next()).collect())
        };
        let center = planes(1.0);
        let taps = [0.0, 0.1, 1.0, 10.0, 1e3].map(&mut planes);
        let p: [&[f32]; C] = std::array::from_fn(|c| &center[c][..]);
        let zeros = || -> [Vec<f32>; C] { std::array::from_fn(|_| vec![0.0; n]) };
        let (mut base, mut base_wgt) = (zeros(), vec![0.0; n]);
        let (mut wide, mut wide_wgt) = (zeros(), vec![0.0; n]);
        for (k, tap) in taps.iter().enumerate() {
            let q: [&[f32]; C] = std::array::from_fn(|c| &tap[c][..]);
            let f = FILTER[k] * FILTER[1];
            tap_on(CpuCopy::BASE, p, q, f, 2.5, &mut base, &mut base_wgt);
            tap_on(avx2, p, q, f, 2.5, &mut wide, &mut wide_wgt);
        }
        assert_eq!(bits(&base_wgt), bits(&wide_wgt), "weights, {C} by {n}");
        for c in 0..C {
            assert_eq!(bits(&base[c]), bits(&wide[c]), "plane {c}, {C} by {n}");
        }
    }
}

#[test]
fn the_avx2_tap_gives_the_base_ones_bits() {
    let Some(avx2) = CpuCopy::avx2() else {
        eprintln!("no AVX2 on this processor, nothing compared");
        return;
    };
    avx2_taps_match_the_base_ones::<3>(avx2);
    avx2_taps_match_the_base_ones::<1>(avx2);
}

#[test]
fn in_place_chain_matches_a_plain_one() {
    // A tall, thin image so the chain runs over several bands at
    // every scale, and a two-band scale whose reach is a whole
    // band's worth of rows; then a wide, short one so a row goes in
    // several blocks and the coarse taps clamp at both ends of it.
    chain_matches_the_plain_one(24, 3 * BAND_ROWS + 37, 4);
    chain_matches_the_plain_one(2 * BLOCK + 37, 40, 4);
}

#[test]
fn scale_count_matches_the_reference() {
    assert_eq!(scale_count(6000, 4000), 7);
    assert_eq!(scale_count(768, 512), 6);
    assert_eq!(scale_count(64, 64), 3);
}

/// A flat plane and a color frame of the same noise, through one
/// method, over a few noise draws: the plane's and a color
/// channel's mean shift from their own input's mean (the draw's
/// own mean is no shift of the denoise's), and their residual
/// spreads; and whether the plane came back in three equal channels.
fn plane_against_color(
    method: DenoiseMethod,
    level: f32,
    model: &NoiseModel,
) -> ([f32; 2], [f32; 2], bool) {
    let (w, h) = (192, 128);
    let sigma = model.sigma(0, level);
    let options = DenoiseOptions {
        method,
        ..DenoiseOptions::default()
    };
    let mean = |v: &[f32]| (v.iter().map(|&x| x as f64).sum::<f64>() / v.len() as f64) as f32;
    let spread = |v: &[f32]| {
        let m = mean(v);
        (v.iter().map(|x| sq(x - m)).sum::<f32>() / v.len() as f32).sqrt()
    };
    let green = |v: &[f32]| v.iter().skip(1).step_by(3).copied().collect::<Vec<f32>>();
    let (mut shift, mut left, mut equal) = ([0.0f32; 2], [0.0f32; 2], true);
    const DRAWS: u64 = 4;
    for draw in 0..DRAWS {
        let mut g = Gauss(7 + draw);
        let plane: Vec<f32> = (0..w * h).map(|_| level + sigma * g.next()).collect();
        let color: Vec<f32> = (0..w * h * 3).map(|_| level + sigma * g.next()).collect();
        let mut mono: Vec<f32> = plane.iter().flat_map(|&v| [v; 3]).collect();
        denoise_picture(&mut mono, w, h, model, &options, true).unwrap();
        let mut out = color.clone();
        denoise_picture(&mut out, w, h, model, &options, false).unwrap();
        equal &= mono.chunks(3).all(|px| px[0] == px[1] && px[1] == px[2]);
        let (m, c) = (green(&mono), green(&out));
        shift[0] += (mean(&m) / mean(&plane) - 1.0) / DRAWS as f32;
        shift[1] += (mean(&c) / mean(&green(&color)) - 1.0) / DRAWS as f32;
        left[0] += spread(&m) / DRAWS as f32;
        left[1] += spread(&c) / DRAWS as f32;
    }
    (shift, left, equal)
}

/// A monochrome plane through each method, against a color frame
/// of the same noise model. A color channel's denoised value is
/// mostly its luma's, which averages three photosites' noise, so one
/// channel's best is about sqrt(3) of a color channel's residual
/// spread; the plane is held under 1.75 of it. It gives 1.36 to 1.37
/// through the wavelets, 1.61 through the means, and 1.69 through
/// the hybrid; three equal channels through the color path gave 1.95
/// and 2.07 on the last two. Its mean shift in the shadows: the
/// wavelets' within a color frame's (-0.025% against +0.116% at
/// 0.004); the means' and the hybrid's 1.43 and 1.34 times it, held
/// under 1.5 and 1.4, the unbiased inverse's bias growing with the
/// noise left, of which one channel keeps more. And the three
/// channels are equal.
#[test]
fn a_monochrome_plane_denoises_as_one_channel() {
    let model = NoiseModel {
        a: [2e-4; 3],
        b: [4e-6; 3],
    };
    for method in DenoiseMethod::ALL {
        for level in [0.004f32, 0.007, 0.011] {
            let (shift, left, equal) = plane_against_color(method, level, &model);
            let at = format!(
                "{method:?} at {level}: shift {:+.4}% against {:+.4}%, spread {:.3e} against {:.3e}",
                100.0 * shift[0],
                100.0 * shift[1],
                left[0],
                left[1]
            );
            assert!(equal, "{at}");
            assert!(left[0] < 1.75 * left[1], "{at}");
            assert!(left[0] < 0.35 * model.sigma(0, level), "{at}");
            let bound = match method {
                DenoiseMethod::Wavelets => 1.0,
                DenoiseMethod::Nlm => 1.5,
                DenoiseMethod::Hybrid => 1.4,
            };
            assert!(shift[0].abs() <= bound * shift[1].abs(), "{at}");
        }
    }
}

/// Left half flat, right half a mosaic of 12-pixel tiles at random
/// levels, so the wavelet bands carry signal the way a photograph's
/// do; a gentle gradient over everything.
fn noisy_scene(w: usize, h: usize, model: &NoiseModel, seed: u64) -> (Vec<f32>, Vec<f32>) {
    let mut tiles = Gauss(seed ^ 0xABCD);
    let levels: Vec<f32> = (0..(w / 12 + 1) * (h / 12 + 1))
        .map(|_| 0.1 + 0.4 * (tiles.uniform_public() as f32))
        .collect();
    let truth: Vec<f32> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let base = if x < w / 2 {
                0.12
            } else {
                levels[(y / 12) * (w / 12 + 1) + x / 12]
            };
            let v = base + 0.05 * y as f32 / h as f32;
            [v, v * 0.9, v * 0.8]
        })
        .collect();
    let mut g = Gauss(seed);
    let noisy: Vec<f32> = truth
        .iter()
        .enumerate()
        .map(|(i, &v)| (v + g.next() * model.sigma(i % 3, v)).max(0.0))
        .collect();
    (truth, noisy)
}

fn mse(a: &[f32], b: &[f32], w: usize, h: usize, x0: usize, x1: usize) -> f32 {
    let mut e = 0.0;
    let mut n = 0;
    for y in 8..h - 8 {
        for x in x0..x1 {
            for c in 0..3 {
                e += sq(a[(y * w + x) * 3 + c] - b[(y * w + x) * 3 + c]);
                n += 1;
            }
        }
    }
    e / n as f32
}

/// The panel's Strength from its lowest, 0.1, up past its default:
/// every step down leaves more noise in the flat half and moves
/// the textured half less, so the low end is a gentler denoise and
/// not a cliff; and 0.1 is finite and still does something.
#[test]
fn a_lower_strength_denoises_less() {
    let (w, h) = (192, 128);
    let model = NoiseModel {
        a: [6e-4; 3],
        b: [1e-5; 3],
    };
    let (truth, noisy) = noisy_scene(w, h, &model, 5);
    let at: Vec<(f32, f32, f32)> = [0.1f32, 0.25, 0.5, 1.0, 1.5]
        .into_iter()
        .map(|s| {
            let mut out = noisy.clone();
            let options = DenoiseOptions {
                strength: Strength::Fixed(s),
                ..DenoiseOptions::default()
            };
            denoise_profiled(&mut out, w, h, &model, &options).unwrap();
            assert!(out.iter().all(|v| v.is_finite()), "strength {s}");
            let left = mse(&out, &truth, w, h, 8, w / 2 - 8);
            let moved = mse(&out, &noisy, w, h, w / 2 + 8, w - 8);
            (s, left, moved)
        })
        .collect();
    let input = mse(&noisy, &truth, w, h, 8, w / 2 - 8);
    assert!(at[0].1 < input, "0.1 leaves the noise as it was: {at:?}");
    for pair in at.windows(2) {
        let ((s0, left0, moved0), (s1, left1, moved1)) = (pair[0], pair[1]);
        assert!(left1 < left0, "{s1} leaves no less than {s0}: {at:?}");
        assert!(moved1 > moved0, "{s1} moves no more than {s0}: {at:?}");
    }
}

#[test]
fn removes_the_noise_from_flat_areas_and_improves_the_rest() {
    let (w, h) = (192, 128);
    let model = NoiseModel {
        a: [6e-4; 3],
        b: [1e-5; 3],
    };
    let (truth, noisy) = noisy_scene(w, h, &model, 3);
    let mut out = noisy.clone();
    let stats = denoise_profiled(&mut out, w, h, &model, &DenoiseOptions::default()).unwrap();
    // The default is the hybrid: the means, then the wavelets.
    assert!(stats.scales >= 4, "{stats:?}");
    assert_eq!(stats.method, DenoiseMethod::Hybrid);
    assert!(stats.nlm.is_some_and(|n| n.patch_radius == 1), "{stats:?}");
    let flat_before = mse(&noisy, &truth, w, h, 8, w / 2 - 16);
    let flat_after = mse(&out, &truth, w, h, 8, w / 2 - 16);
    assert!(
        flat_after < 0.1 * flat_before,
        "flat {flat_before} -> {flat_after}"
    );
    let tiles_before = mse(&noisy, &truth, w, h, w / 2 + 8, w - 8);
    let tiles_after = mse(&out, &truth, w, h, w / 2 + 8, w - 8);
    assert!(
        tiles_after < tiles_before,
        "tiles {tiles_before} -> {tiles_after}"
    );
    // Flat areas keep their mean.
    let mean = |img: &[f32], x0: usize, x1: usize| {
        let mut s = 0.0;
        let mut n = 0;
        for y in 8..h - 8 {
            for x in x0..x1 {
                s += img[(y * w + x) * 3];
                n += 1;
            }
        }
        s / n as f32
    };
    let (mt, mo) = (mean(&truth, 8, w / 2 - 8), mean(&out, 8, w / 2 - 8));
    assert!((mo / mt - 1.0).abs() < 0.02, "mean {mt} -> {mo}");
    // Tile edges survive: across the boundary between two tiles that
    // differ a lot, most of the true difference is still there.
    let y = h / 2 + 6;
    let mut checked = 0;
    for tx in (w / 2 + 12..w - 12).step_by(12) {
        let want = truth[(y * w + tx) * 3] - truth[(y * w + tx - 1) * 3];
        if want.abs() < 0.15 {
            continue;
        }
        let got = out[(y * w + tx + 1) * 3] - out[(y * w + tx - 2) * 3];
        assert!(got / want > 0.6, "edge at {tx}: {got} of {want}");
        checked += 1;
    }
    assert!(checked >= 2, "the scene must have big edges to check");
}

/// The synthetic frame the golden test runs: the noisy scene, with
/// an edge strong enough to bring the blur's guard into play.
fn golden_frame() -> (usize, usize, NoiseModel, Vec<f32>) {
    let (w, h) = (203, 131);
    let model = NoiseModel {
        a: [2e-3, 1.5e-3, 2.5e-3],
        b: [1e-5, 2e-5, 1.5e-5],
    };
    let (_, mut noisy) = noisy_scene(w, h, &model, 11);
    // A bright bar across the middle: the guard's case.
    for y in h / 2 - 5..h / 2 + 5 {
        for x in 20..w - 20 {
            for c in 0..3 {
                noisy[(y * w + x) * 3 + c] += 0.6;
            }
        }
    }
    (w, h, model, noisy)
}

/// The values the wavelets and the hybrid gave on the golden frame
/// before the speed work on the chain, when the blur's guard was
/// `f32::exp2` and the chain ran per pixel over interleaved RGB.
/// The tolerance is 1e-5, under a 16-bit sample's own step; the
/// polynomial guard moves a 45 MP frame's worst sample by 4.2e-7.
#[test]
fn the_chain_holds_the_values_it_had_before_the_speed_work() {
    const WAVELETS: [f32; 24] = [
        1.17342725e-1,
        9.625273e-2,
        1.1002353e-1,
        1.2120184e-1,
        9.925471e-2,
        1.0319633e-1,
        4.7045967e-1,
        2.4791166e-1,
        1.378571e-1,
        3.8701472e-1,
        1.8551075e-1,
        1.1701198e-1,
        1.2624949e-1,
        1.0397324e-1,
        1.17351e-1,
        1.315554e-1,
        3.188896e-1,
        2.514307e-1,
        2.649147e-1,
        2.9115e-1,
        1.7451216e-1,
        1.3788058e-1,
        1.1207844e-1,
        1.20419584e-1,
    ];
    const WAVELETS_MEAN: f64 = 0.249_760_404;
    const HYBRID: [f32; 24] = [
        1.2006721e-1,
        9.753793e-2,
        1.1058618e-1,
        1.12879835e-1,
        1.00722715e-1,
        1.1340004e-1,
        4.9413782e-1,
        2.550038e-1,
        1.449193e-1,
        3.9810595e-1,
        2.0375985e-1,
        1.1476959e-1,
        1.3018292e-1,
        1.0514216e-1,
        1.19627886e-1,
        1.309233e-1,
        3.1801692e-1,
        2.4102746e-1,
        2.4581566e-1,
        2.892357e-1,
        1.7671259e-1,
        1.3548045e-1,
        1.1304262e-1,
        1.2111085e-1,
    ];
    const HYBRID_MEAN: f64 = 0.250_059_453;
    for (method, golden, golden_mean) in [
        (DenoiseMethod::Wavelets, WAVELETS, WAVELETS_MEAN),
        (DenoiseMethod::Hybrid, HYBRID, HYBRID_MEAN),
    ] {
        let (w, h, model, mut rgb) = golden_frame();
        let stats = denoise_profiled(
            &mut rgb,
            w,
            h,
            &model,
            &DenoiseOptions {
                method,
                ..DenoiseOptions::default()
            },
        )
        .unwrap();
        assert_eq!(stats.scales, 4, "{stats:?}");
        for (k, &want) in golden.iter().enumerate() {
            let got = rgb[(k * 1277) % (w * h * 3)];
            assert!(
                (got - want).abs() < 1e-5,
                "{method:?} sample {k}: {got} vs {want}"
            );
        }
        let mean = rgb.iter().map(|&v| v as f64).sum::<f64>() / rgb.len() as f64;
        assert!((mean - golden_mean).abs() < 1e-7, "{method:?} mean {mean}");
    }
}

/// A rendered picture brings no model: its noise, shared by the
/// channels, gamma-coded, and rounded to 8 bits as a JPEG's is, is
/// measured on it and mostly goes; a color below zero stays below
/// zero, and a clean picture is left to the bit.
#[test]
fn a_rendered_picture_is_denoised_by_its_own_noise() {
    let (w, h) = (256, 256);
    let clean: Vec<f32> = (0..w * h)
        .flat_map(|i| [0.05 + 0.5 * (i % w) as f32 / w as f32; 3])
        .collect();
    let mut g = Gauss(11);
    let mut noisy: Vec<f32> = clean
        .chunks(3)
        .flat_map(|px| {
            let shared = 0.03 * g.next();
            let v = px[0].powf(1.0 / 2.2) + shared;
            [((v * 255.0).round() / 255.0).max(0.0).powf(2.2); 3]
        })
        .collect();
    // A patch of blue out of the working space.
    for y in 100..108 {
        for x in 100..108 {
            noisy[(y * w + x) * 3] = -0.05;
        }
    }
    let options = DenoiseOptions {
        strength: Strength::Fixed(1.0),
        ..Default::default()
    };
    let mut out = noisy.clone();
    denoise_rendered(&mut out, w, h, &options).unwrap();
    let (before, after) = (
        mse(&noisy, &clean, w, h, 120, 250),
        mse(&out, &clean, w, h, 120, 250),
    );
    assert!(after < before / 4.0, "{before:e} to {after:e}");
    // The level holds, shadows too: the inverse corrects for the
    // noise a channel has, not for all the luma's.
    let shift = |x0: usize, x1: usize| {
        let (mut d, mut n) = (0.0f64, 0.0f64);
        for y in 120..250 {
            for x in x0..x1 {
                let i = (y * w + x) * 3;
                d += f64::from(out[i] - noisy[i]);
                n += f64::from(noisy[i]);
            }
        }
        d / n
    };
    for (x0, x1) in [(8, 40), (120, 160), (210, 248)] {
        let s = shift(x0, x1);
        assert!(s.abs() < 4e-3, "{x0}..{x1}: {s}");
    }
    let blue = out[(104 * w + 104) * 3];
    assert!((-0.06..0.0).contains(&blue), "{blue}");

    let mut same = clean.clone();
    denoise_rendered(&mut same, w, h, &options).unwrap();
    assert_eq!(same, clean);
}

#[test]
fn chroma_multiplier_shrinks_color_noise_harder() {
    let (w, h) = (192, 128);
    let model = NoiseModel {
        a: [6e-4; 3],
        b: [1e-5; 3],
    };
    // Tiles colored independently per channel on the right, so the
    // chrominance bands carry real signal there and get finite
    // thresholds; a flat neutral left half, which is recognized as
    // noise and cleared whatever the multiplier.
    let mut tiles = Gauss(0x5EED);
    let levels: Vec<[f32; 3]> = (0..(w / 12 + 1) * (h / 12 + 1))
        .map(|_| std::array::from_fn(|_| 0.1 + 0.4 * tiles.uniform_public() as f32))
        .collect();
    let truth: Vec<f32> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            if x < w / 2 {
                [0.12, 0.11, 0.1]
            } else {
                levels[(y / 12) * (w / 12 + 1) + x / 12]
            }
        })
        .collect();
    let mut g = Gauss(7);
    let noisy: Vec<f32> = truth
        .iter()
        .enumerate()
        .map(|(i, &v)| (v + g.next() * model.sigma(i % 3, v)).max(0.0))
        .collect();
    // Chrominance taken out of the tiles, relative to the input.
    let chroma_removed = |img: &[f32]| {
        let mut s = 0.0f64;
        let mut n = 0;
        for y in 8..h - 8 {
            for x in w / 2 + 8..w - 8 {
                let i = (y * w + x) * 3;
                let d: Vec<f64> = (0..3).map(|c| (img[i + c] - noisy[i + c]) as f64).collect();
                s += (d[0] - d[2]).powi(2) + (d[0] - 2.0 * d[1] + d[2]).powi(2);
                n += 1;
            }
        }
        s / n as f64
    };
    let run = |chroma: f32| {
        let mut out = noisy.clone();
        denoise_profiled(
            &mut out,
            w,
            h,
            &model,
            &DenoiseOptions {
                method: DenoiseMethod::Wavelets,
                strength: Strength::Fixed(STRENGTH_LOW),
                chroma,
                ..DenoiseOptions::default()
            },
        )
        .unwrap();
        (chroma_removed(&out), mse(&out, &truth, w, h, 8, w / 2 - 8))
    };
    let (removed_1, flat_1) = run(1.0);
    let (removed_3, flat_3) = run(3.0);
    assert!(
        removed_3 > 1.2 * removed_1,
        "removed {removed_1} -> {removed_3}"
    );
    // The flat half was already clear.
    assert!(flat_3 <= flat_1 * 1.01, "flat {flat_1} -> {flat_3}");
}

#[test]
fn auto_strength_follows_the_noise() {
    let model = |sigma: f32| NoiseModel {
        a: [0.0; 3],
        b: [sigma * sigma; 3],
    };
    assert_eq!(Strength::Auto.resolve(&model(0.005)), STRENGTH_LOW);
    assert_eq!(Strength::Auto.resolve(&model(SIGMA_LOW)), STRENGTH_LOW);
    let mid = Strength::Auto.resolve(&model((SIGMA_LOW + SIGMA_HIGH) / 2.0));
    assert!(
        (mid - (STRENGTH_LOW + STRENGTH_HIGH) / 2.0).abs() < 1e-5,
        "{mid}"
    );
    assert_eq!(Strength::Auto.resolve(&model(0.1)), STRENGTH_HIGH);
    assert_eq!(Strength::Fixed(0.7).resolve(&model(0.1)), 0.7);
    assert_eq!("auto".parse::<Strength>().unwrap(), Strength::Auto);
    assert_eq!("2.5".parse::<Strength>().unwrap(), Strength::Fixed(2.5));
    assert!("loud".parse::<Strength>().is_err());
}

#[test]
fn silent_model_and_zero_strength_leave_the_image_alone() {
    let (w, h) = (64, 48);
    let model = NoiseModel {
        a: [6e-4; 3],
        b: [1e-5; 3],
    };
    let (_, noisy) = noisy_scene(w, h, &model, 5);
    let mut out = noisy.clone();
    let stats = denoise_profiled(
        &mut out,
        w,
        h,
        &NoiseModel::default(),
        &DenoiseOptions::default(),
    )
    .unwrap();
    assert_eq!(stats.scales, 0);
    assert_eq!(out, noisy);
    let stats = denoise_profiled(
        &mut out,
        w,
        h,
        &model,
        &DenoiseOptions {
            method: DenoiseMethod::Wavelets,
            strength: Strength::Fixed(0.0),
            chroma: 1.0,
            ..DenoiseOptions::default()
        },
    )
    .unwrap();
    assert_eq!(stats.scales, 0);
    assert!(denoise_profiled(&mut out, w, h + 1, &model, &DenoiseOptions::default()).is_err());
}

/// A Poisson count of mean `mean` (Knuth's, in slices of 30).
fn poisson(g: &mut Gauss, mut mean: f64) -> f64 {
    let mut count = 0u64;
    while mean > 0.0 {
        let slice = mean.min(30.0);
        mean -= slice;
        let limit = (-slice).exp();
        let mut p = g.uniform_public();
        while p > limit {
            count += 1;
            p *= g.uniform_public();
        }
    }
    count as f64
}

/// The inverse for samples that kept `k` of the variance is
/// unbiased for them: the mean of `n` Poisson-Gaussian samples
/// keeps a share `1/n`, and the mean of its transform, which is
/// what an ideal denoiser estimates, comes back to the level within
/// a few tenths of a percent, the closed form's own error. The plain
/// inverse, correcting for all the noise, brings it back bright, the
/// more so the darker.
#[test]
fn the_inverse_for_a_kept_share_is_unbiased() {
    // A sigma of 0.05 at mid grey, read noise a tenth of it.
    let a = 0.05f64 * 0.05 / 0.18;
    let b = (0.005f64).powi(2);
    let mut g = Gauss(0x5DEE_CE66_D1CE_4E5B);
    for n in [2usize, 4] {
        let k = 1.0 / n as f32;
        let kept = Vst::demosaiced(a as f32, b as f32, k);
        let plain = Vst::new(a as f32, b as f32);
        for level in [0.02f64, 0.05, 0.18] {
            let draws = 400_000;
            let (mut sum_kept, mut sum_plain) = (0.0f64, 0.0f64);
            for _ in 0..draws {
                let mut z = 0.0;
                for _ in 0..n {
                    z += poisson(&mut g, level / a) * a + b.sqrt() * g.next() as f64;
                }
                let z = (z / n as f64) as f32;
                sum_kept += kept.forward(z) as f64;
                sum_plain += plain.forward(z) as f64;
            }
            let back = kept.inverse((sum_kept / draws as f64) as f32) as f64;
            let bright = plain.inverse((sum_plain / draws as f64) as f32) as f64;
            let off = back / level - 1.0;
            // The closed form's own error at a level of 0.02, 1.4
            // photons a sample, is half a percent.
            let within = if level < 0.03 { 0.008 } else { 0.003 };
            assert!(
                off.abs() < within,
                "n {n} level {level}: {:+.3}%",
                100.0 * off
            );
            if level < 0.1 {
                assert!(
                    bright / level - 1.0 > 0.02,
                    "n {n} level {level}: the plain inverse at {bright}"
                );
            }
        }
    }
}

/// At a kept share of 1 the transform is the plain one, to the bit.
#[test]
fn a_whole_share_is_the_plain_transform() {
    for (a, b) in [(3e-4, 5e-8), (1e-2, 1e-4), (0.0, 1e-4), (0.05, 0.0)] {
        let (one, plain) = (Vst::demosaiced(a, b, 1.0), Vst::new(a, b));
        for i in 0..=120 {
            let d = i as f32 / 10.0 - 1.0;
            assert_eq!(one.inverse(d).to_bits(), plain.inverse(d).to_bits());
            assert_eq!(one.forward(d).to_bits(), plain.forward(d).to_bits());
        }
        assert!((one.b() - b).abs() <= 1e-6 * (b + a * a), "a {a} b {b}");
    }
}

/// A bilinear demosaic keeps what its averages say: a red or blue
/// value is its own sample at a quarter of the sites, the mean of
/// two at half, of four at the last quarter, 9/16 in all; green is
/// its own at half and the mean of four at the rest, 5/8. Each
/// pattern's default keeps some and at most all of each: on Bayer
/// about 0.64, 0.49 and 0.65; on X-Trans, whose Markesteijn builds
/// red and blue from green and their differences, 0.98, 0.79, 0.97.
#[test]
fn the_kept_share_is_the_demosaics() {
    use crate::develop::{DemosaicMethod, dual::DualContrast};
    use crate::raw::{CfaColor, CfaPattern};
    let bayer = CfaPattern::new(
        2,
        2,
        vec![
            CfaColor::Red,
            CfaColor::Green,
            CfaColor::Green,
            CfaColor::Blue,
        ],
    )
    .unwrap();
    let [r, g, b] = kept_variance(&bayer, DemosaicMethod::Bilinear, DualContrast::Auto);
    for (got, want) in [(r, 9.0 / 16.0), (g, 5.0 / 8.0), (b, 9.0 / 16.0)] {
        assert!((got - want).abs() < 0.02, "bilinear: {got} for {want}");
    }
    // A dual demosaic held at a threshold of 0 runs its detail
    // demosaic everywhere, and keeps what that keeps, more than the
    // noise-led threshold's flat areas do; a threshold is nothing
    // to a method that is not dual.
    let amaze = kept_variance(&bayer, DemosaicMethod::Amaze, DualContrast::Auto);
    let held = kept_variance(&bayer, DemosaicMethod::AmazeVng4, DualContrast::Fixed(0.0));
    let led = kept_variance(&bayer, DemosaicMethod::AmazeVng4, DualContrast::Auto);
    for c in 0..3 {
        assert!((held[c] - amaze[c]).abs() < 0.01, "{held:?} for {amaze:?}");
    }
    assert!(held[1] > led[1] + 0.1, "{held:?} against {led:?}");
    assert_eq!(
        kept_variance(&bayer, DemosaicMethod::Amaze, DualContrast::Fixed(0.0)),
        amaze
    );
    for pattern in [bayer, CfaPattern::xtrans()] {
        let method = DemosaicMethod::default_for(&pattern);
        let kept = kept_variance(&pattern, method, DualContrast::Auto);
        assert!(
            kept.iter().all(|&k| k > 0.2 && k <= 1.0),
            "{}: {kept:?}",
            method.name()
        );
        // Measured once: the second answer is the first.
        assert_eq!(kept_variance(&pattern, method, DualContrast::Auto), kept);
    }
}

/// The level a flat noisy frame comes back at, through the default
/// demosaic and the hybrid, at a sigma of 0.05 at mid grey: with
/// the share the demosaic kept, the denoise moves a grey's mean by
/// at most a percent and a half of it; as if the demosaic kept all
/// the noise, it lifts it, 3% at a level of 0.05 and 10% at 0.01.
/// Measured against the demosaic's own mean, so the demosaic's
/// clamp below black is not counted.
#[test]
fn the_denoise_keeps_a_greys_level() {
    use crate::develop::{DemosaicMethod, demosaic_cfa_with, dual::DualContrast};
    use crate::raw::{CfaColor, CfaPattern};
    let bayer = CfaPattern::new(
        2,
        2,
        vec![
            CfaColor::Red,
            CfaColor::Green,
            CfaColor::Green,
            CfaColor::Blue,
        ],
    )
    .unwrap();
    let (w, h) = (192, 192);
    let a = 0.05f64 * 0.05 / 0.18;
    let read = 0.005f64;
    let model = NoiseModel {
        a: [a as f32; 3],
        b: [(read * read) as f32; 3],
    };
    let method = DemosaicMethod::AmazeVng4;
    let mean = |v: &[f32]| {
        let m = 16;
        let (mut s, mut n) = (0.0f64, 0.0f64);
        for y in m..h - m {
            for px in &v[(y * w + m) * 3..(y * w + w - m) * 3] {
                s += *px as f64;
                n += 1.0;
            }
        }
        s / n
    };
    // Each level, and the least the plain transform lifts it by.
    for (level, lifted) in [(0.01f64, 0.07), (0.05, 0.02)] {
        let mut g = Gauss(0x0123_4567_89AB_CDEF);
        let cfa: Vec<f32> = (0..w * h)
            .map(|_| (poisson(&mut g, level / a) * a + read * g.next() as f64) as f32)
            .collect();
        let (rgb, _) =
            demosaic_cfa_with(&cfa, w, h, &bayer, method, DualContrast::Noise(model)).unwrap();
        let before = mean(&rgb);
        let shift = |kept: [f32; 3]| {
            let mut out = rgb.clone();
            let options = DenoiseOptions::default().with_kept(kept);
            denoise_profiled(&mut out, w, h, &model, &options).unwrap();
            mean(&out) / before - 1.0
        };
        let kept = shift(kept_variance(&bayer, method, DualContrast::Auto));
        let whole = shift([1.0; 3]);
        assert!(
            kept.abs() < 0.015,
            "{level}: with the kept share {:+.2}%",
            100.0 * kept
        );
        assert!(
            whole > lifted,
            "{level}: as if all were kept {:+.2}%",
            100.0 * whole
        );
    }
}
