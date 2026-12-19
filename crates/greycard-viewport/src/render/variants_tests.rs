use super::variants::{Features, MOST_KEPT, specialize};
use super::*;
use crate::testing::device;
use greycard_core::image::WorkingImage;

const WGSL: &str = include_str!("../viewport.wgsl");

/// Every variant of the shader, each combination of its parts, parses
/// and validates, and the full one is the file itself.
#[test]
fn every_variant_parses_and_validates() {
    assert_eq!(specialize(WGSL, Features::ALL), WGSL);
    let names = Features::NAMES;
    for bits in 0..1u32 << names.len() {
        let features = names
            .iter()
            .enumerate()
            .fold(Features::NONE, |f, (i, (_, part))| {
                f.with(*part, bits & 1 << i != 0)
            });
        let source = specialize(WGSL, features);
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{features:?}:\n{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{features:?}: {e:?}"));
    }
}

/// Every part is marked in the shader, and a variant with none is
/// smaller than the full one by each.
#[test]
fn every_part_is_marked() {
    let none = specialize(WGSL, Features::NONE).len();
    for (name, part) in Features::NAMES {
        assert!(
            // By the line, trimmed: a Windows checkout ends them CRLF.
            WGSL.lines().any(|l| l.trim() == format!("// #if {name}")),
            "no part is marked {name}"
        );
        assert!(
            specialize(WGSL, part).len() > none,
            "{name} leaves nothing out"
        );
    }
}

/// An edit drawn in the cases: its look, a look table, a camera
/// profile's tone curve, and its masks; and the parts its draw runs.
struct Case {
    name: &'static str,
    edit: greycard_edit::Edit,
    table: Option<lut::Look>,
    profile: bool,
    parts: Features,
}

/// A radial mask about `center`, every part of its look `look`.
fn radial(center: [f32; 2], look: greycard_edit::Look) -> greycard_edit::Adjustment {
    use greycard_edit::mask::{Component, Mode, Shape};
    greycard_edit::Adjustment {
        id: 1,
        mask: greycard_edit::Mask {
            components: vec![Component {
                shape: Shape::Radial {
                    center,
                    radius: [0.3, 0.25],
                    angle: 20.0,
                    feather: 0.6,
                },
                mode: Mode::Add,
                ..Default::default()
            }],
            ..Default::default()
        },
        look,
        ..Default::default()
    }
}

/// The spread of edits the variants are held to the full shader on:
/// the default, and each part on, alone and with others.
fn cases() -> Vec<Case> {
    use Features as F;
    use greycard_edit::{DisplayCurve, Edit, Look};
    let table = || Some(lut::Look::new(super::tests::look_tables()[0].clone(), 0.8).unwrap());
    let case = |name, edit, parts| Case {
        name,
        edit,
        table: None,
        profile: false,
        parts,
    };
    // What a mask alone brings in: its weights, the Oklab pass and the
    // color curves, which a local may take part in.
    let masked = F::MASKS | F::OKLAB | F::SHADE | F::GAMUT;
    let mut cases = vec![case("default", Edit::default(), F::GAMUT)];
    cases.push(Case {
        table: table(),
        ..case("look table", Edit::default(), F::GAMUT | F::LOOK)
    });
    let agx = Edit {
        display_curve: DisplayCurve::Agx,
        ..Edit::default()
    };
    cases.push(case("AgX", agx.clone(), F::AGX));
    cases.push(Case {
        table: table(),
        ..case("AgX and a look table", agx, F::AGX | F::LOOK)
    });
    cases.push(Case {
        profile: true,
        ..case("profile curve", Edit::default(), F::PROFILE | F::GAMUT)
    });
    cases.push(Case {
        table: table(),
        profile: true,
        ..case(
            "profile curve and a look table",
            Edit::default(),
            F::PROFILE | F::GAMUT | F::LOOK,
        )
    });
    let mut grain = Edit::default();
    grain.grain.amount = 1.2;
    grain.grain.size = 1.5;
    cases.push(case("grain", grain, F::GAMUT | F::GRAIN));
    let mut bw = Edit::default();
    bw.bw.enabled = true;
    bw.bw.weights = greycard_edit::bw::Filter::Orange.weights();
    bw.bw.weights[0] = -1.0;
    bw.bw.strength = 1.5;
    cases.push(case(
        "black and white",
        bw.clone(),
        F::OKLAB | F::BW | F::GAMUT,
    ));
    let mut curves = Edit::default();
    curves.curves.red_green = vec![[0.0, 0.85], [1.0, 0.85]];
    cases.push(case(
        "color curves alone",
        curves.clone(),
        F::SHADE | F::GAMUT,
    ));
    let mut color = curves;
    color.mixer.enabled = true;
    color.mixer.hue[2] = 20.0;
    color.mixer.saturation[5] = -0.4;
    color.color.enabled = true;
    color.color.vibrance = 0.3;
    color.tint.enabled = true;
    color.tint.amount = 0.2;
    color.tint.hue = 80.0;
    cases.push(case(
        "mixer, color curves, and tint",
        color,
        F::OKLAB | F::SHADE | F::GAMUT,
    ));
    let mut exposed = Edit::default();
    exposed.adjustments.push(radial(
        [0.4, 0.3],
        Look {
            light: greycard_edit::Light {
                exposure: 0.7,
                ..Default::default()
            },
            ..Look::default()
        },
    ));
    cases.push(case("a mask", exposed, masked));
    // A mask with every part of a look it can take that the shader
    // marks: the mixer, the color, its curves, grain, and its share of
    // the output sharpen.
    let mut rich = Look::default();
    rich.mixer.enabled = true;
    rich.mixer.luminance[1] = 0.5;
    rich.color.enabled = true;
    rich.color.saturation = 0.4;
    rich.curves.blue_yellow = vec![[0.0, 0.3], [1.0, 0.3]];
    rich.grain.enabled = true;
    rich.grain.amount = 0.8;
    rich.detail.enabled = true;
    rich.detail.output_sharpen = 1.0;
    let mut everything = Edit::default();
    everything.adjustments.push(radial([0.5, 0.35], rich));
    cases.push(case(
        "a mask with the mixer, color, curves, grain, and sharpen",
        everything,
        masked | F::GRAIN | F::OSHARP,
    ));
    // A range mask, which reads the picture before the look.
    let mut ranged = Edit::default();
    let mut window = radial(
        [0.5, 0.3],
        Look {
            light: greycard_edit::Light {
                exposure: -0.6,
                ..Default::default()
            },
            ..Look::default()
        },
    );
    window.mask.components[0].shape = greycard_edit::mask::Shape::skin();
    ranged.adjustments.push(window);
    cases.push(case("a range mask", ranged, masked));
    let mut warm = bw;
    warm.adjustments.push(radial(
        [0.6, 0.4],
        Look {
            white_balance: greycard_edit::LocalWhite::Absolute {
                temperature: 3000.0,
                tint: 0.004,
            },
            ..Look::default()
        },
    ));
    cases.push(case(
        "black and white under a warm mask",
        warm,
        masked | F::BW,
    ));
    let mut sharpened = Edit::default();
    sharpened.output_sharpen.enabled = true;
    sharpened.output_sharpen.amount = 1.0;
    sharpened.output_sharpen.radius = 1.0;
    cases.push(case("output sharpen", sharpened, F::GAMUT | F::OSHARP));
    cases
}

/// The view of `case` over a `full`-sized picture at `zoom`.
fn case_view(case: &Case, full: (u32, u32), zoom: f32) -> View {
    let locals = case
        .edit
        .adjustments
        .iter()
        .map(|a| Local::of(a, 1.0, vec![None; a.mask.components.len()], None))
        .collect();
    View {
        zoom,
        center: (full.0 as f32 / 2.0, full.1 as f32 / 2.0),
        plane: (full.0 as f32, full.1 as f32),
        frame_size: (full.0 as f32, full.1 as f32),
        locals,
        profile_tone: case
            .profile
            .then(|| super::tests::profile_tones()[0].clone()),
        ..View::with_look(&case.edit)
    }
}

/// `renderer`'s picture of `view`, drawn again whatever it holds,
/// through the variants as `build` builds them.
fn drawn(renderer: &mut Renderer, build: VariantBuild, (w, h): (u32, u32), view: &View) -> Vec<u8> {
    renderer.set_variant_build(build);
    renderer.redraw = true;
    let (target, _) = renderer.render(w, h, view);
    renderer.read_back(&target).unwrap().into_raw()
}

/// Each case's picture through its own variant is the full shader's
/// to the bit, at a zoom under 1:1, at it, and past it: the variant of
/// the parts the case runs, built, and the pipeline its draw went
/// through; the full shader's where the backend gets that variant wrong
/// (`variants::sound`).
#[test]
fn each_variant_draws_the_full_shaders_picture() {
    let Some((device, queue)) = device("the variants against the full shader") else {
        return;
    };
    let image = super::tests::parity_frame();
    let full = (image.width as u32, image.height as u32);
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&Halves::from_image(&image, None));
    for case in cases() {
        renderer.set_look(case.table.as_ref());
        for (zoom, size) in [(0.5, (24, 16)), (1.0, full), (2.5, (120, 80))] {
            let view = case_view(&case, full, zoom);
            let whole = drawn(&mut renderer, VariantBuild::Off, size, &view);
            let part = drawn(&mut renderer, VariantBuild::AtOnce, size, &view);
            let variants = renderer.variants.lock().unwrap();
            let sound = super::variants::sound(device.adapter_info().backend, case.parts);
            assert_eq!(
                variants.last,
                Some((case.parts, sound)),
                "{} at {zoom} drew through another pipeline",
                case.name
            );
            assert_eq!(variants.holds(case.parts), sound, "{}", case.name);
            drop(variants);
            super::variants::assert_the_same_picture(
                &part,
                &whole,
                &format!("{} at {zoom} against the full shader's", case.name),
            );
        }
    }
}

/// Every kind of draw the window makes through the viewport's shader,
/// each through its variant and held to the full shader's by
/// `VariantBuild::Checked`: the picture bare and its overlays alone
/// under focus peaking, with the clipping paint, a mask's red, and the
/// sharpen's mask; the scopes' analysis, weighed by a mask too; the
/// histogram tapped at each curve; and the camera's JPEG as the
/// compare view's tiles.
#[test]
fn every_kind_of_draw_through_a_variant_is_the_full_shaders() {
    let Some((device, queue)) = device("every kind of draw through a variant") else {
        return;
    };
    let image = super::tests::parity_frame();
    let full = (image.width as u32, image.height as u32);
    let mut renderer = Renderer::new(&device, &queue);
    renderer.set_variant_build(VariantBuild::Checked);
    renderer.upload(&Halves::from_image(&image, None));
    let case = cases()
        .into_iter()
        .find(|c| c.name == "a mask")
        .expect("the mask case");
    let mut view = case_view(&case, full, 1.0);
    view.show_mask = Some(0);
    view.show_sharpen = true;
    view.warn = Warn {
        shadows: true,
        highlights: true,
    };
    view.peaking = Some([0.2, 1.0, 0.15]);
    let mut draws = 0;
    let mut checked = |renderer: &mut Renderer, what: &str| {
        let pending = renderer.checks.lock().unwrap().len();
        assert!(pending > 0, "{what} drew through no variant");
        draws += pending;
        renderer.check_variants();
    };
    renderer.render(full.0, full.1, &view);
    checked(&mut renderer, "the picture bare and its overlays");
    view.peaking = None;
    for weigh_by in [None, Some(0)] {
        renderer.analyze(&view, crate::scope::Scope::Rgb, weigh_by);
        checked(&mut renderer, "the scopes' analysis");
    }
    for tap in [Tap::BeforeCurves, Tap::BeforeGlobalCurves, Tap::AfterCurves] {
        renderer.histogram_at(&view, tap, None);
        checked(&mut renderer, "a tapped histogram");
    }
    let bytes: Vec<u8> = crate::testing::colors(32, 24)
        .iter()
        .flat_map(|c| c.map(|v| (v * 255.0) as u8).into_iter().chain([255]))
        .collect();
    let jpeg = renderer.encoded_texture(32, 24, &bytes);
    let tile = |x| Tile {
        texture: &jpeg,
        full: (32, 24),
        view: View {
            center: (16.0, 12.0),
            plane: (32.0, 24.0),
            frame_size: (32.0, 24.0),
            ..View::blank()
        },
        rect: (x, 0, 32, 24),
    };
    renderer.render_encoded(64, 24, [0.1; 3], &[tile(0), tile(32)], None);
    checked(&mut renderer, "the camera's JPEG in two tiles");
    eprintln!("{draws} draws through a variant checked");
}

/// However many kinds of edit are drawn, no more than `MOST_KEPT`
/// variants are kept.
#[test]
fn the_variants_kept_are_few() {
    let Some((device, queue)) = device("the variants' count") else {
        return;
    };
    let image = super::tests::parity_frame();
    let full = (image.width as u32, image.height as u32);
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&Halves::from_image(&image, None));
    let cases = cases();
    assert!(cases.len() > MOST_KEPT);
    for case in &cases {
        renderer.set_look(case.table.as_ref());
        drawn(
            &mut renderer,
            VariantBuild::AtOnce,
            full,
            &case_view(case, full, 1.0),
        );
        assert!(renderer.variants.lock().unwrap().built() <= MOST_KEPT);
    }
    assert_eq!(renderer.variants.lock().unwrap().built(), MOST_KEPT);
}

/// A drag that turns grain on partway draws every frame as the full
/// shader does, while the variants are built behind it and once they
/// are.
#[test]
fn a_part_turned_on_mid_drag_draws_right_throughout() {
    let Some((device, queue)) = device("a part turned on mid-drag") else {
        return;
    };
    let image = super::tests::parity_frame();
    let full = (image.width as u32, image.height as u32);
    let mut dragged = Renderer::new(&device, &queue);
    let mut whole = Renderer::new(&device, &queue);
    for r in [&mut dragged, &mut whole] {
        r.upload(&Halves::from_image(&image, None));
    }
    let started = std::time::Instant::now();
    let mut frame = 0;
    // Until both variants, the default's and the grain's, are built
    // and the grain's has drawn three frames: a drag of the grain from
    // nothing, a frame a move, the first moves at none.
    let grained = Features::GAMUT | Features::GRAIN;
    let mut through_grains = 0;
    while through_grains < 3 {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(300),
            "the variants were never built"
        );
        let mut edit = greycard_edit::Edit::default();
        edit.grain.size = 1.5;
        edit.grain.amount = (frame as f32 - 4.0).max(0.0) * 0.01;
        edit.light.exposure = frame as f32 * 1e-3;
        let case = Case {
            name: "drag",
            edit,
            table: None,
            profile: false,
            parts: Features::NONE,
        };
        let view = case_view(&case, full, 1.0);
        let shown = drawn(&mut dragged, VariantBuild::Behind, full, &view);
        let want = drawn(&mut whole, VariantBuild::Off, full, &view);
        assert!(shown == want, "frame {frame} differs");
        if dragged.variants.lock().unwrap().last == Some((grained, true)) {
            through_grains += 1;
        }
        frame += 1;
    }
    eprintln!("{frame} frames drawn before the grain's variant drew three");
}

/// Where the gamut op's cost goes on the default edit's frame: the
/// share of pixels that leave at its early out, that go on to the
/// reach and leave it before the bisection, that bisect once, and
/// twice (the bound's second reach); and the frame without the op,
/// and with no bisection steps. A measurement, run by hand as
/// `the_live_frames_cost` is.
#[test]
#[ignore = "a measurement"]
fn where_the_gamut_ops_cost_goes() {
    let Some((device, queue)) = device("the gamut op's cost") else {
        return;
    };
    let halves = cost_frame();
    let full = (halves.width, halves.height);
    let size = (1600u32, 1000u32);
    let fit = (size.0 as f32 / full.0 as f32).min(size.1 as f32 / full.1 as f32);
    let base = specialize(WGSL, Features::GAMUT);
    let edit_in = |wgsl: &str, from: &str, to: &str| {
        assert_eq!(wgsl.matches(from).count(), 1, "{from}");
        wgsl.replace(from, to)
    };
    // Each pixel's path, in the red byte: 1 past the early out, then
    // ten for each bisection.
    let mut counted = edit_in(
        &base,
        "fn gamut_rail(",
        "var<private> gamut_path: u32 = 0u;\nfn gamut_rail(",
    );
    counted = edit_in(
        &counted,
        "    var lab = gamut_lab(c);\n    var ray = gamut_ray(g, lab);",
        "    gamut_path = max(gamut_path, 1u);\n    var lab = gamut_lab(c);\n    var ray = gamut_ray(g, lab);",
    );
    counted = edit_in(
        &counted,
        "    var lo = 0.0;\n    var hi = span;",
        "    gamut_path = gamut_path + 10u;\n    var lo = 0.0;\n    var hi = span;",
    );
    counted = edit_in(
        &counted,
        "    var e = encode(clamp(s, vec3<f32>(0.0), vec3<f32>(1.0)));",
        "    var e = vec3<f32>(f32(gamut_path) / 255.0, 0.0, 0.0);\n    return vec4<f32>(e, 1.0);",
    );
    let edit = greycard_edit::Edit::default();
    let view = |zoom| View {
        zoom,
        center: (full.0 as f32 / 2.0, full.1 as f32 / 2.0),
        plane: (full.0 as f32, full.1 as f32),
        frame_size: (full.0 as f32, full.1 as f32),
        ..View::with_look(&edit)
    };
    let mut r = Renderer::with_shader(&device, &queue, &counted);
    r.set_variant_build(VariantBuild::Off);
    r.upload(&halves);
    for (name, zoom) in [("fit", fit), ("1:1", 1.0)] {
        let (target, _) = r.render(size.0, size.1, &view(zoom));
        let shown = r.read_back(&target).unwrap();
        let mut paths = std::collections::BTreeMap::<u8, usize>::new();
        for px in shown.pixels() {
            *paths.entry(px[0]).or_default() += 1;
        }
        let n = (size.0 * size.1) as f64;
        let share = |k: u8| *paths.get(&k).unwrap_or(&0) as f64 / n * 100.0;
        eprintln!(
            "at {name}: early out {:.1}%, reach without bisection {:.1}%, one bisection {:.1}%, two {:.1}% (paths {paths:?})",
            share(0),
            share(1),
            share(11),
            share(21)
        );
    }
    let off = edit_in(
        &base,
        "        s = gamut_unclamped(gamut_output(), c);",
        "        s = vec3<f32>(dot(p.m0.xyz, c), dot(p.m1.xyz, c), dot(p.m2.xyz, c));",
    );
    let no_steps = edit_in(
        &base,
        "const GAMUT_BISECT: u32 = 20u;",
        "const GAMUT_BISECT: u32 = 0u;",
    );
    for round in 0..2 {
        for (what, wgsl) in [
            ("the op", &base),
            ("no op", &off),
            ("no bisection steps", &no_steps),
        ] {
            let mut r = Renderer::with_shader(&device, &queue, wgsl);
            r.set_variant_build(VariantBuild::Off);
            r.upload(&halves);
            let ms: Vec<String> = [fit, 1.0]
                .iter()
                .map(|zoom| {
                    format!(
                        "{:.2}",
                        frame_ms(&mut r, &device, full, size, *zoom, &edit, 40)
                    )
                })
                .collect();
            eprintln!("round {round}, {what}: {} ms at fit, 1:1", ms.join(", "));
        }
    }
}

/// A frame to time the live view on: the raw `GREYCARD_COST_FRAME`
/// names, developed at the defaults once and kept as half floats at
/// `GREYCARD_COST_CACHE` when that is set; else a made 24 MP picture
/// of soft gradients, a band of saturated color, and highlights past
/// white.
fn cost_frame() -> Halves {
    if let Some(cache) =
        std::env::var_os("GREYCARD_COST_CACHE").filter(|c| std::path::Path::new(c).exists())
    {
        let bytes = std::fs::read(&cache).expect("read the cache");
        let (w, h) = (
            u32::from_le_bytes(bytes[0..4].try_into().unwrap()),
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
        );
        return Halves {
            width: w,
            height: h,
            pixels: bytemuck::cast_slice(&bytes[8..]).to_vec(),
        };
    }
    let halves = if let Some(path) = std::env::var_os("GREYCARD_COST_FRAME") {
        let frame = greycard_core::decode::decode_path(&path).expect("decode");
        let developed = greycard_core::develop::develop(
            &frame,
            &greycard_core::develop::DevelopSettings::default(),
        )
        .expect("develop");
        Halves::from_image(&developed.image, None)
    } else {
        let (w, h) = (6000usize, 4000usize);
        let mut data = vec![0.0f32; w * h * 3];
        data.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
            for x in 0..w {
                let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
                let t = u * std::f32::consts::TAU;
                let sat = if (0.4..0.5).contains(&v) { 0.9 } else { 0.25 };
                let level = 0.02 + 0.5 * v * v + if v > 0.85 { 3.0 * (v - 0.85) } else { 0.0 };
                for k in 0..3 {
                    let hue = (t + k as f32 * 2.1).cos();
                    row[x * 3 + k] = level * (1.0 + sat * hue).max(0.0);
                }
            }
        });
        Halves::from_image(
            &WorkingImage {
                width: w,
                height: h,
                data,
            },
            None,
        )
    };
    if let Some(cache) = std::env::var_os("GREYCARD_COST_CACHE") {
        let mut bytes = Vec::with_capacity(8 + halves.pixels.len() * 2);
        bytes.extend(halves.width.to_le_bytes());
        bytes.extend(halves.height.to_le_bytes());
        bytes.extend_from_slice(bytemuck::cast_slice(&halves.pixels));
        std::fs::write(cache, bytes).expect("write the cache");
    }
    halves
}

use rayon::prelude::*;

/// The median milliseconds of `frames` live frames of `edit` in a
/// `w` by `h` view at `zoom`, each frame's exposure a thousandth of a
/// stop on from the last, as a drag draws them, each waited for.
fn frame_ms(
    renderer: &mut Renderer,
    device: &gpu::Device,
    full: (u32, u32),
    (w, h): (u32, u32),
    zoom: f32,
    edit: &greycard_edit::Edit,
    frames: u32,
) -> f64 {
    let mut times = Vec::new();
    for i in 0..frames + 3 {
        let mut edit = edit.clone();
        edit.light.exposure += i as f32 * 1e-3;
        let view = View {
            zoom,
            center: (full.0 as f32 / 2.0, full.1 as f32 / 2.0),
            plane: (full.0 as f32, full.1 as f32),
            frame_size: (full.0 as f32, full.1 as f32),
            ..View::with_look(&edit)
        };
        let start = std::time::Instant::now();
        renderer.render(w, h, &view);
        crate::lost::poll(device, gpu::PollType::wait_indefinitely()).unwrap();
        if i >= 3 {
            times.push(start.elapsed().as_secs_f64() * 1e3);
        }
    }
    times.sort_by(f64::total_cmp);
    times.get(times.len() / 2).copied().unwrap_or(0.0)
}

/// What a live frame of the default edit costs on this device, at
/// fit and at 1:1 in a 1600 by 1000 view. A measurement, run by hand:
/// `cargo test -p greycard-viewport --lib the_live_frames_cost --
/// --ignored --nocapture`, with `GREYCARD_COST_FRAME` naming a raw.
#[test]
#[ignore = "a measurement"]
fn the_live_frames_cost() {
    let Some((device, queue)) = device("the live frame's cost") else {
        return;
    };
    let halves = cost_frame();
    let full = (halves.width, halves.height);
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&halves);
    let size = (1600u32, 1000u32);
    let fit = (size.0 as f32 / full.0 as f32).min(size.1 as f32 / full.1 as f32);
    let edit = greycard_edit::Edit::default();
    let zooms = [("fit", fit), ("1:1", 1.0)];
    // The full shader, then the default edit's variant, built as a
    // drag would build it, and timed.
    for round in 0..3 {
        for (build, what) in [
            (VariantBuild::Off, "full shader"),
            (VariantBuild::AtOnce, "its variant"),
        ] {
            renderer.set_variant_build(build);
            for (name, zoom) in zooms {
                let ms = frame_ms(&mut renderer, &device, full, size, zoom, &edit, 60);
                eprintln!("round {round}, {what}, default edit at {name}: {ms:.2} ms a frame");
            }
        }
    }
    // A variant's build alone, then its first frame, which a driver
    // that compiles at the draw pays for.
    let layout = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
        bind_group_layouts: &[Some(&renderer.layout)],
        ..Default::default()
    });
    for features in [Features::GAMUT, Features::ALL] {
        let started = std::time::Instant::now();
        let made = super::variants::build(&device, WGSL, &layout, features).unwrap();
        crate::lost::poll(&device, gpu::PollType::wait_indefinitely()).unwrap();
        let built = started.elapsed().as_secs_f64() * 1e3;
        drop(made);
        eprintln!("{features:?} built in {built:.0} ms");
    }
    let mut fresh = Renderer::new(&device, &queue);
    fresh.upload(&halves);
    fresh.set_variant_build(VariantBuild::AtOnce);
    let started = std::time::Instant::now();
    frame_ms(&mut fresh, &device, full, size, 1.0, &edit, 0);
    eprintln!(
        "a variant's first frames, its build in them: {:.0} ms",
        started.elapsed().as_secs_f64() * 1e3
    );
    // What each part costs the default edit's frame when it is in the
    // shader and not run: its variant, the gamut op alone, then with
    // each other part put back.
    let parts = [("nothing", Features::NONE)].into_iter().chain(
        Features::NAMES
            .into_iter()
            .filter(|(_, p)| *p != Features::GAMUT),
    );
    for (name, part) in parts {
        let mut r =
            Renderer::with_shader(&device, &queue, &specialize(WGSL, Features::GAMUT | part));
        r.set_variant_build(VariantBuild::Off);
        r.upload(&halves);
        let ms: Vec<String> = zooms
            .iter()
            .map(|(_, zoom)| {
                let ms = frame_ms(&mut r, &device, full, size, *zoom, &edit, 30);
                format!("{ms:.2}")
            })
            .collect();
        eprintln!(
            "the default edit's variant with {name} put back: {} ms at fit, 1:1",
            ms.join(", ")
        );
    }
}
