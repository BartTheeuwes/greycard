use super::*;

/// No clip: what the tests run under unless they say.
const NO_CLIP: f32 = f32::INFINITY;

/// Clarity's filter as the behaviors are tried through it: the
/// exact one, and the coarse grid forced on a picture too small to
/// choose it.
const STEPS: [usize; 2] = [1, COARSE_STEP];

/// The most a three-stop step's sides move under Structure at
/// either end, in stops: measured 0.080 on the exact filter, 0.082
/// on Clarity's grid and 0.085 on Structure's own.
const STEP_BOUND: f32 = 0.09;
/// The least a half-stop swell's spread is multiplied by at +1,
/// and divided by at -1: measured 1.58 to 1.59 up, 1.91 to 1.96
/// down.
const SWELL_LIFT: f32 = 1.5;
/// The most a one-stop hairline or the field beside it moves, in
/// stops: measured 0.019 on the line and 0.019 beside it, the
/// field lifted a little a hundred pixels each way as the line
/// pulls the wide base down by its share of the window.
const HAIRLINE_BOUND: f32 = 0.025;
/// The most Structure on each grid is from the exact filter over a
/// whole picture, its edges included, in stops: measured 0.0039 on
/// Clarity's step and 0.0116 on Structure's own (0.0034 and 0.0090
/// away from the edges, held to 0.01 there), the edges a little
/// worse where the cut blocks' centers sit off the pixels'.
const COARSE_WHOLE_BOUND: f32 = 0.005;
const STRUCTURE_COARSE_WHOLE_BOUND: f32 = 0.015;

/// Every band.
const ALL: Wanted = Wanted {
    texture: true,
    clarity: true,
    structure: true,
};

/// Structure's filter the three ways it is had: exact, on
/// Clarity's grid, and on its own coarser one.
const STRUCTURE_STEPS: [usize; 3] = [1, COARSE_STEP, STRUCTURE_COARSE_STEP];

fn structure(amount: f32) -> LocalContrastOptions {
    LocalContrastOptions {
        structure: amount,
        ..Default::default()
    }
}

/// Structure at `amount` with its filter on the grid of `step`.
fn structure_at(image: &mut WorkingImage, amount: f32, clip: f32, step: usize) {
    let steps = Steps {
        structure: step,
        ..Steps::of(image.width, image.height)
    };
    local_contrast_with_steps(image, &structure(amount), clip, steps);
}

/// The log luminance of a row, in stops about mid grey.
fn row_stops(image: &WorkingImage, y: usize) -> Vec<f32> {
    (0..image.width)
        .map(|x| (luminance(&image.data[(y * image.width + x) * 3..]) / MID_GREY).log2())
        .collect()
}

fn luminance(px: &[f32]) -> f32 {
    LUMA[0] * px[0] + LUMA[1] * px[1] + LUMA[2] * px[2]
}

fn texture(amount: f32) -> LocalContrastOptions {
    LocalContrastOptions {
        texture: amount,
        ..Default::default()
    }
}

fn clarity(amount: f32) -> LocalContrastOptions {
    LocalContrastOptions {
        clarity: amount,
        ..Default::default()
    }
}

/// A grey picture from a luminance at each pixel.
fn grey(w: usize, h: usize, f: impl Fn(usize, usize) -> f32) -> WorkingImage {
    let mut image = WorkingImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let v = f(x, y);
            let i = (y * w + x) * 3;
            image.data[i] = v;
            image.data[i + 1] = v;
            image.data[i + 2] = v;
        }
    }
    image
}

/// The spread of log luminance over a run of a row, peak to
/// trough: what a local contrast slider moves.
fn spread(image: &WorkingImage, y: usize, x0: usize, x1: usize) -> f32 {
    let l: Vec<f32> = (x0..x1)
        .map(|x| luminance(&image.data[(y * image.width + x) * 3..]).log2())
        .collect();
    l.iter().cloned().fold(f32::MIN, f32::max) - l.iter().cloned().fold(f32::MAX, f32::min)
}

/// A plain box mean, for the running sums to be checked against.
fn naive_box_mean(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut out = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0;
            let mut n = 0;
            for yy in y.saturating_sub(r)..=(y + r).min(h - 1) {
                for xx in x.saturating_sub(r)..=(x + r).min(w - 1) {
                    sum += src[yy * w + xx];
                    n += 1;
                }
            }
            out[y * w + x] = sum / n as f32;
        }
    }
    out
}

/// The guided filter as the paper writes it: a least-squares line
/// in every window, the coefficients averaged over the windows a
/// pixel is in, every window cut at the picture's edge.
fn naive_guided_filter(input: &[f32], w: usize, h: usize, r: usize, eps: f32) -> Vec<f32> {
    let window = |x: usize, y: usize| {
        (y.saturating_sub(r)..=(y + r).min(h - 1))
            .flat_map(move |yy| (x.saturating_sub(r)..=(x + r).min(w - 1)).map(move |xx| (xx, yy)))
    };
    let mut a = vec![0.0f64; w * h];
    let mut b = vec![0.0f64; w * h];
    for y in 0..h {
        for x in 0..w {
            let values: Vec<f64> = window(x, y)
                .map(|(xx, yy)| input[yy * w + xx] as f64)
                .collect();
            let n = values.len() as f64;
            let mean = values.iter().sum::<f64>() / n;
            let var = values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n;
            let slope = var / (var + eps as f64);
            a[y * w + x] = slope;
            b[y * w + x] = mean - slope * mean;
        }
    }
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (mut sa, mut sb, mut n) = (0.0, 0.0, 0.0);
            for (xx, yy) in window(x, y) {
                sa += a[yy * w + xx];
                sb += b[yy * w + xx];
                n += 1.0;
            }
            out[y * w + x] = ((sa / n) * input[y * w + x] as f64 + sb / n) as f32;
        }
    }
    out
}

#[test]
fn the_box_mean_is_the_plain_one_at_every_size_and_radius() {
    // Sizes under, at and over the band, radii that reach past the
    // edges and ones that do not.
    for &(w, h) in &[(1usize, 1usize), (5, 3), (17, 9), (40, 70), (130, 65)] {
        let src: Vec<f32> = (0..w * h)
            .map(|i| ((i * 7919) % 101) as f32 / 101.0 - 0.3)
            .collect();
        for &r in &[0usize, 1, 2, 5, 33] {
            let want = naive_box_mean(&src, w, h, r);
            let mut got = src.clone();
            let mut tmp = vec![0.0; w * h];
            box_mean(&mut got, &mut tmp, w, h, r);
            for (i, (a, b)) in got.iter().zip(&want).enumerate() {
                assert!((a - b).abs() < 1e-4, "{w}x{h} r={r} at {i}: {a} vs {b}");
            }
        }
    }
}

#[test]
fn the_guided_filter_is_the_papers_and_passes_a_hard_edge_through() {
    // Against the plain per-window least squares on a small
    // picture with structure at every scale and a corner or two
    // of the windows cut.
    let (w, h) = (20, 20);
    let input: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            0.5 * (x * 0.7).sin() + 0.3 * (y * 0.4).cos() + ((i * 7919) % 101) as f32 / 300.0
        })
        .collect();
    let mut scratch = Scratch::new(w * h);
    for &(r, eps) in &[(2usize, 0.05f32), (3, 0.25), (7, 0.01)] {
        let want = naive_guided_filter(&input, w, h, r, eps);
        scratch.guided_filter(&input, w, h, r, eps);
        for (i, (a, b)) in scratch.a.iter().zip(&want).enumerate() {
            assert!((a - b).abs() < 1e-4, "r={r} eps={eps} at {i}: {a} vs {b}");
        }
    }
    // A four-stop step with the variance of any window across it
    // far above epsilon comes out where it went in, and a flat
    // side is exact.
    let (w, h) = (64, 8);
    let step: Vec<f32> = (0..w * h)
        .map(|i| if i % w < 32 { -2.0 } else { 2.0 })
        .collect();
    let mut scratch = Scratch::new(w * h);
    scratch.guided_filter(&step, w, h, 3, 1e-3);
    for (i, (a, b)) in scratch.a.iter().zip(&step).enumerate() {
        assert!((a - b).abs() < 1e-3, "at {i}: {a} vs {b}");
    }
}

#[test]
fn zero_is_the_identity_and_a_flat_field_stays_flat() {
    let (w, h) = (64, 48);
    let mut image = grey(w, h, |x, y| 0.05 + 0.4 * (x * y % 7) as f32 / 7.0);
    let before = image.clone();
    let stats = local_contrast(&mut image, &LocalContrastOptions::default(), NO_CLIP);
    assert_eq!(image, before);
    assert_eq!(stats.texture_radius, MIN_TEXTURE_RADIUS);
    assert_eq!(stats.clarity_radius, MIN_CLARITY_RADIUS);

    let mut flat = grey(w, h, |_, _| 0.3);
    for options in [
        texture(1.0),
        clarity(-1.0),
        LocalContrastOptions {
            texture: -0.5,
            clarity: 0.7,
            ..Default::default()
        },
    ] {
        for step in STEPS {
            local_contrast_with_step(&mut flat, &options, NO_CLIP, step);
            for px in flat.pixels() {
                for v in px {
                    assert!((v - 0.3).abs() < 1e-5, "{options:?} step {step}: {px:?}");
                }
            }
        }
    }
}

/// A fine grating, a third of a stop peak to trough, period 6.
fn grating(x: usize, _: usize) -> f32 {
    0.18 * (1.0 + 0.12 * (x as f32 * std::f32::consts::TAU / 6.0).sin())
}

#[test]
fn texture_lifts_fine_detail_with_plus_and_smooths_it_with_minus() {
    let (w, h) = (96, 32);
    let mut image = grey(w, h, grating);
    let before = spread(&image, h / 2, 20, 76);
    local_contrast(&mut image, &texture(1.0), NO_CLIP);
    let up = spread(&image, h / 2, 20, 76);
    assert!(up > before * 1.5, "{before} -> {up}");

    let mut image = grey(w, h, grating);
    local_contrast(&mut image, &texture(-1.0), NO_CLIP);
    let down = spread(&image, h / 2, 20, 76);
    assert!(down < before * 0.5, "{before} -> {down}");
}

/// Fur and grass at 1:1: a grating of a stop and a half peak to
/// trough, period 6, a third of a stop and more of standard
/// deviation in a window of the fine radius. Texture +1 lifts it by
/// over a third (it took 15 percent under the old epsilon), and -1
/// takes detail away without turning the grating over.
#[test]
fn texture_lifts_strong_fine_detail_too() {
    let strong =
        |x: usize, _: usize| 0.18 * (0.75 * (x as f32 * std::f32::consts::TAU / 6.0).sin()).exp2();
    let (w, h) = (96, 32);
    let row = |image: &WorkingImage| row_stops(image, h / 2)[20..76].to_vec();
    let image = grey(w, h, strong);
    let before = row(&image);
    let amplitude = |r: &[f32]| {
        let m = r.iter().sum::<f32>() / r.len() as f32;
        (r.iter().map(|v| (v - m) * (v - m)).sum::<f32>() / r.len() as f32).sqrt()
    };
    let mut up = image.clone();
    local_contrast(&mut up, &texture(1.0), NO_CLIP);
    let lifted = amplitude(&row(&up)) / amplitude(&before);
    assert!(lifted > 1.35, "lifted {lifted}");

    let mut down = image.clone();
    local_contrast(&mut down, &texture(-1.0), NO_CLIP);
    let d = row(&down);
    let kept = amplitude(&d) / amplitude(&before);
    assert!(kept < 0.8, "kept {kept}");
    // Still in phase with the grating where it peaks.
    let corr: f32 = d.iter().zip(&before).map(|(a, b)| a * b).sum();
    assert!(corr > 0.0, "turned over: {corr}");
}

/// A glint, one pixel three stops over a flat field, is lifted by no
/// more than the knee lets it: 0.49 stops at +1 here (radius 2),
/// where without the knee it gains 1.21 (and 0.36 under the old
/// epsilon).
#[test]
fn texture_holds_a_glint_to_its_knee() {
    let (w, h) = (64, 32);
    let mut image = grey(w, h, |x, y| if (x, y) == (32, h / 2) { 1.44 } else { 0.18 });
    let before = row_stops(&image, h / 2)[32];
    local_contrast(&mut image, &texture(1.0), NO_CLIP);
    let after = row_stops(&image, h / 2);
    let lift = after[32] - before;
    assert!(lift > 0.2 && lift < 0.65, "lift {lift}");
    let ring = after[26..31].iter().cloned().fold(f32::INFINITY, f32::min);
    assert!(ring > -0.12, "ring {ring}");
}

#[test]
fn clarity_leaves_the_fine_band_alone() {
    // The grating at Clarity ±1 keeps its spread within a few
    // percent: the band is between the two radii, and the grain
    // and the fine detail are Texture's alone. So both at +1
    // double the fine band, not quadruple it. A picture wide
    // enough for the radii to be a full-size frame's, three and
    // 125 pixels, since a box's leak depends on its width.
    let (w, h) = (5000, 8);
    assert_eq!(radii(w, h), (3, 125));
    let plain = grey(w, h, grating);
    let before = spread(&plain, h / 2, 2000, 3000);
    for (amount, step) in [1.0, -1.0].into_iter().flat_map(|a| STEPS.map(|s| (a, s))) {
        let mut image = plain.clone();
        local_contrast_with_step(&mut image, &clarity(amount), NO_CLIP, step);
        let after = spread(&image, h / 2, 2000, 3000);
        assert!(
            (after - before).abs() < before * 0.05,
            "clarity {amount} step {step}: {before} -> {after}"
        );
    }
    let mut image = plain.clone();
    local_contrast(&mut image, &texture(1.0), NO_CLIP);
    let texture_alone = spread(&image, h / 2, 2000, 3000);
    assert!(texture_alone > before * 1.5, "{before} -> {texture_alone}");
    for step in STEPS {
        let mut image = plain.clone();
        local_contrast_with_step(
            &mut image,
            &LocalContrastOptions {
                texture: 1.0,
                clarity: 1.0,
                ..Default::default()
            },
            NO_CLIP,
            step,
        );
        let both = spread(&image, h / 2, 2000, 3000);
        assert!(
            (both - texture_alone).abs() < before * 0.05,
            "step {step}: texture alone {texture_alone}, both {both}"
        );
    }
}

#[test]
fn clarity_lifts_a_soft_mid_tone_bump_and_the_edge_is_where_it_was() {
    // A picture wide enough for Clarity's radius to be sixteen
    // pixels; a soft bump a third of a stop high and six pixels
    // of sigma in the middle of a mid grey field, and a hard edge
    // of four stops at the left.
    let (w, h) = (640, 40);
    assert_eq!(radii(w, h).1, 16);
    let scene = |x: usize, _| {
        let d = (x as f32 - 400.0) / 6.0;
        let bump = 0.26 * (-d * d).exp();
        if x < 120 {
            0.18 / 16.0
        } else {
            0.18 * (1.0 + bump)
        }
    };
    for step in STEPS {
        let mut image = grey(w, h, scene);
        let before = spread(&image, h / 2, 360, 440);
        let edge_before = spread(&image, h / 2, 80, 160);
        local_contrast_with_step(&mut image, &clarity(1.0), NO_CLIP, step);
        let up = spread(&image, h / 2, 360, 440);
        assert!(up > before * 1.5, "step {step}: {before} -> {up}");
        // The hard edge is protected: neither side overshoots by
        // more than a third of a stop, where the halo a plain
        // unsharp mask at this radius would leave is two stops.
        let edge_after = spread(&image, h / 2, 80, 160);
        let at = |x: usize| luminance(&image.data[((h / 2) * w + x) * 3..]).log2();
        let bright = (120..160)
            .map(|x| at(x) - (0.18f32).log2())
            .fold(0.0, f32::max);
        let dark = (80..120)
            .map(|x| (0.18f32 / 16.0).log2() - at(x))
            .fold(0.0, f32::max);
        assert!(
            bright < 0.35 && dark < 0.35,
            "step {step}: halo {bright} stops bright, {dark} dark; \
             edge {edge_before} -> {edge_after}"
        );

        let mut image = grey(w, h, scene);
        local_contrast_with_step(&mut image, &clarity(-1.0), NO_CLIP, step);
        let down = spread(&image, h / 2, 360, 440);
        assert!(down < before * 0.5, "step {step}: {before} -> {down}");
    }
}

#[test]
fn clarity_leaves_the_ends_of_the_scale_alone() {
    // The same bump on a field near the clip, and one deep in the
    // shadows: neither moves much, so nothing is blown or crushed.
    let (w, h) = (640, 40);
    let bump = |x: usize| {
        let d = (x as f32 - 320.0) / 6.0;
        0.3 * (-d * d).exp()
    };
    for step in STEPS {
        let moved = |level: f32| {
            let mut image = grey(w, h, |x, _| level * (1.0 + bump(x)));
            let before = spread(&image, h / 2, 280, 360);
            local_contrast_with_step(&mut image, &clarity(1.0), NO_CLIP, step);
            spread(&image, h / 2, 280, 360) - before
        };
        let mid = moved(0.18);
        let bright = moved(0.9);
        let dark = moved(0.0005);
        assert!(mid > 0.15, "step {step}: mid {mid}");
        assert!(
            bright < mid * 0.2,
            "step {step}: bright {bright} against mid {mid}"
        );
        assert!(
            dark < mid * 0.2,
            "step {step}: dark {dark} against mid {mid}"
        );
    }
}

#[test]
fn a_clipped_plateau_is_left_alone_and_nothing_is_pushed_over_the_clip() {
    // The grating across the picture, and a plateau at the clip
    // in the middle of it, as a blown window would be.
    let (w, h) = (192, 32);
    let clip = 1.0;
    let scene = |x: usize, y: usize| {
        if (80..112).contains(&x) {
            clip
        } else {
            grating(x, y)
        }
    };
    let plain = grey(w, h, scene);
    let mut image = plain.clone();
    local_contrast(&mut image, &texture(1.0), clip);
    for x in 80..112 {
        let (a, b) = (image.pixel(x, h / 2), plain.pixel(x, h / 2));
        assert_eq!(a, b, "at {x}: the plateau is not detail");
    }
    let brightest = image.data.iter().cloned().fold(0.0, f32::max);
    assert!(brightest <= clip, "pushed over the clip: {brightest}");
    // The grating away from it is lifted as before.
    let before = spread(&plain, h / 2, 10, 70);
    let after = spread(&image, h / 2, 10, 70);
    assert!(after > before * 1.5, "{before} -> {after}");
    // With no clip level given, the plateau's edge would move:
    // the guard is what held it.
    let mut unguarded = plain.clone();
    local_contrast(&mut unguarded, &texture(1.0), NO_CLIP);
    let brightest = unguarded.data.iter().cloned().fold(0.0, f32::max);
    assert!(
        brightest > clip,
        "the guard was not what held it: {brightest}"
    );

    // Clarity's the same, on either filter, with the clip in the
    // mid-tones where its weight is whole.
    let clip = 0.4;
    let scene = |x: usize, y: usize| {
        if (80..112).contains(&x) {
            clip
        } else {
            grating(x, y)
        }
    };
    let plain = grey(w, h, scene);
    for step in STEPS {
        let mut image = plain.clone();
        local_contrast_with_step(&mut image, &clarity(1.0), clip, step);
        for x in 80..112 {
            let (a, b) = (image.pixel(x, h / 2), plain.pixel(x, h / 2));
            assert_eq!(a, b, "step {step} at {x}: the plateau is not detail");
        }
        let brightest = image.data.iter().cloned().fold(0.0, f32::max);
        assert!(brightest <= clip, "step {step}: over the clip: {brightest}");
        let mut unguarded = plain.clone();
        local_contrast_with_step(&mut unguarded, &clarity(1.0), NO_CLIP, step);
        let brightest = unguarded.data.iter().cloned().fold(0.0, f32::max);
        assert!(brightest > clip, "step {step}: not the guard: {brightest}");
    }
}

#[test]
fn the_gain_keeps_every_channel_ratio() {
    let (w, h) = (80, 40);
    let mut image = grey(w, h, |x, y| 0.1 + 0.3 * ((x / 3 + y / 5) % 4) as f32 / 4.0);
    for (i, px) in image.pixels_mut().enumerate() {
        px[0] *= 1.4 + (i % 3) as f32 * 0.1;
        px[2] *= 0.6;
    }
    let before = image.clone();
    for step in STEPS {
        let mut image = before.clone();
        local_contrast_with_step(
            &mut image,
            &LocalContrastOptions {
                texture: 0.8,
                clarity: 0.6,
                ..Default::default()
            },
            NO_CLIP,
            step,
        );
        let mut changed = 0;
        for (a, b) in image.pixels().zip(before.pixels()) {
            assert!((a[0] / a[1] - b[0] / b[1]).abs() < 1e-4, "{a:?} vs {b:?}");
            assert!((a[2] / a[1] - b[2] / b[1]).abs() < 1e-4, "{a:?} vs {b:?}");
            if (a[1] - b[1]).abs() > 1e-4 {
                changed += 1;
            }
        }
        assert!(
            changed > w * h / 4,
            "step {step}: only {changed} pixels moved"
        );
    }
}

#[test]
fn the_coarse_grid_is_taken_from_a_radius_of_64_and_reports_the_full_one() {
    assert_eq!(clarity_step(MIN_CLARITY_RADIUS), 1);
    assert_eq!(clarity_step(63), 1);
    assert_eq!(clarity_step(64), COARSE_STEP);
    assert_eq!(radii(2540, 1440).1, 64);
    assert_eq!(radii(2539, 1440).1, 63);
    let mut tall = grey(8, 2540, |_, y| 0.18 + 0.05 * ((y / 40) % 2) as f32);
    assert_eq!(
        local_contrast(&mut tall, &clarity(0.5), NO_CLIP).clarity_radius,
        64
    );
    // The window on the grid is the nearest to the full-size one.
    assert_eq!(coarse_radius(150, 4), 37);
    assert_eq!(coarse_radius(205, 4), 51);
    assert_eq!(coarse_radius(64, 4), 16);
    assert_eq!(coarse_radius(16, 1), 16);
    // The status line keeps the radius of the full-size picture.
    let mut image = grey(2560, 8, |x, _| 0.18 + 0.05 * ((x / 40) % 2) as f32);
    let stats = local_contrast(&mut image, &clarity(0.5), NO_CLIP);
    assert_eq!((stats.texture_radius, stats.clarity_radius), (2, 64));
}

#[test]
fn the_taps_put_each_block_at_its_center_and_clamp_at_the_edges() {
    // Ten pixels in blocks of four: centers at 1.5, 5.5 and 8.5,
    // the last block two pixels wide.
    let taps = bilinear_taps(10, 4);
    assert_eq!(taps[0], (0, 0, 0.0));
    assert_eq!(taps[1], (0, 0, 0.0));
    assert_eq!(taps[2], (0, 1, 0.125));
    assert_eq!(taps[5], (0, 1, 0.875));
    assert_eq!(taps[6], (1, 2, 0.5 / 3.0));
    assert_eq!(taps[8], (1, 2, 2.5 / 3.0));
    assert_eq!(taps[9], (2, 2, 0.0));
    assert_eq!(
        bilinear_taps(3, 1),
        vec![(0, 0, 0.0), (1, 1, 0.0), (2, 2, 0.0)]
    );
}

/// A plane of log luminance with structure at every scale: a fine
/// grating, a soft bump, a long swell, a three-stop edge, a hash
/// of grain.
fn textured_log(w: usize, h: usize) -> Vec<f32> {
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            let edge = if x > 1300.0 + 0.3 * y { 3.0 } else { 0.0 };
            let d = ((x - 700.0).powi(2) + (y - 250.0).powi(2)) / (40.0 * 40.0);
            0.15 * (x * std::f32::consts::TAU / 6.0).sin()
                + 0.4 * (-d).exp()
                + 0.8 * (x / 300.0).sin() * (y / 170.0).cos()
                + edge
                - 2.0
                + ((i * 2654435761) % 1000) as f32 / 1000.0 * 0.1
        })
        .collect()
}

#[test]
fn the_coarse_filter_is_the_exact_one_to_the_edges_at_any_size() {
    // Sides that are not multiples of the step, so the last row
    // and column of blocks are cut short, over the whole plane:
    // a short block counts for the pixels it holds, or the edges
    // are where it shows.
    for (w, h) in [(2601, 501), (2603, 1001)] {
        let r = radii(w, h).1;
        assert_eq!(clarity_step(r), COARSE_STEP);
        let input = textured_log(w, h);
        let mut exact = Scratch::new(w * h);
        exact.guided_filter(&input, w, h, r, CLARITY_EPSILON);
        let mut coarse = Scratch::new(w * h);
        coarse.coarse_guided_filter(&input, w, h, r, CLARITY_EPSILON, COARSE_STEP);
        let worst = coarse
            .a
            .iter()
            .zip(&exact.a)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 0.006, "{w}x{h}: worst {worst} stops");
    }
}

#[test]
fn the_coarse_filter_is_the_exact_one_away_from_the_edges() {
    // A picture large enough to take the grid, filtered at its
    // radius both ways.
    let (w, h) = (2600, 500);
    let r = radii(w, h).1;
    assert_eq!(clarity_step(r), COARSE_STEP);
    let input = textured_log(w, h);
    let mut exact = Scratch::new(w * h);
    exact.guided_filter(&input, w, h, r, CLARITY_EPSILON);
    let mut coarse = Scratch::new(w * h);
    coarse.coarse_guided_filter(&input, w, h, r, CLARITY_EPSILON, COARSE_STEP);
    let (mut worst, mut sum, mut n) = (0.0f32, 0.0f64, 0);
    for y in r..h - r {
        for x in r..w - r {
            let d = (coarse.a[y * w + x] - exact.a[y * w + x]).abs();
            worst = worst.max(d);
            sum += d as f64;
            n += 1;
        }
    }
    let mean = sum / n as f64;
    assert!(
        worst < 0.01 && mean < 0.001,
        "worst {worst} mean {mean} stops"
    );

    // And the picture: Clarity at either end, in stops of the
    // luminance it comes out with.
    let image = {
        let mut im = WorkingImage::new(w, h);
        for (px, &l) in im.pixels_mut().zip(&input) {
            *px = [MID_GREY * l.exp2(); 3];
        }
        im
    };
    for amount in [1.0, -1.0] {
        let mut exact = image.clone();
        local_contrast_with_step(&mut exact, &clarity(amount), NO_CLIP, 1);
        let mut coarse = image.clone();
        local_contrast(&mut coarse, &clarity(amount), NO_CLIP);
        let mut worst = 0.0f32;
        for y in r..h - r {
            for x in r..w - r {
                let (a, b) = (exact.pixel(x, y), coarse.pixel(x, y));
                worst = worst.max((luminance(&a) / luminance(&b)).log2().abs());
            }
        }
        assert!(worst < 0.01, "clarity {amount}: {worst} stops");
    }
}

/// A colored picture with texture at every scale and a few
/// pixels past the clip.
fn colored(w: usize, h: usize) -> WorkingImage {
    let mut image = WorkingImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let fine = ((x * 7 + y * 13) % 5) as f32 / 5.0;
            let coarse = ((x as f32 / 23.0).sin() * (y as f32 / 17.0).cos() + 1.0) / 2.0;
            let v = 0.02 + 0.5 * coarse + 0.1 * fine;
            let i = (y * w + x) * 3;
            image.data[i] = v * 1.1;
            image.data[i + 1] = v;
            image.data[i + 2] = v * 0.8;
            if (x / 9 + y / 11) % 13 == 0 {
                image.data[i] = 1.2;
            }
        }
    }
    image
}

/// The bands put on as the global puts them, one after the other
/// with the clip read again before the second, are the op's own
/// picture; the bands made on their own are the ones made with
/// the op; and asking for them leaves the op's picture as it was.
#[test]
fn the_bands_put_on_by_hand_are_the_op() {
    let image = colored(160, 120);
    let clip = 1.0;
    for options in [
        texture(0.7),
        clarity(-0.6),
        LocalContrastOptions {
            texture: -0.5,
            clarity: 0.8,
            ..Default::default()
        },
        structure(0.9),
        LocalContrastOptions {
            texture: 0.3,
            clarity: -0.4,
            structure: -0.7,
            ..Default::default()
        },
    ] {
        let mut op = image.clone();
        local_contrast(&mut op, &options, clip);
        let mut with = image.clone();
        let (_, made) = local_contrast_with_bands(&mut with, &options, clip, ALL);
        assert_eq!(with.data, op.data, "asking for the bands moved the op");
        let alone = bands(&image, ALL);
        assert_eq!(alone, made);
        let (tb, cb, sb) = (
            made.texture.unwrap(),
            made.clarity.unwrap(),
            made.structure.unwrap(),
        );
        let mut by_hand = image.clone();
        for (((px, &t), &c), &s) in by_hand
            .data
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(&tb)
            .zip(&cb)
            .zip(&sb)
        {
            for (k, band) in [
                (options.texture * TEXTURE_GAIN, t),
                (options.clarity * CLARITY_GAIN, c),
                (options.structure * STRUCTURE_GAIN, s),
            ] {
                let fade = clip_fade(px[0].max(px[1]).max(px[2]), clip);
                let gain = (fade * k * band).exp2();
                px.iter_mut().for_each(|v| *v *= gain);
            }
        }
        for (a, b) in by_hand.data.iter().zip(&op.data) {
            assert!(
                (a - b).abs() <= 1e-5 * b.abs().max(1.0),
                "{a} {b} {options:?}"
            );
        }
    }
    // Only what is asked for.
    let only = bands(
        &image,
        Wanted {
            clarity: true,
            ..Default::default()
        },
    );
    assert!(only.texture.is_none() && only.clarity.is_some() && only.structure.is_none());
    assert_eq!(bands(&image, Wanted::default()), Bands::default());
}

#[test]
fn structure_at_zero_is_the_identity_and_a_flat_field_stays_flat() {
    let (w, h) = (300, 40);
    let mut image = grey(w, h, |x, y| 0.05 + 0.4 * (x * y % 7) as f32 / 7.0);
    let before = image.clone();
    let stats = local_contrast(&mut image, &structure(0.0), NO_CLIP);
    assert_eq!(image, before);
    assert_eq!(stats.structure_radius, 25);
    assert_eq!(
        local_contrast(&mut image, &structure(1.0), NO_CLIP).structure_radius,
        25
    );
    for step in STRUCTURE_STEPS {
        for amount in [1.0, -1.0] {
            let mut flat = grey(w, h, |_, _| 0.3);
            structure_at(&mut flat, amount, NO_CLIP, step);
            for px in flat.pixels() {
                for v in px {
                    assert!((v - 0.3).abs() < 1e-5, "{amount} step {step}: {px:?}");
                }
            }
        }
    }
}

/// A wide picture: Structure's radius 100 pixels, Clarity's 30.
const WIDE: (usize, usize) = (1200, 24);

#[test]
fn structure_puts_no_halo_on_a_step() {
    // Three stops, from a shadow to mid grey, across the middle;
    // at either end of the slider, on each filter.
    let (w, h) = WIDE;
    assert_eq!((radii(w, h).1, structure_radius(w, h)), (30, 100));
    let dark = MID_GREY / 8.0;
    let scene = |x: usize, _| if x < w / 2 { dark } else { MID_GREY };
    for step in STRUCTURE_STEPS {
        for amount in [1.0f32, -1.0] {
            let mut image = grey(w, h, scene);
            structure_at(&mut image, amount, NO_CLIP, step);
            let l = row_stops(&image, h / 2);
            // How far each side moved off where it was, the worst
            // pixel: a halo is the bright side lifted beside the
            // edge and the dark side pushed down.
            let bright = l[w / 2..].iter().map(|v| v.abs()).fold(0.0, f32::max);
            let shadow = l[..w / 2]
                .iter()
                .map(|v| (v + 3.0).abs())
                .fold(0.0, f32::max);
            eprintln!("step {step} amount {amount}: bright {bright} dark {shadow}");
            assert!(
                bright < STEP_BOUND && shadow < STEP_BOUND,
                "step {step} amount {amount}: {bright} bright, {shadow} dark"
            );
        }
    }
}

#[test]
fn structure_lifts_a_slow_swell() {
    // A swell of half a stop with a sigma of 40 pixels, under half
    // Structure's radius, on a mid grey field: lifted at +1 and
    // flattened at -1.
    let (w, h) = WIDE;
    let scene = |x: usize, _| {
        let d = (x as f32 - 600.0) / 40.0;
        MID_GREY * (0.5 * (-d * d / 2.0).exp()).exp2()
    };
    for step in STRUCTURE_STEPS {
        let plain = grey(w, h, scene);
        let before = spread(&plain, h / 2, 400, 800);
        let mut up = plain.clone();
        structure_at(&mut up, 1.0, NO_CLIP, step);
        let mut down = plain.clone();
        structure_at(&mut down, -1.0, NO_CLIP, step);
        let (up, down) = (spread(&up, h / 2, 400, 800), spread(&down, h / 2, 400, 800));
        eprintln!("step {step}: swell {before} -> {up} and {down}");
        assert!(up > before * SWELL_LIFT, "step {step}: {before} -> {up}");
        assert!(
            down < before / SWELL_LIFT,
            "step {step}: {before} -> {down}"
        );
    }
}

#[test]
fn structure_leaves_a_straight_ramp_and_clarity_s_scale_alone() {
    // A ramp of two stops across the picture: every window's line
    // fits it, so the base is the ramp and there is nothing to
    // lift but at the ends, where the window is cut.
    let (w, h) = WIDE;
    let ramp = |x: usize, _| MID_GREY * (2.0 * x as f32 / w as f32 - 1.0).exp2();
    let plain = grey(w, h, ramp);
    let mut image = plain.clone();
    local_contrast(&mut image, &structure(1.0), NO_CLIP);
    let (a, b) = (row_stops(&plain, h / 2), row_stops(&image, h / 2));
    // Inside twice the radius of the ends, where no window
    // averaged reaches past them.
    let r = 2 * structure_radius(w, h);
    let inside = (r..w - r).map(|x| (a[x] - b[x]).abs()).fold(0.0, f32::max);
    eprintln!("ramp: {inside} stops inside");
    assert!(inside < 0.01, "{inside} stops");

    // Clarity's soft bump, six pixels of sigma, is Clarity's and
    // not Structure's: its spread moves a fifth as much at most
    // (measured 0.15 of it), the part of the bump Clarity's base
    // keeps where its window's variance protects it.
    let bump = |x: usize, _| {
        let d = (x as f32 - 600.0) / 6.0;
        MID_GREY * (1.0 + 0.26 * (-d * d).exp())
    };
    let plain = grey(w, h, bump);
    let before = spread(&plain, h / 2, 560, 640);
    let moved = |options: &LocalContrastOptions| {
        let mut image = plain.clone();
        local_contrast(&mut image, options, NO_CLIP);
        spread(&image, h / 2, 560, 640) - before
    };
    let (by_clarity, by_structure) = (moved(&clarity(1.0)), moved(&structure(1.0)));
    eprintln!("bump: clarity {by_clarity}, structure {by_structure}");
    assert!(by_structure.abs() < by_clarity * 0.2);
}

#[test]
fn structure_puts_no_rim_on_a_hairline() {
    // A dark hairline a pixel wide, a stop under a mid grey field,
    // and a bright one a stop over: neither gets a rim, and the
    // line itself stays where it was.
    let (w, h) = WIDE;
    for (line, name) in [(0.5f32, "dark"), (2.0, "bright")] {
        let scene = |x: usize, _| if x == 600 { MID_GREY * line } else { MID_GREY };
        for step in STRUCTURE_STEPS {
            for amount in [1.0f32, -1.0] {
                let mut image = grey(w, h, scene);
                structure_at(&mut image, amount, NO_CLIP, step);
                let l = row_stops(&image, h / 2);
                let rim = (0..w)
                    .filter(|&x| x != 600)
                    .map(|x| l[x].abs())
                    .fold(0.0, f32::max);
                let on = (l[600] - line.log2()).abs();
                eprintln!("{name} step {step} amount {amount}: rim {rim} line {on}");
                assert!(
                    rim < HAIRLINE_BOUND && on < HAIRLINE_BOUND,
                    "{name} step {step} amount {amount}: rim {rim}, line {on}"
                );
            }
        }
    }
}

#[test]
fn structure_s_band_is_bounded_by_its_knee() {
    // A picture with everything in it, hard edges of three stops
    // included: the band never passes the knee, nor the shift at
    // either end of the slider the gain times it.
    let (w, h) = (1200, 300);
    let log = textured_log(w, h);
    let mut image = WorkingImage::new(w, h);
    for (px, &l) in image.pixels_mut().zip(&log) {
        *px = [MID_GREY * l.exp2(); 3];
    }
    let made = bands(
        &image,
        Wanted {
            structure: true,
            ..Default::default()
        },
    );
    let band = made.structure.unwrap();
    let worst = band.iter().map(|v| v.abs()).fold(0.0, f32::max);
    eprintln!("band at most {worst} stops");
    assert!(worst <= STRUCTURE_KNEE, "{worst}");
    assert!(worst > STRUCTURE_KNEE * 0.25, "a band of nothing: {worst}");
    for amount in [1.0f32, -1.0] {
        let mut out = image.clone();
        local_contrast(&mut out, &structure(amount), NO_CLIP);
        let moved = out
            .pixels()
            .zip(image.pixels())
            .map(|(a, b)| (luminance(a) / luminance(b)).log2().abs())
            .fold(0.0, f32::max);
        assert!(
            moved <= STRUCTURE_GAIN * STRUCTURE_KNEE + 1e-4,
            "{amount}: {moved}"
        );
    }
    // The knee: the band itself while it is small, never past it.
    assert!((structure_band(0.05, 0.0) - 0.05).abs() < 0.002);
    assert!((structure_band(5.0, 0.0) - STRUCTURE_KNEE).abs() < 1e-4);
    assert_eq!(structure_band(-5.0, 0.0), -structure_band(5.0, 0.0));
}

#[test]
fn structure_leaves_the_clipped_and_the_ends_of_the_scale_alone() {
    let (w, h) = WIDE;
    let swell = |x: usize| {
        let d = (x as f32 - 600.0) / 40.0;
        0.5 * (-d * d / 2.0).exp()
    };
    let moved = |level: f32| {
        let mut image = grey(w, h, |x, _| level * swell(x).exp2());
        let before = spread(&image, h / 2, 400, 800);
        local_contrast(&mut image, &structure(1.0), NO_CLIP);
        spread(&image, h / 2, 400, 800) - before
    };
    let (mid, bright, dark) = (moved(MID_GREY), moved(0.9), moved(0.0005));
    assert!(
        bright < mid * 0.2 && dark < mid * 0.2,
        "{mid} {bright} {dark}"
    );
    // Nothing over the clip, and a plateau at it left as it was.
    let clip = 0.4;
    let scene = |x: usize, _| {
        if (560..640).contains(&x) {
            clip
        } else {
            MID_GREY * swell(x).exp2()
        }
    };
    let plain = grey(w, h, scene);
    let mut image = plain.clone();
    local_contrast(&mut image, &structure(1.0), clip);
    for x in 560..640 {
        assert_eq!(image.pixel(x, h / 2), plain.pixel(x, h / 2), "at {x}");
    }
    let brightest = image.data.iter().cloned().fold(0.0, f32::max);
    assert!(brightest <= clip, "{brightest}");
}

#[test]
fn structure_s_coarse_filters_are_the_exact_one() {
    // Structure at either end on each grid against the exact
    // filter, in stops of the luminance, over the whole picture,
    // its edges included, and away from them. Sides that are not
    // multiples of either step, so the last blocks are cut short.
    let (w, h) = (1203, 601);
    let log = textured_log(w, h);
    let mut image = WorkingImage::new(w, h);
    for (px, &l) in image.pixels_mut().zip(&log) {
        *px = [MID_GREY * l.exp2(); 3];
    }
    let r = structure_radius(w, h);
    for amount in [1.0, -1.0] {
        let mut exact = image.clone();
        structure_at(&mut exact, amount, NO_CLIP, 1);
        for (step, whole_bound) in [
            (COARSE_STEP, COARSE_WHOLE_BOUND),
            (STRUCTURE_COARSE_STEP, STRUCTURE_COARSE_WHOLE_BOUND),
        ] {
            let mut coarse = image.clone();
            structure_at(&mut coarse, amount, NO_CLIP, step);
            let (mut whole, mut inside) = (0.0f32, 0.0f32);
            for y in 0..h {
                for x in 0..w {
                    let (a, b) = (exact.pixel(x, y), coarse.pixel(x, y));
                    let d = (luminance(&a) / luminance(&b)).log2().abs();
                    whole = whole.max(d);
                    if (r..w - r).contains(&x) && (r..h - r).contains(&y) {
                        inside = inside.max(d);
                    }
                }
            }
            eprintln!("structure {amount} step {step}: {whole} stops, {inside} inside");
            assert!(
                inside < 0.01,
                "structure {amount} step {step}: {inside} inside"
            );
            assert!(
                whole < whole_bound,
                "structure {amount} step {step}: {whole}"
            );
        }
    }
}

#[test]
fn structure_s_steps_follow_its_radius() {
    assert_eq!(structure_radius(6000, 4000), 500);
    assert_eq!(structure_radius(8256, 5504), 688);
    assert_eq!(structure_radius(100, 100), MIN_STRUCTURE_RADIUS);
    assert_eq!(structure_step(63), 1);
    assert_eq!(structure_step(64), COARSE_STEP);
    assert_eq!(structure_step(255), COARSE_STEP);
    assert_eq!(structure_step(256), STRUCTURE_COARSE_STEP);
    // The grid's radius on the largest frame a device takes.
    assert!(coarse_radius(structure_radius(16384, 16384), STRUCTURE_COARSE_STEP) < 128);
    assert!(coarse_radius(255, COARSE_STEP) < 128);
}

#[test]
fn the_radii_follow_the_long_edge() {
    assert_eq!(radii(6000, 4000), (3, 150));
    assert_eq!(radii(4000, 6000), (3, 150));
    assert_eq!(radii(2000, 1333), (2, 50));
    assert_eq!(radii(100, 100), (MIN_TEXTURE_RADIUS, MIN_CLARITY_RADIUS));
}

#[test]
fn a_merge_with_headroom_matches_its_reference_in_the_shadows() {
    // Zero, negative, and non-finite headroom keep the exact
    // default floor and shadow fade; extreme finite headroom keeps
    // the floor strictly positive.
    for h in [0.0, -0.0, -2.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(floor_at_headroom(h).to_bits(), FLOOR.to_bits());
        assert_eq!(shadow_fade_at_headroom(h), CLARITY_SHADOW_FADE);
    }
    assert!(floor_at_headroom(200.0) > 0.0);
    assert!(floor_at_headroom(200.0).is_finite());

    // Five stops under mid grey: a single frame sits at full
    // weight (1.0), whereas on a merge with headroom the unshifted
    // shadow fade starts early (0.62 at 1.55 stops, 0.0 at 3.0).
    let (w, h) = (128, 64);
    let period = 16.0;
    let shadow_ref = grey(w, h, |x, _| {
        let s = -5.0 + 0.25 * (2.0 * std::f32::consts::PI * x as f32 / period).sin();
        MID_GREY * s.exp2()
    });
    let mid_range = (w / 4, 3 * w / 4);
    let base_spread = spread(&shadow_ref, h / 2, mid_range.0, mid_range.1);

    for headroom in [1.55f32, 3.0] {
        let scale = headroom.exp2();
        let mut merged = shadow_ref.clone();
        for v in &mut merged.data {
            *v /= scale;
        }

        // Clarity: unshifted loses shadow lift; shifted matches the
        // reference frame.
        let mut ref_clarity = shadow_ref.clone();
        local_contrast(&mut ref_clarity, &clarity(1.0), NO_CLIP);
        let ref_lift = spread(&ref_clarity, h / 2, mid_range.0, mid_range.1) - base_spread;

        let mut unshifted = merged.clone();
        local_contrast(&mut unshifted, &clarity(1.0), NO_CLIP);
        let unshifted_lift = spread(&unshifted, h / 2, mid_range.0, mid_range.1) - base_spread;

        let mut shifted = merged.clone();
        local_contrast(&mut shifted, &clarity(1.0).at_headroom(headroom), NO_CLIP);
        let shifted_lift = spread(&shifted, h / 2, mid_range.0, mid_range.1) - base_spread;

        assert!(
            unshifted_lift < ref_lift * 0.7,
            "headroom {headroom}: expected unshifted shadow lift {unshifted_lift} < 70% of ref {ref_lift}"
        );
        assert!(
            (shifted_lift - ref_lift).abs() < 5e-4,
            "headroom {headroom}: shifted clarity lift {shifted_lift} vs ref {ref_lift}"
        );

        // Structure: same shadow fade shift.
        let mut ref_struct = shadow_ref.clone();
        local_contrast(&mut ref_struct, &structure(1.0), NO_CLIP);
        let ref_s_lift = spread(&ref_struct, h / 2, mid_range.0, mid_range.1) - base_spread;

        let mut unshifted_struct = merged.clone();
        local_contrast(&mut unshifted_struct, &structure(1.0), NO_CLIP);
        let unshifted_s_lift =
            spread(&unshifted_struct, h / 2, mid_range.0, mid_range.1) - base_spread;

        let mut shifted_struct = merged.clone();
        local_contrast(
            &mut shifted_struct,
            &structure(1.0).at_headroom(headroom),
            NO_CLIP,
        );
        let shifted_s_lift = spread(&shifted_struct, h / 2, mid_range.0, mid_range.1) - base_spread;
        assert!(
            unshifted_s_lift < ref_s_lift * 0.7,
            "headroom {headroom}: expected unshifted structure lift {unshifted_s_lift} < 70% of ref {ref_s_lift}"
        );
        assert!(
            (shifted_s_lift - ref_s_lift).abs() < 5e-4,
            "headroom {headroom}: shifted structure lift {shifted_s_lift} vs ref {ref_s_lift}"
        );

        // Coarse grid path matches the reference frame's coarse
        // grid in the shadows too.
        let coarse = Steps {
            clarity: COARSE_STEP,
            structure: COARSE_STEP,
        };
        let mut ref_coarse = shadow_ref.clone();
        local_contrast_with_steps(&mut ref_coarse, &clarity(1.0), NO_CLIP, coarse);
        let mut merged_coarse = merged.clone();
        local_contrast_with_steps(
            &mut merged_coarse,
            &clarity(1.0).at_headroom(headroom),
            NO_CLIP,
            coarse,
        );
        let ref_c_lift = spread(&ref_coarse, h / 2, mid_range.0, mid_range.1) - base_spread;
        let merged_c_lift = spread(&merged_coarse, h / 2, mid_range.0, mid_range.1) - base_spread;
        assert!(
            (merged_c_lift - ref_c_lift).abs() < 5e-4,
            "headroom {headroom}: coarse clarity lift {merged_c_lift} vs ref {ref_c_lift}"
        );

        // Mask bands match the reference frame's bands in the
        // shadows too.
        let ref_bands = bands(&shadow_ref, ALL);
        let merged_bands = bands_at_headroom(&merged, ALL, headroom);
        for (&a, &b) in ref_bands
            .clarity
            .as_ref()
            .unwrap()
            .iter()
            .zip(merged_bands.clarity.as_ref().unwrap())
        {
            assert!(
                (a - b).abs() < 5e-4,
                "headroom {headroom}: clarity band {b} vs ref {a}"
            );
        }
        for (&a, &b) in ref_bands
            .structure
            .as_ref()
            .unwrap()
            .iter()
            .zip(merged_bands.structure.as_ref().unwrap())
        {
            assert!(
                (a - b).abs() < 5e-4,
                "headroom {headroom}: structure band {b} vs ref {a}"
            );
        }
    }

    // Recovered HDR highlights (above reference white 1.0, yet
    // still below the merge's clip at 1.0 in file stops): keep full
    // weight when CLARITY_HIGHLIGHT_FADE stays in file stops, and
    // fade out approaching the merge's clip.
    let headroom = 3.0;
    let recovered = grey(w, h, |x, _| {
        // +0.5 file stops = +3.5 stops over reference mid grey
        // (well above reference white, still 2 stops under the
        // merge's clip).
        let s = 0.5 + 0.25 * (2.0 * std::f32::consts::PI * x as f32 / period).sin();
        MID_GREY * s.exp2()
    });
    let rec_base = spread(&recovered, h / 2, mid_range.0, mid_range.1);
    let mut rec_out = recovered.clone();
    local_contrast(&mut rec_out, &clarity(1.0).at_headroom(headroom), 1.0);
    let rec_lift = spread(&rec_out, h / 2, mid_range.0, mid_range.1) - rec_base;
    assert!(
        rec_lift > 0.15,
        "recovered HDR highlights should keep Clarity lift: {rec_lift}"
    );

    // Deep shadows near FLOOR (around -16 reference stops ≈ 2.75e-6):
    // at 3 stops of headroom the merge's luminance (~3.4e-7) falls
    // below FLOOR (1e-6) but stays above FLOOR / 8 (1.25e-7).
    // Texture has no shadow fade, so unshifted flattens to FLOOR
    // while at_headroom matches the reference frame.
    let deep_ref = grey(w, h, |x, _| {
        let s = -16.0 + 0.5 * (2.0 * std::f32::consts::PI * x as f32 / 6.0).sin();
        MID_GREY * s.exp2()
    });
    let deep_base = spread(&deep_ref, h / 2, mid_range.0, mid_range.1);
    let mut deep_merged = deep_ref.clone();
    for v in &mut deep_merged.data {
        *v /= headroom.exp2();
    }
    let mut ref_tex = deep_ref.clone();
    local_contrast(&mut ref_tex, &texture(1.0), NO_CLIP);
    let ref_tex_lift = spread(&ref_tex, h / 2, mid_range.0, mid_range.1) - deep_base;

    let mut unshifted_tex = deep_merged.clone();
    local_contrast(&mut unshifted_tex, &texture(1.0), NO_CLIP);
    let unshifted_tex_lift = spread(&unshifted_tex, h / 2, mid_range.0, mid_range.1) - deep_base;

    let mut shifted_tex = deep_merged.clone();
    local_contrast(
        &mut shifted_tex,
        &texture(1.0).at_headroom(headroom),
        NO_CLIP,
    );
    let shifted_tex_lift = spread(&shifted_tex, h / 2, mid_range.0, mid_range.1) - deep_base;

    assert!(
        unshifted_tex_lift < 1e-4,
        "unshifted deep shadow should flatten against FLOOR: {unshifted_tex_lift}"
    );
    assert!(
        (shifted_tex_lift - ref_tex_lift).abs() < 5e-4,
        "shifted deep shadow texture lift {shifted_tex_lift} vs ref {ref_tex_lift}"
    );
}
