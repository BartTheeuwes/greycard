use super::*;

/// A grey picture with a vertical edge blurred by `sigma`.
fn blurred_edge(w: usize, h: usize, sigma: f32) -> WorkingImage {
    let mut image = WorkingImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            // A Gaussian-blurred step: the error function.
            let d = (x as f32 - w as f32 / 2.0 + 0.5) / (sigma * std::f32::consts::SQRT_2);
            let v = 0.1 + 0.4 * (1.0 + erf(d)) / 2.0;
            let i = (y * w + x) * 3;
            image.data[i] = v;
            image.data[i + 1] = v;
            image.data[i + 2] = v;
        }
    }
    image
}

fn erf(x: f32) -> f32 {
    // Abramowitz and Stegun 7.1.26.
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0
        - (((((1.0614054 * t - 1.453152) * t) + 1.4214137) * t - 0.28449674) * t + 0.2548296)
            * t
            * (-x * x).exp();
    if x >= 0.0 { y } else { -y }
}

/// The steepest step between neighbors along a row: sharper is
/// steeper.
fn slope(image: &WorkingImage, y: usize) -> f32 {
    let row: Vec<f32> = (0..image.width)
        .map(|x| image.data[(y * image.width + x) * 3 + 1])
        .collect();
    row.windows(2).map(|w| w[1] - w[0]).fold(0.0, f32::max)
}

/// Every width a kernel can have, a merge's too, against the plain
/// sum over the clamped taps, to the bit: 3, 5, 7, 9, and 13 taps
/// have loops of their own.
#[test]
fn the_blurs_add_every_widths_taps_in_order() {
    // The tiles of 32 and 128 with the narrowest border.
    for size in [42usize, 138] {
        let mut seed = 1u32;
        let src: Vec<f32> = (0..size * size)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1 << 24) as f32 - 0.1
            })
            .collect();
        for half in 1..=MOST_HALF {
            let mut k = kernel_of(half as f32 / 3.0, half);
            // Not symmetric, so a turned kernel shows.
            k[0] *= 1.5;
            let taps = k.len();
            let plain = |at: &dyn Fn(usize, usize, usize) -> usize| -> Vec<u32> {
                (0..size * size)
                    .map(|p| {
                        let sum = k.iter().enumerate().fold(0.0f32, |acc, (i, &kv)| {
                            acc + kv * src[at(p % size, p / size, i)]
                        });
                        sum.to_bits()
                    })
                    .collect()
            };
            let clamped = |v: usize, i: usize| (v + i).saturating_sub(half).min(size - 1);
            let bits = |out: &[f32]| out.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
            let mut out = vec![0f32; size * size];
            blur_rows(&src, &mut out, size, &k);
            let want = plain(&|x, y, i| y * size + clamped(x, i));
            assert!(bits(&out) == want, "rows, {taps} taps, size {size}");
            blur_columns(&src, &mut out, size, &k);
            let want = plain(&|x, y, i| clamped(y, i) * size + x);
            assert!(bits(&out) == want, "columns, {taps} taps, size {size}");
        }
    }
}

#[test]
fn the_mask_handed_back_is_the_one_the_sharpen_used() {
    let (w, h) = (96, 64);
    let mut image = blurred_edge(w, h, 1.0);
    let options = SharpenOptions {
        radius: Radius::Fixed(1.0),
        iterations: 20,
        contrast: Threshold::Fixed(0.02),
        stop_early: true,
        part: None,
        level_scale: 1.0,
        pixels_per_site: 1.0,
    };
    let (stats, mask) = sharpen_with_mask(&mut image, None, &options, None, 10.0);
    assert_eq!(mask.len(), w * h);
    assert!((mean(&mask) - stats.blend_mean).abs() < 1e-6);
    // Up at the edge, nothing on the flat far from it, and
    // between the two in the blur's soft border.
    let at = |x: usize| mask[(h / 2) * w + x];
    assert!(at(w / 2) > 0.9, "at the edge {}", at(w / 2));
    assert!(at(4) < 0.01, "on the flat {}", at(4));
    assert!(mask.iter().all(|&m| (0.0..=1.0).contains(&m)));
    // The same picture sharpened plainly is the same picture.
    let mut plain = blurred_edge(w, h, 1.0);
    let plain_stats = sharpen(&mut plain, &options, None, 10.0);
    assert_eq!(plain_stats, stats);
    assert_eq!(plain.data, image.data);
}

#[test]
fn a_blurred_edge_comes_back_sharper_and_the_flat_stays() {
    let (w, h) = (96, 64);
    let mut image = blurred_edge(w, h, 1.0);
    let before = slope(&image, h / 2);
    let flat_before = image.data[(10 * w + 4) * 3];
    let options = SharpenOptions {
        radius: Radius::Fixed(1.0),
        iterations: 20,
        contrast: Threshold::Fixed(0.02),
        stop_early: true,
        part: None,
        level_scale: 1.0,
        pixels_per_site: 1.0,
    };
    let stats = sharpen(&mut image, &options, None, 10.0);
    let after = slope(&image, h / 2);
    assert!(after > before * 1.4, "slope {before} -> {after}");
    // Far from the edge nothing moves, and a corner is no different
    // from the middle.
    assert!((image.data[(10 * w + 4) * 3] - flat_before).abs() < 1e-4);
    assert!((image.data[4 * 3] - flat_before).abs() < 1e-4);
    assert!(
        (slope(&image, 0) - after).abs() < 0.01,
        "the top row {}",
        slope(&image, 0)
    );
    assert!(
        stats.blend_mean > 0.0 && stats.blend_mean < 0.5,
        "{stats:?}"
    );
    assert_eq!(stats.clipped, 0.0);
    // Channel ratios hold about the pedestal's negative: the sharpen
    // is a gain there, and so, to within the pedestal over the
    // level, a gain on the channels themselves.
    let mut color = blurred_edge(w, h, 1.0);
    for px in color.data.chunks_mut(3) {
        px[0] *= 1.5;
        px[2] *= 0.5;
    }
    let before = color.data.clone();
    sharpen(&mut color, &options, None, 10.0);
    let k = BLACK_PEDESTAL;
    for (px, was) in color.data.chunks(3).zip(before.chunks(3)) {
        for c in [0, 2] {
            let now = (px[c] + k) / (px[1] + k);
            let then = (was[c] + k) / (was[1] + k);
            assert!((now - then).abs() < 1e-4, "{now} against {then}");
        }
        assert!((px[0] / px[1] - 1.5).abs() < 0.02 && (px[2] / px[1] - 0.5).abs() < 0.02);
    }
}

#[test]
fn noise_about_black_is_not_blown_up_into_dots() {
    // A high-ISO black after the camera matrix: every channel noise
    // about zero, the luminance negative at about half the pixels,
    // beside a blurred edge up to a mid grey. Sharpened everywhere
    // (a threshold of zero, which is where the automatic one lands
    // on a frame with no flat patch to read), with the editor's
    // other settings. Richardson–Lucy on that luminance, and the
    // division by it, made single pixels hundreds of times their
    // noise; the noise at black must stay noise.
    let (w, h) = (128, 96);
    let mut image = WorkingImage::new(w, h);
    let mut seed = 0x2545_F491_u32;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) - 0.5
    };
    for y in 0..h {
        for x in 0..w {
            let d = (x as f32 - 80.5) / (0.8 * std::f32::consts::SQRT_2);
            let level = 0.3 * (1.0 + erf(d)) / 2.0;
            let i = (y * w + x) * 3;
            for c in 0..3 {
                image.data[i + c] = level + 0.006 * rand();
            }
        }
    }
    let before = image;
    let negative = before
        .data
        .chunks(3)
        .filter(|px| LUMA[0] * px[0] + LUMA[1] * px[1] + LUMA[2] * px[2] < 0.0)
        .count();
    assert!(negative > w * h / 4, "{negative} pixels under black");
    // The edge's steepest step, summed down the rows: sharper is
    // steeper.
    let slope = |im: &WorkingImage| -> f32 {
        (0..h)
            .map(|y| {
                (70..90)
                    .map(|x| {
                        let i = (y * w + x) * 3;
                        let sum = |j: usize| im.data[j..j + 3].iter().sum::<f32>();
                        sum(i + 3) - sum(i)
                    })
                    .fold(0.0, f32::max)
            })
            .sum()
    };
    // With the early stop, the black's own noise sharpened under the
    // floor ends the iterations of the blocks it is in, the edge's
    // among them; without it the edge is sharpened in full.
    for (stop_early, sharper) in [(true, 1.05), (false, 1.3)] {
        let mut image = before.clone();
        let options = SharpenOptions {
            contrast: Threshold::Fixed(0.0),
            radius: Radius::Fixed(0.6),
            stop_early,
            ..Default::default()
        };
        sharpen(&mut image, &options, None, 10.0);
        // In the black, well clear of the edge, no channel moves by
        // more than the noise's own spread.
        let mut worst = 0f32;
        for y in 0..h {
            for x in 0..64 {
                let i = (y * w + x) * 3;
                for c in 0..3 {
                    worst = worst.max((image.data[i + c] - before.data[i + c]).abs());
                }
            }
        }
        assert!(
            worst < 0.006,
            "stopping early {stop_early}: a channel in the black moved by {worst}"
        );
        let (was, is) = (slope(&before), slope(&image));
        assert!(
            is > was * sharper,
            "stopping early {stop_early}: the edge's slope {was} -> {is}"
        );
    }
}

/// A frame at a twentieth of the pedestal over black, a mid grey
/// bar down its right side so there is an edge to sharpen, and in
/// the dark one pixel dipping to under black and one lit only in
/// red over a luminance under zero. The GPU's test of it
/// (`dark_block_with_a_dip` in `tests/sharpen.rs`) is this one.
fn dark_block_with_a_dip(w: usize, h: usize) -> WorkingImage {
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.chunks_mut(3).enumerate() {
        let (x, y) = (i % w, i / w);
        let v: [f32; 3] = if x >= w - 12 {
            [0.2; 3]
        } else if (x, y) == (30, 40) {
            [-0.003; 3]
        } else if (x, y) == (50, 20) {
            [0.05, -0.02, -0.02]
        } else {
            [0.00005; 3]
        };
        px.copy_from_slice(&v);
    }
    image
}

/// A dark flat block with one pixel dipping under black and one
/// lit in a single channel over a luminance under zero, where the
/// channels are scaled by the sharpened luminance over the pedestal
/// alone: every sample stays a number and moves less than a
/// hundredth of white, whether the blocks stop early or not.
#[test]
fn a_dark_block_with_a_dip_stays_finite_and_near() {
    let before = dark_block_with_a_dip(96, 80);
    for stop_early in [true, false] {
        let mut image = before.clone();
        let options = SharpenOptions {
            contrast: Threshold::Fixed(0.0),
            radius: Radius::Fixed(1.0),
            iterations: 30,
            stop_early,
            ..Default::default()
        };
        sharpen(&mut image, &options, None, 10.0);
        for (i, (v, was)) in image.data.iter().zip(&before.data).enumerate() {
            assert!(v.is_finite(), "stop early {stop_early}: sample {i} is {v}");
            // In the dark, clear of the edge, which is sharpened.
            if (i / 3) % 96 < 96 - 24 {
                assert!(
                    (v - was).abs() < 0.01,
                    "stop early {stop_early}: sample {i} {was} -> {v}"
                );
            }
        }
    }
}

/// The delta is the sharpen: put on the picture before it, it is
/// the sharpened picture; taken off the sharpened, it is the
/// picture before; and made without the sharpen it is the same.
#[test]
fn the_delta_is_the_sharpen_on_and_off() {
    let (w, h) = (96, 64);
    let before = blurred_edge(w, h, 1.0);
    let options = SharpenOptions {
        radius: Radius::Fixed(1.0),
        contrast: Threshold::Fixed(0.0),
        ..Default::default()
    };
    let mut sharpened = before.clone();
    let (stats, mask, delta) = sharpen_with_delta(&mut sharpened, None, &options, None, 10.0);
    let mut plain = before.clone();
    let (stats_plain, mask_plain) = sharpen_with_mask(&mut plain, None, &options, None, 10.0);
    assert_eq!((stats, &mask), (stats_plain, &mask_plain));
    assert_eq!(sharpened, plain, "the same sharpen");
    let (_, _, again) = sharpen_delta(&before, None, &options, None, 10.0);
    assert_eq!(again, delta);
    assert!(
        delta.iter().any(|d| d.abs() > 0.05),
        "the sharpen did something"
    );
    let (mut on, mut off) = (0f32, 0f32);
    for (i, &d) in delta.iter().enumerate() {
        let px = |im: &WorkingImage| [im.data[i * 3], im.data[i * 3 + 1], im.data[i * 3 + 2]];
        let a = apply_delta(px(&before), d, BLACK_PEDESTAL);
        let b = apply_delta(px(&sharpened), -d, BLACK_PEDESTAL);
        for c in 0..3 {
            on = on.max((a[c] - sharpened.data[i * 3 + c]).abs());
            off = off.max((b[c] - before.data[i * 3 + c]).abs());
        }
    }
    assert!(on < 1e-5 && off < 1e-5, "on {on}, off {off}");
}

#[test]
fn clipped_and_flat_areas_are_left_alone() {
    let (w, h) = (96, 64);
    let mut image = blurred_edge(w, h, 1.0);
    let before = image.data.clone();
    let options = SharpenOptions {
        radius: Radius::Fixed(1.0),
        contrast: Threshold::Fixed(0.02),
        ..Default::default()
    };
    let center = (h / 2 * w + w / 2) * 3;
    let moved = |image: &WorkingImage| {
        image
            .data
            .iter()
            .zip(&before)
            .filter(|(a, b)| (*a - *b).abs() > 1e-4)
            .count()
    };
    let mut free = blurred_edge(w, h, 1.0);
    sharpen(&mut free, &options, None, 10.0);
    let free_moved = moved(&free);
    let free_center = (free.data[center] - before[center]).abs();
    // Everything above the edge's foot counts as clipped: the edge
    // and two pixels around it are masked out, and the blur of the
    // mask lets only a little through.
    let stats = sharpen(&mut image, &options, None, 0.15);
    assert!(stats.clipped > 0.4, "{stats:?}");
    assert!(
        moved(&image) < free_moved,
        "{} vs {free_moved}",
        moved(&image)
    );
    let center_moved = (image.data[center] - before[center]).abs();
    assert!(
        center_moved < free_center * 0.2,
        "{center_moved} vs {free_center}"
    );
    // A high threshold leaves a gentle edge alone too.
    let mut image = blurred_edge(w, h, 1.0);
    let options = SharpenOptions {
        contrast: Threshold::Fixed(50.0),
        ..options
    };
    sharpen(&mut image, &options, None, 10.0);
    assert!(
        image
            .data
            .iter()
            .zip(&before)
            .all(|(a, b)| (a - b).abs() < 1e-3)
    );
}

/// The threshold's units are RawTherapee's: its panel's percentage
/// over a hundred, against a contrast taken on L* scaled to 32768
/// times `0.0625 / 327.68` (`buildBlendMask` in `rt_algo.cc`). So
/// our 0, 50, and 200 percent are its 0, 50, and 200, the same
/// blend at every contrast; at 0 both blend everything in full.
#[test]
fn the_threshold_is_rawtherapees_at_0_50_and_200_percent() {
    // RawTherapee's, in its units: L 0 to 32768 and the panel's
    // integer percentage.
    let rt_blend = |l: &[f32; 5], percent: f32| -> f32 {
        let t = percent / 100.0;
        if t == 0.0 {
            return 1.0;
        }
        let scale = 0.0625 / 327.68;
        let d1 = l[3] - l[1];
        let d2 = l[4] - l[0];
        let c = (d1 * d1 + d2 * d2).sqrt() * scale;
        let x = -16.0 + (16.0 / t) * c;
        0.5 * (1.0 + x / (1.0 + x * x).sqrt())
    };
    // A 5x5 patch, a ramp along x, flat along y: the contrast at
    // the center reads only the row.
    for slope in [0.0f32, 0.5, 2.0, 8.0, 15.0, 30.0, 60.0] {
        let row: [f32; 5] = std::array::from_fn(|x| 50.0 + slope * x as f32);
        let lstar: Vec<f32> = (0..25).map(|i| row[i % 5]).collect();
        let ours_c = contrast(&lstar, 5, 2, 2);
        let theirs = row.map(|v| v * 327.68);
        for percent in [50.0f32, 200.0] {
            let ours = blend_factor(ours_c, percent / 100.0);
            let rt = rt_blend(&theirs, percent);
            assert!(
                (ours - rt).abs() < 1e-5,
                "{slope} at {percent}%: {ours} vs {rt}"
            );
        }
        assert_eq!(rt_blend(&theirs, 0.0), 1.0);
    }
    // Half at the threshold, on both: a contrast of 0.5 at 50
    // percent, of 2 at 200.
    assert!((blend_factor(0.5, 0.5) - 0.5).abs() < 1e-6);
    assert!((blend_factor(2.0, 2.0) - 0.5).abs() < 1e-6);
    // Zero blends every unclipped pixel in full, as RawTherapee's.
    let lstar: Vec<f32> = (0..100).map(|i| (i % 7) as f32 * 9.0).collect();
    let clip = vec![1f32; 100];
    assert!(
        blend_mask(&lstar, &clip, 10, 10, 0.0)
            .iter()
            .all(|&b| b == 1.0)
    );
}

/// A blurred picture with detail in every tile, and a flat corner
/// the blend leaves alone.
fn textured(w: usize, h: usize, sigma: f32) -> (Vec<f32>, Vec<f32>) {
    let mut luminance = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let bars = if (x / 7 + y / 5) % 2 == 0 { 0.55 } else { 0.08 };
            let spot = if (x * x + y * y) % 97 < 11 { 0.3 } else { 0.0 };
            luminance[y * w + x] = bars + spot;
        }
    }
    super::super::dual::gaussian_blur(&mut luminance, w, h, sigma);
    let mut blend = vec![1f32; w * h];
    for y in 0..h {
        for x in 0..w {
            if x >= w - 40 && y >= h - 40 {
                blend[y * w + x] = 0.0;
            } else if x > w / 2 {
                blend[y * w + x] = 0.6;
            }
        }
    }
    (luminance, blend)
}

#[test]
fn the_tile_is_not_what_the_answer_rests_on() {
    // A tile carries a border of context it throws away, so where
    // that border runs out the answer depends on the tiling. A tile
    // wider than the picture has no seam but the picture's own edge,
    // and is the answer the others are trying to be.
    let (w, h) = (208, 176);
    let (luminance, blend) = textured(w, h, 1.0);
    let options = SharpenOptions {
        radius: Radius::Fixed(1.0),
        iterations: 20,
        contrast: Threshold::Fixed(0.02),
        stop_early: true,
        part: None,
        level_scale: 1.0,
        pixels_per_site: 1.0,
    };
    let k = kernel(1.0);
    let whole = deconvolve_in_tiles(&luminance, &blend, w, h, &k, &options, 256);
    let old = deconvolve_in_tiles(&luminance, &blend, w, h, &k, &options, 32);
    let new = deconvolve_in_tiles(&luminance, &blend, w, h, &k, &options, TILE);
    let off = |a: &[f32], b: &[f32], i: usize| (a[i] - b[i]).abs() / a[i].abs().max(1e-3);
    let mut apart = 0f32;
    let (mut was, mut is) = (0f64, 0f64);
    let (mut was_worst, mut is_worst) = (0f32, 0f32);
    for i in 0..w * h {
        apart = apart.max(off(&old, &new, i));
        was += off(&whole, &old, i) as f64;
        is += off(&whole, &new, i) as f64;
        was_worst = was_worst.max(off(&whole, &old, i));
        is_worst = is_worst.max(off(&whole, &new, i));
    }
    // The two tilings are the same picture: nowhere a part in a
    // hundred apart, on a bar pattern harsher than any photograph.
    assert!(apart < 1e-2, "the two tilings are {apart} apart");
    // And the wider tile is the nearer of the two to the untiled
    // answer, in the mean by several times and at its worst too.
    assert!(
        is < was * 0.25,
        "against no tiling at all: was {was}, is {is}"
    );
    assert!(
        is_worst < was_worst,
        "at its worst: was {was_worst}, is {is_worst}"
    );
    // A tall picture is worked in the widest tile; a short one,
    // which would leave a machine idle a row of tiles at a time,
    // narrows down to the old tile.
    assert_eq!(tile_for(8192), 128);
    assert_eq!(tile_for(4000), 128);
    assert_eq!(tile_for(1365), 32);
    assert_eq!(tile_for(40), 32);
    // The flat corner the blend excludes is untouched by any of them.
    for y in h - 40..h {
        for x in w - 40..w {
            assert_eq!(new[y * w + x], luminance[y * w + x]);
            assert_eq!(old[y * w + x], luminance[y * w + x]);
        }
    }
}

#[test]
fn the_automatic_threshold_sits_above_the_noise() {
    // Flat grey with noise: the threshold lands above the noise's
    // contrast, so that almost none of it is sharpened.
    let (w, h) = (256, 192);
    let mut image = WorkingImage::new(w, h);
    let mut seed = 0x9E3779B9u32;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) - 0.5
    };
    // Two percent of noise at mid grey, about a modern sensor at a
    // low ISO.
    for px in image.data.chunks_mut(3) {
        let v = 0.18 + 0.014 * rand();
        px.copy_from_slice(&[v, v, v]);
    }
    let stats = sharpen(&mut image, &SharpenOptions::default(), None, 10.0);
    assert!(stats.threshold > 0.0, "{stats:?}");
    assert!(stats.blend_mean < 0.05, "{stats:?}");
}

/// A noisy flat field, the grain of a high ISO, with a block of
/// bars blurred as a lens blurs them: the flattest patch for the
/// threshold, and detail for the sharpen.
fn noisy_with_detail(w: usize, h: usize) -> WorkingImage {
    let mut seed = 0x1234_5678_u32;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) - 0.5
    };
    let mut lum = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let bars = x < w / 3 && ((x / 4) + (y / 6)) % 2 == 0;
            lum[y * w + x] = if bars { 0.45 } else { 0.18 };
        }
    }
    super::super::dual::gaussian_blur(&mut lum, w, h, 1.0);
    let mut image = WorkingImage::new(w, h);
    for (px, l) in image.data.chunks_mut(3).zip(&lum) {
        let v = l + 0.012 * rand();
        px.copy_from_slice(&[v * 1.1, v, v * 0.9]);
    }
    image
}

/// Texture lifts the flattest patch's grain, which moved the
/// automatic threshold (to zero, at a high ISO: everything
/// sharpened) and the blend with it. Read off the picture before
/// it, neither moves with Texture, and the bars are still
/// sharpened where they were.
#[test]
fn texture_does_not_move_what_the_sharpen_calls_flat() {
    use super::super::local_contrast::{LocalContrastOptions, local_contrast};
    let (w, h) = (320, 240);
    let before = noisy_with_detail(w, h);
    let options = SharpenOptions::default();
    let (base, base_mask) = sharpen_with_mask(&mut before.clone(), None, &options, None, 10.0);
    assert!(base.threshold > 0.0, "a flat patch to read: {base:?}");
    assert!(base.blend_mean < 0.6, "the flat left alone: {base:?}");
    let mut moved = false;
    for texture in [0.5f32, 1.0, -1.0] {
        let mut textured = before.clone();
        let lc = LocalContrastOptions {
            texture,
            ..Default::default()
        };
        local_contrast(&mut textured, &lc, 10.0);
        let unguided = sharpen_with_mask(&mut textured.clone(), None, &options, None, 10.0).0;
        moved |= unguided.threshold != base.threshold;
        let (guided, mask) = sharpen_with_mask(&mut textured, Some(&before), &options, None, 10.0);
        assert_eq!(guided.threshold, base.threshold, "Texture {texture}");
        assert_eq!(guided.blend_mean, base.blend_mean, "Texture {texture}");
        assert_eq!(mask, base_mask, "Texture {texture}");
        // The bars are sharpened, the flat is not.
        let at = |x: usize, y: usize| mask[y * w + x];
        assert!(at(w / 6, h / 2) > 0.5, "the bars, Texture {texture}");
        assert!(at(3 * w / 4, h / 2) < 0.1, "the flat, Texture {texture}");
    }
    assert!(moved, "the picture after Texture moves the threshold");
    // A fixed threshold is the slider's and stays it; the blend
    // reads the guide.
    let fixed = SharpenOptions {
        contrast: Threshold::Fixed(0.3),
        ..options
    };
    let mut textured = before.clone();
    let lc = LocalContrastOptions {
        texture: 1.0,
        ..Default::default()
    };
    local_contrast(&mut textured, &lc, 10.0);
    let (plain, plain_mask) = sharpen_with_mask(&mut before.clone(), None, &fixed, None, 10.0);
    let (guided, mask) = sharpen_with_mask(&mut textured, Some(&before), &fixed, None, 10.0);
    assert_eq!((guided.threshold, plain.threshold), (0.3, 0.3));
    assert_eq!(mask, plain_mask);
}

/// A guide that is the picture is no guide: the same sharpen, to
/// the bit, mask, delta, and stats.
#[test]
fn the_picture_as_its_own_guide_is_the_unguided_sharpen() {
    let before = noisy_with_detail(200, 150);
    let options = SharpenOptions::default();
    let (mut a, mut b) = (before.clone(), before.clone());
    let plain = sharpen_with_delta(&mut a, None, &options, Some(0.8), 10.0);
    let guided = sharpen_with_delta(&mut b, Some(&before), &options, Some(0.8), 10.0);
    assert_eq!(plain, guided);
    assert_eq!(a, b);
}

/// On a frame of one pixel a photosite the point spread is what it
/// was before a fixed radius was in the sensor's pixels, to the
/// bit. On a merge a fixed radius is held to the range in the
/// sensor's pixels, so the panel's widest reaches past
/// [`MAX_RADIUS`] of the picture's; Auto is measured in the
/// picture's pixels and takes none of the scale.
#[test]
fn a_fixed_radius_is_in_the_sensors_pixels() {
    for i in 0..=60 {
        let r = i as f32 * 0.05;
        let fixed = SharpenOptions {
            radius: Radius::Fixed(r),
            ..Default::default()
        };
        let was = r.clamp(MIN_RADIUS, MAX_RADIUS);
        assert_eq!(fixed.sigma(None).to_bits(), was.to_bits(), "{r}");
        assert_eq!(fixed.at_pixels_per_site(1.0), fixed);
        let auto = SharpenOptions::default();
        assert_eq!(auto.sigma(Some(r)).to_bits(), was.to_bits(), "{r}");
        assert_eq!(auto.at_pixels_per_site(1.574).sigma(Some(r)), was);
    }
    assert_eq!(SharpenOptions::default().sigma(None), DEFAULT_RADIUS);
    let merge = |r: f32| {
        SharpenOptions {
            radius: Radius::Fixed(r),
            ..Default::default()
        }
        .at_pixels_per_site(1.574)
    };
    assert_eq!(merge(1.0).sigma(None), 1.574);
    assert_eq!(merge(MAX_RADIUS).sigma(None), MAX_RADIUS * 1.574);
    assert_eq!(merge(9.0).sigma(None), MAX_RADIUS * 1.574);
    assert_eq!(merge(0.1).sigma(None), MIN_RADIUS);
    // What the pass ran at is what it reports.
    let mut image = WorkingImage::new(48, 48);
    for (i, v) in image.data.iter_mut().enumerate() {
        *v = if (i / 3 / 6) % 2 == 0 { 0.6 } else { 0.1 };
    }
    let stats = sharpen(&mut image, &merge(MAX_RADIUS), None, 2.0);
    assert_eq!(stats.radius, MAX_RADIUS * 1.574);
}

/// A merge's kernel is truncated as many sigmas out as its single
/// frame's at the same radius: its last tap's weight over its
/// center's is the single frame's on a tripod's merge (2, where
/// the half-width doubles exactly), and on a hand-held one (1.574,
/// where it is rounded up) no larger, and no smaller than one tap
/// further out would give. On a frame of one pixel a photosite, and
/// for Auto, the kernel is the plain one, to the bit, wherever the
/// cap truncates it.
#[test]
fn a_merges_kernel_reaches_as_far_as_its_single_frames() {
    let fixed = |r: f32| SharpenOptions {
        radius: Radius::Fixed(r),
        ..Default::default()
    };
    let edge = |k: &[f32]| k[0] / k[k.len() / 2];
    for i in 0..=32 {
        let r = MIN_RADIUS + (MAX_RADIUS - MIN_RADIUS) * i as f32 / 32.0;
        let single = fixed(r).kernel(None);
        assert_eq!(single, kernel(r.clamp(MIN_RADIUS, MAX_RADIUS)), "{r}");
        assert_eq!(fixed(r).at_pixels_per_site(1.0).kernel(None), single);
        assert_eq!(
            SharpenOptions::default()
                .at_pixels_per_site(1.574)
                .kernel(Some(r)),
            kernel(r),
        );
        let tripod = fixed(r).at_pixels_per_site(2.0).kernel(None);
        assert_eq!(tripod.len() / 2, 2 * (single.len() / 2), "{r}");
        assert!(
            (edge(&tripod) - edge(&single)).abs() <= 1e-5 * edge(&single).max(1e-3),
            "{r}: {} against {}",
            edge(&tripod),
            edge(&single)
        );
        let s = 1.574f32;
        let hand = fixed(r).at_pixels_per_site(s).kernel(None);
        let half = (hand.len() / 2) as f32;
        assert_eq!(half, ((single.len() / 2) as f32 * s).ceil(), "{r}");
        let sigma = r * s;
        let one_more = (-((half + 1.0) * (half + 1.0)) / (2.0 * sigma * sigma)).exp();
        assert!(edge(&hand) <= edge(&single) * (1.0 + 1e-5), "{r}");
        assert!(edge(&hand) >= one_more, "{r}");
    }
    assert_eq!(
        fixed(MAX_RADIUS).at_pixels_per_site(2.0).kernel(None).len(),
        2 * MOST_HALF + 1
    );
    assert_eq!(border_for(HALF_CAP, 10), 8);
    assert_eq!(border_for(10, 10), 14);
    assert_eq!(border_for(MOST_HALF, 10), MOST_BORDER);
}

#[test]
fn the_radius_follows_the_edge_and_ignores_a_spike() {
    // A Bayer mosaic of a vertical edge under a Gaussian: the ratio
    // across the sharpest diagonal green pair falls as the blur
    // widens, so the radius rises with it. A hot photosite, or a
    // clipped one, does not take part.
    let (w, h) = (48, 32);
    let pattern = CfaPattern::rggb();
    let mosaic = |sigma: f32| -> Vec<f32> {
        let mut samples = vec![0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let d = (x as f32 - 23.5) / (sigma * std::f32::consts::SQRT_2);
                samples[y * w + x] = 0.05 + 0.45 * (1.0 + erf(d)) / 2.0;
            }
        }
        samples
    };
    let radius = |samples: &[f32]| measure_radius(samples, w, h, &pattern, 0.015, 0.99);
    let r: Vec<f32> = [0.5f32, 0.8, 1.2]
        .iter()
        .map(|&sigma| radius(&mosaic(sigma)).unwrap())
        .collect();
    assert!(r[0] < r[1] && r[1] < r[2], "{r:?}");
    assert!(r[0] > 0.3 && r[2] < 3.0, "{r:?}");
    // A spike far from the edge: ignored.
    let mut spiked = mosaic(0.8);
    spiked[10 * w + 7] = 0.9; // a green in RGGB, on the dark side
    assert_eq!(pattern.color_at(10, 7), CfaColor::Green);
    assert_eq!(radius(&spiked), Some(r[1]));
    // A clipped edge: its sharp part is skipped, and only the soft
    // foot is left to read, which says wider.
    let mut clipped = mosaic(0.8);
    for v in clipped.iter_mut() {
        if *v > 0.3 {
            *v = 1.0;
        }
    }
    assert!(radius(&clipped).unwrap() > r[1] * 1.5);
    // Flat: nothing to measure at all.
    assert_eq!(radius(&vec![0.2; w * h]), None);
}

/// A scene of a blurred edge at an angle, a blurred disc, and
/// grain, as a function of the site: what the mosaic tests read.
fn scene(w: usize, h: usize, sigma: f32, seed: u32) -> Vec<f32> {
    let mut s = seed;
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let grain = (s as f32 / u32::MAX as f32 - 0.5) * 0.004;
            let (fx, fy) = (x as f32, y as f32);
            let k = 1.0 / (sigma * std::f32::consts::SQRT_2);
            let edge = (1.0 + erf((fx - 0.3 * fy - w as f32 / 3.0) * k)) / 2.0;
            let r = ((fx - 0.7 * w as f32).powi(2) + (fy - h as f32 / 2.0).powi(2)).sqrt();
            let disc = (1.0 + erf((h as f32 / 4.0 - r) * k)) / 2.0;
            out[y * w + x] = 0.04 + 0.3 * edge + 0.4 * disc + grain;
        }
    }
    out
}

/// A vertical edge blurred by `sigma`, sampled at the sites.
fn edge_mosaic(w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let d = (x as f32 - 23.5) / (sigma * std::f32::consts::SQRT_2);
            out[y * w + x] = 0.05 + 0.45 * (1.0 + erf(d)) / 2.0;
        }
    }
    out
}

#[test]
fn the_bayer_radius_is_as_it_was() {
    // Pinned to the bit on master before the X-Trans measurement
    // came in: a Bayer frame's radius, and so its sharpen, is
    // unchanged.
    let (w, h) = (96, 64);
    let got: Vec<u32> = [
        (CfaPattern::rggb(), 0.6f32, 1u32),
        (CfaPattern::rggb(), 1.1, 2),
        (CfaPattern::rggb().shifted(1, 1), 0.8, 3),
    ]
    .iter()
    .map(|(p, sigma, seed)| {
        measure_radius(&scene(w, h, *sigma, *seed), w, h, p, 0.015, 0.99)
            .unwrap()
            .to_bits()
    })
    .collect();
    assert_eq!(got, [1_062_073_877, 1_065_451_770, 1_063_529_675]);
}

#[test]
fn the_xtrans_radius_reads_an_edge_at_every_phase() {
    // A vertical edge: every column step has a diagonal green pair
    // across it at every phase of the 6x6, as on Bayer, so the
    // sharpest pair is the edge's own sharpest step and the radius
    // is the estimator's answer for that step, whatever the phase.
    let (w, h) = (48, 36);
    let base = CfaPattern::xtrans();
    let mut previous = 0.0;
    for sigma in [0.5f32, 0.8, 1.2] {
        let m = edge_mosaic(w, h, sigma);
        // The answer from the profile itself, every step taken.
        let best = (5..w - 5)
            .map(|x| {
                let (a, b) = (m[x], m[x + 1]);
                a.max(b) / a.min(b)
            })
            .fold(1.0f32, f32::max);
        let expected = (1.0 / best.ln()).sqrt();
        let bayer = measure_radius(&m, w, h, &CfaPattern::rggb(), 0.015, 0.99).unwrap();
        assert!((bayer - expected).abs() < 1e-6, "{bayer} {expected}");
        for dy in 0..6 {
            for dx in 0..6 {
                let p = base.shifted(dy, dx);
                let r = measure_radius(&m, w, h, &p, 0.015, 0.99).unwrap();
                assert!(
                    (r - expected).abs() < 1e-6,
                    "sigma {sigma} phase ({dy}, {dx}): {r} against {expected}"
                );
            }
        }
        assert!(expected > previous, "the radius rises with the blur");
        previous = expected;
    }
}

#[test]
fn the_xtrans_radius_agrees_with_bayer_on_one_scene() {
    // One scene mosaicked both ways: the two read the same blur,
    // within the few percent that which pairs each samples allows.
    let (w, h) = (120, 96);
    for (sigma, seed) in [(0.55f32, 7u32), (0.8, 8), (1.2, 9)] {
        let s = scene(w, h, sigma, seed);
        let bayer = measure_radius(&s, w, h, &CfaPattern::rggb(), 0.015, 0.99).unwrap();
        for (dy, dx) in [(0, 0), (2, 2), (3, 5)] {
            let p = CfaPattern::xtrans().shifted(dy, dx);
            let xt = measure_radius(&s, w, h, &p, 0.015, 0.99).unwrap();
            assert!(
                (xt / bayer - 1.0).abs() < 0.05,
                "sigma {sigma}: X-Trans {xt} against Bayer {bayer}"
            );
            // Deterministic: the same answer a second time.
            assert_eq!(
                measure_radius(&s, w, h, &p, 0.015, 0.99).map(f32::to_bits),
                Some(xt.to_bits())
            );
        }
    }
}

#[test]
fn a_red_or_blue_over_greens_clip_does_not_stop_the_measurement() {
    // White-balanced samples: red at gain 2 and blue at 1.5 sit
    // above green's clip where they are not clipped. An edge in
    // the greens, the red and blue saturated in color but under
    // their own clip: both mosaics read the edge as if grey.
    let (w, h) = (48, 36);
    let grey = edge_mosaic(w, h, 0.8);
    let upper = 0.98; // green's gain 1 times the clip fraction
    for p in [
        CfaPattern::rggb(),
        CfaPattern::xtrans(),
        CfaPattern::xtrans().shifted(2, 3),
    ] {
        let colored: Vec<f32> = (0..w * h)
            .map(|i| match p.color_at(i / w, i % w) {
                CfaColor::Red => 1.2,
                CfaColor::Blue => 1.1,
                _ => grey[i],
            })
            .collect();
        assert_eq!(
            measure_radius(&colored, w, h, &p, 0.015, upper),
            measure_radius(&grey, w, h, &p, 0.015, upper),
            "{p}"
        );
    }
}

#[test]
fn the_xtrans_radius_falls_back_on_flat_clipped_or_spiked_frames() {
    let (w, h) = (48, 36);
    let p = CfaPattern::xtrans();
    // Flat: nothing to measure; the caller takes DEFAULT_RADIUS.
    assert_eq!(
        measure_radius(&vec![0.2; w * h], w, h, &p, 0.015, 0.99),
        None
    );
    // Too dark to trust.
    assert_eq!(
        measure_radius(
            &edge_mosaic(w, h, 0.8)
                .iter()
                .map(|v| v * 0.02)
                .collect::<Vec<_>>(),
            w,
            h,
            &p,
            0.015,
            0.99
        ),
        None
    );
    // Clipped wherever it is bright: the sharp step is skipped and
    // only the soft foot is read, which says wider.
    let sharp = measure_radius(&edge_mosaic(w, h, 0.8), w, h, &p, 0.015, 0.99).unwrap();
    let clipped: Vec<f32> = edge_mosaic(w, h, 0.8)
        .iter()
        .map(|&v| if v > 0.3 { 1.0 } else { v })
        .collect();
    assert!(measure_radius(&clipped, w, h, &p, 0.015, 0.99).unwrap() > sharp * 1.5);
    // All clipped: none.
    assert_eq!(
        measure_radius(&vec![1.0; w * h], w, h, &p, 0.015, 0.99),
        None
    );
    // A hot green site on the flat side: ignored.
    let mut spiked = edge_mosaic(w, h, 0.8);
    let y = 10;
    let x = (6..12)
        .find(|&x| p.color_at(y, x) == CfaColor::Green)
        .unwrap();
    spiked[y * w + x] = 0.9;
    assert_eq!(measure_radius(&spiked, w, h, &p, 0.015, 0.99), Some(sharp));
}

/// A picture with detail and grain in every tile, flat enough in
/// a corner for the automatic threshold to read.
fn busy(w: usize, h: usize) -> WorkingImage {
    let mut image = WorkingImage::new(w, h);
    let mut seed = 0x9E37_79B9_u32;
    for y in 0..h {
        for x in 0..w {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let grain = (seed as f32 / u32::MAX as f32 - 0.5) * 0.01;
            let (fx, fy) = (x as f32, y as f32);
            let detail = if x < w / 5 && y < h / 5 {
                0.0
            } else {
                0.15 * (fx * 0.9).sin() * (fy * 0.7).cos()
                    + if (x / 9 + y / 7) % 2 == 0 { 0.1 } else { -0.1 }
            };
            let v = 0.3 + detail + grain;
            let i = (y * w + x) * 3;
            image.data[i] = v * 1.1;
            image.data[i + 1] = v;
            image.data[i + 2] = v * 0.8;
        }
    }
    image
}
/// A scene from deep shadow to highlight: steps of a stop and a
/// half, 80 pixels wide, with a grain on them, crossed by bands of blurred bars, so the
/// automatic threshold has flat patches to read and the blend has
/// edges at every level.
fn ramp_scene(w: usize, h: usize) -> WorkingImage {
    let mut seed = 0x9E37_79B9_u32;
    let mut grain = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) - 0.5
    };
    let mut lum: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if y % 96 < 24 && (x / 5) % 2 == 0 {
                0.35
            } else {
                1.0
            }
        })
        .collect();
    // Bars blurred across, by a small box.
    let sharp = lum.clone();
    for y in 0..h {
        for x in 1..w - 1 {
            lum[y * w + x] =
                (sharp[y * w + x - 1] + 2.0 * sharp[y * w + x] + sharp[y * w + x + 1]) / 4.0;
        }
    }
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.chunks_mut(3).enumerate() {
        let level = 0.002 * (1.5 * ((i % w) / 80) as f32).exp2();
        for (c, v) in px.iter_mut().enumerate() {
            let tint = [1.1, 1.0, 0.8][c];
            *v = level * lum[i] * tint * (1.0 + 0.1 * grain());
        }
    }
    image
}

/// A part's tiles are the whole picture's sharpen of them, to the
/// bit, and every other pixel is left as it was; the stats are the
/// whole picture's; and a part over every tile is the whole
/// picture's sharpen everywhere.
#[test]
fn a_part_sharpens_its_tiles_as_the_whole_picture_does() {
    let (w, h) = (300, 200);
    let image = busy(w, h);
    let tile = tile_for(h);
    assert_eq!(tile, 32);
    let whole = SharpenOptions::default();
    let mut full = image.clone();
    let (full_stats, full_mask) = sharpen_with_mask(&mut full, None, &whole, Some(0.8), 2.0);
    let part = Part {
        x0: 70,
        y0: 40,
        x1: 150,
        y1: 90,
    };
    let (cols, bands) = part.tiles(w, h, tile);
    assert_eq!((cols.clone(), bands.clone()), (2..5, 1..3));
    let mut partial = image.clone();
    let options = SharpenOptions {
        part: Some(part),
        ..whole
    };
    let (stats, mask) = sharpen_with_mask(&mut partial, None, &options, Some(0.8), 2.0);
    assert_eq!(stats, full_stats);
    assert_eq!(mask, full_mask);
    let k = BLACK_PEDESTAL;
    let (mut inside, mut moved) = (0, 0);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            let touched = cols.contains(&(x / tile)) && bands.contains(&(y / tile));
            for c in 0..3 {
                let (got, was) = (partial.data[i + c], image.data[i + c]);
                if touched {
                    assert_eq!(got.to_bits(), full.data[i + c].to_bits(), "{x},{y}");
                    inside += 1;
                } else {
                    assert_eq!(got, (was + k) - k, "{x},{y}");
                }
                moved += usize::from(touched && full.data[i + c] != was);
            }
        }
    }
    assert_eq!(inside, 3 * 32 * 2 * 32 * 3);
    assert!(moved > inside / 2, "the part's tiles were sharpened");
    // Over every tile: the whole picture's sharpen.
    let all = SharpenOptions {
        part: Some(Part {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        }),
        ..whole
    };
    assert!(all.part.unwrap().covers(w, h, tile));
    assert!(!part.covers(w, h, tile));
    let mut every = image.clone();
    sharpen_with_mask(&mut every, None, &all, Some(0.8), 2.0);
    assert_eq!(every.data, full.data);
    // Off the picture, or of no area: nothing deconvolved.
    for off in [
        Part {
            x0: w,
            y0: 0,
            x1: w + 10,
            y1: h,
        },
        Part {
            x0: 10,
            y0: 10,
            x1: 10,
            y1: 50,
        },
    ] {
        assert_eq!(off.tiles(w, h, tile), (0..0, 0..0));
    }
}

/// The iterations a view needs: all of them at 1:1 and above and
/// for no zoom at all; below it, fewer the further out, never
/// under the floor, and more for a wider point spread.
#[test]
fn a_view_further_out_needs_fewer_iterations() {
    // Twenty, where the model was measured: at the default's ten a
    // view needs all of them from about 0.4 in.
    let n = 20;
    for zoom in [1.0, 2.0, 0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(iterations_seen_at(zoom, 0.74, n), n, "{zoom}");
    }
    let at = |zoom: f32| iterations_seen_at(zoom, 0.74, n);
    assert_eq!(
        [0.1, 0.2, 0.3, 0.4, 0.5, 0.7].map(at),
        [8, 8, 8, 11, 19, 20]
    );
    let mut last = 0;
    for i in 1..100 {
        let k = at(i as f32 / 100.0);
        assert!(k >= last && (SEEN_FLOOR..=n).contains(&k), "{i}: {k}");
        last = k;
    }
    assert!(iterations_seen_at(0.2, 1.5, n) > at(0.2));
    // Never more than the edit asks for.
    assert_eq!(iterations_seen_at(0.4, 0.74, 8), 8);
    assert_eq!(iterations_seen_at(0.2, 0.74, 3), 3);
    let d = DEFAULT_ITERATIONS;
    assert_eq!(
        [0.1, 0.2, 0.3, 0.4, 0.5, 0.7].map(|z| iterations_seen_at(z, 0.74, d)),
        [8, 8, 8, 10, 10, 10]
    );
}
/// `scene` stored `stops` under itself, as a merge with that much
/// headroom stores its samples.
fn stored_under(scene: &WorkingImage, stops: f32) -> WorkingImage {
    let mut merged = scene.clone();
    let e = stops.exp2();
    merged.data.iter_mut().for_each(|v| *v /= e);
    merged
}

/// A merge with headroom sharpens as its reference frame does: the
/// threshold, the blend, and the picture read at the exposed scale.
/// Two stops is a power of two, under which every step of the
/// sharpen scales exactly, so the two are the same to the bit; at
/// a stop and a half, to the rounding. Read at its own levels, the
/// merge's shadows were sharpened less.
#[test]
fn a_merge_with_headroom_sharpens_as_its_reference_frame() {
    let (w, h) = (480, 288);
    let scene = ramp_scene(w, h);
    let options = SharpenOptions {
        radius: Radius::Fixed(0.8),
        ..Default::default()
    };
    let mut reference = scene.clone();
    let want = sharpen(&mut reference, &options, None, f32::INFINITY);
    assert!(want.blend_mean > 0.05 && want.blend_mean < 0.95, "{want:?}");

    let mut merged = stored_under(&scene, 2.0);
    let got = sharpen(&mut merged, &options.at_headroom(2.0), None, f32::INFINITY);
    assert_eq!(got, want);
    let back: Vec<f32> = merged.data.iter().map(|v| v * 4.0).collect();
    assert_eq!(back, reference.data, "two stops of headroom, to the bit");

    let stops = 1.55f32;
    let e = stops.exp2();
    let mut merged = stored_under(&scene, stops);
    let got = sharpen(
        &mut merged,
        &options.at_headroom(stops),
        None,
        f32::INFINITY,
    );
    assert_eq!(got.threshold, want.threshold);
    assert!((got.blend_mean - want.blend_mean).abs() < 1e-5, "{got:?}");
    let worst = merged
        .data
        .iter()
        .zip(&reference.data)
        .map(|(m, r)| (m * e - r).abs() / r.abs().max(BLACK_PEDESTAL))
        .fold(0f32, f32::max);
    assert!(worst < 1e-4, "{worst:.3e} apart at {stops} stops");

    // At its own levels the same merge is sharpened less where it
    // is dark: what this test exists for.
    let mut unread = stored_under(&scene, stops);
    let wrong = sharpen(&mut unread, &options, None, f32::INFINITY);
    assert!(
        wrong.blend_mean < want.blend_mean - 0.01,
        "{wrong:?} against {want:?}"
    );
}

/// A file with no headroom keeps the options and the pedestal as
/// they were, to the bit, and so its picture: a scale of one is a
/// multiply and a divide by one.
#[test]
fn no_headroom_leaves_the_sharpen_as_it_was() {
    let options = SharpenOptions::default();
    let at = options.at_headroom(0.0);
    assert_eq!(at, options);
    assert_eq!(at.level_scale.to_bits(), 1.0f32.to_bits());
    assert_eq!(at.pedestal().to_bits(), BLACK_PEDESTAL.to_bits());
    let scene = ramp_scene(240, 192);
    let (mut a, mut b) = (scene.clone(), scene.clone());
    let sa = sharpen_with_delta(&mut a, None, &options, Some(0.7), 2.0);
    let sb = sharpen_with_delta(&mut b, None, &at, Some(0.7), 2.0);
    assert_eq!(sa, sb);
    assert_eq!(a.data, b.data);
    assert_ne!(a.data, scene.data, "it sharpened");
}
