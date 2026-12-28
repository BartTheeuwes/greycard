use super::*;
use greycard_edit::mask::Pick;

fn object(picks: &[([f32; 2], bool)], boxes: &[[[f32; 2]; 2]]) -> Shape {
    let pick = |&(pos, positive): &([f32; 2], bool)| Pick { pos, positive };
    Shape::Object {
        picks: picks.iter().map(pick).collect(),
        boxes: boxes.to_vec(),
        fine: false,
    }
}

/// An Object's slot on disk is not the one it had before its masks were
/// made this way (`OBJECT_PIPELINE`), so an old one is made again, and is
/// its prompts' own.
#[test]
fn an_objects_slot_is_not_the_one_it_had_before() {
    let dir = crate::testing::scratch_dir("object-slots");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.forget(Some(PathBuf::from("open.CR3")));
    let shape = object(&[([0.5, 0.3], true)], &[]);
    let slot = ai.cached_path(&shape, None, 0).expect("a slot");
    let unversioned = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        crate::mask_base::canonical(Path::new("open.CR3")).hash(&mut h);
        SAM.id.hash(&mut h);
        serde_json::to_string(&shape).unwrap().hash(&mut h);
        format!("{:016x}-", h.finish())
    };
    let name = slot.file_name().unwrap().to_string_lossy().into_owned();
    assert!(!name.starts_with(&unversioned), "{name}");
    let other = object(&[([0.5, 0.31], true)], &[]);
    assert_ne!(ai.cached_path(&other, None, 0), Some(slot));
}

/// Fine edges have a slot of their own, and another once the model they
/// are from is here; an Object with SAM's edge keeps its slot through
/// that.
#[test]
fn fine_edges_are_made_again_once_their_model_is_here() {
    let dir = crate::testing::scratch_dir("object-fine-slots");
    let store = Store::at(dir.join("models"));
    let mut ai = Ai::for_test_on_disk(store.clone());
    ai.forget(Some(PathBuf::from("open.CR3")));
    let plain = object(&[([0.5, 0.3], true)], &[]);
    let mut fine = plain.clone();
    if let Shape::Object { fine, .. } = &mut fine {
        *fine = true;
    }
    assert!(takes_subject_edge(&fine) && !takes_subject_edge(&plain));
    let slots = |ai: &Ai| [&plain, &fine].map(|s| ai.cached_path(s, None, 0).expect("a slot"));
    let without = slots(&ai);
    assert_ne!(without[0], without[1]);
    for file in greycard_ai::SUBJECT.files {
        let path = store.path(&greycard_ai::SUBJECT, file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path)
            .unwrap()
            .set_len(file.bytes)
            .unwrap();
    }
    let with = slots(&ai);
    assert_eq!(with[0], without[0], "SAM's edge is as it was");
    assert_ne!(with[1], without[1], "the fine one is made again");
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
        on: Seen {
            stamp: 1,
            frame: (w, h),
            image: &image,
            edit: &edit,
            kind,
        },
        store: &store,
        edge: None,
        on_the_way: None,
        size: (0, 0),
        made: Vec::new(),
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
/// the masks' units, the frame's width both ways, become pixels.
#[test]
fn a_shapes_units_become_pixels() {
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
        fine: false,
    };
    assert_eq!(
        prompts_of(asked, 6000.0),
        [point(3000.0, 1500.0), boxed(1500.0, 750.0, 4500.0, 3000.0)]
    );
}

/// With the real model, on a frame of a small disc: the mask is the disc,
/// its edge two or three texels wide, a right click beside the box runs no
/// encoder, and the retouched picture's views are its own. Wants
/// `GREYCARD_MODELS`.
#[test]
#[ignore = "wants SAM in the store GREYCARD_MODELS names"]
fn a_small_disc_has_a_sharp_edge_and_its_views_are_kept() {
    let Some(root) = std::env::var_os("GREYCARD_MODELS") else {
        eprintln!("GREYCARD_MODELS is not set");
        return;
    };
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
    let made = make(&mut ai, &boxed, 1, 1);
    let around_it = std::f32::consts::TAU * r * 2048.0 / w as f32;
    let disc = std::f32::consts::PI * (r * 2048.0 / w as f32).powi(2);
    println!(
        "soft texels {}, {:.2} a texel of edge; area {:.0}, the disc {disc:.0}",
        soft(&made),
        soft(&made) as f32 / around_it,
        area(&made)
    );
    assert!((soft(&made) as f32) < 3.0 * around_it);
    assert!((area(&made) - disc).abs() < 0.05 * disc);

    // A right click just outside the box: the crop is kept.
    let views = ai.object_views.len();
    let beside = [unit(cx + r + 30.0), unit(cy)];
    let cut = object(&[(beside, false)], &[around]);
    make(&mut ai, &cut, 1, 2);
    assert_eq!(ai.object_views.len(), views);
    // The retouched picture's side has its own, and the base's is back.
    ai.swap_side();
    assert!(ai.object_views.is_empty());
    ai.swap_side();
    assert_eq!(ai.object_views.len(), views);

    ai.forget(None);
    assert!(ai.object_views.is_empty());
}
