use super::*;
use crate::ai::test_support::{GIB, patch_at};

/// A fill of one stroke keeps the slot and the print it had before
/// a Fill could have more (version 9): its kept picture is found
/// again. One stroke more is another slot, another print, and
/// another fill.
#[test]
fn a_fill_of_one_stroke_keeps_its_slot_and_print() {
    use greycard_edit::retouch::Stroke;
    // `fill_slot` as it was before `more`.
    let old_slot = |root: &Path, file: &Path, p: &Patch, r: &Region, size, window: Window| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        file.hash(&mut h);
        "fill".hash(&mut h);
        p.id.hash(&mut h);
        p.seed.hash(&mut h);
        for q in &p.points {
            q.map(f32::to_bits).hash(&mut h);
        }
        p.radius.to_bits().hash(&mut h);
        p.feather.to_bits().hash(&mut h);
        std::mem::discriminant(&p.method).hash(&mut h);
        p.remove.hash(&mut h);
        p.fast.hash(&mut h);
        (size as (usize, usize)).hash(&mut h);
        (r.x, r.y, r.width, r.height).hash(&mut h);
        window.hash(&mut h);
        greycard_ai::FILL.id.hash(&mut h);
        REMOVE.id.hash(&mut h);
        REMOVE_FAST.id.hash(&mut h);
        root.join(format!("{:016x}.fill", h.finish()))
    };
    let (root, file) = (Path::new("/cache"), Path::new("/f/IMG_0001.NEF"));
    let mut patch = patch_at(3, 0.4, 2);
    patch.points.push([0.45, 0.3]);
    patch.remove = true;
    let size = (640, 480);
    let region = patch.region(size.0, size.1).unwrap();
    let (window, _) = window_for(&region, size.0, size.1);
    let slot = fill_slot(root, file, &patch, &region, size, window);
    assert_eq!(slot, old_slot(root, file, &patch, &region, size, window));
    // A CR3's fills, made on a base the headroom moves, are made
    // again; no other file's are.
    let cr3 = Path::new("/f/IMG_0001.CR3");
    assert_ne!(
        fill_slot(root, cr3, &patch, &region, size, window),
        old_slot(root, cr3, &patch, &region, size, window)
    );
    // The slot it had is the one let go of; another file has none.
    let earlier = earlier_fill_slots(root, cr3, &patch, &region, size, window);
    assert_eq!(
        earlier[0],
        old_slot(root, cr3, &patch, &region, size, window)
    );
    assert_eq!(
        earlier[1],
        fill_slot_under(root, cr3, &patch, &region, size, window, Some("headroom-1"))
    );
    assert_eq!(
        earlier[2],
        fill_slot_under(root, cr3, &patch, &region, size, window, Some("headroom-2"))
    );
    assert!(earlier_fill_slots(root, file, &patch, &region, size, window).is_empty());
    // A DNG's, made on a base the DNG decode moves, likewise;
    // before it there was no version, then linearization-1.
    let dng = Path::new("/f/L1000001.DNG");
    assert_ne!(
        fill_slot(root, dng, &patch, &region, size, window),
        old_slot(root, dng, &patch, &region, size, window)
    );
    assert_eq!(
        fill_slot(root, dng, &patch, &region, size, window),
        fill_slot_under(
            root,
            dng,
            &patch,
            &region,
            size,
            window,
            Some("dng-decode-4")
        )
    );
    assert_eq!(
        earlier_fill_slots(root, dng, &patch, &region, size, window),
        [
            old_slot(root, dng, &patch, &region, size, window),
            fill_slot_under(
                root,
                dng,
                &patch,
                &region,
                size,
                window,
                Some("linearization-1")
            ),
            fill_slot_under(
                root,
                dng,
                &patch,
                &region,
                size,
                window,
                Some("dng-decode-2")
            ),
            fill_slot_under(
                root,
                dng,
                &patch,
                &region,
                size,
                window,
                Some("dng-decode-3")
            )
        ]
    );
    assert_eq!(
        earlier_dng_decodes(),
        [
            None,
            Some("linearization-1".to_string()),
            Some("dng-decode-2".to_string()),
            Some("dng-decode-3".to_string())
        ]
    );
    // An ARW's, made on a base the Sony decode moves, likewise; before
    // it there was no version.
    let arw = Path::new("/f/DSC00001.ARW");
    assert_ne!(
        fill_slot(root, arw, &patch, &region, size, window),
        old_slot(root, arw, &patch, &region, size, window)
    );
    assert_eq!(
        fill_slot(root, arw, &patch, &region, size, window),
        fill_slot_under(
            root,
            arw,
            &patch,
            &region,
            size,
            window,
            Some("sony-decode-1")
        )
    );
    assert_eq!(
        earlier_fill_slots(root, arw, &patch, &region, size, window),
        [old_slot(root, arw, &patch, &region, size, window)]
    );
    assert_eq!(earlier_sony_decodes(), [None]);
    // A picture file's, likewise.
    let tif = Path::new("/f/scan.tif");
    let slot = fill_slot_under(
        root,
        tif,
        &patch,
        &region,
        size,
        window,
        Some("picture-decode-2"),
    );
    assert_eq!(fill_slot(root, tif, &patch, &region, size, window), slot);
    assert_eq!(
        earlier_fill_slots(root, tif, &patch, &region, size, window),
        [
            old_slot(root, tif, &patch, &region, size, window),
            fill_slot_under(
                root,
                tif,
                &patch,
                &region,
                size,
                window,
                Some("picture-decode-1")
            )
        ]
    );
    assert_eq!(
        earlier_picture_decodes(),
        [None, Some("picture-decode-1".to_string())]
    );
    // A RAF's slot is the one it had.
    let raf = Path::new("/f/DSCF0001.RAF");
    assert_eq!(
        fill_slot(root, raf, &patch, &region, size, window),
        old_slot(root, raf, &patch, &region, size, window)
    );
    assert!(earlier_fill_slots(root, raf, &patch, &region, size, window).is_empty());
    assert_eq!(
        earlier_headrooms(),
        [
            None,
            Some("headroom-1".to_string()),
            Some("headroom-2".to_string())
        ]
    );
    // The print hashes the patch's JSON, which is as it was.
    let json = serde_json::to_string(&patch).unwrap();
    assert!(!json.contains("more"), "{json}");
    let print = print_of(&[&patch]);

    let mut grown = patch.clone();
    grown.more.push(Stroke {
        points: vec![[0.6, 0.3]],
        radius: 0.04,
    });
    let grown_region = grown.region(size.0, size.1).unwrap();
    let (grown_window, _) = window_for(&grown_region, size.0, size.1);
    assert_ne!(
        fill_slot(root, file, &grown, &grown_region, size, grown_window),
        fill_slot(root, file, &grown, &region, size, window),
        "the window grew"
    );
    assert_ne!(
        fill_slot(root, file, &grown, &region, size, window),
        slot,
        "the strokes count even in the same window"
    );
    assert_ne!(print_of(&[&grown]), print);
    assert!(!same_fill(&patch, &grown));
}

/// A fill made is read back from disk once the file is opened
/// again, with no model in the store, as it was first shown; a
/// changed patch, another picture size, or a fill of another
/// version is made again.
#[test]
fn a_fill_comes_back_from_disk() {
    let dir = crate::testing::scratch_dir("fill-on-disk");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    // Never probed: the engine asked is the CPU's, so no remove.
    ai.providers = vec![Provider::Cpu];
    let file = PathBuf::from("open.CR3");
    ai.forget(Some(file.clone()));
    let image = WorkingImage::new(200, 100);
    let patch = Patch {
        id: 7,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.25]],
        radius: 0.05,
        remove: true,
        seed: 2,
        ..Default::default()
    };
    let region = patch.region(image.width, image.height).unwrap();
    let (window, _) = ai.window_of(&patch, &region, &image);
    let made: Vec<f32> = (0..region.width * region.height * 3)
        .map(|i| i as f32 * 0.001 + 0.1)
        .collect();
    // Fills of the CR3's from before the headroom and from under
    // headroom-1 and headroom-2, in their old slots: let go when the
    // new one is written.
    let size = (image.width, image.height);
    let root = ai.fills_root().unwrap();
    let earlier = earlier_fill_slots(&root, &file, &patch, &region, size, window);
    assert_eq!(earlier.len(), 3, "none, headroom-1, and headroom-2");
    let orphans: Vec<PathBuf> = earlier.iter().map(|s| slot_files(s)[1].clone()).collect();
    for orphan in &orphans {
        std::fs::create_dir_all(orphan.parent().unwrap()).unwrap();
        std::fs::write(orphan, b"a fill from before").unwrap();
    }
    let kept = ai.keep_fill(
        &patch,
        &region,
        &image,
        window,
        (Engine::Remove, false),
        made.clone(),
    );
    for orphan in &orphans {
        assert!(!orphan.exists(), "{} let go", orphan.display());
    }
    for (k, m) in kept.iter().zip(&made) {
        assert!((f32::from(*k) - m).abs() <= m * 1e-3, "{k} against {m}");
    }
    let print = window_print(&image, &region, window);
    let slot = ai.fill_path(&patch, &region, size, window).expect("a slot");
    let path = slot_files(&slot)[0].clone();
    assert!(path.is_file() && !slot.exists());

    // Opened again: memory is empty, the store has no model.
    ai.forget(Some(file.clone()));
    assert!(ai.fill_kept(&patch, &region, &image));
    ai.forget(Some(file.clone()));
    match ai.fill(&patch, &region, &image) {
        Ok((data, engine)) => {
            assert_eq!(engine, Engine::Remove);
            assert_eq!(data, kept, "the fill first shown");
        }
        Err(e) => panic!("{e:?}"),
    }

    // A patch drawn bigger, or another seed, is another fill.
    ai.forget(Some(file.clone()));
    let mut bigger = patch.clone();
    bigger.radius = 0.06;
    let bigger_region = bigger.region(image.width, image.height).unwrap();
    assert!(!ai.fill_kept(&bigger, &bigger_region, &image));
    assert!(ai.fill(&bigger, &bigger_region, &image).is_err());
    let mut varied = patch.clone();
    varied.seed = 3;
    assert!(!ai.fill_kept(&varied, &region, &image));
    // The same patch made in four steps is another fill, in
    // another slot and in memory; made in full again, the first.
    let mut fast = patch.clone();
    fast.set_fill_choice(FillChoice::Fast);
    assert_ne!(
        ai.fill_path(&fast, &region, size, window),
        ai.fill_path(&patch, &region, size, window)
    );
    assert!(!ai.fill_kept(&fast, &region, &image));
    let mut lama = patch.clone();
    lama.set_fill_choice(FillChoice::Patch);
    assert!(!ai.fill_kept(&lama, &region, &image));
    ai.forget(Some(file.clone()));
    assert!(ai.fill_kept(&patch, &region, &image));
    assert!(ai.fill_in_memory(&fast, window, size, &print).is_none());
    ai.forget(Some(file.clone()));
    // So is the patch on the picture developed otherwise: another
    // white balance, or a virtual copy's, under the window.
    let mut warmer = image.clone();
    for px in warmer.data.as_chunks_mut::<3>().0 {
        px[0] = 0.3;
    }
    assert!(!ai.fill_kept(&patch, &region, &warmer));
    assert!(ai.fill_kept(&patch, &region, &image));
    // The fill now in memory is no more the warmer picture's than
    // the slot was: the base changed under the window, the fill
    // is made again.
    assert!(ai.fill_in_memory(&patch, window, size, &print).is_some());
    assert!(!ai.fill_kept(&patch, &region, &warmer));
    assert!(ai.fill_kept(&patch, &region, &image));
    // So is the patch on a picture of another size.
    let other = WorkingImage::new(400, 200);
    let other_region = patch.region(other.width, other.height).unwrap();
    assert!(!ai.fill_kept(&patch, &other_region, &other));
    // And on another file.
    ai.forget(Some(PathBuf::from("other.CR3")));
    assert!(!ai.fill_kept(&patch, &region, &image));

    // The slot read with another version, or a header that does not
    // match, is a miss.
    let dims = (region.width, region.height);
    let any = |_: &[[u16; 3]]| true;
    assert!(read_fill(&path, FILL_VERSION, size, window, dims, any).is_some());
    assert!(read_fill(&path, FILL_VERSION + 1, size, window, dims, any).is_none());
    assert!(read_fill(&path, FILL_VERSION, (201, 100), window, dims, any).is_none());
    assert!(read_fill(&path, FILL_VERSION, size, window, dims, |_| false).is_none());
    // Written at an old version (the grain measured before its line
    // left texture out, say), the slot misses where it stands, and
    // the fill is made again in the same slot.
    write_fill(
        &path,
        FILL_VERSION_HASHED,
        (Engine::Remove, false),
        size,
        window,
        dims,
        &[],
        &kept,
    );
    ai.forget(Some(file.clone()));
    assert!(!ai.fill_kept(&patch, &region, &image));
    // And at the version just before, with its print: a fill made
    // on a base the old noise line denoised.
    let print = window_print(&image, &region, window);
    write_fill(
        &path,
        FILL_VERSION - 1,
        (Engine::Remove, false),
        size,
        window,
        dims,
        &print,
        &kept,
    );
    ai.forget(Some(file.clone()));
    assert!(!ai.fill_kept(&patch, &region, &image));

    // A removal made below its size for the card's memory is said so in
    // its slot, and whatever takes it, from disk or from memory, is told;
    // one made at its size is not.
    for lesser in [true, false] {
        ai.keep_fill(
            &patch,
            &region,
            &image,
            window,
            (Engine::Remove, lesser),
            kept.iter().map(|&v| f32::from(v)).collect(),
        );
        ai.forget(Some(file.clone()));
        ai.take_stepped_down();
        let mut take = || {
            ai.fill_or_run(&patch, &region, &image, |_| false, &mut |_, _| {})
                .expect("kept");
            ai.take_stepped_down()
        };
        assert_eq!(take(), lesser, "read from disk");
        assert_eq!(take(), lesser, "read from memory");
    }

    // A failure is not kept on disk.
    ai.remember_failure(
        &varied,
        window,
        (image.width, image.height),
        NoFill::Failed("refused".into()),
    );
    ai.forget(Some(file));
    assert!(ai.failed_before(&varied, &region, &image).is_none());

    // Off the disk, nothing is written.
    let mut memory = Ai::for_test(Store::at(dir.join("models")), vec![Provider::Cpu]);
    memory.forget(Some(PathBuf::from("open.CR3")));
    assert!(memory.fill_path(&patch, &region, size, window).is_none());
    crate::testing::remove_dir_retry(&dir);
}

/// What the crop hides of a Fill's window is the engine's to make
/// up with the hole, never its surround; and a fill is keyed by
/// what is hidden: made under one crop it is not served under
/// another that hides other pixels of its window, in memory or on
/// disk, and a crop that hides none of it keys it as no crop does.
#[test]
fn a_crop_over_a_fills_window_hides_it_and_keys_the_fill() {
    let dir = crate::testing::scratch_dir("fill-cropped");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::Cpu];
    ai.forget(Some(PathBuf::from("open.CR3")));
    let image = WorkingImage::new(200, 100);
    let patch = Patch {
        id: 3,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.9, 0.25]],
        radius: 0.05,
        feather: 0.0,
        ..Default::default()
    };
    let region = patch.region(image.width, image.height).unwrap();
    let (window, _) = ai.window_of(&patch, &region, &image);
    let size = (image.width, image.height);
    let crop = |c: [f32; 4]| {
        let g = greycard_edit::Geometry {
            crop: Some(greycard_edit::geometry::Crop::of(c)),
            ..Default::default()
        };
        crate::shown::Shown::of(&g, 200.0, 100.0, None)
    };

    // The engine's hole: the coverage, and the hidden columns from
    // x 190 on, and nothing else.
    let near = crop([0.0, 0.0, 0.95, 1.0]);
    let hidden = near.unwrap().hidden(window, size).expect("hides some");
    let hole = engine_hole(&region, window, Some(&hidden));
    let plain = engine_hole(&region, window, None);
    for (i, (&h, &p)) in hole.iter().zip(&plain).enumerate() {
        let px = window.x + i % window.width;
        assert_eq!(h > 0.0, p > 0.0 || px >= 190, "{i}");
    }
    assert!(plain.iter().any(|&p| p > 0.0));

    let made = |v: f32| vec![v; region.width * region.height * 3];
    ai.keep_fill(
        &patch,
        &region,
        &image,
        window,
        (Engine::Remove, false),
        made(0.1),
    );
    assert!(ai.fill_kept(&patch, &region, &image));
    // Under the crop that hides the window's edge: not this fill.
    ai.set_shown(near);
    assert!(!ai.fill_kept(&patch, &region, &image));
    ai.keep_fill(
        &patch,
        &region,
        &image,
        window,
        (Engine::Remove, false),
        made(0.2),
    );
    assert!(ai.fill_kept(&patch, &region, &image));
    // Another crop hiding other pixels of it: not that one either.
    ai.set_shown(crop([0.0, 0.0, 0.97, 1.0]));
    assert!(!ai.fill_kept(&patch, &region, &image));
    // A crop that hides none of the window keys it as none does: the
    // first fill, from disk.
    ai.set_shown(crop([0.5, 0.0, 0.5, 1.0]));
    assert!(ai.fill_kept(&patch, &region, &image));
    ai.set_shown(None);
    match ai.fill(&patch, &region, &image) {
        Ok((data, _)) => assert!((f32::from(data[0]) - 0.1).abs() < 1e-3, "{}", data[0]),
        Err(_) => panic!("the first fill, kept"),
    }
    // And the cropped one comes back under its crop.
    ai.set_shown(near);
    match ai.fill(&patch, &region, &image) {
        Ok((data, _)) => assert!((f32::from(data[0]) - 0.2).abs() < 1e-3, "{}", data[0]),
        Err(_) => panic!("the cropped fill, kept"),
    }
    crate::testing::remove_dir_retry(&dir);
}

/// A fill patch on a 200 by 100 picture with a texture under its
/// window, the picture, its region, and the window.
fn print_case() -> (WorkingImage, Patch, Region) {
    let mut image = WorkingImage::new(200, 100);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = ((i % 200) as f32, (i / 200) as f32);
        *px = [
            0.2 + 0.3 * x / 200.0,
            0.3 + 0.1 * (y / 7.0).sin(),
            0.1 + 0.05 * (x / 5.0).cos(),
        ];
    }
    let patch = Patch {
        id: 7,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.25]],
        radius: 0.05,
        remove: true,
        seed: 2,
        ..Default::default()
    };
    let region = (*patch.region(image.width, image.height).unwrap()).clone();
    (image, patch, region)
}

/// The picture with every value scaled by `by`.
fn scaled(image: &WorkingImage, by: f32) -> WorkingImage {
    let mut out = image.clone();
    out.data.iter_mut().for_each(|v| *v *= by);
    out
}

/// The fill's slot is named by the patch, the picture's size, and
/// the window, never its pixels; the print is in the file, and a
/// picture moved by less than the tolerance is served the fill, on
/// disk and in memory, while one moved by more is not.
#[test]
fn a_fill_is_served_on_a_print_within_the_tolerance() {
    let dir = crate::testing::scratch_dir("fill-print");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::Cpu];
    let file = PathBuf::from("open.CR3");
    ai.forget(Some(file.clone()));
    let (image, patch, region) = print_case();
    let (window, _) = ai.window_of(&patch, &region, &image);
    let size = (image.width, image.height);
    let path = ai.fill_path(&patch, &region, size, window).unwrap();
    let data = vec![0.4; region.width * region.height * 3];
    ai.keep_fill(
        &patch,
        &region,
        &image,
        window,
        (Engine::Remove, false),
        data,
    );
    // The pixels do not name the slot.
    let other = scaled(&image, 1.5);
    assert_eq!(ai.fill_path(&patch, &region, size, window), Some(path));

    let near = scaled(&image, 1.0 + PRINT_TOLERANCE / 4.0);
    let far = scaled(&image, 1.0 + PRINT_TOLERANCE * 2.0);
    // In memory.
    assert!(ai.fill_kept(&patch, &region, &near));
    assert!(!ai.fill_kept(&patch, &region, &far));
    assert!(!ai.fill_kept(&patch, &region, &other));
    // On disk.
    for (picture, served) in [(&near, true), (&far, false), (&image, true)] {
        ai.forget(Some(file.clone()));
        assert_eq!(ai.fill_kept(&patch, &region, picture), served);
    }
    crate::testing::remove_dir_retry(&dir);
}

/// Prints compare block by block, relative to the larger of the two
/// and a floor: a block empty on one side and not the other never
/// matches, a black block moves by the floor's share, and the
/// reduced develop's compare passes over empty blocks.
#[test]
fn prints_compare_with_a_floor_and_exact_empties() {
    let f = |v: f32| half::f16::from_f32(v).to_bits();
    let a = vec![[f(0.5), f(0.25), f(0.0)], [EMPTY_BLOCK; 3]];
    let mut b = a.clone();
    assert!(prints_agree(&a, &b, PRINT_TOLERANCE, Compare::Every));
    b[0][0] = f(0.5 * (1.0 + PRINT_TOLERANCE * 0.5));
    assert!(prints_agree(&a, &b, PRINT_TOLERANCE, Compare::Every));
    b[0][0] = f(0.5 * (1.0 + PRINT_TOLERANCE * 2.0));
    assert!(!prints_agree(&a, &b, PRINT_TOLERANCE, Compare::Every));
    // Black against a hair above it: within the floor's share.
    let mut c = a.clone();
    c[0][2] = f(PRINT_FLOOR * PRINT_TOLERANCE * 0.5);
    assert!(prints_agree(&a, &c, PRINT_TOLERANCE, Compare::Every));
    // An empty block that is not empty in the other.
    let mut d = a.clone();
    d[1] = [f(0.5); 3];
    assert!(!prints_agree(&a, &d, PRINT_TOLERANCE, Compare::Every));
    assert!(prints_agree(&a, &d, PRINT_TOLERANCE, Compare::Median));
    assert!(!prints_agree(
        &[[EMPTY_BLOCK; 3]],
        &[[f(0.5); 3]],
        1.0,
        Compare::Median
    ));
    // Another count of blocks.
    assert!(!prints_agree(&a, &a[..1], PRINT_TOLERANCE, Compare::Every));
    // One block moved far, the rest where they were: not the
    // picture block by block, the same picture by the median.
    let mut many = vec![[f(0.5), f(0.25), f(0.125)]; 5];
    let stored = many.clone();
    many[2] = [f(0.9); 3];
    assert!(!prints_agree(
        &stored,
        &many,
        PRINT_TOLERANCE,
        Compare::Every
    ));
    assert!(prints_agree(
        &stored,
        &many,
        PRINT_TOLERANCE,
        Compare::Median
    ));
    let all: Vec<_> = stored.iter().map(|_| [f(0.9); 3]).collect();
    assert!(!prints_agree(
        &stored,
        &all,
        PRINT_TOLERANCE,
        Compare::Median
    ));
}

/// The sweep lets go of a fill of ours at an older version and of
/// nothing else: not a fill at this version or a newer build's, not
/// a mask's raster beside them, not a `.fill` of anyone else's.
#[test]
fn the_sweep_lets_go_of_old_fills_alone() {
    let dir = crate::testing::scratch_dir("fill-sweep");
    std::fs::create_dir_all(&dir).unwrap();
    let old = sweep_test_fill(&dir, "a-0.fill", FILL_VERSION - 1);
    let older = sweep_test_fill(&dir, "b-0.fill", FILL_VERSION_HASHED);
    let current = sweep_test_fill(&dir, "c-0.fill", FILL_VERSION);
    let newer = sweep_test_fill(&dir, "g-0.fill", FILL_VERSION + 1);
    let raster = dir.join("d.png");
    std::fs::write(&raster, b"GCFILL\x01 not a fill").unwrap();
    let foreign = dir.join("e.fill");
    std::fs::write(&foreign, b"someone else's").unwrap();
    sweep_fills_folder(&dir);
    assert!(!old.exists() && !older.exists());
    assert!(current.is_file() && newer.is_file());
    assert!(raster.is_file() && foreign.is_file());
    crate::testing::remove_dir_retry(&dir);
}

/// A sweep leaves its stamp, and a folder with the stamp is not
/// swept again, in this run or the next; the stamp of an older
/// version's sweep goes.
#[test]
fn the_sweep_runs_once_for_a_folder() {
    let dir = crate::testing::scratch_dir("fill-sweep-once");
    std::fs::create_dir_all(&dir).unwrap();
    let old_stamp = dir.join(format!("fills-swept-{}", FILL_VERSION - 1));
    std::fs::write(&old_stamp, b"").unwrap();
    let old = sweep_test_fill(&dir, "a-0.fill", FILL_VERSION - 1);
    sweep_fills_folder(&dir);
    assert!(!old.exists() && !old_stamp.exists());
    assert!(sweep_stamp(&dir).is_file());
    let later = sweep_test_fill(&dir, "b-0.fill", FILL_VERSION - 1);
    sweep_fills_folder(&dir);
    assert!(later.is_file());
    // Without the stamp, as when it could not be written, the next
    // sweep goes over the folder again.
    std::fs::remove_file(sweep_stamp(&dir)).unwrap();
    sweep_fills_folder(&dir);
    assert!(!later.exists());
    crate::testing::remove_dir_retry(&dir);
}

/// However many masks' rasters share the folder, the sweep reaches
/// every stale fill.
#[test]
fn the_sweep_reaches_past_any_number_of_rasters() {
    let dir = crate::testing::scratch_dir("fill-sweep-rasters");
    std::fs::create_dir_all(&dir).unwrap();
    // Stale fills among the rasters from first to last, whatever
    // order the folder lists them in.
    let mut old = Vec::new();
    for i in 0..5000 {
        if i % 500 == 0 {
            old.push(sweep_test_fill(
                &dir,
                &format!("f{i}-0.fill"),
                FILL_VERSION - 1,
            ));
        }
        std::fs::write(dir.join(format!("r{i}-0.png")), b"").unwrap();
    }
    sweep_fills_folder(&dir);
    assert!(old.iter().all(|f| !f.exists()));
    crate::testing::remove_dir_retry(&dir);
}

/// A fill's head at `version` in `dir`, as the sweep reads it.
fn sweep_test_fill(dir: &Path, name: &str, version: u8) -> PathBuf {
    let path = dir.join(name);
    let mut bytes = FILL_MAGIC.to_vec();
    bytes.extend([version, 1, 0, 0]);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Virtual copies of one frame, a white balance each past the
/// tolerance, keep their fills of one patch in one slot's files and
/// read them back in turn; a fourth base takes the oldest's file,
/// and the same base again writes over its own.
#[test]
fn a_slot_keeps_its_bases_fills_in_turn() {
    let dir = crate::testing::scratch_dir("fill-bases");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::Cpu];
    let file = PathBuf::from("open.CR3");
    ai.forget(Some(file.clone()));
    let (image, patch, region) = print_case();
    let (window, _) = ai.window_of(&patch, &region, &image);
    let cells = region.width * region.height * 3;
    let bases: Vec<_> = (0..4)
        .map(|i| scaled(&image, 1.0 + 0.1 * i as f32))
        .collect();
    let keep = |ai: &mut Ai, i: usize| {
        ai.keep_fill(
            &patch,
            &region,
            &bases[i],
            window,
            (Engine::Remove, false),
            vec![0.1 * (i + 1) as f32; cells],
        );
        // Apart in time, so the oldest is told.
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let served = |ai: &mut Ai, i: usize| {
        ai.forget(Some(file.clone()));
        ai.fill(&patch, &region, &bases[i])
            .ok()
            .map(|(d, _)| f32::from(d[0]))
    };
    let near =
        |v: Option<f32>, i: usize| v.is_some_and(|v| (v - 0.1 * (i + 1) as f32).abs() < 1e-3);
    for i in 0..3 {
        keep(&mut ai, i);
    }
    for i in [0, 1, 2, 0, 2] {
        assert!(near(served(&mut ai, i), i), "base {i}");
    }
    // The same base again: its own file, nothing evicted.
    keep(&mut ai, 1);
    let slot = ai
        .fill_path(&patch, &region, (image.width, image.height), window)
        .unwrap();
    assert!(slot_files(&slot).iter().all(|f| f.is_file()));
    for i in 0..3 {
        assert!(near(served(&mut ai, i), i), "base {i} again");
    }
    // A fourth evicts the oldest written, the first.
    keep(&mut ai, 3);
    assert!(near(served(&mut ai, 3), 3));
    assert!(served(&mut ai, 0).is_none());
    assert!(near(served(&mut ai, 1), 1) && near(served(&mut ai, 2), 2));
    crate::testing::remove_dir_retry(&dir);
}

/// The box filter by hand: a full region at (3, 2), 4 by 2, taken
/// down by 2 to a reduced region at (0, 1), 4 by 1. Each reduced
/// pixel is the mean of the full region's pixels under it, and the
/// picture's own where none are.
#[test]
fn the_box_filter_pins_the_regions_offsets() {
    let region = |x, y, width, height| Region {
        x,
        y,
        width,
        height,
        cover: vec![1.0; width * height],
        ring: vec![0.0; width * height],
    };
    let full = region(3, 2, 4, 2);
    // Each full pixel's value is its column plus ten its row, in
    // the region.
    let data: Vec<half::f16> = (0..8)
        .flat_map(|i| [half::f16::from_f32((i % 4) as f32 + 10.0 * (i / 4) as f32); 3])
        .collect();
    let image = WorkingImage::from_data(8, 4, vec![9.0; 8 * 4 * 3]).unwrap();
    let out = box_down(&data, &full, &region(0, 1, 4, 1), &image, 2);
    let firsts: Vec<f32> = out.chunks(3).map(|p| p[0]).collect();
    // (0, 1) stands for full columns 0 and 1: none in the region.
    // (1, 1) for column 3 at rows 2 and 3: 0 and 10.
    // (2, 1) for columns 4 and 5: 1, 2, 11, and 12.
    // (3, 1) for columns 6 and 7, the region ending at 6: 3 and 13.
    assert_eq!(firsts, [9.0, 5.0, 6.5, 8.0]);
}

/// The picture taken down by `factor`, each pixel its block's mean.
fn reduced_by(image: &WorkingImage, factor: usize) -> WorkingImage {
    let (w, h) = (image.width / factor, image.height / factor);
    let mut out = WorkingImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let mut sum = 0.0;
                for dy in 0..factor {
                    for dx in 0..factor {
                        sum +=
                            image.data[((y * factor + dy) * image.width + x * factor + dx) * 3 + c];
                    }
                }
                out.data[(y * w + x) * 3 + c] = sum / (factor * factor) as f32;
            }
        }
    }
    out
}

/// A fill kept at full size is read by a develop reduced by 2 or 4,
/// taken down to the reduced region, within a step of the fill
/// box-filtered; a fill not on disk, a picture moved, or a factor
/// that does not divide the print's blocks refuses.
#[test]
fn a_reduced_develop_reads_a_fill_kept() {
    let dir = crate::testing::scratch_dir("fill-reduced");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::Cpu];
    let file = PathBuf::from("open.CR3");
    ai.forget(Some(file.clone()));
    let mut big = WorkingImage::new(400, 240);
    for (i, px) in big.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = ((i % 400) as f32, (i / 400) as f32);
        *px = [0.2 + 0.3 * x / 400.0, 0.3 + 0.1 * y / 240.0, 0.15];
    }
    let full = (big.width, big.height);
    let patch = Patch {
        id: 3,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.3]],
        radius: 0.04,
        remove: true,
        ..Default::default()
    };
    let reader = ai.fill_reader(&file).expect("on disk");
    let other_reader = ai.fill_reader(Path::new("other.CR3")).unwrap();
    let region = patch.region(full.0, full.1).unwrap();
    let (window, _) = ai.window_of(&patch, &region, &big);
    let fill: Vec<f32> = (0..region.width * region.height)
        .flat_map(|i| {
            let (x, y) = ((i % region.width) as f32, (i / region.width) as f32);
            [0.5 + 0.001 * x, 0.4 + 0.001 * y, 0.3]
        })
        .collect();
    let small = reduced_by(&big, 2);
    let small_region = patch.region(small.width, small.height).unwrap();
    // Not on disk yet.
    assert!(
        reader
            .fill_read_only(&patch, &small_region, &small, 2, full, None)
            .is_none()
    );
    let kept = ai.keep_fill(&patch, &region, &big, window, (Engine::Remove, false), fill);
    for factor in [2, 4] {
        let small = reduced_by(&big, factor);
        let small_region = patch.region(small.width, small.height).unwrap();
        let read = reader
            .fill_read_only(&patch, &small_region, &small, factor, full, None)
            .unwrap_or_else(|| panic!("read at {factor}"));
        assert_eq!(read.len(), small_region.width * small_region.height * 3);
        let want = box_down(&kept, &region, &small_region, &small, factor);
        for (r, w) in read.iter().zip(&want) {
            assert!((r - w).abs() <= 1e-6, "{r} against {w} at {factor}");
        }
        // Inside the hole, the fill's values, not the picture's.
        let centre = (small_region.height / 2 * small_region.width + small_region.width / 2) * 3;
        assert!(read[centre] > 0.45, "{} at {factor}", read[centre]);
        // Another file's slot is not this one's.
        assert!(
            other_reader
                .fill_read_only(&patch, &small_region, &small, factor, full, None)
                .is_none()
        );
        // A picture the fill was not made from.
        let moved = scaled(&small, 1.0 + REDUCED_PRINT_TOLERANCE * 2.0);
        assert!(
            reader
                .fill_read_only(&patch, &small_region, &moved, factor, full, None)
                .is_none()
        );
    }
    // A third does not divide the print's blocks.
    let third = reduced_by(&big, 3);
    let third_region = patch.region(third.width, third.height).unwrap();
    assert!(
        reader
            .fill_read_only(&patch, &third_region, &third, 3, (402, 240), None)
            .is_none()
    );
    assert!(
        reader
            .fill_read_only(&patch, &third_region, &third, 3, full, None)
            .is_none()
    );
    // Off the disk, no reader.
    let memory = Ai::for_test(Store::at(dir.join("models")), vec![Provider::Cpu]);
    assert!(memory.fill_reader(&file).is_none());
    crate::testing::remove_dir_retry(&dir);
}

/// A fill kept under a crop that hides part of its window is read
/// by a reduced develop under that crop, and not under none: the
/// reduced develop keys it as the full one does.
#[test]
fn a_reduced_develop_reads_a_fill_kept_under_its_crop() {
    let dir = crate::testing::scratch_dir("fill-reduced-crop");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::Cpu];
    let file = PathBuf::from("open.CR3");
    ai.forget(Some(file.clone()));
    let mut big = WorkingImage::new(400, 240);
    big.data.fill(0.3);
    let full = (big.width, big.height);
    let patch = Patch {
        id: 4,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.92, 0.5]],
        radius: 0.04,
        remove: true,
        ..Default::default()
    };
    let geometry = greycard_edit::Geometry {
        crop: Some(greycard_edit::geometry::Crop::of([0.0, 0.0, 0.96, 1.0])),
        ..Default::default()
    };
    let shown = crate::shown::Shown::of(&geometry, 400.0, 240.0, None);
    let region = patch.region(full.0, full.1).unwrap();
    let (window, _) = ai.window_of(&patch, &region, &big);
    assert!(
        shown.unwrap().hidden(window, full).is_some(),
        "the crop hides some of it"
    );
    ai.set_shown(shown);
    let made = vec![0.6; region.width * region.height * 3];
    ai.keep_fill(&patch, &region, &big, window, (Engine::Remove, false), made);
    let reader = ai.fill_reader(&file).expect("on disk");
    let small = reduced_by(&big, 2);
    let small_region = patch.region(small.width, small.height).unwrap();
    let read = |shown: Option<&crate::shown::Shown>| {
        reader.fill_read_only(&patch, &small_region, &small, 2, full, shown)
    };
    let under = read(shown.as_ref()).expect("read under its crop");
    let centre = (small_region.height / 2 * small_region.width + small_region.width / 2) * 3;
    assert!((under[centre] - 0.6).abs() < 1e-3, "{}", under[centre]);
    assert!(read(None).is_none(), "not under no crop");
    crate::testing::remove_dir_retry(&dir);
}

/// [`reduced_print`] as it was, one pass down the window on one
/// thread: the reference the print by rows of blocks is held to.
fn print_plain(
    image: &WorkingImage,
    region: &Region,
    window: Window,
    factor: usize,
) -> WindowPrint {
    let covered = |px: usize, py: usize| {
        px >= region.x
            && px < region.x + region.width
            && py >= region.y
            && py < region.y + region.height
            && region.cover[(py - region.y) * region.width + (px - region.x)] > 0.0
    };
    let (bw, bh) = (
        window.width.div_ceil(PRINT_BLOCK),
        window.height.div_ceil(PRINT_BLOCK),
    );
    let mut sums = vec![([0.0f64; 3], 0usize); bw * bh];
    let (x0, x1) = (
        window.x / factor,
        (window.x + window.width).div_ceil(factor).min(image.width),
    );
    let (y0, y1) = (
        window.y / factor,
        (window.y + window.height)
            .div_ceil(factor)
            .min(image.height),
    );
    let inside = |c: usize, from: usize, len: usize| c >= from && c < from + len;
    for ry in y0..y1 {
        let cy = ry * factor + factor / 2;
        if !inside(cy, window.y, window.height) {
            continue;
        }
        for rx in x0..x1 {
            let cx = rx * factor + factor / 2;
            if !inside(cx, window.x, window.width) {
                continue;
            }
            let hole = (0..factor)
                .any(|dy| (0..factor).any(|dx| covered(rx * factor + dx, ry * factor + dy)));
            if hole {
                continue;
            }
            let i = (ry * image.width + rx) * 3;
            let (sum, n) =
                &mut sums[((cy - window.y) / PRINT_BLOCK) * bw + (cx - window.x) / PRINT_BLOCK];
            for (s, v) in sum.iter_mut().zip(&image.data[i..i + 3]) {
                *s += f64::from(*v);
            }
            *n += 1;
        }
    }
    sums.iter()
        .map(|(sum, n)| {
            if *n == 0 {
                return [EMPTY_BLOCK; 3];
            }
            sum.map(|v| half::f16::from_f64(v / *n as f64).to_bits())
        })
        .collect()
}

/// The print made a row of blocks to a thread is the plain one's to
/// the bit: windows that are and are not whole blocks, at the
/// picture's edges, the whole picture under a wide stroke, at factors
/// one, two and three.
#[test]
fn the_print_by_rows_of_blocks_is_the_plain_ones() {
    let (w, h) = (230usize, 170usize);
    let data: Vec<f32> = (0..(w * h * 3) as u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 8) as f32 / (1 << 24) as f32 * 2.0 - 0.25)
        .collect();
    let full = WorkingImage::from_data(w, h, data).unwrap();
    let fill = |points: Vec<[f32; 2]>, radius: f32| Patch {
        id: 1,
        method: greycard_edit::retouch::Method::Fill,
        points,
        radius,
        ..Default::default()
    };
    let patches = [
        fill(vec![[0.5, 0.3]], 0.05),
        fill(vec![[0.02, 0.02]], 0.08),
        fill(vec![[0.95, 0.7]], 0.1),
        fill(vec![[0.05, 0.05], [0.95, 0.68]], 0.03),
    ];
    for patch in &patches {
        let region = patch.region(w, h).expect("on the picture");
        let (window, _) = super::window_for(&region, w, h);
        for factor in [1, 2, 3] {
            let image = if factor == 1 {
                full.clone()
            } else {
                reduced_by(&full, factor)
            };
            assert_eq!(
                reduced_print(&image, &region, window, factor),
                print_plain(&image, &region, window, factor),
                "{window:?} at factor {factor}"
            );
        }
    }
}

/// A wide stroke across a 5200 x 1200 frame, its window past four
/// times the remove's side, and the frame.
fn past_four_case() -> (WorkingImage, Patch) {
    let patch = Patch {
        id: 1,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.03, 0.1], [0.97, 0.1]],
        radius: 0.05,
        remove: true,
        ..Default::default()
    };
    (WorkingImage::new(5200, 1200), patch)
}

/// An engine on disk whose fills are a test's, on WebGPU, with LaMa's
/// fill of `patch` kept from before the remove took its window when
/// `kept`: what it kept, and the scratch folder it keeps them in.
fn past_four_ai(
    name: &str,
    image: &WorkingImage,
    patch: &Patch,
    kept: bool,
) -> (Ai, Option<FillData>, crate::testing::Scratch) {
    let dir = crate::testing::scratch_dir(name);
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::WebGpu, Provider::Cpu];
    // No model in the store: a test's fills stand in for both.
    ai.fill_by_test = Some(0.5);
    ai.unet_held_by_test = Some(false);
    ai.forget(Some(PathBuf::from("open.CR3")));
    let region = patch.region(image.width, image.height).unwrap();
    let (window, _) = ai.window_of(patch, &region, image);
    assert!(window.width > 4096, "{window:?}");
    let kept = kept.then(|| {
        let made = vec![0.3; region.width * region.height * 3];
        ai.keep_fill(patch, &region, image, window, (Engine::Lama, false), made)
    });
    ai.forget(Some(PathBuf::from("open.CR3")));
    (ai, kept, dir)
}

/// The reviewer's probes: a removal past four times the remove's side,
/// LaMa's fill of it kept from before, on a machine whose remove cannot
/// make it: a 6 GiB card, which never holds it; an 8 GiB card with
/// 6.5 GiB free, short of it when asked; an adapter without 16-bit
/// floats in its shaders. LaMa's fill is kept and served, no error,
/// nothing refused or said short, and it is said to be LaMa's. With no
/// fill kept, LaMa makes it.
#[test]
fn a_removal_past_four_times_the_remove_cannot_make_here_stays_lama_s() {
    let (image, patch) = past_four_case();
    let region = patch.region(image.width, image.height).unwrap();
    let six = |ai: &mut Ai| {
        ai.card_by_test = Some(Some(6 * GIB));
        ai.free_memory_by_test = Some(55 * GIB / 10);
    };
    let eight_short = |ai: &mut Ai| {
        ai.card_by_test = Some(Some(8 * GIB));
        ai.free_memory_by_test = Some(65 * GIB / 10);
    };
    let no_f16 = |ai: &mut Ai| ai.f16_by_test = Some(false);
    type Set<'a> = &'a dyn Fn(&mut Ai);
    let cases: [(&str, Set); 3] = [
        ("six", &six),
        ("eight-short", &eight_short),
        ("no-f16", &no_f16),
    ];
    for (name, set) in cases {
        let (mut ai, kept, _dir) = past_four_ai(&format!("past-four-{name}"), &image, &patch, true);
        set(&mut ai);
        let kept = kept.unwrap();
        match ai.fill(&patch, &region, &image) {
            Ok((data, engine)) => {
                assert_eq!(engine, Engine::Lama, "{name}");
                assert_eq!(data, kept, "{name}: the fill kept");
            }
            Err(e) => panic!("{name}: {e:?}"),
        }
        assert!(ai.refused.is_empty() && !ai.take_fill_short(), "{name}");
        assert!(ai.short_figures.is_none(), "{name}");
        assert!(ai.removal_made_by_lama(&patch, &region, &image), "{name}");
        // Served again, nothing made again.
        assert!(ai.fill_kept(&patch, &region, &image), "{name}");
        assert!(ai.rooms_by_test.len() <= 1, "{name}");

        let (mut ai, _, _dir) =
            past_four_ai(&format!("past-four-{name}-new"), &image, &patch, false);
        set(&mut ai);
        match ai.fill(&patch, &region, &image) {
            Ok((data, engine)) => {
                assert_eq!(engine, Engine::Lama, "{name}");
                assert!(
                    data.iter().all(|v| f32::from(*v) == 0.5),
                    "{name}: LaMa's made"
                );
            }
            Err(e) => panic!("{name}: {e:?}"),
        }
        assert!(ai.refused.is_empty() && !ai.take_fill_short(), "{name}");
    }
}

/// LaMa's fill of a removal made under the remove's old size cap, its
/// window past four times the remove's side, is made again where the
/// remove may hold it here, and shown while it is; kept where it cannot
/// run (no WebGPU), and kept for a thin stroke there, which is still
/// LaMa's.
#[test]
fn a_lama_fill_past_the_old_cap_is_made_again_by_the_remove() {
    let (image, wide) = past_four_case();
    let (mut ai, kept, _dir) = past_four_ai("fill-past-cap", &image, &wide, true);
    let thin = Patch {
        id: 2,
        radius: 0.002,
        ..wide.clone()
    };
    {
        let region = thin.region(image.width, image.height).unwrap();
        let (window, _) = ai.window_of(&thin, &region, &image);
        let made = vec![0.3; region.width * region.height * 3];
        ai.keep_fill(&thin, &region, &image, window, (Engine::Lama, false), made);
    }
    let file = PathBuf::from("open.CR3");
    let kept_now = |ai: &mut Ai, patch: &Patch| {
        ai.forget(Some(file.clone()));
        let region = patch.region(image.width, image.height).unwrap();
        ai.fill_kept(patch, &region, &image)
    };
    assert!(!kept_now(&mut ai, &wide), "the remove makes it now");
    let region = wide.region(image.width, image.height).unwrap();
    assert_eq!(
        ai.stand_in(&wide, &region, &image),
        kept,
        "LaMa's shown meanwhile"
    );
    // The remove's fill made and kept: LaMa's is let go.
    ai.fill(&wide, &region, &image).expect("the remove's");
    assert!(ai.superseded.is_empty(), "LaMa's let go");
    assert!(ai.stand_in(&wide, &region, &image).is_none());
    assert!(kept_now(&mut ai, &thin), "still LaMa's");
    ai.providers = vec![Provider::Cpu];
    assert!(kept_now(&mut ai, &wide), "no remove here: LaMa's kept");
}
