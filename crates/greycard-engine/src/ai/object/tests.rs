use super::*;
use greycard_edit::mask::Pick;

fn object(picks: &[([f32; 2], bool)], boxes: &[[[f32; 2]; 2]]) -> Shape {
    let pick = |&(pos, positive): &([f32; 2], bool)| Pick { pos, positive };
    Shape::Object {
        picks: picks.iter().map(pick).collect(),
        boxes: boxes.to_vec(),
        large: false,
    }
}

/// `shape` asked of the larger model.
fn larger(mut shape: Shape) -> Shape {
    if let Shape::Object { large, .. } = &mut shape {
        *large = true;
    }
    shape
}

/// The mask as it was and as it is keep slots of their own on disk, so
/// the same edit opened either way reads its own; no other shape's slot
/// moves with the switch. While masks are compared an Object has none:
/// each is made.
#[test]
fn the_old_mask_and_the_new_keep_slots_of_their_own() {
    let dir = crate::testing::scratch_dir("object-slots");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.object_compare = None;
    ai.forget(Some(PathBuf::from("open.CR3")));
    let shape = object(&[([0.5, 0.3], true)], &[]);
    let subject = Shape::Subject {};
    let model = Some(&greycard_ai::SUBJECT);
    let mut slots = |legacy: bool| {
        ai.object_legacy = legacy;
        (
            ai.cached_path(&shape, None, 0).expect("a slot"),
            ai.cached_path(&subject, model, 0).expect("a slot"),
        )
    };
    let (new, old) = (slots(false), slots(true));
    assert_ne!(new.0, old.0, "the Object's");
    assert_eq!(new.1, old.1, "the Subject's");
    assert_eq!(slots(false), new, "and back");
    let finer = ai.cached_path(&larger(shape.clone()), None, 0);
    assert_ne!(finer.expect("a slot"), new.0, "the larger model's");
    // Kept apart from the slot an Object had before it had a version.
    let unversioned = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        crate::mask_base::canonical(Path::new("open.CR3")).hash(&mut h);
        SAM.id.hash(&mut h);
        serde_json::to_string(&shape).unwrap().hash(&mut h);
        format!("{:016x}-", h.finish())
    };
    for slot in [&new.0, &old.0] {
        let name = slot.file_name().unwrap().to_string_lossy().into_owned();
        assert!(!name.starts_with(&unversioned), "{name}");
    }
    ai.object_compare = Some(dir.join("compared"));
    assert_eq!(ai.cached_path(&shape, None, 0), None);
    assert!(ai.cached_path(&subject, model, 0).is_some());
    drop(ai);
}

/// A crop is the preview's own rendering of its pixels, under the
/// curve the frame's own render is finished by.
#[test]
fn a_crop_is_shown_as_the_preview_is() {
    let (w, h) = (64usize, 48usize);
    let mut image = WorkingImage::new(w, h);
    for (i, v) in image.data.iter_mut().enumerate() {
        *v = ((i * 37) % 101) as f32 / 400.0;
    }
    let edit = Edit {
        own_render: Some(true),
        ..Edit::default()
    };
    let kind = greycard_render::finish::Source::SCENE;
    let curve = Arc::new(
        greycard_core::tone_curve::ToneCurve::new(&[[0.0, 0.0], [0.3, 0.7], [1.0, 1.0]]).unwrap(),
    );
    let rect = Rect {
        x0: 10,
        y0: 5,
        x1: 30,
        y1: 21,
    };
    let store = Store::at("nowhere");
    let mut ai = Ai::for_test(store.clone(), vec![Provider::Cpu]);
    ai.frame_curve(Some(curve));
    ai.preview_of(1, &image, &edit, kind);
    let mut looking = Looking {
        ai: &mut ai,
        large: false,
        on: Seen {
            stamp: 1,
            frame: (w, h),
            image: &image,
            edit: &edit,
            kind,
        },
        store: &store,
    };
    let (whole, part) = (looking.picture(None), looking.picture(Some(rect)));
    assert_eq!((whole.width, whole.height), (w, h));
    assert_eq!((part.width, part.height), (20, 16));
    for y in 0..16 {
        for x in 0..20 {
            let a = &part.data[(y * 20 + x) * 3..][..3];
            let b = &whole.data[((y + 5) * w + x + 10) * 3..][..3];
            assert_eq!(a, b, "({x}, {y})");
        }
    }
    let plain = region(&image, &edit, kind, rect);
    assert_ne!(part.data, plain.data, "the frame's own curve");
    // The same crop of a frame twice the size, on this as its reduced
    // develop.
    looking.on.frame = (2 * w, 2 * h);
    let doubled = Rect {
        x0: 20,
        y0: 10,
        x1: 60,
        y1: 42,
    };
    assert_eq!(looking.picture(Some(doubled)).data, part.data);
}

/// A crop's place on a smaller picture is inside it and never empty.
#[test]
fn a_crops_place_on_a_reduced_picture_is_inside_it() {
    let (frame, size) = ((6001, 4001), (3000, 2000));
    for (x0, y0, side) in [
        (0, 0, 512),
        (5489, 3489, 512),
        (6000, 4000, 1),
        (333, 77, 609),
    ] {
        let rect = Rect {
            x0,
            y0,
            x1: x0 + side,
            y1: y0 + side,
        };
        let on = on_picture(rect, frame, size);
        assert!(on.x0 < on.x1 && on.y0 < on.y1, "{rect:?}: {on:?}");
        assert!(on.x1 <= size.0 && on.y1 <= size.1, "{rect:?}: {on:?}");
        assert!(on.width().abs_diff(side / 2) <= 1, "{rect:?}: {on:?}");
        assert_eq!(on_picture(rect, frame, frame), rect);
    }
}

/// A shape's prompts: a box drawn from any corner is the same box, and
/// the masks' units, the frame's width both ways, become pixels or
/// fractions.
#[test]
fn a_shapes_units_become_pixels_and_fractions() {
    let picks = [Pick {
        pos: [0.5, 0.25],
        positive: false,
    }];
    let boxes = [[[0.75, 0.5], [0.25, 0.125]]];
    let point = |x, y| Prompt::Point {
        x,
        y,
        positive: false,
    };
    let boxed = |x0, y0, x1, y1| Prompt::Box { x0, y0, x1, y1 };
    let asked = Asked {
        picks: &picks,
        boxes: &boxes,
        large: false,
    };
    assert_eq!(
        prompts_of(asked, |[x, y]| [x * 6000.0, y * 6000.0]),
        [point(3000.0, 1500.0), boxed(1500.0, 750.0, 4500.0, 3000.0)]
    );
    // Half as tall as it is wide.
    assert_eq!(
        prompts_of(asked, |[x, y]| [x, y / 0.5]),
        [point(0.5, 0.5), boxed(0.25, 0.25, 0.75, 1.0)]
    );
}

/// With the real model, on a frame of a small disc: the new mask's edge
/// is a fraction of the old one's, a right click beside the box runs no
/// encoder, the retouched picture's views are its own, and the two
/// masks are written side by side. Wants `GREYCARD_MODELS`.
#[test]
#[ignore = "wants SAM in the store GREYCARD_MODELS names"]
fn a_small_disc_is_made_both_ways_and_compared() {
    let Some(root) = std::env::var_os("GREYCARD_MODELS") else {
        eprintln!("GREYCARD_MODELS is not set");
        return;
    };
    let dir = crate::testing::scratch_dir("object-compared");
    let mut ai = Ai::for_test(Store::at(root), Provider::available());
    let (w, h) = (3000usize, 2000usize);
    let mut image = WorkingImage::new(w, h);
    let (cx, cy, r) = (2100.0f32, 600.0f32, 110.0f32);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        let on = (x - cx).hypot(y - cy) < r;
        *px = if on { [0.3, 0.03, 0.03] } else { [0.35; 3] };
    }
    let edit = Edit::default();
    let kind = greycard_render::finish::Source::SCENE;
    let unit = |v: f32| v / w as f32;
    let around = [
        [unit(cx - r - 10.0), unit(cy - r - 10.0)],
        [unit(cx + r + 10.0), unit(cy + r + 10.0)],
    ];
    let boxed = object(&[], &[around]);
    // How much of the raster is neither in nor out, and what is in.
    let soft = |r: &Raster| r.data().iter().filter(|v| (13..243).contains(*v)).count();
    let area = |r: &Raster| r.data().iter().map(|&v| v as f32 / 255.0).sum::<f32>();
    let make = |ai: &mut Ai, shape: &Shape, stamp: u64, key: u64| {
        ai.raster(
            Base::stamped(stamp),
            &image,
            &edit,
            kind,
            0,
            (key, 0),
            shape,
            None,
        )
        .expect("a mask")
        .raster
    };
    ai.object_legacy = true;
    let old = make(&mut ai, &boxed, 1, 1);
    ai.object_legacy = false;
    ai.object_compare = Some(dir.join("compared"));
    let new = make(&mut ai, &boxed, 1, 2);
    let disc = std::f32::consts::PI * (r * 2048.0 / w as f32).powi(2);
    println!(
        "soft texels: old {}, new {}; area: old {:.0}, new {:.0}, the disc {disc:.0}",
        soft(&old),
        soft(&new),
        area(&old),
        area(&new)
    );
    assert!(soft(&new) * 2 < soft(&old));
    assert!((area(&new) - disc).abs() < 0.05 * disc);
    let written = std::fs::read_dir(dir.join("compared")).unwrap().count();
    assert_eq!(written, 7);
    ai.object_compare = None;

    // A right click just outside the box: the crop is kept.
    let views = ai.object_views.len();
    let beside = [unit(cx + r + 30.0), unit(cy)];
    let cut = object(&[(beside, false)], &[around]);
    make(&mut ai, &cut, 1, 3);
    assert_eq!(ai.object_views.len(), views);
    // The retouched picture's side has its own, and the base's is back.
    ai.swap_side();
    assert!(ai.object_views.is_empty());
    ai.swap_side();
    assert_eq!(ai.object_views.len(), views);

    // The larger model, where the store has it: the same disc, its views
    // its own, and the smaller's kept for the way back.
    if ai.store().is_some_and(|s| s.have(&SAM_LARGE)) {
        let finer = make(&mut ai, &larger(boxed), 1, 4);
        println!(
            "the larger: soft {}, area {:.0}",
            soft(&finer),
            area(&finer)
        );
        assert!(soft(&finer) * 2 < soft(&old));
        assert!((area(&finer) - disc).abs() < 0.05 * disc);
        assert!(!ai.large_views.is_empty());
        assert_eq!(ai.object_views.len(), views);
    }
    ai.forget(None);
    assert!(ai.object_views.is_empty() && ai.large_views.is_empty());
}
