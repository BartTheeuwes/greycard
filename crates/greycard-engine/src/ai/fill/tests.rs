use super::*;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};

/// The sRGB transfer over 0 to 1, as a window is shown to a model.
fn encode(v: f32) -> f32 {
    greycard_render::finish::encode(v.clamp(0.0, 1.0))
}

fn decode(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// A kept fill is served shared at the half precision it is kept at,
/// and blended from there: the picture is the one its values rounded
/// to half and widened to f32 first gave, to the bit, when made, when
/// served from memory, and when read back from disk.
#[test]
fn a_kept_fill_blends_to_the_bit_as_widened() {
    let dir = crate::testing::scratch_dir("fill-at-half");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::Cpu];
    ai.forget(Some(PathBuf::from("open.CR3")));
    let (w, h) = (200usize, 100usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: (0..(w * h * 3) as u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 8) as f32 / (1u32 << 24) as f32)
            .collect(),
    };
    // A soft edge, so the blend's weights are not all one.
    let patch = Patch {
        id: 5,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.5]],
        radius: 0.08,
        feather: 0.5,
        opacity: 0.8,
        ..Default::default()
    };
    let region = patch.region(w, h).unwrap();
    let retouch = Retouch {
        enabled: true,
        patches: vec![patch.clone()],
    };
    // Not a half: 0.3 is kept as 0.2998...
    let made = 0.3f32;
    let widened = half::f16::from_f32(made).to_f32();
    assert_ne!(widened, made);
    let mut want = image.clone();
    greycard_core::develop::retouch::apply_replacement(
        &mut want,
        &region,
        &vec![widened; region.width * region.height * 3],
        patch.opacity,
    );
    let bits = |im: &WorkingImage| im.data.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    let develop = |ai: &mut Ai| {
        let mut picture = image.clone();
        retouch.apply_with(&mut picture, |p, r, b| {
            Some(FillValues::from(ai.fill(p, r, b).expect("a fill").0))
        });
        picture
    };
    ai.fill_by_test = Some(made);
    assert_eq!(bits(&develop(&mut ai)), bits(&want), "made");
    // From here none is made: what is served is kept.
    ai.fill_by_test = None;
    assert_eq!(bits(&develop(&mut ai)), bits(&want), "from memory");
    ai.forget(Some(PathBuf::from("open.CR3")));
    assert_eq!(bits(&develop(&mut ai)), bits(&want), "from disk");
    // Served twice, it is the one kept, not a copy of it.
    let (one, _) = ai.fill(&patch, &region, &image).expect("kept");
    let (two, _) = ai.fill(&patch, &region, &image).expect("kept");
    assert!(Arc::ptr_eq(&one, &two));
}

/// Each choice runs where what it needs is here, and says why not
/// otherwise; a patch drawn asks for the sticky choice and falls to
/// the other remove, then to LaMa; the default is Fast only on
/// unified memory with its files here, and Patch where neither
/// remove can ever run: no WebGPU, or a card under the remove's
/// smallest need.
#[test]
fn the_fill_choices_run_where_their_models_are() {
    use FillChoice::{Best, Fast, Patch as Lama};
    let all = FillHaves {
        fill: true,
        remove: true,
        fast: true,
        webgpu: true,
        card: Some(16 << 30),
    };
    for c in FillChoice::ALL {
        assert_eq!(all.why_not(c), None);
        assert_eq!(all.missing(c), None);
        assert_eq!(all.drawn(c), c);
    }
    let no_fast = FillHaves { fast: false, ..all };
    assert_eq!(no_fast.why_not(Fast), None, "a download is not a reason");
    assert_eq!(no_fast.missing(Fast), Some(&REMOVE_FAST));
    assert_eq!(no_fast.missing(Best), None);
    assert_eq!(no_fast.drawn(Fast), Best);
    // Fast's files need the remove's beside them: that first.
    let no_remove = FillHaves {
        remove: false,
        fast: false,
        ..all
    };
    assert_eq!(no_remove.missing(Fast), Some(&REMOVE));
    assert_eq!(no_remove.missing(Best), Some(&REMOVE));
    assert_eq!(no_remove.drawn(Best), Lama);
    let cpu = FillHaves {
        webgpu: false,
        ..all
    };
    assert_eq!(cpu.why_not(Best), Some(FillNotHere::NoGpu));
    assert_eq!(cpu.why_not(Fast), Some(FillNotHere::NoGpu));
    assert_eq!(cpu.default_choice(false), Lama);
    assert_eq!(cpu.why_not(Lama), None);
    assert_eq!(cpu.drawn(Fast), Lama);
    let no_lama = FillHaves { fill: false, ..all };
    assert_eq!(no_lama.why_not(Lama), None);
    assert_eq!(no_lama.missing(Lama), Some(&greycard_ai::FILL));
    assert_eq!(all.default_choice(true), Fast);
    assert_eq!(all.default_choice(false), Best);
    assert_eq!(no_fast.default_choice(true), Best);
    // A 4 GB card: both removes never here, said with the figures,
    // and a Fill drawn is Patch's; its memory not known, as on
    // unified memory, nothing is greyed.
    let small = FillHaves {
        card: Some(41 * (1 << 30) / 10),
        ..all
    };
    let need = remove_needs(512, false);
    for c in [Best, Fast] {
        assert_eq!(
            small.why_not(c),
            Some(FillNotHere::Card {
                need,
                have: 41 * (1 << 30) / 10
            })
        );
        assert_eq!(small.drawn(c), Lama);
    }
    assert_eq!(small.why_not(Lama), None);
    assert_eq!(small.default_choice(false), Lama);
    assert_eq!(
        small.why_not(Best).unwrap().words(),
        "Needs 6.3 GiB VRAM, 4.1 available. Use Patch."
    );
    let at_need = FillHaves {
        card: Some(need),
        ..all
    };
    assert_eq!(at_need.why_not(Best), None);
    let unknown = FillHaves { card: None, ..all };
    assert_eq!(unknown.why_not(Best), None);
    assert_eq!(unknown.default_choice(false), Best);
}

/// The remove makes a Fill drawn for it when it can run, its window
/// taken down however large, but a long thin stroke past four times its
/// side is LaMa's; where it cannot run, the patch is left as it was; a
/// patch drawn for LaMa stays LaMa's.
#[test]
fn the_engine_is_chosen_by_the_store_the_providers_and_the_window() {
    let window = |width, height| Window {
        x: 10,
        y: 20,
        width,
        height,
    };
    let gpu = [Provider::WebGpu, Provider::Cpu];
    let cpu = [Provider::Cpu];
    // A wide hole's depth, which LaMa would see far coarser than its own.
    const WIDE: f32 = 1000.0;
    let engine = |marked, have, providers: &[Provider], w| {
        engine_for(marked, have, providers, w, WIDE).map_err(|e| match e {
            NoFill::Missing(m) => m.id,
            NoFill::NoGpu => "no GPU",
            NoFill::Failed(why) => panic!("{why}"),
            NoFill::Memory
            | NoFill::CutShort(_)
            | NoFill::Card { .. }
            | NoFill::TooLarge { .. } => {
                panic!("engine_for asks for no room")
            }
            NoFill::Later | NoFill::GivenUp => panic!("engine_for never defers"),
        })
    };
    assert_eq!(
        engine(true, true, &gpu, window(1024, 600)),
        Ok(Engine::Remove)
    );
    assert_eq!(engine(true, true, &gpu, window(1, 1)), Ok(Engine::Remove));
    // Past the remove's size it is taken down, up to four times.
    assert_eq!(
        engine(true, true, &gpu, window(1025, 600)),
        Ok(Engine::Remove)
    );
    assert_eq!(
        engine(true, true, &gpu, window(2000, 2000)),
        Ok(Engine::Remove)
    );
    assert_eq!(
        engine(true, true, &gpu, window(4096, 300)),
        Ok(Engine::Remove)
    );
    // Past four times, still the remove's, taken down further (the
    // owner's 102 MP frame, and most of a 150 MP one).
    assert_eq!(
        engine(true, true, &gpu, window(5000, 5000)),
        Ok(Engine::Remove)
    );
    assert_eq!(
        engine(true, true, &gpu, window(6928, 4856)),
        Ok(Engine::Remove)
    );
    assert_eq!(
        engine(true, true, &gpu, window(15000, 10000)),
        Ok(Engine::Remove)
    );
    // A thin stroke there is LaMa's, as is one LaMa would see more
    // than four times finer; up to four times it is the remove's.
    let thin = |w| engine_for(true, true, &gpu, w, 15.0).ok();
    assert_eq!(thin(window(300, 4097)), Some(Engine::Lama));
    assert_eq!(thin(window(8064, 96)), Some(Engine::Lama));
    assert_eq!(thin(window(4096, 96)), Some(Engine::Remove));
    assert_eq!(engine(true, true, &cpu, window(2000, 2000)), Err("no GPU"));
    assert_eq!(engine(true, true, &cpu, window(500, 500)), Err("no GPU"));
    assert_eq!(engine(true, false, &cpu, window(500, 500)), Err("no GPU"));
    assert_eq!(engine(true, false, &gpu, window(500, 500)), Err(REMOVE.id));
    assert_eq!(
        engine_for(true, false, &cpu, window(5000, 500), 15.0).ok(),
        Some(Engine::Lama)
    );
    // Past four times, where the remove cannot run, LaMa's as it was
    // before the remove took such windows; up to four times, left.
    assert_eq!(
        engine(true, false, &cpu, window(5000, 500)),
        Ok(Engine::Lama)
    );
    assert_eq!(
        engine(true, true, &cpu, window(5000, 500)),
        Ok(Engine::Lama)
    );
    assert_eq!(
        engine(true, false, &gpu, window(5000, 500)),
        Ok(Engine::Lama)
    );
    assert_eq!(engine(true, false, &gpu, window(4096, 500)), Err(REMOVE.id));
    for providers in [&gpu[..], &cpu[..]] {
        assert_eq!(
            engine(false, true, providers, window(500, 500)),
            Ok(Engine::Lama)
        );
    }
    // A Fast patch runs four steps, a Best one 25.
    let mut fill = Patch {
        method: greycard_edit::retouch::Method::Fill,
        ..Default::default()
    };
    fill.set_fill_choice(FillChoice::Fast);
    assert_eq!(steps_for(&fill), greycard_ai::remove::Steps::Lcm4);
    fill.set_fill_choice(FillChoice::Best);
    assert_eq!(steps_for(&fill), greycard_ai::remove::Steps::Euler25);
    // The seed's noise is the patch's own.
    let p = |id, seed| Patch {
        id,
        seed,
        ..Default::default()
    };
    assert_ne!(remove_seed(&p(1, 0)), remove_seed(&p(2, 0)));
    assert_ne!(remove_seed(&p(1, 0)), remove_seed(&p(1, 1)));
}

/// A fill whose model ran and failed is not run again on every
/// develop: `fill` gives back why, and the kept picture is not made
/// again for it, until its seed moves on or another file opens.
#[test]
fn a_failed_fill_is_not_run_again() {
    // LaMa's file at its size, so the store has it and the engine
    // is LaMa's; its contents would not load.
    let dir = crate::testing::scratch_dir("failed-fill");
    let store = Store::at(&dir);
    for f in greycard_ai::FILL.files {
        let path = store.path(&greycard_ai::FILL, f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path)
            .unwrap()
            .set_len(f.bytes)
            .unwrap();
    }
    let mut ai = Ai::for_test(store, vec![Provider::Cpu]);
    let image = WorkingImage::new(200, 100);
    let mut patch = Patch {
        id: 7,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.25]],
        radius: 0.05,
        ..Default::default()
    };
    let retouch = |patch: &Patch| Retouch {
        enabled: true,
        patches: vec![patch.clone()],
    };
    let region = patch.region(image.width, image.height).unwrap();
    assert!(ai.could_fill_more(&retouch(&patch), &image));
    let (window, _) = ai.window_of(&patch, &region, &image);
    ai.remember_failure(
        &patch,
        window,
        (image.width, image.height),
        NoFill::Failed("the card answered garbage".into()),
    );
    assert!(!ai.could_fill_more(&retouch(&patch), &image));
    match ai.fill(&patch, &region, &image) {
        Err(NoFill::Failed(why)) => assert_eq!(why, "the card answered garbage"),
        other => panic!("{:?}", other.map(|(_, e)| e)),
    }
    // Another variation is tried.
    patch.seed = 1;
    assert!(ai.could_fill_more(&retouch(&patch), &image));
    patch.seed = 0;
    // So is the patch changed.
    let mut bigger = patch.clone();
    bigger.radius = 0.06;
    assert!(ai.could_fill_more(&retouch(&bigger), &image));
    // And so is it on another file.
    ai.forget(None);
    assert!(ai.could_fill_more(&retouch(&patch), &image));
    // What is ahead is counted a patch at a time: a failed one is
    // not, nor one that is not a Fill.
    let mut heal = bigger.clone();
    heal.id = 8;
    heal.method = greycard_edit::retouch::Method::Heal;
    let both = Retouch {
        enabled: true,
        patches: vec![patch.clone(), bigger.clone(), heal],
    };
    assert_eq!(ai.fills_unmade(&both, &image), 2);
    ai.remember_failure(
        &patch,
        window,
        (image.width, image.height),
        NoFill::Failed("refused".into()),
    );
    assert_eq!(ai.fills_unmade(&both, &image), 1);
    // On a picture the fill was not made from, the fill is ahead
    // of a develop (the count is asked before the retouch) but a
    // kept point past the retouch is not refused for it: a fill
    // in memory for the patch and window is kept there.
    let bigger_region = bigger.region(image.width, image.height).unwrap();
    let (bigger_window, _) = ai.window_of(&bigger, &bigger_region, &image);
    ai.keep_fill(
        &bigger,
        &bigger_region,
        &image,
        bigger_window,
        (Engine::Lama, false),
        vec![0.5; bigger_region.width * bigger_region.height * 3],
    );
    let mut later = image.clone();
    later.data.iter_mut().for_each(|v| *v += 0.1);
    assert!(!ai.fill_kept(&bigger, &bigger_region, &later));
    assert_eq!(ai.fills_unmade(&both, &later), 1);
    assert!(!ai.could_fill_more(&both, &later));
    assert_eq!(ai.fills_unmade(&both, &image), 0);
    crate::testing::remove_dir_retry(&dir);
}

/// The remove's answer at the frame's own pixels is smooth under
/// the hole, as its VAE gives it back; the frame's noise is put
/// back there all the same, where LaMa's at its own pixels keeps
/// its own.
#[test]
fn a_removes_answer_gets_the_frames_noise_back() {
    assert!(regrains(Engine::Remove, 1.0));
    assert!(!regrains(Engine::Lama, 1.0));
    assert!(regrains(Engine::Lama, 0.5));
    let (w, h, sigma) = (240usize, 240usize, 0.01f32);
    let mut state = 0x7e57_u64;
    let mut gauss = || {
        let mut u = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 11) as f32 + 0.5) / (1u64 << 53) as f32
        };
        let (u1, u2) = (u(), u());
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    };
    let mut image = WorkingImage::new(w, h);
    for px in image.data.as_chunks_mut::<3>().0.iter_mut() {
        let shared = sigma * gauss();
        for v in px.iter_mut() {
            *v = 0.3 + shared + 0.3 * sigma * gauss();
        }
    }
    // A disc of radius 40 in the middle.
    let (rx, rs) = (70usize, 100usize);
    let cover: Vec<f32> = (0..rs * rs)
        .map(|i| {
            let (x, y) = ((i % rs) as f32 - 50.0, (i / rs) as f32 - 50.0);
            ((40.0 - (x * x + y * y).sqrt()) / 4.0).clamp(0.0, 1.0)
        })
        .collect();
    let region = Region {
        x: rx,
        y: rx,
        width: rs,
        height: rs,
        cover,
        ring: vec![0.0; rs * rs],
    };
    let (window, _) = window_for(&region, w, h);
    assert!(window.width <= greycard_ai::remove::MAX);
    let covered = |px: usize, py: usize| {
        (rx..rx + rs).contains(&px)
            && (rx..rx + rs).contains(&py)
            && region.cover[(py - rx) * rs + px - rx] > 0.0
    };
    let (ww, wh) = (window.width, window.height);
    let mut values = Vec::new();
    let mut hole = Vec::new();
    for py in window.y..window.y + wh {
        let row = (py * w + window.x) * 3;
        values.extend_from_slice(&image.data[row..row + ww * 3]);
        hole.extend((window.x..window.x + ww).map(|px| f32::from(u8::from(covered(px, py)))));
    }
    let input = Rgbf::new(ww, wh, values);
    // The decoder's answer: the picture outside, flat inside.
    let mut decoded = input.clone();
    for (i, &m) in hole.iter().enumerate() {
        if m > 0.0 {
            decoded.data[i * 3..i * 3 + 3].copy_from_slice(&[0.3; 3]);
        }
    }
    let made = greycard_ai::remove::composite(&input, &hole, &decoded).expect("an honest answer");
    let mut out = Vec::with_capacity(rs * rs * 3);
    for y in 0..rs {
        for x in 0..rs {
            out.extend(made.at(rx + x - window.x, rx + y - window.y));
        }
    }
    let middle: Vec<usize> = (0..rs * rs).filter(|&i| region.cover[i] >= 1.0).collect();
    // Summed in f64: thousands of equal values summed in f32 put
    // the mean off by more than the flatness asked for below.
    let spread = |data: &[f32]| {
        let v: Vec<f64> = middle
            .iter()
            .map(|&i| f64::from(data[i * 3] + data[i * 3 + 1] + data[i * 3 + 2]) / 3.0)
            .collect();
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt() as f32
    };
    // Not exactly flat: the middle's evening carries a trace of the
    // band's own grain into the hole, a hundredth of the grain.
    assert!(spread(&out) < 0.02 * sigma, "flat before: {}", spread(&out));
    let r = regrain(&mut out, &region, window, None, &image, 3).expect("the frame has noise");
    let want = sigma * (1.0f32 + 0.09 / 3.0).sqrt();
    let after = spread(&out);
    assert!((after / want - 1.0).abs() < 0.2, "{after} against {want}");
    assert!(r.after[0] > 0.8 * r.frame[0], "{:?} {:?}", r.after, r.frame);
}

/// A hole in a stretch of fine texture, as in grass, gets the frame's
/// noise back, read where the frame is plain, and not noise as strong as
/// the texture.
#[test]
fn a_hole_in_texture_is_not_given_the_texture_as_noise() {
    let (w, h, sigma) = (900usize, 600usize, 0.003f32);
    let mut state = 0x5eed_u64;
    let mut gauss = || {
        let mut u = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 11) as f32 + 0.5) / (1u64 << 53) as f32
        };
        let (u1, u2) = (u(), u());
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    };
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let texture = if i % w > 300 { 0.03 * gauss() } else { 0.0 };
        for v in px.iter_mut() {
            *v = 0.2 + texture + sigma * gauss();
        }
    }
    let (rx, ry, rs) = (550usize, 200usize, 200usize);
    let region = Region {
        x: rx,
        y: ry,
        width: rs,
        height: rs,
        cover: vec![1.0; rs * rs],
        ring: vec![0.0; rs * rs],
    };
    let (window, _) = window_for(&region, w, h);
    assert!(window.x > 300, "the window is texture alone");
    let mut out = vec![0.2f32; rs * rs * 3];
    regrain(&mut out, &region, window, None, &image, 5).expect("the frame has noise");
    let green: Vec<f32> = out.iter().skip(1).step_by(3).copied().collect();
    let mean = green.iter().sum::<f32>() / green.len() as f32;
    let got = (green.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / green.len() as f32).sqrt();
    assert!(
        (0.5..1.6).contains(&(got / sigma)),
        "{got} against the frame's {sigma}"
    );
}

/// A deep hole in a flat field of known noise, filled smooth at a
/// smaller scale as the model fills it, comes back with its
/// surround's noise: far below it before the grain, within 15%
/// after, and the same on a second run. The field's grain is
/// mostly shared by the three channels, as a developed frame's is,
/// and the grain put back keeps that split of luma and chroma
/// rather than coloring the hole.
#[test]
fn a_deep_hole_filled_small_gets_the_frames_noise_back() {
    let (w, h, sigma) = (640usize, 640usize, 0.01f32);
    let mut state = 0x5eed_u64;
    let mut gauss = || {
        let mut u = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 11) as f32 + 0.5) / (1u64 << 53) as f32
        };
        let (u1, u2) = (u(), u());
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    };
    let mut image = WorkingImage::new(w, h);
    for px in image.data.as_chunks_mut::<3>().0.iter_mut() {
        let shared = sigma * gauss();
        for v in px.iter_mut() {
            *v = 0.2 + shared + 0.3 * sigma * gauss();
        }
    }
    // A disc of radius 150 with a soft edge.
    let (rx, ry, rs) = (150usize, 150usize, 340usize);
    let cover: Vec<f32> = (0..rs * rs)
        .map(|i| {
            let (x, y) = ((i % rs) as f32 - 170.0, (i / rs) as f32 - 170.0);
            ((150.0 - (x * x + y * y).sqrt()) / 8.0).clamp(0.0, 1.0)
        })
        .collect();
    let region = Region {
        x: rx,
        y: ry,
        width: rs,
        height: rs,
        cover,
        ring: vec![0.0; rs * rs],
    };
    let (window, depth) = window_for(&region, w, h);
    let hole: Vec<f32> = (0..window.width * window.height)
        .map(|i| {
            let (px, py) = (window.x + i % window.width, window.y + i / window.width);
            let inside = (rx..rx + rs).contains(&px) && (ry..ry + rs).contains(&py);
            let c = if inside {
                region.cover[(py - ry) * rs + px - rx]
            } else {
                0.0
            };
            f32::from(u8::from(c > 0.0))
        })
        .collect();
    let mut values = Vec::new();
    for py in window.y..window.y + window.height {
        let row = (py * w + window.x) * 3;
        values.extend_from_slice(&image.data[row..row + window.width * 3]);
    }
    let input = Rgbf::new(window.width, window.height, values);
    // The model's answer at its scale: smooth, the known pixels'
    // mean in the hole.
    let made = greycard_ai::fill::filled(&input, &hole, depth, 1024, |img, part| {
        let known: Vec<usize> = (0..part.len()).filter(|&i| part[i] == 0.0).collect();
        let mut mean = [0.0f32; 3];
        for &i in &known {
            for (c, m) in mean.iter_mut().enumerate() {
                *m += img.data[i * 3 + c] / known.len() as f32;
            }
        }
        let mut out = img.clone();
        for (i, &m) in part.iter().enumerate() {
            if m > 0.0 {
                out.data[i * 3..i * 3 + 3].copy_from_slice(&mean);
            }
        }
        Ok(out)
    })
    .unwrap();
    assert!(
        made.scale < 0.5,
        "a hole this deep is filled small: {}",
        made.scale
    );
    let mut out = Vec::with_capacity(rs * rs * 3);
    for y in 0..rs {
        for x in 0..rs {
            let (px, py) = (rx + x, ry + y);
            out.extend(made.image.at(px - window.x, py - window.y));
        }
    }
    // The luma's and the chroma's standard deviations per channel
    // over the pixels `pick` names.
    let spread = |data: &[f32], pick: &dyn Fn(usize) -> bool| {
        let v: Vec<[f32; 2]> = (0..data.len() / 3)
            .filter(|&i| pick(i))
            .map(|i| {
                let [r, g, b] = [data[i * 3], data[i * 3 + 1], data[i * 3 + 2]];
                [(r + g + b) / 3.0, (r - b) / 2.0]
            })
            .collect();
        let n = v.len() as f32;
        [0, 1].map(|k| {
            let mean = v.iter().map(|p| p[k]).sum::<f32>() / n;
            (v.iter().map(|p| (p[k] - mean).powi(2)).sum::<f32>() / n).sqrt()
        })
    };
    let middle = |i: usize| region.cover[i] >= 1.0;
    let surround = spread(&image.data, &|i| {
        let (x, y) = ((i % w) as f32 - 320.0, (i / w) as f32 - 320.0);
        (x * x + y * y).sqrt() > 200.0
    });
    let before = spread(&out, &middle);
    let mut again = out.clone();
    regrain(&mut out, &region, window, None, &image, 7).expect("the frame has noise");
    regrain(&mut again, &region, window, None, &image, 7).unwrap();
    assert_eq!(out, again);
    let mut patched = image.clone();
    greycard_core::develop::retouch::apply_replacement(&mut patched, &region, &out, 1.0);
    let after = spread(&patched.data, &|i| {
        let (x, y) = (i % w, i / w);
        (rx..rx + rs).contains(&x) && (ry..ry + rs).contains(&y) && middle((y - ry) * rs + x - rx)
    });
    // Luma: the shared part and a third of the rest; chroma: the
    // rest's alone.
    let want = [
        sigma * (1.0f32 + 0.09 / 3.0).sqrt(),
        0.3 * sigma / 2f32.sqrt(),
    ];
    for k in 0..2 {
        assert!(
            (surround[k] / want[k] - 1.0).abs() < 0.05,
            "surround {surround:?}"
        );
        assert!(
            before[k] < 0.3 * surround[k],
            "before {before:?} against {surround:?}"
        );
        assert!(
            (after[k] / surround[k] - 1.0).abs() < 0.15,
            "after {after:?} against {surround:?} (before {before:?})"
        );
    }
}

#[test]
fn the_inverse_undoes_the_matrix() {
    let m = greycard_render::export::Space::Srgb.matrix();
    let inv = invert(&m);
    let v = [0.3f32, 0.5, 0.1];
    let back = mul(&inv, mul(&m, v));
    for k in 0..3 {
        assert!((back[k] - v[k]).abs() < 1e-5);
    }
}

/// A failure no try again helps: no runtime for good, or the remove
/// refused on a card with no 16-bit floats in its shaders. A model's
/// own failure, or the refusal's words on a card that has them, is
/// tried again.
#[test]
fn a_fill_is_never_made_here_only_for_what_stays() {
    let none = (false, "the card".to_string());
    let refusal = remove_f16_refusal(Some(&none)).expect("refused");
    assert!(never_for("bad input", true, None), "no runtime for good");
    assert!(!never_for("bad input", false, None), "a model's failure");
    assert!(never_for(&refusal, false, Some(&none)), "no f16");
    assert!(!never_for("bad input", false, Some(&none)));
    let has = (true, "the card".to_string());
    assert!(!never_for(&refusal, false, Some(&has)), "a card with f16");
}

/// A window's crop key is worked out once under a crop, and again
/// under the next: one kept under a crop is never served under
/// another, nor under none.
#[test]
fn a_windows_crop_key_follows_the_crop() {
    use greycard_edit::Geometry;
    use greycard_edit::geometry::Crop;
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
    let (w, h) = (400usize, 300usize);
    let window = Window {
        x: 0,
        y: 0,
        width: 120,
        height: 90,
    };
    let crop = |x: f32| {
        let g = Geometry {
            crop: Some(Crop {
                x,
                y: 0.0,
                w: 1.0 - x,
                h: 1.0,
            }),
            ..Geometry::default()
        };
        crate::shown::Shown::of(&g, w as f32, h as f32, None).expect("a crop")
    };
    assert_eq!(ai.hidden_key(window, (w, h)), None);
    for x in [0.1, 0.2, 0.1] {
        let shown = crop(x);
        ai.set_shown(Some(shown));
        let want = crate::shown::fingerprint(shown.hidden(window, (w, h)).as_deref());
        assert!(want.is_some(), "the crop cuts the window");
        assert_eq!(ai.hidden_key(window, (w, h)), want, "at {x}");
        assert_eq!(ai.hidden_key(window, (w, h)), want, "kept, at {x}");
    }
    ai.set_shown(None);
    assert_eq!(ai.hidden_key(window, (w, h)), None);
}

/// A develop's retouch step on a 45 MP frame with every Fill already
/// made and kept in memory, each part the best of three: the whole
/// step as the walk runs it, the frame's copy, the count of fills
/// ahead, and for each patch its window's print, the crop's key, the
/// kept fill served, its copy, and its blend into the frame. With no
/// crop and with one near the frame's edge.
#[test]
#[ignore = "a measurement, run with --release --ignored --nocapture"]
fn the_kept_fills_timed() {
    use greycard_edit::Geometry;
    use greycard_edit::geometry::Crop;
    use std::hint::black_box;
    use std::time::{Duration, Instant};
    let (w, h) = (8256usize, 5504usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: (0..(w * h) as u32)
            .flat_map(|i| {
                let v = (i.wrapping_mul(2654435761) >> 24) as f32 / 255.0;
                [v, v * 0.9, v * 0.8]
            })
            .collect(),
    };
    let best = |f: &mut dyn FnMut()| -> Duration {
        (0..3)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed()
            })
            .min()
            .unwrap()
    };
    let diagonal = |n: usize, from: [f32; 2], to: [f32; 2]| -> Vec<[f32; 2]> {
        (0..n)
            .map(|k| {
                let t = k as f32 / (n - 1).max(1) as f32;
                [
                    from[0] + (to[0] - from[0]) * t,
                    from[1] + (to[1] - from[1]) * t,
                ]
            })
            .collect()
    };
    let fill = |id: u64, points: Vec<[f32; 2]>, radius: f32| Patch {
        id,
        method: greycard_edit::retouch::Method::Fill,
        points,
        radius,
        ..Default::default()
    };
    let retouch = Retouch {
        enabled: true,
        patches: vec![
            fill(1, vec![[0.5, 0.35]], 0.02),
            fill(2, vec![[0.25, 0.3]], 0.1),
            fill(3, diagonal(40, [0.3, 0.2], [0.6, 0.4]), 0.01),
            fill(4, diagonal(200, [0.03, 0.03], [0.97, 0.63]), 0.004),
        ],
    };
    let crops = [
        ("no crop", None),
        (
            "a crop 2% in from each edge",
            crate::shown::Shown::of(
                &Geometry {
                    crop: Some(Crop {
                        x: 0.02,
                        y: 0.02,
                        w: 0.96,
                        h: 0.96,
                    }),
                    ..Geometry::default()
                },
                w as f32,
                h as f32,
                None,
            ),
        ),
    ];
    let copy = best(&mut || {
        black_box(image.clone());
    });
    eprintln!("{w}x{h}: frame copy {copy:?}");
    for (crop, shown) in crops {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
        ai.fill_by_test = Some(0.25);
        ai.set_shown(shown);
        let mut made = image.clone();
        retouch.apply_with(&mut made, |p, r, b| ai.fill(p, r, b).ok().map(|(d, _)| d));
        // From here a fill not served from memory fails: no stand-in,
        // and no model to make one.
        ai.fill_by_test = None;
        let step = best(&mut || {
            let mut picture = image.clone();
            ai.fills_unmade(&retouch, &picture);
            retouch.apply_with(&mut picture, |p, r, b| {
                Some(ai.fill(p, r, b).expect("kept").0)
            });
            black_box(picture);
        });
        let ahead = best(&mut || {
            black_box(ai.fills_unmade(&retouch, &image));
        });
        eprintln!("{crop}: whole step {step:?} | fills ahead counted {ahead:?}");
        // Each patch on the picture as it is when its turn comes.
        let mut picture = image.clone();
        for p in &retouch.patches {
            let region = p.region(w, h).expect("on the frame");
            let (window, _) = ai.window_of(p, &region, &picture);
            let print = best(&mut || {
                black_box(window_print(&picture, &region, window));
            });
            let key = best(&mut || {
                black_box(ai.hidden_key(window, (w, h)));
            });
            let served = best(&mut || {
                black_box(ai.fill(p, &region, &picture).expect("kept"));
            });
            let data = ai.fill(p, &region, &picture).expect("kept").0;
            let cloned = best(&mut || {
                black_box(data.clone());
            });
            let mut scratch = picture.clone();
            let blend = best(&mut || {
                greycard_core::develop::retouch::apply_replacement(
                    &mut scratch,
                    &region,
                    &data,
                    p.opacity,
                );
            });
            greycard_core::develop::retouch::apply_replacement(
                &mut picture,
                &region,
                &data,
                p.opacity,
            );
            eprintln!(
                "  {}: window {}x{} ({:.1} MP), region {}x{} ({:.1} MP), crop hides {} | \
                 print {print:?} | crop key {key:?} | served {served:?} | copy {cloned:?} | blend {blend:?}",
                p.name(),
                window.width,
                window.height,
                (window.width * window.height) as f64 / 1e6,
                region.width,
                region.height,
                (region.width * region.height) as f64 / 1e6,
                if ai.hidden_key(window, (w, h)).is_some() {
                    "some"
                } else {
                    "none"
                },
            );
        }
    }
}

/// A frame's corner cut off over lit seamless paper, the set past the
/// paper's edge under it: the remove's answer, which carries the set's
/// straight edge on across the hole and sits 4% light beyond it, comes
/// back as the paper carried on, within 2% RMS of it through blocks of
/// 16 and 6% at the worst (the corner's tip), with no step at the
/// edge, and with the frame's grain: its pixel-to-pixel spread within
/// 20% of the paper's round the hole.
#[test]
fn a_frames_corner_over_paper_comes_back_as_the_paper() {
    let (w, h) = (1024usize, 1024usize);
    let normal = |i: usize, c: usize| {
        let hash = |s: u64| {
            let mut z = (i as u64)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .wrapping_add(s.wrapping_mul(0xBF58_476D_1CE4_E5B9));
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
        };
        let (u, v) = (hash(c as u64 + 1).max(1e-12), hash(c as u64 + 7));
        ((-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()) as f32
    };
    // The paper: a lamp's falloff, a stop darker into the corner, a
    // little warmer to the right and cooler down. The set: dark and
    // textured, its edge straight, wholly under the hole.
    let paper = |x: f32, y: f32| {
        let (dx, dy) = (x - 0.75, y - 0.7);
        let l = 0.24 / (1.0 + (dx * dx + dy * dy) / 1.2).powf(1.2) * (1.0 - 0.04 * x * y);
        [l * (1.0 + 0.05 * x), l, l * (0.96 - 0.04 * y)]
    };
    let leg = 0.56f32;
    let on_set = |x: f32, y: f32| x / (0.8 * leg) + y / (0.8 * leg) < 1.0;
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
        let v = if on_set(x, y) {
            let t = 1.0 + 0.25 * (x * 90.0).sin() * (y * 70.0).cos();
            [0.045 * t, 0.038 * t, 0.03 * t]
        } else {
            paper(x, y)
        };
        for c in 0..3 {
            px[c] = v[c] + (0.000_08 * v[c] + 2e-7).sqrt() * normal(i, c);
        }
    }
    // The hole: the corner cut off by a diagonal, hard edged.
    let rs = (leg * w as f32).ceil() as usize;
    let cover: Vec<f32> = (0..rs * rs)
        .map(|i| {
            let (x, y) = ((i % rs) as f32 / w as f32, (i / rs) as f32 / h as f32);
            f32::from(u8::from(x / leg + y / leg < 1.0))
        })
        .collect();
    let region = Region {
        x: 0,
        y: 0,
        width: rs,
        height: rs,
        cover,
        ring: vec![0.0; rs * rs],
    };
    let (window, _) = window_for(&region, w, h);
    assert_eq!((window.x, window.y), (0, 0));
    let (ww, wh) = (window.width, window.height);
    assert!(ww <= greycard_ai::remove::MAX && wh <= greycard_ai::remove::MAX);
    let covered = |px: usize, py: usize| px < rs && py < rs && region.cover[py * rs + px] > 0.0;
    let mut values = Vec::new();
    let mut hole = Vec::new();
    for py in 0..wh {
        for px in 0..ww {
            values.extend(
                image.data[(py * w + px) * 3..][..3]
                    .iter()
                    .map(|&v| encode(v)),
            );
            hole.push(f32::from(u8::from(covered(px, py))));
        }
    }
    let input = Rgbf::new(ww, wh, values);
    // The remove's answer: the set carried on across the hole, the
    // paper beyond its edge 4% light.
    let mut decoded = input.clone();
    for (i, _) in hole.iter().enumerate().filter(|(_, m)| **m > 0.0) {
        let (x, y) = ((i % ww) as f32 / w as f32, (i / ww) as f32 / h as f32);
        let v = if on_set(x, y) {
            [0.045, 0.038, 0.03]
        } else {
            paper(x, y).map(|v| v * 1.04)
        };
        for c in 0..3 {
            decoded.data[i * 3 + c] = encode(v[c]);
        }
    }
    let made = greycard_ai::remove::composite(&input, &hole, &decoded).expect("an honest answer");
    let mut out = Vec::with_capacity(rs * rs * 3);
    for y in 0..rs {
        for x in 0..rs {
            out.extend(made.at(x, y).map(decode));
        }
    }
    regrain(&mut out, &region, window, None, &image, 11).expect("the frame has noise");

    // Through blocks of 16 of the hole's own pixels, against the paper.
    const B: usize = 16;
    let nb = rs.div_ceil(B);
    let luma = |v: [f32; 3]| f64::from(0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]);
    let mut blocks = vec![(0.0f64, 0.0f64, 0usize, false); nb * nb];
    for i in 0..rs * rs {
        let (x, y) = (i % rs, i / rs);
        let b = &mut blocks[(y / B) * nb + x / B];
        if region.cover[i] > 0.0 {
            b.0 += luma([out[i * 3], out[i * 3 + 1], out[i * 3 + 2]]);
            b.1 += luma(paper(x as f32 / w as f32, y as f32 / h as f32));
            b.2 += 1;
        } else {
            b.3 = true;
        }
    }
    let (mut worst, mut sq, mut n, mut edge, mut edges) = (0.0f64, 0.0, 0, 0.0, 0);
    for b in blocks.iter().filter(|b| b.2 * 2 >= B * B) {
        let e = (b.0 / b.1).ln();
        worst = worst.max(e.abs());
        sq += e * e;
        n += 1;
        if b.3 {
            edge += e;
            edges += 1;
        }
    }
    let rms = (sq / n as f64).sqrt();
    let edge = edge / edges as f64;
    assert!(rms < 0.02, "RMS {rms}");
    assert!(worst < 0.06, "worst block {worst}");
    assert!(edge.abs() < 0.004, "step {edge}");

    // The grain: the spread of the luma's steps to the right, inside
    // the hole away from its edge and in the paper round it.
    let steps = |data: &[f32], width: usize, pick: &dyn Fn(usize, usize) -> bool| {
        let mut v = Vec::new();
        for y in 0..rs {
            for x in 0..rs - 1 {
                if pick(x, y) && pick(x + 1, y) {
                    let at = |x: usize| {
                        let i = (y * width + x) * 3;
                        f64::from(data[i] + data[i + 1] + data[i + 2]) / 3.0
                    };
                    v.push(at(x + 1) - at(x));
                }
            }
        }
        (v.iter().map(|d| d * d).sum::<f64>() / v.len() as f64).sqrt()
    };
    let deep = |x: usize, y: usize| (x + y) as f32 / w as f32 <= leg - 0.08;
    let round = |x: usize, y: usize| {
        let s = (x + y) as f32 / w as f32;
        s >= leg + 0.03 && s <= leg + 0.15
    };
    let inside = steps(&out, rs, &deep);
    let frame = steps(&image.data, w, &round);
    assert!(
        (inside / frame - 1.0).abs() < 0.2,
        "grain {inside} in the hole against {frame} round it"
    );
}

/// A store whose LaMa is a file of its size and nothing in it, for a
/// test whose fills load no model ([`greycard_ai::fill::load_by_test`]).
fn lama_store(dir: &std::path::Path) -> Store {
    let store = Store::at(dir);
    for f in greycard_ai::FILL.files {
        let path = store.path(&greycard_ai::FILL, f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(f.bytes).unwrap();
    }
    store
}

/// A stroke round a picture's edge, its window the whole picture.
fn round_the_edge() -> (Patch, Arc<Region>, WorkingImage) {
    let image = WorkingImage::new(2400, 1200);
    let patch = Patch {
        id: 1,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 0.5], [0.0, 0.5], [0.0, 0.0]],
        radius: 0.02,
        ..Default::default()
    };
    let region = patch.region(2400, 1200).unwrap();
    (patch, region, image)
}

/// A fill whose window's pictures the system cannot give the memory for
/// is refused before a model is loaded, not asked again each round, and
/// made once it is asked for again with the room. A session already
/// loaded is not asked for twice.
#[test]
fn a_fill_past_the_system_s_memory_is_refused() {
    let (patch, region, image) = round_the_edge();
    let (window, _) = window_for(&region, image.width, image.height);
    assert_eq!((window.width, window.height), (2400, 1200));
    let needs = fill_ram(window, Engine::Lama, false);
    assert!(fill_ram(window, Engine::Lama, true) < needs);
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
    ai.fill_by_test = Some(0.5);
    let free = Arc::new(AtomicU64::new(needs - 1));
    ai.ram_by_test = Some(free.clone());
    let refused = ai.fill(&patch, &region, &image);
    assert!(matches!(refused, Err(NoFill::Memory)));
    free.store(needs, SeqCst);
    assert!(ai.failed_before(&patch, &region, &image).is_some());
    let kept = ai.fill_or_run(
        &patch,
        &region,
        &image,
        |_| panic!("asked again"),
        &mut |_, _| {},
    );
    assert!(matches!(kept, Err(NoFill::Memory)));
    ai.try_fill_again(patch.id);
    ai.fill(&patch, &region, &image)
        .expect("made with the room");
}

/// A fill the system is short of has the shelf let go of what is
/// missing first, and is made where that is enough.
#[test]
fn the_shelf_goes_before_a_fill_is_refused() {
    let (patch, region, image) = round_the_edge();
    let (window, _) = window_for(&region, image.width, image.height);
    let needs = fill_ram(window, Engine::Lama, false);
    let asked = Arc::new(AtomicU64::new(0));
    for (on_shelf, made) in [(1000, true), (999, false)] {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
        ai.fill_by_test = Some(0.5);
        let free = Arc::new(AtomicU64::new(needs - 1000));
        ai.ram_by_test = Some(free.clone());
        let asked_of = asked.clone();
        ai.set_shelf_let_go(Some(Box::new(move |bytes| {
            asked_of.store(bytes, SeqCst);
            free.fetch_add(on_shelf, SeqCst);
            (1, on_shelf)
        })));
        // Left for the round after, it asks nothing of the shelf, which
        // is lent for that round.
        asked.store(0, SeqCst);
        let later = ai.fill_or_run(&patch, &region, &image, |_| false, &mut |_, _| {});
        assert!(matches!(later, Err(NoFill::Later)));
        assert_eq!(asked.load(SeqCst), 0);
        assert_eq!(ai.fill(&patch, &region, &image).is_ok(), made);
        assert_eq!(asked.load(SeqCst), 1000);
    }
}

/// A fill whose patch goes from the edit in its making ends at the next
/// tile, keeps nothing, and is no failure: asked for again, it is made.
#[test]
fn a_fill_given_up_part_way_keeps_nothing() {
    let (patch, region, image) = round_the_edge();
    greycard_ai::fill::load_by_test();
    let dir = crate::testing::scratch_dir("fill-given-up");
    let mut ai = Ai::for_test(lama_store(&dir), vec![Provider::Cpu]);
    // Wanted at the start and for two tiles, and not after.
    let asked = Arc::new(AtomicUsize::new(0));
    let asks = asked.clone();
    ai.set_fill_wanted(Some(Arc::new(move |_| asks.fetch_add(1, SeqCst) < 3)));
    assert!(matches!(
        ai.fill(&patch, &region, &image),
        Err(NoFill::GivenUp)
    ));
    assert_eq!(asked.load(SeqCst), 4);
    assert!(!ai.fill_kept(&patch, &region, &image));
    assert!(ai.failed_before(&patch, &region, &image).is_none());
    ai.set_fill_wanted(None);
    ai.fill(&patch, &region, &image).expect("made");
}

/// The noise a frame measures is, at a color as the model is shown it,
/// the noise there: light, dark, and of any color, in a window shown
/// brighter or not.
#[test]
fn a_frames_noise_is_known_as_the_model_is_shown_it() {
    let (w, h) = (512usize, 512usize);
    let (to, from) = {
        let to = greycard_render::export::Space::Srgb.matrix();
        (to, invert(&to))
    };
    for base in [[0.4f32, 0.4, 0.4], [0.05, 0.05, 0.05], [0.1, 0.2, 0.5]] {
        let mut data: Vec<f32> = (0..w * h).flat_map(|_| base).collect();
        let axes = noise::NoiseModel {
            a: [0.0; 3],
            b: [1e-5, 2e-5, 2e-5],
        };
        let real = noise::PictureNoise {
            axes,
            ..Default::default()
        };
        let mask = vec![1.0; w * h];
        let none = noise::PictureNoise::default();
        noise::add_picture_noise(&mut data, w, (0, 0), &mask, &real, &none, 7);
        let image = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let read = frame_noise(&image, &|_, _| false);
        let mut coded: Vec<f32> = image
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| mul(&to, *p).map(|v| v.max(0.0)))
            .collect();
        let shown = greycard_ai::fill::Shown::of(&mut coded, &vec![0.0; w * h]);
        let n = (w * h) as f32;
        let mean: [f32; 3] =
            std::array::from_fn(|k| coded.iter().skip(k).step_by(3).sum::<f32>() / n);
        let is = coded
            .iter()
            .enumerate()
            .map(|(i, v)| (v - mean[i % 3]).powi(2))
            .sum::<f32>()
            / (3.0 * n);
        let said = noise_as_shown(&read, shown, (&to, &from), mean);
        assert!(
            (0.8..1.25).contains(&(said / is)),
            "{base:?}: {said} for {is}"
        );
    }
}

/// LaMa's fill of a deep hole in long grass, flat as it comes here, has
/// the blades of the grass round it: near alike a few pixels up and
/// down, as no grain put back is. The same made again.
#[test]
fn a_deep_fill_in_grass_is_given_its_blades() {
    let (w, h) = (900usize, 700usize);
    let blade = |x: usize, y: usize| {
        let i = (x / 3 * 7919 + (y + x / 3 * 5) / 24 * 104_729) as u32;
        (i.wrapping_mul(2_654_435_761) >> 24) as f32 / 255.0 - 0.5
    };
    let data = (0..w * h)
        .flat_map(|i| [0.18 + 0.12 * blade(i % w, i / w); 3])
        .collect();
    let image = WorkingImage {
        width: w,
        height: h,
        data,
    };
    let patch = Patch {
        id: 1,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.39]],
        radius: 0.17,
        ..Default::default()
    };
    let region = patch.region(w, h).unwrap();
    greycard_ai::fill::load_by_test();
    let dir = crate::testing::scratch_dir("fill-blades");
    let make = || {
        let mut ai = Ai::for_test(lama_store(&dir), vec![Provider::Cpu]);
        let (made, engine) = ai.fill(&patch, &region, &image).expect("made");
        assert_eq!(engine, Engine::Lama);
        made.iter().map(|v| v.to_f32()).collect::<Vec<f32>>()
    };
    let made = make();
    let (cx, cy) = (450 - region.x, 351 - region.y);
    let at = |x: usize, y: usize| made[(y * region.width + x) * 3 + 1];
    let square = || (cy - 80..cy + 80).flat_map(|y| (cx - 80..cx + 80).map(move |x| (x, y)));
    let n = square().count() as f32;
    let mean = square().map(|(x, y)| at(x, y)).sum::<f32>() / n;
    let along = |down: usize| {
        square()
            .map(|(x, y)| (at(x, y) - mean) * (at(x, y + down) - mean))
            .sum::<f32>()
            / n
    };
    let alike = along(4) / along(0);
    assert!(alike > 0.5, "{alike}");
    assert!(made == make());
}

/// The remove's answer for a window it took down to its size, stood in
/// for by the picture itself taken down and brought back: long grass is
/// given back the strength it lost and keeps the blades it had. At the
/// window's own pixels it gets the frame's noise and nothing else.
#[test]
fn a_remove_taken_down_in_grass_is_given_its_detail() {
    let (w, h) = (900usize, 700usize);
    let blade = |x: usize, y: usize| {
        let i = (x / 3 * 7919 + (y + x / 3 * 5) / 24 * 104_729) as u32;
        (i.wrapping_mul(2_654_435_761) >> 24) as f32 / 255.0 - 0.5
    };
    let data = (0..w * h)
        .flat_map(|i| [0.18 + 0.12 * blade(i % w, i / w); 3])
        .collect();
    let image = WorkingImage {
        width: w,
        height: h,
        data,
    };
    let patch = Patch {
        id: 1,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.39]],
        radius: 0.17,
        remove: true,
        ..Default::default()
    };
    let region = patch.region(w, h).unwrap();
    let (window, _) = window_for(&region, w, h);
    let (ww, wh) = (window.width, window.height);
    let hole = engine_hole(&region, window, None);
    let to = greycard_render::export::Space::Srgb.matrix();
    let mut values = Vec::new();
    for y in window.y..window.y + wh {
        for x in window.x..window.x + ww {
            let i = (y * w + x) * 3;
            values.extend(mul(
                &to,
                [image.data[i], image.data[i + 1], image.data[i + 2]],
            ));
        }
    }
    let shown = greycard_ai::fill::Shown::of(&mut values, &hole);
    let input = Rgbf::new(ww, wh, values);
    let made = |side: usize| {
        let filled = greycard_ai::remove::scaled(&input, &hole, side, |s, _| Ok(s.clone()));
        let filled = filled.expect("a fill");
        let scale = side as f32 / ww.max(wh) as f32;
        let made = Made {
            filled: &filled,
            hole: &hole,
            shown,
            by: (Engine::Remove, scale),
        };
        let done = made.finished(&patch, &region, window, None, &image, &|| false);
        let plain = Made {
            by: (Engine::Remove, 1.0),
            ..made
        };
        let plain = plain.finished(&patch, &region, window, None, &image, &|| false);
        (done.expect("wanted"), plain.expect("wanted"))
    };
    let (cx, cy) = (450 - region.x, 351 - region.y);
    let square: Vec<(usize, usize)> = (cy - 80..cy + 80)
        .flat_map(|y| (cx - 80..cx + 80).map(move |x| (x, y)))
        .collect();
    // The detail finer than eight pixels: its strength over the
    // picture's, and how alike the two are.
    let fine = |at: &dyn Fn(usize, usize) -> f32, (x, y): (usize, usize)| {
        at(x, y) - (at(x - 4, y) + at(x + 4, y)) / 2.0
    };
    let truth = |x: usize, y: usize| image.data[((region.y + y) * w + region.x + x) * 3 + 1];
    let read = |out: &[f32]| {
        let own = |x: usize, y: usize| out[(y * region.width + x) * 3 + 1];
        let (mut a, mut b, mut both) = (0.0f32, 0.0f32, 0.0f32);
        for &at in &square {
            let (o, t) = (fine(&own, at), fine(&truth, at));
            a += o * o;
            b += t * t;
            both += o * t;
        }
        ((a / b).sqrt(), both / (a * b).sqrt())
    };
    let side = ww.max(wh);
    let (done, plain) = made(side / 4);
    let ((before, _), (after, alike)) = (read(&plain), read(&done));
    assert!(before < 0.85, "{before}");
    assert!((0.9..1.1).contains(&after), "{after}");
    assert!(alike > 0.5, "{alike}");
    let (whole, plain) = made(side);
    assert!(whole == plain);
}

/// The remove's answer taken down in noisy grass, where it drew shapes
/// as strong as the blades: it lacks no detail, and the frame's grain
/// put under it stays, as it does at the window's own pixels.
#[test]
fn a_remove_with_its_own_detail_keeps_the_frames_grain() {
    let (w, h) = (1700usize, 700usize);
    let hash = |i: usize| {
        let mut z = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32 - 0.5
    };
    let gauss = |i: usize| (i * 12..i * 12 + 12).map(hash).sum::<f32>();
    // Grass to the left, and a plain ground that tells the noise.
    let data = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let blade = if x < 900 {
                0.15 * hash(x / 3 * 7919 + (y + x / 3 * 5) / 24 * 104_729)
            } else {
                0.0
            };
            std::array::from_fn::<_, 3, _>(|c| 0.18 + blade + 0.01 * gauss(i * 3 + c + (1 << 24)))
        })
        .collect();
    let image = WorkingImage {
        width: w,
        height: h,
        data,
    };
    let patch = Patch {
        id: 1,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.26, 0.2]],
        radius: 0.075,
        remove: true,
        ..Default::default()
    };
    let region = patch.region(w, h).unwrap();
    let (window, _) = window_for(&region, w, h);
    let hole = engine_hole(&region, window, None);
    let to = greycard_render::export::Space::Srgb.matrix();
    let mut values = Vec::new();
    for y in window.y..window.y + window.height {
        for x in window.x..window.x + window.width {
            let i = (y * w + x) * 3;
            let p = [image.data[i], image.data[i + 1], image.data[i + 2]];
            values.extend(mul(&to, p).map(|v| v.max(0.0)));
        }
    }
    let shown = greycard_ai::fill::Shown::of(&mut values, &hole);
    let mut filled = Rgbf::new(window.width, window.height, values);
    for (i, _) in hole.iter().enumerate().filter(|(_, m)| **m > 0.0) {
        let (x, y) = ((i % window.width) as f32, (i / window.width) as f32);
        let drawn = 0.46 + 0.2 * (x / 3.0).sin() * (y / 3.0).sin();
        filled.data[i * 3..i * 3 + 3].fill(drawn);
    }
    // The color noise in the hole's middle: what was drawn has none.
    let colored = |scale: f32| {
        let made = Made {
            filled: &filled,
            hole: &hole,
            shown,
            by: (Engine::Remove, scale),
        };
        let out = made.finished(&patch, &region, window, None, &image, &|| false);
        let out = out.expect("wanted");
        let (cx, cy, wide) = (442 - region.x, 340 - region.y, region.width);
        let sum: f32 = (cy - 60..cy + 60)
            .flat_map(|y| (cx - 60..cx + 60).map(move |x| (y * wide + x) * 3))
            .map(|i| (out[i] - out[i + 1]).powi(2))
            .sum();
        (sum / (120.0 * 120.0)).sqrt()
    };
    let (own, down) = (colored(1.0), colored(0.5));
    assert!(own > 0.01, "{own}");
    assert!((0.9..1.1).contains(&(down / own)), "{down} of {own}");
}

/// The process's peak memory over a fill, by the picture's size, the
/// stroke, and what answers for LaMa: `FILL_W`, `FILL_H`, `FILL_STROKE`
/// (`round`: the merge's ragged border; `across`: a wire; `blob`), and
/// `FILL_MODEL` for the store's own model on the CPU.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "a measurement, run with --ignored --nocapture"]
fn a_fills_peak_memory_measured() {
    let of = |name: &str| std::env::var(name).ok();
    let side = |name: &str, or: usize| of(name).and_then(|v| v.parse().ok()).unwrap_or(or);
    let (w, h) = (side("FILL_W", 6000), side("FILL_H", 2000));
    let status = |key: &str| -> f64 {
        std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
            .unwrap()
            / 1024.0
    };
    // A sky falling off to the horizon, with grain.
    let mut data = Vec::with_capacity(w * h * 3);
    for i in 0..w * h {
        let g = ((i as u32).wrapping_mul(2654435761) >> 24) as f32 / 255.0 - 0.5;
        let v = 0.2 + 0.3 * (i / w) as f32 / h as f32 + 0.004 * g;
        data.extend([v * 0.7, v * 0.9, v]);
    }
    let image = WorkingImage {
        width: w,
        height: h,
        data,
    };
    let aspect = h as f32 / w as f32;
    let (points, radius) = match of("FILL_STROKE").as_deref() {
        Some("across") => (vec![[0.02, 0.1 * aspect], [0.98, 0.9 * aspect]], 0.002),
        Some("blob") => (vec![[0.3, 0.5 * aspect], [0.7, 0.5 * aspect]], 0.3 * aspect),
        _ => (
            vec![
                [0.0, 0.0],
                [1.0, 0.0],
                [1.0, aspect],
                [0.0, aspect],
                [0.0, 0.0],
            ],
            0.02,
        ),
    };
    let patch = Patch {
        id: 1,
        method: greycard_edit::retouch::Method::Fill,
        points,
        radius,
        feather: 0.3,
        ..Default::default()
    };
    let dir = crate::testing::scratch_dir("fill-peak");
    let mut ai = match of("FILL_MODEL") {
        Some(dir) => Ai::for_test(Store::at(dir), vec![Provider::Cpu]),
        None => {
            greycard_ai::fill::load_by_test();
            Ai::for_test(lama_store(&dir), vec![Provider::Cpu])
        }
    };
    let before = status("VmRSS:");
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    let region = patch.region(w, h).unwrap();
    let (window, depth) = window_for(&region, w, h);
    let with_region = status("VmHWM:");
    let t = std::time::Instant::now();
    let made = ai.fill(&patch, &region, &image);
    eprintln!(
        "FILLPEAK {w}x{h} {:.1} MP, stroke {}, window {}x{} depth {depth:.0}: before {before:.0} MB, region {with_region:.0} MB, peak {:.0} MB over the picture {:.0} MB, {:.0} B a window pixel, {:.0} s, {}",
        (w * h) as f64 / 1e6,
        of("FILL_STROKE").unwrap_or("round".into()),
        window.width,
        window.height,
        status("VmHWM:"),
        status("VmHWM:") - before,
        (status("VmHWM:") - before) * 1048576.0 / (window.width * window.height) as f64,
        t.elapsed().as_secs_f64(),
        made.map(|_| "made".to_string())
            .unwrap_or_else(|e| match e {
                NoFill::Failed(why) => why,
                _ => "not made".into(),
            }),
    );
}
