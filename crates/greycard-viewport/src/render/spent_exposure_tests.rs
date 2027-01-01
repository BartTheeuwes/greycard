//! A move of the Exposure over a film's print, which the film spent: the
//! view is drawn again only where its pixels depend on the move.

use super::tests::{field, local_of};
use super::*;
use greycard_core::image::WorkingImage;
use greycard_edit::mask::{Component, Mode};
use greycard_edit::{Edit, Look, Mask};
use greycard_render::finish::{Baked, FilmPrint};

use crate::testing::device;

const W: u32 = 360;
const H: u32 = 240;

fn film() -> Source {
    Source::Film(FilmPrint::of(1.3, FilmPrint::GREYS.map(|g| 0.8 * g + 0.55)))
}

/// `edit`'s view over `source` at `exposure`, with `locals`.
fn view(edit: &Edit, source: Source, exposure: f32, locals: Vec<Local>) -> View {
    let (w, h) = (W as f32, H as f32);
    let mut v = View {
        center: (w / 2.0, h / 2.0),
        plane: (w, h),
        frame_size: (w, h),
        source,
        locals,
        ..View::with_look(edit)
    };
    v.light.exposure = exposure;
    v
}

/// `v` drawn as it is given, past [`Renderer::render`] and what it takes
/// for the same view.
fn drawn_bare(r: &Renderer, v: &View) -> Vec<u8> {
    let target = r.make_target("a bare draw", W, H);
    let mut encoder = r.device.create_command_encoder(&Default::default());
    r.draw(&mut encoder, &target, v, true);
    r.queue.submit(Some(encoder.finish()));
    r.read_back(&target).expect("read back").into_raw()
}

fn read(r: &Renderer, target: &gpu::Texture) -> Vec<u8> {
    r.read_back(target).expect("read back").into_raw()
}

fn gradient() -> Shape {
    Shape::Linear {
        from: [0.0, 0.0],
        to: [0.0, 0.8],
        curvature: 0.0,
    }
}

/// A mask of `shapes` whose own Light moves the picture under it.
fn lifted(shapes: Vec<(Shape, Mode)>) -> Local {
    let mut local = local_of(shapes);
    local.baked.light.exposure = 0.8;
    local.baked.light.tone.contrast = 1.2;
    local
}

fn luminance() -> Shape {
    Shape::Luminance {
        low: 0.45,
        high: 0.8,
        low_feather: 0.1,
        high_feather: 0.05,
    }
}

fn renderer(what: &str) -> Option<Renderer> {
    let (device, queue) = device(what)?;
    let image = field();
    let mut r = Renderer::new(&device, &queue);
    r.upload(&Halves::from_image(&image, None));
    r.set_guide(&greycard_render::finish::guide_plane(&image));
    r.wide_mean.quiet = std::time::Duration::ZERO;
    Some(r)
}

/// An Exposure the film spent is not drawn for, under any look that does
/// not read it, and the picture left up is the one a draw at the new
/// Exposure makes, to the bit. Over a raw's scene it is drawn as ever,
/// and over the print every other move is.
#[test]
fn an_exposure_the_film_spent_draws_nothing_again() {
    let Some(mut r) = renderer("a film's spent Exposure") else {
        return;
    };
    let plain = Edit::default();
    let mut toned = Edit::default();
    toned.light.tone.contrast = 1.3;
    toned.light.tone.highlights = -0.8;
    toned.light.tone.shadows = 0.7;
    toned.light.tone.midtones = 0.4;
    toned.light.tone.whites = 0.3;
    toned.light.tone.blacks = -0.2;
    let mut finished = toned.clone();
    finished.vignette.amount = -1.5;
    finished.grain.enabled = true;
    finished.grain.amount = 0.5;
    finished.output_sharpen.amount = 1.0;
    finished.color.vibrance = 0.4;
    let mut mono = toned.clone();
    mono.bw.enabled = true;
    mono.bw.weights[1] = 0.6;
    let drawn_mask = || vec![lifted(vec![(gradient(), Mode::Add)])];
    for (what, edit, locals) in [
        ("as it is", &plain, vec![]),
        ("the tone sliders", &toned, vec![]),
        ("the finish", &finished, vec![]),
        ("black and white", &mono, vec![]),
        ("a drawn mask", &toned, drawn_mask()),
    ] {
        let at = |e: f32| view(edit, film(), e, locals.clone());
        // The black and white's wide mean up, which draws once more.
        let mut target = r.render(W, H, &at(0.0)).0;
        while let (t, true) = r.render(W, H, &at(0.0)) {
            target = t;
        }
        let up = read(&r, &target);
        for e in [0.1, 1.7, -2.3] {
            let (target, drew) = r.render(W, H, &at(e));
            assert!(!drew, "{what} at {e}: drawn again");
            assert!(read(&r, &target) == up, "{what} at {e}: another picture");
            assert!(
                drawn_bare(&r, &at(e)) == up,
                "{what} at {e}: the draw left out made another"
            );
        }
        // A new print, as the develop asked for lands, is drawn.
        r.redraw = true;
        assert!(r.render(W, H, &at(1.7)).1, "{what}: a new print");
        let mut other = at(1.7);
        other.light.tone.contrast += 0.1;
        assert!(r.render(W, H, &other).1, "{what}: the Contrast");

        let scene = |e: f32| view(edit, Source::SCENE, e, locals.clone());
        r.render(W, H, &scene(0.0));
        assert!(r.render(W, H, &scene(0.5)).1, "{what}: a scene's");
    }
}

/// A mask that reads the picture reads it at the Exposure, whatever the
/// film did with it: every move is drawn, as it was, and the picture
/// moves. One switched off is drawn too, its overlay being the mask.
#[test]
fn a_range_mask_over_a_print_is_drawn_at_every_exposure() {
    let Some(mut r) = renderer("a range mask over a film's print") else {
        return;
    };
    let edit = Edit::default();
    let mut off = lifted(vec![(luminance(), Mode::Add)]);
    off.enabled = false;
    // Its chroma's edge within the field's, which the Exposure scales.
    let blue = Shape::Color {
        hue: 250.0,
        width: 60.0,
        hue_feather: 30.0,
        chroma: 0.12,
        chroma_feather: 0.06,
    };
    for (what, locals, show) in [
        (
            "a lightness window",
            vec![lifted(vec![(luminance(), Mode::Add)])],
            None,
        ),
        (
            "a color window",
            vec![lifted(vec![(blue, Mode::Add)])],
            None,
        ),
        (
            "a window in a drawn shape",
            vec![
                lifted(vec![(gradient(), Mode::Add)]),
                lifted(vec![
                    (gradient(), Mode::Add),
                    (luminance(), Mode::Intersect),
                ]),
            ],
            None,
        ),
        ("one off, on show", vec![off], Some(0)),
    ] {
        let at = |e: f32| View {
            show_mask: show,
            ..view(&edit, film(), e, locals.clone())
        };
        let mut last = read_after(&mut r, &at(0.0)).0;
        for e in [0.6, 1.4] {
            let (now, drew) = read_after(&mut r, &at(e));
            assert!(drew, "{what} at {e}: left as it was");
            assert!(now == drawn_bare(&r, &at(e)), "{what} at {e}");
            assert!(now != last, "{what} at {e}: the mask did not move");
            last = now;
        }
    }
}

fn read_after(r: &mut Renderer, v: &View) -> (Vec<u8>, bool) {
    let (target, drew) = r.render(W, H, v);
    (read(r, &target), drew)
}

/// The scopes and the curve's histogram are not taken again for an
/// Exposure the film spent, and are under a mask that reads the picture.
#[test]
fn the_scopes_of_a_print_are_not_taken_for_a_spent_exposure() {
    let Some(mut r) = renderer("the scopes of a film's print") else {
        return;
    };
    let edit = Edit::default();
    let settle = |r: &mut Renderer, v: &View| {
        for _ in 0..100 {
            let scopes = r.analyze(v, Scope::Rgb, None).1;
            let tap = r.histogram_at(v, Tap::BeforeCurves, None).1;
            if !scopes && !tap {
                return;
            }
            let _ = r.device.poll(gpu::PollType::wait_indefinitely());
        }
        panic!("the scopes never landed");
    };
    let range = || vec![lifted(vec![(luminance(), Mode::Add)])];
    for (what, source, locals, again) in [
        ("a print", film(), vec![], false),
        ("a print under a range mask", film(), range(), true),
        ("a scene", Source::SCENE, vec![], true),
    ] {
        let at = |e: f32| view(&edit, source, e, locals.clone());
        r.render(W, H, &at(0.0));
        settle(&mut r, &at(0.0));
        assert_eq!(r.analyze(&at(1.0), Scope::Rgb, None).1, again, "{what}");
        assert_eq!(
            r.histogram_at(&at(1.0), Tap::BeforeCurves, None).1,
            again,
            "{what}: the curve's"
        );
        settle(&mut r, &at(1.0));
    }
}

/// Over a film's print neither side puts on what the film took: not a
/// mask's Exposure, its white balance, or its Detail, handed its planes
/// or not, nor a vignette in the scene.
/// The regions its Shadows and Highlights read still move by them, the
/// same on both sides.
#[test]
fn the_light_a_film_took_is_not_put_on_its_print() {
    let Some(mut r) = renderer("the light a film took") else {
        return;
    };
    let image = field();
    let seen = WorkingImage {
        width: image.width,
        height: image.height,
        data: image
            .data
            .iter()
            .map(|v| half::f16::from_f32(*v).to_f32())
            .collect(),
    };
    let guide = greycard_render::finish::guide_plane(&image);
    let (w, h) = (image.width as f32, image.height as f32);
    let to_out = greycard_render::export::Space::Srgb.matrix();
    let shift = greycard_render::testing::white_shift();
    let planes = Arc::new(super::tests::parity_planes(image.width, image.height));
    let bands = planes.to_image();
    r.set_detail(Some(&planes));
    // A mask over the top, at `exposure` and `white`, its Shadows and a
    // mixer that reads the mean raised where asked.
    let edit = |light: bool, tone: bool| {
        let mut e = Edit::default();
        let mut look = Look::default();
        if light {
            look.light.exposure = -1.35;
            look.white_balance = greycard_edit::LocalWhite::Absolute {
                temperature: 3200.0,
                tint: 0.004,
            };
            look.detail = greycard_edit::Detail {
                clarity: 0.8,
                dehaze: 0.6,
                sharpen: -1.0,
                ..Default::default()
            };
            e.vignette.enabled = true;
            e.vignette.amount = -1.2;
        }
        if tone {
            look.light.tone.shadows = 1.5;
            look.light.tone.highlights = -1.0;
            look.mixer.enabled = true;
            look.mixer.saturation[5] = 0.5;
        }
        e.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            mask: Mask {
                components: vec![Component {
                    shape: gradient(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            look,
            ..Default::default()
        });
        e
    };
    let mut both = |e: &Edit| {
        let locals = vec![Local::of(
            &e.adjustments[0],
            h / w,
            vec![None],
            Some(&shift),
        )];
        let v = View {
            center: (w / 2.0, h / 2.0),
            plane: (w, h),
            frame_size: (w, h),
            source: film(),
            locals: locals.clone(),
            ..View::with_look(e)
        };
        let target = r.render(w as u32, h as u32, &v).0;
        let shown = r.read_back(&target).expect("read back");
        let gpu: Vec<u8> = shown.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let cpu = greycard_render::finish::finish_with(
            &seen,
            None,
            &Baked::global(e, film()),
            &locals,
            |x, y| ((x as f32 + 0.5) / w, (y as f32 + 0.5) / w),
            |x, y| {
                let at = e
                    .vignette
                    .at((x as f32 + 0.5) / w, (y as f32 + 0.5) / h, w / h);
                let on = if e.vignette.is_off() { 0.0 } else { 1.0 };
                (on * e.vignette.amount * at, None)
            },
            Some((&guide, w)),
            Some((&bands, &planes.meta)),
            None,
            &to_out,
            |v: f32| v,
        );
        let worst = cpu
            .iter()
            .zip(&gpu)
            .map(|(c, g)| (c - f32::from(*g) / 255.0).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 2.5 / 255.0, "GPU against CPU: {worst}");
        (cpu, gpu)
    };
    let bare = both(&edit(false, false));
    assert!(both(&edit(true, false)) == bare, "light put on the print");
    let toned = both(&edit(false, true));
    let read = both(&edit(true, true));
    assert!(toned.1 != bare.1 && read.1 != toned.1, "the regions moved");
}
