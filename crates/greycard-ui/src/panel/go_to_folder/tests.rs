use std::path::{Path, PathBuf};
use std::rc::Rc;

use greycard_edit::{Edit, Sidecar};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, Model};

use crate::roots::{View, land_sent, open_view};
use crate::testing::{scratch_dir, state_for, window};
use crate::worker::Worker;
use crate::{App, FilterState, Shared};

/// A root of two folders, one and two, of x, y and z each, indexed;
/// with `version`, two/y.tif's sidecar holds a version, Warm.
struct Setup {
    dir: PathBuf,
    root: PathBuf,
    files: Vec<PathBuf>,
    warm: Option<String>,
    app: App,
    state: Rc<Shared>,
    worker: Rc<Worker>,
}

fn setup(what: &str, version: bool) -> Setup {
    use greycard_library::fixture::{A7, R5, R6, write_frame};
    let dir = scratch_dir(&format!("go-to-folder-{what}"));
    // Canonical already; the callers remove it.
    let dir = dir.keep();
    let root = dir.join("photos");
    let mut files = Vec::new();
    for (k, name) in ["one", "two"].into_iter().enumerate() {
        let folder = root.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        for (i, n) in ["x.tif", "y.tif", "z.tif"].iter().enumerate() {
            let p = folder.join(n);
            write_frame(&p, [&R5, &R6, &A7][i], (k * 3 + i) as u16 + 1);
            files.push(p);
        }
    }
    let warm = version.then(|| {
        let mut s = Sidecar {
            line: greycard_edit::Line::of(Edit::for_picture(), 0).unwrap(),
            ..Sidecar::default()
        };
        let id = s.new_version(None, Some("Warm")).unwrap();
        s.line_mut(Some(&id)).unwrap().record({
            let mut e = Edit::for_picture();
            e.light.exposure = 0.6;
            e
        });
        s.save(&files[4]).unwrap();
        id
    });
    let db = dir.join("index").join("library.sqlite");
    greycard_library::Library::open(&db)
        .unwrap()
        .index_tree(&root, &mut |_| {})
        .unwrap();
    let app = window(0);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = state_for(&app, Vec::new());
    {
        let mut st = state.borrow_mut();
        st.launch.setup_ran = true;
        // The sidecars read, for the version's.
        st.window.write_sidecars = version;
        st.views.index_reader = Some(greycard_library::Library::open_read_only(&db).unwrap());
        st.views.sort = crate::sort::Kept::by_name();
        st.views.library.roots.add(&root).unwrap();
        let collections = dir.join(crate::collections::DIR);
        st.views.collections.dir = Some(collections.clone());
        st.views.stacks =
            crate::stacks::Store::load(greycard_library::stacks::dir_in(&collections));
    }
    Setup {
        dir,
        root,
        files,
        warm,
        app,
        state,
        worker,
    }
}

fn teardown(s: Setup) {
    let Setup {
        dir,
        app,
        state,
        worker,
        ..
    } = s;
    drop(app);
    drop(worker);
    crate::testing::remove_scratch(state, &dir);
}

fn view(s: &Setup, v: View) {
    open_view(&s.state, &s.app, &s.worker, v);
    land_sent(&s.state, &s.app, &s.worker);
}

/// The cell of `path`, its version `version`, in the list as it is.
fn cell(s: &Setup, path: &Path, version: Option<&str>) -> usize {
    let st = s.state.borrow();
    let f = st.file_by_path(path).expect("listed");
    st.cell_of(f, version).expect("a cell")
}

fn row(s: &Setup, c: usize) -> i32 {
    crate::panel::browser::row_of(&s.state.borrow(), c).expect("shown") as i32
}

/// A collection of the cells `cells` of the list as it is: its id.
fn collect(s: &Setup, cells: &[usize]) -> String {
    let mut st = s.state.borrow_mut();
    let frames = crate::panel::collections::frames_of(&st, cells);
    let mut c = crate::collections::Collection::new("picks");
    c.add(&frames);
    let id = c.id.clone();
    st.views.collections.list.push(c);
    st.views.collections.save(&id);
    id
}

/// The frame on screen: its path and its version.
fn on_screen(s: &Setup) -> (PathBuf, Option<String>) {
    let st = s.state.borrow();
    let c = st.current.expect("a frame on screen");
    (
        st.path_at(c).unwrap().clone(),
        st.version_of(c).map(str::to_string),
    )
}

/// The menu opened over browser row `row` (-1: the viewport), and Go
/// to folder chosen from it; the open it sent, landed.
fn go_to(s: &Setup, row: i32) {
    s.app.invoke_frame_menu_asked(row);
    assert!(s.app.get_menu_go_to_folder(), "offered");
    s.app.invoke_menu_go_to_folder_asked();
    land_sent(&s.state, &s.app, &s.worker);
}

/// From a collection, with two of its frames chosen, the one the menu
/// was opened over: its folder opened as the tree opens it, the frame
/// chosen there, the grid still the grid, and Back the collection.
#[test]
fn from_a_collection_to_the_frames_folder_with_it_chosen() {
    let s = setup("collection", false);
    view(&s, View::Roots(None));
    let (y1, z2) = (s.files[1].clone(), s.files[5].clone());
    let at = [cell(&s, &y1, None), cell(&s, &z2, None)];
    let id = collect(&s, &at);
    view(&s, View::Collection { id: id.clone() });
    s.app.set_grid_open(true);
    let (cy, cz) = (cell(&s, &y1, None), cell(&s, &z2, None));
    s.app.invoke_select(row(&s, cz));
    s.state.borrow_mut().views.picked = vec![cy, cz];
    // The menu over one/y, inside the set: the set stands, z on screen.
    go_to(&s, row(&s, cy));
    {
        let st = s.state.borrow();
        let one = s.root.join("one");
        assert_eq!(st.views.view, crate::tree::view_for(&s.root, &one, false));
        assert_eq!(st.views.recent.open.as_deref(), Some(one.as_path()));
        assert_eq!(st.files.len(), 3, "the folder's own frames");
        assert_eq!(
            crate::panel::browser::chosen_frames(&st),
            [st.current.unwrap()]
        );
    }
    assert_eq!(on_screen(&s).0, y1, "the frame under the pointer");
    assert!(s.app.get_grid_open(), "the grid stays");
    let marked: Vec<String> = s
        .app
        .get_folder_tree()
        .iter()
        .filter(|r| r.open)
        .map(|r| r.name.to_string())
        .collect();
    assert_eq!(marked, ["one"], "the tree marks it");
    // The folder is the place shown now: nothing to go to.
    s.app.invoke_frame_menu_asked(-1);
    assert!(!s.app.get_menu_go_to_folder());
    s.app.invoke_visit(true);
    land_sent(&s.state, &s.app, &s.worker);
    assert_eq!(s.state.borrow().views.view, View::Collection { id });
    assert_eq!(on_screen(&s).0, z2, "back on the frame left");
    teardown(s);
}

/// A right-click at a point of the window, the menu left up.
fn right_click(app: &App, (x, y): (f32, f32)) {
    let position = slint::LogicalPosition::new(x, y);
    let button = PointerEventButton::Right;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        app.window().dispatch_event(event);
    }
}

/// Whether the menu up has Go to folder.
fn menu_has_it(app: &App) -> bool {
    let title = crate::i18n::text("Go to folder");
    let has = crate::testing::menu_entries(app)
        .iter()
        .any(|e| e.accessible_label().as_deref() == Some(title.as_str()));
    crate::testing::press(app, slint::platform::Key::Escape);
    has
}

/// In the folder itself the menu leaves it out; over every root and
/// over a folder shown with those under it it is offered, and the
/// switch stays as it is: on, the frame's folder opens with those
/// under it, and is then the place shown.
#[test]
fn the_item_is_left_out_in_the_frames_own_folder() {
    let s = setup("own", false);
    let two = s.root.join("two");
    view(&s, crate::tree::view_for(&s.root, &two, false));
    s.app.invoke_select(1);
    right_click(&s.app, crate::testing::strip_cell(&s.app, 1));
    assert!(!s.app.get_menu_go_to_folder());
    assert!(!menu_has_it(&s.app), "not in the menu");
    view(&s, View::Roots(None));
    s.app.invoke_select(4);
    right_click(&s.app, crate::testing::strip_cell(&s.app, 4));
    assert!(s.app.get_menu_go_to_folder());
    assert!(menu_has_it(&s.app), "in the menu");

    // With the switch on, the root with those under it.
    s.state.borrow_mut().views.tree.subfolders = true;
    s.app.set_folder_tree_subfolders(true);
    view(&s, View::Roots(Some(s.root.clone())));
    let c = cell(&s, &s.files[4], None);
    go_to(&s, row(&s, c));
    assert_eq!(
        s.state.borrow().views.view,
        crate::tree::view_for(&s.root, &two, true)
    );
    assert!(
        s.state.borrow().views.tree.subfolders,
        "the switch as it was"
    );
    assert_eq!(on_screen(&s).0, s.files[4]);
    s.app.invoke_frame_menu_asked(-1);
    assert!(!s.app.get_menu_go_to_folder(), "the place shown");
    teardown(s);
}

/// A filter that leaves the frame in sight stays, as a folder's click
/// keeps it; one that hides it (the frame on screen that a filter
/// turned away, from the viewport's menu) is cleared, and the frame is
/// chosen in its folder.
#[test]
fn a_filter_hiding_the_frame_is_cleared_and_one_showing_it_kept() {
    let s = setup("filter", false);
    view(&s, View::Roots(None));
    let at: Vec<usize> = s.files[3..].iter().map(|f| cell(&s, f, None)).collect();
    let id = collect(&s, &at);
    let set_filter = |text: &str| {
        s.state.borrow_mut().views.filter.text = text.into();
        s.app.global::<FilterState>().set_text(text.into());
        crate::panel::cull::apply_filter(&s.state, &s.app);
    };
    view(&s, View::Collection { id: id.clone() });
    set_filter("y.tif");
    let y = cell(&s, &s.files[4], None);
    s.app.invoke_select(row(&s, y));
    go_to(&s, row(&s, y));
    {
        let st = s.state.borrow();
        assert_eq!(st.views.filter.text, "y.tif", "kept");
        assert_eq!(st.views.shown.len(), 1);
    }
    assert_eq!(on_screen(&s).0, s.files[4]);

    view(&s, View::Collection { id });
    s.app.invoke_select(row(&s, cell(&s, &s.files[4], None)));
    set_filter("nothing-is-called-this");
    assert!(s.state.borrow().views.shown.is_empty());
    assert_eq!(on_screen(&s).0, s.files[4], "on screen, hidden");
    go_to(&s, -1);
    {
        let st = s.state.borrow();
        assert!(st.views.filter.is_empty(), "cleared");
        assert_eq!(st.views.shown.len(), 3);
        assert_eq!(
            st.views.view,
            crate::tree::view_for(&s.root, &s.root.join("two"), false)
        );
    }
    assert_eq!(s.app.global::<FilterState>().get_text(), "");
    assert_eq!(on_screen(&s).0, s.files[4]);
    teardown(s);
}

/// A virtual copy in a collection goes to its file's folder, the copy
/// chosen there and not the file's own frame.
#[test]
fn a_virtual_copy_is_chosen_in_its_files_folder() {
    let s = setup("version", true);
    let warm = s.warm.clone().unwrap();
    view(&s, View::Roots(None));
    let c = cell(&s, &s.files[4], Some(&warm));
    let id = collect(&s, &[c]);
    view(&s, View::Collection { id });
    assert_eq!(s.state.borrow().cells.len(), 1);
    s.app.invoke_select(0);
    go_to(&s, 0);
    assert_eq!(s.state.borrow().cells.len(), 4, "x, y and Warm, z");
    assert_eq!(on_screen(&s), (s.files[4].clone(), Some(warm)));
    teardown(s);
}

/// A frame a closed stack hides in its folder: the stack opened, the
/// frame on screen.
#[test]
fn a_frame_behind_a_closed_stacks_top_opens_the_stack() {
    let s = setup("stack", false);
    let two = s.root.join("two");
    view(&s, crate::tree::view_for(&s.root, &two, false));
    let cells: Vec<usize> = s.files[3..].iter().map(|f| cell(&s, f, None)).collect();
    let id = collect(&s, &cells[1..2]);
    s.app.invoke_select(row(&s, cells[0]));
    s.state.borrow_mut().views.picked = cells.clone();
    s.app.invoke_stack_make();
    assert_eq!(s.state.borrow().views.shown.len(), 1, "closed, x on top");
    view(&s, View::Collection { id });
    s.app.invoke_select(0);
    go_to(&s, 0);
    {
        let st = s.state.borrow();
        assert_eq!(st.views.shown.len(), 3, "the stack open");
        assert!(st.views.stacks_listed.iter().all(|l| l.open));
    }
    assert_eq!(on_screen(&s).0, s.files[4]);
    teardown(s);
}

/// Files from two folders under no root: a frame of one goes to its
/// folder read from the disk, all of it listed and the frame chosen.
/// The other's folder gone: the open is sent off the window's thread,
/// the window changes nothing until it lands, and then says so and
/// keeps the list.
#[test]
fn a_folder_under_no_root_opens_from_the_disk_and_one_gone_is_said() {
    let dir = scratch_dir("go-to-folder-disk");
    let dir = dunce::canonicalize(&dir).unwrap();
    let (a, b) = (dir.join("a"), dir.join("b"));
    let mut shot = Vec::new();
    for (d, n) in [(&a, 3), (&b, 1)] {
        std::fs::create_dir_all(d).unwrap();
        for i in 0..n {
            let f = d.join(format!("{i}.tif"));
            std::fs::write(&f, b"").unwrap();
            shot.push(f);
        }
    }
    let app = window(0);
    let (state, worker) = state_for(&app, Vec::new());
    state.borrow_mut().launch.setup_ran = true;
    let given = vec![shot[1].clone(), shot[3].clone()];
    let open_given = || {
        crate::panel::browser::open_paths(&state, &app, &worker, &given);
        land_sent(&state, &app, &worker);
        let mut files = state.borrow().files.clone();
        files.sort();
        assert_eq!(files, given);
    };
    // The browser's row of `f`.
    let row_of = |f: &PathBuf| {
        let st = state.borrow();
        let i = st.file_by_path(f).expect("listed");
        crate::panel::browser::row_of(&st, i).expect("shown") as i32
    };
    open_given();
    app.invoke_frame_menu_asked(row_of(&shot[1]));
    assert!(app.get_menu_go_to_folder(), "files of two folders");
    app.invoke_menu_go_to_folder_asked();
    land_sent(&state, &app, &worker);
    {
        let st = state.borrow();
        assert_eq!(st.views.view, View::Folder);
        assert_eq!(st.views.recent.open.as_deref(), Some(a.as_path()));
        assert_eq!(st.files, shot[..3]);
        assert_eq!(crate::panel::visited::frame_of(&st), Some(shot[1].clone()));
    }

    open_given();
    crate::testing::remove_dir_retry(&b);
    let before = state.borrow().files.clone();
    app.invoke_frame_menu_asked(row_of(&shot[3]));
    assert!(app.get_menu_go_to_folder());
    app.invoke_menu_go_to_folder_asked();
    assert_eq!(
        crate::roots::sent_reads(),
        1,
        "sent off the window's thread"
    );
    assert_eq!(state.borrow().files, before, "nothing changed meanwhile");
    land_sent(&state, &app, &worker);
    {
        let st = state.borrow();
        assert_eq!(st.files, before, "the list kept");
        assert_eq!(crate::panel::visited::frame_of(&st), Some(shot[3].clone()));
    }
    assert!(!app.get_status().is_empty(), "said");
    drop(worker);
    crate::testing::remove_scratch(state, &dir);
}
