//! The corners past the picture's edge as the window draws them, held to
//! what the export writes and to `greycard_render::edges`.

use greycard_core::image::WorkingImage;
use greycard_edit::Edit;
use greycard_edit::geometry::{Crop, Geometry};
use greycard_render::edges::Past;
use greycard_render::export::{self, Format, Pixels, Settings};

use super::*;
use crate::testing::device;
use greycard_render::edges::{Edges, Reach};
use half::f16;

fn turned(angle: f32, vertical: f32) -> Geometry {
    Geometry {
        angle,
        vertical,
        crop: Some(Crop::of([0.0, 0.0, 1.0, 1.0])),
        past_edge: true,
        fill_edge: true,
        ..Geometry::default()
    }
}

/// A picture with something to see at every pixel, its color running on
/// past its edges as [`beyond`] has it.
fn value(x: i64, y: i64) -> [f32; 3] {
    let (x, y) = (x as f32, y as f32);
    let wave = 0.06 * (x * 0.9).sin() * (y * 0.7).cos();
    [
        0.2 + 0.001 * x + wave,
        0.22 + 0.001 * y,
        0.18 + 0.0008 * (x - y) - wave,
    ]
    .map(|v| v.max(0.01))
}

fn picture(w: usize, h: usize) -> WorkingImage {
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        *px = value((i % w) as i64, (i / w) as i64);
    }
    image
}

/// The strips `g` asks for round a `w` by `h` picture, each pixel
/// `make`'s of its side and place.
fn strips(
    g: &Geometry,
    (w, h): (usize, usize),
    make: impl Fn(usize, i64, i64) -> [f32; 3],
) -> Arc<Edges> {
    let reach = Reach::of(g, w, h, None).unwrap().unwrap();
    let mut data = [None, None, None, None];
    for (side, rect) in reach.strips(w, h).into_iter().enumerate() {
        data[side] = rect.map(|r| {
            (0..r.width * r.height)
                .flat_map(|i| {
                    let (x, y) = ((i % r.width) as i64, (i / r.width) as i64);
                    make(side, r.x + x, r.y + y).map(f16::from_f32)
                })
                .collect()
        });
    }
    Arc::new(Edges::new((w, h), reach, data).unwrap())
}

fn view(edit: &Edit, (w, h): (usize, usize)) -> View {
    let g = &edit.geometry;
    let (sw, sh) = (w as f32, h as f32);
    let frame = g.frame(sw, sh, None);
    let mut v = View::with_look(edit);
    v.center = (frame.size.0 / 2.0, frame.size.1 / 2.0);
    v.matrix = g.matrix(sw, sh);
    v.persp = g.perspective(sw, sh);
    v.plane = g.plane_size(sw, sh);
    v.cubic = g.resamples();
    v.frame_origin = frame.origin;
    v.frame_size = frame.size;
    v.empty_black = true;
    v
}

/// The file's bytes for `image` under `edit`, `past` its edge.
fn written(image: &WorkingImage, edit: &Edit, past: Past<'_>) -> (u32, u32, Vec<u8>) {
    let framed = greycard_render::geometry::apply_past(image, &edit.geometry, past).unwrap();
    let mut whole = edit.clone();
    whole.geometry = whole
        .geometry
        .decided_at(image.width as f32, image.height as f32, None);
    whole.geometry.past_edge = false;
    let made = export::render(
        &framed,
        &whole,
        &greycard_edit::NoStores,
        (image.width as u32, image.height as u32),
        &Settings {
            format: Format::Png,
            dither: false,
            ..Settings::default()
        },
        &Default::default(),
        1.0,
        None,
        greycard_render::finish::Source::SCENE,
        None,
        None,
    );
    let Pixels::Eight(bytes) = made.pixels else {
        panic!("eight bits asked for");
    };
    (made.width, made.height, bytes)
}

/// The scopes' draw of `v`, which is what the file will hold.
fn drawn(renderer: &mut Renderer, w: u32, h: u32, v: &View) -> image::RgbaImage {
    let _ = renderer.render(w, h, v);
    let target = renderer.make_target("edges shot", w, h);
    let mut encoder = renderer
        .device
        .create_command_encoder(&gpu::CommandEncoderDescriptor::default());
    renderer.draw(&mut encoder, &target, v, false);
    renderer.queue.submit(Some(encoder.finish()));
    renderer.read_back(&target).expect("read back")
}

/// The window draws a filled corner as the export writes it, and a
/// mirrored one as the reference has it, pixel for pixel at 1:1: straight
/// and leaning, turned and flipped, and with a look whose color reads the
/// pixels about each (the mixer, and the black and white's wide mean),
/// which run on into the fill.
#[test]
fn the_corners_are_drawn_as_the_export_writes_them() {
    let Some((device, queue)) = device("the corners against the export") else {
        return;
    };
    let size = (96usize, 64usize);
    let image = picture(size.0, size.1);
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&Halves::from_image(&image, None));
    let mut looks = vec![("plain", Edit::default())];
    let mut mixed = Edit::default();
    mixed.mixer.enabled = true;
    mixed.mixer.saturation = [0.6, -0.4, 0.5, 0.3, -0.5, 0.4, 0.2, -0.3];
    mixed.light.tone.contrast = 0.2;
    looks.push(("mixed", mixed));
    let mut grey = Edit::default();
    grey.bw.enabled = true;
    grey.bw.weights = [0.8, -0.5, 0.4, 0.6, -0.7, 0.3, 0.2, -0.4];
    looks.push(("black and white", grey));
    let mut geometries = vec![turned(10.0, 0.0), turned(-6.0, 12.0)];
    geometries.push(Geometry {
        turns: 1,
        ..turned(8.0, 0.0)
    });
    geometries.push(Geometry {
        flip: true,
        ..turned(-14.0, 0.0)
    });
    for g in geometries {
        // Another run of color than the picture's, a step at the edge.
        let made = strips(&g, size, |side, x, y| {
            value(x, y).map(|v| v * (1.2 + 0.2 * side as f32))
        });
        for (name, look) in &looks {
            let edit = Edit {
                geometry: g.clone(),
                ..look.clone()
            };
            for (past, shown) in [
                (Past::Made(&made), PastEdge::Filled),
                (Past::Mirrored, PastEdge::Mirrored),
            ] {
                let (w, h, bytes) = written(&image, &edit, past);
                renderer.set_edges(Some(made.clone()));
                let mut v = view(&edit, size);
                v.past = shown;
                let got = drawn(&mut renderer, w, h, &v);
                // On the picture and past it: the color's means are taken
                // before the turn here and after it there, so a look that
                // reads them is a little apart in both alike.
                let frame = edit.geometry.frame(size.0 as f32, size.1 as f32, None);
                let mut apart = [(0u8, 0u64, 0u64); 2];
                for ((x, y, px), file) in got.enumerate_pixels().zip(bytes.as_chunks::<3>().0) {
                    let q = (
                        frame.origin.0 + x as f32 + 0.5,
                        frame.origin.1 + y as f32 + 0.5,
                    );
                    let s = g.to_source(q, size.0 as f32, size.1 as f32);
                    let on = s.0 >= 0.0 && s.1 >= 0.0 && s.0 < size.0 as f32 && s.1 < size.1 as f32;
                    let (most, sum, n) = &mut apart[usize::from(!on)];
                    for c in 0..3 {
                        let d = px[c].abs_diff(file[c]);
                        *most = d.max(*most);
                        *sum += u64::from(d);
                        *n += 1;
                    }
                }
                let what = format!(
                    "{name}, {shown:?}, turned {} leaning {} turns {} flip {}",
                    g.angle, g.vertical, g.turns, g.flip
                );
                let limit = match *name {
                    "plain" => (2, 0.3),
                    "mixed" => (6, 0.5),
                    _ => (28, 1.3),
                };
                for (most, sum, n) in apart {
                    let mean = sum as f64 / n as f64;
                    assert!(
                        n > 0 && most <= limit.0 && mean < limit.1,
                        "{what}: {apart:?}"
                    );
                }
                assert!(bytes.as_chunks::<3>().0.iter().all(|p| *p != [0, 0, 0]));
            }
        }
    }
}

/// Each corner shows its own strip at every zoom, for a source gone up
/// reduced and for strips reduced further to fit the device; the picture
/// between them is as it is without them.
#[test]
fn each_strip_stands_on_its_side_however_small() {
    let Some((device, queue)) = device("the strips' places") else {
        return;
    };
    let size = (600usize, 400usize);
    let flat = |v: f32| {
        let mut image = WorkingImage::new(size.0, size.1);
        image.data.fill(v);
        image
    };
    let light = [0.05f32, 0.1, 0.4, 0.8];
    let g = turned(20.0, 0.0);
    let made = strips(&g, size, |side, _, _| [light[side]; 3]);
    let edit = Edit {
        geometry: g.clone(),
        ..Edit::default()
    };
    let (uw, uh) = (size.0 as f32, size.1 as f32);
    // The device's side: whole, the strips alone past it, and the source
    // too.
    for most in [8192u32, 700, 300] {
        let mut renderer = Renderer::new(&device, &queue);
        renderer.most_side = most;
        // What each side's light is drawn as.
        let mut shades = Vec::new();
        for v in light {
            renderer.upload(&Halves::from_image(&flat(v), None));
            let plain = view(&Edit::default(), size);
            shades.push(drawn(&mut renderer, 60, 40, &plain).get_pixel(30, 20).0[0]);
        }
        renderer.upload(&Halves::from_image(&flat(0.18), None));
        renderer.set_edges(Some(made.clone()));
        for zoom in [1.0f32, 0.37, 0.1] {
            let mut v = view(&edit, size);
            v.past = PastEdge::Filled;
            v.zoom = zoom;
            let (w, h) = ((uw * zoom) as u32, (uh * zoom) as u32);
            let got = drawn(&mut renderer, w, h, &v);
            assert!(!renderer.edges_refused());
            let frame = g.frame(uw, uh, None);
            let mut seen = [0usize; 4];
            for y in 0..h {
                for x in 0..w {
                    let q = (
                        frame.origin.0
                            + frame.size.0 / 2.0
                            + (x as f32 + 0.5 - w as f32 / 2.0) / zoom,
                        frame.origin.1
                            + frame.size.1 / 2.0
                            + (y as f32 + 0.5 - h as f32 / 2.0) / zoom,
                    );
                    let (sx, sy) = g.to_source(q, uw, uh);
                    // Well inside one strip.
                    let clear = 12.0 / zoom.min(1.0);
                    let side = if sy < -clear {
                        2
                    } else if sy > uh + clear {
                        3
                    } else if sx < -clear && sy > clear && sy < uh - clear {
                        0
                    } else if sx > uw + clear && sy > clear && sy < uh - clear {
                        1
                    } else {
                        continue;
                    };
                    seen[side] += 1;
                    let px = got.get_pixel(x, y).0;
                    assert!(
                        px[0].abs_diff(shades[side]) <= 1,
                        "side {side} at {zoom} on {most}: {px:?}, not {}",
                        shades[side]
                    );
                }
            }
            if zoom >= 0.37 {
                assert!(seen.iter().all(|n| *n > 3), "{seen:?} at {zoom}");
            }
        }
    }
}

/// While cropping the frame is the turned source's bounds: the corners
/// are filled within the crop and the canvas outside it; and with nothing
/// to show past the edge, or nothing made, all is as without the fill.
#[test]
fn a_crop_being_drawn_is_filled_within_itself() {
    let Some((device, queue)) = device("the corners while cropping") else {
        return;
    };
    let size = (96usize, 64usize);
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&Halves::from_image(&picture(size.0, size.1), None));
    let edit = Edit {
        geometry: turned(12.0, 0.0),
        ..Edit::default()
    };
    let canvas = [1.0, 0.0, 1.0];
    let base = View {
        empty_black: false,
        canvas,
        ..view(&edit, size)
    };
    let (w, h) = (size.0 as u32, size.1 as u32);
    let plain = drawn(&mut renderer, w, h, &base);
    let on_canvas = |p: &image::Rgba<u8>| p.0[..3] == [255, 0, 255];
    let within = [0.0, 0.0, 96.0, 32.0];
    let half = drawn(
        &mut renderer,
        w,
        h,
        &View {
            past: PastEdge::Mirrored,
            past_within: Some(within),
            ..base.clone()
        },
    );
    let mut filled = 0;
    for (x, y, p) in half.enumerate_pixels() {
        let was = plain.get_pixel(x, y);
        if y >= 32 {
            assert_eq!(on_canvas(p), on_canvas(was), "{x},{y}");
        } else {
            assert!(!on_canvas(p), "{x},{y}");
            filled += usize::from(on_canvas(was));
        }
    }
    assert!(filled > 100, "{filled}");
    // Asked for and not there: the black it was.
    let black = View {
        empty_black: true,
        ..base.clone()
    };
    let none = View {
        past: PastEdge::Filled,
        ..black.clone()
    };
    let (a, b) = (
        drawn(&mut renderer, w, h, &black),
        drawn(&mut renderer, w, h, &none),
    );
    assert!(a == b);
}

/// The scopes follow a crop moved over the mirrored corners: what they
/// count of the picture is what lies in it.
#[test]
fn the_scopes_follow_the_crop_over_the_corners() {
    let Some((device, queue)) = device("the corners' scopes") else {
        return;
    };
    let size = (96usize, 64usize);
    let edit = Edit {
        geometry: turned(12.0, 0.0),
        ..Edit::default()
    };
    let cropped = |within: [f32; 4]| View {
        empty_black: false,
        past: PastEdge::Mirrored,
        past_within: Some(within),
        ..view(&edit, size)
    };
    let bins = |renderer: &mut Renderer, v: &View| {
        for _ in 0..100 {
            let (bins, in_flight) = renderer.analyze_with_zoom(v, Scope::Rgb, None, 1);
            if !in_flight && let Some((_, _, bins)) = bins {
                return bins.to_vec();
            }
            let _ = renderer.device.poll(gpu::PollType::wait_indefinitely());
        }
        panic!("the scopes never landed");
    };
    let up = || {
        let mut renderer = Renderer::new(&device, &queue);
        renderer.upload(&Halves::from_image(&picture(size.0, size.1), None));
        renderer
    };
    let (top, whole) = (
        cropped([0.0, 0.0, 96.0, 32.0]),
        cropped([0.0, 0.0, 96.0, 64.0]),
    );
    let mut renderer = up();
    let first = bins(&mut renderer, &top);
    let moved = bins(&mut renderer, &whole);
    assert_ne!(first, moved);
    assert_eq!(moved, bins(&mut up(), &whole));
}

/// Strips the card has no room for are drawn as nothing past the edge,
/// said, and not asked for again; the next ones are.
#[test]
fn strips_refused_by_the_card_leave_the_corners_empty() {
    let Some((device, queue)) = device("the corners refused") else {
        return;
    };
    let size = (96usize, 64usize);
    let (w, h) = (size.0 as u32, size.1 as u32);
    let edit = Edit {
        geometry: turned(12.0, 0.0),
        ..Edit::default()
    };
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&Halves::from_image(&picture(size.0, size.1), None));
    let empty = view(&edit, size);
    let filled = View {
        past: PastEdge::Filled,
        ..empty.clone()
    };
    let white = |g: &Geometry| strips(g, size, |_, _, _| [0.8; 3]);
    let black = drawn(&mut renderer, w, h, &empty);
    renderer.refuse_upload_from = 1;
    renderer.set_edges(Some(white(&edit.geometry)));
    assert!(drawn(&mut renderer, w, h, &filled) == black);
    assert!(renderer.edges_refused());
    // The room back: still not asked for these, and for the next.
    renderer.refuse_upload_from = 0;
    assert!(drawn(&mut renderer, w, h, &filled) == black);
    renderer.set_edges(Some(white(&edit.geometry)));
    assert!(!renderer.edges_refused());
    assert!(drawn(&mut renderer, w, h, &filled) != black);
}

/// A renderer that follows another draws its corners too, from the one
/// texture, and those that come after.
#[test]
fn one_that_follows_draws_the_corners() {
    let Some((device, queue)) = device("the corners in a second view") else {
        return;
    };
    let size = (96usize, 64usize);
    let (w, h) = (size.0 as u32, size.1 as u32);
    let edit = Edit {
        geometry: turned(12.0, 0.0),
        ..Edit::default()
    };
    let mut first = Renderer::new(&device, &queue);
    first.upload(&Halves::from_image(&picture(size.0, size.1), None));
    let v = View {
        past: PastEdge::Filled,
        ..view(&edit, size)
    };
    let mut second = first.sibling();
    second.follow(&first);
    let black = drawn(&mut second, w, h, &v);
    for grey in [0.8, 0.3] {
        first.set_edges(Some(strips(&edit.geometry, size, |_, _, _| [grey; 3])));
        let made = drawn(&mut first, w, h, &v);
        assert!(made != black);
        second.follow(&first);
        assert!(drawn(&mut second, w, h, &v) == made);
    }
    second.follow_nothing();
    assert!(second.edges.is_empty());
}
