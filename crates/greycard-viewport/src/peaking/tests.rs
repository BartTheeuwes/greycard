use super::*;

/// A picture whose left half is a fine checker and whose right half
/// is the same checker smoothed out, grey on grey.
fn halves(w: u32, h: u32) -> Vec<[u8; 4]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let v = if x < w / 2 {
                if (x / 2 + y / 2) % 2 == 0 { 60 } else { 190 }
            } else {
                125
            };
            [v, v, v, 255]
        })
        .collect()
}

#[test]
fn the_sharp_half_paints_and_the_flat_half_does_not() {
    let (w, h) = (96, 64);
    let marks = reference(&halves(w, h), w, h, &[[0, 0, w, h]], &[]);
    let left = (0..h)
        .flat_map(|y| (4..w / 2 - 4).map(move |x| (y * w + x) as usize))
        .filter(|&i| marks[i])
        .count();
    let right = (0..h)
        .flat_map(|y| (w / 2 + 4..w).map(move |x| (y * w + x) as usize))
        .filter(|&i| marks[i])
        .count();
    assert!(left > (h * (w / 2 - 8)) as usize / 2, "{left}");
    assert_eq!(right, 0);
}

#[test]
fn a_flat_picture_paints_nothing() {
    let (w, h) = (32, 32);
    let flat = vec![[100, 100, 100, 255]; (w * h) as usize];
    assert!(
        !reference(&flat, w, h, &[[0, 0, w, h]], &[])
            .iter()
            .any(|&m| m)
    );
}

#[test]
fn outside_the_rectangles_nothing_paints() {
    let (w, h) = (96, 64);
    let marks = reference(&halves(w, h), w, h, &[[10, 10, 40, 50]], &[]);
    for (i, &m) in marks.iter().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        if m {
            assert!((10..40).contains(&x) && (10..50).contains(&y));
        }
    }
    assert!(marks.iter().any(|&m| m));
}

/// Two tiles of one soft wave, one at 1:1 and one magnified twice:
/// each takes its own zoom's level, so the magnified one paints the
/// wave, which at 1:1 is under the level.
#[test]
fn each_rectangle_has_its_own_level() {
    let (w, h) = (96u32, 64u32);
    let px: Vec<[u8; 4]> = (0..w * h)
        .map(|i| {
            let x = (i % w) as f32;
            let v = (125.0 + WAVE * (x * 0.7).sin()) as u8;
            [v, v, v, 255]
        })
        .collect();
    let soft = |zooms: &[f32]| {
        let marks = reference(&px, w, h, &[[0, 0, w / 2, h], [w / 2, 0, w, h]], zooms);
        [(4, w / 2 - 4), (w / 2 + 4, w - 4)].map(|(x0, x1)| {
            (0..h)
                .flat_map(|y| (x0..x1).map(move |x| (y * w + x) as usize))
                .filter(|&i| marks[i])
                .count()
        })
    };
    let [one, two] = soft(&[1.0, 2.0]);
    assert_eq!(one, 0, "the tile at 1:1");
    assert!(two > 0, "the tile at 2x");
}

/// The soft wave's spread in eight-bit codes: under the level at
/// 1:1, over it at 2x.
const WAVE: f32 = 24.0;

/// A random texture of strong contrast, linear light, `w` by `h`,
/// smoothed by a Gaussian of `sigma` pixels: a lens's sharpest at
/// under a pixel, a missed focus at a few.
fn texture(w: usize, h: usize, sigma: f32, seed: u64) -> Vec<f32> {
    let mut s = seed;
    let plane: Vec<f32> = (0..w * h)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            0.03 + 0.5 * ((s >> 11) as f64 / (1u64 << 53) as f64) as f32
        })
        .collect();
    gaussian(&plane, w, h, sigma)
}

/// A grey plane in linear light, eight bits.
fn grey(plane: &[f32]) -> Vec<[u8; 4]> {
    encoded(&[plane.to_vec(), plane.to_vec(), plane.to_vec()])
}

/// The share of `marks` set over the columns `x0..x1` of a `w` wide
/// picture.
fn share(marks: &[bool], w: usize, x0: usize, x1: usize) -> f64 {
    let h = marks.len() / w;
    let n = (0..h)
        .flat_map(|y| (x0..x1).map(move |x| y * w + x))
        .filter(|&i| marks[i])
        .count();
    n as f64 / ((x1 - x0) * h) as f64
}

/// A frame with real focus paints its focus, and not its missed
/// focus beside it.
#[test]
fn a_sharp_frame_paints_its_focus_and_not_its_missed_focus() {
    let (w, h) = (192usize, 128usize);
    // The texture's left half sharp, its right half a missed focus.
    let sharp = texture(w, h, 0.7, 7);
    let soft = texture(w, h, 4.0, 7);
    let plane: Vec<f32> = (0..w * h)
        .map(|i| if i % w < w / 2 { sharp[i] } else { soft[i] })
        .collect();
    let px = grey(&plane);
    let rect = [[0, 0, w as u32, h as u32]];
    let floored = reference(&px, w as u32, h as u32, &rect, &[1.0]);
    assert!(share(&floored, w, 4, w / 2 - 4) > 0.2);
    assert_eq!(share(&floored, w, w / 2 + 6, w), 0.0);
}

/// The same texture, every part of it a missed focus: its least
/// soft parts have a measure (any level above nothing paints them),
/// and the floor paints nothing.
#[test]
fn a_frame_with_nothing_in_focus_is_not_painted() {
    let (w, h) = (192u32, 128u32);
    for sigma in [3.0f32, 4.0] {
        let px = grey(&texture(w as usize, h as usize, sigma, 11));
        let rect = [[0, 0, w, h]];
        let relative = marks(&px, w, h, &rect, &[1]);
        assert!(relative.iter().any(|&m| m), "sigma {sigma}: no measure");
        let floored = reference(&px, w, h, &rect, &[1.0]);
        assert!(!floored.iter().any(|&m| m), "sigma {sigma}: painted");
    }
}

/// A flat grey under noise, a high ISO's grain at a few codes,
/// mid-grey and dark: nothing paints. The grain is smoothed by a
/// Gaussian of under a pixel first, as the demosaic correlates a
/// developed frame's neighbors: grain independent at every pixel
/// measures far louder than a developed frame's
/// ([`a_blurred_frame_under_grain_is_not_painted`] takes it too).
#[test]
fn flat_noise_is_not_painted() {
    let (w, h) = (256usize, 256usize);
    let mut s = 3u64;
    let mut u = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f64 / (1u64 << 53) as f64
    };
    for level in [118.0f32, 50.0] {
        let grain: Vec<f32> = (0..w * h)
            .map(|_| {
                let (a, b) = (u().max(1e-12), u());
                ((-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32
            })
            .collect();
        let grain = gaussian(&grain, w, h, NOISE_SMOOTHING);
        let px: Vec<[u8; 4]> = grain
            .iter()
            .map(|n| {
                let v = (level + NOISE_CODES * n).round().clamp(0.0, 255.0) as u8;
                [v, v, v, 255]
            })
            .collect();
        let rect = [[0, 0, w as u32, h as u32]];
        assert!(
            marks(&px, w as u32, h as u32, &rect, &[1])
                .iter()
                .any(|&m| m),
            "{level}: no measure"
        );
        let floored = reference(&px, w as u32, h as u32, &rect, &[1.0]);
        assert!(
            !floored.iter().any(|&m| m),
            "{level}: painted, the grain's top at {}",
            top(&px, w, h)
        );
    }
}

/// A developed frame's grain at three ISOs, as eight-bit codes of
/// spread and the sigma of the Gaussian that correlates neighbors
/// (the demosaic's and the noise reduction's): ISO 250 about a code,
/// nearly independent at each pixel; ISO 800 two; ISO 3200 four,
/// smoothed more by the develop's noise reduction.
const GRAINS: [(&str, f32, f32); 3] = [
    ("ISO 250", 1.0, 0.5),
    ("ISO 800", 2.0, 0.6),
    ("ISO 3200", 4.0, 0.8),
];

/// A linear plane shown in eight bits with a grain of `codes`
/// spread, correlated by a Gaussian of `sigma`, added to the
/// encoded values as a developed frame's grain is.
fn grained(plane: &[f32], w: usize, h: usize, codes: f32, sigma: f32, seed: u64) -> Vec<[u8; 4]> {
    let mut s = seed.max(1);
    let mut u = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f64 / (1u64 << 53) as f64
    };
    let white: Vec<f32> = (0..w * h)
        .map(|_| {
            let (a, b) = (u().max(1e-12), u());
            ((-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32
        })
        .collect();
    let field = gaussian(&white, w, h, sigma);
    // Back to a spread of one, so `codes` is the grain's spread
    // whatever its smoothing.
    let spread = (field.iter().map(|v| v * v).sum::<f32>() / field.len() as f32).sqrt();
    grey(plane)
        .iter()
        .zip(&field)
        .map(|(p, n)| {
            let v = (p[0] as f32 + codes * n / spread).round().clamp(0.0, 255.0) as u8;
            [v, v, v, 255]
        })
        .collect()
}

/// The zooms a frame is shown at past its 1:1 as well: 1:1, then
/// twice and four times, by the bilinear and as blocks (Actual
/// pixels).
const SHOWN: [(f32, bool); 5] = [
    (1.0, false),
    (2.0, false),
    (2.0, true),
    (4.0, false),
    (4.0, true),
];

/// Eight-bit pixels `w` by `h` shown `z` times, a whole zoom, as the
/// view draws past 1:1: the bilinear between the pixels' centers in
/// linear light, or each pixel a block.
fn magnified(px: &[[u8; 4]], w: usize, h: usize, z: usize, blocks: bool) -> Vec<[u8; 4]> {
    if z == 1 {
        return px.to_vec();
    }
    let lin = linear_planes(px);
    let (vw, vh) = (w * z, h * z);
    let planes: [Vec<f32>; 3] = std::array::from_fn(|c| {
        (0..vw * vh)
            .map(|i| {
                let (x, y) = (i % vw, i / vw);
                if blocks {
                    return lin[c][(y / z) * w + x / z];
                }
                let fx = ((x as f32 + 0.5) / z as f32 - 0.5).max(0.0);
                let fy = ((y as f32 + 0.5) / z as f32 - 0.5).max(0.0);
                let (ix, iy) = (fx as usize, fy as usize);
                let (tx, ty) = (fx - ix as f32, fy - iy as f32);
                let at =
                    |dx: usize, dy: usize| lin[c][(iy + dy).min(h - 1) * w + (ix + dx).min(w - 1)];
                (at(0, 0) * (1.0 - tx) + at(1, 0) * tx) * (1.0 - ty)
                    + (at(0, 1) * (1.0 - tx) + at(1, 1) * tx) * ty
            })
            .collect()
    });
    encoded(&planes)
}

/// The paint of a frame `w` by `h` shown at `zoom` (a whole one),
/// as blocks or not, as the window paints it; and the view's width.
fn painted_at(px: &[[u8; 4]], w: usize, h: usize, zoom: f32, blocks: bool) -> (Vec<bool>, usize) {
    let z = zoom as usize;
    let big = magnified(px, w, h, z, blocks);
    let (vw, vh) = ((w * z) as u32, (h * z) as u32);
    let m = reference_shown(&big, vw, vh, &[[0, 0, vw, vh]], &[(zoom, blocks)]);
    (m, w * z)
}

/// A frame blurred throughout, a missed focus of 2 to 4 pixels,
/// under the grain of ISO 250 to 3200, shown at 1:1 with every
/// display pixel a frame pixel and magnified past it, by the
/// bilinear and as blocks: nothing paints. The grain's Laplacian is
/// loudest at 1:1 (the view half a pixel off it reads each pixel as
/// the mean of four and hides most of it), and an eight-bit code
/// of grain independent at each pixel reaches the Laplacian's
/// energy of a sharp edge's foot (issue 513); as blocks, past 1:1,
/// each grain is a block's edge, which the smoothing no longer
/// averages with its neighbors'.
#[test]
fn a_blurred_frame_under_grain_is_not_painted() {
    let (w, h) = (96usize, 64usize);
    for sigma in [2.0f32, 3.0, 4.0] {
        let plane = texture(w, h, sigma, 13);
        for (k, &(iso, codes, smooth)) in GRAINS.iter().enumerate() {
            let px = grained(&plane, w, h, codes, smooth, 21 + k as u64);
            for (zoom, blocks) in SHOWN {
                let (m, vw) = painted_at(&px, w, h, zoom, blocks);
                let painted = share(&m, vw, 0, vw);
                assert!(
                    painted <= 1e-3,
                    "blur {sigma}, {iso}, {zoom}x{}: {:.2}% painted",
                    if blocks { " blocks" } else { "" },
                    painted * 100.0
                );
            }
        }
    }
}

/// A sharp region beside a blurred one, both under each ISO's
/// grain, at 1:1 and magnified past it, by the bilinear and as
/// blocks: the sharp one paints and the blurred one does not.
#[test]
fn a_sharp_region_paints_beside_a_blurred_one_under_grain() {
    let (w, h) = (96usize, 64usize);
    let sharp = texture(w, h, 0.7, 17);
    let soft = texture(w, h, 3.0, 17);
    let plane: Vec<f32> = (0..w * h)
        .map(|i| if i % w < w / 2 { sharp[i] } else { soft[i] })
        .collect();
    for (k, &(iso, codes, smooth)) in GRAINS.iter().enumerate() {
        let px = grained(&plane, w, h, codes, smooth, 31 + k as u64);
        for (zoom, blocks) in SHOWN {
            let (m, vw) = painted_at(&px, w, h, zoom, blocks);
            let z = zoom as usize;
            let edge = 4 * z;
            let (left, right) = (
                share(&m, vw, edge, vw / 2 - edge),
                share(&m, vw, vw / 2 + 6 * z, vw),
            );
            let at = format!("{iso}, {zoom}x{}", if blocks { " blocks" } else { "" });
            // As blocks the paint keeps to the blocks' edges, their
            // insides flat: at 4x a share of a few percent.
            let least = if blocks { 0.02 } else { 0.2 };
            assert!(left > least, "{at}: the sharp half {:.1}%", left * 100.0);
            assert!(
                right <= 1e-3,
                "{at}: the blurred half {:.2}%",
                right * 100.0
            );
        }
    }
}

/// What paints at a pixel is the picture's there and not the rest
/// of the view's: two views of one scene, one with a sharp patch in
/// it and one without, paint their overlap alike, but for the
/// smoothing's reach of each view's edge.
#[test]
fn the_paint_at_a_pixel_does_not_depend_on_the_rest_of_the_view() {
    let (w, h) = (240usize, 128usize);
    // A sharp patch on the left, a detail a little soft in the
    // middle, a missed focus on the right, all under ISO 800's
    // grain.
    let sharp = texture(w, h, 0.6, 3);
    let middling = texture(w, h, 0.9, 4);
    let soft = texture(w, h, 3.0, 5);
    let plane: Vec<f32> = (0..w * h)
        .map(|i| match i % w {
            x if x < w / 3 => sharp[i],
            x if x < 2 * w / 3 => middling[i],
            _ => soft[i],
        })
        .collect();
    let (_, codes, smooth) = GRAINS[1];
    let px = grained(&plane, w, h, codes, smooth, 41);
    let (wu, hu) = (w as u32, h as u32);
    let all = reference(&px, wu, hu, &[[0, 0, wu, hu]], &[1.0]);
    // The view panned right of the sharp patch.
    let x0 = w as u32 / 3 + 2;
    let part = reference(&px, wu, hu, &[[x0, 0, wu, hu]], &[1.0]);
    let reach = (RADIUS + 2) as u32;
    let mut differ = 0;
    let mut painted = 0;
    for y in reach..hu - reach {
        for x in x0 + reach..wu - reach {
            let i = (y * wu + x) as usize;
            differ += usize::from(all[i] != part[i]);
            painted += usize::from(part[i]);
        }
    }
    assert!(painted > 0, "the middle paints");
    assert_eq!(differ, 0, "{differ} pixels of the overlap differ");
}

/// The log2 energy at a picture's 99.5th percentile.
fn top(px: &[[u8; 4]], w: usize, h: usize) -> f32 {
    let m = map(px, w as u32, h as u32, &[[0, 0, w as u32, h as u32]]);
    let mut logs: Vec<f32> = m.iter().map(|&e| e.max(1e-30).log2()).collect();
    logs.sort_by(f32::total_cmp);
    logs[((logs.len() - 1) as f64 * 0.995) as usize]
}

/// The grain of [`flat_noise_is_not_painted`]: its spread in
/// eight-bit codes before the smoothing, and the smoothing's sigma.
/// About a developed ISO 1000 frame's dark sky's. Its map's top is
/// -7.3 at mid-grey and -6.7 at code 50; twice the grain reaches
/// -5.3 at mid-grey, still under the floor.
const NOISE_CODES: f32 = 3.0;
const NOISE_SMOOTHING: f32 = 0.8;

/// One scene, a sharp texture, a missed focus of it, and a flat
/// grey, shown at 1:1 and magnified twice by the bilinear, as the
/// view draws past 1:1: each part paints at both or at neither.
#[test]
fn the_floor_paints_the_same_parts_at_two_zooms() {
    let (w, h) = (120usize, 64usize);
    let sharp = texture(w, h, 0.7, 5);
    let soft = texture(w, h, 4.0, 5);
    let third = w / 3;
    let scene: Vec<f32> = (0..w * h)
        .map(|i| match i % w / third {
            0 => sharp[i],
            1 => soft[i],
            _ => 0.18,
        })
        .collect();
    let parts = |z: usize| {
        let (vw, vh) = (w * z, h * z);
        let shown: Vec<f32> = (0..vw * vh)
            .map(|i| {
                let (x, y) = (i % vw, i / vw);
                let fx = ((x as f32 + 0.5) / z as f32 - 0.5).max(0.0);
                let fy = ((y as f32 + 0.5) / z as f32 - 0.5).max(0.0);
                let (ix, iy) = (fx as usize, fy as usize);
                let (tx, ty) = (fx - ix as f32, fy - iy as f32);
                let at =
                    |dx: usize, dy: usize| scene[(iy + dy).min(h - 1) * w + (ix + dx).min(w - 1)];
                (at(0, 0) * (1.0 - tx) + at(1, 0) * tx) * (1.0 - ty)
                    + (at(0, 1) * (1.0 - tx) + at(1, 1) * tx) * ty
            })
            .collect();
        let m = reference(
            &grey(&shown),
            vw as u32,
            vh as u32,
            &[[0, 0, vw as u32, vh as u32]],
            &[z as f32],
        );
        // Each part clear of the seams by the smoothing's reach.
        let edge = (RADIUS + 2) * z;
        (0..3)
            .map(|k| share(&m, vw, k * third * z + edge, (k + 1) * third * z - edge))
            .collect::<Vec<_>>()
    };
    let (one, two) = (parts(1), parts(2));
    assert!(one[0] > 0.2 && two[0] > 0.2, "{one:?} {two:?}");
    assert_eq!((one[1], one[2]), (0.0, 0.0), "{one:?}");
    assert_eq!((two[1], two[2]), (0.0, 0.0), "{two:?}");
}

/// The floor's bin: [`FLOOR`] to 1:1 and below, falling past it
/// to [`FLOOR_LOWEST`] by the bilinear, and as blocks by
/// [`BLOCKS_FALL`] at twice and no further.
#[test]
fn the_floor_falls_past_1_to_1() {
    let at = |level: f32| ((level - LOW) * STEPS) as u32;
    for blocks in [false, true] {
        assert_eq!(floor_bin(0.25, blocks), at(FLOOR));
        assert_eq!(floor_bin(1.0, blocks), at(FLOOR));
        assert_eq!(floor_bin(f32::NAN, blocks), at(FLOOR));
    }
    // An octave of energy at 2^(1/4).
    let quarter = 2f32.powf(0.25);
    assert_eq!(floor_bin(quarter, false), at(FLOOR - FLOOR_FALL / 4.0));
    let b = floor_bin(1.5, false);
    assert!(b < at(FLOOR) && b > at(FLOOR - FLOOR_FALL));
    assert_eq!(floor_bin(2.0, false), at(FLOOR - FLOOR_FALL));
    let lowest = ((FLOOR - FLOOR_LOWEST) / FLOOR_FALL).exp2();
    assert!(floor_bin(lowest * 0.95, false) > at(FLOOR_LOWEST));
    assert_eq!(floor_bin(lowest * 1.05, false), at(FLOOR_LOWEST));
    assert_eq!(floor_bin(16.0, false), at(FLOOR_LOWEST));
    // As blocks: down by its fall at twice, and held there.
    assert_eq!(floor_bin(2.0, true), at(FLOOR - BLOCKS_FALL));
    assert_eq!(floor_bin(4.0, true), at(FLOOR - BLOCKS_FALL));
    assert_eq!(floor_bin(16.0, true), at(FLOOR - BLOCKS_FALL));
}

/// Paints the PNGs of `GREYCARD_PEAKING_DIR` into `painted/` under
/// it as the window would show them in a 2560 by 1440 view, for
/// tuning [`FLOOR`] by eye: at Fit (`name-fit.png`) and at 1:1
/// about the frame's sharpest part (`name-1.png`).
#[test]
#[ignore = "a tuning aid over pictures on disk, not a test"]
fn paint_a_folder() {
    let Some(dir) = std::env::var_os("GREYCARD_PEAKING_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let out = dir.join("painted");
    std::fs::create_dir_all(&out).unwrap();
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .collect();
    paths.sort();
    for path in paths {
        let img = image::open(&path).unwrap().to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let px: Vec<[u8; 4]> = img.pixels().map(|p| p.0).collect();
        let lin = linear_planes(&px);
        let whole = map(
            &px,
            w as u32,
            h as u32,
            &[[1, 1, w as u32 - 1, h as u32 - 1]],
        );
        let middle = middle_of(&whole, w, h);
        drop(whole);
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let fit = (WINDOW.0 as f32 / w as f32).min(WINDOW.1 as f32 / h as f32);
        for (label, zoom) in [("fit", fit), ("1", 1.0)] {
            let (mut shown, (vw, vh), rect) =
                view_of(&lin, (w, h), zoom, false, label == "fit", middle, WINDOW);
            let marks = reference(&shown, vw as u32, vh as u32, &[rect], &[zoom]);
            let n = marks.iter().filter(|&&m| m).count();
            let all = ((rect[2] - rect[0]) * (rect[3] - rect[1])) as f64;
            println!("{name} {label}: {:.2}% painted", n as f64 * 100.0 / all);
            for (p, &m) in shown.iter_mut().zip(&marks) {
                if m {
                    *p = [
                        PAINT_FOR_TUNING[0],
                        PAINT_FOR_TUNING[1],
                        PAINT_FOR_TUNING[2],
                        255,
                    ];
                }
            }
            let mut out_img = image::RgbaImage::new(vw as u32, vh as u32);
            for (q, p) in out_img.pixels_mut().zip(&shown) {
                q.0 = *p;
            }
            out_img
                .save(out.join(format!("{name}-{label}.png")))
                .unwrap();
        }
    }
}

const PAINT_FOR_TUNING: [u8; 3] = [60, 255, 40];

/// Linear light of an sRGB PNG's pixels, a plane a channel.
fn linear_planes(px: &[[u8; 4]]) -> [Vec<f32>; 3] {
    std::array::from_fn(|c| px.iter().map(|p| linear(p[c])).collect())
}

/// Eight-bit sRGB of linear planes.
fn encoded(planes: &[Vec<f32>; 3]) -> Vec<[u8; 4]> {
    let enc = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let e = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (e * 255.0).round() as u8
    };
    (0..planes[0].len())
        .map(|i| [enc(planes[0][i]), enc(planes[1][i]), enc(planes[2][i]), 255])
        .collect()
}

/// A Gaussian blur of `sigma` pixels, separable, clamped at the
/// border.
fn gaussian(plane: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    use rayon::prelude::*;
    let r = (3.0 * sigma).ceil() as isize;
    let k: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    let k: Vec<f32> = k.iter().map(|v| v / sum).collect();
    let mut rows = vec![0.0f32; w * h];
    rows.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
        for (x, o) in out.iter_mut().enumerate() {
            *o = (-r..=r)
                .map(|i| {
                    let xx = (x as isize + i).clamp(0, w as isize - 1) as usize;
                    plane[y * w + xx] * k[(i + r) as usize]
                })
                .sum();
        }
    });
    let mut out = vec![0.0f32; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, o)| {
        for (x, v) in o.iter_mut().enumerate() {
            *v = (-r..=r)
                .map(|i| {
                    let yy = (y as isize + i).clamp(0, h as isize - 1) as usize;
                    rows[yy * w + x] * k[(i + r) as usize]
                })
                .sum();
        }
    });
    out
}

/// The log2 energy at the quantiles of a picture's map, and the
/// share of it at or over `floors` (log2 energies), over the whole
/// picture.
fn spread(px: &[[u8; 4]], w: usize, h: usize, floors: &[f32]) -> String {
    let m = map(px, w as u32, h as u32, &[[0, 0, w as u32, h as u32]]);
    let mut logs: Vec<f32> = m.iter().map(|&e| e.max(1e-30).log2()).collect();
    logs.sort_by(f32::total_cmp);
    let q = |f: f64| logs[((logs.len() - 1) as f64 * f) as usize];
    let shares: Vec<String> = floors
        .iter()
        .map(|&f| {
            let n = logs.len() - logs.partition_point(|&v| v < f);
            format!("{:.2}%", n as f64 * 100.0 / logs.len() as f64)
        })
        .collect();
    format!(
        "q50 {:6.2} q90 {:6.2} q99 {:6.2} q99.5 {:6.2} q99.9 {:6.2} | over {floors:?}: {}",
        q(0.5),
        q(0.9),
        q(0.99),
        q(0.995),
        q(0.999),
        shares.join(" ")
    )
}

/// Writes a defocused copy of PNGs of `GREYCARD_PEAKING_DIR`, as
/// `GREYCARD_PEAKING_DEFOCUS` names them (`stem:radius,...`), beside
/// them as `stem-disc<radius>.png`: a disc blur of that radius in
/// linear light, a missed focus, with the frame's grain put back at
/// the spread its flattest blocks show, so the copy is a missed
/// focus shot at the same ISO and not a grainless one.
#[test]
#[ignore = "a tuning aid over pictures on disk, not a test"]
fn defocus_a_folder() {
    use rayon::prelude::*;
    let (Some(dir), Some(list)) = (
        std::env::var_os("GREYCARD_PEAKING_DIR"),
        std::env::var("GREYCARD_PEAKING_DEFOCUS").ok(),
    ) else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    // The spread of a luma's residual from its 3 by 3 mean, in
    // codes, over the flattest hundredth of its mid-tone blocks.
    let grain_of = |luma: &[f32], w: usize, h: usize| {
        let b = 16;
        let mut spreads: Vec<f32> = (1..h / b - 1)
            .flat_map(|by| (1..w / b - 1).map(move |bx| (bx, by)))
            .filter_map(|(bx, by)| {
                let (mut s, mut s2, mut mean) = (0.0f64, 0.0f64, 0.0f64);
                for y in by * b..(by + 1) * b {
                    for x in bx * b..(bx + 1) * b {
                        let mut m = 0.0;
                        for dy in 0..3 {
                            for dx in 0..3 {
                                m += luma[(y + dy - 1) * w + x + dx - 1];
                            }
                        }
                        let r = (luma[y * w + x] - m / 9.0) as f64;
                        s += r;
                        s2 += r * r;
                        mean += luma[y * w + x] as f64;
                    }
                }
                let n = (b * b) as f64;
                let mean = mean / n;
                (30.0..220.0)
                    .contains(&mean)
                    .then(|| ((s2 / n - (s / n).powi(2)).max(0.0)).sqrt() as f32)
            })
            .collect();
        spreads.sort_by(f32::total_cmp);
        spreads[spreads.len() / 100]
    };
    let luma_of = |px: &[[u8; 4]]| -> Vec<f32> {
        px.iter()
            .map(|p| 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32)
            .collect()
    };
    for item in list.split(',') {
        let (stem, r) = item.split_once(':').expect("stem:radius");
        // A stem names a file in the folder, never a path out of it:
        // the copy is written beside the input.
        assert!(
            !stem.is_empty()
                && !stem.contains(['/', '\\', std::path::MAIN_SEPARATOR])
                && !stem.contains(".."),
            "{stem:?} is not a file's stem"
        );
        let r: usize = r.parse().unwrap();
        let img = image::open(dir.join(format!("{stem}.png")))
            .unwrap()
            .to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let px: Vec<[u8; 4]> = img.pixels().map(|p| p.0).collect();
        let want = grain_of(&luma_of(&px), w, h);
        let lin = linear_planes(&px);
        // The disc: each row of it a run of a row's running sums.
        let half: Vec<usize> = (0..=r)
            .map(|dy| (((r * r - dy * dy) as f32).sqrt()) as usize)
            .collect();
        let disc = |plane: &[f32]| -> Vec<f32> {
            let sums: Vec<Vec<f64>> = plane
                .par_chunks(w)
                .map(|row| {
                    let mut s = vec![0.0f64; w + 1];
                    for (x, &v) in row.iter().enumerate() {
                        s[x + 1] = s[x] + v as f64;
                    }
                    s
                })
                .collect();
            let mut out = vec![0.0f32; w * h];
            out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                for (x, o) in row.iter_mut().enumerate() {
                    let (mut s, mut n) = (0.0f64, 0usize);
                    for dy in -(r as i64)..=r as i64 {
                        let yy = y as i64 + dy;
                        if yy < 0 || yy >= h as i64 {
                            continue;
                        }
                        let k = half[dy.unsigned_abs() as usize];
                        let (lo, hi) = (x.saturating_sub(k), (x + k).min(w - 1));
                        s += sums[yy as usize][hi + 1] - sums[yy as usize][lo];
                        n += hi + 1 - lo;
                    }
                    *o = (s / n as f64) as f32;
                }
            });
            out
        };
        let soft: [Vec<f32>; 3] = std::array::from_fn(|c| disc(&lin[c]));
        let mut out = encoded(&soft);
        // The grain: a field correlated as a demosaic leaves it,
        // scaled so its residual is the frame's.
        let mut s = 0x9e37_79b9_u64 ^ r as u64;
        let mut u = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        let white: Vec<f32> = (0..w * h)
            .map(|_| {
                let (a, b) = (u().max(1e-12), u());
                ((-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32
            })
            .collect();
        let field = gaussian(&white, w, h, 0.6);
        let field_px: Vec<[u8; 4]> = field
            .iter()
            .map(|v| {
                let c = (128.0 + 20.0 * v).round().clamp(0.0, 255.0) as u8;
                [c, c, c, 255]
            })
            .collect();
        let gain = want / grain_of(&luma_of(&field_px), w, h) * 20.0;
        for (p, n) in out.iter_mut().zip(&field) {
            for v in &mut p[..3] {
                *v = (*v as f32 + gain * n).round().clamp(0.0, 255.0) as u8;
            }
        }
        println!("{stem}: disc {r}, grain residual {want:.2} codes, field gain {gain:.2}");
        let mut img = image::RgbaImage::new(w as u32, h as u32);
        for (q, p) in img.pixels_mut().zip(&out) {
            q.0 = *p;
        }
        img.save(dir.join(format!("{stem}-disc{r}.png"))).unwrap();
    }
}

/// The window a view is measured in, display pixels.
const WINDOW: (usize, usize) = (2560, 1440);

/// A view of a frame (linear planes, `w` by `h`) as the window
/// draws it: `zoom` target pixels a frame pixel, the frame's origin
/// on a whole target pixel `origin`, into a target `size`; below
/// 1:1 a square of bilinear taps a target pixel (the shader's
/// minify), above it one bilinear tap or, with `blocks`, the frame
/// pixel itself. Pixels off the frame are black. Its rectangle, a
/// pixel in from the frame's edges, comes with it.
fn drawn(
    lin: &[Vec<f32>; 3],
    (w, h): (usize, usize),
    zoom: f32,
    blocks: bool,
    origin: (i64, i64),
    (vw, vh): (usize, usize),
) -> (Vec<[u8; 4]>, Rect) {
    use rayon::prelude::*;
    let n = if zoom < 1.0 {
        ((1.0 / zoom).ceil() as usize).min(4)
    } else {
        1
    };
    let bil = |c: usize, x: f32, y: f32| {
        let (gx, gy) = (x - 0.5, y - 0.5);
        let (lx, ly) = (gx.floor(), gy.floor());
        let (fx, fy) = (gx - lx, gy - ly);
        let at = |i: f32, j: f32| {
            let i = (i as i64).clamp(0, w as i64 - 1) as usize;
            let j = (j as i64).clamp(0, h as i64 - 1) as usize;
            lin[c][j * w + i]
        };
        (at(lx, ly) * (1.0 - fx) + at(lx + 1.0, ly) * fx) * (1.0 - fy)
            + (at(lx, ly + 1.0) * (1.0 - fx) + at(lx + 1.0, ly + 1.0) * fx) * fy
    };
    let mut planes: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.0f32; vw * vh]);
    for (c, plane) in planes.iter_mut().enumerate() {
        plane.par_chunks_mut(vw).enumerate().for_each(|(ty, row)| {
            for (tx, o) in row.iter_mut().enumerate() {
                let qx = (tx as f32 + 0.5 - origin.0 as f32) / zoom;
                let qy = (ty as f32 + 0.5 - origin.1 as f32) / zoom;
                if qx < 0.0 || qy < 0.0 || qx >= w as f32 || qy >= h as f32 {
                    continue;
                }
                *o = if blocks && zoom > 1.0 {
                    lin[c][qy as usize * w + qx as usize]
                } else {
                    let mut s = 0.0;
                    for j in 0..n {
                        for i in 0..n {
                            let dx = ((i as f32 + 0.5) / n as f32 - 0.5) / zoom;
                            let dy = ((j as f32 + 0.5) / n as f32 - 0.5) / zoom;
                            s += bil(c, qx + dx, qy + dy);
                        }
                    }
                    s / (n * n) as f32
                };
            }
        });
    }
    let edge = |o: i64, t: usize, at: f32| {
        ((o as f32 + at * zoom - 0.5).ceil()).clamp(0.0, t as f32) as u32
    };
    let rect = [
        edge(origin.0, vw, 0.0) + 1,
        edge(origin.1, vh, 0.0) + 1,
        edge(origin.0, vw, w as f32).saturating_sub(1),
        edge(origin.1, vh, h as f32).saturating_sub(1),
    ];
    (encoded(&planes), rect)
}

/// The middle of a frame's views: the middle of its sharpest block
/// of 512 by the map `whole` at 1:1, held a window's half in from
/// its edges.
fn middle_of(whole: &[f32], w: usize, h: usize) -> (usize, usize) {
    let b = 512usize;
    let mut best = (0.0f64, (w / 2, h / 2));
    for by in 0..h / b {
        for bx in 0..w / b {
            let mut s = 0.0f64;
            for y in by * b..(by + 1) * b {
                s += whole[y * w + bx * b..y * w + (bx + 1) * b]
                    .iter()
                    .map(|&e| e as f64)
                    .sum::<f64>();
            }
            if s > best.0 {
                best = (s, (bx * b + b / 2, by * b + b / 2));
            }
        }
    }
    let (cx, cy) = best.1;
    (
        cx.clamp(
            WINDOW.0 / 2,
            w.saturating_sub(WINDOW.0 / 2).max(WINDOW.0 / 2),
        ),
        cy.clamp(
            WINDOW.1 / 2,
            h.saturating_sub(WINDOW.1 / 2).max(WINDOW.1 / 2),
        ),
    )
}

/// A view of a frame as the window draws it ([`drawn`]): the whole
/// frame at `zoom` with `whole`, else a `window` about `middle`;
/// its pixels, its size, and its rectangle.
fn view_of(
    lin: &[Vec<f32>; 3],
    (w, h): (usize, usize),
    zoom: f32,
    blocks: bool,
    whole: bool,
    middle: (usize, usize),
    window: (usize, usize),
) -> (Vec<[u8; 4]>, (usize, usize), Rect) {
    let (vw, vh, origin) = if whole {
        let size = |f: usize| (f as f32 * zoom).round() as usize;
        (size(w), size(h), (0, 0))
    } else {
        let o = |t: usize, c: usize| (t as f32 / 2.0 - c as f32 * zoom + 0.5).floor() as i64;
        (
            window.0,
            window.1,
            (o(window.0, middle.0), o(window.1, middle.1)),
        )
    };
    let (px, rect) = drawn(lin, (w, h), zoom, blocks, origin, (vw, vh));
    (px, (vw, vh), rect)
}

/// The counts of a map's bins inside `rect`.
fn counts_in(m: &[f32], width: usize, rect: Rect) -> Vec<u32> {
    let mut c = vec![0u32; BINS];
    for y in rect[1] as usize..rect[3] as usize {
        for &e in &m[y * width + rect[0] as usize..y * width + rect[2] as usize] {
            c[bin(e) as usize] += 1;
        }
    }
    c
}

/// The map before the smoothing came in (the rule of §542 and
/// §869): the energy of the Laplacian of the log luminance itself.
fn unsmoothed_map(rgba: &[[u8; 4]], width: u32, height: u32, rect: Rect) -> Vec<f32> {
    let (w, h) = (width as usize, height as usize);
    let [x0, y0, x1, y1] = rect.map(|v| v as usize);
    let (rw, rh) = (x1 - x0, y1 - y0);
    let mut plane = Vec::with_capacity(rw * rh);
    for y in y0..y1 {
        plane.extend(
            rgba[y * w + x0..y * w + x1]
                .iter()
                .map(|&p| log_luminance(p)),
        );
    }
    let m = sharpness::of_plane(&plane, rw, rh, RADIUS);
    let mut out = vec![0.0f32; w * h];
    for (y, row) in m.chunks(rw).enumerate() {
        out[(y0 + y) * w + x0..(y0 + y) * w + x1].copy_from_slice(row);
    }
    out
}

/// The bin of the 99.5th percentile of `counts`, a picture's top.
fn top_bin(counts: &[u32]) -> u32 {
    let total: u32 = counts.iter().sum();
    let want = (total - total / 200).max(1);
    let mut seen = 0;
    for (k, &c) in counts.iter().enumerate() {
        seen += c;
        if seen >= want {
            return k as u32;
        }
    }
    counts.len() as u32 - 1
}

/// The log2 level of a bin's floor, for the printouts.
fn level_of(bin: u32) -> f32 {
    LOW + bin as f32 / STEPS
}

/// Measures the PNGs of `GREYCARD_PEAKING_DIR` as the window shows
/// them: at Fit in a 2560 by 1440 window, and at 1:1, 2x, and 4x
/// (the last two bilinear and with Actual pixels) in that window
/// about the frame's sharpest part; prints each view's map, the
/// whole frame's top at the view's zoom where it can be had, and
/// the share each rule paints. With `GREYCARD_PEAKING_DUMP` naming
/// a file, each view's counts of the smoothed and unsmoothed maps
/// go there a line each, for trying rules on.
#[test]
#[ignore = "a tuning aid over pictures on disk, not a test"]
fn measure_a_folder() {
    let Some(dir) = std::env::var_os("GREYCARD_PEAKING_DIR") else {
        return;
    };
    let floors = [
        -10.5f32, -9.0, -8.0, -7.0, -6.5, -6.0, -5.5, -5.0, -4.0, -3.0,
    ];
    let mut dump =
        std::env::var_os("GREYCARD_PEAKING_DUMP").map(|p| std::fs::File::create(p).unwrap());
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .collect();
    paths.sort();
    let csv = |c: &[u32]| {
        c.iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(",")
    };
    for path in paths {
        let img = image::open(&path).unwrap().to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let px: Vec<[u8; 4]> = img.pixels().map(|p| p.0).collect();
        let lin = linear_planes(&px);
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        println!("{name} {w}x{h}");
        // The whole frame at 1:1, and its sharpest block of 512, the
        // views' middle.
        let whole_rect = [1, 1, w as u32 - 1, h as u32 - 1];
        let whole = map(&px, w as u32, h as u32, &[whole_rect]);
        let whole_counts = counts_in(&whole, w, whole_rect);
        let (cx, cy) = middle_of(&whole, w, h);
        drop(whole);
        if let Some(f) = dump.as_mut() {
            use std::io::Write;
            writeln!(f, "{name}|whole 1|{w}|{h}|{}|", csv(&whole_counts)).unwrap();
        }
        println!(
            "  whole 1:1 top {:6.2}, middle at {cx},{cy}",
            level_of(top_bin(&whole_counts))
        );
        let fit = (WINDOW.0 as f32 / w as f32).min(WINDOW.1 as f32 / h as f32);
        let views: [(&str, f32, bool); 7] = [
            ("fit", fit, false),
            ("1", 1.0, false),
            ("2", 2.0, false),
            ("2 blocks", 2.0, true),
            ("4", 4.0, false),
            ("4 blocks", 4.0, true),
            ("sub2 1", 1.0, false),
        ];
        for (label, zoom, blocks) in views {
            let (vw, vh) = if label.starts_with("sub2") {
                (WINDOW.0 / 2, WINDOW.1 / 2)
            } else {
                WINDOW
            };
            let (shown, (vw, vh), rect) = view_of(
                &lin,
                (w, h),
                zoom,
                blocks,
                label == "fit",
                (cx, cy),
                (vw, vh),
            );
            let m = map(&shown, vw as u32, vh as u32, &[rect]);
            let smoothed = counts_in(&m, vw, rect);
            let raw = counts_in(
                &unsmoothed_map(&shown, vw as u32, vh as u32, rect),
                vw,
                rect,
            );
            let total: u32 = smoothed.iter().sum();
            let over: Vec<String> = floors
                .iter()
                .map(|&f| {
                    let from = ((f - LOW) * STEPS).floor() as usize;
                    let n: u32 = smoothed[from..].iter().sum();
                    format!("{:5.2}", n as f64 * 100.0 / total as f64)
                })
                .collect();
            println!(
                "  {label:9} top {:6.2} (unsmoothed {:6.2}) | % over {floors:?}: {}",
                level_of(top_bin(&smoothed)),
                level_of(top_bin(&raw)),
                over.join(" ")
            );
            if let Some(f) = dump.as_mut() {
                use std::io::Write;
                writeln!(
                    f,
                    "{name}|{label}|{vw}|{vh}|{}|{}",
                    csv(&smoothed),
                    csv(&raw)
                )
                .unwrap();
            }
        }
    }
    // A flat grey, mid and dark, under Gaussian noise of a few
    // eight-bit codes, as a high ISO's grain shows after the
    // develop's own noise reduction or without it.
    let (w, h) = (1024usize, 1024usize);
    let mut seed = 1u64;
    let mut normal = move || {
        // Box-Muller from a xorshift.
        let mut u = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let (a, b) = (u().max(1e-12), u());
        ((-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32
    };
    for level in [118u8, 60, 30] {
        for codes in [1.0f32, 2.0, 4.0, 8.0] {
            let px: Vec<[u8; 4]> = (0..w * h)
                .map(|_| {
                    let v = (level as f32 + codes * normal()).round().clamp(0.0, 255.0) as u8;
                    [v, v, v, 255]
                })
                .collect();
            println!(
                "noise {codes} codes at {level}: {}",
                spread(&px, w, h, &floors)
            );
        }
    }
}
