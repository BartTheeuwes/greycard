use super::*;
use crate::roots::{View, land_sent, open_view};
use crate::testing::{folder, state_for, strip_cell, window};
use crate::worker::Outcome;
use greycard_edit::Edit;
use greycard_library::fixture::{A7, R5, R6, write_frame};
use slint::Model;
use slint::platform::{PointerEventButton, WindowEvent};

/// An app named `name` made in `dir`, and added.
fn choose_app(state: &Rc<Shared>, app: &App, dir: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, b"").unwrap();
    CHOSEN_IN_TEST.with(|c| *c.borrow_mut() = Some(path.clone()));
    app.invoke_edit_in_add();
    assert_eq!(apps(state).last(), Some(&path));
    path
}

fn apps(state: &Rc<Shared>) -> Vec<PathBuf> {
    let st = state.borrow();
    st.work
        .edit_in
        .apps
        .iter()
        .map(|a| a.path.clone())
        .collect()
}

fn names(list: slint::ModelRc<slint::SharedString>) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn watches(state: &Rc<Shared>) -> Vec<(PathBuf, PathBuf)> {
    let st = state.borrow();
    let list = st.work.edit_in.watches.lock().unwrap();
    list.iter()
        .map(|w| (w.out.clone(), w.source.clone()))
        .collect()
}

/// The frame menu's entries titled the catalog's `msgid`, with the
/// menu up over the strip's first frame.
fn menu_items(app: &App, msgid: &str) -> usize {
    let position = slint::LogicalPosition::new(strip_cell(app, 0).0, strip_cell(app, 0).1);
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
    assert!(app.get_menu_up());
    let n = crate::testing::count_menu_entries(app, msgid);
    crate::testing::press(app, slint::platform::Key::Escape);
    n
}

/// Edit in is not offered until an app is added on the Settings
/// sheet, whose list then names it; a cancel leaves it as it was.
/// One app on the disk is Edit in... of its own; two are a submenu
/// of their names, each handing the frame to its own. An app gone
/// since is offered no more, and nothing is exported for it, but
/// stays on the list; none left on the disk offers no Edit in.
#[test]
fn the_menu_offers_edit_in_once_an_app_is_added() {
    let dir = crate::testing::scratch_dir("edit-in-menu");
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(2));
    app.invoke_select(0);
    app.set_busy(false);
    assert!(names(app.get_edit_in_apps()).is_empty());
    assert_eq!(menu_items(&app, "Edit in..."), 0);
    assert_eq!(menu_items(&app, "Edit in"), 0);
    // Pressed with no app: nothing exported.
    app.invoke_menu_edit_in(0);
    assert!(state.borrow().work.exporting.is_none());

    // One app: Edit in... as an item of its own.
    let photoshop = choose_app(&state, &app, &dir, "Photoshop.app");
    assert_eq!(names(app.get_edit_in_list()), ["Photoshop"]);
    assert_eq!(names(app.get_edit_in_apps()), ["Photoshop"]);
    assert_eq!(menu_items(&app, "Edit in..."), 1);
    assert_eq!(menu_items(&app, "Edit in"), 0);
    // A cancel keeps the list.
    CHOSEN_IN_TEST.with(|c| *c.borrow_mut() = None);
    app.invoke_edit_in_add();
    assert_eq!(names(app.get_edit_in_list()), ["Photoshop"]);

    // Two apps: a submenu of their names, in the order added.
    let gimp = choose_app(&state, &app, &dir, "gimp");
    assert_eq!(names(app.get_edit_in_apps()), ["Photoshop", "gimp"]);
    assert_eq!(menu_items(&app, "Edit in..."), 0);
    assert_eq!(menu_items(&app, "Edit in"), 1);
    // A menu entry pressed: the app its export is handed to, the
    // export then ended.
    let handed = |which: i32| {
        app.invoke_menu_edit_in(which);
        let set = state.borrow().work.exporting.clone().expect("the set");
        let to = state
            .borrow()
            .work
            .edit_in
            .frame
            .as_ref()
            .unwrap()
            .2
            .clone();
        let tally = queue::Tally::default();
        crate::panel::deliver::deliver(&app, Outcome::SetDone { set, tally });
        assert!(state.borrow().work.exporting.is_none());
        to
    };
    assert_eq!(handed(1), gimp);
    assert_eq!(handed(0), photoshop);

    // The first gone from the disk: the menu's places are those on
    // the disk, so its first entry is the second app on the list
    // and its second the third.
    let krita = choose_app(&state, &app, &dir, "krita");
    std::fs::remove_file(&photoshop).unwrap();
    assert_eq!(menu_items(&app, "Edit in"), 1);
    assert_eq!(names(app.get_edit_in_apps()), ["gimp", "krita"]);
    assert_eq!(handed(0), gimp);
    assert_eq!(handed(1), krita);

    // Uninstalled since the menu was built: refused, offered no
    // more, still listed.
    std::fs::remove_file(&gimp).unwrap();
    app.invoke_menu_edit_in(0);
    assert!(state.borrow().work.exporting.is_none());
    assert_eq!(
        names(app.get_edit_in_list()),
        ["Photoshop", "gimp", "krita"]
    );
    assert_eq!(names(app.get_edit_in_apps()), ["krita"]);
    assert_eq!(menu_items(&app, "Edit in..."), 1);
    assert_eq!(menu_items(&app, "Edit in"), 0);
    // Gone while the menu is down: the menu, built again, has none.
    std::fs::remove_file(&krita).unwrap();
    assert_eq!(menu_items(&app, "Edit in..."), 0);
    assert_eq!(menu_items(&app, "Edit in"), 0);
    assert!(names(app.get_edit_in_apps()).is_empty());
    assert_eq!(names(app.get_edit_in_list()).len(), 3);
    crate::testing::remove_dir_retry(&dir);
}

/// The Settings sheet's list: Add... puts an app at its end, once;
/// × takes the one at its place off; each change is written to the
/// settings file as a list.
#[test]
fn the_settings_list_adds_and_takes_off_apps() {
    let dir = crate::testing::scratch_dir("edit-in-list");
    let file = dir.join("settings.json");
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    state.borrow_mut().window.settings_file = Some(file.clone());
    let written = || crate::settings::Settings::load_from(&file).edit_in;
    let photoshop = choose_app(&state, &app, &dir, "Photoshop.app");
    let gimp = choose_app(&state, &app, &dir, "gimp");
    let krita = choose_app(&state, &app, &dir, "krita.desktop");
    let path = |p: &PathBuf| crate::edit_in::EditInApp::tiff(p.to_string_lossy());
    assert_eq!(
        names(app.get_edit_in_list()),
        ["Photoshop", "gimp", "krita"]
    );
    assert_eq!(written(), [path(&photoshop), path(&gimp), path(&krita)]);
    // One on the list already stays where it is, by another path
    // to the same file too.
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    for again in [photoshop.clone(), dir.join("sub").join("..").join("gimp")] {
        CHOSEN_IN_TEST.with(|c| *c.borrow_mut() = Some(again));
        app.invoke_edit_in_add();
        assert_eq!(
            names(app.get_edit_in_list()),
            ["Photoshop", "gimp", "krita"]
        );
    }

    app.invoke_edit_in_remove(1);
    assert_eq!(names(app.get_edit_in_list()), ["Photoshop", "krita"]);
    assert_eq!(names(app.get_edit_in_apps()), ["Photoshop", "krita"]);
    assert_eq!(written(), [path(&photoshop), path(&krita)]);
    // A place past the end takes nothing off.
    app.invoke_edit_in_remove(5);
    assert_eq!(apps(&state), [photoshop.clone(), krita]);
    app.invoke_edit_in_remove(1);
    app.invoke_edit_in_remove(0);
    assert!(names(app.get_edit_in_list()).is_empty());
    assert!(names(app.get_edit_in_apps()).is_empty());
    assert!(written().is_empty());
    crate::testing::remove_dir_retry(&dir);
}

/// Edit in exports the frame on screen as a set of one: TIFF 16-bit
/// in the sheet's color space, beside the raw under "-edit", never
/// over a file there; the written file is handed to the app and
/// watched, and the status line ends on the export's own line. A
/// second Edit in under the same name is watched once.
#[test]
fn edit_in_exports_beside_the_raw_and_hands_the_file_over() {
    let dir = crate::testing::scratch_dir("edit-in-export");
    let app = window(2);
    let (state, _worker) = state_for(&app, folder(2));
    state.borrow_mut().current = Some(1);
    app.set_export_space("Display P3".into());
    app.set_export_format("JPEG".into());
    app.set_export_metadata(crate::export::Metadata::None.name().into());
    let gimp = choose_app(&state, &app, &dir, "gimp");
    app.invoke_menu_edit_in(0);
    let set = state.borrow().work.exporting.clone().expect("the set");
    assert_eq!(set.total, 1);
    assert_eq!(set.settings.format, Format::Tiff);
    assert_eq!(set.settings.space, crate::export::Space::DisplayP3);
    assert_eq!(set.settings.metadata, crate::export::Metadata::None);
    assert_eq!(set.settings.long_edge, None);
    assert_eq!(set.on_exists, OnExists::Increment);
    assert_eq!((set.folder.as_ref(), set.sub.as_ref()), (None, None));
    assert_eq!(set.preset, None);
    let source = state.borrow().files[1].clone();
    assert_eq!(
        out_of(&source, None, &set.settings),
        Path::new("/nowhere/IMG_0001-edit.tif")
    );
    assert_eq!(
        out_of(&source, Some("Warm"), &set.settings),
        Path::new("/nowhere/IMG_0001-edit-Warm.tif")
    );
    assert_eq!(
        state.borrow().work.edit_in.frame,
        Some((source.clone(), None, gimp.clone()))
    );
    // A second press while it runs exports nothing more.
    app.invoke_menu_edit_in(0);
    assert!(Arc::ptr_eq(
        state.borrow().work.exporting.as_ref().unwrap(),
        &set
    ));

    let path = PathBuf::from("/nowhere/IMG_0001-edit.tif");
    LAUNCHED.with(|l| l.borrow_mut().clear());
    let written = |set: &Arc<queue::Set>, path: &Path| {
        crate::panel::deliver::deliver(
            &app,
            Outcome::SetFrameDone {
                set: set.clone(),
                index: 0,
                source: source.clone(),
                edit: Edit::default(),
                version: None,
                done: queue::Done::Exported {
                    path: path.to_path_buf(),
                    seconds: 1.5,
                    note: None,
                    left_out: Vec::new(),
                    proof: Default::default(),
                },
            },
        );
    };
    written(&set, &path);
    let launched = LAUNCHED.with(|l| l.borrow().clone());
    assert_eq!(launched, [how::launch(&gimp, &path, Platform::this())]);
    assert_eq!(watches(&state), [(path.clone(), source.clone())]);
    assert!(state.borrow().work.edit_in.set.is_none());
    let tally = queue::Tally {
        exported: 1,
        ..queue::Tally::default()
    };
    crate::panel::deliver::deliver(&app, Outcome::SetDone { set, tally });
    assert_eq!(
        app.get_export_line(),
        "exported IMG_0001-edit.tif in 1.50 s"
    );
    // The app has the file: the card does not offer it as well.
    assert!(!app.get_export_reveals());

    // The file deleted and Edit in again: the same name, one watch.
    app.invoke_menu_edit_in(0);
    let set = state
        .borrow()
        .work
        .exporting
        .clone()
        .expect("the second set");
    written(&set, &path);
    assert_eq!(LAUNCHED.with(|l| l.borrow().len()), 2);
    assert_eq!(watches(&state), [(path.clone(), source.clone())]);
    let tally = queue::Tally {
        exported: 1,
        ..queue::Tally::default()
    };
    crate::panel::deliver::deliver(&app, Outcome::SetDone { set, tally });

    // Another set's frame is never handed over.
    let set = Arc::new(queue::Set::new(
        1,
        None,
        settings_for(&app),
        OnExists::Increment,
    ));
    written(&set, Path::new("/nowhere/IMG_0001.jpg"));
    assert_eq!(LAUNCHED.with(|l| l.borrow().len()), 2);
    assert_eq!(watches(&state).len(), 1);
    crate::testing::remove_dir_retry(&dir);
}

/// An app that will not start for the TIFF written for it: the status
/// line says so, by the name the app goes by, and still does once the
/// export has ended on its own line. The file is watched all the same.
/// An app that starts is not said.
#[test]
fn a_tiff_app_that_does_not_start_is_said() {
    let dir = crate::testing::scratch_dir("edit-in-tiff-fails");
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    state.borrow_mut().current = Some(0);
    choose_app(&state, &app, &dir, "gimp");
    let source = state.borrow().files[0].clone();
    let path = PathBuf::from("/nowhere/IMG_0000-edit.tif");
    let export = || {
        app.set_status("".into());
        app.invoke_menu_edit_in(0);
        let set = state.borrow().work.exporting.clone().expect("the set");
        crate::panel::deliver::deliver(
            &app,
            Outcome::SetFrameDone {
                set: set.clone(),
                index: 0,
                source: source.clone(),
                edit: Edit::default(),
                version: None,
                done: queue::Done::Exported {
                    path: path.clone(),
                    seconds: 1.5,
                    note: None,
                    left_out: Vec::new(),
                    proof: Default::default(),
                },
            },
        );
        let tally = queue::Tally {
            exported: 1,
            ..queue::Tally::default()
        };
        crate::panel::deliver::deliver(&app, Outcome::SetDone { set, tally });
        assert_eq!(
            app.get_export_line(),
            "exported IMG_0000-edit.tif in 1.50 s"
        );
    };
    WONT_START.with(|w| w.set(Some(0)));
    export();
    WONT_START.with(|w| w.set(None));
    assert_eq!(app.get_status(), "gimp would not start");
    assert_eq!(watches(&state), [(path.clone(), source.clone())]);

    export();
    assert_eq!(app.get_status(), "");
    crate::testing::remove_dir_retry(&dir);
}

/// Each of the sheet's Metadata choices is the one Edit in exports
/// with, the format staying TIFF whatever the sheet's.
#[test]
fn edit_in_takes_the_sheets_metadata() {
    let app = window(1);
    app.set_export_format("JPEG".into());
    for metadata in crate::export::Metadata::ALL {
        app.set_export_metadata(metadata.name().into());
        let settings = settings_for(&app);
        assert_eq!(settings.metadata, metadata);
        assert_eq!(settings.format, Format::Tiff);
    }
}

struct Setup {
    files: Vec<PathBuf>,
    writer: greycard_library::Library,
    app: App,
    state: Rc<Shared>,
    worker: Rc<Worker>,
    dir: crate::testing::Scratch,
}

/// A root of a shoot of three frames, indexed, with the grid up
/// over it by name, its stacks kept in the test's own folder.
fn setup(what: &str) -> Setup {
    setup_on(what, |_| Rc::new(Worker::new(|_| {})))
}

/// [`setup`] on the worker `worker` makes for the test's folder.
fn setup_on(what: &str, worker: impl FnOnce(&Path) -> Rc<Worker>) -> Setup {
    let dir = crate::testing::scratch_dir(&format!("edit-in-{what}"));
    let root = dir.join("photos");
    let shoot = root.join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    let files: Vec<PathBuf> = (0..3)
        .map(|i| {
            let p = shoot.join(format!("x{i}.tif"));
            write_frame(&p, [&R5, &R6, &A7][i], i as u16 + 1);
            p
        })
        .collect();
    let db = dir.join("index").join("library.sqlite");
    let mut writer = greycard_library::Library::open(&db).unwrap();
    writer.index_tree(&root, &mut |_| {}).unwrap();
    let app = window(0);
    app.window()
        .set_size(slint::LogicalSize::new(1400.0, 900.0));
    app.set_grid_open(true);
    let worker = worker(&dir);
    let state = crate::testing::state_with(&app, Vec::new(), worker.clone());
    {
        let mut st = state.borrow_mut();
        st.views.index_reader = Some(greycard_library::Library::open_read_only(&db).unwrap());
        st.views.sort = crate::sort::Kept::by_name();
        st.views.library.roots.add(&root).unwrap();
        let collections = dir.join(crate::collections::DIR);
        st.views.collections.dir = Some(collections.clone());
        st.views.stacks =
            crate::stacks::Store::load(greycard_library::stacks::dir_in(&collections));
    }
    open_view(&state, &app, &worker, View::Roots(None));
    land_sent(&state, &app, &worker);
    Setup {
        dir,
        files,
        writer,
        app,
        state,
        worker,
    }
}

fn teardown(s: Setup) {
    let Setup {
        dir,
        writer,
        app,
        state,
        worker,
        ..
    } = s;
    crate::WORKER.with(|w| *w.borrow_mut() = None);
    crate::STATE.with(|s| *s.borrow_mut() = None);
    // The pool's threads too, or one still making a picture writes
    // into the folder after it is removed.
    assert!(worker.stop_all(Duration::from_secs(60)), "the worker stops");
    drop(writer);
    drop(app);
    drop(worker);
    crate::testing::remove_scratch(state, &dir);
    let left = crate::testing::left_in(&dir);
    assert!(left.is_empty(), "nothing left behind: {left:?}");
}

/// A picture written to `path` as the export or the app writes it:
/// a flat grey at `level` of sixteen bits.
fn write_level(path: &Path, level: u16) {
    let (w, h) = (48, 32);
    let data = vec![level; (w * h * 3) as usize];
    greycard_library::fixture::write_frame_of(path, &R6, w, h, &data);
}

/// The level the export writes frame `i`'s file at, plus `i`: dark.
const EXPORTED: u16 = 6000;

/// The grid's rows: each frame's name and its stack's mark, "[3]"
/// on a closed stack's top and "[2/3]" on an open one's members.
fn rows(app: &App) -> Vec<String> {
    let thumbs = app.get_thumbs();
    (0..thumbs.row_count())
        .map(|r| {
            let t = thumbs.row_data(r).unwrap();
            match (t.stack, t.stack_open) {
                (0, _) => t.name.to_string(),
                (n, false) => format!("{} [{n}]", t.name),
                (n, true) => format!("{} [{}/{n}]", t.name, t.stack_place),
            }
        })
        .collect()
}

/// Frame `i` of the shoot opened, Edit in pressed on it, and its
/// export said written to the file the set named: the file's path.
fn edit_in(s: &Setup, i: usize) -> PathBuf {
    edit_in_as(s, i, &|out| write_level(out, EXPORTED + i as u16))
}

/// [`edit_in`], the export written by `write`.
fn edit_in_as(s: &Setup, i: usize, write: &dyn Fn(&Path)) -> PathBuf {
    let c = {
        let st = s.state.borrow();
        st.own_cell(st.file_by_path(&s.files[i]).unwrap()).unwrap()
    };
    let row = crate::panel::browser::row_of(&s.state.borrow(), c).unwrap() as i32;
    // Named before the set starts, as the worker names it: nothing
    // is there yet.
    let out = out_of(&s.files[i], None, &settings_for(&s.app));
    s.app.invoke_select(row);
    s.app.invoke_menu_edit_in(0);
    crate::rows::land_pending(&s.state, &s.app, &s.worker);
    let set = s.state.borrow().work.exporting.clone().expect("the set");
    // The file is the test's. A worker that took the frame before
    // the cancel exports it all the same, to `out`: waited out, so
    // that write lands before the test's, never over the file once
    // it is handed over (as on a loaded macOS runner, where the
    // export's key was lost and a save's thumbnail never came).
    set.cancel();
    let deadline = Instant::now() + Duration::from_secs(60);
    while {
        let t = set.tally();
        t.exported + t.canceled + t.skipped + t.failed.len()
    } == 0
    {
        assert!(Instant::now() < deadline, "waiting for the set's frame");
        std::thread::sleep(Duration::from_millis(1));
    }
    // What the worker writes: the frame as a TIFF.
    write(&out);
    crate::panel::deliver::deliver(
        &s.app,
        Outcome::SetFrameDone {
            set: set.clone(),
            index: 0,
            source: s.files[i].clone(),
            edit: Edit::default(),
            version: None,
            done: queue::Done::Exported {
                path: out.clone(),
                seconds: 1.0,
                note: None,
                left_out: Vec::new(),
                proof: Default::default(),
            },
        },
    );
    let tally = queue::Tally {
        exported: 1,
        ..queue::Tally::default()
    };
    crate::panel::deliver::deliver(&s.app, Outcome::SetDone { set, tally });
    out
}

/// The app saving `out`: the watch's look sees the new stamp once
/// and takes it at the next, the file indexed (by the test's
/// writer, as the indexer would) in between, and the save brought
/// to the window.
fn saved(s: &mut Setup, out: &Path, level: u16) {
    saved_as(s, out, &|out| write_level(out, level));
}

/// [`saved`], the save written by `write`.
fn saved_as(s: &mut Setup, out: &Path, write: &dyn Fn(&Path)) {
    let before = how::stamp_of(out);
    std::thread::sleep(Duration::from_millis(20));
    write(out);
    assert_ne!(how::stamp_of(out), before, "the save is seen");
    let list = s.state.borrow().work.edit_in.watches.clone();
    assert!(look(&list).is_empty(), "seen once, not yet taken");
    let mut taken = look(&list);
    assert_eq!(taken.len(), 1, "taken once it held");
    assert!(look(&list).is_empty(), "and only once");
    s.writer.index_file(out).unwrap();
    changed(&s.state, &s.app, &s.worker, taken.remove(0));
    land_sent(&s.state, &s.app, &s.worker);
}

/// The file the app writes is indexed and listed beside its raw, in
/// a new stack of the two, opened; a frame already in a stack takes
/// it after itself in that stack. A second save stacks nothing more.
#[test]
fn a_saved_file_is_listed_and_stacked_with_its_raw() {
    let mut s = setup("stack");
    let apps = s.dir.join("apps");
    choose_app(&s.state, &s.app, &apps, "gimp");
    // A file of the name there already is never written over.
    let taken = s.files[2].with_file_name("x2-edit.tif");
    std::fs::write(&taken, b"").unwrap();
    assert_eq!(
        out_of(&s.files[2], None, &settings_for(&s.app)),
        s.files[2].with_file_name("x2-edit-1.tif")
    );
    std::fs::remove_file(&taken).unwrap();
    assert_eq!(rows(&s.app), ["x0.tif", "x1.tif", "x2.tif"]);

    let out = edit_in(&s, 1);
    assert_eq!(out, s.files[1].with_file_name("x1-edit.tif"));
    // Written, not yet saved by the app: the list is as it was.
    assert_eq!(rows(&s.app), ["x0.tif", "x1.tif", "x2.tif"]);
    saved(&mut s, &out, 50);
    assert_eq!(
        rows(&s.app),
        ["x0.tif", "x1.tif [1/2]", "x1-edit.tif [2/2]", "x2.tif"]
    );
    // Saved again: still one stack of two.
    saved(&mut s, &out, 51);
    assert_eq!(s.state.borrow().views.stacks.list.len(), 1);
    assert_eq!(
        rows(&s.app),
        ["x0.tif", "x1.tif [1/2]", "x1-edit.tif [2/2]", "x2.tif"]
    );

    // x0 and x2 stacked, closed, x0 on top: x0's file goes after it.
    {
        let mut st = s.state.borrow_mut();
        let refs = [0, 2]
            .map(|i| Reference {
                hash: greycard_library::hash_file(&s.files[i]).unwrap(),
                hint: crate::stacks::hint_of_path(&st, &s.files[i]),
                version: None,
            })
            .to_vec();
        st.views.stacks.make(refs);
        crate::panel::stacks::settle(&mut st, &s.app, &s.worker);
    }
    assert_eq!(
        rows(&s.app),
        ["x0.tif [2]", "x1.tif [1/2]", "x1-edit.tif [2/2]"]
    );
    let out = edit_in(&s, 0);
    saved(&mut s, &out, 52);
    assert_eq!(
        rows(&s.app),
        [
            "x0.tif [1/3]",
            "x0-edit.tif [2/3]",
            "x2.tif [3/3]",
            "x1.tif [1/2]",
            "x1-edit.tif [2/2]"
        ]
    );
    teardown(s);
}

/// [`setup`] on a worker that makes pictures for real, its
/// thumbnails kept in the test's folder, and says what it made to
/// the test, which takes it in as the window would.
struct Heard {
    s: Setup,
    heard: std::sync::mpsc::Receiver<Outcome>,
    /// The mean of the open frame's last develop to land.
    developed: std::cell::Cell<Option<f64>>,
    /// The generation of the last open the worker said it made.
    opened: std::cell::Cell<Option<u64>>,
    /// A gate the worker stops at when it says it opened a file at
    /// generation 0, until the test lets it go: the worker held
    /// busy ([`Heard::hold`]).
    gate: Arc<Mutex<Option<std::sync::mpsc::Receiver<()>>>>,
}

fn heard(what: &str) -> Heard {
    let (tx, heard) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let gate: Arc<Mutex<Option<std::sync::mpsc::Receiver<()>>>> = Arc::default();
    let held = gate.clone();
    let s = setup_on(what, move |dir| {
        let worker = Rc::new(Worker::new(move |o| {
            if matches!(o, Outcome::Opened { generation: 0, .. }) {
                let wait = held.lock().unwrap().take();
                if let Some(go) = wait {
                    let _ = go.recv();
                }
            }
            let _ = tx.lock().unwrap().send(o);
        }));
        worker.set_thumb_cache(Some(greycard_library::thumbs::Thumbs::at(
            dir.join("thumbs"),
            greycard_library::thumbs::DEFAULT_CAP,
        )));
        worker
    });
    s.state.borrow_mut().window.write_sidecars = true;
    Heard {
        s,
        heard,
        developed: std::cell::Cell::new(None),
        opened: std::cell::Cell::new(None),
        gate,
    }
}

impl Heard {
    /// The worker held in an open of `path` the window does not wait
    /// on, until the sender returned is used or dropped.
    fn hold(&self, path: &Path) -> std::sync::mpsc::Sender<()> {
        let (go, wait) = std::sync::mpsc::channel();
        *self.gate.lock().unwrap() = Some(wait);
        self.s.worker.send(crate::worker::Job::Open {
            path: path.to_path_buf(),
            version: None,
            edit: Edit::for_picture(),
            generation: 0,
            seed_blend: false,
            turn: 0,
            stance_known: false,
            learned: Vec::new(),
        });
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.gate.lock().unwrap().is_some() {
            assert!(
                Instant::now() < deadline,
                "waiting for the worker to be held"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        go
    }

    /// A slider moved on the panel, its develop sent once it rests:
    /// the generation it was sent at.
    fn slide(&self, exposure: f32) -> u64 {
        self.s.app.set_exposure(exposure);
        self.s.app.invoke_develop_changed();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(
            crate::panel::edit::DEBOUNCE_MS + 50,
        ));
        slint::platform::update_timers_and_animations();
        self.s.state.borrow().develop.generation
    }
    fn cell_of(&self, path: &Path) -> usize {
        let st = self.s.state.borrow();
        st.own_cell(st.file_by_path(path).expect("listed"))
            .expect("a cell of its own")
    }

    /// The mean of cell `c`'s thumbnail as the window holds it, none
    /// while it holds none.
    fn thumb(&self, c: usize) -> Option<f64> {
        let st = self.s.state.borrow();
        let (_, _, rgb) = st.views.thumb_base.get(c)?.as_ref()?;
        Some(greycard_engine::testing::edited::mean(rgb))
    }

    /// What the worker says taken in until `until` holds, as the
    /// window's event loop would take it.
    fn pump(&self, until: &dyn Fn(&Heard) -> bool, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !until(self) {
            assert!(Instant::now() < deadline, "waiting for {what}");
            self.take(Duration::from_millis(50));
        }
    }

    /// Whatever the worker says for `wait`, taken in.
    fn quiet(&self, wait: Duration) {
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            self.take(Duration::from_millis(50));
        }
    }

    /// One thing the worker says within `wait`, taken in: the
    /// pictures, and a develop of the open frame, its mean noted.
    fn take(&self, wait: Duration) {
        let Ok(outcome) = self.heard.recv_timeout(wait) else {
            return;
        };
        match &outcome {
            Outcome::Developed {
                generation, image, ..
            } => {
                if *generation == self.s.state.borrow().develop.generation {
                    let crate::worker::Developed::Halves(h) = image else {
                        panic!("a develop on the CPU");
                    };
                    let rgb: f64 = h
                        .pixels
                        .chunks(4)
                        .map(|p| p[..3].iter().map(|v| f64::from(v.to_f32())).sum::<f64>())
                        .sum();
                    self.developed
                        .set(Some(rgb / (h.pixels.len() / 4 * 3) as f64));
                }
            }
            Outcome::Thumbnail { .. }
            | Outcome::NoThumbnail { .. }
            | Outcome::Thumbnails(_)
            | Outcome::EditedKept { .. } => {}
            Outcome::Opened { generation, .. } => self.opened.set(Some(*generation)),
            _ => return,
        }
        crate::panel::deliver::deliver(&self.s.app, outcome);
    }

    /// Cell `c`'s thumbnail asked for and taken in.
    fn thumb_of(&self, c: usize) -> f64 {
        {
            let mut st = self.s.state.borrow_mut();
            st.views.thumb_base[c] = None;
            self.s.worker.send(crate::rows::thumb_job(&st, c));
        }
        self.pump(&|h| h.thumb(c).is_some(), "the thumbnail");
        self.thumb(c).unwrap()
    }

    /// `path` opened in Develop, its sidecar read, and its develop
    /// taken in: the develop's mean.
    fn open(&self, path: &Path) -> f64 {
        let c = self.cell_of(path);
        {
            let mut st = self.s.state.borrow_mut();
            let f = st.file_by_path(path).unwrap();
            assert!(crate::rows::load_file(&mut st, &self.s.app, f));
            crate::panel::browser::open_frame(&mut st, &self.s.app, &self.s.worker, c);
        }
        self.developed.set(None);
        self.pump(&|h| h.developed.get().is_some(), "the develop");
        self.developed.get().unwrap()
    }

    /// The file Edit in wrote for frame `i` listed at once, as under
    /// a watched root, before the app has saved it.
    fn listed(&mut self, out: &Path) {
        self.s.writer.index_file(out).unwrap();
        crate::roots::refresh_view(&self.s.state, &self.s.app, &self.s.worker);
        land_sent(&self.s.state, &self.s.app, &self.s.worker);
    }
}

const BRIGHT: u16 = 50000;
const MIDDLE: u16 = 25000;

/// Edit in on frame 1, the file it wrote carrying an edit of
/// greycard's own and listed at once, as under a watched root, so
/// even the app's first save is over a file the window holds.
fn handed(what: &str) -> (Heard, PathBuf) {
    handed_as(what, &|out| write_level(out, EXPORTED + 1))
}

/// [`handed`], the export written by `write`.
fn handed_as(what: &str, write: &dyn Fn(&Path)) -> (Heard, PathBuf) {
    let mut h = heard(what);
    let apps = h.s.dir.join("apps");
    choose_app(&h.s.state, &h.s.app, &apps, "gimp");
    let out = edit_in_as(&h.s, 1, write);
    {
        let mut sidecar = greycard_edit::Sidecar::default();
        let mut edit = Edit::for_picture();
        edit.light.exposure = 0.25;
        sidecar.line = greycard_edit::Line::of(edit, 0).unwrap();
        sidecar.save(&out).unwrap();
    }
    h.listed(&out);
    (h, out)
}

/// The app's save over the file it was handed shows in the grid
/// without the user doing anything, the first save and a later one;
/// the thumbnail kept under the content the save replaced leaves
/// the cache, the export's read at the watch's first look.
#[test]
fn a_save_shows_in_the_grid() {
    let (mut h, out) = handed("save-grid");
    let tiff = h.cell_of(&out);
    let dark = h.thumb_of(tiff);
    let list = h.s.state.borrow().work.edit_in.watches.clone();
    let held = || list.lock().unwrap()[0].held.clone();
    let tried = list.lock().unwrap()[0].held_tried;
    assert!(look(&list).is_empty(), "the app has not saved");
    let exported = crate::worker::thumb_key(&out).unwrap();
    // A miss says why: the stamp at the hand-over against the
    // file's now, and whether a look had tried before this one.
    let handed = list.lock().unwrap()[0].settle.taken();
    assert_eq!(
        held(),
        Some(exported.clone()),
        "the export's key: handed {handed:?}, now {:?}, tried before: {tried}",
        how::stamp_of(&out)
    );
    let size = h.s.state.borrow().views.thumb_made[tiff];
    let worker = h.s.worker.clone();
    let cached = |(hash, stamp): &(String, u64)| {
        let tag = greycard_library::thumbs::Tag {
            recipe: crate::worker::thumb_recipe(&out),
            stamp: *stamp,
        };
        worker
            .thumb_cache()
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .has(hash, size, tag)
    };
    assert!(cached(&exported));
    saved(&mut h.s, &out, BRIGHT);
    assert!(!cached(&exported), "the export's thumbnail let go");
    assert_eq!(held(), crate::worker::thumb_key(&out), "the save's key");
    let tiff = h.cell_of(&out);
    h.pump(
        &|h| h.thumb(tiff).is_some_and(|m| m > dark + 50.0),
        "the first save's thumbnail",
    );
    let bright = h.thumb(tiff).unwrap();
    // And a later one.
    saved(&mut h.s, &out, MIDDLE);
    let tiff = h.cell_of(&out);
    h.pump(
        &|h| {
            h.thumb(tiff)
                .is_some_and(|m| m > dark + 20.0 && m < bright - 20.0)
        },
        "the second save's thumbnail",
    );
    drop(worker);
    teardown(h.s);
}

/// The file open in Develop: a save is read again under the edit the
/// file carries, which stays; and a save that lands while a develop
/// of the file runs shows, never that develop after it.
#[test]
fn a_save_shows_on_the_open_frame() {
    let (mut h, out) = handed("save-open");
    h.s.app.set_grid_open(false);
    let dark = h.open(&out);
    saved(&mut h.s, &out, MIDDLE);
    h.pump(
        &|h| h.developed.get().is_some_and(|m| m > dark * 1.3),
        "the open frame's develop of the first save",
    );
    let middle = h.developed.get().unwrap();
    assert_eq!(h.s.state.borrow().develop.edit.light.exposure, 0.25);
    saved(&mut h.s, &out, BRIGHT);
    h.pump(
        &|h| h.developed.get().is_some_and(|m| m > middle * 1.3),
        "the open frame's develop of the save",
    );
    assert_eq!(h.s.state.borrow().develop.edit.light.exposure, 0.25);
    let open_bright = h.developed.get().unwrap();

    // A save landing while a develop of the file runs: the develop
    // that shows after is the save's.
    let c = h.cell_of(&out);
    crate::panel::browser::open_frame(&mut h.s.state.borrow_mut(), &h.s.app, &h.s.worker, c);
    h.developed.set(None);
    saved(&mut h.s, &out, MIDDLE);
    h.pump(
        &|h| h.developed.get().is_some_and(|m| m < open_bright * 0.8),
        "the develop of the save made while one ran",
    );
    h.quiet(Duration::from_secs(2));
    assert!(
        h.developed.get().unwrap() < open_bright * 0.8,
        "no stale develop after the save's"
    );
    teardown(h.s);
}

/// The raw open in Develop and the file beside it in its stack: the
/// file's picture in the strip shows each save, and stepped onto it
/// shows the last.
#[test]
fn a_save_shows_beside_the_open_raw() {
    let (mut h, out) = handed("save-beside");
    h.s.app.set_grid_open(false);
    let raw = h.s.files[1].clone();
    h.open(&raw);
    let tiff = h.cell_of(&out);
    let dark = h.thumb_of(tiff);
    let stepped = h.open(&out);
    h.open(&raw);
    saved(&mut h.s, &out, BRIGHT);
    let tiff = h.cell_of(&out);
    h.pump(
        &|h| h.thumb(tiff).is_some_and(|m| m > dark + 50.0),
        "the first save's thumbnail",
    );
    let bright = h.thumb(tiff).unwrap();
    saved(&mut h.s, &out, MIDDLE);
    let tiff = h.cell_of(&out);
    h.pump(
        &|h| {
            h.thumb(tiff)
                .is_some_and(|m| m > dark + 20.0 && m < bright - 20.0)
        },
        "the second save's thumbnail",
    );
    let now = h.open(&out);
    assert!(now > stepped * 1.3, "{now} against {stepped}");
    teardown(h.s);
}

/// A save is not the user opening the frame: over the file open in
/// Develop it leaves the view where it is, the zoom and the center;
/// a slider mid-drag keeps its value, and is what the save develops
/// under; no history step is made and no sidecar written; and the
/// tool in hand, the mask chosen, the crop, and the guide stay.
#[test]
fn a_save_leaves_the_view_and_the_hand_alone() {
    let (mut h, out) = handed("save-hand");
    h.s.app.set_grid_open(false);
    let dark = h.open(&out);
    let c = h.cell_of(&out);
    // Mid-drag: the slider moved, its develop asked, the save of
    // the panel still waiting on its timer.
    h.s.app.set_exposure(1.3);
    h.s.app.invoke_develop_changed();
    let sidecar = greycard_edit::Sidecar::path_for(&out);
    let on_disk = std::fs::read(&sidecar).unwrap();
    let (line, generation) = {
        let mut st = h.s.state.borrow_mut();
        assert_eq!(st.develop.edit.light.exposure, 1.3);
        st.develop.zoom = 2.0;
        st.develop.center = (13.0, 9.0);
        st.develop.target = Some(0);
        st.develop.placing = Some(crate::panel::mask::Placing {
            kind: greycard_edit::mask::Shape::of_kind("Radial"),
            mode: greycard_edit::mask::Mode::Add,
            from: (0.0, 0.0),
            index: 0,
            component: None,
            boxed: false,
            held: false,
            drawn: Vec::new(),
        });
        (st.line(c).cloned().unwrap(), st.develop.generation)
    };
    h.s.app.set_placing("Radial".into());
    h.s.app.set_crop_mode(true);
    h.s.app.set_guide_mode("level".into());
    saved(&mut h.s, &out, BRIGHT);
    h.pump(
        &|h| h.developed.get().is_some_and(|m| m > dark * 1.3),
        "the save's develop",
    );
    // The save stacked the file with its raw: the list renumbered.
    let c = h.cell_of(&out);
    let st = h.s.state.borrow();
    assert!(st.develop.generation > generation, "read again");
    assert_eq!(st.develop.zoom, 2.0, "the zoom kept");
    assert_eq!(st.develop.center, (13.0, 9.0), "the center kept");
    assert!(st.develop.held.is_none());
    assert_eq!(h.s.app.get_exposure(), 1.3, "the slider under the hand");
    assert_eq!(st.develop.edit.light.exposure, 1.3);
    assert_eq!(st.line(c), Some(&line), "no history step");
    assert_eq!(
        std::fs::read(&sidecar).unwrap(),
        on_disk,
        "no sidecar write"
    );
    assert_eq!(st.develop.target, Some(0), "the mask chosen");
    assert!(st.develop.placing.is_some(), "the tool in hand");
    assert_eq!(h.s.app.get_placing(), "Radial");
    assert!(h.s.app.get_crop_mode() && !st.develop.crop_start_due);
    assert_eq!(h.s.app.get_guide_mode(), "level");
    assert_eq!(st.current, Some(c));
    drop(st);
    teardown(h.s);
}

/// A pick of another frame waiting on its sidecar wins over a save
/// of the open file: the save reads nothing again, and the pick
/// lands on the frame picked.
#[test]
fn a_pick_waiting_wins_over_a_save() {
    let (mut h, out) = handed("save-pick");
    h.s.app.set_grid_open(false);
    h.open(&out);
    let other = h.s.files[0].clone();
    // A pick's read out while the file is still the one current:
    // the save must neither read it again nor let the pick go.
    let generation = {
        let mut st = h.s.state.borrow_mut();
        st.views.pick_pending = Some(other.clone());
        st.develop.generation
    };
    saved(&mut h.s, &out, BRIGHT);
    {
        let st = h.s.state.borrow();
        assert_eq!(
            st.views.pick_pending.as_ref(),
            Some(&other),
            "the pick stands"
        );
        assert_eq!(st.develop.generation, generation, "nothing read again");
        assert_eq!(
            st.current.and_then(|c| st.path_at(c).cloned()),
            Some(out.clone())
        );
    }
    h.s.state.borrow_mut().views.pick_pending = None;

    // The pick pressed for real: the save lands under it, and the
    // frame picked opens.
    let c = h.cell_of(&other);
    let row = crate::panel::browser::row_of(&h.s.state.borrow(), c).unwrap() as i32;
    h.s.app.invoke_select(row);
    let picked = h.s.state.borrow().views.pick_pending.clone();
    saved(&mut h.s, &out, MIDDLE);
    crate::rows::land_pending(&h.s.state, &h.s.app, &h.s.worker);
    let st = h.s.state.borrow();
    assert_eq!(
        st.current.and_then(|c| st.path_at(c).cloned()),
        Some(other),
        "the pick, {picked:?} on its way"
    );
    drop(st);
    teardown(h.s);
}

/// An uncompressed TIFF written to `path`, its top half `top` and
/// its bottom half `bottom`: the first 64 KB are the header and the
/// top, so the content hash, which reads the head and the length,
/// is the same whatever the bottom is.
fn write_halves(path: &Path, top: u8, bottom: u8) {
    image::RgbImage::from_fn(256, 256, |_, y| {
        image::Rgb([if y < 128 { top } else { bottom }; 3])
    })
    .save_with_format(path, image::ImageFormat::Tiff)
    .unwrap();
}

/// A save that changes the file past the hashed head at the same
/// length keeps its hash: it shows all the same, the edit's
/// pictures kept under that hash let go, the save landing before
/// the watch's first look read the export's key, and after a list
/// that left the frame's key to be read again.
#[test]
fn a_save_past_the_hashed_head_shows() {
    let (mut h, out) = handed_as("save-head", &|out| write_halves(out, 80, 25));
    let hash = greycard_library::hash_file(&out).unwrap();
    let len = std::fs::metadata(&out).unwrap().len();
    // The edit's pictures of it kept from its develop, as an open
    // keeps them, and the frame left for another.
    h.s.app.set_grid_open(false);
    h.open(&out);
    let key = {
        let st = h.s.state.borrow();
        h.s.worker.edited().key_of(&out, &st.develop.edit)
    };
    h.pump(
        &|h| h.s.worker.edited().all_kept(&hash, key),
        "the edit's pictures",
    );
    h.open(&h.s.files[0].clone());
    let tiff = h.cell_of(&out);
    let before = h.thumb_of(tiff);
    // A list taken in since that lookup, as any refresh of the view is:
    // the frame's key is to be read again, so the save finds no key it
    // was shown under. Without this step the order was left to timing.
    crate::edited::note_list(&h.s.state.borrow(), &h.s.worker);
    saved_as(&mut h.s, &out, &|out| write_halves(out, 80, 200));
    assert_eq!(greycard_library::hash_file(&out).unwrap(), hash, "one hash");
    assert_eq!(std::fs::metadata(&out).unwrap().len(), len);
    let tiff = h.cell_of(&out);
    // The save stacked the file with its raw, which renumbered the list
    // and dropped the ask for its picture the save had just made, queued
    // or in hand. The tile still shows the old picture, so only its ask
    // noted by frame brings it back; before, the new picture came only
    // when a reduced develop still queued from the hand-over ran after
    // the save, and not when it ran before.
    assert!(
        crate::roots::owed_thumbnails(&h.s.state.borrow())
            .iter()
            .any(|&(c, _)| c == tiff),
        "the save's ask outlives the renumber"
    );
    h.pump(
        &|h| h.thumb(tiff).is_some_and(|m| m > before + 30.0),
        "the save's thumbnail",
    );
    teardown(h.s);
}

/// The handed file listed and showing its picture, not the frame open,
/// its sidecar read: the stage for an ask of a tile already pictured.
fn pictured(what: &str) -> (Heard, PathBuf) {
    let (h, out) = handed(what);
    let tiff = h.cell_of(&out);
    h.thumb_of(tiff);
    {
        let mut st = h.s.state.borrow_mut();
        let f = st.file_by_path(&out).unwrap();
        assert!(crate::rows::load_file(&mut st, &h.s.app, f));
    }
    (h, out)
}

/// The list renumbered after an ask of `out`'s picture, no answer
/// taken in (x0 and x2 stacked, which drops what the pool has queued
/// or in hand): whether `out`'s picture is owed again.
fn owed_after_renumber(h: &Heard, out: &Path) -> bool {
    {
        let mut st = h.s.state.borrow_mut();
        let refs = [0, 2]
            .map(|i| Reference {
                hash: greycard_library::hash_file(&h.s.files[i]).unwrap(),
                hint: crate::stacks::hint_of_path(&st, &h.s.files[i]),
                version: None,
            })
            .to_vec();
        st.views.stacks.make(refs);
        assert!(crate::versions::settle(&mut st, &h.s.app, &h.s.worker));
    }
    let tiff = h.cell_of(out);
    crate::roots::owed_thumbnails(&h.s.state.borrow())
        .iter()
        .any(|&(c, _)| c == tiff)
}

/// A sidecar written for a frame not open (a rating, a paste) asks for
/// its picture again, and the ask outlives a renumber.
#[test]
fn a_sidecar_s_ask_outlives_a_renumber() {
    let (h, out) = pictured("ask-sidecar");
    {
        let mut st = h.s.state.borrow_mut();
        let tiff = st.own_cell(st.file_by_path(&out).unwrap()).unwrap();
        crate::edited::saved(&mut st, tiff);
    }
    assert!(owed_after_renumber(&h, &out));
    teardown(h.s);
}

/// A file a pass found changed on disk asks for its picture again, and
/// the ask outlives a renumber.
#[test]
fn a_changed_file_s_ask_outlives_a_renumber() {
    let (h, out) = pictured("ask-changed");
    let report = greycard_library::Report {
        changed_files: vec![out.clone()],
        ..Default::default()
    };
    crate::roots::background_done(
        &h.s.state,
        &h.s.app,
        out.parent().unwrap(),
        &report,
        false,
        false,
    );
    assert!(owed_after_renumber(&h, &out));
    teardown(h.s);
}

/// A reframed file in view asks for its picture again, cut, and goes
/// off the reframed list: the ask outlives a renumber, or the uncut
/// picture would stay.
#[test]
fn a_reframed_file_s_ask_outlives_a_renumber() {
    let (h, out) = pictured("ask-reframed");
    {
        let mut st = h.s.state.borrow_mut();
        st.views.reframed.insert(out.clone());
        let tiff = st.own_cell(st.file_by_path(&out).unwrap()).unwrap();
        let row = crate::panel::browser::row_of(&st, tiff).unwrap();
        crate::rows::ask_reframed(&mut st, &h.s.worker, row, row);
        assert!(!st.views.reframed.contains(&out), "asked");
    }
    assert!(owed_after_renumber(&h, &out));
    teardown(h.s);
}

/// A failure begun before an ask (a read of the file half written by
/// the app's save) lands after it: the tile keeps its picture, marked
/// failed, and the ask still outlives a renumber.
#[test]
fn an_older_failure_leaves_the_ask() {
    let (h, out) = pictured("ask-older-failure");
    let tiff = h.cell_of(&out);
    let began = Instant::now();
    let frame = {
        let mut st = h.s.state.borrow_mut();
        crate::rows::ask_shown(&mut st, &h.s.worker, tiff);
        st.key_of(tiff).unwrap()
    };
    crate::panel::deliver::deliver(
        &h.s.app,
        Outcome::NoThumbnail {
            index: tiff,
            frame,
            began,
        },
    );
    {
        let st = h.s.state.borrow();
        assert!(st.views.thumb_base[tiff].is_some() && st.views.thumb_failed[tiff]);
    }
    assert!(owed_after_renumber(&h, &out));
    teardown(h.s);
}

/// An ask waiting when its file moves follows the file: answered under
/// the old path it is thrown away, and the renumber asks again under
/// the new.
#[test]
fn an_ask_follows_its_file_moved() {
    let (h, out) = pictured("ask-moved");
    let to = out.with_file_name("moved.tif");
    greycard_core::testing::rename_retry(&out, &to);
    {
        let mut st = h.s.state.borrow_mut();
        let f = st.file_by_path(&out).unwrap();
        let tiff = st.own_cell(f).unwrap();
        let frame = st.key_of(tiff).unwrap();
        crate::edited::kept(&mut st, &h.s.worker, &frame);
        // The window's one way to move a listed file (`file_moved`).
        st.move_file(f, to.clone());
    }
    assert!(owed_after_renumber(&h, &to));
    teardown(h.s);
}

/// The Original on show when a save lands stays on, made again of
/// the new bytes; turned off after, the edit of the new bytes shows.
#[test]
fn a_save_keeps_the_original_on() {
    let (mut h, out) = handed("save-original");
    h.s.app.set_grid_open(false);
    h.open(&out);
    h.s.app.invoke_original_key();
    assert!(h.s.app.get_original_on());
    h.developed.set(None);
    h.pump(&|h| h.developed.get().is_some(), "the Original");
    let original = h.developed.get().unwrap();
    saved(&mut h.s, &out, BRIGHT);
    h.pump(
        &|h| h.developed.get().is_some_and(|m| m > original * 1.3),
        "the Original of the save",
    );
    {
        let st = h.s.state.borrow();
        assert!(st.develop.original.on && h.s.app.get_original_on());
        assert_eq!(st.develop.original.asked, Some(st.develop.generation));
    }
    // The edit's pictures of the new bytes kept all the same, for the
    // strip and the grid, from the open's develop of the edit.
    let hash = greycard_library::hash_file(&out).unwrap();
    let key = {
        let st = h.s.state.borrow();
        h.s.worker.edited().key_of(&out, &st.develop.edit)
    };
    h.pump(
        &|h| h.s.worker.edited().all_kept(&hash, key),
        "the edit's pictures of the save",
    );
    assert!(h.s.app.get_original_on(), "still on");
    // Off: the edit of the new bytes, not a picture of the old.
    h.s.app.invoke_original_key();
    assert!(!h.s.app.get_original_on());
    h.developed.set(None);
    h.pump(
        &|h| h.developed.get().is_some_and(|m| m > original * 1.3),
        "the edit of the save",
    );
    teardown(h.s);
}

/// A save that lands while the worker is busy, and a slider moved
/// before the worker has taken the reread: the slider's develop
/// does not drop the reread waiting for the worker. The file is
/// opened again under the slider's edit, at its generation, and the
/// picture that lands is of the new bytes.
#[test]
fn a_slider_moved_over_a_waiting_reread_keeps_it() {
    let (mut h, out) = handed("save-slider");
    h.s.app.set_grid_open(false);
    let dark = h.open(&out);
    // The worker held at another file's open, which the window does
    // not wait on.
    let busy = h.s.dir.join("busy.tif");
    write_level(&busy, MIDDLE);
    let go = h.hold(&busy);
    saved(&mut h.s, &out, BRIGHT);
    let reread = h.s.state.borrow().develop.generation;
    let slider = h.slide(1.3);
    drop(go);
    assert!(slider > reread, "the slider's develop sent");
    h.developed.set(None);
    h.pump(
        &|h| h.opened.get() == Some(slider) && h.developed.get().is_some(),
        "the open under the slider's develop",
    );
    let landed = h.developed.get().unwrap();
    assert!(
        landed > dark * 1.3,
        "the new bytes: {landed} against {dark}"
    );
    assert_eq!(h.s.state.borrow().develop.edit.light.exposure, 1.3);
    teardown(h.s);
}

/// An open waiting for the worker takes no develop of another
/// frame: x1's open waits, x2 is picked while its sidecar is read,
/// and a slider moved on x2's panel sends a develop for x2. Nothing
/// of x1 lands on the panel while x2 is current.
#[test]
fn a_develop_of_another_frame_leaves_a_waiting_open_alone() {
    let h = heard("pick-fold");
    h.s.app.set_grid_open(false);
    let files = h.s.files.clone();
    h.open(&files[0]);
    let busy = h.s.dir.join("busy.tif");
    write_level(&busy, MIDDLE);
    let go = h.hold(&busy);
    let x1 = h.cell_of(&files[1]);
    {
        let mut st = h.s.state.borrow_mut();
        let f = st.file_by_path(&files[1]).unwrap();
        assert!(crate::rows::load_file(&mut st, &h.s.app, f));
        crate::panel::browser::open_frame(&mut st, &h.s.app, &h.s.worker, x1);
    }
    let opening = h.s.state.borrow().develop.generation;
    let x2 = h.cell_of(&files[2]);
    let row = {
        // x2's sidecar not yet read, as the window would hold it.
        let mut st = h.s.state.borrow_mut();
        let f = st.file_by_path(&files[2]).unwrap();
        st.from_row[f].read = false;
        crate::panel::browser::row_of(&st, x2).unwrap() as i32
    };
    h.s.app.invoke_select(row);
    assert_eq!(
        h.s.state.borrow().views.pick_pending.as_ref(),
        Some(&files[2]),
        "the pick waits on its sidecar"
    );
    let slider = h.slide(1.3);
    assert!(slider > opening, "the slider's develop sent");
    drop(go);
    h.quiet(Duration::from_secs(2));
    let st = h.s.state.borrow();
    assert_eq!(st.current, Some(x2));
    assert_ne!(h.opened.get(), Some(slider), "x1 opened as x2");
    assert!(
        st.develop.opened_sizes.iter().all(|(p, _)| p != &files[2]),
        "x1's size under x2: {:?}",
        st.develop.opened_sizes
    );
    drop(st);
    teardown(h.s);
}

/// The frames the arrow keys reach are sent again with the reread,
/// so the worker takes a neighbors' change after it, as after any
/// open, rather than refusing it as an older open's.
#[test]
fn a_save_keeps_the_prefetch_going() {
    let (mut h, out) = handed("save-prefetch");
    h.s.app.set_grid_open(false);
    h.open(&out);
    let dark = h.developed.get().unwrap();
    saved(&mut h.s, &out, BRIGHT);
    h.pump(
        &|h| h.developed.get().is_some_and(|m| m > dark * 1.3),
        "the save's develop",
    );
    let c = h.cell_of(&out);
    let st = h.s.state.borrow();
    let sent = st
        .develop
        .neighbors_sent
        .as_ref()
        .expect("sent")
        .generation();
    assert_eq!(sent, st.develop.generation);
    assert!(!crate::panel::browser::neighbors_of(&st, c).is_empty());
    assert!(h.s.worker.neighbors_again(
        sent,
        &out,
        st.develop.walk.heading(),
        crate::panel::browser::neighbors_of(&st, c),
        "a test",
    ));
    drop(st);
    teardown(h.s);
}

/// An app named `name` added, then set to take the raw on the Settings
/// sheet's list.
fn choose_raw_app(state: &Rc<Shared>, app: &App, dir: &Path, name: &str) -> PathBuf {
    let path = choose_app(state, app, dir, name);
    let at = apps(state).len() - 1;
    app.invoke_edit_in_takes(at as i32, "raw".into());
    path
}

/// What the session knows of `paths`' mosaic, as the worker or the
/// library would have told it.
fn know_mosaic(state: &Rc<Shared>, paths: &[&Path], m: crate::panel::browser::OpenMosaic) {
    let mut st = state.borrow_mut();
    for p in paths {
        st.develop.mosaics.insert(p.to_path_buf(), m);
    }
}

/// The frame menu built for cell `c`, as a right-click builds it.
fn menu_built(state: &Rc<Shared>, app: &App, c: usize) {
    let mut st = state.borrow_mut();
    menu_for(&mut st, Some(c));
    offer(app, &mut st.work.edit_in);
}

fn handed_records(state: &Rc<Shared>, file: usize) -> Vec<greycard_edit::HandedOver> {
    let st = state.borrow();
    let line = &st.sidecars[file];
    // A hand-over is no export: no exported mark, no last export.
    assert!(line.last_export.is_none());
    assert!((0..line.states()).all(|i| line.exports(i).is_empty()));
    (0..line.states())
        .flat_map(|i| line.handed(i).to_vec())
        .collect()
}

/// The Settings sheet's choice of what an app takes: shown on the list,
/// written to the settings as an object for a raw app and as the path
/// for a TIFF app; a word this build does not know, or a place past the
/// end, changes nothing.
#[test]
fn the_settings_list_says_what_each_app_takes() {
    use crate::edit_in::{EditInApp, Takes};
    let dir = crate::testing::scratch_dir("edit-in-takes");
    let file = dir.join("settings.json");
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    state.borrow_mut().window.settings_file = Some(file.clone());
    let written = || crate::settings::Settings::load_from(&file).edit_in;
    let raws = || app.get_edit_in_raw().iter().collect::<Vec<bool>>();
    let gimp = choose_app(&state, &app, &dir, "gimp");
    let pureraw = choose_app(&state, &app, &dir, "pureraw");
    assert_eq!(raws(), [false, false]);
    app.invoke_edit_in_takes(1, "raw".into());
    assert_eq!(raws(), [false, true]);
    let raw = EditInApp {
        path: pureraw.to_string_lossy().into_owned(),
        takes: Takes::Raw,
        ..Default::default()
    };
    assert_eq!(
        written(),
        [EditInApp::tiff(gimp.to_string_lossy()), raw.clone()]
    );
    let text: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        text["edit_in"][0],
        serde_json::json!(gimp.to_string_lossy())
    );
    assert_eq!(text["edit_in"][1]["takes"], "raw");
    for (at, word) in [(0, "psd"), (5, "raw"), (-1, "raw")] {
        app.invoke_edit_in_takes(at, word.into());
        assert_eq!(raws(), [false, true], "{at} {word}");
    }
    app.invoke_edit_in_takes(1, "tiff".into());
    assert_eq!(raws(), [false, false]);
    assert_eq!(written()[1], EditInApp::tiff(pureraw.to_string_lossy()));
    crate::testing::remove_dir_retry(&dir);
}

/// An app that takes the raw is offered for a camera raw, a mosaic, and
/// greyed for a raw known not to be one (a linear DNG), or a name
/// greycard writes; the TIFF apps are offered either way. A raw whose
/// mosaic is not known yet is offered, so the menu never waits on the
/// disk.
#[test]
fn a_raw_app_is_offered_for_a_camera_raw_only() {
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-raw-menu");
    let app = window(2);
    let (state, _worker) = state_for(&app, folder(2));
    let files = state.borrow().files.clone();
    choose_app(&state, &app, &dir, "gimp");
    choose_raw_app(&state, &app, &dir, "pureraw");
    menu_built(&state, &app, 0);
    assert_eq!(
        names(app.get_edit_in_apps()),
        ["gimp", "pureraw"],
        "unknown yet"
    );
    know_mosaic(
        &state,
        &[&files[0]],
        OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer),
    );
    menu_built(&state, &app, 0);
    assert_eq!(names(app.get_edit_in_apps()), ["gimp", "pureraw"]);
    assert_eq!(enabled(&app), [true, true]);
    know_mosaic(&state, &[&files[0]], OpenMosaic::NotMosaic);
    menu_built(&state, &app, 0);
    assert_eq!(names(app.get_edit_in_apps()), ["gimp", "pureraw"]);
    assert_eq!(enabled(&app), [true, false], "greyed, not left out");
    // The right-click builds it so: a submenu of both whatever the
    // frame, the raw app greyed for one that is not a camera raw.
    know_mosaic(
        &state,
        &[&files[0]],
        OpenMosaic::Known(greycard_core::raw::Mosaic::XTrans),
    );
    assert_eq!(menu_items(&app, "Edit in"), 1);
    assert_eq!(enabled(&app), [true, true]);
    know_mosaic(&state, &[&files[0]], OpenMosaic::Unreadable);
    assert_eq!(menu_items(&app, "Edit in"), 1);
    assert_eq!(menu_items(&app, "Edit in..."), 0);
    assert_eq!(enabled(&app), [true, false]);

    assert!(camera_raw_name(Path::new("/p/IMG_0001.CR3")));
    assert!(camera_raw_name(Path::new(
        "/p/IMG_0001-DxO_DeepPRIME XD3.dng"
    )));
    assert!(!camera_raw_name(Path::new("/p/IMG_0001-edit.greycard.dng")));
    assert!(!camera_raw_name(Path::new("/p/IMG_0001.GREYCARD.DNG")));
    assert!(!camera_raw_name(Path::new("/p/IMG_0001.jpg")));
    assert!(!camera_raw_name(Path::new("/p/IMG_0001.tif")));
    crate::testing::remove_dir_retry(&dir);
}

/// A raw app is handed the raw itself, by its absolute path, and
/// nothing is exported, even with an export under way; the frame's
/// History says where it went, and the status line too. A raw that
/// turns out not to be a camera raw at the press is not handed over.
#[test]
fn a_raw_app_is_handed_the_raw_with_no_export() {
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-raw-hand");
    let app = window(2);
    let (state, _worker) = state_for(&app, folder(2));
    state.borrow_mut().current = Some(0);
    let files = state.borrow().files.clone();
    let pureraw = choose_raw_app(&state, &app, &dir, "pureraw");
    know_mosaic(
        &state,
        &[&files[0]],
        OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer),
    );
    menu_built(&state, &app, 0);
    LAUNCHED.with(|l| l.borrow_mut().clear());
    app.invoke_menu_edit_in(0);
    assert!(state.borrow().work.exporting.is_none(), "nothing exported");
    let launched = LAUNCHED.with(|l| l.borrow().clone());
    assert_eq!(launched.len(), 1);
    assert_eq!(launched[0].program, pureraw);
    let raw = std::path::absolute(&files[0]).unwrap();
    assert_eq!(launched[0].args, [raw.clone().into_os_string()]);
    let records = handed_records(&state, 0);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].app, "pureraw");
    let cell = state.borrow().own_cell(0).unwrap();
    let marks = crate::panel::browser::frame_marks(&state.borrow(), cell);
    assert!(!marks.1, "not marked as exported");
    let rows: Vec<String> = app
        .get_history_rows()
        .iter()
        .map(|r| r.name.to_string())
        .collect();
    assert!(rows.contains(&"Sent to pureraw".to_string()), "{rows:?}");
    assert_eq!(app.get_status(), "1 raw sent to pureraw");
    // Awaited: the raw, its edit, the app, and that it corrects the lens.
    {
        let st = state.borrow();
        let handed = st.work.edit_in.handed.lock().unwrap();
        assert_eq!(handed.len(), 1);
        assert_eq!(handed[0].app, "pureraw");
        assert_eq!(handed[0].names, ["pureraw"], "its own, the user's none");
        assert!(handed[0].corrects_lens);
        let raws: Vec<&Path> = handed[0].raws.iter().map(|r| r.raw.as_path()).collect();
        assert_eq!(raws, [files[0].as_path()]);
    }

    // Not a camera raw at the press (the menu built before it was
    // known): nothing handed over, nothing noted, and the status says
    // why.
    state.borrow_mut().develop.mosaics.remove(&files[0]);
    menu_built(&state, &app, 0);
    know_mosaic(&state, &[&files[0]], OpenMosaic::NotMosaic);
    LAUNCHED.with(|l| l.borrow_mut().clear());
    app.invoke_menu_edit_in(0);
    assert!(LAUNCHED.with(|l| l.borrow().is_empty()));
    assert_eq!(handed_records(&state, 0).len(), 1);
    assert_eq!(app.get_status(), "not sent: pureraw takes a camera raw");
    crate::testing::remove_dir_retry(&dir);
}

/// Several frames are one hand-over: every camera raw on one launch,
/// in order, each frame's History noting it, and a frame that is not a
/// camera raw left out.
#[test]
fn several_raws_are_one_hand_over() {
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-raw-set");
    let app = window(3);
    let (state, _worker) = state_for(&app, folder(3));
    let files = state.borrow().files.clone();
    let pureraw = choose_raw_app(&state, &app, &dir, "pureraw");
    let bayer = OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer);
    know_mosaic(&state, &[&files[0], &files[2]], bayer);
    know_mosaic(&state, &[&files[1]], OpenMosaic::NotMosaic);
    let key = state.borrow().key_of(0).unwrap();
    LAUNCHED.with(|l| l.borrow_mut().clear());
    let chosen = Offered {
        path: pureraw.clone(),
        name: "pureraw".into(),
        takes: crate::edit_in::Takes::Raw,
        args: Vec::new(),
        corrects_lens: false,
    };
    hand_raws(&state, &app, &key, &[0, 1, 2], &chosen);
    let launched = LAUNCHED.with(|l| l.borrow().clone());
    assert_eq!(launched.len(), 1);
    let absolute = |p: &PathBuf| std::path::absolute(p).unwrap().into_os_string();
    assert_eq!(launched[0].args, [absolute(&files[0]), absolute(&files[2])]);
    assert_eq!(handed_records(&state, 0).len(), 1);
    assert!(handed_records(&state, 1).is_empty());
    assert_eq!(handed_records(&state, 2).len(), 1);
    assert_eq!(app.get_status(), "2 raws sent to pureraw");
    crate::testing::remove_dir_retry(&dir);
}

/// An app goes by the name the user gives it, in the menu, the status
/// line, and History, and is started with the arguments typed for it,
/// `{file}` where the raw goes; both are written to the settings, a
/// blank name gives back the one worked out, and a desktop entry is
/// said to take no arguments.
#[test]
fn an_app_goes_by_its_name_and_takes_its_arguments() {
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-name-args");
    let file = dir.join("settings.json");
    let app = window(2);
    let (state, _worker) = state_for(&app, folder(2));
    state.borrow_mut().window.settings_file = Some(file.clone());
    state.borrow_mut().current = Some(0);
    let files = state.borrow().files.clone();
    let texts = |m: slint::ModelRc<slint::SharedString>| names(m);
    let pureraw = choose_raw_app(&state, &app, &dir, "pureraw");
    choose_app(&state, &app, &dir, "gimp.desktop");
    app.invoke_edit_in_label(0, "  DxO PureRAW 6 ".into());
    app.invoke_edit_in_arguments(0, r#"--batch "a b" {file}"#.into());
    assert_eq!(texts(app.get_edit_in_list()), ["pureraw", "gimp"]);
    assert_eq!(texts(app.get_edit_in_labels()), ["DxO PureRAW 6", ""]);
    assert_eq!(
        texts(app.get_edit_in_args()),
        [r#"--batch "a b" {file}"#, ""]
    );
    assert_eq!(
        app.get_edit_in_entry().iter().collect::<Vec<bool>>(),
        [false, true]
    );
    let written = crate::settings::Settings::load_from(&file).edit_in;
    assert_eq!(written[0].name.as_deref(), Some("DxO PureRAW 6"));
    assert_eq!(written[0].args.as_deref(), Some(r#"--batch "a b" {file}"#));

    know_mosaic(
        &state,
        &[&files[0]],
        OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer),
    );
    menu_built(&state, &app, 0);
    assert_eq!(names(app.get_edit_in_apps()), ["DxO PureRAW 6", "gimp"]);
    LAUNCHED.with(|l| l.borrow_mut().clear());
    app.invoke_menu_edit_in(0);
    let launched = LAUNCHED.with(|l| l.borrow().clone());
    assert_eq!(launched.len(), 1);
    assert_eq!(launched[0].program, pureraw);
    let raw = std::path::absolute(&files[0]).unwrap().into_os_string();
    assert_eq!(launched[0].args, ["--batch".into(), "a b".into(), raw]);
    assert_eq!(app.get_status(), "1 raw sent to DxO PureRAW 6");
    assert_eq!(handed_records(&state, 0)[0].app, "DxO PureRAW 6");

    // Blank again: the name worked out, and nothing written for it.
    app.invoke_edit_in_label(0, "   ".into());
    menu_built(&state, &app, 0);
    assert_eq!(names(app.get_edit_in_apps()), ["pureraw", "gimp"]);
    let written = crate::settings::Settings::load_from(&file).edit_in;
    assert_eq!(written[0].name, None);
    // A place past the end changes nothing.
    app.invoke_edit_in_label(7, "x".into());
    app.invoke_edit_in_arguments(-1, "x".into());
    assert_eq!(texts(app.get_edit_in_labels()), ["", ""]);
    crate::testing::remove_dir_retry(&dir);
}

/// A TIFF app is started with its arguments too, the exported file where
/// `{file}` stands; the arguments are those at the press, whatever the
/// list says by the time the export is done.
#[test]
fn a_tiff_app_takes_its_arguments_at_the_press() {
    let dir = crate::testing::scratch_dir("edit-in-tiff-args");
    let app = window(2);
    let (state, _worker) = state_for(&app, folder(2));
    state.borrow_mut().current = Some(1);
    let gimp = choose_app(&state, &app, &dir, "gimp");
    app.invoke_edit_in_arguments(0, "-n {file} --as-new".into());
    app.invoke_menu_edit_in(0);
    let set = state.borrow().work.exporting.clone().expect("the set");
    app.invoke_edit_in_arguments(0, "--changed".into());
    let source = state.borrow().files[1].clone();
    let path = PathBuf::from("/nowhere/IMG_0001-edit.tif");
    LAUNCHED.with(|l| l.borrow_mut().clear());
    crate::panel::deliver::deliver(
        &app,
        Outcome::SetFrameDone {
            set: set.clone(),
            index: 0,
            source,
            edit: Edit::default(),
            version: None,
            done: queue::Done::Exported {
                path: path.clone(),
                seconds: 1.0,
                note: None,
                left_out: Vec::new(),
                proof: Default::default(),
            },
        },
    );
    let launched = LAUNCHED.with(|l| l.borrow().clone());
    assert_eq!(launched.len(), 1);
    assert_eq!(launched[0].program, gimp);
    let out = std::path::absolute(&path).unwrap().into_os_string();
    assert_eq!(launched[0].args, ["-n".into(), out, "--as-new".into()]);
    crate::testing::remove_dir_retry(&dir);
}

/// A key of an app's that this build does not know stays in the
/// settings through a change made here, and a `takes` it does not know
/// until the user says what the app takes.
#[test]
fn a_later_build_s_keys_stay_in_the_settings() {
    let dir = crate::testing::scratch_dir("edit-in-later");
    let file = dir.join("settings.json");
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    state.borrow_mut().window.settings_file = Some(file.clone());
    let later = [
        serde_json::json!({"path": "/opt/a", "takes": "layers", "icon": 3}),
        serde_json::json!({"path": "/opt/b", "takes": "raw", "corrects_lens": false}),
    ];
    let read = later
        .iter()
        .map(|v| EditInApp::from_value(v.clone()).unwrap())
        .collect();
    set_apps(&app, &mut state.borrow_mut().work.edit_in, read);
    app.invoke_edit_in_label(1, "B".into());
    let written = text_of(&file)["edit_in"].clone();
    assert_eq!(written[0], later[0]);
    assert_eq!(
        written[1],
        serde_json::json!({"path": "/opt/b", "takes": "raw", "name": "B", "corrects_lens": false})
    );
    app.invoke_edit_in_takes(0, "raw".into());
    assert_eq!(
        text_of(&file)["edit_in"][0],
        serde_json::json!({"path": "/opt/a", "takes": "raw", "icon": 3})
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A raw whose mosaic is not known is read at the press off the window's
/// thread: nothing is handed over until it is in, then the raw is; one
/// that will not read is not a camera raw.
#[test]
fn an_unknown_raw_is_read_off_the_window_s_thread() {
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-raw-unknown");
    let app = window(2);
    let (state, worker) = state_for(&app, folder(2));
    let files = state.borrow().files.clone();
    choose_raw_app(&state, &app, &dir, "pureraw");
    crate::rows::HOLD_MOSAICS.with(|h| h.set(true));
    for (i, read) in [
        (0, OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer)),
        (1, OpenMosaic::Unreadable),
    ] {
        state.borrow_mut().views.menu_file = Some(i);
        menu_built(&state, &app, i);
        assert_eq!(enabled(&app), [true], "offered, unread");
        LAUNCHED.with(|l| l.borrow_mut().clear());
        app.invoke_menu_edit_in(0);
        assert!(LAUNCHED.with(|l| l.borrow().is_empty()), "waiting");
        // No file there: each read fails; the first's as it would read.
        let mut held = crate::rows::read_held_mosaics();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].1.len(), 1);
        held[0].1[0] = crate::rows::Found::Mosaic(files[i].clone(), read);
        crate::rows::land_mosaics(&state, &app, &worker, held);
        let launched = LAUNCHED.with(|l| l.borrow().len());
        assert_eq!(launched, usize::from(i == 0));
        assert_eq!(handed_records(&state, i).len(), usize::from(i == 0));
    }
    assert_eq!(app.get_status(), "not sent: pureraw takes a camera raw");
    crate::rows::HOLD_MOSAICS.with(|h| h.set(false));
    crate::testing::remove_dir_retry(&dir);
}

/// What an export under way greys: the apps that need one, never a raw
/// app, whatever its place.
#[test]
fn an_export_under_way_greys_only_what_exports() {
    assert_eq!(greyed(&[true, true], &[false, true], true), [false, false]);
    assert_eq!(greyed(&[true, true], &[false, true], false), [true, false]);
    assert_eq!(greyed(&[true, false], &[false, true], true), [false, true]);
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-raw-busy");
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(2));
    let files = state.borrow().files.clone();
    app.invoke_select(0);
    app.set_busy(false);
    choose_raw_app(&state, &app, &dir, "pureraw");
    let bayer = OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer);
    know_mosaic(&state, &[&files[0]], bayer);
    app.set_export_running(true);
    app.set_menu_at(0);
    crate::testing::press(&app, slint::platform::Key::Shift);
    assert!(app.get_menu_up());
    let title = crate::i18n::text("Edit in...");
    let entry = crate::testing::menu_entries(&app)
        .into_iter()
        .find(|e| e.accessible_label().as_deref() == Some(title.as_str()))
        .expect("the entry");
    LAUNCHED.with(|l| l.borrow_mut().clear());
    entry.mock_single_click(PointerEventButton::Left);
    crate::testing::press(&app, slint::platform::Key::Shift);
    assert_eq!(LAUNCHED.with(|l| l.borrow().len()), 1, "sent");
    crate::testing::remove_dir_retry(&dir);
}

/// The frame menu while culling on the camera's JPEG: Export... and the
/// apps are offered, and a raw sent is noted with the frame's own saved
/// edit, not the panel's, which is the frame's developed last.
#[test]
fn the_menu_exports_and_edits_in_an_app_while_culling() {
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-culling");
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(2));
    let files = state.borrow().files.clone();
    app.invoke_select(0);
    app.set_exposure(2.0);
    crate::testing::open_loupe(&app);
    app.invoke_select(1);
    app.set_busy(false);
    assert!(app.get_culling());
    assert_eq!(state.borrow().current, Some(1));
    choose_app(&state, &app, &dir, "gimp");
    choose_raw_app(&state, &app, &dir, "pureraw");
    let bayer = OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer);
    know_mosaic(&state, &[&files[1]], bayer);
    app.set_menu_at(1);
    crate::testing::press(&app, slint::platform::Key::Shift);
    assert!(app.get_menu_up());
    let entry = |msgid: &str| {
        let title = crate::i18n::text(msgid);
        crate::testing::menu_entries(&app)
            .into_iter()
            .find(|e| e.accessible_label().as_deref() == Some(title.as_str()))
            .unwrap_or_else(|| panic!("no {msgid}"))
    };
    assert_eq!(entry("Export...").accessible_enabled(), Some(true));
    crate::testing::open_submenu(&app, "Edit in");
    for name in ["gimp", "pureraw"] {
        assert_eq!(entry(name).accessible_enabled(), Some(true), "{name}");
    }
    LAUNCHED.with(|l| l.borrow_mut().clear());
    app.invoke_menu_edit_in(1);
    assert_eq!(LAUNCHED.with(|l| l.borrow().len()), 1, "sent");
    {
        let st = state.borrow();
        let handed = st.work.edit_in.handed.lock().unwrap();
        assert_eq!(handed[0].raws[0].raw, files[1]);
        assert_eq!(handed[0].raws[0].edit.light.exposure, 0.0, "its own");
    }
    crate::testing::remove_dir_retry(&dir);
}

/// A raw app corrects the lens unless the list's switch says it does
/// not: on by default, as PureRAW's own default is; off is written to
/// the settings and kept with the app the menu offers.
#[test]
fn a_raw_app_says_whether_it_corrects_the_lens() {
    let dir = crate::testing::scratch_dir("edit-in-lens");
    let file = dir.join("settings.json");
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    state.borrow_mut().window.settings_file = Some(file.clone());
    let lens = || app.get_edit_in_lens().iter().collect::<Vec<bool>>();
    choose_raw_app(&state, &app, &dir, "pureraw");
    assert_eq!(lens(), [true]);
    let written = || crate::settings::Settings::load_from(&file).edit_in;
    assert!(written()[0].corrects_lens);
    app.invoke_edit_in_lens_changed(0, false);
    assert_eq!(lens(), [false]);
    assert!(!written()[0].corrects_lens);
    assert_eq!(text_of(&file)["edit_in"][0]["corrects_lens"], false);
    {
        let mut st = state.borrow_mut();
        st.work.edit_in.raw_frame = true;
        offer(&app, &mut st.work.edit_in);
        assert!(!st.work.edit_in.offered[0].corrects_lens);
    }
    app.invoke_edit_in_lens_changed(0, true);
    assert_eq!(lens(), [true]);
    assert!(text_of(&file)["edit_in"][0].get("corrects_lens").is_none());
    app.invoke_edit_in_lens_changed(3, false);
    assert_eq!(lens(), [true]);
    crate::testing::remove_dir_retry(&dir);
}

/// A raw's turn goes with its edit, and a mask with the lens kept lands
/// where it was: the result's sidecar stands turned as the raw did, and
/// its states are placed under that turn.
#[test]
fn a_turned_raw_s_result_comes_back_turned() {
    let mut s = setup("tool-result-turned");
    s.state.borrow_mut().window.write_sidecars = true;
    let mut raw = Sidecar::default();
    let mut sent = Edit::default();
    let mut adjustment = greycard_edit::Adjustment::default();
    adjustment
        .mask
        .components
        .push(greycard_edit::mask::Component {
            shape: greycard_edit::mask::Shape::Radial {
                center: [0.3, 0.2],
                radius: [0.12, 0.09],
                angle: 20.0,
                feather: 0.5,
            },
            ..Default::default()
        });
    sent.adjustments.push(adjustment);
    raw.record(sent.clone());
    raw.turn_by(1, Some(1.5)).expect("turned");
    let shown = raw.current().clone();
    assert_ne!(shown.adjustments[0].mask, sent.adjustments[0].mask);
    let out = s.files[1].with_file_name("x1-DxO.tif");
    write_level(&out, 40);
    s.writer.index_file(&out).unwrap();
    let found = crate::tool_results::Found {
        file: out.clone(),
        file_hash: Some(greycard_library::hash_file(&out).unwrap()),
        raw: s.files[1].clone(),
        raw_hash: Some(greycard_library::hash_file(&s.files[1]).unwrap()),
        version: None,
        sent: shown.clone(),
        turn: raw.turn,
        app: "x".into(),
        corrects_lens: false,
        again: None,
    };
    result_taken(&s.state, &s.app, &s.worker, found);
    let back = Sidecar::load_as_file(&out).unwrap().expect("its sidecar");
    assert_eq!(back.turn, 1);
    assert_eq!(
        back.current().adjustments[0].mask,
        shown.adjustments[0].mask
    );
    assert!(!back.current().unturned, "placed under its own turn");
    land_sent(&s.state, &s.app, &s.worker);
    teardown(s);
}

/// A file a tool rewrote after it was taken keeps its place and its
/// sidecar: nothing is started again, and nothing moved on the stack.
#[test]
fn a_tool_s_file_written_again_keeps_what_it_has() {
    let mut s = setup("tool-result-again");
    s.state.borrow_mut().window.write_sidecars = true;
    let out = s.files[1].with_file_name("x1-DxO.tif");
    let take = |s: &mut Setup, level: u16, again: Option<Option<String>>| {
        write_level(&out, level);
        s.writer.index_file(&out).unwrap();
        let hash = greycard_library::hash_file(&out).unwrap();
        let found = crate::tool_results::Found {
            file: out.clone(),
            file_hash: Some(hash.clone()),
            raw: s.files[1].clone(),
            raw_hash: Some(greycard_library::hash_file(&s.files[1]).unwrap()),
            version: None,
            sent: Edit::default(),
            turn: 0,
            app: "x".into(),
            corrects_lens: true,
            again,
        };
        result_taken(&s.state, &s.app, &s.worker, found);
        land_sent(&s.state, &s.app, &s.worker);
        hash
    };
    let was = take(&mut s, 40, None);
    let list = ["x0.tif", "x1-DxO.tif [1/2]", "x1.tif [2/2]", "x2.tif"];
    assert_eq!(rows(&s.app), list);
    let before = std::fs::read(Sidecar::path_for(&out)).unwrap();
    // The user puts the raw back on top.
    {
        let mut st = s.state.borrow_mut();
        let hash = greycard_library::hash_file(&s.files[1]).unwrap();
        let at = st.file_by_path(&s.files[1]).unwrap();
        let c = st.own_cell(at).unwrap();
        let (stack, _) = crate::stacks::stack_of(&st, c).expect("a stack");
        let id = stack.id.to_string();
        on_top(&mut st, &id, &hash);
        crate::panel::stacks::settle(&mut st, &s.app, &s.worker);
    }
    let moved = rows(&s.app);
    assert_ne!(moved, list);
    take(&mut s, 41, Some(Some(was)));
    assert_eq!(rows(&s.app), moved);
    assert_eq!(std::fs::read(Sidecar::path_for(&out)).unwrap(), before);
    teardown(s);
}

/// Too many raws and too many folders are each said as what they are.
#[test]
fn a_hand_over_not_watched_says_why() {
    use crate::tool_results::Refused;
    let raws = refused_words(Refused::TooManyRaws, "PureRAW");
    let folders = refused_words(Refused::TooManyFolders, "PureRAW");
    assert_ne!(raws, folders);
    assert!(folders.contains("PureRAW"));
}

fn text_of(file: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

fn enabled(app: &App) -> Vec<bool> {
    app.get_edit_in_enabled().iter().collect()
}

/// One TIFF app and two raw apps: a picture's menu offers all three, the
/// raw apps greyed.
#[test]
fn a_picture_is_offered_its_tiff_app_beside_raw_apps() {
    let s = setup("tiff-beside-raw");
    let apps = s.dir.join("apps");
    choose_app(&s.state, &s.app, &apps, "gimp");
    choose_raw_app(&s.state, &s.app, &apps, "pureraw");
    choose_raw_app(&s.state, &s.app, &apps, "photoai");
    // The first frame of the strip is a TIFF here: its menu.
    let c = {
        let st = s.state.borrow();
        st.own_cell(st.file_by_path(&s.files[0]).unwrap()).unwrap()
    };
    let row = crate::panel::browser::row_of(&s.state.borrow(), c).unwrap() as i32;
    s.app.invoke_frame_menu_asked(row);
    assert_eq!(
        names(s.app.get_edit_in_apps()),
        ["gimp", "pureraw", "photoai"]
    );
    assert_eq!(enabled(&s.app), [true, false, false]);
    teardown(s);
}

/// The frame menu's entries titled `msgid`, with the menu up over the
/// strip's cell `cell` by a right-click, as the user opens it.
fn menu_items_at(app: &App, cell: usize, msgid: &str) -> usize {
    let position = slint::LogicalPosition::new(strip_cell(app, cell).0, strip_cell(app, cell).1);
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
    assert!(app.get_menu_up());
    let n = crate::testing::count_menu_entries(app, msgid);
    crate::testing::press(app, slint::platform::Key::Escape);
    n
}

/// The menu as the user sees it, a raw's and then a TIFF's: one shape
/// for both, a submenu of the three apps, the TIFF's raw apps greyed.
#[test]
fn the_menu_of_a_tiff_after_a_raw_offers_the_tiff_app() {
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-menu-mixed");
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let files = vec![
        PathBuf::from("/nowhere/IMG_0000.CR3"),
        PathBuf::from("/nowhere/IMG_0001.tif"),
    ];
    let (state, _worker) = state_for(&app, files.clone());
    app.invoke_select(0);
    app.set_busy(false);
    choose_app(&state, &app, &dir, "gimp");
    choose_raw_app(&state, &app, &dir, "pureraw");
    choose_raw_app(&state, &app, &dir, "photoai");
    know_mosaic(
        &state,
        &[&files[0]],
        OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer),
    );
    assert_eq!(menu_items_at(&app, 0, "Edit in"), 1, "a raw: three apps");
    assert_eq!(
        names(app.get_edit_in_apps()),
        ["gimp", "pureraw", "photoai"]
    );
    assert_eq!(enabled(&app), [true, true, true]);
    assert_eq!(
        menu_items_at(&app, 1, "Edit in"),
        1,
        "a TIFF: the same submenu"
    );
    assert_eq!(menu_items_at(&app, 1, "Edit in..."), 0);
    assert_eq!(
        names(app.get_edit_in_apps()),
        ["gimp", "pureraw", "photoai"]
    );
    assert_eq!(enabled(&app), [true, false, false]);
    crate::testing::remove_dir_retry(&dir);
}

/// A raw app that does not start: the status says so, and History notes
/// nothing, since nothing was sent.
#[test]
fn an_app_that_does_not_start_is_not_noted() {
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-raw-fails");
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    state.borrow_mut().current = Some(0);
    let files = state.borrow().files.clone();
    choose_raw_app(&state, &app, &dir, "pureraw");
    let bayer = OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer);
    know_mosaic(&state, &[&files[0]], bayer);
    menu_built(&state, &app, 0);
    WONT_START.with(|w| w.set(Some(0)));
    app.invoke_menu_edit_in(0);
    WONT_START.with(|w| w.set(None));
    assert_eq!(app.get_status(), "pureraw would not start");
    assert!(handed_records(&state, 0).is_empty());
    assert!(
        state
            .borrow()
            .work
            .edit_in
            .handed
            .lock()
            .unwrap()
            .is_empty()
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A hand-over split into three launches whose second will not start:
/// the first launch's frame is noted in History and the others are not,
/// and the status line says how many went.
#[test]
fn a_split_hand_over_that_fails_notes_what_went() {
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-raw-split-fails");
    let app = window(3);
    let (state, _worker) = state_for(&app, folder(3));
    let files = state.borrow().files.clone();
    let pureraw = choose_raw_app(&state, &app, &dir, "pureraw");
    let bayer = OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer);
    know_mosaic(&state, &[&files[0], &files[1], &files[2]], bayer);
    let key = state.borrow().key_of(0).unwrap();
    // A word this long around each file leaves room for one a launch.
    let wide = format!(
        "--in={{file}}{}",
        "x".repeat(crate::edit_in::LAUNCH_BYTES / 2)
    );
    let chosen = Offered {
        path: pureraw.clone(),
        name: "pureraw".into(),
        takes: crate::edit_in::Takes::Raw,
        args: vec![wide],
        corrects_lens: true,
    };
    LAUNCHED.with(|l| l.borrow_mut().clear());
    WONT_START.with(|w| w.set(Some(1)));
    hand_raws(&state, &app, &key, &[0, 1, 2], &chosen);
    WONT_START.with(|w| w.set(None));
    assert_eq!(LAUNCHED.with(|l| l.borrow().len()), 1, "the first started");
    assert_eq!(handed_records(&state, 0).len(), 1);
    assert!(handed_records(&state, 1).is_empty());
    assert!(handed_records(&state, 2).is_empty());
    {
        let st = state.borrow();
        let handed = st.work.edit_in.handed.lock().unwrap();
        let raws: Vec<&Path> = handed
            .iter()
            .flat_map(|h| h.raws.iter().map(|r| r.raw.as_path()))
            .collect();
        assert_eq!(raws, [files[0].as_path()], "awaited: what went");
    }
    assert_eq!(
        app.get_status(),
        "1 raw sent to pureraw; it would not start for the rest"
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A refusal at the press of a raw hand-over says the raw was not sent,
/// not that nothing was exported; the TIFF path's says what it did.
#[test]
fn a_refused_hand_over_says_the_raw_was_not_sent() {
    use crate::panel::browser::OpenMosaic;
    let dir = crate::testing::scratch_dir("edit-in-raw-refused");
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    state.borrow_mut().current = Some(0);
    let files = state.borrow().files.clone();
    choose_raw_app(&state, &app, &dir, "pureraw");
    let bayer = OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer);
    know_mosaic(&state, &[&files[0]], bayer);
    menu_built(&state, &app, 0);
    // The panel still the stand-in's: not the frame's own yet.
    state.borrow_mut().views.panel_stand_in = Some(files[0].clone());
    LAUNCHED.with(|l| l.borrow_mut().clear());
    app.invoke_menu_edit_in(0);
    assert!(LAUNCHED.with(|l| l.borrow().is_empty()));
    let status = app.get_status().to_string();
    assert!(
        status.starts_with("the panel is not ") && status.ends_with(" own yet: not sent"),
        "{status}"
    );
    let key = state.borrow().key_of(0).unwrap();
    assert!(crate::panel::deliver::pressed_frames(&state, &app, &key, &[0]).is_none());
    assert!(
        app.get_status().ends_with(" own yet: nothing is exported"),
        "{}",
        app.get_status()
    );

    // A request dropped, or its frame gone, names the raw for the app.
    let send = crate::rows::Request::Send("pureraw".into());
    assert_eq!(send.the(), "1 raw for pureraw");
    assert_eq!(send.counted(2), "2 raws for pureraw");
    assert_eq!(send.not_applied(1), "not sent");
    assert_eq!(send.not_applied(2), "not sent");
    crate::testing::remove_dir_retry(&dir);
}

/// What is typed in a row's field is kept however it is left: the sheet
/// closed, Escape, or another field.
#[test]
fn what_is_typed_is_kept_however_the_field_is_left() {
    for how in ["close", "escape", "field"] {
        let dir = crate::testing::scratch_dir(&format!("edit-in-typed-{how}"));
        let file = dir.join("settings.json");
        let app = window(1);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 2400.0));
        let (state, _worker) = state_for(&app, folder(1));
        state.borrow_mut().window.settings_file = Some(file.clone());
        choose_app(&state, &app, &dir, "aaa");
        app.set_settings_open(true);
        app.set_settings_category("Export".into());
        crate::testing::press(&app, slint::platform::Key::Shift);
        let click = |id: &str| {
            let (at, size) = crate::testing::by_id(&app, id);
            let position =
                slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
            let button = PointerEventButton::Left;
            for event in [
                WindowEvent::PointerMoved { position },
                WindowEvent::PointerPressed { position, button },
                WindowEvent::PointerReleased { position, button },
            ] {
                app.window().dispatch_event(event);
            }
        };
        click("SettingsSheet::edit-in-args-field");
        for c in ["-", "x"] {
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: c.into() });
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text: c.into() });
        }
        match how {
            "close" => app.set_settings_open(false),
            "escape" => crate::testing::press(&app, slint::platform::Key::Escape),
            _ => click("SettingsSheet::edit-in-name-field"),
        }
        crate::testing::press(&app, slint::platform::Key::Shift);
        let written = crate::settings::Settings::load_from(&file).edit_in;
        assert_eq!(written[0].args.as_deref(), Some("-x"), "{how}");
        crate::testing::remove_dir_retry(&dir);
    }
}

/// A file a raw tool wrote, taken: its first sidecar starts from the
/// raw's edit less what the tool did, it is listed, and it goes on top
/// of the raw's stack; a sidecar it has already is never written over.
#[test]
fn a_tool_s_file_starts_from_the_raw_s_edit_on_top_of_its_stack() {
    let mut s = setup("tool-result");
    s.state.borrow_mut().window.write_sidecars = true;
    let mut sent = Edit::default();
    sent.light.exposure = 0.75;
    sent.noise.enabled = true;
    sent.sharpen.enabled = true;
    sent.lens.enabled = true;
    sent.lift = Some(2.0);
    let found = |file: &Path, raw: &Path, sent: &Edit| crate::tool_results::Found {
        file: file.to_path_buf(),
        file_hash: Some(greycard_library::hash_file(file).unwrap()),
        raw: raw.to_path_buf(),
        raw_hash: Some(greycard_library::hash_file(raw).unwrap()),
        version: None,
        sent: sent.clone(),
        turn: 1,
        app: "DxO PureRAW 6".into(),
        corrects_lens: true,
        again: None,
    };
    let out = s.files[1].with_file_name("x1-DxO.tif");
    write_level(&out, 40);
    s.writer.index_file(&out).unwrap();
    result_taken(&s.state, &s.app, &s.worker, found(&out, &s.files[1], &sent));
    assert_eq!(s.app.get_status(), "x1-DxO.tif back from DxO PureRAW 6");
    land_sent(&s.state, &s.app, &s.worker);
    assert_eq!(
        rows(&s.app),
        ["x0.tif", "x1-DxO.tif [1/2]", "x1.tif [2/2]", "x2.tif"],
        "on top of the raw"
    );
    let written = Sidecar::load_as_file(&out).unwrap().expect("its sidecar");
    let edit = written.current();
    assert_eq!(written.turn, 1, "turned as the raw stood");
    assert_eq!(edit.light.exposure, 0.75);
    assert_eq!(edit.lift, Some(2.0), "a DR400 frame's lift");
    assert!(!edit.noise.enabled && !edit.sharpen.enabled && !edit.lens.enabled);

    // One with a sidecar of its own keeps it.
    let other = s.files[2].with_file_name("x2-DxO.tif");
    write_level(&other, 41);
    let mut own = Edit::default();
    own.light.exposure = -1.5;
    let mut kept = Sidecar::default();
    kept.record(own);
    kept.save(&other).unwrap();
    let before = std::fs::read(Sidecar::path_for(&other)).unwrap();
    s.writer.index_file(&other).unwrap();
    result_taken(
        &s.state,
        &s.app,
        &s.worker,
        found(&other, &s.files[2], &sent),
    );
    land_sent(&s.state, &s.app, &s.worker);
    assert_eq!(std::fs::read(Sidecar::path_for(&other)).unwrap(), before);
    teardown(s);
}

/// What this session exports while a raw tool's files are awaited, or on
/// their way to being, is never one of them; nothing is kept otherwise,
/// since what was written before a hand-over was there at it.
#[test]
fn an_export_is_noted_while_a_tool_is_awaited() {
    let dir = crate::testing::scratch_dir("edit-in-written");
    let app = window(2);
    let (state, _worker) = state_for(&app, folder(2));
    let path = |n: &str| PathBuf::from(format!("/nowhere/IMG_0001-{n}.tif"));
    let kept = || {
        let written = st_written(&state);
        let mut paths: Vec<PathBuf> = written.lock().unwrap().paths.iter().cloned().collect();
        paths.sort();
        paths
    };
    wrote(&state.borrow(), &path("before"));
    assert!(kept().is_empty(), "nothing awaited");
    // Handed over, through the export's own landing.
    choose_raw_app(&state, &app, &dir, "pureraw");
    let files = state.borrow().files.clone();
    let bayer = crate::panel::browser::OpenMosaic::Known(greycard_core::raw::Mosaic::Bayer);
    know_mosaic(&state, &[&files[0]], bayer);
    state.borrow_mut().current = Some(0);
    menu_built(&state, &app, 0);
    app.invoke_menu_edit_in(0);
    wrote(&state.borrow(), &path("a"));
    assert_eq!(kept(), [path("a")], "on its way to the thread");
    // The thread has it, then awaits it no more.
    st_written(&state).lock().unwrap().settle(1, Some(true));
    wrote(&state.borrow(), &path("b"));
    assert_eq!(kept(), [path("a"), path("b")]);
    st_written(&state).lock().unwrap().settle(0, Some(false));
    assert!(kept().is_empty(), "let go");
    // A hand-over that does not start leaves nothing noted.
    WONT_START.with(|w| w.set(Some(0)));
    app.invoke_menu_edit_in(0);
    WONT_START.with(|w| w.set(None));
    wrote(&state.borrow(), &path("c"));
    assert!(kept().is_empty());
    crate::testing::remove_dir_retry(&dir);
}

/// An export a set writes is noted through its own landing.
#[test]
fn an_export_is_noted_as_written_here() {
    let dir = crate::testing::scratch_dir("edit-in-written");
    let app = window(2);
    let (state, _worker) = state_for(&app, folder(2));
    state.borrow_mut().current = Some(1);
    choose_app(&state, &app, &dir, "gimp");
    st_written(&state).lock().unwrap().settle(0, Some(true));
    app.invoke_menu_edit_in(0);
    let set = state.borrow().work.exporting.clone().expect("the set");
    let path = PathBuf::from("/nowhere/IMG_0001-edit.tif");
    let source = state.borrow().files[1].clone();
    crate::panel::deliver::deliver(
        &app,
        Outcome::SetFrameDone {
            set,
            index: 0,
            source,
            edit: Edit::default(),
            version: None,
            done: queue::Done::Exported {
                path: path.clone(),
                seconds: 1.0,
                note: None,
                left_out: Vec::new(),
                proof: Default::default(),
            },
        },
    );
    assert!(
        state
            .borrow()
            .work
            .edit_in
            .written
            .lock()
            .unwrap()
            .paths
            .contains(&path)
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A file the user developed before it was taken keeps what they did;
/// one whose sidecar cannot be written holds the edit in memory.
#[test]
fn a_tool_s_file_never_loses_an_edit() {
    let mut s = setup("tool-result-kept");
    let outs = [
        s.files[1].with_file_name("x1-DxO.tif"),
        s.files[2].with_file_name("x2-DxO.tif"),
    ];
    for (i, out) in outs.iter().enumerate() {
        write_level(out, 40 + i as u16);
        s.writer.index_file(out).unwrap();
    }
    crate::roots::refresh_view(&s.state, &s.app, &s.worker);
    land_sent(&s.state, &s.app, &s.worker);
    {
        let mut st = s.state.borrow_mut();
        st.window.write_sidecars = true;
        let at = st.file_by_path(&outs[0]).expect("listed");
        let mut mine = Edit::default();
        mine.light.exposure = 2.0;
        st.sidecars[at].record(mine);
        if let Some(row) = st.from_row.get_mut(at) {
            row.read = true;
        }
    }
    let mut sent = Edit::default();
    sent.light.exposure = 0.75;
    let found = |file: &Path, raw: &Path| crate::tool_results::Found {
        file: file.to_path_buf(),
        file_hash: Some(greycard_library::hash_file(file).unwrap()),
        raw: raw.to_path_buf(),
        raw_hash: Some(greycard_library::hash_file(raw).unwrap()),
        version: None,
        sent: sent.clone(),
        turn: 3,
        app: "x".into(),
        corrects_lens: true,
        again: None,
    };
    result_taken(&s.state, &s.app, &s.worker, found(&outs[0], &s.files[1]));
    {
        let st = s.state.borrow();
        let at = st.file_by_path(&outs[0]).unwrap();
        assert_eq!(st.sidecars[at].current().light.exposure, 2.0);
    }
    assert!(Sidecar::find(&outs[0]).is_none(), "nothing written over it");
    // A session that writes no sidecars holds the edit in memory.
    {
        let mut st = s.state.borrow_mut();
        st.window.write_sidecars = false;
        let at = st.file_by_path(&outs[1]).unwrap();
        if let Some(row) = st.from_row.get_mut(at) {
            row.read = true;
        }
    }
    result_taken(&s.state, &s.app, &s.worker, found(&outs[1], &s.files[2]));
    {
        let st = s.state.borrow();
        let at = st.file_by_path(&outs[1]).unwrap();
        let held = st
            .work
            .merge_edits
            .get(&outs[1])
            .map(|e| e.edit.light.exposure);
        let shown = st.sidecars[at].current().light.exposure;
        assert!(held == Some(0.75) || shown == 0.75, "{held:?} {shown}");
        if held.is_none() {
            assert_eq!(st.sidecars[at].turn, 3);
        }
    }
    teardown(s);
}
