use super::*;
use crate::FilterState;
use crate::worker::Outcome;
use greycard_edit::{Exported, Sidecar};
use std::path::PathBuf;
use std::sync::Arc;

/// A frame exported as a set of one, as the window sends every
/// export: what lands is that frame's `Done::Exported`.
fn landed(source: &std::path::Path, edit: &Edit, path: PathBuf, preset: Option<String>) -> Outcome {
    let set = crate::queue::Set::new(
        1,
        None,
        crate::export::Settings::default(),
        crate::export::OnExists::Increment,
    )
    .with_preset(preset);
    Outcome::SetFrameDone {
        set: Arc::new(set),
        index: 0,
        source: source.to_path_buf(),
        edit: edit.clone(),
        version: None,
        done: crate::queue::Done::Exported {
            path,
            seconds: 1.0,
            note: None,
            left_out: Vec::new(),
            proof: Default::default(),
        },
    }
}

/// The frame's edit position, its rating, and its flag.
fn edit_and_marks(st: &State, i: usize) -> (usize, u8, greycard_edit::meta::Flag) {
    let s = &st.sidecars[i];
    (s.position(), s.meta.rating, s.meta.flag)
}

/// A history row that records a shipped preset reads the preset's
/// name in the window's language; every other label stays as it
/// was recorded.
#[test]
fn a_preset_history_row_shows_the_preset_in_the_window_language() {
    struct Hold;
    impl Drop for Hold {
        fn drop(&mut self) {
            crate::i18n::select_on_this_thread(None);
        }
    }
    let _hold = Hold;
    assert_eq!(
        shown_history_label("Preset: Muted Slide"),
        "Preset: Muted Slide"
    );
    crate::i18n::select_on_this_thread(Some("zh_TW"));
    assert_eq!(
        shown_history_label("Preset: Muted Slide"),
        "預設集：柔和正片"
    );
    assert_eq!(
        shown_history_label("Preset ×3: Warm Negative"),
        "預設集 ×3：暖調負片"
    );
    assert_eq!(shown_history_label("Exposure +0.50"), "Exposure +0.50");
    crate::i18n::select_on_this_thread(Some("zh_CN"));
    assert_eq!(
        shown_history_label("Preset: Red-Filter Mono"),
        "预设：红滤镜黑白"
    );
    crate::i18n::select_on_this_thread(Some("zh_HK"));
    assert_eq!(
        shown_history_label("Preset: Warm Negative"),
        "預設：暖調負片"
    );
}

/// Issue 115: a frame rejected in Develop under a filter that
/// hides the rejects is gone from the strip, and Ctrl+Z takes the
/// reject back, brings the frame back, and goes to it, without
/// touching any edit. Ctrl+Shift+Z rejects it again.
#[test]
fn undo_in_develop_takes_back_a_mark_and_brings_the_frame_back() {
    use greycard_edit::meta::Flag;
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(0);
    // The rejects hidden.
    app.global::<FilterState>().invoke_flag_toggled(2, true);
    assert_eq!(state.borrow().views.shown, vec![0, 1, 2]);

    app.invoke_meta_key("x".into());
    assert_eq!(state.borrow().views.shown, vec![1, 2]);
    assert_eq!(state.borrow().current, Some(1), "on to the next frame");

    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].meta.flag, Flag::None);
    assert_eq!(state.borrow().views.shown, vec![0, 1, 2]);
    assert_eq!(state.borrow().current, Some(0), "back on the frame");
    assert_eq!(crate::testing::toast(&app), "Undo: Unflagged");
    for i in 0..3 {
        assert_eq!(state.borrow().sidecars[i].states(), 1, "no edit moved");
    }

    app.invoke_redo();
    assert_eq!(state.borrow().sidecars[0].meta.flag, Flag::Reject);
    assert_eq!(state.borrow().views.shown, vec![1, 2]);
    assert_eq!(state.borrow().current, Some(1));
    assert_eq!(crate::testing::toast(&app), "Redo: Rejected");
}

/// Last done first: an edit and then a mark undo the mark and
/// then the edit; a mark and then an edit undo the edit and leave
/// the mark. Redo makes them again the way they were undone, and
/// the walk goes back and forth the same each time.
#[test]
fn undo_in_develop_takes_marks_and_edits_back_in_the_order_they_were_done() {
    use greycard_edit::meta::Flag;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let now = |state: &Rc<Shared>| edit_and_marks(&state.borrow(), 0);

    // An edit, then a mark.
    app.set_exposure(0.5);
    save(&app, &state);
    app.invoke_meta_key("3".into());
    assert_eq!(now(&state), (1, 3, Flag::None));
    for _ in 0..2 {
        app.invoke_undo();
        assert_eq!(now(&state), (1, 0, Flag::None), "the mark first");
        app.invoke_undo();
        assert_eq!(now(&state), (0, 0, Flag::None), "then the edit");
        assert_eq!(app.get_exposure(), 0.0);
        app.invoke_undo();
        assert_eq!(now(&state), (0, 0, Flag::None), "nothing left");
        app.invoke_redo();
        assert_eq!(now(&state), (1, 0, Flag::None), "the edit again first");
        assert_eq!(app.get_exposure(), 0.5);
        app.invoke_redo();
        assert_eq!(now(&state), (1, 3, Flag::None), "then the mark");
        app.invoke_redo();
        assert_eq!(now(&state), (1, 3, Flag::None), "nothing left");
    }

    // A mark, then an edit: the edit first, the mark kept.
    app.invoke_meta_key("p".into());
    app.set_exposure(1.0);
    save(&app, &state);
    assert_eq!(now(&state), (2, 3, Flag::Pick));
    app.invoke_undo();
    assert_eq!(now(&state), (1, 3, Flag::Pick), "the edit, the mark left");
    assert_eq!(app.get_exposure(), 0.5);
    app.invoke_undo();
    assert_eq!(now(&state), (1, 3, Flag::None), "then the mark");
    app.invoke_undo();
    assert_eq!(now(&state), (1, 0, Flag::None), "the older mark");
    app.invoke_redo();
    app.invoke_redo();
    assert_eq!(now(&state), (1, 3, Flag::Pick), "the marks again, in order");
    app.invoke_redo();
    assert_eq!(now(&state), (2, 3, Flag::Pick), "and the edit last");

    // The panel's edit not yet saved is the newest thing: it is
    // what an undo takes back, and the mark stays.
    app.set_exposure(2.0);
    app.invoke_undo();
    assert_eq!(now(&state), (2, 3, Flag::Pick));
    assert_eq!(app.get_exposure(), 1.0);
}

/// An edit from before the session is older than any mark made in
/// it.
#[test]
fn an_edit_from_before_the_session_is_undone_after_the_marks() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    {
        // A step the sidecar was read with.
        let mut st = state.borrow_mut();
        let mut e = st.sidecars[0].current().clone();
        e.light.exposure = 0.5;
        st.sidecars[0].record(e);
        st.sidecars[0].current_order = greycard_edit::Order::BEFORE;
    }
    app.invoke_select(0);
    app.invoke_meta_key("2".into());
    app.invoke_undo();
    assert_eq!(edit_and_marks(&state.borrow(), 0).0, 1, "the mark first");
    assert_eq!(state.borrow().sidecars[0].meta.rating, 0);
    app.invoke_undo();
    assert_eq!(edit_and_marks(&state.borrow(), 0).0, 0, "then the edit");
}

/// The library's grid: a mark made there is undone there, with a
/// frame current or none, and the frame the filter hid comes back
/// and is selected.
#[test]
fn undo_in_the_library_takes_back_a_mark() {
    use greycard_edit::meta::Flag;
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(1);
    app.set_grid_open(true);
    app.global::<FilterState>().invoke_flag_toggled(2, true);
    app.invoke_meta_key("x".into());
    assert_eq!(state.borrow().views.shown, vec![0, 2]);
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[1].meta.flag, Flag::None);
    assert_eq!(state.borrow().views.shown, vec![0, 1, 2]);
    assert_eq!(state.borrow().current, Some(1));

    // No frame current: the marks still step.
    app.invoke_redo();
    assert_eq!(state.borrow().sidecars[1].meta.flag, Flag::Reject);
    state.borrow_mut().current = None;
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[1].meta.flag, Flag::None);
    assert_eq!(state.borrow().views.shown, vec![0, 1, 2]);
}

/// The export queue's view refuses an undo, a mark's as an edit's.
#[test]
fn the_queue_view_refuses_a_mark_s_undo() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.invoke_meta_key("4".into());
    assert!(marks_first(&state.borrow(), &app, true).is_some());
    state.borrow_mut().views.view = crate::roots::View::Queue;
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].meta.rating, 4);
}

/// The panel's exposure, the frame's edit position, and its marks.
type Seen = (f32, usize, u8, greycard_edit::meta::Flag);

/// An undo or a redo, pressed.
type Press = fn(&App);

fn seen(app: &App, state: &Rc<Shared>) -> Seen {
    let (p, r, f) = edit_and_marks(&state.borrow(), 0);
    (app.get_exposure(), p, r, f)
}

/// The review's case A: a mark redone after an edit made since
/// its undo is what the next Ctrl+Z takes back, not the edit.
#[test]
fn undo_takes_back_a_mark_just_redone() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.invoke_meta_key("3".into());
    app.invoke_undo();
    app.set_exposure(0.5);
    save(&app, &state);
    app.invoke_redo();
    assert_eq!(state.borrow().sidecars[0].meta.rating, 3, "the mark again");
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].meta.rating, 0, "the redo undone");
    assert_eq!(app.get_exposure(), 0.5, "the edit left");
}

/// Case B: an edit redone after a mark made since its undo is
/// what the next Ctrl+Z takes back; and the mirror, a mark undone
/// after an edit was is what Ctrl+Shift+Z makes again.
#[test]
fn undo_takes_back_an_edit_just_redone_and_redo_the_mark_just_undone() {
    use greycard_edit::meta::Flag;
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_exposure(0.5);
    save(&app, &state);
    app.set_exposure(1.0);
    save(&app, &state);
    app.invoke_undo();
    app.invoke_meta_key("3".into());
    app.invoke_redo();
    assert_eq!(
        seen(&app, &state),
        (1.0, 2, 3, Flag::None),
        "the edit again"
    );
    app.invoke_undo();
    assert_eq!(
        seen(&app, &state),
        (0.5, 1, 3, Flag::None),
        "the redo undone"
    );

    // The mirror: the mark undone after the edit was.
    app.invoke_undo();
    assert_eq!(seen(&app, &state), (0.5, 1, 0, Flag::None), "the mark");
    app.invoke_redo();
    assert_eq!(
        seen(&app, &state),
        (0.5, 1, 3, Flag::None),
        "the mark again"
    );
    app.invoke_redo();
    assert_eq!(seen(&app, &state), (1.0, 2, 3, Flag::None), "then the edit");
}

/// A longer walk, undos, redos, marks, and edits interleaved: a
/// Ctrl+Z always takes back what the Ctrl+Shift+Z before it did,
/// and a Ctrl+Shift+Z what the Ctrl+Z before it did.
#[test]
fn each_undo_and_redo_is_taken_back_by_the_other() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let mut exposure = 0.0;
    let mut moved = 0;
    for op in [
        "e", "3", "u", "e", "r", "p", "u", "u", "r", "e", "u", "x", "r", "r", "u", "5", "r", "u",
        "u", "u", "e", "r", "r", "r", "u", "1", "u", "u", "r", "e", "r", "u", "u", "u", "u", "u",
        "r", "r", "r", "r",
    ] {
        let before = seen(&app, &state);
        match op {
            "e" => {
                exposure += 0.25;
                app.set_exposure(exposure);
                save(&app, &state);
            }
            "u" | "r" => {
                let back = op == "u";
                let (go, again): (Press, Press) = if back {
                    (App::invoke_undo, App::invoke_redo)
                } else {
                    (App::invoke_redo, App::invoke_undo)
                };
                go(&app);
                let after = seen(&app, &state);
                if after != before {
                    moved += 1;
                    again(&app);
                    assert_eq!(seen(&app, &state), before, "{op} taken back");
                    go(&app);
                    assert_eq!(seen(&app, &state), after, "{op} made again");
                }
            }
            key => {
                app.invoke_meta_key(key.into());
            }
        }
    }
    assert!(moved > 20, "the walk moved: {moved}");
}

/// The history panel's buttons step the edit alone, as before
/// marks were undone out of Cull; the keys take the mark first.
#[test]
fn the_history_buttons_step_the_edit_alone() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_exposure(0.5);
    save(&app, &state);
    app.invoke_meta_key("3".into());
    app.invoke_undo_edit();
    assert_eq!(edit_and_marks(&state.borrow(), 0).0, 0, "the edit undone");
    assert_eq!(state.borrow().sidecars[0].meta.rating, 3, "the mark kept");
    app.invoke_redo_edit();
    assert_eq!(edit_and_marks(&state.borrow(), 0).0, 1);
    // The keys: the button's redo, the last thing done, then the
    // mark.
    app.invoke_undo();
    assert_eq!(edit_and_marks(&state.borrow(), 0).0, 0);
    assert_eq!(state.borrow().sidecars[0].meta.rating, 3);
    app.invoke_undo();
    assert_eq!(
        state.borrow().sidecars[0].meta.rating,
        0,
        "the key: the mark"
    );
    // The button's redo: the edit, not the mark undone last.
    app.invoke_redo_edit();
    assert_eq!(state.borrow().sidecars[0].meta.rating, 0, "the button: not");
    assert_eq!(edit_and_marks(&state.borrow(), 0).0, 1);
}

/// A mark's undo goes to the frame it put back at once: the next
/// Ctrl+Z is that frame's, never the one the view just left.
#[test]
fn the_undo_after_a_mark_s_steps_the_frame_it_went_to() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    for i in [1, 0] {
        app.invoke_select(i);
        app.set_exposure(0.5);
        save(&app, &state);
    }
    app.global::<FilterState>().invoke_flag_toggled(2, true);
    app.invoke_meta_key("x".into());
    assert_eq!(state.borrow().current, Some(1));
    app.invoke_undo();
    assert_eq!(state.borrow().current, Some(0), "moved before it returns");
    app.invoke_undo();
    let st = state.borrow();
    assert_eq!(st.sidecars[0].position(), 0, "the frame gone to");
    assert_eq!(st.sidecars[1].position(), 1, "the frame left untouched");
}

/// A mark's undo that moves to another frame with a tool in hand or
/// the crop open does what a click on the strip does: the same
/// open, the tool put down, the crop kept for the frame it lands on.
#[test]
fn a_mark_s_undo_with_a_tool_or_the_crop_up_moves_as_a_click_does() {
    // Frame 0 rejected out of the list, frame 1 on screen with a
    // brush in hand or the crop open; `go` then moves off it.
    let after = |crop: bool, go: &dyn Fn(&App)| {
        let app = crate::testing::window(3);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(1);
        app.set_panel_tab("Masks".into());
        app.invoke_new_mask();
        save(&app, &state);
        app.invoke_select(0);
        app.global::<FilterState>().invoke_flag_toggled(2, true);
        app.invoke_meta_key("x".into());
        assert_eq!(state.borrow().current, Some(1));
        if crop {
            app.set_crop_mode(true);
            app.invoke_crop_toggled();
        } else {
            app.invoke_target_changed(1);
            app.invoke_add_shape("Brush".into(), "Add".into());
            assert!(state.borrow().develop.placing.is_some());
        }
        let states = state.borrow().sidecars[1].states();
        go(&app);
        let st = state.borrow();
        assert_ne!(st.current, Some(1), "moved off");
        assert_eq!(st.sidecars[1].states(), states, "nothing recorded");
        (
            st.develop.placing.is_some(),
            app.get_placing().to_string(),
            app.get_crop_mode(),
            st.develop.crop_start_due,
        )
    };
    for crop in [false, true] {
        let undone = after(crop, &|app| app.invoke_undo());
        let clicked = after(crop, &|app| app.invoke_frame_clicked(1, false, false));
        assert_eq!(undone, clicked, "crop {crop}");
        assert!(!undone.0, "the tool down");
    }
}

/// The ratings of every file.
fn ratings(state: &Rc<Shared>) -> Vec<u8> {
    state
        .borrow()
        .sidecars
        .iter()
        .map(|s| s.meta.rating)
        .collect()
}

/// In Develop undo and redo reach only the open frame's marks: a
/// mark on another frame is passed over and stays, the open
/// frame's edits and marks interleave by when they were done, and
/// the window never leaves the frame. Cull's walk after keeps the
/// passed-over marks, in their order.
#[test]
fn undo_in_develop_reaches_only_the_open_frame_s_marks() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(0);
    app.invoke_meta_key("3".into());
    app.invoke_select(1);
    app.set_exposure(0.5);
    save(&app, &state);
    app.invoke_meta_key("4".into());
    app.invoke_select(2);
    app.invoke_meta_key("5".into());
    app.invoke_select(1);
    let position = |state: &Rc<Shared>| state.borrow().sidecars[1].position();

    app.invoke_undo();
    assert_eq!(
        ratings(&state),
        [3, 0, 5],
        "the open frame's mark, past 2's"
    );
    assert_eq!(position(&state), 1);
    app.invoke_undo();
    assert_eq!(position(&state), 0, "then its edit");
    assert_eq!(app.get_exposure(), 0.0);
    app.invoke_undo();
    assert_eq!(ratings(&state), [3, 0, 5], "never frame 0's");
    assert_eq!(state.borrow().current, Some(1), "never off the frame");

    app.invoke_redo();
    assert_eq!(position(&state), 1, "the edit, undone last");
    assert_eq!(ratings(&state), [3, 0, 5]);
    app.invoke_redo();
    assert_eq!(ratings(&state), [3, 4, 5], "then the mark");
    app.invoke_redo();
    assert_eq!(ratings(&state), [3, 4, 5], "nothing of another frame's");
    assert_eq!(state.borrow().current, Some(1));

    // Cull walks every frame's marks, the redone one first, then
    // those passed over in the order they were made.
    crate::testing::cull_toggled(&app);
    assert!(crate::panel::cull::cull_mode(&state.borrow()));
    app.invoke_undo();
    assert_eq!(ratings(&state), [3, 0, 5]);
    app.invoke_undo();
    assert_eq!(ratings(&state), [3, 0, 0]);
    app.invoke_undo();
    assert_eq!(ratings(&state), [0, 0, 0]);
    app.invoke_redo();
    app.invoke_redo();
    app.invoke_redo();
    assert_eq!(ratings(&state), [3, 4, 5]);
}

/// The tester's case with a mark made before it on another frame:
/// the reject that took the window off its frame is undone from
/// the frame the window went to, and the window goes back; the
/// older mark is not reached. The landed frame's own steps go
/// first when they were done after the reject.
#[test]
fn the_mark_that_moved_the_window_is_undone_and_no_older_one() {
    use greycard_edit::meta::Flag;
    let flag = |state: &Rc<Shared>| state.borrow().sidecars[0].meta.flag;
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(2);
    app.invoke_meta_key("2".into());
    app.invoke_select(0);
    app.global::<FilterState>().invoke_flag_toggled(2, true);
    app.invoke_meta_key("x".into());
    assert_eq!(state.borrow().current, Some(1));

    // A mark and an edit on the frame landed on, after the reject.
    app.invoke_meta_key("4".into());
    app.set_exposure(0.5);
    save(&app, &state);
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[1].position(), 0, "the edit");
    app.invoke_undo();
    assert_eq!(ratings(&state), [0, 0, 2], "its mark");
    app.invoke_undo();
    assert_eq!(flag(&state), Flag::None, "then the reject");
    assert_eq!(state.borrow().current, Some(0), "back on its frame");
    app.invoke_undo();
    assert_eq!(ratings(&state), [0, 0, 2], "frame 2's not reached");
    assert_eq!(state.borrow().current, Some(0));

    // Moved away from where the reject landed, and back: the reject
    // is frame 0's alone again.
    app.invoke_redo();
    assert_eq!(flag(&state), Flag::Reject);
    assert_eq!(state.borrow().current, Some(1));
    // Rows: frame 0 hidden, so row 1 is frame 2 and row 0 frame 1.
    app.invoke_select(1);
    assert_eq!(state.borrow().current, Some(2));
    app.invoke_select(0);
    assert_eq!(state.borrow().current, Some(1));
    app.invoke_undo();
    assert_eq!(flag(&state), Flag::Reject, "not reached once left");
    assert_eq!(state.borrow().current, Some(1));
}

/// A mark that hides the open frame on its undo carries the window
/// off it as a key does, and the redo, from where it landed,
/// brings the frame back.
#[test]
fn a_redo_follows_an_undo_that_moved_the_window() {
    use greycard_edit::meta::Flag;
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(1);
    app.invoke_meta_key("p".into());
    app.invoke_select(0);
    app.invoke_meta_key("p".into());
    // The picks alone shown.
    app.global::<FilterState>().invoke_flag_toggled(1, false);
    assert_eq!(state.borrow().views.shown, vec![0, 1]);
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].meta.flag, Flag::None);
    assert_eq!(state.borrow().current, Some(1), "carried off");
    app.invoke_redo();
    assert_eq!(state.borrow().sidecars[0].meta.flag, Flag::Pick);
    assert_eq!(state.borrow().current, Some(0), "back on it");
    // And the undo again, from there.
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].meta.flag, Flag::None);
    assert_eq!(state.borrow().sidecars[1].meta.flag, Flag::Pick);
}

/// Every mark undone in Cull, then every one redone: `n` presses
/// each, the ratings after each walk.
fn cull_walk(app: &App, state: &Rc<Shared>, n: usize) -> (Vec<u8>, Vec<u8>) {
    if !crate::panel::cull::cull_mode(&state.borrow()) {
        crate::testing::cull_toggled(app);
    }
    for _ in 0..n {
        app.invoke_undo();
    }
    let undone = ratings(state);
    for _ in 0..n {
        app.invoke_redo();
    }
    (undone, ratings(state))
}

/// A mark over a selection in Develop counts as the open frame's,
/// as it covers it, and goes whole. Once a later mark passed over
/// names another frame of it, only the open frame's share goes; the
/// next Ctrl+Z moves on to the frame's older mark, and Cull takes
/// back the rest in order, every frame ending right both ways.
#[test]
fn a_mark_over_a_selection_goes_whole_or_the_open_frame_s_share() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(1);
    app.invoke_meta_key("1".into());
    app.invoke_select(0);
    app.invoke_step(1, true);
    assert_eq!(
        crate::panel::browser::chosen_frames(&state.borrow()),
        [0, 1]
    );
    app.invoke_meta_key("3".into());
    assert_eq!(ratings(&state), [3, 3, 0]);
    app.invoke_select(2);
    app.invoke_select(1);
    app.invoke_undo();
    assert_eq!(ratings(&state), [0, 1, 0], "both frames");
    app.invoke_redo();
    assert_eq!(ratings(&state), [3, 3, 0], "both again");

    app.invoke_select(0);
    app.invoke_meta_key("5".into());
    app.invoke_select(1);
    app.invoke_undo();
    assert_eq!(ratings(&state), [5, 1, 0], "frame 1's share");
    assert_eq!(state.borrow().current, Some(1));
    app.invoke_undo();
    assert_eq!(ratings(&state), [5, 0, 0], "then its older mark");
    app.invoke_redo();
    app.invoke_redo();
    assert_eq!(ratings(&state), [5, 3, 0], "and back, in order");
    app.invoke_undo();
    assert_eq!(ratings(&state), [5, 1, 0]);
    assert_eq!(cull_walk(&app, &state, 6), (vec![0, 0, 0], vec![5, 3, 0]));
}

/// The review's case: a frame of a selection's mark put back to the
/// same value by later marks is still theirs to undo first. Develop
/// takes the open frame's share; Cull's undo of everything ends at
/// the session's start and its redo at the end, both ways.
#[test]
fn a_frame_back_at_the_same_value_still_blocks_the_selection_s_mark() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(0);
    app.invoke_step(1, true);
    app.invoke_meta_key("5".into());
    assert_eq!(ratings(&state), [5, 5, 0]);
    app.invoke_select(1);
    app.invoke_meta_key("0".into());
    app.invoke_meta_key("5".into());
    assert_eq!(ratings(&state), [5, 5, 0]);
    app.invoke_select(0);
    app.invoke_undo();
    assert_eq!(ratings(&state), [0, 5, 0], "frame 0's share alone");
    assert_eq!(cull_walk(&app, &state, 5), (vec![0, 0, 0], vec![5, 5, 0]));
    assert_eq!(cull_walk(&app, &state, 5), (vec![0, 0, 0], vec![5, 5, 0]));
}

/// Redo the same way: a selection's mark undone whole, then a mark
/// on the other frame undone after it, is redone from the open frame
/// for its share alone, and Cull's walks end right.
#[test]
fn a_blocked_redo_makes_again_the_open_frame_s_share() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(1);
    app.invoke_meta_key("2".into());
    app.invoke_select(0);
    app.invoke_step(1, true);
    app.invoke_meta_key("5".into());
    app.invoke_select(0);
    app.invoke_undo();
    assert_eq!(ratings(&state), [0, 2], "whole");
    app.invoke_select(1);
    app.invoke_undo();
    assert_eq!(ratings(&state), [0, 0]);
    app.invoke_select(0);
    app.invoke_redo();
    assert_eq!(ratings(&state), [5, 0], "frame 0's share");
    app.invoke_redo();
    assert_eq!(ratings(&state), [5, 0], "nothing more of frame 0's");
    assert_eq!(cull_walk(&app, &state, 4), (vec![0, 0], vec![5, 5]));
}

/// The window left where a carry landed by Cull's own step to a
/// frame (not a click), and come back: the carry is over, and the
/// reject is not reached from there.
#[test]
fn a_carry_ends_when_cull_steps_off_the_frame() {
    use greycard_edit::meta::Flag;
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(0);
    app.global::<FilterState>().invoke_flag_toggled(2, true);
    app.invoke_meta_key("x".into());
    assert_eq!(state.borrow().current, Some(1));
    crate::testing::cull_toggled(&app);
    crate::panel::cull::cull_select(&mut state.borrow_mut(), &app, 2);
    crate::panel::cull::cull_select(&mut state.borrow_mut(), &app, 1);
    crate::testing::cull_toggled(&app);
    assert!(!crate::panel::cull::cull_mode(&state.borrow()));
    assert_eq!(state.borrow().current, Some(1));
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].meta.flag, Flag::Reject);
}

/// A reject over a selection that hid both frames carries the window
/// to the third. Undone whole there when nothing since names its
/// frames; with a later mark on one, the other's share alone, the
/// window back on it; with later marks on both, passed over. Cull's
/// walks end right after each.
#[test]
fn a_carried_selection_reject_goes_whole_in_a_share_or_not_at_all() {
    use greycard_edit::meta::{Change, Flag};
    let flags = |state: &Rc<Shared>| -> Vec<Flag> {
        state
            .borrow()
            .sidecars
            .iter()
            .map(|s| s.meta.flag)
            .collect()
    };
    let (none, reject) = (Flag::None, Flag::Reject);
    for later in [&[][..], &[1], &[0, 1]] {
        let app = crate::testing::window(3);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(0);
        app.invoke_step(1, true);
        app.global::<FilterState>().invoke_flag_toggled(2, true);
        app.invoke_meta_key("x".into());
        assert_eq!(state.borrow().current, Some(2));
        for &f in later {
            crate::panel::browser::set_meta(&mut state.borrow_mut(), &app, &[f], Change::Rating(4));
        }
        assert_eq!(state.borrow().current, Some(2));
        app.invoke_undo();
        let (want, on) = match later.len() {
            0 => (vec![none, none, none], Some(0)),
            1 => (vec![none, reject, none], Some(0)),
            _ => (vec![reject, reject, none], Some(2)),
        };
        assert_eq!(flags(&state), want, "{later:?}");
        assert_eq!(state.borrow().current, on, "{later:?}");
        let top = ratings(&state);
        assert_eq!(cull_walk(&app, &state, 6).0, [0, 0, 0], "{later:?}");
        assert_eq!(ratings(&state), top, "{later:?}");
        assert_eq!(flags(&state), [reject, reject, none], "{later:?}");
    }
}

/// A reject in the library's grid that hid its frame carries the
/// window the same way: Develop opened next on the frame it landed
/// on undoes it.
#[test]
fn a_reject_in_the_grid_that_moved_the_window_is_undone_in_develop() {
    use greycard_edit::meta::Flag;
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(0);
    app.set_grid_open(true);
    app.global::<FilterState>().invoke_flag_toggled(2, true);
    app.invoke_meta_key("x".into());
    assert_eq!(state.borrow().current, Some(1));
    app.set_grid_open(false);
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].meta.flag, Flag::None);
    assert_eq!(state.borrow().current, Some(0));
}

/// A reject in Cull that hid its frame and moved the window on is
/// the landed frame's in Develop too: leaving Cull there, Ctrl+Z
/// brings the frame back. Moved on to another frame first, it does
/// not.
#[test]
fn a_reject_in_cull_that_moved_the_window_is_undone_in_develop() {
    use greycard_edit::meta::Flag;
    for moved_on in [false, true] {
        let app = crate::testing::window(3);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(0);
        app.global::<FilterState>().invoke_flag_toggled(2, true);
        crate::testing::cull_toggled(&app);
        app.invoke_meta_key("x".into());
        assert_eq!(state.borrow().current, Some(1), "{moved_on}");
        if moved_on {
            // Rows: frame 0 hidden, so row 1 is frame 2.
            app.invoke_select(1);
            assert_eq!(state.borrow().current, Some(2));
        }
        crate::testing::cull_toggled(&app);
        assert!(!crate::panel::cull::cull_mode(&state.borrow()));
        app.invoke_undo();
        let st = state.borrow();
        if moved_on {
            assert_eq!(st.sidecars[0].meta.flag, Flag::Reject, "not reached");
            assert_eq!(st.current, Some(2));
        } else {
            assert_eq!(st.sidecars[0].meta.flag, Flag::None, "brought back");
            assert_eq!(st.current, Some(0));
        }
    }
}

/// A version is its file's: a mark is the file's, so from a
/// version's cell undo reaches the mark made on the file's own,
/// and not another file's.
#[test]
fn a_version_reaches_its_file_s_marks() {
    let app = crate::testing::window(2);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    {
        let mut st = state.borrow_mut();
        st.sidecars[0].new_version(None, Some("Warm")).unwrap();
        crate::versions::settle(&mut st, &app, &worker);
        assert_eq!(st.cells.len(), 3);
        assert_eq!(st.file_of(1), 0, "cell 1 the version");
    }
    app.invoke_select(2);
    app.invoke_meta_key("2".into());
    app.invoke_select(0);
    app.invoke_meta_key("3".into());
    app.invoke_select(2);
    app.invoke_select(1);
    app.invoke_undo();
    assert_eq!(ratings(&state), [0, 2], "the file's mark");
    assert_eq!(state.borrow().current, Some(1));
    app.invoke_undo();
    assert_eq!(ratings(&state), [0, 2], "not the other file's");
}

/// The library's grid reaches a mark on any frame, as before.
#[test]
fn the_library_reaches_a_mark_on_another_frame() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.set_grid_open(true);
    app.invoke_select(0);
    app.invoke_meta_key("3".into());
    app.invoke_select(1);
    app.invoke_undo();
    assert_eq!(ratings(&state), [0, 0]);
    assert_eq!(state.borrow().current, Some(0), "gone to it");
}

#[test]
fn a_moment_reads_as_a_date() {
    assert_eq!(date_of(0), "1970-01-01 00:00 UTC");
    assert_eq!(date_of(951_782_400), "2000-02-29 00:00 UTC");
    assert_eq!(date_of(1_789_000_000), "2026-09-10 00:26 UTC");
}

/// An export's moment in local time: the date and time on hover,
/// the time alone on its row when it was today, the date when not.
#[test]
fn an_export_s_moment_reads_in_local_time() {
    let at = 1_789_000_000;
    let whole = local_date_of(at);
    assert_eq!(whole.len(), "2026-09-10 00:26".len(), "{whole}");
    assert!(!whole.contains("UTC"));
    assert_eq!(row_time(at, at), whole[11..]);
    assert_eq!(row_time(at, at + 3 * 86_400), whole[..10]);
}

/// The panel's edit made a state, as the save timer (or the
/// export button) makes it.
fn save(app: &App, state: &Rc<Shared>) {
    let mut st = state.borrow_mut();
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    crate::panel::edit::save_edit(&mut st, edit);
    show_history(&st, app);
}

/// The first frame with Midtones (-) in hand and one stroke of it
/// painted and saved.
fn quick_brush_in_hand() -> (App, Rc<Shared>, Rc<Worker>) {
    let app = crate::testing::window(1);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    state.borrow_mut().develop.source_size = (400, 300);
    state.borrow_mut().develop.image_size = (400, 300);
    app.set_panel_tab("Masks".into());
    app.invoke_darken_quick_brush();
    quick_stroke(&app, &state, 300.0);
    (app, state, worker)
}

fn quick_stroke(app: &App, state: &Rc<Shared>, x: f32) {
    app.invoke_place_pressed(x, 200.0, false);
    app.invoke_place_released();
    save(app, state);
}

/// The current state's strokes, and the size its Quick Brush is set to.
fn quick_mask(state: &Rc<Shared>) -> (usize, f32) {
    let st = state.borrow();
    let a = &st.sidecars[0].current().adjustments[0];
    let greycard_edit::mask::Shape::Brush { strokes } = &a.mask.components[0].shape else {
        panic!("no brush");
    };
    (strokes.len(), a.quick_brush.as_ref().unwrap().radius)
}

#[test]
fn a_quick_brush_s_settings_make_no_history() {
    let (app, state, _worker) = quick_brush_in_hand();
    let before = rows(&app);
    assert_eq!(
        before.len(),
        2,
        "the mask comes with its stroke: {before:?}"
    );
    let id = state.borrow().sidecars[0].current_id().map(str::to_string);
    for size in [0.1, 0.2] {
        app.set_brush_size(size);
        save(&app, &state);
        assert_eq!(quick_mask(&state), (1, size), "kept with the mask");
    }
    app.set_brush_feather(0.3);
    app.set_brush_flow(0.6);
    app.set_brush_op("Subtract".into());
    save(&app, &state);
    assert_eq!(rows(&app), before);
    assert_eq!(
        state.borrow().sidecars[0].current_id().map(str::to_string),
        id
    );

    // Closed and opened again: the file has them.
    let back = {
        let st = state.borrow();
        Sidecar::from_json(&st.sidecars[0].to_json(), &Edit::default()).unwrap()
    };
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    state.borrow_mut().sidecars[0] = back;
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_darken_quick_brush();
    assert_eq!(app.get_brush_size(), 0.2);
    assert_eq!(app.get_brush_feather(), 0.3);
    assert_eq!(app.get_brush_flow(), 0.6);
    assert_eq!(app.get_brush_op(), "Subtract");
}

#[test]
fn undo_takes_back_a_quick_brush_s_stroke_and_leaves_its_size() {
    let (app, state, _worker) = quick_brush_in_hand();
    quick_stroke(&app, &state, 320.0);
    app.set_brush_size(0.1);
    save(&app, &state);

    // The stroke is what goes, not the size, and not at a second press.
    app.invoke_undo();
    assert_eq!(quick_mask(&state), (1, 0.1));
    assert_eq!(app.get_brush_size(), 0.1);
    // Set again and not yet saved: Redo is there still.
    app.set_brush_size(0.2);
    app.invoke_redo();
    assert_eq!(quick_mask(&state), (2, 0.2));
    assert_eq!(app.get_brush_size(), 0.2);

    // The whole mask undone and brought back, as it was last set.
    app.invoke_undo();
    app.invoke_undo();
    assert!(state.borrow().sidecars[0].current().adjustments.is_empty());
    app.invoke_redo();
    assert_eq!(quick_mask(&state), (1, 0.2));
}

/// A size set just before the mask is deleted, no save between, is what
/// the mask comes back with.
#[test]
fn a_deleted_quick_brush_comes_back_as_it_was_last_set() {
    let (app, state, _worker) = quick_brush_in_hand();
    app.set_brush_size(0.1);
    crate::testing::delete_mask(&app);
    save(&app, &state);
    assert!(state.borrow().sidecars[0].current().adjustments.is_empty());
    app.invoke_undo();
    assert_eq!(quick_mask(&state), (1, 0.1));
    assert_eq!(rows(&app).len(), 3, "the size made no step");

    // With two sliders moved first: the one's step is owed still, and is
    // recorded by the delete's save.
    app.invoke_target_changed(1);
    assert_eq!(app.get_brush_size(), 0.1);
    app.set_exposure(0.5);
    app.invoke_view_changed();
    app.set_contrast(0.3);
    app.invoke_view_changed();
    app.set_brush_size(0.2);
    crate::testing::delete_mask(&app);
    save(&app, &state);
    app.invoke_undo();
    assert_eq!(quick_mask(&state), (1, 0.2));
    assert_eq!(
        state.borrow().sidecars[0].current().adjustments[0]
            .look
            .light
            .exposure,
        0.5
    );
}

/// A row clicked forward goes where Redo does, the size set since not a
/// change that cuts what was undone.
#[test]
fn a_history_row_leaves_a_quick_brush_s_size() {
    let (app, state, _worker) = quick_brush_in_hand();
    quick_stroke(&app, &state, 320.0);
    let count = rows(&app).len();
    app.invoke_undo();
    app.set_brush_size(0.1);
    app.invoke_history_clicked(0);
    assert_eq!(quick_mask(&state), (2, 0.1));
    assert_eq!(rows(&app).len(), count);
    assert_eq!(app.get_brush_size(), 0.1);
}

fn rows(app: &App) -> Vec<(String, bool)> {
    let rows = app.get_history_rows();
    (0..rows.row_count())
        .map(|r| {
            let row = rows.row_data(r).unwrap();
            (row.name.to_string(), row.exported)
        })
        .collect()
}

/// Which rows are drawn as undone, newest first.
fn undone(app: &App) -> Vec<bool> {
    let rows = app.get_history_rows();
    (0..rows.row_count())
        .map(|r| rows.row_data(r).unwrap().undone)
        .collect()
}

/// The two marks a frame's cell wears, as the strip and the grid
/// are given them.
fn marks(app: &App, row: usize) -> (bool, bool) {
    let t = app.get_thumbs().row_data(row).unwrap();
    (t.edited, t.exported)
}

/// A saved edit puts its mark on the frame's cell, a reset takes
/// it off again whatever history it leaves, and a frame never
/// touched wears nothing.
#[test]
fn a_saved_edit_shows_its_mark_and_a_reset_hides_it() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    assert_eq!(marks(&app, 0), (false, false));
    assert_eq!(crate::testing::count_id(&app, "ThumbMarks::edited-mark"), 0);

    app.set_exposure(0.5);
    save(&app, &state);
    assert_eq!(marks(&app, 0), (true, false));
    assert_eq!(marks(&app, 1), (false, false), "the other frame is bare");
    assert_eq!(
        crate::testing::count_id(&app, "ThumbMarks::edited-mark"),
        1,
        "drawn once, on the one cell"
    );

    // Reset: the panel back to the default is a state of its own,
    // and the frame is no longer edited.
    app.set_exposure(0.0);
    save(&app, &state);
    assert!(!state.borrow().sidecars[0].history.is_empty());
    assert_eq!(marks(&app, 0), (false, false));
    assert_eq!(crate::testing::count_id(&app, "ThumbMarks::edited-mark"), 0);
}

/// An export landing is on the frame's row, beside its edit when the
/// frame is edited as well, and one that failed is not. The cell draws
/// no mark for it.
#[test]
fn an_export_landing_shows_its_mark() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    let source = state.borrow().files[0].clone();
    let set = Arc::new(crate::queue::Set::new(
        1,
        None,
        crate::export::Settings::default(),
        crate::export::OnExists::Increment,
    ));
    crate::panel::deliver::deliver(
        &app,
        Outcome::SetFrameDone {
            set,
            index: 0,
            source: source.clone(),
            edit: Edit::default(),
            version: None,
            done: crate::queue::Done::Failed {
                message: "disk full".into(),
            },
        },
    );
    assert_eq!(marks(&app, 0), (false, false));

    // An unedited frame exported: the export mark alone.
    let plain = state.borrow().sidecars[0].current().clone();
    crate::panel::deliver::deliver(
        &app,
        landed(&source, &plain, PathBuf::from("/out/IMG_0000.jpg"), None),
    );
    assert_eq!(marks(&app, 0), (false, true));
    assert_eq!(marks(&app, 1), (false, false));
    assert_eq!(crate::testing::count_id(&app, "ThumbMarks::edited-mark"), 0);

    // Edited as well: both on the row, and the edit's mark drawn.
    app.set_exposure(0.5);
    save(&app, &state);
    assert_eq!(marks(&app, 0), (true, true));
    assert_eq!(crate::testing::count_id(&app, "ThumbMarks::edited-mark"), 1);
}

/// The export mark is a fact about the frame: an undo back past the
/// exported state leaves it, and so do more steps than the history
/// keeps.
#[test]
fn the_export_mark_outlives_the_state_it_was_made_from() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let source = state.borrow().files[0].clone();
    app.set_exposure(0.5);
    save(&app, &state);
    let sent = state.borrow().sidecars[0].current().clone();
    crate::panel::deliver::deliver(
        &app,
        landed(&source, &sent, PathBuf::from("/out/IMG_0000.jpg"), None),
    );
    assert_eq!(marks(&app, 0), (true, true));

    // Back past the exported state: the pencil goes, the export stays.
    {
        let st = &mut *state.borrow_mut();
        assert!(st.sidecars[0].undo());
        show_history(st, &app);
    }
    assert_eq!(marks(&app, 0), (false, true));

    // More steps than the history keeps: the record is off it, the
    // mark is not.
    for k in 0..51 {
        app.set_exposure(1.0 + k as f32 / 100.0);
        save(&app, &state);
    }
    assert!(
        state.borrow().sidecars[0]
            .history
            .iter()
            .all(|s| s.exports.is_empty())
    );
    assert_eq!(marks(&app, 0), (true, true));
}

/// An export that finishes after the panel moved on is recorded on
/// the state it was written from, as a row of its own marked as
/// one; a click on it goes back to that look; undo walks the
/// changes as before; a failed export records nothing.
#[test]
fn an_export_is_a_row_on_the_state_it_was_written_from() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let source = state.borrow().files[0].clone();

    // Exported at +0.5, and the panel moved on to +1.0 while the
    // file was written.
    app.set_exposure(0.5);
    save(&app, &state);
    let sent = state.borrow().sidecars[0].current().clone();
    assert_eq!(sent.light.exposure, 0.5);
    app.set_exposure(1.0);
    save(&app, &state);
    let states = state.borrow().sidecars[0].states();
    crate::panel::deliver::deliver(
        &app,
        landed(
            &source,
            &sent,
            PathBuf::from("/out/IMG_0000.jpg"),
            Some("Web".into()),
        ),
    );
    {
        let st = state.borrow();
        let s = &st.sidecars[0];
        assert_eq!(s.states(), states, "no state for the export");
        assert_eq!(s.current().light.exposure, 1.0, "the panel's moved on");
        assert!(s.current_exports.is_empty());
        let on = s.exports(1);
        assert_eq!(on.len(), 1);
        assert_eq!(on[0].file, "/out/IMG_0000.jpg");
        assert_eq!(on[0].preset.as_deref(), Some("Web"));
        assert!(on[0].at > 0);
    }
    assert_eq!(
        rows(&app),
        [
            ("Exposure +1.00".to_string(), false),
            ("IMG_0000.jpg · Web".to_string(), true),
            ("Exposure +0.50".to_string(), false),
            ("Original".to_string(), false),
        ]
    );
    assert_eq!(app.get_history_current(), 0);
    assert_eq!(undone(&app), [false; 4]);
    assert!(!app.get_history_rows().row_data(1).unwrap().time.is_empty());

    // A set's frame that failed, was skipped or was canceled:
    // nothing.
    let set = Arc::new(crate::queue::Set::new(
        1,
        None,
        crate::export::Settings::default(),
        crate::export::OnExists::Increment,
    ));
    for done in [
        crate::queue::Done::Failed {
            message: "no".into(),
        },
        crate::queue::Done::Skipped {
            path: PathBuf::from("/out/IMG_0000.jpg"),
        },
        crate::queue::Done::Canceled,
    ] {
        crate::panel::deliver::deliver(
            &app,
            Outcome::SetFrameDone {
                set: set.clone(),
                index: 0,
                source: source.clone(),
                edit: sent.clone(),
                version: None,
                done,
            },
        );
    }
    assert_eq!(rows(&app).len(), 4);
    assert_eq!(state.borrow().sidecars[0].exports(1).len(), 1);

    // Hovered, the viewport shows the look that went out.
    app.invoke_history_hovered(1);
    assert_eq!(state.borrow().develop.peek.as_ref(), Some(&sent));
    assert!(app.get_status().contains("/out/IMG_0000.jpg, exported"));
    app.invoke_history_hovered(-1);

    // Clicked: that state is current, the panel and all.
    app.invoke_history_clicked(1);
    assert_eq!(*state.borrow().sidecars[0].current(), sent);
    assert_eq!(app.get_exposure(), 0.5);
    assert_eq!(app.get_history_current(), 2, "the state's row, lit");
    assert_eq!(state.borrow().sidecars[0].current_exports.len(), 1);
    // The current state's export above it reads as live; only the
    // step undone above them is muted.
    assert_eq!(undone(&app), [true, false, false, false]);

    // One undo is one change: back to the original, not a step
    // for the export; and a redo brings the record back with its
    // state.
    app.invoke_undo();
    assert_eq!(*state.borrow().sidecars[0].current(), Edit::default());
    // The export's state undone: its row is muted with it.
    assert_eq!(undone(&app), [true, true, true, false]);
    app.invoke_redo();
    assert_eq!(*state.borrow().sidecars[0].current(), sent);
    assert_eq!(state.borrow().sidecars[0].current_exports.len(), 1);
    app.invoke_redo();
    assert_eq!(state.borrow().sidecars[0].current().light.exposure, 1.0);
    assert!(rows(&app)[1].1);
}

/// A frame the window let go of while its file was written (another
/// folder opened): its sidecar is read from the disk, noted, and
/// written back through the same save, counted; a later export of
/// a state it no longer has writes nothing.
#[test]
fn a_frame_no_longer_shown_is_noted_on_the_disk() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/scratch/export-record-{}",
        std::process::id()
    ));
    crate::testing::remove_dir_retry(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let raw = dir.join("IMG_0100.CR3");
    let mut on_disk = Sidecar::default();
    let mut edit = Edit::default();
    edit.light.exposure = 0.75;
    on_disk.record(edit.clone());
    on_disk.save(&raw).unwrap();

    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    state.borrow_mut().window.write_sidecars = true;
    let exported = |edit: &Edit| landed(&raw, edit, dir.join("IMG_0100.jpg"), None);
    crate::panel::deliver::deliver(&app, exported(&edit));
    let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
    assert_eq!(back.saved, 2);
    assert_eq!(*back.current(), edit);
    assert_eq!(back.current_exports.len(), 1);
    assert_eq!(back.current_exports[0].label(), "IMG_0100.jpg");
    // The window's own frames are untouched.
    assert_eq!(state.borrow().sidecars[0], Sidecar::default());

    crate::panel::deliver::deliver(&app, exported(&Edit::for_picture()));
    assert_eq!(Sidecar::load_as_file(&raw).unwrap().unwrap(), back);
    crate::testing::remove_dir_retry(&dir);
}

fn scratch(what: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/scratch/export-{what}-{}",
        std::process::id()
    ));
    crate::testing::remove_dir_retry(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn exposed(ev: f32) -> Edit {
    let mut e = Edit::default();
    e.light.exposure = ev;
    e
}

/// A shoot of `frames` raws in `dir`, the first with a sidecar at
/// 0.5 EV carrying one export record, opened in a window as a run
/// with `--exposure 1.0` (and `--develop-temperature 4000`, when
/// `temperature`) opens it: the window, the state, the first raw,
/// and its sidecar's bytes on disk.
fn launched(
    dir: &Path,
    frames: usize,
    temperature: bool,
) -> (App, Rc<Shared>, Rc<Worker>, PathBuf, Vec<u8>) {
    let raws: Vec<PathBuf> = (0..frames)
        .map(|i| dir.join(format!("IMG_02{i:02}.CR3")))
        .collect();
    let mut kept = Sidecar::default();
    kept.record(exposed(0.5));
    kept.record_export(
        &exposed(0.5),
        Exported {
            file: "/out/earlier.jpg".into(),
            preset: None,
            at: 1,
            fingerprint: None,
            bytes: None,
            hash: None,
        },
    );
    kept.save(&raws[0]).unwrap();
    let bytes = std::fs::read(Sidecar::path_for(&raws[0])).unwrap();
    let app = crate::testing::window(frames);
    let (state, worker) = crate::testing::state_for(&app, raws.clone());
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        st.sidecars[0] = Sidecar::load_as_file(&raws[0]).unwrap().unwrap();
        st.launch.overrides_at_start = Some((
            0,
            crate::panel::startup::Overrides {
                temperature: temperature.then_some(4000.0),
                exposure: Some(1.0),
                display_curve: None,
            },
        ));
    }
    app.invoke_select(0);
    (app, state, worker, raws[0].clone(), bytes)
}

fn on_disk(raw: &Path) -> Sidecar {
    Sidecar::load_as_file(raw).unwrap().unwrap()
}

/// `--exposure` on a batch export: the command line's value is the
/// panel's, never the sidecar's. The file is written at it, but it
/// is no state of the frame's, so nothing is recorded, and the
/// run's closing save finds nothing to save: the sidecar is left
/// byte for byte as it was, its 0.5 EV state and that state's
/// record with it. The first move ends that, one-shot: 1.0, then
/// 1.5, then 1.0 again is on disk at 1.0.
#[test]
fn a_command_line_exposure_leaves_the_sidecar_as_it_was() {
    let dir = scratch("override");
    let half = exposed(0.5);
    let (app, state, _worker, raw, bytes) = launched(&dir, 1, true);
    state.borrow_mut().window.batch = true;
    let rendered = state.borrow().develop.edit.clone();
    assert_eq!(rendered.light.exposure, 1.0, "the panel's");
    assert_eq!(
        *state.borrow().sidecars[0].current(),
        half,
        "not the sidecar's"
    );

    // The batch export lands, and the run closes with the save it
    // always makes of the open file.
    crate::panel::deliver::deliver(
        &app,
        landed(&raw, &rendered, dir.join("IMG_0200.jpg"), None),
    );
    {
        let mut st = state.borrow_mut();
        let edit = read_edit(&app, &st.develop.edit, st.develop.target);
        crate::panel::edit::save_edit(&mut st, edit);
    }
    assert!(
        std::fs::read(Sidecar::path_for(&raw)).unwrap() == bytes,
        "rewritten"
    );
    assert_eq!(state.borrow().sidecars[0].states(), 2);
    assert_eq!(state.borrow().sidecars[0].exports(1).len(), 1);

    // Moved on the panel, the edit is a state as any would be, and
    // the overrides are done with: moved back to exactly their
    // values, that is a state too, and it is what is on disk.
    app.set_exposure(1.5);
    save(&app, &state);
    assert_eq!(state.borrow().sidecars[0].states(), 3);
    assert_eq!(on_disk(&raw).current().light.exposure, 1.5);
    app.set_exposure(1.0);
    save(&app, &state);
    assert_eq!(state.borrow().sidecars[0].states(), 4);
    assert_eq!(state.borrow().sidecars[0].current().light.exposure, 1.0);
    assert_eq!(on_disk(&raw).current().light.exposure, 1.0);
    crate::testing::remove_dir_retry(&dir);
}

/// Left and come back to, a frame opened under `--exposure` is its
/// sidecar's again: nothing of the override's was recorded on the
/// way out, and on the way back an edit that happens to be the
/// override's values is saved like any other.
#[test]
fn a_frame_left_and_come_back_to_is_its_sidecar_s_again() {
    let dir = scratch("override-return");
    let (app, state, _worker, raw, bytes) = launched(&dir, 2, false);
    app.invoke_select(1);
    assert!(std::fs::read(Sidecar::path_for(&raw)).unwrap() == bytes);
    app.invoke_select(0);
    assert_eq!(app.get_exposure(), 0.5, "the sidecar's, not the override's");
    assert_eq!(state.borrow().develop.edit, exposed(0.5));
    app.set_exposure(1.0);
    save(&app, &state);
    assert_eq!(state.borrow().sidecars[0].states(), 3);
    assert_eq!(*on_disk(&raw).current(), exposed(1.0));
    crate::testing::remove_dir_retry(&dir);
}

/// Undo as the first thing done after an `--exposure` launch goes
/// back from the sidecar's own current state: the override is not
/// recorded on the way, so the redo stack the sidecar carried is
/// still there to walk, and redo lands on the sidecar's states.
#[test]
fn a_first_undo_under_an_override_records_nothing_and_keeps_the_redo() {
    let dir = scratch("override-undo");
    let (app, state, _worker, _raw, _) = launched(&dir, 1, false);
    // The sidecar as a session left it: 0.75 undone, back at 0.5,
    // and the launch's override on the panel at 1.0.
    {
        let mut st = state.borrow_mut();
        let s = &mut st.sidecars[0];
        s.record(exposed(0.75));
        s.undo();
        assert_eq!(*s.current(), exposed(0.5));
        assert_eq!(s.redo.len(), 1);
    }
    assert_eq!(app.get_exposure(), 1.0);

    app.invoke_undo();
    {
        let st = state.borrow();
        let s = &st.sidecars[0];
        assert_eq!(*s.current(), Edit::default());
        assert_eq!(s.states(), 3, "no state for the override");
        assert!(
            (0..s.states()).all(|i| s.state(i) != Some(&exposed(1.0))),
            "the override is no state"
        );
        assert_eq!(s.redo.len(), 2, "the carried redo kept");
        assert!(st.launch.overridden.is_none(), "done with");
    }
    assert_eq!(app.get_exposure(), 0.0);
    app.invoke_redo();
    assert_eq!(*state.borrow().sidecars[0].current(), exposed(0.5));
    app.invoke_redo();
    assert_eq!(*state.borrow().sidecars[0].current(), exposed(0.75));
    crate::testing::remove_dir_retry(&dir);
}

/// A frame never opened, exported in a set: the worker seeds its
/// learned blend from the ISO, as a first open would. The frame the
/// window lists takes that seed as its current state, not a step, the
/// record on it, and the next load reads it back as the seed. The one
/// it does not list keeps its file a frame nobody developed, the
/// export on its start (no state, so a window developing the frame
/// meanwhile joins it), and its next load seeds it as an open does.
#[test]
fn an_export_of_a_frame_never_opened_keeps_its_iso_seed() {
    let seed = greycard_edit::Noise::blend_for_iso(Some(200));
    assert!(seed < 1.0);
    let mut rendered = Edit::default();
    rendered.noise.learned_strength = seed;

    // In the window's list, waiting on its seed.
    let dir = scratch("seed");
    let (listed, gone) = (dir.join("IMG_0300.CR3"), dir.join("IMG_0301.CR3"));
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, vec![listed.clone()]);
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        assert!(crate::rows::wants_seed(&st, 0), "a raw never developed");
    }
    let set = Arc::new(crate::queue::Set::new(
        2,
        Some(dir.clone()),
        crate::export::Settings::default(),
        crate::export::OnExists::Increment,
    ));
    for (i, source) in [&listed, &gone].into_iter().enumerate() {
        crate::panel::deliver::deliver(
            &app,
            Outcome::SetFrameDone {
                set: set.clone(),
                index: i,
                source: source.clone(),
                edit: rendered.clone(),
                version: None,
                done: crate::queue::Done::Exported {
                    path: dir.join(format!("{i}.jpg")),
                    seconds: 1.0,
                    note: None,
                    left_out: Vec::new(),
                    proof: Default::default(),
                },
            },
        );
    }
    assert!(!crate::rows::wants_seed(&state.borrow(), 0), "taken");
    // The one the window had: the seed as current, no step, the
    // record on it.
    let back = Sidecar::load_as_file(&listed).unwrap().unwrap();
    assert_eq!(*back.current(), rendered);
    assert!(back.history.is_empty());
    assert_eq!(back.current_exports.len(), 1);
    let (loaded, seed_again) = crate::panel::browser::load_sidecar(&listed, true);
    assert_eq!(loaded.current().noise.learned_strength, seed);
    assert!(!seed_again, "seeded already");
    // The one it had not: no state, the export on its start.
    let back = Sidecar::load_as_file(&gone).unwrap().unwrap();
    assert!(!back.line.recorded(), "no state");
    assert_eq!(back.current_exports.len(), 1);
    assert!(back.line.last_export.is_some());
    let (_, seed_again) = crate::panel::browser::load_sidecar(&gone, true);
    assert!(seed_again, "seeded at its open");
    crate::testing::remove_dir_retry(&dir);
}

/// A set records one row a frame, each on that frame's own state
/// under the set's preset; a frame that failed records nothing.
#[test]
fn a_set_records_a_row_on_each_frame_it_wrote() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let mut edits = Vec::new();
    {
        let mut st = state.borrow_mut();
        for (i, ev) in [0.25, -0.5, 1.5].into_iter().enumerate() {
            let mut e = Edit::default();
            e.light.exposure = ev;
            st.sidecars[i].record(e.clone());
            edits.push(e);
        }
    }
    let set = Arc::new(
        crate::queue::Set::new(
            3,
            Some(PathBuf::from("/out")),
            crate::export::Settings::default(),
            crate::export::OnExists::Increment,
        )
        .with_preset(Some("Print".into())),
    );
    let files = state.borrow().files.clone();
    for (i, done) in [
        crate::queue::Done::Exported {
            path: PathBuf::from("/out/IMG_0000.jpg"),
            seconds: 1.0,
            note: None,
            left_out: Vec::new(),
            proof: Default::default(),
        },
        crate::queue::Done::Failed {
            message: "no".into(),
        },
        crate::queue::Done::Exported {
            path: PathBuf::from("/out/IMG_0002.jpg"),
            seconds: 1.0,
            note: None,
            left_out: Vec::new(),
            proof: Default::default(),
        },
    ]
    .into_iter()
    .enumerate()
    {
        crate::panel::deliver::deliver(
            &app,
            Outcome::SetFrameDone {
                set: set.clone(),
                index: i,
                source: files[i].clone(),
                edit: edits[i].clone(),
                version: None,
                done,
            },
        );
    }
    let st = state.borrow();
    for (i, want) in [Some("/out/IMG_0000.jpg"), None, Some("/out/IMG_0002.jpg")]
        .into_iter()
        .enumerate()
    {
        let s = &st.sidecars[i];
        assert_eq!(s.states(), 2, "frame {i}");
        match want {
            Some(file) => {
                assert_eq!(s.current_exports.len(), 1, "frame {i}");
                assert_eq!(s.current_exports[0].file, file);
                assert_eq!(s.current_exports[0].preset.as_deref(), Some("Print"));
                assert_eq!(
                    s.current_exports[0].label(),
                    format!("{} · Print", &file[5..])
                );
            }
            None => assert!(s.current_exports.is_empty(), "frame {i}"),
        }
    }
}

/// A develop landing with `sources` for the state developing now.
fn land(app: &App, state: &Rc<Shared>, sources: Vec<greycard_edit::retouch::Patch>) {
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(
        app,
        crate::worker::Outcome::Developed {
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
            sources,
            learned: crate::worker::LearnedReport::Off,
            fills: crate::worker::FillReport::default(),
            settles: false,
        },
    );
}

/// Issue 7, with the slow develop's order: a clone spot placed,
/// the panel's save firing before the develop lands, then the
/// develop landing with the source the engine chose. One undo
/// takes the spot away, and stays undone when that state's own
/// develop lands; a redo brings the spot back with its source.
#[test]
fn one_undo_takes_a_clone_spot_away_when_its_source_lands_after_the_save() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    assert_eq!(state.borrow().current, Some(0));

    app.invoke_retouch_toggled("Clone".into());
    app.invoke_place_pressed(10.0, 10.0, false);
    app.invoke_place_released();
    let placed = {
        let st = state.borrow();
        assert_eq!(st.develop.edit.retouch.patches.len(), 1);
        assert!(st.develop.edit.retouch.patches[0].source.is_none());
        st.develop.edit.retouch.patches[0].clone()
    };
    let spots = |state: &Rc<Shared>| {
        state.borrow().sidecars[0]
            .current()
            .retouch
            .patches
            .iter()
            .map(|p| p.source)
            .collect::<Vec<_>>()
    };

    // The save timer fires first: the spot is recorded sourceless.
    {
        let mut st = state.borrow_mut();
        let edit = crate::panel::edit::read_edit(&app, &st.develop.edit, st.develop.target);
        crate::panel::edit::save_edit(&mut st, edit);
    }
    let before = state.borrow().sidecars[0].states();
    assert_eq!(spots(&state), vec![None]);

    // The develop lands with the source: it completes that state.
    let source = [0.05, -0.02];
    let developed = greycard_edit::retouch::Patch {
        source: Some(source),
        ..placed
    };
    land(&app, &state, vec![developed]);
    assert_eq!(state.borrow().sidecars[0].states(), before, "no new step");
    assert_eq!(spots(&state), vec![Some(source)]);
    assert_eq!(
        state.borrow().develop.edit.retouch.patches[0].source,
        Some(source)
    );

    // One undo, and the spot is gone.
    app.invoke_undo();
    assert_eq!(spots(&state), vec![]);
    assert!(state.borrow().develop.edit.retouch.patches.is_empty());
    // That state's develop lands, and nothing comes back.
    land(&app, &state, Vec::new());
    assert_eq!(spots(&state), vec![]);
    assert_eq!(state.borrow().sidecars[0].redo.len(), 1, "the redo stays");

    // A redo brings the spot back with its source, and its
    // develop chooses nothing.
    app.invoke_redo();
    assert_eq!(spots(&state), vec![Some(source)]);
    land(&app, &state, Vec::new());
    assert_eq!(state.borrow().sidecars[0].states(), before);
    app.invoke_undo();
    assert_eq!(spots(&state), vec![]);
}

/// A spot deleted while its develop is in flight, and another
/// placed elsewhere that takes its id: the develop landing with
/// the first spot's source gives the second nothing. Likewise a
/// sourceless spot resized while its develop is in flight.
#[test]
fn a_source_lands_only_on_the_patch_it_was_chosen_for() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.invoke_retouch_toggled("Clone".into());
    app.invoke_place_pressed(10.0, 10.0, false);
    app.invoke_place_released();
    let first = state.borrow().develop.edit.retouch.patches[0].clone();
    let developed = greycard_edit::retouch::Patch {
        source: Some([0.05, -0.02]),
        ..first.clone()
    };

    // The save records the first spot; then it is deleted, and
    // another placed elsewhere, before the develop lands.
    {
        let mut st = state.borrow_mut();
        let edit = crate::panel::edit::read_edit(&app, &st.develop.edit, st.develop.target);
        crate::panel::edit::save_edit(&mut st, edit);
    }
    app.set_patch(0);
    app.invoke_delete_patch();
    assert!(state.borrow().develop.edit.retouch.patches.is_empty());
    app.invoke_place_pressed(10.0, 10.0, false);
    app.invoke_place_released();
    {
        let mut st = state.borrow_mut();
        // Wherever the test window puts it, somewhere else.
        st.develop.edit.retouch.patches[0].points = vec![[0.8, 0.2]];
        let second = &st.develop.edit.retouch.patches[0];
        assert_eq!(second.id, first.id, "the id is reused");
        assert_ne!(second.points, first.points);
    }
    let states = state.borrow().sidecars[0].states();
    land(&app, &state, vec![developed.clone()]);
    assert!(
        state.borrow().develop.edit.retouch.patches[0]
            .source
            .is_none()
    );
    // The sidecar's state with the first spot is completed, with
    // that spot's own source, and nothing is recorded.
    assert_eq!(state.borrow().sidecars[0].states(), states);
    assert_eq!(
        state.borrow().sidecars[0].current().retouch.patches,
        vec![developed.clone()]
    );

    // Resized while in flight: the same id and place, but not the
    // spot the develop chose for.
    {
        let mut st = state.borrow_mut();
        st.develop.edit.retouch.patches[0].points = first.points.clone();
        st.develop.edit.retouch.patches[0].radius = first.radius * 2.0;
    }
    land(&app, &state, vec![developed]);
    assert!(
        state.borrow().develop.edit.retouch.patches[0]
            .source
            .is_none()
    );
}

/// The rests a slider's timers wait out: the develop's debounce
/// and the panel's save, fired as the event loop fires them.
fn rest() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::SAVE_MS + 1,
    ));
    slint::platform::update_timers_and_animations();
}

/// Click the history's row for the state at `index`.
fn click_state(app: &App, state: &Rc<Shared>, index: usize) {
    let row = state.borrow().sidecars[0]
        .row_of_state(index)
        .expect("a row for every state");
    app.invoke_history_clicked(row as i32);
}

/// The global exposure of every state, oldest first, and where
/// the current one sits.
fn walk(state: &Rc<Shared>) -> (Vec<f32>, usize) {
    let st = state.borrow();
    let s = &st.sidecars[0];
    let all = (0..s.states())
        .map(|i| s.state(i).unwrap().light.exposure)
        .collect();
    (all, s.position())
}

/// The chosen mask stays chosen through an Undo that brings back one
/// above it and a Redo that takes that away again, so the sliders are its
/// own; a mask the step takes away leaves none chosen, not its neighbor.
#[test]
fn an_undo_keeps_the_chosen_mask_and_not_its_place() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    for ev in [0.2, 0.4] {
        app.invoke_new_mask();
        app.set_exposure(ev);
        app.invoke_view_changed();
        save(&app, &state);
    }
    // The chosen mask's name, and what its slider shows.
    let chosen = || {
        let st = state.borrow();
        let target = st.develop.target;
        assert_eq!(app.get_target(), target.map_or(0, |t| t as i32 + 1));
        target.map(|t| {
            let name = st.develop.edit.adjustments[t].name.clone();
            (name, app.get_exposure())
        })
    };
    let first = || Some(("Mask 1".to_string(), 0.2));
    let second = || Some(("Mask 2".to_string(), 0.4));

    // The first deleted, the second chosen in its place.
    app.invoke_target_changed(1);
    assert_eq!(chosen(), first());
    crate::testing::delete_mask(&app);
    save(&app, &state);
    app.invoke_target_changed(1);
    assert_eq!(chosen(), second());
    app.invoke_undo();
    assert_eq!(state.borrow().develop.edit.adjustments.len(), 2);
    assert_eq!(chosen(), second(), "the first is back above it");
    app.invoke_redo();
    assert_eq!(state.borrow().develop.edit.adjustments.len(), 1);
    assert_eq!(chosen(), second(), "and gone again");

    // A slider moved after the Undo is the chosen mask's.
    app.invoke_undo();
    app.set_exposure(0.6);
    app.invoke_view_changed();
    save(&app, &state);
    let shown: Vec<f32> = (state.borrow().sidecars[0].current().adjustments.iter())
        .map(|a| a.look.light.exposure)
        .collect();
    assert_eq!(shown, [0.2, 0.6]);

    // A copy of the first, chosen between the two: undone, it is gone.
    app.invoke_mask_duplicated(0);
    assert_eq!(state.borrow().develop.target, Some(1));
    app.invoke_undo();
    assert_eq!(state.borrow().develop.edit.adjustments.len(), 2);
    assert_eq!(chosen(), None, "not the mask after it");
}

/// A click back in the history with a mask chosen, over states
/// that differ only in what the finish draws (the global look
/// here): nothing recorded by whatever comes after it, and the
/// rows above it still there to click forward to. The panel's
/// edit kept the newest state's global look and masks behind the
/// chosen mask's look, since that jump needed no develop, so the
/// next read of the panel was news to the history and its save
/// cut the rows above.
#[test]
fn a_click_back_keeps_the_rows_above_it_through_what_follows() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    app.set_panel_tab("Masks".into());
    app.invoke_new_mask();
    app.invoke_target_changed(1);
    save(&app, &state);
    // Four global steps, each saved as the save timer saves it, on
    // the Develop tab, where Global is chosen.
    app.set_panel_tab("Develop".into());
    app.invoke_target_changed(0);
    for ev in [0.2, 0.4, 0.6, 0.8] {
        app.set_exposure(ev);
        app.invoke_view_changed();
        rest();
    }
    let steps = vec![0.0, 0.0, 0.2, 0.4, 0.6, 0.8];
    assert_eq!(walk(&state), (steps.clone(), 5));
    // The mask chosen again, as it was when the rows were clicked.
    app.set_panel_tab("Masks".into());
    app.invoke_target_changed(1);

    // Two back, and the panel reads as that state.
    click_state(&app, &state, 3);
    assert_eq!(walk(&state), (steps.clone(), 3));
    let panel_is_current = |state: &Rc<Shared>| {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target) == st.sidecars[0].current().clone()
    };
    assert!(
        panel_is_current(&state),
        "the panel reads as the row clicked"
    );
    assert_eq!(undone(&app), [true, true, false, false, false, false]);

    // A develop landing, the timers running out, and nothing moves.
    land(&app, &state, Vec::new());
    rest();
    save(&app, &state);
    assert_eq!(walk(&state), (steps.clone(), 3));

    // Away to the other frame and back.
    app.invoke_select(1);
    app.invoke_select(0);
    rest();
    assert_eq!(walk(&state), (steps.clone(), 3));

    // Forward a row, then straight on to the newest.
    click_state(&app, &state, 4);
    assert_eq!(walk(&state), (steps.clone(), 4));
    assert!(panel_is_current(&state));
    click_state(&app, &state, 5);
    rest();
    assert_eq!(walk(&state), (steps.clone(), 5));

    // Back past the mask's making, two clicks in a row with the
    // timers running out after: the mask goes with the state, and
    // comes back with the one forward.
    click_state(&app, &state, 2);
    click_state(&app, &state, 0);
    rest();
    assert_eq!(walk(&state), (steps.clone(), 0));
    assert!(state.borrow().develop.edit.adjustments.is_empty());
    assert!(panel_is_current(&state));
    click_state(&app, &state, 3);
    rest();
    assert_eq!(walk(&state), (steps.clone(), 3));
    assert_eq!(state.borrow().develop.edit.adjustments.len(), 1);
    assert!(panel_is_current(&state));

    // An undo and a redo go the same way.
    app.invoke_undo();
    rest();
    assert_eq!(walk(&state), (steps.clone(), 2));
    assert!(panel_is_current(&state));
    app.invoke_redo();
    rest();
    assert_eq!(walk(&state), (steps, 3));
}

/// A snapshot just taken waits for its name. A click anywhere
/// else ends the naming and keeps what was typed, and from then on
/// a click on the row restores it. Left in naming mode, the row
/// took every later click as a name to edit and nothing could
/// restore it.
#[test]
fn a_click_away_from_a_new_snapshot_s_name_ends_the_naming() {
    use crate::testing;

    let app = testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = testing::state_for(&app, testing::folder(1));
    app.invoke_select(0);

    app.invoke_snapshot_taken();
    assert_eq!(
        app.get_snapshot_editing(),
        0,
        "the new row waits for its name"
    );
    testing::type_text(&app, "Keep");
    // The pointer crossing the picture does not end the naming:
    // the picture takes the keys on hover otherwise.
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(750.0, 450.0),
        });
    assert_eq!(app.get_snapshot_editing(), 0, "a hover leaves the naming");
    // A click on the picture, nowhere near the row, ends it.
    testing::click(&app, 750.0, 450.0);
    assert_eq!(app.get_snapshot_editing(), -1, "the naming ended");
    assert_eq!(state.borrow().sidecars[0].snapshots[0].name, "Keep");

    // The row is a button again: a click restores, once the
    // double-click's window has passed.
    let (at, size) = snapshot_part(&app, 0, "SnapshotsSection::snapshot-row");
    testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert_eq!(
        app.get_snapshot_editing(),
        -1,
        "a single click does not rename"
    );
    past_double_click();
    assert!(
        crate::testing::toast(&app)
            .as_str()
            .contains("Keep is the current state"),
        "{}",
        crate::testing::toast(&app)
    );
}

/// The time a click on a snapshot's row waits before it restores:
/// past the double-click's window, fired as the event loop fires
/// it.
fn past_double_click() {
    slint::platform::update_timers_and_animations();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(600));
    slint::platform::update_timers_and_animations();
}

/// A snapshot's row says what a click does, in its icons: the
/// restore icon restores at once, the rename icon opens the name
/// and restores nothing, and a double-click on the row renames
/// without its first click restoring on the way, which it did
/// when the row restored on every click.
#[test]
fn a_snapshot_s_icons_restore_and_rename_and_a_double_click_only_renames() {
    use crate::testing;
    use slint::platform::Key;

    let app = testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = testing::state_for(&app, testing::folder(1));
    app.invoke_select(0);
    app.invoke_snapshot_taken();
    testing::type_text(&app, "Base");
    testing::press(&app, Key::Return);
    assert_eq!(app.get_snapshot_editing(), -1);
    assert_eq!(state.borrow().sidecars[0].snapshots[0].name, "Base");
    // A step past the snapshot, so a restore has somewhere to go.
    app.set_exposure(1.0);
    app.invoke_view_changed();
    rest();
    let exposure = |state: &Rc<Shared>| state.borrow().sidecars[0].current().light.exposure;
    assert_eq!(exposure(&state), 1.0);
    let middle = |(at, size): (slint::LogicalPosition, slint::LogicalSize)| {
        (at.x + size.width / 2.0, at.y + size.height / 2.0)
    };

    // The pencil: its words on hover, then the name open for
    // typing, and nothing restored, then or later.
    let (x, y) = middle(snapshot_part(&app, 0, "SnapshotsSection::rename"));
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x, y),
        });
    // The row's hover is a changed handler's, run with the loop.
    slint::platform::update_timers_and_animations();
    assert!(
        app.get_status().as_str().contains("click to rename it"),
        "{}",
        app.get_status()
    );
    testing::click(&app, x, y);
    assert_eq!(app.get_snapshot_editing(), 0, "the name is open");
    past_double_click();
    assert_eq!(exposure(&state), 1.0, "the rename icon restores nothing");
    testing::press(&app, Key::Escape);
    assert_eq!(app.get_snapshot_editing(), -1);

    // A double-click on the row: the name, and no restore.
    let (x, y) = middle(snapshot_part(&app, 0, "SnapshotsSection::snapshot-row"));
    testing::click(&app, x, y);
    testing::click(&app, x, y);
    assert_eq!(app.get_snapshot_editing(), 0, "a double-click renames");
    past_double_click();
    assert_eq!(exposure(&state), 1.0, "and its first click did not restore");
    testing::press(&app, Key::Escape);
    assert_eq!(app.get_snapshot_editing(), -1);

    // The restore icon: back to the snapshot at once.
    // The pointer comes to it first, as a hand does, and its
    // words are up before the press.
    let (x, y) = middle(snapshot_part(&app, 0, "SnapshotsSection::restore"));
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x, y),
        });
    slint::platform::update_timers_and_animations();
    assert!(
        app.get_status().as_str().contains("click to restore it"),
        "{}",
        app.get_status()
    );
    // Resting on the icon, its name comes up at the pointer too;
    // the press takes it down.
    assert_eq!(app.get_tip_text(), "", "no hover text before the rest");
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(800));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        app.get_tip_text(),
        "Restore",
        "the icon's word after a rest"
    );
    testing::click(&app, x, y);
    assert_eq!(app.get_tip_text(), "", "the press took the hover text down");
    assert_eq!(exposure(&state), 0.0, "restored");
    assert_eq!(app.get_snapshot_editing(), -1, "and not renamed");
    assert_eq!(testing::toast(&app), "Base restored");
}

/// The part `part` (its row, its restore or rename icon) of the
/// snapshot `i` in the list, each keyed by the snapshot's place,
/// scrolled into the panel's view.
fn snapshot_part(app: &App, i: usize, part: &str) -> (slint::LogicalPosition, slint::LogicalSize) {
    crate::testing::by_key(app, part, i)
}

/// A frame with a snapshot named `name`, the naming over.
fn named_snapshot(app: &App, name: &str) {
    app.invoke_snapshot_taken();
    crate::testing::type_text(app, name);
    crate::testing::press(app, slint::platform::Key::Return);
    assert_eq!(app.get_snapshot_editing(), -1);
}

/// A restore still waiting out the double-click's window is for
/// the frame its row was clicked on: another frame chosen in the
/// meantime drops it, rather than restoring the new frame's
/// snapshot of that number. Left alone, the wait ends in the
/// restore.
#[test]
fn a_waiting_restore_is_dropped_when_the_frame_changes() {
    use crate::testing;
    use std::cell::Cell;

    let app = testing::window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = testing::state_for(&app, testing::folder(2));
    app.invoke_select(0);
    named_snapshot(&app, "Base");
    let restores = Rc::new(Cell::new(0));
    {
        let restores = restores.clone();
        app.on_snapshot_restored(move |_| restores.set(restores.get() + 1));
    }
    let (at, size) = snapshot_part(&app, 0, "SnapshotsSection::snapshot-row");
    let (x, y) = (at.x + size.width / 2.0, at.y + size.height / 2.0);

    testing::click(&app, x, y);
    past_double_click();
    assert_eq!(restores.get(), 1, "a click alone restores");

    // Past the double-click's window, so the next click is a
    // first click again.
    past_double_click();
    testing::click(&app, x, y);
    app.invoke_select(1);
    past_double_click();
    past_double_click();
    assert_eq!(restores.get(), 1, "nothing restored on either frame");
}

/// The pencil on one row while another row's new name is being
/// typed leaves the typing alone: opening the other name would
/// take the text box away without ending its naming, and the
/// typed name with it.
#[test]
fn the_pencil_leaves_a_name_being_typed_on_another_row() {
    use crate::testing;

    let app = testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = testing::state_for(&app, testing::folder(1));
    app.invoke_select(0);
    named_snapshot(&app, "Base");
    app.invoke_snapshot_taken();
    assert_eq!(app.get_snapshot_editing(), 1);
    testing::type_text(&app, "Two");

    let (at, size) = snapshot_part(&app, 0, "SnapshotsSection::rename");
    testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert_ne!(app.get_snapshot_editing(), 0, "the other name stays shut");
    if app.get_snapshot_editing() == 1 {
        testing::press(&app, slint::platform::Key::Return);
    }
    assert_eq!(app.get_snapshot_editing(), -1);
    let names: Vec<String> = state.borrow().sidecars[0]
        .snapshots
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert_eq!(names, ["Base", "Two"], "the typed name kept");
}

/// An undone state whose masks wait on a shape nothing can measure
/// (§724), its row clicked over a panel moved on the state before it:
/// refused, nothing recorded, the state still there to go to and as
/// written. With the panel unmoved the click goes to it, as written,
/// and the frame is read-only on it.
#[test]
fn a_waiting_undone_row_clicked_over_a_moved_panel_is_refused() {
    use i_slint_backend_testing::ElementHandle;
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1200.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    state.borrow_mut().sidecars[0] = crate::testing::waiting_sidecar();
    let written = state.borrow().sidecars[0].current_written().into_owned();
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    let click = |index: usize| {
        let row = state.borrow().sidecars[0]
            .row_of_state(index)
            .expect("a row for every state");
        // A pointer move first, so the rows just drawn are there.
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        ElementHandle::find_by_element_id(&app, "HistorySection::history-row")
            .nth(row)
            .expect("the row is drawn")
            .invoke_accessible_default_action();
    };
    // Back to the state before it, which has nothing placed.
    click(0);
    assert_eq!(state.borrow().sidecars[0].position(), 0);
    assert!(!state.borrow().sidecars[0].current_waits());
    // The panel moved on it, and the waiting state's row clicked.
    app.set_exposure(0.7);
    click(1);
    {
        let st = state.borrow();
        let s = &st.sidecars[0];
        assert_eq!(s.position(), 0, "not gone to");
        assert!(s.history.is_empty(), "nothing recorded");
        assert_eq!(s.redo.len(), 1, "still there to go to");
        assert!(s.waits_at(1));
    }
    // The panel unmoved: gone to, as written, and read-only.
    app.set_exposure(0.0);
    click(1);
    let st = state.borrow();
    let s = &st.sidecars[0];
    assert_eq!(s.position(), 1);
    assert!(s.current_waits());
    assert_eq!(s.current_written().into_owned(), written);
}

/// The frame menu up over strip frame `i`, by a right-click there.
fn open_frame_menu(app: &App, i: usize) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (x, y) = crate::testing::strip_cell(app, i);
    let position = slint::LogicalPosition::new(x, y);
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Right,
        },
        WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Right,
        },
    ] {
        app.window().dispatch_event(event);
    }
    assert!(app.get_menu_up(), "the menu is up");
}

/// The frame menu's Clear history, as the window shows it: an entry
/// has no id of ours (Slint draws the menu's entries itself), so it is
/// known by its title.
fn clear_entry(app: &App) -> i_slint_backend_testing::ElementHandle {
    let title = crate::i18n::text("Clear history");
    let found: Vec<_> = crate::testing::menu_entries(app)
        .into_iter()
        .filter(|e| e.accessible_label().as_deref() == Some(title.as_str()))
        .collect();
    assert_eq!(found.len(), 1, "one Clear history in the frame menu");
    found.into_iter().next().unwrap()
}

/// Clear history chosen from the frame menu over the open frame `i`,
/// by a click on its entry; the menu closed after, whatever it did.
fn choose_clear(app: &App, i: usize) {
    open_frame_menu(app, i);
    clear_entry(app).mock_single_click(slint::platform::PointerEventButton::Left);
    for _ in 0..5 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(5));
        slint::platform::update_timers_and_animations();
    }
    if app.get_menu_up() {
        crate::testing::press(app, slint::platform::Key::Escape);
    }
    assert!(!app.get_menu_up());
}

/// Clear history (discussion 167): in the frame menu, greyed out on a
/// fresh frame, where a click on it does nothing; chosen, it takes out
/// every state but the Original and the current one, the snapshot kept
/// and the edit unchanged, and Undo puts them back.
#[test]
fn the_frame_menu_clears_the_open_frames_history_and_undo_puts_it_back() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    // A fresh frame: there, and greyed out.
    open_frame_menu(&app, 0);
    assert!(!app.get_menu_can_clear_history());
    crate::testing::press(&app, slint::platform::Key::Escape);

    // Three steps and a snapshot.
    for ev in [0.3, 0.6] {
        app.set_exposure(ev);
        save(&app, &state);
    }
    app.invoke_snapshot_taken();
    app.set_exposure(0.9);
    save(&app, &state);
    let (current, snapshots) = {
        let st = state.borrow();
        let s = &st.sidecars[0];
        assert_eq!(s.history.len(), 3);
        (s.current().clone(), s.snapshots.clone())
    };
    choose_clear(&app, 0);
    {
        let st = state.borrow();
        let s = &st.sidecars[0];
        assert_eq!(s.history.len(), 1, "the Original and the current state");
        assert_eq!(s.current(), &current, "the edit unchanged");
        assert_eq!(s.snapshots, snapshots);
        assert_eq!(s.cleared.len(), 2);
        assert!(!s.can_clear_history());
    }
    assert_eq!(app.get_history_rows().row_count(), 2);
    assert!(app.get_can_undo());
    // Undo takes the clear back, the edit still the same; Redo clears
    // again.
    app.invoke_undo();
    {
        let st = state.borrow();
        let s = &st.sidecars[0];
        assert_eq!(s.history.len(), 3);
        assert_eq!(s.current(), &current);
        assert!(s.cleared.is_empty());
    }
    assert_eq!(app.get_history_rows().row_count(), 4);
    assert!(app.get_can_redo());
    app.invoke_redo();
    assert_eq!(state.borrow().sidecars[0].history.len(), 1);
    assert_eq!(state.borrow().sidecars[0].current(), &current);
}

/// Two edits undone back to the Original, then Clear history: what was
/// undone goes, with no history to clear, and Undo brings it back to
/// redo.
#[test]
fn clear_history_back_at_the_original_takes_what_was_undone() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    for ev in [0.3, 0.6] {
        app.set_exposure(ev);
        save(&app, &state);
    }
    app.invoke_undo();
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].history.len(), 0);
    assert_eq!(state.borrow().sidecars[0].redo.len(), 2);
    choose_clear(&app, 0);
    {
        let st = state.borrow();
        let s = &st.sidecars[0];
        assert!(s.history.is_empty() && s.redo.is_empty());
        assert_eq!(s.cleared.len(), 2);
    }
    assert!(!app.get_can_redo());
    assert!(app.get_can_undo());
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].redo.len(), 2);
    app.invoke_redo();
    assert_eq!(state.borrow().sidecars[0].redo.len(), 0, "cleared again");
    assert_eq!(app.get_exposure(), 0.0);
}

/// A mark made before Clear history is older than the clear: the first
/// undo takes back the clear, the mark after it. And back at the
/// Original, with only undone steps cleared, the clear is still the
/// keys' undo before the session's marks.
#[test]
fn an_undo_takes_back_a_clear_before_an_older_mark() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let history = |state: &Rc<Shared>| state.borrow().sidecars[0].history.len();
    let rating = |state: &Rc<Shared>| state.borrow().sidecars[0].meta.rating;
    // An edit, a mark, a clear.
    for ev in [0.3, 0.6] {
        app.set_exposure(ev);
        save(&app, &state);
    }
    app.invoke_meta_key("3".into());
    assert_eq!(rating(&state), 3);
    choose_clear(&app, 0);
    assert_eq!(history(&state), 1);
    app.invoke_undo();
    assert_eq!(history(&state), 2, "the clear first");
    assert_eq!(rating(&state), 3);
    app.invoke_undo();
    assert_eq!(rating(&state), 0, "then the mark");
    assert_eq!(history(&state), 2);

    // A mark, the edits undone to the Original, a clear of what was
    // undone: the clear first.
    app.invoke_meta_key("4".into());
    // The mark back, then both edits.
    for _ in 0..3 {
        app.invoke_undo();
    }
    {
        let st = state.borrow();
        assert_eq!(st.sidecars[0].history.len(), 0);
        assert_eq!(st.sidecars[0].redo.len(), 2);
    }
    app.invoke_meta_key("5".into());
    choose_clear(&app, 0);
    assert!(state.borrow().sidecars[0].redo.is_empty());
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].redo.len(), 2, "the clear first");
    assert_eq!(rating(&state), 5, "the mark kept");
}

/// A sidecar read-only (a newer build's file) offers no Clear history,
/// though its history has something to clear. And the entry greyed out
/// takes no click: the menu put up over the read-only file, the file
/// made writable under it, a click on the entry still clears nothing
/// (the testing backend says nothing of an entry's being enabled, so
/// this is how the `enabled` binding is held to).
#[test]
fn clear_history_is_not_offered_on_a_read_only_sidecar() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    for ev in [0.3, 0.6] {
        app.set_exposure(ev);
        save(&app, &state);
    }
    state.borrow_mut().sidecars[0].newer = Some(99);
    assert!(state.borrow().sidecars[0].read_only());
    choose_clear(&app, 0);
    assert_eq!(state.borrow().sidecars[0].history.len(), 2);
    assert!(state.borrow().sidecars[0].cleared.is_empty());
    open_frame_menu(&app, 0);
    assert!(!app.get_menu_can_clear_history());
    state.borrow_mut().sidecars[0].newer = None;
    clear_entry(&app).mock_single_click(slint::platform::PointerEventButton::Left);
    assert_eq!(state.borrow().sidecars[0].history.len(), 2, "greyed out");
    if app.get_menu_up() {
        crate::testing::press(&app, slint::platform::Key::Escape);
    }
    // Writable, the menu offers it again, and a click clears.
    choose_clear(&app, 0);
    assert_eq!(state.borrow().sidecars[0].history.len(), 1);
}

/// A history row's preview is the frame's it was hovered on: another
/// frame opened under a still pointer (whose row says nothing of its
/// hover going) is drawn under its own panel, not the row's state,
/// which would leave every slider seeming dead.
#[test]
fn a_rows_preview_ends_when_another_frame_opens() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    for ev in [0.3, 0.6] {
        app.set_exposure(ev);
        save(&app, &state);
    }
    app.invoke_history_hovered(1);
    assert!(state.borrow().develop.peek.is_some(), "a row's preview");
    app.invoke_select(1);
    let st = state.borrow();
    assert!(st.develop.peek.is_none(), "the last frame's");
    assert!(st.develop.status_kept.is_none() && st.develop.view_kept.is_none());
}

/// The history panel's rows as built, newest first, found by their id,
/// and which of them is shown chosen.
fn history_rows(app: &App) -> (usize, Vec<usize>) {
    let rows = crate::testing::all_by_id(app, "HistorySection::history-row");
    let chosen = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.accessible_item_selected() == Some(true))
        .map(|(i, _)| i)
        .collect();
    (rows.len(), chosen)
}

/// The LENS section's switch pressed, and the panel's save timer run
/// out, as a click and a pause make a step.
fn flip_lens(app: &App) {
    press_lens(app);
    rest();
}

/// The LENS section's switch pressed, the save timer left running.
fn press_lens(app: &App) {
    crate::testing::section_bounds(app, "LensSection", "Section::header-switch");
    crate::testing::section_part(app, "LensSection", "Section::header-switch")
        .expect("the lens's switch")
        .invoke_accessible_default_action();
}

/// A window on one frame, open in Develop with its exposure moved and
/// saved, the history pane open.
fn flip_window() -> (App, Rc<Shared>) {
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    app.set_collapsed_history(false);
    app.set_exposure(0.5);
    save(&app, &state);
    (app, state)
}

/// The lens's switch as the frame's line has it now.
fn lens_on(state: &Rc<Shared>) -> bool {
    state.borrow().sidecars[0].current().lens.enabled
}

/// Flipped off and rested, flipped back on and Undo at once: the
/// flip back is a step of its own, so Undo takes it back and the
/// switch is off, the flip's step still there; Redo puts it on again.
#[test]
fn undo_at_once_after_a_flip_back_takes_the_flip_back_back() {
    let (app, state) = flip_window();
    let n = state.borrow().sidecars[0].states();
    flip_lens(&app);
    assert!(!lens_on(&state));
    press_lens(&app);
    app.invoke_undo_edit();
    assert!(!lens_on(&state), "the switch off again");
    assert!(!app.get_lens_enabled(), "on the panel too");
    assert_eq!(state.borrow().sidecars[0].states(), n + 2);
    assert!(app.get_can_redo());
    rest();
    assert!(!lens_on(&state), "the timer after records nothing");
    app.invoke_redo_edit();
    assert!(lens_on(&state));
}

/// Flipped off and rested, flipped back on and the flip's row clicked
/// before the save timer runs out: that state, the flip off, and the
/// list shows it chosen; the flip back is a step left to redo.
#[test]
fn a_click_at_once_after_a_flip_back_goes_to_the_row_clicked() {
    let (app, state) = flip_window();
    let n = state.borrow().sidecars[0].states();
    flip_lens(&app);
    let flipped = state.borrow().sidecars[0].current().clone();
    press_lens(&app);
    app.invoke_history_clicked(0);
    assert_eq!(*state.borrow().sidecars[0].current(), flipped);
    assert!(!app.get_lens_enabled());
    assert_eq!(state.borrow().sidecars[0].states(), n + 2);
    assert_eq!(app.get_history_current(), 1, "the flip chosen");
    assert_eq!(app.get_history_rows().row_count(), n + 2);
    rest();
    assert_eq!(*state.borrow().sidecars[0].current(), flipped);
}

/// Flipped off, an export of it begun, flipped back on at rest before
/// the export lands: the flip's step stays, for the export's record,
/// which then has its row and the frame its badge. Once it has landed
/// nothing holds the state, and a flip back takes its step back again.
#[test]
fn a_flip_back_keeps_a_step_an_export_still_holds() {
    let (app, state) = flip_window();
    let n = state.borrow().sidecars[0].states();
    flip_lens(&app);
    let (source, sent) = {
        let st = state.borrow();
        (st.files[0].clone(), st.sidecars[0].current().clone())
    };
    let set = crate::panel::deliver::start_set(
        &mut state.borrow_mut(),
        &app,
        crate::panel::deliver::Pending {
            frames: vec![(source.clone(), sent.clone(), 0, false, None)],
            folder: Some(PathBuf::from("/out")),
            sub: None,
            settings: crate::export::Settings::default(),
            preset: None,
            stems: vec!["IMG_0000".into()],
        },
        crate::export::OnExists::Increment,
    )
    .expect("the set begun");
    flip_lens(&app);
    assert!(lens_on(&state), "flipped back");
    assert_eq!(state.borrow().sidecars[0].states(), n + 2, "the flip kept");
    crate::panel::deliver::deliver(
        &app,
        Outcome::SetFrameDone {
            set: set.clone(),
            index: 0,
            source,
            edit: sent,
            version: None,
            done: crate::queue::Done::Exported {
                path: PathBuf::from("/out/IMG_0000.jpg"),
                seconds: 1.0,
                note: None,
                left_out: Vec::new(),
                proof: Default::default(),
            },
        },
    );
    assert!(
        rows(&app).iter().any(|(_, exported)| *exported),
        "{:?}",
        rows(&app)
    );
    assert!(marks(&app, 0).1, "the frame's export badge");
    assert!(state.borrow().work.export_held.is_empty());
    let m = state.borrow().sidecars[0].states();
    flip_lens(&app);
    flip_lens(&app);
    assert_eq!(
        state.borrow().sidecars[0].states(),
        m,
        "nothing holds it now"
    );
}

/// A section's switch flipped and flipped back through the window, a
/// pause between: one step and then none, the History's rows as they
/// were before the flip, the current one chosen, Redo greyed; and so
/// in a list long enough to scroll, scrolled to its foot.
#[test]
fn a_switch_flipped_back_leaves_the_history_as_it_was() {
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_panel_tab("Develop".into());
    app.set_collapsed_history(false);
    app.set_exposure(0.5);
    save(&app, &state);
    let states = || state.borrow().sidecars[0].states();
    assert_eq!(states(), 2);
    assert_eq!(history_rows(&app), (2, vec![0]));

    flip_lens(&app);
    assert_eq!(states(), 3, "the flip is a step");
    assert_eq!(history_rows(&app), (3, vec![0]));
    flip_lens(&app);
    assert_eq!(states(), 2, "flipped back, the step goes");
    assert_eq!(history_rows(&app), (2, vec![0]));
    assert_eq!(app.get_history_current(), 0);
    assert!(!app.get_can_redo());
    assert!(app.get_can_undo());

    // A list that scrolls, wheeled to its foot, where only its oldest
    // rows are built: the row that goes is out of view, the foot stays
    // in reach with the rows filling the list, and the chosen row is
    // the current one when the list is wheeled back up.
    for n in 0..30 {
        app.set_exposure(1.0 + n as f32 / 10.0);
        save(&app, &state);
    }
    let n = states();
    let shown = history_rows(&app).0;
    assert!(shown < n, "the list scrolls: {shown} of {n} rows built");
    // Wheeled at the middle of the rows built, which is inside the
    // list: the first row built can lie mostly above the list's top,
    // clipped, and a wheel at its own middle then misses the list.
    let wheel = |app: &App, dy: f32| {
        let rows = crate::testing::all_by_id(app, "HistorySection::history-row");
        let (first, last) = (&rows[0], &rows[rows.len() - 1]);
        let (at, size) = (first.absolute_position(), first.size());
        let foot = last.absolute_position().y + last.size().height;
        for _ in 0..40 {
            app.window()
                .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                    position: slint::LogicalPosition::new(
                        at.x + size.width / 2.0,
                        (at.y + foot) / 2.0,
                    ),
                    delta_x: 0.0,
                    delta_y: dy,
                });
        }
    };
    let foot = |app: &App| {
        let rows = crate::testing::all_by_id(app, "HistorySection::history-row");
        let last = rows.last().and_then(|r| r.accessible_label());
        (rows.len(), last.map(|l| l.to_string()))
    };
    wheel(&app, -200.0);
    let at_foot = foot(&app);
    assert_eq!(at_foot.1.as_deref(), Some("Original"), "{at_foot:?}");
    assert_eq!(
        history_rows(&app).1,
        Vec::<usize>::new(),
        "the chosen row out of view"
    );
    flip_lens(&app);
    assert_eq!(states(), n + 1);
    flip_lens(&app);
    assert_eq!(states(), n, "flipped back at the foot");
    assert_eq!(foot(&app), at_foot, "the foot as it was");
    assert_eq!(app.get_history_current(), 0);
    assert!(!app.get_can_redo());
    wheel(&app, 200.0);
    assert_eq!(history_rows(&app), (shown, vec![0]));
    // Undo goes back past the step before the flip, the choice with it.
    app.invoke_undo_edit();
    assert_eq!(history_rows(&app), (shown, vec![1]));
}

/// Flipped off, Export pressed toward a folder whose look has not
/// answered, flipped back on at rest: the flip's step stays, for the
/// export still to begin. The look answers that the folder is not
/// there, the chooser asks and is canceled: nothing holds the state
/// then, and a flip back takes its step back again.
#[test]
fn a_flip_back_keeps_a_step_an_export_waiting_on_its_folder_holds() {
    use crate::panel::deliver::{CHOSEN, HELD};
    let (app, state) = flip_window();
    let dir = crate::testing::scratch_dir("flip-back-folder");
    state.borrow_mut().work.export_last_folder = Some(dir.join("gone"));
    app.set_export_place(crate::sheet::IN_FOLDER.into());
    let n = state.borrow().sidecars[0].states();
    flip_lens(&app);
    HELD.with(|h| *h.borrow_mut() = Some(Vec::new()));
    app.invoke_export();
    let held = HELD.with(|h| h.borrow_mut().take()).expect("the look held");
    assert_eq!(held.len(), 1, "one look waiting");
    flip_lens(&app);
    assert!(lens_on(&state), "flipped back");
    assert_eq!(state.borrow().sidecars[0].states(), n + 2, "the flip kept");

    // The folder is gone: the chooser asks, and is canceled.
    CHOSEN.with(|c| *c.borrow_mut() = Some(None));
    for answer in held {
        answer(&app);
    }
    assert!(state.borrow().work.exporting.is_none(), "not exported");
    // Off again takes back the flip on; on again, the flip off, which
    // nothing holds now.
    flip_lens(&app);
    assert_eq!(state.borrow().sidecars[0].states(), n + 1);
    flip_lens(&app);
    assert_eq!(
        state.borrow().sidecars[0].states(),
        n,
        "nothing holds it now"
    );
    assert!(lens_on(&state));
    crate::testing::remove_dir_retry(&dir);
}

/// Issue 634: the open frame, its develop at the default edit, then a
/// move of `change` recorded and developed; with `raw` a decoded frame
/// behind it, so the engine's own test decides, and without one the
/// window's. Undoing the move asks for a develop, and so does redoing
/// it.
fn undo_and_redo_develop(change: impl Fn(&mut Edit), raw: bool) {
    use greycard_core::color::profile_from_frame;
    let app = crate::testing::window(1);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    if raw {
        let frame = crate::panel::viewport::tests::daylight_frame();
        let profile = profile_from_frame(&frame).unwrap();
        state.borrow_mut().develop.frame = Some((Arc::new(frame), Box::new(profile)));
    }
    {
        let mut st = state.borrow_mut();
        let mut edit = st.develop.edit.clone();
        change(&mut edit);
        st.line_mut(0).expect("the open frame's line").record(edit);
        take_current_settled(&mut st, &app, &worker);
    }
    let generation = || state.borrow().develop.generation;
    let before = generation();
    app.invoke_undo_edit();
    assert_eq!(generation(), before + 1, "the undo develops");
    app.invoke_redo_edit();
    assert_eq!(generation(), before + 2, "the redo develops");
    crate::STATE.with(|s| *s.borrow_mut() = None);
}

fn bloom(e: &mut Edit) {
    e.effects.bloom.enabled = true;
    e.effects.bloom.amount = 0.5;
}

fn lens_blur(e: &mut Edit) {
    e.lens_blur.enabled = true;
    e.lens_blur.amount = 0.5;
}

fn film(e: &mut Edit) {
    e.film.enabled = true;
    e.film.negative = "kodak_portra_400".into();
    e.film.paper = "kodak_portra_endura".into();
}

#[test]
fn undoing_a_bloom_develops() {
    undo_and_redo_develop(bloom, false);
    undo_and_redo_develop(bloom, true);
}

#[test]
fn undoing_a_lens_blur_develops() {
    undo_and_redo_develop(lens_blur, false);
    undo_and_redo_develop(lens_blur, true);
}

/// The window's test only: on a raw the engine's list decides, and
/// whether the film is in it turns on the process's film data, which
/// other tests set (`stages`' own tests read the film's lists).
#[test]
fn undoing_a_film_develops() {
    undo_and_redo_develop(film, false);
}

/// The window's own test, where it has no frame: a Bloom's threshold
/// reads the Exposure, so an Exposure move under one develops; with
/// no effect and no film it stays the finish's.
#[test]
fn the_exposure_develops_only_under_an_effect_or_the_film() {
    let moved = |e: &Edit| {
        let mut m = e.clone();
        m.light.exposure = 1.0;
        m
    };
    let plain = Edit::default();
    assert!(same_develop(&plain, &moved(&plain)));
    for change in [bloom, film] {
        let mut e = Edit::default();
        change(&mut e);
        assert!(!same_develop(&e, &moved(&e)));
    }
}

/// Two sliders moved within the rest are two steps, each the panel as
/// its slider left it; one slider moved many times within the rest is
/// one step, at its last value; and a rest between two runs of one
/// slider makes two.
#[test]
fn each_setting_moved_within_the_rest_is_a_step_of_its_own() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let rest = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
            crate::panel::edit::SAVE_MS + 100,
        ));
        slint::platform::update_timers_and_animations();
    };
    let quick = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
        slint::platform::update_timers_and_animations();
    };
    rest();
    let looks = |state: &Rc<Shared>| {
        let st = state.borrow();
        let line = &st.sidecars[0];
        line.history
            .iter()
            .map(|s| s.edit())
            .chain([line.current()])
            .map(|e| (e.light.exposure, e.light.tone.shadows))
            .collect::<Vec<_>>()
    };
    let before = looks(&state).len();

    // Exposure, a little at a time, then Shadows, all within the rest.
    for ev in [0.1, 0.2, 0.3] {
        app.set_exposure(ev);
        app.invoke_view_changed();
        quick();
    }
    app.set_shadows(0.4);
    app.invoke_view_changed();
    quick();
    rest();
    let now = looks(&state);
    assert_eq!(now.len(), before + 2, "{now:?}");
    assert_eq!(now[now.len() - 2..], [(0.3, 0.0), (0.3, 0.4)]);
    let names: Vec<String> = rows(&app).into_iter().map(|r| r.0).collect();
    assert!(names[0].contains("Shadows"), "{names:?}");
    assert!(names[1].contains("Exposure"), "{names:?}");

    // Exposure again, past the rest twice: two steps.
    app.set_exposure(0.5);
    app.invoke_view_changed();
    rest();
    app.set_exposure(0.6);
    app.invoke_view_changed();
    rest();
    let now = looks(&state);
    assert_eq!(now.len(), before + 4, "{now:?}");
    assert_eq!(now[now.len() - 2..], [(0.5, 0.4), (0.6, 0.4)]);

    // An undo between: the panel before it is no step to make.
    app.set_exposure(0.7);
    app.invoke_view_changed();
    quick();
    app.invoke_undo();
    app.set_shadows(0.1);
    app.invoke_view_changed();
    rest();
    let now = looks(&state);
    assert_eq!(now[now.len() - 2..], [(0.6, 0.4), (0.6, 0.1)], "{now:?}");

    // Nor after a second move and undo, which leave the line as the
    // first undo did: as many states, the same one current.
    for ev in [0.7, 0.8] {
        app.set_exposure(ev);
        app.invoke_view_changed();
        quick();
        app.invoke_undo();
    }
    app.set_shadows(0.2);
    app.invoke_view_changed();
    rest();
    let now = looks(&state);
    assert_eq!(now[now.len() - 2..], [(0.6, 0.1), (0.6, 0.2)], "{now:?}");
}

/// Something that lands under the panel after the change that asked for
/// it (here the learned denoiser's blend from the ISO, as the open's
/// develop brings it) is in that change's step when the next change,
/// moving another setting, records it: not left out of it, to come in
/// with the next change's step.
#[test]
fn what_lands_after_a_change_is_in_its_step_not_the_next() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let pass = |ms| {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    };
    pass(crate::panel::edit::SAVE_MS + 100);
    let before = state.borrow().sidecars[0].states();
    let blend = state.borrow().develop.edit.noise.learned_strength + 0.25;

    app.set_exposure(0.3);
    app.invoke_view_changed();
    pass(100);
    // As `deliver` takes the blend.
    crate::panel::edit::landed_under_panel(&mut state.borrow_mut(), |e| {
        e.noise.learned_strength = blend;
    });
    app.set_denoise_learned_strength(blend);
    app.set_shadows(0.4);
    app.invoke_view_changed();
    pass(crate::panel::edit::SAVE_MS + 100);

    let st = state.borrow();
    let line = &st.sidecars[0];
    assert_eq!(line.states(), before + 2);
    let exposure = line.history.last().expect("the Exposure's step").edit();
    assert_eq!(
        (exposure.light.exposure, exposure.light.tone.shadows),
        (0.3, 0.0)
    );
    assert_eq!(
        exposure.noise.learned_strength, blend,
        "the Exposure's step"
    );
    let shadows = line.current();
    assert_eq!(
        greycard_edit::setting::moved(exposure, shadows)
            .iter()
            .map(|s| s.path())
            .collect::<Vec<_>>(),
        ["light/tone/shadows"]
    );
}

/// The step a change owes when the next moves another setting is not
/// recorded while the hand is on the controls, only before the panel
/// is: by the rest, or by an Undo before it, which then takes back the
/// last setting moved and not both.
#[test]
fn a_step_owed_waits_for_the_panels_record_and_an_undo_finds_it() {
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let pass = |ms| {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    };
    pass(crate::panel::edit::SAVE_MS + 100);
    let before = state.borrow().sidecars[0].states();

    app.set_exposure(0.3);
    app.invoke_view_changed();
    pass(100);
    app.set_shadows(0.4);
    app.invoke_view_changed();
    pass(100);
    assert_eq!(
        state.borrow().sidecars[0].states(),
        before,
        "nothing recorded while the hand moves"
    );
    app.invoke_undo();
    let st = state.borrow();
    let line = &st.sidecars[0];
    assert_eq!(
        line.states(),
        before + 2,
        "the Exposure's step and the Shadows'"
    );
    let now = line.current();
    assert_eq!((now.light.exposure, now.light.tone.shadows), (0.3, 0.0));
}

/// With the log at debug, each rest sums up how long the changes since
/// the last one took to find the settings they moved, and says what the
/// panel was editing: the global look, or a mask with its brush strokes
/// counted. Without debug, nothing is timed.
#[test]
fn the_settings_moved_check_is_summed_up_in_the_log_at_each_rest() {
    use std::sync::{Arc, Mutex};
    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Lines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let app = crate::testing::window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let pass = |ms| {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    };
    let rest = || pass(crate::panel::edit::SAVE_MS + 100);
    rest();
    // No subscriber takes debug: nothing timed.
    app.set_exposure(0.2);
    app.invoke_view_changed();
    assert!(state.borrow().develop.checked.is_empty());
    rest();

    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .finish();
    let id = tracing::subscriber::with_default(subscriber, || {
        app.set_exposure(0.3);
        app.invoke_view_changed();
        pass(100);
        app.set_shadows(0.4);
        app.invoke_view_changed();
        rest();
        // A mask with a brush of three strokes, one change in it.
        app.set_panel_tab("Masks".into());
        app.invoke_new_mask();
        app.invoke_target_changed(1);
        let id = {
            let mut st = state.borrow_mut();
            let stroke = greycard_edit::brush::Stroke {
                points: vec![[0.2, 0.2], [0.3, 0.3]],
                radius: 0.02,
                feather: 0.5,
                flow: 1.0,
                op: Default::default(),
            };
            let mask = &mut st.develop.edit.adjustments[0];
            mask.mask.components = vec![greycard_edit::mask::Component {
                shape: greycard_edit::mask::Shape::Brush {
                    strokes: vec![stroke; 3],
                },
                ..Default::default()
            }];
            mask.id
        };
        rest();
        app.set_exposure(0.5);
        app.invoke_view_changed();
        rest();
        assert!(state.borrow().develop.checked.is_empty(), "summed up");
        id
    });
    let said = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    let summed: Vec<&str> = said
        .lines()
        .filter(|l| l.contains("history: settings moved checked in"))
        .collect();
    assert!(
        summed.iter().any(|l| l.ends_with("over 2 changes; global")),
        "{said}"
    );
    let mask = format!("over 1 change; mask #{id}, 3 strokes");
    assert!(summed.iter().any(|l| l.ends_with(&mask)), "{said}");
}

/// Compress history chosen from the frame menu over the open frame `i`,
/// by a click on its entry; the menu closed after, whatever it did.
fn choose_compress(app: &App, i: usize) {
    open_frame_menu(app, i);
    let title = crate::i18n::text("Compress history");
    let found: Vec<_> = crate::testing::menu_entries(app)
        .into_iter()
        .filter(|e| e.accessible_label().as_deref() == Some(title.as_str()))
        .collect();
    assert_eq!(found.len(), 1, "one Compress history in the frame menu");
    found[0].mock_single_click(slint::platform::PointerEventButton::Left);
    for _ in 0..5 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(5));
        slint::platform::update_timers_and_animations();
    }
    if app.get_menu_up() {
        crate::testing::press(app, slint::platform::Key::Escape);
    }
    assert!(!app.get_menu_up());
}

/// Compress history in the frame menu: greyed out on a fresh frame;
/// chosen over Exposure, Shadows, Exposure, Shadows, Exposure, it
/// leaves one step a setting, Shadows then Exposure, the edit
/// unchanged and the sidecar written; Undo puts the steps back, and
/// Redo compresses again.
#[test]
fn the_frame_menu_compresses_the_open_frames_history_and_undo_puts_it_back() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    open_frame_menu(&app, 0);
    assert!(!app.get_menu_can_compress_history());
    crate::testing::press(&app, slint::platform::Key::Escape);

    for (ev, shadows) in [(0.3, 0.0), (0.3, 0.2), (0.6, 0.2), (0.6, 0.4), (0.9, 0.4)] {
        app.set_exposure(ev);
        app.set_shadows(shadows);
        save(&app, &state);
    }
    let looks = |state: &Rc<Shared>| {
        let st = state.borrow();
        let s = &st.sidecars[0];
        s.history
            .iter()
            .map(|s| s.edit())
            .chain([s.current()])
            .map(|e| (e.light.exposure, e.light.tone.shadows))
            .collect::<Vec<_>>()
    };
    let before = looks(&state);
    assert_eq!(before.len(), 6);
    let current = state.borrow().sidecars[0].current().clone();
    open_frame_menu(&app, 0);
    assert!(app.get_menu_can_compress_history());
    crate::testing::press(&app, slint::platform::Key::Escape);
    choose_compress(&app, 0);
    assert_eq!(looks(&state), [(0.0, 0.0), (0.0, 0.4), (0.9, 0.4)]);
    assert_eq!(state.borrow().sidecars[0].current(), &current);
    assert_eq!(app.get_history_rows().row_count(), 3);
    assert!(app.get_can_undo());
    app.invoke_undo();
    assert_eq!(looks(&state), before);
    assert_eq!(state.borrow().sidecars[0].current(), &current);
    assert!(app.get_can_redo());
    app.invoke_redo();
    assert_eq!(looks(&state), [(0.0, 0.0), (0.0, 0.4), (0.9, 0.4)]);
    open_frame_menu(&app, 0);
    assert!(
        !app.get_menu_can_compress_history(),
        "nothing left to compress"
    );
    crate::testing::press(&app, slint::platform::Key::Escape);
}
