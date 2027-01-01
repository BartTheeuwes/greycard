use super::*;
use crate::FilterState;
use crate::SortMenu;
use greycard_edit::Placement;
use slint::Model;

fn scratch(name: &str) -> greycard_core::testing::Scratch {
    greycard_core::testing::Scratch::new(&format!("prefs-{name}"))
}

/// Four frames: two with a sidecar beside, one under the hidden
/// folder, one with none.
fn shoot(dir: &Path) -> Vec<PathBuf> {
    let files: Vec<PathBuf> = ["A", "B", "C", "D"]
        .iter()
        .map(|n| dir.join(format!("{n}.CR3")))
        .collect();
    for f in &files {
        std::fs::write(f, b"raw").unwrap();
    }
    let mut sidecar = Sidecar::default();
    sidecar.meta.rating = 3;
    sidecar
        .save_unchecked(&files[0], Placement::Beside)
        .unwrap();
    sidecar
        .save_unchecked(&files[1], Placement::Beside)
        .unwrap();
    sidecar
        .save_unchecked(&files[2], Placement::Folder)
        .unwrap();
    files
}

#[test]
fn the_move_puts_a_folders_sidecars_in_the_chosen_place() {
    let dir = scratch("move");
    let files = shoot(&dir);
    assert_eq!(sidecars_elsewhere(&files, Placement::Folder), 2);
    assert_eq!(sidecars_elsewhere(&files, Placement::Beside), 1);

    let moved = move_sidecars(&files, Placement::Folder);
    assert_eq!(
        moved,
        Moved {
            moved: 2,
            dropped: 0,
            failed: Vec::new()
        }
    );
    assert_eq!(sidecars_elsewhere(&files, Placement::Folder), 0);
    for f in &files[..3] {
        assert!(Sidecar::path_in(f, Placement::Folder).exists());
        assert!(!Sidecar::path_in(f, Placement::Beside).exists());
        // What was there is what is read: the rating came along.
        assert_eq!(Sidecar::load_as_file(f).unwrap().unwrap().meta.rating, 3);
    }
    assert!(Sidecar::find(&files[3]).is_none(), "none made");
    assert_eq!(
        moved_words(&moved, Placement::Folder),
        "Moved 2 sidecars into the hidden folder."
    );

    // A second move finds nothing to do; and back beside, all three.
    assert_eq!(move_sidecars(&files, Placement::Folder).moved, 0);
    assert_eq!(move_sidecars(&files, Placement::Beside).moved, 3);
    assert_eq!(sidecars_elsewhere(&files, Placement::Beside), 0);
    crate::testing::remove_dir_retry(&dir);
}

/// The Settings switch for a new edit's lens section: on by
/// default; a click turns it off, and a raw with no sidecar, or with
/// one that holds a rating and no state (§724), then reads with the
/// section off and still untouched, while one with a state recorded
/// keeps its own. Back on, the next read is the default.
#[test]
fn the_lens_switch_decides_a_new_edits_lens_section() {
    let dir = scratch("lens-new");
    let files = shoot(&dir);
    // The first frame's state recorded, untouched.
    let mut recorded = Sidecar {
        line: greycard_edit::Line::of(greycard_edit::Edit::default(), 0).unwrap(),
        ..Sidecar::default()
    };
    recorded.meta.rating = 3;
    recorded
        .save_unchecked(&files[0], Placement::Beside)
        .unwrap();
    let app = crate::testing::window(files.len());
    let (state, _worker) = crate::testing::state_for(&app, files.clone());
    state.borrow_mut().window.write_sidecars = true;
    app.invoke_settings_asked();
    assert!(app.get_lens_on_new(), "on by default");
    app.set_settings_category("Editing".into());
    crate::testing::click_id(&app, "SettingsSheet::lens-on-new-toggle");
    assert!(!app.get_lens_on_new());
    assert!(!state.borrow().window.lens_on_new);

    let lens_of = |file: usize| {
        let mut st = state.borrow_mut();
        assert!(crate::rows::reread_file(&mut st, &app, file));
        let line = &st.sidecars[file].line;
        let (edited, _) = greycard_library::develop_marks(&st.sidecars[file], &files[file], None);
        (line.current().lens.enabled, edited)
    };
    assert_eq!(lens_of(3), (false, false), "none on disk: off, untouched");
    assert_eq!(lens_of(0), (true, false), "the sidecar's own");
    assert_eq!(lens_of(1), (false, false), "a rating and no state: off");
    {
        let st = state.borrow();
        assert!(greycard_edit_io::on_disk::never_developed(&st.sidecars[3]));
    }
    // Nothing was written for the frame with none.
    assert!(Sidecar::find(&files[3]).is_none());

    app.set_lens_on_new(true);
    app.invoke_lens_on_new_changed();
    assert_eq!(lens_of(3), (true, false));
    crate::testing::remove_dir_retry(&dir);
}

/// A folder listed with the lens switch on, read from disk as an open
/// reads it: frame 0 none, frame 1 an edit recorded, frame 2 a rating
/// and no state (§724), frame 3 none; frame 0 open.
fn listed_with_lens_on(
    name: &str,
) -> (
    crate::testing::Scratch,
    Vec<PathBuf>,
    App,
    Rc<Shared>,
    Rc<Worker>,
    Vec<u8>,
) {
    let dir = scratch(name);
    let files: Vec<PathBuf> = (0..4)
        .map(|i| dir.join(format!("DSC_{i:04}.NEF")))
        .collect();
    for f in &files {
        std::fs::write(f, b"raw").unwrap();
    }
    let mut brighter = greycard_edit::Edit::default();
    brighter.light.exposure = 0.5;
    let mut recorded = Sidecar::default();
    recorded.record(brighter);
    recorded
        .save_unchecked(&files[1], Placement::Beside)
        .unwrap();
    let mut rated = Sidecar::default();
    rated.meta.rating = 3;
    rated.save_unchecked(&files[2], Placement::Beside).unwrap();
    let rated_bytes = std::fs::read(Sidecar::path_in(&files[2], Placement::Beside)).unwrap();
    let app = crate::testing::window(files.len());
    let (state, worker) = crate::testing::state_for(&app, Vec::new());
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        st.window.placement = Placement::Beside;
        assert!(st.window.lens_on_new);
    }
    let fresh = state.borrow().window.fresh();
    let held: Vec<_> = files
        .iter()
        .map(|f| crate::rows::from_disk(f, Some(Placement::Beside), &fresh))
        .collect();
    crate::panel::browser::open_loaded(&state, &app, &worker, files.clone(), held, false, 0);
    crate::panel::browser::open_row(&mut state.borrow_mut(), &app, &worker, 0, false);
    crate::testing::settle(&app);
    {
        let st = state.borrow();
        assert_eq!(st.current, Some(0));
        assert!(st.develop.edit.lens.enabled, "listed and opened with it on");
        assert!((0..4).all(|f| crate::rows::file_is_loaded(&st, f)));
    }
    (dir, files, app, state, worker, rated_bytes)
}

/// The switch flipped in Settings with the switch's own callback.
fn flip_lens_on_new(app: &App, on: bool) {
    app.set_lens_on_new(on);
    app.invoke_lens_on_new_changed();
}

/// Frame `row` opened; its lens section as the panel shows it, and
/// whether its line holds a recorded state.
fn open_lens(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>, row: usize) -> (bool, bool) {
    crate::panel::browser::open_row(&mut state.borrow_mut(), app, worker, row as i32, false);
    crate::testing::settle(app);
    let st = state.borrow();
    assert_eq!(st.current, Some(row));
    let line = &st.sidecars[row].line;
    assert_eq!(st.develop.edit.lens.enabled, line.current().lens.enabled);
    (line.current().lens.enabled, line.recorded())
}

/// Issue 327: a folder listed with lens corrections on for new edits,
/// the switch turned off, and another frame of the same folder opened:
/// its lens section is off, as the guide says, though its sidecar (none)
/// was read while the switch was on. The frame open at the flip,
/// nobody having edited it, follows too. A frame with a rating and no
/// state follows; one with an edit recorded keeps its own; nothing is
/// recorded or written for any of them.
#[test]
fn frames_listed_before_the_lens_switch_flips_follow_it() {
    let (dir, files, app, state, worker, rated_bytes) = listed_with_lens_on("lens-listed");
    flip_lens_on_new(&app, false);
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        assert_eq!(
            crate::panel::history::show_settled_pending(st, &app, &worker),
            1,
            "the open frame is shown again"
        );
        assert!(!st.develop.edit.lens.enabled, "the open frame follows");
        assert!(!st.sidecars[0].line.recorded());
    }
    assert_eq!(open_lens(&app, &state, &worker, 3), (false, false));
    assert_eq!(open_lens(&app, &state, &worker, 2), (false, false));
    assert_eq!(open_lens(&app, &state, &worker, 1), (true, true), "its own");
    assert_eq!(open_lens(&app, &state, &worker, 0), (false, false));
    {
        let st = state.borrow();
        for f in [0, 2, 3] {
            assert!(greycard_edit_io::on_disk::never_developed(&st.sidecars[f]));
            let (edited, _) = greycard_library::develop_marks(&st.sidecars[f], &files[f], None);
            assert!(!edited, "frame {f} untouched");
        }
    }
    assert!(Sidecar::find(&files[0]).is_none(), "nothing written");
    assert!(Sidecar::find(&files[3]).is_none(), "nothing written");
    assert_eq!(
        std::fs::read(Sidecar::path_in(&files[2], Placement::Beside)).unwrap(),
        rated_bytes,
        "the rating's sidecar as it was"
    );
    crate::testing::remove_scratch(state, &dir);
}

/// The other way: listed with the switch off, turned on, and every
/// frame nobody developed opens with its lens section on, the frame
/// open at the flip too; the one with an edit keeps its own.
#[test]
fn frames_listed_with_the_lens_switch_off_follow_it_on() {
    let (dir, files, app, state, worker, _) = listed_with_lens_on("lens-listed-back");
    // Off first, the folder then listed again under it, as a start with
    // the switch off lists it.
    flip_lens_on_new(&app, false);
    {
        let mut st = state.borrow_mut();
        crate::panel::history::show_settled_pending(&mut st, &app, &worker);
    }
    {
        let fresh = state.borrow().window.fresh();
        let held: Vec<_> = files
            .iter()
            .map(|f| crate::rows::from_disk(f, Some(Placement::Beside), &fresh))
            .collect();
        crate::panel::browser::open_loaded(&state, &app, &worker, files.clone(), held, false, 0);
    }
    assert_eq!(open_lens(&app, &state, &worker, 0), (false, false));
    flip_lens_on_new(&app, true);
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        crate::panel::history::show_settled_pending(st, &app, &worker);
        assert!(st.develop.edit.lens.enabled, "the open frame follows");
    }
    assert_eq!(open_lens(&app, &state, &worker, 3), (true, false));
    assert_eq!(open_lens(&app, &state, &worker, 2), (true, false));
    assert_eq!(open_lens(&app, &state, &worker, 1), (true, true));
    assert!(Sidecar::find(&files[0]).is_none());
    assert!(Sidecar::find(&files[3]).is_none());
    crate::testing::remove_scratch(state, &dir);
}

/// A frame with an edit recorded keeps its own lens section through
/// either flip, the open one included, and the panel is not shown again.
#[test]
fn a_recorded_edit_keeps_its_lens_section_through_a_flip() {
    let (dir, _files, app, state, worker, _) = listed_with_lens_on("lens-recorded");
    // Its lens section turned off by hand on top of an exposure: a step.
    assert_eq!(open_lens(&app, &state, &worker, 1), (true, true));
    {
        let mut st = state.borrow_mut();
        let mut edit = st.sidecars[1].current().clone();
        edit.lens.enabled = false;
        st.sidecars[1].record(edit);
        crate::panel::history::take_current_settled(&mut st, &app, &worker);
        assert!(!st.develop.edit.lens.enabled);
    }
    for on in [false, true, false] {
        flip_lens_on_new(&app, on);
        let mut st = state.borrow_mut();
        assert_eq!(
            crate::panel::history::show_settled_pending(&mut st, &app, &worker),
            0
        );
        assert!(!st.sidecars[1].current().lens.enabled, "its own");
        assert!(st.sidecars[1].current().light.exposure == 0.5);
    }
    crate::testing::remove_scratch(state, &dir);
}

/// A sidecar read out when the switch flips lands started as the
/// switch says now: the read was made at the switch as it was.
#[test]
fn a_read_out_across_the_lens_switch_lands_as_it_says_now() {
    let (dir, files, app, state, _worker, _) = listed_with_lens_on("lens-read-out");
    let read_before = greycard_edit_io::on_disk::fresh_sidecar(
        &files[3],
        &greycard_edit_io::on_disk::Fresh::lens(true),
    );
    flip_lens_on_new(&app, false);
    let mut st = state.borrow_mut();
    assert!(crate::rows::land_read(&mut st, &app, 3, read_before));
    let line = &st.sidecars[3].line;
    assert!(!line.current().lens.enabled);
    assert!(!line.recorded());
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// An export of the open frame, queued at the switch's old start, lands
/// after the flip: its seed turns the lens section back to what it was
/// rendered at and records that as the root, and the panel shows it, so
/// leaving the frame records no LENS step of its own.
#[test]
fn an_export_landing_after_the_flip_leaves_no_lens_step() {
    let (dir, files, app, state, worker, _) = listed_with_lens_on("lens-export");
    let rendered = state.borrow().sidecars[0].current().clone();
    assert!(rendered.lens.enabled);
    flip_lens_on_new(&app, false);
    {
        let mut st = state.borrow_mut();
        crate::panel::history::show_settled_pending(&mut st, &app, &worker);
        assert!(!st.develop.edit.lens.enabled);
        let written = dir.join("out").join("DSC_0000.jpg");
        crate::panel::history::record_export(
            &mut st,
            &app,
            &files[0],
            &rendered,
            None,
            &written,
            None,
            Default::default(),
        );
        assert!(st.sidecars[0].line.recorded(), "the export's root");
        assert!(st.sidecars[0].current().lens.enabled, "as rendered");
        assert_eq!(
            crate::panel::history::show_settled_pending(&mut st, &app, &worker),
            0,
            "only the lens section is put on the panel"
        );
        assert!(st.develop.edit.lens.enabled, "the panel shows the root");
        assert!(app.get_lens_enabled());
    }
    assert_eq!(open_lens(&app, &state, &worker, 3), (false, false));
    let st = state.borrow();
    assert!(st.sidecars[0].history.is_empty(), "no LENS step");
    assert!(st.sidecars[0].current().lens.enabled);
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// A slider moved on the open frame, its save waiting on the panel to
/// rest, when the switch flips: the move is recorded then, the waiting
/// save put down so it cannot read the panel before the panel shows the
/// frame's start, and the frame keeps its own lens section.
#[test]
fn a_save_waiting_on_the_panel_is_done_at_the_flip() {
    let (dir, _files, app, state, worker, _) = listed_with_lens_on("lens-save-timer");
    app.set_exposure(0.8);
    state.borrow().develop.save_timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_secs(60),
        || {},
    );
    flip_lens_on_new(&app, false);
    let mut st = state.borrow_mut();
    assert!(
        !st.develop.save_timer.running(),
        "the waiting save put down"
    );
    assert!(st.sidecars[0].line.recorded(), "the move recorded");
    assert_eq!(st.sidecars[0].current().light.exposure, 0.8);
    assert!(st.sidecars[0].current().lens.enabled, "its own");
    assert!(app.get_can_undo(), "the History shows the step at once");
    assert!(app.get_history_rows().row_count() >= 2);
    assert_eq!(
        crate::panel::history::show_settled_pending(&mut st, &app, &worker),
        0,
        "the panel is the frame's already"
    );
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// A copy read before the flip taken whole in place of a frame's (a
/// save's join, an archive's copy, a look renamed) starts as the switch
/// says now: the one hook each of those takes it through.
#[test]
fn a_copy_taken_whole_after_the_flip_starts_as_the_switch_says() {
    let (dir, files, app, state, _worker, _) = listed_with_lens_on("lens-taken");
    flip_lens_on_new(&app, false);
    let mut st = state.borrow_mut();
    let mut copy = greycard_edit_io::on_disk::fresh_sidecar(
        &files[3],
        &greycard_edit_io::on_disk::Fresh::lens(true),
    );
    crate::rows::held_start(&st, 3, &mut copy);
    assert!(!copy.line.current().lens.enabled);
    st.sidecars[3] = greycard_edit_io::on_disk::fresh_sidecar(
        &files[3],
        &greycard_edit_io::on_disk::Fresh::lens(true),
    );
    crate::sidecars::taken_from_disk(&mut st, 3);
    assert!(!st.sidecars[3].line.current().lens.enabled);
    assert!(!st.sidecars[3].line.recorded());
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// `listed_with_lens_on` with a store of two presets, each in the list:
/// "Soft" of AgX and a contrast, and "Hard" of another contrast.
fn listed_with_presets(
    name: &str,
) -> (
    crate::testing::Scratch,
    Vec<PathBuf>,
    App,
    Rc<Shared>,
    Rc<Worker>,
    greycard_edit::preset::Store,
) {
    let (dir, files, app, state, worker, _) = listed_with_lens_on(name);
    let store = greycard_edit::preset::Store::at(dir.join("presets"));
    store.save(&contrasted("Soft", 1.3, true)).unwrap();
    store.save(&contrasted("Hard", 1.8, false)).unwrap();
    let mut st = state.borrow_mut();
    st.develop.preset_store = Some(store.clone());
    crate::panel::assets::refresh_presets(&mut st, &app);
    drop(st);
    (dir, files, app, state, worker, store)
}

/// A preset of Light at `contrast`, and of AgX when asked.
fn contrasted(name: &str, contrast: f32, agx: bool) -> greycard_edit::Preset {
    use greycard_edit::Section;
    let mut edit = greycard_edit::Edit::default();
    edit.light.tone.contrast = contrast;
    let mut sections = vec![Section::Light];
    if agx {
        edit.display_curve = greycard_edit::DisplayCurve::Agx;
        sections.push(Section::DisplayCurve);
    }
    greycard_edit::Preset::from_edit(name, &edit, &sections)
}

/// The default preset chosen by its name in the Settings row, through
/// the row's own callback, and the frame on screen shown as it says.
fn choose_default(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>, name: &str) {
    let names = app.get_default_preset_names();
    let at = (0..names.row_count())
        .position(|i| names.row_data(i).unwrap() == name)
        .unwrap_or_else(|| panic!("{name} in the row"));
    app.set_default_preset_index(at as i32);
    app.invoke_default_preset_chosen(at as i32);
    show_settled(app, state, worker);
}

fn show_settled(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    let mut st = state.borrow_mut();
    crate::panel::history::show_settled_pending(&mut st, app, worker);
}

/// Each frame's contrast, and whether it holds a recorded state.
fn contrasts(state: &Rc<Shared>) -> Vec<(f32, bool)> {
    let st = state.borrow();
    st.sidecars
        .iter()
        .map(|s| (s.current().light.tone.contrast, s.line.recorded()))
        .collect()
}

/// Whether frame `f` carries the edited mark, by its sidecar.
fn edited(state: &Rc<Shared>, f: usize) -> bool {
    let st = state.borrow();
    greycard_library::develop_marks(&st.sidecars[f], &st.files[f], None).0
}

/// The row on the sheet's Editing page: none first, then the store's
/// presets; one chosen there is held by its key, shown as chosen, and
/// taken by the frames.
#[test]
fn the_default_preset_is_chosen_on_the_editing_page() {
    use slint::platform::Key;
    let (dir, _files, app, state, _worker, _) = listed_with_presets("default-row");
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    open_page(&app, "Editing");
    crate::testing::settle(&app);
    let names = app.get_default_preset_names();
    let names: Vec<_> = (0..names.row_count())
        .map(|i| names.row_data(i).unwrap().to_string())
        .collect();
    assert_eq!(names, [&crate::i18n::text("None"), "Hard", "Soft"]);
    assert_eq!(app.get_default_preset_index(), 0);
    let row = crate::testing::all_by_id(&app, "SettingsSheet::default-preset")
        .into_iter()
        .next()
        .expect("the row");
    row.invoke_accessible_default_action();
    crate::testing::settle(&app);
    for _ in 0..2 {
        crate::testing::press(&app, Key::DownArrow);
    }
    crate::testing::press(&app, Key::Return);
    crate::testing::settle(&app);
    assert_eq!(app.get_default_preset_index(), 2);
    assert_eq!(state.borrow().window.default_preset, "soft.gcp");
    assert_eq!(contrasts(&state)[3], (1.3, false));
    crate::testing::remove_scratch(state, &dir);
}

/// The default preset chosen, chosen otherwise, and taken off: every
/// raw nobody developed follows, the open one and a rated one too, with
/// nothing recorded, marked, or written; an edited one keeps its own.
#[test]
fn unedited_frames_follow_the_default_preset_and_an_edited_one_does_not() {
    use greycard_edit::DisplayCurve;
    let (dir, files, app, state, worker, _) = listed_with_presets("default-follow");
    let rated = std::fs::read(Sidecar::path_in(&files[2], Placement::Beside)).unwrap();
    let plain = greycard_edit::Edit::default().light.tone.contrast;
    for (name, contrast) in [("Soft", 1.3), ("Hard", 1.8), ("None", plain)] {
        let name = if name == "None" {
            crate::i18n::text("None")
        } else {
            name.to_string()
        };
        choose_default(&app, &state, &worker, &name);
        let want = [
            (contrast, false),
            (plain, true),
            (contrast, false),
            (contrast, false),
        ];
        assert_eq!(contrasts(&state), want, "{name}");
        let st = state.borrow();
        assert_eq!(st.develop.edit.light.tone.contrast, contrast, "the panel");
        let curve = st.develop.edit.display_curve;
        assert_eq!(curve == DisplayCurve::Agx, contrast == 1.3);
        assert_eq!(
            st.sidecars[1].current().display_curve,
            DisplayCurve::Channels
        );
        drop(st);
        for f in [0, 2, 3] {
            assert!(!edited(&state, f), "{name}: frame {f} is unedited");
        }
        assert!(edited(&state, 1));
    }
    assert!(Sidecar::find(&files[0]).is_none(), "nothing written");
    assert!(Sidecar::find(&files[3]).is_none(), "nothing written");
    assert_eq!(
        std::fs::read(Sidecar::path_in(&files[2], Placement::Beside)).unwrap(),
        rated
    );
    crate::testing::remove_scratch(state, &dir);
}

/// The first change records the whole start under it, on the disk too:
/// the default preset taken off, the frame keeps what it was, is
/// edited, and its Reset to Original goes back to the start it had,
/// where it is unedited again.
#[test]
fn a_first_change_keeps_the_default_preset_and_reset_goes_back_to_it() {
    use crate::panel::reset;
    let (dir, files, app, state, worker, _) = listed_with_presets("default-reset");
    choose_default(&app, &state, &worker, "Soft");
    let start = state.borrow().sidecars[0].current().clone();
    assert!(reset::at_original(&state.borrow(), 0), "nothing to reset");
    app.set_exposure(0.8);
    {
        let mut st = state.borrow_mut();
        let edit = crate::panel::edit::read_edit(&app, &st.develop.edit, st.develop.target);
        crate::panel::edit::save_edit(&mut st, edit);
    }
    crate::testing::settle(&app);
    choose_default(&app, &state, &worker, &crate::i18n::text("None"));
    assert_eq!(contrasts(&state)[0], (1.3, true), "its own from then on");
    assert_eq!(state.borrow().sidecars[0].current().light.exposure, 0.8);
    assert!(edited(&state, 0));
    let mut st = state.borrow_mut();
    crate::panel::saves::save_for(&mut st, &[0], None);
    assert!(crate::panel::saves::finish(&mut st, None));
    let read = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
    assert_eq!(read.noted_start(None), Some(&start));
    assert_eq!(reset::original_of(&st, 0), Some(start.clone()));
    assert_eq!(reset::reset_onto(&mut st, &app, &worker, &[0]), [0]);
    assert_eq!(st.sidecars[0].current(), &start);
    drop(st);
    assert!(!edited(&state, 0), "at its start, unedited");
    crate::testing::remove_scratch(state, &dir);
}

/// A line whose first state is no start (a merge's, a raw tool's file)
/// is reset to the frame's start by the settings, the default preset in
/// it, and is unedited there, whatever the setting says after.
#[test]
fn a_reset_with_no_start_known_takes_the_default_preset() {
    use crate::panel::reset;
    let (dir, _files, app, state, worker, _) = listed_with_presets("default-reset-made");
    let mut made = greycard_edit::Edit::default();
    made.light.exposure = 0.7;
    state.borrow_mut().sidecars[1].line = greycard_edit::Line::of(made, 0).unwrap();
    choose_default(&app, &state, &worker, "Soft");
    {
        let mut st = state.borrow_mut();
        assert!(!reset::at_original(&st, 1));
        assert_eq!(reset::reset_onto(&mut st, &app, &worker, &[1]), [1]);
        assert_eq!(st.sidecars[1].current().light.tone.contrast, 1.3);
        assert_eq!(st.sidecars[1].current().light.exposure, 0.0);
    }
    choose_default(&app, &state, &worker, &crate::i18n::text("None"));
    assert_eq!(contrasts(&state)[1], (1.3, true));
    assert!(!edited(&state, 1), "at its start, unedited");
    assert!(reset::at_original(&state.borrow(), 1));
    crate::testing::remove_scratch(state, &dir);
}

/// An open edited frame that knows no start has its Original made by the
/// settings: the one kept for `\` goes when the default changes.
#[test]
fn the_original_kept_follows_the_default_preset() {
    use crate::panel::original::start_of;
    let (dir, _files, app, state, worker, _) = listed_with_presets("default-original");
    let mut made = greycard_edit::Edit::default();
    made.light.exposure = 0.7;
    state.borrow_mut().sidecars[1].line = greycard_edit::Line::of(made, 0).unwrap();
    open_lens(&app, &state, &worker, 1);
    let contrast = |state: &Rc<Shared>| {
        start_of(&mut state.borrow_mut())
            .unwrap()
            .light
            .tone
            .contrast
    };
    let plain = greycard_edit::Edit::default().light.tone.contrast;
    assert_eq!(contrast(&state), plain);
    choose_default(&app, &state, &worker, "Soft");
    assert_eq!(contrasts(&state)[1], (plain, true), "the edit its own");
    assert_eq!(contrast(&state), 1.3);
    crate::testing::remove_scratch(state, &dir);
}

/// A new version from the original starts at the default preset, and is
/// unedited there.
#[test]
fn a_version_from_the_original_starts_at_the_default_preset() {
    let (dir, _files, app, state, worker, _) = listed_with_presets("default-version");
    choose_default(&app, &state, &worker, "Soft");
    assert_eq!(open_lens(&app, &state, &worker, 1), (true, true));
    crate::panel::versions::new_version(&state, &app, &worker, true, false);
    let st = state.borrow();
    let line = &st.sidecars[1].versions[0].line;
    assert_eq!(line.current().light.tone.contrast, 1.3);
    assert_eq!(
        st.sidecars[1].current().light.exposure,
        0.5,
        "the file's own"
    );
    let marks = greycard_library::version_marks(
        &st.sidecars[1],
        Some(&st.sidecars[1].versions[0].id),
        &st.files[1],
        None,
    );
    assert!(!marks.0, "unedited");
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// The default preset goes with its file: moved to a group and the
/// group renamed it is the same one; saved over, the frames take what it
/// holds now; its file gone behind our back, they start plain, the
/// setting kept, and the row says the name; removed here, the setting
/// is none again.
#[test]
fn the_default_preset_goes_with_its_file() {
    let (dir, _files, app, state, worker, store) = listed_with_presets("default-file");
    choose_default(&app, &state, &worker, "Soft");
    let row = |state: &Rc<Shared>, name: &str| {
        let st = state.borrow();
        let at = st
            .develop
            .presets
            .iter()
            .position(|e| e.preset.name == name);
        at.expect("in the list") as i32
    };
    let shown = |app: &App| {
        let at = app.get_default_preset_index() as usize;
        app.get_default_preset_names().row_data(at).unwrap()
    };
    let key = |state: &Rc<Shared>| state.borrow().window.default_preset.clone();
    app.invoke_preset_moved(row(&state, "Soft"), -1);
    app.set_preset_group_sheet_name("Mine".into());
    app.invoke_preset_group_sheet_done();
    assert_eq!(key(&state), "Mine/soft.gcp");
    app.invoke_preset_group_rename("Mine".into());
    app.set_preset_group_sheet_name("Ours".into());
    app.invoke_preset_group_sheet_done();
    assert_eq!(key(&state), "Ours/soft.gcp");
    assert_eq!(shown(&app), "Soft");
    assert_eq!(contrasts(&state)[3], (1.3, false));

    store.save(&contrasted("Soft", 1.6, false)).unwrap();
    let refresh = || {
        crate::panel::assets::refresh_presets(&mut state.borrow_mut(), &app);
        show_settled(&app, &state, &worker);
    };
    refresh();
    assert_eq!(contrasts(&state)[3], (1.6, false), "saved over");

    let path = store.path_of("Ours/soft.gcp").unwrap();
    let away = dir.join("away.gcp");
    greycard_core::testing::rename_retry(&path, &away);
    refresh();
    let plain = greycard_edit::Edit::default().light.tone.contrast;
    assert_eq!(contrasts(&state)[3], (plain, false), "gone");
    assert_eq!(key(&state), "Ours/soft.gcp", "kept for its return");
    assert_eq!(shown(&app), "soft");
    greycard_core::testing::rename_retry(&away, &path);
    refresh();
    assert_eq!(contrasts(&state)[3], (1.6, false), "back");

    app.invoke_preset_deleted(row(&state, "Soft"));
    show_settled(&app, &state, &worker);
    assert_eq!(key(&state), "");
    assert_eq!(app.get_default_preset_index(), 0);
    assert_eq!(contrasts(&state)[3], (plain, false));
    crate::testing::remove_scratch(state, &dir);
}

/// A sync onto an unedited frame records its start, the default preset
/// in it, under the step, and one from an unedited frame carries what
/// the start gives it.
#[test]
fn a_sync_from_and_onto_an_unedited_frame_goes_by_the_default_preset() {
    use greycard_edit::{DisplayCurve, Section};
    let (dir, _files, app, state, worker, _) = listed_with_presets("default-sync");
    choose_default(&app, &state, &worker, "Soft");
    let sync = |from: usize, to: usize, section: Section| {
        crate::panel::sync::sync_onto(
            &mut state.borrow_mut(),
            &app,
            from,
            &[to],
            &greycard_edit::preset::Choice::whole(&[section]),
            Default::default(),
            &[],
            |_, _| None,
        );
    };
    let start = state.borrow().sidecars[3].current().clone();
    sync(1, 3, Section::Grain);
    // Frame 1's grain is the start's own, so nothing moved.
    assert_eq!(contrasts(&state)[3], (1.3, false));
    sync(1, 3, Section::DisplayCurve);
    {
        let st = state.borrow();
        let s = &st.sidecars[3];
        assert!(s.line.recorded());
        assert_eq!(s.current().display_curve, DisplayCurve::Channels);
        assert_eq!(s.current().light.tone.contrast, 1.3, "the rest its start's");
        assert_eq!(s.noted_start(None), Some(&start));
    }
    assert!(edited(&state, 3));
    sync(2, 1, Section::DisplayCurve);
    {
        let st = state.borrow();
        let s = &st.sidecars[1];
        assert_eq!(s.current().display_curve, DisplayCurve::Agx, "carried");
        assert_eq!(s.current().light.exposure, 0.5, "the rest its own");
        assert!(!st.sidecars[2].line.recorded(), "the source as it was");
    }
    crate::testing::remove_scratch(state, &dir);
}

/// An export of the open frame rendered at a default preset's start,
/// landing after the preset is taken off: recorded as rendered, the
/// panel showing it, no step on leaving, and the frame still unedited.
#[test]
fn an_export_landing_after_the_default_preset_changes_is_no_edit() {
    let (dir, files, app, state, worker, _) = listed_with_presets("default-export");
    choose_default(&app, &state, &worker, "Soft");
    let rendered = state.borrow().sidecars[0].current().clone();
    choose_default(&app, &state, &worker, &crate::i18n::text("None"));
    let written = dir.join("out").join("DSC_0000.jpg");
    crate::panel::history::record_export(
        &mut state.borrow_mut(),
        &app,
        &files[0],
        &rendered,
        None,
        &written,
        None,
        Default::default(),
    );
    show_settled(&app, &state, &worker);
    assert_eq!(contrasts(&state)[0], (1.3, true), "as rendered");
    assert_eq!(state.borrow().develop.edit.light.tone.contrast, 1.3);
    open_lens(&app, &state, &worker, 3);
    assert!(state.borrow().sidecars[0].history.is_empty(), "no step");
    assert!(!edited(&state, 0));
    crate::testing::remove_scratch(state, &dir);
}

/// An export of the open frame lands while a slider moved on it waits
/// to be saved, `flip` saying whether the switch flipped between the
/// render and the landing: the move stays on the panel and is recorded
/// by its own save, the lens section is the line's, and leaving the
/// frame records nothing more.
fn export_lands_over_a_pending_move(name: &str, flip: bool) {
    let (dir, files, app, state, worker, _) = listed_with_lens_on(name);
    let rendered = state.borrow().sidecars[0].current().clone();
    if flip {
        flip_lens_on_new(&app, false);
        crate::panel::history::show_settled_pending(&mut state.borrow_mut(), &app, &worker);
    }
    app.set_exposure(0.8);
    state.borrow().develop.save_timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_secs(60),
        || {},
    );
    {
        let mut st = state.borrow_mut();
        let written = dir.join("out").join("DSC_0000.jpg");
        crate::panel::history::record_export(
            &mut st,
            &app,
            &files[0],
            &rendered,
            None,
            &written,
            None,
            Default::default(),
        );
        // The event loop's turn before the save's.
        crate::panel::history::show_settled_pending(&mut st, &app, &worker);
        assert_eq!(app.get_exposure(), 0.8, "the move stays on the panel");
        assert!(app.get_lens_enabled(), "the lens section as rendered");
        assert!(st.develop.edit.lens.enabled);
        // The waiting save.
        st.develop.save_timer.stop();
        let edit = crate::panel::edit::read_edit(&app, &st.develop.edit, st.develop.target);
        crate::panel::edit::save_edit(&mut st, edit);
        let line = &st.sidecars[0].line;
        assert!(line.recorded());
        assert_eq!(line.current().light.exposure, 0.8, "the move recorded");
        assert!(line.current().lens.enabled);
        assert_eq!(st.sidecars[0].history.len(), 1, "the root and the move");
    }
    assert!(!open_lens(&app, &state, &worker, 3).1);
    let st = state.borrow();
    assert_eq!(st.sidecars[0].history.len(), 1, "no LENS step on leaving");
    assert_eq!(st.sidecars[0].current().light.exposure, 0.8);
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn an_export_over_a_pending_move_keeps_the_move() {
    export_lands_over_a_pending_move("lens-export-move", false);
}

#[test]
fn an_export_after_the_flip_over_a_pending_move_keeps_it_with_no_lens_step() {
    export_lands_over_a_pending_move("lens-export-flip-move", true);
}

/// The flip sends the open frame's neighbors again, each as its open
/// would now be sent: one made under the switch as it was is replaced.
#[test]
fn the_flip_sends_the_neighbors_again() {
    use crate::worker::Side::Next;
    let app = crate::testing::window(5);
    let files = crate::testing::folder(5);
    let (state, worker) = crate::testing::state_for(&app, files.clone());
    let generation = 4;
    worker.set_open_frame(Some(crate::versions::Key::file(files[2].clone())));
    {
        let mut st = state.borrow_mut();
        crate::panel::browser::rebuild_browser(&mut st, &app);
        st.current = Some(2);
        let sent = crate::panel::browser::neighbors_of(&st, 2);
        assert!(sent.iter().all(|n| n.edit.lens.enabled));
        st.develop.neighbors_sent =
            Some(crate::panel::browser::NeighborsSent::of(&st, 2, generation));
    }
    // Made already: nothing waits.
    worker.neighbors(generation, crate::worker::Heading::steady(Next), Vec::new());
    flip_lens_on_new(&app, false);
    let (at, waiting) = worker.neighbors_waiting().expect("sent");
    assert_eq!(at, generation);
    assert_eq!(waiting.len(), 3, "sent again");
}

/// A version "From the defaults" starts as a new edit of the frame
/// does: its lens section as the switch says.
#[test]
fn a_version_from_the_defaults_starts_as_the_lens_switch_says() {
    let (dir, _files, app, state, worker, _) = listed_with_lens_on("lens-version");
    flip_lens_on_new(&app, false);
    crate::panel::history::show_settled_pending(&mut state.borrow_mut(), &app, &worker);
    crate::panel::versions::new_version(&state, &app, &worker, true, false);
    let st = state.borrow();
    let version = &st.sidecars[0].versions.last().expect("a version").line;
    assert!(!version.recorded());
    assert!(!version.current().lens.enabled);
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

#[test]
fn the_sheet_opens_counts_and_moves() {
    let dir = scratch("sheet");
    let files = shoot(&dir);
    let app = crate::testing::window(files.len());
    let (state, _worker) = crate::testing::state_for(&app, files.clone());
    state.borrow_mut().window.write_sidecars = true;

    // Ctrl+, opens it, with the place and the count as they are.
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Control.into(),
        });
    crate::testing::press(&app, ",");
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Control.into(),
        });
    assert!(app.get_settings_open());
    assert_eq!(app.get_sidecar_placement(), BESIDE);
    assert_eq!(app.get_sidecars_elsewhere(), 1);

    // Flipping the place moves nothing: only the count changes.
    app.set_sidecar_placement(FOLDER.into());
    app.invoke_placement_changed();
    assert_eq!(state.borrow().window.placement, Placement::Folder);
    assert_eq!(app.get_sidecars_elsewhere(), 2);
    assert!(Sidecar::path_in(&files[0], Placement::Beside).exists());

    // The move, confirmed: done, reported, and the count is none.
    app.invoke_sidecars_move();
    assert_eq!(app.get_sidecars_elsewhere(), 0);
    assert_eq!(
        app.get_settings_note(),
        "Moved 2 sidecars into the hidden folder."
    );
    assert!(Sidecar::path_in(&files[0], Placement::Folder).exists());

    app.set_xmp_sidecars(true);
    app.invoke_xmp_changed();
    assert!(state.borrow().window.xmp_sidecars);

    // Escape closes it.
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert!(!app.get_settings_open());
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn a_stale_copy_removed_is_not_counted_as_moved() {
    let dir = scratch("stale");
    let (a, b) = (dir.join("A.CR3"), dir.join("B.CR3"));
    let mut sidecar = Sidecar::default();
    // A under the folder only; B beside, with an older copy
    // under the folder too.
    sidecar.save_unchecked(&a, Placement::Folder).unwrap();
    sidecar.save_unchecked(&b, Placement::Beside).unwrap();
    let stale = Sidecar::path_in(&b, Placement::Folder);
    std::fs::write(&stale, "{}").unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    std::fs::File::options()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_modified(old)
        .unwrap();

    let moved = move_sidecars(&[a.clone(), b.clone()], Placement::Beside);
    assert_eq!((moved.moved, moved.dropped), (1, 1));
    assert_eq!(
        moved_words(&moved, Placement::Beside),
        "Moved 1 sidecar beside their raws. Removed 1 older copy left in the other place."
    );
    assert!(Sidecar::path_in(&a, Placement::Beside).exists());
    assert!(!stale.exists());
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn no_sidecars_moves_nothing() {
    let dir = scratch("nosidecars");
    let files = shoot(&dir);
    let app = crate::testing::window(files.len());
    let (state, _worker) = crate::testing::state_for(&app, files.clone());
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = false;
        st.window.placement = Placement::Folder;
    }
    app.invoke_settings_asked();
    assert!(!app.get_sidecars_written(), "the sheet is told");
    app.invoke_sidecars_move();
    assert!(Sidecar::path_in(&files[0], Placement::Beside).exists());
    assert_eq!(app.get_sidecars_elsewhere(), 2);
    crate::testing::remove_dir_retry(&dir);
}

/// The scale row: on the sheet at the percentage the window
/// started at; one typed is taken on Enter, held to 50 to 300, and
/// one that differs from the start's says it waits for the next
/// start; text that is not a number puts the field back. A factor
/// set by hand says it wins instead.
#[test]
fn the_scale_row_takes_any_percentage_for_the_next_start() {
    // The scale's notes: the next start's, and the variable's.
    const NEXT: &str = "SettingsSheet::scale-next-start";
    const BY_HAND: &str = "SettingsSheet::scale-by-hand-note";
    let app = crate::testing::window(0);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    show_ui_scale(&app, 150);
    app.set_ui_scale_started(150);
    app.invoke_settings_asked();
    assert!(app.get_settings_open());
    assert_eq!(
        crate::testing::count_id(&app, "SettingsSheet::interface-heading"),
        1
    );
    assert_eq!(app.get_ui_scale(), "150");
    // The Language row says the same under it, always.
    assert_eq!(
        crate::testing::count_id(&app, "SettingsSheet::language-next-start"),
        1
    );
    let base = crate::testing::count_id(&app, NEXT);
    assert_eq!(base, 0);
    let typed = |text: &str| {
        app.set_ui_scale(text.into());
        app.invoke_ui_scale_changed();
        (app.get_ui_scale().to_string(), app.get_ui_scale_percent())
    };
    assert_eq!(typed("137"), ("137".into(), 137));
    assert_eq!(crate::testing::count_id(&app, NEXT), base + 1);
    assert_eq!(
        crate::testing::label_of(&app, NEXT),
        crate::testing::label_of(&app, "SettingsSheet::language-next-start"),
        "the Language row's words"
    );
    assert_eq!(typed("20"), ("50".into(), 50));
    assert_eq!(typed("400"), ("300".into(), 300));
    assert_eq!(typed("abc"), ("300".into(), 300), "put back");
    assert_eq!(typed(""), ("300".into(), 300), "put back");
    assert_eq!(crate::testing::count_id(&app, NEXT), base + 1);
    assert_eq!(typed("150"), ("150".into(), 150));
    assert_eq!(crate::testing::count_id(&app, NEXT), base);
    // Typed and not entered: taken as the sheet closes.
    app.set_ui_scale("112".into());
    app.set_settings_open(false);
    // Slint runs the changed handlers with the next event.
    crate::testing::press(&app, slint::platform::Key::Shift);
    assert_eq!(app.get_ui_scale_percent(), 112);
    app.invoke_settings_asked();
    assert_eq!(crate::testing::count_id(&app, NEXT), base + 1);
    // By hand: the variable's line, and not the next start's.
    app.set_ui_scale_by_hand(true);
    assert_eq!(typed("125"), ("125".into(), 125));
    assert_eq!(crate::testing::count_id(&app, BY_HAND), 1);
    assert_eq!(crate::testing::count_id(&app, NEXT), base);
}

/// Done closing the sheet on a scale other than the window's says on
/// the status line that it waits for the next start, since the
/// sheet's note goes with the sheet (issue 241); a scale changed and
/// changed back, or left alone, says nothing.
#[test]
fn done_on_a_changed_scale_says_it_waits_for_the_next_start() {
    let closed = |typed: &[&str]| {
        let app = crate::testing::window(0);
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        show_ui_scale(&app, 100);
        app.set_ui_scale_started(100);
        app.set_status("".into());
        app.invoke_settings_asked();
        for text in typed {
            app.set_ui_scale((*text).into());
            app.invoke_ui_scale_changed();
        }
        crate::testing::click_id(&app, "SettingsSheet::done");
        crate::testing::press(&app, slint::platform::Key::Shift);
        assert!(!app.get_settings_open());
        app.get_status().to_string()
    };
    assert_eq!(closed(&["150"]), "the new scale applies at the next start");
    assert_eq!(closed(&["150", "100"]), "", "changed back");
    assert_eq!(closed(&[]), "", "left alone");
}

/// Start in: the last folder until a folder is chosen; a click on
/// Chosen folder asks, a cancel leaves the row as it was, a folder
/// picked is shown, and Last folder goes back.
#[test]
fn the_start_row_takes_a_chosen_folder_or_the_last() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_settings_category("Library".into());
    app.invoke_settings_asked();
    assert_eq!(app.get_start_choice(), START_LAST);
    assert_eq!(
        crate::testing::count_id(&app, "SettingsSheet::start-in-row"),
        1
    );
    assert_eq!(
        crate::testing::segments_shown(&app, "SettingsSheet::start-in-row"),
        2
    );
    crate::testing::segment(&app, "SettingsSheet::start-in-row", START_CHOSEN);
    // Canceled: still the last folder.
    app.invoke_start_picked(START_CHOSEN.into());
    assert_eq!(app.get_start_choice(), START_LAST);
    // A folder picked, shown under the row.
    let dir = scratch("start");
    START_CHOSEN_IN_TEST.with(|c| *c.borrow_mut() = Some(Some(dir.to_path_buf())));
    app.invoke_start_picked(START_CHOSEN.into());
    assert_eq!(app.get_start_choice(), START_CHOSEN);
    let shown = crate::report::path_shown(&dir);
    assert_eq!(app.get_start_folder(), shown.as_str());
    assert_eq!(
        crate::testing::label_of(&app, "SettingsSheet::start-folder-text"),
        shown
    );
    // Back to the last folder: the path goes.
    app.invoke_start_picked(START_LAST.into());
    assert_eq!(app.get_start_choice(), START_LAST);
    assert_eq!(
        crate::testing::count_id(&app, "SettingsSheet::start-folder-text"),
        0
    );
    crate::testing::remove_scratch(state, &dir);
}

/// Move on after a rating, flag or label is the Settings sheet's,
/// under CULLING on its Library tab: a click on it turns culling's
/// Move on on and keeps it, and again off.
#[test]
fn the_move_on_switch_is_in_the_settings_sheet() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_settings_category("Library".into());
    app.invoke_settings_asked();
    crate::testing::settle(&app);
    const ID: &str = "SettingsSheet::move-on-toggle";
    assert_eq!(crate::testing::count_id(&app, ID), 1);
    assert!(!app.get_cull_move_on());
    crate::testing::click_switch_by_id(&app, ID);
    assert!(app.get_cull_move_on());
    assert!(state.borrow().culling.cull_move_on);
    crate::testing::click_switch_by_id(&app, ID);
    assert!(!state.borrow().culling.cull_move_on);
}

/// The rating keys' switch is under CULLING too, off until it is
/// clicked; what it was left at is kept, and a file from before it,
/// or one that has it and a field no build knows, reads.
#[test]
fn the_rating_keys_switch_is_in_the_settings_sheet_and_kept() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_settings_category("Library".into());
    app.invoke_settings_asked();
    crate::testing::settle(&app);
    const ID: &str = "SettingsSheet::rating-key-toggle";
    assert_eq!(crate::testing::count_id(&app, ID), 1);
    assert!(!state.borrow().culling.rating_key_clears);
    crate::testing::click_switch_by_id(&app, ID);
    assert!(app.get_rating_key_clears());
    assert!(state.borrow().culling.rating_key_clears);

    let dir = scratch("rating-key");
    let path = dir.join("settings.json");
    std::fs::write(&path, r#"{"cull_move_on": true}"#).unwrap();
    let old = settings::Settings::load_from(&path);
    assert!(old.cull_move_on && !old.rating_key_clears, "absent is off");
    let on = state.borrow().culling.rating_key_clears;
    settings::Settings::change_at(&path, |s| s.rating_key_clears = on);
    let read = settings::Settings::load_from(&path);
    assert!(read.cull_move_on && read.rating_key_clears);

    crate::testing::click_switch_by_id(&app, ID);
    assert!(!state.borrow().culling.rating_key_clears);
    crate::testing::remove_scratch(state, &dir);
}

/// Move on in the right panel's VIEW, in the Loupe and in Compare, is
/// the Settings sheet's switch: one setting, which either flips and
/// both show, kept as it is flipped and read back at the next start.
#[test]
fn the_move_on_switch_in_view_is_the_settings_one() {
    use i_slint_backend_testing::ElementHandle;
    const VIEW: &str = "ViewSection::move-on-toggle";
    const SHEET: &str = "SettingsSheet::move-on-toggle";
    let on = |app: &App, id: &str| {
        ElementHandle::find_by_element_id(app, id)
            .next()
            .unwrap_or_else(|| panic!("no {id}"))
            .accessible_checked()
    };
    let app = crate::testing::window(4);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(4));
    app.invoke_select(0);
    crate::testing::open_loupe(&app);
    assert_eq!(crate::testing::count_id(&app, VIEW), 1, "in the Loupe");
    assert_eq!(on(&app, VIEW), Some(false));

    // Flipped in VIEW: the setting, and the sheet's switch with it.
    crate::testing::click_switch_by_id(&app, VIEW);
    assert!(app.get_cull_move_on());
    assert!(state.borrow().culling.cull_move_on);
    assert_eq!(on(&app, VIEW), Some(true));
    app.set_settings_category("Library".into());
    app.invoke_settings_asked();
    crate::testing::settle(&app);
    assert_eq!(on(&app, SHEET), Some(true), "the sheet shows VIEW's flip");

    // Flipped in the sheet: VIEW shows it. The sheet's switch is clicked
    // where it is: `click_switch_by_id` scrolls the panel toward its
    // element, which would take VIEW out of the panel's view.
    let sheet = ElementHandle::find_by_element_id(&app, SHEET)
        .next()
        .expect("the sheet's switch");
    let (at, size) = crate::testing::toggle_parts(&sheet).switch;
    crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert!(!state.borrow().culling.cull_move_on);
    app.set_settings_open(false);
    crate::testing::settle(&app);
    assert_eq!(on(&app, VIEW), Some(false), "VIEW shows the sheet's flip");

    // In Compare too.
    crate::testing::press(&app, "c");
    crate::testing::settle(&app);
    assert!(app.get_compare() > 1, "Compare");
    assert_eq!(crate::testing::count_id(&app, VIEW), 1, "in Compare");
    crate::testing::click_switch_by_id(&app, VIEW);
    assert!(state.borrow().culling.cull_move_on);

    // Kept as it is flipped, as `prefs::keep` writes it, and read back
    // into the next window as the start reads it.
    let dir = scratch("move-on");
    let path = dir.join("settings.toml");
    let flipped = state.borrow().culling.cull_move_on;
    settings::Settings::change_at(&path, |s| s.cull_move_on = flipped);
    let read = settings::Settings::load_from(&path);
    assert!(read.cull_move_on);
    let next = crate::testing::window(4);
    let (state, _worker) = crate::testing::state_for(&next, crate::testing::folder(4));
    state.borrow_mut().culling.cull_move_on = read.cull_move_on;
    next.set_cull_move_on(read.cull_move_on);
    next.invoke_select(0);
    crate::testing::open_loupe(&next);
    assert_eq!(on(&next, VIEW), Some(true), "read back in VIEW");
    next.set_settings_category("Library".into());
    next.invoke_settings_asked();
    crate::testing::settle(&next);
    assert_eq!(on(&next, SHEET), Some(true), "and in the sheet");
}

/// The filter bar's switch: off, the bar is gone from Library's
/// toolbar over the grid and over the Loupe, and the filter set still
/// holds; on, it is back in both.
#[test]
fn the_filter_bar_switch_hides_the_bar_in_the_grid_and_in_culling() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.global::<FilterState>().set_on(true);
    const TIP: &str = "the test's own tip";
    const SORT: &str = "SortButton::root";
    app.set_sort_menu(SortMenu {
        tip: TIP.into(),
        ..Default::default()
    });
    // The saved filters are the filter bar's, gone with it; the Sort
    // button stays on the toolbar's header row either way.
    app.set_grid_open(true);
    let grid_on = crate::testing::count_id(&app, "FilterPresets::preset-drop");
    assert_eq!(grid_on, 1);
    assert_eq!(crate::testing::count_id(&app, SORT), 1);
    assert_eq!(crate::testing::label_of(&app, SORT), TIP);
    let (bar_sort, _) = crate::testing::by_id(&app, SORT);
    app.set_filter_bar(false);
    app.invoke_filter_bar_changed();
    assert_eq!(
        crate::testing::count_id(&app, "FilterPresets::preset-drop"),
        0
    );
    assert_eq!(crate::testing::count_id(&app, SORT), 1, "Sort stays");
    assert_eq!(crate::testing::label_of(&app, SORT), TIP);
    let (row_sort, _) = crate::testing::by_id(&app, SORT);
    assert_eq!(
        row_sort.y, bar_sort.y,
        "stays on the header row: {row_sort:?}"
    );
    assert!(
        app.global::<FilterState>().get_on(),
        "the filter still applies"
    );
    app.set_filter_bar(true);
    app.invoke_filter_bar_changed();
    assert_eq!(
        crate::testing::count_id(&app, "FilterPresets::preset-drop"),
        1
    );
    assert_eq!(crate::testing::count_id(&app, SORT), 1);
    // The Loupe: the same toolbar over the photo, the same bar in it.
    app.set_culling(true);
    app.set_grid_open(false);
    assert!(app.get_library_bar_on());
    assert_eq!(
        crate::testing::count_id(&app, "FilterPresets::preset-drop"),
        1
    );
    app.set_filter_bar(false);
    app.invoke_filter_bar_changed();
    assert_eq!(
        crate::testing::count_id(&app, "FilterPresets::preset-drop"),
        0
    );
    assert!(
        app.global::<FilterState>().get_on(),
        "the filter still applies"
    );
    // The filter key, with no bar to send it to, opens nothing.
    app.invoke_filter_asked();
    assert!(!app.get_grid_open());
    drop(state);
}

/// The tokens the curve's chosen point and the marks on the picture
/// are drawn in: the blue they were drawn in before either was a
/// token, in each of the first three themes.
#[test]
fn the_first_themes_keep_the_blue_on_the_curve_and_the_picture() {
    let app = crate::testing::window(0);
    let theme = app.global::<crate::Theme>();
    let blue = slint::Color::from_rgb_u8(0x6e, 0xa8, 0xff);
    for name in &crate::settings::THEMES[..3] {
        theme.set_name((*name).into());
        assert_eq!(theme.get_accent(), blue, "{name}'s accent");
        assert_eq!(theme.get_overlay(), blue, "{name}'s overlay");
    }
}

/// Each built-in palette's appearance, as the window's `Theme` gives
/// it once the palette is in force, and `light` with it. A name that
/// is no palette's reads as Charcoal, a dark one.
#[test]
fn each_theme_says_its_appearance() {
    let app = crate::testing::window(0);
    let theme = app.global::<crate::Theme>();
    for name in crate::settings::THEMES {
        theme.set_name(name.into());
        let light = matches!(name, "Light" | "Studio Light");
        let want = if light {
            crate::Appearance::Light
        } else {
            crate::Appearance::Dark
        };
        assert_eq!(theme.get_appearance(), want, "{name}'s appearance");
        assert_eq!(theme.get_light(), light, "{name}'s light");
    }
    theme.set_name("No such palette".into());
    assert_eq!(theme.get_appearance(), crate::Appearance::Dark);
    assert!(!theme.get_light());
}

/// The theme list: a pick puts its palette in force at once, the
/// window's `Theme` with it, Studio's white ink over its blue among
/// them, and a name the settings do not know goes back to Charcoal.
#[test]
fn the_theme_row_sets_the_palette() {
    let app = crate::testing::window(0);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.invoke_settings_asked();
    assert_eq!(app.global::<crate::Theme>().get_name(), "Charcoal");
    let charcoal = app.global::<crate::Theme>().get_surface();
    let chosen = |t: &crate::Theme| (t.get_selection(), t.get_focus_ring());
    let charcoal_chosen = chosen(&app.global::<crate::Theme>());
    const BOX: &str = "SettingsSheet::theme-box";
    assert_eq!(crate::testing::count_id(&app, BOX), 1);
    // The list opened and walked from its head to the name.
    let pick = |name: &str| {
        use slint::platform::Key;
        const NAMES: [&str; 6] = [
            "Charcoal",
            "Grey",
            "Light",
            "Lambda",
            "Studio",
            "Studio Light",
        ];
        let at = NAMES.iter().position(|n| *n == name).expect("a theme");
        crate::testing::click_id(&app, BOX);
        crate::testing::settle(&app);
        crate::testing::press(&app, Key::Home);
        for _ in 0..at {
            crate::testing::press(&app, Key::DownArrow);
        }
        crate::testing::press(&app, Key::Return);
        crate::testing::settle(&app);
    };
    pick("Light");
    assert_eq!(app.get_theme(), "Light");
    let theme = app.global::<crate::Theme>();
    assert_eq!(theme.get_name(), "Light");
    assert!(theme.get_light());
    assert_ne!(theme.get_surface(), charcoal);
    // A chosen row and the focus show on Light's grounds too.
    let light_chosen = chosen(&theme);
    assert_ne!(light_chosen.0, charcoal_chosen.0);
    assert_ne!(light_chosen.1, charcoal_chosen.1);
    pick("Grey");
    assert_eq!(app.global::<crate::Theme>().get_name(), "Grey");
    // Lambda is Charcoal's surfaces under another accent, its chosen
    // row tinted with it, and a fill at rest that is not the accent;
    // the marks on the picture keep the blue.
    let theme = app.global::<crate::Theme>();
    assert_eq!(theme.get_fill(), theme.get_accent());
    let blue = theme.get_accent();
    pick("Lambda");
    assert_eq!(theme.get_name(), "Lambda");
    assert_eq!(theme.get_surface(), charcoal);
    assert_ne!(theme.get_accent(), blue);
    assert_ne!(theme.get_fill(), theme.get_accent());
    assert_eq!(theme.get_overlay(), blue);
    assert_ne!(chosen(&theme), charcoal_chosen);
    assert_ne!(theme.get_selection(), theme.get_hover());
    // Studio: greys of its own under a deeper blue, with white over
    // it; Studio Light the same in daylight. The marks on the picture
    // keep the blue in both.
    let white = slint::Color::from_rgb_u8(0xff, 0xff, 0xff);
    pick("Studio");
    assert_eq!(theme.get_name(), "Studio");
    assert!(!theme.get_light());
    assert_ne!(theme.get_surface(), charcoal);
    assert_ne!(theme.get_accent(), blue);
    assert_eq!(theme.get_on_accent(), white);
    assert_eq!(theme.get_overlay(), blue);
    let reads = |ground: slint::Color| {
        let lum = |c: slint::Color| {
            let lin = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.red()) + 0.7152 * lin(c.green()) + 0.0722 * lin(c.blue())
        };
        (lum(white) + 0.05) / (lum(ground) + 0.05)
    };
    for blue in [
        theme.get_accent(),
        theme.get_accent_hover(),
        theme.get_accent_pressed(),
    ] {
        assert!(reads(blue) >= 4.5, "white on {blue:?}");
    }
    let studio = theme.get_surface();
    pick("Studio Light");
    assert_eq!(theme.get_name(), "Studio Light");
    assert!(theme.get_light());
    assert_ne!(theme.get_surface(), studio);
    assert_eq!(theme.get_on_accent(), white);
    pick("Charcoal");
    assert_eq!(app.global::<crate::Theme>().get_surface(), charcoal);
    assert_eq!(theme.get_accent(), blue);
    assert_ne!(theme.get_on_accent(), white);
    app.set_theme("Mauve".into());
    app.invoke_theme_changed();
    assert_eq!(app.global::<crate::Theme>().get_name(), "Charcoal");
}

/// The window bundles French: selected, the row lists English as
/// the source and shows French at its place, then selects English
/// again. (Translated text is proved by greycard-i18n-probe, on a
/// catalog of its own.)
#[test]
fn the_window_selects_a_bundled_language() {
    use slint::Model;
    let app = crate::testing::window(0);
    slint::select_bundled_translation("fr").expect("French is bundled");
    show_languages(&app, "fr");
    let names: Vec<String> = app.get_languages().iter().map(|s| s.to_string()).collect();
    assert_eq!(names.len(), crate::i18n::languages().len() + 2);
    assert_eq!(names[1], "English");
    let french = names
        .iter()
        .position(|n| n == "Français")
        .expect("French is listed");
    assert_eq!(app.get_language_index(), i32::try_from(french).unwrap());
    slint::select_bundled_translation("").expect("English is the source");
    start_language(&app, "en");
    assert_eq!(app.get_language_index(), 1);
    assert_eq!(crate::i18n::selected(), "");
}

/// Japanese's face goes into Slint's own collection (this thread's)
/// without emptying a generic family Slint's text asks for, and the
/// first face those families give, the Latin one, stays. Called as the
/// start calls it, without the start's selecting of the language, which
/// would turn the words of the tests beside it.
#[test]
fn a_cjk_face_keeps_slints_generic_families_resolving() {
    use slint::fontique_012::fontique::{GenericFamily, QueryFamily, QueryStatus, SourceCache};
    let _app = crate::testing::window(0);
    let generics = [GenericFamily::SystemUi, GenericFamily::SansSerif];
    let first_face = || {
        let mut c = slint::fontique_012::shared_collection();
        let mut cache = SourceCache::default();
        let mut query = c.query(&mut cache);
        query.set_families(generics.map(QueryFamily::Generic));
        let mut found = None;
        query.matches_with(|f| {
            found = Some((f.family, f.index));
            QueryStatus::Stop
        });
        found
    };
    let Some(before) = first_face() else {
        eprintln!("a_cjk_face_keeps_slints_generic_families_resolving: skipped, no system fonts");
        return;
    };
    let held = |g| {
        slint::fontique_012::shared_collection()
            .generic_families(g)
            .next()
            .is_some()
    };
    let had = generics.map(held);
    crate::i18n::face::apply("ja");
    for (g, had) in generics.into_iter().zip(had) {
        assert!(!had || held(g), "{g:?} has no families after the rewrite");
    }
    assert_eq!(first_face(), Some(before));
}

/// The Language row lists System, English and each catalog's
/// language in its own name; a choice is the tag the setting keeps,
/// System empty, and an unknown tag shows as System.
#[test]
fn the_language_row_lists_the_catalogs() {
    use slint::Model;
    let app = crate::testing::window(0);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.invoke_settings_asked();
    assert!(crate::testing::count_id(&app, "SettingsSheet::language-box") >= 1);
    let names: Vec<String> = app.get_languages().iter().map(|s| s.to_string()).collect();
    // The catalogs follow English in their tags' order, French among
    // them wherever the other languages put it.
    assert_eq!(names[..2], ["System", "English"]);
    let french = names
        .iter()
        .position(|n| n == "Français")
        .expect("French is listed");
    let french = i32::try_from(french).unwrap();
    let spanish = names
        .iter()
        .position(|n| n == "Español")
        .expect("Spanish is listed");
    let spanish = i32::try_from(spanish).unwrap();
    assert_eq!(app.get_language_index(), 0);
    assert_eq!(language_chosen(0), "");
    assert_eq!(language_chosen(1), "en");
    assert_eq!(language_chosen(french), "fr");
    assert_eq!(language_chosen(spanish), "es");
    assert_eq!(language_chosen(-1), "");
    assert_eq!(language_chosen(99), "");
    app.set_language_index(french);
    app.invoke_language_changed();
    assert_eq!(language_chosen(app.get_language_index()), "fr");
    show_languages(&app, "fr");
    assert_eq!(app.get_language_index(), french);
    show_languages(&app, "fr-CA");
    assert_eq!(app.get_language_index(), french);
    show_languages(&app, "es-MX");
    assert_eq!(app.get_language_index(), spanish);
    show_languages(&app, "en");
    assert_eq!(app.get_language_index(), 1);
    show_languages(&app, "xx");
    assert_eq!(app.get_language_index(), 0);
}

/// The scroll bar rows: a click puts the way and the size in force
/// at once, through the window's `ScrollBars`, and every bar's
/// thumb is as thick as the size says, at rest and under the
/// pointer; a name the settings do not know goes back to the first.
#[test]
fn the_scroll_bar_rows_set_every_bar() {
    use i_slint_backend_testing::ElementHandle;
    let app = crate::testing::window(40);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    let settle = || {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1000));
        slint::platform::update_timers_and_animations();
    };
    // The thinnest of the thumbs that scroll something, the strip's
    // among them: its thickness across its bar.
    let thickness = || {
        settle();
        ElementHandle::find_by_element_id(&app, "ScrollBand::thumb")
            .map(|e| e.size())
            .filter(|s| s.width > 0.0 && s.height > 0.0)
            .map(|s| s.width.min(s.height))
            .reduce(f32::min)
            .expect("a bar that scrolls")
    };
    assert_eq!(thickness(), 2.0, "Thin at the start");
    app.invoke_settings_asked();
    let bars = || app.global::<crate::ScrollBars>();
    assert_eq!(
        (bars().get_mode(), bars().get_size()),
        ("Fade".into(), "Thin".into())
    );
    use crate::testing::click_segment;
    click_segment(&app, "SettingsSheet::scroll-bars-row", "Stay");
    assert_eq!(app.get_scroll_bars(), "Stay");
    assert!(bars().get_stay());
    click_segment(&app, "SettingsSheet::scroll-bars-row", "Fade");
    assert!(!bars().get_stay());
    for (size, rest, lit, band) in [
        ("Medium", 4.0, 10.0, 18.0),
        ("Wide", 6.0, 14.0, 22.0),
        ("Thin", 2.0, 6.0, 14.0),
    ] {
        click_segment(&app, "SettingsSheet::scroll-bar-size-row", size);
        assert_eq!(app.get_scroll_bar_size(), size);
        assert_eq!(bars().get_size(), size);
        assert_eq!(bars().get_rest(), rest, "{size}");
        assert_eq!(bars().get_lit(), lit, "{size}");
        assert_eq!(
            app.global::<crate::Theme>().get_scrollbar_band(),
            band,
            "{size}"
        );
        assert_eq!(thickness(), rest, "{size}");
    }
    app.set_scroll_bars("Always".into());
    app.invoke_scroll_bars_changed();
    assert_eq!(bars().get_mode(), "Fade");
    app.set_scroll_bar_size("Huge".into());
    app.invoke_scroll_bar_size_changed();
    assert_eq!(bars().get_size(), "Thin");
}

/// About: the version, and the folders the run keeps its files in,
/// the home folder short.
#[test]
fn the_about_category_says_the_version_and_the_folders() {
    let app = crate::testing::window(0);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.set_settings_category("About".into());
    app.invoke_settings_asked();
    assert_eq!(app.get_about_version(), greycard_version::LABEL);
    assert_eq!(
        crate::testing::label_of(&app, "SettingsSheet::version-text"),
        greycard_version::LABEL
    );
    assert_eq!(
        crate::testing::count_id(&app, "SettingsSheet::check-now-button"),
        1
    );
    // Each folder greycard's own; on Windows the logs go in a
    // folder of their own under the library's, and the library and
    // the caches share `%LOCALAPPDATA%\greycard`, so a folder is
    // said once for each row that names it.
    let shown = about_dirs();
    let [_, library, caches, log] = &shown;
    for dir in [library, caches, log] {
        let logs = cfg!(windows) && dir.ends_with(r"greycard\logs");
        assert!(dir.ends_with("greycard") || logs, "{dir}");
        let rows = shown.iter().filter(|d| *d == dir).count();
        let said = ["settings-path", "library-path", "caches-path", "log-path"]
            .into_iter()
            .filter(|id| crate::testing::count_id(&app, &format!("SettingsSheet::{id}")) == 1)
            .filter(|id| crate::testing::label_of(&app, &format!("SettingsSheet::{id}")) == *dir)
            .count();
        assert_eq!(said, rows, "{dir}");
    }
    if let Some(home) = dirs::home_dir() {
        assert!(!log.contains(&*home.to_string_lossy()), "{log}");
    }
}

/// About's tip jar: a click, or Tab from the column and Return, asks
/// for the Ko-fi page, and the host's own handler opens nothing in a
/// test.
#[test]
fn the_about_category_links_to_the_tip_jar() {
    use crate::testing::{click_id, count_id, press, settle};
    use slint::platform::Key;
    let app = crate::testing::window(0);
    let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
    app.invoke_about_link_clicked("https://ko-fi.com/jessolmstead".into());
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = asked.clone();
    app.on_about_link_clicked(move |url| seen.borrow_mut().push(url.into()));
    app.set_settings_category("About".into());
    app.invoke_settings_asked();
    settle(&app);
    assert_eq!(count_id(&app, "SettingsSheet::support-button"), 1);
    click_id(&app, "SettingsSheet::support-button");
    assert_eq!(*asked.borrow(), ["https://ko-fi.com/jessolmstead"]);
    // From the keys: the column has them, Tab goes on to the button.
    app.set_settings_open(false);
    settle(&app);
    app.invoke_settings_asked();
    settle(&app);
    press(&app, Key::Tab);
    press(&app, Key::Return);
    assert_eq!(*asked.borrow(), ["https://ko-fi.com/jessolmstead"; 2]);
}

#[test]
fn the_rows_words_name_the_places() {
    for p in [Placement::Beside, Placement::Folder] {
        assert_eq!(placement_named(placement_name(p)), p);
    }
    assert_eq!(placement_named("anything"), Placement::Beside);
}

#[test]
fn the_thumbnail_cache_is_said_in_megabytes() {
    use greycard_library::thumbs::{Split, Usage};
    let mb = 1024 * 1024;
    let known = |bytes, entries, cap| CacheShown::Known {
        usage: Split {
            thumbs: Usage { bytes, entries },
            previews: Usage::default(),
        },
        cap,
        preview_cap: 0,
    };
    // On, the lines say it and the words nothing.
    assert_eq!(thumb_cache_words(known(5 * mb / 2, 312, 300 * mb)), "");
    let lines = thumb_cache_lines(known(5 * mb / 2, 312, 300 * mb));
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].name, "Thumbnails");
    assert_eq!(lines[0].words, "312 · 2.5 MB of 300 MB · 1%");
    assert!((lines[0].fill - 2.5 / 300.0).abs() < 1e-6);
    // Off with nothing kept, and off with a cache left from before,
    // which the sheet still offers to clear.
    assert!(thumb_cache_words(known(0, 0, 0)).starts_with("Off:"));
    assert_eq!(
        thumb_cache_words(known(3 * mb, 40, 0)),
        "Off. 40 thumbnails from before, 3.0 MB."
    );
    assert_eq!(known(3 * mb, 40, 0).entries(), 40);
    // The previews against their own cap, counted in what Clear
    // takes.
    let both = CacheShown::Known {
        usage: Split {
            thumbs: Usage {
                bytes: 5 * mb / 2,
                entries: 312,
            },
            previews: Usage {
                bytes: 18 * mb,
                entries: 40,
            },
        },
        cap: 300 * mb,
        preview_cap: 8192 * mb,
    };
    let lines = thumb_cache_lines(both);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1].name, "Local previews");
    assert_eq!(lines[1].words, "40 · 18.0 MB of 8.0 GB · 0%");
    // Off, there is nothing to measure.
    assert!(thumb_cache_lines(known(3 * mb, 40, 0)).is_empty());
    assert!(thumb_cache_lines(CacheShown::Counting).is_empty());
    assert_eq!(both.entries(), 352);
    assert_eq!(CacheShown::Counting.entries(), 0);
    assert_eq!(thumb_cache_words(CacheShown::Counting), "Counting...");
    assert!(thumb_cache_words(CacheShown::Missing).starts_with("No cache"));
}

/// The network roots' minutes: shown as the window runs them, taken
/// when a whole number and changed (the timer's every with it), and
/// put back when not a number; zero is never, and so is the switch
/// off, which a zero typed turns off.
#[test]
fn the_network_poll_field_takes_whole_minutes() {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    state.borrow_mut().views.library.poll_every = crate::roots::poll_every(10);
    app.invoke_settings_asked();
    assert_eq!(app.get_network_poll_minutes(), "10");
    app.set_network_poll_minutes(" 25 ".into());
    app.invoke_network_poll_changed();
    assert_eq!(app.get_network_poll_minutes(), "25");
    assert_eq!(
        state.borrow().views.library.poll_every,
        Some(std::time::Duration::from_secs(25 * 60))
    );
    for bad in ["soon", "2.5", "-1", ""] {
        app.set_network_poll_minutes(bad.into());
        app.invoke_network_poll_changed();
        assert_eq!(app.get_network_poll_minutes(), "25", "{bad:?} put back");
        assert_eq!(
            state.borrow().views.library.poll_every,
            Some(std::time::Duration::from_secs(25 * 60))
        );
    }
    assert!(app.get_network_poll_on());
    // A zero typed is never, and turns the switch off; the field keeps
    // the last minutes for the switch turned back on.
    app.set_network_poll_minutes("0".into());
    app.invoke_network_poll_changed();
    assert_eq!(
        state.borrow().views.library.poll_every,
        None,
        "zero is never"
    );
    assert!(!app.get_network_poll_on());
    assert_eq!(app.get_network_poll_minutes(), "25");
    app.invoke_settings_asked();
    assert!(!app.get_network_poll_on());
    assert_eq!(app.get_network_poll_minutes(), "25");
    app.set_network_poll_on(true);
    app.invoke_network_poll_changed();
    assert_eq!(
        state.borrow().views.library.poll_every,
        Some(std::time::Duration::from_secs(25 * 60))
    );
    // The switch off is never too, kept as a zero.
    app.set_network_poll_on(false);
    app.invoke_network_poll_changed();
    assert_eq!(state.borrow().views.library.poll_every, None);
    // On with nothing kept and no minutes of its own, the field offers ten.
    app.set_network_poll_minutes("".into());
    app.invoke_settings_asked();
    assert_eq!(app.get_network_poll_minutes(), "10");
    app.set_network_poll_on(true);
    app.invoke_network_poll_changed();
    assert_eq!(
        state.borrow().views.library.poll_every,
        Some(std::time::Duration::from_secs(10 * 60))
    );
    // Past what a clock holds: saturates, as the launch's does.
    app.set_network_poll_minutes(u64::MAX.to_string().into());
    app.invoke_network_poll_changed();
    assert!(state.borrow().views.library.poll_every.is_some());
}

/// The previews' cap field: shown as the cache has it, taken when a
/// whole number and changed (the cache's previews capped by it, the
/// thumbnails' cap left), and put back when not a number.
#[test]
fn the_previews_cap_field_takes_whole_megabytes() {
    let dir = scratch("preview-cap");
    let app = crate::testing::window(0);
    let (_state, worker) = crate::testing::state_for(&app, Vec::new());
    let mb = 1024 * 1024;
    let mut cache = greycard_library::Thumbs::at(dir.join("thumbs"), 300 * mb)
        .with_previews(crate::previews::SIZE, 8192 * mb);
    cache.seed_split(Default::default());
    worker.set_thumb_cache(Some(cache));
    app.invoke_settings_asked();
    assert_eq!(app.get_preview_cache_cap(), "8192");
    assert_eq!(app.get_thumb_cache_cap(), "300");
    let caps = || {
        let held = worker.thumb_cache();
        let held = held.lock().unwrap();
        let c = held.as_ref().unwrap();
        (c.cap() / mb, c.preview_cap() / mb)
    };
    let until = |want: (u64, u64)| {
        let start = std::time::Instant::now();
        while caps() != want {
            assert!(start.elapsed().as_secs() < 10, "{:?} for {want:?}", caps());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    app.set_preview_cache_cap(" 2048 ".into());
    app.invoke_preview_cache_cap_changed();
    assert_eq!(app.get_preview_cache_cap(), "2048");
    until((300, 2048));
    for bad in ["lots", "1.5", "-3", ""] {
        app.set_preview_cache_cap(bad.into());
        app.invoke_preview_cache_cap_changed();
        assert_eq!(app.get_preview_cache_cap(), "2048", "{bad:?} put back");
    }
    assert_eq!(caps(), (300, 2048));
    app.set_preview_cache_cap("0".into());
    app.invoke_preview_cache_cap_changed();
    until((300, 0));
    crate::testing::remove_dir_retry(&dir);
}

/// The caps the sheet shows are the ones last set, even while a
/// count or an eviction holds the cache: never the settings file,
/// which a held lock used to fall back to.
#[test]
fn the_caps_shown_are_live_while_the_cache_is_held() {
    let dir = scratch("caps-held");
    let app = crate::testing::window(0);
    let (_state, worker) = crate::testing::state_for(&app, Vec::new());
    let mb = 1024 * 1024;
    let mut cache = greycard_library::Thumbs::at(dir.join("thumbs"), 300 * mb)
        .with_previews(crate::previews::SIZE, 8192 * mb);
    cache.seed_split(Default::default());
    worker.set_thumb_cache(Some(cache));
    app.set_preview_cache_cap("2048".into());
    app.invoke_preview_cache_cap_changed();
    app.set_thumb_cache_cap("500".into());
    app.invoke_thumb_cache_cap_changed();
    let shared = worker.thumb_cache();
    let held = shared.lock().unwrap();
    app.invoke_settings_asked();
    assert_eq!(app.get_preview_cache_cap(), "2048");
    assert_eq!(app.get_thumb_cache_cap(), "500");
    app.set_preview_cache_cap("lots".into());
    app.invoke_preview_cache_cap_changed();
    assert_eq!(
        app.get_preview_cache_cap(),
        "2048",
        "put back to the live cap"
    );
    app.set_thumb_cache_cap("lots".into());
    app.invoke_thumb_cache_cap_changed();
    assert_eq!(app.get_thumb_cache_cap(), "500", "put back to the live cap");
    drop(held);
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn the_cap_is_whole_megabytes_and_never_overflows() {
    assert_eq!(cap_typed(" 300 "), Some(300));
    assert_eq!(cap_typed("0"), Some(0));
    assert_eq!(cap_typed("2.5"), None);
    assert_eq!(cap_typed("-1"), None);
    assert_eq!(cap_typed(""), None);
    assert_eq!(cap_bytes(300), 300 * 1024 * 1024);
    assert_eq!(cap_bytes(1 << 44), u64::MAX);
    assert_eq!(cap_bytes(u64::MAX), u64::MAX);
}

/// A window with a frame open on the Develop tab, the panel's
/// MONITOR and SOFT PROOF sections showing.
fn develop_window() -> (App, Rc<Shared>, Rc<Worker>) {
    let app = crate::testing::window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    app.invoke_select(0);
    (app, state, worker)
}

/// The Settings sheet's row `id`: the label of the option it shows
/// as chosen, in the window's language.
fn row_shows(app: &App, id: &str) -> String {
    use i_slint_backend_testing::ElementHandle;
    let row = crate::testing::all_by_id(app, &format!("SettingsSheet::{id}"))
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("{id} on the sheet"));
    let (at, size) = (row.absolute_position(), row.size());
    // The row's radio group, which says its current option.
    ElementHandle::find_by_element_id(app, "Segmented::fs")
        .find(|g| {
            let p = g.absolute_position();
            p.x >= at.x && p.x < at.x + size.width && p.y >= at.y && p.y < at.y + size.height
        })
        .unwrap_or_else(|| panic!("{id}'s radio group"))
        .accessible_value()
        .unwrap_or_default()
        .to_string()
}

/// A click on `option` (the option itself, not its words) in the
/// sheet's row `id`.
fn click_row(app: &App, id: &str, option: &str) {
    crate::testing::click_segment(app, &format!("SettingsSheet::{id}"), option);
}

/// A click on the one `option` the panel shows, the sheet closed.
fn click_panel(app: &App, id: &str, option: &str) {
    crate::testing::by_id(app, id);
    assert_eq!(crate::testing::count_id(app, id), 1, "{id}");
    crate::testing::click_segment(app, id, option);
}

/// The sheet open at `category`.
fn open_page(app: &App, category: &str) {
    app.set_settings_category(category.into());
    app.invoke_settings_asked();
    assert!(app.get_settings_open());
}

/// The sheet open at Interface, where the canvas, the monitor, and the
/// soft proof are.
fn open_interface(app: &App) {
    open_page(app, "Interface");
}

/// The sheet open at Export, where the export's format and color, Edit
/// in, and the author and copyright are.
fn open_export(app: &App) {
    open_page(app, "Export");
}

/// The canvas, the monitor's profile, and the soft proof's profile
/// and intent: a row of the sheet changes the setting the panel's
/// control changes, and the panel's control shows on the row.
#[test]
fn the_editing_rows_are_the_panels_own_choices() {
    let (app, _state, _worker) = develop_window();
    // The canvases' names, in the window's language: the row's
    // options, where the settings keep the English.
    let shown: Vec<String> = crate::render::CANVAS_NAMES
        .iter()
        .map(|n| crate::i18n::text(n))
        .collect();
    assert_eq!(
        app.get_canvas_names()
            .iter()
            .map(|n| n.to_string())
            .collect::<Vec<_>>(),
        shown
    );
    // The swatches paint what the shader paints outside the frame.
    let colors = app.get_canvas_colors();
    assert_eq!(colors.row_count(), crate::render::CANVAS_NAMES.len());
    for (i, c) in colors.iter().enumerate() {
        let want = crate::render::canvas_rgb(i as i32).map(|v| (v * 255.0).round() as u8);
        assert_eq!([c.red(), c.green(), c.blue()], want, "canvas {i}");
    }
    let kept = || crate::panel::startup::remember(&app);
    // The sheet's rows, read back from the settings kept.
    open_interface(&app);
    for (name, shown) in crate::render::CANVAS_NAMES.iter().zip(&shown) {
        click_row(&app, "canvas-row", shown);
        assert_eq!(kept().canvas_color, *name);
        assert_eq!(row_shows(&app, "canvas-row"), *shown);
    }
    click_row(&app, "monitor-row", "Adobe RGB");
    assert_eq!(app.get_display_profile(), "Adobe RGB");
    assert_eq!(kept().display_profile, "Adobe RGB");
    click_row(&app, "proof-row", "Display P3");
    assert_eq!(kept().proof_profile, "Display P3");
    click_row(&app, "intent-row", "Relative");
    assert_eq!(kept().proof_intent, "Relative");
    // A file chosen shows its path under the row, as the panel's.
    app.set_display_file("/profiles/monitor.icc".into());
    click_row(&app, "monitor-row", "File");
    assert_eq!(kept().display_profile, "/profiles/monitor.icc");
    assert_eq!(
        crate::testing::label_of(&app, "SettingsSheet::display-file-text"),
        "/profiles/monitor.icc"
    );
    // The panel's controls, the sheet closed; the rows show them.
    app.set_settings_open(false);
    click_panel(&app, "MonitorSection::profile-row", "System");
    assert_eq!(kept().display_profile, "System");
    click_panel(&app, "ProofSection::proof-row", "Rec.2020");
    assert_eq!(kept().proof_profile, "Rec.2020");
    click_panel(&app, "ProofSection::intent-row", "Perceptual");
    assert_eq!(kept().proof_intent, "Perceptual");
    // The canvas's first swatch, at the left of its row of swatches.
    let (at, size) = crate::testing::by_id(&app, "MonitorSection::canvas-swatches");
    crate::testing::click(&app, at.x + 4.0, at.y + size.height / 2.0);
    assert_eq!(kept().canvas_color, crate::render::CANVAS_NAMES[0]);
    open_interface(&app);
    // A row says its option's label, in the window's language: the
    // option is what the settings keep.
    assert_eq!(row_shows(&app, "canvas-row"), shown[0]);
    assert_eq!(row_shows(&app, "monitor-row"), crate::tr!("System"));
    assert_eq!(row_shows(&app, "proof-row"), "Rec.2020");
    assert_eq!(row_shows(&app, "intent-row"), crate::tr!("Perceptual"));
}

/// A window whose settings file is a scratch one, and the timer
/// that keeps the panel's choices in it, as a run starts it.
fn kept_window() -> (
    App,
    Rc<Shared>,
    Rc<Worker>,
    slint::Timer,
    crate::testing::Scratch,
) {
    let (app, state, worker, timer, _, dir) = kept_window_over(None);
    (app, state, worker, timer, dir)
}

/// `kept_window` over a file holding `text` as the run starts, with
/// the choices the close writes.
fn kept_window_over(
    text: Option<&str>,
) -> (
    App,
    Rc<Shared>,
    Rc<Worker>,
    slint::Timer,
    crate::panel::startup::Choices,
    crate::testing::Scratch,
) {
    let dir = crate::testing::scratch_dir("choices-kept");
    let file = dir.join("settings.json");
    if let Some(text) = text {
        std::fs::write(&file, text).unwrap();
    }
    crate::settings::use_file(Some(file));
    let (_, set_aside) = crate::settings::Settings::load_at_start();
    let (app, state, worker) = develop_window();
    let choices = crate::panel::startup::Choices::new(&app, &state.borrow(), set_aside, false);
    let timer = crate::panel::startup::keep_choices(&app, &state, &choices);
    (app, state, worker, timer, choices, dir)
}

/// One tick of the keeping timer, and the file as it then stands.
fn file_after_a_tick() -> crate::settings::Settings {
    i_slint_backend_testing::mock_elapsed_time(crate::panel::startup::CHOICES_EVERY);
    crate::settings::Settings::load()
}

/// The keeping timer's tick lets go a buffer a raw's length pooled
/// past its idle time, with no reader calling in.
#[test]
fn the_tick_lets_an_idle_pooled_buffer_go() {
    let (_app, _state, _worker, _timer, dir) = kept_window();
    greycard_core::decode::pool_idle_buffer();
    file_after_a_tick();
    assert_eq!(greycard_core::decode::idle_pooled(), 0);
    crate::settings::use_file(None);
    crate::testing::remove_dir_retry(&dir);
}

/// A Mac's Quit ends the process inside the event loop, before the
/// close's write: the canvas, the monitor, and the soft proof are
/// in the file as soon as they are chosen.
#[test]
fn the_editing_choices_are_in_the_file_before_any_close() {
    let (app, _state, _worker, _timer, dir) = kept_window();
    open_interface(&app);
    let canvas = crate::render::CANVAS_NAMES[1];
    // The row's options are the canvases' names in the window's
    // language; the file keeps the name.
    let shown = app.get_canvas_names().row_data(1).expect("a second canvas");
    click_row(&app, "canvas-row", &shown);
    click_row(&app, "monitor-row", "Adobe RGB");
    click_row(&app, "proof-row", "Display P3");
    click_row(&app, "intent-row", "Relative");
    let file = file_after_a_tick();
    assert_eq!(file.canvas_color, canvas);
    assert_eq!(file.display_profile, "Adobe RGB");
    assert_eq!(file.proof_profile, "Display P3");
    assert_eq!(file.proof_intent, "Relative");
    crate::settings::use_file(None);
    crate::testing::remove_dir_retry(&dir);
}

/// A field written to the file as it changes (the sidecar switch,
/// by `keep`) stays as written when the panel's choices are written
/// after it.
#[test]
fn a_kept_field_outlives_the_next_write_of_the_choices() {
    let (app, _state, _worker, _timer, dir) = kept_window();
    assert!(!file_after_a_tick().shared.xmp_sidecars);
    // As `keep` writes, which a test build skips.
    let mut file = crate::settings::Settings::load();
    file.shared.xmp_sidecars = true;
    file.save();
    open_interface(&app);
    click_row(&app, "monitor-row", "Adobe RGB");
    let file = file_after_a_tick();
    assert_eq!(file.display_profile, "Adobe RGB");
    assert!(file.shared.xmp_sidecars);
    crate::settings::use_file(None);
    crate::testing::remove_dir_retry(&dir);
}

/// A file that will not parse at the start is kept aside, and the
/// close writes nothing over it until a choice changes; then the
/// defaults and that change are written.
#[test]
fn a_broken_file_is_kept_aside_and_written_only_after_a_change() {
    let (app, state, _worker, _timer, choices, dir) = kept_window_over(Some("{ not json"));
    let (file, aside) = (dir.join("settings.json"), dir.join("settings.json.bad"));
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), "{ not json");
    assert!(!file.exists());
    choices.write(&app, &state.borrow(), true);
    assert!(!file.exists(), "the close wrote the defaults");
    open_interface(&app);
    click_row(&app, "monitor-row", "Adobe RGB");
    assert_eq!(file_after_a_tick().display_profile, "Adobe RGB");
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), "{ not json");
    crate::settings::use_file(None);
    crate::testing::remove_dir_retry(&dir);
}

/// A file the start could not read, read again by the time a choice
/// changes and the window closes, is written by neither: every other
/// choice on show is a default.
#[cfg(unix)]
#[test]
fn a_file_unread_at_the_start_is_not_written_at_the_close() {
    let dir = crate::testing::scratch_dir("choices-unread");
    let file = dir.join("settings.json");
    // A link to itself, which no read follows.
    std::os::unix::fs::symlink(&file, &file).unwrap();
    crate::settings::use_file(Some(file.clone()));
    let (_, set_aside) = crate::settings::Settings::load_at_start();
    let (app, state, _worker) = develop_window();
    let choices = crate::panel::startup::Choices::new(&app, &state.borrow(), set_aside, false);
    let _timer = crate::panel::startup::keep_choices(&app, &state, &choices);
    std::fs::remove_file(&file).unwrap();
    let text = serde_json::to_string(&crate::settings::Settings {
        canvas_color: crate::render::CANVAS_NAMES[1].into(),
        ..Default::default()
    })
    .unwrap();
    std::fs::write(&file, &text).unwrap();
    open_interface(&app);
    click_row(&app, "monitor-row", "Adobe RGB");
    file_after_a_tick();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    choices.write(&app, &state.borrow(), true);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    crate::settings::use_file(None);
    crate::testing::remove_dir_retry(&dir);
}

/// Once anything writes a set-aside file again (the update check,
/// a Settings switch), the close writes the panel's fields over it,
/// no choice changed.
#[test]
fn the_close_writes_once_a_set_aside_file_is_written_again() {
    use crate::settings::Settings;
    let (app, state, _worker, _timer, choices, dir) = kept_window_over(Some("{ not json"));
    let file = dir.join("settings.json");
    // As the update check writes, the panel untouched.
    Settings::change(|s| s.shared.xmp_sidecars = true);
    // A panel field other than shown, by hand, so only the write
    // above is this run's.
    let shown = crate::panel::startup::remember(&app).monitor_pinned;
    let other = Settings {
        monitor_pinned: format!("{shown}-other"),
        ..Settings::load()
    };
    std::fs::write(&file, serde_json::to_string(&other).unwrap()).unwrap();
    choices.write(&app, &state.borrow(), true);
    let kept = Settings::load();
    assert_eq!(kept.monitor_pinned, shown);
    assert!(kept.shared.xmp_sidecars);
    crate::settings::use_file(None);
    crate::testing::remove_dir_retry(&dir);
}

/// A file broken mid-run (a hand edit with a typo) is kept aside by
/// the next write, which is the defaults and the change.
#[test]
fn a_file_broken_mid_run_is_kept_aside_by_the_next_change() {
    let (app, _state, _worker, _timer, dir) = kept_window();
    let file = dir.join("settings.json");
    std::fs::write(&file, "{ not json").unwrap();
    open_interface(&app);
    click_row(&app, "monitor-row", "Adobe RGB");
    assert_eq!(file_after_a_tick().display_profile, "Adobe RGB");
    assert_eq!(
        std::fs::read_to_string(dir.join("settings.json.bad")).unwrap(),
        "{ not json"
    );
    crate::settings::use_file(None);
    crate::testing::remove_dir_retry(&dir);
}

/// A good file is written at the close as it always was, choice
/// changed or not.
#[test]
fn the_close_writes_over_a_good_file() {
    let canvas = crate::render::CANVAS_NAMES[1];
    let good = serde_json::to_string(&crate::settings::Settings {
        canvas_color: canvas.into(),
        ..Default::default()
    })
    .unwrap();
    let (app, state, _worker, _timer, choices, dir) = kept_window_over(Some(&good));
    let shown = crate::panel::startup::remember(&app).canvas_color;
    assert_ne!(shown, canvas);
    choices.write(&app, &state.borrow(), true);
    assert_eq!(crate::settings::Settings::load().canvas_color, shown);
    assert!(!dir.join("settings.json.bad").exists());
    crate::settings::use_file(None);
    crate::testing::remove_dir_retry(&dir);
}

/// The window is written at the close and not by the timer's
/// writes, which keep the file's; a window this build does not know
/// stays in the file.
#[test]
fn the_window_is_written_at_the_close_alone() {
    use crate::window_fit::kept;
    let other = r#"{"windows": {"second": {"width": 900, "height": 600}}}"#;
    let (app, state, _worker, _timer, choices, dir) = kept_window_over(Some(other));
    kept::start(false);
    let screen = kept::Screen {
        name: "DP-1".into(),
        position: (0, 0),
        size: (2560, 1440),
        scale: 1.0,
    };
    let normal = kept::normal_of((1300, 850), 1.0, Some((40, 30)), Some(&screen));
    kept::observe_as(kept::State::default(), normal);
    open_interface(&app);
    click_row(&app, "monitor-row", "Adobe RGB");
    let file = file_after_a_tick();
    assert_eq!(file.display_profile, "Adobe RGB");
    assert_eq!(file.windows.keys().collect::<Vec<_>>(), ["second"]);
    choices.write(&app, &state.borrow(), true);
    kept::stop();
    let file = crate::settings::Settings::load();
    assert_eq!(file.windows.keys().collect::<Vec<_>>(), ["main", "second"]);
    let main = &file.windows["main"];
    assert_eq!(
        (main.width, main.height, main.at, main.maximized),
        (1300.0, 850.0, Some([40.0, 30.0]), false)
    );
    assert_eq!(main.monitor.as_ref().unwrap().name, "DP-1");
    assert_eq!(file.windows["second"].width, 900.0);
    crate::settings::use_file(None);
    crate::testing::remove_dir_retry(&dir);
}

/// The export's format and color space: a row of the sheet is the
/// export sheet's choice, and the export sheet's shows on the row.
#[test]
fn the_export_rows_are_the_export_sheets_own() {
    let (app, _state, _worker) = develop_window();
    let kept = || crate::panel::startup::remember(&app);
    open_export(&app);
    assert_eq!(
        crate::testing::count_id(&app, "SettingsSheet::export-heading"),
        1
    );
    click_row(&app, "format-row", "PNG");
    assert_eq!(kept().shared.export.format, "PNG");
    click_row(&app, "space-row", "Adobe RGB");
    assert_eq!(kept().shared.export.space, "Adobe RGB");
    app.set_settings_open(false);
    // The export sheet shows them, and its clicks come back.
    app.set_export_open(true);
    assert_eq!(app.get_export_format(), "PNG");
    crate::testing::click_segment(&app, "ExportSheet::format-row", "TIFF 16-bit");
    crate::testing::click_segment(&app, "ExportSheet::space-row", "Rec.2020");
    assert_eq!(kept().shared.export.format, "TIFF 16-bit");
    assert_eq!(kept().shared.export.space, "Rec.2020");
    app.set_export_open(false);
    open_export(&app);
    assert_eq!(row_shows(&app, "format-row"), crate::tr!("TIFF 16-bit"));
    assert_eq!(row_shows(&app, "space-row"), "Rec.2020");
    // The 8-bit TIFF, on either sheet, is the same choice.
    click_row(&app, "format-row", "TIFF 8-bit");
    assert_eq!(kept().shared.export.format, "TIFF 8-bit");
    app.set_settings_open(false);
    app.set_export_open(true);
    assert_eq!(app.get_export_format(), "TIFF 8-bit");
    crate::testing::click_segment(&app, "ExportSheet::format-row", "TIFF 16-bit");
    crate::testing::click_segment(&app, "ExportSheet::format-row", "TIFF 8-bit");
    assert_eq!(kept().shared.export.format, "TIFF 8-bit");
    app.set_export_open(false);
    open_export(&app);
    // ProPhoto and the grey spaces are the same choice, on its
    // second row.
    let more = [crate::export::Space::ProPhotoRgb]
        .into_iter()
        .chain(crate::export::Space::GREY);
    for space in more {
        click_row(&app, "space-row", space.name());
        assert_eq!(kept().shared.export.space, space.name());
        assert_eq!(row_shows(&app, "space-row"), space.name());
    }
    app.set_settings_open(false);
    app.set_export_open(true);
    crate::testing::click_segment(&app, "ExportSheet::space-row", "ProPhoto RGB");
    assert_eq!(kept().shared.export.space, "ProPhoto RGB");
    // Edit in hands a ProPhoto picture over as ProPhoto.
    let edit_in = crate::panel::edit_in::settings_for(&app);
    assert_eq!(edit_in.space, crate::export::Space::ProPhotoRgb);
    crate::testing::click_segment(&app, "ExportSheet::space-row", "Gray Gamma 2.2");
    assert_eq!(kept().shared.export.space, "Gray Gamma 2.2");
    // Edit in hands over color, which reads back as it was.
    let edit_in = crate::panel::edit_in::settings_for(&app);
    assert_eq!(edit_in.space, crate::export::Space::Srgb);
    crate::testing::click_segment(&app, "ExportSheet::space-row", "sRGB");
    assert_eq!(kept().shared.export.space, "sRGB");
    // The keys reach the choice's second row: along the first into it,
    // along it, and back. An arrow on the way moves whatever else has
    // the keys, and the color choice's within it.
    use crate::testing::press;
    use slint::platform::Key;
    let space = || app.get_export_space();
    let round = |wanted: &str| {
        (0..80).any(|_| {
            press(&app, Key::Tab);
            press(&app, Key::RightArrow);
            space() == wanted
        })
    };
    assert!(round("ProPhoto RGB"));
    press(&app, Key::RightArrow);
    assert_eq!(space(), "Gray Gamma 2.2");
    // The row's end: one more moves nothing, and Left goes back along
    // both rows to the first.
    press(&app, Key::RightArrow);
    assert_eq!(space(), "Gray Gamma 2.2");
    for _ in 0..5 {
        press(&app, Key::LeftArrow);
    }
    assert_eq!(space(), "sRGB");
}

/// The sheet's text field `id`: clicked into, emptied, `text`
/// typed, and Enter pressed when `enter`.
fn type_into(app: &App, id: &str, text: &str, enter: bool) {
    use i_slint_backend_testing::ElementHandle;
    let field = ElementHandle::find_by_element_id(app, &format!("SettingsSheet::{id}"))
        .next()
        .unwrap_or_else(|| panic!("{id} on the sheet"));
    let (at, size) = (field.absolute_position(), field.size());
    crate::testing::click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    // Select all and type over it.
    use slint::platform::{Key, WindowEvent};
    let control: slint::SharedString = Key::Control.into();
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: control.clone(),
    });
    crate::testing::press(app, "a");
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: control });
    crate::testing::press(app, Key::Backspace);
    crate::testing::type_text(app, text);
    if enter {
        crate::testing::press(app, Key::Return);
    }
}

/// The Author and Copyright fields, in Export alone: typed and
/// entered, they are the next export's rights; the sheet opened
/// again shows them; one typed and not entered is taken as the
/// sheet closes; emptied, it is none.
#[test]
fn the_author_and_copyright_fields_set_the_exports_rights() {
    let (app, state, _worker) = develop_window();
    for category in crate::settings::CATEGORIES {
        app.set_settings_open(false);
        app.set_settings_category(category.into());
        app.invoke_settings_asked();
        let shown = usize::from(category == "Export");
        assert_eq!(
            crate::testing::count_id(&app, "SettingsSheet::author-field"),
            shown,
            "{category}"
        );
        assert_eq!(
            crate::testing::count_id(&app, "SettingsSheet::copyright-field"),
            shown,
            "{category}"
        );
    }
    app.set_settings_open(false);
    open_export(&app);
    assert_eq!(app.get_settings_author(), "");
    assert!(state.borrow().window.rights().is_empty());

    type_into(&app, "author-field", " Zoë Ångström; Jo Doe ", true);
    type_into(&app, "copyright-field", "© 2026 Zoë Ångström", true);
    {
        let st = state.borrow();
        assert_eq!(st.window.author, "Zoë Ångström; Jo Doe");
        assert_eq!(st.window.copyright, "© 2026 Zoë Ångström");
        let rights = st.window.rights();
        assert_eq!(rights.author.as_deref(), Some("Zoë Ångström; Jo Doe"));
        assert_eq!(rights.copyright.as_deref(), Some("© 2026 Zoë Ångström"));
    }
    assert_eq!(app.get_settings_author(), "Zoë Ångström; Jo Doe", "trimmed");

    // Closed and opened again: shown as kept.
    app.set_settings_open(false);
    crate::testing::press(&app, slint::platform::Key::Shift);
    app.set_settings_author("stale".into());
    open_export(&app);
    assert_eq!(app.get_settings_author(), "Zoë Ångström; Jo Doe");
    assert_eq!(app.get_settings_copyright(), "© 2026 Zoë Ångström");

    // Emptied and not entered: Escape closes the sheet and takes it,
    // as none.
    type_into(&app, "copyright-field", "", false);
    assert_eq!(state.borrow().window.copyright, "© 2026 Zoë Ångström");
    crate::testing::press(&app, slint::platform::Key::Escape);
    crate::testing::press(&app, slint::platform::Key::Shift);
    assert!(!app.get_settings_open());
    {
        let st = state.borrow();
        assert_eq!(st.window.copyright, "");
        assert_eq!(st.window.rights().copyright, None);
        assert_eq!(st.window.author, "Zoë Ångström; Jo Doe");
    }
    open_export(&app);
    assert_eq!(app.get_settings_copyright(), "");
    // Tab goes from Author on to Copyright.
    type_into(&app, "author-field", "Jo Doe", false);
    crate::testing::press(&app, slint::platform::Key::Tab);
    crate::testing::type_text(&app, "© Jo");
    assert_eq!(app.get_settings_copyright(), "© Jo");
}

/// A field on the sheet takes every key, the window's shortcuts
/// among them, and the arrows, Home, and End move in its text, not
/// the frame or the edit behind the sheet.
#[test]
fn a_sheets_field_takes_every_key() {
    use slint::platform::Key;
    let (app, state, _worker) = develop_window();
    open_export(&app);
    let look = crate::panel::edit::read_look(&app);
    type_into(&app, "author-field", "gGeLx1[]/?c", false);
    for key in [
        Key::Home,
        Key::RightArrow,
        Key::Delete,
        Key::End,
        Key::LeftArrow,
    ] {
        crate::testing::press(&app, key);
    }
    crate::testing::press(&app, Key::Backspace);
    crate::testing::type_text(&app, "z");
    // On macOS Home is not a move in a line of text, so the Delete
    // after it finds the end and takes nothing.
    let typed = if cfg!(target_os = "macos") {
        "gGeLx1[]/zc"
    } else {
        "geLx1[]/zc"
    };
    assert_eq!(app.get_settings_author(), typed);
    assert!(app.get_settings_open());
    assert!(!app.get_grid_open() && !app.get_lightbox() && !app.get_cull_mode());
    assert_eq!(state.borrow().current, Some(0));
    assert_eq!(crate::panel::edit::read_look(&app), look);
}

/// What the fields keep in the file: the text, and an empty one
/// left out, as a file that never had it.
#[test]
fn the_author_and_copyright_kept_in_the_file_are_left_out_empty() {
    let dir = crate::testing::scratch_dir("rights-kept");
    let file = dir.join("settings.json");
    crate::settings::Settings::change_at(&file, |s| {
        keep_rights(s, "Zoë Ångström", "© 2026 Zoë Ångström")
    });
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"author\": \"Zoë Ångström\""), "{text}");
    let read = crate::settings::Settings::load_from(&file);
    assert_eq!(read.shared.copyright, "© 2026 Zoë Ångström");
    crate::settings::Settings::change_at(&file, |s| keep_rights(s, "", ""));
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        !text.contains("author") && !text.contains("copyright"),
        "{text}"
    );
    crate::testing::remove_dir_retry(&dir);
}

/// The Export category with the two fields filled, at 150 % and in
/// Spanish and French as in English: the card in the smallest window, the
/// fields inside the card and wide enough to type in.
#[test]
fn the_author_and_copyright_rows_fit_at_150_percent_in_french() {
    use i_slint_backend_testing::ElementHandle;
    for language in ["", "es", "fr"] {
        let (app, _state, _worker) = develop_window();
        slint::select_bundled_translation(language).expect("bundled");
        app.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
        app.window()
            .set_size(slint::LogicalSize::new(1024.0, 640.0));
        app.set_settings_author("Zoë Ångström; Jo Doe; A Third Author With A Long Name".into());
        app.set_settings_copyright("© 2026 Zoë Ångström, all rights reserved".into());
        open_export(&app);
        crate::testing::settle(&app);
        let done = ElementHandle::find_by_element_id(&app, "SettingsSheet::done")
            .next()
            .expect("Done");
        let foot = done.absolute_position().y + done.size().height;
        assert!(foot <= 640.0, "{language}: Done at {foot}");
        // The pane scrolled to its foot, where the two rows are: a
        // row clipped out of view is not found.
        for _ in 0..10 {
            app.window()
                .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                    position: slint::LogicalPosition::new(600.0, 320.0),
                    delta_x: 0.0,
                    delta_y: -200.0,
                });
        }
        crate::testing::settle(&app);
        for id in ["author-field", "copyright-field"] {
            crate::testing::count_id(&app, id);
            let field = ElementHandle::find_by_element_id(&app, &format!("SettingsSheet::{id}"))
                .next()
                .unwrap_or_else(|| panic!("{language}: {id} on the sheet"));
            let (at, size) = (field.absolute_position(), field.size());
            assert!(
                at.x >= 0.0 && at.x + size.width <= 1024.0,
                "{language} {id}: {at:?} {size:?}"
            );
            assert!(size.width >= 120.0, "{language} {id}: {size:?}");
        }
        slint::select_bundled_translation("").expect("English is the source");
    }
}

/// In the smallest window the fit allows, each category keeps the
/// card in the window and Done in reach.
#[test]
fn every_category_fits_the_smallest_window() {
    use i_slint_backend_testing::ElementHandle;
    let (app, _state, _worker) = develop_window();
    app.window()
        .set_size(slint::LogicalSize::new(1024.0, 640.0));
    for category in crate::settings::CATEGORIES {
        app.set_settings_open(false);
        app.set_settings_category(category.into());
        app.invoke_settings_asked();
        assert!(
            crate::testing::count_id(&app, "SettingsSheet::done") > 0,
            "{category}"
        );
        for done in ElementHandle::find_by_element_id(&app, "SettingsSheet::done") {
            let at = done.absolute_position();
            let foot = at.y + done.size().height;
            assert!(at.y >= 0.0 && foot <= 640.0, "{category}: Done at {foot}");
        }
    }
}

/// The grid at 1500 by 950 over 120 frames, open on the first,
/// with the window's callbacks.
fn grid_window() -> (App, std::rc::Rc<crate::Shared>) {
    let app = crate::testing::window(120);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(120));
    app.invoke_select(0);
    crate::testing::press(&app, "g");
    settle(&app);
    assert!(app.get_grid_open());
    (app, state)
}

fn settle(app: &App) {
    slint::platform::update_timers_and_animations();
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
    slint::platform::update_timers_and_animations();
}

/// A notch of the wheel over the sheet, with Ctrl held or not.
fn wheel(app: &App, by: f32, ctrl: bool) {
    use slint::platform::{Key, WindowEvent};
    let control: slint::SharedString = Key::Control.into();
    if ctrl {
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: control.clone(),
        });
    }
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(800.0, 500.0),
        delta_x: 0.0,
        delta_y: by,
    });
    if ctrl {
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: control });
    }
    settle(app);
}

/// The Cell size row and the wheel set the one cell: a size typed
/// is taken, held to the grid's range, and a word put back; a
/// Ctrl and wheel after it shows in the row.
#[test]
fn the_cell_size_row_and_the_wheel_agree() {
    let (app, _state) = grid_window();
    app.invoke_settings_asked();
    settle(&app);
    assert_eq!(app.get_grid_cell_typed(), "176");
    for (typed, cell) in [
        (" 300 ", 300.0),
        ("4000", 512.0),
        ("10", 96.0),
        ("200.4", 200.0),
    ] {
        app.set_grid_cell_typed(typed.into());
        app.invoke_grid_cell_typed_changed();
        assert_eq!(app.get_grid_cell(), cell, "{typed:?}");
        assert_eq!(app.get_grid_cell_typed(), format!("{cell}"), "{typed:?}");
    }
    for bad in ["big", "", "inf", "NaN"] {
        app.set_grid_cell_typed(bad.into());
        app.invoke_grid_cell_typed_changed();
        assert_eq!(app.get_grid_cell(), 200.0, "{bad:?} leaves the cell");
        assert_eq!(app.get_grid_cell_typed(), "200", "{bad:?} put back");
    }
    // Typed and not entered: the sheet's closing takes it.
    app.set_grid_cell_typed("360".into());
    app.set_settings_open(false);
    // Slint runs the changed handlers with the next event.
    crate::testing::press(&app, slint::platform::Key::Shift);
    settle(&app);
    assert_eq!(app.get_grid_cell(), 360.0);
    // The wheel steps from there, and the row follows.
    wheel(&app, 60.0, true);
    assert_eq!(app.get_grid_cell(), 512.0);
    assert_eq!(app.get_grid_cell_typed(), "512");
    wheel(&app, -60.0, true);
    assert_eq!(app.get_grid_cell(), 360.0);
    app.invoke_settings_asked();
    assert_eq!(app.get_grid_cell_typed(), "360");
}

/// The wheel's switch off: Ctrl and the wheel scroll the grid as
/// the wheel alone does, the cell left as it was; plus and minus
/// still size it.
#[test]
fn the_wheel_switch_off_only_scrolls() {
    let (app, _state) = grid_window();
    assert!(app.get_wheel_resizes(), "on by default");
    let cell = app.get_grid_cell();
    app.set_wheel_resizes(false);
    app.invoke_wheel_resizes_changed();
    assert_eq!(app.get_grid_scroll(), 0.0);
    wheel(&app, -60.0, true);
    assert_eq!(app.get_grid_cell(), cell);
    let scrolled = app.get_grid_scroll();
    assert!(scrolled > 0.0, "Ctrl and the wheel scroll");
    wheel(&app, -60.0, false);
    assert!(app.get_grid_scroll() > scrolled, "the wheel alone too");
    assert_eq!(app.get_grid_cell(), cell);
    crate::testing::press(&app, "+");
    settle(&app);
    assert_eq!(
        app.get_grid_cell(),
        grid::zoom(cell, 1),
        "the keys still size"
    );
    // Back on, Ctrl and the wheel size the cells again.
    app.set_wheel_resizes(true);
    app.invoke_wheel_resizes_changed();
    wheel(&app, -60.0, true);
    assert_eq!(app.get_grid_cell(), cell);
}
