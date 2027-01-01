use std::cell::RefCell;
use std::rc::Rc;

use slint::platform::WindowEvent;
use slint::{ComponentHandle, ModelRc};

use crate::worker::Worker;
use crate::{App, Shared, State, Thumb, grid, install_callbacks};

mod by_label;

// The helpers the render crate's tests share with these.
pub(crate) use greycard_engine::testing::{Scratch, linear_dng, monochrome_dng, scratch_dir};
pub(crate) use greycard_render::testing::{bar_png, remove_dir_retry};

thread_local! {
    /// The look folder a test's removal or rename works on, in place of
    /// the user's (`panel::look_remove::store`).
    pub(crate) static LOOK_STORE: RefCell<Option<std::path::PathBuf>> =
        const { RefCell::new(None) };
}

thread_local! {
    /// The profile directory a test reads in place of the one its
    /// process has, as [`LOOK_STORE`] is for the looks.
    pub(crate) static PROFILE_STORE: RefCell<Option<std::path::PathBuf>> =
        const { RefCell::new(None) };
}

/// A look folder of the test's own under the build folder, with the
/// window's looks off its thread, and both put back as it goes.
pub(crate) struct LooksHere(pub(crate) Scratch);

impl LooksHere {
    pub(crate) fn new(what: &str) -> LooksHere {
        let at = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/scratch")
            .join(format!("looks-{what}-{}", std::process::id()));
        std::fs::create_dir_all(at.join("looks")).unwrap();
        let here = LooksHere(Scratch::at(at));
        LOOK_STORE.with(|s| *s.borrow_mut() = Some(here.dir()));
        crate::panel::assets::OFF_THREAD.set(true);
        here
    }

    pub(crate) fn dir(&self) -> std::path::PathBuf {
        self.0.join("looks")
    }

    pub(crate) fn put(&self, name: &str) {
        let path = self.dir().join(format!("{name}.cube"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            "LUT_3D_SIZE 2\n".to_string() + &"0.5 0.5 0.5\n".repeat(8),
        )
        .unwrap();
    }

    /// Until a walk begun after `asked` is done; its answer is then
    /// taken in as the event loop would. `asked` is from after the test
    /// changed the folder and before it asked for the walk: one out
    /// since before may have caught the change half made, and what it
    /// found is another listing too, so a new one is no sign.
    pub(crate) fn come(&self, state: &Rc<Shared>, app: &App, asked: std::time::Instant) {
        self.walked(asked);
        crate::panel::assets::looks_came(&mut state.borrow_mut(), app);
    }

    /// A walk from before, done and held behind the window's back: what
    /// one that was out while the test changed the folder may leave, its
    /// answer not taken in.
    pub(crate) fn walk_out(&self) {
        let dir = self.dir();
        std::thread::spawn(move || greycard_edit_io::looks::refresh_in(&dir))
            .join()
            .unwrap();
    }

    /// Until a walk begun after `asked` is done.
    pub(crate) fn walked(&self, asked: std::time::Instant) {
        while !greycard_edit_io::looks::walked_since(&self.dir(), asked) {
            assert!(asked.elapsed().as_secs() < 60, "no walk came");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

impl Drop for LooksHere {
    fn drop(&mut self) {
        crate::panel::assets::OFF_THREAD.set(false);
        LOOK_STORE.with(|s| *s.borrow_mut() = None);
    }
}

/// The windows a test's thread has shown, hidden as the thread ends.
/// A shown window is held by the backend, and with it every callback
/// and the state and worker they hold, so none would drop: each
/// test's worker and culling threads would then sleep on for the rest
/// of the run, and macOS caps a process's threads well short of the
/// suite's thousand and more workers.
struct Shown(Vec<slint::Weak<App>>);

impl Drop for Shown {
    fn drop(&mut self) {
        for weak in self.0.drain(..) {
            // Run as the thread's locals are torn down, some of them
            // perhaps gone already: a panic here, in the hide or in the
            // drops of the App and all it holds, would abort the whole
            // run rather than fail one test. So the App is upgraded and
            // dropped inside the catch.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                if let Some(app) = weak.upgrade() {
                    let _ = app.hide();
                }
            }));
        }
    }
}

thread_local! {
    static SHOWN: RefCell<Shown> = const { RefCell::new(Shown(Vec::new())) };
}

/// The off-card checks a test's, before any test of this process runs,
/// whichever runs and whether it opens a window: no test reads the
/// user's model store, ONNX Runtime, or an adapter for them
/// (`greycard_ai::runtime::off_card_for_tests`). A constructor the
/// system loader runs at the test binary's start, as the `ctor` crate
/// makes one; only the test binary has it, so a binary keeps the real
/// path.
#[used]
#[cfg_attr(
    any(target_os = "linux", target_os = "android", target_os = "freebsd"),
    unsafe(link_section = ".init_array")
)]
#[cfg_attr(
    target_vendor = "apple",
    unsafe(link_section = "__DATA,__mod_init_func")
)]
#[cfg_attr(windows, unsafe(link_section = ".CRT$XCU"))]
static OFF_CARD_FOR_TESTS: extern "C" fn() = {
    extern "C" fn off_card_for_tests() {
        greycard_ai::runtime::off_card_for_tests();
    }
    off_card_for_tests
};

/// Whether the process start ran [`OFF_CARD_FOR_TESTS`].
#[test]
fn every_test_of_this_binary_starts_with_the_off_card_checks_a_tests() {
    assert!(greycard_ai::runtime::off_card_is_for_tests());
}

/// The testing backend, on a thread that has none yet: once a
/// thread, whether the tests run one at a time or all at once, since
/// the backend is a thread's own and setting it twice panics.
pub(crate) fn backend() {
    BACKEND.with(|set| {
        if !set.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
    });
}

thread_local! {
    static BACKEND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`backend`] with Slint's software renderer in it, so the window can
/// be drawn (`Window::take_snapshot`), for a test that captures what a
/// drag shows: first on its thread, ahead of [`window`].
pub(crate) fn drawing_backend() {
    BACKEND.with(|set| {
        assert!(
            !set.replace(true),
            "a backend is already set on this thread"
        );
        slint::platform::set_platform(Box::new(i_slint_backend_testing::TestingBackend::new(
            i_slint_backend_testing::TestingBackendOptions {
                mock_time: true,
                threading: false,
                renderer_name: Some("software".into()),
            },
        )))
        .expect("no platform yet on this thread");
    });
}

/// A screen the window is drawn on as winit draws it: at a refresh, when
/// something shown has changed or what was drawn last is animated. For a
/// test that counts the drawings; its clock is its own. First on its
/// thread, ahead of [`window`], which then opens on it.
pub(crate) struct Screen {
    window: Rc<Drawn>,
    now: Rc<std::cell::Cell<std::time::Duration>>,
    picture: Vec<u8>,
}

/// The window of a [`Screen`]: it keeps that it was asked to draw, and
/// draws with the testing backend's software renderer.
struct Drawn {
    window: slint::Window,
    /// The testing backend's own window, for its renderer.
    with: Rc<dyn slint::platform::WindowAdapter>,
    asked: std::cell::Cell<bool>,
}

impl slint::platform::WindowAdapter for Drawn {
    fn window(&self) -> &slint::Window {
        &self.window
    }
    fn size(&self) -> slint::PhysicalSize {
        Screen::SIZE
    }
    fn renderer(&self) -> &dyn slint::platform::Renderer {
        self.with.renderer()
    }
    fn request_redraw(&self) {
        self.asked.set(true);
    }
}

impl Screen {
    const SIZE: slint::PhysicalSize = slint::PhysicalSize {
        width: 1280,
        height: 800,
    };

    pub(crate) fn new() -> Screen {
        struct Backend(Rc<Drawn>, Rc<std::cell::Cell<std::time::Duration>>);
        impl slint::platform::Platform for Backend {
            fn create_window_adapter(
                &self,
            ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
                Ok(self.0.clone())
            }
            fn duration_since_start(&self) -> std::time::Duration {
                self.1.get()
            }
        }
        BACKEND.with(|set| {
            assert!(
                !set.replace(true),
                "a backend is already set on this thread"
            );
        });
        let with = slint::platform::Platform::create_window_adapter(
            &i_slint_backend_testing::TestingBackend::new(
                i_slint_backend_testing::TestingBackendOptions {
                    mock_time: true,
                    threading: false,
                    renderer_name: Some("software".into()),
                },
            ),
        )
        .expect("the software renderer");
        let window = Rc::new_cyclic(|w: &std::rc::Weak<Drawn>| Drawn {
            window: slint::Window::new(w.clone()),
            with,
            asked: Default::default(),
        });
        let now = Rc::new(std::cell::Cell::default());
        slint::platform::set_platform(Box::new(Backend(window.clone(), now.clone())))
            .expect("no platform yet on this thread");
        window.window.dispatch_event(WindowEvent::Resized {
            size: Self::SIZE.to_logical(1.0),
        });
        Screen {
            window,
            now,
            picture: Vec::new(),
        }
    }

    /// The screen on by `ms`, refreshed a hundred times a second: how
    /// many of the refreshes drew the window.
    pub(crate) fn drawn_over(&mut self, ms: u64) -> usize {
        let mut drawn = 0;
        for _ in 0..ms / 10 {
            self.now
                .set(self.now.get() + std::time::Duration::from_millis(10));
            slint::platform::update_timers_and_animations();
            if self.window.asked.replace(false) {
                drawn += 1;
                let shot = self.window.window.take_snapshot().expect("drawn");
                self.picture = shot.as_bytes().to_vec();
            }
            if self.window.window.has_active_animations() {
                self.window.window.request_redraw();
            }
        }
        drawn
    }

    /// The window as last drawn.
    pub(crate) fn picture(&self) -> &[u8] {
        &self.picture
    }
}

/// Enter Cull, or leave it to Develop when already active. From the grid,
/// switches to Library's Cull loupe just as `cull-asked` does.
pub(crate) fn cull_toggled(app: &App) {
    let library = app.get_grid_open() && !app.get_lightbox();
    if !library && app.get_cull_mode() {
        app.invoke_cull_leave();
        return;
    }
    if library && app.get_selected() >= 0 {
        app.set_grid_open(false);
    }
    app.invoke_cull_asked();
}

/// Height of the top bar above the window body.
pub(crate) const TOP_BAR: f32 = 40.0;

/// Height of Library's toolbar with no filter section open.
pub(crate) const LIBRARY_BAR: f32 = 40.0;

/// Height of the filmstrip header bar.
pub(crate) const STRIP_BAR: f32 = 34.0;

/// An App with a folder of eleven frames on it, shown and
/// focused, on a backend that opens no window.
pub(crate) fn window(count: usize) -> App {
    backend();
    // A camera profile directory of the tests' own, never the user's.
    greycard_edit_io::profiles::use_store(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
        format!("../../target/scratch/profiles-{}", std::process::id()),
    ));
    let app = App::new().expect("the window builds");
    // The window's menus shut as the app's do, a test with no state
    // of its own among them.
    crate::panel::pop_menu::install(&app);
    crate::panel::wire_globals(&app);
    // Hide the drawn menu bar in tests so layout coordinates match macOS/Windows.
    // Menu shortcuts are still matched by Slint.
    app.set_menu_bar_drawn(false);
    // English, whatever the machine's locale, which Slint would pick
    // for its bundled catalogs on its own. `GREYCARD_TEST_LANG` names a
    // catalog to run the suite in instead: what fails then is a test
    // that finds a control by its words rather than its id, or one
    // whose subject is the words.
    let language = std::env::var("GREYCARD_TEST_LANG").unwrap_or_default();
    slint::select_bundled_translation(&language).expect("the window's catalogs are bundled");
    crate::i18n::select(&language);
    crate::panel::prefs::show_languages(&app, "");
    crate::panel::startup::show_unopened(&app);
    let thumbs: Vec<Thumb> = (0..count)
        .map(|i| Thumb {
            name: format!("f{i:02}.CR3").into(),
            stem: format!("f{i:02}").into(),
            kind: "CR3".into(),
            image: slint::Image::default(),
            ..Default::default()
        })
        .collect();
    crate::cells::set_rows(&app, thumbs);
    // The key table, without which no key does anything.
    crate::keys::install(&app);
    app.on_grid_columns(grid::columns);
    app.on_grid_slack(grid::slack);
    crate::panel::browser::grid_layout(&app);
    crate::panel::browser::strip_layout(&app);
    app.on_grid_tiles_top(grid::tiles_top);
    app.on_grid_common_pitch(grid::common_pitch);
    app.on_elide_name(|name, avail, full| {
        crate::panel::browser::middle_elide_name(name.as_str(), avail, full).into()
    });
    app.on_lightbox_cell(crate::lightbox::cell);
    crate::panel::browser::tile_size(&app);
    // The sections in their first order, as a fresh install has them.
    crate::panel::order::show(&app, &Default::default());
    crate::sidebars::show(&app);
    app.on_tab_panes(crate::panes::tab);
    app.on_bar_length(grid::bar_length);
    app.on_bar_offset(grid::bar_offset);
    app.on_bar_drag(grid::bar_drag);
    app.show().expect("the window shows");
    SHOWN.with(|s| s.borrow_mut().0.push(app.as_weak()));
    app.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    app
}

/// The window's words in the bundled language of `tag`, on both sides
/// (Slint's catalogs and `tr!`), for this test's thread alone, until
/// the guard drops and hands back the suite's language. A thread the
/// test spawns does not inherit it: it reads the suite's language.
pub(crate) fn in_language(tag: &str) -> Language {
    slint::select_bundled_translation(tag).expect("the language is bundled");
    crate::i18n::select_on_this_thread(Some(tag));
    Language
}

/// [`in_language`]'s guard.
pub(crate) struct Language;

impl Drop for Language {
    fn drop(&mut self) {
        let suite = std::env::var("GREYCARD_TEST_LANG").unwrap_or_default();
        // A test that failed has its window gone; the catalogs may be
        // too, and a panic here would hide the failure.
        let _ = slint::select_bundled_translation(&suite);
        crate::i18n::select_on_this_thread(None);
    }
}

/// A press and a release at a point of the window, logical pixels
/// from its top left: what a click on whatever is there does.
pub(crate) fn click(app: &App, x: f32, y: f32) {
    click_with(app, slint::platform::PointerEventButton::Left, x, y);
}

/// [`click`] with another button.
pub(crate) fn click_with(app: &App, button: slint::platform::PointerEventButton, x: f32, y: f32) {
    let position = slint::LogicalPosition::new(x, y);
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        app.window().dispatch_event(event);
    }
}

/// A press at `path[0]`, a move through each point after it, and a
/// release at the last: what dragging across the window, logical
/// pixels from its top left, does. Each point is its own
/// `PointerMoved`, so a caller after a click-versus-drag threshold
/// gets to decide, on the way through, which side of it a step lands.
pub(crate) fn drag(app: &App, path: &[(f32, f32)]) {
    drag_with(app, slint::platform::PointerEventButton::Left, path);
}

/// [`drag`] with another button.
pub(crate) fn drag_with(
    app: &App,
    button: slint::platform::PointerEventButton,
    path: &[(f32, f32)],
) {
    let at = |p: (f32, f32)| slint::LogicalPosition::new(p.0, p.1);
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: at(path[0]),
    });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: at(path[0]),
        button,
    });
    for &p in &path[1..] {
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: at(p) });
    }
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: at(*path.last().unwrap()),
        button,
    });
}

pub(crate) fn press(app: &App, key: impl Into<slint::SharedString>) {
    let text = key.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    // Flush Slint `changed` handlers (used by menu keyboard navigation)
    // without advancing mock time so timers do not fire early.
    slint::platform::update_timers_and_animations();
}

/// A new mask with a Linear in hand on the Masks tab, the next drag
/// placing it, as Shift+M makes one with a Radial.
pub(crate) fn linear_in_hand(app: &App) {
    app.invoke_mask_with("Linear".into());
}

/// `key` pressed with Ctrl held (Cmd on a Mac).
pub(crate) fn press_ctrl(app: &App, key: impl Into<slint::SharedString>) {
    let control = || slint::SharedString::from(slint::platform::Key::Control);
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: control() });
    press(app, key);
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: control() });
}

/// `key` pressed with Shift held.
pub(crate) fn press_shift(app: &App, key: impl Into<slint::SharedString>) {
    let shift = || slint::SharedString::from(slint::platform::Key::Shift);
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: shift() });
    press(app, key);
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift() });
}

/// A state over `files` and a no-op worker, wired to `app` exactly
/// as `run` wires the real one: enough to drive any of the window's
/// callbacks without a picture open or a file on disk.
pub(crate) fn state_for(app: &App, files: Vec<std::path::PathBuf>) -> (Rc<Shared>, Rc<Worker>) {
    let worker = Rc::new(Worker::new(|_| {}));
    (state_with(app, files, worker.clone()), worker)
}

/// A worker whose outcomes the test takes in itself ([`run_set`]).
pub(crate) fn heard_worker() -> (
    Rc<Worker>,
    std::sync::mpsc::Receiver<crate::worker::Outcome>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let worker = Worker::new(move |o| {
        let _ = tx.lock().unwrap().send(o);
    });
    (Rc::new(worker), rx)
}

/// What a [`heard_worker`] says, taken in as the window takes it, each
/// export's record with it, until a set is done: its tally.
pub(crate) fn run_set(
    app: &App,
    heard: &std::sync::mpsc::Receiver<crate::worker::Outcome>,
) -> crate::queue::Tally {
    loop {
        let said = heard
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the worker answers");
        let tally = match &said {
            crate::worker::Outcome::SetDone { tally, .. } => Some(tally.clone()),
            _ => None,
        };
        crate::panel::deliver::deliver(app, said);
        if let Some(tally) = tally {
            return tally;
        }
    }
}

/// [`state_for`] with the caller's worker: one whose outcomes the test
/// takes in itself.
pub(crate) fn state_with(
    app: &App,
    files: Vec<std::path::PathBuf>,
    worker: Rc<Worker>,
) -> Rc<Shared> {
    let state = Rc::new(Shared::new(State::empty(files, app)));
    // Held as read, as a sidecar read holds them: each line with no
    // state carries its frame's lift (`on_disk::lift_unrecorded`).
    {
        let mut st = state.borrow_mut();
        let st = &mut *st;
        for (path, sidecar) in st.files.iter().zip(st.sidecars.iter_mut()) {
            greycard_edit_io::on_disk::lift_unrecorded(
                path,
                sidecar,
                greycard_edit_io::on_disk::Lift::Read,
            );
        }
    }
    // What culling asks of its decode threads, kept for the tests to
    // read; a shipping build keeps none of it.
    state.borrow().culling.prefetch.record();
    app.set_patch_handles(ModelRc::from(state.borrow().develop.patch_handles.clone()));
    install_callbacks(app, state.clone(), worker);
    state
}

/// The current generation's develop landed, a 60x40 picture with
/// `learned` and `fills` its reports, and the status line it leaves.
pub(crate) fn land_develop(
    app: &App,
    state: &Shared,
    learned: crate::worker::LearnedReport,
    fills: crate::worker::FillReport,
) -> String {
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
            seconds: 13.7,
            sharpen: None,
            sources: Vec::new(),
            learned,
            fills,
            settles: false,
        },
    );
    app.get_status().to_string()
}

/// Frame 0 on screen with its open sent, then its file followed to each
/// path of `to` in turn and opened again under each, as the follows do
/// (`browser::reopen_moved`). Every path it had, the first first.
pub(crate) fn open_and_follow(
    st: &mut State,
    app: &App,
    worker: &Worker,
    to: &[&str],
) -> Vec<std::path::PathBuf> {
    st.current = Some(0);
    let first = st.path_of(0).clone();
    st.develop.open_sent = Some((st.develop.generation, (first.clone(), None)));
    let mut paths = vec![first];
    for to in to {
        let to = std::path::PathBuf::from(to);
        st.move_file(0, to.clone());
        assert!(crate::panel::browser::reopen_moved(st, app, worker));
        paths.push(to);
    }
    paths
}

/// A file-less state and a no-op worker: enough to drive the retouch
/// callbacks without a picture open.
pub(crate) fn retouch_state(app: &App) -> (Rc<Shared>, Rc<Worker>) {
    state_for(app, Vec::new())
}

/// A sidecar whose current state waits on a shape nothing can measure
/// (§724), read with no frame to ask: a radial mask placed under no
/// turn, the file turned a quarter by a window that knew the frame's
/// shape (1.5 wide for each unit of its height), and the shape not in
/// the file.
pub(crate) fn waiting_sidecar() -> greycard_edit::Sidecar {
    use greycard_edit::mask::{Component, Mask, Shape};
    let mut s = greycard_edit::Sidecar::default();
    let mut e = greycard_edit::Edit::default();
    e.adjustments.push(greycard_edit::Adjustment {
        id: 1,
        name: "Radial 1".into(),
        mask: Mask {
            components: vec![Component {
                shape: Shape::Radial {
                    center: [0.3, 0.25],
                    radius: [0.2, 0.12],
                    angle: 15.0,
                    feather: 0.5,
                },
                ..Component::default()
            }],
            ..Mask::default()
        },
        ..Default::default()
    });
    s.record(e);
    assert!(s.turn_by(1, Some(1.5)).is_some());
    let mut file: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
    file.as_object_mut().unwrap().remove("shape");
    let s = greycard_edit::Sidecar::from_value(file, &greycard_edit::Edit::default()).unwrap();
    assert!(s.current_waits());
    s
}

/// A folder of `count` frames nothing has ever written, named as a
/// camera names them, in a directory that does not exist: the
/// browser reads the sidecars it is given and never the disk.
pub(crate) fn folder(count: usize) -> Vec<std::path::PathBuf> {
    (0..count)
        .map(|i| std::path::PathBuf::from("/nowhere").join(format!("IMG_{i:04}.CR3")))
        .collect()
}

/// How many elements anywhere in the window carry `label` as their
/// accessible label, for a label that is data (a frame's name, a name
/// typed), never the window's words: those are found by id
/// ([`count_id`]), or, for a test whose subject is what a screen
/// reader hears, by the catalog's ([`spoken`]).
pub(crate) fn count_labeled(app: &App, label: &str) -> usize {
    use i_slint_backend_testing::ElementHandle;
    // A control a property has just brought in is built on the next
    // event. Query only once the layout has settled into the shape
    // under test — a query before a control's `if` turns true leaves
    // later ones, even of a control already there, finding nothing:
    // call this again after such a change rather than before it.
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    ElementHandle::find_by_accessible_label(app, label).count()
}

/// The part `part` (as `Section::row`) of the first section of the
/// type `section` (as `LightSection`) that has it built.
pub(crate) fn section_part(
    app: &App,
    section: &str,
    part: &str,
) -> Option<i_slint_backend_testing::ElementHandle> {
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, &format!("{section}::root"))
        .find_map(|e| e.query_descendants().match_id(part).find_first())
}

/// The header of the section of the type `section` (as
/// `LightSection`), the row a click folds it by, scrolled into the
/// panel's view as [`by_id`] scrolls.
pub(crate) fn header(app: &App, section: &str) -> (slint::LogicalPosition, slint::LogicalSize) {
    section_bounds(app, section, "Section::row")
}

/// The reset in the header of the section of the type `section` (as
/// `LightSection`), scrolled into the panel's view as [`by_id`]
/// scrolls.
pub(crate) fn header_reset(
    app: &App,
    section: &str,
) -> (slint::LogicalPosition, slint::LogicalSize) {
    section_bounds(app, section, "Section::reset-button")
}

/// The bounds of [`section_part`], scrolled into the panel's view as
/// [`by_id`] scrolls.
pub(crate) fn section_bounds(
    app: &App,
    section: &str,
    part: &str,
) -> (slint::LogicalPosition, slint::LogicalSize) {
    in_panel_view(app, &format!("{part} of {section}"), |app| {
        section_part(app, section, part)
    })
}

/// The bounds of the panel's element `id` (as `Section::name`),
/// scrolled into the panel's view first: its top left and its size,
/// in logical pixels from the window's top left.
pub(crate) fn by_id(app: &App, id: &str) -> (slint::LogicalPosition, slint::LogicalSize) {
    in_panel_view(app, &format!("with the id {id:?}"), |app| {
        i_slint_backend_testing::ElementHandle::find_by_element_id(app, id).next()
    })
}

/// The elements `id` (as `MaskPanel::mask-item`) built now, in the
/// window's order. A row of a repeater shares its id with every other
/// row: its key, below, tells it from them.
pub(crate) fn all_by_id(app: &App, id: &str) -> Vec<i_slint_backend_testing::ElementHandle> {
    count_id(app, id);
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, id).collect()
}

/// The key of an element in a repeater: its `accessible-id`, which
/// the .slint sets to the row's data, never its words (the row's
/// index in its model, a code, a path). A screen reader does not say
/// it; it is the row's name for automation.
pub(crate) fn key_of(element: &i_slint_backend_testing::ElementHandle) -> Option<String> {
    element.accessible_id().map(|k| k.to_string())
}

/// The one element `id` whose key is `key`, if it is built. Two with
/// the key are a row built twice: a failure, unless a test means it
/// ([`first_keyed`]).
pub(crate) fn keyed(
    app: &App,
    id: &str,
    key: impl std::fmt::Display,
) -> Option<i_slint_backend_testing::ElementHandle> {
    let key = key.to_string();
    let mut found: Vec<_> = all_by_id(app, id)
        .into_iter()
        .filter(|e| key_of(e).as_deref() == Some(key.as_str()))
        .collect();
    the_one(found.len(), id, &key);
    found.pop()
}

/// The first of the elements `id` whose key is `key`, in the window's
/// order, for a test whose row is listed twice on purpose.
pub(crate) fn first_keyed(
    app: &App,
    id: &str,
    key: impl std::fmt::Display,
) -> Option<i_slint_backend_testing::ElementHandle> {
    let key = key.to_string();
    all_by_id(app, id)
        .into_iter()
        .find(|e| key_of(e).as_deref() == Some(key.as_str()))
}

/// No more than one element `id` keyed `key`.
fn the_one(found: usize, id: &str, key: &str) {
    assert!(
        found <= 1,
        "{found} elements {id} keyed {key:?}: a row built twice, or a key that is not one"
    );
}

/// How many elements `id` have the key `key`: one when the row is
/// built, none when it is not.
pub(crate) fn count_keyed(app: &App, id: &str, key: impl std::fmt::Display) -> usize {
    let key = key.to_string();
    all_by_id(app, id)
        .iter()
        .filter(|e| key_of(e).as_deref() == Some(key.as_str()))
        .count()
}

/// The bounds of the element `id` whose key is `key`, scrolled into
/// the panel's view as [`by_id`] scrolls.
pub(crate) fn by_key(
    app: &App,
    id: &str,
    key: impl std::fmt::Display,
) -> (slint::LogicalPosition, slint::LogicalSize) {
    let key = key.to_string();
    in_panel_view(app, &format!("{id} keyed {key:?}"), |app| {
        let mut found: Vec<_> = i_slint_backend_testing::ElementHandle::find_by_element_id(app, id)
            .filter(|e| key_of(e).as_deref() == Some(key.as_str()))
            .collect();
        the_one(found.len(), id, &key);
        found.pop()
    })
}

/// A click at the middle of the element `id` keyed `key`, scrolled
/// into the panel's view as [`by_id`] scrolls.
pub(crate) fn click_key(app: &App, id: &str, key: impl std::fmt::Display) {
    let (at, size) = by_key(app, id, key);
    click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// A click at the middle of the first element `id` keyed `key`, as
/// [`first_keyed`] finds it, for a row listed twice on purpose,
/// scrolled into the panel's view as [`by_id`] scrolls.
pub(crate) fn click_first_key(app: &App, id: &str, key: impl std::fmt::Display) {
    let key = key.to_string();
    let (at, size) = in_panel_view(app, &format!("{id} keyed {key:?}"), |app| {
        first_keyed(app, id, &key)
    });
    click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// The words the element `id` says: its own label, or, for a control
/// whose words are drawn in it and said by them (a `PanelButton`'s
/// text), the first of its parts that has any. Compared with data, or
/// with the catalog's ([`crate::tr!`]) in the window's language.
pub(crate) fn label_of(app: &App, id: &str) -> String {
    let mut found = all_by_id(app, id);
    assert!(
        found.len() <= 1,
        "{} elements {id}: a row's words by its key (`keyed`)",
        found.len()
    );
    words_of(&found.pop().unwrap_or_else(|| panic!("no {id}")))
}

/// The words `element` says, as [`label_of`] reads them: for a row
/// found by its key.
pub(crate) fn words_of(element: &i_slint_backend_testing::ElementHandle) -> String {
    let said =
        |e: &i_slint_backend_testing::ElementHandle| e.accessible_label().filter(|l| !l.is_empty());
    said(element)
        .or_else(|| {
            element
                .query_descendants()
                .match_predicate(move |e| said(e).is_some())
                .find_first()
                .and_then(|e| said(&e))
        })
        .unwrap_or_default()
        .to_string()
}

/// The elements a screen reader knows by the catalog's `msgid` in the
/// window's language, for a test whose subject is what it hears: the
/// words, not the control.
pub(crate) fn spoken(app: &App, msgid: &str) -> Vec<i_slint_backend_testing::ElementHandle> {
    settle(app);
    i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, &crate::i18n::text(msgid))
        .collect()
}

/// The bounds of the first of [`spoken`], scrolled into the panel's
/// view as [`by_id`] scrolls.
pub(crate) fn spoken_bounds(
    app: &App,
    msgid: &str,
) -> (slint::LogicalPosition, slint::LogicalSize) {
    let words = crate::i18n::text(msgid);
    in_panel_view(app, &format!("spoken as {words:?}"), |app| {
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, &words).next()
    })
}

/// The entries of the menus up, top first: the rows of the window's
/// menus (`PopItem`, `PopSub`), each known by its words in the
/// window's language.
pub(crate) fn menu_entries(app: &App) -> Vec<i_slint_backend_testing::ElementHandle> {
    use i_slint_backend_testing::ElementHandle;
    // Flush pending `changed` handlers without moving the pointer or clock.
    slint::platform::update_timers_and_animations();
    let mut found: Vec<ElementHandle> = ElementHandle::find_by_element_type_name(app, "PopItem")
        .chain(ElementHandle::find_by_element_type_name(app, "PopSub"))
        .collect();
    found.sort_by(|a, b| a.absolute_position().y.total_cmp(&b.absolute_position().y));
    found
}

pub(crate) fn downs_to(app: &App, title: &str, what: &str) -> usize {
    let entries = menu_entries(app);
    let at = entries
        .iter()
        .position(|e| e.accessible_label().as_deref() == Some(title))
        .unwrap_or_else(|| panic!("no {title:?} in {what}"));
    entries[..=at]
        .iter()
        .filter(|e| e.accessible_enabled().unwrap_or(true))
        .count()
}

/// The device's texture limit, in physical pixels, that a menu's
/// surface (its shadow's texture, the whole menu's size) must stay
/// under: 16,384 on the cards issue 203 was seen on.
pub(crate) const TEXTURE_LIMIT: f32 = 16_384.0;

/// The submenu `title` (as the window shows it) of the menu up, opened
/// by the keys as a hand can: Down to it, over the separators, which
/// have no title, and Right into it. The testing backend places a
/// menu's entries in the popup's own coordinates, where a pointer
/// would miss them.
pub(crate) fn open_submenu(app: &App, title: &str) {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::Key;
    let row = |app: &App| {
        menu_entries(app)
            .into_iter()
            .find(|e| e.accessible_label().as_deref() == Some(title))
    };
    if row(app).is_some() {
        for _ in 0..downs_to(app, title, "the menu") {
            press(app, Key::DownArrow);
        }
    } else {
        // Row starts below the scrollable viewport: step Down until it scrolls fully in.
        let flick = ElementHandle::find_by_element_id(app, "PopMenu::flick")
            .next()
            .expect("a menu up");
        let foot = flick.absolute_position().y + flick.size().height;
        let reached = |app: &App| {
            row(app).is_some_and(|r| r.absolute_position().y + r.size().height <= foot + 0.5)
        };
        for _ in 0..200 {
            press(app, Key::DownArrow);
            if reached(app) {
                break;
            }
        }
        assert!(reached(app), "no {title:?} in the menu");
    }
    press(app, Key::RightArrow);
}

/// The foot of a menu entry from the top of its menu's card: the
/// menus' popups cover the window, so its place in the window less the
/// card's.
pub(crate) fn menu_entry_foot(app: &App, e: &i_slint_backend_testing::ElementHandle) -> f32 {
    let y = e.absolute_position().y;
    let top = i_slint_backend_testing::ElementHandle::find_by_element_id(app, "PopMenu::card")
        .map(|c| {
            (
                c.absolute_position().y,
                c.absolute_position().y + c.size().height,
            )
        })
        .filter(|(top, foot)| *top <= y && y < *foot)
        .map(|(top, _)| top)
        .fold(f32::MIN, f32::max);
    y + e.size().height - top
}

/// Open `section`'s `+` menu by clicking its button and activate `msgid`
/// with keyboard navigation (the testing backend positions popup items
/// outside normal pointer hit coordinates).
pub(crate) fn choose_add(app: &App, section: &str, msgid: &str) {
    use slint::platform::Key;
    let (at, size) = section_bounds(app, section, "Section::add-button");
    click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    settle(app);
    let title = crate::i18n::text(msgid);
    let downs = downs_to(app, &title, &format!("{section}'s + menu"));
    for _ in 0..downs {
        press(app, Key::DownArrow);
    }
    press(app, Key::Return);
    settle(app);
}

/// Navigate the open menu with Down Arrow and activate the entry matching
/// `msgid` with Return, as [`choose_add`] does.
pub(crate) fn pick_menu_entry(app: &App, msgid: &str) {
    use slint::platform::Key;
    settle(app);
    let title = crate::i18n::text(msgid);
    for _ in 0..downs_to(app, &title, "the menu up") {
        press(app, Key::DownArrow);
    }
    press(app, Key::Return);
    settle(app);
}

/// Create a mask with `kind` through the UI (empty-tab button or New mask
/// menu).
pub(crate) fn new_mask_with(app: &App, kind: &str) {
    let button = format!(
        "MaskEmptyPicker::{}-button",
        kind.to_lowercase().replace(' ', "-")
    );
    if count_id(app, &button) > 0 {
        click_id(app, &button);
    } else {
        let (at, size) = section_bounds(app, "AdjustmentsList", "Section::action-area");
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        pick_menu_entry(app, kind);
    }
    settle(app);
}

/// Add a shape of `kind` to the selected mask from the Add menu under its
/// shapes. Activates Add via its accessible action because many shapes can
/// scroll the button out of view.
pub(crate) fn add_shape_from_list(app: &App, kind: &str) {
    settle(app);
    i_slint_backend_testing::ElementHandle::find_by_element_id(
        app,
        "AdjustmentsList::add-op-button",
    )
    .next()
    .expect("Add under the chosen mask's shapes")
    .invoke_accessible_default_action();
    pick_menu_entry(app, kind);
}

/// Open the selected mask's menu via its ⋯ button and activate `msgid`.
pub(crate) fn mask_menu_pick(app: &App, msgid: &str) {
    settle(app);
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, "AdjustmentsList::mask-more")
        .next()
        .expect("the chosen mask's ⋯")
        .invoke_accessible_default_action();
    pick_menu_entry(app, msgid);
    // Allow the 1 ms timer that opens the inline Rename field to fire.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(5));
    settle(app);
}

/// Remove the selected mask, as Delete does with no shape selected.
pub(crate) fn delete_mask(app: &App) {
    app.invoke_mask_action(crate::MaskAction::Delete, app.get_target() - 1);
}

/// Open shape `si`'s menu via its ⋯ button and activate `msgid`.
pub(crate) fn shape_menu_pick(app: &App, si: usize, msgid: &str) {
    settle(app);
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, "AdjustmentsList::shape-more")
        .nth(si)
        .unwrap_or_else(|| panic!("shape {si}'s ⋯"))
        .invoke_accessible_default_action();
    pick_menu_entry(app, msgid);
}

/// A new mask with a Luminance shape in it: see [`new_mask_with`].
pub(crate) fn new_mask(app: &App) {
    new_mask_with(app, "Luminance");
}

/// How many entries of the menus up have a title starting `prefix`:
/// a list's, whose names the test made.
pub(crate) fn menu_entries_starting(app: &App, prefix: &str) -> usize {
    menu_entries(app)
        .iter()
        .filter(|e| e.accessible_label().is_some_and(|l| l.starts_with(prefix)))
        .count()
}

/// The height of a menu of `named` names from a list and `own` rows of
/// its own, in physical pixels at the window's scale: its rows
/// (`MenuFit.row`), and two more for its frame's margins and its
/// shadow, all of which go into the shadow's texture.
pub(crate) fn menu_surface(app: &App, named: usize, own: usize) -> f32 {
    let row = app.global::<crate::MenuFit>().get_row();
    (named + own + 2) as f32 * row * app.window().scale_factor()
}

/// How many entries of the menus up have the catalog's `msgid` as
/// their title, in the window's language.
pub(crate) fn count_menu_entries(app: &App, msgid: &str) -> usize {
    let title = crate::i18n::text(msgid);
    menu_entries(app)
        .iter()
        .filter(|e| e.accessible_label().as_deref() == Some(title.as_str()))
        .count()
}

/// The bounds of the panel's element `pick` finds, scrolled into the
/// panel's view; `what` names it for a panic.
fn in_panel_view(
    app: &App,
    what: &str,
    pick: impl Fn(&App) -> Option<i_slint_backend_testing::ElementHandle>,
) -> (slint::LogicalPosition, slint::LogicalSize) {
    use i_slint_backend_testing::ElementHandle;
    let find = || {
        // A control a property has just brought in is built on the
        // next event: a pointer move at the corner, where nothing is.
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
        pick(app)
    };
    // The panel's view, measured rather than guessed: it starts under
    // the tab bar and, on the Masks tab, the Adjustments list pinned
    // above it, and ends over the footer. What sits above a control
    // depends on the machine (the note naming the profile directory,
    // the looks in the store), and a step longer than the view lets a
    // control jump from under its foot to half behind the tab bar,
    // where a click at its middle misses it. Looked up once the layout
    // has its shape, as `find` does.
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    let view = || {
        let view = ElementHandle::find_by_element_id(app, "App::panel-view").next()?;
        let sections = ElementHandle::find_by_element_id(app, "App::panel-sections").next()?;
        let (at, size) = (view.absolute_position(), view.size());
        // As far as the view scrolls: the sections' foot at its own,
        // where a wheel stops.
        let end = (sections.size().height - size.height).max(0.0);
        Some((at.y, at.y + size.height, end))
    };
    let (top, bottom, _) = view().unwrap_or_else(|| {
        let height = app
            .window()
            .size()
            .to_logical(app.window().scale_factor())
            .height;
        (80.0, height, 0.0)
    });
    let scroll_to = |to: f32| {
        let end = view().map_or(f32::INFINITY, |(_, _, end)| end);
        app.set_panel_scroll(to.clamp(-end, 0.0));
    };
    // The panel's scroll only builds what is in view: down it most of
    // a view at a time from the top until the control is there, then
    // to where it is well inside the view.
    scroll_to(0.0);
    // Steps enough for every section open in the shortest window.
    for _ in 0..80 {
        if let Some(element) = find() {
            let (at, size) = (element.absolute_position(), element.size());
            // Above the view (the tab bar, the pinned list): there
            // already.
            if at.y > 80.0 && at.y + size.height <= top {
                return (at, size);
            }
            if at.y >= top && at.y + size.height <= bottom {
                return (at, size);
            }
            scroll_to(app.get_panel_scroll() - (at.y - (top + bottom) / 2.0));
            let element = find().unwrap_or_else(|| panic!("the element {what} scrolled away"));
            return (element.absolute_position(), element.size());
        }
        // Less than the view's height, so nothing falls between steps.
        scroll_to(app.get_panel_scroll() - ((bottom - top) * 0.8).max(40.0));
    }
    panic!("nothing {what}");
}

/// The panel's scroll after the layout has settled, and how far its
/// sections can scroll: their height less the view's.
pub(crate) fn panel_scroll_and_end(app: &App) -> (f32, f32) {
    use i_slint_backend_testing::ElementHandle;
    settle(app);
    let find = |id: &str| ElementHandle::find_by_element_id(app, id).next();
    let view = find("App::panel-view").expect("the panel's view");
    // Scrolled wholly out of the view, the sections are not found:
    // they reach nowhere the scroll is.
    let Some(sections) = find("App::panel-sections") else {
        return (app.get_panel_scroll(), f32::NAN);
    };
    let end = (sections.size().height - view.size().height).max(0.0);
    (app.get_panel_scroll(), end)
}

/// The panel scrolled no further than its sections reach: never past
/// their foot, with room left empty under it and their top out of
/// reach above, and never above their top.
pub(crate) fn assert_panel_in_range(app: &App, what: &str) {
    let (scroll, end) = panel_scroll_and_end(app);
    assert!(
        scroll <= 0.0 && scroll >= -end - 0.5,
        "{what}: the panel scrolled to {scroll}, its sections reach {}",
        -end
    );
}

/// The panel scrolled to its sections' foot.
pub(crate) fn panel_to_end(app: &App) {
    let (_, end) = panel_scroll_and_end(app);
    assert!(!end.is_nan(), "the sections are out of the view");
    app.set_panel_scroll(-end);
    settle(app);
}

/// A rectangle of the window: its top left and its size, in logical
/// pixels from the window's top left.
pub(crate) type Bounds = (slint::LogicalPosition, slint::LogicalSize);

/// The bounds of `element`.
pub(crate) fn bounds_of(element: &i_slint_backend_testing::ElementHandle) -> Bounds {
    (element.absolute_position(), element.size())
}

/// The lines of each `Path` whose middle is inside `within`, in the
/// window's order: where each of its curves starts, in its own pixels,
/// and last where it ends. Empty for a path Slint can make nothing of,
/// such as a command string it cannot read.
pub(crate) fn paths_in(app: &App, within: Bounds) -> Vec<Vec<(f32, f32)>> {
    use i_slint_core::item_tree::ItemRc;
    use slint::private_unstable_api::re_exports::{Path, WindowInner};
    fn walk(item: ItemRc, within: &Bounds, out: &mut Vec<Vec<(f32, f32)>>) {
        if let Some(path) = item.downcast::<Path>() {
            let at = item.map_to_window(item.geometry().center());
            let (from, size) = within;
            if (from.x..from.x + size.width).contains(&at.x)
                && (from.y..from.y + size.height).contains(&at.y)
            {
                let line = path.as_pin_ref().fitted_path_events(&item);
                out.push(line.map_or_else(Vec::new, |(_, events)| {
                    events
                        .iter()
                        .map(|e| (e.from().x, e.from().y))
                        .collect::<Vec<_>>()
                }));
            }
        }
        let mut child = item.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            walk(c, within, out);
        }
    }
    let mut out = Vec::new();
    let root = WindowInner::from_pub(app.window()).component();
    walk(ItemRc::new_root(root), &within, &mut out);
    out
}

/// The name drawn under each frame's cell named `name`, in the strip
/// and on the grid: the cell says it to a screen reader, its words
/// do not, so they are found inside the cell.
pub(crate) fn cell_names(app: &App, name: &str) -> Vec<i_slint_backend_testing::ElementHandle> {
    use i_slint_backend_testing::ElementHandle;
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    ElementHandle::find_by_accessible_label(app, name)
        .filter_map(|cell| {
            let words = match cell.id()?.as_str() {
                "Filmstrip::cell" => "Filmstrip::name-text",
                "GridSheet::cell" => "GridSheet::cell-name",
                _ => return None,
            };
            cell.query_descendants().match_id(words).find_first()
        })
        .collect()
}

/// A `Toggle`'s parts: the whole row, its label, its switch, and the
/// target a click flips it in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ToggleParts {
    pub(crate) row: Bounds,
    pub(crate) label: Bounds,
    pub(crate) switch: Bounds,
    pub(crate) target: Bounds,
}

/// The parts of the `Toggle` under `root`.
pub(crate) fn toggle_parts(root: &i_slint_backend_testing::ElementHandle) -> ToggleParts {
    let part = |id: &str| {
        root.query_descendants()
            .match_id(id)
            .find_first()
            .map(|e| bounds_of(&e))
            .unwrap_or_else(|| panic!("a Toggle has its {id}"))
    };
    ToggleParts {
        row: bounds_of(root),
        label: part("Toggle::lbl"),
        switch: part("Toggle::knob-track"),
        target: part("Toggle::ta"),
    }
}

/// The parts of the `Toggle` `id` (as
/// `WhiteBalanceSection::as-shot-toggle`), scrolled into the panel's
/// view first as [`by_id`] scrolls.
pub(crate) fn toggle_by_id(app: &App, id: &str) -> ToggleParts {
    by_id(app, id);
    let root = i_slint_backend_testing::ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("no Toggle {id}"));
    toggle_parts(&root)
}

/// A click at the middle of the switch of the `Toggle` `id`.
pub(crate) fn click_switch_by_id(app: &App, id: &str) {
    let (at, size) = toggle_by_id(app, id).switch;
    click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// The middle of row `i`'s picture in the strip, in logical pixels
/// from the window's top left: its cell where the strip's layout puts
/// it, less the strip's scroll, in the window's foot.
pub(crate) fn strip_cell(app: &App, i: usize) -> (f32, f32) {
    let (left, width) = crate::cells::strip_layout(app)
        .place(i as i32)
        .expect("a row the strip has");
    let height = app
        .window()
        .size()
        .to_logical(app.window().scale_factor())
        .height;
    (
        left + width / 2.0 - app.get_strip_scroll(),
        height - app.get_strip_h() + app.get_strip_photo_top() + app.get_strip_photo() / 2.0,
    )
}

/// Type `text` a key at a time into whatever has the focus.
pub(crate) fn type_text(app: &App, text: &str) {
    for c in text.chars() {
        press(app, c.to_string());
    }
}

/// The METADATA section's `field` as typed: `text` in it, and marked
/// typed in, as a hand at the keys leaves it.
pub(crate) fn typed_into(app: &App, field: greycard_edit::meta::Text, text: &str) {
    let mut typed = app.get_texts_typed();
    *crate::panel::words::text_mut(&mut typed, field) = text.into();
    app.set_texts_typed(typed);
    let mut dirty = app.get_texts_dirty();
    crate::panel::words::set_mark(&mut dirty, field, true);
    app.set_texts_dirty(dirty);
}

/// A test's scratch folder removed once the state has let go of what
/// it holds open under it: the index's reader is closed first, since
/// the window's callbacks keep their own handle on the state and a
/// `drop` in the test does not end it, and Windows refuses to remove
/// an open file. The removal is tried again for a while, as
/// [`rename_away`] is, for the pool's reads still in flight.
pub(crate) fn remove_scratch(state: Rc<Shared>, dir: &std::path::Path) {
    state.borrow_mut().views.index_reader = None;
    drop(state);
    remove_dir_retry(dir);
}

/// What is under `dir` a moment after it was removed, the folder itself
/// first if it is there: what a thread still at work wrote after the
/// removal, which on Windows is a removal that fails.
pub(crate) fn left_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::thread::sleep(std::time::Duration::from_millis(200));
    let mut left = Vec::new();
    let mut walk = vec![dir.to_path_buf()];
    while let Some(d) = walk.pop() {
        if !d.exists() {
            continue;
        }
        left.push(d.clone());
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk.push(p);
            } else {
                left.push(p);
            }
        }
    }
    left
}

/// The pointer at the middle of the element `id`, resting there past
/// the hold; its place in the window.
pub(crate) fn rest_on_id(app: &App, id: &str) -> (f32, f32) {
    let (at, size) = by_id(app, id);
    let (x, y) = (at.x + size.width / 2.0, at.y + size.height / 2.0);
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(x, y),
    });
    slint::platform::update_timers_and_animations();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(800));
    slint::platform::update_timers_and_animations();
    (x, y)
}

/// Timers and animations a few frames on, after a control a property
/// has just brought in is built on the next event: a sheet's layout
/// settled.
pub(crate) fn settle(app: &App) {
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    for _ in 0..5 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
        slint::platform::update_timers_and_animations();
    }
}

/// The top and height of the text that starts with `words`; `None`
/// while it is clipped out of sight whole, as past a pane's foot.
fn line_starting(app: &App, words: &str) -> Option<(f32, f32)> {
    use i_slint_backend_testing::ElementHandle;
    ElementHandle::find_by_element_type_name(app, "Text")
        .find(|e| e.accessible_label().is_some_and(|l| l.starts_with(words)))
        .map(|e| (e.absolute_position().y, e.size().height))
}

/// A sheet's scroller `id` (as `KeysSheet::scroll`): its top left and
/// size.
fn pane(app: &App, id: &str) -> (slint::LogicalPosition, slint::LogicalSize) {
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, id)
        .next()
        .map(|e| (e.absolute_position(), e.size()))
        .unwrap_or_else(|| panic!("no {id}"))
}

/// Whether the line that starts with `last` lies whole inside the pane
/// `pane_id`, as laid out now, and where it is.
fn inside(app: &App, last: &str, pane_id: &str) -> (bool, String) {
    let (p, s) = pane(app, pane_id);
    let foot = p.y + s.height;
    match line_starting(app, last) {
        Some((y, h)) => (
            y >= p.y - 0.5 && y + h <= foot + 0.5,
            format!("{last:?} at {y}+{h}, the pane {}..{foot}", p.y),
        ),
        None => (
            false,
            format!("{last:?} out of sight, the pane {}..{foot}", p.y),
        ),
    }
}

/// The line that starts with `last` is past the foot of the pane
/// `pane_id`, and the wheel over the pane brings it in: the pane's
/// content is as tall as what it draws.
pub(crate) fn wheel_brings_in(app: &App, last: &str, pane_id: &str) {
    settle(app);
    let (whole, said) = inside(app, last, pane_id);
    assert!(!whole, "the wheel has nothing to prove: {said}");
    let (p, s) = pane(app, pane_id);
    for _ in 0..40 {
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(p.x + 40.0, p.y + (s.height / 2.0).min(40.0)),
            delta_x: 0.0,
            delta_y: -120.0,
        });
        settle(app);
        if inside(app, last, pane_id).0 {
            return;
        }
    }
    let (_, said) = inside(app, last, pane_id);
    panic!("the wheel left {said}");
}

/// A sheet whose notes wrap keeps its last line, the text that starts
/// with `last`, in its pane `pane_id`: inside it in a window
/// `tall` high, room for all of the sheet, and in one 400 high the
/// wheel over the pane brings it in. A layout's preferred height, read
/// as a property, can count a wrapped note as one line, and a sheet or
/// a pane sized from it cuts its foot.
pub(crate) fn keeps_its_last_line(app: &App, last: &str, pane_id: &str, tall: f32) {
    app.window().set_size(slint::LogicalSize::new(1500.0, tall));
    settle(app);
    let (whole, said) = inside(app, last, pane_id);
    assert!(whole, "in a window {tall} high, {said}");
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 400.0));
    wheel_brings_in(app, last, pane_id);
}

/// The middle of the panel slider `id`'s track (as
/// `LightSection::exposure`), where a centered slider rests: a click
/// there focuses it and moves nothing. The row's own middle is not
/// it, the label's column and the value's field being different
/// widths.
pub(crate) fn track_middle(app: &App, id: &str) -> (f32, f32) {
    let (at, size) = by_id(app, id);
    let (field, _) = slider_field(app, id);
    let from = at.x + app.global::<crate::LabelColumn>().get_width();
    let to = field.x - 8.0;
    ((from + to) / 2.0, at.y + size.height / 2.0)
}

/// The value field of the panel slider `id`, scrolled into the
/// panel's view as [`by_id`] scrolls: where a click types a value.
pub(crate) fn slider_field(app: &App, id: &str) -> (slint::LogicalPosition, slint::LogicalSize) {
    by_id(app, id);
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, id)
        .find_map(|e| {
            e.query_descendants()
                .match_id("EditSlider::field")
                .find_first()
        })
        .map(|e| bounds_of(&e))
        .unwrap_or_else(|| panic!("{id} has its value field"))
}

/// One end's handle of the panel range slider `id` (as
/// `AdjustmentsSection::depth-slider`), `low` or `high`, scrolled
/// into the panel's view: what a screen reader meets as a slider of
/// its own, and where a press grabs that end.
pub(crate) fn range_end(app: &App, id: &str, end: &str) -> i_slint_backend_testing::ElementHandle {
    by_id(app, id);
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, id)
        .find_map(|e| {
            e.query_descendants()
                .match_id(format!("RangeSlider::{end}-handle"))
                .find_first()
        })
        .unwrap_or_else(|| panic!("{id} has its {end} handle"))
}

/// The middle of [`range_end`]'s handle.
pub(crate) fn range_end_at(app: &App, id: &str, end: &str) -> (f32, f32) {
    let (at, size) = bounds_of(&range_end(app, id, end));
    (at.x + size.width / 2.0, at.y + size.height / 2.0)
}

/// A point on the label of the panel slider `id`, scrolled into the
/// panel's view: a press there focuses it and moves nothing.
pub(crate) fn slider_label(app: &App, id: &str) -> (f32, f32) {
    by_id(app, id);
    let (at, size) = i_slint_backend_testing::ElementHandle::find_by_element_id(app, id)
        .find_map(|e| {
            e.query_descendants()
                .match_id("EditSlider::label-words")
                .find_first()
        })
        .map(|e| bounds_of(&e))
        .unwrap_or_else(|| panic!("{id} has its label"));
    (at.x + 8.0, at.y + size.height / 2.0)
}

/// A click at the middle of the element `id`, scrolled into the
/// panel's view as [`by_id`] scrolls.
pub(crate) fn click_id(app: &App, id: &str) {
    let (at, size) = by_id(app, id);
    click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// The panel's tabs, as the row `App::panel-tabs` lists its options.
pub(crate) const PANEL_TABS: [&str; 5] = ["Develop", "Crop", "Masks", "Retouch", "Effects"];

/// The module strip's button for workspace `name` ("library", "develop"),
/// if it is drawn.
pub(crate) fn workspace_tab(
    app: &App,
    name: &str,
) -> Option<i_slint_backend_testing::ElementHandle> {
    all_by_id(app, "StripIcon::root")
        .into_iter()
        .find(|t| key_of(t).as_deref() == Some(name))
}

/// The workspace tab `name` clicked at its middle.
pub(crate) fn click_workspace_tab(app: &App, name: &str) {
    let t = workspace_tab(app, name).unwrap_or_else(|| panic!("a {name} tab"));
    let (at, size) = (t.absolute_position(), t.size());
    click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// Library's loupe (culling), opened by `E` from Library's grid, or
/// Library as it was left in its Loupe or Compare, with Library's right
/// sidebar open (the test window folds it by default for grid tests).
pub(crate) fn open_loupe(app: &App) {
    if !app.get_grid_open() && !app.get_cull_mode() {
        app.invoke_workspace_asked("library".into());
        settle(app);
    }
    // E in Compare is the Loupe on one frame: Compare stays.
    if app.get_grid_open() || !app.get_cull_mode() {
        press(app, "e");
        settle(app);
    }
    app.set_right_hidden(false);
    settle(app);
}

/// Whether the workspace tab `name` is the one checked.
pub(crate) fn workspace_tab_on(app: &App, name: &str) -> Option<bool> {
    workspace_tab(app, name).and_then(|t| t.accessible_checked())
}

/// The option `option` of the `Segmented` row `id`, by the option
/// itself (its code, not its words), which is the key of its segment:
/// its top left and size.
pub(crate) fn segment(
    app: &App,
    id: &str,
    option: &str,
) -> (slint::LogicalPosition, slint::LogicalSize) {
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    if id == "App::panel-tabs" {
        let key = match option {
            "Develop" => "edit",
            "Crop" => "crop",
            "Masks" => "masks",
            "Retouch" => "remove",
            "Effects" => "effects",
            "Film" => "film",
            "Info" => "info",
            other => other,
        };
        let e = keyed(app, "StripIcon::root", key)
            .unwrap_or_else(|| panic!("StripIcon::root has its tool {key:?} (for {option:?})"));
        return bounds_of(&e);
    }
    let mut found: Vec<_> = i_slint_backend_testing::ElementHandle::find_by_element_id(app, id)
        .flat_map(|row| {
            row.query_descendants()
                .match_id("Segmented::seg")
                .find_all()
                .into_iter()
                .filter(|seg| key_of(seg).as_deref() == Some(option))
        })
        .collect();
    the_one(found.len(), id, option);
    found
        .pop()
        .map(|e| bounds_of(&e))
        .unwrap_or_else(|| panic!("{id} has its option {option:?}"))
}

/// A click at the middle of the option `option` of the `Segmented`
/// row `id`, as [`segment`] finds it: a row in view, as a sheet's is.
pub(crate) fn click_segment(app: &App, id: &str, option: &str) {
    let (at, size) = segment(app, id, option);
    click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// How many options the `Segmented` row `id` shows; none when the
/// row is not there.
pub(crate) fn segments_shown(app: &App, id: &str) -> usize {
    count_id(app, id);
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, id)
        .next()
        .map_or(0, |row| {
            row.query_descendants()
                .match_id("Segmented::seg")
                .find_all()
                .len()
        })
}

/// A click on the panel's tab `tab` (one of [`PANEL_TABS`]).
pub(crate) fn click_panel_tab(app: &App, tab: &str) {
    assert!(PANEL_TABS.contains(&tab), "no panel tab {tab:?}");
    let (at, size) = segment(app, "App::panel-tabs", tab);
    click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
}

/// How many elements anywhere in the window have the id `id`, as
/// [`count_labeled`] counts by a label: whether a control the layout
/// means to show is there.
pub(crate) fn count_id(app: &App, id: &str) -> usize {
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, id).count()
}

/// The newest toast's words, empty with none up: where a finished
/// action's words are said (`panel::plate`).
pub(crate) fn toast(app: &App) -> String {
    use slint::Model;
    let items = app.global::<crate::ToastState>().get_items();
    let last = items.row_count().checked_sub(1);
    last.and_then(|row| items.row_data(row))
        .map(|t| t.text.to_string())
        .unwrap_or_default()
}

/// The newest toast's kind, None with none up.
pub(crate) fn toast_kind(app: &App) -> Option<crate::ToastKind> {
    use slint::Model;
    let items = app.global::<crate::ToastState>().get_items();
    let last = items.row_count().checked_sub(1)?;
    items.row_data(last).map(|t| t.kind)
}

/// The open frame as a raw edited through a DCP whose matrix is not the
/// file's own, its develop up at As shot. The white a develop through
/// the file's own profile lands with. The DCP is the one already read,
/// with no file of it on disk.
pub(crate) fn edited_through_a_dcp(app: &App, state: &Rc<Shared>) -> crate::worker::WhiteBase {
    use crate::worker::WhiteBase;
    use greycard_core::color::{WhitePoint, profile_from_frame, resolve_white_balance};
    let frame = crate::panel::viewport::tests::daylight_frame();
    let own = profile_from_frame(&frame).unwrap();
    let mut other = frame.clone();
    other.calibrations[0].color_matrix = vec![0.8, -0.1, -0.1, -0.4, 1.3, 0.1, 0.0, -0.2, 0.9];
    let dcp = profile_from_frame(&other).unwrap();
    let white = |profile| {
        let shot = resolve_white_balance(&frame, profile, WhitePoint::AsShot).unwrap();
        WhiteBase::from(&shot, 1.0)
    };
    let (owns, dcps) = (white(&own), white(&dcp));
    app.set_as_shot(true);
    let mut st = state.borrow_mut();
    let mut edit = st.develop.edit.clone();
    edit.camera.profile = greycard_edit::camera::ProfileChoice::Named("Body Vivid".into());
    crate::panel::edit::show_edit(&st, &edit, app, None);
    st.develop.white_profile = Some(("Body Vivid".into(), dcp));
    st.develop.edit = edit;
    st.develop.base_white = Some(dcps);
    st.develop.frame = Some((std::sync::Arc::new(frame), Box::new(own)));
    owns
}

/// Whether `m` leaves a picture as it is.
pub(crate) fn is_identity(m: &greycard_core::color::Matrix3) -> bool {
    m.iter().enumerate().all(|(r, row)| {
        row.iter()
            .enumerate()
            .all(|(c, v)| (v - if r == c { 1.0 } else { 0.0 }).abs() < 1e-5)
    })
}
