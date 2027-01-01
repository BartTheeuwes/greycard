use slint::Model;

use super::*;

/// The pool's making on the status line: said over an empty line
/// and over its own last word, taken off at its end while the line
/// still says it, and never over another's.
#[test]
fn the_making_is_said_over_its_own_word_and_never_over_another() {
    let app = crate::testing::window(0);
    let mut st = State::empty(Vec::new(), &app);
    use crate::thumbpool::Making;
    app.set_status("".into());
    app.set_grid_open(true);
    show_making(&app, &mut st, Making::Uncounted);
    assert_eq!(app.get_status(), "making thumbnails...");
    show_making(&app, &mut st, Making::Left(12));
    assert_eq!(app.get_status(), "making 12 thumbnails...");
    show_making(&app, &mut st, Making::Left(1));
    assert_eq!(app.get_status(), "making 1 thumbnail...");
    show_making(&app, &mut st, Making::Over);
    assert_eq!(app.get_status(), "");
    show_making(&app, &mut st, Making::Left(5));
    app.set_status("saved the filter as Dusk".into());
    show_making(&app, &mut st, Making::Left(4));
    assert_eq!(app.get_status(), "saved the filter as Dusk");
    show_making(&app, &mut st, Making::Over);
    assert_eq!(app.get_status(), "saved the filter as Dusk");
}

/// What the edit went without is still said once a develop lands:
/// the engine's denoise standing in for a model not fetched, and a
/// fill left as it was without a GPU, joined.
#[test]
fn what_the_edit_went_without_reaches_the_status_line() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    // Declined: the sheet that offers the model stays down.
    state
        .borrow_mut()
        .sheets
        .declined
        .push(greycard_ai::DENOISE_BALANCED.id);
    let status = land_develop(
        &app,
        &state,
        LearnedReport::Missing(&greycard_ai::DENOISE_BALANCED),
        FillReport {
            no_gpu: vec!["Fill 2".into()],
            ..FillReport::default()
        },
    );
    assert_eq!(
        status,
        "the engine's denoise until the model is fetched, \
         Fill 2 left as it was: the remove needs a GPU"
    );
    // Nothing to say on the next: an empty line.
    let status = land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    assert_eq!(status, "");
}

/// An edit that asks for the learned denoiser, developed where it did
/// not run (no ONNX Runtime beside the build), says so in the Noise
/// section on every develop that reports it, a kept one included,
/// in short words: the paths and the script are the log's, on the
/// section and on the status line both. A develop where it ran, or
/// one that does not ask for it, takes the words off.
#[test]
fn a_learned_denoiser_that_did_not_run_says_so_at_the_section() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    let off = "the AI features are off: no libonnxruntime.so beside greycard \
               (looked in /x/target/release); a build from source makes it with \
               scripts/ort-dylib.sh";
    let status = land_develop(
        &app,
        &state,
        LearnedReport::Failed(off.into()),
        FillReport::default(),
    );
    assert_eq!(app.get_learned_missed(), "learned: failed to run");
    assert_eq!(status, "learned denoise failed");
    // The next develop, past the base kept, reports the stand-in again
    // (the engine's `learned_report`): the section still says it.
    land_develop(
        &app,
        &state,
        LearnedReport::Failed(off.into()),
        FillReport::default(),
    );
    assert_eq!(app.get_learned_missed(), "learned: failed to run");
    // A model not fetched, and a mosaic without a network, likewise;
    // the card lost is the other hint's.
    land_develop(
        &app,
        &state,
        LearnedReport::Missing(&greycard_ai::DENOISE_FAST),
        FillReport::default(),
    );
    assert_eq!(app.get_learned_missed(), "learned: failed to run");
    assert_eq!(
        learned_missed(&LearnedReport::Unavailable("no version for it")),
        "learned: failed to run"
    );
    assert_eq!(
        learned_missed(&LearnedReport::Unavailable(
            greycard_engine::stages::OFF_CARD
        )),
        ""
    );
    // Its answer kept from a run, or the denoiser off, takes the words
    // off.
    land_develop(&app, &state, LearnedReport::Kept, FillReport::default());
    assert_eq!(app.get_learned_missed(), "");
    land_develop(
        &app,
        &state,
        LearnedReport::Failed(off.into()),
        FillReport::default(),
    );
    land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    assert_eq!(app.get_learned_missed(), "");
}

/// The learned denoiser on record as off this card rests its tiers
/// on a raw, with the section's hint; off the record, nothing rests; a
/// picture's section is left as it says.
#[test]
fn a_card_the_denoiser_lost_rests_its_tiers() {
    use crate::testing::{folder, state_for, window};
    assert_eq!(
        learned_unavailable(true),
        "learned: not on this graphics card"
    );
    assert_eq!(learned_unavailable(false), "");
    let app = window(1);
    let (_state, _worker) = state_for(&app, folder(1));
    app.set_raw_input(true);
    crate::ai::set_test_off_card(Some(true));
    show_learned_unavailable(&app);
    assert_eq!(
        app.get_learned_unavailable(),
        "learned: not on this graphics card"
    );
    crate::ai::set_test_off_card(Some(false));
    show_learned_unavailable(&app);
    assert_eq!(app.get_learned_unavailable(), "");
    app.set_raw_input(false);
    crate::ai::set_test_off_card(Some(true));
    show_learned_unavailable(&app);
    assert_eq!(app.get_learned_unavailable(), "");
    crate::ai::set_test_off_card(None);
}

/// The hint asks only what the process knows: a record that holds a
/// denoiser, not yet read, is not read on the window's thread, which
/// would load ONNX Runtime and name the adapter there.
#[test]
fn the_hint_never_reads_the_record_on_the_windows_thread() {
    use crate::testing::{folder, state_for, window};
    let app = window(1);
    let (_state, _worker) = state_for(&app, folder(1));
    let root = std::env::temp_dir().join(format!(
        "greycard-hint-no-read-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    crate::testing::remove_dir_retry(&root);
    let (here, build) = ("Test GPU|Vulkan|1.2.3", "b");
    // A tier on record for this card, written as a loss writes it,
    // through a held run of a model that is not one (so the
    // process's flag, which other tests read, stays as it is), then
    // named a tier in the file.
    greycard_ai::runtime::Held::new().put_off(&[greycard_ai::runtime::OnCard::new(
        &root,
        "hint-no-read",
        "h",
        here,
        build,
    )]);
    let path = greycard_ai::runtime::off_card_path(&root);
    let record = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        record.replace("hint-no-read", greycard_ai::DENOISE_FAST.id),
    )
    .unwrap();
    greycard_ai::runtime::set_test_here(Some((here, build)));
    greycard_ai::runtime::set_test_store(Some(&root));
    greycard_ai::runtime::read_store_again_for_tests();
    crate::ai::set_test_off_card(None);
    app.set_raw_input(true);
    let before = greycard_ai::runtime::here_asked_on_this_thread();
    show_learned_unavailable(&app);
    assert_eq!(
        greycard_ai::runtime::here_asked_on_this_thread(),
        before,
        "the window's thread asked for the card"
    );
    greycard_ai::runtime::set_test_store(None);
    greycard_ai::runtime::set_test_here(None);
    crate::testing::remove_dir_retry(&root);
}

/// Try again sits beside the hint, only where the card is why; a
/// press takes this card's entry off the record (another card's
/// stays), lets the tiers back on, and hint and button go.
#[test]
fn try_again_takes_this_cards_record_off_and_brings_the_tiers_back() {
    use crate::testing::{folder, state_for, window};
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    let root = std::env::temp_dir().join(format!("greycard-try-again-{}", std::process::id()));
    crate::testing::remove_dir_retry(&root);
    state.borrow_mut().develop.store = Some(greycard_ai::Store::at(&root));
    let (here, build) = ("Test GPU|Vulkan|1.2.3", "b");
    greycard_ai::runtime::set_test_here(Some((here, build)));
    let entry = |adapter| {
        greycard_ai::runtime::OnCard::new(
            &root,
            // Not a denoiser's id: the process's flag, which other
            // tests' workers read, is left alone; this thread's is set.
            "try-again-test",
            "h",
            adapter,
            build,
        )
    };
    let held = greycard_ai::runtime::Held::new();
    held.put_off(&[entry(here), entry("Other GPU|Vulkan|9.9.9")]);
    // The Develop tab, tall enough that the panel, which builds
    // only what it shows, builds the Noise section.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 6000.0));
    app.set_panel_tab("Develop".into());
    app.set_raw_input(true);
    app.set_collapsed_noise(false);
    crate::ai::set_test_off_card(Some(true));
    show_learned_unavailable(&app);
    crate::testing::settle(&app);
    assert_eq!(
        app.get_learned_unavailable(),
        "learned: not on this graphics card"
    );
    assert!(app.get_learned_retry());
    let button =
        || ElementHandle::find_by_element_id(&app, "NoiseSection::learned-retry-button").next();
    assert!(!state.borrow().develop.debounce.running());
    button()
        .expect("Try again beside the hint")
        .invoke_accessible_default_action();
    // The frame is asked to develop again, as a change on the panel
    // asks it.
    assert!(state.borrow().develop.debounce.running(), "a develop asked");
    crate::testing::settle(&app);
    assert_eq!(app.get_learned_unavailable(), "");
    assert!(!app.get_learned_retry());
    assert!(button().is_none(), "the button goes with the hint");
    let record = std::fs::read_to_string(greycard_ai::runtime::off_card_path(&root)).unwrap();
    assert!(!record.contains(here), "{record}");
    assert!(record.contains("Other GPU"), "{record}");
    // An X-Trans raw open on a recorded card rests as a Bayer one
    // does, with the card's hint and Try again; off the record, its
    // tiers are on: it has a network for each.
    let xtrans = greycard_core::RawFrame {
        width: 6,
        height: 6,
        layout: greycard_core::raw::SensorLayout::Cfa(greycard_core::raw::CfaPattern::xtrans()),
        samples: greycard_core::raw::Samples::U16(vec![500; 36]),
        ..crate::panel::viewport::tests::daylight_frame()
    };
    let profile = greycard_core::color::profile_from_frame(&xtrans).unwrap();
    state.borrow_mut().develop.frame = Some((std::sync::Arc::new(xtrans), Box::new(profile)));
    crate::ai::set_test_off_card(Some(true));
    show_learned_unavailable(&app);
    crate::testing::settle(&app);
    assert_eq!(
        app.get_learned_unavailable(),
        "learned: not on this graphics card"
    );
    assert!(app.get_learned_retry());
    assert!(button().is_some(), "Try again on X-Trans too");
    crate::ai::set_test_off_card(Some(false));
    show_learned_unavailable(&app);
    crate::testing::settle(&app);
    assert_eq!(app.get_learned_unavailable(), "");
    assert!(!app.get_learned_retry());
    state.borrow_mut().develop.frame = None;
    crate::ai::set_test_off_card(None);
    greycard_ai::runtime::set_test_here(None);
    crate::testing::remove_dir_retry(&root);
}

/// The open frame's edit with a Heal and a Fill, on its rows.
fn with_a_fill(app: &App, state: &crate::Shared) {
    use greycard_edit::retouch::{Method, Patch};
    let patch = |id, method| Patch {
        id,
        method,
        points: vec![[0.5, 0.5]],
        radius: 0.04,
        ..Default::default()
    };
    let mut st = state.borrow_mut();
    st.develop.edit.retouch.patches = vec![patch(1, Method::Heal), patch(2, Method::Fill)];
    crate::panel::retouch::show_patches(&st, &st.develop.edit, app);
}

fn missed_rows(app: &App) -> Vec<i32> {
    app.get_patch_missed().iter().collect()
}

/// A Fill that did not run where no ONNX Runtime can be had keeps a
/// sign at its row, nothing to press, for as long as the develops say
/// so: through a develop that kept its picture (the engine says it
/// again), and a turn to another frame and back, whose develop says
/// it afresh; the status line says it short, the reason the log's. A
/// develop whose fills all ran takes the sign off.
#[test]
fn a_fill_that_did_not_run_keeps_a_sign_at_its_row() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    let app = window(2);
    let (state, _worker) = state_for(&app, folder(2));
    let no_runtime = || FillReport {
        failed: vec![(
            "Fill 2".into(),
            "the AI features are off: no libonnxruntime.so beside greycard \
             (looked in /x/target/release)"
                .into(),
        )],
        never: vec!["Fill 2".into()],
        ..FillReport::default()
    };
    let open = |i: i32| {
        app.invoke_select(i);
        with_a_fill(&app, &state);
        let generation = state.borrow().develop.generation;
        deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    };
    open(0);
    let status = land_develop(&app, &state, LearnedReport::Off, no_runtime());
    assert_eq!(missed_rows(&app), [0, 3], "the Fill's row, not the Heal's");
    assert_eq!(status, "Fill 2 left as it was: the fill model failed");
    // A slider past the retouch: the engine says it again.
    land_develop(&app, &state, LearnedReport::Off, no_runtime());
    assert_eq!(missed_rows(&app), [0, 3], "a kept develop");
    // Another frame's panel, up before its open lands: its Fill of the
    // same id has none of the last frame's sign.
    app.invoke_select(1);
    with_a_fill(&app, &state);
    assert_eq!(missed_rows(&app), [0, 0], "another frame's panel");
    // Another frame, whose fill ran: no sign.
    open(1);
    assert_eq!(missed_rows(&app), [0, 0], "another frame starts with none");
    land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    assert_eq!(missed_rows(&app), [0, 0]);
    // Back: its develop says it again.
    open(0);
    land_develop(&app, &state, LearnedReport::Off, no_runtime());
    assert_eq!(missed_rows(&app), [0, 3], "back on the frame");
    // A press does nothing where nothing can help.
    app.invoke_patch_retry(1);
    assert_eq!(missed_rows(&app), [0, 3]);
    land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    assert_eq!(missed_rows(&app), [0, 0], "made");
}

/// A Fill whose model failed on it has a sign that asks again: pressed,
/// the sign goes and the frame develops; one waiting on its model has a
/// sign that offers it, a decline let go; the remove with no GPU has
/// one with nothing to press.
#[test]
fn a_fills_sign_asks_again_or_offers_its_model() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    with_a_fill(&app, &state);
    let failed = FillReport {
        failed: vec![("Fill 2".into(), "bad input".into())],
        ..FillReport::default()
    };
    let status = land_develop(&app, &state, LearnedReport::Off, failed);
    assert_eq!(missed_rows(&app), [0, 1]);
    assert_eq!(status, "Fill 2 left as it was: the fill model failed");
    app.invoke_patch_retry(1);
    assert_eq!(missed_rows(&app), [0, 0], "asked for again");
    assert!(state.borrow().develop.debounce.running(), "a develop asked");

    state
        .borrow_mut()
        .sheets
        .declined
        .push(greycard_ai::FILL.id);
    let missing = FillReport {
        missing: vec![("Fill 2".into(), &greycard_ai::FILL)],
        ..FillReport::default()
    };
    land_develop(&app, &state, LearnedReport::Off, missing);
    assert_eq!(missed_rows(&app), [0, 2]);
    assert_eq!(state.borrow().sheets.fetch, None, "declined");
    app.set_status("".into());
    app.invoke_patch_retry(1);
    // Offered again: the sheet, or where ONNX Runtime cannot be had,
    // why not on the status line (`assets::offered`).
    match greycard_ai::runtime::status() {
        Ok(_) => assert!(app.get_fetch_open(), "offered again"),
        Err(why) => assert!(
            app.get_fetch_open() || app.get_status() == why.to_string(),
            "offered again: {}",
            app.get_status()
        ),
    }

    let no_gpu = FillReport {
        no_gpu: vec!["Fill 2".into()],
        ..FillReport::default()
    };
    land_develop(&app, &state, LearnedReport::Off, no_gpu);
    assert_eq!(missed_rows(&app), [0, 3]);
}

/// A Fill refused for the system's memory and one cut short each say so,
/// beside one whose model failed; each has the sign that asks again.
#[test]
fn a_fill_short_of_memory_or_cut_short_says_so() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    with_a_fill(&app, &state);
    let left = |why: &str| vec![("Fill 2".to_string(), why.to_string())];
    let named = || vec!["Fill 2".to_string()];
    for (fills, words) in [
        (
            FillReport {
                failed: left("short"),
                no_memory: named(),
                ..FillReport::default()
            },
            "Fill 2 left as it was: not enough memory for the fill",
        ),
        (
            FillReport {
                failed: left("ended"),
                cut_short: named(),
                ..FillReport::default()
            },
            "Fill 2 left as it was: the fill was stopped before it finished",
        ),
        (
            FillReport {
                failed: left("bad input"),
                ..FillReport::default()
            },
            "Fill 2 left as it was: the fill model failed",
        ),
    ] {
        let status = land_develop(&app, &state, LearnedReport::Off, fills);
        assert_eq!(status, words);
        assert_eq!(missed_rows(&app), [0, 1], "{words}");
    }
}

/// A removal waiting on its model, on a card under the remove's
/// need, is not offered the download: the card could never run it.
#[test]
fn a_card_under_the_need_is_not_offered_the_remove() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    crate::ai::set_test_webgpu(Some(true));
    crate::ai::set_test_card(Some(Some(4 << 30)));
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    land_develop(
        &app,
        &state,
        LearnedReport::Off,
        FillReport {
            missing: vec![("Fill 1".into(), &greycard_ai::REMOVE)],
            ..FillReport::default()
        },
    );
    assert_eq!(state.borrow().sheets.fetch, None);
    assert!(!app.get_fetch_open());
    crate::ai::set_test_card(None);
    crate::ai::set_test_webgpu(None);
}

/// Removals the card was short of right now are said once, with the
/// need and what was free, in place of the model's failure; another
/// failure is still said as one.
#[test]
fn a_card_short_of_a_fill_now_is_said_once_with_its_figures() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    let gib = 1u64 << 30;
    let status = land_develop(
        &app,
        &state,
        LearnedReport::Off,
        FillReport {
            failed: vec![
                ("Fill 1".into(), "the card is short".into()),
                ("Fill 2".into(), "the card is short".into()),
                ("Fill 3".into(), "bad input".into()),
            ],
            short: vec![
                ("Fill 1".into(), 63 * gib / 10, 21 * gib / 10),
                ("Fill 2".into(), 63 * gib / 10, 21 * gib / 10),
            ],
            ..FillReport::default()
        },
    );
    assert_eq!(
        status,
        "Needs 6.3 GiB VRAM, 2.1 available. Use Patch. \
         Fill 3 left as it was: the fill model failed"
    );
}

/// A removal short of what greycard's own memory holds is said so, with
/// no word of another program, and Patch still offered (issue 310).
#[test]
fn a_card_short_by_greycards_own_memory_says_so() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    let gib = 1u64 << 30;
    let status = land_develop(
        &app,
        &state,
        LearnedReport::Off,
        FillReport {
            failed: vec![("Fill 1".into(), "the card is short".into())],
            short: vec![("Fill 1".into(), 63 * gib / 10, 62 * gib / 10)],
            short_ours: vec!["Fill 1".into()],
            ..FillReport::default()
        },
    );
    assert_eq!(
        status,
        "Needs 6.3 GiB VRAM, 6.2 free; greycard holds the rest. Use Patch."
    );
}

/// A removal too large for this card at any size it may run at is
/// said so, with no free figure that would have freeing memory help,
/// and Patch offered (issue 310).
#[test]
fn a_fill_too_large_for_the_card_says_so_without_a_free_figure() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    let gib = 1u64 << 30;
    let status = land_develop(
        &app,
        &state,
        LearnedReport::Off,
        FillReport {
            failed: vec![("Fill 1".into(), "too large".into())],
            short: vec![("Fill 1".into(), 71 * gib / 10, 7 * gib)],
            too_large: vec!["Fill 1".into()],
            never: vec!["Fill 1".into()],
            ..FillReport::default()
        },
    );
    assert_eq!(status, "The fill is too large for this card. Use Patch.");
}

/// A develop that leaves Fills for the worker's round says the first
/// of them is being made from its landing on, not an empty line under
/// the fill's bar while the round's walk comes to it (issue 310).
#[test]
fn fills_left_for_the_round_are_said_from_the_landing() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    use greycard_edit::retouch::{Method, Patch};
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    for id in [7, 8] {
        state.borrow_mut().develop.edit.retouch.patches.push(Patch {
            id,
            method: Method::Fill,
            points: vec![[0.5, 0.5]],
            remove: true,
            ..Default::default()
        });
    }
    let status = land_develop(
        &app,
        &state,
        LearnedReport::Off,
        FillReport {
            pending: vec![7],
            ..FillReport::default()
        },
    );
    assert_eq!(status, "developing... the fill model is at work on Fill 7");
    let status = land_develop(
        &app,
        &state,
        LearnedReport::Off,
        FillReport {
            pending: vec![7, 8],
            ..FillReport::default()
        },
    );
    assert_eq!(
        status,
        "developing... the fill model is at work on Fill 7, 1 of 2"
    );
    // None left: the line says nothing of a fill.
    let status = land_develop(&app, &state, LearnedReport::Off, FillReport::default());
    assert_eq!(status, "");
}

/// The fill's words leave the line on every end of the round: the fill
/// made, refused for the card's memory, refused as too large, a newer
/// develop landing (the round canceled, the stroke deleted, the frame
/// left and another's develop landed), and a develop that failed; and a
/// late word from the round left behind does not bring them back.
#[test]
fn the_fills_words_leave_on_every_end_of_the_round() {
    use crate::testing::{folder, land_develop, state_for, window};
    use crate::worker::FillReport;
    use greycard_edit::retouch::{Method, Patch};
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    crate::STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    state.borrow_mut().develop.edit.retouch.patches.push(Patch {
        id: 7,
        method: Method::Fill,
        points: vec![[0.5, 0.5]],
        remove: true,
        ..Default::default()
    });
    let gib = 1u64 << 30;
    let pending = || FillReport {
        pending: vec![7],
        ..FillReport::default()
    };
    let at_work = "developing... the fill model is at work on Fill 7";
    let ends = [
        (
            "made",
            FillReport {
                made: vec!["Fill 7".into()],
                ..FillReport::default()
            },
            "",
        ),
        (
            "refused for the card's memory",
            FillReport {
                failed: vec![("Fill 7".into(), "short".into())],
                short: vec![("Fill 7".into(), 63 * gib / 10, 4 * gib)],
                ..FillReport::default()
            },
            "Needs 6.3 GiB VRAM, 4.0 available. Use Patch.",
        ),
        (
            "refused as too large",
            FillReport {
                failed: vec![("Fill 7".into(), "too large".into())],
                short: vec![("Fill 7".into(), 71 * gib / 10, 7 * gib)],
                too_large: vec!["Fill 7".into()],
                never: vec!["Fill 7".into()],
                ..FillReport::default()
            },
            "The fill is too large for this card. Use Patch.",
        ),
    ];
    for (end, report, said) in ends {
        assert_eq!(
            land_develop(&app, &state, LearnedReport::Off, pending()),
            at_work
        );
        assert_eq!(
            land_develop(&app, &state, LearnedReport::Off, report),
            said,
            "{end}"
        );
    }
    // A newer develop lands with nothing pending: canceled, deleted, or
    // another frame's; the old round's late word is not said.
    assert_eq!(
        land_develop(&app, &state, LearnedReport::Off, pending()),
        at_work
    );
    let old = state.borrow().develop.generation;
    state.borrow_mut().develop.generation += 1;
    assert_eq!(
        land_develop(&app, &state, LearnedReport::Off, FillReport::default()),
        ""
    );
    deliver(
        &app,
        Outcome::Filling {
            generation: old,
            name: "Fill 7".into(),
            made: 0,
            of: 1,
            lesser: false,
        },
    );
    assert_eq!(app.get_status(), "");
    // A develop that failed says so in their place.
    assert_eq!(
        land_develop(&app, &state, LearnedReport::Off, pending()),
        at_work
    );
    let generation = state.borrow().develop.generation;
    deliver(
        &app,
        Outcome::Failed {
            generation,
            message: "gone".into(),
        },
    );
    assert_eq!(app.get_status(), "failed: gone");
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// An action's own words left for the develop go up as a toast, and
/// what the edit went without is on the status line.
#[test]
fn an_actions_words_are_a_toast_over_a_warning() {
    use crate::testing::{folder, land_develop, state_for, window};
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    {
        let mut st = state.borrow_mut();
        st.develop.status_after_develop = Some((
            st.develop.generation,
            crate::panel::plate::Said::Done("Portra 400 onto 2 frames".into()),
        ));
    }
    let status = land_develop(
        &app,
        &state,
        LearnedReport::Unavailable("no version for it"),
        crate::worker::FillReport::default(),
    );
    assert_eq!(status, "no denoise: no version for it");
    assert_eq!(crate::testing::toast(&app), "Portra 400 onto 2 frames");
}

/// In Develop the making stays off the picture's empty line, and
/// its own word left from the grid comes off.
#[test]
fn the_making_is_not_said_over_the_picture_in_develop() {
    let app = crate::testing::window(0);
    let mut st = State::empty(Vec::new(), &app);
    use crate::thumbpool::Making;
    app.set_status("".into());
    app.set_grid_open(true);
    show_making(&app, &mut st, Making::Left(12));
    assert_eq!(app.get_status(), "making 12 thumbnails...");
    app.set_grid_open(false);
    show_making(&app, &mut st, Making::Left(11));
    assert_eq!(app.get_status(), "");
    show_making(&app, &mut st, Making::Left(10));
    assert_eq!(app.get_status(), "");
    app.set_grid_open(true);
    show_making(&app, &mut st, Making::Left(9));
    assert_eq!(app.get_status(), "making 9 thumbnails...");
}

/// The fill model's word on the status line: the patch alone when
/// it is the one fill ahead, with its place in the count when more
/// are; a word from a develop since left behind is not said.
#[test]
fn the_fill_models_word_counts_what_is_ahead() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::retouch_state(&app);
    let generation = state.borrow().develop.generation;
    crate::STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    let said = |name: &str, made: usize, of: usize, generation: u64, lesser: bool| {
        deliver(
            &app,
            Outcome::Filling {
                generation,
                name: name.into(),
                made,
                of,
                lesser,
            },
        );
    };
    let filling = |name: &str, made: usize, of: usize, generation: u64| {
        said(name, made, of, generation, false)
    };
    filling("Fill 3", 0, 1, generation);
    assert_eq!(
        app.get_status(),
        "developing... the fill model is at work on Fill 3"
    );
    filling("Fill 5", 3, 15, generation);
    assert_eq!(
        app.get_status(),
        "developing... the fill model is at work on Fill 5, 4 of 15"
    );
    filling("Fill 9", 0, 2, generation + 1);
    assert_eq!(
        app.get_status(),
        "developing... the fill model is at work on Fill 5, 4 of 15"
    );
    // A removal LaMa makes, its window past the remove's largest, is
    // said so as it starts (issue 310).
    said("Fill 4", 0, 1, generation, true);
    assert_eq!(
        app.get_status(),
        "developing... Fill 4 is too large for remove, using Patch instead"
    );
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

#[test]
fn the_sheet_picks_saves_marks_and_deletes_presets() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::retouch_state(&app);
    // A batch state: nothing here may write the user's settings.
    state.borrow_mut().window.batch = true;
    let web = Sheet {
        size: "2048".into(),
        // Kept with the preset though this size does not read it.
        enlarge: "1.5x".into(),
        quality: 85.0,
        mark: sheet::MARK_TEXT.into(),
        mark_text: "© me".into(),
        ..Sheet::default()
    };
    state.borrow_mut().work.export_presets = vec![ExportPreset {
        name: "Web".into(),
        sheet: web.clone(),
    }];
    show_presets_picker(&app, &state.borrow().work.export_presets, None);
    assert_eq!(app.get_export_preset(), NO_PRESET);
    assert_eq!(app.get_export_presets().row_count(), 2);
    // One an older file named "none" is not listed beside None.
    let mut with_none = state.borrow().work.export_presets.clone();
    with_none.push(ExportPreset {
        name: "none".into(),
        sheet: Sheet::default(),
    });
    show_presets_picker(&app, &with_none, Some("none"));
    let listed: Vec<String> = app
        .get_export_presets()
        .iter()
        .map(|n| n.to_string())
        .collect();
    assert_eq!(listed, vec![NO_PRESET.to_string(), "Web".to_string()]);
    assert_eq!(app.get_export_preset(), NO_PRESET);
    show_presets_picker(&app, &state.borrow().work.export_presets, None);
    assert!(!app.get_export_preset_edited());

    // Chosen: the sheet is the preset's, and not edited.
    app.invoke_export_preset_chosen("Web".into());
    assert_eq!(app.get_export_preset(), "Web");
    assert!(read_sheet(&app).same(&web));
    assert_eq!(read_export_settings(&app).long_edge, Some(2048));
    assert!(!app.get_export_preset_edited());
    // A field moved: edited; moved back: not.
    app.set_export_mark_position("Top left".into());
    app.invoke_export_sheet_changed();
    assert!(app.get_export_preset_edited());
    app.set_export_mark_position(web.mark_position.as_str().into());
    app.invoke_export_sheet_changed();
    assert!(!app.get_export_preset_edited());

    // Saved as a new name: a second preset, chosen, not edited.
    app.set_export_quality(70.0);
    app.invoke_export_sheet_changed();
    assert!(app.get_export_preset_edited());
    app.invoke_export_preset_saved(" Small ".into());
    assert_eq!(app.get_export_preset(), "Small");
    assert!(!app.get_export_preset_edited());
    assert_eq!(state.borrow().work.export_presets.len(), 2);
    assert_eq!(state.borrow().work.export_presets[1].sheet.quality, 70.0);
    // "None" is the picker's, not a name.
    app.invoke_export_preset_saved(NO_PRESET.into());
    assert_eq!(state.borrow().work.export_presets.len(), 2);

    // Deleted: gone, nothing chosen, the sheet as it was.
    app.invoke_export_preset_deleted();
    assert_eq!(state.borrow().work.export_presets.len(), 1);
    assert_eq!(app.get_export_preset(), NO_PRESET);
    assert_eq!(app.get_export_quality(), 70.0);
    // Nothing was written: the state has no settings file.
    assert!(state.borrow().window.settings_file.is_none());
}

/// In French the Preset picker says no preset in French while its key
/// stays `NO_PRESET`; a preset named that very word is listed as
/// itself and chosen by its place, never taken for none.
#[test]
fn the_preset_picker_says_none_in_the_window_language() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::Key;
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    state.borrow_mut().window.batch = true;
    let _french = crate::testing::in_language("fr");
    let word = crate::i18n::text(NO_PRESET);
    assert_ne!(word, NO_PRESET, "French has a word for no preset");
    let named = Sheet {
        quality: 61.0,
        ..Sheet::default()
    };
    state.borrow_mut().work.export_presets = vec![
        ExportPreset {
            name: word.clone(),
            sheet: named.clone(),
        },
        ExportPreset {
            name: "Web".into(),
            sheet: Sheet::default(),
        },
    ];
    show_presets_picker(&app, &state.borrow().work.export_presets, None);
    app.set_export_open(true);
    crate::testing::settle(&app);
    let shown = || {
        let picker = ElementHandle::find_by_element_id(&app, "ExportSheet::presets")
            .next()
            .expect("the picker");
        picker.accessible_value().unwrap_or_default().to_string()
    };
    assert_eq!(shown(), word, "no preset, in French");
    assert_eq!(app.get_export_preset(), NO_PRESET);
    // The keys move down the list onto the preset of that name: it is
    // chosen, by its name, and fills the sheet.
    let (at, size) = crate::testing::by_id(&app, "ExportSheet::presets");
    crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    crate::testing::press(&app, Key::DownArrow);
    crate::testing::press(&app, Key::Return);
    crate::testing::settle(&app);
    assert_eq!(app.get_export_preset(), word.as_str());
    assert!(read_sheet(&app).same(&named), "the sheet is the preset's");
    assert_eq!(chosen_preset(&app).as_deref(), Some(word.as_str()));
    assert_eq!(shown(), word);
    // And up again: no preset, by its key.
    crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    crate::testing::press(&app, Key::UpArrow);
    crate::testing::press(&app, Key::Return);
    crate::testing::settle(&app);
    assert_eq!(app.get_export_preset(), NO_PRESET);
    assert_eq!(chosen_preset(&app), None);
    assert_eq!(shown(), word);
}

/// The sheet opened on a preset past the first shows that preset: the
/// place the window sets wins over the picker's own, before the sheet
/// is up and while it is.
#[test]
fn the_sheet_opens_on_the_preset_chosen() {
    use i_slint_backend_testing::ElementHandle;
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    state.borrow_mut().window.batch = true;
    let preset = |name: &str| ExportPreset {
        name: name.into(),
        sheet: Sheet::default(),
    };
    let presets = vec![preset("Web"), preset("Print"), preset("Archive")];
    show_presets_picker(&app, &presets, Some("Archive"));
    assert_eq!(app.get_export_preset_index(), 3);
    app.set_export_open(true);
    crate::testing::settle(&app);
    let shown = || {
        ElementHandle::find_by_element_id(&app, "ExportSheet::presets")
            .next()
            .expect("the picker")
            .accessible_value()
            .unwrap_or_default()
            .to_string()
    };
    assert_eq!(shown(), "Archive");
    assert_eq!(app.get_export_preset(), "Archive");
    // Chosen anew while the sheet is up, and the list changed under it.
    show_presets_picker(&app, &presets[..2], Some("Print"));
    crate::testing::settle(&app);
    assert_eq!(shown(), "Print");
    assert_eq!(app.get_export_preset_index(), 2);
}

/// A name that is the picker's own, typed in French with a space
/// before it, is refused in the words the picker shows.
#[test]
fn a_name_for_none_is_refused_in_the_window_language() {
    use slint::platform::Key;
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    state.borrow_mut().window.batch = true;
    let _french = crate::testing::in_language("fr");
    let word = crate::i18n::text(NO_PRESET);
    assert_ne!(word, NO_PRESET, "French has a word for no preset");
    show_presets_picker(&app, &[], None);
    app.set_export_open(true);
    crate::testing::settle(&app);
    crate::testing::click_id(&app, "ExportSheet::save-as-button");
    crate::testing::settle(&app);
    crate::testing::type_text(&app, " none");
    crate::testing::press(&app, Key::Return);
    crate::testing::settle(&app);
    assert!(
        state.borrow().work.export_presets.is_empty(),
        "nothing saved"
    );
    let status = app.get_status().to_string();
    assert!(
        status.contains(&word) && !status.contains(NO_PRESET),
        "{status}"
    );
}

/// A preset's Delete takes the focus and goes disabled as the
/// preset it deleted leaves None chosen: Return then is the dead
/// button's, taken and doing nothing, not the sheet's Export.
#[test]
fn return_on_a_dead_delete_does_not_export() {
    use slint::platform::Key;
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    state.borrow_mut().window.batch = true;
    state.borrow_mut().work.export_presets = vec![ExportPreset {
        name: "Web".into(),
        sheet: Sheet::default(),
    }];
    show_presets_picker(&app, &state.borrow().work.export_presets, None);
    app.invoke_export_preset_chosen("Web".into());
    let exports = Rc::new(std::cell::Cell::new(0));
    let counted = exports.clone();
    app.on_export(move || counted.set(counted.get() + 1));
    app.set_export_open(true);
    slint::platform::update_timers_and_animations();
    assert_eq!(
        crate::testing::count_id(&app, "ExportSheet::delete-button"),
        1
    );
    let (at, size) = crate::testing::by_id(&app, "ExportSheet::delete-button");
    crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    slint::platform::update_timers_and_animations();
    assert_eq!(app.get_export_preset(), NO_PRESET);
    assert!(state.borrow().work.export_presets.is_empty());
    crate::testing::press(&app, Key::Return);
    crate::testing::press(&app, " ");
    slint::platform::update_timers_and_animations();
    assert_eq!(exports.get(), 0, "no export");
    assert!(app.get_export_open(), "the sheet still up");
}

#[test]
fn a_pick_a_save_and_a_delete_are_written_at_once() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::retouch_state(&app);
    let dir = std::env::temp_dir().join(format!("greycard-keep-{}", std::process::id()));
    crate::testing::remove_dir_retry(&dir);
    let file = dir.join("greycard").join("settings.json");
    // What else the file holds is kept.
    settings::Settings {
        scope: "Parade".into(),
        ..settings::Settings::default()
    }
    .save_to(&file);
    state.borrow_mut().window.settings_file = Some(file.clone());
    let read = || settings::Settings::load_from(&file);

    app.set_export_size("1024".into());
    app.invoke_export_preset_saved("Small".into());
    let on_disk = read();
    assert_eq!(on_disk.shared.export_presets.len(), 1);
    assert_eq!(on_disk.shared.export_presets[0].name, "Small");
    assert_eq!(on_disk.shared.export_presets[0].sheet.size, "1024");
    assert_eq!(on_disk.shared.export_preset, "Small");
    assert_eq!(on_disk.scope, "Parade");

    // Another saved, then the first picked back: the pick is kept.
    app.set_export_size("2048".into());
    app.invoke_export_preset_saved("Web".into());
    assert_eq!(read().shared.export_presets.len(), 2);
    app.invoke_export_preset_chosen("Small".into());
    let on_disk = read();
    assert_eq!(on_disk.shared.export_preset, "Small");
    assert_eq!(on_disk.shared.export.size, "1024");

    // Deleted: gone from the file, nothing chosen.
    app.invoke_export_preset_deleted();
    let on_disk = read();
    assert_eq!(on_disk.shared.export_presets.len(), 1);
    assert_eq!(on_disk.shared.export_presets[0].name, "Web");
    assert_eq!(on_disk.shared.export_preset, "");
    crate::testing::remove_dir_retry(&dir);
}

/// The folder the sheet's Output folder row shows, as the sheet asks it;
/// empty for beside each original.
fn row(app: &App, room: i32) -> String {
    app.invoke_export_folder_line(app.get_export_place(), app.get_export_folder_turn(), room)
        .to_string()
}

/// The Output folder row shows where Export writes: beside each original
/// until a folder is chosen, then that folder, in this run and after a
/// restart (the settings file). Its Choose button opens the chooser on
/// the folder shown, or the frame's own, and an answer is the new folder,
/// in the row and in the file; a cancel leaves it. Reset goes back to
/// beside each original, and the chooser still opens on the folder. A
/// preset brings its own place, and leaves the remembered folder alone.
#[test]
fn the_folder_row_shows_where_the_export_goes_and_choose_sets_it() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-folder");
    let raw = dir.join("shoot").join("a.cr3");
    let (state, _worker) = crate::testing::state_for(&app, vec![raw.clone()]);
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let file = dir.join("greycard").join("settings.json");
    settings::Settings::default().save_to(&file);
    {
        let mut st = state.borrow_mut();
        st.window.settings_file = Some(file.clone());
        st.current = Some(0);
    }
    let shown = |p: &Path| p.display().to_string();

    // Nothing chosen yet: beside each original, and nothing to reset.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    app.set_export_open(true);
    let words = || crate::testing::label_of(&app, "ExportSheet::folder-beside-text");
    let reset = "ExportSheet::folder-reset-button";
    assert_eq!(row(&app, 500), "");
    assert_eq!(words(), crate::i18n::text("Beside each original"));
    assert_eq!(crate::testing::count_id(&app, reset), 0);

    // Choose: the chooser opens on the frame's own folder, and its
    // answer is the row's and the file's at once.
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(out.clone())));
    app.invoke_export_folder_choose();
    assert_eq!(
        ASKED.with(|a| a.borrow_mut().take()),
        Some(dir.join("shoot"))
    );
    assert_eq!(
        state.borrow().work.export_last_folder.as_deref(),
        Some(out.as_path())
    );
    assert_eq!(row(&app, 500), shown(&out));
    assert_eq!(
        settings::Settings::load_from(&file).export_last_folder,
        out.to_string_lossy()
    );
    assert!(!state.borrow().work.export_choosing);
    assert_eq!(app.get_status(), format!("exports go to {}", shown(&out)));

    // A cancel leaves it, and the next chooser opens where the
    // last answer was.
    app.invoke_export_folder_choose();
    assert_eq!(ASKED.with(|a| a.borrow_mut().take()), Some(out.clone()));
    assert_eq!(row(&app, 500), shown(&out));
    assert_eq!(app.get_status(), "the export folder is as it was");

    // Cut at the front, so the folder's own name shows.
    let narrow = row(&app, 12);
    assert_eq!(narrow.chars().count(), 12, "{narrow}");
    assert!(
        narrow.starts_with('\u{2026}') && narrow.ends_with("out"),
        "{narrow}"
    );

    // Reset: beside each original, and the chooser still opens where
    // the last answer was.
    let (at, size) = crate::testing::by_id(&app, reset);
    crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert_eq!(app.get_export_place(), sheet::BESIDE);
    assert_eq!(row(&app, 500), "");
    assert_eq!(words(), crate::i18n::text("Beside each original"));
    assert_eq!(crate::testing::count_id(&app, reset), 0);
    assert_eq!(sheet_folder(&state.borrow(), &raw), out);

    // A preset with a subfolder: beside each original, the
    // remembered folder kept.
    state.borrow_mut().work.export_presets = vec![
        ExportPreset {
            name: "Beside".into(),
            sheet: Sheet {
                subfolder: "web".into(),
                ..Sheet::default()
            },
        },
        ExportPreset {
            name: "Plain".into(),
            sheet: Sheet {
                place: sheet::IN_FOLDER.into(),
                ..Sheet::default()
            },
        },
    ];
    app.invoke_export_preset_chosen("Beside".into());
    assert_eq!(row(&app, 500), "");
    assert_eq!(sheet_folder(&state.borrow(), &raw), out);
    // Choosing a folder there keeps the subfolder and makes it in the
    // folder chosen, and the preset reads as edited.
    let other = dir.join("other");
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(other.clone())));
    app.invoke_export_folder_choose();
    assert_eq!(app.get_export_subfolder(), "web");
    assert_eq!(app.get_export_place(), sheet::IN_FOLDER);
    assert!(app.get_export_preset_edited());
    assert_eq!(row(&app, 500), shown(&other));

    // One kept in the Output folder: the remembered folder, and Choose
    // opens the chooser there.
    app.invoke_export_preset_chosen("Plain".into());
    assert_eq!(row(&app, 500), shown(&other));
    app.invoke_export_folder_choose();
    assert_eq!(ASKED.with(|a| a.borrow_mut().take()), Some(other.clone()));

    // After a restart, last, since a second window's state is the
    // one this thread's callbacks find from then on: the close
    // writes the file from the panel and the state, as `run` does;
    // the next start reads it back.
    let mut closing = crate::panel::startup::remember(&app);
    crate::panel::startup::take_state_choices(&mut closing, &state.borrow());
    closing.save_to(&file);
    let kept = settings::Settings::load_from(&file);
    assert_eq!(kept.export_last_folder, other.to_string_lossy());
    let app2 = crate::testing::window(1);
    let (second, _worker) = crate::testing::state_for(&app2, vec![raw.clone()]);
    {
        let mut st = second.borrow_mut();
        st.work.export_last_folder = crate::panel::startup::remembered_folder(&kept);
        show_sheet(&app2, &kept.shared.export);
        st.current = Some(0);
    }
    assert_eq!(row(&app2, 500), shown(&other));
    crate::testing::remove_dir_retry(&dir);
}

/// A small picture the editor opens, of our own writing.
fn picture(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(48, 32, |x, y| {
        image::Rgb([(x * 5) as u8, (y * 7) as u8, ((x + y) * 3) as u8])
    })
    .save(path)
    .unwrap();
}

/// The line under Name is the file the set's first frame is
/// written as: its own name by default, the pattern's otherwise
/// with `{seq}` as wide as the set needs, and the frame's own name
/// in the warning's color for a pattern that names none. The
/// pattern is kept with the last settings, for Ctrl+E.
#[test]
fn the_name_line_is_the_first_frame_s_file_under_the_pattern() {
    let app = crate::testing::window(12);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(12));
    {
        let mut st = state.borrow_mut();
        st.current = Some(4);
        st.views.picked = (2..12).collect();
        st.work.export_last_folder = Some(PathBuf::from("/out"));
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    app.set_set_count(10);
    // Tall enough that the name line is not scrolled out of view.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    app.set_export_open(true);
    let line = || {
        app.invoke_export_name_example(
            app.get_export_name(),
            app.get_export_subfolder(),
            app.get_export_place(),
            app.get_export_format(),
            app.get_export_metadata(),
            "".into(),
            0,
            10,
            0,
        )
        .to_string()
    };
    let shown = || crate::testing::label_of(&app, "ExportSheet::name-example-text");
    assert_eq!(app.get_export_name(), "{name}");
    assert_eq!(line(), "IMG_0002.jpg");
    assert_eq!(shown(), "IMG_0002.jpg");
    assert!(!app.invoke_export_name_refused(app.get_export_name()));

    app.set_export_name("trip {seq} {name}".into());
    assert_eq!(line(), "trip 01 IMG_0002.jpg");
    assert_eq!(shown(), "trip 01 IMG_0002.jpg");
    app.set_export_name("{seq} of {total}".into());
    assert_eq!(line(), "01 of 10.jpg");
    assert_eq!(shown(), "01 of 10.jpg");
    app.set_export_name("{seq:101}".into());
    app.set_export_format("PNG".into());
    assert_eq!(line(), "101.png");
    // Beside the frame, the name the editor writes there.
    app.set_export_subfolder("web".into());
    assert_eq!(line(), "101.png");
    app.set_export_place(sheet::BESIDE.into());
    assert_eq!(line(), "101.png");
    app.set_export_subfolder("".into());
    assert_eq!(line(), "101.png");

    // Under Metadata None too: only a JPEG of a raw's own name is told
    // from the camera's by it.
    app.set_export_metadata("None".into());
    assert_eq!(line(), "101.png");
    assert_eq!(shown(), "101.png");
    app.set_export_metadata("All".into());

    // The frame's title, and the file's name for one it has not got.
    app.set_export_name("{title}".into());
    assert_eq!(line(), "IMG_0002.png");
    assert!(!app.invoke_export_name_refused(app.get_export_name()));
    state.borrow_mut().sidecars[2].meta.title = "Dusk".into();
    assert_eq!(line(), "Dusk.png");

    // A pattern that names no file: the frame's own name, flagged.
    app.set_export_name("{name}-{lens}".into());
    assert_eq!(line(), "IMG_0002.png");
    assert!(app.invoke_export_name_refused(app.get_export_name()));

    // Kept with the last settings.
    app.set_export_name("{date}_{seq}".into());
    let kept = crate::panel::startup::remember(&app);
    assert_eq!(kept.shared.export.name, "{date}_{seq}");
}

/// A subfolder in the Output folder: made there as the set's first
/// frame goes in, frames of two folders into the one, and nothing made
/// beside either. After a Reset, each frame goes beside its own, the
/// folder and the subfolder alike left out of it.
#[test]
fn a_subfolder_in_the_output_folder_takes_every_frame() {
    let app = crate::testing::window(2);
    let dir = crate::testing::scratch_dir("export-sub-in-folder");
    let sources = vec![dir.join("one").join("a.png"), dir.join("two").join("b.png")];
    for s in &sources {
        picture(s);
    }
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (state, _worker) = crate::testing::state_for(&app, sources.clone());
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.picked = vec![0, 1];
        st.work.export_last_folder = Some(out.clone());
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    app.set_export_subfolder("web/small".into());
    let into = out.join("web").join("small");
    assert_eq!(row(&app, 500), out.display().to_string());
    let kept = crate::panel::startup::remember(&app).shared.export;
    assert_eq!(kept.place(), sheet::IN_FOLDER);
    assert_eq!(kept.subfolder, "web/small");

    let written = |paths: [PathBuf; 2]| {
        app.invoke_export();
        for path in paths {
            let start = Instant::now();
            while !path.exists() {
                assert!(start.elapsed() < Duration::from_secs(60), "{path:?}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        state.borrow_mut().work.exporting = None;
    };
    written([into.join("a.jpg"), into.join("b.jpg")]);
    assert!(!dir.join("one").join("web").exists());
    assert!(!dir.join("two").join("web").exists());

    app.set_export_place(sheet::BESIDE.into());
    app.set_export_subfolder("".into());
    written(["one/a.jpg", "two/b.jpg"].map(|p| dir.join(p)));
    assert!(!out.join("a.jpg").exists() && !out.join("b.jpg").exists());
    crate::testing::remove_scratch(state, &dir);
}

/// A set is written under the pattern, each frame its number; two
/// the pattern names alike are told apart as a pair of one name is,
/// and a bad pattern writes each under its own name.
#[test]
fn a_set_is_written_under_the_name_pattern() {
    let app = crate::testing::window(2);
    let dir = crate::testing::scratch_dir("export-name");
    let sources = vec![
        dir.join("shoot").join("a.png"),
        dir.join("shoot").join("b.png"),
    ];
    for s in &sources {
        picture(s);
    }
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (state, _worker) = crate::testing::state_for(&app, sources.clone());
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.picked = vec![0, 1];
        st.work.export_last_folder = Some(out.clone());
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    let written = |name: &str| {
        let file = out.join(name);
        let start = Instant::now();
        while !file.exists() {
            assert!(start.elapsed() < Duration::from_secs(60), "{name} written");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let send = |pattern: &str, names: &[&str]| {
        app.set_export_name(pattern.into());
        app.invoke_export();
        assert!(state.borrow().work.exporting.is_some(), "{pattern}");
        for name in names {
            written(name);
        }
        state.borrow_mut().work.exporting = None;
        app.set_export_running(false);
    };
    send("shoot {seq:7}-{name}", &["shoot 7-a.jpg", "shoot 8-b.jpg"]);
    send("shoot", &["shoot.jpg", "shoot-1.jpg"]);
    send("{nmae}", &["a.jpg", "b.jpg"]);
    // Neither has a title, then one does.
    send("{title}", &["a.jpg", "b.jpg"]);
    state.borrow_mut().sidecars[1].meta.title = "Dusk".into();
    send("{title} {seq:40}", &["a 40.jpg", "Dusk 41.jpg"]);
    crate::testing::remove_scratch(state, &dir);
}

/// Ctrl+E: before any export from the sheet, the sheet, as
/// Ctrl+Shift+E opens it; once one has gone out, here or in an
/// earlier run, the selection goes out as the sheet stands, into
/// its folder, with no sheet and no dialog.
#[test]
fn ctrl_e_sends_the_selection_again_once_an_export_has_set_the_sheet() {
    use slint::platform::{Key, WindowEvent};
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-again");
    let source = dir.join("shoot").join("frame.png");
    picture(&source);
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let file = dir.join("greycard").join("settings.json");
    settings::Settings::default().save_to(&file);
    let (state, _worker) = crate::testing::state_for(&app, vec![source.clone()]);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.work.export_last_folder = Some(out.clone());
        app.set_export_place(crate::sheet::IN_FOLDER.into());
        st.window.settings_file = Some(file.clone());
    }
    app.set_selected(0);
    let ctrl_e = || {
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Control.into(),
        });
        crate::testing::press(&app, "e");
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Control.into(),
        });
    };
    let written = |name: &str| {
        let file = out.join(name);
        let start = Instant::now();
        while !file.exists() {
            assert!(start.elapsed() < Duration::from_secs(60), "{name} written");
            std::thread::sleep(Duration::from_millis(50));
        }
    };

    ctrl_e();
    assert!(app.get_export_open(), "the sheet, before any export");
    assert!(state.borrow().work.exporting.is_none());
    // The sheet's Export sends one, and says so in the file.
    app.set_export_open(false);
    app.invoke_export();
    assert!(settings::Settings::load_from(&file).exported);
    written("frame.jpg");
    state.borrow_mut().work.exporting = None;
    app.set_export_running(false);
    slint::platform::update_timers_and_animations();

    ASKED.with(|a| a.borrow_mut().take());
    ctrl_e();
    assert!(!app.get_export_open(), "no sheet");
    assert!(ASKED.with(|a| a.borrow().is_none()), "no dialog");
    let set = state
        .borrow()
        .work
        .exporting
        .clone()
        .expect("the selection, at once");
    assert_eq!(set.folder.as_deref(), Some(out.as_path()));
    written("frame-1.jpg");
    state.borrow_mut().work.exporting = None;
    crate::testing::remove_scratch(state, &dir);
}

/// Export writes into the folder the row shows, with no dialog: the
/// frame on screen under its own name there, the file on disk. A
/// file of that name already there is the overwrite sheet's
/// question under Overwrite, as for a set. A folder that is gone or
/// will not take files is said, and the chooser asked on it; a
/// cancel exports nothing, an answer exports there.
#[test]
fn export_writes_into_the_shown_folder_with_no_dialog() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-shown");
    let source = dir.join("shoot").join("frame.png");
    picture(&source);
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (state, _worker) = crate::testing::state_for(&app, vec![source.clone()]);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.work.export_last_folder = Some(out.clone());
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    ASKED.with(|a| a.borrow_mut().take());

    app.invoke_export();
    assert!(ASKED.with(|a| a.borrow().is_none()), "no dialog");
    let set = state
        .borrow()
        .work
        .exporting
        .clone()
        .expect("the set, at once");
    assert_eq!(set.total, 1);
    assert_eq!(set.folder.as_deref(), Some(out.as_path()));
    assert_eq!(set.sub, None);
    // The frame's own name, in the format's extension.
    let written = out.join("frame.jpg");
    let start = Instant::now();
    while !written.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the worker writes {}",
            written.display()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // Nothing beside the frame, nothing left over from the check.
    let names = |d: &Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert!(
        !names(&dir.join("shoot"))
            .iter()
            .any(|n| n.ends_with(".jpg")),
        "{:?}",
        names(&dir.join("shoot"))
    );
    assert!(
        !names(&out).iter().any(|n| n.contains("write-check")),
        "{:?}",
        names(&out)
    );
    // Wait for the set to be let go of, as its end would.
    state.borrow_mut().work.exporting = None;

    // That name is there now: under Overwrite, the sheet asks.
    app.set_export_on_exists("Overwrite".into());
    app.invoke_export();
    assert!(app.get_overwrite_open());
    assert_eq!(
        app.get_overwrite_files()
            .iter()
            .map(|f| f.to_string())
            .collect::<Vec<_>>(),
        [written.display().to_string()]
    );
    app.invoke_overwrite_answered(0);
    assert!(state.borrow().work.exporting.is_none());
    app.set_export_on_exists("Increment".into());

    // Gone since it was chosen: said, and the chooser asked on it.
    let gone = dir.join("unplugged");
    state.borrow_mut().work.export_last_folder = Some(gone.clone());
    app.set_export_place(crate::sheet::IN_FOLDER.into());
    app.invoke_export();
    assert_eq!(ASKED.with(|a| a.borrow_mut().take()), Some(gone.clone()));
    assert_eq!(
        app.get_status(),
        format!("not exported: {} is not there", gone.display())
    );
    assert!(state.borrow().work.exporting.is_none());
    assert!(!state.borrow().work.export_choosing);
    assert!(!gone.exists(), "never made");
    // Answered: there, and it is the folder from now on.
    let again = dir.join("again");
    std::fs::create_dir_all(&again).unwrap();
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(again.clone())));
    app.invoke_export();
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.folder.as_deref(), Some(again.as_path()));
    assert_eq!(
        state.borrow().work.export_last_folder.as_deref(),
        Some(again.as_path())
    );
    let start = Instant::now();
    while !again.join("frame.jpg").exists() {
        assert!(start.elapsed() < Duration::from_secs(60), "written");
        std::thread::sleep(Duration::from_millis(50));
    }
    state.borrow_mut().work.exporting = None;

    // A folder that will not take files: said the same way.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = dir.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Not where permissions are not kept (root).
        if folder_problem(&locked).is_some() {
            state.borrow_mut().work.export_last_folder = Some(locked.clone());
            app.set_export_place(crate::sheet::IN_FOLDER.into());
            app.invoke_export();
            assert_eq!(ASKED.with(|a| a.borrow_mut().take()), Some(locked.clone()));
            assert_eq!(
                app.get_status(),
                format!("not exported: {} cannot be written to", locked.display())
            );
            assert!(state.borrow().work.exporting.is_none());
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_eq!(
        folder_problem(&written),
        Some(format!("{} is not a folder", written.display()))
    );
    crate::testing::remove_dir_retry(&dir);
}

/// Microsoft's runtime that arrived and would not load is said as
/// that, not as a download that failed, lets go of what it held
/// up, and is not offered again this session.
#[test]
fn a_runtime_that_would_not_load_is_said_so_and_not_offered_again() {
    use crate::panel::assets::{AfterRuntime, runtime_first_for};
    use greycard_ai::runtime::Unavailable;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let runtime = &greycard_ai::registry::ONNXRUNTIME_CPU_LINUX_X64;
    {
        let mut st = state.borrow_mut();
        st.sheets.fetching = true;
        st.sheets.runtime_next = Some(AfterRuntime::Model(&greycard_ai::SKY, false));
    }
    let message = "the AI features are off: ONNX Runtime at /c/libonnxruntime.so would not \
                   load: GLIBC_2.27 not found; it is removed again, and offered at the next \
                   start";
    deliver(
        &app,
        Outcome::RuntimeUnusable {
            id: runtime.id,
            message: message.to_string(),
        },
    );
    assert_eq!(app.get_status(), message);
    assert!(!app.get_status().contains("could not be fetched"));
    {
        let st = state.borrow();
        assert!(!st.sheets.fetching);
        assert_eq!(st.sheets.runtime_next, None);
        assert!(st.sheets.fetch_failed.contains(&runtime.id));
    }
    let why: &'static Unavailable = Box::leak(Box::new(Unavailable::Fetchable {
        missing: vec!["AVX2"],
        name: None,
        runtime,
    }));
    assert!(!runtime_first_for(
        &mut state.borrow_mut(),
        &app,
        why,
        AfterRuntime::Nothing
    ));
    assert!(!app.get_fetch_open());
}

/// A set is read as each frame's own edit, the one on screen as
/// the panel has it; a running set stops on Escape, and its end
/// says what came of it and lets the Export button go.
#[test]
fn a_set_takes_each_frame_s_edit_and_stops_on_escape() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.picked = vec![0, 2];
        {
            let mut e = st.sidecars[2].current().clone();
            e.light.exposure = 1.0;
            st.sidecars[2].record(e);
        }
        st.sidecars[2].turn = 3;
        {
            let mut e = st.sidecars[1].current().clone();
            e.light.exposure = -2.0;
            st.sidecars[1].record(e);
        }
    }
    app.set_exposure(0.5);
    let frames = set_frames(&mut state.borrow_mut(), &app);
    let got: Vec<(String, f32, u8)> = frames
        .iter()
        .map(|(f, e, t, _, _)| (file_name(f), e.light.exposure, *t))
        .collect();
    assert_eq!(
        got,
        vec![
            ("IMG_0000.CR3".to_string(), 0.5, 0),
            ("IMG_0002.CR3".to_string(), 1.0, 3),
        ]
    );

    // Running: Escape stops it after the frame in hand.
    let set = Arc::new(queue::Set::new(
        2,
        Some(PathBuf::from("/nowhere/out")),
        export::Settings::default(),
        export::OnExists::Increment,
    ));
    state.borrow_mut().work.exporting = Some(set.clone());
    app.set_export_running(true);
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert!(set.is_canceled());
    assert!(
        app.get_export_line().contains("stopping"),
        "{}",
        app.get_export_line()
    );
    // The set collapses on the next Escape, not this one; the
    // next is the window's again though the frame in hand runs on.
    assert_eq!(state.borrow().views.picked, vec![0, 2]);
    assert!(app.get_export_stopping());
    app.set_set_count(2);
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert_eq!(chosen_frames(&state.borrow()), vec![0]);
    assert!(app.get_export_running(), "the frame in hand still runs");

    // Its end: the line, and the button is Export again.
    let tally = queue::Tally {
        exported: 1,
        canceled: 1,
        ..queue::Tally::default()
    };
    deliver(&app, Outcome::SetDone { set, tally });
    assert!(!app.get_export_running());
    assert!(!app.get_export_stopping());
    assert!(state.borrow().work.exporting.is_none());
    assert!(
        app.get_export_line()
            .starts_with("export stopped: 1 of 2 exported to"),
        "{}",
        app.get_export_line()
    );
    assert_eq!(app.get_status(), "");
}

#[test]
fn an_empty_mark_keeps_the_sheet_up_and_says_why() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    state.borrow_mut().current = Some(0);
    app.set_export_mark(sheet::MARK_IMAGE.into());
    app.set_export_mark_image("".into());
    app.set_export_open(false);
    app.invoke_export();
    assert!(app.get_export_open());
    assert!(app.get_status().contains("no PNG"), "{}", app.get_status());
    app.set_export_mark(sheet::MARK_TEXT.into());
    app.set_export_mark_text("  ".into());
    app.set_export_open(false);
    app.invoke_export();
    assert!(app.get_export_open());
    assert!(
        app.get_status().contains("text is empty"),
        "{}",
        app.get_status()
    );
}

#[test]
fn a_subfolder_exports_beside_each_frame_without_a_chooser() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    state.borrow_mut().current = Some(0);
    // One that climbs out is refused, and the sheet stays up.
    app.set_export_subfolder("../out".into());
    app.set_export_open(false);
    app.invoke_export();
    assert!(app.get_export_open());
    assert!(state.borrow().work.exporting.is_none());
    assert!(
        app.get_status().starts_with("not exported: the subfolder"),
        "{}",
        app.get_status()
    );
    // One that goes down: the frame on screen is a set of one into
    // it, nothing asked, under the sheet's own policy.
    app.set_export_subfolder(" export ".into());
    app.set_export_on_exists("Skip".into());
    app.invoke_export();
    let st = state.borrow();
    assert!(!st.work.export_choosing);
    let set = st.work.exporting.as_ref().expect("a set, with no chooser");
    assert_eq!(set.total, 1);
    assert_eq!(set.folder, None);
    assert_eq!(set.sub.as_deref(), Some(Path::new("export")));
    assert_eq!(set.on_exists, export::OnExists::Skip);
    assert!(set.place().starts_with("into export"), "{}", set.place());
}

/// The sheet's primary button reads Export, for one frame and for a
/// set alike, since no dialog follows; the chooser is the Folder
/// row's Choose button, and there is no Choose file. The line under a
/// typed subfolder names it by the reading the export goes by, and where
/// it is; one the export refuses stops the click.
#[test]
fn the_primary_button_reads_export_and_a_line_names_the_subfolder() {
    let app = crate::testing::window(2);
    // Tall enough that the line is not scrolled out of view.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    let (first, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    use crate::testing::{count_id, label_of};
    let (title, button) = ("ExportSheet::title", "ExportSheet::export-button");
    assert_eq!(count_id(&app, button), 0, "the sheet closed");
    app.set_export_open(true);
    // The title and the button say Export.
    assert_eq!(label_of(&app, title), crate::tr!("Export"));
    assert_eq!(label_of(&app, button), crate::tr!("Export"));
    // The Folder row's button chooses a folder, not a file.
    assert_eq!(
        label_of(&app, "ExportSheet::folder-choose-button"),
        crate::tr!("Choose..."),
        "the Folder row's"
    );
    assert_eq!(count_id(&app, "ExportSheet::queue-add-button"), 1);
    // A set: the title counts the frames, the button is the same.
    app.set_set_count(3);
    assert_eq!(
        label_of(&app, title),
        crate::tr!("Export {n} frame" | "Export {n} frames" % 3)
    );
    assert_eq!(label_of(&app, button), crate::tr!("Export"), "the button");

    let long = "a-very-long-subfolder/for-the-web-gallery";
    app.set_export_subfolder(long.into());
    let line = || label_of(&app, "ExportSheet::subfolder-line-text");
    assert_eq!(line(), format!("Saved in {long} beside each original."));
    first.borrow_mut().work.export_last_folder = Some(PathBuf::from("/out"));
    app.set_export_place(sheet::IN_FOLDER.into());
    assert_eq!(line(), format!("Saved in {long} in the Output folder."));
    app.set_export_place(sheet::BESIDE.into());
    assert_eq!(app.invoke_export_subfolder_name(long.into()), long);
    for typed in ["../out", "/tmp/x", ".", "{yyyy}", "a/{name}", "}"] {
        assert!(!app.invoke_export_subfolder_problem(typed.into()).is_empty());
        // And a click on it is refused.
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
        state.borrow_mut().current = Some(0);
        app.set_export_subfolder(typed.into());
        app.set_export_open(false);
        app.invoke_export();
        assert!(app.get_export_open(), "{typed}");
        assert!(state.borrow().work.exporting.is_none(), "{typed}");
    }
}

#[test]
fn overwrite_names_every_file_there_and_waits_for_an_answer() {
    let dir = crate::testing::scratch_dir("overwrite");
    std::fs::create_dir_all(dir.join("export")).unwrap();
    let files: Vec<PathBuf> = (0..3)
        .map(|i| {
            let f = dir.join(format!("IMG_{i:04}.CR3"));
            std::fs::write(&f, b"").unwrap();
            f
        })
        .collect();
    // Two of the three are there already.
    for i in [0, 2] {
        std::fs::write(dir.join("export").join(format!("IMG_{i:04}.jpg")), b"").unwrap();
    }
    let app = crate::testing::window(3);
    let (state, worker) = crate::testing::state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.picked = vec![0, 1, 2];
    }
    app.set_export_subfolder("export".into());
    app.set_export_on_exists("Overwrite".into());
    let ask = || {
        app.invoke_export();
        assert!(app.get_overwrite_open());
        assert!(
            state.borrow().work.exporting.is_none(),
            "nothing written yet"
        );
    };

    ask();
    assert_eq!(app.get_overwrite_title(), "2 files are there already");
    let listed: Vec<String> = app
        .get_overwrite_files()
        .iter()
        .map(|f| f.to_string())
        .collect();
    assert_eq!(
        listed,
        vec![
            dir.join("export")
                .join("IMG_0000.jpg")
                .display()
                .to_string(),
            dir.join("export")
                .join("IMG_0002.jpg")
                .display()
                .to_string(),
        ]
    );
    // Another Export waits for the answer.
    app.set_status("".into());
    app.invoke_export();
    assert!(state.borrow().work.export_pending.is_some());
    // No: nothing goes, and Export is free again.
    app.invoke_overwrite_answered(0);
    assert!(!app.get_overwrite_open());
    assert_eq!(crate::testing::toast(&app), "export canceled");
    assert!(state.borrow().work.exporting.is_none() && !state.borrow().work.export_choosing);

    // Keep both: the set, under Increment.
    ask();
    app.invoke_overwrite_answered(1);
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.on_exists, export::OnExists::Increment);
    assert_eq!(set.total, 3);
    state.borrow_mut().work.exporting = None;

    // Overwrite: the set, under Overwrite.
    ask();
    app.invoke_overwrite_answered(2);
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.on_exists, export::OnExists::Overwrite);
    state.borrow_mut().work.exporting = None;

    // Nothing there: no question.
    for i in [0, 2] {
        std::fs::remove_file(dir.join("export").join(format!("IMG_{i:04}.jpg"))).unwrap();
    }
    app.invoke_export();
    assert!(!app.get_overwrite_open());
    assert!(state.borrow().work.exporting.is_some());
    state.borrow_mut().work.exporting = None;
    // The sets the worker took make the export folder again if they
    // run on past the removal.
    assert!(worker.stop_all(Duration::from_secs(20)), "the worker stops");
    crate::testing::remove_dir_retry(&dir);
}

/// Into the frames' own folder: a file there greycard did not write is
/// not even asked about, and one that was ours and has other bytes of
/// the same size now stays though the question is answered Overwrite.
/// Each export goes beside.
#[test]
fn in_the_own_folder_overwrite_answered_leaves_what_we_did_not_write() {
    let app = crate::testing::window(2);
    let dir = crate::testing::scratch_dir("overwrite-own");
    let sources = vec![dir.join("a.png"), dir.join("b.png")];
    for s in &sources {
        picture(s);
    }
    let (theirs, retouched) = (dir.join("a.jpg"), dir.join("b.jpg"));
    std::fs::write(&theirs, b"camera").unwrap();
    std::fs::write(&retouched, b"ours, at first").unwrap();
    let (state, worker) = crate::testing::state_for(&app, sources);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.picked = vec![0, 1];
        st.work.export_last_folder = Some(dir.to_path_buf());
        app.set_export_place(crate::sheet::IN_FOLDER.into());
        let (bytes, hash) = queue::hash_file(&retouched).unwrap();
        let proof = queue::Proof {
            fingerprint: None,
            bytes: Some(bytes),
            hash: Some(hash),
        };
        let edit = st.sidecars[1].current().clone();
        assert!(st.sidecars[1].record_export(&edit, proof.record(&retouched, None, 1)));
    }
    std::fs::write(&retouched, b"theirs by now!").unwrap();
    app.set_export_on_exists("Overwrite".into());
    app.invoke_export();
    assert!(app.get_overwrite_open());
    assert_eq!(app.get_overwrite_title(), "b.jpg is there already");
    app.invoke_overwrite_answered(2);
    let start = Instant::now();
    for name in ["a-1.jpg", "b-1.jpg"] {
        while !dir.join(name).exists() {
            assert!(start.elapsed() < Duration::from_secs(60), "{name} written");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    assert_eq!(std::fs::read(&theirs).unwrap(), b"camera");
    assert_eq!(std::fs::read(&retouched).unwrap(), b"theirs by now!");
    assert!(worker.stop_all(Duration::from_secs(20)), "the worker stops");
    crate::testing::remove_scratch(state, &dir);
}

/// Overwrite asks about the files the set will write, a version's
/// included: the version's file there is asked about, and a name
/// the set does not write is not.
#[test]
fn overwrite_asks_about_a_version_s_file() {
    let dir = crate::testing::scratch_dir("overwrite-version");
    std::fs::create_dir_all(dir.join("export")).unwrap();
    let file = dir.join("IMG_0000.CR3");
    std::fs::write(&file, b"").unwrap();
    for there in ["IMG_0000-Warm.jpg", "IMG_0000-1.jpg"] {
        std::fs::write(dir.join("export").join(there), b"").unwrap();
    }
    let app = crate::testing::window(1);
    let (state, worker) = crate::testing::state_for(&app, vec![file]);
    {
        let mut st = state.borrow_mut();
        st.sidecars[0].new_version(None, Some("Warm")).unwrap();
        crate::versions::settle(&mut st, &app, &worker);
    }
    app.invoke_select(0);
    app.invoke_step(1, true);
    app.set_export_subfolder("export".into());
    app.set_export_on_exists("Overwrite".into());
    app.invoke_export();
    assert!(app.get_overwrite_open());
    assert_eq!(
        app.get_overwrite_title(),
        "IMG_0000-Warm.jpg is there already"
    );
    app.invoke_overwrite_answered(0);
    crate::testing::remove_scratch(state, &dir);
}

/// Overwrite if changed asks before writing over any file but the one
/// the frame's newest record proves it wrote: one rewritten since by
/// another program, one whose record holds no hash (a build from before
/// it, or one that dropped it), and one nobody recorded are all asked
/// about. The one that is ours goes to the worker, which hashes it
/// before it passes it over or writes over it.
#[test]
fn overwrite_if_changed_asks_about_every_file_not_proved_ours() {
    let dir = crate::testing::scratch_dir("overwrite-if-changed-ui");
    std::fs::create_dir_all(dir.join("export")).unwrap();
    let files: Vec<PathBuf> = (0..4)
        .map(|i| dir.join(format!("IMG_000{i}.CR3")))
        .collect();
    for f in &files {
        std::fs::write(f, b"").unwrap();
    }
    let outs: Vec<PathBuf> = (0..4)
        .map(|i| dir.join("export").join(format!("IMG_000{i}.jpg")))
        .collect();
    for out in &outs {
        std::fs::write(out, b"as-written").unwrap();
    }
    let app = crate::testing::window(4);
    let (state, worker) = crate::testing::state_for(&app, files.clone());
    app.set_export_subfolder("export".into());
    app.set_export_on_exists("Overwrite if changed".into());
    {
        let mut st = state.borrow_mut();
        let (bytes, hash) = queue::hash_file(&outs[0]).unwrap();
        let proof = queue::Proof {
            fingerprint: Some("then".into()),
            bytes: Some(bytes),
            hash: Some(hash),
        };
        for (i, proof) in [
            proof.clone(),
            proof.clone(),
            queue::Proof {
                hash: None,
                ..proof
            },
        ]
        .into_iter()
        .enumerate()
        {
            let edit = st.sidecars[i].current().clone();
            st.sidecars[i].record_export(&edit, proof.record(&outs[i], None, 1_800_000_000));
        }
    }
    // Another program's since, of another size.
    std::fs::write(&outs[1], b"edited elsewhere").unwrap();

    app.invoke_select(0);
    app.invoke_export();
    assert!(!app.get_overwrite_open(), "the frame's own file");
    assert!(state.borrow().work.exporting.is_some());
    state.borrow_mut().work.exporting = None;

    for _ in 1..4 {
        app.invoke_step(1, true);
    }
    app.invoke_export();
    assert!(app.get_overwrite_open());
    let listed: Vec<String> = app
        .get_overwrite_files()
        .iter()
        .map(|f| f.to_string())
        .collect();
    let asked: Vec<String> = outs[1..].iter().map(|p| p.display().to_string()).collect();
    assert_eq!(listed, asked);
    // Overwrite keeps the policy: the frame's own file is still passed
    // over when current.
    app.invoke_overwrite_answered(2);
    let confirmed = state
        .borrow()
        .work
        .exporting
        .clone()
        .expect("export started after confirmation");
    assert_eq!(confirmed.on_exists, export::OnExists::OverwriteIfChanged);
    // The files it named go with the set, or the worker would write
    // beside them.
    assert_eq!(confirmed.over, outs[1..]);
    assert!(confirmed.beside.is_empty());
    // The set the worker took makes its folder again if it runs on
    // past the removal.
    assert!(worker.stop_all(Duration::from_secs(20)), "the worker stops");
    crate::testing::remove_scratch(state, &dir);
}

/// The sheet's Overwrite under Overwrite if changed reaches the disk:
/// the file it named is written over, and nothing goes beside it.
#[test]
fn overwrite_answered_under_overwrite_if_changed_writes_over_the_file() {
    let dir = crate::testing::scratch_dir("overwrite-if-changed-bytes");
    let source = dir.join("frame.png");
    picture(&source);
    let out = dir.join("export");
    std::fs::create_dir_all(&out).unwrap();
    let theirs = out.join("frame.jpg");
    std::fs::write(&theirs, b"someone's own").unwrap();
    let app = crate::testing::window(1);
    let (state, worker) = crate::testing::state_for(&app, vec![source]);
    app.set_export_subfolder("export".into());
    app.set_export_on_exists("Overwrite if changed".into());
    app.invoke_select(0);
    app.invoke_export();
    assert!(app.get_overwrite_open());
    assert_eq!(std::fs::read(&theirs).unwrap(), b"someone's own");
    app.invoke_overwrite_answered(2);
    let set = state.borrow().work.exporting.clone().expect("the set runs");
    let start = Instant::now();
    while set.tally() == queue::Tally::default() {
        assert!(start.elapsed() < Duration::from_secs(60), "it is written");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(set.tally().exported, 1, "{:?}", set.tally());
    assert!(std::fs::read(&theirs).unwrap().starts_with(&[0xFF, 0xD8]));
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
    assert!(worker.stop_all(Duration::from_secs(20)), "the worker stops");
    crate::testing::remove_scratch(state, &dir);
}

/// Keep both answered twice under Overwrite if changed, the settings
/// changed between: two new files, the first as it was, though a record
/// proves it the frame's own and stale.
#[test]
fn keep_both_answered_again_takes_another_name() {
    let dir = crate::testing::scratch_dir("keep-both-twice");
    let source = dir.join("frame.png");
    picture(&source);
    let out = dir.join("export");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("frame.jpg"), b"someone's own").unwrap();
    let app = crate::testing::window(1);
    let (worker, heard) = crate::testing::heard_worker();
    let state = crate::testing::state_with(&app, vec![source], worker.clone());
    app.set_export_subfolder("export".into());
    app.set_export_on_exists("Overwrite if changed".into());
    app.invoke_select(0);
    let mut first = Vec::new();
    for (quality, name) in [(90.0, "frame-1.jpg"), (40.0, "frame-2.jpg")] {
        app.set_export_quality(quality);
        app.invoke_export();
        assert!(app.get_overwrite_open());
        app.invoke_overwrite_answered(1);
        assert_eq!(crate::testing::run_set(&app, &heard).exported, 1);
        assert!(out.join(name).is_file(), "{name}");
        let made = std::fs::read(out.join("frame-1.jpg")).unwrap();
        if first.is_empty() {
            first = made;
        } else {
            assert!(first == made, "the first is as it was");
        }
    }
    assert_eq!(
        std::fs::read(out.join("frame.jpg")).unwrap(),
        b"someone's own"
    );
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 3);
    assert!(worker.stop_all(Duration::from_secs(20)), "the worker stops");
    crate::testing::remove_scratch(state, &dir);
}

/// Keep both under Overwrite if changed, with three frames' own current
/// files and one stranger's: only the stranger's file, which the sheet
/// named, is written beside; the set keeps its policy, so the frames'
/// own files are passed over, not doubled.
#[test]
fn keep_both_under_overwrite_if_changed_writes_beside_only_what_was_named() {
    let dir = crate::testing::scratch_dir("keep-both-if-changed");
    std::fs::create_dir_all(dir.join("export")).unwrap();
    let files: Vec<PathBuf> = (0..4)
        .map(|i| dir.join(format!("IMG_000{i}.CR3")))
        .collect();
    for f in &files {
        std::fs::write(f, b"").unwrap();
    }
    let outs: Vec<PathBuf> = (0..4)
        .map(|i| dir.join("export").join(format!("IMG_000{i}.jpg")))
        .collect();
    for out in &outs {
        std::fs::write(out, b"as-written").unwrap();
    }
    let app = crate::testing::window(4);
    let (state, worker) = crate::testing::state_for(&app, files.clone());
    app.set_export_subfolder("export".into());
    app.set_export_on_exists("Overwrite if changed".into());
    {
        let mut st = state.borrow_mut();
        let (bytes, hash) = queue::hash_file(&outs[0]).unwrap();
        let proof = queue::Proof {
            fingerprint: Some("current".into()),
            bytes: Some(bytes),
            hash: Some(hash),
        };
        for (i, out) in outs.iter().enumerate().take(3) {
            let edit = st.sidecars[i].current().clone();
            st.sidecars[i].record_export(&edit, proof.clone().record(out, None, 1_800_000_000));
        }
    }
    app.invoke_select(0);
    for _ in 1..4 {
        app.invoke_step(1, true);
    }
    app.invoke_export();
    assert!(app.get_overwrite_open());
    let listed: Vec<String> = app
        .get_overwrite_files()
        .iter()
        .map(|f| f.to_string())
        .collect();
    assert_eq!(listed, vec![outs[3].display().to_string()]);
    app.invoke_overwrite_answered(1);
    let set = state
        .borrow()
        .work
        .exporting
        .clone()
        .expect("export started after Keep both");
    assert_eq!(set.on_exists, export::OnExists::OverwriteIfChanged);
    assert_eq!(set.beside, vec![outs[3].clone()]);
    // The set the worker took makes its folder again if it runs on
    // past the removal.
    assert!(worker.stop_all(Duration::from_secs(20)), "the worker stops");
    crate::testing::remove_scratch(state, &dir);
}

/// `{date}` and `{camera}` come from the index's row and read
/// nothing from a file it holds; a file it does not hold is read
/// once while the sheet is up, however often the line asks.
#[test]
fn the_name_line_reads_a_file_only_when_the_index_has_no_row() {
    use greycard_library::fixture::{R5, write_frame};
    let dir = crate::testing::scratch_dir("export-name-index");
    let files = vec![dir.join("a.tif"), dir.join("b.tif")];
    write_frame(&files[0], &R5, 1);
    write_frame(&files[1], &R5, 2);
    let mut lib = greycard_library::Library::open_in_memory().unwrap();
    lib.index_file(&files[0]).unwrap();
    let id = lib.by_path(&files[0]).unwrap().unwrap().id;
    // Gone from the disk: what the line says is the index's.
    std::fs::remove_file(&files[0]).unwrap();
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.index_ids = vec![Some(id), None];
        st.views.index_reader = Some(lib);
        st.sidecars[0].meta.time_shift = 9 * 3600;
        st.work.export_last_folder = Some(dir.join("out"));
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    forget_shots();
    let read = || SHOTS_READ.with(|n| *n.borrow());
    let before = read();
    let line =
        |pattern: &str| name_example(&state.borrow(), pattern, "", sheet::BESIDE, "JPEG", "All");
    assert_eq!(line("{date} {camera}"), "2024-08-25 Canon EOS R5.jpg");
    // The line shows the path as the system writes it.
    assert_eq!(
        line("{yyyy}/{mm}/{dd}-{name}").replace('\\', "/"),
        "2024/08/25-a.jpg"
    );
    assert_eq!(read(), before, "nothing read for an indexed file");
    state.borrow_mut().current = Some(1);
    line("{yyyy}/{mm}/{dd}-{name}");
    assert_eq!(read(), before + 1, "date parts read an unindexed file");
    line("{camera}");
    line("{camera} {date}");
    assert_eq!(read(), before + 1, "read once");
    app.invoke_export_sheet_opened();
    line("{camera}");
    assert_eq!(read(), before + 2, "again once the sheet opens again");
    // A pattern with neither reads nothing.
    forget_shots();
    line("{seq} {name}");
    assert_eq!(read(), before + 2);
    crate::testing::remove_scratch(state, &dir);
}

/// `{folder}` is the frame's folder under its library root, found by the
/// canonical path the list's read gave, in the line and in the set alike,
/// and the folder's own name under no root.
#[test]
fn a_folder_in_the_name_is_the_place_under_the_library_root() {
    let files: Vec<PathBuf> = ["/link/A.CR3", "/photos/B.CR3", "/else/day/C.CR3"]
        .map(PathBuf::from)
        .to_vec();
    let dir = crate::testing::scratch_dir("export-name-folder");
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, files.clone());
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.library.roots = greycard_library::Roots::from_list(vec!["/photos".into()]);
        st.views
            .library
            .canonical
            .insert("/link".into(), "/photos/2026/Budapest".into());
        st.work.export_last_folder = Some(dir.join("out"));
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    let pattern = "{folder}/{name}";
    let line = name_example(
        &state.borrow(),
        pattern,
        "",
        sheet::IN_FOLDER,
        "JPEG",
        "All",
    );
    assert_eq!(line.replace('\\', "/"), "2026/Budapest/A.jpg");
    let frames: SetFrames = files
        .into_iter()
        .map(|file| (file, Edit::default(), 0, false, None))
        .collect();
    assert_eq!(
        set_stems(&state.borrow(), &frames, pattern),
        ["2026/Budapest/A", "B", "day/C"]
    );
    crate::testing::remove_scratch(state, &dir);
}

/// A frame whose file is gone still names itself by the index row's
/// capture day when the pattern asks for milliseconds: only the
/// milliseconds are unknown, written as zero.
#[test]
fn an_offline_frames_name_with_ms_keeps_the_index_rows_date() {
    use greycard_library::fixture::{R5, write_frame};
    let dir = crate::testing::scratch_dir("export-name-offline-ms");
    let files = vec![dir.join("a.tif")];
    write_frame(&files[0], &R5, 1);
    let mut lib = greycard_library::Library::open_in_memory().unwrap();
    lib.index_file(&files[0]).unwrap();
    let id = lib.by_path(&files[0]).unwrap().unwrap().id;
    // Gone from the disk: only the index knows when it was taken.
    std::fs::remove_file(&files[0]).unwrap();
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.index_ids = vec![Some(id)];
        st.views.index_reader = Some(lib);
        st.sidecars[0].meta.time_shift = 9 * 3600;
        st.work.export_last_folder = Some(dir.join("out"));
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    forget_shots();
    let read = || SHOTS_READ.with(|n| *n.borrow());
    let before = read();
    let line = || {
        name_example(
            &state.borrow(),
            "{date}-{ms}",
            "",
            sheet::BESIDE,
            "JPEG",
            "All",
        )
    };
    assert_eq!(line(), "2024-08-25-000.jpg");
    assert_eq!(line(), "2024-08-25-000.jpg");
    assert_eq!(read(), before + 1, "the offline frame is read once");
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn time_tokens_read_milliseconds_for_indexed_and_unindexed_frames() {
    use greycard_library::fixture::{R5, write_frame_with_subseconds};
    let dir = crate::testing::scratch_dir("export-name-milliseconds");
    let files = vec![dir.join("a.tif"), dir.join("b.tif")];
    for (i, file) in files.iter().enumerate() {
        write_frame_with_subseconds(file, &R5, i as u16, Some("007"));
    }
    let mut lib = greycard_library::Library::open_in_memory().unwrap();
    lib.index_file(&files[0]).unwrap();
    let id = lib.by_path(&files[0]).unwrap().unwrap().id;
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, files.clone());
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.index_ids = vec![Some(id), None];
        st.views.index_reader = Some(lib);
        st.sidecars[0].meta.time_shift = 9 * 3600;
        st.sidecars[1].meta.time_shift = 9 * 3600;
        st.work.export_last_folder = Some(dir.join("out"));
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    forget_shots();
    let pattern = "{yyyy}{mm}{dd}-{hours}{mins}{secs}-{ms}";
    let line = || name_example(&state.borrow(), pattern, "", sheet::BESIDE, "JPEG", "All");
    assert_eq!(line(), "20240825-003239-007.jpg");
    state.borrow_mut().current = Some(1);
    assert_eq!(line(), "20240825-003239-007.jpg");
    let frames: SetFrames = files
        .into_iter()
        .map(|file| (file, Edit::default(), 0, false, None))
        .collect();
    assert_eq!(
        set_stems(&state.borrow(), &frames, pattern),
        ["20240825-003239-007", "20240825-003239-007"]
    );
    crate::testing::remove_scratch(state, &dir);
}

/// Where the element `id` is, and how big, if it is on show: the
/// topmost of several.
fn shown_id(app: &App, id: &str) -> Option<(slint::LogicalPosition, slint::LogicalSize)> {
    use i_slint_backend_testing::ElementHandle;
    // A control a property has just brought in is built on the
    // next event: a pointer move at the corner, where nothing is.
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
    ElementHandle::find_by_element_id(app, id)
        .map(|e| (e.absolute_position(), e.size()))
        .min_by(|a, b| a.0.y.total_cmp(&b.0.y))
}

fn wheel(app: &App, x: f32, y: f32, delta_y: f32) {
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(x, y),
            delta_x: 0.0,
            delta_y,
        });
}

#[test]
fn a_wheel_over_an_open_sheet_leaves_the_picture_alone() {
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 600.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    // Where the picture is and how big: each wheel is judged on its
    // own, as a swipe out and its swipe back would cancel.
    let view = || {
        let st = state.borrow();
        (st.develop.zoom, st.develop.center)
    };
    // Left of any sheet's card, over the picture.
    let (x, y) = (400.0, 300.0);
    let before = view();
    wheel(&app, x, y, 60.0);
    assert_ne!(view(), before, "with no sheet up, the wheel zooms there");
    let still = |at: (f32, f32), what: &str| {
        for delta in [60.0, -60.0, 15.0, -15.0] {
            let before = view();
            wheel(&app, at.0, at.1, delta);
            assert_eq!(view(), before, "{what}, by {delta}");
        }
    };

    type Open = fn(&App, bool);
    let sheets: [(&str, Open); 7] = [
        ("export", |a, on| a.set_export_open(on)),
        ("preset", |a, on| a.set_preset_open(on)),
        ("import", |a, on| a.set_import_open(on)),
        ("settings", |a, on| a.set_settings_open(on)),
        ("archive", |a, on| a.set_archive_open(on)),
        ("sync", |a, on| a.set_sync_open(on)),
        ("match", |a, on| a.set_match_open(on)),
    ];
    for (name, open) in sheets {
        open(&app, true);
        // Its surround, and the middle of the window, where its
        // card is.
        still((x, y), &format!("the {name} sheet's surround"));
        still((750.0, 300.0), &format!("the {name} sheet's card"));
        open(&app, false);
    }

    // The export sheet's own header and buttons, outside its
    // scrolled choices, and those choices scrolled to either end.
    app.set_export_mark("Text".into());
    app.set_export_open(true);
    let (title, _) = shown_id(&app, "ExportSheet::title").expect("the title");
    let (cancel, size) = shown_id(&app, "ExportSheet::cancel-button").expect("Cancel");
    let (format, _) = shown_id(&app, "ExportSheet::format-row").expect("the Format row");
    still((title.x + 4.0, title.y + 4.0), "the export sheet's header");
    still(
        (cancel.x + size.width / 2.0, cancel.y + size.height / 2.0),
        "the export sheet's buttons",
    );
    for _ in 0..20 {
        still((format.x + 4.0, format.y + 4.0), "the choices");
    }
}

/// The export sheet in every bundled language at 150 %: its label
/// column as wide as its widest label, so none is cut short, every
/// control still inside the card, and the card in the least window
/// the window goes to and in 1024 by 640. English keeps the 68 px
/// column it has always had.
#[test]
fn the_export_sheet_labels_fit_at_150_percent_in_each_language() {
    use i_slint_backend_testing::ElementHandle;
    let languages =
        std::iter::once("").chain(crate::i18n::languages().into_iter().map(|(tag, _)| tag));
    for language in languages {
        let app = crate::testing::window(1);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        let _language = crate::testing::in_language(language);
        app.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
        // Tall enough that no row is scrolled out of view, with every
        // row the sheet has on show.
        app.window()
            .set_size(slint::LogicalSize::new(1024.0, 2000.0));
        app.set_export_mark("Text".into());
        app.set_export_size("Custom".into());
        app.set_export_border(true);
        app.set_export_open(true);
        crate::testing::settle(&app);
        let one = |id: &str| {
            ElementHandle::find_by_element_id(&app, &format!("ExportSheet::{id}"))
                .next()
                .unwrap_or_else(|| panic!("{language}: {id}"))
        };
        // Each label beside what it needs, measured by the sheet's own
        // hidden copy of its words.
        for (label, words) in [
            ("preset-words", "widest-preset"),
            ("format-words", "widest-format"),
            ("long-edge-words", "widest-long-edge"),
            ("pixels-words", "widest-pixels"),
            ("sharpen-words", "widest-sharpen"),
            ("color-words", "widest-color"),
            ("metadata-words", "widest-metadata"),
            ("subfolder-words", "widest-subfolder"),
            ("name-2-words", "widest-name"),
            ("if-it-exists-words", "widest-if-it-exists"),
            ("watermark-words", "widest-watermark"),
            ("text-words", "widest-text"),
        ] {
            let need = one(words).size().width;
            let has = one(label).size().width;
            assert!(need > 0.0, "{language}: {words} measured");
            assert!(
                has + 0.5 >= need.min(150.0),
                "{language}: {label} is {has} px for {need} px"
            );
            // One column for every label, 68 px at the least.
            assert_eq!(has, one("format-words").size().width, "{label}");
            assert!(has >= 68.0, "{language}: {label} is {has} px");
        }
        // A slider's label, its gap to the track kept.
        for (slider, words) in [
            ("quality-slider", "widest-quality"),
            ("width-slider", "widest-width"),
            ("size-slider", "widest-size"),
            ("margin-slider", "widest-margin"),
            ("opacity-slider", "widest-opacity"),
        ] {
            let need = one(words).size().width;
            let label = one(slider)
                .query_descendants()
                .match_id("EditSlider::label-words")
                .find_first()
                .unwrap_or_else(|| panic!("{language}: {slider}'s label"));
            let has = label.size().width;
            assert!(
                has + 0.5 >= need.min(150.0),
                "{language}: {slider}'s label is {has} px for {need} px"
            );
        }
        // Every control inside the card's padding (`Theme.space-5`), and
        // the card as wide as English's but for what the column adds.
        let card = one("card");
        let right = card.absolute_position().x + card.size().width - 24.0;
        let column = one("format-words").size().width;
        assert_eq!(
            card.size().width,
            540.0 + column - 68.0,
            "{language}: the card"
        );
        for kind in [
            "Segmented",
            "TextField",
            "IconChoice",
            "EditSlider",
            "PanelButton",
        ] {
            for c in card.query_descendants().match_inherits(kind).find_all() {
                let end = c.absolute_position().x + c.size().width;
                assert!(
                    end <= right + 0.5,
                    "{language}: a {kind} ends at {end}, the card's padding at {right}"
                );
            }
        }
        // And in the least window the card fits it, Export in reach.
        let least = (app.get_least_width(), app.get_least_height());
        for (width, height) in [least, (1024.0, 640.0)] {
            app.window()
                .set_size(slint::LogicalSize::new(width, height));
            crate::testing::settle(&app);
            let card = one("card");
            let (at, size) = (card.absolute_position(), card.size());
            assert!(
                at.x >= 0.0 && at.x + size.width <= width && at.y + size.height <= height,
                "{language} in {width} by {height}: the card at {at:?} {size:?}"
            );
            let cancel = one("cancel-button");
            assert!(
                cancel.absolute_position().y + cancel.size().height <= height,
                "{language} in {width} by {height}: Cancel in reach"
            );
        }
    }
}

#[test]
fn the_export_sheet_fits_a_short_window_and_its_choices_scroll() {
    let app = crate::testing::window(1);
    // Just over the shortest the window goes.
    let height = 520.0;
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, height));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    // Everything that makes it tall: a watermark's block and the
    // queue's row.
    app.set_export_mark("Text".into());
    app.set_export_queue_sets(2);
    app.set_export_queue_line("2 sets waiting".into());
    state.borrow_mut().work.export_last_folder = Some(PathBuf::from("/out"));
    app.set_export_place(sheet::IN_FOLDER.into());
    app.set_export_open(true);

    let bottom = |id: &str| {
        let (at, size) = shown_id(&app, id).unwrap_or_else(|| panic!("{id} on show"));
        at.y + size.height
    };
    // Every button in the window, below the choices, and the
    // Folder row with them: its folder by the path it shows.
    for id in [
        "ExportSheet::folder-line-text",
        "ExportSheet::folder-reset-button",
        "ExportSheet::folder-choose-button",
        "ExportSheet::cancel-button",
        "ExportSheet::queue-add-button",
        "ExportSheet::queue-run-button",
        "ExportSheet::queue-clear-button",
    ] {
        assert!(bottom(id) <= height, "{id} at {} in {height}", bottom(id));
    }
    let (title, _) = shown_id(&app, "ExportSheet::title").expect("the title");
    let (cancel, _) = shown_id(&app, "ExportSheet::cancel-button").expect("Cancel");
    let (folder, _) = shown_id(&app, "ExportSheet::folder-line-text").expect("the Folder row");
    // The watermark's strength is past the fold, until the choices
    // are scrolled to it.
    assert!(
        shown_id(&app, "ExportSheet::opacity-slider").is_none(),
        "the choices are taller than their view"
    );
    let (format, _) = shown_id(&app, "ExportSheet::format-row").expect("the Format row");
    for _ in 0..20 {
        wheel(&app, format.x + 4.0, format.y + 4.0, -60.0);
    }
    let (opacity, size) =
        shown_id(&app, "ExportSheet::opacity-slider").expect("scrolled to Opacity");
    assert!(
        opacity.y + size.height <= folder.y,
        "above the folder and buttons"
    );
    assert_eq!(
        shown_id(&app, "ExportSheet::title").expect("the title").0,
        title,
        "the header stays"
    );
    assert_eq!(
        shown_id(&app, "ExportSheet::cancel-button")
            .expect("Cancel")
            .0,
        cancel,
        "the buttons stay"
    );
    assert_eq!(
        shown_id(&app, "ExportSheet::folder-line-text")
            .expect("the Folder row")
            .0,
        folder,
        "the folder stays"
    );
}

/// A set of one ends on the file's own line, as the frame on screen
/// always did: its name, the rename Increment made and what the edit
/// went without, none of which a set's count says. A set of two ends
/// on the count.
#[test]
fn a_set_of_one_ends_on_the_file_s_own_line() {
    let app = crate::testing::window(2);
    let dir = crate::testing::scratch_dir("export-one-line");
    std::fs::create_dir_all(&dir).unwrap();
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.work.export_last_folder = Some(dir.to_path_buf());
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    app.invoke_export();
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.total, 1);
    // Taken off the worker's own answers: the frame was renamed and
    // went without a look.
    let source = state.borrow().files[0].clone();
    let path = dir.join("IMG_0000-1.jpg");
    let note = "IMG_0000.jpg was there already: wrote IMG_0000-1.jpg";
    let left_out = vec!["look Faded: not on this machine".to_string()];
    let done = |done| Outcome::SetFrameDone {
        set: set.clone(),
        index: 0,
        source: source.clone(),
        edit: Edit::default(),
        version: None,
        done,
    };
    deliver(
        &app,
        done(queue::Done::Exported {
            path: path.clone(),
            seconds: 1.25,
            note: Some(note.into()),
            left_out: left_out.clone(),
            proof: Default::default(),
        }),
    );
    let tally = queue::Tally {
        exported: 1,
        ..queue::Tally::default()
    };
    deliver(
        &app,
        Outcome::SetDone {
            set: set.clone(),
            tally,
        },
    );
    let line = app.get_export_line().to_string();
    assert_eq!(line, exported_line(&path, 1.25, Some(note), &left_out));
    assert_eq!(app.get_status(), "", "said once, on the card");
    assert!(
        line.starts_with("exported IMG_0000-1.jpg in 1.25 s"),
        "{line}"
    );
    assert!(line.contains("was there already"), "{line}");
    assert!(
        line.contains(", without one thing the edit names"),
        "{line}"
    );
    assert!(state.borrow().work.export_one_line.is_none());
    assert!(state.borrow().work.exporting.is_none());

    // Skipped under Skip: the file's own line too, not a count of
    // nothing.
    app.invoke_export();
    let set = state.borrow().work.exporting.clone().expect("the set");
    let done = |done| Outcome::SetFrameDone {
        set: set.clone(),
        index: 0,
        source: source.clone(),
        edit: Edit::default(),
        version: None,
        done,
    };
    deliver(
        &app,
        done(queue::Done::Skipped {
            path: dir.join("IMG_0000.jpg"),
        }),
    );
    let tally = queue::Tally {
        skipped: 1,
        ..queue::Tally::default()
    };
    deliver(&app, Outcome::SetDone { set, tally });
    assert_eq!(
        app.get_export_line(),
        "IMG_0000.jpg is there already: nothing exported"
    );

    // Two frames: the count, as before.
    state.borrow_mut().views.picked = vec![0, 1];
    app.invoke_export();
    let set = state
        .borrow()
        .work
        .exporting
        .clone()
        .expect("the set of two");
    assert_eq!(set.total, 2);
    let tally = queue::Tally {
        exported: 2,
        ..queue::Tally::default()
    };
    deliver(&app, Outcome::SetDone { set, tally });
    assert!(
        app.get_export_line().starts_with("exported 2 frames"),
        "{}",
        app.get_export_line()
    );
    crate::testing::remove_dir_retry(&dir);
}

/// The card goes by itself only after a plain success, a new name
/// beside the earlier file and a write over it among them. An end that
/// tells of a problem (something the edit went without, a person's part
/// left out, a frame skipped or failed, nothing exported) is held until
/// Close, so what it says is not missed.
#[test]
fn an_end_that_tells_of_a_problem_holds_the_card() {
    let app = crate::testing::window(2);
    let dir = crate::testing::scratch_dir("export-held-notes");
    std::fs::create_dir_all(&dir).unwrap();
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.work.export_last_folder = Some(dir.to_path_buf());
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    let source = state.borrow().files[0].clone();
    // One set run to its end: `done` for each frame, then `tally`.
    let end = |picked: Vec<usize>, done: Vec<queue::Done>, tally: queue::Tally| {
        state.borrow_mut().views.picked = picked;
        app.invoke_export();
        let set = state.borrow().work.exporting.clone().expect("the set");
        for (index, done) in done.into_iter().enumerate() {
            deliver(
                &app,
                Outcome::SetFrameDone {
                    set: set.clone(),
                    index,
                    source: source.clone(),
                    edit: Edit::default(),
                    version: None,
                    done,
                },
            );
        }
        deliver(&app, Outcome::SetDone { set, tally });
        assert!(app.get_export_ended());
        app.get_export_ended_held()
    };
    let exported = |note: Option<&str>, left_out: &[&str]| queue::Done::Exported {
        path: dir.join("IMG_0000.jpg"),
        seconds: 1.0,
        note: note.map(str::to_string),
        left_out: left_out.iter().map(|s| s.to_string()).collect(),
        proof: Default::default(),
    };
    let tally = |exported, skipped, failed: usize, parts| queue::Tally {
        exported,
        skipped,
        failed: (0..failed)
            .map(|i| (format!("IMG_{i}"), "no".into()))
            .collect(),
        parts,
        ..queue::Tally::default()
    };
    // A set of one.
    assert!(!end(
        vec![],
        vec![exported(None, &[])],
        tally(1, 0, 0, (0, 0))
    ));
    // The notes in the policy's own words, still said on the card.
    use greycard_core::output::Resolved;
    let asked = dir.join("IMG_0000.jpg");
    let renamed = Resolved::Renamed {
        path: dir.join("IMG_0000-1.jpg"),
        asked: asked.clone(),
    };
    for resolved in [renamed, Resolved::Replaced(asked)] {
        let note = resolved.note().expect("a note");
        assert!(
            !end(
                vec![],
                vec![exported(Some(&note), &[])],
                tally(1, 0, 0, (0, 0))
            ),
            "{note}"
        );
        assert!(app.get_export_line().contains(&note), "{note}");
        assert!(
            end(
                vec![],
                vec![exported(Some(&note), &["look Faded: not on this machine"])],
                tally(1, 0, 0, (0, 0))
            ),
            "{note}, and something left out"
        );
    }
    assert!(
        end(
            vec![],
            vec![exported(None, &["look Faded: not on this machine"])],
            tally(1, 0, 0, (0, 0))
        ),
        "something left out"
    );
    assert!(
        end(
            vec![],
            vec![queue::Done::Skipped {
                path: dir.join("IMG_0000.jpg")
            }],
            tally(0, 1, 0, (0, 0))
        ),
        "nothing exported"
    );
    assert!(
        end(
            vec![],
            vec![queue::Done::Failed {
                message: "no".into()
            }],
            tally(0, 0, 1, (0, 0))
        ),
        "failed"
    );
    // A set of two, on its count.
    let two = || vec![0, 1];
    assert!(!end(two(), vec![], tally(2, 0, 0, (0, 0))));
    assert!(end(two(), vec![], tally(1, 1, 0, (0, 0))), "a skip");
    assert!(end(two(), vec![], tally(1, 0, 1, (0, 0))), "a failure");
    assert!(end(two(), vec![], tally(2, 0, 0, (1, 0))), "a part");
    assert!(end(two(), vec![], tally(0, 2, 0, (0, 0))), "none");
    crate::testing::remove_dir_retry(&dir);
}

/// A look at the folder that has not answered (a mount that keeps
/// it waiting) holds nothing up: Choose still opens, and a second
/// Export overtakes it; the first look's answer, come late, starts
/// nothing, and only the last one's exports.
#[test]
fn a_look_at_the_folder_that_is_slow_to_answer_holds_nothing_up() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-slow-look");
    let (first, second) = (dir.join("first"), dir.join("second"));
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.work.export_last_folder = Some(first.clone());
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    HELD.with(|h| *h.borrow_mut() = Some(Vec::new()));
    app.invoke_export();
    assert!(state.borrow().work.exporting.is_none(), "still looking");
    assert!(!state.borrow().work.export_choosing, "nothing held up");

    // Choose works meanwhile, and overtakes the look.
    CHOSEN.with(|c| *c.borrow_mut() = Some(Some(second.clone())));
    app.invoke_export_folder_choose();
    assert_eq!(
        state.borrow().work.export_last_folder.as_deref(),
        Some(second.as_path())
    );
    assert_eq!(
        app.get_status(),
        format!(
            "exports go to {}; the export waiting on {} was not started",
            second.display(),
            first.display()
        )
    );
    // Export again: a second look, at the new folder.
    app.invoke_export();
    let held = HELD.with(|h| h.borrow_mut().take()).expect("held");
    assert_eq!(held.len(), 2);
    let mut held = held.into_iter();
    // The first answers late: dropped.
    (held.next().unwrap())(&app);
    assert!(
        state.borrow().work.exporting.is_none(),
        "the late answer starts nothing"
    );
    // The second: the export, into the folder chosen.
    (held.next().unwrap())(&app);
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.folder.as_deref(), Some(second.as_path()));
    set.cancel();

    // A look that answers with an export under way since (the
    // queue's, say): not started, and said.
    HELD.with(|h| *h.borrow_mut() = Some(Vec::new()));
    state.borrow_mut().work.exporting = None;
    app.invoke_export();
    state.borrow_mut().work.exporting = Some(set);
    let held = HELD.with(|h| h.borrow_mut().take()).expect("held");
    for answer in held {
        answer(&app);
    }
    assert_eq!(
        app.get_status(),
        "not exported: another export is under way"
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A probe name taken already is passed over, never read as the
/// folder taking files, and no probe is left behind.
#[test]
fn the_folder_check_leaves_nothing_and_assumes_nothing() {
    let dir = crate::testing::scratch_dir("export-probe");
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(folder_problem(&dir), None);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing left");
    // The first name taken, by a check a crash left: the second.
    let left = dir.join("left-by-a-crash");
    std::fs::write(&left, b"kept").unwrap();
    let names = |attempt: u32| match attempt {
        0 => "left-by-a-crash".to_string(),
        _ => "second".to_string(),
    };
    assert_eq!(folder_problem_probing(&dir, names), None);
    assert!(!dir.join("second").exists(), "removed");
    // Every name taken: not read as the folder taking files.
    assert_eq!(
        folder_problem_probing(&dir, |_| "left-by-a-crash".to_string()),
        Some(format!("{} cannot be written to", dir.display()))
    );
    // And the file that was there is left as it was.
    assert_eq!(std::fs::read(&left).unwrap(), b"kept");
    crate::testing::remove_dir_retry(&dir);
}

/// The sheet takes the keys: Enter is Export, Escape Cancel. Enter
/// is nothing while Export is off, and a focused field keeps its
/// own: the preset's name saves it, and once that row goes Enter
/// exports again.
#[test]
fn enter_exports_and_escape_cancels_unless_a_field_has_it() {
    use crate::testing::{click, press, type_text};
    use slint::platform::Key;
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    state.borrow_mut().window.batch = true;
    // Tall enough that none of the sheet's rows is scrolled out of
    // view: one that is cannot be found.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    app.invoke_select(0);
    let exports = Rc::new(RefCell::new(0));
    let seen = exports.clone();
    app.on_export(move || *seen.borrow_mut() += 1);
    let saved = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = saved.clone();
    app.on_export_preset_saved(move |n| seen.borrow_mut().push(n.to_string()));
    let at = |id: &str| {
        use i_slint_backend_testing::ElementHandle;
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        let e = ElementHandle::find_by_element_id(&app, id)
            .next()
            .unwrap_or_else(|| panic!("no {id}"));
        let (p, s) = (e.absolute_position(), e.size());
        (p.x + s.width / 2.0, p.y + s.height / 2.0)
    };

    app.set_export_open(true);
    press(&app, Key::Return);
    assert!(!app.get_export_open());
    assert_eq!(*exports.borrow(), 1);

    app.set_export_open(true);
    press(&app, Key::Escape);
    assert!(!app.get_export_open());
    assert_eq!(*exports.borrow(), 1);

    // A subfolder the export refuses: Export is off, and so is
    // Enter.
    app.set_export_subfolder("../out".into());
    app.set_export_open(true);
    press(&app, Key::Return);
    assert!(app.get_export_open());
    assert_eq!(*exports.borrow(), 1);
    app.set_export_subfolder("".into());

    // The subfolder field focused: its Enter, not Export's.
    let (x, y) = at("ExportSheet::subfolder-field");
    click(&app, x + 120.0, y);
    press(&app, Key::Return);
    assert!(app.get_export_open());
    assert_eq!(*exports.borrow(), 1);
    press(&app, Key::Escape);
    assert!(!app.get_export_open());

    // The name row: Enter saves the preset and exports nothing,
    // then the keys are the sheet's and Enter exports.
    app.set_export_open(true);
    let (x, y) = at("ExportSheet::save-as-button");
    click(&app, x, y);
    type_text(&app, "Web");
    press(&app, Key::Return);
    assert_eq!(*saved.borrow(), ["Web"]);
    assert!(app.get_export_open());
    assert_eq!(*exports.borrow(), 1);
    press(&app, Key::Return);
    assert!(!app.get_export_open());
    assert_eq!(*exports.borrow(), 2);
}

/// The sheet says, under its Sharpen row, that a frame with an Output
/// sharpen goes by it instead: only when the export is made smaller or
/// enlarged, the row is not Off, and a frame to be exported has one that acts.
#[test]
fn the_sheet_says_an_output_sharpen_takes_its_sharpens_place() {
    use i_slint_backend_testing::ElementHandle;
    let app = crate::testing::window(2);
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    app.set_frame_width(4000);
    app.set_frame_height(3000);
    app.set_export_size("1024".into());
    app.set_export_sharpen("Standard".into());
    let said = |app: &crate::App| {
        crate::testing::settle(app);
        ElementHandle::find_by_element_id(app, "ExportSheet::output-sharpen-words").count()
    };
    let reopen = |app: &crate::App| {
        app.set_export_open(false);
        crate::testing::settle(app);
        app.set_export_open(true);
    };
    reopen(&app);
    assert_eq!(said(&app), 0, "no Output sharpen");
    app.set_output_sharpen_amount(0.6);
    reopen(&app);
    assert_eq!(said(&app), 1, "the frame's Output sharpen acts");
    app.set_export_sharpen("Off".into());
    assert_eq!(said(&app), 0, "the row Off");
    app.set_export_sharpen("Standard".into());
    app.set_export_size("Full".into());
    assert_eq!(said(&app), 0, "the export at full size");
    app.set_export_enlarge("2x".into());
    assert_eq!(said(&app), 1, "the export enlarged");
    app.set_export_enlarge("Off".into());
    app.set_export_size("1024".into());
    app.set_output_sharpen_enabled(false);
    reopen(&app);
    assert_eq!(said(&app), 0, "the section off");
}

/// The Embed profile switch shows what the export writes, read from
/// the sheet's own settings: on and standing down where the file is
/// not sRGB, whose profile goes in whatever it says, and the stored
/// choice where it is. Every space and format, a profile from a file,
/// one that does not serve, and a space this build does not know
/// (taken as sRGB), all with the stored switch off; a click on the
/// greyed switch changes nothing kept.
#[test]
fn the_embed_switch_shows_what_is_written() {
    use crate::testing::click;
    use greycard_render::export::{Format, Space};
    use i_slint_backend_testing::ElementHandle;
    let app = crate::testing::window(2);
    let dir = crate::testing::scratch_dir("embed-switch");
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    state.borrow_mut().window.batch = true;
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    app.invoke_select(0);
    let profile = dir.join("adobe.icc");
    std::fs::write(&profile, Space::AdobeRgb.icc().unwrap()).unwrap();
    let gone = dir.join("gone.icc");
    let switch = || {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        ElementHandle::find_by_element_id(&app, "ExportSheet::embed-toggle")
            .next()
            .expect("the Embed profile switch")
    };
    let flip = || {
        let e = switch();
        let (p, s) = (e.absolute_position(), e.size());
        click(&app, p.x + 4.0, p.y + s.height / 2.0);
    };
    app.set_export_embed(false);
    app.set_export_open(true);
    let spaces: Vec<String> = Space::ALL
        .into_iter()
        .chain(Space::GREY)
        .map(|s| s.name().to_string())
        .chain([
            profile.to_string_lossy().into_owned(),
            gone.to_string_lossy().into_owned(),
            "Dot Gain 20%".to_string(),
        ])
        .collect();
    let mut forced = 0;
    for space in &spaces {
        for format in Format::ALL {
            app.set_export_space(space.as_str().into());
            app.set_export_format(format.name().into());
            app.invoke_export_sheet_changed();
            let what = format!("{space} {}", format.name());
            let written = read_sheet(&app).settings().embeds_profile();
            let e = switch();
            assert_eq!(e.accessible_checked(), Some(written), "{what}");
            assert_eq!(e.accessible_enabled(), Some(!written), "{what}");
            if written {
                forced += 1;
                flip();
                assert!(!app.get_export_embed(), "{what}: the stored choice kept");
            }
        }
    }
    // Four wide spaces in every format, grey in all but a WebP, the
    // file in every format, and the one that does not serve; a stale
    // name is sRGB's, and both are free but in a JPEG XL, which names
    // its color always.
    assert_eq!(forced, 4 * 6 + 5 + 6 + 6 + 2);
    app.set_export_format("JPEG".into());
    app.set_export_space("sRGB".into());
    app.invoke_export_sheet_changed();
    flip();
    assert!(app.get_export_embed(), "a click on sRGB flips it");
    assert_eq!(switch().accessible_checked(), Some(true));
    app.set_export_open(false);
    crate::testing::remove_scratch(state, &dir);
}

/// Space on the switch flips it on sRGB; with the switch standing down
/// it changes nothing kept.
#[test]
fn space_on_the_greyed_embed_switch_changes_nothing() {
    use crate::testing::{click, press};
    use i_slint_backend_testing::ElementHandle;
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    state.borrow_mut().window.batch = true;
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    app.invoke_select(0);
    app.set_export_format("JPEG".into());
    app.set_export_space("sRGB".into());
    app.set_export_embed(false);
    app.invoke_export_sheet_changed();
    app.set_export_open(true);
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
    let switch = ElementHandle::find_by_element_id(&app, "ExportSheet::embed-toggle")
        .next()
        .expect("the Embed profile switch");
    let (p, s) = (switch.absolute_position(), switch.size());
    // Clicked, it has the keys; Space flips it back.
    click(&app, p.x + 4.0, p.y + s.height / 2.0);
    assert!(app.get_export_embed());
    press(&app, " ");
    assert!(!app.get_export_embed(), "Space on the free switch");
    app.set_export_space("Adobe RGB".into());
    app.invoke_export_sheet_changed();
    assert_eq!(switch.accessible_enabled(), Some(false));
    press(&app, " ");
    assert!(!app.get_export_embed(), "Space on the greyed switch");
    assert_eq!(switch.accessible_checked(), Some(true));
    assert!(app.get_export_open());
    app.set_export_open(false);
}

/// A field or a slider on the sheet hands the keys back to the
/// sheet, not the window: Enter after a typed Quality, or with
/// the slider focused, exports; Tab keeps its place. Escape answers the open question
/// first: the name row's Cancel, the queue's no.
#[test]
fn the_sheets_fields_and_sliders_hand_enter_back_to_the_sheet() {
    use crate::testing::{click, press, type_text};
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::Key;
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    state.borrow_mut().window.batch = true;
    // Tall enough that none of the sheet's rows is scrolled out of
    // view: one that is cannot be found.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    app.invoke_select(0);
    let exports = Rc::new(RefCell::new(0));
    let seen = exports.clone();
    app.on_export(move || *seen.borrow_mut() += 1);
    let quality = || {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        let e = ElementHandle::find_by_element_id(&app, "ExportSheet::quality-slider")
            .next()
            .expect("the Quality slider");
        (e.absolute_position(), e.size())
    };

    app.set_export_format("JPEG".into());
    app.set_export_quality(92.0);
    app.set_export_open(true);
    // The reading, at the slider's right end, typed over.
    let (p, s) = quality();
    click(&app, p.x + s.width - 12.0, p.y + s.height / 2.0);
    type_text(&app, "85");
    press(&app, Key::Return);
    assert_eq!(app.get_export_quality(), 85.0);
    assert!(app.get_export_open());
    assert_eq!(*exports.borrow(), 0);
    press(&app, Key::Return);
    assert!(!app.get_export_open());
    assert_eq!(*exports.borrow(), 1);

    // The slider's track clicked: Enter is not its own, and comes
    // to the sheet.
    app.set_export_open(true);
    let (p, s) = quality();
    click(&app, p.x + 90.0, p.y + s.height / 2.0);
    press(&app, Key::Return);
    assert!(!app.get_export_open());
    assert_eq!(*exports.borrow(), 2);

    // Tab and Space keep their places: from the slider, Tab past
    // the size, Enlarge, sharpening, the color space choice, and the button
    // that loads a profile from a file to the toggle, Space flips it,
    // and Tab goes on past the metadata choice to Subfolder.
    app.set_export_open(true);
    let embed = app.get_export_embed();
    let (p, s) = quality();
    click(&app, p.x + 90.0, p.y + s.height / 2.0);
    for _ in 0..6 {
        press(&app, Key::Tab);
    }
    press(&app, " ");
    assert_eq!(app.get_export_embed(), !embed, "Space on the toggle");
    press(&app, Key::Tab);
    press(&app, Key::Tab);
    type_text(&app, "web");
    assert_eq!(app.get_export_subfolder(), "web");
    app.set_export_subfolder("".into());
    app.set_export_open(false);

    // Escape with the name row up is its Cancel; then the sheet's.
    app.set_export_open(true);
    let (x, y) = {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        let e = ElementHandle::find_by_element_id(&app, "ExportSheet::save-as-button")
            .next()
            .expect("Save as...");
        let (p, s) = (e.absolute_position(), e.size());
        (p.x + s.width / 2.0, p.y + s.height / 2.0)
    };
    let names = || crate::testing::count_id(&app, "ExportSheet::name-field");
    let closed = names();
    click(&app, x, y);
    assert_eq!(names(), closed + 1, "the name row");
    press(&app, Key::Escape);
    assert!(app.get_export_open());
    assert_eq!(names(), closed);
    press(&app, Key::Escape);
    assert!(!app.get_export_open());

    // And with the queue's Clear asked, its no.
    app.set_export_queue_sets(1);
    app.set_export_open(true);
    let asked = || crate::testing::count_id(&app, "ExportSheet::clear-question");
    let (p, s) = shown_id(&app, "ExportSheet::queue-clear-button").expect("the queue's Clear");
    click(&app, p.x + s.width / 2.0, p.y + s.height / 2.0);
    assert_eq!(asked(), 1);
    // It counts the one set.
    assert_eq!(
        crate::testing::label_of(&app, "ExportSheet::clear-question"),
        crate::tr!("Clear the queue of {n} batch?" | "Clear the queue of {n} batches?" % 1)
    );
    press(&app, Key::Escape);
    assert!(app.get_export_open());
    assert_eq!(asked(), 0);
    press(&app, Key::Escape);
    assert!(!app.get_export_open());
    assert_eq!(*exports.borrow(), 2);
}

/// The preset list keeps its own keys: Enter on it, reached by
/// Tab, opens the list and exports nothing; an arrow and Enter in
/// the open list picks, and exports nothing either.
#[test]
fn the_preset_list_keeps_enter() {
    use crate::testing::{click, press};
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::Key;
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    state.borrow_mut().window.batch = true;
    app.invoke_select(0);
    let exports = Rc::new(RefCell::new(0));
    let seen = exports.clone();
    app.on_export(move || *seen.borrow_mut() += 1);
    let names: Vec<slint::SharedString> = vec!["None".into(), "Web".into()];
    app.set_export_presets(ModelRc::new(VecModel::from(names)));
    app.set_export_preset("None".into());

    app.set_export_open(true);
    press(&app, Key::Tab);
    press(&app, Key::Return);
    assert!(app.get_export_open(), "the list's Enter");
    assert_eq!(*exports.borrow(), 0);
    app.set_export_open(false);

    app.set_export_open(true);
    let (x, y) = {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        let e = ElementHandle::find_by_element_id(&app, "ExportSheet::presets")
            .next()
            .expect("the preset list");
        let (p, s) = (e.absolute_position(), e.size());
        (p.x + s.width / 2.0, p.y + s.height / 2.0)
    };
    click(&app, x, y);
    press(&app, Key::DownArrow);
    press(&app, Key::Return);
    assert!(app.get_export_open(), "the open list's Enter");
    assert_eq!(*exports.borrow(), 0);
}

/// A letter typed on a closed list picks nothing: a stray key must not
/// change a preset with no list up to show it. Once the list is open
/// the same letter finds its row.
#[test]
fn a_letter_picks_only_in_an_open_list() {
    use crate::testing::press;
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::Key;
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    state.borrow_mut().window.batch = true;
    app.invoke_select(0);
    state.borrow_mut().work.export_presets = vec![ExportPreset {
        name: "Web".into(),
        sheet: Sheet::default(),
    }];
    show_presets_picker(&app, &state.borrow().work.export_presets, None);
    app.set_export_open(true);
    crate::testing::settle(&app);
    let none = crate::i18n::text(NO_PRESET);
    let shown = || {
        ElementHandle::find_by_element_id(&app, "ExportSheet::presets")
            .next()
            .expect("the preset list")
            .accessible_value()
            .unwrap_or_default()
            .to_string()
    };

    // The keys on the closed list.
    press(&app, Key::Tab);
    press(&app, "w");
    assert_eq!(shown(), none, "a letter on the closed list");

    // Opened, the letter finds Web and Return takes it.
    press(&app, " ");
    press(&app, "w");
    press(&app, Key::Return);
    crate::testing::settle(&app);
    assert_eq!(shown(), "Web", "the letter in the open list");
}

/// What an open of a raw says of it, as the worker says it: a frame
/// of `model`, `width` wide, shot under `as_shot` through a lens and
/// with a shot line named for the model.
fn opened_raw(generation: u64, model: &str, width: usize, as_shot: (f64, f64)) -> Outcome {
    Outcome::Opened {
        generation,
        as_shot,
        frame: Some(Arc::new(greycard_core::raw::RawFrame {
            model: model.into(),
            width,
            ..crate::panel::viewport::tests::daylight_frame()
        })),
        profile: Some(Box::new(
            greycard_core::color::profile_from_frame(
                &crate::panel::viewport::tests::daylight_frame(),
            )
            .expect("the frame's profile"),
        )),
        lens: LensReport::Found {
            lens: format!("{model} lens"),
            camera: true,
            smaller_sensor: false,
            carries: greycard_engine::lens::Carries::ALL,
        },
        lens_options: Vec::new(),
        kind: SourceKind::Raw,
        shot: greycard_core::raw::ShotSummary {
            camera: format!("Test {model}"),
            exposure: "50 mm".into(),
        },
        taken: None,
        blend: None,
    }
}

/// An open never walks the camera profile directory: every open
/// looks at it for a change off the window's thread, naming the
/// files of the profiles on show and the chosen one, and the CAMERA
/// PROFILE section opening walks it. The camera filter runs once
/// for an open however often the panel is shown after it, and the
/// log says a camera's hidden count once while the list stands.
#[test]
fn an_open_walks_no_profile_directory_and_filters_once() {
    use crate::panel::assets::{PROFILE_FILTERS, PROFILE_LOOKED, PROFILE_LOOKS, set_profiles};
    use greycard_edit_io::profiles::walks_here;
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let open = |i: i32, model: &str| {
        app.invoke_select(i);
        let generation = state.borrow().develop.generation;
        deliver(&app, opened_raw(generation, model, 2, (5000.0, 0.0)));
        deliver(&app, developed(generation, (60, 40)));
    };
    let shown_again = || {
        let st = state.borrow();
        crate::panel::edit::show_edit(&st, &st.develop.edit, &app, st.develop.target);
    };
    // The first open may walk, when nothing is held yet.
    open(0, "Zero");
    let (walks, looks) = (walks_here(), PROFILE_LOOKS.get());
    open(1, "Zero");
    open(0, "Zero");
    open(2, "Two");
    assert_eq!(PROFILE_LOOKS.get(), looks + 3, "a look at each open");
    assert!(!PROFILE_LOOKED.with(|l| l.borrow().0), "not by force");
    assert_eq!(walks_here(), walks, "nothing changed, nothing walked");
    app.invoke_camera_profiles_wanted();
    assert_eq!(PROFILE_LOOKS.get(), looks + 4, "the section opened");
    assert!(PROFILE_LOOKED.with(|l| l.borrow().0), "by force");
    assert_eq!(walks_here(), walks + 1, "the section walks");

    // Other cameras' profiles, for the filter to hide, and one for
    // the camera Two.
    let entry = |name: &str, camera: &str| greycard_edit::camera::Entry {
        name: name.into(),
        path: std::path::PathBuf::from(format!("{name}.dcp")),
        title: None,
        unique_camera_model: Some(camera.into()),
        copyright: None,
        same_as: None,
        tone_curve: false,
    };
    let entries = vec![
        entry("A", "Other Camera"),
        entry("B", "Other Camera"),
        entry("Mine", "Test Two"),
    ];
    set_profiles(&mut state.borrow_mut(), entries.clone());
    let (filters, logged) = PROFILE_FILTERS.get();
    let since = || {
        let (f, l) = PROFILE_FILTERS.get();
        (f - filters, l - logged)
    };
    shown_again();
    shown_again();
    assert_eq!(since(), (1, 1), "Two, filtered and said once");
    open(0, "Zero");
    shown_again();
    assert_eq!(since(), (2, 2), "Zero, once");
    open(2, "Two");
    shown_again();
    assert_eq!(since(), (3, 2), "Two again: filtered, not said again");
    // The open named the file of the profile on show for Two.
    assert_eq!(
        PROFILE_LOOKED.with(|l| l.borrow().1.clone()),
        [std::path::PathBuf::from("Mine.dcp")]
    );
    set_profiles(&mut state.borrow_mut(), entries);
    shown_again();
    assert_eq!(since(), (4, 3), "a new list: said again");
    assert_eq!(walks_here(), walks + 1);
}

/// The panel with no frame open says no hidden count in the log:
/// there is no camera to say it for.
#[test]
fn no_hidden_count_is_said_with_no_frame_open() {
    use crate::panel::assets::{PROFILE_FILTERS, set_profiles};
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    let other = greycard_edit::camera::Entry {
        name: "A".into(),
        path: Default::default(),
        title: None,
        unique_camera_model: Some("Other Camera".into()),
        copyright: None,
        same_as: None,
        tone_curve: false,
    };
    set_profiles(&mut state.borrow_mut(), vec![other]);
    let (_, logged) = PROFILE_FILTERS.get();
    {
        let st = state.borrow();
        assert!(st.develop.camera.1.is_empty());
        crate::panel::assets::show_profiles(&st, &st.develop.edit.camera, &app);
    }
    assert_eq!(PROFILE_FILTERS.get().1, logged);
}

/// A develop of `generation` as the worker delivers one: a picture
/// of `size`.
fn developed(generation: u64, size: (u32, u32)) -> Outcome {
    Outcome::Developed {
        generation,
        turn: 0,
        kind: crate::finish::Source::SCENE,
        image: crate::worker::Developed::Halves(Arc::new(crate::worker::Halves {
            width: size.0,
            height: size.1,
            pixels: Vec::new(),
        })),
        guide: Arc::new(crate::finish::Guide::NONE),
        planes: None,
        white: crate::worker::WhiteBase::IDENTITY,
        seconds: 0.1,
        sharpen: None,
        sources: Vec::new(),
        learned: crate::worker::LearnedReport::Off,
        fills: crate::worker::FillReport::default(),
        settles: false,
    }
}

/// A slider moved and its develop asked, the debounce run out.
fn nudge(app: &App, exposure: f32) {
    app.set_exposure(exposure);
    app.invoke_develop_changed();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::DEBOUNCE_MS + 50,
    ));
}

/// What the window took of the open frame: its camera, its white,
/// its lens, and its shot.
fn taken(app: &App, state: &Rc<Shared>) -> Option<(String, (f32, f32), String, String)> {
    let st = state.borrow();
    let (frame, _) = st.develop.frame.as_ref()?;
    Some((
        frame.model.clone(),
        st.develop.as_shot_white?,
        app.get_lens_profile().to_string(),
        app.get_shot_camera().to_string(),
    ))
}

/// A frame stepped to and a slider nudged at once: the develop is
/// asked while the frame decodes, and the generation moves on from
/// the open's. What the open says of the frame (its camera and
/// mosaic, its As shot white, its lens, its shot) is taken all the
/// same, so As shot, the resets, Auto, and the dropper read this
/// frame and not the last; the open's own develop, of the edit
/// before the nudge, is not shown, and the nudge's is.
#[test]
fn an_open_says_its_frame_though_a_develop_was_asked_as_it_decoded() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    app.invoke_select(0);
    deliver(
        &app,
        opened_raw(generation(&state), "Zero", 2, (5000.0, 0.0)),
    );
    deliver(&app, developed(generation(&state), (60, 40)));
    assert_eq!(
        taken(&app, &state),
        Some((
            "Zero".into(),
            (5000.0, 0.0),
            "Zero lens".into(),
            "Test Zero".into()
        ))
    );

    app.invoke_select(1);
    let open = generation(&state);
    assert_eq!(state.borrow().develop.as_shot_white, None, "not known yet");
    nudge(&app, 0.7);
    let develop = generation(&state);
    assert!(develop > open, "the nudge's develop is asked");
    // The worker's order: the open, its develop, the nudge's.
    deliver(&app, opened_raw(open, "One", 4, (3200.0, 0.004)));
    assert_eq!(
        taken(&app, &state),
        Some((
            "One".into(),
            (3200.0, 0.004),
            "One lens".into(),
            "Test One".into()
        ))
    );
    assert!(app.get_raw_input());
    assert_eq!(generation(&state), develop, "no develop asked again");
    deliver(&app, developed(open, (60, 40)));
    assert_ne!(
        state
            .borrow()
            .develop
            .pending
            .as_ref()
            .map(|l| l.generation),
        Some(open),
        "the open's own develop is not the edit on the panel"
    );
    deliver(&app, developed(develop, (80, 50)));
    let st = state.borrow();
    assert_eq!(
        st.develop.pending.as_ref().map(|l| l.generation),
        Some(develop)
    );
    assert_eq!(st.develop.shown_size, (80, 50));
    assert_eq!(st.develop.edit.light.exposure, 0.7);
}

/// Two steps in quick succession: the first frame's open, landing
/// after the second was chosen, says nothing of the second, a
/// develop asked or not; the second's open says it. Nor does the
/// first open of a frame chosen again since, whose open went out
/// again: the frame is the same, the visit is not.
#[test]
fn an_open_of_a_frame_left_says_nothing() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    app.invoke_select(0);
    let first = generation(&state);
    app.invoke_select(1);
    let second = generation(&state);
    deliver(&app, opened_raw(first, "Zero", 2, (5000.0, 0.0)));
    assert_eq!(taken(&app, &state), None, "frame 0's open, frame 1 chosen");
    nudge(&app, 0.3);
    deliver(&app, opened_raw(first, "Zero", 2, (5000.0, 0.0)));
    assert_eq!(taken(&app, &state), None, "nor with a develop asked since");
    deliver(&app, opened_raw(second, "One", 4, (3200.0, 0.0)));
    assert_eq!(
        taken(&app, &state).map(|t| t.0),
        Some("One".into()),
        "frame 1's own, behind the develop"
    );

    // Back to frame 0, and on, and back again before either lands.
    app.invoke_select(0);
    let again = generation(&state);
    app.invoke_select(1);
    app.invoke_select(0);
    let last = generation(&state);
    nudge(&app, 0.5);
    for stale in [again, again + 1] {
        deliver(&app, opened_raw(stale, "Zero", 2, (4100.0, 0.0)));
        assert_eq!(state.borrow().develop.as_shot_white, None, "{stale}");
    }
    deliver(&app, opened_raw(last, "Zero", 2, (4500.0, 0.0)));
    assert_eq!(state.borrow().develop.as_shot_white, Some((4500.0, 0.0)));
}

/// Another version of the open file is another frame: an open of
/// the file's own line says nothing of a virtual copy chosen since.
#[test]
fn an_open_of_another_version_of_the_file_is_not_the_frame_s() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    nudge(&app, 0.4);
    let mut st = state.borrow_mut();
    let (sent, (path, version)) = st.develop.open_sent.clone().expect("the open sent");
    assert_eq!((&path, &version), (st.path_of(0), &None));
    assert!(crate::panel::browser::opened_is_current(&st, sent));
    st.develop.open_sent = Some((sent, (path, Some("v1".into()))));
    assert!(!crate::panel::browser::opened_is_current(&st, sent));
    // At the generation waited on it is the frame's, as ever.
    let now = st.develop.generation;
    assert!(crate::panel::browser::opened_is_current(&st, now));
}

/// A fresh raw, frame 0, chosen, and the learned denoiser's tier set
/// to `learned` on the panel as it decodes (with an exposure, one
/// develop); then its open, behind that develop, says the blend it
/// seeded. The generations of the open and the develop.
fn open_seeded_behind(
    app: &App,
    state: &Rc<Shared>,
    learned: greycard_edit::Learned,
) -> (u64, u64) {
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    app.invoke_select(0);
    let open = generation(state);
    app.set_denoise_learned(learned.name().into());
    nudge(app, 0.2);
    let develop = generation(state);
    let mut outcome = opened_raw(open, "Zero", 2, (5000.0, 0.0));
    if let Outcome::Opened { blend, .. } = &mut outcome {
        *blend = Some(0.35);
    }
    app.set_status("".into());
    deliver(app, outcome);
    (open, develop)
}

/// A raw opened fresh has its learned blend seeded from its ISO by
/// the open. A develop asked while it decoded went without it: the
/// edit, seeded, is developed again, said as any develop is, and
/// that develop is the one shown.
#[test]
fn a_blend_seeded_behind_a_develop_is_developed_again() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    let (_, develop) = open_seeded_behind(&app, &state, greycard_edit::Learned::Fast);
    let again = generation(&state);
    assert!(again > develop, "developed again");
    assert_eq!(app.get_status(), "developing...");
    assert_eq!(state.borrow().develop.edit.noise.learned_strength, 0.35);
    assert_eq!(
        state
            .borrow()
            .line(0)
            .map(|l| l.current().noise.learned_strength),
        Some(0.35)
    );
    deliver(&app, developed(develop, (60, 40)));
    assert_ne!(
        state
            .borrow()
            .develop
            .pending
            .as_ref()
            .map(|l| l.generation),
        Some(develop),
        "the unseeded develop"
    );
    deliver(&app, developed(again, (60, 40)));
    assert_eq!(
        state
            .borrow()
            .develop
            .pending
            .as_ref()
            .map(|l| l.generation),
        Some(again)
    );
}

/// With the learned denoiser off the seeded blend is not used: the
/// develop in flight is the edit's as it is, and none is asked again.
#[test]
fn a_blend_seeded_behind_a_develop_with_the_denoiser_off_develops_nothing_more() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let (_, develop) = open_seeded_behind(&app, &state, greycard_edit::Learned::Off);
    assert_eq!(state.borrow().develop.generation, develop);
    assert_eq!(state.borrow().develop.edit.noise.learned_strength, 0.35);
}

/// The frame left and come back to with no open of it between (a
/// pick still reading its sidecar, there and back): the last open's
/// visit is over, and its late word is not taken for this one,
/// which waits on an open of its own.
#[test]
fn a_return_without_an_open_takes_no_word_of_the_last_visit() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    let open = state.borrow().develop.generation;
    {
        // What a pick standing in does to the frame chosen and the
        // generation, there and back.
        let mut st = state.borrow_mut();
        for c in [1, 0] {
            st.current = Some(c);
            crate::panel::browser::current_moved(&mut st);
            st.develop.generation += 1;
        }
        assert_eq!(st.develop.open_sent, None, "the visit is over");
    }
    deliver(&app, opened_raw(open, "Zero", 2, (5000.0, 0.0)));
    assert_eq!(taken(&app, &state), None);
    // The list renumbered under the same frame keeps the visit.
    app.invoke_select(1);
    let open = state.borrow().develop.generation;
    nudge(&app, 0.3);
    {
        let mut st = state.borrow_mut();
        crate::panel::browser::current_moved(&mut st);
        assert!(st.develop.open_sent.is_some(), "the same frame");
    }
    deliver(&app, opened_raw(open, "One", 4, (3200.0, 0.0)));
    assert_eq!(taken(&app, &state).map(|t| t.0), Some("One".into()));
}

/// Culling entered while the frame decodes takes no word of its
/// open (and so no offer of the models, which the open's landing
/// makes): as before, culling waits on the open its leaving sends.
#[test]
fn culling_entered_as_a_frame_decodes_takes_no_word_of_its_open() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    let open = state.borrow().develop.generation;
    crate::panel::cull::enter_cull(&mut state.borrow_mut(), &app, 0);
    assert!(state.borrow().develop.generation > open);
    assert!(!crate::panel::browser::opened_is_current(
        &state.borrow(),
        open
    ));
    deliver(&app, opened_raw(open, "Zero", 2, (5000.0, 0.0)));
    assert_eq!(taken(&app, &state), None);
}

/// A file followed to another path under the window (found moved,
/// an archive's copy) while the worker holds it under the old one:
/// no develop is asked under a path the worker does not hold (it
/// would make nothing, and the window would wait on it), the frame
/// is opened again under the new path, every path the worker keeps
/// of it set by that one open, and from then on it develops. The
/// old open's late word is not taken; what a job then running says
/// under the old path is the frame's.
#[test]
fn a_frame_whose_file_moved_is_opened_again_under_its_new_path() {
    let app = crate::testing::window(2);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    assert!(worker.stop(), "what is sent stays in the slot");
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    app.invoke_select(0);
    let (was, open) = (state.borrow().path_of(0).clone(), generation(&state));
    let to = std::path::PathBuf::from("/nowhere/moved/IMG_0000.CR3");
    state.borrow_mut().move_file(0, to.clone());
    {
        let st = state.borrow();
        assert_eq!(st.develop.open_sent, None, "the open was of the old path");
        assert!(st.develop.reopen_due);
        assert!(!crate::panel::edit::develops_here(&st));
        assert!(crate::panel::browser::is_open_file(&st, &was));
        assert!(crate::panel::browser::is_open_file(&st, &to));
    }
    nudge(&app, 0.4);
    assert_eq!(
        generation(&state),
        open,
        "no develop under the new path yet"
    );
    assert_eq!(
        worker.slot_by_test(),
        Some(("open", open, Some(was.clone())))
    );
    assert!(crate::panel::browser::reopen_moved(
        &mut state.borrow_mut(),
        &app,
        &worker
    ));
    let again = generation(&state);
    assert_eq!(
        worker.slot_by_test(),
        Some(("open", again, Some(to.clone())))
    );
    assert!(crate::panel::edit::develops_here(&state.borrow()));
    // The old open's word, behind the open again: not taken.
    deliver(&app, opened_raw(open, "Zero", 2, (5000.0, 0.0)));
    assert_eq!(taken(&app, &state), None);
    deliver(&app, opened_raw(again, "Zero", 2, (5000.0, 0.0)));
    assert_eq!(taken(&app, &state).map(|t| t.0), Some("Zero".into()));
    nudge(&app, 0.6);
    let develop = generation(&state);
    assert!(develop > again);
    assert_eq!(
        worker.slot_by_test(),
        Some(("open", develop, Some(to.clone())))
    );
    // Another frame: the move is not its.
    app.invoke_select(1);
    assert!(!crate::panel::browser::is_open_file(&state.borrow(), &was));
}

/// The learned masks follow their frame's file: a mask asked before
/// the move and made on the old path, landing after it, is taken;
/// so is one made under the new path (the review's probe); one of
/// another file is not.
#[test]
fn a_learned_mask_follows_its_frame_s_file() {
    use greycard_edit::brush::Raster;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    let id = state.borrow().develop.edit.adjustments[0].id;
    let was = state.borrow().path_of(0).clone();
    state
        .borrow_mut()
        .develop
        .asked
        .insert((id, 0), Shape::Subject { fine: false });
    let to = std::path::PathBuf::from("/nowhere/moved/IMG_0000.CR3");
    state.borrow_mut().move_file(0, to.clone());
    assert_eq!(state.borrow().develop.learned_of.as_ref(), Some(&to));
    let made = |file: &std::path::Path, v: u8| Outcome::Mask {
        key: (id, 0),
        shape: Shape::Subject { fine: false },
        file: Some(file.to_path_buf()),
        raster: Arc::new(Raster::from_data(1.5, 16, vec![v; 16 * 11])),
        provider: Some("CPU"),
        seconds: 0.1,
        note: None,
        part: None,
    };
    let held = |state: &Rc<Shared>| {
        state
            .borrow()
            .develop
            .learned
            .get(&(id, 0))
            .map(|(_, r)| r.data()[0])
    };
    deliver(&app, made(&was, 7));
    assert_eq!(held(&state), Some(7), "asked before, made on the old path");
    assert!(state.borrow().develop.asked.is_empty());
    deliver(&app, made(&to, 8));
    assert_eq!(held(&state), Some(8), "made under the new path");
    deliver(&app, made(std::path::Path::new("/nowhere/other.CR3"), 9));
    assert_eq!(held(&state), Some(8), "another file's");
}

/// A frame whose open failed, its file then written again under the
/// window: the re-read sends an open of it, which the worker takes
/// as the frame's (`worker::tests::a_failed_open_read_again_develops`).
#[test]
fn a_frame_whose_open_failed_is_read_again() {
    let app = crate::testing::window(2);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    assert!(worker.stop());
    app.invoke_select(0);
    let open = state.borrow().develop.generation;
    deliver(
        &app,
        Outcome::Failed {
            generation: open,
            message: "junk".into(),
        },
    );
    let path = state.borrow().path_of(0).clone();
    assert!(crate::panel::browser::reread_open(
        &mut state.borrow_mut(),
        &app,
        &worker
    ));
    let again = state.borrow().develop.generation;
    assert_eq!(worker.slot_by_test(), Some(("open", again, Some(path))));
}

/// Two moves in a row (A to B to C, then back to A), each followed
/// and opened again: every earlier path is the frame's for the
/// visit. A mask made on A or on B is taken; a mosaic read on A is
/// known by the frame's path now; a merge's answer on A shows its
/// row. Another frame chosen, none of them is.
#[test]
fn every_earlier_path_of_the_frame_is_its_for_the_visit() {
    use greycard_edit::brush::Raster;
    let app = crate::testing::window(2);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    assert!(worker.stop());
    state.borrow_mut().window.write_sidecars = true;
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    let id = state.borrow().develop.edit.adjustments[0].id;
    let paths = crate::testing::open_and_follow(
        &mut state.borrow_mut(),
        &app,
        &worker,
        &["/nowhere/B.CR3", "/nowhere/C.CR3"],
    );
    let made = |file: &std::path::Path, v: u8| Outcome::Mask {
        key: (id, 0),
        shape: Shape::Subject { fine: false },
        file: Some(file.to_path_buf()),
        raster: Arc::new(Raster::from_data(1.5, 16, vec![v; 16 * 11])),
        provider: Some("CPU"),
        seconds: 0.1,
        note: None,
        part: None,
    };
    let held = |state: &Rc<Shared>| {
        state
            .borrow()
            .develop
            .learned
            .get(&(id, 0))
            .map(|(_, r)| r.data()[0])
    };
    deliver(&app, made(&paths[0], 1));
    assert_eq!(held(&state), Some(1), "made on A");
    deliver(&app, made(&paths[1], 2));
    assert_eq!(held(&state), Some(2), "made on B");
    let mosaic = greycard_core::raw::CfaPattern::rggb().mosaic();
    deliver(
        &app,
        Outcome::Mosaic {
            path: paths[0].clone(),
            mosaic: Some(mosaic),
        },
    );
    assert!(state.borrow().develop.mosaics.contains_key(&paths[2]));
    app.set_merge_again_shown(false);
    deliver(
        &app,
        Outcome::MergeAgain {
            path: paths[0].clone(),
            can: true,
        },
    );
    assert!(app.get_merge_again_shown());
    // Back to A: B is still the frame's.
    {
        let mut st = state.borrow_mut();
        st.move_file(0, paths[0].clone());
        assert!(crate::panel::browser::reopen_moved(&mut st, &app, &worker));
        for p in &paths {
            assert!(crate::panel::browser::is_open_file(&st, p), "{p:?}");
        }
    }
    deliver(&app, made(&paths[1], 3));
    assert_eq!(held(&state), Some(3), "made on B, back at A");
    app.invoke_select(1);
    let st = state.borrow();
    for p in &paths[1..] {
        assert!(!crate::panel::browser::is_open_file(&st, p), "{p:?}");
    }
    assert!(st.develop.moved_from.is_none());
}

/// The frame's file followed while culling: the open again is
/// refused there (culling develops nothing) and no develop is asked;
/// leaving culling sends the open, under the new path.
#[test]
fn a_move_in_culling_is_opened_by_leaving_culling() {
    let app = crate::testing::window(2);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    assert!(worker.stop());
    app.invoke_select(0);
    let to = std::path::PathBuf::from("/nowhere/moved/IMG_0000.CR3");
    {
        let mut st = state.borrow_mut();
        crate::panel::cull::enter_cull(&mut st, &app, 0);
        st.move_file(0, to.clone());
        assert!(!crate::panel::browser::reopen_moved(&mut st, &app, &worker));
        assert_eq!(st.develop.open_sent, None);
        crate::panel::cull::leave_cull(&mut st, &app, &worker, None);
    }
    let st = state.borrow();
    let generation = st.develop.generation;
    assert_eq!(
        worker.slot_by_test(),
        Some(("open", generation, Some(to.clone())))
    );
    assert_eq!(
        st.develop
            .open_sent
            .as_ref()
            .map(|(g, (p, _))| (*g, p.clone())),
        Some((generation, to))
    );
}

/// As shot switched on before the frame's file moved gives the
/// custom white back when switched off after it.
#[test]
fn as_shot_off_after_a_move_gives_the_white_back() {
    let app = crate::testing::window(2);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    let open = state.borrow().develop.generation;
    deliver(&app, opened_raw(open, "Zero", 2, (5000.0, 0.0)));
    app.set_as_shot(false);
    app.set_temperature(3000.0);
    app.set_tint(0.01);
    app.set_as_shot(true);
    app.invoke_as_shot_toggled();
    assert_eq!(app.get_temperature(), 5000.0);
    {
        let mut st = state.borrow_mut();
        st.move_file(0, "/nowhere/moved/IMG_0000.CR3".into());
        assert!(crate::panel::browser::reopen_moved(&mut st, &app, &worker));
    }
    app.set_as_shot(false);
    app.invoke_as_shot_toggled();
    assert_eq!((app.get_temperature(), app.get_tint()), (3000.0, 0.01));
}

/// A middle click's way back from 200% follows the frame's file: it
/// is still this frame's after a move.
#[test]
fn the_way_back_from_200_percent_follows_a_move() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    let to = std::path::PathBuf::from("/nowhere/moved/IMG_0000.CR3");
    let mut st = state.borrow_mut();
    let key = st.key_of(0).expect("frame 0");
    st.develop.zoom_back = Some(crate::owners::ZoomBack {
        frame: Some((key, (60, 40))),
        zoom: 0.5,
        free: false,
        center: (0.5, 0.5),
    });
    st.move_file(0, to.clone());
    let now = st.key_of(0).map(|k| (k, (60, 40)));
    assert_eq!(
        st.develop.zoom_back.as_ref().and_then(|b| b.frame.clone()),
        now
    );
    assert_eq!(now.map(|(k, _)| k.path), Some(to));
}

/// A develop's first round, a settle to follow under its generation:
/// the picture on screen is not the edit's at rest (the Original does
/// not keep it to put back), and a preset's or a sync's words stay
/// for the settle's landing, which then makes the picture whole.
#[test]
fn a_first_round_is_not_the_picture_at_rest_until_its_settle_lands() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    nudge(&app, 0.7);
    let generation = state.borrow().develop.generation;
    let said = "Muted Slide onto 3 frames".to_string();
    state.borrow_mut().develop.status_after_develop =
        Some((generation, crate::panel::plate::Said::Done(said.clone())));
    let whole = |state: &Rc<Shared>| crate::panel::original::edit_picture_whole(&state.borrow());
    let land = |state: &Rc<Shared>| {
        let mut st = state.borrow_mut();
        crate::panel::startup::land_pending(&mut st, &app);
    };
    let mut first = developed(generation, (60, 40));
    if let Outcome::Developed { settles, .. } = &mut first {
        *settles = true;
    }
    deliver(&app, first);
    land(&state);
    assert!(!whole(&state), "a first round is not put back");
    assert!(crate::panel::viewport::settling(&state.borrow()));
    assert_eq!(crate::testing::toast(&app).as_str(), said, "the words stay");
    deliver(&app, developed(generation, (60, 40)));
    land(&state);
    assert!(whole(&state), "the settle's is");
    assert!(!crate::panel::viewport::settling(&state.borrow()));
    assert_eq!(
        crate::testing::toast(&app).as_str(),
        said,
        "and the words with it"
    );
    assert!(state.borrow().develop.status_after_develop.is_none());
}

/// A learned mask whose run failed (nothing developed yet, the card
/// short, a model's error) is asked for again once a develop of its
/// frame lands at rest (a first round's landing, its settle to come,
/// asks nothing), not left drawn as nothing while its sliders hold
/// their values; a few times an open, so one that can never be made is
/// not run at every develop. Only the first failure is said: a try
/// again says nothing on the status line, running on the CPU or
/// failing, and one that is made shows in the picture without turning
/// the overlay on. The tries start afresh when the frame opens again
/// or a model is fetched.
#[test]
fn a_failed_learned_mask_is_asked_again_after_a_develop_lands() {
    use crate::panel::mask::MASK_TRIES;
    use greycard_edit::brush::Raster;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    let key = (state.borrow().develop.edit.adjustments[0].id, 0);
    let asked = |state: &Rc<Shared>| state.borrow().develop.asked.contains_key(&key);
    // As `ask_for` sends it.
    let ask = |state: &Rc<Shared>| {
        let mut st = state.borrow_mut();
        crate::panel::mask::mask_sent(&mut st, key, &Shape::Subject { fine: false });
        st.develop.asked.insert(key, Shape::Subject { fine: false });
    };
    let failed = || Outcome::MaskFailed {
        key,
        shape: Shape::Subject { fine: false },
        file: None,
        message: "nothing developed yet".into(),
    };
    let first_round = || {
        let mut first = developed(generation, (60, 40));
        if let Outcome::Developed { settles, .. } = &mut first {
            *settles = true;
        }
        first
    };
    let file = || state.borrow().develop.learned_of.clone();
    ask(&state);
    deliver(&app, failed());
    assert_eq!(app.get_status().as_str(), "mask: nothing developed yet");
    assert!(asked(&state), "not asked again before a develop lands");
    for tries in 1..=MASK_TRIES {
        deliver(&app, first_round());
        assert!(asked(&state), "not between a first round and its settle");
        deliver(&app, developed(generation, (60, 40)));
        assert!(!asked(&state), "asked again after a develop, try {tries}");
        ask(&state);
        app.set_status("developed".into());
        deliver(
            &app,
            Outcome::MaskOnCpu {
                key: Some(key),
                file: file(),
                status: "on the CPU",
            },
        );
        assert_eq!(app.get_status().as_str(), "developed", "on the CPU, quiet");
        deliver(&app, failed());
        assert_eq!(app.get_status().as_str(), "developed", "said once");
    }
    deliver(&app, developed(generation, (60, 40)));
    assert!(asked(&state), "not past {MASK_TRIES} tries an open");
    // A model fetched: the tries start afresh, and the next failure
    // is said.
    deliver(
        &app,
        Outcome::Fetched {
            model: &greycard_ai::SUBJECT,
        },
    );
    assert!(state.borrow().develop.mask_tries.is_empty());
    ask(&state);
    deliver(&app, failed());
    assert_eq!(app.get_status().as_str(), "mask: nothing developed yet");
    // A try again that is made: drawn, quietly.
    deliver(&app, developed(generation, (60, 40)));
    ask(&state);
    app.set_show_mask(false);
    app.set_status("developed".into());
    deliver(
        &app,
        Outcome::Mask {
            key,
            shape: Shape::Subject { fine: false },
            file: file(),
            raster: Arc::new(Raster::from_data(1.5, 16, vec![7; 16 * 11])),
            provider: Some("CPU"),
            seconds: 0.1,
            note: None,
            part: None,
        },
    );
    assert!(state.borrow().develop.learned.contains_key(&key), "drawn");
    assert!(!app.get_show_mask(), "no overlay");
    assert_eq!(app.get_status().as_str(), "developed", "no words");
    // The frame opened again starts its tries afresh.
    crate::panel::mask::learned_anew(&mut state.borrow_mut(), None);
    assert!(state.borrow().develop.mask_tries.is_empty());
}

/// The status line says a learned mask was found only when the user
/// asked for it in this open: a shape just added, or one asked for
/// again from its row. One the frame opened with, made as it opens, and
/// one the worker made again unasked, go to the log.
#[test]
fn a_mask_found_is_said_only_when_the_user_asked_for_it() {
    use greycard_edit::brush::Raster;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    let key = (state.borrow().develop.edit.adjustments[0].id, 0);
    let ask = |state: &Rc<Shared>| {
        let mut st = state.borrow_mut();
        crate::panel::mask::mask_sent(&mut st, key, &Shape::Subject { fine: false });
        st.develop.asked.insert(key, Shape::Subject { fine: false });
    };
    let made = || Outcome::Mask {
        key,
        shape: Shape::Subject { fine: false },
        file: state.borrow().develop.learned_of.clone(),
        raster: Arc::new(Raster::from_data(1.5, 16, vec![7; 16 * 11])),
        provider: Some("WebGPU"),
        seconds: 3.62,
        note: None,
        part: None,
    };
    let found = "subject found on WebGPU in 3.62 s";
    // Added just now: said.
    ask(&state);
    app.set_status("developed".into());
    deliver(&app, made());
    assert_eq!(app.get_status().as_str(), found, "a shape added");
    // The frame sent to open with the shape: its mask is made unasked.
    let edit = state.borrow().develop.edit.clone();
    crate::panel::mask::opened_with(&mut state.borrow_mut(), &edit);
    ask(&state);
    app.set_status("developed".into());
    deliver(&app, made());
    assert!(state.borrow().develop.learned.contains_key(&key), "drawn");
    assert_eq!(app.get_status().as_str(), "developed", "made on open");
    // Made again by the worker, not asked for at all.
    deliver(&app, made());
    assert_eq!(app.get_status().as_str(), "developed", "made again");
    // Asked for again from its row: said.
    crate::panel::mask::ask_again(&mut state.borrow_mut(), key);
    ask(&state);
    deliver(&app, made());
    assert_eq!(app.get_status().as_str(), found, "asked again");
    // The shape changed since the open: the user's ask.
    ask(&state);
    state
        .borrow_mut()
        .develop
        .opened_shapes
        .insert(key, Shape::Background { fine: false });
    app.set_status("developed".into());
    deliver(&app, made());
    assert_eq!(app.get_status().as_str(), found, "a shape changed");
}

/// A frame with learned masks left for one with none: until the new
/// frame's develop lands the viewport draws the last frame's picture
/// under its edit (`develop.held`), and that draw asks the worker for
/// nothing, since the worker has the new frame open and would make the
/// last frame's masks on it. A mask made for a shape the open edit does
/// not hold is neither said on the status line nor kept.
#[test]
fn a_frame_left_asks_nothing_for_its_masks_once_another_opens() {
    use crate::panel::mask::{ask_for, bake_locals};
    use crate::panel::startup::view_edit;
    use greycard_edit::brush::Raster;
    let dir = crate::testing::scratch_dir("left-masks");
    let store = greycard_ai::Store::at(&dir);
    // A Landscape shape runs the sky's prior: in the store, so its
    // step is an ask, not an offer.
    for f in greycard_ai::SKY.files {
        let path = store.path(&greycard_ai::SKY, f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path)
            .unwrap()
            .set_len(f.bytes)
            .unwrap();
    }
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    // Frame A's edit: a foliage mask and a water mask.
    let shapes: Vec<(crate::ai::Key, Shape)> = vec![
        ((1, 0), Shape::of_kind("Foliage")),
        ((2, 0), Shape::of_kind("Water")),
    ];
    {
        let mut st = state.borrow_mut();
        st.develop.store = Some(store);
        st.sheets
            .declined
            .extend(greycard_ai::runtime::fetchable().map(|r| r.id));
        st.sidecars[0].record(masks_edit(&shapes));
    }
    // Frame A opened and developed.
    app.invoke_select(0);
    land_open(&app, &state);
    assert_eq!(state.borrow().develop.edit.adjustments.len(), 2);
    // Frame B, which has no masks, chosen: A's picture is still drawn.
    app.invoke_select(1);
    assert!(state.borrow().develop.edit.adjustments.is_empty());
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        assert!(st.develop.held.is_some(), "A's picture under A's edit");
        // The draw, as the window's makes it: the edit it draws under,
        // its locals baked, the learned shapes wanting asked for.
        let panel = read_edit(&app, &st.develop.edit, st.develop.target);
        let drawn = view_edit(st, &panel);
        let (_, wants) = bake_locals(
            &drawn,
            &mut st.develop.rasters,
            &mut st.develop.learned,
            1.0,
            None,
        );
        assert_eq!(wants.len(), 2, "A's masks drawn without their rasters");
        ask_for(st, &app, wants);
        assert!(
            st.develop.asked.is_empty(),
            "A's masks asked of B: {:?}",
            st.develop.asked
        );
    }
    // One made on B for A's shape all the same: let go, unsaid.
    app.set_status("developing...".into());
    let (key, shape) = shapes[1].clone();
    let file = state.borrow().develop.learned_of.clone();
    assert_eq!(file.as_ref(), Some(state.borrow().path_of(1)), "B's");
    deliver(
        &app,
        Outcome::Mask {
            key,
            shape,
            file,
            raster: Arc::new(Raster::from_data(1.5, 16, vec![7; 16 * 11])),
            provider: Some("WebGPU"),
            seconds: 0.14,
            note: None,
            part: None,
        },
    );
    assert_eq!(app.get_status().as_str(), "developing...", "nothing said");
    assert!(
        !state.borrow().develop.learned.contains_key(&key),
        "not kept"
    );
    crate::testing::remove_scratch(state, &dir);
}

/// An edit of one mask a shape, mask `id` with `shape` alone.
fn masks_edit(shapes: &[(crate::ai::Key, Shape)]) -> Edit {
    let mut edit = Edit::default();
    for ((id, _), shape) in shapes {
        edit.adjustments.push(greycard_edit::Adjustment {
            id: *id,
            mask: greycard_edit::Mask {
                components: vec![greycard_edit::mask::Component {
                    shape: shape.clone(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        });
    }
    edit
}

/// Two frames with `a` and `b` their edits, frame 0 opened and its
/// develop landed and drawn.
fn two_frames(app: &App, a: Edit, b: Edit) -> (Rc<Shared>, Rc<Worker>) {
    let (state, worker) = crate::testing::state_for(app, crate::testing::folder(2));
    {
        let mut st = state.borrow_mut();
        st.sidecars[0].record(a);
        st.sidecars[1].record(b);
    }
    app.invoke_select(0);
    land_open(app, &state);
    (state, worker)
}

/// The open frame's decode and develop landed, and drawn.
fn land_open(app: &App, state: &Rc<Shared>) {
    let generation = state.borrow().develop.generation;
    deliver(app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    deliver(app, developed(generation, (60, 40)));
    crate::panel::startup::land_pending(&mut state.borrow_mut(), app);
}

/// A learned mask of `shape` at `key`, made on the open frame.
fn made_here(state: &Rc<Shared>, key: crate::ai::Key, shape: Shape, fill: u8) -> Outcome {
    Outcome::Mask {
        key,
        shape,
        file: state.borrow().develop.learned_of.clone(),
        raster: Arc::new(greycard_edit::brush::Raster::from_data(
            1.5,
            16,
            vec![fill; 16 * 11],
        )),
        provider: Some("WebGPU"),
        seconds: 0.1,
        note: None,
        part: None,
    }
}

/// The viewport's draw of the masks, as the window's makes it: the
/// edit it draws under, its locals baked, and the shapes wanting.
fn draw_masks(
    state: &Rc<Shared>,
    app: &App,
) -> (Vec<crate::finish::Local>, Vec<(crate::ai::Key, Shape)>) {
    let mut st = state.borrow_mut();
    let st = &mut *st;
    let panel = read_edit(app, &st.develop.edit, st.develop.target);
    let drawn = crate::panel::startup::view_edit(st, &panel);
    crate::panel::mask::bake_drawn(st, &drawn, 1.5, None)
}

/// The frame left keeps drawing its learned masks over its picture
/// held on screen, from the rasters made for it, until the new frame's
/// develop lands; then they are let go.
#[test]
fn a_frame_left_draws_its_masks_while_its_picture_is_held() {
    let app = crate::testing::window(2);
    let water = ((1, 0), Shape::of_kind("Water"));
    let (state, _worker) = two_frames(
        &app,
        masks_edit(std::slice::from_ref(&water)),
        Edit::default(),
    );
    let made = made_here(&state, water.0, water.1.clone(), 9);
    let Outcome::Mask {
        raster: a_water, ..
    } = &made
    else {
        unreachable!()
    };
    let a_water = a_water.clone();
    deliver(&app, made);
    let (locals, wants) = draw_masks(&state, &app);
    assert!(wants.is_empty());
    assert!(locals[0].rasters[0].is_some(), "drawn on A");
    // B chosen: A's picture is still drawn, with A's water.
    app.invoke_select(1);
    assert!(state.borrow().develop.held.is_some());
    let (locals, wants) = draw_masks(&state, &app);
    assert!(wants.is_empty(), "nothing asked of B");
    let drawn = locals[0].rasters[0].as_ref().expect("A's water drawn");
    assert!(Arc::ptr_eq(&drawn.0, &a_water));
    // B's develop lands: the hold goes, and A's rasters with it.
    land_open(&app, &state);
    let st = state.borrow();
    assert!(st.develop.held.is_none());
    assert!(st.develop.held_masks.is_empty(), "let go with the hold");
}

/// The new frame's masks, read from the cache as it opens, are kept
/// through the draws of the last frame's picture held meanwhile, whose
/// edit has no such masks: its first develop shows them.
#[test]
fn a_frame_opened_keeps_its_cached_masks_through_the_held_draws() {
    let app = crate::testing::window(2);
    let water = ((1, 0), Shape::of_kind("Water"));
    let (state, _worker) = two_frames(
        &app,
        Edit::default(),
        masks_edit(std::slice::from_ref(&water)),
    );
    app.invoke_select(1);
    assert!(state.borrow().develop.held.is_some());
    // B's water, from the cache, ahead of its picture.
    deliver(&app, made_here(&state, water.0, water.1.clone(), 5));
    assert!(state.borrow().develop.learned.contains_key(&water.0));
    // A's picture drawn under A's edit, which has no masks.
    let (locals, _) = draw_masks(&state, &app);
    assert!(locals.is_empty());
    assert!(
        state.borrow().develop.learned.contains_key(&water.0),
        "B's water kept through A's draw"
    );
    // B's develop lands and is drawn with it, asking nothing.
    land_open(&app, &state);
    let (locals, wants) = draw_masks(&state, &app);
    assert!(wants.is_empty(), "nothing to ask again: {wants:?}");
    assert!(locals[0].rasters[0].is_some(), "B's water drawn");
}

/// A learned mask that failed on every try of an open draws as
/// nothing, and its row in the Masks panel says so with a warning; one
/// with tries left does not. A press on the warning lets the next draw
/// ask for it once, as the user's own ask; the warning goes, and does
/// not come back once the raster lands.
#[test]
fn a_mask_failed_on_every_try_is_flagged_in_its_row_and_asked_again_from_it() {
    use crate::panel::mask::{MASK_TRIES, failed_for_good, show_failed};
    use greycard_edit::brush::Raster;
    let app = crate::testing::window(1);
    // Room for the shapes' list, which builds only what is in sight.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    let key = (state.borrow().develop.edit.adjustments[0].id, 0);
    let ask = |state: &Rc<Shared>| {
        let mut st = state.borrow_mut();
        crate::panel::mask::mask_sent(&mut st, key, &Shape::Subject { fine: false });
        st.develop.asked.insert(key, Shape::Subject { fine: false });
    };
    let failed = || Outcome::MaskFailed {
        key,
        shape: Shape::Subject { fine: false },
        file: None,
        message: "out of memory on the card".into(),
    };
    // The flag as the state has it, and the rows as a draw sets them.
    let flagged = |state: &Rc<Shared>| {
        let on = {
            let st = state.borrow();
            show_failed(&st, &app, &st.develop.edit);
            failed_for_good(&st, key, &Shape::Subject { fine: false })
        };
        let shown = app.get_shape_failed().iter().collect::<Vec<_>>();
        assert_eq!(shown, vec![on], "the row as the state");
        assert_eq!(
            crate::testing::count_id(&app, "AdjustmentsList::retry-button"),
            usize::from(on),
            "the warning drawn as the row says"
        );
        on
    };
    ask(&state);
    deliver(&app, failed());
    assert!(!flagged(&state), "a first failure has its tries to come");
    for tries in 1..=MASK_TRIES {
        deliver(&app, developed(generation, (60, 40)));
        ask(&state);
        deliver(&app, failed());
        assert_eq!(
            flagged(&state),
            tries == MASK_TRIES,
            "flagged only once every try is spent, try {tries}"
        );
    }
    deliver(&app, developed(generation, (60, 40)));
    assert!(flagged(&state), "still, past the tries");
    // Pressed: asked again by the next draw, once, its tries still
    // spent.
    crate::testing::click_id(&app, "AdjustmentsList::retry-button");
    {
        let st = state.borrow();
        assert!(!st.develop.asked.contains_key(&key), "to be asked again");
        assert_eq!(
            st.develop.mask_tries.get(&key).map(|(tries, _)| *tries),
            Some(MASK_TRIES),
            "its tries still spent"
        );
        assert!(!st.develop.retries.contains_key(&key), "the user's own ask");
    }
    // The button went with the warning, and the window has its keys.
    let shown = app.get_show_mask();
    crate::testing::press(&app, "o");
    assert_ne!(app.get_show_mask(), shown, "O still answers");
    assert!(
        app.get_shape_failed().iter().eq([false]),
        "the warning gone"
    );
    assert!(!flagged(&state));
    // Asked and made: no warning.
    ask(&state);
    let file = state.borrow().develop.learned_of.clone();
    deliver(
        &app,
        Outcome::Mask {
            key,
            shape: Shape::Subject { fine: false },
            file,
            raster: Arc::new(Raster::from_data(1.5, 16, vec![7; 16 * 11])),
            provider: Some("CPU"),
            seconds: 0.1,
            note: None,
            part: None,
        },
    );
    assert!(state.borrow().develop.learned.contains_key(&key), "drawn");
    assert!(!flagged(&state), "made: no warning");
}

/// A raster that lands for a mask failed on every try clears its
/// warning, as a press on it would.
#[test]
fn a_raster_landing_clears_a_mask_failed_for_good() {
    use crate::panel::mask::{MASK_TRIES, failed_for_good};
    use greycard_edit::brush::Raster;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    let key = (state.borrow().develop.edit.adjustments[0].id, 0);
    {
        let mut st = state.borrow_mut();
        st.develop.asked.insert(key, Shape::Subject { fine: false });
        st.develop
            .mask_tries
            .insert(key, (MASK_TRIES - 1, String::new()));
    }
    deliver(
        &app,
        Outcome::MaskFailed {
            key,
            shape: Shape::Subject { fine: false },
            file: None,
            message: "out of memory on the card".into(),
        },
    );
    let failed = || failed_for_good(&state.borrow(), key, &Shape::Subject { fine: false });
    assert!(!failed(), "a try left");
    state
        .borrow_mut()
        .develop
        .mask_tries
        .insert(key, (MASK_TRIES, String::new()));
    assert!(failed(), "none left");
    let file = state.borrow().develop.learned_of.clone();
    deliver(
        &app,
        Outcome::Mask {
            key,
            shape: Shape::Subject { fine: false },
            file,
            raster: Arc::new(Raster::from_data(1.5, 16, vec![7; 16 * 11])),
            provider: Some("CPU"),
            seconds: 0.1,
            note: None,
            part: None,
        },
    );
    assert!(!failed(), "made");
}

/// Two shapes of one kind in a mask: only the one that failed for good
/// is flagged. Asked again from its row and failing once more, it is
/// flagged again at once, with no further tries, and the failure is
/// said on the status line.
#[test]
fn a_mask_asked_again_from_its_row_that_fails_is_flagged_at_once() {
    use crate::panel::mask::{MASK_TRIES, show_failed};
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    app.invoke_add_shape("Subject".into(), "Add".into());
    let key = (state.borrow().develop.edit.adjustments[0].id, 1);
    {
        let mut st = state.borrow_mut();
        st.develop.asked.insert(key, Shape::Subject { fine: false });
        st.develop
            .mask_tries
            .insert(key, (MASK_TRIES, String::new()));
    }
    let failed = || Outcome::MaskFailed {
        key,
        shape: Shape::Subject { fine: false },
        file: None,
        message: "out of memory on the card".into(),
    };
    deliver(&app, failed());
    let rows = |state: &Rc<Shared>| {
        let st = state.borrow();
        show_failed(&st, &app, &st.develop.edit);
        app.get_shape_failed().iter().collect::<Vec<_>>()
    };
    assert_eq!(rows(&state), vec![false, true], "only the failed row");
    crate::testing::click_id(&app, "AdjustmentsList::retry-button");
    assert_eq!(rows(&state), vec![false, false], "the warning gone");
    {
        let mut st = state.borrow_mut();
        crate::panel::mask::mask_sent(&mut st, key, &Shape::Subject { fine: false });
        st.develop.asked.insert(key, Shape::Subject { fine: false });
    }
    app.set_status("".into());
    deliver(&app, failed());
    assert_eq!(
        app.get_status().as_str(),
        "mask: out of memory on the card",
        "said"
    );
    assert_eq!(rows(&state), vec![false, true], "flagged again at once");
    // No quiet try again at the next develop.
    deliver(&app, developed(generation, (60, 40)));
    assert!(state.borrow().develop.asked.contains_key(&key), "not asked");
    assert_eq!(rows(&state), vec![false, true]);
}

/// Of two learned shapes just added, the first finds nothing and is
/// taken out while the second is still being made. The answer to the row
/// the second was asked from finds it a row up, and ends its wait.
#[test]
fn a_shape_still_waiting_lands_after_the_one_above_is_taken_out() {
    use crate::panel::mask::finding;
    use greycard_edit::brush::Raster;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Sky".into(), "Add".into());
    app.invoke_add_shape("Subject".into(), "Add".into());
    let (id, sky) = {
        let st = state.borrow();
        let a = &st.develop.edit.adjustments[0];
        (a.id, a.mask.components[0].shape.clone())
    };
    let subject = Shape::Subject { fine: false };
    {
        let mut st = state.borrow_mut();
        st.develop.asked = [((id, 0), sky.clone()), ((id, 1), subject.clone())].into();
    }
    let made = |row: usize, shape: &Shape, v: u8, note: Option<&str>| Outcome::Mask {
        key: (id, row),
        shape: shape.clone(),
        file: state.borrow().develop.learned_of.clone(),
        raster: Arc::new(Raster::from_data(1.5, 16, vec![v; 16 * 11])),
        provider: Some("CPU"),
        seconds: 0.1,
        note: note.map(str::to_string),
        part: None,
    };
    let answer = made(0, &sky, 0, Some("no sky found"));
    deliver(&app, answer);
    {
        let st = state.borrow();
        let shapes = &st.develop.edit.adjustments[0].mask.components;
        assert_eq!(shapes.len(), 1, "the sky taken out");
        assert!(finding(&st), "the Subject still waits");
    }
    app.set_show_mask(false);
    let answer = made(1, &subject, 9, None);
    deliver(&app, answer);
    let st = state.borrow();
    assert!(st.develop.learned.contains_key(&(id, 0)));
    assert!(!finding(&st));
    assert!(!app.get_show_mask(), "turned off, it stays off");
}

/// A new shape that finds nothing under a brush leaves the brush
/// chosen, and in hand as a click on its row would have it.
#[test]
fn an_empty_answer_under_a_brush_puts_the_brush_in_hand() {
    use greycard_edit::brush::Raster;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Brush".into(), "Add".into());
    app.invoke_place_pressed(300.0, 200.0, false);
    app.invoke_place_dragged(340.0, 240.0);
    app.invoke_place_released();
    app.invoke_add_shape("Subject".into(), "Add".into());
    assert_eq!((app.get_placing(), app.get_component()), ("".into(), 1));
    let (id, file) = {
        let st = state.borrow();
        let id = st.develop.edit.adjustments[0].id;
        (id, st.develop.learned_of.clone())
    };
    deliver(
        &app,
        Outcome::Mask {
            key: (id, 1),
            shape: Shape::Subject { fine: false },
            file,
            raster: Arc::new(Raster::from_data(1.5, 16, vec![0; 16 * 11])),
            provider: Some("CPU"),
            seconds: 0.1,
            note: Some("no subject found".to_string()),
            part: None,
        },
    );
    assert_eq!(
        state.borrow().develop.edit.adjustments[0]
            .mask
            .components
            .len(),
        1
    );
    assert_eq!(
        (app.get_placing(), app.get_component()),
        ("Brush".into(), 0)
    );
}

/// A new shape that finds nothing goes without a change of view: the
/// Original on show stays, and so does a shape found once, whatever a
/// later answer finds.
#[test]
fn an_empty_answer_takes_out_only_a_shape_not_yet_found() {
    use greycard_edit::brush::Raster;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    let views = std::rc::Rc::new(std::cell::Cell::new(0));
    let answer = |v: u8| {
        let (id, file) = {
            let st = state.borrow();
            let id = st.develop.edit.adjustments[0].id;
            (id, st.develop.learned_of.clone())
        };
        deliver(
            &app,
            Outcome::Mask {
                key: (id, 0),
                shape: Shape::Subject { fine: false },
                file,
                raster: Arc::new(Raster::from_data(1.5, 16, vec![v; 16 * 11])),
                provider: Some("CPU"),
                seconds: 0.1,
                note: (v == 0).then(|| "no subject found".to_string()),
                part: None,
            },
        );
        state.borrow().develop.edit.adjustments.len()
    };
    app.invoke_add_shape("Subject".into(), "Add".into());
    assert_eq!(answer(9), 1);
    let ask_again = || {
        let mut st = state.borrow_mut();
        let key = (st.develop.edit.adjustments[0].id, 0);
        st.develop.asked.insert(key, Shape::Subject { fine: false });
        key
    };
    ask_again();
    assert_eq!(answer(0), 1, "found once, it stays");
    assert_eq!(crate::testing::toast(&app), "no subject found");
    let newest = |state: &crate::Shared| state.borrow().window.toasts.texts();
    // The same shape as the frame's own, not asked for since it opened.
    let key = ask_again();
    {
        let mut st = state.borrow_mut();
        st.develop.opened_shapes = [(key, Shape::Subject { fine: false })].into();
        st.develop.sought.clear();
        st.window.toasts = Default::default();
    }
    assert_eq!(answer(0), 1);
    assert_eq!(newest(&state), [""; 0], "no toast as a frame opens");
    assert_eq!(app.get_status(), "no subject found");

    app.invoke_new_mask();
    crate::testing::delete_mask(&app);
    app.invoke_target_changed(1);
    crate::testing::delete_mask(&app);
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    {
        let views = views.clone();
        app.on_view_changed(move || views.set(views.get() + 1));
    }
    assert_eq!(answer(0), 0, "taken out with its mask");
    assert_eq!(newest(&state), ["no subject found"]);
    assert_eq!(
        crate::testing::toast_kind(&app),
        Some(crate::ToastKind::Warning)
    );
    assert_eq!(app.get_status(), "", "the finding line goes");
    assert_eq!(views.get(), 0);
}

/// A single depth map resolves every pending Depth shape, including one that
/// moved rows.
#[test]
fn a_depth_map_answers_every_depth_shapes_ask() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Depth".into(), "Add".into());
    let answer = {
        let mut st = state.borrow_mut();
        let id = st.develop.edit.adjustments[0].id;
        st.develop.asked = [
            ((id, 0), Shape::DEPTH),
            ((id, 1), Shape::Subject { fine: false }),
        ]
        .into();
        Outcome::Depth {
            key: (id, 1),
            file: st.develop.learned_of.clone(),
            map: Arc::new(greycard_edit::brush::Raster16::from_data(
                1.5,
                16,
                vec![30000; 16 * 11],
            )),
            made_for: crate::panel::mask::depth_wanted(&st, &st.develop.edit),
            provider: Some("CPU"),
            seconds: 0.1,
        }
    };
    deliver(&app, answer);
    let st = state.borrow();
    assert!(st.develop.depth.is_some());
    assert_eq!(
        st.develop.asked.values().collect::<Vec<_>>(),
        [&Shape::Subject { fine: false }],
        "the Subject's ask alone is still out"
    );
}

/// A depth map answers no other shape's failure: a Subject that failed
/// and took the row the map was asked from keeps its warning.
#[test]
fn a_depth_map_leaves_another_shapes_failure_at_its_row() {
    use crate::panel::mask::finding;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    app.invoke_add_shape("Depth".into(), "Add".into());
    let (id, answer) = {
        let mut st = state.borrow_mut();
        let id = st.develop.edit.adjustments[0].id;
        let subject = Shape::Subject { fine: false };
        st.develop.asked = [((id, 0), subject.clone()), ((id, 1), Shape::DEPTH)].into();
        st.develop.sent_from = [((id, 1), (id, 0))].into();
        st.develop.masks_failed = [((id, 0), (subject, None))].into();
        st.develop.mask_tries = [((id, 0), (1, String::new()))].into();
        let answer = Outcome::Depth {
            key: (id, 0),
            file: st.develop.learned_of.clone(),
            map: Arc::new(greycard_edit::brush::Raster16::from_data(
                1.5,
                16,
                vec![30000; 16 * 11],
            )),
            made_for: crate::panel::mask::depth_wanted(&st, &st.develop.edit),
            provider: Some("CPU"),
            seconds: 0.1,
        };
        (id, answer)
    };
    deliver(&app, answer);
    let st = state.borrow();
    assert!(st.develop.masks_failed.contains_key(&(id, 0)));
    assert!(st.develop.mask_tries.contains_key(&(id, 0)));
    assert!(!finding(&st), "nothing waits");
}

/// A MaskFailed outcome only marks the matching shape (at its current row) on
/// the matching frame.
#[test]
fn a_failure_marks_the_shape_and_the_frame_it_was_asked_for() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Sky".into(), "Add".into());
    app.invoke_add_shape("Subject".into(), "Add".into());
    let (id, sky, file) = {
        let mut st = state.borrow_mut();
        let a = &st.develop.edit.adjustments[0];
        let (id, sky) = (a.id, a.mask.components[0].shape.clone());
        // The two changed places while both waited.
        st.develop.asked = [
            ((id, 0), sky.clone()),
            ((id, 1), Shape::Subject { fine: false }),
        ]
        .into();
        st.develop.sent_from = [((id, 0), (id, 1)), ((id, 1), (id, 0))].into();
        (id, sky, st.develop.learned_of.clone())
    };
    let fail = |key, shape: &Shape, file: Option<PathBuf>| {
        deliver(
            &app,
            Outcome::MaskFailed {
                key,
                shape: shape.clone(),
                file,
                message: "out of memory on the card".into(),
            },
        );
        let st = state.borrow();
        st.develop.masks_failed.keys().copied().collect::<Vec<_>>()
    };
    let other = Some(PathBuf::from("/another/frame.CR3"));
    assert!(fail((id, 1), &sky, other).is_empty(), "another frame's");
    assert!(fail((id, 0), &Shape::Background { fine: false }, file.clone()).is_empty());
    assert_eq!(fail((id, 1), &sky, file.clone()), [(id, 0)]);

    // A Subject taken out above another: its failure is not the one's
    // that took its row and waits on an answer to its own.
    let subject = Shape::Subject { fine: false };
    {
        let mut st = state.borrow_mut();
        st.develop.masks_failed.clear();
        st.develop.edit.adjustments[0].mask.components[0].shape = subject.clone();
        st.develop.asked = [((id, 0), subject.clone())].into();
        st.develop.sent_from = [((id, 0), (id, 1))].into();
    }
    assert!(fail((id, 0), &subject, file.clone()).is_empty());
    assert_eq!(fail((id, 1), &subject, file.clone()), [(id, 0)]);

    // One undone while it was made: nothing failed, and nothing waits.
    {
        let mut st = state.borrow_mut();
        st.develop.masks_failed.clear();
        st.develop.edit.adjustments[0].mask.components.truncate(1);
        st.develop.asked = [((id, 1), subject.clone())].into();
    }
    assert!(fail((id, 1), &subject, file).is_empty());
    assert!(state.borrow().develop.asked.is_empty());
}

/// A shape row removed: what is kept by row follows the shapes after
/// it, and the removed one's goes. Of two Subjects with the first
/// failed for good, the second, made, keeps its raster when the first
/// is removed, and is neither flagged nor asked for again.
#[test]
fn a_removed_shape_row_takes_its_records_and_the_rows_after_keep_theirs() {
    use crate::panel::mask::{MASK_TRIES, show_failed};
    use greycard_edit::brush::Raster;
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_add_shape("Subject".into(), "Add".into());
    app.invoke_add_shape("Subject".into(), "Add".into());
    let id = state.borrow().develop.edit.adjustments[0].id;
    let raster = Arc::new(Raster::from_data(1.5, 16, vec![7; 16 * 11]));
    {
        let mut st = state.borrow_mut();
        st.develop
            .asked
            .insert((id, 0), Shape::Subject { fine: false });
        st.develop
            .mask_tries
            .insert((id, 0), (MASK_TRIES, String::new()));
        st.develop
            .asked
            .insert((id, 1), Shape::Subject { fine: false });
    }
    deliver(
        &app,
        Outcome::MaskFailed {
            key: (id, 0),
            shape: Shape::Subject { fine: false },
            file: None,
            message: "out of memory on the card".into(),
        },
    );
    let file = state.borrow().develop.learned_of.clone();
    deliver(
        &app,
        Outcome::Mask {
            key: (id, 1),
            shape: Shape::Subject { fine: false },
            file,
            raster: raster.clone(),
            provider: Some("CPU"),
            seconds: 0.1,
            note: None,
            part: None,
        },
    );
    let rows = |state: &Rc<Shared>| {
        let st = state.borrow();
        show_failed(&st, &app, &st.develop.edit);
        app.get_shape_failed().iter().collect::<Vec<_>>()
    };
    assert_eq!(rows(&state), vec![true, false]);
    app.invoke_delete_shape_at(0);
    let st = state.borrow();
    assert_eq!(st.develop.edit.adjustments[0].mask.components.len(), 1);
    assert!(
        st.develop
            .learned
            .get(&(id, 0))
            .is_some_and(|(_, r)| Arc::ptr_eq(r, &raster)),
        "the survivor keeps its raster"
    );
    assert!(!st.develop.learned.contains_key(&(id, 1)));
    assert!(
        !st.develop.masks_failed.contains_key(&(id, 0)),
        "not flagged"
    );
    assert!(
        st.develop.mask_tries.is_empty(),
        "the removed row's tries go"
    );
    assert!(!st.develop.asked.contains_key(&(id, 0)), "nothing out");
    drop(st);
    assert_eq!(rows(&state), vec![false]);
}

/// An export pressed on a frame whose masks wait on a shape nothing can
/// measure (§724) takes nothing, alone or pressed in a set, and the set
/// is not exported in its place; a set it is one of leaves it out.
#[test]
fn a_frame_whose_masks_wait_on_its_shape_is_not_exported() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    state.borrow_mut().sidecars[0] = crate::testing::waiting_sidecar();
    let key = |c: usize| state.borrow().key_of(c).unwrap();
    assert!(
        pressed_frames(&state, &app, &key(0), &[0]).is_none(),
        "alone"
    );
    assert!(
        pressed_frames(&state, &app, &key(0), &[0, 1]).is_none(),
        "pressed in a set"
    );
    let (_, _, frames, _) = pressed_frames(&state, &app, &key(1), &[0, 1]).unwrap();
    let files: Vec<PathBuf> = frames.into_iter().map(|f| f.0).collect();
    assert_eq!(files, [state.borrow().files[1].clone()]);
    let (_, _, frames, _) = pressed_frames(&state, &app, &key(1), &[0, 1, 2]).unwrap();
    let files: Vec<PathBuf> = frames.into_iter().map(|f| f.0).collect();
    let st = state.borrow();
    assert_eq!(files, [st.files[1].clone(), st.files[2].clone()]);
}

/// A waiting frame its raw's header can measure is exported on the
/// first press (§724): measured as the press takes it, by the header
/// and not by its 16:9 thumbnail, and the set goes whole.
#[test]
fn a_waiting_frame_its_header_measures_is_exported_on_the_first_press() {
    let dir = std::env::temp_dir().join(format!("greycard-export-measured-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = (0..2)
        .map(|i| dir.join(format!("IMG_{i:04}.tif")))
        .collect();
    for f in &files {
        greycard_library::fixture::write_frame_of(
            f,
            &greycard_library::fixture::R5,
            6,
            4,
            &[0; 6 * 4 * 3],
        );
    }
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, files.clone());
    {
        let mut st = state.borrow_mut();
        st.sidecars[0] = crate::testing::waiting_sidecar();
        st.views.thumb_base[0] = Some((16, 9, vec![0; 16 * 9 * 3]));
    }
    let key = state.borrow().key_of(0).unwrap();
    let (_, _, frames, _) = pressed_frames(&state, &app, &key, &[0, 1]).unwrap();
    let pressed: Vec<PathBuf> = frames.into_iter().map(|f| f.0).collect();
    assert_eq!(pressed, files);
    assert_eq!(
        state.borrow().sidecars[0].shape,
        greycard_edit::Measured::new(1, 1.0 / 1.5)
    );
    crate::testing::remove_scratch(state, &dir);
}

/// Starts an export of the folder's three frames into a scratch
/// folder, with no dialog, and hands back the set and the folder.
fn export_three(
    app: &App,
    state: &Rc<Shared>,
    name: &str,
) -> (Arc<queue::Set>, crate::testing::Scratch) {
    let dir = crate::testing::scratch_dir(name);
    std::fs::create_dir_all(&dir).unwrap();
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.picked = vec![0, 1, 2];
        st.work.export_last_folder = Some(dir.to_path_buf());
        app.set_export_place(crate::sheet::IN_FOLDER.into());
    }
    app.set_set_count(3);
    app.invoke_export();
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.total, 3);
    (set, dir)
}

/// The one element `id` built now.
fn one(app: &App, id: &str) -> i_slint_backend_testing::ElementHandle {
    let mut found = crate::testing::all_by_id(app, id);
    assert_eq!(found.len(), 1, "one {id}");
    found.pop().unwrap()
}

/// The one job card for the export, built now.
fn export_card(app: &App) -> i_slint_backend_testing::ElementHandle {
    one(app, "App::export-card")
}

/// The part `id` of the export's job card.
fn card_part(app: &App, id: &str) -> i_slint_backend_testing::ElementHandle {
    export_card(app)
        .query_descendants()
        .match_id(id)
        .find_first()
        .unwrap_or_else(|| panic!("no {id} on the card"))
}

/// The job card's words, as the window shows them.
fn card_line(app: &App) -> String {
    crate::testing::words_of(&card_part(app, "JobCard::line-text"))
}

/// The card's button's words.
fn card_action(app: &App) -> String {
    crate::testing::words_of(&card_part(app, "JobCard::action-button"))
}

/// A click at the middle of `element`.
fn click_on(app: &App, element: &i_slint_backend_testing::ElementHandle) {
    let (at, size) = crate::testing::bounds_of(element);
    crate::testing::click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// Frame `index` of `set` begun, named as the worker names it.
fn frame_started(app: &App, set: &Arc<queue::Set>, index: usize) {
    deliver(
        app,
        Outcome::SetFrameStarted {
            set: set.clone(),
            index,
            name: format!("IMG_000{index}.CR3"),
        },
    );
}

/// Frame `index` of `set` back from the worker as `done`.
fn frame_back(
    app: &App,
    state: &Rc<Shared>,
    set: &Arc<queue::Set>,
    index: usize,
    done: queue::Done,
) {
    let source = state.borrow().files[index].clone();
    deliver(
        app,
        Outcome::SetFrameDone {
            set: set.clone(),
            index,
            source,
            edit: Edit::default(),
            version: None,
            done,
        },
    );
}

fn written(index: usize) -> queue::Done {
    queue::Done::Exported {
        path: PathBuf::from(format!("/nowhere/IMG_000{index}.jpg")),
        seconds: 0.5,
        note: None,
        left_out: Vec::new(),
        proof: Default::default(),
    }
}

/// Mocked time moved on by `seconds`, the card's timer with it.
fn wait(app: &App, seconds: u64) {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(seconds));
    crate::testing::count_id(app, "App::export-card");
}

/// A running export is shown in one place, the job card, the same in
/// the Loupe, the grid, and the lightbox: its count, its bar, and its
/// Stop. Neither the status line (the grid's header, the viewport's
/// plate) nor the plate's running bar says it too. Stopped, the bar
/// stays where the frames that ran left it, and the card stays with
/// what came of it until Close.
#[test]
fn a_running_export_is_on_one_card_in_every_view_and_a_stop_stays_said() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let (set, dir) = export_three(&app, &state, "export-card");
    assert_eq!(card_line(&app), "exporting 3 frames...");
    assert_eq!(card_action(&app), crate::tr!("Stop"));
    assert_eq!(
        app.get_status(),
        "",
        "the export's own step on the way is taken off"
    );

    frame_started(&app, &set, 0);
    frame_back(&app, &state, &set, 0, written(0));
    frame_started(&app, &set, 1);
    let line = "exporting 2 of 3: IMG_0001.CR3";
    let third = 1.0 / 3.0;
    // The Loupe: the card, and no running bar on the plate.
    assert!(!app.get_grid_open());
    assert_eq!(card_line(&app), line);
    assert!((app.get_export_fraction() - third).abs() < 1e-6);
    assert_eq!(crate::testing::count_id(&app, "Viewport::busy-bar"), 0);
    assert!(!app.get_status().contains("of 3"), "{}", app.get_status());
    // The grid: the same card, the same words, through the switch.
    app.set_grid_open(true);
    assert_eq!(card_line(&app), line);
    assert!(!app.get_status().contains("of 3"), "{}", app.get_status());
    // The lightbox, and back to the Loupe.
    app.set_lightbox(true);
    assert_eq!(card_line(&app), line);
    app.set_lightbox(false);
    app.set_grid_open(false);
    assert_eq!(card_line(&app), line);
    frame_back(&app, &state, &set, 1, written(1));
    assert!((app.get_export_fraction() - 2.0 * third).abs() < 1e-6);

    // Its Stop, from the grid: the frame in hand finishes; the button
    // says so and takes no second press.
    app.set_grid_open(true);
    click_on(&app, &card_part(&app, "JobCard::action-button"));
    assert!(set.is_canceled());
    assert!(app.get_export_stopping());
    assert_eq!(card_action(&app), crate::tr!("Stopping..."));
    assert!(card_line(&app).contains("stopping"), "{}", card_line(&app));
    // The frame the Stop passed over did not run: the bar stays.
    frame_back(&app, &state, &set, 2, queue::Done::Canceled);
    assert!((app.get_export_fraction() - 2.0 * third).abs() < 1e-6);
    let tally = queue::Tally {
        exported: 2,
        canceled: 1,
        ..queue::Tally::default()
    };
    deliver(
        &app,
        Outcome::SetDone {
            set: set.clone(),
            tally,
        },
    );
    // What came of it, on the card alone, held.
    let said = card_line(&app);
    assert!(said.starts_with("export stopped: 2 of 3"), "{said}");
    assert_eq!(app.get_status(), "", "said once, on the card");
    assert_eq!(card_action(&app), crate::tr!("Close"));
    wait(&app, 30);
    assert_eq!(card_line(&app), said, "held until Close");
    click_on(&app, &card_part(&app, "JobCard::action-button"));
    assert_eq!(crate::testing::count_id(&app, "App::export-card"), 0);
    crate::testing::remove_dir_retry(&dir);
}

/// An export that went as asked says so on the card, in the lightbox
/// as anywhere, and the card goes by itself a few seconds later.
#[test]
fn a_finished_export_is_said_on_the_card_then_goes() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.set_grid_open(true);
    app.set_lightbox(true);
    let (set, dir) = export_three(&app, &state, "export-card-done");
    let tally = queue::Tally {
        exported: 3,
        ..queue::Tally::default()
    };
    deliver(&app, Outcome::SetDone { set, tally });
    let said = card_line(&app);
    assert!(said.starts_with("exported 3 frames"), "{said}");
    assert_eq!(app.get_status(), "", "said once, on the card");
    assert_eq!(card_action(&app), crate::tr!("Close"));
    wait(&app, 1);
    assert_eq!(crate::testing::count_id(&app, "App::export-card"), 1);
    wait(&app, 6);
    assert_eq!(crate::testing::count_id(&app, "App::export-card"), 0);
    crate::testing::remove_dir_retry(&dir);
}

/// A frame that failed is said on the card, and the card stays until
/// Close, however long.
#[test]
fn a_failed_frame_is_said_on_the_card_until_closed() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let (set, dir) = export_three(&app, &state, "export-card-failed");
    let tally = queue::Tally {
        exported: 2,
        failed: vec![("IMG_0001.CR3".into(), "the disk is full".into())],
        ..queue::Tally::default()
    };
    deliver(&app, Outcome::SetDone { set, tally });
    let line = card_line(&app);
    assert!(line.contains("1 failed"), "{line}");
    assert!(line.contains("the disk is full"), "{line}");
    wait(&app, 60);
    assert_eq!(crate::testing::count_id(&app, "App::export-card"), 1);
    // A new export takes the card back.
    let (set, _again) = export_three(&app, &state, "export-card-failed");
    assert_eq!(card_line(&app), "exporting 3 frames...");
    assert_eq!(card_action(&app), crate::tr!("Stop"));
    deliver(
        &app,
        Outcome::SetDone {
            set,
            tally: queue::Tally {
                exported: 3,
                ..queue::Tally::default()
            },
        },
    );
    crate::testing::remove_dir_retry(&dir);
}

/// Stopped before its first frame began: nothing ran, the bar never
/// moved, and the card says so until Close.
#[test]
fn a_stop_before_the_first_frame_leaves_the_bar_at_nothing() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let (set, dir) = export_three(&app, &state, "export-card-early");
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert!(set.is_canceled());
    for i in 0..3 {
        frame_back(&app, &state, &set, i, queue::Done::Canceled);
    }
    assert_eq!(app.get_export_fraction(), 0.0);
    let tally = queue::Tally {
        canceled: 3,
        ..queue::Tally::default()
    };
    deliver(&app, Outcome::SetDone { set, tally });
    assert!(
        card_line(&app).starts_with("export stopped: 0 of 3"),
        "{}",
        card_line(&app)
    );
    assert_eq!(app.get_export_fraction(), 0.0);
    assert_eq!(card_action(&app), crate::tr!("Close"));
    crate::testing::remove_dir_retry(&dir);
}

/// The status line the export did not write is left alone as a set
/// begins; its own step on the way is taken off.
#[test]
fn a_set_takes_off_only_its_own_step_on_the_status_line() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    {
        let mut st = state.borrow_mut();
        say_on_the_way(&mut st, &app, "exporting to /out...".into());
        way_done(&mut st, &app);
    }
    assert_eq!(app.get_status(), "");
    {
        let mut st = state.borrow_mut();
        say_on_the_way(&mut st, &app, "exporting to /out...".into());
        app.set_status("a mask is ready".into());
        way_done(&mut st, &app);
    }
    assert_eq!(app.get_status(), "a mask is ready");
}

/// A line far longer than the English (a French or Spanish stop)
/// wraps on the card, never cut, and the card stays inside the window
/// at its smallest, above the strip in the Loupe and clear of the
/// grid's foot, letting a wheel over it through.
#[test]
fn a_long_line_wraps_on_a_card_inside_the_smallest_window() {
    // A renderer's own measure of the words, which wraps them.
    crate::testing::drawing_backend();
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let (w, h) = (app.get_least_width(), app.get_least_height());
    app.window().set_size(slint::LogicalSize::new(w, h));
    let (set, dir) = export_three(&app, &state, "export-card-long");
    // Three lines and more at the card's width: two fit the button's
    // height, so a third shows the card growing with them.
    let long = "arrêt de l'exportation après l'image en cours de traitement, \
                puis la file d'attente reste telle qu'elle est; deteniendo la \
                exportación después del fotograma en curso, y la cola queda como está...";
    app.set_export_line(long.into());
    let wheeled = Rc::new(std::cell::Cell::new(false));
    {
        let wheeled = wheeled.clone();
        // The wheel's way on the sheet ends in the range it asks for.
        app.on_grid_range(move |_, _, _, _| wheeled.set(true));
    }
    for grid in [false, true] {
        app.set_grid_open(grid);
        let view = if grid { "grid" } else { "loupe" };
        let shot = app.window().take_snapshot().expect("a drawing backend");
        if let Some(dir) = std::env::var_os("GREYCARD_EXPORT_CARD_CAPTURES") {
            image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec())
                .unwrap()
                .save(PathBuf::from(dir).join(format!("long-line-smallest-{view}.png")))
                .unwrap();
        }
        let (at, size) = crate::testing::bounds_of(&export_card(&app));
        let (lat, lsize) = crate::testing::bounds_of(&card_part(&app, "JobCard::line-text"));
        assert_eq!(card_line(&app), long);
        assert!(
            lsize.height > app.global::<crate::Theme>().get_control_height(),
            "{view}: wrapped onto lines of its own, {lsize:?}"
        );
        assert!(
            lat.y + lsize.height <= at.y + size.height && lat.x + lsize.width <= at.x + size.width,
            "{view}: the words {lat:?} {lsize:?} inside the card {at:?} {size:?}"
        );
        assert!(
            at.x >= 0.0 && at.y >= 0.0 && at.x + size.width <= w && at.y + size.height <= h,
            "{view}: the card {at:?} {size:?} inside the window {w}x{h}"
        );
        if grid {
            wheeled.set(false);
            wheel(&app, at.x + 4.0, at.y + size.height / 2.0, -40.0);
            assert!(wheeled.get(), "the wheel over the card reached the grid");
        } else {
            // The panes leave the picture no room here: the card is
            // over the strip, under both panes' feet, never over them.
            assert!(
                at.y >= h - app.get_strip_h(),
                "loupe: over the strip, clear of the panes ({at:?}, strip {})",
                app.get_strip_h()
            );
            // A click on its body is its own, not the frame's under it.
            let clicked = Rc::new(std::cell::Cell::new(false));
            {
                let clicked = clicked.clone();
                app.on_frame_clicked(move |_, _, _| clicked.set(true));
            }
            crate::testing::click(&app, at.x + 12.0, at.y + size.height / 2.0);
            assert!(!clicked.get(), "the click stayed on the card");
            assert!(!set.is_canceled(), "nor stopped the export");
        }
    }
    deliver(
        &app,
        Outcome::SetDone {
            set,
            tally: queue::Tally::default(),
        },
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A view's load during an export, in the Loupe and in culling: the
/// loading card goes over the job card, both seen, neither on the
/// other.
#[test]
fn a_loading_card_sits_over_the_export_card() {
    let app = crate::testing::window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1400.0, 900.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let (set, dir) = export_three(&app, &state, "export-card-loading");
    app.set_loading_line("reading 40 of 900".into());
    app.set_loading_fraction(0.05);
    app.set_loading_shown(true);
    for culling in [false, true] {
        app.set_culling(culling);
        let (eat, esize) = crate::testing::bounds_of(&export_card(&app));
        let (lat, lsize) = crate::testing::bounds_of(&one(&app, "App::loading-card"));
        assert!(
            lat.y + lsize.height <= eat.y,
            "culling {culling}: the loading card {lat:?} {lsize:?} over the export's {eat:?}"
        );
        assert!(lat.y >= 0.0 && eat.y + esize.height <= 900.0);
    }
    app.set_culling(false);
    deliver(
        &app,
        Outcome::SetDone {
            set,
            tally: queue::Tally::default(),
        },
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A backup and an export at once: two cards, the export's over the
/// backup's, apart, and the backup's Cancel still its own.
#[test]
fn an_export_and_a_backup_stack_and_each_keeps_its_button() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let canceled = Rc::new(std::cell::Cell::new(false));
    {
        let canceled = canceled.clone();
        app.on_archive_cancel(move || canceled.set(true));
    }
    app.set_archive_line("backing up 3 of 40".into());
    app.set_archive_fraction(0.1);
    app.set_archive_running(true);
    let (set, dir) = export_three(&app, &state, "export-card-stacked");
    let backup = one(&app, "App::archive-card");
    let (eat, esize) = crate::testing::bounds_of(&export_card(&app));
    let (bat, _) = crate::testing::bounds_of(&backup);
    assert!(
        eat.y + esize.height <= bat.y,
        "the export's over the backup's"
    );
    let cancel = backup
        .query_descendants()
        .match_id("JobCard::action-button")
        .find_first()
        .expect("the backup's button");
    assert_eq!(crate::testing::words_of(&cancel), crate::tr!("Cancel"));
    click_on(&app, &cancel);
    assert!(canceled.get(), "the backup's Cancel");
    assert!(!set.is_canceled(), "the export runs on");
    deliver(
        &app,
        Outcome::SetDone {
            set,
            tally: queue::Tally::default(),
        },
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A sheet over a running export keeps the clicks and the keys: the
/// card is under its shade, Enter still answers the sheet, and Tab
/// goes round the sheet without reaching the card's Stop.
#[test]
fn a_sheet_over_a_running_export_keeps_its_keys() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let (set, dir) = export_three(&app, &state, "export-card-sheet");
    let stop = crate::testing::bounds_of(&card_part(&app, "JobCard::action-button"));
    let answers = Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let answers = answers.clone();
        app.on_delete_answered(move |a| answers.borrow_mut().push(a));
    }
    // The sheet as a delete of the selection puts it up, its trash
    // Enter's.
    app.set_delete_title("Delete 1 frame?".into());
    app.set_delete_trash(true);
    app.set_delete_open(true);
    crate::testing::count_id(&app, "App::export-card");
    crate::testing::press(&app, slint::platform::Key::Return);
    assert_eq!(
        answers.borrow().first(),
        Some(&1),
        "Enter answers the sheet"
    );
    for _ in 0..12 {
        crate::testing::press(&app, slint::platform::Key::Tab);
        crate::testing::press(&app, " ");
    }
    crate::testing::click(
        &app,
        stop.0.x + stop.1.width / 2.0,
        stop.0.y + stop.1.height / 2.0,
    );
    assert!(!set.is_canceled(), "the card's Stop is under the sheet");
    assert!(!app.get_export_stopping());
    deliver(
        &app,
        Outcome::SetDone {
            set,
            tally: queue::Tally::default(),
        },
    );
    crate::testing::remove_dir_retry(&dir);
}

/// The card is drawn in each theme from the theme's tokens: the dark
/// ground the plates over the picture share, and the bar in the
/// theme's accent, the same in the Loupe, the grid, and the lightbox.
/// With `GREYCARD_EXPORT_CARD_CAPTURES` set, the window is saved
/// there, a picture a theme and a view.
#[test]
fn the_card_is_drawn_from_each_themes_tokens_in_every_view() {
    crate::testing::drawing_backend();
    let captures = std::env::var_os("GREYCARD_EXPORT_CARD_CAPTURES").map(PathBuf::from);
    for theme in crate::settings::THEMES {
        let app = crate::testing::window(3);
        let (w, h) = (1200.0f32, 800.0f32);
        app.window()
            .set_size(slint::PhysicalSize::new(w as u32, h as u32));
        app.window()
            .dispatch_event(slint::platform::WindowEvent::Resized {
                size: slint::LogicalSize::new(w, h),
            });
        app.global::<crate::Theme>().set_name(theme.into());
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        let (set, dir) = export_three(&app, &state, "export-card-themes");
        frame_started(&app, &set, 1);
        // A third done.
        app.set_export_fraction(1.0 / 3.0);
        let tokens = app.global::<crate::Theme>();
        let accent = tokens.get_accent().to_argb_u8();
        let (pad, gap) = (tokens.get_space_3(), tokens.get_space_2());
        for view in ["loupe", "grid", "lightbox"] {
            app.set_grid_open(view != "loupe");
            app.set_lightbox(view == "lightbox");
            let (at, size) = crate::testing::bounds_of(&export_card(&app));
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
            let shot = app.window().take_snapshot().expect("a drawing backend");
            let full =
                image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec())
                    .unwrap();
            if let Some(dir) = &captures {
                std::fs::create_dir_all(dir).unwrap();
                full.save(dir.join(format!("{}-{view}.png", theme.to_lowercase())))
                    .unwrap();
            }
            // The bar's filled part, a sixth along its track (inset
            // by the card's padding), and the ground in the gap under
            // the track, beside nothing.
            let bar = full.get_pixel(
                (at.x + pad + (size.width - 2.0 * pad) / 6.0) as u32,
                (at.y + pad + 1.5) as u32,
            );
            let near = |a: u8, b: u8| a.abs_diff(b) <= 8;
            assert!(
                near(bar[0], accent.red) && near(bar[1], accent.green) && near(bar[2], accent.blue),
                "{theme} {view}: the bar {bar:?} in the accent {accent:?}"
            );
            let ground = full.get_pixel(
                (at.x + pad / 2.0) as u32,
                (at.y + pad + 3.0 + gap / 2.0) as u32,
            );
            assert!(
                ground[0].max(ground[1]).max(ground[2]) < 72,
                "{theme} {view}: the ground {ground:?} dark"
            );
        }
        deliver(
            &app,
            Outcome::SetDone {
                set,
                tally: queue::Tally::default(),
            },
        );
        crate::testing::remove_dir_retry(&dir);
    }
}

/// The card's states drawn as a tester meets them: mid-export in the
/// lightbox, a sheet open over a running export (the card under its
/// shade), an export over a backup on the grid, and a finish with a
/// failure in the Loupe. With `GREYCARD_EXPORT_CARD_CAPTURES` set,
/// each is saved there.
#[test]
fn the_cards_states_are_drawn_in_their_views() {
    crate::testing::drawing_backend();
    let app = crate::testing::window(3);
    app.window().set_size(slint::PhysicalSize::new(1200, 800));
    app.window()
        .dispatch_event(slint::platform::WindowEvent::Resized {
            size: slint::LogicalSize::new(1200.0, 800.0),
        });
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let captures = std::env::var_os("GREYCARD_EXPORT_CARD_CAPTURES").map(PathBuf::from);
    let shoot = |name: &str| {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        let shot = app.window().take_snapshot().expect("a drawing backend");
        if let Some(dir) = &captures {
            std::fs::create_dir_all(dir).unwrap();
            image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec())
                .unwrap()
                .save(dir.join(format!("{name}.png")))
                .unwrap();
        }
    };
    // Mid-export in the lightbox.
    let (set, dir) = export_three(&app, &state, "export-card-states");
    frame_started(&app, &set, 1);
    app.set_export_fraction(1.0 / 3.0);
    app.set_grid_open(true);
    app.set_lightbox(true);
    assert_eq!(card_line(&app), "exporting 2 of 3: IMG_0001.CR3");
    shoot("lightbox-mid-export");
    // A sheet over it, in the Loupe.
    app.set_lightbox(false);
    app.set_grid_open(false);
    app.set_delete_title("Delete 1 frame?".into());
    app.set_delete_trash(true);
    app.set_delete_open(true);
    assert_eq!(crate::testing::count_id(&app, "App::export-card"), 1);
    shoot("sheet-over-export");
    app.set_delete_open(false);
    // An export over a backup, on the grid.
    app.set_grid_open(true);
    app.set_archive_line("backing up 12 of 40 to the archive".into());
    app.set_archive_fraction(0.3);
    app.set_archive_running(true);
    assert_eq!(crate::testing::count_id(&app, "App::archive-card"), 1);
    shoot("two-cards-stacked");
    app.set_archive_running(false);
    // Finished with a failure, in the Loupe.
    app.set_grid_open(false);
    frame_back(&app, &state, &set, 0, written(0));
    let tally = queue::Tally {
        exported: 2,
        failed: vec![("IMG_0001.CR3".into(), "the disk is full".into())],
        ..queue::Tally::default()
    };
    deliver(&app, Outcome::SetDone { set, tally });
    assert!(card_line(&app).contains("1 failed"), "{}", card_line(&app));
    shoot("finished-with-failures");
    // The Export menu, its switch that shows what was written among
    // the name and path's rows.
    app.window().set_size(slint::PhysicalSize::new(1200, 1300));
    app.set_export_open(true);
    shoot("export-menu");
    crate::testing::remove_dir_retry(&dir);
}

/// A frame's depth map that could not be made flags every Depth row,
/// its window whatever it is, and is asked again from any of them as
/// the user's own ask; once found, its find is said on the status line
/// only when the user asked for it, not when the frame opened with it.
#[test]
fn a_depth_map_that_failed_flags_its_rows_and_its_find_is_said_only_when_asked() {
    use crate::panel::mask::show_failed;
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let generation = state.borrow().develop.generation;
    deliver(&app, opened_raw(generation, "Zero", 2, (5000.0, 0.0)));
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    let far = Shape::Depth {
        near: 0.6,
        far: 1.0,
        near_feather: 0.1,
        far_feather: 0.0,
    };
    let id = {
        let mut st = state.borrow_mut();
        let a = &mut st.develop.edit.adjustments[0];
        a.mask.components = [far.clone(), Shape::DEPTH]
            .into_iter()
            .map(|shape| greycard_edit::mask::Component {
                shape,
                ..Default::default()
            })
            .collect();
        a.id
    };
    let key = (id, 0);
    let rows = |state: &Rc<Shared>| {
        let st = state.borrow();
        show_failed(&st, &app, &st.develop.edit);
        app.get_shape_failed().iter().collect::<Vec<_>>()
    };
    // The map failed on its last try (the worker could not make it):
    // both rows flagged.
    {
        let mut st = state.borrow_mut();
        st.develop.asked.insert(key, Shape::DEPTH);
        st.develop
            .mask_tries
            .insert(key, (crate::panel::mask::MASK_TRIES, String::new()));
    }
    deliver(
        &app,
        Outcome::MaskFailed {
            key,
            shape: Shape::DEPTH,
            file: None,
            message: "the frame's picture for its depth: unreadable".into(),
        },
    );
    assert_eq!(rows(&state), vec![true, true], "every Depth row");
    // Asked again from the second row: the first's ask, the map's, goes.
    app.invoke_retry_shape(1);
    {
        let st = state.borrow();
        assert!(st.develop.masks_failed.is_empty());
        assert!(!st.develop.asked.contains_key(&key), "to be asked");
    }
    assert_eq!(rows(&state), vec![false, false], "the warnings gone");
    let made = |state: &Rc<Shared>| {
        let st = state.borrow();
        Outcome::Depth {
            key,
            file: st.develop.learned_of.clone(),
            map: Arc::new(greycard_edit::brush::Raster16::from_data(
                1.5,
                16,
                vec![30000; 16 * 11],
            )),
            made_for: crate::panel::mask::depth_wanted(&st, &st.develop.edit),
            provider: Some("CPU"),
            seconds: 0.1,
        }
    };
    let found = "depth found on CPU in 0.10 s";
    // Asked from the row: said.
    state.borrow_mut().develop.asked.insert(key, Shape::DEPTH);
    app.set_status("developed".into());
    deliver(&app, made(&state));
    assert!(state.borrow().develop.depth.is_some(), "drawn");
    assert_eq!(app.get_status().as_str(), found, "asked again");
    // The frame sent to open with the shapes: made unasked, the log's.
    let edit = state.borrow().develop.edit.clone();
    crate::panel::mask::opened_with(&mut state.borrow_mut(), &edit);
    state.borrow_mut().develop.asked.insert(key, Shape::DEPTH);
    app.set_status("developed".into());
    deliver(&app, made(&state));
    assert_eq!(app.get_status().as_str(), "developed", "made on open");
}

/// Choosing an option of a segmented row moves none of the others:
/// the chosen one's words are set heavier, so wider, and each option
/// is as wide as its heavier words whichever is chosen.
#[test]
fn choosing_a_format_moves_no_other_option_of_the_row() {
    let app = crate::testing::window(1);
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    app.set_export_open(true);
    let formats = [
        "JPEG",
        "PNG",
        "TIFF 8-bit",
        "TIFF 16-bit",
        "WebP",
        "JPEG XL",
    ];
    let places = || {
        crate::testing::settle(&app);
        formats.map(|f| {
            let (at, size) = crate::testing::segment(&app, "ExportSheet::format-row", f);
            (at.x, size.width)
        })
    };
    app.set_export_format("JPEG".into());
    let first = places();
    for chosen in formats {
        app.set_export_format(chosen.into());
        assert_eq!(places(), first, "with {chosen} chosen");
    }
}

/// The Lightroom import sheet's dry run showing `facts` (a value and
/// its name each) in a window 1500 wide, so the sheet is at its full
/// width: the row's bounds, then each fact's figure and name, in the
/// facts' order.
fn tally_of(
    app: &App,
    facts: &[(&str, &str)],
) -> (
    crate::testing::Bounds,
    Vec<(crate::testing::Bounds, crate::testing::Bounds)>,
) {
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    app.set_lr_step(1);
    app.set_lr_facts(crate::panel::tally(
        facts
            .iter()
            .map(|(value, name)| crate::panel::fact(value, name.to_string(), false))
            .collect(),
    ));
    app.set_lr_open(true);
    crate::testing::settle(app);
    let row = crate::testing::all_by_id(app, "Tally::root");
    assert_eq!(row.len(), 1, "one row of figures");
    let figures = crate::testing::all_by_id(app, "Tally::figure");
    let names = crate::testing::all_by_id(app, "Tally::figure-name");
    assert_eq!(figures.len(), facts.len(), "a figure a fact");
    assert_eq!(names.len(), facts.len(), "a name a fact");
    let of = |all: &[i_slint_backend_testing::ElementHandle], words: &str| {
        let found: Vec<_> = all
            .iter()
            .filter(|e| e.accessible_label().as_deref() == Some(words))
            .collect();
        assert_eq!(found.len(), 1, "{words:?} shown once");
        crate::testing::bounds_of(found[0])
    };
    let each = facts
        .iter()
        .map(|(value, name)| (of(&figures, value), of(&names, name)))
        .collect();
    (crate::testing::bounds_of(&row[0]), each)
}

/// How wide `name` is set alone in the row, where nothing cuts it.
fn whole_width(app: &App, value: &str, name: &str) -> (f32, f32) {
    let (_, each) = tally_of(app, &[(value, name)]);
    let (figure, words) = each[0];
    // The name's own width, and the figure and the name together, from
    // the figure's left to the name's right.
    (words.1.width, words.0.x + words.1.width - figure.0.x)
}

/// A catalog import's six figures at the sheet's width set on two
/// rows, three each, the fourth under the first: on one, an equal
/// share is too narrow for "With edits" and "Virtual copies". Every
/// name is whole.
#[test]
fn six_figures_of_a_catalog_import_are_set_on_two_rows() {
    let app = crate::testing::window(1);
    let facts = [
        ("1,204", "Frames"),
        ("0", "Missing"),
        ("37", "With edits"),
        ("12", "Collections"),
        ("4", "Stacks"),
        ("9", "Virtual copies"),
    ];
    let whole: Vec<_> = facts
        .iter()
        .map(|(v, n)| whole_width(&app, v, n).0)
        .collect();
    let (_, each) = tally_of(&app, &facts);
    let (first, fourth) = (each[0].0, each[3].0);
    assert!(
        fourth.0.y >= first.0.y + first.1.height,
        "the fourth at {fourth:?} under the first at {first:?}"
    );
    for i in 0..3 {
        let (above, below) = (each[i].0, each[i + 3].0);
        assert_eq!(
            above.0.x,
            below.0.x,
            "{:?} in {:?}'s column",
            facts[i + 3],
            facts[i]
        );
        assert_eq!(above.0.y, first.0.y, "{:?} on the first row", facts[i]);
        assert_eq!(
            below.0.y,
            fourth.0.y,
            "{:?} on the second row",
            facts[i + 3]
        );
    }
    for ((fact, (_, name)), whole) in facts.iter().zip(&each).zip(&whole) {
        assert!(
            name.1.width + 0.5 >= *whole,
            "{fact:?} cut to {} of {whole}",
            name.1.width
        );
    }
}

/// Three figures, and five on rows of three and two, as a sheet with
/// fewer to say sets them: three on one row, five with the fourth and
/// the fifth under the first and the second.
#[test]
fn three_figures_stay_on_one_row_and_five_go_three_over_two() {
    let app = crate::testing::window(1);
    let three = [("1,204", "Frames"), ("0", "Missing"), ("37", "With edits")];
    let (_, each) = tally_of(&app, &three);
    for (fact, (figure, _)) in three.iter().zip(&each) {
        assert_eq!(figure.0.y, each[0].0.0.y, "{fact:?} on the one row");
    }
    let five = [
        ("1,204", "Frames"),
        ("0", "Missing"),
        ("37", "With edits"),
        ("12", "Collections"),
        ("1,209", "Virtual copies"),
    ];
    let (_, each) = tally_of(&app, &five);
    let at = |i: usize| each[i].0.0;
    assert_eq!(at(1).y, at(0).y);
    assert_eq!(at(2).y, at(0).y);
    assert!(at(3).y > at(0).y, "the fourth under the first");
    assert_eq!(at(4).y, at(3).y);
    assert_eq!(
        (at(3).x, at(4).x),
        (at(0).x, at(1).x),
        "in the first two columns"
    );
}

/// Four figures whose last name grows a letter at a time: on one row
/// while the widest, figure and name with the cell's padding, fits an
/// equal share less the rule before it, and on two from the first
/// letter that does not; no name cut either side of that letter. A
/// few letters past it, while half a row still holds the name.
#[test]
fn figures_go_to_two_rows_at_the_first_letter_one_would_cut() {
    let app = crate::testing::window(1);
    let mut was_one_row = false;
    let mut wrapped_at = None;
    for more in 0..60 {
        if wrapped_at.is_some_and(|k| more > k + 4) {
            break;
        }
        let grown = format!("Virtual copies{}", "s".repeat(more));
        let facts = [
            ("1,204", "Frames"),
            ("0", "Missing"),
            ("37", "With edits"),
            ("9", grown.as_str()),
        ];
        let whole: Vec<_> = facts.iter().map(|(v, n)| whole_width(&app, v, n)).collect();
        let (row, each) = tally_of(&app, &facts);
        // The cell's padding on each side, as the first figure sits
        // inside the row's left edge.
        let padding = each[0].0.0.x - row.0.x;
        let share = row.1.width / facts.len() as f32;
        let widest = whole
            .iter()
            .map(|(_, both)| both + 2.0 * padding)
            .fold(0.0, f32::max);
        let one_row = each.iter().all(|(figure, _)| figure.0.y == each[0].0.0.y);
        assert_eq!(
            one_row,
            widest <= share - 1.0,
            "{grown:?}: the widest {widest} in a share of {share}"
        );
        for (fact, ((_, name), (words, _))) in facts.iter().zip(each.iter().zip(&whole)) {
            assert!(
                name.1.width + 0.5 >= *words,
                "{grown:?}: {fact:?} cut to {} of {words}",
                name.1.width
            );
        }
        if one_row {
            assert!(wrapped_at.is_none(), "{grown:?} back on one row");
            was_one_row = true;
        } else if wrapped_at.is_none() {
            wrapped_at = Some(more);
        }
    }
    assert!(was_one_row, "the shortest on one row");
    assert!(
        wrapped_at.is_some_and(|k| k > 0),
        "two rows from {wrapped_at:?}"
    );
}

/// An XMP another program wrote beside `frame`: two keywords, a title,
/// and four stars.
fn their_xmp(frame: &Path) {
    std::fs::write(
        frame.with_extension("xmp"),
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmp:Rating="4">
   <dc:title><rdf:Alt><rdf:li xml:lang="x-default">Dusk</rdf:li></rdf:Alt></dc:title>
   <dc:subject><rdf:Bag><rdf:li>sea</rdf:li><rdf:li>rocks</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
"#,
    )
    .unwrap();
}

/// What an export of `source`, a file the window does not list, wrote
/// into `out` as `stem`: its XMP packet and its EXIF, read back.
fn exported_unlisted(
    state: &Rc<crate::Shared>,
    app: &App,
    source: &Path,
    out: &Path,
    stem: &str,
) -> (String, Vec<u8>) {
    let edit = greycard_edit::Edit::for_picture();
    crate::panel::deliver::start_set(
        &mut state.borrow_mut(),
        app,
        crate::panel::deliver::Pending {
            frames: vec![(source.to_path_buf(), edit, 0, false, None)],
            folder: Some(out.to_path_buf()),
            sub: None,
            settings: crate::export::Settings::default(),
            preset: None,
            stems: vec![stem.into()],
        },
        crate::export::OnExists::Increment,
    )
    .expect("the set begun");
    let written = out.join(format!("{stem}.jpg"));
    let start = Instant::now();
    loop {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the worker writes {}",
            written.display()
        );
        // Whole once it decodes with both blocks: the worker may be
        // part way through it.
        let read = image::ImageReader::open(&written)
            .ok()
            .and_then(|r| r.into_decoder().ok())
            .map(|mut d| {
                let xmp = image::ImageDecoder::xmp_metadata(&mut d).ok().flatten();
                let exif = image::ImageDecoder::exif_metadata(&mut d).ok().flatten();
                (xmp.unwrap_or_default(), exif.unwrap_or_default())
            });
        if let Some((xmp, exif)) = read
            && std::fs::read(&written).is_ok_and(|b| b.ends_with(&[0xFF, 0xD9]))
        {
            state.borrow_mut().work.exporting = None;
            app.set_export_running(false);
            return (String::from_utf8(xmp).unwrap(), exif);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The keywords of an export's packet, in its `dc:subject` bag.
fn subject_of(packet: &str) -> Vec<String> {
    let Some((_, rest)) = packet.split_once("<dc:subject>") else {
        return Vec::new();
    };
    let subject = rest.split_once("</dc:subject>").unwrap().0;
    subject
        .split("<rdf:li>")
        .skip(1)
        .map(|li| li.split_once("</rdf:li>").unwrap().0.to_string())
        .collect()
}

/// `words` as `XPKeywords` writes them: UTF-16, `;` between, a NUL.
fn xp_keywords(words: &str) -> Vec<u8> {
    format!("{words}\0")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// A frame the window does not list (a queued entry's, from another
/// folder), with no `.gcd` and an XMP another program wrote beside it:
/// its export carries the XMP's keywords as `dc:subject` and
/// `XPKeywords`, and its title and stars, as an open of it shows them.
#[test]
fn an_unlisted_frame_exports_with_the_words_of_the_xmp_beside_it() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-their-xmp");
    let listed = dir.join("shoot").join("listed.png");
    picture(&listed);
    let source = dir.join("elsewhere").join("frame.png");
    picture(&source);
    their_xmp(&source);
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (state, _worker) = crate::testing::state_for(&app, vec![listed]);
    state.borrow_mut().window.write_sidecars = true;
    assert!(state.borrow().file_by_path(&source).is_none(), "not listed");

    let (packet, exif) = exported_unlisted(&state, &app, &source, &out, "frame");
    assert_eq!(subject_of(&packet), ["sea", "rocks"], "{packet}");
    let xp = xp_keywords("sea;rocks");
    assert!(exif.windows(xp.len()).any(|w| w == xp), "XPKeywords");
    assert!(packet.contains("Dusk"), "the title: {packet}");
    assert!(
        packet.contains("xmp:Rating=\"4\"") || packet.contains("<xmp:Rating>4</xmp:Rating>"),
        "the stars: {packet}"
    );
    // Read, never written: no `.gcd` left beside it.
    assert!(greycard_edit::Sidecar::find(&source).is_none());
    crate::testing::remove_scratch(state, &dir);
}

/// A position a geotagger put in the XMP beside a frame is in its
/// export's EXIF, read on the worker and never on the window's thread
/// (this test's); with sidecars off it is read nowhere.
#[test]
fn a_geotagged_frames_position_is_read_on_the_worker_not_the_window() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-geotagged");
    let listed = dir.join("shoot").join("listed.png");
    picture(&listed);
    let source = dir.join("elsewhere").join("frame.png");
    picture(&source);
    std::fs::write(
        source.with_extension("xmp"),
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/"
   exif:GPSLatitude="60,23.478N" exif:GPSLongitude="5,19,19.56E"/>
 </rdf:RDF></x:xmpmeta>"#,
    )
    .unwrap();
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (state, _worker) = crate::testing::state_for(&app, vec![listed]);
    state.borrow_mut().window.write_sidecars = true;
    let reads = |source: &Path| {
        greycard_edit_io::xmp::POSITION_READS
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == source)
            .map(|(_, t)| *t)
            .collect::<Vec<_>>()
    };
    let gps_of = |stem: &str| {
        greycard_core::picture::decode_picture_path(&out.join(format!("{stem}.jpg")))
            .unwrap()
            .metadata
            .exif
            .gps
    };

    exported_unlisted(&state, &app, &source, &out, "on");
    let gps = gps_of("on").expect("the XMP's position");
    assert_eq!(gps.gps_latitude_ref.as_deref(), Some("N"));
    assert_eq!(gps.gps_latitude.map(|d| d[0].n), Some(60));
    let read = reads(&source);
    assert!(!read.is_empty(), "read on the worker");
    let window = std::thread::current().id();
    assert!(
        read.iter().all(|t| *t != window),
        "never on the window's thread"
    );

    state.borrow_mut().window.write_sidecars = false;
    exported_unlisted(&state, &app, &source, &out, "off");
    assert_eq!(gps_of("off"), None, "sidecars off");
    assert_eq!(reads(&source).len(), read.len(), "and not read at all");
    crate::testing::remove_scratch(state, &dir);
}

/// A `.gcd` that already holds keywords, beside an XMP another program
/// wrote and the `.gcd` never took: the export of the frame the window
/// does not list carries what an open of it shows, the XMP's word taken
/// over the `.gcd`'s by the open's own rule; and with sidecars off,
/// as the window reads nothing beside a frame then, neither.
#[test]
fn an_unlisted_frame_exports_the_words_an_open_of_it_shows() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-gcd-and-xmp");
    let listed = dir.join("shoot").join("listed.png");
    picture(&listed);
    let source = dir.join("elsewhere").join("frame.png");
    picture(&source);
    let mut ours = greycard_edit::Sidecar {
        line: greycard_edit::Line::of(greycard_edit::Edit::for_picture(), 0).unwrap(),
        ..greycard_edit::Sidecar::default()
    };
    ours.meta.set_keywords(vec!["harbor".into()]);
    ours.meta
        .set_text(greycard_edit::meta::Text::Caption, "From the quay");
    ours.save_unchecked(&source, greycard_edit::Placement::Beside)
        .unwrap();
    their_xmp(&source);
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (state, _worker) = crate::testing::state_for(&app, vec![listed]);
    state.borrow_mut().window.write_sidecars = true;

    // What the window's open of the frame shows.
    let (opened, _) = greycard_edit_io::on_disk::load_sidecar_said(
        &source,
        Some(greycard_edit::Placement::Beside),
        &Default::default(),
        greycard_edit_io::on_disk::frame_shape,
        greycard_edit_io::on_disk::Lift::Read,
    );
    assert_eq!(opened.meta.keywords, ["sea", "rocks"], "the open's rule");
    assert_eq!(
        opened.meta.caption, "From the quay",
        "the .gcd's caption kept"
    );

    let (packet, exif) = exported_unlisted(&state, &app, &source, &out, "on");
    assert_eq!(subject_of(&packet), opened.meta.keywords, "{packet}");
    let xp = xp_keywords(&opened.meta.keywords.join(";"));
    assert!(exif.windows(xp.len()).any(|w| w == xp), "XPKeywords");
    assert!(packet.contains("From the quay"), "the caption: {packet}");

    state.borrow_mut().window.write_sidecars = false;
    let (packet, _) = exported_unlisted(&state, &app, &source, &out, "off");
    assert!(subject_of(&packet).is_empty(), "sidecars off: {packet}");
    assert!(!packet.contains("From the quay"), "{packet}");
    crate::testing::remove_scratch(state, &dir);
}

/// The read of a frame the window has not read, for its export, on the
/// window's thread: the XMP's keywords, and the raw itself never opened
/// for its camera's stars, nor for the orientation a turn the XMP asks
/// for is measured against (so the frame's shape is never asked either);
/// the open of the same raw reads its head, so the count would see one.
#[test]
fn an_unlisted_frames_read_for_its_words_never_opens_the_raw() {
    use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-words-no-raw-read");
    let listed = dir.join("shoot").join("listed.png");
    picture(&listed);
    let raw = dir.join("elsewhere").join("IMG_0001.dng");
    std::fs::create_dir_all(raw.parent().unwrap()).unwrap();
    let packet = greycard_library::fixture::camera_packet("3");
    let rated = greycard_library::fixture::Rated {
        packet: Some(&packet),
        tag: None,
    };
    greycard_library::fixture::write_rated_dng(&raw, (320, 240), &rated);
    std::fs::write(
        raw.with_extension("xmp"),
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:tiff="http://ns.adobe.com/tiff/1.0/"
    tiff:Orientation="6">
   <dc:subject><rdf:Bag><rdf:li>sea</rdf:li><rdf:li>rocks</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
"#,
    )
    .unwrap();
    let (state, _worker) = crate::testing::state_for(&app, vec![listed]);
    state.borrow_mut().window.write_sidecars = true;

    watch_reads_under(&dir, Duration::ZERO);
    let read = frame_sidecar(&state.borrow(), &raw).into_owned();
    let before = reads_of(&raw);
    let (opened, _) = greycard_edit_io::on_disk::read_sidecar_fresh(
        &raw,
        &Default::default(),
        greycard_edit_io::on_disk::frame_shape,
        greycard_edit_io::on_disk::Lift::Left,
    );
    let after = reads_of(&raw);
    unwatch_reads_under(&dir);

    assert_eq!(read.meta.keywords, ["sea", "rocks"]);
    assert_eq!(before, 0, "the raw's head never read");
    assert_eq!(read.meta.rating, 0, "no camera's stars");
    assert_eq!((read.turn, read.turn_owed), (0, None), "no turn measured");
    assert!(after > 0, "the open reads it, so the count sees one");
    assert_eq!(opened.meta.rating, 3, "the open's stars");
    assert!(
        greycard_edit::Sidecar::find(&raw).is_none(),
        "nothing written"
    );
    crate::testing::remove_scratch(state, &dir);
}

/// A frame the window has not read under a root that is offline: its
/// read for the export reads nothing beside it, as the window reads no
/// sidecar there, so the export carries no words; the same frame back
/// online carries the XMP's.
#[test]
fn an_unlisted_frame_under_an_offline_root_is_read_for_nothing() {
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-words-offline");
    let listed = dir.join("shoot").join("listed.png");
    picture(&listed);
    let root = dir.join("share");
    let source = root.join("frame.png");
    picture(&source);
    their_xmp(&source);
    let (state, _worker) = crate::testing::state_for(&app, vec![listed]);
    state.borrow_mut().window.write_sidecars = true;

    state
        .borrow_mut()
        .views
        .library
        .offline
        .insert(root.clone());
    let away = frame_sidecar(&state.borrow(), &source).into_owned();
    assert!(away.meta.keywords.is_empty(), "nothing read");
    assert!(away.meta.title.is_empty());
    assert_eq!(away.meta.rating, 0);

    state.borrow_mut().views.library.offline.clear();
    let back = frame_sidecar(&state.borrow(), &source).into_owned();
    assert_eq!(back.meta.keywords, ["sea", "rocks"]);
    crate::testing::remove_scratch(state, &dir);
}

/// An export of a frame whose save is still being written (a share slow
/// to answer) takes the window's copy of its sidecar, never the file
/// the write has yet to replace.
#[test]
fn an_export_of_a_frame_whose_save_is_out_reads_the_window_s_copy() {
    use crate::panel::saves::tests::{HOLD, slow_at};
    let dir = std::env::temp_dir().join(format!("greycard-export-out-{}", std::process::id()));
    crate::testing::remove_dir_retry(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let raw = dir.join("IMG_0000.CR3");
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, vec![raw.clone()]);
    let mut st = state.borrow_mut();
    st.window.write_sidecars = true;
    st.window.placement = greycard_edit::Placement::Beside;
    st.sidecars[0].meta.rating = 2;
    crate::sidecars::write_file(&mut st, 0);
    let gate = slow_at(&raw);
    HOLD.set(true);
    st.sidecars[0].meta.rating = 5;
    crate::sidecars::write_file(&mut st, 0);
    gate.wait_entered(1);
    let on_disk = || {
        greycard_edit::Sidecar::load_as_file(&raw)
            .unwrap()
            .unwrap()
            .meta
            .rating
    };
    assert_eq!(on_disk(), 2, "still being written");
    assert_eq!(frame_sidecar(&st, &raw).meta.rating, 5);
    gate.release();
    HOLD.set(false);
    assert!(crate::panel::saves::finish(&mut st, None));
    assert_eq!(on_disk(), 5);
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// A JPEG the window lists and has not read, with Lightroom's words in
/// its packet and nothing beside it, standing in from its index row:
/// its export carries the packet's keywords, title, and caption, as an
/// open of it shows them, from the row, the file's head never read on
/// the window's thread.
#[test]
fn an_unread_frame_exports_the_words_inside_its_file() {
    use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
    let app = crate::testing::window(1);
    let dir = crate::testing::scratch_dir("export-words-inside");
    let shoot = dir.join("shoot");
    let source = shoot.join("frame.jpg");
    let packet = greycard_library::fixture::words_packet(
        "Dusk",
        "From the quay",
        &["sea", "rocks"],
        4,
        "Green",
    );
    greycard_library::fixture::write_jpeg_with_packet(&source, Some(&packet));
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let mut lib = greycard_library::Library::open_in_memory().unwrap();
    lib.index_folder(&shoot, &mut |_| {}).unwrap();
    let row = lib
        .rows_of_with(std::slice::from_ref(&source), &mut |p| p.to_path_buf())
        .unwrap()[0]
        .clone()
        .unwrap();
    let (state, _worker) = crate::testing::state_for(&app, vec![source.clone()]);
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        let held = crate::rows::from_row(&source, &row, true, &Default::default());
        st.sidecars[0] = held.sidecar;
        st.from_row[0] = held.from_row;
    }
    assert!(!state.borrow().from_row[0].read, "standing in");

    watch_reads_under(&shoot, Duration::ZERO);
    let read = frame_sidecar(&state.borrow(), &source).into_owned();
    let reads = reads_of(&source);
    unwatch_reads_under(&shoot);
    assert_eq!(reads, 0, "the file's head never read here");
    assert_eq!(read.meta.keywords, ["sea", "rocks"]);
    assert_eq!(read.meta.caption, "From the quay");

    let (packet, exif) = exported_unlisted(&state, &app, &source, &out, "frame");
    assert_eq!(subject_of(&packet), ["sea", "rocks"], "{packet}");
    let xp = xp_keywords("sea;rocks");
    assert!(exif.windows(xp.len()).any(|w| w == xp), "XPKeywords");
    assert!(packet.contains("Dusk"), "the title: {packet}");
    assert!(packet.contains("From the quay"), "the caption: {packet}");
    assert!(
        greycard_edit::Sidecar::find(&source).is_none(),
        "nothing written"
    );
    crate::testing::remove_scratch(state, &dir);
}

/// An export is a job on the jobs list: its row moves a frame at a
/// time with the card's words, and its Stop is the export's own Stop.
/// A frame the Stop passed over leaves the bar where it was, and the
/// stopped job goes from the list by itself.
#[test]
fn an_export_is_a_job_whose_stop_is_the_exports() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let (set, dir) = export_three(&app, &state, "export-job");
    let row = || app.get_jobs().row_data(0).expect("a row");
    assert_eq!(app.get_jobs().row_count(), 1);
    assert!(
        row().name.starts_with("Export 3 frames to "),
        "{}",
        row().name
    );
    assert_eq!(app.get_jobs_label(), "Exporting");
    assert_eq!(row().progress, 0.0);
    assert!(row().can_stop);
    frame_started(&app, &set, 0);
    frame_back(&app, &state, &set, 0, written(0));
    frame_started(&app, &set, 1);
    assert_eq!(row().line, "Exporting 2 of 3: IMG_0001.CR3");
    assert!((row().progress - 1.0 / 3.0).abs() < 1e-6);
    app.invoke_job_stopped(row().id);
    assert!(set.is_canceled(), "the export's own Stop");
    assert!(app.get_export_stopping());
    assert_eq!(row().phase, "stopping");
    assert!(!row().can_stop, "no second press");
    frame_back(&app, &state, &set, 1, written(1));
    frame_back(&app, &state, &set, 2, queue::Done::Canceled);
    assert!((row().progress - 2.0 / 3.0).abs() < 1e-6, "the bar stays");
    let tally = queue::Tally {
        exported: 2,
        canceled: 1,
        ..queue::Tally::default()
    };
    deliver(
        &app,
        Outcome::SetDone {
            set: set.clone(),
            tally,
        },
    );
    assert_eq!(row().phase, "stopped");
    assert!(
        row().line.starts_with("Export stopped: 2 of 3"),
        "{}",
        row().line
    );
    assert!(!app.get_jobs_failed(), "a stop is no failure");
    crate::testing::remove_dir_retry(&dir);
}

/// A frame that failed makes the export's job a failure: red, with no
/// Stop, staying on the list until its × dismisses it.
#[test]
fn a_failed_frame_makes_the_export_job_fail_until_dismissed() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let (set, dir) = export_three(&app, &state, "export-job-failed");
    for i in 0..3 {
        frame_started(&app, &set, i);
        let done = if i == 1 {
            queue::Done::Failed {
                message: "disk full".into(),
            }
        } else {
            written(i)
        };
        frame_back(&app, &state, &set, i, done);
    }
    let tally = queue::Tally {
        exported: 2,
        failed: vec![("IMG_0001.CR3".into(), "disk full".into())],
        ..queue::Tally::default()
    };
    deliver(
        &app,
        Outcome::SetDone {
            set: set.clone(),
            tally,
        },
    );
    let row = app.get_jobs().row_data(0).expect("a row");
    assert_eq!(row.phase, "failed");
    assert!(row.can_dismiss && !row.can_stop);
    assert!(app.get_jobs_failed());
    assert_eq!(app.get_jobs_label(), "1 failed");
    i_slint_backend_testing::mock_elapsed_time(crate::jobs::LINGER * 2);
    state.borrow_mut().work.jobs.show(&app);
    assert_eq!(app.get_jobs().row_count(), 1, "it stays");
    app.invoke_job_dismissed(row.id);
    assert_eq!(app.get_jobs().row_count(), 0);
    assert!(!app.get_jobs_any());
    crate::testing::remove_dir_retry(&dir);
}

/// The set done, frame by frame as `each` came back, with their tally.
/// Counted here and not in the set, which the state's own worker is
/// failing meanwhile: the frames have no files.
fn set_through(app: &App, state: &Rc<Shared>, set: &Arc<queue::Set>, each: Vec<queue::Done>) {
    let counted = queue::Set::new(3, None, set.settings.clone(), set.on_exists);
    for (i, done) in each.into_iter().enumerate() {
        if !matches!(done, queue::Done::Canceled) {
            frame_started(app, set, i);
        }
        counted.record(&format!("IMG_000{i}.CR3"), &done);
        frame_back(app, state, set, i, done);
    }
    let tally = counted.tally();
    let set = set.clone();
    deliver(app, Outcome::SetDone { set, tally });
}

fn failed_for(why: &str) -> queue::Done {
    queue::Done::Failed {
        message: why.into(),
    }
}

/// Every frame an export could not write is on its row of the open jobs
/// list with its reason, after the next export has ended and until its
/// own × takes it off.
#[test]
fn the_jobs_list_keeps_which_frames_failed_and_why() {
    use crate::testing::{all_by_id, bounds_of, settle};
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let shown = || -> Vec<String> {
        settle(&app);
        all_by_id(&app, "JobLine::failures-text")
            .iter()
            .map(|t| t.accessible_label().unwrap().to_string())
            .collect()
    };

    // One among many: its reason under a line that only counts.
    let (set, one_dir) = export_three(&app, &state, "export-failures-one");
    let went = vec![written(0), failed_for("disk full"), written(2)];
    set_through(&app, &state, &set, went);
    app.set_jobs_shown(true);
    let one = "IMG_0001.CR3: disk full";
    assert_eq!(shown(), [one]);
    let line = app.get_jobs().row_data(0).unwrap().line;
    assert!(line.ends_with(", 1 failed"), "{line}");

    // All of them, in a second export: both rows are there to read.
    let (set, all_dir) = export_three(&app, &state, "export-failures-all");
    let went = vec![
        failed_for("not a raw"),
        failed_for("disk full"),
        failed_for("two\nlines"),
    ];
    set_through(&app, &state, &set, went);
    let all = "IMG_0000.CR3: not a raw\nIMG_0001.CR3: disk full\nIMG_0002.CR3: two lines";
    assert_eq!(shown(), [one, all]);
    let line = app.get_jobs().row_data(1).unwrap().line;
    assert!(line.ends_with(", 3 failed"), "no log to see: {line}");
    let (words, row) = (
        bounds_of(&all_by_id(&app, "JobLine::failures-text")[1]),
        bounds_of(&all_by_id(&app, "TopBar::job-line")[1]),
    );
    assert!(words.0.y + words.1.height < row.0.y + row.1.height);
    let dismiss = bounds_of(&all_by_id(&app, "JobLine::dismiss-button")[1]);
    assert_eq!(dismiss.0.y, row.0.y, "the × by the name");

    // A third that goes whole leaves them, and goes by itself.
    let (set, good_dir) = export_three(&app, &state, "export-failures-none");
    set_through(&app, &state, &set, (0..3).map(written).collect());
    i_slint_backend_testing::mock_elapsed_time(crate::jobs::LINGER * 2);
    assert_eq!(shown(), [one, all]);

    let first = app.get_jobs().row_data(0).unwrap().id;
    app.invoke_job_dismissed(first);
    assert_eq!(shown(), [all]);
    for dir in [one_dir, all_dir, good_dir] {
        crate::testing::remove_dir_retry(&dir);
    }
}

/// The frames a Stop passed over are no failures: the row goes by
/// itself. One that had failed before the Stop keeps the row, naming
/// that frame alone.
#[test]
fn a_stopped_export_keeps_only_what_failed_before_the_stop() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    for (first, phase, failures) in [
        (written(0), "stopped", ""),
        (failed_for("disk full"), "failed", "IMG_0000.CR3: disk full"),
    ] {
        let (set, dir) = export_three(&app, &state, "export-failures-stop");
        app.invoke_export_stop();
        let went = vec![first, queue::Done::Canceled, queue::Done::Canceled];
        set_through(&app, &state, &set, went);
        let rows = app.get_jobs();
        let row = rows.row_data(rows.row_count() - 1).unwrap();
        assert_eq!(
            (row.phase.as_str(), row.failures.as_str()),
            (phase, failures)
        );
        assert!(row.line.starts_with("Export stopped: "), "{}", row.line);
        crate::testing::remove_dir_retry(&dir);
    }
}

/// Another kind of work's row reaches its own Stop: an import's, camera
/// match's and an archive copy's; work that runs to its end (a catalog's
/// write) has none, and its row stops nothing.
#[test]
fn a_rows_stop_is_its_works_own_and_a_catalog_has_none() {
    use crate::jobs::Kind;
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let stops = Rc::new(std::cell::RefCell::new(Vec::new()));
    for (what, kind) in [
        ("import", Kind::Import),
        ("match", Kind::Match),
        ("archive", Kind::Archive),
    ] {
        let stops = stops.clone();
        let heard = move || stops.borrow_mut().push(what);
        match kind {
            Kind::Import => app.on_import_stop(heard),
            Kind::Match => app.on_match_cancel(heard),
            _ => app.on_archive_cancel(heard),
        }
    }
    let ids: Vec<i32> = {
        let mut st = state.borrow_mut();
        let ids = [Kind::Import, Kind::Match, Kind::Archive]
            .into_iter()
            .map(|k| st.work.jobs.start_work("work".into(), 10, k, true))
            .collect();
        st.work.jobs.show(&app);
        ids
    };
    for id in &ids {
        app.invoke_job_stopped(*id);
    }
    assert_eq!(*stops.borrow(), ["import", "match", "archive"]);
    let catalog = {
        let mut st = state.borrow_mut();
        let id = st
            .work
            .jobs
            .start_work("Catalog".into(), 1000, Kind::Lightroom, false);
        st.work.jobs.show(&app);
        id
    };
    let row = app.get_jobs().row_data(3).expect("the catalog's row");
    assert!(!row.can_stop);
    app.invoke_job_stopped(catalog);
    assert_eq!(stops.borrow().len(), 3, "nothing to stop");
}

/// How many of the card's button that shows what was written are built.
fn reveal_buttons(app: &App) -> usize {
    crate::testing::count_id(app, "JobCard::reveal-button")
}

/// The set over, `exported` of its three frames written and the rest
/// failed.
fn set_over(app: &App, set: &Arc<queue::Set>, exported: usize) {
    let failed = (exported..3)
        .map(|i| (format!("IMG_000{i}.CR3"), "the disk is full".into()))
        .collect();
    let tally = queue::Tally {
        exported,
        failed,
        ..queue::Tally::default()
    };
    deliver(
        app,
        Outcome::SetDone {
            set: set.clone(),
            tally,
        },
    );
}

fn written_to(path: PathBuf) -> queue::Done {
    let mut done = written(0);
    if let queue::Done::Exported { path: to, .. } = &mut done {
        *to = path;
    }
    done
}

fn disk_full() -> queue::Done {
    queue::Done::Failed {
        message: "the disk is full".into(),
    }
}

/// The card's folder button is there once the export is over and
/// wrote something, not while it runs and not where every frame
/// failed; pressed, it asks the file manager for the lone file, or for
/// the folder of several. Nothing opens unasked.
#[test]
fn the_card_reveals_what_was_written_and_offers_nothing_where_nothing_was() {
    use crate::panel::export_reveal::{Target, tests as reveal};
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let asked = reveal::asked(&state);
    let press = || click_on(&app, &card_part(&app, "JobCard::reveal-button"));

    // Two of three written.
    let (set, dir) = export_three(&app, &state, "reveal-card");
    for i in 0..2 {
        frame_back(
            &app,
            &state,
            &set,
            i,
            written_to(dir.join(format!("{i}.jpg"))),
        );
        assert_eq!(card_action(&app), crate::tr!("Stop"));
        assert_eq!(reveal_buttons(&app), 0, "not while it runs");
    }
    frame_back(&app, &state, &set, 2, disk_full());
    set_over(&app, &set, 2);
    assert_eq!(reveal_buttons(&app), 1);
    press();
    assert_eq!(reveal::next(&asked), Target::Folder(dir.to_path_buf()));
    // The words and both buttons keep to the card, and apart.
    let (card, size) = crate::testing::bounds_of(&export_card(&app));
    let edges = ["line-text", "reveal-button", "action-button"].map(|id| {
        let (at, size) = crate::testing::bounds_of(&card_part(&app, &format!("JobCard::{id}")));
        (at.x, at.x + size.width)
    });
    assert!(edges[0].1 <= edges[1].0 && edges[1].1 <= edges[2].0);
    assert!(edges[2].1 <= card.x + size.width);

    // Every frame failed: no button, though the last export had one.
    let (set, _dir) = export_three(&app, &state, "reveal-card-failed");
    assert_eq!(reveal_buttons(&app), 0);
    for i in 0..3 {
        frame_back(&app, &state, &set, i, disk_full());
    }
    set_over(&app, &set, 0);
    assert_eq!(crate::testing::count_id(&app, "App::export-card"), 1);
    assert_eq!(reveal_buttons(&app), 0);

    // One written: the file itself. The press is the only word, so
    // neither end before it asked for anything.
    let (set, dir) = export_three(&app, &state, "reveal-card-one");
    let file = dir.join("one.jpg");
    std::fs::write(&file, b"").unwrap();
    frame_back(&app, &state, &set, 0, written_to(file.clone()));
    set_over(&app, &set, 1);
    press();
    assert_eq!(reveal::next(&asked), Target::File(file));
    assert!(asked.try_recv().is_err());
}

/// The Export menu's switch shows what was written with no press, but
/// not after a Stop, and not where every frame failed. It leaves the
/// sheet, and so a preset, as it was.
#[test]
fn the_switch_reveals_an_export_that_ran_to_its_end() {
    use crate::panel::export_reveal::{Target, tests as reveal};
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let asked = reveal::asked(&state);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1400.0));
    let sheet = read_sheet(&app);
    app.set_export_open(true);
    // On its label: the row is wider than the switch.
    let (at, size) = crate::testing::bounds_of(&one(&app, "ExportSheet::reveal-toggle"));
    crate::testing::click(&app, at.x + 4.0, at.y + size.height / 2.0);
    assert!(app.get_export_reveal_done());
    assert_eq!(read_sheet(&app), sheet);
    app.set_export_open(false);

    // Stopped with a frame written: the button alone.
    let (set, dir) = export_three(&app, &state, "reveal-switch-stop");
    frame_back(&app, &state, &set, 0, written_to(dir.join("0.jpg")));
    app.invoke_export_stop();
    set_over(&app, &set, 1);
    assert!(app.get_export_reveals());
    // Every frame failed.
    let (set, _dir) = export_three(&app, &state, "reveal-switch-failed");
    frame_back(&app, &state, &set, 0, disk_full());
    set_over(&app, &set, 0);
    // Run to its end: the first the file manager hears.
    let (set, dir) = export_three(&app, &state, "reveal-switch-done");
    for i in 0..3 {
        let to = dir.join(format!("{i}.jpg"));
        frame_back(&app, &state, &set, i, written_to(to));
    }
    set_over(&app, &set, 3);
    assert_eq!(reveal::next(&asked), Target::Folder(dir.to_path_buf()));
    // The next export shows its own folder, not the last one's.
    let (set, dir) = export_three(&app, &state, "reveal-switch-next");
    for i in 0..3 {
        let to = dir.join(format!("{i}.jpg"));
        frame_back(&app, &state, &set, i, written_to(to));
    }
    set_over(&app, &set, 3);
    assert_eq!(reveal::next(&asked), Target::Folder(dir.to_path_buf()));
    assert!(asked.try_recv().is_err());
}

/// A plain success's card goes by itself, but not from under the
/// pointer, on its words or on a button; off it, the wait starts again.
#[test]
fn the_card_does_not_go_from_under_the_pointer() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let up = || crate::testing::count_id(&app, "App::export-card") == 1;
    let point = |x: f32, y: f32| {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x, y),
            });
        slint::platform::update_timers_and_animations();
    };
    let after = |ms| {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    };
    let done = |name: &str| {
        let (set, dir) = export_three(&app, &state, name);
        for i in 0..3 {
            let to = dir.join(format!("{i}.jpg"));
            frame_back(&app, &state, &set, i, written_to(to));
        }
        set_over(&app, &set, 3);
        assert!(!app.get_export_ended_held());
        assert!(up());
        slint::platform::update_timers_and_animations();
        dir
    };

    // No pointer near it.
    let _dir = done("card-goes");
    after(4900);
    assert!(up());
    after(200);
    assert!(!up(), "gone by itself");

    // On each part of it in turn, long past its time.
    let _dir = done("card-stays");
    after(4000);
    for id in ["line-text", "reveal-button", "action-button"] {
        let (at, size) = crate::testing::bounds_of(&card_part(&app, &format!("JobCard::{id}")));
        point(at.x + size.width / 2.0, at.y + size.height / 2.0);
        after(20_000);
        assert!(up(), "under the pointer on {id}");
    }
    point(1.0, 1.0);
    after(4900);
    assert!(up(), "the wait from the start");
    after(200);
    assert!(!up(), "gone once the pointer is off it");
}
