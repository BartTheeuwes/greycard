//! The view past 1:1 on the GPU with the blocks asked for: each
//! picture pixel a block at a whole zoom, as the CPU reference
//! (`magnify`) draws it, the bilinear at a fraction, and nothing
//! changed at 1:1 and below.

use super::*;
use greycard_core::image::WorkingImage;
use greycard_edit::Mask;
use greycard_edit::mask::{Component, Mode};
use greycard_render::finish::Baked;

use crate::testing::device;

/// A checker of two levels, a hue across, so every picture pixel
/// differs from the one beside it.
fn checker(w: usize, h: usize) -> WorkingImage {
    WorkingImage {
        width: w,
        height: h,
        data: (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let v = if (x + y).is_multiple_of(2) { 0.08 } else { 0.5 };
                [v, v * 0.7 + 0.02 * x as f32, 0.05 + 0.03 * y as f32]
            })
            .collect(),
    }
}

fn view_of(w: usize, h: usize, zoom: f32, center: (f32, f32)) -> View {
    let mut v = View::blank();
    v.zoom = zoom;
    // The setting on: these are the blocks' own checks.
    v.blocks = true;
    v.center = center;
    v.plane = (w as f32, h as f32);
    v.frame_size = (w as f32, h as f32);
    v.canvas = [1.0, 0.0, 1.0];
    v
}

fn shot(renderer: &mut Renderer, w: u32, h: u32, v: &View) -> image::RgbaImage {
    let target = renderer.render(w, h, v).0;
    renderer.read_back(&target).expect("read back")
}

/// A shot's pixels as a picture, its bytes over 255.
fn as_image(shot: &image::RgbaImage) -> WorkingImage {
    WorkingImage {
        width: shot.width() as usize,
        height: shot.height() as usize,
        data: shot
            .pixels()
            .flat_map(|p| [0, 1, 2].map(|c| f32::from(p[c]) / 255.0))
            .collect(),
    }
}

/// Every target pixel is its block's: the block `side` target pixels
/// a side starting `offset` in, each pixel the same as the block's
/// first. How many blocks differ from the one to their right, so a
/// flat shot does not pass.
fn blocks(shot: &image::RgbaImage, side: u32, offset: (u32, u32), what: &str) -> usize {
    let (w, h) = shot.dimensions();
    let first = |v: u32, o: u32| if v < o { 0 } else { (v - o) / side * side + o };
    let mut steps = 0;
    for y in 0..h {
        for x in 0..w {
            let (bx, by) = (first(x, offset.0), first(y, offset.1));
            assert_eq!(
                shot.get_pixel(x, y),
                shot.get_pixel(bx, by),
                "{what}: {x},{y} is not its block's at {bx},{by}"
            );
            if x == bx
                && y == by
                && x + side < w
                && shot.get_pixel(x, y) != shot.get_pixel(x + side, y)
            {
                steps += 1;
            }
        }
    }
    steps
}

/// A tiny checker at 400% is exact 4x4 blocks, each block the pixel
/// the 1:1 draw shows there: the CPU reference (`magnify::drawn`)
/// over the 1:1 draw, to the byte. Panned on the grid and a third of
/// a picture pixel off it, the blocks moving with the pan.
#[test]
fn a_checker_at_400_is_the_cpus_blocks() {
    let Some((device, queue)) = device("a checker at 400%") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (12usize, 8usize);
    renderer.upload(&Halves::from_image(&checker(w, h), None));
    let center = (w as f32 / 2.0, h as f32 / 2.0);
    let one = shot(
        &mut renderer,
        w as u32,
        h as u32,
        &view_of(w, h, 1.0, center),
    );
    let picture = as_image(&one);
    let zoom = 4.0;
    let (tw, th) = (40u32, 28u32);
    for (pan, offset) in [(0.0f32, (0u32, 2u32)), (1.0 / 3.0, (3, 1))] {
        let at = (center.0 + pan, center.1 + pan);
        let four = shot(&mut renderer, tw, th, &view_of(w, h, zoom, at));
        let to_frame = |(x, y): (f32, f32)| {
            (
                (x - tw as f32 / 2.0) / zoom + at.0,
                (y - th as f32 / 2.0) / zoom + at.1,
            )
        };
        for y in 0..th {
            for x in 0..tw {
                let at = (x as f32 + 0.5, y as f32 + 0.5);
                let want = magnify::drawn(&picture, at, zoom, 1.0, true, false, to_frame, |q| q);
                let want = want.map(|v| (v * 255.0).round() as u8);
                let got = four.get_pixel(x, y);
                assert_eq!(&got.0[..3], &want, "pan {pan}: {x},{y}");
            }
        }
        let steps = blocks(&four, 4, offset, &format!("pan {pan}"));
        assert!(steps > 20, "pan {pan}: {steps} steps");
    }
}

/// Past 1:1 the whole of the draw is a picture pixel's, not the
/// picture alone: a mask shown over it, the output sharpen, and the
/// grain come out in the same blocks; and so does a picture turned
/// through the cubic, its blocks the plane's pixels, where no canvas
/// is in them.
#[test]
fn masks_sharpen_grain_and_a_turn_are_blocks_too() {
    let Some((device, queue)) = device("the rest of the draw at 400%") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (16usize, 12usize);
    renderer.upload(&Halves::from_image(&checker(w, h), None));
    let center = (w as f32 / 2.0, h as f32 / 2.0);
    let base = view_of(w, h, 4.0, center);
    let mut masked = base.clone();
    masked.locals = vec![Local {
        baked: Baked::of(&greycard_edit::Look::default()),
        mask: Mask {
            components: vec![Component {
                shape: greycard_edit::mask::Shape::Linear {
                    from: [0.2, 0.0],
                    to: [0.8, 0.0],
                    curvature: 0.0,
                },
                mode: Mode::Add,
                ..Default::default()
            }],
            ..Default::default()
        },
        aspect: 1.0,
        enabled: true,
        rasters: Vec::new(),
        refined: None,
        depth: None,
        opacity: 1.0,
    }];
    masked.show_mask = Some(0);
    let mut alone = masked.clone();
    alone.mask_alone = true;
    let mut sharpened = base.clone();
    sharpened.output_sharpen.amount = 2.0;
    sharpened.output_sharpen.radius = 1.0;
    sharpened.output_sharpen.threshold = 0.0;
    let mut grained = base.clone();
    grained.grain.amount = 0.5;
    for (what, v) in [
        ("a mask shown", &masked),
        ("a mask alone", &alone),
        ("the output sharpen", &sharpened),
        ("grain", &grained),
    ] {
        let s = shot(&mut renderer, 64, 48, v);
        assert!(blocks(&s, 4, (0, 0), what) > 20, "{what}");
    }
    // A sixth of a turn through the cubic: blocks whose pixels are
    // all picture are one color.
    let mut turned = base.clone();
    let (c, s) = (0.2f32.cos(), 0.2f32.sin());
    turned.matrix = [[c, -s], [s, c]];
    turned.cubic = true;
    let shot = shot(&mut renderer, 64, 48, &turned);
    let canvas = |p: &image::Rgba<u8>| p.0[..3] == [255, 0, 255];
    let mut whole = 0;
    for by in (0..48).step_by(4) {
        for bx in (0..64).step_by(4) {
            let block: Vec<_> = (0..16)
                .map(|k| *shot.get_pixel(bx + k % 4, by + k / 4))
                .collect();
            if block.iter().any(canvas) {
                continue;
            }
            assert!(
                block.iter().all(|p| *p == block[0]),
                "turned: the block at {bx},{by}"
            );
            whole += 1;
        }
    }
    assert!(whole > 50, "{whole} blocks of picture");
}

/// The frame pixel under each pixel of a `tw` by `th` shot of `v`, as
/// the shader's `frame_at` and the snap find it, its picture pixel's
/// column and row.
fn picture_pixel(v: &View, (tw, th): (u32, u32), x: u32, y: u32) -> (i64, i64) {
    let q = (
        (x as f32 + 0.5 - tw as f32 / 2.0) / v.zoom + v.center.0,
        (y as f32 + 0.5 - th as f32 / 2.0) / v.zoom + v.center.1,
    );
    (
        (q.0 / v.pixel).floor() as i64,
        (q.1 / v.pixel).floor() as i64,
    )
}

/// Every pixel of `shot` is the first one seen of its picture pixel:
/// one color a picture pixel, however wide the blocks come out at a
/// zoom that is no whole number. How many picture pixels differ from
/// the one to their right, so a flat shot does not pass.
fn picture_blocks(shot: &image::RgbaImage, v: &View, what: &str) -> usize {
    let size = shot.dimensions();
    let mut first = std::collections::HashMap::new();
    for y in 0..size.1 {
        for x in 0..size.0 {
            let k = picture_pixel(v, size, x, y);
            let p = *shot.get_pixel(x, y);
            let seen = *first.entry(k).or_insert(p);
            assert_eq!(p, seen, "{what}: {x},{y} of picture pixel {k:?}");
        }
    }
    first
        .iter()
        .filter(|(k, p)| first.get(&(k.0 + 1, k.1)).is_some_and(|r| r != *p))
        .count()
}

/// How many pixels of `shot` differ from the pixel to their right in
/// the same picture pixel: none for blocks, many for the bilinear.
fn picture_runs(shot: &image::RgbaImage, v: &View) -> usize {
    let size = shot.dimensions();
    (0..size.1)
        .flat_map(|y| (0..size.0 - 1).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            picture_pixel(v, size, x, y) == picture_pixel(v, size, x + 1, y)
                && shot.get_pixel(x, y) != shot.get_pixel(x + 1, y)
        })
        .count()
}

/// Past 1:1 at whole zooms panned off the grid the blocks are one
/// picture pixel each: the plain picture, a mask shown and alone, the
/// output sharpen (whose blur is read at one pixel of the block), and
/// grain. The plain picture's blocks are the 1:1 draw's pixels to the
/// byte, and the sharpened ones near the sharpened 1:1 draw's: the
/// blur is the same one, taken over blocks rather than pixels. At a
/// zoom that is no whole number, 125%, 150%, 250%, and 333%, the
/// setting draws no blocks, which would come out uneven: the draw is
/// the bilinear's, to the byte as with the setting off.
#[test]
fn whole_zooms_are_blocks_and_fractions_smooth() {
    let Some((device, queue)) = device("the draw at whole zooms and fractions") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (16usize, 12usize);
    renderer.upload(&Halves::from_image(&checker(w, h), None));
    let center = (w as f32 / 2.0, h as f32 / 2.0);
    let with = |v: &View, what: &str| -> View {
        let mut v = v.clone();
        match what {
            "a mask shown" | "a mask alone" => {
                v.locals = vec![Local {
                    baked: Baked::of(&greycard_edit::Look::default()),
                    mask: Mask {
                        components: vec![Component {
                            shape: greycard_edit::mask::Shape::Linear {
                                from: [0.2, 0.0],
                                to: [0.8, 0.0],
                                curvature: 0.0,
                            },
                            mode: Mode::Add,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    aspect: 1.0,
                    enabled: true,
                    rasters: Vec::new(),
                    refined: None,
                    depth: None,
                    opacity: 1.0,
                }];
                v.show_mask = Some(0);
                v.mask_alone = what == "a mask alone";
            }
            "the output sharpen" => {
                v.output_sharpen.amount = 2.0;
                v.output_sharpen.radius = 1.0;
                v.output_sharpen.threshold = 0.0;
            }
            "grain" => v.grain.amount = 0.5,
            _ => {}
        }
        v
    };
    let one = view_of(w, h, 1.0, center);
    let plain_one = shot(&mut renderer, w as u32, h as u32, &one);
    let sharp_one = shot(
        &mut renderer,
        w as u32,
        h as u32,
        &with(&one, "the output sharpen"),
    );
    for (zoom, pan) in [
        (1.25f32, 0.13f32),
        (1.5, 0.37),
        (2.5, 0.29),
        (10.0 / 3.0, 0.61),
    ] {
        let (tw, th) = (
            ((w as f32 - 2.0) * zoom) as u32,
            ((h as f32 - 2.0) * zoom) as u32,
        );
        let base = view_of(w, h, zoom, (center.0 + pan, center.1 - pan));
        let smooth = View {
            blocks: false,
            ..base.clone()
        };
        for what in ["the picture", "a mask shown", "the output sharpen", "grain"] {
            let on = shot(&mut renderer, tw, th, &with(&base, what));
            let off = shot(&mut renderer, tw, th, &with(&smooth, what));
            assert!(on == off, "{what} at {zoom}: the setting drew blocks");
            let runs = picture_runs(&on, &base);
            assert!(
                runs > 0,
                "{what} at {zoom}: no pixel apart in a picture pixel"
            );
        }
    }
    for (zoom, pan) in [(2.0f32, 0.37f32), (3.0, 0.29), (4.0, 0.61)] {
        // The view inside the picture, a picture pixel in from its
        // edges, so every pixel is picture.
        let (tw, th) = (
            ((w as f32 - 2.0) * zoom) as u32,
            ((h as f32 - 2.0) * zoom) as u32,
        );
        let base = view_of(w, h, zoom, (center.0 + pan, center.1 - pan));
        for what in [
            "the picture",
            "a mask shown",
            "a mask alone",
            "the output sharpen",
            "grain",
        ] {
            let v = with(&base, what);
            let s = shot(&mut renderer, tw, th, &v);
            let what = format!("{what} at {zoom}");
            let steps = picture_blocks(&s, &v, &what);
            assert!(steps > 20, "{what}: {steps} steps");
            let against = match what.as_str() {
                w if w.starts_with("the picture") => Some((&plain_one, 0u8)),
                // Bounded as when blocks were drawn at fractions too:
                // a blur of whole picture pixels over blocks.
                w if w.starts_with("the output sharpen") => Some((&sharp_one, 12)),
                _ => None,
            };
            let Some((at_one, most)) = against else {
                continue;
            };
            let mut worst = 0u8;
            for y in 0..th {
                for x in 0..tw {
                    let (i, j) = picture_pixel(&v, (tw, th), x, y);
                    let a = s.get_pixel(x, y);
                    let b = at_one.get_pixel(i as u32, j as u32);
                    for k in 0..3 {
                        worst = worst.max(a[k].abs_diff(b[k]));
                    }
                }
            }
            eprintln!("{what}: at most {worst} levels from the 1:1 draw");
            assert!(worst <= most, "{what}: {worst} levels from the 1:1 draw");
        }
    }
}

/// Stars on a night sky, straightened: the window's resample is the
/// export's, and neither leaves a pixel darker than the sky beside a
/// star, where the bare kernel left a channel at nothing.
#[test]
fn a_turned_star_field_is_the_exports_with_no_dark_ring() {
    use greycard_edit::geometry::{Aspect, Geometry};
    let Some((device, queue)) = device("a turned star field") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (96usize, 64usize);
    let mut image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.05; w * h * 3],
    };
    for y in (5..h - 5).step_by(9) {
        for x in (5..w - 5).step_by(11) {
            for (dy, dx) in [(0, 0), (0, 1), (1, 0)] {
                image.data[((y + dy) * w + x + dx) * 3..][..3].fill(1.0);
            }
        }
    }
    let g = Geometry {
        angle: 7.0,
        aspect: Aspect::Original,
        ..Geometry::default()
    };
    assert!(g.resamples());
    let (sw, sh) = (w as f32, h as f32);
    let frame = g.frame(sw, sh, None);
    let export = greycard_render::geometry::apply(&image, &g).unwrap();
    let (fw, fh) = (export.width, export.height);
    renderer.upload(&Halves::from_image(&export, None));
    let center = (fw as f32 / 2.0, fh as f32 / 2.0);
    let want = shot(
        &mut renderer,
        fw as u32,
        fh as u32,
        &view_of(fw, fh, 1.0, center),
    );
    renderer.upload(&Halves::from_image(&image, None));
    let v = View {
        matrix: g.matrix(sw, sh),
        persp: g.perspective(sw, sh),
        plane: g.plane_size(sw, sh),
        cubic: true,
        frame_origin: frame.origin,
        frame_size: frame.size,
        ..view_of(w, h, 1.0, center)
    };
    let got = shot(&mut renderer, fw as u32, fh as u32, &v);
    // The sky, as the most of the frame shows it.
    let mut counts = [0usize; 256];
    want.pixels().for_each(|p| counts[p[1] as usize] += 1);
    let sky = (0..256).max_by_key(|&i| counts[i]).unwrap() as u8;
    assert!(sky > 20, "a sky to go under: {sky}");
    for (x, y, p) in got.enumerate_pixels() {
        let q = want.get_pixel(x, y);
        for k in 0..3 {
            assert!(p[k].abs_diff(q[k]) <= 2, "{x},{y}: {p:?} against {q:?}");
            assert!(p[k] >= sky - 1, "{x},{y}: {p:?} under the sky's {sky}");
        }
    }
}

/// A free crop's origin falls between source pixels, and the export,
/// with nothing to resample, takes the source pixel each frame pixel's
/// center falls in. Past 1:1 the blocks are those pixels, to the byte
/// as the 1:1 draw of the export shows them, at fractional origins
/// under every quarter turn, mirrored and not.
#[test]
fn a_free_crops_blocks_are_the_exports_pixels() {
    use greycard_edit::geometry::{Crop, Geometry};
    let Some((device, queue)) = device("a free crop at 400%") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (24usize, 16usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [
                    0.05 + 0.9 * x as f32 / w as f32,
                    0.05 + 0.9 * y as f32 / h as f32,
                    0.05 + 0.04 * ((x * 7 + y * 13) % 11) as f32,
                ]
            })
            .collect(),
    };
    let (sw, sh) = (w as f32, h as f32);
    let mut cases = 0;
    for (cx, cy) in [(3.37f32, 2.61f32), (0.5, 0.25), (5.9, 1.05)] {
        for turns in 0..4u8 {
            for flip in [false, true] {
                let mut g = Geometry {
                    turns,
                    flip,
                    ..Geometry::default()
                };
                let (pw, ph) = g.plane_size(sw, sh);
                g.crop = Some(Crop {
                    x: cx / pw,
                    y: cy / ph,
                    w: (pw * 0.6) / pw,
                    h: (ph * 0.55) / ph,
                });
                let frame = g.frame(sw, sh, None);
                let export = greycard_render::geometry::apply(&image, &g).unwrap();
                let (fw, fh) = (export.width, export.height);
                assert_eq!((fw as f32, fh as f32), frame.size);
                renderer.upload(&Halves::from_image(&export, None));
                let at_one = shot(
                    &mut renderer,
                    fw as u32,
                    fh as u32,
                    &view_of(fw, fh, 1.0, (fw as f32 / 2.0, fh as f32 / 2.0)),
                );
                renderer.upload(&Halves::from_image(&image, None));
                let v = View {
                    matrix: g.matrix(sw, sh),
                    persp: g.perspective(sw, sh),
                    plane: (pw, ph),
                    cubic: g.resamples(),
                    frame_origin: frame.origin,
                    frame_size: frame.size,
                    ..view_of(w, h, 4.0, (fw as f32 / 2.0, fh as f32 / 2.0))
                };
                assert!(!v.cubic);
                let s = shot(&mut renderer, 4 * fw as u32, 4 * fh as u32, &v);
                let what = format!("origin ({cx}, {cy}), {turns} turns, flip {flip}");
                for y in 0..s.height() {
                    for x in 0..s.width() {
                        assert_eq!(
                            s.get_pixel(x, y),
                            at_one.get_pixel(x / 4, y / 4),
                            "{what}: {x},{y}"
                        );
                    }
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 24);
}

/// Under a stretch and a shear no frame pixel lands on a source pixel,
/// and the export resamples. The 1:1 draw of the source through the
/// same geometry is that export, to two levels: ramps, which every
/// filter reads alike, so what is compared is where each pixel is read
/// from. The frame's last pixels are left out, where the two filters
/// meet the picture's end differently.
#[test]
fn a_stretched_and_sheared_draw_is_the_exports_pixels() {
    use greycard_edit::geometry::Geometry;
    let Some((device, queue)) = device("a stretch and a shear at 100%") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (96usize, 64usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [
                    0.05 + 0.9 * x as f32 / w as f32,
                    0.05 + 0.9 * y as f32 / h as f32,
                    0.5,
                ]
            })
            .collect(),
    };
    let (sw, sh) = (w as f32, h as f32);
    for g in [
        Geometry {
            stretch: 30.0,
            ..Geometry::default()
        },
        Geometry {
            shear: 8.0,
            ..Geometry::default()
        },
        Geometry {
            turns: 1,
            flip: true,
            angle: 4.0,
            vertical: 10.0,
            stretch: -20.0,
            shear: -6.0,
            ..Geometry::default()
        },
    ] {
        let frame = g.frame(sw, sh, None);
        let export = greycard_render::geometry::apply(&image, &g).unwrap();
        let (fw, fh) = (export.width, export.height);
        assert_eq!((fw as f32, fh as f32), frame.size, "{g:?}");
        renderer.upload(&Halves::from_image(&export, None));
        let center = (fw as f32 / 2.0, fh as f32 / 2.0);
        let at_one = shot(
            &mut renderer,
            fw as u32,
            fh as u32,
            &view_of(fw, fh, 1.0, center),
        );
        renderer.upload(&Halves::from_image(&image, None));
        let v = View {
            matrix: g.matrix(sw, sh),
            persp: g.perspective(sw, sh),
            plane: g.plane_size(sw, sh),
            cubic: g.resamples(),
            frame_origin: frame.origin,
            frame_size: frame.size,
            ..view_of(w, h, 1.0, center)
        };
        assert!(v.cubic);
        let s = shot(&mut renderer, fw as u32, fh as u32, &v);
        let (mut worst, mut span) = (0u8, (255u8, 0u8));
        for y in 3..s.height() - 3 {
            for x in 3..s.width() - 3 {
                let (a, b) = (s.get_pixel(x, y), at_one.get_pixel(x, y));
                for k in 0..3 {
                    worst = worst.max(a[k].abs_diff(b[k]));
                }
                span = (span.0.min(b[0]), span.1.max(b[0]));
            }
        }
        assert!(worst <= 2, "{g:?}: {worst} levels from the export");
        // And the export it is held to is a picture, not a flat field.
        assert!(span.1 - span.0 > 60, "{g:?}: {span:?}");
    }
}

/// A perspective at part of its strength (§829's slider) is the
/// export's on the GPU too, to the two levels a stretch and a shear
/// are held to: at 50 and at an odd 37, under a turn, a mirror, a
/// straighten, and both tilts. At full the strength changes nothing,
/// the draw and the export to the byte; at zero the tilts do nothing,
/// the draw and the export those of the same frame with no tilts.
#[test]
fn a_perspective_at_part_strength_is_the_exports_pixels() {
    use greycard_edit::geometry::{FULL_STRENGTH, Geometry};
    let Some((device, queue)) = device("a perspective at part strength") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (96usize, 64usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [
                    0.05 + 0.9 * x as f32 / w as f32,
                    0.05 + 0.9 * y as f32 / h as f32,
                    0.5,
                ]
            })
            .collect(),
    };
    let (sw, sh) = (w as f32, h as f32);
    let whole = Geometry {
        turns: 1,
        flip: true,
        angle: 4.0,
        vertical: 14.0,
        horizontal: -9.0,
        ..Geometry::default()
    };
    let at = |strength: f32| Geometry {
        strength,
        ..whole.clone()
    };
    // The export, and the 1:1 draw of the source through `g` beside it.
    let mut both = |g: &Geometry| {
        let frame = g.frame(sw, sh, None);
        let export = greycard_render::geometry::apply(&image, g).unwrap();
        let (fw, fh) = (export.width, export.height);
        assert_eq!((fw as f32, fh as f32), frame.size, "{g:?}");
        renderer.upload(&Halves::from_image(&export, None));
        let center = (fw as f32 / 2.0, fh as f32 / 2.0);
        let at_one = shot(
            &mut renderer,
            fw as u32,
            fh as u32,
            &view_of(fw, fh, 1.0, center),
        );
        renderer.upload(&Halves::from_image(&image, None));
        let v = View {
            matrix: g.matrix(sw, sh),
            persp: g.perspective(sw, sh),
            plane: g.plane_size(sw, sh),
            cubic: g.resamples(),
            frame_origin: frame.origin,
            frame_size: frame.size,
            ..view_of(w, h, 1.0, center)
        };
        assert!(v.cubic, "{g:?}");
        let drawn = shot(&mut renderer, fw as u32, fh as u32, &v);
        (export, at_one, drawn)
    };

    for strength in [50.0f32, 37.0] {
        let g = at(strength);
        assert!(g.keystoned(), "{g:?}");
        let (_, at_one, s) = both(&g);
        let (mut worst, mut span) = (0u8, (255u8, 0u8));
        for y in 3..s.height() - 3 {
            for x in 3..s.width() - 3 {
                let (a, b) = (s.get_pixel(x, y), at_one.get_pixel(x, y));
                for k in 0..3 {
                    worst = worst.max(a[k].abs_diff(b[k]));
                }
                span = (span.0.min(b[0]), span.1.max(b[0]));
            }
        }
        eprintln!("strength {strength}: {worst} levels from the export");
        assert!(worst <= 2, "{g:?}: {worst} levels from the export");
        assert!(span.1 - span.0 > 60, "{g:?}: {span:?}");
    }

    // At full, the strength is not there at all.
    let full = at(FULL_STRENGTH);
    assert_eq!(full, whole);
    assert_eq!(full.perspective(sw, sh), whole.perspective(sw, sh));
    let (e_full, _, d_full) = both(&full);
    let (e_whole, _, d_whole) = both(&whole);
    assert_eq!(e_full.data, e_whole.data);
    assert!(d_full == d_whole, "full strength drew otherwise");

    // At zero, the frame with no tilts.
    let none = at(0.0);
    let flat = Geometry {
        vertical: 0.0,
        horizontal: 0.0,
        ..whole.clone()
    };
    assert!(!none.keystoned(), "{none:?}");
    assert_eq!(none.perspective(sw, sh), [0.0, 0.0]);
    let (e_none, _, d_none) = both(&none);
    let (e_flat, _, d_flat) = both(&flat);
    assert_eq!((e_none.width, e_none.height), (e_flat.width, e_flat.height));
    assert_eq!(e_none.data, e_flat.data);
    assert!(d_none == d_flat, "zero strength drew otherwise");
    // And that is not the whole correction's.
    assert!(d_none != d_whole);
}

/// The loupe's copy half the size of the picture it stands for, at
/// 200% of the picture: the blocks are the picture's pixels, two
/// target pixels a side, read from the copy between its texels, not
/// the copy's own four-pixel texels.
#[test]
fn a_half_size_copy_at_200_is_the_pictures_blocks() {
    let Some((device, queue)) = device("a half-size copy at 200%") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (cw, ch) = (16u32, 12u32);
    let rgba: Vec<u8> = (0..cw * ch)
        .flat_map(|i| {
            let (x, y) = (i % cw, i / cw);
            let v = if (x + y) % 2 == 0 { 40 } else { 200 };
            [v, (x * 12) as u8, (y * 15) as u8, 255]
        })
        .collect();
    let texture = renderer.encoded_texture(cw, ch, &rgba);
    let scale = 0.5f32;
    let (tw, th) = (40u32, 32u32);
    let view = View {
        zoom: 2.0 / scale,
        pixel: scale,
        blocks: true,
        center: (cw as f32 / 2.0, ch as f32 / 2.0),
        plane: (cw as f32, ch as f32),
        frame_size: (cw as f32, ch as f32),
        canvas: [1.0, 0.0, 1.0],
        ..View::blank()
    };
    let target = renderer.render_encoded(
        tw,
        th,
        [1.0, 0.0, 1.0],
        &[Tile {
            texture: &texture,
            full: (cw, ch),
            view: view.clone(),
            rect: (0, 0, tw, th),
        }],
        None,
    );
    let s = renderer.read_back(&target).expect("read back");
    let steps = picture_blocks(&s, &view, "a half-size copy");
    assert!(steps > 20, "{steps} steps");
    // Two picture pixels in one copy texel differ: the blocks are not
    // the copy's.
    let inside = apart_in_a_texel(&s, &view);
    assert!(inside > 20, "{inside} picture pixels apart in a texel");
}

/// How many pixels of `shot` differ from the pixel two to their right
/// where that is the next picture pixel in the same texel of a texture
/// whose texels are two picture pixels a side.
fn apart_in_a_texel(shot: &image::RgbaImage, v: &View) -> usize {
    let size = shot.dimensions();
    (0..size.1)
        .flat_map(|y| (0..size.0 - 2).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let (a, b) = (
                picture_pixel(v, size, x, y),
                picture_pixel(v, size, x + 2, y),
            );
            b.0 == a.0 + 1 && a.0 % 2 == 0 && shot.get_pixel(x, y) != shot.get_pixel(x + 2, y)
        })
        .count()
}

/// A picture past the device's textures goes up reduced by two; past
/// 1:1 its blocks are still the picture's pixels, read from the
/// reduced texture between its texels, not the reduced texels.
#[test]
fn a_reduced_texture_past_1_to_1_is_the_pictures_blocks() {
    let Some((device, queue)) = crate::testing::device_with(
        "a reduced texture at 200%",
        gpu::Limits {
            max_texture_dimension_2d: 64,
            ..gpu::Limits::default()
        },
    ) else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (96usize, 64usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [
                    0.05 + 0.9 * x as f32 / w as f32,
                    0.05 + 0.04 * ((x * 7 + y * 13) % 11) as f32,
                    0.05 + 0.9 * y as f32 / h as f32,
                ]
            })
            .collect(),
    };
    renderer.upload(&Halves::from_image(&image, None));
    assert_eq!(renderer.reduced_by(), 2);
    let v = view_of(w, h, 2.0, (w as f32 / 2.0 + 0.3, h as f32 / 2.0));
    let (tw, th) = (60u32, 60u32);
    let s = shot(&mut renderer, tw, th, &v);
    let steps = picture_blocks(&s, &v, "a reduced texture");
    assert!(steps > 100, "{steps} steps");
    let inside = apart_in_a_texel(&s, &v);
    assert!(inside > 100, "{inside} picture pixels apart in a texel");
}

/// A frame let past the picture's edge (`Geometry::past_edge`): every
/// target pixel the picture misses whole is black, as the export
/// writes it, where a frame not let past it shows the canvas; and the
/// picture beside it is as it is without the edge, under the output
/// sharpen too, whose blur reads the picture run on past its edge as
/// the export's does and not black or the canvas.
#[test]
fn a_crop_past_the_edge_is_the_exports_black() {
    use greycard_edit::geometry::{Crop, Geometry};
    let Some((device, queue)) = device("a crop past the picture's edge") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (48usize, 32usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.18; w * h * 3],
    };
    let (sw, sh) = (w as f32, h as f32);
    renderer.upload(&Halves::from_image(&image, None));
    for (angle, vertical) in [(10.0f32, 0.0f32), (-6.0, 8.0)] {
        let g = Geometry {
            angle,
            vertical,
            crop: Some(Crop::of([0.0, 0.0, 1.0, 1.0])),
            past_edge: true,
            ..Geometry::default()
        };
        let frame = g.frame(sw, sh, None);
        assert_eq!(frame.size, (sw, sh), "the crop stands as set");
        // How much of a pixel the picture covers, as the export counts
        // it; and whether that is all or none of it by a margin, where
        // a point of the count a rounding from the edge may fall either
        // way on a card. The pixels the edge runs through are
        // `past_the_edge_a_pixel_keeps_its_share`'s.
        let share = |x: u32, y: u32, side: f32| {
            let at = (
                frame.origin.0 + x as f32 + 0.5,
                frame.origin.1 + y as f32 + 0.5,
            );
            greycard_render::geometry::covered(&g, (sw, sh), at, side)
        };
        let clear = |x: u32, y: u32| {
            let k = share(x, y, 1.0);
            (k <= 0.0 || k >= 1.0) && share(x, y, 0.9) == k && share(x, y, 1.1) == k
        };
        let on_picture = |x: u32, y: u32| share(x, y, 1.0) >= 1.0;
        let base = View {
            matrix: g.matrix(sw, sh),
            persp: g.perspective(sw, sh),
            plane: g.plane_size(sw, sh),
            cubic: g.resamples(),
            frame_origin: frame.origin,
            frame_size: frame.size,
            ..view_of(w, h, 1.0, (sw / 2.0, sh / 2.0))
        };
        let lit = *shot(&mut renderer, w as u32, h as u32, &base).get_pixel(24, 16);
        assert!(lit[0] > 60, "{lit:?}");
        for sharpened in [false, true] {
            let mut v = View {
                empty_black: true,
                ..base.clone()
            };
            if sharpened {
                v.output_sharpen.amount = 2.0;
                v.output_sharpen.radius = 1.0;
                v.output_sharpen.threshold = 0.0;
            }
            let black = shot(&mut renderer, w as u32, h as u32, &v);
            let canvas = shot(
                &mut renderer,
                w as u32,
                h as u32,
                &View {
                    empty_black: false,
                    ..v.clone()
                },
            );
            let what = format!("angle {angle}, vertical {vertical}, sharpened {sharpened}");
            let (mut empty, mut covered) = (0, 0);
            for y in 0..h as u32 {
                for x in 0..w as u32 {
                    if !clear(x, y) {
                        continue;
                    }
                    let px = black.get_pixel(x, y);
                    if on_picture(x, y) {
                        covered += 1;
                        // A flat picture is flat to its edge: nothing
                        // dark drawn in by the sharpen's blur.
                        for c in 0..3 {
                            assert!(
                                (i32::from(px[c]) - i32::from(lit[c])).abs() <= 1,
                                "{what}: {x},{y} {px:?} {lit:?}"
                            );
                        }
                    } else {
                        empty += 1;
                        assert_eq!(px.0, [0, 0, 0, 255], "{what}: {x},{y}");
                        assert_eq!(
                            canvas.get_pixel(x, y).0,
                            [255, 0, 255, 255],
                            "{what}: {x},{y}"
                        );
                    }
                }
            }
            assert!(empty > 30 && covered > 800, "{what}: {empty} {covered}");
        }
    }
}

/// A frame let past the picture's edge keeps of each pixel the share
/// the picture covers, as the export does
/// (`greycard_render::geometry::covered`): at 1:1 of each target
/// pixel, so the edge is smooth along its length, and at 400% of each
/// block, which is one color whole and never cut through by the edge.
/// Black where the picture misses a pixel whole, the picture where it
/// covers it whole.
#[test]
fn past_the_edge_a_pixel_keeps_its_share() {
    use greycard_edit::geometry::{Crop, Geometry};
    let Some((device, queue)) = device("the edge of a crop past the picture") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (48usize, 32usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.18; w * h * 3],
    };
    let (sw, sh) = (w as f32, h as f32);
    renderer.upload(&Halves::from_image(&image, None));
    for (angle, vertical) in [(10.0f32, 0.0f32), (-6.0, 8.0)] {
        let g = Geometry {
            angle,
            vertical,
            crop: Some(Crop::of([0.0, 0.0, 1.0, 1.0])),
            past_edge: true,
            ..Geometry::default()
        };
        let frame = g.frame(sw, sh, None);
        let share = |x: u32, y: u32| {
            let at = (
                frame.origin.0 + x as f32 + 0.5,
                frame.origin.1 + y as f32 + 0.5,
            );
            greycard_render::geometry::covered(&g, (sw, sh), at, 1.0)
        };
        // A point of the count a rounding from the edge may fall
        // either way on a card: a sixteenth of the picture's level.
        for zoom in [1u32, 4] {
            let v = View {
                matrix: g.matrix(sw, sh),
                persp: g.perspective(sw, sh),
                plane: g.plane_size(sw, sh),
                cubic: g.resamples(),
                frame_origin: frame.origin,
                frame_size: frame.size,
                empty_black: true,
                ..view_of(w, h, zoom as f32, (sw / 2.0, sh / 2.0))
            };
            let s = shot(&mut renderer, zoom * w as u32, zoom * h as u32, &v);
            let lit = *s.get_pixel(zoom * w as u32 / 2, zoom * h as u32 / 2);
            assert!(lit[0] > 60, "{lit:?}");
            let what = format!("angle {angle}, vertical {vertical}, zoom {zoom}");
            let (mut edge, mut empty, mut whole) = (0, 0, 0);
            for by in 0..h as u32 {
                for bx in 0..w as u32 {
                    let k = share(bx, by);
                    let first = *s.get_pixel(zoom * bx, zoom * by);
                    for i in 0..zoom * zoom {
                        let px = s.get_pixel(zoom * bx + i % zoom, zoom * by + i / zoom);
                        assert_eq!(*px, first, "{what}: block {bx},{by} pixel {i}");
                    }
                    for c in 0..3 {
                        let (got, top) = (f32::from(first[c]), f32::from(lit[c]));
                        // Its share of the picture's light, under the
                        // curve; a sixteenth of the share either way.
                        let light = greycard_core::color::srgb_decode(top / 255.0);
                        let at = |k: f32| {
                            greycard_core::color::srgb_encode(light * k.clamp(0.0, 1.0)) * 255.0
                        };
                        assert!(
                            got >= at(k - 1.0 / 16.0) - 1.5 && got <= at(k + 1.0 / 16.0) + 1.5,
                            "{what}: block {bx},{by} {first:?} {lit:?} {k}"
                        );
                    }
                    if k <= 0.0 {
                        empty += 1;
                    } else if k >= 1.0 {
                        whole += 1;
                    } else {
                        edge += 1;
                    }
                }
            }
            assert!(
                edge > 40 && empty > 30 && whole > 800,
                "{what}: {edge} {empty} {whole}"
            );
        }
    }
}

/// The export of a flat `w` by `h` frame at 0.1875 under `edit`'s
/// grain, the grain read once a pixel at `at(x, y)`, a frame position
/// in frame pixels, as `export::render` reads it at the pixel's center.
fn grain_export(
    edit: &greycard_edit::Edit,
    (w, h): (usize, usize),
    (fw, fh): (f32, f32),
    at: impl Fn(usize, usize) -> (f32, f32) + Sync,
) -> Vec<f32> {
    use greycard_render::finish::{finish_reaching, grain_drawn};
    let flat = WorkingImage {
        width: w,
        height: h,
        data: vec![0.1875; w * h * 3],
    };
    let global = Baked::global(edit, Source::SCENE);
    let grain = grain_drawn(&edit.grain, &[]).map(|(g, _)| g);
    finish_reaching(
        &flat,
        1.0,
        None,
        &global,
        &[],
        |_, _| (0.5, 0.5),
        |x, y| {
            let (qx, qy) = at(x, y);
            (0.0, grain.map(|g| g.at(qx / fw, qy / fh, fw / fh)))
        },
        None,
        None,
        None,
        &greycard_render::export::Space::Srgb.matrix(),
        |v: f32| v,
    )
}

/// Grain finer than a pixel (issue 597): past 1:1 the view's grain is
/// the export's, read once a picture pixel at its center, magnified as
/// the picture is. Where the blocks are drawn (200% and 400% with the
/// setting on) each picture pixel holds the export's pixel, one color
/// to the byte on a flat frame; elsewhere (blocks off, or a fraction)
/// each target pixel is the bilinear of the export's pixels at its own
/// place, and at 300%, where target pixels sit on picture pixels'
/// centers, those are the export's pixels themselves. All within a
/// level, straight and under a straighten through the cubic.
#[test]
fn grain_past_1_to_1_is_the_exports_magnified() {
    use greycard_edit::geometry::Geometry;
    let Some((device, queue)) = device("grain finer than a pixel past 1:1") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (48usize, 32usize);
    let (sw, sh) = (w as f32, h as f32);
    renderer.upload(&Halves::from_image(
        &WorkingImage {
            width: w,
            height: h,
            data: vec![0.1875; w * h * 3],
        },
        None,
    ));
    let edit = greycard_edit::Edit {
        grain: greycard_edit::Grain {
            amount: 1.5,
            size: 0.3,
            ..Default::default()
        },
        ..Default::default()
    };
    for g in [
        Geometry::default(),
        Geometry {
            angle: 7.0,
            ..Geometry::default()
        },
    ] {
        let frame = g.frame(sw, sh, None);
        let (fw, fh) = frame.size;
        let (iw, ih) = (fw as usize, fh as usize);
        let export = grain_export(&edit, (iw, ih), (fw, fh), |x, y| {
            (x as f32 + 0.5, y as f32 + 0.5)
        });
        let span = export
            .iter()
            .fold((1.0f32, 0.0f32), |s, v| (s.0.min(*v), s.1.max(*v)));
        assert!(span.1 - span.0 > 10.0 / 255.0, "{g:?}: {span:?}");
        let exported = WorkingImage {
            width: iw,
            height: ih,
            data: export.clone(),
        };
        // The centers' check wants a whole center and a target a
        // multiple of six wide, so target pixels land on centers.
        for (zoom, pan) in [(4.0f32, 0.31f32), (2.5, 0.17), (1.25, 0.43), (3.0, 0.0)] {
            // The view inside the frame, two pixels in from its edges.
            let side = |f: f32| (((f - 4.0) * zoom) as u32) / 6 * 6;
            let (tw, th) = (side(fw), side(fh));
            let center = if pan == 0.0 {
                ((fw / 2.0).round(), (fh / 2.0).round())
            } else {
                (fw / 2.0 + pan, fh / 2.0 - pan)
            };
            for blocks in [false, true] {
                let v = View {
                    zoom,
                    blocks,
                    center,
                    matrix: g.matrix(sw, sh),
                    persp: g.perspective(sw, sh),
                    plane: g.plane_size(sw, sh),
                    cubic: g.resamples(),
                    frame_origin: frame.origin,
                    frame_size: frame.size,
                    ..View::with_look(&edit)
                };
                let snapped = magnify::blocked(zoom, 1.0, blocks);
                let s = shot(&mut renderer, tw, th, &v);
                let what = format!("{g:?} at {zoom}, blocks {blocks}");
                let (mut worst, mut on_centers, mut centers) = (0.0f32, 0.0f32, 0usize);
                for y in 0..th {
                    for x in 0..tw {
                        let q = (
                            (x as f32 + 0.5 - tw as f32 / 2.0) / zoom + center.0,
                            (y as f32 + 0.5 - th as f32 / 2.0) / zoom + center.1,
                        );
                        let want = if snapped {
                            let (i, j) = picture_pixel(&v, (tw, th), x, y);
                            exported.pixel(i as usize, j as usize)
                        } else {
                            minify::bilinear(&exported, q)
                        };
                        let p = s.get_pixel(x, y);
                        let mut d = 0.0f32;
                        for k in 0..3 {
                            d = d.max((f32::from(p[k]) / 255.0 - want[k]).abs());
                        }
                        worst = worst.max(d);
                        let on = |v: f32| (v - v.floor() - 0.5).abs() < 1e-4;
                        if on(q.0) && on(q.1) {
                            let e = exported.pixel(q.0 as usize, q.1 as usize);
                            for k in 0..3 {
                                on_centers = on_centers.max((f32::from(p[k]) / 255.0 - e[k]).abs());
                            }
                            centers += 1;
                        }
                    }
                }
                eprintln!(
                    "{what}: at most {:.2} levels from the export magnified, \
                     {:.2} on {centers} centers",
                    worst * 255.0,
                    on_centers * 255.0
                );
                assert!(worst <= 1.0 / 255.0, "{what}: {} levels", worst * 255.0);
                assert!(
                    on_centers <= 1.0 / 255.0,
                    "{what}: {} levels on centers",
                    on_centers * 255.0
                );
                if zoom == 3.0 {
                    assert!(centers > 50, "{what}: {centers} centers");
                }
                if snapped && !g.resamples() {
                    let steps = picture_blocks(&s, &v, &what);
                    assert!(steps > 20, "{what}: {steps} steps");
                }
            }
        }
    }
}

/// At 1:1 nothing of the grain moves: off the grid, so a target
/// pixel's center is no frame pixel's, the view reads the grain at
/// each target pixel's own place, as it always has, within a level.
#[test]
fn grain_at_1_to_1_is_read_where_it_always_was() {
    let Some((device, queue)) = device("grain at 1:1 off the grid") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (48usize, 32usize);
    let (fw, fh) = (w as f32, h as f32);
    renderer.upload(&Halves::from_image(
        &WorkingImage {
            width: w,
            height: h,
            data: vec![0.1875; w * h * 3],
        },
        None,
    ));
    let edit = greycard_edit::Edit {
        grain: greycard_edit::Grain {
            amount: 1.5,
            size: 0.3,
            ..Default::default()
        },
        ..Default::default()
    };
    let (tw, th) = (w - 4, h - 4);
    let center = (fw / 2.0 + 0.31, fh / 2.0 - 0.27);
    let v = View {
        center,
        plane: (fw, fh),
        frame_size: (fw, fh),
        ..View::with_look(&edit)
    };
    assert!(!v.on_grid);
    let s = shot(&mut renderer, tw as u32, th as u32, &v);
    // The frame position under each target pixel's center.
    let own = |x: usize, y: usize| {
        (
            x as f32 + 0.5 - tw as f32 / 2.0 + center.0,
            y as f32 + 0.5 - th as f32 / 2.0 + center.1,
        )
    };
    let made = grain_export(&edit, (tw, th), (fw, fh), own);
    let snapped = grain_export(&edit, (tw, th), (fw, fh), |x, y| {
        magnify::snap(own(x, y), 1.0)
    });
    let (mut worst, mut apart) = (0.0f32, 0.0f32);
    for y in 0..th {
        for x in 0..tw {
            let p = s.get_pixel(x as u32, y as u32);
            let e = (y * tw + x) * 3;
            for k in 0..3 {
                worst = worst.max((f32::from(p[k]) / 255.0 - made[e + k]).abs());
                apart = apart.max((made[e + k] - snapped[e + k]).abs());
            }
        }
    }
    eprintln!("at 1:1: at most {:.2} levels", worst * 255.0);
    assert!(worst <= 1.0 / 255.0, "{} levels", worst * 255.0);
    // And the snap would have moved it: the check can tell.
    assert!(apart > 4.0 / 255.0, "{} levels", apart * 255.0);
}

/// What the grain costs a 4K draw at 400% (issue 597), for the cards
/// to be measured on: no grain, grain under the blocks (one read a
/// pixel), grain without them (the four reads of `grain_between`), and
/// grain at 100% for reference. Three draws to warm up, then the median
/// of nine, each moved by a pan so none is the last one again, and
/// each timed until the device has finished it. Prints, asserts
/// nothing on time.
#[test]
#[ignore]
fn grain_cost_at_4k() {
    let Some((device, queue)) = device("the grain's cost at 4K") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    let (w, h) = (1200usize, 800usize);
    let (fw, fh) = (w as f32, h as f32);
    renderer.upload(&Halves::from_image(
        &WorkingImage {
            width: w,
            height: h,
            data: vec![0.1875; w * h * 3],
        },
        None,
    ));
    let grained = greycard_edit::Edit {
        grain: greycard_edit::Grain {
            amount: 1.0,
            size: 0.5,
            ..Default::default()
        },
        ..Default::default()
    };
    let plain = greycard_edit::Edit::default();
    let at = |edit: &greycard_edit::Edit, zoom: f32, blocks: bool| View {
        zoom,
        blocks,
        center: (fw / 2.0 + 0.3, fh / 2.0 + 0.2),
        plane: (fw, fh),
        frame_size: (fw, fh),
        ..View::with_look(edit)
    };
    let (tw, th) = (3840u32, 2160u32);
    let mut moved = 0u32;
    let mut cost = |v: &View| {
        let mut draw = || {
            moved += 1;
            let v = View {
                center: (v.center.0 + 0.013 * moved as f32, v.center.1),
                ..v.clone()
            };
            let t = std::time::Instant::now();
            let _ = renderer.render(tw, th, &v);
            let _ = device.poll(gpu::PollType::wait_indefinitely());
            t.elapsed().as_secs_f64() * 1000.0
        };
        for _ in 0..3 {
            draw();
        }
        let mut ms: Vec<f64> = (0..9).map(|_| draw()).collect();
        ms.sort_by(f64::total_cmp);
        ms[4]
    };
    let info = device.adapter_info();
    println!("grain-cost: adapter {} ({:?})", info.name, info.backend);
    for (case, v) in [
        ("no-grain-400", at(&plain, 4.0, false)),
        ("grain-blocks-on-400", at(&grained, 4.0, true)),
        ("grain-blocks-off-400", at(&grained, 4.0, false)),
        ("grain-100", at(&grained, 1.0, false)),
    ] {
        println!("grain-cost: {case} {:.2} ms", cost(&v));
    }
}

/// A flat frame under grain finer than a pixel, up on a renderer of
/// its own, and the view of it at `zoom` about `center`, blocks or no.
fn grained(device: &gpu::Device, queue: &gpu::Queue) -> Renderer {
    let mut renderer = Renderer::new(device, queue);
    let (w, h) = (96usize, 64usize);
    renderer.upload(&Halves::from_image(
        &WorkingImage {
            width: w,
            height: h,
            data: vec![0.1875; w * h * 3],
        },
        None,
    ));
    renderer
}

fn grained_view(zoom: f32, center: (f32, f32), blocks: bool) -> View {
    let edit = greycard_edit::Edit {
        grain: greycard_edit::Grain {
            amount: 1.5,
            size: 0.3,
            ..Default::default()
        },
        ..Default::default()
    };
    View {
        zoom,
        blocks,
        center,
        plane: (96.0, 64.0),
        frame_size: (96.0, 64.0),
        ..View::with_look(&edit)
    }
}

/// The grain past 1:1 drawn ahead is drawn again for every draw: a pan
/// and a zoom on one renderer give what a renderer drawing that view
/// first gives, to the byte, and what the field read where it is drawn
/// gives (a renderer that draws nothing ahead), within a level, blocks
/// or no.
#[test]
fn the_grain_drawn_ahead_follows_a_pan_and_a_zoom() {
    use std::sync::atomic::Ordering;
    let Some((device, queue)) = device("the grain drawn ahead, panned and zoomed") else {
        return;
    };
    let mut kept = grained(&device, &queue);
    let (tw, th) = (120u32, 96u32);
    for blocks in [false, true] {
        for v in [
            grained_view(4.0, (40.3, 30.2), blocks),
            grained_view(4.0, (52.7, 33.9), blocks),
            grained_view(2.5, (52.7, 33.9), blocks),
            grained_view(2.0, (20.1, 25.6), blocks),
        ] {
            let before = kept.grain_field.draws.load(Ordering::Relaxed);
            let shown = shot(&mut kept, tw, th, &v);
            assert!(kept.grain_field.draws.load(Ordering::Relaxed) > before);
            assert!(kept.grain_field.held_size().is_some());
            let mut fresh = grained(&device, &queue);
            assert!(shown == shot(&mut fresh, tw, th, &v), "{v:?}: stale");
            let mut direct = grained(&device, &queue);
            direct.grain_field.refuse();
            let read = shot(&mut direct, tw, th, &v);
            assert_eq!(direct.grain_field.draws.load(Ordering::Relaxed), 0);
            let worst = shown
                .pixels()
                .zip(read.pixels())
                .flat_map(|(a, b)| (0..3).map(move |k| a[k].abs_diff(b[k])))
                .max()
                .unwrap();
            eprintln!(
                "zoom {} blocks {blocks}: {worst} levels from the field read",
                v.zoom
            );
            assert!(
                worst <= 1,
                "zoom {} blocks {blocks}: {worst} levels",
                v.zoom
            );
        }
    }
    // Back at 1:1 the texture is let go of.
    let _ = shot(&mut kept, tw, th, &grained_view(1.0, (48.0, 32.0), false));
    assert_eq!(kept.grain_field.held_size(), None);
}

/// At 1:1 and below nothing is drawn ahead and no texture is made: the
/// grain is read where each pixel is drawn, as it always was.
#[test]
fn no_grain_is_drawn_ahead_at_1_to_1() {
    use std::sync::atomic::Ordering;
    let Some((device, queue)) = device("no grain drawn ahead at 1:1") else {
        return;
    };
    let mut renderer = grained(&device, &queue);
    for zoom in [1.0f32, 0.5] {
        let _ = shot(
            &mut renderer,
            80,
            60,
            &grained_view(zoom, (48.3, 32.1), false),
        );
    }
    assert_eq!(renderer.grain_field.draws.load(Ordering::Relaxed), 0);
    assert_eq!(renderer.grain_field.held_size(), None);
}
