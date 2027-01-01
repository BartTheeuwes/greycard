use super::*;
use crate::ai::test_support::{GIB, remove_patch, store_with};

/// A fill whose model is to run is asked first whether to run now:
/// told not, it is left for later with nothing made or kept, and
/// asked again it is made and kept; a kept one is never asked.
#[test]
fn a_fill_told_not_now_is_left_for_later() {
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
    ai.fill_by_test = Some(0.25);
    let image = WorkingImage::new(200, 100);
    let patch = Patch {
        id: 3,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.5]],
        radius: 0.05,
        ..Default::default()
    };
    let region = patch.region(image.width, image.height).unwrap();
    let mut asked = 0;
    let later = ai.fill_or_run(
        &patch,
        &region,
        &image,
        |_| {
            asked += 1;
            false
        },
        &mut |_, _| {},
    );
    assert!(matches!(later, Err(NoFill::Later)));
    assert!(!ai.fill_kept(&patch, &region, &image));
    let retouch = Retouch {
        enabled: true,
        patches: vec![patch.clone()],
    };
    assert_eq!(ai.fills_unmade_ids(&retouch, &image), [3]);
    let (made, engine) = ai
        .fill_or_run(
            &patch,
            &region,
            &image,
            |_| {
                asked += 1;
                true
            },
            &mut |_, _| {},
        )
        .expect("made");
    assert_eq!(engine, Engine::Lama);
    assert!(made.iter().all(|v| f32::from(*v) == 0.25));
    assert!(ai.fill_kept(&patch, &region, &image));
    assert!(ai.fills_unmade_ids(&retouch, &image).is_empty());
    ai.fill_or_run(&patch, &region, &image, |_| panic!("kept"), &mut |_, _| {})
        .expect("kept");
    assert_eq!(asked, 2);
    // The queue's hold is a flag until the remove is loaded, and
    // let go with nothing to let go of.
    ai.fills_queued(true);
    assert!(ai.fills_queued);
    ai.release_fills();
    assert!(!ai.fills_queued);
}

/// A test's Ai on a card with `free` free, its masks' release
/// letting go of `freed` and counting its calls, and its CPU runs
/// counted.
fn mask_on_card(
    free: u64,
    freed: Vec<(&'static str, u64)>,
) -> (
    Ai,
    Arc<std::sync::atomic::AtomicUsize>,
    Arc<std::sync::atomic::AtomicUsize>,
) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.free_memory_by_test = Some(free);
    ai.set_cpu_fallback(true);
    let (released, told) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let r = released.clone();
    let mut left = Some(freed);
    ai.set_card_release(Some(Box::new(move || {
        r.fetch_add(1, Ordering::Relaxed);
        left.take().unwrap_or_default()
    })));
    let t = told.clone();
    ai.set_on_cpu(Some(Box::new(move || {
        t.fetch_add(1, Ordering::Relaxed);
    })));
    (ai, released, told)
}

/// A learned mask on a card short of it after the give-back, with
/// nothing of the engine's to let go, runs on the CPU: never
/// refused, the worker told before the run and after it, and the
/// models loaded on the CPU alone. Asked again in the next job with
/// the memory back, or not known, it is the card's; on a machine
/// without WebGPU the card is not asked.
#[test]
fn a_mask_the_card_is_short_of_runs_on_the_cpu() {
    use std::sync::atomic::Ordering;
    let (mut ai, released, told) = mask_on_card(1 << 30, Vec::new());
    ai.mask_room(MaskModel::People).expect("not refused");
    assert!(ai.masks_on_cpu());
    assert_eq!(ai.mask_providers(), [Provider::Cpu]);
    assert_eq!(released.load(Ordering::Relaxed), 1, "the engine asked");
    assert_eq!(told.load(Ordering::Relaxed), 1, "said before the run");
    assert!(ai.take_short().is_none(), "not a refusal");
    assert!(ai.take_mask_short(), "the worker gives the card back after");
    // The same job asks no more.
    ai.mask_room(MaskModel::People).expect("not refused");
    assert_eq!(told.load(Ordering::Relaxed), 1);
    assert_eq!(released.load(Ordering::Relaxed), 1);
    ai.clear_shorts();
    ai.free_memory_by_test = Some(8 << 30);
    ai.mask_room(MaskModel::People).expect("not refused");
    assert!(!ai.masks_on_cpu());
    assert_eq!(ai.mask_providers(), [Provider::WebGpu, Provider::Cpu]);
    ai.free_memory_by_test = None;
    ai.fill_by_test = Some(0.5);
    ai.mask_room(MaskModel::People).expect("not refused");
    assert!(!ai.masks_on_cpu());
    let mut cpu = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
    cpu.free_memory_by_test = Some(1 << 30);
    cpu.mask_room(MaskModel::People).expect("not refused");
    assert!(!cpu.masks_on_cpu() && !cpu.take_mask_short());
}

/// A card short of a learned mask until the engine lets go of its
/// working sets runs the mask on it, and the log names what went
/// and the free memory before and after; one short still after it
/// runs the mask on the CPU and says so. A card with the room from
/// the start lets nothing go.
#[test]
fn the_engine_lets_go_for_a_mask_before_the_cpu_is_asked() {
    use std::sync::atomic::Ordering;
    const GIB: u64 = 1 << 30;
    let need = mask_needs(MaskModel::People);
    let sets = vec![
        ("the sharpen's working set", GIB / 2),
        ("the local contrast's working set", GIB),
    ];
    // Short by a half, a gigabyte and a half let go: the card's.
    let (mut ai, released, told) = mask_on_card(need - GIB / 2, sets.clone());
    ai.mask_room(MaskModel::People).expect("not refused");
    assert!(!ai.masks_on_cpu());
    assert_eq!(released.load(Ordering::Relaxed), 1);
    assert_eq!(told.load(Ordering::Relaxed), 0);
    assert_eq!(ai.free_memory_by_test, Some(need + GIB));
    assert!(!ai.take_mask_short() && ai.take_short().is_none());
    // Short by two, a gigabyte and a half let go: the CPU's.
    let (mut ai, released, told) = mask_on_card(need - 2 * GIB, sets.clone());
    ai.mask_room(MaskModel::People).expect("not refused");
    assert!(ai.masks_on_cpu());
    assert_eq!(released.load(Ordering::Relaxed), 1);
    assert_eq!(told.load(Ordering::Relaxed), 1);
    assert!(ai.take_mask_short());
    // The room from the start: nothing let go.
    let (mut ai, released, told) = mask_on_card(need, sets.clone());
    ai.mask_room(MaskModel::People).expect("not refused");
    assert!(!ai.masks_on_cpu());
    assert_eq!(released.load(Ordering::Relaxed), 0);
    assert_eq!(told.load(Ordering::Relaxed), 0);
    // What the log says of each.
    let why = short_of("the card", need - GIB / 2, need, "a learned mask", None).unwrap();
    assert_eq!(
        second_ask_said(&why, &sets, Some(GIB), Some(5 * GIB / 2), true),
        "a learned mask: begun on the card once the engine let go of the sharpen's \
         working set (0.5 GiB) and the local contrast's working set (1.0 GiB), \
         1.0 GiB free before and 2.5 after"
    );
    let said = second_ask_said(&why, &sets, Some(GIB / 2), Some(2 * GIB), false);
    assert!(said.starts_with(&why), "{said}");
    assert!(
        said.ends_with(
            "the engine let go of the sharpen's working set (0.5 GiB) and the local \
             contrast's working set (1.0 GiB), 0.5 GiB free before and 2.0 after, \
             short still: the mask runs on the CPU"
        ),
        "{said}"
    );
    assert!(
        second_ask_said(&why, &[], Some(GIB), Some(GIB), false)
            .ends_with("nothing of the engine's to let go: the mask runs on the CPU")
    );
    assert_eq!(
        freed_words(&[("a", 0), ("b", GIB), ("c", 3 * GIB)]),
        "a (0.0 GiB), b (1.0 GiB), and c (3.0 GiB)"
    );
}

/// What records which sessions were loaded on the CPU for the
/// card's memory goes wherever those sessions go, so a session
/// loaded on the card after is never taken for one of them.
#[test]
fn a_dropped_cpu_session_clears_the_cpu_choice() {
    let all = CpuChosen {
        sam: true,
        sam3: true,
        subject: true,
        sky: true,
        lama: true,
    };
    let lama = CpuChosen {
        lama: true,
        ..CpuChosen::default()
    };
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.cpu_chosen = all;
    ai.drop_sessions();
    assert_eq!(ai.cpu_chosen, CpuChosen::default());
    ai.cpu_chosen = all;
    ai.free_memory_by_test = Some(8 << 30);
    assert!(!give_back_card(&mut [&mut ai], true), "nothing held");
    ai.drop_sessions();
    assert_eq!(ai.cpu_chosen, CpuChosen::default(), "given back");
    ai.cpu_chosen = all;
    ai.release_parts();
    assert!(!ai.cpu_chosen.sam3 && ai.cpu_chosen.sam);
    ai.forget_subject();
    assert!(!ai.cpu_chosen.subject);
    // With the room again the choice is spent, nothing held to drop.
    // LaMa's is its own to spend.
    ai.mask_room(MaskModel::People).expect("the room");
    assert_eq!(ai.cpu_chosen, lama);
}

/// A store with LaMa's file at its size, nothing in it.
fn lama_store(dir: &std::path::Path) -> Store {
    store_with(dir, &greycard_ai::FILL)
}

/// A Fill of its own on `ai`, `radius` of the picture's width across,
/// made by LaMa with nothing said short; and what each load on the way
/// was given.
fn lama_fill(ai: &mut Ai, id: u64, radius: f32) -> Vec<Vec<Provider>> {
    let image = WorkingImage::new(2000, 1400);
    let patch = Patch {
        remove: false,
        radius,
        ..remove_patch(id)
    };
    let region = patch.region(image.width, image.height).unwrap();
    let (_, engine) = ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(engine, Engine::Lama);
    assert!(ai.take_short().is_none() && !ai.take_fill_short());
    assert!(!ai.short_failed() && !ai.hit_short() && !ai.take_mask_short());
    greycard_ai::fill::take_loads_by_test()
}

/// Radii of a Fill whose tile is under the warm-up's, and one past it.
const SPOT: f32 = 0.01;
const PATCH: f32 = 0.1;

/// LaMa is loaded where the card has the room for one fill: on the card
/// with it, or where the card does not say, or without WebGPU where it
/// would be; on the CPU once short with what the engine can let go gone.
/// There it stays, nothing more let go or loaded, across a round's
/// give-back and a small mask's room, until the card has the room.
#[test]
fn lama_is_loaded_on_the_cpu_where_the_card_is_short_of_it() {
    use std::sync::atomic::Ordering;
    let dir = crate::testing::scratch_dir("lama-load");
    let both = || vec![Provider::WebGpu, Provider::Cpu];
    let cpu = || vec![Provider::Cpu];
    let need = lama_needs(None, 0);
    greycard_ai::fill::load_by_test();
    let on = |free, freed| {
        let (mut ai, released, told) = mask_on_card(free, freed);
        ai.store = Some(lama_store(&dir));
        (ai, released, told)
    };

    let (mut ai, released, _) = on(need, vec![("a", GIB)]);
    assert_eq!(lama_fill(&mut ai, 1, SPOT), [both()], "to the byte");
    assert_eq!(released.load(Ordering::Relaxed), 0);

    let (mut ai, released, _) = on(need - GIB, vec![("a", GIB)]);
    assert_eq!(lama_fill(&mut ai, 1, SPOT), [both()], "the engine's went");
    assert_eq!(released.load(Ordering::Relaxed), 1);

    let (mut ai, released, told) = on(need - 1, Vec::new());
    assert_eq!(lama_fill(&mut ai, 1, SPOT), [cpu()], "short by a byte");
    assert_eq!(released.load(Ordering::Relaxed), 1);
    assert_eq!(told.load(Ordering::Relaxed), 0, "no mask's word said");
    assert!(
        !give_back_card(&mut [&mut ai], false),
        "nothing of the card's"
    );
    assert!(lama_fill(&mut ai, 2, PATCH).is_empty(), "held across it");
    ai.mask_room(MaskModel::Sky).expect("room for a small mask");
    assert!(!ai.masks_on_cpu());
    assert!(lama_fill(&mut ai, 3, SPOT).is_empty(), "and across a mask");
    assert_eq!(released.load(Ordering::Relaxed), 1, "asked for once");
    ai.free_memory_by_test = Some(need);
    assert_eq!(lama_fill(&mut ai, 4, SPOT), [both()], "the card's again");

    // An export's does not wait, and has the engine's sets kept.
    let (mut ai, released, _) = on(1, vec![("a", 8 * GIB)]);
    ai.set_patience(Some(Patience::of(PATIENT_TRIES)));
    let waits = waits_by_test();
    assert_eq!(lama_fill(&mut ai, 1, SPOT), [cpu()]);
    assert!(ai.patience.is_some());
    assert_eq!(waits_by_test(), waits);
    assert_eq!(released.load(Ordering::Relaxed), 0);

    // Not known, the card is not judged; nor asked where there is none.
    let (mut ai, ..) = on(1, Vec::new());
    crate::ai::card::set_free_by_test(Some(vec![None]));
    ai.free_memory_by_test = None;
    assert_eq!(lama_fill(&mut ai, 1, SPOT), [both()]);
    crate::ai::card::set_free_by_test(None);
    let (mut ai, ..) = on(1, Vec::new());
    ai.providers = cpu();
    assert_eq!(lama_fill(&mut ai, 1, SPOT), [cpu()]);
    assert!(!ai.cpu_chosen.lama);
}

/// A session held on the card asks for what the next fill adds: little
/// where its tile is no larger than the last, more where it is. Short of
/// that, the session goes, and LaMa is loaded again where a fill from
/// nothing has the room.
#[test]
fn lama_held_on_the_card_asks_for_what_a_fill_adds() {
    let dir = crate::testing::scratch_dir("lama-held");
    let both = || vec![Provider::WebGpu, Provider::Cpu];
    let (again, grows) = (lama_needs(Some(1), 1), lama_needs(Some(1), 2));
    assert!(again < grows && grows < lama_needs(None, 2));
    greycard_ai::fill::load_by_test();
    let held = || {
        let (mut ai, ..) = mask_on_card(8 * GIB, Vec::new());
        ai.store = Some(lama_store(&dir));
        assert_eq!(lama_fill(&mut ai, 1, SPOT), [both()]);
        ai
    };

    let mut ai = held();
    ai.free_memory_by_test = Some(again);
    assert!(lama_fill(&mut ai, 2, SPOT).is_empty(), "no larger: kept");
    ai.free_memory_by_test = Some(grows);
    assert!(lama_fill(&mut ai, 3, PATCH).is_empty(), "larger: kept");
    ai.free_memory_by_test = Some(again);
    assert!(lama_fill(&mut ai, 4, PATCH).is_empty(), "as large: kept");
    ai.free_memory_by_test = Some(again - 1);
    assert_eq!(lama_fill(&mut ai, 5, PATCH), [vec![Provider::Cpu]]);
    assert!(ai.cpu_chosen.lama);

    // What the session held gives a fill from nothing its room.
    let mut ai = held();
    ai.free_memory_by_test = Some(grows - 1);
    ai.freed_by_test = GIB;
    assert_eq!(lama_fill(&mut ai, 2, PATCH), [both()], "loaded again");
    assert!(!ai.cpu_chosen.lama);
}

/// A learned mask that may not fall to the CPU (a frame's masks made
/// in the background, a person looked for on another frame, a save)
/// is refused on a short card as before, and nothing is let go.
#[test]
fn a_mask_that_may_not_fall_to_the_cpu_is_refused() {
    use std::sync::atomic::Ordering;
    let (mut ai, released, told) = mask_on_card(1 << 30, vec![("a", 1 << 30)]);
    ai.set_cpu_fallback(false);
    let why = ai.mask_room(MaskModel::People).expect_err("refused");
    assert!(why.contains("a learned mask"), "{why}");
    assert!(!ai.masks_on_cpu());
    assert_eq!(released.load(Ordering::Relaxed), 0);
    assert_eq!(told.load(Ordering::Relaxed), 0);
    assert!(ai.take_mask_short() && ai.take_short().is_some());
    // Turned off, a CPU choice made under it goes.
    ai.set_cpu_fallback(true);
    ai.mask_room(MaskModel::People).expect("on the CPU");
    assert!(ai.masks_on_cpu());
    ai.set_cpu_fallback(false);
    assert!(!ai.masks_on_cpu());
    assert_eq!(ai.mask_providers(), [Provider::WebGpu, Provider::Cpu]);
}

/// An export's frame short of a mask: refused on the first pass
/// after its tries, the short met; tried again once the card is
/// given back, it runs on the CPU, the short still met so the set's
/// later frames ask once, and those go to the CPU after one try. A
/// canceled export runs no mask on the CPU.
#[test]
fn an_export_falls_to_the_cpu_only_when_tried_again() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let asked = Arc::new(AtomicUsize::new(0));
    let patience = |tries: u32, canceled: bool| {
        let asked = asked.clone();
        Patience {
            tries,
            wait: std::time::Duration::ZERO,
            canceled: Arc::new(move || {
                asked.fetch_add(1, Ordering::Relaxed);
                canceled
            }),
        }
    };
    let (mut ai, _, told) = mask_on_card(1 << 30, Vec::new());
    // The first pass: three asks, refused.
    ai.set_patience(Some(patience(PATIENT_TRIES, false)));
    ai.set_cpu_fallback(false);
    assert!(ai.mask_room(MaskModel::People).is_err());
    assert!(ai.hit_short(), "the short is met");
    assert_eq!(asked.swap(0, Ordering::Relaxed), 2, "waited its tries");
    // Given back and tried again: the CPU.
    ai.retry_patiently();
    ai.set_cpu_fallback(true);
    ai.mask_room(MaskModel::People).expect("on the CPU");
    assert!(ai.masks_on_cpu());
    assert!(ai.hit_short(), "a patient walk keeps it met");
    assert!(ai.take_short().is_none(), "the frame does not fail on it");
    assert!(ai.take_mask_short(), "the worker gives back after");
    assert_eq!(told.load(Ordering::Relaxed), 1);
    // The set's next frame, at one try: the CPU without waiting.
    asked.store(0, Ordering::Relaxed);
    ai.set_patience(Some(patience(1, false)));
    ai.mask_room(MaskModel::People).expect("on the CPU");
    assert!(ai.masks_on_cpu());
    assert_eq!(
        asked.load(Ordering::Relaxed),
        1,
        "no wait, the cancel looked at"
    );
    // A canceled export runs nothing on the CPU.
    let (mut ai, released, told) = mask_on_card(1 << 30, vec![("a", 1 << 30)]);
    ai.set_patience(Some(patience(PATIENT_TRIES, true)));
    assert!(ai.mask_room(MaskModel::People).is_err());
    assert!(!ai.masks_on_cpu());
    assert_eq!(released.load(Ordering::Relaxed), 0);
    assert_eq!(told.load(Ordering::Relaxed), 0);
}

/// A remove's fill the card has not the memory for is refused
/// plainly at its run, before anything loads. It is not remembered
/// as failed: with the memory back it is counted and made. Where
/// the free memory is not known it is made as before.
#[test]
fn a_fill_the_card_cannot_hold_is_refused_and_asked_again() {
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.fill_by_test = Some(0.25);
    let image = WorkingImage::new(200, 100);
    let patch = Patch {
        id: 4,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.5]],
        radius: 0.05,
        remove: true,
        ..Default::default()
    };
    let region = patch.region(image.width, image.height).unwrap();
    let retouch = Retouch {
        enabled: true,
        patches: vec![patch.clone()],
    };
    ai.free_memory_by_test = Some(1 << 30);
    // Counted ahead whatever the card has: its run asks.
    assert_eq!(ai.fills_unmade_ids(&retouch, &image), [4]);
    assert!(ai.could_fill_more(&retouch, &image));
    match ai.fill_or_run(&patch, &region, &image, |_| true, &mut |_, _| {}) {
        Err(NoFill::Failed(why)) => {
            assert!(why.starts_with("the card has 1.0 GiB free"), "{why}");
            assert!(why.contains("a removal at 512"), "{why}");
        }
        other => panic!("{:?}", other.map(|(_, e)| e)),
    }
    assert!(ai.failed_before(&patch, &region, &image).is_none());
    assert!(!ai.fill_kept(&patch, &region, &image));
    // Another process lets the memory go.
    ai.free_memory_by_test = Some(16 << 30);
    assert_eq!(ai.fills_unmade_ids(&retouch, &image), [4]);
    let (made, _) = ai.fill(&patch, &region, &image).expect("made");
    assert!(made.iter().all(|v| f32::from(*v) == 0.25));
    // Not known: made as before.
    let mut other = patch.clone();
    other.id = 5;
    ai.free_memory_by_test = None;
    let region = other.region(image.width, image.height).unwrap();
    ai.fill(&other, &region, &image).expect("made");
    // With the UNet held already, only the rest of the peak is
    // asked: 3 GiB is short of a cold removal at 512, not of a held one.
    let mut held = patch.clone();
    held.id = 6;
    let region = held.region(image.width, image.height).unwrap();
    ai.free_memory_by_test = Some(3 << 30);
    ai.unet_held_by_test = Some(false);
    assert!(matches!(
        ai.fill(&held, &region, &image),
        Err(NoFill::Failed(_))
    ));
    assert!(ai.take_short().is_some());
    // Refused, the patch is not asked again until something changes.
    assert!(ai.fills_unmade_ids(&retouch_of(&held), &image).is_empty());
    held.id = 8;
    ai.unet_held_by_test = Some(true);
    ai.fill(&held, &region, &image).expect("made");
    assert!(ai.take_short().is_none());
    // A patch not marked for the remove, LaMa's, is not held to it.
    let mut lama = patch.clone();
    lama.id = 7;
    lama.remove = false;
    ai.free_memory_by_test = Some(1 << 30);
    let region = lama.region(image.width, image.height).unwrap();
    ai.fill(&lama, &region, &image).expect("made");
    // Nor is a remove's patch where WebGPU is not offered.
    let mut cpu = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
    cpu.fill_by_test = Some(0.25);
    cpu.free_memory_by_test = Some(1 << 30);
    let region = patch.region(image.width, image.height).unwrap();
    cpu.fill(&patch, &region, &image).expect("made");
}

/// A test's Ai whose sessions hold `held` of a card with `free`
/// free, its fills made with no model.
fn on_card(free: u64, held: u64) -> Ai {
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.fill_by_test = Some(0.25);
    ai.free_memory_by_test = Some(free);
    ai.freed_by_test = held;
    ai
}

fn retouch_of(patch: &Patch) -> Retouch {
    Retouch {
        enabled: true,
        patches: vec![patch.clone()],
    }
}

/// The card is given back once a fill's model has run in any of the
/// worker's models while the card is short of the floor, and not
/// again until another runs; a fill kept runs nothing and gives
/// nothing back; nor is it where the card's free memory is not
/// known, as on unified memory.
#[test]
fn the_card_is_given_back_after_a_fill_ran() {
    let mut ai = on_card(3 * GIB, 6 * GIB);
    let mut other = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
    assert!(ai.holds_sessions());
    assert!(!give_back_card(&mut [&mut ai, &mut other], false));
    let image = WorkingImage::new(200, 100);
    // LaMa's: a removal would give the card back before it began.
    let patch = Patch {
        remove: false,
        ..remove_patch(9)
    };
    let region = patch.region(image.width, image.height).unwrap();
    ai.fill(&patch, &region, &image).expect("made");
    assert!(give_back_due(&[&ai, &other]));
    assert!(give_back_card(&mut [&mut ai, &mut other], false));
    assert!(!ai.holds_sessions() && !other.holds_sessions());
    assert_eq!(ai.free_memory().map(|(f, _)| f), Some(9 * GIB));
    assert!(!give_back_card(&mut [&mut ai, &mut other], false));
    // Kept, it is served without a run.
    ai.fill(&patch, &region, &image).expect("kept");
    assert!(!give_back_due(&[&ai]));
    assert!(!give_back_card(&mut [&mut ai], false));
    // Forced with nothing held, nothing goes.
    assert!(!give_back_card(&mut [&mut ai], true));
    // Unknown free memory: the models stay.
    let mut unknown = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
    unknown.fill_by_test = Some(0.25);
    unknown.freed_by_test = GIB;
    let other = remove_patch(10);
    let region = other.region(image.width, image.height).unwrap();
    unknown.fill(&other, &region, &image).expect("made");
    assert!(!give_back_due(&[&unknown]));
    assert!(!give_back_card(&mut [&mut unknown], true));
    assert!(unknown.holds_sessions());
}

/// A window of 1000 by 800, run at 1024.
const LARGE: Window = Window {
    x: 0,
    y: 0,
    width: 1000,
    height: 800,
};

/// An Ai on a test's card with `free` bytes free and no UNet held.
fn cold_on(free: u64) -> Ai {
    let mut ai = on_card(free, 0);
    ai.unet_held_by_test = Some(false);
    ai
}

fn refused_why(got: Result<usize, NoFill>) -> String {
    match got {
        Err(NoFill::Failed(why)) => why,
        other => panic!("{other:?}"),
    }
}

/// A window run at 1024 runs at 512 only as the last resort: short
/// of 1024 it is refused at 1024 as it always was, and the worker
/// told; once the card was given back across the worker's models it
/// is asked again, and short of 1024 still runs at 512, nothing said
/// refused. With the room for 1024 then, it runs at 1024. Its free
/// memory not known, as on unified memory, it runs at 1024; a window
/// of 512 or less is asked at 512 alone, as before.
#[test]
fn a_large_fill_runs_at_512_only_once_the_card_was_given_back() {
    let patch = remove_patch(31);
    assert_eq!(
        cold_on(8 * GIB).room_for_remove(&patch, LARGE).ok(),
        Some(1024)
    );
    let mut ai = cold_on(65 * GIB / 10);
    let why = refused_why(ai.room_for_remove(&patch, LARGE));
    assert_eq!(
        why,
        "the card has 6.5 GiB free, short of the 7.1 GiB a removal at 1024 needs; another program may be using it"
    );
    assert!(ai.take_fill_short());
    assert_eq!(ai.take_short().as_deref(), Some(why.as_str()));
    // Asked again with nothing given back, it is the same refusal.
    assert!(ai.room_for_remove(&patch, LARGE).is_err());
    assert!(ai.card_given_back());
    assert!(!ai.card_given_back(), "taken");
    ai.clear_shorts();
    assert_eq!(ai.room_for_remove(&patch, LARGE).ok(), Some(512));
    assert!(!ai.take_fill_short() && ai.take_short().is_none());
    assert!(ai.short_figures.is_none() && ai.refused.is_empty());
    // Due at 512 once: asked again after, it is at 1024 first.
    assert!(ai.room_for_remove(&patch, LARGE).is_err());
    // The card given back with room for 1024 then: 1024.
    let mut ai = cold_on(65 * GIB / 10);
    assert!(ai.room_for_remove(&patch, LARGE).is_err());
    ai.free_memory_by_test = Some(8 * GIB);
    assert!(ai.card_given_back());
    assert_eq!(ai.room_for_remove(&patch, LARGE).ok(), Some(1024));
    let mut ai = cold_on(0);
    ai.free_memory_by_test = None;
    assert_eq!(ai.room_for_remove(&patch, LARGE).ok(), Some(1024));
    let small = Window {
        width: 400,
        height: 300,
        ..LARGE
    };
    assert_eq!(
        cold_on(65 * GIB / 10).room_for_remove(&patch, small).ok(),
        Some(512)
    );
}

/// Short of 512 too on the last ask, a removal is refused at 512 in
/// the words the card's memory has for it, its figures 512's: no
/// "too small for a fill this large" where 512 would run with the
/// memory free.
#[test]
fn a_large_fill_short_of_both_is_refused_at_512() {
    let patch = remove_patch(33);
    let mut ai = cold_on(6 * GIB);
    assert!(ai.room_for_remove(&patch, LARGE).is_err());
    assert!(ai.card_given_back());
    ai.clear_shorts();
    let why = refused_why(ai.room_for_remove(&patch, LARGE));
    assert_eq!(
        why,
        "the card has 6.0 GiB free, short of the 6.3 GiB a removal at 512 needs; another program may be using it"
    );
    assert!(ai.take_fill_short());
    assert_eq!(ai.take_short().as_deref(), Some(why.as_str()));
    let figures = (remove_needs(512, false), 6 * GIB);
    assert_eq!(ai.short_figures, Some(figures));
    let (_, _, at, need, said, _) = &ai.refused[&patch.id];
    assert_eq!(((*need, *at), said), (figures, &why));
    // On a card that never offered 1024's need but offers 512's, the
    // first ask is at 512, and refused in 512's words.
    let mut ai = cold_on(6 * GIB);
    ai.card_by_test = Some(Some(8 * GIB));
    ai.offer_by_test = Some(7 * GIB);
    assert_eq!(refused_why(ai.room_for_remove(&patch, LARGE)), why);
    assert_eq!(ai.short_figures, Some(figures));
}

/// A card that can never hold 1024, its whole memory or the most it
/// has offered under 1024's need, runs a large window at 512 on the
/// first ask, nothing refused; one whose offer is another program's
/// hold (under 80% of its whole) is asked at 1024 first.
#[test]
fn a_card_that_never_holds_1024_runs_at_512_at_once() {
    let patch = remove_patch(34);
    let mut ai = cold_on(65 * GIB / 10);
    ai.card_by_test = Some(Some(7 * GIB));
    assert_eq!(ai.room_for_remove(&patch, LARGE).ok(), Some(512));
    assert!(!ai.take_fill_short() && ai.refused.is_empty());
    let mut ai = cold_on(65 * GIB / 10);
    ai.card_by_test = Some(Some(8 * GIB));
    ai.offer_by_test = Some(7 * GIB);
    assert_eq!(ai.room_for_remove(&patch, LARGE).ok(), Some(512));
    let mut ai = cold_on(65 * GIB / 10);
    ai.card_by_test = Some(Some(16 * GIB));
    ai.offer_by_test = Some(7 * GIB);
    assert!(ai.room_for_remove(&patch, LARGE).is_err());
}

/// An export short of 1024 for a few reads waits at 1024 as it
/// always did and runs at 1024 once the card has the room; short at
/// every read it is refused at 1024 after its tries. Its frame tried
/// again with the fallback on runs at 512 where 1024 is still short.
#[test]
fn an_export_waits_for_1024_before_it_falls_to_512() {
    let patch = remove_patch(41);
    let patient = |ai: &mut Ai| {
        ai.set_patience(Some(Patience {
            tries: 5,
            wait: std::time::Duration::ZERO,
            canceled: Arc::new(|| false),
        }))
    };
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.unet_held_by_test = Some(false);
    patient(&mut ai);
    let mut figures = vec![Some(65 * GIB / 10); 6];
    figures.push(Some(8 * GIB));
    set_free_by_test(Some(figures));
    let before = waits_by_test();
    let got = ai.room_for_remove(&patch, LARGE);
    let waits = waits_by_test() - before;
    set_free_by_test(None);
    assert_eq!(got.ok(), Some(1024));
    assert!(waits > 0, "waited");
    // Short at every read: refused at 1024 after its tries.
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.unet_held_by_test = Some(false);
    patient(&mut ai);
    set_free_by_test(Some(vec![Some(65 * GIB / 10)]));
    let before = waits_by_test();
    let why = refused_why(ai.room_for_remove(&patch, LARGE));
    assert_eq!(waits_by_test() - before, 4);
    assert!(why.contains("a removal at 1024 needs"), "{why}");
    assert!(ai.short_failed());
    // The frame tried again, the fallback on: 512.
    ai.retry_patiently();
    ai.set_fill_fallback(true);
    let got = ai.room_for_remove(&patch, LARGE);
    set_free_by_test(None);
    assert_eq!(got.ok(), Some(512));
    assert!(!ai.short_failed() && ai.take_short().is_none());
}

/// A queue of fills holding the UNet at 512 on a 16 GiB card: a
/// large fill after the small ones keeps that UNet and is refused at
/// 1024, not run at 512 beside it; the worker's give-back lets it go
/// and the fill, asked again, runs at 1024.
#[test]
fn a_queues_unet_at_512_is_let_go_for_a_large_fill_at_1024() {
    let unet = greycard_ai::remove::UNET_ON_CARD;
    let mut ai = on_card(3 * GIB, 0);
    ai.card_by_test = Some(Some(16 * GIB));
    ai.unet_by_test = Some((512, unet));
    let small = Window {
        width: 400,
        height: 300,
        ..LARGE
    };
    assert_eq!(ai.room_for_remove(&remove_patch(1), small).ok(), Some(512));
    let patch = remove_patch(2);
    assert!(ai.room_for_remove(&patch, LARGE).is_err());
    assert_eq!(ai.unet_by_test, Some((512, unet)), "the queue's UNet kept");
    assert!(give_back_card(&mut [&mut ai], true));
    assert!(ai.card_given_back());
    assert_eq!(ai.room_for_remove(&patch, LARGE).ok(), Some(1024));
}

/// A window past 2048, which 512 would take down by more than four,
/// is asked at 1024 alone: refused at 1024, never due at 512, on a
/// card short of it now and on one that never holds it.
#[test]
fn a_window_past_2048_never_falls_to_512() {
    let patch = remove_patch(35);
    let wide = Window {
        width: 2100,
        height: 1000,
        ..LARGE
    };
    let mut ai = cold_on(65 * GIB / 10);
    let why = refused_why(ai.room_for_remove(&patch, wide));
    assert!(why.contains("a removal at 1024 needs"), "{why}");
    assert!(!ai.card_given_back());
    assert!(ai.room_for_remove(&patch, wide).is_err());
    ai.set_fill_fallback(true);
    assert!(ai.room_for_remove(&patch, wide).is_err());
    let mut ai = cold_on(65 * GIB / 10);
    ai.card_by_test = Some(Some(7 * GIB));
    let why = refused_why(ai.room_for_remove(&patch, wide));
    assert!(why.contains("a removal at 1024 needs"), "{why}");
    // At 2048 it may.
    let edge = Window {
        width: 2048,
        ..wide
    };
    assert_eq!(ai.room_for_remove(&patch, edge).ok(), Some(512));
}

/// An integrated GPU: its free memory not known, its adapter's
/// figure the driver's carve-out. A large window runs at 1024 there,
/// as wherever the free memory is not known, not at 512.
#[test]
fn an_integrated_gpus_carve_out_is_not_the_cards_size() {
    let patch = remove_patch(51);
    let mut ai = cold_on(0);
    ai.free_memory_by_test = None;
    ai.card_by_test = Some(Some(2 * GIB));
    assert_eq!(ai.room_for_remove(&patch, LARGE).ok(), Some(1024));
}

/// In a round asked again after the card was given back across the
/// worker's models (the fallback on), a large fill asked there for
/// the first time and short of 1024 runs at 512 in the same ask,
/// nothing said refused and nothing left due for a round that will
/// not come; short of 512 too, it is refused at 512.
#[test]
fn a_large_fill_first_asked_in_the_round_asked_again_runs_at_512() {
    let patch = remove_patch(52);
    let mut ai = cold_on(65 * GIB / 10);
    ai.set_fill_fallback(true);
    assert_eq!(ai.room_for_remove(&patch, LARGE).ok(), Some(512));
    assert!(!ai.take_fill_short() && ai.refused.is_empty());
    assert!(!ai.asks_again_at_512(&patch) && !ai.card_given_back());
    let mut ai = cold_on(6 * GIB);
    ai.set_fill_fallback(true);
    let why = refused_why(ai.room_for_remove(&patch, LARGE));
    assert!(why.contains("a removal at 512 needs"), "{why}");
    assert!(!ai.asks_again_at_512(&patch));
}

/// A refusal at 1024 a window's round left, its round given up for
/// another job, is not an export frame's: a frame's patience clears
/// it, so the frame is not tried again for it.
#[test]
fn a_window_rounds_refusal_at_1024_is_not_an_export_frames() {
    let patch = remove_patch(53);
    let mut ai = cold_on(65 * GIB / 10);
    assert!(ai.room_for_remove(&patch, LARGE).is_err());
    assert!(ai.asks_again_at_512(&patch));
    ai.set_patience(Some(Patience {
        tries: 1,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(|| false),
    }));
    assert!(!ai.asks_again_at_512(&patch));
    assert!(!ai.card_given_back());
}

/// A fill round refuses a large fill at 1024 and gives way to a newer
/// develop before the worker asks again: the newer develop's round
/// asks 1024 again, not holding it refused at 1024's figures, so it
/// is still to come and the round asked again runs it at 512.
#[test]
fn a_refusal_at_1024_a_round_gave_way_on_is_asked_again() {
    let image = WorkingImage::new(3000, 2000);
    let big = Patch {
        radius: 0.15,
        ..remove_patch(54)
    };
    let region = big.region(image.width, image.height).unwrap();
    let mut ai = cold_on(65 * GIB / 10);
    ai.clear_shorts();
    assert!(ai.fill(&big, &region, &image).is_err());
    assert!(ai.asks_again_at_512(&big));
    // Given way: the newer develop's round.
    ai.clear_shorts();
    assert!(ai.fill(&big, &region, &image).is_err());
    assert!(ai.take_fill_short(), "the card asked again");
    assert!(ai.asks_again_at_512(&big), "still to come");
    assert!(ai.card_given_back());
    ai.clear_shorts();
    ai.fill(&big, &region, &image).expect("made at 512");
    assert_eq!(ai.ran_at_by_test, [(big.name(), 512)]);
}

/// Through the fill: a large window refused at 1024 is left for the
/// worker; asked again after the card was given back it is made at
/// 512 and kept, the side it ran at the fill's; with the room, at
/// 1024; a card whose whole is short of 512 is refused before any
/// ask.
#[test]
fn a_large_fill_is_made_at_the_side_it_ran_at() {
    let image = WorkingImage::new(3000, 2000);
    let big = Patch {
        radius: 0.15,
        ..remove_patch(32)
    };
    let region = big.region(image.width, image.height).unwrap();
    let mut ai = cold_on(65 * GIB / 10);
    let (window, _) = ai.window_of(&big, &region, &image);
    assert_eq!(
        greycard_ai::remove::run_size(window.width, window.height),
        Some(1024),
        "{window:?}"
    );
    assert!(matches!(
        ai.fill(&big, &region, &image),
        Err(NoFill::Failed(_))
    ));
    assert!(ai.ran_at_by_test.is_empty());
    // Refused as it is, it is not asked of the card again.
    assert!(ai.fill(&big, &region, &image).is_err());
    assert!(ai.card_given_back());
    ai.fill(&big, &region, &image).expect("made at 512");
    assert_eq!(ai.ran_at_by_test, [(big.name(), 512)]);
    assert!(ai.fill_kept(&big, &region, &image));
    let mut ai = cold_on(8 * GIB);
    ai.fill(&big, &region, &image).expect("made at 1024");
    assert_eq!(ai.ran_at_by_test, [(big.name(), 1024)]);
    let mut ai = cold_on(65 * GIB / 10);
    ai.card_by_test = Some(Some(6 * GIB));
    assert!(matches!(
        ai.fill(&big, &region, &image),
        Err(NoFill::Card { .. })
    ));
    assert!(ai.ran_at_by_test.is_empty());
}

/// A removal whose window is past four times the remove's side is the
/// remove's where the card holds it, at 1024; where it does not, LaMa's,
/// as it was before the remove took such windows: short of it when
/// asked, or a card whose whole is short of the remove's need. Nothing
/// refused, nothing said short, and never stepped down to 512.
#[test]
fn a_removal_past_four_times_the_remove_s_side_falls_back_to_lama() {
    let image = WorkingImage::new(6000, 4000);
    let big = Patch {
        points: vec![[0.5, 0.33]],
        radius: 0.2,
        ..remove_patch(57)
    };
    let region = big.region(image.width, image.height).unwrap();
    let mut ai = cold_on(8 * GIB);
    let (window, _) = ai.window_of(&big, &region, &image);
    assert!(window.width.max(window.height) > 4096, "{window:?}");
    ai.fill(&big, &region, &image).expect("made at 1024");
    assert_eq!(ai.ran_at_by_test, [(big.name(), 1024)]);
    assert_eq!(ai.rooms_by_test.len(), 1, "the remove's, held to the card");
    for (name, card) in [("short now", None), ("a 6 GiB card", Some(6 * GIB))] {
        let mut ai = cold_on(65 * GIB / 10);
        if card.is_some() {
            ai.card_by_test = Some(card);
        }
        let got = ai.fill(&big, &region, &image);
        assert!(got.is_ok(), "{name}: {got:?}");
        assert!(ai.refused.is_empty() && !ai.take_fill_short(), "{name}");
        assert!(
            ai.short_figures.is_none() && !ai.asks_again_at_512(&big),
            "{name}"
        );
        assert!(ai.removal_made_by_lama(&big, &region, &image), "{name}");
        assert!(ai.why_unmade(&big, &region, &image).is_none(), "{name}");
        // Made by LaMa, not asked of the card again.
        ai.fill(&big, &region, &image).expect("kept");
        assert!(
            ai.rooms_by_test.is_empty(),
            "{name}: LaMa's, nothing kept on the card"
        );
    }
}

/// In an export, a removal past four times the remove's side the card
/// is short of when asked is LaMa's, and spends none of the export's
/// patience: a removal after it in the same export, short too, still
/// waits its full tries rather than being met at once.
#[test]
fn a_past_four_short_in_an_export_spends_none_of_its_patience() {
    let image = WorkingImage::new(6000, 4000);
    let big = Patch {
        points: vec![[0.5, 0.33]],
        radius: 0.2,
        ..remove_patch(58)
    };
    let small = remove_patch(59);
    let (big_region, small_region) = (
        big.region(image.width, image.height).unwrap(),
        small.region(image.width, image.height).unwrap(),
    );
    let mut ai = cold_on(65 * GIB / 10);
    ai.set_patience(Some(Patience {
        tries: 5,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(|| false),
    }));
    let (window, _) = ai.window_of(&small, &small_region, &image);
    assert_eq!(
        greycard_ai::remove::run_size(window.width, window.height),
        Some(1024),
        "{window:?}"
    );
    ai.fill(&big, &big_region, &image).expect("LaMa's");
    assert!(!ai.hit_short(), "the export's short is not met");
    assert!(!ai.short_was_ours());
    let before = waits_by_test();
    assert!(ai.fill(&small, &small_region, &image).is_err());
    assert_eq!(waits_by_test() - before, 4, "its full tries");
    assert!(ai.hit_short());
}

/// A removal short of the card after its own give-back has the
/// engine let go of what a develop makes again and asks once more:
/// with the room then, it begins and nothing is refused; short
/// still, it is refused with the card as it is then, what went the
/// log's. With no release, or nothing in it, the refusal is as
/// before.
#[test]
fn the_engine_lets_go_for_a_removal_before_it_is_refused() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(21);
    let region = patch.region(image.width, image.height).unwrap();
    let free = 59 * GIB / 10;
    let with_release = |bytes: u64| {
        let mut ai = on_card(free, 0);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        ai.set_card_release(Some(Box::new(move || {
            c.fetch_add(1, Ordering::Relaxed);
            vec![("the sharpen's working set", bytes)]
        })));
        (ai, calls)
    };
    // 5.9 GiB free and 0.6 let go: a cold 512 (6.3) begins.
    let (mut ai, calls) = with_release(6 * GIB / 10);
    ai.fill(&patch, &region, &image)
        .expect("made once the engine let go");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(ai.free_memory_by_test, Some(free + 6 * GIB / 10));
    assert!(!ai.take_fill_short() && ai.take_short().is_none());
    assert!(ai.fill_kept(&patch, &region, &image));
    // 0.2 let go: short still, refused, and said what went.
    let (mut ai, calls) = with_release(2 * GIB / 10);
    let why = match ai.fill(&patch, &region, &image) {
        Err(NoFill::Failed(why)) => why,
        other => panic!("{:?}", other.map(|(_, e)| e)),
    };
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        why,
        "the card has 6.1 GiB free, short of the 6.3 GiB a removal at 512 needs; another program may be using it"
    );
    assert!(ai.take_fill_short());
    assert_eq!(ai.take_short().as_deref(), Some(why.as_str()));
    // Refused, not asked again until something changes.
    assert!(ai.fills_unmade_ids(&retouch_of(&patch), &image).is_empty());
    // No release: refused as before.
    let mut ai = on_card(free, 0);
    let plain = match ai.fill(&patch, &region, &image) {
        Err(NoFill::Failed(why)) => why,
        other => panic!("{:?}", other.map(|(_, e)| e)),
    };
    assert_eq!(
        plain,
        "the card has 5.9 GiB free, short of the 6.3 GiB a removal at 512 needs; another program may be using it"
    );
    assert!(ai.take_fill_short());
    // A release with nothing in it: the same.
    let (mut ai, calls) = with_release(0);
    match ai.fill(&patch, &region, &image) {
        Err(NoFill::Failed(why)) => assert_eq!(why, plain),
        other => panic!("{:?}", other.map(|(_, e)| e)),
    }
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    // A canceled export lets nothing go.
    let (mut ai, calls) = with_release(6 * GIB / 10);
    ai.set_patience(Some(Patience {
        tries: 1,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(|| true),
    }));
    assert!(matches!(
        ai.fill(&patch, &region, &image),
        Err(NoFill::Failed(_))
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
}

/// A removal refused on a card that never offered its need is said
/// too small for it; one that offered it, or whose offer is not
/// known, is said as before. The offer is read after the free
/// figure: on a fresh card the refusing read is the first, and its
/// budget is in the offer judged.
#[test]
fn a_removal_past_the_cards_offer_is_refused_as_too_small() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(22);
    let region = patch.region(image.width, image.height).unwrap();
    let refused = |offer| {
        let mut ai = on_card(59 * GIB / 10, 0);
        ai.card_by_test = Some(Some(7 * GIB));
        ai.offer_by_test = offer;
        // No budget read before the refusal's own.
        assert_eq!(ai.card_offer(), None);
        match ai.fill(&patch, &region, &image) {
            Err(NoFill::Failed(why)) => why,
            other => panic!("{:?}", other.map(|(_, e)| e)),
        }
    };
    let said = "the card has 5.9 GiB free, short of the 6.3 GiB a removal at 512 needs";
    assert_eq!(
        refused(Some(6 * GIB)),
        format!("{said}; this card is too small for it")
    );
    let busy = format!("{said}; another program may be using it");
    assert_eq!(refused(Some(7 * GIB)), busy);
    assert_eq!(refused(None), busy);
}

/// Short of a removal because of its own sessions, the Ai gives the
/// card back and asks once more, and the fill is made; short after
/// that, it is refused and the worker told.
#[test]
fn a_short_gives_back_the_cards_own_first() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(11);
    let region = patch.region(image.width, image.height).unwrap();
    // 6 GiB free, 4 held by its own sessions: a cold 512 wants 6.3.
    let mut ai = on_card(6 * GIB, 4 * GIB);
    ai.fill(&patch, &region, &image)
        .expect("made once given back");
    assert!(!ai.holds_sessions());
    assert!(!ai.take_fill_short());
    // Short with nothing of its own to give.
    let mut short = on_card(2 * GIB, 0);
    assert!(matches!(
        short.fill(&patch, &region, &image),
        Err(NoFill::Failed(_))
    ));
    assert!(short.take_fill_short());
    assert!(short.take_short().is_some());
}

/// A patient walk asks the card its tries, the export's cancel
/// looked at between, and once it has given up does not wait again;
/// a window's job does not wait at all.
#[test]
fn a_patient_walk_waits_then_stops_waiting() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let image = WorkingImage::new(200, 100);
    let looked = Arc::new(AtomicUsize::new(0));
    let mut ai = on_card(GIB, 0);
    let counted = looked.clone();
    ai.set_patience(Some(Patience {
        tries: 3,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            false
        }),
    }));
    let first = remove_patch(12);
    let region = first.region(image.width, image.height).unwrap();
    assert!(ai.fill(&first, &region, &image).is_err());
    assert_eq!(looked.load(Ordering::SeqCst), 2);
    assert!(ai.hit_short());
    let second = remove_patch(13);
    assert!(ai.fill(&second, &region, &image).is_err());
    assert_eq!(looked.load(Ordering::SeqCst), 2, "no wait after giving up");
    // Counting the fills ahead never waits, patient or not.
    ai.set_patience(Some(Patience {
        tries: 3,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(|| panic!("counting waited")),
    }));
    let retouch = Retouch {
        enabled: true,
        patches: vec![first.clone()],
    };
    assert_eq!(ai.fills_unmade_ids(&retouch, &image), [12]);
    // Canceled, it stops asking.
    ai.set_patience(Some(Patience {
        tries: 3,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(|| true),
    }));
    assert!(ai.fill(&first, &region, &image).is_err());
    // No patience: one ask.
    ai.set_patience(None);
    assert!(ai.fill(&first, &region, &image).is_err());
}

/// The learned denoiser's last word before its run asks the card
/// once; where the card will not say, it runs; and the walk tells
/// the refusal from any other failure.
#[test]
fn the_denoiser_is_refused_on_a_short_card() {
    set_free_by_test(Some(vec![Some(GIB)]));
    let short = denoise_room(&greycard_ai::DENOISE_BEST, 1024).expect_err("short");
    assert!(
        short.0.contains("the learned denoiser at a tile of 1024"),
        "{short}"
    );
    set_free_by_test(Some(vec![Some(3 * GIB)]));
    assert!(denoise_room(&greycard_ai::DENOISE_BEST, 512).is_ok());
    set_free_by_test(Some(vec![None]));
    assert!(denoise_room(&greycard_ai::DENOISE_BEST, 1024).is_ok());
    set_free_by_test(None);
    let e = anyhow::Error::new(CardShort("short".into()));
    assert!(matches!(
        crate::worker::learned_failure(&e),
        crate::walk::NoLearned::Short(_)
    ));
    let e = anyhow::anyhow!("garbage");
    assert!(matches!(
        crate::worker::learned_failure(&e),
        crate::walk::NoLearned::Failed(_)
    ));
}

/// A test's Ai on a card with `free` free whose release lets go of
/// `bytes`, counting its calls.
fn denoiser_on_card(free: u64, bytes: u64) -> (Ai, Arc<std::sync::atomic::AtomicUsize>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.free_memory_by_test = Some(free);
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let mut left = Some(vec![("the sharpen's working set", bytes)]);
    ai.set_card_release(Some(Box::new(move || {
        c.fetch_add(1, Ordering::Relaxed);
        left.take().unwrap_or_default()
    })));
    (ai, calls)
}

/// The learned denoiser is loaded only where the card has the room for
/// its load, or does not say, or runs no model: to the byte, and after
/// what the engine can let go is gone. Short, no load is begun, and it is
/// refused in the words a run short at every tile is, an export's after
/// its waits, for the walk to take the engine's own denoise.
#[test]
fn the_denoiser_is_not_loaded_on_a_card_short_of_it() {
    use greycard_ai::{DENOISE_BEST, denoise};
    let dir = crate::testing::scratch_dir("denoiser-load");
    let need = denoise_load_needs(&DENOISE_BEST, None);
    set_test_off_card(Some(false));
    // Whether a load was begun, and the refusal if one was made.
    let ask = |ai: &mut Ai| {
        denoise::load_by_test(false);
        let short = match ai.denoiser(&DENOISE_BEST).err().expect("no model here") {
            NoDenoiser::Short(short) => Some(short.0),
            NoDenoiser::Failed(_) => None,
            NoDenoiser::Missing => panic!("the model is there"),
        };
        assert_eq!(short, ai.take_short());
        assert_eq!(short.is_some(), ai.short_failed());
        (denoise::loads_by_test().unwrap(), short)
    };
    let on = |free, bytes| {
        let (mut ai, calls) = denoiser_on_card(free, bytes);
        ai.store = Some(store_with(&dir, &DENOISE_BEST));
        (ai, calls)
    };

    let (mut ai, calls) = on(need, GIB);
    assert_eq!(ask(&mut ai), (vec![CardLoad::AsGiven], None), "to the byte");
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
    let (mut ai, calls) = on(need - 1, GIB);
    assert_eq!(
        ask(&mut ai),
        (vec![CardLoad::AsGiven], None),
        "the engine's sets went"
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    let (mut ai, _) = on(need - 1, 0);
    ai.freed_by_test = 1;
    assert_eq!(
        ask(&mut ai),
        (vec![CardLoad::AsGiven], None),
        "our own models went"
    );

    let refused = "the card has 0.4 GiB free, short of the 4.3 GiB the learned denoiser at a tile of 1024 needs; another program may be using it";
    let (mut ai, _) = on(4 * GIB / 10, 0);
    assert_eq!(ask(&mut ai), (vec![], Some(refused.to_string())));
    let (mut ai, _) = on(4 * GIB / 10, 0);
    ai.set_patience(Some(Patience {
        tries: PATIENT_TRIES,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(|| false),
    }));
    let waits = waits_by_test();
    assert_eq!(ask(&mut ai), (vec![], Some(refused.to_string())));
    assert_eq!(waits_by_test() - waits, PATIENT_TRIES as usize - 1);

    // Not known, the card is not judged; nor asked where no model runs
    // on it.
    let (mut ai, _) = on(0, 0);
    ai.free_memory_by_test = None;
    set_free_by_test(Some(vec![None]));
    assert_eq!(ask(&mut ai), (vec![CardLoad::AsGiven], None));
    set_free_by_test(None);
    let (mut ai, _) = on(0, 0);
    ai.providers = vec![Provider::Cpu];
    assert_eq!(ask(&mut ai), (vec![CardLoad::AsGiven], None));
    set_test_off_card(None);
}

/// Where an NPU is offered, by the record of earlier loads: with the race
/// still to run and the card short of a whole tile, the NPU is loaded
/// without the card, and WebGPU on a small input only if that fails;
/// where WebGPU won, or the NPU failed the file, WebGPU on a small input;
/// where the NPU won, nothing is asked. With the room, or the card's
/// memory not known, the load is as it was. None is refused while a
/// smaller tile may run, and nothing is given back for the whole one.
#[test]
fn a_load_short_of_a_whole_tile_runs_the_npu_or_warms_up_small() {
    use greycard_ai::{DENOISE_BEST, DENOISE_XTRANS_BEST, denoise};
    use {CardLoad::*, Provider::*};
    set_test_off_card(Some(false));
    for model in [&DENOISE_BEST, &DENOISE_XTRANS_BEST] {
        let dir = crate::testing::scratch_dir("denoiser-npu");
        let given = [WebGpu, Cpu];
        // The loads begun with `free` free and `record` on record, and
        // whether the denoiser was refused.
        let ask = |what: &str, free: Option<u64>, record: &[(Provider, Option<u64>)]| {
            let store = store_with(&dir.join(what), model);
            denoise::load_by_test(true);
            for &(provider, run_us) in record {
                denoise::record_by_test(&store, model, &given, provider, run_us);
            }
            let (mut ai, calls) = denoiser_on_card(free.unwrap_or(0), 0);
            ai.store = Some(store);
            if free.is_none() {
                ai.free_memory_by_test = None;
                set_free_by_test(Some(vec![None]));
            }
            let e = ai.denoiser(model).err().expect("no model here");
            set_free_by_test(None);
            let calls = calls.load(std::sync::atomic::Ordering::Relaxed);
            let short = matches!(e, NoDenoiser::Short(_));
            (denoise::loads_by_test().unwrap(), short, calls)
        };
        let whole = denoise_load_needs(model, Some(1024));
        let small = denoise_load_needs(model, None);
        let npu_won = [(Npu, Some(200)), (WebGpu, Some(500))];
        let card_won = [(Npu, Some(900)), (WebGpu, Some(500))];
        let npu_failed = [(Npu, None)];

        let raced = (vec![AsGiven], false, 0);
        assert_eq!(ask("race", Some(whole), &[]), raced, "to the byte");
        assert_eq!(ask("unknown", None, &[]), raced);
        let alone = (vec![Without, Small], false, 0);
        assert_eq!(ask("short", Some(whole - 1), &[]), alone);
        assert_eq!(ask("least", Some(small), &[]), alone);
        // The NPU alone asks nothing of the card.
        let (loads, short, _) = ask("full", Some(0), &[]);
        assert_eq!((loads, short), (vec![Without], true));

        for (what, record) in [("won", &card_won[..]), ("failed", &npu_failed[..])] {
            assert_eq!(ask(what, Some(whole), record), raced, "{what}");
            let warmed_small = (vec![Small], false, 0);
            assert_eq!(ask(what, Some(whole - 1), record), warmed_small, "{what}");
            assert_eq!(ask(what, Some(small), record), warmed_small, "{what}");
        }
        assert_eq!(ask("npu", Some(0), &npu_won), raced, "nothing asked");
    }
    denoise::load_by_test(false);
    set_test_off_card(None);
}

/// On unified memory a load that would warm up on a whole tile asks for
/// the run's peak alone, to the byte, of what is free as it stands with
/// other models' sessions held: nothing is let go for it, and short, it
/// loads as on a card short of it. The card's own figure is not read.
#[test]
fn a_load_on_unified_memory_asks_for_its_peak() {
    use greycard_ai::{DENOISE_BEST, denoise};
    use {CardLoad::*, Provider::*};
    set_test_off_card(Some(false));
    let dir = crate::testing::scratch_dir("denoiser-shared");
    let given = [WebGpu, Cpu];
    let peak = denoise_peak_of(&DENOISE_BEST, 1024);
    let card_won = [(Npu, Some(900)), (WebGpu, Some(500))];
    let ask = |what: &str, room: u64, held: u64, record: &[(Provider, Option<u64>)]| {
        let store = store_with(&dir.join(what), &DENOISE_BEST);
        denoise::load_by_test(true);
        for &(provider, run_us) in record {
            denoise::record_by_test(&store, &DENOISE_BEST, &given, provider, run_us);
        }
        let (mut ai, calls) = denoiser_on_card(0, 0);
        ai.store = Some(store);
        ai.free_memory_by_test = None;
        ai.freed_by_test = held;
        ai.machine_by_test = Some(SharedMachine {
            ram: 24 * GIB,
            available: None,
            apple: true,
        });
        ai.set_fill_room(Some(crate::memory::Beside {
            room,
            during: 0,
            need: 0,
            shelf: 0,
        }));
        let e = ai.denoiser(&DENOISE_BEST).err().expect("no model here");
        assert!(matches!(e, NoDenoiser::Failed(_)), "{what}: not refused");
        assert_eq!(ai.freed_by_test, held, "{what}: nothing let go");
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
        denoise::loads_by_test().unwrap()
    };
    assert_eq!(ask("room", peak, 0, &[]), [AsGiven], "to the byte");
    assert_eq!(ask("short", peak - 1, 0, &[]), [Without, Small]);
    assert_eq!(ask("beside", peak + GIB, GIB, &[]), [AsGiven]);
    assert_eq!(ask("held", peak + GIB - 1, GIB, &[]), [Without, Small]);
    assert_eq!(ask("won", peak - 1, 0, &card_won), [Small]);
    denoise::load_by_test(false);
    set_test_off_card(None);
}

/// A denoiser on the card given back for a smaller tile is loaded again
/// for that tile, on a small input, where WebGPU won its race with the
/// NPU: not refused for the room of the tile it does not run at.
#[test]
fn a_denoiser_given_back_for_a_smaller_tile_is_loaded_again() {
    use greycard_ai::{DENOISE_BEST, denoise};
    let dir = crate::testing::scratch_dir("denoiser-reload");
    set_test_off_card(Some(false));
    denoise::load_by_test(true);
    let store = store_with(&dir, &DENOISE_BEST);
    for (provider, run_us) in [(Provider::Npu, 900), (Provider::WebGpu, 500)] {
        let given = [Provider::WebGpu, Provider::Cpu];
        denoise::record_by_test(&store, &DENOISE_BEST, &given, provider, Some(run_us));
    }
    let (mut ai, _) = denoiser_on_card(3 * GIB, 0);
    ai.card_by_test = Some(Some(6 * GIB));
    ai.store = Some(store);
    let on = ai.denoise_room_at(&DENOISE_BEST, 1024).unwrap();
    assert_eq!(on, DenoiseOn::Tile(512));
    let again = ai.denoiser(&DENOISE_BEST).err().expect("no model here");
    assert!(matches!(again, NoDenoiser::Failed(_)), "not refused");
    assert_eq!(denoise::loads_by_test().unwrap(), [CardLoad::Small]);
    assert!(ai.take_short().is_none() && !ai.short_failed());
    denoise::load_by_test(false);
    set_test_off_card(None);
}

/// Raced against the NPU, the card warms up on a whole tile, and the
/// load asks for a run's room; elsewhere for less than any run does.
#[test]
fn a_whole_tiles_warm_up_asks_for_a_runs_room() {
    for (_, model) in greycard_ai::DENOISERS
        .iter()
        .chain(greycard_ai::XTRANS_DENOISERS)
    {
        for tile in [256, 384, 512, 1024] {
            let run = denoise_needs_of(model, tile);
            assert!(denoise_load_needs(model, Some(tile)) > run);
            assert!(denoise_load_needs(model, None) < run);
        }
    }
}

/// Each X-Trans tier asks the card for its own peak: on a 6 GB card
/// with 4.5 GiB free the best tier (5.6 GiB at 1024) runs at 512,
/// the fast one (2.7) at its own 1024; the Bayer tiers all run at
/// theirs, the best by its own table (4.35).
#[test]
fn each_xtrans_tier_asks_for_its_own_peak() {
    let six = || {
        let (mut ai, _) = denoiser_on_card(45 * GIB / 10, 0);
        ai.card_by_test = Some(Some(6 * GIB));
        ai
    };
    use greycard_ai::{
        DENOISE_BALANCED, DENOISE_BEST, DENOISE_FAST, DENOISE_XTRANS_BALANCED, DENOISE_XTRANS_BEST,
        DENOISE_XTRANS_FAST,
    };
    let on = |model| six().denoise_room_at(model, 1024).unwrap();
    assert_eq!(on(&DENOISE_XTRANS_BEST), DenoiseOn::Tile(512));
    assert_eq!(on(&DENOISE_XTRANS_BALANCED), DenoiseOn::Card);
    assert_eq!(on(&DENOISE_XTRANS_FAST), DenoiseOn::Card);
    for bayer in [&DENOISE_FAST, &DENOISE_BALANCED, &DENOISE_BEST] {
        assert_eq!(on(bayer), DenoiseOn::Card);
    }
    for tile in [256, 384, 512, 1024, 2048] {
        assert_eq!(denoise_needs_of(&DENOISE_BEST, tile), denoise_needs(tile));
    }
    assert_eq!(
        gib_said(denoise_needs_of(&DENOISE_XTRANS_BEST, 1024)),
        "5.6"
    );
    assert_eq!(
        gib_said(denoise_needs_of(&DENOISE_XTRANS_FAST, 1024)),
        "2.7"
    );
    // The measured smaller tiles: best's 1.89 at 512 is 2.4 with the
    // margin, fast's 0.17 at 256 is 0.7.
    assert_eq!(gib_said(denoise_needs_of(&DENOISE_XTRANS_BEST, 512)), "2.4");
    assert_eq!(gib_said(denoise_needs_of(&DENOISE_XTRANS_FAST, 256)), "0.7");
    // Issue 130's 4 GB card, 1.8 GiB free: best steps down to 384
    // (1.1), fast to 512 (1.2); a Bayer tier at 512 runs at 384.
    let four = || {
        let (mut ai, _) = denoiser_on_card(18 * GIB / 10, 0);
        ai.card_by_test = Some(Some(4 * GIB));
        ai
    };
    let at = |model, tile| four().denoise_room_at(model, tile).unwrap();
    assert_eq!(at(&DENOISE_XTRANS_BEST, 1024), DenoiseOn::Tile(384));
    assert_eq!(at(&DENOISE_XTRANS_FAST, 1024), DenoiseOn::Tile(512));
    assert_eq!(at(&DENOISE_BEST, 512), DenoiseOn::Tile(384));
    // Each tier's need falls with its tile, and grows with the tier.
    for tiers in [[256, 384], [384, 512], [512, 1024]] {
        for m in [
            &DENOISE_XTRANS_FAST,
            &DENOISE_XTRANS_BALANCED,
            &DENOISE_XTRANS_BEST,
        ] {
            assert!(denoise_needs_of(m, tiers[0]) < denoise_needs_of(m, tiers[1]));
        }
    }
    for tile in [256, 384, 512, 1024] {
        assert!(
            denoise_needs_of(&DENOISE_XTRANS_FAST, tile)
                < denoise_needs_of(&DENOISE_XTRANS_BALANCED, tile)
        );
        assert!(
            denoise_needs_of(&DENOISE_XTRANS_BALANCED, tile)
                < denoise_needs_of(&DENOISE_XTRANS_BEST, tile)
        );
    }
}

/// Each Bayer tier asks for its own peak: a 6 GB card with 3.5 GiB free
/// runs the fast tier (2.4) and the balanced one (3.4) at their own
/// 1024 and steps the best one (4.4) down.
#[test]
fn each_bayer_tier_asks_for_its_own_peak() {
    use greycard_ai::{DENOISE_BALANCED, DENOISE_BEST, DENOISE_FAST};
    let on = |model| {
        let (mut ai, _) = denoiser_on_card(35 * GIB / 10, 0);
        ai.card_by_test = Some(Some(6 * GIB));
        ai.denoise_room_at(model, 1024).unwrap()
    };
    assert_eq!(on(&DENOISE_FAST), DenoiseOn::Card);
    assert_eq!(on(&DENOISE_BALANCED), DenoiseOn::Card);
    assert_eq!(on(&DENOISE_BEST), DenoiseOn::Tile(512));
    let said = |model| [1024, 512, 384, 256].map(|t| gib_said(denoise_needs_of(model, t)));
    assert_eq!(said(&DENOISE_FAST), ["2.4", "1.1", "0.9", "0.7"]);
    assert_eq!(said(&DENOISE_BALANCED), ["3.4", "1.3", "1.0", "0.8"]);
    let area = |t| denoise_needs_of(&DENOISE_FAST, t) - CARD_MARGIN;
    assert!(
        area(2048).abs_diff(4 * area(1024)) < 4,
        "past 1024, by area"
    );
}

/// A tester's 2 GB card, 1.5 GiB free with nothing of the engine's
/// to let go: short of 512's 1.95, the denoiser runs at 384 (1.05),
/// and the tiling the run is handed is 384, whatever the session
/// reloaded after the give-back chose for the card's whole. The
/// floor (short at every tile) is not reached there; it is under
/// 256's 0.95.
#[test]
fn a_two_gigabyte_cards_denoiser_runs_at_the_smaller_tile() {
    let (mut ai, _) = denoiser_on_card(15 * GIB / 10, 0);
    ai.card_by_test = Some(Some(2 * GIB));
    let on = ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).unwrap();
    assert_eq!(on, DenoiseOn::Tile(384));
    let reloaded = greycard_ai::denoise::Tiling {
        tile: 512,
        margin: greycard_ai::denoise::DEFAULT_MARGIN,
    };
    assert_eq!(crate::worker::run_tiling(on, reloaded).tile, 384);
    assert!(ai.take_short().is_none());
    // Under the smallest tile's need: refused, the engine's own
    // denoise in its place.
    let (mut ai, _) = denoiser_on_card(9 * GIB / 10, 0);
    ai.card_by_test = Some(Some(2 * GIB));
    assert!(ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).is_err());
    assert_eq!(gib_said(denoise_needs(256)), "0.95");
}

/// The learned denoiser short of the card at its tile of 512, as on
/// issue 130's 4 GB card (1.8 GiB free, 1.95 needed), takes its
/// rungs in order: the engine lets go of what a develop makes again
/// and it runs at its tile; with nothing let go, or not enough, the
/// largest smaller tile the card has the room for; short at every
/// tile, it is refused in the words it always had, and the walk's
/// engine denoise stands in. A handled short leaves no refusal.
#[test]
fn the_denoisers_ladder_ends_in_the_engines_denoise() {
    use std::sync::atomic::Ordering;
    let free = 18 * GIB / 10;
    // 0.5 let go: 2.3 free, room at 512.
    let (mut ai, calls) = denoiser_on_card(free, GIB / 2);
    assert_eq!(
        ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).unwrap(),
        DenoiseOn::Card
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(ai.take_short().is_none());
    assert!(!ai.short_failed());
    // Nothing let go: 384 needs 1.05.
    let (mut ai, _) = denoiser_on_card(free, 0);
    assert_eq!(
        ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).unwrap(),
        DenoiseOn::Tile(384)
    );
    assert!(ai.take_short().is_none());
    assert!(!ai.short_failed());
    // Not enough let go for 512: the smaller tile still.
    let (mut ai, _) = denoiser_on_card(GIB, GIB / 10);
    assert_eq!(
        ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).unwrap(),
        DenoiseOn::Tile(384)
    );
    // Room at 256 alone.
    let (mut ai, _) = denoiser_on_card(GIB, 0);
    assert_eq!(
        ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).unwrap(),
        DenoiseOn::Tile(256)
    );
    // From 1024, 512 is the first smaller tile asked.
    let (mut ai, _) = denoiser_on_card(2 * GIB, 0);
    assert_eq!(
        ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 1024)
            .unwrap(),
        DenoiseOn::Tile(512)
    );
    // Short at every tile: refused in the words the window has
    // always shown, a failure for the set.
    let (mut ai, _) = denoiser_on_card(GIB / 2, GIB / 10);
    let short = ai
        .denoise_room_at(&greycard_ai::DENOISE_BEST, 512)
        .expect_err("refused");
    assert_eq!(
        short.0,
        "the card has 0.6 GiB free, short of the 1.9 GiB the learned denoiser at a tile of 512 needs; another program may be using it"
    );
    assert_eq!(ai.take_short().as_deref(), Some(short.0.as_str()));
    assert!(ai.short_failed());
    // Refused, the walk takes the engine's own denoise in its place.
    assert!(matches!(
        crate::worker::learned_failure(&anyhow::Error::new(short)),
        crate::walk::NoLearned::Short(_)
    ));
    // The card with the room, or its memory not known: no rung.
    let (mut ai, calls) = denoiser_on_card(3 * GIB, GIB);
    assert_eq!(
        ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).unwrap(),
        DenoiseOn::Card
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let mut unknown = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu]);
    assert_eq!(
        unknown
            .denoise_room_at(&greycard_ai::DENOISE_BEST, 512)
            .unwrap(),
        DenoiseOn::Card
    );
    // Its own sessions given back first: room then, nothing let go.
    let (mut ai, calls) = denoiser_on_card(free, GIB);
    ai.freed_by_test = GIB;
    assert_eq!(
        ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).unwrap(),
        DenoiseOn::Card
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    // Its own tile past the whole card: the engine lets go before the
    // smaller tiles are judged (0.8 and 0.4 let go: room at 384).
    let (mut ai, calls) = denoiser_on_card(8 * GIB / 10, 4 * GIB / 10);
    ai.card_by_test = Some(Some(4 * GIB));
    assert_eq!(
        ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 1024)
            .unwrap(),
        DenoiseOn::Tile(384)
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    // Its own sessions given back there too (0.4 of them).
    let (mut ai, calls) = denoiser_on_card(8 * GIB / 10, 0);
    ai.card_by_test = Some(Some(4 * GIB));
    ai.freed_by_test = 4 * GIB / 10;
    assert_eq!(
        ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 1024)
            .unwrap(),
        DenoiseOn::Tile(384)
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    // A canceled export lets nothing go.
    let (mut ai, calls) = denoiser_on_card(GIB / 2, GIB);
    ai.set_patience(Some(Patience {
        tries: 1,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(|| true),
    }));
    assert!(ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).is_err());
    assert_eq!(calls.load(Ordering::Relaxed), 0);
}

/// The learned denoiser short at every tile is said too small for
/// the card only where its least tile (256, 0.95 GiB) is past what
/// the card offers too, in an export's ask as in a develop's.
#[test]
fn a_denoiser_past_the_cards_offer_at_every_tile_is_said_too_small() {
    // Short of 512's 1.95 is past these whole cards: the free figure
    // said is as the ladder leaves it.
    let said = "GiB free, short of the 1.9 GiB the learned denoiser at a tile of 512 needs";
    for patient in [false, true] {
        let refused = |offer: Option<u64>| {
            let (mut ai, _) = denoiser_on_card(GIB / 2, GIB / 10);
            ai.card_by_test = Some(Some(offer.map_or(GIB, |o| o + GIB / 10)));
            ai.offer_by_test = offer;
            if patient {
                ai.set_patience(Some(Patience {
                    tries: 1,
                    wait: std::time::Duration::ZERO,
                    canceled: Arc::new(|| false),
                }));
            }
            ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512)
                .expect_err("refused")
                .0
        };
        let small = format!("{said}; this card is too small for it");
        let why = refused(Some(9 * GIB / 10));
        assert!(why.ends_with(&small), "{why}");
        // Its own tile is past 1.5 GiB, its least is not.
        let busy = format!("{said}; another program may be using it");
        let why = refused(Some(15 * GIB / 10));
        assert!(why.ends_with(&busy), "{why}");
        let why = refused(None);
        assert!(why.ends_with(&busy), "{why}");
    }
}

/// A patient walk (an export) short of the denoiser's tile runs at a
/// smaller one at once, waiting for nothing; short at every tile, it
/// waits its tries once, at the smallest, and is refused.
#[test]
fn an_export_short_of_the_denoisers_tile_runs_at_a_smaller_one() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu]);
    ai.free_memory_by_test = Some(18 * GIB / 10);
    let looked = Arc::new(AtomicUsize::new(0));
    let counted = looked.clone();
    ai.set_patience(Some(Patience {
        tries: 3,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            false
        }),
    }));
    let waits = waits_by_test();
    assert_eq!(
        ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).unwrap(),
        DenoiseOn::Tile(384)
    );
    // A smaller tile fits: no wait, nothing met.
    assert_eq!(waits_by_test(), waits, "no wait");
    assert_eq!(looked.load(Ordering::SeqCst), 0);
    assert!(ai.take_short().is_none());
    assert!(!ai.hit_short() && !ai.short_failed());
    // Short at every tile: it waits its tries at the smallest, then
    // is refused at its own, a failure met for the set.
    ai.free_memory_by_test = Some(GIB / 2);
    let short = ai
        .denoise_room_at(&greycard_ai::DENOISE_BEST, 512)
        .expect_err("refused");
    assert_eq!(waits_by_test(), waits + 2);
    assert!(short.0.contains("at a tile of 512"), "{short}");
    assert!(ai.hit_short() && ai.short_failed());
    // The next ask of the walk waits for nothing.
    assert!(ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).is_err());
    assert_eq!(waits_by_test(), waits + 2, "once a set");
}

/// A removal refused for the card leaves its need and the card's
/// free memory for the window's word on it, taken once.
#[test]
fn a_refused_removal_leaves_its_figures() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(33);
    let region = patch.region(image.width, image.height).unwrap();
    let mut ai = on_card(2 * GIB, 0);
    assert!(matches!(
        ai.fill(&patch, &region, &image),
        Err(NoFill::Failed(_))
    ));
    assert!(ai.short_failed());
    assert_eq!(
        ai.take_short_figures(),
        Some((remove_needs(512, false), 2 * GIB))
    );
    assert_eq!(ai.take_short_figures(), None);
}

/// A set whose frames are short of the card by what the engine's
/// own working sets hold, as issue 130's 4 GB card, never waits:
/// each frame lets go of the sets its walk made again before any
/// wait, the learned denoiser runs at its own tile, and a removal
/// is made.
#[test]
fn a_set_short_by_the_engines_own_sets_never_waits() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let patience = || {
        Some(Patience {
            tries: PATIENT_TRIES,
            wait: std::time::Duration::ZERO,
            canceled: Arc::new(|| false),
        })
    };
    let waits = waits_by_test();
    let (mut ai, calls) = denoiser_on_card(18 * GIB / 10, 0);
    let c = calls.clone();
    ai.set_card_release(Some(Box::new(move || {
        c.fetch_add(1, Ordering::Relaxed);
        vec![("the sharpen's working set", 12 * GIB / 10)]
    })));
    for _ in 0..3 {
        ai.free_memory_by_test = Some(18 * GIB / 10);
        ai.set_patience(patience());
        assert_eq!(
            ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).unwrap(),
            DenoiseOn::Card
        );
        assert!(!ai.hit_short() && !ai.short_failed());
    }
    // A card a smaller tile fits: no wait either.
    ai.set_card_release(None);
    for _ in 0..3 {
        ai.free_memory_by_test = Some(18 * GIB / 10);
        ai.set_patience(patience());
        assert_eq!(
            ai.denoise_room_at(&greycard_ai::DENOISE_BEST, 512).unwrap(),
            DenoiseOn::Tile(384)
        );
    }
    assert_eq!(calls.load(Ordering::Relaxed), 3, "let go each frame");
    let image = WorkingImage::new(200, 100);
    let mut ai = on_card(2 * GIB, 0);
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    ai.set_card_release(Some(Box::new(move || {
        c.fetch_add(1, Ordering::Relaxed);
        vec![("the sharpen's working set", 5 * GIB)]
    })));
    for i in 0..3 {
        ai.free_memory_by_test = Some(2 * GIB);
        ai.set_patience(patience());
        let patch = remove_patch(50 + i);
        let region = patch.region(image.width, image.height).unwrap();
        ai.fill(&patch, &region, &image).expect("made");
        assert!(!ai.hit_short() && !ai.short_failed());
    }
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    assert_eq!(waits_by_test(), waits, "no waits");
}

/// A removal refused by this round's own ask is said with its
/// refusal's figure though the card freed a little since; one asked
/// in no round says it only while the refusal holds.
#[test]
fn a_refusal_just_met_is_said_whatever_the_card_frees_after() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(63);
    let region = patch.region(image.width, image.height).unwrap();
    let mut ai = on_card(2 * GIB, 0);
    assert!(matches!(
        ai.fill(&patch, &region, &image),
        Err(NoFill::Failed(_))
    ));
    ai.free_memory_by_test = Some(2 * GIB + (10 << 20));
    let retouch = retouch_of(&patch);
    let ids = [patch.id];
    let said = vec![(
        patch.name(),
        remove_needs(512, false),
        2 * GIB,
        false,
        false,
    )];
    assert_eq!(
        ai.card_shorts(&retouch, Some(&ids), &ids, &[patch.name()]),
        said
    );
    assert!(ai.card_shorts(&retouch, Some(&ids), &[], &[]).is_empty());
    ai.free_memory_by_test = Some(2 * GIB);
    assert_eq!(ai.card_shorts(&retouch, Some(&ids), &[], &[]), said);
    assert!(
        ai.card_shorts(&retouch, Some(&ids), &ids, &[]).is_empty(),
        "asked again"
    );
}

/// An export's learned mask short of the card goes to the CPU as it
/// always did: the engine's sets are not let go for it.
#[test]
fn an_exports_mask_lets_nothing_go() {
    use std::sync::atomic::Ordering;
    let (mut ai, released, _) = mask_on_card(GIB, vec![("the sharpen's working set", 8 * GIB)]);
    ai.set_patience(Some(Patience {
        tries: 1,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(|| false),
    }));
    ai.set_cpu_fallback(true);
    assert!(ai.mask_room(MaskModel::People).is_ok());
    assert!(ai.masks_on_cpu());
    assert_eq!(released.load(Ordering::Relaxed), 0);
}

/// A removal on a card under the remove's need is refused for the
/// card before its model is asked for: not downloaded, it is still
/// the card that is said, and nothing is offered.
#[test]
fn a_card_under_the_need_is_said_before_a_missing_model() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(62);
    let region = patch.region(image.width, image.height).unwrap();
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.card_by_test = Some(Some(4 * GIB));
    assert!(matches!(
        ai.fill(&patch, &region, &image),
        Err(NoFill::Card { need, have }) if need == remove_needs(512, false) && have == 4 * GIB
    ));
}

/// A removal on a card whose whole memory is under the remove's need
/// is refused at once with the need and the card, before any
/// give-back or release, and the worker is not told to give the
/// card back.
#[test]
fn a_removal_past_the_whole_card_is_refused_at_once() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(61);
    let region = patch.region(image.width, image.height).unwrap();
    let mut ai = on_card(2 * GIB, GIB);
    ai.card_by_test = Some(Some(4 * GIB));
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    ai.set_card_release(Some(Box::new(move || {
        c.fetch_add(1, Ordering::Relaxed);
        Vec::new()
    })));
    assert!(matches!(
        ai.fill(&patch, &region, &image),
        Err(NoFill::Card { need, have }) if need == remove_needs(512, false) && have == 4 * GIB
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 0, "nothing let go");
    assert!(!ai.take_fill_short(), "nothing given back");
    assert!(!ai.short_failed());
    // A card the remove fits: asked as ever.
    ai.card_by_test = Some(Some(8 * GIB));
    assert!(matches!(
        ai.fill(&patch, &region, &image),
        Err(NoFill::Failed(_))
    ));
    assert!(ai.take_fill_short());
}

/// No session is dropped to give the card back while a merge runs.
#[test]
fn a_merge_holds_the_give_back() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(14);
    let region = patch.region(image.width, image.height).unwrap();
    let mut ai = on_card(8 * GIB, GIB);
    ai.fill(&patch, &region, &image).expect("made");
    let merge = MergeRunning::new();
    assert!(!give_back_card(&mut [&mut ai], true));
    assert!(ai.holds_sessions());
    drop(merge);
    assert!(give_back_card(&mut [&mut ai], true));
}

/// After a fill's model ran, the sessions are kept while the card
/// has the floor and the margin free with them held, given back
/// under it, and given back whatever it has when forced.
#[test]
fn the_sessions_are_kept_while_the_card_has_room() {
    let image = WorkingImage::new(200, 100);
    let patch = Patch {
        remove: false,
        ..remove_patch(15)
    };
    let region = patch.region(image.width, image.height).unwrap();
    let room = KEEP_FLOOR + CARD_MARGIN;
    let mut ai = on_card(room + GIB, GIB);
    ai.fill(&patch, &region, &image).expect("made");
    assert!(give_back_due(&[&ai]));
    assert!(!give_back_card(&mut [&mut ai], false));
    assert!(ai.holds_sessions());
    // Asked once a fill: not again until another runs.
    assert!(!give_back_due(&[&ai]));
    // Under the floor, the next run's give-back lets them go.
    let mut short = on_card(room - TENTH_GIB, GIB);
    short.fill(&patch, &region, &image).expect("made");
    assert!(give_back_card(&mut [&mut short], false));
    assert!(!short.holds_sessions());
    // Forced, with room, they go all the same.
    assert!(give_back_card(&mut [&mut ai], true));
    assert!(!ai.holds_sessions());
}

/// A count of the fills ahead does not ask the card: a fill it is
/// short of is counted, nothing is given back, nothing waits, and
/// the worker is not told; the run asks, and gives back.
#[test]
fn a_count_never_gives_the_card_back() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(15);
    let retouch = Retouch {
        enabled: true,
        patches: vec![patch.clone()],
    };
    let mut ai = on_card(6 * GIB, 4 * GIB);
    ai.set_patience(Some(Patience {
        tries: 3,
        wait: std::time::Duration::ZERO,
        canceled: Arc::new(|| panic!("a count waited")),
    }));
    assert_eq!(ai.fills_unmade_ids(&retouch, &image), [15]);
    assert!(ai.holds_sessions(), "nothing given back by a count");
    assert!(!ai.take_fill_short());
    let region = patch.region(image.width, image.height).unwrap();
    ai.set_patience(None);
    ai.fill(&patch, &region, &image)
        .expect("made once given back");
    assert!(!ai.holds_sessions());
}

/// A short's flags say which kind it was, and go when the next
/// develop round, or a new patience, clears them.
#[test]
fn the_shorts_are_taken_where_their_job_ends() {
    let mut ai = on_card(GIB, 0);
    assert!(ai.mask_room(MaskModel::People).is_err());
    assert!(!ai.take_fill_short(), "a mask's short is not a fill's");
    assert!(ai.take_mask_short());
    assert!(ai.mask_room(MaskModel::People).is_err());
    ai.clear_shorts();
    assert!(!ai.take_mask_short());
    assert!(ai.take_short().is_none());
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(16);
    let region = patch.region(image.width, image.height).unwrap();
    assert!(ai.fill(&patch, &region, &image).is_err());
    ai.set_patience(None);
    assert!(!ai.take_fill_short());
}

/// The lock a merge and a give-back share, as the editor runs it: no
/// give-back while a merge holds it, from another thread too, and
/// both taken after a give-back's panic poisoned it.
#[test]
fn a_give_back_waits_for_no_merge_on_the_lock() {
    static LOCK: std::sync::RwLock<()> = std::sync::RwLock::new(());
    let merge = merge_hold(&LOCK);
    assert!(give_back_hold(&LOCK).is_none());
    let elsewhere = std::thread::spawn(|| give_back_hold(&LOCK).is_none());
    assert!(elsewhere.join().unwrap());
    drop(merge);
    let held = give_back_hold(&LOCK).expect("no merge");
    assert!(give_back_hold(&LOCK).is_none(), "one give-back at a time");
    drop(held);
    let _ = std::thread::spawn(|| {
        let _held = give_back_hold(&LOCK);
        panic!("a give-back panicked");
    })
    .join();
    assert!(LOCK.is_poisoned());
    let merge = merge_hold(&LOCK);
    assert!(give_back_hold(&LOCK).is_none());
    drop(merge);
    assert!(give_back_hold(&LOCK).is_some());
}

/// A test's window: each lend lends `bytes` and lets go of `gone` for
/// good, and its lends and takes back are counted.
#[derive(Default)]
struct TestWindow {
    bytes: u64,
    gone: u64,
    lent: std::sync::atomic::AtomicUsize,
    back: std::sync::atomic::AtomicUsize,
}

impl TestWindow {
    fn of(bytes: u64) -> Arc<Self> {
        Arc::new(Self {
            bytes,
            ..Self::default()
        })
    }

    /// Its lends and takes back so far.
    fn counts(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering;
        (
            self.lent.load(Ordering::Relaxed),
            self.back.load(Ordering::Relaxed),
        )
    }
}

impl WindowCard for TestWindow {
    fn lend(&self) -> crate::ai::WindowLent {
        self.lent.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        crate::ai::WindowLent {
            lent: vec![("the developed picture", self.bytes)],
            let_go: vec![("the Original's pictures", self.gone)],
        }
    }

    fn take_back(&self) {
        self.back.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A test's Ai on a card with 5.9 GiB free, the engine letting go of
/// 0.2 GiB of its sets, and `window` set: short of a cold removal at
/// 512 (6.3 GiB) by 0.2 after the engine's sets, as issue 310's 8 GB
/// card was.
fn short_by_the_window(window: Option<Arc<TestWindow>>) -> Ai {
    let mut ai = on_card(59 * GIB / 10, 0);
    ai.set_card_release(Some(Box::new(|| {
        vec![("the sharpen's working set", 2 * GIB / 10)]
    })));
    ai.set_window_card(window.map(|w| w as Arc<dyn WindowCard>));
    ai
}

/// Short still once the engine has let go of its sets, a removal has
/// the window lend its pictures, and is made. The loan is held across
/// the removals after it, which do not lend again, until the worker
/// ends it; then the card's figure is as it was, and a removal short
/// again lends again. With no window it is refused as before.
#[test]
fn the_window_lends_once_for_the_removals_after_it() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(71);
    let region = patch.region(image.width, image.height).unwrap();
    let window = TestWindow::of(35 * GIB / 100);
    let mut ai = short_by_the_window(Some(window.clone()));
    ai.fill(&patch, &region, &image)
        .expect("made once the window lent its pictures");
    assert_eq!(window.counts(), (1, 0), "lent, and held");
    assert!(ai.window_lent());
    assert!(!ai.take_fill_short() && ai.take_short().is_none());
    // The next removal of the round: the loan stands.
    let other = remove_patch(72);
    ai.fill(&other, &region, &image).expect("made");
    assert_eq!(window.counts(), (1, 0), "not lent again");
    ai.end_window_loan();
    assert_eq!(window.counts(), (1, 1), "taken back once");
    assert!(!ai.window_lent());
    // 5.9 and the release's 0.2, the loan given up again: the second
    // removal fit with the pictures lent, nothing let go for it.
    assert_eq!(ai.free_memory_by_test, Some(59 * GIB / 10 + 2 * GIB / 10));
    ai.end_window_loan();
    assert_eq!(window.counts(), (1, 1), "nothing lent, nothing taken back");
    // Short again: lent again.
    ai.free_memory_by_test = Some(59 * GIB / 10);
    let third = remove_patch(73);
    ai.fill(&third, &region, &image).expect("made");
    assert_eq!(window.counts(), (2, 1));
    // A window set anew takes the old one's pictures back.
    ai.set_window_card(None);
    assert_eq!(window.counts(), (2, 2));
    // No window: refused.
    let mut ai = short_by_the_window(None);
    assert!(matches!(
        ai.fill(&patch, &region, &image),
        Err(NoFill::Failed(_))
    ));
    assert!(ai.take_fill_short());
}

/// The window takes its pictures back however the removals end:
/// refused for all it lent, failed in their model, or a panic
/// unwinding past the models; an export, patient, lends nothing,
/// canceled or not; nor does a removal that fits once the engine let
/// go, or a learned mask.
#[test]
fn the_window_takes_its_pictures_back_however_the_removals_end() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(73);
    let region = patch.region(image.width, image.height).unwrap();
    // Refused: 0.1 GiB lent is not enough.
    let window = TestWindow::of(GIB / 10);
    let mut ai = short_by_the_window(Some(window.clone()));
    assert!(matches!(
        ai.fill(&patch, &region, &image),
        Err(NoFill::Failed(_))
    ));
    assert_eq!(window.counts(), (1, 1), "refused, taken back at once");
    ai.end_window_loan();
    assert_eq!(window.counts(), (1, 1));
    // Failed in its model, after it began.
    let window = TestWindow::of(GIB / 2);
    let mut ai = short_by_the_window(Some(window.clone()));
    ai.fill_by_test = Some(-1.0);
    match ai.fill(&patch, &region, &image) {
        Err(NoFill::Failed(why)) => assert_eq!(why, "the model would not load"),
        other => panic!("{:?}", other.map(|(_, e)| e)),
    }
    ai.end_window_loan();
    assert_eq!(window.counts(), (1, 1), "failed, taken back");
    // A panic unwinding past the models with the loan held.
    let window = TestWindow::of(GIB / 2);
    let lent = window.clone();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut ai = short_by_the_window(Some(lent));
        ai.fill(&patch, &region, &image).expect("made");
        panic!("a removal's round");
    }));
    assert!(unwound.is_err());
    assert_eq!(window.counts(), (1, 1), "taken back on the unwind");
    // An export, patient: it waits, it does not lend.
    for canceled in [false, true] {
        let window = TestWindow::of(GIB / 2);
        let mut ai = short_by_the_window(Some(window.clone()));
        ai.set_patience(Some(Patience {
            tries: 1,
            wait: std::time::Duration::ZERO,
            canceled: Arc::new(move || canceled),
        }));
        assert!(ai.fill(&patch, &region, &image).is_err());
        assert_eq!(window.counts(), (0, 0), "canceled {canceled}");
    }
    // Room enough once the engine let go: the window is not asked.
    let window = TestWindow::of(GIB / 2);
    let mut ai = short_by_the_window(Some(window.clone()));
    ai.free_memory_by_test = Some(62 * GIB / 10);
    ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(window.counts(), (0, 0));
    // A learned mask short of the card never asks the window.
    let window = TestWindow::of(GIB / 2);
    let (mut ai, _, _) = mask_on_card(GIB, vec![]);
    ai.set_window_card(Some(window.clone()));
    assert!(ai.mask_room(MaskModel::People).is_ok(), "on the CPU");
    assert_eq!(window.counts(), (0, 0));
}

/// A refusal with the window's pictures lent records the card as it
/// will be once they are back, and says that figure: once they are,
/// a card that freed a little since asks again, where a refusal that
/// counted the lent pictures as free would wait for more than they hold
/// to free elsewhere.
#[test]
fn a_refusal_under_the_loan_is_judged_with_the_pictures_back() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(75);
    let region = patch.region(image.width, image.height).unwrap();
    let window = TestWindow::of(GIB / 10);
    let mut ai = short_by_the_window(Some(window.clone()));
    // 5.9, 0.2 released, 0.1 lent: 6.2 free, refused.
    assert!(ai.fill(&patch, &region, &image).is_err());
    let restored = 59 * GIB / 10 + 2 * GIB / 10;
    let need = remove_needs(512, false);
    assert_eq!(ai.take_short_figures(), Some((need, restored)));
    let (_, _, at, ..) = &ai.refused[&patch.id];
    assert_eq!(*at, restored, "the refusal's own figure");
    // Too little lent: taken back at once, not left over the refusal.
    assert!(!ai.window_lent());
    assert_eq!(window.counts(), (1, 1));
    assert_eq!(ai.free_memory_by_test, Some(restored));
    // Nothing freed since: refused as it is, nothing asked or lent.
    ai.clear_shorts();
    assert!(ai.fill(&patch, &region, &image).is_err());
    assert_eq!(window.counts(), (1, 1));
    // A little freed elsewhere, less than the pictures hold: asked
    // again, and made once the engine lets go again.
    ai.free_memory_by_test = Some(restored + GIB / 20);
    ai.clear_shorts();
    ai.fill(&patch, &region, &image).expect("asked again");
}

/// What the window lets go of for good (the Original's pictures) helps
/// the removal but is not the loan's: the card's figure with the
/// pictures back, what a refusal records, keeps it.
#[test]
fn what_the_window_lets_go_for_good_is_not_the_loans() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(78);
    let region = patch.region(image.width, image.height).unwrap();
    let window = Arc::new(TestWindow {
        bytes: GIB / 20,
        gone: GIB / 10,
        ..TestWindow::default()
    });
    let mut ai = short_by_the_window(Some(window.clone()));
    // 5.9, 0.2 released, 0.05 lent, 0.1 gone: 6.25, refused.
    assert!(ai.fill(&patch, &region, &image).is_err());
    let kept = 59 * GIB / 10 + 2 * GIB / 10 + GIB / 10;
    assert_eq!(ai.take_short_figures().map(|(_, at)| at), Some(kept));
    assert_eq!(window.counts(), (1, 1));
    assert_eq!(ai.free_memory_by_test, Some(kept));
}

/// A lend that lends nothing (an answer past the wait, or nothing to
/// lend) is taken back at once, not held over the removals after it,
/// and a removal short again asks again.
#[test]
fn a_lend_of_nothing_is_not_held() {
    let image = WorkingImage::new(200, 100);
    let region = remove_patch(79).region(image.width, image.height).unwrap();
    let window = TestWindow::of(0);
    let mut ai = short_by_the_window(Some(window.clone()));
    assert!(ai.fill(&remove_patch(79), &region, &image).is_err());
    assert!(!ai.window_lent());
    assert_eq!(window.counts(), (1, 1));
    // The card as it was: the engine's sets made again, and let go.
    ai.free_memory_by_test = Some(59 * GIB / 10);
    assert!(ai.fill(&remove_patch(80), &region, &image).is_err());
    assert_eq!(window.counts(), (2, 2), "asked again");
}

/// A removal refused under a loan the one before it took is still said
/// short of the card while the loan stands: its figure is the one with
/// the pictures back, and the card's own figure is read the same way.
#[test]
fn a_refusal_under_the_loan_is_said_while_it_stands() {
    let image = WorkingImage::new(200, 100);
    let first = remove_patch(76);
    let second = remove_patch(77);
    let region = first.region(image.width, image.height).unwrap();
    let window = TestWindow::of(5 * GIB / 10);
    let mut ai = short_by_the_window(Some(window.clone()));
    ai.fill(&first, &region, &image).expect("made, lent");
    assert!(ai.window_lent());
    // Something else took a GiB meanwhile: the next is refused.
    *ai.free_memory_by_test.as_mut().unwrap() -= GIB;
    assert!(ai.fill(&second, &region, &image).is_err());
    assert!(ai.window_lent(), "the loan stands for the round");
    let mut retouch = retouch_of(&first);
    retouch.patches.push(second.clone());
    let ids = [second.id];
    let shorts = ai.card_shorts(&retouch, Some(&ids), &[], &[]);
    assert_eq!(
        shorts.iter().map(|s| s.0.clone()).collect::<Vec<_>>(),
        [second.name()]
    );
}

/// Refused with what other programs hold (the heap less the budget)
/// too little to cover the rest, the removal is said short of
/// greycard's own memory, and its refusal says so to the window; with
/// them holding enough that closing them would cover it, or the budget
/// not known, another program is named, as before. A UNet held, whose
/// need leaves it out while the free figure counts it, is judged the
/// same. The budget is a test's own, apart from the most offered.
#[test]
fn a_removal_short_of_greycards_own_memory_says_so() {
    let image = WorkingImage::new(200, 100);
    let patch = remove_patch(74);
    let region = patch.region(image.width, image.height).unwrap();
    let refused = |budget: Option<u64>, held: bool, free: u64| {
        let mut ai = short_by_the_window(Some(TestWindow::of(GIB / 10)));
        ai.free_memory_by_test = Some(free);
        ai.card_by_test = Some(Some(8 * GIB));
        ai.budget_by_test = budget;
        ai.offer_by_test = Some(8 * GIB);
        if held {
            ai.unet_held_by_test = Some(true);
        }
        let why = match ai.fill(&patch, &region, &image) {
            Err(NoFill::Failed(why)) => why,
            other => panic!("{:?}", other.map(|(_, e)| e)),
        };
        (why, ai)
    };
    let free = 59 * GIB / 10;
    // 5.9 and the engine's 0.2: the window's 0.1 is back once it is
    // found too little.
    let said = "the card has 6.1 GiB free, short of the 6.3 GiB a removal at 512 needs";
    // The budget the whole heap: no other program holds any of it.
    let (why, mut ai) = refused(Some(8 * GIB), false, free);
    assert_eq!(why, format!("{said}; greycard holds the rest"));
    assert!(ai.short_was_ours());
    let ids = [patch.id];
    let shorts = ai.card_shorts(&retouch_of(&patch), Some(&ids), &[], &[patch.name()]);
    assert_eq!(shorts.len(), 1);
    assert!(shorts[0].3, "the window is told it is ours");
    // Refused as it is, said again: still ours.
    ai.end_window_loan();
    ai.clear_shorts();
    assert!(ai.fill(&patch, &region, &image).is_err());
    assert!(ai.short_was_ours());
    // Others hold 1.0 GiB: closing them would cover the 0.1.
    let (why, ai) = refused(Some(7 * GIB), false, free);
    assert_eq!(why, format!("{said}; another program may be using it"));
    assert!(!ai.short_was_ours());
    // Not known, though the most offered is: as before.
    let (why, ai) = refused(None, false, free);
    assert_eq!(why, format!("{said}; another program may be using it"));
    assert!(!ai.short_was_ours());
    assert_eq!(ai.card_budget(), None);
    assert_eq!(ai.card_offer(), Some(8 * GIB));
    // A UNet held: its need is the smaller, the free figure counts the
    // UNet. Others holding 2 GiB would cover it: another program's,
    // though the budget is past the need.
    let held = remove_needs(512, true);
    let low = held - 4 * GIB / 10;
    let (why, ai) = refused(Some(6 * GIB), true, low);
    assert!(why.ends_with("; another program may be using it"), "{why}");
    assert!(!ai.short_was_ours());
    let (why, ai) = refused(Some(8 * GIB), true, low);
    assert!(why.ends_with("; greycard holds the rest"), "{why}");
    assert!(ai.short_was_ours());
}

/// The one line a tester's log sends: the need, the free memory before
/// and after, what went, the budget against the card's heap, and the
/// end, who holds the rest judged on the figure after the give-back.
#[test]
fn the_give_back_is_said_in_one_line() {
    let given = [
        ("the models' sessions", None),
        ("the sharpen's working set", Some(9 * GIB / 10)),
        ("the developed picture", Some(34 * GIB / 100)),
    ];
    let need = remove_needs(512, false);
    assert_eq!(
        given_back_said(
            "a removal at 512",
            need,
            &given,
            (Some(5 * GIB), Some(62 * GIB / 10)),
            (Some(8 * GIB), Some(8 * GIB)),
            false
        ),
        "a removal at 512: needs 6.3 GiB; 5.0 GiB free before the give-back; given back: the models' sessions, the sharpen's working set 0.9 GiB, the developed picture 0.34 GiB; 6.2 GiB free after; budget 8.0 GiB of the card's 8.0 GiB: short still by 0.1 GiB; greycard holds the rest"
    );
    assert!(
        given_back_said(
            "x",
            need,
            &given,
            (Some(62 * GIB / 10), Some(62 * GIB / 10)),
            (Some(7 * GIB), Some(8 * GIB)),
            false
        )
        .ends_with("; another program holds the rest, or the budget cannot say")
    );
    assert!(
        given_back_said("x", need, &given, (Some(5 * GIB), None), (None, None), true)
            .ends_with("not known free after; budget not known of the card's not known: begun")
    );
}

/// A removal whose window is past 2048, so it runs at 1024 alone, on a
/// card whose most offered (7.01 GiB of an 8 GB card's) is under
/// 1024's cold need (7.1) is refused from its window before any walk
/// asks the card (issue 310): too large for this card, the need and the
/// card's memory, not the free figure; nothing asked of the card,
/// nothing run, the fill not counted ahead, and the develop told it
/// with the card's figure. A window 512 may take down runs as before;
/// with no offer read yet, nothing is judged early.
#[test]
fn a_removal_too_large_for_the_card_is_refused_from_its_window() {
    let image = WorkingImage::new(6000, 4000);
    let big = Patch {
        radius: 0.12,
        ..remove_patch(81)
    };
    let region = big.region(image.width, image.height).unwrap();
    let offer = 701 * GIB / 100;
    let mut ai = cold_on(62 * GIB / 10);
    ai.card_by_test = Some(Some(8 * GIB));
    ai.offer_by_test = Some(offer);
    // The start's probe reads the card's budget once.
    ai.free_memory();
    let (window, _) = ai.window_of(&big, &region, &image);
    let long = window.width.max(window.height);
    assert!(long > 2048 && long <= 4096, "{window:?}");
    let need = remove_needs(1024, false);
    assert!(need > offer);
    let got = ai.fill_or_run(
        &big,
        &region,
        &image,
        |_| panic!("not begun"),
        &mut |_, _| {},
    );
    assert!(
        matches!(got, Err(NoFill::TooLarge { need: n, card }) if n == need && card == offer),
        "{got:?}"
    );
    assert!(!ai.take_fill_short() && ai.short_figures.is_none());
    assert!(ai.ran_at_by_test.is_empty() && ai.refused.is_empty());
    let retouch = retouch_of(&big);
    assert!(ai.fills_unmade_ids(&retouch, &image).is_empty());
    assert!(matches!(
        ai.why_unmade(&big, &region, &image),
        Some(NoFill::TooLarge { .. })
    ));
    let ids = [big.id];
    assert_eq!(
        ai.card_shorts(&retouch, Some(&ids), &[], &[]),
        [(big.name(), need, offer, false, true)]
    );
    // A window 512 may take it down to: judged by 512's need, which fits.
    let small = Window {
        x: 0,
        y: 0,
        width: 2000,
        height: 1500,
    };
    assert_eq!(ai.too_large_for_card(&big, small), None);
    // A first reading low, another program holding some of the card,
    // refuses nothing for good: the next judgment reads the card again,
    // and with the most offered now past the need it may fit.
    let mut low_first = cold_on(62 * GIB / 10);
    low_first.card_by_test = Some(Some(8 * GIB));
    low_first.offer_by_test = Some(69 * GIB / 10);
    low_first.free_memory();
    assert!(low_first.too_large_for_card(&big, window).is_some());
    low_first.offer_by_test = Some(75 * GIB / 10);
    assert_eq!(low_first.too_large_for_card(&big, window), None);
    // No budget read yet: left to the card's ask, as before.
    let mut unread = cold_on(62 * GIB / 10);
    unread.card_by_test = Some(Some(8 * GIB));
    unread.offer_by_test = Some(offer);
    assert_eq!(unread.too_large_for_card(&big, window), None);
}

/// The store followed to another folder drops the models' sessions, so
/// none holds the old folder's files; the same folder keeps them.
#[test]
fn sessions_go_when_the_store_followed_moves() {
    let _choice = greycard_ai::store::choose_user_folder_for_test(None);
    let mut ai = Ai::new();
    ai.depth_test_loaded = true;
    ai.follow_user_store();
    assert!(ai.depth_test_loaded, "nothing chosen since");
    greycard_ai::store::choose_user_folder(None);
    ai.follow_user_store();
    assert!(ai.depth_test_loaded, "the same folder");
    greycard_ai::store::choose_user_folder(Some(std::path::PathBuf::from("/nowhere/models")));
    ai.follow_user_store();
    assert!(!ai.depth_test_loaded);
}

/// What a test's card saw of a removal: each graph loaded, as it was,
/// and each let go.
type Seen = Arc<std::sync::Mutex<Vec<String>>>;

/// An Ai on a card with `free` bytes free, sessions kept holding `kept`
/// more, whose remove loads graphs with no model; as each graph named in
/// `takes` is loaded, that many bytes of the card are gone, for good.
fn loading_on(free: u64, kept: u64, takes: &[(&'static str, u64)]) -> (Ai, Seen) {
    let card = greycard_ai::remove::Machine {
        memory: Some(16 * GIB),
        unified: Some(false),
        source: None,
    };
    loading_as(card, free, kept, takes, false)
}

/// [`loading_on`] with the remove `machine` chooses; with `back`, what a
/// graph took comes back as it is let go.
fn loading_as(
    machine: greycard_ai::remove::Machine,
    free: u64,
    kept: u64,
    takes: &[(&'static str, u64)],
    back: bool,
) -> (Ai, Seen) {
    use greycard_ai::remove::Remove;
    use std::sync::atomic::{AtomicU64, Ordering};
    struct Loaded(String, Seen, u64, Arc<AtomicU64>);
    impl Drop for Loaded {
        fn drop(&mut self) {
            self.1.lock().unwrap().push(format!("{} let go", self.0));
            self.3.fetch_sub(self.2, Ordering::Relaxed);
        }
    }
    let mut ai = on_card(free, kept);
    ai.unet_held_by_test = Some(false);
    let gone = Arc::new(AtomicU64::new(0));
    ai.held_by_test = Some(gone.clone());
    let seen = Seen::default();
    let (log, takes) = (seen.clone(), takes.to_vec());
    ai.set_remove_by_test(
        Remove::for_test(Some(machine), true).loading_by_test(Arc::new(move |load| {
            let name = format!("{:?} at {}", load.part, load.size);
            log.lock().unwrap().push(name.clone());
            let took = takes.iter().find(|(at, _)| *at == name);
            let took = took.map_or(0, |(_, bytes)| *bytes);
            gone.fetch_add(took, Ordering::Relaxed);
            let returned = if back { took } else { 0 };
            Box::new(Loaded(name, log.clone(), returned, gone.clone()))
        })),
    );
    (ai, seen)
}

/// A flat middle grey, and a removal in it whose window runs at 1024.
fn large_removal(id: u64) -> (WorkingImage, Patch, Arc<Region>) {
    let mut image = WorkingImage::new(3000, 2000);
    image.data.fill(0.18);
    let patch = Patch {
        radius: 0.15,
        ..remove_patch(id)
    };
    let region = patch.region(image.width, image.height).unwrap();
    (image, patch, region)
}

fn whole_run(size: usize) -> Vec<String> {
    ["Encoder", "Unet", "Decoder"]
        .iter()
        .flat_map(|p| [format!("{p} at {size}"), format!("{p} at {size} let go")])
        .collect()
}

/// The card has a removal's need when it is checked, and another program
/// takes some of it as the encoder is loaded: the UNet is not loaded,
/// the encoder is let go, and the removal is refused in the words of the
/// check before it, not remembered as failed. The worker then gives the
/// card back and asks again, and with the memory still gone it runs at
/// 512, or at 1024 with it back.
#[test]
fn a_card_short_by_the_unets_load_refuses_the_removal() {
    let (image, patch, region) = large_removal(71);
    let (mut ai, seen) = loading_on(77 * GIB / 10, 0, &[("Encoder at 1024", 12 * GIB / 10)]);
    match ai.fill(&patch, &region, &image) {
        Err(NoFill::Failed(why)) => assert_eq!(
            why,
            "the card has 6.5 GiB free, short of the 7.1 GiB a removal at 1024 needs; another program may be using it"
        ),
        other => panic!("{:?}", other.map(|(_, e)| e)),
    }
    assert_eq!(
        *seen.lock().unwrap(),
        ["Encoder at 1024", "Encoder at 1024 let go"]
    );
    assert!(ai.failed_before(&patch, &region, &image).is_none());
    assert!(!ai.fill_kept(&patch, &region, &image));
    assert!(ai.asks_again_at_512(&patch));
    assert!(ai.take_short().is_some());
    assert_eq!(
        ai.take_short_figures().map(|(need, _)| need),
        Some(remove_needs(1024, false))
    );
    // As the worker does after a round (`ask_fills_again`).
    assert!(ai.take_fill_short() && ai.card_given_back());
    ai.clear_shorts();
    seen.lock().unwrap().clear();
    let (_, engine) = ai.fill(&patch, &region, &image).expect("made at 512");
    assert_eq!(engine, Engine::Remove);
    assert_eq!(*seen.lock().unwrap(), whole_run(512));
    assert!(ai.take_stepped_down());
}

/// At its last ask at 1024, a removal the card falls short of while it
/// runs goes to 512 there and then, where the card has the room, with
/// nothing said refused; short of 512 too, it is refused at 512.
#[test]
fn a_last_ask_short_by_the_unets_load_runs_at_512() {
    let (image, patch, region) = large_removal(72);
    let (mut ai, seen) = loading_on(77 * GIB / 10, 0, &[("Encoder at 1024", 12 * GIB / 10)]);
    ai.set_fill_fallback(true);
    ai.fill(&patch, &region, &image).expect("made at 512");
    let mut ran = vec![
        "Encoder at 1024".to_string(),
        "Encoder at 1024 let go".to_string(),
    ];
    ran.extend(whole_run(512));
    assert_eq!(*seen.lock().unwrap(), ran);
    assert!(!ai.take_fill_short() && ai.take_short().is_none());
    assert!(!ai.short_failed() && ai.refused.is_empty());
    assert!(ai.take_stepped_down());
    let (mut ai, _) = loading_on(77 * GIB / 10, 0, &[("Encoder at 1024", 2 * GIB)]);
    ai.set_fill_fallback(true);
    match ai.fill(&patch, &region, &image) {
        Err(NoFill::Failed(why)) => assert!(why.contains("a removal at 512"), "{why}"),
        other => panic!("{:?}", other.map(|(_, e)| e)),
    }
    assert!(ai.take_fill_short());
}

/// With the memory still there at each load, the three graphs are
/// loaded and let go in turn, as before, and what the session keeps
/// stays; and where the card does not say what is free, the same,
/// whatever is taken.
#[test]
fn a_card_with_room_or_unknown_loads_every_graph() {
    let (image, patch, region) = large_removal(73);
    let (mut ai, seen) = loading_on(77 * GIB / 10, GIB, &[]);
    let (_, engine) = ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(engine, Engine::Remove);
    assert_eq!(*seen.lock().unwrap(), whole_run(1024));
    assert!(ai.holds_sessions() && ai.freed_by_test == GIB);
    assert!(ai.take_short().is_none() && !ai.take_stepped_down());
    let (mut ai, seen) = loading_on(0, GIB, &[("Encoder at 1024", 9 * GIB)]);
    ai.free_memory_by_test = None;
    ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(*seen.lock().unwrap(), whole_run(1024));
    assert_eq!(ai.freed_by_test, GIB);
}

/// Short at the UNet's load, what the models keep is given back first,
/// this one's and those lent for the round, and the removal goes on.
#[test]
fn a_give_back_at_the_unets_load_lets_the_removal_go_on() {
    let (image, patch, region) = large_removal(74);
    let takes = [("Encoder at 1024", 12 * GIB / 10)];
    let (mut ai, seen) = loading_on(77 * GIB / 10, GIB, &takes);
    ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(*seen.lock().unwrap(), whole_run(1024));
    assert_eq!(ai.freed_by_test, 0);
    assert!(ai.remove.is_some() && ai.removes_ran());
    assert!(ai.take_short().is_none() && !ai.take_fill_short());
    let (mut ai, seen) = loading_on(77 * GIB / 10, 0, &takes);
    ai.lend_others(vec![Some(on_card(0, GIB))]);
    ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(*seen.lock().unwrap(), whole_run(1024));
}

/// What the removal's own earlier graphs left in a context kept alive
/// is not a shortage: the next graph takes it up, and nothing is given
/// back for it. The decoder asks no more than its own.
#[test]
fn what_the_removal_took_itself_is_no_shortage() {
    let (image, patch, region) = large_removal(75);
    let (mut ai, seen) = loading_on(
        72 * GIB / 10,
        GIB,
        &[("Encoder at 1024", 3 * GIB), ("Unet at 1024", 3 * GIB)],
    );
    ai.budget_by_test = Some(8 * GIB);
    ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(*seen.lock().unwrap(), whole_run(1024));
    assert_eq!(ai.freed_by_test, GIB, "kept");
    // With no session but the removal's, 3 GiB is room for the decoder.
    let (mut ai, seen) = loading_on(72 * GIB / 10, 0, &[("Unet at 1024", 42 * GIB / 10)]);
    ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(*seen.lock().unwrap(), whole_run(1024));
}

/// A window past four times the remove's side, short at a later load,
/// is LaMa's, as where the card was short of it before it began.
#[test]
fn a_removal_past_four_short_by_a_load_is_lamas() {
    let mut image = WorkingImage::new(9000, 6000);
    image.data.fill(0.18);
    let patch = Patch {
        radius: 0.2,
        ..remove_patch(76)
    };
    let region = patch.region(image.width, image.height).unwrap();
    let (mut ai, seen) = loading_on(77 * GIB / 10, 0, &[("Encoder at 1024", 12 * GIB / 10)]);
    let (window, _) = ai.window_of(&patch, &region, &image);
    assert!(past_four(window), "{window:?}");
    let (_, engine) = ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(engine, Engine::Lama);
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert!(ai.take_short().is_none() && !ai.take_fill_short());
    assert!(ai.refused.is_empty());
}

/// What keeps ONNX Runtime's context may be out of sight: another
/// model's session beside an export's own models, or a merge's denoiser.
/// The buffers the UNet left there
/// are the removal's all the same: the decoder is not refused for them,
/// an export's patience is not spent, and nothing falls to 512.
#[test]
fn the_unets_buffers_kept_out_of_sight_refuse_no_decoder() {
    let (image, patch, region) = large_removal(77);
    let run = |set: &dyn Fn(&mut Ai)| {
        let (mut ai, seen) = loading_on(72 * GIB / 10, 0, &[("Unet at 1024", 66 * GIB / 10)]);
        ai.budget_by_test = Some(8 * GIB);
        set(&mut ai);
        ai.fill(&patch, &region, &image).expect("made");
        assert_eq!(*seen.lock().unwrap(), whole_run(1024));
        assert!(!ai.hit_short() && !ai.take_fill_short() && !ai.take_stepped_down());
    };
    let before = waits_by_test();
    run(&|ai| ai.set_patience(Some(Patience::of(1))));
    assert_eq!(waits_by_test(), before);
    {
        let _merge = MergeRunning::new();
        run(&|_| ());
    }
}

/// The first of a queue at 512 loads the UNet and holds it: its weights
/// are in use, so the decoder asks for its own beside them, 0.8 GiB with
/// the UNet's peak reached. Under it, beside a merge, where nothing can
/// be given back, it is loaded all the same, with nothing said short and
/// no export's wait; else the UNet is let go, for an export that met a
/// short before too, and with the context kept all the same its buffers
/// are the decoder's to take up.
#[test]
fn a_decoder_beside_the_unet_held_asks_for_its_own() {
    let mut image = WorkingImage::new(400, 300);
    image.data.fill(0.18);
    let patch = remove_patch(78);
    let region = patch.region(image.width, image.height).unwrap();
    let run = |free, export: bool| {
        let (mut ai, seen) = loading_on(free, 0, &[("Unet at 512", 58 * GIB / 10)]);
        ai.budget_by_test = Some(8 * GIB);
        ai.fills_queued(true);
        if export {
            ai.set_patience(Some(Patience::of(2)));
            ai.hit_short = true;
        }
        let made = ai.fill(&patch, &region, &image).map(|(_, e)| e);
        assert_eq!(made.expect("made"), Engine::Remove);
        assert!(!ai.take_fill_short() && ai.take_short().is_none());
        assert!(!ai.short_failed() && ai.refused.is_empty());
        assert_eq!(ai.hit_short(), export);
        assert_eq!(ai.patience.is_some(), export);
        let seen = seen.lock().unwrap().clone();
        assert_eq!(
            seen[..3],
            ["Encoder at 512", "Encoder at 512 let go", "Unet at 512"]
        );
        seen
    };
    let before = waits_by_test();
    for export in [false, true] {
        {
            let _merge = MergeRunning::new();
            // 0.6 GiB is short of the decoder's, 0.9 is not.
            for free in [64, 67] {
                assert_eq!(run(free * GIB / 10, export)[3], "Decoder at 512");
            }
        }
        assert_eq!(
            run(64 * GIB / 10, export)[3..5],
            ["Unet at 512 let go", "Decoder at 512"]
        );
    }
    assert_eq!(waits_by_test(), before);
}

/// The decoder whole at 1024 beside a UNet kept open, as only the
/// environment has it, asks the cold peak, more than the check before
/// the removal did: the UNet is let go for it, and beside a merge it is
/// loaded all the same. The UNet, before which
/// little has run, is still refused beside a merge.
#[test]
fn a_whole_decoder_beside_the_unet_kept_is_never_refused_for_it() {
    use greycard_ai::remove::{Load, Part, UNET_ON_CARD};
    let patch = remove_patch(82);
    let load = |part| Load {
        part,
        size: 1024,
        graph: 1024,
    };
    let ask = |part| {
        let mut ai = on_card(57 * GIB / 10, 0);
        ai.budget_by_test = Some(12 * GIB);
        ai.unet_by_test = Some((1024, UNET_ON_CARD));
        let began = ai.began();
        let room = ai.room_for_load(&patch, LARGE, load(part), began);
        (room, ai)
    };
    let (room, ai) = ask(Part::Decoder);
    assert!(room.is_ok() && ai.unet_by_test.is_none());
    let _merge = MergeRunning::new();
    let (room, mut ai) = ask(Part::Decoder);
    assert!(room.is_ok() && ai.unet_by_test.is_some());
    assert!(!ai.take_fill_short() && ai.take_short().is_none());
    assert!(ai.refused.is_empty());
    let (room, mut ai) = ask(Part::Unet);
    assert!(room.is_err() && ai.take_fill_short());
}

/// No load asks for the margin the removal's own check asked: on a card
/// that passed it by little, what another program takes under that
/// margin refuses nothing, and at the UNet's peak alone it loads.
#[test]
fn a_load_asks_for_the_peak_without_the_margin() {
    let (image, patch, region) = large_removal(80);
    for (free, takes) in [(72, 15), (76, 99)] {
        let (mut ai, seen) = loading_on(
            free * GIB / 10,
            0,
            &[("Encoder at 1024", takes * GIB / 100)],
        );
        ai.fill(&patch, &region, &image).expect("made");
        assert_eq!(*seen.lock().unwrap(), whole_run(1024));
    }
    assert_eq!(running_asks(1024, false, 0), 66 * TENTH_GIB);
    assert_eq!(running_asks(1024, false, 66 * TENTH_GIB), 0);
}

/// Falling to 512 while it runs, a removal's own leavings from 1024
/// count as its own: the check before a removal would refuse it for
/// them. Under the peak at 512 less those, it is refused.
#[test]
fn a_fall_to_512_counts_what_1024_left() {
    let patch = remove_patch(81);
    let began = Began {
        used: Some(GIB / 2),
        unet: false,
    };
    // Four GiB used now, 3.5 of them the removal's, of a budget another
    // program has cut.
    let asks = running_asks(512, false, 35 * GIB / 10);
    let at = |free: u64| {
        let mut ai = cold_on(free);
        ai.budget_by_test = Some(free + 4 * GIB);
        ai
    };
    assert!(at(asks).room_for_remove_at(&patch, LARGE, 512).is_err());
    assert!(at(asks).room_to_fall(&patch, LARGE, began).is_ok());
    let mut ai = at(asks - 1);
    let why = ai.room_to_fall(&patch, LARGE, began).unwrap_err();
    assert!(why.contains("a removal at 512"), "{why}");
    assert!(ai.take_fill_short());
}

/// A UNet held as the removal began and let go since leaves its weights
/// for the next graph, where the context keeps them; held since, they
/// are in use.
#[test]
fn a_held_unets_weights_are_taken_only_once_let_go() {
    use greycard_ai::remove::UNET_ON_CARD;
    let mut ai = cold_on(GIB);
    ai.budget_by_test = Some(7 * GIB);
    let taken = |ai: &Ai, unet, used| {
        ai.taken_since(Began {
            used: Some(used),
            unet,
        })
    };
    assert_eq!(taken(&ai, true, 6 * GIB), UNET_ON_CARD);
    assert_eq!(taken(&ai, false, GIB), 5 * GIB);
    ai.unet_by_test = Some((512, 0));
    assert_eq!(taken(&ai, true, 6 * GIB), 0);
    assert_eq!(taken(&ai, false, GIB), 5 * GIB - UNET_ON_CARD);
}

/// With all three kept open, a UNet refused beside the encoder and given
/// room by letting it go leaves nothing said refused on the removal made.
#[test]
fn room_made_by_the_removes_own_sessions_is_no_refusal() {
    let (image, patch, region) = large_removal(79);
    let machine = greycard_ai::remove::Machine {
        memory: Some(64 * GIB),
        unified: Some(true),
        source: None,
    };
    let takes = [("Encoder at 1024", 3 * GIB)];
    let (mut ai, seen) = loading_as(machine, 77 * GIB / 10, 0, &takes, true);
    ai.fill(&patch, &region, &image).expect("made");
    assert_eq!(
        seen.lock().unwrap()[..3],
        ["Encoder at 1024", "Encoder at 1024 let go", "Unet at 1024"]
    );
    assert!(!ai.take_fill_short() && ai.take_short().is_none());
    assert!(ai.refused.is_empty() && !ai.short_failed());
}

/// Sessions let go for an op that the card stayed short of stay when
/// they are loaded again, until what they gave would do beside what is
/// free, by more free or a smaller op, or another session is held too.
#[test]
fn a_let_go_that_did_not_help_an_op_is_not_made_again() {
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu]);
    let need = 5 * GIB - CARD_MARGIN;
    // Asked with `free` there, `after` once they went: whether they did.
    let mut ask = |need: u64, unet: bool, free: u64, after: u64| {
        ai.freed_by_test = GIB;
        ai.unet_by_test = unet.then_some((1024, GIB));
        set_free_by_test(Some(vec![Some(after)]));
        let went = ai.give_back_for_op(&mut [], need, free);
        set_free_by_test(None);
        assert_eq!(ai.holds_webgpu(), !went);
        assert_eq!(ai.unet_by_test.is_some(), unet && !went);
        went
    };
    assert!(ask(need, false, 2 * GIB, 3 * GIB), "not known yet");
    assert!(!ask(need, false, 2 * GIB, 3 * GIB), "a GiB is not enough");
    assert!(!ask(need + GIB, false, 2 * GIB, 3 * GIB), "nor for more");
    assert!(ask(need, true, 2 * GIB, 4 * GIB), "the UNet held too");
    assert!(!ask(need, false, 2 * GIB, 3 * GIB), "fewer give no more");
    assert!(ask(need - GIB, true, 2 * GIB, 4 * GIB), "a smaller op");
    assert!(ask(need, true, 2 * GIB, 4 * GIB), "it landed: forgotten");
    assert!(!ask(need, true, 2 * GIB, 4 * GIB));
    assert!(ask(need, true, 3 * GIB, 5 * GIB), "more free");
}

/// A removal refused for the card's room is asked again once an op of
/// the develop has had the sessions let go, as after every give-back.
#[test]
fn sessions_let_go_for_an_op_clear_a_removals_refusal() {
    let (image, patch, region) = large_removal(78);
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu]);
    let (window, _) = ai.window_of(&patch, &region, &image);
    ai.freed_by_test = GIB;
    ai.refused.insert(
        patch.id,
        (patch.clone(), window, GIB, 9 * GIB, "short".into(), false),
    );
    set_free_by_test(Some(vec![Some(3 * GIB)]));
    let went = ai.give_back_for_op(&mut [], GIB, 0);
    set_free_by_test(None);
    assert!(went && ai.refused.is_empty());
}

/// A denoise run ahead takes only what is free: at its own tile, or the
/// largest smaller one with the room, its weights counted while it is
/// not loaded, and beside another model's session with the floor to
/// spare. Short of all, or where the free figure is not known, it is
/// refused. Nothing is given back for it in any case, the engine's sets
/// stay, no short is left behind, and none begins beside a merge or a
/// UNet, held or being opened.
#[test]
fn a_denoise_run_ahead_takes_only_what_is_free() {
    use greycard_ai::DENOISE_BEST;
    let model = &DENOISE_BEST;
    let tile = greycard_ai::denoise::DEFAULT_TILE;
    let need = |t| denoise_needs_of(model, t) + DENOISE_WEIGHTS;
    let least = denoise_least(tile);
    let ask = |free: u64, freed: u64| {
        let (mut ai, calls) = denoiser_on_card(free, GIB);
        ai.freed_by_test = freed;
        let on = ai.denoise_ahead_room(model);
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert!(ai.take_short().is_none() && !ai.short_failed());
        assert_eq!(ai.freed_by_test, freed, "another model's kept");
        on
    };
    assert_eq!(ask(need(tile), 0), Ok(DenoiseOn::Card));
    assert_eq!(ask(need(least), 0), Ok(DenoiseOn::Tile(least)));
    assert!(ask(need(least) - 1, 0).is_err(), "to the byte");
    assert!(ask(need(least) - 1, GIB).is_err());
    assert!(ask(need(least) + KEEP_FLOOR - 1, GIB).is_err());
    assert_eq!(
        ask(need(least) + KEEP_FLOOR, GIB),
        Ok(DenoiseOn::Tile(least)),
        "beside another model's, with the floor to spare"
    );

    let unet = Err("the remove's model is open or being opened".to_string());
    let (mut ai, _) = denoiser_on_card(u64::MAX, GIB);
    ai.unet_by_test = Some((512, GIB));
    assert_eq!(ai.denoise_ahead_room(model), unet);
    assert!(ai.unet_by_test.is_some());
    ai.unet_by_test = None;
    greycard_ai::remove::while_unet_opens_by_test(|| {
        assert_eq!(ai.denoise_ahead_room(model), unet);
    });

    let merge = MergeRunning::new();
    assert_eq!(
        ai.denoise_ahead_room(model),
        Err("a merge runs".to_string())
    );
    drop(merge);
    assert!(ai.denoise_ahead_room(model).is_ok());
    ai.free_memory_by_test = None;
    set_free_by_test(Some(vec![None]));
    assert_eq!(
        ai.denoise_ahead_room(model),
        Err("the card's free memory is not known".to_string())
    );
    set_free_by_test(None);
}

/// While a run ahead is under way, not even the denoiser's own load,
/// short of the card, lets another model go; asked for by the open frame
/// it does, as it always has.
#[test]
fn a_run_ahead_lets_no_model_go_for_its_load() {
    let model = &greycard_ai::DENOISE_BEST;
    let (mut ai, _) = denoiser_on_card(0, 0);
    ai.freed_by_test = 8 * GIB;
    ai.unet_by_test = Some((512, GIB));
    let open_s = ai.ahead_begins(model);
    assert!(ai.denoise_small_load_room(model).is_err());
    ai.ahead_ends(open_s);
    assert_eq!(ai.freed_by_test, 8 * GIB);
    assert!(ai.unet_by_test.is_some());
    assert!(ai.denoise_small_load_room(model).is_ok());
    assert_eq!((ai.freed_by_test, ai.unet_by_test), (0, None));
}

/// An AMD card under Mesa has no free figure, whatever the kernel counts
/// of it for where a model's weights go: nothing is refused on it, taken
/// smaller, or judged by an offer, at any size, as before that count was
/// read. The same table on a card of 5.4 GiB free is refused in part, so
/// it is one that can be.
#[test]
fn a_card_with_no_free_figure_is_refused_nothing() {
    let refused = |free: Option<u64>| {
        set_free_by_test(Some(vec![free]));
        let mut no = Vec::new();
        for (_, model) in greycard_ai::DENOISERS
            .iter()
            .chain(greycard_ai::registry::XTRANS_DENOISERS)
        {
            for tile in [256, 384, 512, 1024] {
                if denoise_room(model, tile).is_err() {
                    no.push(format!("{} at {tile}", model.id));
                }
            }
        }
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
        let mut ask = |what: &str, need: u64| {
            if ai
                .room(what, &|_| need, &|_| None, false, false, false)
                .is_err()
            {
                no.push(what.to_string());
            }
        };
        for size in [512, 1024] {
            for held in [false, true] {
                ask(&format!("removal {size} {held}"), remove_needs(size, held));
            }
        }
        for (what, model) in [
            ("sky", MaskModel::Sky),
            ("subject", MaskModel::Subject),
            ("sam", MaskModel::Sam),
            ("people", MaskModel::People),
            ("depth", MaskModel::Depth),
        ] {
            ask(what, mask_needs(model));
        }
        assert_eq!(ai.card_budget(), None);
        if !op_fits(64 * GIB) {
            no.push("an op".into());
        }
        set_free_by_test(None);
        no
    };
    assert_eq!(refused(None), Vec::<String>::new());
    let some = refused(Some(54 * GIB / 10));
    assert!(some.iter().any(|w| w == "removal 1024 false") && some.iter().any(|w| w == "subject"));
    assert!(!some.iter().any(|w| w == "sky"));
}
