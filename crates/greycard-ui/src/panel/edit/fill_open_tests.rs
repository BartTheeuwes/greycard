//! A Fill begins on the frame the editor has open, whether or not the
//! filmstrip shows (issue 1211): the worker holds the fills while it is
//! told of no open frame, so each way into Develop has to say one. The
//! worker is a real one on small DNGs, its fills made with no model.

use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use greycard_edit::retouch::Patch;

use super::*;
use crate::testing::{settle, window};
use crate::versions::Key;
use crate::worker::Outcome;

/// Far longer than a fill with no model takes.
const WAIT: Duration = Duration::from_secs(60);

/// A window over two frames, on a worker that makes a fill with no model.
struct Bench {
    app: App,
    state: Rc<Shared>,
    worker: Rc<Worker>,
    heard: Receiver<Outcome>,
    files: Vec<std::path::PathBuf>,
    dir: crate::testing::Scratch,
}

impl Bench {
    fn new(what: &str, strip_hidden: bool) -> Self {
        let dir = crate::testing::scratch_dir(what);
        let files: Vec<_> = ["a", "b"]
            .iter()
            .map(|n| {
                let path = dir.join(format!("{n}.dng"));
                crate::testing::linear_dng(&path, 256, 192, "Greycard", "Test Body");
                path
            })
            .collect();
        let app = window(files.len());
        app.set_strip_hidden(strip_hidden);
        let (tx, heard) = channel();
        let tx = std::sync::Mutex::new(tx);
        let worker = Rc::new(Worker::new(move |o| {
            let _ = tx.lock().unwrap().send(o);
        }));
        worker.models_by_test(greycard_ai::Store::at(dir.join("models")));
        worker.fill_by_test(0.5);
        WORKER.with(|w| *w.borrow_mut() = Some(worker.clone()));
        let state = crate::testing::state_with(&app, files.clone(), worker.clone());
        crate::panel::browser::rebuild_browser(&mut state.borrow_mut(), &app);
        settle(&app);
        Self {
            app,
            state,
            worker,
            heard,
            files,
            dir,
        }
    }

    /// Frame `row` chosen, and its develop landed.
    fn open(&self, row: i32) {
        self.app.invoke_select(row);
        self.landed();
    }

    /// The develop under way landed.
    fn landed(&self) {
        settle(&self.app);
        let generation = self.state.borrow().develop.generation;
        self.until(|o| matches!(o, Outcome::Developed { generation: g, .. } if *g == generation))
            .expect("the frame develops");
    }

    /// What the worker says taken in by the window until `is` one.
    fn until(&self, is: impl Fn(&Outcome) -> bool) -> Option<()> {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            let said = self.heard.recv_timeout(left).ok()?;
            let found = is(&said);
            crate::panel::deliver::deliver(&self.app, said);
            settle(&self.app);
            if found {
                return Some(());
            }
        }
    }

    /// A Fill put on the open frame: whether it was made.
    fn fills(&self) -> bool {
        {
            let mut st = self.state.borrow_mut();
            st.develop.edit.retouch.enabled = true;
            st.develop.edit.retouch.patches = vec![Patch {
                id: 1,
                method: greycard_edit::retouch::Method::Fill,
                points: vec![[0.5, 0.5]],
                radius: 0.05,
                ..Patch::default()
            }];
            send_develop(&mut st, &self.app, &self.worker);
        }
        let generation = self.state.borrow().develop.generation;
        self.until(|o| match o {
            Outcome::Developed {
                generation: g,
                fills,
                ..
            } if *g == generation => {
                assert!(fills.failed.is_empty(), "{:?}", fills.failed);
                assert!(fills.missing.is_empty(), "{:?}", fills.missing);
                fills.pending.is_empty()
            }
            _ => false,
        })
        .is_some()
    }

    fn is_open(&self, row: usize) -> bool {
        self.worker
            .edited()
            .is_open(&Key::file(self.files[row].clone()))
    }

    fn end(self) {
        WORKER.with(|w| *w.borrow_mut() = None);
        self.worker.stop();
        crate::testing::remove_dir_retry(&self.dir);
    }
}

/// To the grid and back to Develop on the same frame: the fill begins.
fn through_the_grid(what: &str, strip_hidden: bool) {
    let b = Bench::new(what, strip_hidden);
    b.open(0);
    b.app.invoke_workspace_asked("library".into());
    settle(&b.app);
    assert!(b.app.get_grid_open());
    b.app.set_strip_hidden(strip_hidden);
    settle(&b.app);
    assert!(!b.worker.edited().any_open(), "none open in the grid");
    b.app.invoke_workspace_asked("develop".into());
    settle(&b.app);
    assert_eq!(b.app.get_workspace(), "develop");
    assert_eq!(b.app.get_strip_hidden(), strip_hidden);
    assert!(b.fills(), "the fill is held");
    assert!(b.is_open(0));
    b.end();
}

/// To the Loupe and back.
fn through_the_loupe(what: &str, strip_hidden: bool) {
    let b = Bench::new(what, strip_hidden);
    b.open(0);
    b.app.invoke_cull_asked();
    settle(&b.app);
    assert!(b.app.get_cull_mode());
    assert!(!b.worker.edited().any_open(), "none open in the Loupe");
    b.app.invoke_cull_leave();
    b.landed();
    assert_eq!(b.app.get_workspace(), "develop");
    assert_eq!(b.app.get_strip_hidden(), strip_hidden);
    assert!(b.fills(), "the fill is held");
    assert!(b.is_open(0));
    b.end();
}

#[test]
fn a_fill_begins_after_the_grid_with_the_strip_hidden() {
    through_the_grid("fill-open-grid", true);
}

#[test]
fn a_fill_begins_after_the_grid_with_the_strip_shown() {
    through_the_grid("fill-open-grid-strip", false);
}

#[test]
fn a_fill_begins_after_the_loupe_with_the_strip_hidden() {
    through_the_loupe("fill-open-loupe", true);
}

#[test]
fn a_fill_begins_after_the_loupe_with_the_strip_shown() {
    through_the_loupe("fill-open-loupe-strip", false);
}

/// A session that never shows the strip has its first frame open.
#[test]
fn a_fill_begins_in_a_session_started_with_the_strip_hidden() {
    let b = Bench::new("fill-open-start", true);
    b.open(0);
    assert!(b.fills(), "the fill is held");
    assert!(b.is_open(0));
    b.end();
}

/// The frame stepped onto is the one open, and the fill is its.
#[test]
fn a_step_with_the_strip_hidden_moves_the_open_frame() {
    let b = Bench::new("fill-open-step", true);
    b.open(0);
    assert!(b.is_open(0));
    b.app.invoke_step(1, false);
    b.landed();
    assert!(b.is_open(1), "the frame stepped onto");
    assert!(b.fills(), "the fill is held");
    assert_eq!(b.state.borrow().current, Some(1));
    assert!(b.is_open(1));
    b.end();
}

/// Chosen in the grid a frame is not open in the editor; Develop opens it.
#[test]
fn a_frame_chosen_in_the_grid_opens_with_the_editor() {
    let b = Bench::new("fill-open-chosen", true);
    b.open(0);
    b.app.set_grid_open(true);
    settle(&b.app);
    b.app.invoke_select(1);
    settle(&b.app);
    assert!(!b.worker.edited().any_open(), "still the grid");
    b.app.set_grid_open(false);
    settle(&b.app);
    assert!(b.is_open(1));
    b.end();
}

/// The session started in the grid, which opens its first frame under
/// it: Develop from there sends no open.
#[test]
fn a_fill_begins_in_a_session_started_in_the_grid() {
    let b = Bench::new("fill-open-start-grid", true);
    b.app.set_grid_open(true);
    settle(&b.app);
    b.app.set_strip_hidden(true);
    b.open(0);
    assert!(!b.worker.edited().any_open(), "none open in the grid");
    b.app.invoke_workspace_asked("develop".into());
    settle(&b.app);
    assert!(b.app.get_strip_hidden());
    assert!(b.fills(), "the fill is held");
    b.end();
}

/// The grid, then the Loupe on the developed picture, then Develop: the
/// frame is the one open all along, and no open is sent.
#[test]
fn a_fill_begins_after_the_grid_and_the_developed_loupe() {
    let b = Bench::new("fill-open-developed", true);
    b.state.borrow_mut().culling.show_developed = true;
    b.open(0);
    b.app.set_grid_open(true);
    settle(&b.app);
    assert!(!b.worker.edited().any_open(), "none open in the grid");
    b.app.invoke_library_view_to("loupe".into());
    settle(&b.app);
    assert!(b.app.get_cull_developed());
    b.app.invoke_workspace_asked("develop".into());
    settle(&b.app);
    assert_eq!(b.app.get_workspace(), "develop");
    assert!(b.app.get_strip_hidden());
    assert!(b.fills(), "the fill is held");
    b.end();
}

/// Out of the lightbox's loupe the grid opens and shuts in one go, which
/// no change handler hears: the frame is still said to be open.
#[test]
fn the_frame_is_open_after_the_lightboxes_loupe() {
    for developed in [false, true] {
        let b = Bench::new("fill-open-lightbox", true);
        b.state.borrow_mut().culling.show_developed = developed;
        b.open(0);
        b.app.invoke_lightbox_enter();
        settle(&b.app);
        assert!(!b.worker.edited().any_open(), "none open in the lightbox");
        b.app.set_lightbox_loupe(true);
        b.app.set_grid_open(false);
        settle(&b.app);
        assert!(b.is_open(0), "the lightbox's loupe is the frame's develop");
        b.app.invoke_library_view_to("loupe".into());
        settle(&b.app);
        assert!(!b.app.get_grid_open() && !b.app.get_lightbox());
        assert_eq!(b.is_open(0), developed, "the camera's picture is no edit");
        b.app.invoke_workspace_asked("develop".into());
        settle(&b.app);
        assert_eq!(b.app.get_workspace(), "develop");
        assert!(b.is_open(0), "developed: {developed}");
        b.end();
    }
}

/// The lens profiles landing under the grid open the frame again: it is
/// still not one being edited, and its fills wait.
#[test]
fn the_lens_profiles_landing_in_the_grid_open_nothing_in_the_editor() {
    let b = Bench::new("fill-open-lenses", false);
    b.open(0);
    b.app.set_grid_open(true);
    settle(&b.app);
    crate::panel::deliver::deliver(&b.app, Outcome::LensesFetched);
    assert!(!b.worker.edited().any_open(), "still the grid");
    b.app.set_grid_open(false);
    settle(&b.app);
    assert!(b.is_open(0));
    b.end();
}

/// The open file followed to another path with nothing to open again is
/// the one open under its new path.
#[test]
fn a_file_followed_is_open_under_its_new_path() {
    let b = Bench::new("fill-open-followed", true);
    b.open(0);
    let to = b.dir.join("moved.dng");
    {
        let mut st = b.state.borrow_mut();
        st.develop.open_sent = None;
        st.move_file(0, to.clone());
        assert!(!crate::panel::browser::reopen_moved(
            &mut st, &b.app, &b.worker
        ));
    }
    assert!(b.worker.edited().is_open(&Key::file(to)));
    b.end();
}
