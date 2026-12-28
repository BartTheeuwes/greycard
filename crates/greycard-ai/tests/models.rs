//! Against the real models: set `GREYCARD_MODELS` to a store root that
//! holds them and run with `--ignored`.

use greycard_ai::{
    Fill, Mask, Prompt, Provider, Rgb8, Rgbf, SUBJECT, SUBJECT_WEBGPU, Sam, Store, Subject,
};

fn store() -> Option<Store> {
    std::env::var_os("GREYCARD_MODELS").map(Store::at)
}

/// A dark red disc on light grey, `w`×`h`, centered at (cx, cy) in
/// fractions with radius `r` of the width.
fn disc(w: usize, h: usize, cx: f32, cy: f32, r: f32) -> Rgb8 {
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let dx = (x as f32 + 0.5) / w as f32 - cx;
            let dy = (y as f32 + 0.5) / w as f32 - cy * h as f32 / w as f32;
            if dx * dx + dy * dy < r * r {
                data.extend([150, 30, 30]);
            } else {
                data.extend([200, 200, 200]);
            }
        }
    }
    Rgb8::new(w, h, data)
}

fn mean_in(mask: &greycard_ai::Mask, inside: impl Fn(f32, f32) -> bool) -> f32 {
    let (mut sum, mut n) = (0.0, 0);
    for y in 0..mask.height {
        for x in 0..mask.width {
            let (u, v) = (
                (x as f32 + 0.5) / mask.width as f32,
                (y as f32 + 0.5) / mask.height as f32,
            );
            if inside(u, v) {
                sum += mask.at(x, y);
                n += 1;
            }
        }
    }
    sum / n as f32
}

#[test]
#[ignore]
fn the_subject_model_finds_a_disc() {
    let Some(store) = store() else { return };
    let image = disc(768, 512, 0.4, 0.5, 0.15);
    let t = std::time::Instant::now();
    let mut subject = Subject::load(&store, &Provider::available()).expect("load");
    println!(
        "subject loaded on {} in {:.2}s",
        subject.provider().name(),
        t.elapsed().as_secs_f64()
    );
    let t = std::time::Instant::now();
    let mask = subject.mask(&image).expect("mask");
    println!("subject mask in {:.2}s", t.elapsed().as_secs_f64());
    let disc_in = |u: f32, v: f32| {
        let (dx, dy) = (u - 0.4, (v - 0.5) * 512.0 / 768.0);
        dx * dx + dy * dy < 0.12 * 0.12
    };
    let disc_out = |u: f32, v: f32| {
        let (dx, dy) = (u - 0.4, (v - 0.5) * 512.0 / 768.0);
        dx * dx + dy * dy > 0.2 * 0.2
    };
    let (inside, outside) = (mean_in(&mask, disc_in), mean_in(&mask, disc_out));
    println!("subject: inside {inside:.3} outside {outside:.3}");
    assert!(inside > 0.7 && outside < 0.2);
}

/// The picture for comparing the two Subject files: the one named by
/// `GREYCARD_SUBJECT_PICTURE` (a PNG or JPEG, say a develop of a real
/// frame), else the disc.
fn subject_picture() -> Rgb8 {
    match std::env::var_os("GREYCARD_SUBJECT_PICTURE") {
        Some(path) => {
            let rgb = image::open(&path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.to_string_lossy()))
                .to_rgb8();
            Rgb8::new(rgb.width() as usize, rgb.height() as usize, rgb.into_raw())
        }
        None => disc(768, 512, 0.4, 0.5, 0.15),
    }
}

/// How far apart two mattes are: the largest difference, the mean,
/// and the share of pixels on different sides of one half.
fn matte_difference(a: &Mask, b: &Mask) -> (f32, f32, f32) {
    let n = a.data.len() as f32;
    let (mut max, mut sum, mut flips) = (0f32, 0f32, 0f32);
    for (x, y) in a.data.iter().zip(&b.data) {
        max = max.max((x - y).abs());
        sum += (x - y).abs();
        flips += ((*x > 0.5) != (*y > 0.5)) as u8 as f32;
    }
    (max, sum / n, flips / n)
}

/// Load `model` on `providers` and make its matte of `picture`, three
/// warm runs after the first; returns the matte and the provider.
fn subject_matte(
    store: &Store,
    model: &'static greycard_ai::Model,
    providers: &[Provider],
    picture: &Rgb8,
) -> (Mask, Provider) {
    let t = std::time::Instant::now();
    let mut subject = Subject::load_model(store, model, providers).unwrap_or_else(|e| {
        panic!(
            "{}: {e} (the WebGPU file is made by tools/ai/birefnet_webgpu.py rewrite, \
             into {}/{}/)",
            model.id,
            store.root().display(),
            model.id
        )
    });
    let load = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    let mut mask = subject.mask(picture).expect("mask");
    let first = t.elapsed().as_secs_f64();
    let mut warm = Vec::new();
    for _ in 0..3 {
        let t = std::time::Instant::now();
        mask = subject.mask(picture).expect("mask");
        warm.push(format!("{:.3}", t.elapsed().as_secs_f64()));
    }
    println!(
        "{} on {}: load {load:.2}s, first {first:.2}s, warm {}s",
        model.id,
        subject.provider().name(),
        warm.join(" ")
    );
    (mask, subject.provider())
}

/// The rewrite for WebGPU is the same function as the original: to
/// the bit on the CPU, and on WebGPU (where the build and the machine
/// offer it) within what fp16 on the card moves an edge.
#[test]
#[ignore]
fn the_webgpu_rewrite_answers_as_the_original() {
    let Some(store) = store() else { return };
    let picture = subject_picture();
    let (original, _) = subject_matte(&store, &SUBJECT, &[Provider::Cpu], &picture);
    let (rewrite, _) = subject_matte(&store, &SUBJECT_WEBGPU, &[Provider::Cpu], &picture);
    let (max, mean, flips) = matte_difference(&original, &rewrite);
    println!("CPU, original against rewrite: max {max:.3e}, mean {mean:.3e}, flips {flips:.3e}");
    assert!(
        max <= 1e-6,
        "the rewrite is not the same function on the CPU"
    );

    if !Provider::available().contains(&Provider::WebGpu) {
        println!("no WebGPU here; the CPU comparison is the whole test");
        return;
    }
    let (gpu, provider) = subject_matte(&store, &SUBJECT_WEBGPU, &[Provider::WebGpu], &picture);
    assert_eq!(provider, Provider::WebGpu);
    let (max, mean, flips) = matte_difference(&original, &gpu);
    println!(
        "original on the CPU against the rewrite on WebGPU: max {max:.3}, mean {mean:.2e}, \
         {:.3}% of pixels across one half",
        flips * 100.0
    );
    // Measured on a 45 MP portrait: mean 4.3e-4, 0.03% across; the
    // differences are an edge moved by fp16, never a region.
    assert!(mean < 3e-3, "mean difference {mean}");
    assert!(flips < 2e-3, "{flips} of the pixels change sides");
}

#[test]
#[ignore]
fn sam_masks_the_disc_from_a_click_or_a_box() {
    let Some(store) = store() else { return };
    let image = disc(768, 512, 0.6, 0.45, 0.12);
    let t = std::time::Instant::now();
    let mut sam = Sam::load(&store, &Provider::available()).expect("load");
    let (e, d) = sam.providers();
    println!(
        "sam loaded on {}/{} in {:.2}s",
        e.name(),
        d.name(),
        t.elapsed().as_secs_f64()
    );
    let t = std::time::Instant::now();
    let embedding = sam.embed(&image).expect("embed");
    println!("embedded in {:.3}s", t.elapsed().as_secs_f64());
    let disc_in = |u: f32, v: f32| {
        let (dx, dy) = (u - 0.6, (v - 0.45) * 512.0 / 768.0);
        dx * dx + dy * dy < 0.1 * 0.1
    };
    let disc_out = |u: f32, v: f32| {
        let (dx, dy) = (u - 0.6, (v - 0.45) * 512.0 / 768.0);
        dx * dx + dy * dy > 0.16 * 0.16
    };
    let t = std::time::Instant::now();
    let (mask, score) = sam
        .decode(
            &embedding,
            &[Prompt::Point {
                x: 0.6,
                y: 0.45,
                positive: true,
            }],
        )
        .expect("decode");
    println!(
        "point decoded in {:.3}s, score {score:.2}",
        t.elapsed().as_secs_f64()
    );
    let (inside, outside) = (mean_in(&mask, disc_in), mean_in(&mask, disc_out));
    println!("point: inside {inside:.3} outside {outside:.3}");
    assert!(inside > 0.8 && outside < 0.1);

    let (mask, score) = sam
        .decode(
            &embedding,
            &[Prompt::Box {
                x0: 0.45,
                y0: 0.25,
                x1: 0.75,
                y1: 0.65,
            }],
        )
        .expect("decode");
    let (inside, outside) = (mean_in(&mask, disc_in), mean_in(&mask, disc_out));
    println!("box: inside {inside:.3} outside {outside:.3} score {score:.2}");
    assert!(inside > 0.8 && outside < 0.1);

    // Two boxes are two objects, joined; the second, on the flat
    // background, must not spoil the first. In one call the model
    // answered with a mask a box.
    let (mask, score) = sam
        .decode(
            &embedding,
            &[
                Prompt::Box {
                    x0: 0.45,
                    y0: 0.25,
                    x1: 0.75,
                    y1: 0.65,
                },
                Prompt::Box {
                    x0: 0.05,
                    y0: 0.05,
                    x1: 0.2,
                    y1: 0.2,
                },
            ],
        )
        .expect("decode two boxes");
    let inside = mean_in(&mask, disc_in);
    println!("two boxes: inside {inside:.3} score {score:.2}");
    assert!(inside > 0.8);

    // Boxes with clicks: the click in a box goes with it, the others
    // make an object of their own. In one call the decoder's reshape
    // failed on this.
    let (mask, score) = sam
        .decode(
            &embedding,
            &[
                Prompt::Box {
                    x0: 0.45,
                    y0: 0.25,
                    x1: 0.75,
                    y1: 0.65,
                },
                Prompt::Box {
                    x0: 0.05,
                    y0: 0.05,
                    x1: 0.2,
                    y1: 0.2,
                },
                Prompt::Point {
                    x: 0.6,
                    y: 0.45,
                    positive: true,
                },
                Prompt::Point {
                    x: 0.9,
                    y: 0.9,
                    positive: true,
                },
                Prompt::Point {
                    x: 0.3,
                    y: 0.9,
                    positive: false,
                },
            ],
        )
        .expect("decode boxes and clicks");
    let inside = mean_in(&mask, disc_in);
    println!("boxes and clicks: inside {inside:.3} score {score:.2}");
    assert!(inside > 0.8);

    // A click on the background, with the disc pushed away.
    let (mask, _) = sam
        .decode(
            &embedding,
            &[
                Prompt::Point {
                    x: 0.15,
                    y: 0.5,
                    positive: true,
                },
                Prompt::Point {
                    x: 0.6,
                    y: 0.45,
                    positive: false,
                },
            ],
        )
        .expect("decode");
    let inside = mean_in(&mask, disc_in);
    println!("background: disc {inside:.3}");
    assert!(inside < 0.2);
}

/// A red disc a fourteenth of a 24 MP frame across, off its middle, with
/// a bar of its own red running out of it: the Object mask's edge is far
/// narrower than that of SAM's answer on the whole frame and on the
/// disc's own, from a box or a click; and a right click on the bar takes
/// the bar away, or the end it is on where that is out of the box.
#[test]
#[ignore]
fn sam_masks_a_small_object_in_a_crop_of_its_own() {
    use greycard_ai::object::{self, OnPicture, Tuning, Views};
    use greycard_ai::{refine, sam::MASK, sam3};

    let Some(store) = store() else { return };
    let (w, h) = (6000usize, 4000usize);
    let (cx, cy, r) = (4300.0f32, 1300.0f32, 210.0f32);
    // The bar: from in the disc out to its right.
    let bar = |x: f32, y: f32| (cx..cx + 480.0).contains(&x) && (y - cy).abs() < 45.0;
    let scene = |with_bar: bool| {
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let on = (px - cx).hypot(py - cy) < r || (with_bar && bar(px, py));
                // A little texture, so the picture is not flat.
                let t = ((x * 7 + y * 13) % 11) as u8;
                data.extend(if on {
                    [150 + t, 30 + t, 30 + t]
                } else {
                    [110 + t, 122 + t, 104 + t]
                });
            }
        }
        Rgb8::new(w, h, data)
    };
    let mut sam = Sam::load(&store, &Provider::available()).expect("load");
    let raster = (2048usize, 1365usize);
    let texel = w as f32 / raster.0 as f32;
    let found = |sam: &mut Sam, picture: &Rgb8, prompts: &[Prompt]| {
        let mut sight = OnPicture {
            sam,
            subject: None,
            picture,
        };
        let t = Tuning::default();
        let found =
            object::find(&mut sight, &mut Views::default(), 0, prompts, (w, h), &t).expect("found");
        assert!(found.report.crops[0].is_some(), "{:?}", found.report);
        Mask::new(
            raster.0,
            raster.1,
            sam3::draw(&found.pieces, (w, h), raster),
        )
    };
    let whole = |sam: &mut Sam, picture: &Rgb8, prompts: &[Prompt]| {
        let preview = OnPicture {
            sam,
            subject: None,
            picture,
        }
        .preview();
        let e = sam.embed(&preview).expect("embed");
        let part = |p: &Prompt| match *p {
            Prompt::Point { x, y, positive } => Prompt::Point {
                x: x / w as f32,
                y: y / h as f32,
                positive,
            },
            Prompt::Box { x0, y0, x1, y1 } => Prompt::Box {
                x0: x0 / w as f32,
                y0: y0 / h as f32,
                x1: x1 / w as f32,
                y1: y1 / h as f32,
            },
        };
        let prompts: Vec<Prompt> = prompts.iter().map(part).collect();
        let (mask, _) = sam.decode(&e, &prompts).expect("decode");
        let (pw, ph) = (preview.width, preview.height);
        refine(&mask, &preview.luma(), pw, ph, pw / MASK, 1e-3).resampled(raster.0, raster.1)
    };
    // The mean distance over the disc's rim, in texels, the mask takes
    // from a tenth to nine tenths; and how far the half is off the rim.
    let edge = |m: &Mask| {
        let (mut wide, mut off, n) = (0.0f32, 0.0f32, 64);
        for k in 0..n {
            // Not where the bar leaves it.
            let a = (0.15 + 0.7 * (k as f32 + 0.5) / n as f32) * std::f32::consts::TAU;
            let at = |d: f32| {
                let (x, y) = (cx + (r + d) * a.cos(), cy + (r + d) * a.sin());
                m.at((x / texel) as usize, (y / texel) as usize)
            };
            let steps: Vec<f32> = (-150..150).map(|d| d as f32).collect();
            wide += steps
                .iter()
                .filter(|&&d| (0.1..0.9).contains(&at(d)))
                .count() as f32;
            let half = steps.iter().filter(|&&d| at(d) > 0.5).count() as f32 - 150.0;
            off += half.abs();
        }
        (wide / n as f32 / texel, off / n as f32 / texel)
    };
    let boxed = Prompt::Box {
        x0: cx - r - 15.0,
        y0: cy - r - 15.0,
        x1: cx + r + 15.0,
        y1: cy + r + 15.0,
    };
    let point = |x, y, positive| Prompt::Point { x, y, positive };
    let plain = scene(false);
    for (name, prompts) in [("box", [boxed]), ("click", [point(cx, cy, true)])] {
        let (before, after) = (
            edge(&whole(&mut sam, &plain, &prompts)),
            edge(&found(&mut sam, &plain, &prompts)),
        );
        println!(
            "{name}: edge on the whole frame {before:.2?}, in a crop {after:.2?} (texels wide, texels off)"
        );
        assert!(
            after.0 < 0.5 * before.0 && after.0 < 4.0,
            "{name}: {after:?}"
        );
        assert!(after.1 < 1.0, "{name}: {after:?}");
    }

    let barred = scene(true);
    let on_bar = |m: &Mask| {
        let y = (cy / texel) as usize;
        let of = |d: f32| ((cx + r + d) / texel) as usize;
        let row = &m.data[y * raster.0 + of(60.0)..y * raster.0 + of(240.0)];
        row.iter().sum::<f32>() / row.len() as f32
    };
    let on_disc = |m: &Mask| m.at(((cx - 0.5 * r) / texel) as usize, (cy / texel) as usize);
    // A box with most of the bar in it, so the mask takes the whole of
    // it with the disc, a click on the bar in the box, and one on the end
    // that is out of it.
    let cut = point(cx + r + 140.0, cy, false);
    let end = cx + r + 235.0;
    let loose = Prompt::Box {
        x0: cx - r - 40.0,
        y0: cy - r - 40.0,
        x1: cx + r + 200.0,
        y1: cy + r + 40.0,
    };
    let (before, after, out) = (
        found(&mut sam, &barred, &[loose]),
        found(&mut sam, &barred, &[loose, cut]),
        found(&mut sam, &barred, &[loose, point(end, cy, false)]),
    );
    let at_end = |m: &Mask| m.at((end / texel) as usize, (cy / texel) as usize);
    println!(
        "the bar: {:.2} then {:.2}; the disc {:.2}; the end: {:.2} then {:.2}",
        on_bar(&before),
        on_bar(&after),
        on_disc(&after),
        at_end(&before),
        at_end(&out)
    );
    assert!(on_bar(&before) > 0.5, "the bar is in, to be taken away");
    assert!(on_bar(&after) < 0.1 && on_disc(&after) > 0.9);
    assert!(at_end(&before) > 0.5 && at_end(&out) < 0.1 && on_disc(&out) > 0.9);
}

/// Fetches whatever of the SAM model is missing from the store at
/// `GREYCARD_MODELS`: the download and the hash check, live. Set
/// `GREYCARD_FETCH=1` as well to run it.
#[test]
#[ignore]
fn the_store_fetches_and_checks_a_model() {
    let Some(store) = store() else { return };
    if std::env::var_os("GREYCARD_FETCH").is_none() {
        return;
    }
    let mut reports = 0;
    store
        .fetch(&greycard_ai::SAM, |p| {
            reports += 1;
            assert!(p.done <= p.total.max(p.done));
        })
        .expect("fetch");
    assert!(store.have(&greycard_ai::SAM));
    let note = std::fs::read_to_string(store.dir(&greycard_ai::SAM).join("LICENSE.txt")).unwrap();
    assert!(note.contains("Apache-2.0"));
    println!("{reports} progress reports");
}

/// Fetches every denoiser tier missing from the store at
/// `GREYCARD_MODELS`, live from the published weights, and checks it
/// against the registry's hash. Set `GREYCARD_FETCH=1` as well to run
/// it.
#[test]
#[ignore]
fn the_store_fetches_every_denoiser_tier() {
    let Some(store) = store() else { return };
    if std::env::var_os("GREYCARD_FETCH").is_none() {
        return;
    }
    for (name, model) in greycard_ai::DENOISERS {
        store.fetch(model, |_| {}).expect(name);
        assert!(store.have(model), "{name} not in the store after the fetch");
        let note = std::fs::read_to_string(store.dir(model).join("LICENSE.txt")).unwrap();
        assert!(note.contains("GPL-3.0-or-later"), "{name}: {note}");
    }
}

#[test]
#[ignore]
fn the_fill_model_continues_stripes_through_a_hole() {
    let Some(store) = store() else { return };
    let n = 512usize;
    // Vertical stripes, 32 px wide, with a hole in the middle that
    // holds a flat grey, so the model cannot just hand the hole back.
    let mut data = Vec::with_capacity(n * n * 3);
    for y in 0..n {
        for x in 0..n {
            let v = if (x / 32) % 2 == 0 { 0.85 } else { 0.25 };
            if (200..312).contains(&x) && (200..312).contains(&y) {
                data.extend([0.5, 0.5, 0.5]);
            } else {
                data.extend([v, v * 0.9, v * 0.7]);
            }
        }
    }
    let image = Rgbf::new(n, n, data);
    let hole: Vec<f32> = (0..n * n)
        .map(|i| {
            let (x, y) = (i % n, i / n);
            if (200..312).contains(&x) && (200..312).contains(&y) {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    let t = std::time::Instant::now();
    let mut fill = Fill::load(&store, &Provider::available()).expect("load");
    println!(
        "fill loaded on {} in {:.2}s",
        fill.provider().name(),
        t.elapsed().as_secs_f64()
    );
    let t = std::time::Instant::now();
    let out = fill.fill(&image, &hole).expect("fill");
    println!("filled in {:.3}s", t.elapsed().as_secs_f64());
    // Outside the hole the picture comes back; inside, the stripes go on.
    let outside = (out.at(50, 50)[0] - image.at(50, 50)[0]).abs();
    let mut agree = 0;
    for y in 210..300 {
        for x in 210..300 {
            let want = (x / 32) % 2 == 0;
            if (out.at(x, y)[0] > 0.5) == want {
                agree += 1;
            }
        }
    }
    let agree = agree as f32 / (90.0 * 90.0);
    // The amplitude too: a blend with the blanked input would sit low.
    let (mut bright, mut dark, mut nb, mut nd) = (0.0f32, 0.0f32, 0, 0);
    for y in 210..300 {
        for x in 210..300 {
            if (x / 32) % 2 == 0 {
                bright += out.at(x, y)[0];
                nb += 1;
            } else {
                dark += out.at(x, y)[0];
                nd += 1;
            }
        }
    }
    let (bright, dark) = (bright / nb as f32, dark / nd as f32);
    println!(
        "outside error {outside:.3}, stripes agree {agree:.2}, bright {bright:.3} (0.85) dark {dark:.3} (0.25)"
    );
    assert!((bright - 0.85).abs() < 0.1 && (dark - 0.25).abs() < 0.1);
    assert!(outside < 0.1);
    assert!(agree > 0.8, "the stripes should continue: {agree}");
}

/// With `GREYCARD_FILL_DUMP` a directory holding `fill_in.png` and
/// `fill_hole.png` from the editor's dump: how much of the input shows
/// through the model's answer inside the hole. A diagnostic: a hole
/// that only half covers a thing gets that thing continued into it,
/// which correlates, so the bar is only that the answer is not the
/// input itself.
#[test]
#[ignore]
fn the_fill_does_not_show_its_input_through() {
    let Some(store) = store() else { return };
    let Some(dir) = std::env::var_os("GREYCARD_FILL_DUMP") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let input = image::open(dir.join("fill_in.png")).unwrap().into_rgb8();
    let hole = image::open(dir.join("fill_hole.png")).unwrap().into_luma8();
    let (w, h) = (input.width() as usize, input.height() as usize);
    let rgb = Rgbf::new(
        w,
        h,
        input.as_raw().iter().map(|&v| v as f32 / 255.0).collect(),
    );
    let mask: Vec<f32> = hole
        .as_raw()
        .iter()
        .map(|&v| if v > 0 { 1.0 } else { 0.0 })
        .collect();
    let mut fill = Fill::load(&store, &Provider::available()).expect("load");
    let out = fill
        .fill_window(&rgb, &mask, greycard_ai::fill::depth(&mask, w, h))
        .expect("fill")
        .image;
    // Correlation between input and output inside the hole, after
    // taking each one's mean out.
    let idx: Vec<usize> = (0..w * h).filter(|&i| mask[i] > 0.0).collect();
    let mean = |v: &dyn Fn(usize) -> f32| idx.iter().map(|&i| v(i)).sum::<f32>() / idx.len() as f32;
    let (mi, mo) = (mean(&|i| rgb.data[i * 3]), mean(&|i| out.data[i * 3]));
    let (mut num, mut di, mut dout) = (0.0f32, 0.0f32, 0.0f32);
    for &i in &idx {
        let (a, b) = (rgb.data[i * 3] - mi, out.data[i * 3] - mo);
        num += a * b;
        di += a * a;
        dout += b * b;
    }
    let corr = num / (di * dout).sqrt().max(1e-9);
    println!(
        "hole pixels {}, input/output correlation inside the hole {corr:.3}",
        idx.len()
    );
    let data: Vec<u8> = out
        .data
        .iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8)
        .collect();
    image::save_buffer(
        dir.join("fill_test_out.png"),
        &data,
        w as u32,
        h as u32,
        image::ExtendedColorType::Rgb8,
    )
    .unwrap();
    assert!(corr < 0.95, "the input came back: {corr}");
}

/// A field of `w`×`h`: a gentle color gradient under grain, as a
/// picture's sky or wall is, from a fixed seed.
fn grain_field(w: usize, h: usize) -> Rgbf {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut noise = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5
    };
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let base = [0.35 + 0.2 * u, 0.45 + 0.1 * v, 0.6 - 0.15 * u];
            let g = 0.08 * noise();
            data.extend(base.map(|b| b + g));
        }
    }
    Rgbf::new(w, h, data)
}

/// Each channel's mean, and the mean absolute difference between
/// horizontal neighbors (the grain), over the pixels `inside` picks.
fn stats(img: &Rgbf, inside: impl Fn(usize, usize) -> bool) -> ([f32; 3], f32) {
    let (mut mean, mut grain, mut n) = ([0.0f32; 3], 0.0f32, 0usize);
    for y in 0..img.height {
        for x in 0..img.width - 1 {
            if inside(x, y) && inside(x + 1, y) {
                let (a, b) = (img.at(x, y), img.at(x + 1, y));
                for c in 0..3 {
                    mean[c] += a[c];
                }
                grain += (a[1] - b[1]).abs();
                n += 1;
            }
        }
    }
    (mean.map(|m| m / n as f32), grain / n as f32)
}

/// At 1024, a hole 96 wide and 704 tall in a grained gradient, shallow
/// enough to be filled at the window's own pixels: what fills it keeps
/// the surround's color, where it is in the gradient, and some of its
/// grain, rather than a smear.
#[test]
#[ignore]
fn the_fill_at_1024_matches_the_holes_surround() {
    let Some(store) = store() else { return };
    let n = 1024usize;
    let image = grain_field(n, n);
    let (a, b) = (464usize, 560usize);
    let (top, bottom) = (160usize, 864usize);
    let in_hole = |x: usize, y: usize| (a..b).contains(&x) && (top..bottom).contains(&y);
    let hole: Vec<f32> = (0..n * n)
        .map(|i| if in_hole(i % n, i / n) { 1.0 } else { 0.0 })
        .collect();
    let mut fill = Fill::load(&store, &Provider::available()).expect("load");
    let t = std::time::Instant::now();
    let made = fill
        .fill_window(&image, &hole, greycard_ai::fill::depth(&hole, n, n))
        .expect("fill");
    println!(
        "filled {n}x{n} on {} at {} in {} tile(s), {:.3}s",
        fill.provider().name(),
        made.scale,
        made.tiles,
        t.elapsed().as_secs_f64()
    );
    assert_eq!(made.size, (n, n), "at the window's own pixels");
    let out = made.image;
    let ring = |x: usize, y: usize| {
        let d = |p: usize, lo: usize, hi: usize| {
            if p < lo {
                lo - p
            } else {
                p.saturating_sub(hi - 1)
            }
        };
        !in_hole(x, y) && d(x, a, b).max(d(y, top, bottom)) <= 48
    };
    let (want, want_grain) = stats(&image, ring);
    let (got, got_grain) = stats(&out, in_hole);
    println!("surround {want:.3?} grain {want_grain:.4}; fill {got:.3?} grain {got_grain:.4}");
    for c in 0..3 {
        assert!(
            (got[c] - want[c]).abs() < 0.03,
            "channel {c}: {} against {}",
            got[c],
            want[c]
        );
    }
    assert!(
        got_grain > 0.2 * want_grain,
        "a smear: grain {got_grain} against {want_grain}"
    );
    // Outside the hole, the picture.
    assert!((out.at(10, 10)[0] - image.at(10, 10)[0]).abs() < 1e-3);
}

/// A hole at a window's corner or along its edge, as a frame's own
/// corner gives, is filled with what is round it at all four of each:
/// the model's grey blot at its input's first pixel stays out of the
/// answer, at the picture's own pixels and taken down.
#[test]
#[ignore]
fn a_fill_at_a_corner_or_an_edge_has_no_blot() {
    let Some(store) = store() else { return };
    let mut fill = Fill::load(&store, &Provider::available()).expect("load");
    let (w, h) = (384usize, 384usize);
    let field = grain_field(w, h);
    let image = Rgbf::new(
        w,
        h,
        field.data.iter().map(|v| 0.9 + (v - 0.5) * 0.05).collect(),
    );
    let (r, b) = (w - 1, h - 1);
    type Hole = fn(usize, usize, usize, usize, usize) -> bool;
    let holes: [(&str, Hole); 8] = [
        ("top left", |x, y, _, _, d| x + y < d),
        ("top right", |x, y, r, _, d| r - x + y < d),
        ("bottom left", |x, y, _, b, d| x + b - y < d),
        ("bottom right", |x, y, r, b, d| r - x + b - y < d),
        ("top", |_, y, _, _, d| y < d),
        ("left", |x, _, _, _, d| x < d),
        ("bottom", |_, y, _, b, d| b - y < d),
        ("right", |x, _, r, _, d| r - x < d),
    ];
    for deep in [60usize, 120] {
        for (name, inside) in holes {
            let hole: Vec<f32> = (0..w * h)
                .map(|i| f32::from(u8::from(inside(i % w, i / w, r, b, deep))))
                .collect();
            let depth = greycard_ai::fill::depth(&hole, w, h);
            let made = fill.fill_window(&image, &hole, depth).expect("fill");
            // Each 16 px block that is all hole, its mean against the
            // field's.
            let mut worst = 0.0f32;
            for by in 0..h / 16 {
                for bx in 0..w / 16 {
                    let (mut off, mut n) = (0.0f32, 0);
                    for y in by * 16..by * 16 + 16 {
                        for x in bx * 16..bx * 16 + 16 {
                            if hole[y * w + x] > 0.0 {
                                off += made.image.at(x, y)[1] - image.at(x, y)[1];
                                n += 1;
                            }
                        }
                    }
                    if n == 256 {
                        worst = worst.max((off / 256.0).abs());
                    }
                }
            }
            println!(
                "{name}, {deep} deep at {:.2}: off by {worst:.3}",
                made.scale
            );
            assert!(worst < 0.1, "{name}, {deep} deep: off by {worst}");
        }
    }
}

/// A window wider than one tile: a band of a hole across 2600 pixels
/// of the same field is filled in tiles, and no column of the answer
/// steps away from its neighbors where the tiles meet.
#[test]
#[ignore]
fn the_fill_tiles_a_wide_window_without_a_seam() {
    let Some(store) = store() else { return };
    let (w, h) = (2600usize, 512usize);
    let image = grain_field(w, h);
    let (a, b) = (200usize, 312usize);
    let hole: Vec<f32> = (0..w * h)
        .map(|i| if (a..b).contains(&(i / w)) { 1.0 } else { 0.0 })
        .collect();
    let mut fill = Fill::load(&store, &Provider::available()).expect("load");
    let t = std::time::Instant::now();
    let made = fill
        .fill_window(&image, &hole, greycard_ai::fill::depth(&hole, w, h))
        .expect("fill");
    println!(
        "filled {w}x{h} on {} at {} in {} tile(s) of up to {}, {:.3}s",
        fill.provider().name(),
        made.scale,
        made.tiles,
        greycard_ai::fill::MAX,
        t.elapsed().as_secs_f64()
    );
    assert_eq!(made.size, (w, h), "at the window's own pixels");
    assert!(made.tiles >= 2);
    let out = made.image;
    // Each column's mean over the band, against the field's own: the
    // largest step between neighboring columns stays within what
    // neighbors differ by anyway.
    let column =
        |img: &Rgbf, x: usize| (a..b).map(|y| img.at(x, y)[1]).sum::<f32>() / (b - a) as f32;
    let steps = |img: &Rgbf| {
        (1..w)
            .map(|x| (column(img, x) - column(img, x - 1)).abs())
            .fold(0.0f32, f32::max)
    };
    let (field, filled) = (steps(&image), steps(&out));
    println!("largest column step: field {field:.4}, fill {filled:.4}");
    assert!(
        filled < 3.0 * field.max(0.01),
        "a seam: {filled} against {field}"
    );
    let (want, _) = stats(&image, |_, y| (a..b).contains(&y));
    let (got, _) = stats(&out, |_, y| (a..b).contains(&y));
    for c in 0..3 {
        assert!(
            (got[c] - want[c]).abs() < 0.03,
            "channel {c}: {} against {}",
            got[c],
            want[c]
        );
    }
}
