//! The Whites held short of its pole under a camera profile's curve
//! (#640, #644) on the GPU as on the CPU: the random parity sweep does
//! not reach a Whites near its top under a profile curve, so this
//! draws it on purpose.

use super::*;
use greycard_core::image::WorkingImage;
use greycard_edit::mask::{Component, Shape};
use greycard_edit::{Look, Mask};
use greycard_render::finish::Baked;
use greycard_render::profile_tone::ProfileTone;

use crate::testing::device;

/// Columns from six stops under mid grey to eight over, a tenth of a
/// stop apart, so four under to ten over at the test's exposure; a
/// neutral row and three a little tinted.
fn ramp() -> WorkingImage {
    let (w, h) = (141usize, 4usize);
    let tints = [
        [1.0, 1.0, 1.0],
        [1.08, 1.0, 0.9],
        [0.9, 1.0, 1.1],
        [0.95, 1.06, 0.95],
    ];
    let mut image = WorkingImage::new(w, h);
    for (y, tint) in tints.iter().enumerate() {
        for x in 0..w {
            let v = 0.18 * 2f32.powf(-6.0 + x as f32 * 0.1);
            let i = (y * w + x) * 3;
            for c in 0..3 {
                image.data[i + c] = v * tint[c];
            }
        }
    }
    image
}

/// A profile curve that reaches one at `at` of its input and stays
/// there: its white is under the default display white, so the Whites'
/// pole comes near or inside the slider's range.
fn early(at: f32) -> ProfileTone {
    let curve = greycard_core::tone_curve::ToneCurve::new(&[[0.0, 0.0], [at, 1.0], [1.0, 1.0]])
        .expect("a rising curve");
    ProfileTone::new(std::sync::Arc::new(curve), None)
}

/// Whites at and near its top, and a mask's Whites over the
/// picture's so the two together pass it, under profile curves whose
/// white is near the top: the CPU's pixels are finite and in range,
/// and the shader's are the CPU's within a level and a half.
/// Without the shader's hold (`WHITES_POLE_GAP` in
/// `viewport.wgsl`) a curve whose white is 1.84 stops over grey puts
/// the pole inside the slider's range: past it the exponent turns
/// negative and the ramp over grey draws black where the CPU's is
/// white.
#[test]
fn the_whites_hold_off_the_pole_under_a_profile_curve_on_the_gpu() {
    let Some((device, queue)) = device("the Whites' hold under a profile curve") else {
        return;
    };
    let image = ramp();
    let (w, h) = (image.width, image.height);
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&Halves::from_image(&image, None));
    let seen: Vec<f32> = image
        .data
        .iter()
        .map(|v| half::f16::from_f32(*v).to_f32())
        .collect();
    let to_out = greycard_render::export::Space::Srgb.matrix();
    let shift = greycard_render::testing::white_shift();
    // One everywhere: the frame is all on the `from` side.
    let whole = Mask {
        components: vec![Component {
            shape: Shape::Linear {
                from: [-1.0, 0.0],
                to: [-2.0, 0.0],
                curvature: 0.0,
            },
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut worst = (0.0f32, [0.0f32; 3], [0.0f32; 3], [0.0f32; 3], String::new());
    for at in [0.5f32, 0.55, 0.6, 0.75] {
        let tone = early(at);
        // (the picture's Whites, the mask's, if any).
        for (picture, mask) in [
            (1.5f32, None),
            (1.9, None),
            (2.0, None),
            (1.5, Some(1.0f32)),
            (2.0, Some(2.0)),
        ] {
            // Two stops up, as the CPU's own test of the hold: the
            // span's foot, and so the pivot, at grey, where the reach
            // is the white itself and the pole nearest.
            let mut edit = greycard_edit::Edit::default();
            edit.light.exposure = 2.0;
            edit.light.tone.whites = picture;
            if let Some(m) = mask {
                let mut look = Look::default();
                look.light.tone.whites = m;
                edit.adjustments.push(greycard_edit::Adjustment {
                    id: 1,
                    mask: whole.clone(),
                    look,
                    ..Default::default()
                });
            }
            let locals: Vec<Local> = edit
                .adjustments
                .iter()
                .map(|a| Local::of(a, 1.0, vec![None; a.mask.components.len()], Some(&shift)))
                .collect();
            let view = View {
                center: (w as f32 / 2.0, h as f32 / 2.0),
                plane: (w as f32, h as f32),
                frame_size: (w as f32, h as f32),
                source: Source::SCENE,
                profile_tone: Some(tone.clone()),
                locals: locals.clone(),
                ..View::with_look(&edit)
            };
            let target = renderer.render(w as u32, h as u32, &view).0;
            let shown = renderer.read_back(&target).expect("read back");
            let global = Baked::global(&edit, Source::SCENE).with_profile_tone(Some(tone.clone()));
            let on: Vec<(&Baked, f32)> = locals.iter().map(|l| (&l.baked, 1.0)).collect();
            let case = format!("white at {at}, whites {picture} and {mask:?}");
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 3;
                    let px = [seen[i], seen[i + 1], seen[i + 2]];
                    let cpu = greycard_render::finish::finish_pixel(px, &global, &on, &to_out);
                    assert!(
                        cpu.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)),
                        "{case}: the CPU's {cpu:?} at column {x}, row {y}"
                    );
                    let gpu = shown.get_pixel(x as u32, y as u32);
                    let gpu = [0, 1, 2].map(|k| f32::from(gpu[k]) / 255.0);
                    for k in 0..3 {
                        let d = (cpu[k] - gpu[k]).abs();
                        if d > worst.0 {
                            worst = (d, px, cpu, gpu, format!("{case}, column {x}, row {y}"));
                        }
                    }
                }
            }
        }
    }
    eprintln!("the Whites' hold under a profile curve, GPU against CPU: {worst:?}");
    assert!(worst.0 < 1.5 / 255.0, "{worst:?}");
}
