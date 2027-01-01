use std::path::PathBuf;
use std::sync::Arc;

use super::*;
use crate::testing::{folder, state_for, window};
use greycard_edit::{Edit, Sidecar};

/// A version named `name` of file `file`, made in its sidecar as the
/// edit crate makes one, and the cells put in step: its id.
fn version_of(state: &Rc<Shared>, app: &App, worker: &Worker, file: usize, name: &str) -> String {
    let mut st = state.borrow_mut();
    let id = st.sidecars[file].new_version(None, Some(name)).unwrap();
    crate::versions::settle(&mut st, app, worker);
    id
}

/// What the strip and the grid list: each row's file name and the
/// version's tag on it.
fn rows(app: &App) -> Vec<(String, String)> {
    let thumbs = app.get_thumbs();
    (0..thumbs.row_count())
        .map(|r| {
            let t = thumbs.row_data(r).unwrap();
            (t.name.to_string(), t.version.to_string())
        })
        .collect()
}

fn save(app: &App, state: &Rc<Shared>) {
    let mut st = state.borrow_mut();
    let edit = read_edit(app, &st.develop.edit, st.develop.target);
    save_edit(&mut st, edit);
}

/// Each cell as (file, version id).
fn cells(st: &State) -> Vec<(usize, Option<String>)> {
    st.cells
        .iter()
        .map(|c| (c.file, c.version.as_deref().map(str::to_string)))
        .collect()
}

/// A folder of `n` frames on disk, nothing written yet.
fn disk_folder(what: &str, n: usize) -> (crate::testing::Scratch, Vec<PathBuf>) {
    let dir = crate::testing::scratch_dir(what);
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = (0..n)
        .map(|i| dir.join(format!("IMG_{i:04}.CR3")))
        .collect();
    (dir, files)
}

/// A version is a cell of its own right after its file's, wearing
/// its name and the file's name under it; the arrows walk onto it
/// and past it as onto any frame, and the file's facts are kept
/// once.
#[test]
fn a_version_cell_comes_after_its_file_and_the_arrows_walk_it() {
    let app = window(3);
    let (state, worker) = state_for(&app, folder(3));
    let id = version_of(&state, &app, &worker, 1, "Warm");
    {
        let st = state.borrow();
        assert_eq!(st.files.len(), 3, "one path a file");
        assert_eq!(st.sidecars.len(), 3, "one sidecar a file");
        assert_eq!(
            cells(&st),
            [(0, None), (1, None), (1, Some(id.clone())), (2, None)]
        );
        assert_eq!(st.version_name(2).as_deref(), Some("Warm"));
        assert_eq!(st.views.shown, [0, 1, 2, 3]);
    }
    assert_eq!(
        rows(&app),
        [
            ("IMG_0000.CR3".to_string(), String::new()),
            ("IMG_0001.CR3".to_string(), String::new()),
            ("IMG_0001.CR3".to_string(), "Warm".to_string()),
            ("IMG_0002.CR3".to_string(), String::new()),
        ]
    );
    // One cell wears the version's tag, its name in it.
    let tagged = crate::testing::all_by_id(&app, "ThumbTag::words")
        .iter()
        .filter(|w| w.accessible_label().as_deref() == Some("Warm"))
        .count();
    assert_eq!(tagged, 1);
    app.invoke_select(0);
    for want in [1, 2, 3] {
        app.invoke_step(1, false);
        assert_eq!(state.borrow().current, Some(want));
    }
    app.invoke_step(-1, false);
    assert_eq!(state.borrow().current, Some(2), "back onto the version");
    // Shift and an arrow take it into the set as a frame.
    app.invoke_step(-1, true);
    let chosen = crate::panel::browser::chosen_frames(&state.borrow());
    assert_eq!(chosen, [1, 2]);
}

/// New version (Ctrl+') copies the frame's edit as the new line's
/// one state, makes a cell for it after the file's, opens it, and
/// asks its name with "Version 2" in the field; the name typed is
/// the version's, on its cell.
#[test]
fn new_version_makes_a_cell_selects_it_and_opens_its_name() {
    let app = window(2);
    let (state, _worker) = state_for(&app, folder(2));
    app.invoke_select(0);
    app.set_exposure(0.5);
    save(&app, &state);
    app.invoke_version_new_asked(false, false);
    {
        let st = state.borrow();
        assert_eq!(st.cells.len(), 3);
        assert_eq!(st.files.len(), 2);
        assert_eq!(st.current, Some(1), "the new cell is open");
        let id = st.version_of(1).expect("a version").to_string();
        let line = st.line(1).unwrap();
        assert_eq!(line.current().light.exposure, 0.5, "the edit copied");
        assert_eq!(line.history.len(), 0, "and nothing else");
        assert_eq!(st.sidecars[0].versions.len(), 1);
        assert_eq!(st.sidecars[0].versions[0].id, id);
    }
    assert_eq!(app.get_selected(), 1);
    assert!(app.get_collection_sheet_open(), "its name asked for");
    assert_eq!(app.get_collection_sheet_name(), "Version 2");
    assert_eq!(rows(&app)[1].1, "Version 2");
    assert_eq!(app.get_history_version(), "Version 2");
    app.set_collection_sheet_name("Warm".into());
    app.invoke_collection_sheet_done();
    assert!(!app.get_collection_sheet_open());
    assert_eq!(state.borrow().sidecars[0].versions[0].name, "Warm");
    assert_eq!(rows(&app)[1].1, "Warm");
    assert_eq!(app.get_history_version(), "Warm");
    // From the original: the default edit.
    app.invoke_select(0);
    assert_eq!(app.get_history_version(), "");
    app.invoke_version_new_asked(true, false);
    let st = state.borrow();
    assert_eq!(st.cells.len(), 4);
    assert_eq!(st.current, Some(2), "after the file's other version");
    assert_eq!(*st.line(2).unwrap().current(), Edit::default());
    assert_eq!(app.get_collection_sheet_name(), "Version 3");
}

/// Rename version... asks with the version's name in the field and
/// gives the version the name typed; the file's own frame offers no
/// rename as a version.
#[test]
fn a_version_is_renamed_from_the_menu() {
    let app = window(2);
    let (state, worker) = state_for(&app, folder(2));
    let id = version_of(&state, &app, &worker, 0, "Warm");
    app.invoke_select(1);
    app.invoke_frame_menu_asked(1);
    assert_eq!(app.get_menu_version(), "Warm");
    app.invoke_version_rename_asked();
    assert!(app.get_collection_sheet_open());
    assert_eq!(app.get_collection_sheet_name(), "Warm");
    app.set_collection_sheet_name("  ".into());
    app.invoke_collection_sheet_done();
    assert!(app.get_collection_sheet_open(), "a blank name is no name");
    app.set_collection_sheet_name("Cool".into());
    app.invoke_collection_sheet_done();
    let st = state.borrow();
    assert_eq!(st.sidecars[0].version(&id).unwrap().name, "Cool");
    assert_eq!(rows(&app)[1].1, "Cool");
    drop(st);
    app.invoke_frame_menu_asked(0);
    assert_eq!(app.get_menu_version(), "", "the file's own is no version");
}

/// Swap with the original exchanges the two lines whole, edits and
/// pictures, and the version keeps its id and its name.
#[test]
fn a_swap_exchanges_the_lines_and_the_version_keeps_its_id() {
    let app = window(2);
    let (state, worker) = state_for(&app, folder(2));
    app.invoke_select(0);
    app.set_exposure(0.5);
    save(&app, &state);
    let id = version_of(&state, &app, &worker, 0, "Warm");
    app.invoke_select(1);
    app.set_exposure(1.0);
    save(&app, &state);
    {
        let mut st = state.borrow_mut();
        st.views.thumb_base[0] = Some((1, 1, vec![0, 0, 0]));
        st.views.thumb_base[1] = Some((1, 1, vec![9, 9, 9]));
    }
    app.invoke_frame_menu_asked(1);
    app.invoke_version_swap_asked();
    let st = state.borrow();
    assert_eq!(
        st.sidecars[0].current().light.exposure,
        1.0,
        "the file's own is the version's"
    );
    assert_eq!(st.line(1).unwrap().current().light.exposure, 0.5);
    assert_eq!(st.version_of(1), Some(id.as_str()), "the id stays");
    assert_eq!(st.version_name(1).as_deref(), Some("Warm"));
    assert_eq!(
        st.views.thumb_base[0].as_ref().unwrap().2,
        [9, 9, 9],
        "the pictures trade"
    );
    assert_eq!(st.views.thumb_base[1].as_ref().unwrap().2, [0, 0, 0]);
    assert_eq!(st.current, Some(1));
    assert_eq!(
        app.get_exposure(),
        0.5,
        "the panel shows the line it is on now"
    );
    assert_eq!(
        st.line(1).unwrap().history.len(),
        st.sidecars[0].version(&id).unwrap().line.history.len(),
        "nothing recorded over the swap"
    );
}

/// Delete on a version's cell asks first, in the version's words; a
/// no keeps it, a yes takes the cell and the version and leaves the
/// file and its other version. The file's own cell opens in the
/// gone cell's place.
#[test]
fn a_version_is_deleted_after_the_sheet_asks() {
    let app = window(1);
    let (state, worker) = state_for(&app, folder(1));
    let warm = version_of(&state, &app, &worker, 0, "Warm");
    let cool = version_of(&state, &app, &worker, 0, "Cool");
    assert_eq!(state.borrow().cells.len(), 3);
    app.invoke_select(1);
    app.invoke_delete_asked("selection".into());
    assert!(app.get_delete_open());
    assert_eq!(
        crate::panel::unmarked(app.get_delete_title()),
        "Delete the version Warm of IMG_0000.CR3?"
    );
    assert_eq!(
        app.get_delete_text(),
        "The file and its other versions stay."
    );
    assert_eq!(app.get_delete_confirm(), "Delete version");
    assert!(!app.get_delete_permanent());
    app.invoke_delete_answered(0);
    assert!(!app.get_delete_open());
    assert_eq!(state.borrow().cells.len(), 3, "a no keeps it");
    app.invoke_delete_asked("selection".into());
    app.invoke_delete_answered(1);
    let st = state.borrow();
    assert_eq!(cells(&st), [(0, None), (0, Some(cool.clone()))]);
    assert!(st.sidecars[0].version(&warm).is_none());
    assert_eq!(st.current, Some(0), "the file's own frame in its place");
    assert_eq!(app.get_delete_confirm(), "");
    drop(st);
    assert_eq!(rows(&app)[1].1, "Cool");
}

/// A version deleted mid-strip leaves the strip where it was: its
/// file's own cell, beside it, opens in its place.
#[test]
fn a_version_deleted_mid_strip_leaves_the_strip_where_it_was() {
    let app = window(40);
    app.window()
        .set_size(slint::LogicalSize::new(1200.0, 800.0));
    let (state, worker) = state_for(&app, folder(40));
    let settle = || {
        for _ in 0..4 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
            slint::platform::update_timers_and_animations();
        }
    };
    version_of(&state, &app, &worker, 20, "Warm");
    settle();
    app.invoke_select(21);
    settle();
    assert_eq!(state.borrow().version_name(21).as_deref(), Some("Warm"));
    let layout = crate::cells::strip_layout(&app);
    let (left, width) = layout.place(21).unwrap();
    app.invoke_strip_hold(left + width / 2.0 - app.get_strip_view() / 2.0);
    settle();
    let scroll = app.get_strip_scroll();
    assert!(scroll > 0.0);
    app.invoke_delete_asked("selection".into());
    app.invoke_delete_answered(1);
    settle();
    assert_eq!(state.borrow().current, Some(20), "its file's own cell");
    assert_eq!(app.get_selected(), 20);
    assert_eq!(app.get_strip_scroll(), scroll, "the strip jumped");
}

/// Two versions chosen and deleted at once both go, and the file's
/// sidecar is written once for the two.
#[test]
fn two_versions_deleted_at_once_both_go() {
    let app = window(1);
    let (dir, files) = disk_folder("versions-delete-two", 1);
    let (state, worker) = state_for(&app, files.clone());
    state.borrow_mut().window.write_sidecars = true;
    let warm = version_of(&state, &app, &worker, 0, "Warm");
    let cool = version_of(&state, &app, &worker, 0, "Cool");
    app.invoke_select(1);
    state.borrow_mut().views.picked = vec![1, 2];
    crate::sidecars::write_file(&mut state.borrow_mut(), 0);
    let saved = state.borrow().sidecars[0].saved;
    app.invoke_delete_asked("selection".into());
    assert_eq!(app.get_delete_title(), "Delete 2 versions?");
    assert_eq!(app.get_delete_confirm(), "Delete versions");
    app.invoke_delete_answered(1);
    {
        let st = state.borrow();
        assert!(st.sidecars[0].version(&warm).is_none(), "Warm went");
        assert!(st.sidecars[0].version(&cool).is_none(), "Cool went");
        assert_eq!(cells(&st), [(0, None)]);
        assert_eq!(st.sidecars[0].saved, saved + 1, "one write for the two");
        assert_eq!(st.current, Some(0));
    }
    let disk = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
    assert!(disk.versions.is_empty());
    crate::testing::remove_scratch(state, &dir);
}

/// The menu's Delete version... acts on the cell right-clicked and
/// not on the selection: with the file's own cell and another
/// version chosen beside it, the one under the pointer alone goes.
#[test]
fn the_menu_s_delete_version_acts_on_the_cell_right_clicked() {
    let app = window(1);
    let (state, worker) = state_for(&app, folder(1));
    let warm = version_of(&state, &app, &worker, 0, "Warm");
    let cool = version_of(&state, &app, &worker, 0, "Cool");
    app.invoke_select(0);
    state.borrow_mut().views.picked = vec![0, 1, 2];
    app.invoke_frame_menu_asked(2);
    assert_eq!(app.get_menu_version(), "Cool");
    app.invoke_version_delete_asked();
    assert_eq!(
        crate::panel::unmarked(app.get_delete_title()),
        "Delete the version Cool of IMG_0000.CR3?"
    );
    app.invoke_delete_answered(1);
    let st = state.borrow();
    assert!(st.sidecars[0].version(&cool).is_none(), "Cool went");
    assert!(st.sidecars[0].version(&warm).is_some(), "Warm stays");
    assert_eq!(cells(&st), [(0, None), (0, Some(warm.clone()))]);
    drop(st);
    // On the file's own cell the menu offers no version to delete.
    app.invoke_frame_menu_asked(0);
    assert_eq!(app.get_menu_version(), "");
}

/// The panel on a version's cell edits that version's line: its
/// history, its undo; the file's own line is untouched, and stays
/// so through a step back to the file's own cell.
#[test]
fn the_panel_on_a_version_edits_that_line_alone() {
    let app = window(1);
    let (state, worker) = state_for(&app, folder(1));
    let id = version_of(&state, &app, &worker, 0, "Warm");
    app.invoke_select(1);
    app.set_exposure(1.0);
    save(&app, &state);
    app.set_exposure(1.5);
    save(&app, &state);
    {
        let st = state.borrow();
        let line = &st.sidecars[0].version(&id).unwrap().line;
        assert_eq!(line.current().light.exposure, 1.5);
        assert_eq!(
            *st.sidecars[0].current(),
            Edit::default(),
            "the file's own untouched"
        );
        assert!(st.sidecars[0].history.is_empty());
    }
    app.invoke_undo();
    assert_eq!(
        state.borrow().line(1).unwrap().current().light.exposure,
        1.0,
        "the undo on the version's line"
    );
    app.invoke_select(0);
    assert_eq!(app.get_exposure(), 0.0, "the file's own panel");
    assert_eq!(*state.borrow().sidecars[0].current(), Edit::default());
    app.invoke_select(1);
    assert_eq!(app.get_exposure(), 1.0);
}

/// An export from a version's cell carries the version: its name
/// joins the file's, IMG_0000-Warm.jpg, beside the file's own, and
/// the set's lines name it "IMG_0000 (Warm)".
#[test]
fn an_export_from_a_version_is_named_for_it() {
    let app = window(1);
    let (state, worker) = state_for(&app, folder(1));
    let id = version_of(&state, &app, &worker, 0, "Warm");
    app.invoke_select(0);
    app.invoke_step(1, true);
    let frames = crate::panel::deliver::set_frames(&mut state.borrow_mut(), &app);
    assert_eq!(frames.len(), 2);
    assert!(frames[0].4.is_none());
    let v = frames[1].4.clone().unwrap();
    assert_eq!((v.id.as_str(), v.name.as_str()), (id.as_str(), "Warm"));
    let sources: Vec<(PathBuf, Option<String>)> = frames
        .iter()
        .map(|f| (f.0.clone(), f.4.as_ref().map(|v| v.name.clone())))
        .collect();
    let out = std::path::Path::new("/out");
    let named = crate::queue::named_of(
        &sources,
        Some(out),
        None,
        crate::export::Format::Jpeg,
        crate::export::OnExists::Increment,
    );
    assert_eq!(named[0].0, out.join("IMG_0000.jpg"));
    assert_eq!(named[1].0, out.join("IMG_0000-Warm.jpg"));
    let frame = crate::queue::Frame {
        source: frames[1].0.clone(),
        edit: frames[1].1.clone(),
        version: frames[1].4.clone(),
        turn: 0,
        time_shift: 0,
        said: Default::default(),
        read_position: false,
        seed_blend: false,
        ours: None,
        ours_beside: Vec::new(),
        out: named[1].0.clone(),
        moved_from: None,
    };
    assert_eq!(crate::queue::label(&frame), "IMG_0000 (Warm)");
}

/// Two frames on disk, the first's sidecar with a version "Warm" and
/// a rating: the version's id.
fn shoot(dir: &Path) -> (PathBuf, PathBuf, String) {
    use greycard_library::fixture::{R5, R6, write_frame};
    std::fs::create_dir_all(dir).unwrap();
    let (a, b) = (dir.join("a.tif"), dir.join("b.tif"));
    write_frame(&a, &R5, 1);
    write_frame(&b, &R6, 2);
    let mut s = Sidecar {
        line: greycard_edit::Line::of(Edit::for_picture(), 0).unwrap(),
        ..Sidecar::default()
    };
    s.meta.rating = 2;
    let id = s.new_version(None, Some("Warm")).unwrap();
    s.save(&a).unwrap();
    (a, b, id)
}

/// A folder opened from the disk reads each sidecar's versions as
/// it reads the meta: a cell each after its file's. An edit on the
/// version's cell is written into the version's line of the one
/// sidecar, the file's own line as it was; a rating on it is the
/// file's, written once.
#[test]
fn a_folder_from_the_disk_lists_versions_and_a_save_keeps_them() {
    let dir = crate::testing::scratch_dir("versions-disk");
    let (a, _b, id) = shoot(&dir);
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    state.borrow_mut().window.write_sidecars = true;
    crate::panel::browser::open_folder(&state, &app, &worker, &dir);
    crate::roots::land_sent(&state, &app, &worker);
    {
        let st = state.borrow();
        assert_eq!(cells(&st), [(0, None), (0, Some(id.clone())), (1, None)]);
        assert_eq!(st.sidecar(1).meta.rating, 2, "the file's meta");
    }
    assert_eq!(rows(&app)[1], ("a.tif".to_string(), "Warm".to_string()));
    app.invoke_select(1);
    app.set_exposure(0.8);
    save(&app, &state);
    let saved = state.borrow().sidecars[0].saved;
    assert!(app.invoke_meta_key("4".into()));
    let on_disk = Sidecar::load_as_file(&a).unwrap().unwrap();
    assert_eq!(
        on_disk.version(&id).unwrap().line.current().light.exposure,
        0.8
    );
    assert_eq!(on_disk.current().light.exposure, 0.0, "the file's own line");
    assert!(on_disk.history.is_empty());
    assert_eq!(on_disk.meta.rating, 4);
    assert_eq!(on_disk.saved, saved + 1, "the key wrote the file once");
    assert_eq!(rows(&app).len(), 3);
    crate::testing::remove_scratch(state, &dir);
}

/// A view of the roots lists a file's versions from its row in the
/// index, a cell each standing in with the version's own marks,
/// nothing read; the version's cell opened reads the sidecar, and
/// what is edited there is the version's.
#[test]
fn a_roots_view_lists_versions_from_the_index() {
    let dir = crate::testing::scratch_dir("versions-index");
    let root = dir.join("shoot");
    let (a, _b, id) = shoot(&root);
    // The version edited, so its row says so and the file's does not.
    let mut s = Sidecar::load_as_file(&a).unwrap().unwrap();
    s.line_mut(Some(&id)).unwrap().record({
        let mut e = Edit::for_picture();
        e.light.exposure = 0.6;
        e
    });
    s.save(&a).unwrap();
    let db = dir.join("index").join("library.sqlite");
    greycard_library::Library::open(&db)
        .unwrap()
        .index_tree(&root, &mut |_| {})
        .unwrap();
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    {
        let mut st = state.borrow_mut();
        st.views.index_reader = Some(greycard_library::Library::open_read_only(&db).unwrap());
        st.window.write_sidecars = true;
        st.views.library.roots.add(&root).unwrap();
        crate::roots::recount(&mut st, &app);
    }
    crate::roots::open_view(
        &state,
        &app,
        &worker,
        crate::roots::View::Roots(Some(root.clone())),
    );
    crate::roots::land_sent(&state, &app, &worker);
    {
        let st = state.borrow();
        assert_eq!(cells(&st), [(0, None), (0, Some(id.clone())), (1, None)]);
        assert!(!crate::rows::is_loaded(&st, 1), "stood in from its row");
        assert_eq!(crate::panel::browser::frame_marks(&st, 0), (false, false));
        assert_eq!(crate::panel::browser::frame_marks(&st, 1), (true, false));
    }
    assert_eq!(rows(&app)[1].1, "Warm");
    let thumbs = app.get_thumbs();
    assert!(!thumbs.row_data(0).unwrap().edited);
    assert!(
        thumbs.row_data(1).unwrap().edited,
        "the version's own pencil"
    );
    app.invoke_select(1);
    crate::rows::land_pending(&state, &app, &worker);
    assert!(crate::rows::is_loaded(&state.borrow(), 1));
    assert_eq!(app.get_exposure(), 0.6, "the version's edit on the panel");
    app.set_exposure(0.9);
    save(&app, &state);
    let on_disk = Sidecar::load_as_file(&a).unwrap().unwrap();
    assert_eq!(
        on_disk.version(&id).unwrap().line.current().light.exposure,
        0.9
    );
    assert_eq!(on_disk.current().light.exposure, 0.0);
    crate::testing::remove_scratch(state, &dir);
}

/// A roots view over a shoot of two frames, indexed from the disk: `a`
/// exported, with a version edited, so its row says exported and lists
/// the version (its own line unedited); every frame standing in from its
/// row.
struct Indexed {
    a: PathBuf,
    id: String,
    db: PathBuf,
    app: App,
    state: Rc<Shared>,
    worker: Rc<Worker>,
    dir: crate::testing::Scratch,
}

fn indexed_shoot(what: &str) -> Indexed {
    let dir = crate::testing::scratch_dir(what);
    let root = dir.join("shoot");
    let (a, _b, id) = shoot(&root);
    let mut s = Sidecar::load_as_file(&a).unwrap().unwrap();
    s.line_mut(Some(&id)).unwrap().record({
        let mut e = Edit::for_picture();
        e.light.exposure = 0.6;
        e
    });
    s.line.last_export = Some(greycard_edit::Exported {
        file: dir.join("a.jpg").display().to_string(),
        at: 1,
        ..Default::default()
    });
    s.save(&a).unwrap();
    let db = dir.join("index").join("library.sqlite");
    greycard_library::Library::open(&db)
        .unwrap()
        .index_tree(&root, &mut |_| {})
        .unwrap();
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    {
        let mut st = state.borrow_mut();
        st.views.index_reader = Some(greycard_library::Library::open_read_only(&db).unwrap());
        st.window.write_sidecars = true;
        st.views.library.roots.add(&root).unwrap();
        crate::roots::recount(&mut st, &app);
    }
    crate::roots::open_view(
        &state,
        &app,
        &worker,
        crate::roots::View::Roots(Some(root.clone())),
    );
    crate::roots::land_sent(&state, &app, &worker);
    {
        let st = state.borrow();
        assert_eq!(cells(&st), [(0, None), (0, Some(id.clone())), (1, None)]);
        let r = &st.from_row[0];
        assert!(!r.read && r.exported && r.versions.len() == 1);
    }
    Indexed {
        dir,
        a,
        id,
        db,
        app,
        state,
        worker,
    }
}

/// `a`'s row in the index as it is now: (edited, exported, versions).
fn row_marks(db: &Path, a: &Path) -> (bool, bool, usize) {
    let row = greycard_library::Library::open_read_only(db)
        .unwrap()
        .rows_of_with(std::slice::from_ref(&a.to_path_buf()), &mut |p| {
            p.to_path_buf()
        })
        .unwrap()
        .remove(0)
        .expect("a row");
    (row.edited, row.exported, row.versions.len())
}

/// Issue 603: the sidecar deleted on purpose, the frame and its folder
/// answering. The read is taken: the frame opens as new, the version's
/// cell goes, and the next save writes a fresh sidecar; the row, brought
/// up to date as the indexer is asked to, has no marks left.
#[test]
fn a_deleted_sidecar_opens_as_a_new_frame() {
    let Indexed {
        dir,
        a,
        db,
        app,
        state,
        worker,
        ..
    } = indexed_shoot("versions-deleted-sidecar");
    std::fs::remove_file(Sidecar::find(&a).unwrap()).unwrap();
    {
        let mut st = state.borrow_mut();
        let took = crate::rows::load_frame(&mut st, &app, 1);
        crate::versions::settle_pending(&mut st, &app, &worker);
        assert!(took, "taken");
        assert_eq!(cells(&st), [(0, None), (1, None)]);
        assert!(st.from_row[0].read && st.from_row[0].unread.is_none());
        assert!(st.sidecars[0].versions.is_empty());
        assert_eq!(*st.sidecars[0].current(), Edit::for_picture());
        assert_eq!(crate::panel::browser::frame_marks(&st, 0), (false, false));
    }
    assert_eq!(row_marks(&db, &a), (false, true, 1), "the row as it was");
    app.invoke_select(0);
    crate::rows::land_pending(&state, &app, &worker);
    assert!(app.invoke_meta_key("4".into()));
    assert!(crate::panel::saves::finish(&mut state.borrow_mut(), None));
    let on_disk = Sidecar::load_as_file(&a).unwrap().expect("a fresh sidecar");
    assert_eq!(on_disk.meta.rating, 4);
    assert!(on_disk.versions.is_empty());
    assert!(on_disk.line.last_export.is_none());
    assert_eq!(*on_disk.current(), Edit::for_picture());
    // What the indexer's thread does with the window's ask.
    greycard_library::Library::open(&db)
        .unwrap()
        .index_file(&a)
        .unwrap();
    assert_eq!(row_marks(&db, &a), (false, false, 0));
    crate::testing::remove_scratch(state, &dir);
}

/// The sidecar not found while it may only be out of reach: the frame's
/// folder gone (a share dropped), the hidden folder's place no folder (a
/// stat that fails but not as "not found"), a write of the `.gcd` on
/// its way (a sync tool's temporary), or a `.gcd` that will not read.
/// Each is refused as before, the row's marks and the version's cell
/// kept.
#[test]
fn a_sidecar_out_of_reach_is_still_refused() {
    let Indexed {
        dir,
        a,
        db,
        app,
        state,
        worker,
        ..
    } = indexed_shoot("versions-sidecar-out-of-reach");
    let root = a.parent().unwrap().to_path_buf();
    let gcd = Sidecar::find(&a).unwrap();
    let bytes = std::fs::read(&gcd).unwrap();
    let refused = |what: &str| {
        let mut st = state.borrow_mut();
        // Each a fresh read, as the next request makes.
        st.from_row[0].unread = None;
        let took = crate::rows::load_frame(&mut st, &app, 0);
        crate::versions::settle_pending(&mut st, &app, &worker);
        assert!(!took, "{what}: taken");
        assert!(st.from_row[0].unread.is_some(), "{what}");
        let r = &st.from_row[0];
        assert!(!r.read && r.exported && r.versions.len() == 1);
        assert_eq!(cells(&st).len(), 3, "{what}");
    };
    // The folder out of reach, the frame with it.
    let away = dir.join("away");
    greycard_core::testing::rename_retry(&root, &away);
    refused("folder gone");
    greycard_core::testing::rename_retry(&away, &root);
    // A write of the sidecar on its way.
    std::fs::remove_file(&gcd).unwrap();
    let temp = root.join(".a.tif.gcd.syncing");
    std::fs::write(&temp, b"").unwrap();
    refused("a write on its way");
    std::fs::remove_file(&temp).unwrap();
    // The hidden folder's place a file: its stat fails, not "not found".
    #[cfg(unix)]
    {
        let hidden = root.join(greycard_edit::SIDECAR_FOLDER);
        std::fs::write(&hidden, b"").unwrap();
        refused("a place that is no folder");
        std::fs::remove_file(&hidden).unwrap();
    }
    // On a share: the stat and the save's own check read one cached
    // view there, so a sidecar not found is not taken for deleted.
    crate::rows::ON_A_SHARE.lock().unwrap().push(root.clone());
    refused("on a share");
    crate::rows::ON_A_SHARE
        .lock()
        .unwrap()
        .retain(|d| *d != root);
    // One that will not read.
    std::fs::write(&gcd, b"{ not json").unwrap();
    refused("unreadable");
    std::fs::write(&gcd, &bytes).unwrap();
    assert_eq!(row_marks(&db, &a), (false, true, 1));
    crate::testing::remove_scratch(state, &dir);
}

/// A folder reached through a symbolic link into a share is the share's:
/// a read through the link that finds no sidecar where the row has one
/// on record is not taken for deleted; the same folder local, it is.
#[cfg(unix)]
#[test]
fn a_folder_linked_into_a_share_is_the_share_s() {
    let dir = crate::testing::scratch_dir("versions-linked-share");
    let nas = dir.join("nas");
    std::fs::create_dir_all(nas.join("shoot")).unwrap();
    greycard_library::fixture::write_frame(
        &nas.join("shoot").join("a.tif"),
        &greycard_library::fixture::R5,
        1,
    );
    let link = dir.join("photos");
    std::os::unix::fs::symlink(&nas, &link).unwrap();
    let raw = link.join("shoot").join("a.tif");
    let ask = crate::rows::Ask {
        looks: true,
        ..crate::rows::Ask::NOTHING
    };
    let read = || {
        crate::rows::from_disk_knowing(
            &raw,
            Some(greycard_edit::Placement::Beside),
            &Default::default(),
            ask.clone(),
        )
    };
    let share = dunce::canonicalize(&nas).unwrap();
    crate::rows::ON_A_SHARE.lock().unwrap().push(share.clone());
    let held = read();
    crate::rows::ON_A_SHARE
        .lock()
        .unwrap()
        .retain(|d| *d != share);
    assert_eq!(
        held.trouble,
        Some(greycard_edit_io::on_disk::Trouble::Missing)
    );
    assert!(!held.gone, "on the share, through the link");
    assert!(read().gone, "the same folder local");
    greycard_core::testing::remove_dir_retry(&dir);
}

/// The transient case: a read finds no sidecar while a write of it is
/// on its way, and is refused; the sidecar back, the next read takes
/// it, the version's edit and all, and nothing was written over it.
#[test]
fn a_sidecar_back_after_a_refused_read_is_read() {
    let Indexed {
        dir,
        a,
        id,
        app,
        state,
        worker,
        ..
    } = indexed_shoot("versions-sidecar-back");
    let gcd = Sidecar::find(&a).unwrap();
    let before = std::fs::read(&gcd).unwrap();
    let temp = gcd.with_file_name(".~a.tif.gcd.4242-0.tmp");
    greycard_core::testing::rename_retry(&gcd, &temp);
    let took = crate::rows::load_frame(&mut state.borrow_mut(), &app, 1);
    assert!(!took, "refused while the write is on its way");
    greycard_core::testing::rename_retry(&temp, &gcd);
    {
        let mut st = state.borrow_mut();
        crate::versions::settle_pending(&mut st, &app, &worker);
        assert_eq!(cells(&st).len(), 3);
        assert!(crate::rows::reread_file(&mut st, &app, 0), "read");
        crate::versions::settle_pending(&mut st, &app, &worker);
        assert_eq!(cells(&st), [(0, None), (0, Some(id.clone())), (1, None)]);
        let version = st.sidecars[0].version(&id).unwrap();
        assert_eq!(version.line.current().light.exposure, 0.6);
    }
    assert_eq!(std::fs::read(&gcd).unwrap(), before, "nothing written");
    crate::testing::remove_scratch(state, &dir);
}

/// A sidecar that comes back after its frame opened as new (another
/// writer put it back), before its edit was touched: a key's save takes
/// it whole with the key's rating joined (`Sidecar::checked_against`,
/// rule 3), the window holds it again, and no default is written over it.
#[test]
fn a_sidecar_back_after_its_frame_opened_as_new_is_not_written_over() {
    let Indexed {
        dir,
        a,
        id,
        app,
        state,
        worker,
        ..
    } = indexed_shoot("versions-sidecar-back-after-new");
    let gcd = Sidecar::find(&a).unwrap();
    let aside = dir.join("aside.gcd");
    greycard_core::testing::rename_retry(&gcd, &aside);
    assert!(crate::rows::load_frame(&mut state.borrow_mut(), &app, 0));
    // Its rating set an hour before the key: field times are seconds,
    // and a tie within one is broken by the revisions, either way.
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&aside).unwrap()).unwrap();
    let at = v["meta_at"]["rating"]
        .as_str()
        .expect("a rating time")
        .to_string();
    let (secs, rest) = at.split_once(' ').unwrap_or((at.as_str(), ""));
    let earlier = format!("{} {rest}", secs.parse::<u64>().unwrap() - 3600);
    v["meta_at"]["rating"] = earlier.trim_end().into();
    std::fs::write(&aside, serde_json::to_vec(&v).unwrap()).unwrap();
    greycard_core::testing::rename_retry(&aside, &gcd);
    crate::versions::settle_pending(&mut state.borrow_mut(), &app, &worker);
    app.invoke_select(0);
    crate::rows::land_pending(&state, &app, &worker);
    assert!(app.invoke_meta_key("4".into()));
    assert!(crate::panel::saves::finish(&mut state.borrow_mut(), None));
    let on_disk = Sidecar::load_as_file(&a).unwrap().unwrap();
    assert_eq!(on_disk.meta.rating, 4, "the key's rating joined");
    assert_eq!(
        on_disk.version(&id).unwrap().line.current().light.exposure,
        0.6,
        "the version kept"
    );
    assert!(on_disk.line.last_export.is_some(), "the export kept");
    assert!(
        state.borrow().sidecars[0].version(&id).is_some(),
        "held again"
    );
    crate::testing::remove_scratch(state, &dir);
}

/// A sidecar that comes back after its frame opened as new, and an
/// edit made there before the next save: the save keeps the returned
/// file beside the frame as `.other`, its version and export with it,
/// and writes the edit made here as the frame's sidecar.
#[test]
fn a_sidecar_back_after_an_edit_on_its_new_frame_is_kept_beside() {
    let Indexed {
        dir,
        a,
        id,
        app,
        state,
        worker,
        ..
    } = indexed_shoot("versions-sidecar-back-after-edit");
    let gcd = Sidecar::find(&a).unwrap();
    let before = std::fs::read(&gcd).unwrap();
    let aside = dir.join("aside.gcd");
    greycard_core::testing::rename_retry(&gcd, &aside);
    assert!(crate::rows::load_frame(&mut state.borrow_mut(), &app, 0));
    crate::versions::settle_pending(&mut state.borrow_mut(), &app, &worker);
    app.invoke_select(0);
    crate::rows::land_pending(&state, &app, &worker);
    greycard_core::testing::rename_retry(&aside, &gcd);
    app.set_exposure(0.9);
    save(&app, &state);
    assert!(crate::panel::saves::finish(&mut state.borrow_mut(), None));
    assert_eq!(
        app.get_status(),
        "a.tif was edited elsewhere; other copy kept as a.tif.gcd.other"
    );
    let on_disk = Sidecar::load_as_file(&a).unwrap().unwrap();
    assert_eq!(on_disk.current().light.exposure, 0.9, "the edit here");
    assert!(on_disk.versions.is_empty());
    let other = gcd.with_file_name("a.tif.gcd.other");
    assert_eq!(std::fs::read(&other).unwrap(), before, "kept whole");
    let kept = Sidecar::read_as_file(&other).unwrap();
    assert_eq!(
        kept.version(&id).unwrap().line.current().light.exposure,
        0.6
    );
    assert!(kept.line.last_export.is_some());
    crate::testing::remove_scratch(state, &dir);
}

/// A version's cell asks for its picture by its own frame, the
/// file's path and its id: the worker holds it as edited by its own
/// line, the file's own cell as the file's, and a save on the
/// version's cell is said for its frame.
#[test]
fn a_version_s_picture_is_asked_by_its_own_frame() {
    let app = window(1);
    let (dir, files) = disk_folder("versions-picture", 1);
    let (state, worker) = state_for(&app, files);
    state.borrow_mut().window.write_sidecars = true;
    let id = version_of(&state, &app, &worker, 0, "Warm");
    let frame_of = |st: &State, c: usize| match crate::rows::thumb_job(st, c) {
        crate::worker::Job::Thumbnail { index, frame } => (index, frame),
        _ => panic!("a thumbnail job"),
    };
    {
        let st = state.borrow();
        let (index, frame) = frame_of(&st, 1);
        assert_eq!(index, 1);
        assert_eq!(frame.version(), Some(id.as_str()));
        assert_eq!(frame.path, st.files[0]);
        assert_eq!(frame_of(&st, 0).1, Key::file(&st.files[0]));
        assert!(!worker.edited().holds(&frame));
    }
    // The version's line edited and the file written while the
    // file's own cell is on screen (a paste onto the version, say):
    // the version's frame is held as edited by its own line, the
    // file's own not.
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        let mut warm = Edit::default();
        warm.light.exposure = 0.5;
        st.line_mut(1).unwrap().record(warm);
        crate::sidecars::write_file(&mut st, 0);
    }
    let st = state.borrow();
    let frame = frame_of(&st, 1).1;
    assert!(
        worker.edited().holds(&frame),
        "the version's frame is held as edited by its save"
    );
    assert!(
        !worker.edited().holds(&Key::file(&st.files[0])),
        "the file's own is not"
    );
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// An export of a version landing is recorded on the version's line
/// and marks its cell alone; the file's own cell stays unmarked.
#[test]
fn an_export_of_a_version_marks_its_cell_alone() {
    let app = window(1);
    let (state, worker) = state_for(&app, folder(1));
    let id = version_of(&state, &app, &worker, 0, "Warm");
    let (source, edit) = {
        let st = state.borrow();
        (st.files[0].clone(), st.line(1).unwrap().current().clone())
    };
    let set = std::sync::Arc::new(crate::queue::Set::new(
        1,
        None,
        crate::export::Settings::default(),
        crate::export::OnExists::Increment,
    ));
    crate::panel::deliver::deliver(
        &app,
        crate::worker::Outcome::SetFrameDone {
            set,
            index: 0,
            source,
            edit,
            version: Some(id.clone()),
            done: crate::queue::Done::Exported {
                path: PathBuf::from("/out/IMG_0000-Warm.jpg"),
                seconds: 1.0,
                note: None,
                left_out: Vec::new(),
                proof: Default::default(),
            },
        },
    );
    let st = state.borrow();
    let line = &st.sidecars[0].version(&id).unwrap().line;
    assert_eq!(
        line.last_export.as_ref().map(|e| e.file.as_str()),
        Some("/out/IMG_0000-Warm.jpg")
    );
    assert!(st.sidecars[0].last_export.is_none());
    let thumbs = app.get_thumbs();
    assert!(!thumbs.row_data(0).unwrap().exported);
    assert!(thumbs.row_data(1).unwrap().exported);
}

/// A culling key on a version's cell is the file's: the meta is
/// shared, so the file's own cell and every version's wear it, and
/// a key over the file and its version chosen together writes the
/// file once, one revision.
#[test]
fn a_culling_key_on_a_version_marks_the_file_and_writes_it_once() {
    let app = window(2);
    let (dir, files) = disk_folder("versions-key", 2);
    let (state, worker) = state_for(&app, files.clone());
    state.borrow_mut().window.write_sidecars = true;
    version_of(&state, &app, &worker, 0, "Warm");
    crate::sidecars::write_file(&mut state.borrow_mut(), 0);
    app.invoke_select(1);
    assert!(app.invoke_meta_key("3".into()));
    assert!(app.invoke_meta_key("p".into()));
    {
        let st = state.borrow();
        assert_eq!(st.sidecars[0].meta.rating, 3);
        assert_eq!(st.sidecars[0].meta.flag, greycard_edit::meta::Flag::Pick);
        assert_eq!(st.sidecars[1].meta.rating, 0, "the other file is its own");
        let thumbs = app.get_thumbs();
        assert_eq!(thumbs.row_data(0).unwrap().rating, 3);
        assert_eq!(thumbs.row_data(1).unwrap().rating, 3);
        assert_eq!(thumbs.row_data(2).unwrap().rating, 0);
    }
    // The file and its version chosen together: one write.
    let saved = state.borrow().sidecars[0].saved;
    state.borrow_mut().views.picked = vec![0, 1];
    assert!(app.invoke_meta_key("5".into()));
    let st = state.borrow();
    assert_eq!(st.sidecars[0].meta.rating, 5);
    assert_eq!(st.sidecars[0].saved, saved + 1, "written once");
    let disk = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
    assert_eq!(disk.meta.rating, 5);
    assert_eq!(disk.saved, saved + 1);
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// Settings copied from a file's own frame paste onto its version,
/// which is a frame of its own; and a paste over a file and its two
/// versions together lays a step on each line and writes the file
/// once.
#[test]
fn a_paste_reaches_a_version_and_its_file_and_writes_once() {
    let app = window(2);
    let (dir, files) = disk_folder("versions-paste", 2);
    let (state, worker) = state_for(&app, files.clone());
    state.borrow_mut().window.write_sidecars = true;
    let warm = version_of(&state, &app, &worker, 0, "Warm");
    let cool = version_of(&state, &app, &worker, 0, "Cool");
    app.invoke_select(0);
    app.set_exposure(-0.6);
    app.invoke_copy_asked();
    app.invoke_select(1);
    app.invoke_paste_asked();
    assert_eq!(
        crate::panel::unmarked(app.get_sync_text()),
        "Onto IMG_0000 (Warm)."
    );
    app.invoke_sync_applied();
    assert_eq!(app.get_exposure(), -0.6);
    assert_eq!(app.get_history_version(), "Warm");
    {
        let st = state.borrow();
        let line = &st.sidecars[0].version(&warm).unwrap().line;
        assert_eq!(line.current().light.exposure, -0.6);
        assert_eq!(line.current_label(), Some("Paste from IMG_0000.CR3"));
        assert_eq!(
            st.sidecars[0]
                .version(&cool)
                .unwrap()
                .line
                .current()
                .light
                .exposure,
            0.0,
            "Cool not chosen"
        );
    }
    // Copied from the other file, pasted onto the file's own and its
    // two versions together: three steps, one write.
    app.invoke_select(3);
    app.set_exposure(0.4);
    app.invoke_copy_asked();
    app.invoke_select(0);
    let saved = state.borrow().sidecars[0].saved;
    state.borrow_mut().views.picked = vec![0, 1, 2];
    app.invoke_paste_asked();
    assert_eq!(app.get_sync_text(), "Onto 3 frames.");
    app.invoke_sync_applied();
    let st = state.borrow();
    let exposures: Vec<f32> = st.sidecars[0]
        .lines()
        .map(|l| l.current().light.exposure)
        .collect();
    assert_eq!(exposures, [0.4, 0.4, 0.4]);
    assert_eq!(
        st.sidecars[0].current_label(),
        Some("Paste from IMG_0001.CR3")
    );
    assert_eq!(st.sidecars[0].saved, saved + 1, "one write for the three");
    let disk = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
    assert_eq!(disk.saved, saved + 1);
    assert_eq!(
        disk.version(&cool).unwrap().line.current().light.exposure,
        0.4
    );
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// A read that lands with other versions than the row listed (one
/// deleted on another machine) moves the list once the caller is
/// done with its numbers: the cell goes, the file's own opens in
/// its place, and nothing is written back.
#[test]
fn a_read_without_the_version_takes_its_cell_and_writes_nothing() {
    let app = window(1);
    let (dir, files) = disk_folder("versions-read", 1);
    let (state, worker) = state_for(&app, files.clone());
    state.borrow_mut().window.write_sidecars = true;
    let id = version_of(&state, &app, &worker, 0, "Warm");
    crate::sidecars::write_file(&mut state.borrow_mut(), 0);
    let saved = state.borrow().sidecars[0].saved;
    app.invoke_select(1);
    // The other machine's copy, without Warm, landing as a read of
    // the file does.
    let mut theirs = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
    theirs.delete_version(&id).unwrap();
    theirs.meta.rating = 5;
    {
        let mut st = state.borrow_mut();
        st.from_row[0].read = false;
        assert!(crate::rows::land_read(&mut st, &app, 0, theirs));
        assert_eq!(cells(&st).len(), 2, "the cells wait for the next turn");
        assert!(st.line(1).is_none(), "the version's cell has no line now");
        assert_eq!(crate::versions::settle_pending(&mut st, &app, &worker), 1);
        assert_eq!(cells(&st), [(0, None)]);
        assert_eq!(st.current, Some(0), "the file's own cell in its place");
        assert_eq!(st.sidecars[0].meta.rating, 5);
        assert_eq!(st.sidecars[0].saved, saved, "nothing written");
    }
    assert_eq!(rows(&app).len(), 1);
    let disk = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
    assert_eq!(disk.saved, saved);
    assert!(disk.version(&id).is_some(), "the disk as it was");
    crate::testing::remove_scratch(state, &dir);
}

/// The row from the index lists a version the cells lack, or lacks
/// one they have: the stand-in takes the row's list and the cells
/// follow at the next turn.
#[test]
fn a_row_with_other_versions_moves_the_cells() {
    let app = window(2);
    let (state, worker) = state_for(&app, folder(2));
    {
        let mut st = state.borrow_mut();
        st.from_row[0].read = false;
    }
    let row = greycard_library::RowMeta {
        id: 1,
        hash: "ab".repeat(32),
        mtime: 1,
        meta: Default::default(),
        edited: false,
        turns: 0,
        exported: false,
        iso: None,
        sidecar_hash: None,
        develop_key: None,
        versions: vec![greycard_library::VersionRow {
            id: "0123456789abcdef".into(),
            name: "Warm".into(),
            made: 7,
            edited: true,
            exported: false,
            develop_key: Some(9),
            marks: Default::default(),
        }],
        taken: None,
        edited_at: None,
        focus: None,
        camera_frame: None,
        start: None,
        camera_stars: None,
        camera_words: None,
        gps: None,
        gcd: false,
        marks: Default::default(),
        owed: false,
    };
    let mut st = state.borrow_mut();
    assert!(crate::rows::apply_row(&mut st, 0, &row));
    assert_eq!(st.sidecars[0].versions.len(), 1, "the stand-in lists it");
    assert_eq!(crate::versions::settle_pending(&mut st, &app, &worker), 1);
    assert_eq!(
        cells(&st),
        [(0, None), (0, Some("0123456789abcdef".into())), (1, None)]
    );
    assert_eq!(
        crate::panel::browser::frame_marks(&st, 1),
        (true, false),
        "the version's own marks from the row"
    );
    assert_eq!(crate::panel::browser::frame_marks(&st, 0), (false, false));
    assert_eq!(st.version_name(1).as_deref(), Some("Warm"));
}

/// A version whose line a read has found gone (the sidecar rewritten
/// outside, or the version deleted from another cell), before the
/// cells have followed: a paste, a sync and a preset onto its cell
/// each say the frame is gone and lay nothing on it, and nothing is
/// claimed of it or written.
#[test]
fn a_paste_a_sync_and_a_preset_onto_a_vanished_version_say_so() {
    let app = window(2);
    let (dir, files) = disk_folder("versions-vanished", 2);
    let (state, worker) = state_for(&app, files.clone());
    state.borrow_mut().window.write_sidecars = true;
    let id = version_of(&state, &app, &worker, 0, "Warm");
    crate::sidecars::write_file(&mut state.borrow_mut(), 0);
    // The version taken out of the sidecar behind the cells' back.
    state.borrow_mut().sidecars[0].delete_version(&id).unwrap();
    let saved = state.borrow().sidecars[0].saved;
    assert!(state.borrow().line(1).is_none());
    // Copied from the other file, pasted onto the vanished cell.
    app.invoke_select(2);
    app.set_exposure(-0.6);
    app.invoke_copy_asked();
    app.invoke_select(0);
    state.borrow_mut().views.picked = vec![0, 1];
    app.invoke_paste_asked();
    app.invoke_sync_applied();
    let status = app.get_status().to_string();
    // The version went before the paste was pressed, so its name is
    // not to be had: the frame is said by its id.
    assert!(
        status.contains("IMG_0000 (") && status.contains(" moved or is gone"),
        "{status}"
    );
    assert!(status.contains("paste was not applied"), "{status}");
    {
        let st = state.borrow();
        assert_eq!(
            st.sidecars[0].current().light.exposure,
            -0.6,
            "the file's own took it"
        );
        assert!(st.sidecars[0].versions.is_empty());
    }
    // A sync from the file's own onto the vanished cell.
    state.borrow_mut().views.picked = vec![0, 1];
    app.invoke_sync_open_asked();
    app.invoke_sync_applied();
    let status = app.get_status().to_string();
    assert!(status.contains("moved or is gone"), "{status}");
    assert!(status.contains("sync was not applied"), "{status}");
    // A preset over the two.
    let mut edit = Edit::default();
    edit.light.exposure = 1.5;
    let preset =
        greycard_edit::Preset::from_edit("Bright", &edit, &[greycard_edit::Section::Light]);
    state.borrow_mut().views.picked = vec![0, 1];
    crate::panel::sync::preset_pressed(&state, &app, &worker, preset);
    let status = app.get_status().to_string();
    assert!(status.contains("moved or is gone"), "{status}");
    assert!(status.contains("preset was not applied"), "{status}");
    let st = state.borrow();
    assert_eq!(st.sidecars[0].current().light.exposure, 1.5);
    // The paste and the preset wrote the file's own line (the sync had
    // nothing left to lay), and nothing was written for the version.
    assert_eq!(st.sidecars[0].saved, saved + 2);
    assert!(
        Sidecar::load_as_file(&files[0])
            .unwrap()
            .unwrap()
            .versions
            .is_empty()
    );
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// A middle click on a version syncs its line onto the file's own,
/// open and in the set, as onto another file: one step on the
/// file's own line, the version's left as it was, and an undo takes
/// the step back.
#[test]
fn a_middle_click_on_a_version_syncs_it_onto_the_files_own() {
    let app = window(2);
    let (state, worker) = state_for(&app, folder(2));
    let warm = version_of(&state, &app, &worker, 0, "Warm");
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        let mut e = st.line(1).unwrap().current().clone();
        e.light.exposure = 1.2;
        assert!(st.line_mut(1).unwrap().record(e));
        st.views.picked = vec![0, 1];
    }
    let warm_steps = state.borrow().line(1).unwrap().history.len();
    app.invoke_frame_sync_asked(1);
    crate::rows::land_pending(&state, &app, &worker);
    assert_eq!(app.get_exposure(), 1.2, "the open frame's panel");
    {
        let st = state.borrow();
        assert_eq!(st.current, Some(0));
        assert_eq!(st.sidecars[0].current().light.exposure, 1.2);
        assert_eq!(
            st.sidecars[0].current_label(),
            Some("Sync from IMG_0000 (Warm)")
        );
        let line = st.sidecars[0].line(Some(warm.as_str())).unwrap();
        assert_eq!(line.history.len(), warm_steps, "the version took nothing");
    }
    app.invoke_undo();
    assert_eq!(app.get_exposure(), 0.0);
    assert_eq!(state.borrow().sidecars[0].current().light.exposure, 0.0);
}

/// The ISO's seed is a line's: a version with a strength of its own
/// keeps it when the file's seed lands on the open cell, a new
/// version from an unseeded original waits on its own line and takes
/// the seed there when it is the one open, and the file's own line
/// is left as it was.
#[test]
fn the_seed_lands_on_the_open_line_alone() {
    let app = window(1);
    let (state, worker) = state_for(&app, folder(1));
    let warm = version_of(&state, &app, &worker, 0, "Warm");
    let cool = version_of(&state, &app, &worker, 0, "Cool");
    {
        let mut st = state.borrow_mut();
        let mut own = Edit::default();
        own.noise.learned_strength = 0.77;
        st.sidecars[0].line_mut(Some(&warm)).unwrap().record(own);
        assert!(crate::rows::wants_seed(&st, 0), "the original waits");
        assert!(
            !crate::rows::wants_seed(&st, 1),
            "Warm has its own strength"
        );
        assert!(
            crate::rows::wants_seed(&st, 2),
            "Cool, from the unseeded original, waits"
        );
        // The seed lands with the file's own cell open.
        st.current = Some(0);
        assert!(crate::rows::seed_landed(&mut st, 0, 0.3));
        assert_eq!(st.sidecars[0].current().noise.learned_strength, 0.3);
        let strength = |st: &State, v: &str| {
            st.sidecars[0]
                .version(v)
                .unwrap()
                .line
                .current()
                .noise
                .learned_strength
        };
        assert_eq!(strength(&st, &warm), 0.77, "kept its own");
        assert_eq!(
            strength(&st, &cool),
            Edit::default().noise.learned_strength,
            "still waits"
        );
        assert!(!crate::rows::wants_seed(&st, 0));
        assert!(crate::rows::wants_seed(&st, 2));
        // Cool open: its own line takes it.
        assert!(crate::rows::seed_landed(&mut st, 2, 0.5));
        assert_eq!(strength(&st, &cool), 0.5);
        assert_eq!(
            st.sidecars[0].current().noise.learned_strength,
            0.3,
            "the file's own as it was"
        );
        // Warm, with a strength of its own, takes none.
        assert!(!crate::rows::seed_landed(&mut st, 1, 0.9));
        assert_eq!(strength(&st, &warm), 0.77);
    }
    // What the open job asks of the worker is the line's own wait.
    let st = state.borrow();
    assert!(!crate::rows::wants_seed(&st, 0) && !crate::rows::wants_seed(&st, 1));
}

/// The meta and the turn are the file's: a culling key or a turn on
/// a version cell whose line a read has just found gone still rates
/// and turns the file, where a paste onto it would say the frame is
/// gone.
#[test]
fn a_culling_key_on_a_vanished_version_cell_rates_the_file() {
    let app = window(2);
    let (dir, files) = disk_folder("versions-vanished-key", 2);
    let (state, worker) = state_for(&app, files.clone());
    state.borrow_mut().window.write_sidecars = true;
    let id = version_of(&state, &app, &worker, 0, "Warm");
    crate::sidecars::write_file(&mut state.borrow_mut(), 0);
    state.borrow_mut().sidecars[0].delete_version(&id).unwrap();
    {
        let mut st = state.borrow_mut();
        st.current = Some(1);
        st.views.picked = vec![1];
    }
    assert!(app.invoke_meta_key("4".into()));
    {
        let st = state.borrow();
        assert_eq!(st.sidecars[0].meta.rating, 4, "the file's rating");
        assert!(!app.get_status().contains("gone"), "{}", app.get_status());
    }
    // The panel's edit, and the develop's generation, before a turn
    // from the vanished cell: neither moves, since there is no line
    // to show or develop.
    let (panel, generation) = {
        let mut st = state.borrow_mut();
        st.develop.edit.light.exposure = 0.25;
        (st.develop.edit.clone(), st.develop.generation)
    };
    app.invoke_frame_turned(1);
    {
        let st = state.borrow();
        assert_eq!(st.sidecars[0].turn, 1, "the file's turn");
        assert_eq!(st.develop.edit, panel, "the panel's edit as it was");
        assert_eq!(st.develop.generation, generation, "no develop asked");
    }
    let disk = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
    assert_eq!((disk.meta.rating, disk.turn), (4, 1));
    assert!(disk.versions.is_empty(), "nothing of the version written");
    crate::testing::remove_scratch(state, &dir);
}

/// The cells the compare view shows now, in its order.
fn compared(st: &State) -> Vec<usize> {
    let cull = st.culling.cull.as_ref().expect("culling");
    cull.rows(&st.views.shown)
        .into_iter()
        .map(|r| st.views.shown[r])
        .collect()
}

/// Compare versions is offered on a file with versions and on each
/// of its versions' cells, and on no file without one.
#[test]
fn compare_versions_is_offered_on_a_file_with_versions_and_its_versions() {
    let app = window(3);
    let (state, worker) = state_for(&app, folder(3));
    version_of(&state, &app, &worker, 1, "Warm");
    // Cells: 0, 1, 1 Warm, 2.
    for (row, offered) in [(0, false), (1, true), (2, true), (3, false)] {
        app.invoke_frame_menu_asked(row);
        assert_eq!(app.get_menu_compare(), offered, "row {row}");
    }
    // The versions gone, the file is one without.
    let id = state.borrow().version_of(2).unwrap().to_string();
    {
        let mut st = state.borrow_mut();
        st.sidecars[1].delete_version(&id).unwrap();
        crate::versions::settle(&mut st, &app, &worker);
    }
    app.invoke_frame_menu_asked(1);
    assert!(!app.get_menu_compare());
}

/// Leaving Compare versions for Develop and going back shows Compare
/// versions again, on the same file, whatever frame was opened in
/// between.
#[test]
fn back_to_compare_versions_compares_them_again() {
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    version_of(&state, &app, &worker, 1, "Warm");
    // Cells: 0, 1, 1 Warm, 2, 3.
    crate::panel::visited::placed(&mut state.borrow_mut(), "/photos");
    crate::testing::settle(&app);
    app.invoke_select(0);
    app.invoke_frame_menu_asked(1);
    app.invoke_version_compare_asked();
    crate::testing::settle(&app);
    assert_eq!(app.get_screen(), "library/compare");
    assert_eq!(compared(&state.borrow()), [1, 2]);
    app.invoke_workspace_asked("develop".into());
    crate::testing::settle(&app);
    app.invoke_select(3);
    crate::testing::settle(&app);
    assert_eq!(app.get_screen(), "develop/");
    app.invoke_visit(true);
    crate::testing::settle(&app);
    assert_eq!(app.get_screen(), "library/compare");
    {
        let st = state.borrow();
        assert_eq!(compared(&st), [1, 2], "the file and its version");
        assert!(st.culling.cull.as_ref().unwrap().versions_of.is_some());
    }
    app.invoke_visit(false);
    crate::testing::settle(&app);
    assert_eq!(app.get_screen(), "develop/");
}

/// Comparing a file's versions in folder A, opening folder B while still in
/// Compare, and going back restores Compare versions in A even though the
/// window's screen remained `library/compare`.
#[test]
fn back_to_compare_versions_across_folders_restores_versions() {
    let dir = crate::testing::Scratch::new("visited-compare-versions-folders");
    let root = dunce::canonicalize(&dir).unwrap();
    let a = root.join("a");
    let b = root.join("b");
    let shoot = |folder: &std::path::Path, n: usize| -> Vec<PathBuf> {
        std::fs::create_dir_all(folder).unwrap();
        (0..n)
            .map(|i| {
                let f = folder.join(format!("{i}.tif"));
                std::fs::write(&f, b"").unwrap();
                f
            })
            .collect()
    };
    let files_a = shoot(&a, 3);
    shoot(&b, 2);
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    state.borrow_mut().launch.setup_ran = true;
    state.borrow_mut().window.write_sidecars = true;
    crate::panel::browser::open_folder(&state, &app, &worker, &a);
    crate::roots::land_sent(&state, &app, &worker);
    crate::testing::settle(&app);
    version_of(&state, &app, &worker, 1, "Warm");
    state.borrow_mut().sidecars[1].save(&files_a[1]).unwrap();
    app.invoke_select(0);
    app.invoke_frame_menu_asked(1);
    app.invoke_version_compare_asked();
    crate::testing::settle(&app);
    assert_eq!(app.get_screen(), "library/compare");
    assert_eq!(
        state.borrow().culling.cull.as_ref().unwrap().versions_of,
        Some(files_a[1].clone())
    );
    // Open folder B while staying in Compare.
    crate::panel::browser::open_folder(&state, &app, &worker, &b);
    crate::roots::land_sent(&state, &app, &worker);
    crate::testing::settle(&app);
    assert_eq!(app.get_screen(), "library/compare");
    assert!(
        state
            .borrow()
            .culling
            .cull
            .as_ref()
            .unwrap()
            .versions_of
            .is_none()
    );
    // Back to A must restore versions comparison even though screen stayed library/compare.
    app.invoke_visit(true);
    crate::roots::land_sent(&state, &app, &worker);
    crate::testing::settle(&app);
    assert_eq!(app.get_screen(), "library/compare");
    assert_eq!(
        state.borrow().culling.cull.as_ref().unwrap().versions_of,
        Some(files_a[1].clone())
    );
    crate::testing::remove_scratch(state, &dir);
}

/// Compare versions shows the file and its versions and no other
/// frame: from a file with one version, two up on the two, the file
/// in focus; from a version of a file with two, the last file of the
/// folder, three up on the three (the 2×2 with its fourth tile
/// empty), anchored on the file with no slide at the list's end, the
/// version in focus; V goes on from three to four, as from two. A
/// file with four versions compares its first three, four up, and the
/// status line says one was left out.
#[test]
fn compare_versions_sets_the_file_and_its_versions_side_by_side() {
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    version_of(&state, &app, &worker, 1, "Warm");
    version_of(&state, &app, &worker, 3, "Warm");
    version_of(&state, &app, &worker, 3, "Cool");
    // Cells: 0, 1, 1 Warm, 2, 3, 3 Warm, 3 Cool.
    app.invoke_select(0);
    app.invoke_frame_menu_asked(1);
    app.invoke_version_compare_asked();
    {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().expect("culling entered");
        assert_eq!(cull.compare, 2);
        assert_eq!(cull.anchor, 1, "anchored on the file");
        assert_eq!(compared(&st), [1, 2]);
        assert_eq!(st.current, Some(1), "the file in focus");
        assert_eq!(cull.note, None);
    }
    assert_eq!(app.get_compare(), 2);
    assert!(app.get_culling());
    // From a version, culling already on.
    app.invoke_frame_menu_asked(5);
    app.invoke_version_compare_asked();
    {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().unwrap();
        assert_eq!(cull.compare, 3);
        assert_eq!(cull.anchor, 4, "on the file's own cell, no slide");
        assert_eq!(compared(&st), [4, 5, 6], "the three and no other");
        assert_eq!(crate::zoom::tile_grid(3), (2, 2), "the fourth empty");
        assert_eq!(st.current, Some(5), "the version right-clicked in focus");
        assert_eq!(crate::panel::browser::chosen_frames(&st), [5]);
    }
    assert_eq!(app.get_compare(), 3);
    assert_eq!(app.get_compare(), 3);
    // V from three is four, the next step of its cycle.
    crate::testing::press(&app, "v");
    {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().unwrap();
        assert_eq!(cull.compare, 4);
        assert_eq!(cull.versions_of, None, "the view is V's now");
    }
    assert_eq!(app.get_compare(), 4);
    // A file with four versions: the first three, and one left out.
    for name in ["A", "B", "C", "D"] {
        version_of(&state, &app, &worker, 0, name);
    }
    // Cells: 0, 0 A, 0 B, 0 C, 0 D, 1, ...
    app.invoke_frame_menu_asked(4);
    app.invoke_version_compare_asked();
    let st = state.borrow();
    let cull = st.culling.cull.as_ref().unwrap();
    assert_eq!(cull.compare, 4);
    assert_eq!(compared(&st), [0, 1, 2, 3]);
    assert_eq!(
        st.current,
        Some(0),
        "D is out of the set: the file in focus"
    );
    assert_eq!(
        cull.note.as_deref(),
        Some("1 more version of IMG_0000.CR3 left out")
    );
    assert!(
        app.get_status()
            .contains("1 more version of IMG_0000.CR3 left out"),
        "{}",
        app.get_status()
    );
}

/// A version tile shows the version name at the top, and the status line
/// shows only the view note.
#[test]
fn a_version_s_tile_names_the_version_and_the_file_s_does_not() {
    use crate::panel::cull::{Cull, cull_status, tile_name};
    let mut cull = Cull::new("".into(), 2048);
    cull.compare = 2;
    assert_eq!(cull_status(&cull, 1), "", "nothing at rest");
    cull.note = Some("1 more version of IMG_0001.CR3 left out".into());
    assert_eq!(
        cull_status(&cull, 1),
        "1 more version of IMG_0001.CR3 left out"
    );
    let path = Path::new("/nowhere/IMG_0001.CR3");
    let id: Arc<str> = Arc::from("0123456789abcdef");
    assert_eq!(tile_name(path, None, None), "IMG_0001.CR3");
    assert_eq!(tile_name(path, Some(&id), Some("Warm")), "IMG_0001 (Warm)");
    // A version with no name says its id, as every other label does.
    assert_eq!(
        tile_name(path, Some(&id), Some("")),
        "IMG_0001 (0123456789abcdef)"
    );
    // The state's own lookup of the name a tile carries.
    let app = window(2);
    let (state, worker) = state_for(&app, folder(2));
    version_of(&state, &app, &worker, 0, "Warm");
    let st = state.borrow();
    assert_eq!(
        crate::panel::cull::version_name_of(&st.sidecars, &st.cells, 1).as_deref(),
        Some("Warm")
    );
    assert_eq!(
        crate::panel::cull::version_name_of(&st.sidecars, &st.cells, 0),
        None
    );
}

/// Delete under compare on a version's tile is the version's delete,
/// by its sheet; after it the file's own cell is in focus, culling
/// stays, and the set closes up on the file's cells as they are now:
/// three up becomes two, never taking in the next frame; with the
/// last version gone it is one up on the file.
#[test]
fn delete_under_compare_takes_the_version_and_the_set_closes_up() {
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    let warm = version_of(&state, &app, &worker, 1, "Warm");
    let cool = version_of(&state, &app, &worker, 1, "Cool");
    // Cells: 0, 1, 1 Warm, 1 Cool, 2, 3.
    app.invoke_select(0);
    app.invoke_frame_menu_asked(2);
    app.invoke_version_compare_asked();
    assert_eq!(compared(&state.borrow()), [1, 2, 3]);
    assert_eq!(state.borrow().current, Some(2));
    app.invoke_delete_asked("selection".into());
    assert!(app.get_delete_open());
    assert_eq!(
        crate::panel::unmarked(app.get_delete_title()),
        "Delete the version Warm of IMG_0001.CR3?"
    );
    app.invoke_delete_answered(1);
    let st = state.borrow();
    assert!(st.sidecars[1].version(&warm).is_none(), "Warm went");
    assert!(st.sidecars[1].version(&cool).is_some(), "Cool stays");
    assert_eq!(
        cells(&st),
        [
            (0, None),
            (1, None),
            (1, Some(cool.clone())),
            (2, None),
            (3, None)
        ]
    );
    assert!(st.culling.cull.is_some(), "still culling");
    assert_eq!(st.current, Some(1), "the file's own frame in focus");
    assert_eq!(st.culling.cull.as_ref().unwrap().anchor, 1);
    assert_eq!(st.culling.cull.as_ref().unwrap().compare, 2);
    assert_eq!(compared(&st), [1, 2], "the set closed up, no stranger");
    assert_eq!(app.get_compare(), 2);
    assert_eq!(
        crate::testing::toast(&app),
        "deleted the version Warm of IMG_0001.CR3"
    );
    drop(st);
    // The last version deleted from the menu: one up on the file.
    app.invoke_frame_menu_asked(2);
    app.invoke_version_delete_asked();
    app.invoke_delete_answered(1);
    let st = state.borrow();
    assert!(st.sidecars[1].versions.is_empty());
    let cull = st.culling.cull.as_ref().expect("still culling");
    assert_eq!(cull.compare, 1);
    assert_eq!(cull.versions_of, None);
    assert_eq!(st.current, Some(1));
    assert_eq!(compared(&st), [1]);
}

/// The develop view's camera picture standing in for a version
/// cell is asked for that version's frame, so its delivery is kept
/// by the key check and does not hold a culling thread for nothing.
#[test]
fn a_version_s_placeholder_is_asked_for_the_version() {
    let app = window(3);
    let (state, worker) = state_for(&app, folder(3));
    let warm = version_of(&state, &app, &worker, 1, "Warm");
    app.invoke_select(0);
    app.invoke_select(2);
    let st = state.borrow();
    assert_eq!(st.current, Some(2));
    let asked = st.culling.prefetch.asked();
    let w = asked.iter().find(|w| w.file == 2).expect("cell 2 asked");
    assert_eq!(w.version.as_deref(), Some(warm.as_str()), "{asked:?}");
    assert_eq!(Some(w.frame()), st.key_of(2), "the delivery is kept");
}

/// Cull on the camera's JPEG shows the camera's picture of every
/// frame but a versions compare's tiles, which are each its own
/// edit's, since versions of a file differ only in their edits. A
/// copy of the other kind stays up until one of the right kind lands;
/// one of the other kind landing late (asked before the view changed)
/// is turned away; and a copy of the right kind is not asked for
/// again, so nothing is decoded twice into the same picture.
#[test]
fn a_versions_compare_shows_each_edit_and_the_camera_s_after_it() {
    use crate::cull::{Loaded, Preview};
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Kind {
        /// Asked for the camera's alone.
        Camera,
        /// Asked for the edit's, with none kept: the camera's.
        NoEdit,
        /// The edit's.
        Edit,
    }
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    version_of(&state, &app, &worker, 3, "Warm");
    // Cells: 0, 1, 2, 3, 3 Warm.
    let wants = |c: usize| -> Vec<crate::cull::Want> {
        let st = state.borrow();
        let asked = st.culling.prefetch.asked();
        asked
            .into_iter()
            .filter(|w| w.file == c && w.size > 0)
            .collect()
    };
    let refresh = || crate::panel::cull::cull_refresh(&mut state.borrow_mut());
    let deliver = |c: usize, kind: Kind| {
        let preview = match kind {
            Kind::Edit => Preview::edited(greycard_library::thumbs::Thumb {
                width: 4,
                height: 2,
                rgb: vec![128; 24],
            }),
            _ => Preview {
                camera_only: kind == Kind::Camera,
                ..Preview::new(8, 6, vec![0; 8 * 6 * 4], (8192, 5464), false)
            },
        };
        let frame = state.borrow().key_of(c).unwrap();
        crate::panel::cull::deliver_preview(
            &app,
            Loaded::Ok {
                file: c,
                frame,
                size: 1024,
                preview: Arc::new(preview),
            },
        );
    };
    let held = |c: usize| {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().expect("culling");
        cull.cache.get(c).map(|p| match (p.edited, p.camera_only) {
            (true, _) => Kind::Edit,
            (false, true) => Kind::Camera,
            (false, false) => Kind::NoEdit,
        })
    };
    app.invoke_select(3);
    app.invoke_cull_asked();
    assert!(!wants(3).is_empty() && wants(3).iter().all(|w| w.camera));
    deliver(3, Kind::Camera);
    assert_eq!(held(3), Some(Kind::Camera));

    // The compare: each tile asked for its edit's, the camera's of 3
    // up until that lands.
    app.invoke_frame_menu_asked(4);
    app.invoke_version_compare_asked();
    assert_eq!(compared(&state.borrow()), [3, 4]);
    assert_eq!(held(3), Some(Kind::Camera), "up until the edit's lands");
    for c in [3, 4] {
        assert!(!wants(c).is_empty() && wants(c).iter().all(|w| !w.camera));
    }
    assert!(wants(2).iter().all(|w| w.camera), "a frame beside the set");
    // 4's camera picture asked before the compare lands first: turned
    // away, and the edit's still asked.
    deliver(4, Kind::Camera);
    assert_eq!(held(4), None);
    refresh();
    assert!(!wants(4).is_empty());
    deliver(4, Kind::Edit);
    deliver(4, Kind::Camera);
    assert_eq!(held(4), Some(Kind::Edit), "the edit's stays");
    // 3 has no edit kept: the camera's, asked as the edit's.
    deliver(3, Kind::NoEdit);
    assert_eq!(held(3), Some(Kind::NoEdit));
    refresh();
    assert!(
        wants(3).is_empty() && wants(4).is_empty(),
        "nothing asked twice"
    );

    // Out of the compare by the field: 3's picture is the camera's
    // and stays, not asked again; 4's edit's stays up while the
    // camera's is asked, and an edit's landing late stays down.
    app.invoke_compare_changed(2);
    assert_eq!(
        state.borrow().culling.cull.as_ref().unwrap().versions_of,
        None
    );
    assert_eq!(held(3), Some(Kind::NoEdit));
    assert!(wants(3).is_empty(), "3 is not decoded again");
    assert_eq!(held(4), Some(Kind::Edit), "up until the camera's lands");
    assert!(!wants(4).is_empty() && wants(4).iter().all(|w| w.camera));
    deliver(4, Kind::Camera);
    assert_eq!(held(4), Some(Kind::Camera));
    deliver(4, Kind::Edit);
    assert_eq!(held(4), Some(Kind::Camera), "an edit's landing late");
}

/// Three up stands through every culling key and a click on a tile
/// of the file; the field's 3 changes nothing and New version is
/// refused. An arrow off the file leaves the compare: three up
/// becomes four, the field no longer offers 3, and the set is placed
/// about the frame as V's four up places it.
#[test]
fn three_up_stands_through_the_culling_keys_and_leaves_with_the_file() {
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    version_of(&state, &app, &worker, 3, "Warm");
    version_of(&state, &app, &worker, 3, "Cool");
    // Cells: 0, 1, 2, 3, 3 Warm, 3 Cool.
    app.invoke_select(0);
    app.invoke_frame_menu_asked(4);
    app.invoke_version_compare_asked();
    assert_eq!(compared(&state.borrow()), [3, 4, 5]);
    for key in ["1", "3", "p", "x", "u", "6", "[", "]", " ", " ", "z", "z"] {
        crate::testing::press(&app, key);
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().expect("culling");
        assert_eq!(cull.compare, 3, "key {key}");
        assert_eq!(compared(&st), [3, 4, 5], "key {key}");
    }
    app.invoke_select(3);
    assert!(
        state
            .borrow()
            .culling
            .cull
            .as_ref()
            .unwrap()
            .versions_of
            .is_some()
    );
    app.invoke_compare_changed(3);
    assert_eq!(state.borrow().culling.cull.as_ref().unwrap().compare, 3);
    app.invoke_version_new_asked(false, false);
    assert_eq!(state.borrow().cells.len(), 6, "no version made in culling");
    // The arrow off the file.
    app.invoke_select(2);
    let st = state.borrow();
    let cull = st.culling.cull.as_ref().unwrap();
    assert_eq!(cull.versions_of, None);
    assert_eq!(cull.note, None);
    assert_eq!(cull.compare, 4, "three up is Compare versions' alone");
    assert_eq!(compared(&st), [2, 3, 4, 5]);
    assert_eq!(app.get_compare(), 4);
    assert_eq!(app.get_compare(), 4);
}

/// A settle from another cause than a delete refits the compare: a
/// version of a file before the compared one (a join) moves the
/// cells by one, and one of the compared file makes it three up.
#[test]
fn a_settle_from_a_join_refits_the_compare() {
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    version_of(&state, &app, &worker, 2, "Warm");
    // Cells: 0, 1, 2, 2 Warm, 3.
    app.invoke_select(0);
    app.invoke_frame_menu_asked(3);
    app.invoke_version_compare_asked();
    assert_eq!(compared(&state.borrow()), [2, 3]);
    version_of(&state, &app, &worker, 0, "Other");
    {
        let st = state.borrow();
        assert_eq!(compared(&st), [3, 4]);
        assert_eq!(st.current, Some(4));
    }
    version_of(&state, &app, &worker, 2, "Cool");
    let st = state.borrow();
    assert_eq!(compared(&st), [3, 4, 5]);
    assert_eq!(st.culling.cull.as_ref().unwrap().compare, 3);
}

/// Another file taken out of the list under a versions compare (a
/// reject moved out, a delete) renumbers the cells outside `settle`:
/// the set follows the file's cells to their new numbers. The
/// compared file itself taken out ends the compare, three up
/// becoming four.
#[test]
fn a_drop_of_files_under_compare_keeps_the_set_on_the_file() {
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    version_of(&state, &app, &worker, 2, "Warm");
    version_of(&state, &app, &worker, 2, "Cool");
    // Cells: 0, 1, 2, 2 Warm, 2 Cool, 3.
    app.invoke_select(0);
    app.invoke_frame_menu_asked(3);
    app.invoke_version_compare_asked();
    assert_eq!(compared(&state.borrow()), [2, 3, 4]);
    // At 1:1: the renumber under it keeps the zoom, the set coming
    // back at the count it had.
    state.borrow_mut().develop.zoom = 1.0;
    crate::panel::cull::drop_files(&mut state.borrow_mut(), &app, &worker, &[0], "gone".into());
    {
        let st = state.borrow();
        // The file is file 1 now: its cells 1, 2, 3.
        assert_eq!(compared(&st), [1, 2, 3]);
        assert_eq!(st.culling.cull.as_ref().unwrap().compare, 3);
        assert_eq!(st.current, Some(2), "Warm still in focus");
        assert_eq!(st.develop.zoom, 1.0, "the zoom stands");
    }
    crate::panel::cull::drop_files(&mut state.borrow_mut(), &app, &worker, &[1], "gone".into());
    let st = state.borrow();
    let cull = st.culling.cull.as_ref().unwrap();
    assert_eq!(cull.versions_of, None);
    assert_eq!(cull.compare, 4);
    assert_eq!(app.get_compare(), 4);
}

/// Compare versions from the grid or the lightbox shows the compare:
/// the grid closes, and the lightbox is left first.
#[test]
fn compare_versions_from_the_grid_or_the_lightbox_closes_it() {
    let app = window(3);
    let (state, worker) = state_for(&app, folder(3));
    version_of(&state, &app, &worker, 1, "Warm");
    // Cells: 0, 1, 1 Warm, 2.
    app.invoke_select(0);
    app.set_grid_open(true);
    app.invoke_frame_menu_asked(1);
    app.invoke_version_compare_asked();
    assert!(!app.get_grid_open(), "the grid closed");
    assert!(app.get_culling());
    assert_eq!(compared(&state.borrow()), [1, 2]);
    app.invoke_cull_leave();
    app.invoke_lightbox_enter();
    assert!(app.get_lightbox() && app.get_grid_open());
    app.invoke_frame_menu_asked(2);
    app.invoke_version_compare_asked();
    assert!(!app.get_lightbox(), "the lightbox left");
    assert!(!app.get_grid_open());
    assert!(app.get_culling());
    assert_eq!(compared(&state.borrow()), [1, 2]);
    assert_eq!(state.borrow().current, Some(2));
}

/// In a collection a file's cells need not stand together: one that
/// lists IMG_0000 (Warm), IMG_0001, IMG_0000 compares Warm and its
/// file in two tiles, with IMG_0001 between them in the list and in
/// none of the tiles. A click between the two keeps the set; an
/// arrow onto IMG_0001 leaves the compare. Delete under it takes the
/// version, and the file alone is one up.
#[test]
fn compare_in_a_collection_takes_the_file_s_cells_where_they_stand() {
    use crate::versions::Key;
    let app = window(3);
    let files = folder(3);
    let (state, worker) = state_for(&app, files.clone());
    let warm = version_of(&state, &app, &worker, 0, "Warm");
    {
        let mut st = state.borrow_mut();
        st.views.collection_frames = Some(vec![
            Key::of(&files[0], Some(&warm)),
            Key::file(&files[1]),
            Key::of(&files[0], None),
        ]);
        crate::versions::settle(&mut st, &app, &worker);
        assert_eq!(cells(&st), [(0, Some(warm.clone())), (1, None), (0, None)]);
    }
    app.invoke_select(0);
    app.invoke_frame_menu_asked(0);
    assert!(app.get_menu_compare());
    app.invoke_version_compare_asked();
    {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().expect("culling");
        assert_eq!(cull.compare, 2);
        assert_eq!(compared(&st), [0, 2], "the file's cells and no other");
        assert_eq!(st.current, Some(0), "Warm in focus");
    }
    // A click on the file's own tile: still its compare.
    app.invoke_select(2);
    assert_eq!(compared(&state.borrow()), [0, 2]);
    assert!(state.borrow().culling.cull.as_ref().unwrap().set.is_some());
    // An arrow onto IMG_0001: the compare is left, V's two up.
    app.invoke_select(1);
    {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().unwrap();
        assert_eq!(cull.set, None);
        assert_eq!(cull.versions_of, None);
        assert_eq!(cull.compare, 2);
        assert!(compared(&st).contains(&1));
    }
    // Back to a compare, and Warm deleted under it.
    app.invoke_frame_menu_asked(0);
    app.invoke_version_compare_asked();
    assert_eq!(compared(&state.borrow()), [0, 2]);
    app.invoke_delete_asked("selection".into());
    assert_eq!(
        crate::panel::unmarked(app.get_delete_title()),
        "Delete the version Warm of IMG_0000.CR3?"
    );
    app.invoke_delete_answered(1);
    let st = state.borrow();
    assert!(st.sidecars[0].versions.is_empty());
    let cull = st.culling.cull.as_ref().expect("still culling");
    assert_eq!(cull.compare, 1);
    assert_eq!(cull.set, None);
    let own = st.cell_of(0, None).unwrap();
    assert_eq!(st.current, Some(own), "the file's own frame in focus");
}

/// Another folder opened while a versions compare stands: culling
/// goes on over the new list, the compare does not. Its cells, its
/// file and its note go, and three up becomes four.
#[test]
fn a_new_list_ends_a_versions_compare() {
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    version_of(&state, &app, &worker, 0, "Warm");
    version_of(&state, &app, &worker, 0, "Cool");
    // Cells: 0, 0 Warm, 0 Cool, 1, 2, 3.
    app.invoke_select(0);
    app.invoke_frame_menu_asked(1);
    app.invoke_version_compare_asked();
    assert_eq!(compared(&state.borrow()), [0, 1, 2]);
    let files: Vec<PathBuf> = (0..5)
        .map(|i| PathBuf::from(format!("/other/B_{i}.CR3")))
        .collect();
    let held: Vec<_> = files
        .iter()
        .map(|f| crate::rows::from_disk(f, None, &Default::default()))
        .collect();
    crate::panel::browser::open_loaded(&state, &app, &worker, files, held, true, 0);
    let st = state.borrow();
    let cull = st.culling.cull.as_ref().expect("still culling");
    assert_eq!(cull.versions_of, None);
    assert_eq!(cull.set, None);
    assert_eq!(cull.note, None);
    assert_eq!(cull.compare, 4);
    assert_eq!(app.get_compare(), 4);
}

/// Whether the frame menu opened on the current frame offers New
/// version and New version from the original, which go together, and
/// that the menu bar's rule (`can-version`) says the same.
fn offered(app: &App) -> bool {
    app.set_menu_at(app.get_selected());
    crate::testing::press(app, slint::platform::Key::Shift);
    assert!(app.get_menu_up(), "the frame menu is up");
    let on = |msgid: &str| {
        let title = crate::i18n::text(msgid);
        crate::testing::menu_entries(app)
            .into_iter()
            .find(|e| e.accessible_label().as_deref() == Some(title.as_str()))
            .unwrap_or_else(|| panic!("no {msgid}"))
            .accessible_enabled()
            .unwrap_or(true)
    };
    let new = on("New version");
    assert_eq!(on("New version from the original"), new);
    assert_eq!(app.get_can_version(), new, "the menu bar's");
    crate::testing::press(app, slint::platform::Key::Escape);
    crate::testing::settle(app);
    assert!(!app.get_menu_up());
    new
}

/// The grid after the Loupe on the camera's JPEG offers a new version,
/// and makes it of the frame's own edit: the panel, still at another
/// frame's, gives it nothing. In the Loupe and in Compare, where the
/// panel is a stand-in, none is offered and none is made.
#[test]
fn a_version_is_made_in_the_grid_after_the_loupe_and_not_in_it() {
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(2));
    app.invoke_select(1);
    app.set_exposure(0.5);
    save(&app, &state);
    app.invoke_select(0);
    app.set_exposure(2.0);
    save(&app, &state);
    // The Loupe is entered on the first, and the second chosen there:
    // the panel is still the first's.
    crate::testing::open_loupe(&app);
    app.invoke_select(1);
    app.set_busy(false);
    assert!(app.get_culling() && !app.get_grid_open());
    assert_eq!(app.get_exposure(), 2.0, "the panel is another frame's");
    let none_made = |place: &str| {
        assert!(!offered(&app), "{place}");
        for from_original in [false, true] {
            app.invoke_version_new_asked(from_original, false);
            assert_eq!(state.borrow().cells.len(), 2, "{place}");
        }
        assert!(!app.get_collection_sheet_open(), "{place}");
    };
    none_made("the Loupe");
    crate::testing::press(&app, "c");
    crate::testing::settle(&app);
    assert!(app.get_compare() > 1);
    none_made("Compare");

    crate::testing::press(&app, "g");
    crate::testing::settle(&app);
    assert!(app.get_grid_open());
    assert!(app.get_culling(), "culling stays on under the grid");
    app.invoke_select(1);
    assert!(offered(&app), "the grid");
    app.invoke_version_new_asked(false, false);
    {
        let st = state.borrow();
        assert_eq!(cells(&st).len(), 3);
        assert_eq!(st.current, Some(2), "the new cell is chosen");
        let line = st.line(2).unwrap();
        assert_eq!(line.current().light.exposure, 0.5, "its own edit");
        assert_eq!(st.line(0).unwrap().current().light.exposure, 2.0);
        assert_eq!(st.line(1).unwrap().current().light.exposure, 0.5);
    }
    // Its name is asked for there too, and taken.
    assert!(app.get_collection_sheet_open());
    app.set_collection_sheet_name("Warm".into());
    app.invoke_collection_sheet_done();
    assert_eq!(state.borrow().sidecars[1].versions[0].name, "Warm");
    // Develop opens on the version, under its own edit.
    app.invoke_workspace_asked("develop".into());
    assert!(!app.get_culling());
    assert_eq!(app.get_exposure(), 0.5);
}

/// The first frame of a run that comes back to the grid, the last run's
/// Loupe having been on the camera's JPEG: culling comes on under the
/// grid as the frame opens, and a new version is offered all the same,
/// there and in the lightbox.
#[test]
fn a_version_is_offered_in_the_grid_a_launch_comes_back_to() {
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(2));
    app.set_grid_open(true);
    crate::panel::cull::take_remembered_mode(&mut state.borrow_mut(), true, false);
    app.invoke_select(0);
    app.set_busy(false);
    crate::testing::settle(&app);
    assert!(app.get_grid_open() && app.get_culling());
    assert!(offered(&app), "the grid");
    app.invoke_lightbox_enter();
    assert!(app.get_lightbox() && app.get_can_version(), "the lightbox");
    app.invoke_lightbox_leave();
    app.invoke_version_new_asked(true, false);
    let st = state.borrow();
    assert_eq!(st.cells.len(), 3);
    assert_eq!(*st.line(1).unwrap().current(), Edit::default());
}

/// With culling on under the grid, a version swaps with the original,
/// each line whole, and the panel's edit is on neither.
#[test]
fn a_swap_in_the_grid_after_the_loupe_exchanges_the_lines() {
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = state_for(&app, folder(2));
    app.invoke_select(0);
    app.set_exposure(0.5);
    save(&app, &state);
    version_of(&state, &app, &worker, 0, "Warm");
    app.invoke_select(1);
    app.set_exposure(1.0);
    save(&app, &state);
    app.invoke_select(2);
    app.set_exposure(2.0);
    save(&app, &state);
    crate::testing::open_loupe(&app);
    crate::testing::press(&app, "g");
    crate::testing::settle(&app);
    assert!(app.get_grid_open() && app.get_culling());
    app.invoke_select(1);
    app.invoke_frame_menu_asked(1);
    app.invoke_version_swap_asked();
    let st = state.borrow();
    let exposure = |c: usize| st.line(c).unwrap().current().light.exposure;
    assert_eq!([exposure(0), exposure(1), exposure(2)], [1.0, 0.5, 2.0]);
    assert_eq!(st.current, Some(1), "the version still chosen");
}

/// The panel's edit not yet saved as the Loupe opens is its own frame's
/// and no other's: a version made in the grid after of the frame gone
/// on to, of the one edited, and of one of several chosen, has the edit
/// of the frame it is of.
#[test]
fn a_version_in_the_grid_takes_no_other_frames_unsaved_edit() {
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(3));
    app.invoke_select(0);
    // Set and not saved: the save timer has yet to run.
    app.set_exposure(2.0);
    crate::testing::open_loupe(&app);
    app.invoke_select(1);
    crate::testing::press(&app, "g");
    crate::testing::settle(&app);
    assert!(app.get_grid_open() && app.get_culling());
    let line_of = |file: usize, version: Option<&str>| {
        let st = state.borrow();
        let c = st.cell_of(file, version).unwrap();
        st.line(c).unwrap().current().light.exposure
    };
    let newest = |file: usize| {
        let st = state.borrow();
        st.sidecars[file].versions.last().unwrap().id.clone()
    };
    app.invoke_version_new_asked(false, false);
    app.set_collection_sheet_open(false);
    assert_eq!(line_of(1, Some(&newest(1))), 0.0, "the frame gone on to");
    // All three chosen, the menu opened on the one edited.
    let (row, picked) = {
        let st = state.borrow();
        let own: Vec<usize> = (0..3).map(|f| st.own_cell(f).unwrap()).collect();
        (row_of(&st, own[0]).unwrap(), own)
    };
    app.invoke_select(picked[2] as i32);
    state.borrow_mut().views.picked = picked;
    app.invoke_frame_menu_asked(row as i32);
    app.invoke_version_new_asked(false, true);
    app.set_collection_sheet_open(false);
    assert_eq!(line_of(0, Some(&newest(0))), 2.0, "the frame edited");
    assert_eq!(
        [line_of(0, None), line_of(1, None), line_of(2, None)],
        [2.0, 0.0, 0.0]
    );
    let made: Vec<usize> = (0..3)
        .map(|f| state.borrow().sidecars[f].versions.len())
        .collect();
    assert_eq!(made, [1, 1, 0], "one, of the frame the menu was on");
}

/// A swap in the grid on the frame Compare has pinned leaves it chosen,
/// not the frame beside it.
#[test]
fn a_swap_in_the_grid_on_the_frame_compare_pins_stays_on_it() {
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = state_for(&app, folder(3));
    version_of(&state, &app, &worker, 0, "Warm");
    app.invoke_select(1);
    crate::testing::open_loupe(&app);
    crate::testing::press(&app, "c");
    crate::testing::settle(&app);
    {
        let st = state.borrow();
        let pair = st.culling.cull.as_ref().unwrap().pair.unwrap();
        assert_eq!(pair.kept, 1, "Warm pinned");
    }
    crate::testing::press(&app, "g");
    crate::testing::settle(&app);
    app.invoke_select(1);
    app.invoke_frame_menu_asked(1);
    app.invoke_version_swap_asked();
    assert_eq!(state.borrow().current, Some(1));
    assert_eq!(app.get_selected(), 1);
}

/// Compare versions left on under the grid holds each tile's picture of
/// its edit: a swap there lets both go, and asks for them again.
#[test]
fn a_swap_in_the_grid_lets_go_of_compare_versions_pictures() {
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = state_for(&app, folder(2));
    app.invoke_select(0);
    app.set_exposure(0.5);
    save(&app, &state);
    version_of(&state, &app, &worker, 0, "Warm");
    app.invoke_frame_menu_asked(1);
    app.invoke_version_compare_asked();
    let old: Vec<_> = (0..2)
        .map(|c| {
            let mut p = crate::cull::Preview::new(16, 12, vec![0; 16 * 12 * 4], (16, 12), false);
            p.edited = true;
            let p = Arc::new(p);
            let mut st = state.borrow_mut();
            let cull = st.culling.cull.as_mut().unwrap();
            cull.cache.insert(c, p.clone());
            p
        })
        .collect();
    app.set_grid_open(true);
    crate::testing::settle(&app);
    assert!(app.get_culling());
    app.invoke_frame_menu_asked(1);
    app.invoke_version_swap_asked();
    let st = state.borrow();
    let cull = st.culling.cull.as_ref().unwrap();
    assert!(cull.versions_of.is_some(), "still the file's compare");
    for (c, old) in old.iter().enumerate() {
        let held = cull.cache.get(c);
        assert!(held.is_none_or(|p| !Arc::ptr_eq(p, old)), "cell {c}");
        let asked = st.culling.prefetch.asked();
        assert!(asked.iter().any(|w| w.file == c), "cell {c}: {asked:?}");
    }
}
