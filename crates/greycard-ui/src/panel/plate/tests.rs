use std::path::PathBuf;
use std::time::Duration;

use greycard_edit::preset::Section;
use greycard_edit::{Edit, Preset, WhiteBalance};

use crate::App;
use crate::testing::{folder, land_develop, state_for, window};
use crate::worker::{FillReport, LearnedReport, Outcome};

/// What the develop went without, said after each landing: the line
/// the plate stands on.
const STANDING: &str = "no denoise: no version for it";

/// The timers `ms` on.
fn after(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
    slint::platform::update_timers_and_animations();
}

/// Past the time a finished word's toast stays up.
fn past_the_fade() {
    after(crate::toast::UP.as_millis() as u64 + 100);
}

/// The toasts up, the oldest first.
fn toasts(state: &crate::Shared) -> Vec<String> {
    state.borrow().window.toasts.texts()
}

/// A develop landing that went without something: the standing line.
fn land(app: &App, state: &crate::Shared) -> String {
    land_develop(
        app,
        state,
        LearnedReport::Unavailable("no version for it"),
        FillReport::default(),
    )
}

/// A preset of the white balance alone.
fn muted_slide() -> Preset {
    let edit = Edit {
        white_balance: WhiteBalance::Custom {
            temperature: 3200.0,
            tint: 0.0,
        },
        ..Edit::default()
    };
    Preset::from_edit("Muted Slide", &edit, &[Section::WhiteBalance])
}

/// The open frame, developed with the standing line up.
fn standing() -> (
    App,
    std::rc::Rc<crate::Shared>,
    std::rc::Rc<crate::worker::Worker>,
) {
    let app = window(1);
    let (state, worker) = state_for(&app, folder(1));
    app.invoke_select(0);
    state.borrow_mut().views.picked = vec![0];
    assert_eq!(land(&app, &state), STANDING);
    (app, state, worker)
}

/// A develop's failure, as the worker reports one.
fn fail(app: &App, state: &crate::Shared) {
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(
        app,
        Outcome::Failed {
            generation,
            message: "gone".into(),
        },
    );
}

/// A preset's "applied", said by the develop it asked for, is a toast
/// that goes down on its own. The status line shows what the develop
/// went without, as it would have with no preset's word.
#[test]
fn a_presets_applied_word_is_a_toast_over_the_standing_line() {
    let (app, state, worker) = standing();
    crate::panel::sync::apply_preset(
        &mut state.borrow_mut(),
        &app,
        &worker,
        &muted_slide(),
        &[],
        |_, _| None,
    );
    assert_eq!(app.get_status(), "developing...");
    assert_eq!(land(&app, &state), STANDING);
    assert_eq!(toasts(&state), ["Muted Slide applied"]);
    after(600);
    assert_eq!(toasts(&state), ["Muted Slide applied"], "up for a moment");
    past_the_fade();
    assert!(toasts(&state).is_empty());
    assert_eq!(app.get_status(), STANDING);
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// A chooser's cancel ("export canceled", the overwrite question's
/// No) is a toast that goes down by itself. The status line says
/// nothing, since no develop stands under it.
#[test]
fn a_canceled_choosers_word_is_a_toast() {
    let dir = crate::testing::scratch_dir("plate-canceled");
    std::fs::create_dir_all(dir.join("export")).unwrap();
    let files: Vec<PathBuf> = (0..2)
        .map(|i| {
            let f = dir.join(format!("IMG_{i:04}.CR3"));
            std::fs::write(&f, b"").unwrap();
            f
        })
        .collect();
    std::fs::write(dir.join("export").join("IMG_0000.jpg"), b"").unwrap();
    let app = window(2);
    let (state, _worker) = state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.views.picked = vec![0, 1];
    }
    app.set_export_subfolder("export".into());
    app.set_export_on_exists("Overwrite".into());
    app.invoke_export();
    assert!(app.get_overwrite_open());
    app.invoke_overwrite_answered(0);
    assert_eq!(toasts(&state), ["export canceled"]);
    assert_eq!(app.get_status(), "");
    past_the_fade();
    assert!(toasts(&state).is_empty());
    assert_eq!(app.get_status(), "");
    crate::STATE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_dir_retry(&dir);
}

/// Progress, a warning, and a failure stay on the status line past
/// a toast's time. A finished word leaves the warning up.
#[test]
fn progress_a_warning_and_a_failure_stay_up() {
    let (app, state, worker) = standing();
    past_the_fade();
    assert_eq!(app.get_status(), STANDING, "the warning stays");
    crate::panel::sync::copy_settings(&mut state.borrow_mut(), &app);
    assert_eq!(toasts(&state), ["copied the settings of IMG_0000.CR3"]);
    assert_eq!(app.get_status(), STANDING, "the warning stays under it");
    past_the_fade();
    assert!(toasts(&state).is_empty());
    assert_eq!(app.get_status(), STANDING);
    fail(&app, &state);
    assert_eq!(app.get_status(), "failed: gone");
    past_the_fade();
    assert_eq!(app.get_status(), "failed: gone", "the failure stays");
    crate::panel::sync::apply_preset(
        &mut state.borrow_mut(),
        &app,
        &worker,
        &muted_slide(),
        &[],
        |_, _| None,
    );
    assert_eq!(app.get_status(), "developing...");
    past_the_fade();
    assert_eq!(app.get_status(), "developing...", "progress stays");
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// A failure put up while a word's toast is up is not cleared when
/// the toast goes down. A word after it takes the failure off the
/// status line.
#[test]
fn a_failure_after_a_word_outlives_the_words_toast() {
    let (app, state, _worker) = standing();
    crate::panel::sync::copy_settings(&mut state.borrow_mut(), &app);
    after(600);
    // A develop asked meanwhile, as a slider moved asks for one, and
    // its failure.
    state.borrow_mut().develop.generation += 1;
    fail(&app, &state);
    assert_eq!(app.get_status(), "failed: gone", "replaced at once");
    past_the_fade();
    assert_eq!(app.get_status(), "failed: gone");
    crate::panel::sync::copy_settings(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_status(), "", "no older develop's line under it");
    past_the_fade();
    assert_eq!(app.get_status(), "", "never back to the failure");
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// A dropper's hint is not what the status line stands on: with the
/// tool put down, a word leaves nothing on the line, not the hint.
#[test]
fn a_word_never_brings_back_a_droppers_hint() {
    let (app, state, _worker) = standing();
    app.set_picking("Defringe".into());
    let hint = land(&app, &state);
    assert_eq!(
        hint,
        crate::panel::viewport::picking_hint(&state.borrow(), "Defringe")
    );
    app.set_picking("".into());
    crate::panel::deliver::drop_hint(&app, &mut state.borrow_mut());
    assert_eq!(app.get_status(), "");
    crate::panel::sync::copy_settings(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_status(), "");
    past_the_fade();
    assert_eq!(app.get_status(), "");
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// A fill's progress rewrites the line at the same develop: a word
/// after it never goes back to the landing's older line.
#[test]
fn a_word_after_a_fills_progress_does_not_bring_back_the_landings_line() {
    let (app, state, _worker) = standing();
    let generation = state.borrow().develop.generation;
    for made in 0..2 {
        crate::panel::deliver::deliver(
            &app,
            Outcome::Filling {
                generation,
                name: "Fill 1".into(),
                made,
                of: 3,
                lesser: false,
            },
        );
    }
    assert_eq!(
        app.get_status(),
        "developing... the fill model is at work on Fill 1, 2 of 3"
    );
    crate::panel::sync::copy_settings(&mut state.borrow_mut(), &app);
    assert_eq!(app.get_status(), "");
    past_the_fade();
    assert_eq!(app.get_status(), "");
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// Over the grid the develop's line is not the editor's: a word said
/// there is a toast as anywhere, over a status line that says nothing.
#[test]
fn a_word_over_the_grid_is_a_toast_over_nothing() {
    let (app, state, _worker) = standing();
    app.set_grid_open(true);
    crate::panel::sync::copy_settings(&mut state.borrow_mut(), &app);
    assert_eq!(toasts(&state), ["copied the settings of IMG_0000.CR3"]);
    assert_eq!(app.get_status(), "");
    past_the_fade();
    assert!(toasts(&state).is_empty());
    assert_eq!(app.get_status(), "");
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// A first round that lands the words a toast still says (a preset
/// applied, undone, and applied again) starts their time over: the
/// earlier toast's timer does not take them down.
#[test]
fn a_first_rounds_word_outlives_an_identical_earlier_toast() {
    let (app, state, _worker) = standing();
    let word = "Muted Slide applied";
    crate::panel::plate::say_done(&mut state.borrow_mut(), &app, word);
    after(3000);
    let generation = {
        let mut st = state.borrow_mut();
        st.develop.generation += 1;
        crate::panel::plate::stash(
            &mut st,
            crate::panel::plate::Said::Done("Muted Slide applied".into()),
        );
        st.develop.generation
    };
    crate::panel::deliver::deliver(
        &app,
        Outcome::Developed {
            generation,
            turn: 0,
            kind: crate::finish::Source::SCENE,
            image: crate::worker::Developed::Halves(std::sync::Arc::new(crate::worker::Halves {
                width: 60,
                height: 40,
                pixels: Vec::new(),
            })),
            guide: std::sync::Arc::new(crate::finish::Guide::NONE),
            planes: None,
            white: crate::worker::WhiteBase::IDENTITY,
            seconds: 0.1,
            sharpen: None,
            sources: Vec::new(),
            learned: LearnedReport::Unavailable("no version for it"),
            fills: FillReport::default(),
            settles: true,
        },
    );
    assert_eq!(app.get_status(), STANDING);
    assert_eq!(toasts(&state), [word]);
    after(1500);
    assert_eq!(toasts(&state), [word], "past the earlier toast's time");
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// Two finished words in a row: each toast has its own clock, and
/// the status line keeps what it stood on.
#[test]
fn two_words_in_a_row_each_go_down_by_their_own_clock() {
    let (app, state, _worker) = standing();
    crate::panel::sync::copy_settings(&mut state.borrow_mut(), &app);
    after(2500);
    crate::panel::plate::say_done(&mut state.borrow_mut(), &app, "export canceled");
    assert_eq!(
        toasts(&state),
        ["copied the settings of IMG_0000.CR3", "export canceled"]
    );
    after(2500);
    assert_eq!(
        toasts(&state),
        ["export canceled"],
        "past the first's time, not the second's"
    );
    past_the_fade();
    assert!(toasts(&state).is_empty());
    assert_eq!(app.get_status(), STANDING);
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// The open frame, developed with the standing line up, and a step
/// after it that needs no develop (the light alone is the finish's).
fn stepped() -> (
    App,
    std::rc::Rc<crate::Shared>,
    std::rc::Rc<crate::worker::Worker>,
) {
    let (app, state, worker) = standing();
    app.set_exposure(0.5);
    {
        let mut st = state.borrow_mut();
        let edit = crate::panel::edit::read_edit(&app, &st.develop.edit, st.develop.target);
        crate::panel::edit::save_edit(&mut st, edit);
    }
    (app, state, worker)
}

/// A finished word's toast goes down at an undo that needs no
/// develop. The standing line stays, and nothing developed meanwhile.
#[test]
fn an_undo_without_a_develop_takes_a_finished_word_down() {
    let (app, state, _worker) = stepped();
    let generation = state.borrow().develop.generation;
    let word = "pasted to 3 frames";
    crate::panel::plate::say_done(&mut state.borrow_mut(), &app, word);
    after(600);
    app.invoke_undo_edit();
    assert_eq!(app.get_exposure(), 0.0, "undone");
    assert_eq!(state.borrow().develop.generation, generation, "no develop");
    assert!(toasts(&state).is_empty(), "the word down at the undo");
    assert_eq!(app.get_status(), STANDING);
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// As at a redo.
#[test]
fn a_redo_without_a_develop_takes_a_finished_word_down() {
    let (app, state, _worker) = stepped();
    let generation = state.borrow().develop.generation;
    let word = "pasted to 3 frames";
    app.invoke_undo_edit();
    crate::panel::plate::say_done(&mut state.borrow_mut(), &app, word);
    after(600);
    app.invoke_redo_edit();
    assert_eq!(app.get_exposure(), 0.5, "redone");
    assert_eq!(state.borrow().develop.generation, generation, "no develop");
    assert!(toasts(&state).is_empty(), "the word down at the redo");
    assert_eq!(app.get_status(), STANDING);
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// A click on an earlier history row takes a finished word down as
/// an undo does.
#[test]
fn a_history_click_without_a_develop_takes_a_finished_word_down() {
    let (app, state, _worker) = stepped();
    let generation = state.borrow().develop.generation;
    crate::panel::plate::say_done(&mut state.borrow_mut(), &app, "pasted to 3 frames");
    let row = state.borrow().sidecars[0]
        .row_of_state(0)
        .expect("a row for the Original");
    app.invoke_history_clicked(row as i32);
    assert_eq!(app.get_exposure(), 0.0, "the earlier state");
    assert_eq!(state.borrow().develop.generation, generation, "no develop");
    assert!(toasts(&state).is_empty());
    assert_eq!(app.get_status(), STANDING);
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// Reset to Original takes a finished word down as an undo does.
#[test]
fn a_reset_without_a_develop_takes_a_finished_word_down() {
    let (app, state, _worker) = stepped();
    let generation = state.borrow().develop.generation;
    crate::panel::plate::say_done(&mut state.borrow_mut(), &app, "pasted to 3 frames");
    app.invoke_history_reset();
    assert_eq!(app.get_exposure(), 0.0, "reset");
    assert_eq!(state.borrow().develop.generation, generation, "no develop");
    assert!(toasts(&state).is_empty());
    assert_eq!(app.get_status(), STANDING);
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// A warning is not a finished word: an undo leaves it up.
#[test]
fn an_undo_leaves_a_warning_up() {
    let (app, state, _worker) = stepped();
    let warning = "pasted to 2 of 3 frames; 1 could not be written";
    crate::panel::plate::say(
        &mut state.borrow_mut(),
        &app,
        crate::panel::plate::Said::Stays(warning.into()),
    );
    app.invoke_undo_edit();
    assert_eq!(app.get_exposure(), 0.0, "undone");
    assert_eq!(app.get_status(), warning);
    past_the_fade();
    assert_eq!(app.get_status(), warning);
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

/// The toast taken down at an undo takes its timer with it: the same
/// words put up again to stay are not blanked when its time runs out.
#[test]
fn a_word_taken_down_at_an_undo_leaves_no_timer_behind() {
    let (app, state, _worker) = stepped();
    let word = "pasted to 3 frames";
    crate::panel::plate::say_done(&mut state.borrow_mut(), &app, word);
    after(1000);
    app.invoke_undo_edit();
    assert!(toasts(&state).is_empty());
    assert_eq!(app.get_status(), STANDING);
    crate::panel::plate::say(
        &mut state.borrow_mut(),
        &app,
        crate::panel::plate::Said::Stays(word.into()),
    );
    past_the_fade();
    assert_eq!(app.get_status(), word, "the newer line stays");
    crate::STATE.with(|s| *s.borrow_mut() = None);
}
