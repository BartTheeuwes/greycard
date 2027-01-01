use super::*;
use crate::ai::test_support::patch_at;

/// A raster 64 wide whose left half is the shape, and patches
/// placed on it, in units of its width.
fn half_shape() -> Raster {
    let (w, h) = (64, 32);
    let data = (0..w * h)
        .map(|i| if i % w < w / 2 { 255 } else { 0 })
        .collect();
    Raster::from_data(0.5, w, data)
}

/// A patch meets a raster where its hole lies on the shape, not
/// where it lies off it, nor on an empty raster; a picture whose
/// fills are not all made, or a retouch switched off, counts none.
#[test]
fn a_patch_meets_a_raster_where_its_hole_is_on_the_shape() {
    let shape = half_shape();
    let on = patch_at(1, 0.2, 0);
    let off = patch_at(2, 0.8, 0);
    let retouch = Retouch {
        enabled: true,
        patches: vec![on.clone(), off.clone()],
    };
    let under = overlapping(&retouch, &shape);
    assert_eq!(under.iter().map(|p| p.id).collect::<Vec<_>>(), vec![1]);
    let empty = Raster::from_data(0.5, 64, vec![0; 64 * 32]);
    assert!(overlapping(&retouch, &empty).is_empty());
    // Faint matte haze is not the shape.
    let haze = Raster::from_data(0.5, 64, vec![MEETS - 1; 64 * 32]);
    assert!(overlapping(&retouch, &haze).is_empty());

    let image = WorkingImage::new(4, 2);
    let whole = Retouched {
        retouch: &retouch,
        image: &image,
        unmade: &[],
    };
    assert_eq!(whole.print_over(&shape).map(|p| p.1), Some(1));
    assert!(whole.print_over(&empty).is_none());
    let waiting = Retouched {
        unmade: &[1],
        ..whole
    };
    assert!(
        waiting.print_over(&shape).is_none(),
        "the fill over it unmade"
    );
    let elsewhere = Retouched {
        unmade: &[2],
        ..whole
    };
    assert_eq!(
        elsewhere.print_over(&shape),
        whole.print_over(&shape),
        "a fill unmade elsewhere"
    );
    // A heal or a clone keeps what is under it.
    for method in [
        greycard_edit::retouch::Method::Heal,
        greycard_edit::retouch::Method::Clone,
    ] {
        let kept = Retouch {
            enabled: true,
            patches: vec![Patch {
                method,
                source: Some([0.1, 0.0]),
                ..on.clone()
            }],
        };
        assert!(overlapping(&kept, &shape).is_empty(), "{method:?}");
    }
    let off_switch = Retouch {
        enabled: false,
        ..retouch.clone()
    };
    let switched = Retouched {
        retouch: &off_switch,
        ..whole
    };
    assert!(switched.print_over(&shape).is_none());
}

/// The print changes with a patch over the shape (moved, another
/// seed, another engine, taken away) and not with one off it.
#[test]
fn the_print_follows_the_patches_over_the_shape_alone() {
    let shape = half_shape();
    let image = WorkingImage::new(4, 2);
    let print = |patches: Vec<Patch>| {
        let retouch = Retouch {
            enabled: true,
            patches,
        };
        Retouched {
            retouch: &retouch,
            image: &image,
            unmade: &[],
        }
        .print_over(&shape)
        .map(|p| p.0)
    };
    let first = print(vec![patch_at(1, 0.2, 0), patch_at(2, 0.8, 0)]);
    assert!(first.is_some());
    assert_eq!(
        print(vec![patch_at(1, 0.2, 0), patch_at(2, 0.7, 3)]),
        first,
        "a patch off the shape moved"
    );
    assert_eq!(print(vec![patch_at(1, 0.2, 0)]), first, "one off it gone");
    assert_ne!(print(vec![patch_at(1, 0.25, 0)]), first, "moved");
    assert_ne!(print(vec![patch_at(1, 0.2, 1)]), first, "another seed");
    let mut remove = patch_at(1, 0.2, 0);
    remove.set_fill_choice(FillChoice::Fast);
    assert_ne!(print(vec![remove]), first, "another engine");
    assert_ne!(
        print(vec![patch_at(1, 0.2, 0), patch_at(3, 0.3, 0)]),
        first,
        "a second over it"
    );
    assert_eq!(print(vec![patch_at(2, 0.8, 0)]), None, "none over it");
}

/// A Subject a patch meets is made again on the retouched picture,
/// into a slot of its own (read here from disk, as no model is in
/// the store); one no patch meets keeps the base's raster. What the
/// panel was given is asked for again only when a develop changes
/// the patches over it.
#[test]
fn a_subject_under_a_patch_is_made_again_on_the_retouched_picture() {
    let dir = crate::testing::scratch_dir("retouched-mask");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::Cpu];
    ai.forget(Some(PathBuf::from("open.CR3")));
    let shape = Shape::Subject { fine: false };
    let key = (1, 0);
    let model = Some(&greycard_ai::SUBJECT);
    let image = WorkingImage::new(200, 100);
    let base = Arc::new(half_shape());
    ai.cache
        .insert((key, 0), (shape.clone(), Print::test(1), base.clone()));
    let edit = Edit::default();
    let kind = greycard_render::finish::Source::default();
    let off = Retouch {
        enabled: true,
        patches: vec![patch_at(2, 0.8, 0)],
    };
    let on = Retouch {
        enabled: true,
        patches: vec![patch_at(1, 0.2, 0), patch_at(2, 0.8, 0)],
    };
    let retouched = |r| Retouched {
        retouch: r,
        image: &image,
        unmade: &[],
    };
    let (made, print) = ai
        .raster_retouched(
            Base::stamped(1),
            &image,
            Some(retouched(&off)),
            &edit,
            kind,
            0,
            key,
            &shape,
            model,
        )
        .unwrap();
    assert!(Arc::ptr_eq(&made.raster, &base));
    assert_eq!(print, None);
    ai.given(key, &shape, model, print, Print::test(1));
    assert!(
        ai.to_ask_again(Some(retouched(&off)), Print::test(1), 0, |_, _| true)
            .is_empty()
    );
    let again = ai.to_ask_again(Some(retouched(&on)), Print::test(1), 0, |_, _| true);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].0, key);
    assert!(
        ai.to_ask_again(Some(retouched(&on)), Print::test(1), 0, |_, _| false)
            .is_empty(),
        "a shape no longer drawn"
    );

    // The retouched picture's raster in its own slot.
    let (print_on, _) = retouched(&on).print_over(&base).unwrap();
    let width = raster_width(&shape, (image.width, image.height));
    let height = raster_height(width, 0.5);
    ai.salt = Some(print_on);
    let slot = ai.cached_path_at(&shape, model, 0, width).unwrap();
    ai.salt = None;
    assert_ne!(
        Some(&slot),
        ai.cached_path_at(&shape, model, 0, width).as_ref()
    );
    std::fs::create_dir_all(slot.parent().unwrap()).unwrap();
    write_raster(&slot, height, &vec![7u8; width * height]);
    let (made, print) = ai
        .raster_retouched(
            Base::stamped(1),
            &image,
            Some(retouched(&on)),
            &edit,
            kind,
            0,
            key,
            &shape,
            model,
        )
        .unwrap();
    assert_eq!(print, Some(print_on));
    assert!(made.raster.data().iter().all(|&v| v == 7));
    // The base's raster is where it was, for the next question.
    assert!(Arc::ptr_eq(&ai.cache[&(key, 0)].2, &base));
    ai.given(key, &shape, model, print, Print::test(1));
    assert!(
        ai.to_ask_again(Some(retouched(&on)), Print::test(1), 0, |_, _| true)
            .is_empty()
    );
    // Taken away, the base's again.
    assert_eq!(
        ai.to_ask_again(Some(retouched(&off)), Print::test(1), 0, |_, _| true)
            .len(),
        1
    );
    assert_eq!(
        ai.to_ask_again(None, Print::test(1), 0, |_, _| true).len(),
        1
    );
    crate::testing::remove_dir_retry(&dir);
}

/// An open starts the worker afresh: nothing given is known until
/// the panel asks again, and once it has, a fill drawn over the
/// shape asks for it again.
#[test]
fn after_a_reopen_the_ask_again_finds_a_fill_drawn_after() {
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
    let file = PathBuf::from("open.CR3");
    ai.forget(Some(file.clone()));
    let shape = Shape::Subject { fine: false };
    let key = (1, 0);
    let image = WorkingImage::new(200, 100);
    let edit = Edit::default();
    let kind = greycard_render::finish::Source::default();
    let base = Arc::new(half_shape());
    let fill = Retouch {
        enabled: true,
        patches: vec![patch_at(1, 0.2, 0)],
    };
    let retouched = Retouched {
        retouch: &fill,
        image: &image,
        unmade: &[],
    };
    ai.cache
        .insert((key, 0), (shape.clone(), Print::test(1), base.clone()));
    ai.given(key, &shape, None, None, Print::test(1));
    // Reopened: what was given is forgotten with the rest.
    ai.forget(Some(file));
    ai.cache
        .insert((key, 0), (shape.clone(), Print::test(1), base.clone()));
    assert!(
        ai.to_ask_again(Some(retouched), Print::test(1), 0, |_, _| true)
            .is_empty()
    );
    // The panel's ask after the open, on no retouch yet.
    let (_, print) = ai
        .raster_retouched(
            Base::stamped(1),
            &image,
            None,
            &edit,
            kind,
            0,
            key,
            &shape,
            None,
        )
        .unwrap();
    ai.given(key, &shape, None, print, Print::test(1));
    assert_eq!(
        ai.to_ask_again(Some(retouched), Print::test(1), 0, |_, _| true)
            .len(),
        1
    );
}

/// A shape that cannot be made again (here no model, no slot) keeps
/// the base's raster under the print of the fills over it, so the
/// next develop does not ask again, and is tried again once a model
/// arrives; the retouched picture's preview is kept beside the
/// base's, not in its place.
#[test]
fn a_shape_not_made_again_is_not_asked_again_each_develop() {
    let dir = crate::testing::scratch_dir("retouched-mask-fails");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::Cpu];
    ai.forget(Some(PathBuf::from("open.CR3")));
    let shape = Shape::Subject { fine: false };
    let key = (1, 0);
    let image = WorkingImage::new(200, 100);
    let edit = Edit::default();
    let kind = greycard_render::finish::Source::default();
    let base = Arc::new(half_shape());
    ai.cache
        .insert((key, 0), (shape.clone(), Print::test(1), base.clone()));
    ai.preview_of(1, &image, &edit, kind);
    let on = Retouch {
        enabled: true,
        patches: vec![patch_at(1, 0.2, 0)],
    };
    let retouched = Retouched {
        retouch: &on,
        image: &image,
        unmade: &[],
    };
    let want = retouched.print_over(&base).map(|p| p.0);
    let (made, print) = ai
        .raster_retouched(
            Base::stamped(1),
            &image,
            Some(retouched),
            &edit,
            kind,
            0,
            key,
            &shape,
            None,
        )
        .unwrap();
    assert!(Arc::ptr_eq(&made.raster, &base), "the base's kept");
    assert_eq!(print, want);
    ai.given(key, &shape, None, print, Print::test(1));
    assert!(
        ai.to_ask_again(Some(retouched), Print::test(1), 0, |_, _| true)
            .is_empty()
    );
    assert_eq!(
        ai.preview.as_ref().map(|p| p.0),
        Some(1),
        "the base's preview"
    );
    assert!(
        ai.other_side.preview.as_ref().is_some_and(|p| p.0 != 1),
        "the retouched picture's beside it"
    );
    // A model arrives: it is tried again, once.
    assert_eq!(
        ai.retry_fallbacks(),
        vec![(key, shape.clone(), None)],
        "not stuck on the base's"
    );
    assert!(ai.retry_fallbacks().is_empty());
    // Now it can be had (its slot filled, as a model would): made.
    let model = Some(&greycard_ai::SUBJECT);
    let width = raster_width(&shape, (image.width, image.height));
    let height = raster_height(width, 0.5);
    ai.salt = want;
    let slot = ai.cached_path_at(&shape, model, 0, width).unwrap();
    ai.salt = None;
    std::fs::create_dir_all(slot.parent().unwrap()).unwrap();
    write_raster(&slot, height, &vec![7u8; width * height]);
    let (made, print) = ai
        .raster_retouched(
            Base::stamped(1),
            &image,
            Some(retouched),
            &edit,
            kind,
            0,
            key,
            &shape,
            model,
        )
        .unwrap();
    assert_eq!(print, want);
    assert!(made.raster.data().iter().all(|&v| v == 7));
    assert!(ai.retry_fallbacks().is_empty());
    crate::testing::remove_dir_retry(&dir);
}

/// A panic while a shape is made on the retouched picture reaches the
/// worker, which goes on with the same `Ai`: the base's slot, raster, and
/// preview are as they were, for the next ask.
#[test]
fn a_panic_on_the_retouched_picture_leaves_the_bases_slot_in_use() {
    let dir = crate::testing::scratch_dir("retouched-mask-panics");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::Cpu];
    ai.forget(Some(PathBuf::from("open.CR3")));
    let shape = Shape::Subject { fine: false };
    let key = (1, 0);
    let image = WorkingImage::new(200, 100);
    let edit = Edit::default();
    let kind = greycard_render::finish::Source::default();
    let raster = Arc::new(half_shape());
    ai.cache
        .insert((key, 0), (shape.clone(), Print::test(1), raster.clone()));
    ai.preview_of(1, &image, &edit, kind);
    ai.print = Print::test(1);
    let slot = ai.cached_path(&shape, Some(&greycard_ai::SUBJECT), 0);
    assert!(slot.is_some());
    // A picture short of its pixels, which the preview's render panics on.
    let mut broken = WorkingImage::new(200, 100);
    broken.data.truncate(30);
    let on = Retouch {
        enabled: true,
        patches: vec![patch_at(1, 0.2, 0)],
    };
    let retouched = Retouched {
        retouch: &on,
        image: &broken,
        unmade: &[],
    };
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = ai.raster_retouched(
            Base::stamped(1),
            &image,
            Some(retouched),
            &edit,
            kind,
            0,
            key,
            &shape,
            None,
        );
    }));
    assert!(panicked.is_err(), "the panic goes on");
    assert_eq!(
        ai.cached_path(&shape, Some(&greycard_ai::SUBJECT), 0),
        slot,
        "the base's slot"
    );
    assert!(Arc::ptr_eq(&ai.cache[&(key, 0)].2, &raster));
    assert_eq!(ai.preview.as_ref().map(|p| p.0), Some(1));
    crate::testing::remove_dir_retry(&dir);
}

/// A Subject with fine edges and one without are two masks, in memory and
/// on disk: neither is read for the other, the plain one's slot is the one
/// it had, and a Background with fine edges is one minus the fine one.
#[test]
fn a_subject_with_fine_edges_is_a_mask_of_its_own() {
    let dir = crate::testing::scratch_dir("subject-fine-slots");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.forget(Some(PathBuf::from("frame.CR3")));
    ai.print = Print::test(1);
    let model = Some(&greycard_ai::SUBJECT);
    let slot = |shape: &Shape| ai.cached_path(shape, model, 0).expect("a slot");
    let slots = [
        slot(&Shape::Subject { fine: false }),
        slot(&Shape::Subject { fine: true }),
        slot(&Shape::Background { fine: false }),
        slot(&Shape::Background { fine: true }),
    ];
    for (i, a) in slots.iter().enumerate() {
        assert!(!slots[..i].contains(a), "{slots:?}");
    }

    ai.disk = false;
    let plain = vec![200u8; RASTER_WIDTH * RASTER_WIDTH];
    let fine = vec![90u8; RASTER_WIDTH * RASTER_WIDTH];
    ai.subject_matte = Some((5, plain, Provider::Cpu));
    ai.subject_fine = Some((5, fine, Provider::Cpu));
    let image = WorkingImage::new(4, 4);
    let edit = Edit::default();
    for (n, shape, value) in [
        (0, Shape::Subject { fine: true }, 90),
        (1, Shape::Subject { fine: false }, 200),
        (2, Shape::Background { fine: true }, 165),
        (3, Shape::Background { fine: false }, 55),
    ] {
        let made = ai.raster(
            Base::stamped(5),
            &image,
            &edit,
            greycard_render::finish::Source::SCENE,
            0,
            (1, n),
            &shape,
            None,
        );
        let made = made.expect("the mask kept, no model needed");
        assert!(made.raster.data().iter().all(|v| *v == value), "{shape:?}");
    }
    ai.forget_subject();
    assert!(ai.subject_fine.is_none() && ai.subject_look.is_none());
    crate::testing::remove_dir_retry(&dir);
}

/// A Background reads the Subject matte the model made, one minus
/// it, byte for byte — the CPU reference the composed Background
/// is checked against — and the model runs once for the pair:
/// whichever shape asks first fills `subject_matte`, and the one
/// that reads it after touches neither the store nor a model, and
/// still says where the shared run happened rather than going
/// quiet the way a plain cache hit does.
#[test]
fn a_background_is_one_minus_the_shared_subject_matte_and_costs_it_nothing() {
    let mut ai = Ai::new();
    // Not the real user's store: a shared-matte hit must need
    // none, and the last check below wants a load that fails.
    ai.store = None;
    ai.file = Some(PathBuf::from("frame.CR3"));
    ai.print = Print::test(1);
    let base: Vec<u8> = (0..RASTER_WIDTH * RASTER_WIDTH)
        .map(|i| (i % 256) as u8)
        .collect();
    ai.subject_matte = Some((5, base.clone(), Provider::Cpu));
    let image = WorkingImage::new(4, 4);
    let edit = Edit::default();

    let background = ai
        .raster(
            Base::stamped(5),
            &image,
            &edit,
            greycard_render::finish::Source::SCENE,
            0,
            (1, 0),
            &Shape::Background { fine: false },
            None,
        )
        .expect("the shared matte, no store or model needed");
    assert_eq!(
        background.provider,
        Some(Provider::Cpu),
        "a shared hit still says where the run it reads happened"
    );
    let expected: Vec<u8> = base.iter().map(|&v| 255 - v).collect();
    assert_eq!(background.raster.data(), expected.as_slice());

    // The Subject reads the very same run, not a second one.
    let subject = ai
        .raster(
            Base::stamped(5),
            &image,
            &edit,
            greycard_render::finish::Source::SCENE,
            0,
            (1, 1),
            &Shape::Subject { fine: false },
            None,
        )
        .expect("the same shared matte");
    assert_eq!(subject.provider, Some(Provider::Cpu));
    assert_eq!(subject.raster.data(), base.as_slice());

    // A different stamp (a new base develop) is not the same run.
    let stale = ai.raster(
        Base::stamped(6),
        &image,
        &edit,
        greycard_render::finish::Source::SCENE,
        0,
        (1, 2),
        &Shape::Background { fine: false },
        None,
    );
    assert!(stale.is_err(), "no store to make a fresh matte from");
}

/// An install with only the Subject original: `step` offers the
/// rewrite (the store's original is on record as falling back to
/// the CPU), the offer is declined, and `panel::mask::step` then
/// asks for the original by name (`mask.rs`'s own test covers
/// that choice). What used to go wrong from here is the worker's
/// side of it: `Subject::load`'s internal `model_for(store,
/// providers, &[])` had no way to know the rewrite was declined
/// this session, so with the same failure on record it picked the
/// rewrite anyway — not in the store, so the load failed with
/// "is not in the model store" even though the original the panel
/// asked for was sitting right there. `raster` and `cached_path`
/// now take the model `step` chose directly, rather than
/// re-deriving it, so they cannot land on a different one. No
/// real weights are wanted for this: a raster already on disk,
/// under the original's cache slot, comes back without a model
/// ever being loaded.
#[test]
fn a_subject_raster_is_cached_under_the_model_step_chose_not_a_fresh_guess() {
    let dir = std::env::temp_dir().join(format!(
        "greycard-ai-subject-cache-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    crate::testing::remove_dir_retry(&dir);
    let mut ai = Ai::new();
    ai.set_store_by_test(Store::at(dir.join("models")));
    ai.file = Some(PathBuf::from("open.CR3"));
    ai.print = Print::test(1);
    ai.providers = vec![Provider::WebGpu, Provider::Cpu];
    let shape = Shape::Subject { fine: false };

    // The cache slot depends on which model is named: an install
    // that declines the rewrite must not land on its slot by
    // accident.
    let original_path = ai
        .cached_path(&shape, Some(&greycard_ai::SUBJECT), 0)
        .expect("a path with the original named");
    let rewrite_path = ai
        .cached_path(&shape, Some(&greycard_ai::SUBJECT_WEBGPU), 0)
        .expect("a path with the rewrite named");
    assert_ne!(original_path, rewrite_path);

    // A raster already made under the original's slot: what a
    // Subject want gets back when `step` named the original,
    // whether or not the file itself is in the store.
    let data = vec![128u8; RASTER_WIDTH * RASTER_WIDTH];
    write_raster(&original_path, RASTER_WIDTH, &data);
    let made = ai
        .raster(
            Base::stamped(1),
            &WorkingImage::new(4, 4),
            &Edit::default(),
            greycard_render::finish::Source::SCENE,
            0,
            (7, 0),
            &shape,
            Some(&greycard_ai::SUBJECT),
        )
        .expect("the cached raster comes back, no model load needed");
    assert!(
        made.provider.is_none(),
        "a cache hit names no provider: nothing was loaded to make it"
    );

    crate::testing::remove_dir_retry(&dir);
}

/// A Sky raster with nothing in it is the gate's answer, said on
/// the status line whenever it comes back, from the disk cache
/// too; a sky with something in it says nothing of the kind. The
/// cache's slot follows whether SAM is in the store, so a sky made
/// from the prior alone is made again once SAM arrives.
#[test]
fn an_empty_sky_says_no_sky_was_found_and_the_cache_follows_sam() {
    // Under the workspace's target, not the system's temp: the
    // raster is written at the raster's full size.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/test-scratch/greycard-ai-sky-cache-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    crate::testing::remove_dir_retry(&dir);
    let mut ai = Ai::new();
    let store = Store::at(dir.join("models"));
    ai.set_store_by_test(store.clone());
    ai.file = Some(PathBuf::from("DSCF0153.RAF"));
    ai.print = Print::test(1);
    let shape = Shape::Sky { picks: Vec::new() };
    let without_sam = ai.cached_path(&shape, None, 0).expect("a path");
    write_raster(
        &without_sam,
        RASTER_WIDTH,
        &vec![0u8; RASTER_WIDTH * RASTER_WIDTH],
    );
    let made = ai
        .raster(
            Base::stamped(1),
            &WorkingImage::new(4, 4),
            &Edit::default(),
            greycard_render::finish::Source::SCENE,
            0,
            (9, 0),
            &shape,
            None,
        )
        .expect("the cached raster");
    assert_eq!(made.note.as_deref(), Some("no sky found in DSCF0153.RAF"));
    // Asked again, from the memory cache: said again.
    let again = ai
        .raster(
            Base::stamped(1),
            &WorkingImage::new(4, 4),
            &Edit::default(),
            greycard_render::finish::Source::SCENE,
            0,
            (9, 0),
            &shape,
            None,
        )
        .expect("the kept raster");
    assert_eq!(again.note, made.note);
    let some = Raster::from_data(1.0, RASTER_WIDTH, vec![7u8; RASTER_WIDTH * RASTER_WIDTH]);
    assert_eq!(ai.empty_note(&shape, &some), None);
    // Empty Subject, Background, and People part mattes return a note. Object
    // does not.
    let none = Raster::from_data(1.0, 4, vec![0; 16]);
    let said = |shape: &Shape| ai.empty_note(shape, &none).unwrap_or_default();
    assert!(said(&Shape::Subject { fine: false }).starts_with("no subject found in "));
    assert!(said(&Shape::Background { fine: false }).starts_with("no background found in "));
    assert!(said(&Shape::of_kind("Part:teeth")).contains(" found in "));
    assert_eq!(ai.empty_note(&Shape::of_kind("Object"), &none), None);
    assert_eq!(ai.empty_note(&Shape::Subject { fine: false }, &some), None);

    // SAM arrives: another slot.
    for f in SAM.files {
        let path = store.path(&SAM, f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path)
            .unwrap()
            .set_len(f.bytes)
            .unwrap();
    }
    assert!(store.have(&SAM));
    assert_ne!(ai.cached_path(&shape, None, 0), Some(without_sam));
    crate::testing::remove_dir_retry(&dir);
}

/// One raster for one base, whoever asks: the viewport's raster is
/// the window's export's (the same in memory, though its picture is
/// another and its stamp the export's), and a run with no window
/// reads it from disk. A base of another print (the white balance
/// moved, the reduced develop's) reads none of it, and a panel given
/// a raster of the old base asks for it again.
#[test]
fn one_base_one_raster_and_another_base_none_of_it() {
    use crate::mask_base::{Size, print};
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/test-scratch/greycard-ai-base-print-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    crate::testing::remove_dir_retry(&dir);
    let store = Store::at(dir.join("models"));
    let file = dir.join("frame.RAF");
    let sky = Shape::Sky { picks: Vec::new() };
    let mut edit = Edit::default();
    edit.light.exposure = 0.5;
    let frame = (6000usize, 4000usize);
    let rows = raster_height(RASTER_WIDTH, 4000.0 / 6000.0);
    let full = print(Some(&file), &edit, 0, Size::Full);
    let fresh = || {
        let mut ai = Ai::new();
        ai.set_store_by_test(store.clone());
        ai.forget(Some(file.clone()));
        ai
    };
    let mut ai = fresh();
    assert_eq!(ai.base_print(&edit, 0, Size::Full), full);
    ai.print = full;
    let slot = ai
        .cached_path_at(&sky, None, 0, RASTER_WIDTH)
        .expect("a slot");
    write_raster(&slot, rows, &vec![9u8; RASTER_WIDTH * rows]);
    let kind = greycard_render::finish::Source::SCENE;
    let ask = |ai: &mut Ai, base: Base, picture: (usize, usize), edit: &Edit| {
        ai.raster_for(
            frame,
            base,
            &WorkingImage::new(picture.0, picture.1),
            edit,
            kind,
            0,
            (1, 0),
            &sky,
            None,
        )
    };
    let viewport = ask(
        &mut ai,
        Base {
            stamp: 5,
            print: full,
        },
        (6, 4),
        &edit,
    )
    .expect("the viewport's raster");
    assert!(viewport.raster.data().iter().all(|&v| v == 9));
    ai.given((1, 0), &sky, None, None, full);
    // The window's export: its own picture, the export's stamp, and
    // the edit's print, worked out from the edit alike.
    let export_print = ai.base_print(&edit, 0, Size::Full);
    let export = ask(
        &mut ai,
        Base {
            stamp: 1,
            print: export_print,
        },
        (12, 8),
        &edit,
    )
    .expect("the export's raster");
    assert!(Arc::ptr_eq(&export.raster, &viewport.raster));
    // No window: another process, the same disk.
    let mut alone = fresh();
    let headless = ask(
        &mut alone,
        Base {
            stamp: 1,
            print: full,
        },
        (12, 8),
        &edit,
    )
    .expect("the headless raster");
    assert!(headless.provider.is_none(), "read, not made");
    assert_eq!(headless.raster.data(), viewport.raster.data());

    // The white balance moved: another base, and none of the old.
    let mut warmer = edit.clone();
    warmer.white_balance = greycard_edit::WhiteBalance::Custom {
        temperature: 6500.0,
        tint: 0.0,
    };
    let moved = ai.base_print(&warmer, 0, Size::Full);
    assert_ne!(moved, full);
    let stale = ask(
        &mut ai,
        Base {
            stamp: 6,
            print: moved,
        },
        (6, 4),
        &warmer,
    );
    assert!(
        stale.is_err(),
        "made again with no model to make it, not read: {:?}",
        stale.map(|m| m.raster.data()[0])
    );
    assert!(
        ai.to_ask_again(None, full, 0, |_, _| true).is_empty(),
        "the same base: nothing to ask"
    );
    assert!(
        ai.to_ask_again(None, moved, 0, |_, _| true).is_empty(),
        "no fill moved"
    );
    assert!(ai.of_another_base(full, |_, _| true).is_empty());
    let again = ai.of_another_base(moved, |_, _| true);
    assert_eq!(
        again
            .iter()
            .map(|(k, s, _)| (*k, s.clone()))
            .collect::<Vec<_>>(),
        vec![((1, 0), sky.clone())],
        "a new base: asked for again"
    );
    // The reduced develop's base is a proxy's: it reads none of the
    // full develop's, before the decode or after.
    let reduced = print(Some(&file), &edit, 0, Size::Reduced);
    assert_ne!(reduced, full);
    assert!(!matches!(
        alone.raster_ready(&file, &sky, 0, Some(frame), reduced),
        Ready::Cached
    ));
    assert!(
        alone
            .cached_raster(&file, &sky, 0, (6000, 4000), reduced)
            .is_none()
    );
    assert!(matches!(
        alone.raster_ready(&file, &sky, 0, Some(frame), full),
        Ready::Cached
    ));
    // The reduced develop's raster in a slot beside the full one's:
    // each read back, neither removed by the other.
    alone.print = reduced;
    let proxy_slot = alone
        .cached_path_at(&sky, None, 0, RASTER_WIDTH)
        .expect("a slot");
    let stem = |p: &Path| {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        name.split_once('-').unwrap().0.to_string()
    };
    assert_ne!(stem(&proxy_slot), stem(&slot));
    write_raster(&proxy_slot, rows, &vec![3u8; RASTER_WIDTH * rows]);
    assert!(slot.is_file());
    let read = |ai: &mut Ai, print| {
        ai.cached_raster(&file, &sky, 0, (6000, 4000), print)
            .expect("read back")
            .data()[0]
    };
    assert_eq!(read(&mut alone, reduced), 3);
    assert_eq!(read(&mut alone, full), 9);
    assert_eq!(read(&mut alone, reduced), 3);

    // A slot keeps the newest three bases' rasters, and lets go of
    // its raster from before rasters were kept by their base.
    let unprinted = slot.with_file_name(format!("{}.png", stem(&slot)));
    std::fs::write(&unprinted, b"made before prints").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&slot)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000))
        .unwrap();
    let newer: Vec<PathBuf> = [moved, Print::test(7), Print::test(8)]
        .into_iter()
        .map(|print| {
            ai.print = print;
            let p = ai
                .cached_path_at(&sky, None, 0, RASTER_WIDTH)
                .expect("a slot");
            assert_eq!(stem(&p), stem(&slot));
            write_raster(&p, rows, &vec![4u8; RASTER_WIDTH * rows]);
            assert!(!unprinted.exists(), "the raster from before prints goes");
            p
        })
        .collect();
    assert!(!slot.exists(), "the oldest of four goes");
    assert!(newer.iter().all(|p| p.is_file()));
    assert!(proxy_slot.is_file(), "another slot's is not touched");
    crate::testing::remove_dir_retry(&dir);
}

/// A Sky on a frame past the raster rule (`brush::raster_width`) is
/// kept in a slot of its own, the wide raster's; a Sky on a frame
/// under it, and every other shape on any frame, keeps the slot it
/// had, so its raster is read as it was. A frame the rule moved
/// finds its old narrow raster ready before the decode (its size
/// is not known yet) and not readable after it, so its masks are
/// made again; the reduced develop reads the wide one back, and so
/// does the open frame's.
#[test]
fn a_wide_frames_sky_is_kept_in_a_slot_of_its_own() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/test-scratch/greycard-ai-wide-sky-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    crate::testing::remove_dir_retry(&dir);
    let mut ai = Ai::new();
    ai.set_store_by_test(Store::at(dir.join("models")));
    let file = PathBuf::from("frame.RAF");
    ai.file = Some(file.clone());
    ai.print = Print::test(1);
    let sky = Shape::Sky { picks: Vec::new() };
    let slot = |ai: &Ai, shape: &Shape, frame: (usize, usize)| {
        ai.cached_path_at(shape, None, 0, raster_width(shape, frame))
            .expect("a slot")
    };
    let narrow = ai.cached_path(&sky, None, 0).expect("a slot");
    // Under the rule: 24 MP either way, 45 MP upright.
    for frame in [(6000, 4000), (4000, 6000), (5464, 8192)] {
        assert_eq!(slot(&ai, &sky, frame), narrow, "{frame:?}");
    }
    // Past it: 45 MP and 100 MP.
    let wide = slot(&ai, &sky, (8736, 11648));
    assert_ne!(wide, narrow);
    assert_eq!(slot(&ai, &sky, (8192, 5464)), wide);
    // Every other shape keeps its slot on the largest frame.
    for shape in [
        Shape::Landscape {
            group: greycard_edit::mask::LandscapeGroup::Foliage,
        },
        Shape::Landscape {
            group: greycard_edit::mask::LandscapeGroup::Water,
        },
        Shape::Subject { fine: false },
    ] {
        assert_eq!(
            slot(&ai, &shape, (11648, 8736)),
            ai.cached_path(&shape, None, 0).expect("a slot"),
            "{shape:?}"
        );
    }

    // A 100 MP frame upright, 3 by 4: its old narrow raster.
    let full = (8736u32, 11648u32);
    assert_eq!(raster_height(RASTER_WIDTH, 4.0 / 3.0), 2731);
    write_raster(&narrow, 2731, &vec![9u8; RASTER_WIDTH * 2731]);
    let sized = Some((full.0 as usize, full.1 as usize));
    // Its size known before the decode: not ready, so its masks are
    // made before a develop is spent on it. Not known: either slot.
    assert!(!matches!(
        ai.raster_ready(&file, &sky, 0, sized, Print::test(1)),
        Ready::Cached
    ));
    assert!(matches!(
        ai.raster_ready(&file, &sky, 0, None, Print::test(1)),
        Ready::Cached
    ));
    assert!(matches!(
        ai.raster_ready(&file, &sky, 0, Some((3000, 4000)), Print::test(1)),
        Ready::Cached
    ));
    assert!(
        ai.cached_raster(&file, &sky, 0, full, Print::test(1))
            .is_none()
    );
    // A frame of that aspect under the rule still reads it.
    let small = ai
        .cached_raster(&file, &sky, 0, (3000, 4000), Print::test(1))
        .expect("the narrow raster");
    assert_eq!((small.width, small.height), (RASTER_WIDTH, 2731));

    // The wide one made: ready, read back at its width.
    std::fs::remove_file(&narrow).unwrap();
    assert!(!matches!(
        ai.raster_ready(&file, &sky, 0, None, Print::test(1)),
        Ready::Cached
    ));
    write_raster(&wide, 5461, &vec![7u8; WIDE_RASTER_WIDTH * 5461]);
    assert!(matches!(
        ai.raster_ready(&file, &sky, 0, sized, Print::test(1)),
        Ready::Cached
    ));
    assert!(matches!(
        ai.raster_ready(&file, &sky, 0, None, Print::test(1)),
        Ready::Cached
    ));
    let read = ai
        .cached_raster(&file, &sky, 0, full, Print::test(1))
        .expect("the wide raster");
    assert_eq!((read.width, read.height), (WIDE_RASTER_WIDTH, 5461));
    assert!(read.data().iter().all(|&v| v == 7));
    // The open frame's raster, from a picture of the frame's shape.
    let made = ai
        .raster_for(
            (full.0 as usize, full.1 as usize),
            Base::stamped(1),
            &WorkingImage::new(3, 4),
            &Edit::default(),
            greycard_render::finish::Source::SCENE,
            0,
            (3, 0),
            &sky,
            None,
        )
        .expect("the cached wide raster");
    assert_eq!(made.raster.width, WIDE_RASTER_WIDTH);
    assert!(made.provider.is_none());
    crate::testing::remove_dir_retry(&dir);
}

/// The index's masks are made on the reduced develop's binned
/// picture, whose height the binning rounds; the raster takes its
/// rows from the frame, so the one the index writes is the one the
/// reduced develop and the open frame read back, exactly. An X-Trans
/// frame of 6240 by 4160 binned by three is 2080 by 1386: its
/// picture's aspect gives 2729 rows at 4096, the frame's 2731; one of
/// 7728 by 5152 is 2576 by 1717, 2730 rows against 2731.
#[test]
fn a_binned_pictures_raster_has_the_frames_rows() {
    for (frame, picture, rows) in [
        ((6240usize, 4160usize), (2080usize, 1386usize), 2731usize),
        ((7728, 5152), (2576, 1717), 2731),
    ] {
        let off = raster_height(WIDE_RASTER_WIDTH, picture.1 as f32 / picture.0 as f32);
        assert_ne!(
            off, rows,
            "{frame:?}: the picture's rows are not the frame's"
        );
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../target/test-scratch/greycard-ai-binned-sky-{}-{:?}-{}",
            std::process::id(),
            std::thread::current().id(),
            frame.0
        ));
        crate::testing::remove_dir_retry(&dir);
        let mut ai = Ai::new();
        ai.set_store_by_test(Store::at(dir.join("models")));
        let file = PathBuf::from("frame.RAF");
        ai.file = Some(file.clone());
        ai.print = Print::test(1);
        let sky = Shape::Sky { picks: Vec::new() };
        assert_eq!(raster_width(&sky, frame), WIDE_RASTER_WIDTH);
        let slot = ai
            .cached_path_at(&sky, None, 0, WIDE_RASTER_WIDTH)
            .expect("a slot");
        write_raster(&slot, rows, &vec![5u8; WIDE_RASTER_WIDTH * rows]);
        // The index's ask, on the binned picture: the frame's rows,
        // read from the slot exactly, nothing made.
        let made = ai
            .raster_for(
                frame,
                Base::stamped(1),
                &WorkingImage::new(picture.0, picture.1),
                &Edit::default(),
                greycard_render::finish::Source::SCENE,
                0,
                (4, 0),
                &sky,
                None,
            )
            .expect("the cached raster, read on the binned picture");
        assert!(made.provider.is_none(), "{frame:?}: read, not made");
        assert_eq!(
            (made.raster.width, made.raster.height),
            (WIDE_RASTER_WIDTH, rows)
        );
        assert_eq!(made.raster.aspect, frame.1 as f32 / frame.0 as f32);
        // The reduced develop's read, by the frame's size.
        let read = ai
            .cached_raster(
                &file,
                &sky,
                0,
                (frame.0 as u32, frame.1 as u32),
                Print::test(1),
            )
            .expect("the reduced develop reads it");
        assert_eq!(read.height, rows);
        crate::testing::remove_dir_retry(&dir);
    }
}

/// A Sky's wide matte is not kept as Foliage's cut: only a sky
/// with no picks at a size Foliage asks for is, so the wide one
/// holds no floats for nothing and does not put out a narrow cut
/// already kept.
#[test]
fn a_wide_sky_is_not_kept_as_foliages_cut() {
    let frame = (8736, 11648);
    let foliage = Shape::Landscape {
        group: greycard_edit::mask::LandscapeGroup::Foliage,
    };
    let sky = Shape::Sky { picks: Vec::new() };
    let size = |shape: &Shape| {
        let w = raster_width(shape, frame);
        (w, raster_height(w, frame.1 as f32 / frame.0 as f32))
    };
    assert!(is_foliages_cut(false, size(&foliage)));
    assert!(!is_foliages_cut(false, size(&sky)));
    assert!(!is_foliages_cut(true, size(&foliage)));
}

/// A rectangle's rendering is the preview's rendering of the same
/// pixels: on a picture under the preview's size, where the
/// preview is the picture at its own pixels, the two agree byte
/// for byte; a rectangle past the edge is held to the picture.
#[test]
fn a_region_is_the_previews_rendering_of_its_pixels() {
    let (w, h) = (64usize, 48usize);
    let mut image = WorkingImage::new(w, h);
    for (i, v) in image.data.iter_mut().enumerate() {
        *v = ((i * 37) % 101) as f32 / 120.0;
    }
    let mut edit = Edit::default();
    edit.light.exposure = 0.4;
    let kind = greycard_render::finish::Source::SCENE;
    let whole = preview(&image, &edit, kind);
    assert_eq!((whole.width, whole.height), (w, h));
    let rect = sam3::Rect {
        x0: 10,
        y0: 5,
        x1: 30,
        y1: 21,
    };
    let part = region(&image, &edit, kind, rect);
    assert_eq!((part.width, part.height), (20, 16));
    for y in 0..16 {
        for x in 0..20 {
            let a = &part.data[(y * 20 + x) * 3..][..3];
            let b = &whole.data[((y + 5) * w + x + 10) * 3..][..3];
            assert_eq!(a, b, "({x}, {y})");
        }
    }
    let past = region(
        &image,
        &edit,
        kind,
        sam3::Rect {
            x0: 50,
            y0: 40,
            x1: 90,
            y1: 90,
        },
    );
    assert_eq!((past.width, past.height), (14, 8));
}

/// The models' preview of a frame that carries its own render is
/// finished under the file's own curve where the edit asks for that
/// render, as the window finishes it, and under the display curve where
/// it does not.
#[test]
fn the_models_see_a_frames_own_render_as_the_window_does() {
    let mut image = WorkingImage::new(64, 48);
    for (i, v) in image.data.iter_mut().enumerate() {
        *v = ((i * 37) % 101) as f32 / 400.0;
    }
    let kind = greycard_render::finish::Source::SCENE;
    let curve = Arc::new(
        greycard_core::tone_curve::ToneCurve::new(&[[0.0, 0.0], [0.3, 0.7], [1.0, 1.0]]).unwrap(),
    );
    let own = Edit {
        own_render: Some(true),
        ..Edit::default()
    };
    let mut ai = Ai::new();
    ai.forget(Some(PathBuf::from("IMG_0001.DNG")));
    let mut seen = |edit: &Edit, curve: Option<Arc<greycard_core::tone_curve::ToneCurve>>| {
        ai.frame_curve(curve);
        ai.preview_of(1, &image, edit, kind);
        let data = ai.preview.as_ref().unwrap().1.data.clone();
        // The next is made afresh whatever its edit: the preview is
        // kept by its develop's stamp, which a test does not move.
        ai.preview = None;
        data
    };
    let display = preview(&image, &own, kind).data;
    let under_own = seen(&own, Some(curve.clone()));
    assert_ne!(under_own, display, "the file's curve");
    assert_eq!(seen(&own, None), display, "no curve");
    assert_eq!(seen(&own, Some(curve.clone())), under_own);
    // Its own render off, the frame is finished under the display curve.
    let mut off = own.clone();
    off.own_render = Some(false);
    assert_eq!(
        seen(&off, Some(curve.clone())),
        preview(&image, &off, kind).data
    );
    // Another curve under one develop's stamp makes the preview again.
    ai.frame_curve(Some(curve));
    ai.preview_of(1, &image, &own, kind);
    assert_eq!(ai.preview.as_ref().unwrap().1.data, under_own);
    ai.frame_curve(None);
    ai.preview_of(1, &image, &own, kind);
    assert_eq!(ai.preview.as_ref().unwrap().1.data, display);
}

/// An answer is kept for a film's light whatever came of it: a Part
/// whose person is not on the picture is given to the panel empty, and
/// the film reads that raster, not a shape no model has made, which
/// would hold its mask back.
#[test]
fn a_film_reads_the_empty_raster_of_a_person_not_settled() {
    let shape = Shape::Part {
        phrase: "person".into(),
        route: greycard_edit::mask::Route::Whole,
        person: None,
    };
    let base = Base::stamped(1);
    let made = Made {
        raster: Arc::new(Raster::new(0.75)),
        provider: None,
        seconds: 0.0,
        note: None,
        part: Some(Unresolved::Nobody),
    };
    let mut ai = Ai::for_test(
        Store::at(std::env::temp_dir().join("no-models")),
        Vec::new(),
    );
    let read = |ai: &mut Ai| ai.film_raster((40, 30), base, None, 0, (1, 0), &shape).0;
    assert!(read(&mut ai).is_none());
    ai.answered((1, 0), 0, &shape, None, None, base.print, &made);
    assert!(read(&mut ai).is_some_and(|r| Arc::ptr_eq(&r, &made.raster)));
}
