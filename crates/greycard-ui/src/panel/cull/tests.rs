use super::*;
use crate::testing::{click, folder, press, state_for, window};
use crate::{Pt, ScopeMark};
use slint::Model;
use slint::platform::{Key, WindowEvent};
use std::cell::RefCell;

/// The camera's picture of `file`, as a decode thread delivers
/// one: a small copy of a JPEG of `source` pixels.
fn camera_picture(st: &State, file: usize, source: (u32, u32)) -> cull::Loaded {
    let (w, h) = (8u32, 6u32);
    cull::Loaded::Ok {
        file,
        frame: st.key_of(file).unwrap(),
        size: 1024,
        preview: Arc::new(cull::Preview::new(
            w,
            h,
            vec![0; (w * h * 4) as usize],
            source,
            false,
        )),
    }
}

/// A launch in Cull: the restored frame noted at the start
/// (`open_note`) comes off once the loupe has drawn its picture,
/// through the window's own frame (`land_pending`, `cull_frame`),
/// with no develop drawn. Skipped without a GPU.
#[test]
fn a_launch_in_cull_takes_the_open_note_off_once_the_loupe_draws() {
    let Some((device, queue)) = greycard_viewport::testing::device("the open note in Cull") else {
        return;
    };
    let dir = crate::testing::scratch_dir("open-note-cull");
    let app = window(4);
    app.window()
        .set_size(slint::LogicalSize::new(1200.0, 800.0));
    let (state, _worker) = state_for(&app, folder(4));
    struct Unload(Rc<Shared>, std::path::PathBuf);
    impl Drop for Unload {
        fn drop(&mut self) {
            if let Ok(mut st) = self.0.try_borrow_mut() {
                st.develop.renderer = None;
            }
            crate::open_note::forget();
            crate::testing::remove_dir_retry(&self.1);
        }
    }
    let _unload = Unload(state.clone(), dir.to_path_buf());
    let restored = state.borrow().path_of(1).clone();
    assert_eq!(crate::open_note::start_in(&dir, Some(&restored)), None);
    let note = dir.join("opening");
    assert!(note.exists(), "the restored frame noted");
    {
        let mut st = state.borrow_mut();
        st.develop.renderer = Some(crate::render::Renderer::new(&device, &queue));
        st.current = Some(1);
        enter_cull(&mut st, &app, 1);
    }
    let frame = |state: &Rc<Shared>| {
        let mut st = state.borrow_mut();
        if crate::panel::startup::land_pending(&mut st, &app).loupe {
            cull_frame(&mut st, &app, state);
        }
    };
    // Nothing of it in hand yet: drawn, but not the frame.
    frame(&state);
    assert!(note.exists(), "the loupe has not drawn it yet");
    let picture = camera_picture(&state.borrow(), 1, (8, 6));
    deliver_preview(&app, picture);
    frame(&state);
    assert!(!note.exists(), "the loupe drew it");
}

/// A window in Cull over real files in a scratch folder, its
/// settings a scratch file and the timer that keeps the panel's
/// choices running, as a run starts it.
struct Kept {
    app: App,
    state: Rc<Shared>,
    worker: Rc<Worker>,
    files: Vec<PathBuf>,
    choices: crate::panel::startup::Choices,
    _timer: slint::Timer,
    dir: crate::testing::Scratch,
}

impl Drop for Kept {
    fn drop(&mut self) {
        if let Ok(mut st) = self.state.try_borrow_mut() {
            st.develop.renderer = None;
        }
        crate::settings::use_file(None);
        crate::testing::remove_dir_retry(&self.dir);
    }
}

impl Kept {
    /// None without a GPU for the loupe to draw on.
    fn new(name: &str, count: usize) -> Option<Kept> {
        let gpu = greycard_viewport::testing::device("the last file in Cull")?;
        Some(Kept::with(name, count, Some(gpu)))
    }

    /// With no renderer: the loupe draws nothing, and a test says
    /// where it would have drawn (`startup::loupe_drew`).
    fn bare(name: &str, count: usize) -> Kept {
        Kept::with(name, count, None)
    }

    fn with(name: &str, count: usize, gpu: Option<(gpu::Device, gpu::Queue)>) -> Kept {
        let dir = crate::testing::scratch_dir(name);
        let files: Vec<PathBuf> = (0..count)
            .map(|i| {
                let f = dir.join(format!("IMG_{i:04}.CR3"));
                std::fs::write(&f, b"not a raw").unwrap();
                f
            })
            .collect();
        crate::settings::use_file(Some(dir.join("settings.json")));
        let app = window(count);
        app.window()
            .set_size(slint::LogicalSize::new(1200.0, 800.0));
        let (state, worker) = state_for(&app, files.clone());
        let choices = crate::panel::startup::Choices::new(&app, &state.borrow(), false, false);
        let timer = crate::panel::startup::keep_choices(&app, &state, &choices);
        {
            let mut st = state.borrow_mut();
            st.develop.renderer = gpu
                .as_ref()
                .map(|(device, queue)| crate::render::Renderer::new(device, queue));
            st.current = Some(0);
            enter_cull(&mut st, &app, 0);
        }
        Kept {
            app,
            state,
            worker,
            files,
            dir,
            choices,
            _timer: timer,
        }
    }

    /// The arrow onto `cell` in Cull, and the loupe's draw of it as
    /// `draw_cull` reports one, with no GPU to draw on.
    fn step_bare(&self, cell: usize) {
        let mut st = self.state.borrow_mut();
        cull_select(&mut st, &self.app, cell);
        crate::panel::startup::loupe_drew(&mut st);
    }

    /// The arrow onto `cell`, its camera picture in, and the
    /// window's frame drawn by the loupe.
    fn step(&self, cell: usize) {
        cull_select(&mut self.state.borrow_mut(), &self.app, cell);
        let picture = camera_picture(&self.state.borrow(), cell, (8, 6));
        deliver_preview(&self.app, picture);
        let mut st = self.state.borrow_mut();
        if crate::panel::startup::land_pending(&mut st, &self.app).loupe {
            cull_frame(&mut st, &self.app, &self.state);
        }
    }

    /// The open frame's develop landing, as the worker sends one.
    fn land(&self) {
        let generation = self.state.borrow().develop.generation;
        crate::panel::deliver::deliver(
            &self.app,
            crate::worker::Outcome::Developed {
                generation,
                turn: 0,
                kind: crate::finish::Source::SCENE,
                image: crate::worker::Developed::Halves(Arc::new(crate::worker::Halves {
                    width: 60,
                    height: 40,
                    pixels: vec![Default::default(); 60 * 40 * 4],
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
            },
        );
    }

    /// The window's frame drawn again, the loupe on the same frame.
    fn redraw(&self) {
        let mut st = self.state.borrow_mut();
        if crate::panel::startup::land_pending(&mut st, &self.app).loupe {
            cull_frame(&mut st, &self.app, &self.state);
        }
    }

    /// One tick of the choices' timer.
    fn tick(&self) {
        i_slint_backend_testing::mock_elapsed_time(crate::panel::startup::CHOICES_EVERY);
    }

    fn last_file(&self) -> String {
        crate::settings::Settings::load().shared.last_file
    }

    /// The file's `last_file` set by hand, to see whether anything
    /// writes over it.
    fn plant(&self, text: &str) {
        crate::settings::Settings::change(|s| s.shared.last_file = text.into());
    }

    fn canonical(&self, cell: usize) -> String {
        dunce::canonicalize(&self.files[cell])
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }
}

/// Cull lands no develop: the frame it rests on is the next run's
/// all the same. The arrow held across many frames writes nothing
/// as it passes; the frame it stops on is written at the next tick
/// of the choices' timer, once, and not again while it stays; and
/// the close keeps a frame drawn since the last tick. Skipped
/// without a GPU.
#[test]
fn a_frame_stepped_to_in_cull_is_kept_for_the_next_run_once_it_settles() {
    let Some(kept) = Kept::new("cull-last-file", 4) else {
        return;
    };
    kept.plant("planted");
    // Forty frames down the arrow, no tick between: no write.
    for step in 1..=40 {
        kept.step(step % 4);
    }
    assert_eq!(kept.last_file(), "planted", "not written as it passed");
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(0), "the frame it rests on");
    // Resting there, the loupe drawing it again between the ticks
    // (a redraw owes nothing): no write at the ticks after.
    kept.plant("planted");
    kept.redraw();
    kept.tick();
    kept.redraw();
    kept.tick();
    assert_eq!(kept.last_file(), "planted", "not written again");
    // A frame drawn and the window closed before the next tick: the
    // close keeps it (`keep_last_file`, from the loop's exit).
    kept.step(2);
    crate::panel::startup::keep_last_file(&mut kept.state.borrow_mut(), &kept.app);
    assert_eq!(kept.last_file(), kept.canonical(2), "kept at the close");
}

/// A screenshot, a snapshot or a batch run steps through Cull and
/// writes the user's settings at neither the tick nor the close; a
/// run by hand does. Skipped without a GPU.
#[test]
fn a_capture_or_batch_run_in_cull_keeps_no_last_file() {
    let Some(kept) = Kept::new("cull-last-file-batch", 4) else {
        return;
    };
    kept.plant("planted");
    let owned: [fn(&mut State, bool); 3] = [
        |st, on| st.window.batch = on,
        |st, on| st.launch.screenshot = on.then(|| PathBuf::from("a.png")),
        |st, on| st.launch.snapshot = on.then(|| PathBuf::from("a.png")),
    ];
    for (i, set) in owned.iter().enumerate() {
        // Set after the draw: a capture's draw takes its path and
        // writes it, and the run ends there.
        kept.step(1 + i);
        set(&mut kept.state.borrow_mut(), true);
        kept.tick();
        crate::panel::startup::keep_last_file(&mut kept.state.borrow_mut(), &kept.app);
        assert_eq!(kept.last_file(), "planted", "run {i}");
        set(&mut kept.state.borrow_mut(), false);
    }
    kept.step(0);
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(0), "a run by hand");
}

/// A develop still writes its frame as it lands, at once, and a
/// frame Cull drew before it and had not written yet does not
/// write over it at the next tick; back in Cull, drawing that
/// frame again owes it again. Skipped without a GPU.
#[test]
fn a_develop_landing_writes_at_once_and_wins_over_an_older_cull_frame() {
    let Some(kept) = Kept::new("cull-last-file-develop", 4) else {
        return;
    };
    kept.step(1);
    // The arrow onto frame 2 and D, its develop landing before the
    // timer ticks.
    {
        let mut st = kept.state.borrow_mut();
        cull_select(&mut st, &kept.app, 2);
        to_develop(&mut st, &kept.app, &kept.worker);
    }
    kept.land();
    assert_eq!(kept.last_file(), kept.canonical(2), "as the develop lands");
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(2), "not the older frame");
    to_cull(&mut kept.state.borrow_mut(), &kept.app, &kept.worker);
    kept.step(1);
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(1), "drawn again");
}

/// In Develop, the camera's picture standing in for a raw's develop
/// is drawn by the same loupe: that is not Cull's frame, and the
/// last file waits for the develop to land, as it always has, the
/// open note with it. Skipped without a GPU.
#[test]
fn a_stand_in_drawn_in_develop_keeps_no_last_file_until_its_develop_lands() {
    let Some(kept) = Kept::new("develop-stand-in-last-file", 4) else {
        return;
    };
    to_develop(&mut kept.state.borrow_mut(), &kept.app, &kept.worker);
    kept.plant("planted");
    kept.app.invoke_select(2);
    // No smaller than the view, so up before the open says the size.
    let picture = camera_picture(&kept.state.borrow(), 2, (8192, 5464));
    deliver_preview(&kept.app, picture);
    {
        let mut st = kept.state.borrow_mut();
        assert_eq!(standing_in(&st), Some(2), "the camera's picture stands in");
        assert!(crate::panel::startup::land_pending(&mut st, &kept.app).loupe);
        cull_frame(&mut st, &kept.app, &kept.state);
    }
    kept.tick();
    crate::panel::startup::keep_last_file(&mut kept.state.borrow_mut(), &kept.app);
    assert_eq!(kept.last_file(), "planted", "not before the develop");
    kept.land();
    assert_eq!(kept.last_file(), kept.canonical(2), "as the develop lands");
}

/// The rules of the last file with no GPU: Cull's loupe drawing a
/// frame owes it and the tick writes it; Develop's stand-in owes
/// nothing; a develop landing writes at once.
#[test]
fn the_last_file_is_cull_s_drawn_frame_or_develop_s_landed_one() {
    let kept = Kept::bare("last-file-bare", 4);
    kept.plant("planted");
    kept.step_bare(1);
    assert_eq!(kept.last_file(), "planted", "not at the draw");
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(1), "at the tick");
    // Drawn again as it rests: owed no more, written no more.
    kept.plant("planted");
    crate::panel::startup::loupe_drew(&mut kept.state.borrow_mut());
    kept.tick();
    assert_eq!(kept.last_file(), "planted", "not written again");
    // Develop on another frame, its stand-in drawn.
    {
        let mut st = kept.state.borrow_mut();
        to_develop(&mut st, &kept.app, &kept.worker);
        st.current = Some(2);
        crate::panel::startup::loupe_drew(&mut st);
    }
    kept.tick();
    assert_eq!(kept.last_file(), "planted", "no stand-in kept");
    crate::panel::startup::remember_last_file(&mut kept.state.borrow_mut());
    assert_eq!(kept.last_file(), kept.canonical(2), "the develop's");
}

/// A frame Cull drew and has not written yet is written only while
/// it is still the open frame: not after Develop moves to another
/// frame before the tick; Cull drawing it again owes it again.
#[test]
fn a_frame_left_before_the_tick_is_not_written() {
    let kept = Kept::bare("last-file-left", 4);
    kept.plant("planted");
    // Develop on another frame.
    kept.step_bare(1);
    {
        let mut st = kept.state.borrow_mut();
        to_develop(&mut st, &kept.app, &kept.worker);
        st.current = Some(3);
    }
    kept.tick();
    assert_eq!(kept.last_file(), "planted", "Develop moved on");
    // Back in Cull on the frame: owed again.
    to_cull(&mut kept.state.borrow_mut(), &kept.app, &kept.worker);
    kept.step_bare(1);
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(1), "owed again");
}

/// Another folder opened in the Library within the second of a
/// frame Cull drew: the old folder's frame is not written.
#[test]
fn a_frame_left_for_another_folder_before_the_tick_is_not_written() {
    let kept = Kept::bare("last-file-folder", 4);
    kept.plant("planted");
    kept.step_bare(2);
    let other = kept.dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let files: Vec<PathBuf> = (0..2)
        .map(|i| {
            let f = other.join(format!("DSC_{i:04}.CR3"));
            std::fs::write(&f, b"not a raw").unwrap();
            f
        })
        .collect();
    let held: Vec<crate::rows::Held> = files
        .iter()
        .map(|f| crate::rows::from_disk(f, None, &Default::default()))
        .collect();
    kept.app.set_grid_open(true);
    crate::panel::browser::open_loaded(&kept.state, &kept.app, &kept.worker, files, held, true, 0);
    kept.tick();
    crate::panel::startup::keep_last_file(&mut kept.state.borrow_mut(), &kept.app);
    assert_eq!(kept.last_file(), "planted", "the old folder's frame");
}

/// Develop's landings forget the frame Cull last drew: Cull drawing
/// it again, after Develop wrote another, owes it again.
#[test]
fn cull_drawing_its_old_frame_after_develop_moved_writes_it_again() {
    let kept = Kept::bare("last-file-back", 4);
    kept.step_bare(0);
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(0), "Cull's");
    to_develop(&mut kept.state.borrow_mut(), &kept.app, &kept.worker);
    for frame in [0, 1] {
        let mut st = kept.state.borrow_mut();
        st.current = Some(frame);
        crate::panel::startup::remember_last_file(&mut st);
    }
    assert_eq!(kept.last_file(), kept.canonical(1), "Develop's");
    {
        let mut st = kept.state.borrow_mut();
        st.current = Some(0);
        to_cull(&mut st, &kept.app, &kept.worker);
        crate::panel::startup::loupe_drew(&mut st);
    }
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(0), "Cull's again");
}

/// Develops landing one after another write the settings once a second:
/// the first at once, the one it rests on at the tick, and those passed
/// over never; the close keeps one still held back, and a frame chosen
/// in Cull since goes over it.
#[test]
fn develops_landing_fast_write_the_settings_once_a_tick() {
    let kept = Kept::bare("last-file-fast", 4);
    to_develop(&mut kept.state.borrow_mut(), &kept.app, &kept.worker);
    kept.state.borrow_mut().culling.landed_every = std::time::Duration::from_secs(3600);
    let land = |frame: usize| {
        let mut st = kept.state.borrow_mut();
        st.current = Some(frame);
        crate::panel::startup::remember_last_file(&mut st);
    };
    land(0);
    assert_eq!(kept.last_file(), kept.canonical(0), "the first at once");
    let synced = greycard_edit::synced_writes();
    for frame in [1, 2, 3] {
        land(frame);
    }
    assert_eq!(kept.last_file(), kept.canonical(0), "held back");
    assert_eq!(greycard_edit::synced_writes(), synced, "no write");
    // A folder opened meanwhile lands on the frame seen last, not on
    // the one in the file.
    assert_eq!(
        crate::panel::startup::last_file(&kept.state.borrow()),
        Some(PathBuf::from(kept.canonical(3)))
    );
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(3), "at the tick");
    assert_eq!(
        crate::panel::startup::last_file(&kept.state.borrow()),
        Some(PathBuf::from(kept.canonical(3))),
        "by the file"
    );
    kept.plant("planted");
    kept.tick();
    assert_eq!(kept.last_file(), "planted", "once");

    land(1);
    crate::panel::startup::after_loop(&kept.app, &kept.state, &kept.choices);
    assert_eq!(kept.last_file(), kept.canonical(1), "at the close");

    land(2);
    {
        let mut st = kept.state.borrow_mut();
        to_cull(&mut st, &kept.app, &kept.worker);
    }
    kept.step_bare(0);
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(0), "Cull's, chosen after");
}

/// The writes after the loop returns (`after_loop`, for a loop
/// whose exit hook did not run) keep the frame Cull rests on.
#[test]
fn the_writes_after_the_loop_keep_cull_s_frame() {
    let kept = Kept::bare("last-file-after-loop", 4);
    kept.plant("planted");
    kept.step_bare(2);
    crate::panel::startup::after_loop(&kept.app, &kept.state, &kept.choices);
    assert_eq!(kept.last_file(), kept.canonical(2));
}

/// A run the command line owns (a script of keys, a timing run,
/// `--cull-develop`: `Launch::owned`) keeps no frame Cull draws, at
/// the tick or the close; Develop's landing keeps its own rule.
#[test]
fn a_run_the_command_line_owns_keeps_no_cull_frame() {
    let kept = Kept::bare("last-file-owned", 4);
    kept.plant("planted");
    kept.state.borrow_mut().launch.owned = true;
    kept.step_bare(1);
    kept.tick();
    crate::panel::startup::keep_last_file(&mut kept.state.borrow_mut(), &kept.app);
    assert_eq!(kept.last_file(), "planted");
    crate::panel::startup::remember_last_file(&mut kept.state.borrow_mut());
    assert_eq!(kept.last_file(), kept.canonical(1), "Develop's as it was");
}

/// The loop's exit runs the hook the run installs (`at_exit`),
/// which writes the frame Cull rests on; the write after the loop
/// returns (for a lost device's way out) finds the owe spent and
/// writes nothing again, and writes it itself when the hook did not
/// run.
#[test]
fn the_loops_exit_keeps_cull_s_frame_once() {
    let kept = Kept::bare("last-file-exit", 4);
    crate::panel::startup::at_exit(&kept.app, &kept.state, &kept.choices);
    kept.plant("planted");
    kept.step_bare(2);
    crate::panel::startup::exiting(false);
    assert_eq!(kept.last_file(), kept.canonical(2), "at the exit");
    kept.plant("planted");
    crate::panel::startup::keep_last_file(&mut kept.state.borrow_mut(), &kept.app);
    assert_eq!(kept.last_file(), "planted", "once");
    // The hook never ran (a panic on a lost device): the write
    // after the loop keeps it.
    kept.step_bare(3);
    crate::panel::startup::keep_last_file(&mut kept.state.borrow_mut(), &kept.app);
    assert_eq!(kept.last_file(), kept.canonical(3), "after the loop");
}

/// Set in the process [`a_quit_in_the_loop_ends_its_own_process`] is run
/// in, to what the worker is at: `busy` or `idle`.
#[cfg(unix)]
const QUIT_WITH: &str = "GREYCARD_TEST_QUIT_WITH";

/// Not a test of its own: a Mac's Quit, in the process
/// [`a_quit_in_the_loop_saves_and_leaves_a_busy_worker_no_exit_handler`]
/// starts. An exit handler, as the GPU's driver has, says it ran.
#[cfg(unix)]
#[test]
#[ignore = "ends its process; run by the test beside it"]
fn a_quit_in_the_loop_ends_its_own_process() {
    extern "C" fn at_the_exit() {
        eprintln!("QUIT exit handlers ran");
    }
    let Ok(with) = std::env::var(QUIT_WITH) else {
        return;
    };
    let kept = Kept::bare("quit-in-the-loop", 4);
    crate::panel::startup::at_exit(&kept.app, &kept.state, &kept.choices);
    kept.plant("planted");
    kept.step_bare(2);
    println!("QUIT dir {}", kept.dir.display());
    println!("QUIT chosen {}", kept.canonical(2));
    let (entered, in_job) = std::sync::mpsc::channel();
    let entered = std::sync::Mutex::new(entered);
    let worker = Rc::new(crate::worker::Worker::new(move |o| {
        if let crate::worker::Outcome::Failed { .. } = o {
            entered.lock().unwrap().send(()).unwrap();
            // In a job for good, as a develop may be in the driver.
            loop {
                std::thread::park();
            }
        }
    }));
    if with == "busy" {
        worker.send(crate::worker::Job::Open {
            path: kept.files[0].clone(),
            version: None,
            edit: Default::default(),
            generation: 1,
            seed_blend: false,
            turn: 0,
            stance_known: false,
            learned: Vec::new(),
        });
        in_job
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the worker takes the open");
    }
    crate::STATE.with(|s| *s.borrow_mut() = Some(kept.state.clone()));
    crate::WORKER.with(|w| *w.borrow_mut() = Some(worker.clone()));
    // SAFETY: a plain function, run at the exit on this process's own
    // main thread.
    assert_eq!(unsafe { libc::atexit(at_the_exit) }, 0);
    crate::panel::startup::exiting(true);
    println!("QUIT returned, the worker ended: {}", worker.finished());
    // As AppKit does once the hook returns.
    std::process::exit(0);
}

/// A Mac's Quit, which ends the process as the loop's exit hook returns:
/// the hook's writes are made, then the worker is stopped. One still in
/// a job is left by an end that runs no exit handler, since the GPU's
/// driver has one that takes it down under the worker; with the worker
/// stopped the system's own exit follows, as it did.
#[cfg(unix)]
#[test]
fn a_quit_in_the_loop_saves_and_leaves_a_busy_worker_no_exit_handler() {
    for (with, handlers) in [("busy", false), ("idle", true)] {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "panel::cull::tests::a_quit_in_the_loop_ends_its_own_process",
                "--exact",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(QUIT_WITH, with)
            .output()
            .expect("the quit runs");
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(
            out.status.success(),
            "{with}: {:?}\n{said}\n{err}",
            out.status
        );
        let of = |key: &str| {
            said.lines()
                .find_map(|l| l.split_once(key))
                .unwrap_or_else(|| panic!("{with}: no {key}\n{said}\n{err}"))
                .1
                .to_string()
        };
        let dir = PathBuf::from(of("QUIT dir "));
        crate::settings::use_file(Some(dir.join("settings.json")));
        let last = crate::settings::Settings::load().shared.last_file;
        crate::settings::use_file(None);
        crate::testing::remove_dir_retry(&dir);
        assert_eq!(last, of("QUIT chosen "), "{with}: the hook's writes");
        assert_eq!(
            err.contains("QUIT exit handlers ran"),
            handlers,
            "{with}: {err}"
        );
        assert_eq!(
            said.contains("QUIT returned, the worker ended: true"),
            handlers,
            "{with}: {said}"
        );
    }
}

/// The lightbox's loupe over Cull is Cull: its frame is kept as
/// Cull's is.
#[test]
fn the_lightbox_loupe_over_cull_keeps_its_frame() {
    let kept = Kept::bare("last-file-lightbox", 4);
    kept.plant("planted");
    press(&kept.app, "l");
    assert!(kept.app.get_lightbox());
    press(&kept.app, Key::Return);
    assert!(kept.app.get_lightbox_loupe() && !kept.app.get_grid_open());
    press(&kept.app, Key::RightArrow);
    {
        let mut st = kept.state.borrow_mut();
        assert!(st.culling.cull.is_some(), "the loupe is Cull's");
        crate::panel::startup::loupe_drew(&mut st);
    }
    kept.tick();
    let open = kept.state.borrow().current.unwrap();
    assert_eq!(kept.last_file(), kept.canonical(open));
}

impl Kept {
    /// The sheet of tiles (the Library's grid, the lightbox's) laid out
    /// over the window, as it reports the rows it shows.
    fn sheet(&self) {
        self.app.invoke_grid_range(0.0, 773.0, 8, 0.0);
        crate::testing::settle(&self.app);
    }

    /// A click on the sheet's cell for `row`, found by the cell keyed
    /// by its row: the press area inside it.
    fn click_cell(&self, row: usize) {
        slint::platform::update_timers_and_animations();
        let cell = crate::testing::keyed(&self.app, "GridSheet::cell", row)
            .and_then(|c| c.query_descendants().match_id("GridSheet::ct").find_first())
            .expect("the cell on the sheet");
        let (at, size) = (cell.absolute_position(), cell.size());
        click(&self.app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        assert_eq!(self.state.borrow().current, Some(row), "the cell's frame");
    }

    /// The session ended as the loop's exit ends it (`at_exit`).
    fn end(&self) {
        crate::panel::startup::at_exit(&self.app, &self.state, &self.choices);
        crate::panel::startup::exiting(false);
    }

    /// The frame the next run starts on: the last file the settings
    /// keep, still a file, its folder listed and matched to it as the
    /// launch does; none when there is none to restore.
    fn next_run(&self) -> Option<String> {
        let kept = crate::settings::Settings::load().shared.last_file;
        let last = crate::panel::startup::launch_paths("", &kept, "").1?;
        let files = crate::files::list_files(last.parent().unwrap(), false).unwrap();
        start_on(files, Some(last))
    }
}

/// The frame a launch over `files` starts on, `last` the file it
/// restores: the list read and landed, the frame left for the
/// rendering setup to open, canonical.
fn start_on(files: Vec<PathBuf>, last: Option<PathBuf>) -> Option<String> {
    let app = window(files.len());
    let (state, worker) = state_for(&app, Vec::new());
    crate::roots::open_listing(
        &state,
        &app,
        &worker,
        crate::roots::Listing::Files(files),
        crate::roots::Select::Last(last),
    );
    crate::roots::land_sent(&state, &app, &worker);
    let st = state.borrow();
    let path = st.path_of(st.launch.select_at_start?);
    Some(
        dunce::canonicalize(path)
            .unwrap()
            .to_string_lossy()
            .into_owned(),
    )
}

/// A frame chosen in the Library's grid, by a click or the arrows, over
/// Cull or over Develop, is where the next run starts: kept at the tick
/// after it rests, never per key, and at the close. With a set chosen,
/// the frame kept is the current one, as the loupe shows it.
#[test]
fn a_frame_chosen_in_the_library_grid_is_where_the_next_run_starts() {
    let kept = Kept::bare("last-file-grid", 4);
    kept.plant("planted");
    press(&kept.app, "g");
    assert!(kept.app.get_grid_open() && !kept.app.get_lightbox());
    kept.sheet();
    kept.click_cell(2);
    assert_eq!(kept.last_file(), "planted", "not at the click");
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(2), "the click's");
    // The arrows: no write per key, the frame they rest on at the close.
    kept.plant("planted");
    press(&kept.app, Key::RightArrow);
    press(&kept.app, Key::LeftArrow);
    press(&kept.app, Key::LeftArrow);
    assert_eq!(kept.state.borrow().current, Some(1));
    assert_eq!(kept.last_file(), "planted", "not per key");
    // Another frame added to the set: the current one stays the one.
    kept.app.invoke_frame_clicked(3, true, false);
    assert_eq!(kept.state.borrow().views.picked, [1, 3]);
    kept.end();
    assert_eq!(kept.last_file(), kept.canonical(1), "the current frame");
    assert_eq!(kept.next_run(), Some(kept.canonical(1)));
}

/// The grid over Develop: a click sends the frame's develop, and the
/// last file waits for it to land, as the Loupe's does; then it is the
/// next run's.
#[test]
fn a_frame_chosen_on_the_grid_over_develop_is_kept_as_its_develop_lands() {
    let kept = Kept::bare("last-file-grid-develop", 4);
    kept.plant("planted");
    to_develop(&mut kept.state.borrow_mut(), &kept.app, &kept.worker);
    kept.app.set_grid_open(true);
    kept.sheet();
    kept.click_cell(3);
    kept.tick();
    crate::panel::startup::keep_last_file(&mut kept.state.borrow_mut(), &kept.app);
    assert_eq!(kept.last_file(), "planted", "not before its develop");
    kept.land();
    assert_eq!(kept.last_file(), kept.canonical(3), "as its develop lands");
    assert_eq!(kept.next_run(), Some(kept.canonical(3)));
}

/// A frame chosen on the grid over Develop whose develop kills the
/// process is never kept: every launch after restores the frame before
/// it, not the one that died.
#[test]
fn a_frame_dying_in_its_develop_under_the_grid_is_not_restored() {
    let kept = Kept::bare("last-file-grid-dies", 4);
    press(&kept.app, "g");
    kept.sheet();
    kept.click_cell(1);
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(1));
    to_develop(&mut kept.state.borrow_mut(), &kept.app, &kept.worker);
    kept.app.set_grid_open(true);
    kept.sheet();
    kept.click_cell(2);
    kept.tick();
    // The process dies in frame 2's develop: no landing, no exit.
    for launch in 0..3 {
        assert_eq!(
            kept.next_run(),
            Some(kept.canonical(1)),
            "launch {launch}: the frame before"
        );
    }
}

/// A launch whose list lands under the grid in Develop sends the
/// restored frame's develop: its open note stays on until that develop
/// is drawn, so a death in it is the note's, and the launch after does
/// not open the frame again. In Cull, which develops nothing, the grid
/// takes the note off at once, as before.
#[test]
fn a_restored_frame_developing_under_the_grid_keeps_its_open_note() {
    let kept = Kept::bare("open-note-grid", 4);
    let files = kept.files.clone();
    let restored = files[2].clone();
    let held = |files: &[PathBuf]| -> Vec<crate::rows::Held> {
        files
            .iter()
            .map(|f| crate::rows::from_disk(f, None, &Default::default()))
            .collect()
    };
    let launch = |notes: &std::path::Path, cull: bool| {
        let skip = crate::open_note::start_in(notes, Some(&restored));
        let app = window(4);
        let (state, worker) = state_for(&app, files.clone());
        {
            let mut st = state.borrow_mut();
            st.current = None;
            st.launch.setup_ran = true;
            st.launch.not_reopened = skip.clone();
            if cull {
                st.current = Some(0);
                enter_cull(&mut st, &app, 0);
            }
        }
        app.set_grid_open(true);
        crate::panel::browser::open_loaded(
            &state,
            &app,
            &worker,
            files.clone(),
            held(&files),
            true,
            2,
        );
        let current = state.borrow().current;
        let noted = notes.join("opening").exists();
        // The death, or the end.
        crate::open_note::forget();
        (skip, current, noted)
    };
    let develop = kept.dir.join("notes-develop");
    let (skip, current, noted) = launch(&develop, false);
    assert_eq!(
        (skip, current, noted),
        (None, Some(2), true),
        "dies with its note"
    );
    let (skip, current, _) = launch(&develop, false);
    assert!(skip.is_some(), "the next launch skips it");
    assert_eq!(current, None, "not opened");
    let cull = kept.dir.join("notes-cull");
    let (_, current, noted) = launch(&cull, true);
    assert_eq!(
        (current, noted),
        (Some(2), false),
        "Cull's grid: off at once"
    );
}

/// A loupe's draw settles only the choice it was drawn for: Cull drew
/// a frame, Develop moved elsewhere and came back to it, and C before
/// its develop lands writes nothing until the loupe draws it again.
#[test]
fn an_old_draw_does_not_settle_a_frame_chosen_again() {
    let kept = Kept::bare("last-file-old-draw", 4);
    kept.step_bare(1);
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(1));
    to_develop(&mut kept.state.borrow_mut(), &kept.app, &kept.worker);
    kept.app.invoke_select(2);
    kept.land();
    assert_eq!(kept.last_file(), kept.canonical(2), "Develop's");
    kept.app.invoke_select(1);
    assert_eq!(kept.state.borrow().current, Some(1));
    to_cull(&mut kept.state.borrow_mut(), &kept.app, &kept.worker);
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(2), "not on the old draw");
    crate::panel::startup::loupe_drew(&mut kept.state.borrow_mut());
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(1), "drawn again");
}

/// A frame chosen on the lightbox's sheet, by a click or the arrows,
/// is where the next run starts.
#[test]
fn a_frame_chosen_on_the_lightbox_s_sheet_is_where_the_next_run_starts() {
    let kept = Kept::bare("last-file-sheet", 4);
    kept.plant("planted");
    press(&kept.app, "l");
    assert!(kept.app.get_lightbox() && kept.app.get_grid_open());
    kept.sheet();
    kept.click_cell(3);
    kept.tick();
    assert_eq!(kept.last_file(), kept.canonical(3), "the click's");
    kept.plant("planted");
    press(&kept.app, Key::LeftArrow);
    assert_eq!(kept.state.borrow().current, Some(2));
    kept.end();
    assert_eq!(kept.last_file(), kept.canonical(2), "the arrow's");
    assert_eq!(kept.next_run(), Some(kept.canonical(2)));
}

/// A frame kept and deleted since: the next run has no frame to
/// restore, and its folder, opened, starts on the first frame.
#[test]
fn a_frame_kept_and_gone_since_falls_back_at_the_next_run() {
    let kept = Kept::bare("last-file-gone", 4);
    press(&kept.app, "g");
    kept.sheet();
    kept.click_cell(3);
    kept.end();
    let last = kept.last_file();
    assert_eq!(last, kept.canonical(3));
    std::fs::remove_file(&kept.files[3]).unwrap();
    assert_eq!(kept.next_run(), None, "nothing to restore");
    let left = kept.files[..3].to_vec();
    assert_eq!(
        start_on(left, Some(PathBuf::from(last))),
        Some(kept.canonical(0)),
        "the folder's first frame"
    );
}

/// A frame's local preview and its file land in either order, on
/// two threads: a preview after the camera's JPEG does not replace
/// it, and a file failure before the preview leaves the preview up
/// with no failure said over it and the file not asked for again.
#[test]
fn a_late_local_preview_and_an_early_file_failure_leave_the_right_picture() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    {
        let mut st = state.borrow_mut();
        st.current = Some(1);
        enter_cull(&mut st, &app, 1);
    }
    let local = |st: &State, file: usize| cull::Loaded::Ok {
        file,
        frame: st.key_of(file).unwrap(),
        size: 1024,
        preview: Arc::new(cull::Preview::local(
            greycard_library::thumbs::Thumb {
                width: 4,
                height: 2,
                rgb: vec![0; 24],
            },
            false,
        )),
    };
    // The camera's JPEG first, then a late local preview.
    let camera = camera_picture(&state.borrow(), 1, (8192, 5464));
    deliver_preview(&app, camera);
    let late = local(&state.borrow(), 1);
    deliver_preview(&app, late);
    {
        let st = state.borrow();
        let shown = st.culling.cull.as_ref().unwrap().cache.get(1).unwrap();
        assert!(!shown.local, "the camera's JPEG stays");
    }
    // The file's failure first, then the local preview.
    let failed = cull::Loaded::Failed {
        file: 2,
        frame: state.borrow().key_of(2).unwrap(),
        size: 1024,
        message: "the share did not answer".into(),
    };
    deliver_preview(&app, failed);
    assert!(
        state
            .borrow()
            .culling
            .cull
            .as_ref()
            .unwrap()
            .failed
            .contains_key(&2)
    );
    let preview = local(&state.borrow(), 2);
    deliver_preview(&app, preview);
    let mut st = state.borrow_mut();
    {
        let cull = st.culling.cull.as_ref().unwrap();
        assert!(cull.cache.get(2).is_some_and(|p| p.local), "up");
        assert!(!cull.failed.contains_key(&2), "no failure said over it");
        assert!(cull.file_failed.contains(&2));
    }
    cull_refresh(&mut st);
    assert!(!st.culling.prefetch.asked().iter().any(|w| w.file == 2));
}

/// A raw with no camera picture in it comes back developed: it is
/// up, no failure is said over it, the status line names it as the
/// local preview and not the camera's JPEG, and its file is not
/// asked for again, since a develop is what the file has to give.
#[test]
fn a_developed_picture_is_up_named_as_the_local_preview_and_not_asked_again() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    {
        let mut st = state.borrow_mut();
        st.current = Some(1);
        enter_cull(&mut st, &app, 1);
    }
    let (w, h) = (64u32, 48u32);
    let mut preview = cull::Preview::new(w, h, vec![0; (w * h * 4) as usize], (w, h), false);
    preview.developed = true;
    let loaded = cull::Loaded::Ok {
        file: 1,
        frame: state.borrow().key_of(1).unwrap(),
        size: 1024,
        preview: Arc::new(preview),
    };
    // The stand-in's failure for it first, as when culling is
    // entered with the stand-in's decode still in flight.
    let failed = cull::Loaded::Failed {
        file: 1,
        frame: state.borrow().key_of(1).unwrap(),
        size: 1024,
        message: "no camera preview in the file".into(),
    };
    deliver_preview(&app, failed);
    assert!(
        state
            .borrow()
            .culling
            .cull
            .as_ref()
            .unwrap()
            .failed
            .contains_key(&1)
    );
    deliver_preview(&app, loaded);
    let mut st = state.borrow_mut();
    {
        let cull = st.culling.cull.as_ref().unwrap();
        assert!(!cull.file_failed.contains(&1), "the file gave its picture");
        let shown = cull.cache.get(1).expect("up");
        assert_eq!(shown.origin(), cull::Origin::Local);
        assert!(!cull.failed.contains_key(&1), "no failure said over it");
        assert_eq!(camera_pill(cull, 1, &st.files[1]), "Local preview");
        assert_eq!(cull_status(cull, 1), "", "nothing more to say");
    }
    cull_refresh(&mut st);
    assert!(!st.culling.prefetch.asked().iter().any(|w| w.file == 1));
}

/// Culling left on another frame than the one opened before it: the
/// part asks and the dismissals of the frame opened before go, as
/// on any open (a part pasted across is the same key and shape on
/// both), and the masks' rasters are this frame's from here. Left
/// on that same frame, its asks stand, since its raster does and
/// nothing would ask again; only a pick under way is put down.
#[test]
fn leaving_culling_on_another_frame_drops_the_last_ones_asks() {
    let app = window(3);
    let (state, worker) = state_for(&app, folder(3));
    app.invoke_select(0);
    let mut st = state.borrow_mut();
    assert_eq!(st.develop.learned_of.as_ref(), Some(&st.files[0]));
    st.develop
        .part_asks
        .insert((1, 0), crate::ai::Ask::default());
    st.develop.part_dismissed.insert((1, 1));
    let pending = || crate::panel::parts::Pending {
        id: 1,
        part: crate::panel::parts::by_label("Lips").unwrap(),
        mode: greycard_edit::mask::Mode::Add,
    };
    st.develop.part_pending = Some(pending());
    // In and out on the same frame.
    enter_cull(&mut st, &app, 1);
    leave_cull(&mut st, &app, &worker, None);
    assert_eq!(st.develop.part_asks.len(), 1);
    assert_eq!(st.develop.part_dismissed.len(), 1);
    assert!(st.develop.part_pending.is_none());
    assert_eq!(st.develop.learned_of.as_ref(), Some(&st.files[0]));
    // In, and out on another.
    st.develop.part_pending = Some(pending());
    enter_cull(&mut st, &app, 1);
    st.current = Some(2);
    leave_cull(&mut st, &app, &worker, None);
    assert!(st.develop.part_pending.is_none());
    assert!(st.develop.part_asks.is_empty());
    assert!(st.develop.part_dismissed.is_empty());
    assert_eq!(st.develop.learned_of.as_ref(), Some(&st.files[2]));
}

/// Culling left on a frame of the other mosaic: the demosaic menu
/// is that frame's, from what the session knows of it, or resting
/// while nothing is known; never the frame before's list, enabled.
#[test]
fn leaving_culling_onto_an_x_trans_frame_shows_its_own_menu() {
    use crate::panel::browser::OpenMosaic;
    use greycard_core::raw::Mosaic;
    let app = window(3);
    let (state, worker) = state_for(&app, folder(3));
    let mut st = state.borrow_mut();
    let (bayer, xtrans) = (st.files[0].clone(), st.files[2].clone());
    st.develop
        .mosaics
        .insert(bayer, OpenMosaic::Known(Mosaic::Bayer));
    st.develop
        .mosaics
        .insert(xtrans.clone(), OpenMosaic::Known(Mosaic::XTrans));
    drop(st);
    app.invoke_select(0);
    assert_eq!(app.get_demosaic(), "amaze-vng4");
    assert_eq!(app.get_demosaics().row_count(), 6);
    let mut st = state.borrow_mut();
    // Into culling on the Bayer frame, across to the X-Trans one as
    // a key in the mode does, and out there.
    enter_cull(&mut st, &app, 1);
    cull_select(&mut st, &app, 2);
    leave_cull(&mut st, &app, &worker, None);
    assert_eq!(st.open_mosaic(), OpenMosaic::Known(Mosaic::XTrans));
    assert_eq!(app.get_demosaic(), "markesteijn-3-bilinear");
    let names: Vec<String> = app.get_demosaics().iter().map(|s| s.to_string()).collect();
    assert_eq!(
        names,
        [
            "markesteijn-3-bilinear",
            "markesteijn-3",
            "markesteijn-1",
            "mimizan-bilinear",
            "mimizan",
            "bilinear"
        ]
    );
    assert_eq!(app.get_demosaic_hint(), "");
    // A frame nothing is known of yet: the menu rests.
    st.develop.mosaics.remove(&xtrans);
    enter_cull(&mut st, &app, 1);
    cull_select(&mut st, &app, 2);
    leave_cull(&mut st, &app, &worker, None);
    assert_eq!(st.open_mosaic(), OpenMosaic::Unknown);
    assert_eq!(app.get_demosaic_hint(), "reading the raw");
    assert_eq!(app.get_demosaics().row_count(), 1);
    drop(st);
    // The worker's word lands, through the hop from its thread to
    // the window's: the menu fills.
    crate::STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    crate::panel::deliver::deliver(
        &app,
        crate::worker::Outcome::Mosaic {
            path: xtrans.clone(),
            mosaic: Some(Mosaic::XTrans),
        },
    );
    crate::STATE.with(|s| *s.borrow_mut() = None);
    assert_eq!(app.get_demosaic_hint(), "");
    assert_eq!(app.get_demosaic(), "markesteijn-3-bilinear");
    assert_eq!(
        state.borrow().develop.mosaics.get(&xtrans),
        Some(&OpenMosaic::Known(Mosaic::XTrans))
    );
    // An open that fails while nothing has said what the raw is:
    // the menu stops waiting and says so.
    {
        let mut st = state.borrow_mut();
        st.develop.mosaics.clear();
        enter_cull(&mut st, &app, 1);
        cull_select(&mut st, &app, 2);
        leave_cull(&mut st, &app, &worker, None);
        assert_eq!(app.get_demosaic_hint(), "reading the raw");
    }
    let generation = state.borrow().develop.generation;
    crate::STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    crate::panel::deliver::deliver(
        &app,
        crate::worker::Outcome::Failed {
            generation,
            message: "not a raw this build reads".into(),
        },
    );
    crate::STATE.with(|s| *s.borrow_mut() = None);
    assert_eq!(app.get_demosaic_hint(), "the raw could not be read");
    assert_eq!(state.borrow().open_mosaic(), OpenMosaic::Unreadable);
}

/// A raw with the camera's JPEG beside it is culled on that JPEG:
/// the loupe's wants for it name the JPEG, at the view's size and
/// at 1:1; its neighbors with none name nothing.
#[test]
fn a_raw_with_a_companion_is_culled_on_the_jpeg_beside_it() {
    let app = window(4);
    let files = folder(4);
    let (state, _worker) = state_for(&app, files.clone());
    let jpeg = files[1].with_extension("JPG");
    let mut st = state.borrow_mut();
    st.views
        .companions
        .insert(files[1].clone(), vec![jpeg.clone()]);
    st.current = Some(1);
    enter_cull(&mut st, &app, 1);
    let asked = st.culling.prefetch.asked();
    let of = |file: usize| asked.iter().filter(move |w| w.file == file);
    assert!(of(1).count() > 0, "{asked:?}");
    assert!(
        of(1).all(|w| w.picture.as_ref() == Some(&jpeg)),
        "{asked:?}"
    );
    assert!(of(2).all(|w| w.picture.is_none()), "{asked:?}");
    // At 1:1, the full copy first, from the JPEG too.
    st.develop.zoom = 1.0;
    cull_refresh(&mut st);
    let asked = st.culling.prefetch.asked();
    let full = asked
        .iter()
        .find(|w| w.file == 1 && w.size == 0)
        .expect("the full copy");
    assert_eq!(full.picture.as_ref(), Some(&jpeg));
}

/// Compare on Developed leaves its tiles' edits to the reducer: each
/// tile is near for the thumbnail pool however far it stands from the
/// rows on screen, its file is asked for the edit's picture or the
/// camera's in its place, and nothing is developed on the loupe's own
/// threads. On the camera's JPEG no tile is near.
#[test]
fn compare_on_developed_leaves_its_tiles_to_the_reducer() {
    let app = window(6);
    let (state, _worker) = state_for(&app, folder(6));
    let mut st = state.borrow_mut();
    st.views.near_rows = Some((5, 5));
    st.current = Some(1);
    st.culling.show_developed = true;
    enter_cull(&mut st, &app, 2);
    let tiles: Vec<usize> = {
        let cull = st.culling.cull.as_ref().expect("culling");
        cull.rows(&st.views.shown)
            .iter()
            .map(|&r| st.views.shown[r])
            .collect()
    };
    assert_eq!(tiles.len(), 2);
    assert_eq!(developed_tiles(&st), tiles);
    assert_eq!(st.culling.cull.as_ref().unwrap().edit_tiles, tiles);
    let near = crate::panel::browser::near_cells(&st).expect("rows on screen");
    assert!(tiles.iter().all(|t| near.contains(t)), "{near:?}");
    let far = (0..4)
        .find(|c| !tiles.contains(c))
        .expect("a frame far off");
    assert!(!near.contains(&far), "{near:?}");
    let asked = st.culling.prefetch.asked();
    for t in &tiles {
        assert!(
            asked.iter().any(|w| w.file == *t && !w.camera),
            "{t}: {asked:?}"
        );
    }
    st.culling.show_developed = false;
    cull_refresh(&mut st);
    assert!(developed_tiles(&st).is_empty());
    assert!(st.culling.cull.as_ref().unwrap().edit_tiles.is_empty());
    let near = crate::panel::browser::near_cells(&st).unwrap();
    assert!(
        tiles.iter().all(|t| *t >= 4 || !near.contains(t)),
        "{near:?}"
    );
}

/// Launched into the Loupe with the strip put away, no rows were ever
/// on screen: Compare on Developed's tiles are near all the same, with
/// the rows about the open frame, or the pool would make no edit's
/// picture for them. Outside it, nothing is near until rows are.
#[test]
fn compare_on_developed_s_tiles_are_near_before_any_rows_are_shown() {
    let app = window(6);
    let (state, _worker) = state_for(&app, folder(6));
    let mut st = state.borrow_mut();
    assert_eq!(st.views.near_rows, None);
    st.current = Some(1);
    enter_cull(&mut st, &app, 2);
    assert_eq!(
        crate::panel::browser::near_cells(&st),
        None,
        "on the camera's"
    );
    st.culling.show_developed = true;
    cull_refresh(&mut st);
    let tiles = developed_tiles(&st);
    assert_eq!(tiles.len(), 2);
    let near = crate::panel::browser::near_cells(&st).expect("the tiles near");
    assert!(tiles.iter().all(|t| near.contains(t)), "{near:?}");
    assert!(near.contains(&1), "{near:?}");
}

/// A tile's edit kept anew (`Outcome::EditedKept`, after its edit
/// changed or the reducer made it): Compare on Developed lets the
/// tile's copy go and asks for its picture again, the edit's.
#[test]
fn a_tile_s_edit_kept_anew_is_asked_for_again() {
    let app = window(6);
    let (state, worker) = state_for(&app, folder(6));
    let mut st = state.borrow_mut();
    st.current = Some(1);
    st.culling.show_developed = true;
    enter_cull(&mut st, &app, 2);
    let tile = *developed_tiles(&st)
        .iter()
        .find(|&&t| t != 1)
        .expect("a tile beside");
    let mut old = cull::Preview::new(16, 12, vec![0; 16 * 12 * 4], (16, 12), false);
    old.edited = true;
    let old = Arc::new(old);
    st.culling
        .cull
        .as_mut()
        .unwrap()
        .cache
        .insert(tile, old.clone());
    cull_refresh(&mut st);
    assert!(
        !st.culling
            .prefetch
            .asked()
            .iter()
            .any(|w| w.file == tile && w.size > 0),
        "its copy fits: not asked"
    );
    let frame = st.key_of(tile).expect("its frame");
    crate::edited::kept(&mut st, &worker, &frame);
    let cull = st.culling.cull.as_ref().unwrap();
    assert!(
        cull.cache.get(tile).is_none_or(|p| !Arc::ptr_eq(p, &old)),
        "the old copy let go"
    );
    let asked = st.culling.prefetch.asked();
    assert!(
        asked
            .iter()
            .any(|w| w.file == tile && !w.camera && w.size > 0),
        "{asked:?}"
    );
}

/// A Compare on Developed tile shows Developing over a stand-in, the
/// camera pill when unmade or zoomed onto the full JPEG, and neither
/// once developed at fit.
#[test]
fn a_tile_says_developing_while_the_camera_s_stands_in() {
    let app = window(6);
    let (state, _worker) = state_for(&app, folder(6));
    let mut st = state.borrow_mut();
    st.current = Some(1);
    st.culling.show_developed = true;
    enter_cull(&mut st, &app, 2);
    let tile = developed_tiles(&st)[0];
    let picture = |edited: bool, local: bool, full: bool| {
        let mut p = cull::Preview::new(16, 12, vec![0; 16 * 12 * 4], (16, 12), full);
        p.edited = edited;
        p.local = local;
        Arc::new(p)
    };
    let cull = st.culling.cull.as_mut().unwrap();
    assert_eq!(
        cull.tile_stand_in(tile, false, true),
        (false, true),
        "no picture read yet"
    );
    assert_eq!(
        camera_pill(cull, tile, Path::new("/x/a.CR3")),
        "Decoding..."
    );
    cull.failed.insert(tile, "no camera preview".into());
    assert_eq!(
        cull.tile_stand_in(tile, false, true),
        (true, false),
        "no camera picture, the develop on its way"
    );
    assert_eq!(cull.tile_stand_in(tile, false, false), (false, false));
    cull.failed.clear();
    cull.cache.insert(tile, picture(false, false, false));
    assert_eq!(
        cull.tile_stand_in(tile, false, true),
        (true, false),
        "camera JPEG stand-in"
    );
    assert_eq!(
        cull.tile_stand_in(tile, false, false),
        (false, true),
        "failed develop shows static Camera JPEG pill"
    );
    cull.cache.insert(tile, picture(false, true, false));
    assert_eq!(
        cull.tile_stand_in(tile, false, true),
        (true, false),
        "local preview stand-in"
    );
    cull.cache.insert(tile, picture(false, false, true));
    assert_eq!(
        cull.tile_stand_in(tile, false, true),
        (true, false),
        "a zoom to 1:1 keeps the pill"
    );
    let _ = cull.cache.drop_full();
    assert_eq!(
        cull.tile_stand_in(tile, false, true),
        (true, false),
        "back to fitted stand-in"
    );
    cull.cache.insert(tile, picture(true, false, false));
    assert_eq!(
        cull.tile_stand_in(tile, false, true),
        (false, false),
        "developed image landed"
    );
    cull.cache.insert(tile, picture(false, false, true));
    assert_eq!(
        cull.tile_stand_in(tile, false, true),
        (false, true),
        "zoomed in on the camera's full picture, the developed one made"
    );
    let _ = cull.cache.drop_full();
    assert!(cull.tile_wants_edit(tile, false));
    cull.cache.insert(tile, picture(false, false, false));
    st.culling.show_developed = false;
    cull_refresh(&mut st);
    assert_eq!(
        st.culling
            .cull
            .as_ref()
            .unwrap()
            .tile_stand_in(tile, false, true),
        (false, false)
    );
}

/// Offline roots, failed file reads, and a disabled thumbnail cache
/// clear Developing on a Compare tile.
#[test]
fn a_tile_with_no_develop_coming_does_not_say_developing() {
    let (_app, state, worker, tiles) = compare_developed(2);
    let tile = tiles[0];
    let dir = std::env::temp_dir().join(format!("greycard-tile-no-develop-{}", std::process::id()));
    let cache = |cap: u64| {
        Some(greycard_library::thumbs::Thumbs::at(
            dir.join("thumbs"),
            cap,
        ))
    };
    let mut local = cull::Preview::new(16, 12, vec![0; 16 * 12 * 4], (16, 12), false);
    local.local = true;
    let mut st = state.borrow_mut();
    let cull = st.culling.cull.as_mut().unwrap();
    cull.cache.insert(tile, Arc::new(local));
    let pills = |st: &State| {
        let t = tile_edit(st, Some(&worker), tile);
        assert!(!t.failed, "nothing failed");
        let cull = st.culling.cull.as_ref().unwrap();
        cull.tile_stand_in(tile, t.edited, t.coming)
    };
    worker.set_thumb_cache(cache(1 << 20));
    assert_eq!(pills(&st), (true, false), "on its way");
    worker.note_thumbs_cap(0);
    assert_eq!(pills(&st), (false, true), "the cache off");
    worker.note_thumbs_cap(1 << 20);
    let root = st.path_of(tile).parent().unwrap().to_path_buf();
    st.views.library.offline.insert(root.clone());
    assert_eq!(pills(&st), (false, true), "offline");
    st.views.library.offline.remove(&root);
    assert_eq!(pills(&st), (true, false), "back");
    st.culling.cull.as_mut().unwrap().file_failed.insert(tile);
    assert_eq!(pills(&st), (false, true), "its file not read");
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// Compare tiles re-request their develops when an offline root returns
/// or the thumbnail cache is re-enabled.
#[test]
fn tiles_ask_again_once_a_develop_can_be_made() {
    let (app, state, worker, tiles) = compare_developed(2);
    let dir = std::env::temp_dir().join(format!("greycard-tiles-again-{}", std::process::id()));
    let asked = |st: &mut State| {
        let keys: Vec<_> = tiles.iter().map(|&c| st.key_of(c).unwrap()).collect();
        let all = keys.iter().all(|k| st.views.asked_again.contains_key(k));
        st.views.asked_again.clear();
        all
    };
    {
        let mut st = state.borrow_mut();
        let root = st.path_of(tiles[0]).parent().unwrap().to_path_buf();
        asked(&mut st);
        let (away, back) = ([root].into(), Default::default());
        let cull = st.culling.cull.as_mut().unwrap();
        cull.failed.insert(tiles[0], "gone".into());
        cull.file_failed.insert(tiles[1]);
        crate::rows::roots_changed(&mut st, &worker, &away, &back);
        assert!(asked(&mut st), "back online");
        let cull = st.culling.cull.as_ref().unwrap();
        assert!(cull.failed.is_empty() && cull.file_failed.is_empty());
    }
    worker.set_thumb_cache(Some(greycard_library::thumbs::Thumbs::at(
        dir.join("thumbs"),
        0,
    )));
    crate::panel::prefs::cache_on_again();
    assert!(asked(&mut state.borrow_mut()), "the cache on");
    drop(app);
    crate::testing::remove_scratch(state, &dir);
}

/// Compare versions on Camera JPEG keeps its edited tiles in
/// `near_cells`.
#[test]
fn compare_versions_edited_tiles_are_near() {
    let (_app, state, _worker, tiles) = compare_developed(2);
    let mut st = state.borrow_mut();
    let path = st.path_of(tiles[0]).clone();
    let file = st.cells[tiles[0]].file;
    st.sidecars[file] = {
        let mut edit = Edit::for_picture();
        edit.light.exposure = 1.0;
        Sidecar {
            line: greycard_edit::Line::of(edit, 0).unwrap(),
            ..Default::default()
        }
    };
    let cull = st.culling.cull.as_mut().unwrap();
    cull.edits = false;
    assert!(edit_tiles(&st).is_empty(), "the camera's, of two frames");
    let cull = st.culling.cull.as_mut().unwrap();
    cull.versions_of = Some(path);
    cull.set = Some(tiles.clone());
    assert_eq!(edit_tiles(&st), [tiles[0]], "the edited one");
    st.views.near_rows = None;
    let near = crate::panel::browser::near_cells(&st).expect("some are near");
    assert!(near.contains(&tiles[0]));
}

/// Loupe and Compare keep the status line, hiding "decoding..." and
/// "developing..." in Loupe on Developed. Pills sit above the status
/// plate.
#[test]
fn the_status_line_shows_in_the_loupe_and_compare() {
    use i_slint_backend_testing::ElementHandle;
    let (app, state, _worker, _tiles) = compare_developed(2);
    let find = |id: &str| ElementHandle::find_by_element_id(&app, id).next();
    let plate = || {
        let plate = find("Viewport::plate").expect("the plate");
        (plate.absolute_position().y, plate.size().height)
    };
    let words = || {
        let text = find("Viewport::status-text").expect("the status line");
        text.accessible_label().unwrap_or_default().to_string()
    };
    app.set_status("a move is still under way".into());
    assert_eq!(words(), "a move is still under way", "in Compare");
    let clear = |id: &str| {
        let pill = find(id).unwrap_or_else(|| panic!("{id} up"));
        let foot = pill.absolute_position().y + pill.size().height;
        assert!(foot <= plate().0, "{id} clear of the line");
        foot
    };
    let tile = |developing| CompareTile {
        w: 300.0,
        h: app.get_view_height() as f32 / app.window().scale_factor(),
        developing,
        picture: if developing { "" } else { "Camera preview" }.into(),
        ..Default::default()
    };
    for (developing, id) in [
        (true, "Viewport::tile-developing"),
        (false, "Viewport::tile-camera"),
    ] {
        app.set_compare_tiles(ModelRc::new(VecModel::from(vec![tile(developing)])));
        app.set_status("a move is still under way".into());
        let up = clear(id);
        // Empty status lowers the pill back to the tile bottom.
        app.set_status("".into());
        let pill = find(id).unwrap();
        assert!(pill.absolute_position().y + pill.size().height > up);
    }
    app.set_compare_tiles(ModelRc::default());
    // Library Loupe on Developed.
    state.borrow_mut().culling.cull = None;
    app.set_culling(false);
    app.set_cull_developed(true);
    app.set_busy(true);
    app.set_status("developing...".into());
    assert_eq!(app.get_plate_status(), "", "the pill says it");
    app.set_status("decoding...".into());
    assert_eq!(app.get_plate_status(), "", "nor the open's");
    assert!(find("Viewport::loupe-developing").is_some());
    app.set_status("a move is still under way".into());
    assert_eq!(words(), "a move is still under way");
    clear("Viewport::loupe-developing");
    // Develop keeps "developing..." on the status line.
    app.set_cull_developed(false);
    app.set_status("developing...".into());
    assert_eq!(app.get_plate_status(), "developing...");
}

/// A frame read ahead as a neighbor holds the camera's picture. When it
/// becomes a tile of Compare on Developed it is read again, since its
/// developed picture may be kept already and then no develop ends to
/// bring it.
#[test]
fn a_neighbor_that_becomes_a_tile_is_read_again() {
    let app = window(6);
    let (state, _worker) = state_for(&app, folder(6));
    let mut st = state.borrow_mut();
    st.current = Some(1);
    st.culling.show_developed = true;
    enter_cull(&mut st, &app, 2);
    let tiles = developed_tiles(&st);
    let neighbor = (0..st.cells.len())
        .find(|c| !tiles.contains(c))
        .expect("a frame beside the tiles");
    let picture = || {
        Arc::new(cull::Preview::new(
            16,
            12,
            vec![0; 16 * 12 * 4],
            (16, 12),
            false,
        ))
    };
    let row = cull::row_of_shown(&st.views.shown, neighbor).unwrap();
    {
        let cull = st.culling.cull.as_mut().unwrap();
        cull.cache.insert(neighbor, picture());
        cull.pair = None;
        cull.anchor = row;
    }
    st.current = Some(neighbor);
    st.culling.prefetch.record();
    cull_refresh(&mut st);
    assert!(developed_tiles(&st).contains(&neighbor), "a tile now");
    let asked = st.culling.prefetch.asked();
    assert!(
        asked.iter().any(|w| w.file == neighbor && w.size > 0),
        "read again: {asked:?}"
    );
}

/// Compare of `count` on Developed in a window of its own, frame 1 open,
/// with its tiles.
fn compare_developed(count: usize) -> (App, Rc<Shared>, Rc<Worker>, Vec<usize>) {
    let app = window(4);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let tiles = {
        let mut st = state.borrow_mut();
        st.culling.show_developed = true;
        enter_cull(&mut st, &app, count);
        developed_tiles(&st)
    };
    crate::testing::settle(&app);
    (app, state, worker, tiles)
}

/// The camera's picture of a frame that became a tile between its read's
/// last look and its landing is up, and the frame read again for its
/// developed one; the camera's of a tile's own read is not.
#[test]
fn a_picture_read_before_its_frame_was_a_tile_is_read_again() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    for before_tile in [true, false] {
        let loaded = {
            let st = state.borrow();
            st.culling.prefetch.record();
            let mut p = cull::Preview::new(8, 6, vec![0; 192], (6000, 4000), false);
            p.before_tile = before_tile;
            cull::Loaded::Ok {
                file: other,
                frame: st.key_of(other).unwrap(),
                size: 1024,
                preview: Arc::new(p),
            }
        };
        deliver_preview(&app, loaded);
        let mut st = state.borrow_mut();
        assert!(st.culling.cull.as_ref().unwrap().cache.get(other).is_some());
        if !before_tile {
            cull_refresh(&mut st);
        }
        let asked = st.culling.prefetch.asked();
        assert_eq!(asked.iter().any(|w| w.file == other), before_tile);
    }
}

/// The camera's picture of `cell`, as a read of its file brings it.
fn camera_read(st: &State, cell: usize, before_tile: bool) -> cull::Loaded {
    let mut p = cull::Preview::new(8, 6, vec![0; 192], (6000, 4000), false);
    p.before_tile = before_tile;
    cull::Loaded::Ok {
        file: cell,
        frame: st.key_of(cell).unwrap(),
        size: 1024,
        preview: Arc::new(p),
    }
}

/// Whether `cell`'s file is on the list last asked for, at the view's size.
fn wanted(st: &State, cell: usize) -> bool {
    let asked = st.culling.prefetch.asked();
    asked.iter().any(|w| w.file == cell && w.size > 0)
}

/// A filter that hides frames before Compare on Developed's tiles tells
/// the worker of the rows they stood on, until the tiles stand on their
/// new ones: the same frames, which the worker is told of again.
#[test]
fn a_filter_change_leaves_the_worker_with_the_tiles_on_screen() {
    let app = window(10);
    let (state, worker) = state_for(&app, folder(10));
    crate::WORKER.with(|w| *w.borrow_mut() = Some(worker.clone()));
    let mut st = state.borrow_mut();
    st.current = Some(5);
    st.culling.show_developed = true;
    enter_cull(&mut st, &app, 2);
    st.culling.cull.as_mut().unwrap().anchor = 5;
    cull_refresh(&mut st);
    assert_eq!(developed_tiles(&st), [5, 6]);
    for c in [0, 1] {
        st.sidecars[c].meta.flag = meta::Flag::Reject;
    }
    st.views.filter = filter::Filter::from_name("No rejects").expect("it parses");
    rebuild_browser(&mut st, &app);
    assert_eq!(st.views.shown, (2..10).collect::<Vec<_>>());
    cull_select(&mut st, &app, 5);
    let tiles = developed_tiles(&st);
    assert!(tiles.contains(&5), "{tiles:?}");
    for &t in &tiles {
        let frame = st.key_of(t).unwrap();
        assert!(worker.edited().tile_fresh(&frame).is_some(), "{t}");
    }
    crate::WORKER.with(|w| *w.borrow_mut() = None);
}

/// Reads that never find their frame a tile end: each develop's end has
/// its tile read once, and the landings of all of them once more.
#[test]
fn a_tile_whose_develops_go_stale_is_not_read_without_end() {
    let (app, state, worker, tiles) = compare_developed(2);
    let tile = *tiles.iter().find(|&&t| t != 1).unwrap();
    let mut reads = 0;
    for _ in 0..3 {
        let frame = state.borrow().key_of(tile).unwrap();
        crate::edited::kept(&mut state.borrow_mut(), &worker, &frame);
        while wanted(&state.borrow(), tile) {
            reads += 1;
            assert!(reads < 20, "read without end");
            let loaded = camera_read(&state.borrow(), tile, true);
            deliver_preview(&app, loaded);
            cull_refresh(&mut state.borrow_mut());
        }
    }
    assert_eq!(reads, 3 + 1);
}

/// A tile on the camera's picture whose develop ended with none kept
/// stays on it while it is read again.
#[test]
fn a_stale_tile_keeps_its_picture_up_until_the_next_lands() {
    let (app, state, worker, tiles) = compare_developed(2);
    let tile = *tiles.iter().find(|&&t| t != 1).unwrap();
    let loaded = camera_read(&state.borrow(), tile, false);
    deliver_preview(&app, loaded);
    let mut st = state.borrow_mut();
    let frame = st.key_of(tile).unwrap();
    crate::edited::kept(&mut st, &worker, &frame);
    assert!(wanted(&st, tile), "read again");
    let cull = st.culling.cull.as_ref().unwrap();
    assert!(cull.cache.get(tile).is_some(), "not blank meanwhile");
}

/// A tile's second read fails (a share gone a moment): its picture stays
/// and is no failure, and the next develop's end has it read as ever.
#[test]
fn a_tile_whose_second_read_fails_keeps_its_picture() {
    let (app, state, worker, tiles) = compare_developed(2);
    let tile = *tiles.iter().find(|&&t| t != 1).unwrap();
    let loaded = camera_read(&state.borrow(), tile, true);
    deliver_preview(&app, loaded);
    assert!(wanted(&state.borrow(), tile), "read again");
    let frame = state.borrow().key_of(tile).unwrap();
    deliver_preview(
        &app,
        cull::Loaded::Failed {
            file: tile,
            frame: frame.clone(),
            size: 1024,
            message: "gone".into(),
        },
    );
    let mut st = state.borrow_mut();
    let cull = st.culling.cull.as_ref().unwrap();
    assert!(cull.cache.get(tile).is_some() && !cull.failed.contains_key(&tile));
    cull_refresh(&mut st);
    assert!(!wanted(&st, tile), "let be");
    crate::edited::kept(&mut st, &worker, &frame);
    assert!(wanted(&st, tile), "its develop ended");
}

/// Another list's cells are not the tiles of the last one's.
#[test]
fn another_list_forgets_the_tiles_of_the_last() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let tile = *tiles.iter().find(|&&t| t != 1).unwrap();
    let loaded = camera_read(&state.borrow(), tile, true);
    deliver_preview(&app, loaded);
    let mut st = state.borrow_mut();
    let cull = st.culling.cull.as_mut().unwrap();
    assert!(!cull.edit_tiles.is_empty() && !cull.read_before_tile.is_empty());
    cull.clear_failures();
    assert!(cull.edit_tiles.is_empty() && cull.read_before_tile.is_empty());
    assert!(cull.reread.is_empty());
}

/// Compare on Developed's tile of a frame never edited: the reducer
/// makes its picture at the edit the one-frame view opens it with, under
/// that edit's key, so the two share what is kept; nothing is written
/// beside it, and its thumbnail stays the camera's. An edited tile shows
/// its own edit as before, and once Compare is left no tile is told.
#[test]
fn a_never_edited_tile_is_made_at_the_one_frame_view_s_edit() {
    use crate::edited_pictures::{BIG, Picture, Shows};
    use std::time::{Duration, Instant};
    let dir = crate::testing::scratch_dir("never-edited-tile");
    let files: Vec<PathBuf> = ["a.png", "b.png", "c.png"]
        .iter()
        .map(|name| {
            let path = dir.join(name);
            image::RgbImage::from_fn(300, 200, |x, y| {
                image::Rgb([(30 + x / 6) as u8, (40 + y / 5) as u8, 50])
            })
            .save(&path)
            .unwrap();
            path
        })
        .collect();
    let app = window(3);
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let worker = Rc::new(Worker::new(move |o| {
        let _ = tx.lock().unwrap().send(o);
    }));
    worker.set_thumb_cache(Some(
        greycard_library::thumbs::Thumbs::at(
            dir.join("thumbs"),
            greycard_library::thumbs::DEFAULT_CAP,
        )
        .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
    ));
    let state = crate::testing::state_with(&app, files.clone(), worker.clone());
    crate::WORKER.with(|w| *w.borrow_mut() = Some(worker.clone()));
    let edited = worker.edited();
    let (tile, frame, pinned, opens) = {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        // Each held as the one-frame view's read holds it, never edited.
        for i in 0..files.len() {
            st.sidecars[i] = crate::rows::from_disk_knowing(
                &files[i],
                st.window.sidecars(),
                &st.window.fresh(),
                crate::rows::Ask::NOTHING,
            )
            .sidecar;
        }
        // Open in the editor as its own read holds it: the panel's edit
        // is its line's, so leaving the editor saves nothing of it.
        let open = st.sidecars[0].current().clone();
        show_edit(&st, &open, &app, None);
        st.develop.edit = open;
        st.current = Some(0);
        st.culling.show_developed = true;
        crate::panel::browser::rebuild_browser(&mut st, &app);
        crate::edited::note_list(&st, &worker);
        enter_cull(&mut st, &app, 2);
        let tile = *developed_tiles(&st)
            .iter()
            .find(|&&t| t != 0)
            .expect("a tile beside");
        let opens = st.line(tile).unwrap().current().clone();
        (tile, st.key_of(tile).unwrap(), st.key_of(0).unwrap(), opens)
    };
    assert!(!crate::edited::held_edited(&state.borrow(), tile));
    let hash = greycard_library::hash_file(&frame.path).unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    let key = loop {
        if let Shows::Edit(key) = edited.shows_tile(&frame)
            && edited.lookup(&hash, BIG, Shows::Edit(key)).is_some()
        {
            break key;
        }
        assert!(Instant::now() < deadline, "waiting for the tile's picture");
        let _ = rx.recv_timeout(Duration::from_millis(100));
    };
    assert_eq!(
        key,
        edited.key_of(&frame.path, &opens),
        "the one-frame view's"
    );
    assert_eq!(edited.picture(&frame).0, Picture::Camera, "its thumbnail's");
    let mut beside: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "thumbs")
        .collect();
    beside.sort();
    assert_eq!(beside, ["a.png", "b.png", "c.png"], "nothing written");
    // An edited tile: its own edit's pictures.
    assert!(edited.note(&pinned, true, None, None));
    edited.settle_key(&pinned, "ab", 5, None);
    assert_eq!(edited.shows_tile(&pinned), Shows::Edit(5));
    // Out of Compare: no tile told.
    {
        let mut st = state.borrow_mut();
        leave_cull(&mut st, &app, &worker, None);
    }
    assert_eq!(edited.shows_tile(&frame), Shows::Camera);
    crate::WORKER.with(|w| *w.borrow_mut() = None);
    assert!(worker.stop_all(Duration::from_secs(20)), "the worker stops");
    crate::testing::remove_scratch(state, &dir);
}

/// The loupe's want of the frame on screen is marked so, and so never
/// waits at the gate on the buffers a file's length, and so are its two
/// neighbors', the next an arrow shows; farther reads ahead are not.
#[test]
fn the_loupe_marks_the_frame_on_screen() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    let mut st = state.borrow_mut();
    st.current = Some(1);
    enter_cull(&mut st, &app, 1);
    let asked = st.culling.prefetch.asked();
    let files: Vec<_> = asked
        .iter()
        .filter(|w| w.from == crate::cull::Source::File)
        .collect();
    for f in [0, 1, 2] {
        assert!(
            files.iter().any(|w| w.file == f && w.on_screen()),
            "{f}: {asked:?}"
        );
    }
    assert!(files.iter().any(|w| w.file == 3), "{asked:?}");
    assert!(
        files.iter().all(|w| w.file != 3 || !w.on_screen()),
        "{asked:?}"
    );
    st.develop.zoom = 1.0;
    cull_refresh(&mut st);
    let asked = st.culling.prefetch.asked();
    let full = asked
        .iter()
        .find(|w| w.file == 1 && w.size == 0)
        .expect("the full copy");
    assert!(full.on_screen());
}

/// Two frames compared at 1:1: each is asked for at its full size,
/// the chosen one first, each is held whole once delivered, and a
/// frame that leaves the set lets its copy go. A full copy of a
/// frame not shown is not taken in.
#[test]
fn two_frames_compared_at_one_to_one_are_each_held_whole() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    {
        let mut st = state.borrow_mut();
        st.current = Some(1);
        enter_cull(&mut st, &app, 2);
        st.develop.zoom = 1.0;
        cull_refresh(&mut st);
        let asked = st.culling.prefetch.asked();
        let full: Vec<usize> = asked
            .iter()
            .filter(|w| w.size == 0)
            .map(|w| w.file)
            .collect();
        assert_eq!(full, vec![1, 0], "{asked:?}");
        assert!(asked.iter().position(|w| w.size != 0) >= Some(2));
    }
    let whole = |st: &State, file: usize| cull::Loaded::Ok {
        file,
        frame: st.key_of(file).unwrap(),
        size: 0,
        preview: Arc::new(cull::Preview::new(8, 6, vec![0; 192], (8, 6), true)),
    };
    // The log waits for the set: one frame in is not it.
    let loaded = whole(&state.borrow(), 1);
    deliver_preview(&app, loaded);
    assert_eq!(
        state.borrow().culling.cull.as_ref().unwrap().full_said,
        None
    );
    for file in [0, 3] {
        let loaded = whole(&state.borrow(), file);
        deliver_preview(&app, loaded);
    }
    {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().unwrap();
        assert!(cull.cache.has_own_size(0) && cull.cache.has_own_size(1));
        assert!(cull.cache.full(3).is_none(), "frame 3 is not shown");
        assert_eq!(cull.full_said.as_deref(), Some(&[0, 1][..]));
    }
    // On to frame 2: the set is 1 and 2, so frame 0's copy goes, 1
    // keeps its own, and 2 is asked for whole.
    let mut st = state.borrow_mut();
    cull_select(&mut st, &app, 2);
    let cull = st.culling.cull.as_ref().unwrap();
    assert!(cull.cache.full(0).is_none() && cull.cache.full(1).is_some());
    let asked = st.culling.prefetch.asked();
    let full: Vec<usize> = asked
        .iter()
        .filter(|w| w.size == 0)
        .map(|w| w.file)
        .collect();
    assert_eq!(full, vec![2], "{asked:?}");
}

/// The full sizes put at the front of the queue since `from`.
fn pushed_whole(st: &State, from: usize) -> Vec<usize> {
    let mut files: Vec<usize> = st.culling.prefetch.pushed()[from..]
        .iter()
        .filter(|w| w.size == 0)
        .map(|w| w.file)
        .collect();
    files.sort_unstable();
    files
}

/// Asks a fit drops from the queue are asked again at the next 1:1:
/// a frame still waiting for its full copy when the view was fitted,
/// and the selection moved within the set, is not left soft.
#[test]
fn a_fit_and_an_arrow_within_the_set_leave_no_ask_behind() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    let mut st = state.borrow_mut();
    st.current = Some(1);
    enter_cull(&mut st, &app, 2);
    st.develop.zoom = 1.0;
    ask_whole(&mut st);
    assert_eq!(pushed_whole(&st, 0), vec![0, 1]);
    // Fitted, the copies let go, then an arrow onto frame 0, which
    // keeps the set at 0 and 1; its list asks for nothing whole.
    st.develop.zoom = 0.0;
    let _ = st.culling.cull.as_mut().unwrap().cache.drop_full();
    cull_select(&mut st, &app, 0);
    assert!(st.culling.cull.as_ref().unwrap().full_asked.is_empty());
    // 1:1 again: both are asked for.
    let from = st.culling.prefetch.pushed().len();
    st.develop.zoom = 1.0;
    ask_whole(&mut st);
    assert_eq!(pushed_whole(&st, from), vec![0, 1]);
}

/// A new list forgets what was asked of the last one's numbers: a
/// cell of the same number at 1:1 is asked for whole.
#[test]
fn a_new_list_forgets_the_full_asks_of_the_last() {
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        enter_cull(&mut st, &app, 1);
        st.develop.zoom = 1.0;
        ask_whole(&mut st);
        assert_eq!(pushed_whole(&st, 0), vec![0]);
    }
    let files: Vec<PathBuf> = (0..4)
        .map(|i| PathBuf::from(format!("/other/B_{i}.CR3")))
        .collect();
    let held: Vec<_> = files
        .iter()
        .map(|f| crate::rows::from_disk(f, None, &Default::default()))
        .collect();
    crate::panel::browser::open_loaded(&state, &app, &worker, files, held, true, 0);
    let mut st = state.borrow_mut();
    assert!(st.culling.cull.as_ref().unwrap().full_asked.is_empty());
    // Frame 0 of the new list, at 1:1 (as Space leaves it: no list).
    let from = st.culling.prefetch.pushed().len();
    st.current = Some(0);
    st.develop.zoom = 1.0;
    ask_whole(&mut st);
    assert_eq!(pushed_whole(&st, from), vec![0]);
}

/// A versions compare at 1:1 asks for the chosen tile's camera JPEG
/// whole and no other: its versions share that JPEG, and the other
/// tiles keep the pictures of their edits.
#[test]
fn a_versions_compare_at_one_to_one_holds_the_chosen_tile_alone_whole() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    {
        let mut st = state.borrow_mut();
        st.current = Some(1);
        enter_cull(&mut st, &app, 2);
        let path = st.path_of(1).clone();
        let cull = st.culling.cull.as_mut().unwrap();
        cull.versions_of = Some(path);
        cull.set = Some(vec![0, 1]);
        st.develop.zoom = 1.0;
        cull_refresh(&mut st);
        let asked = st.culling.prefetch.asked();
        let full: Vec<usize> = asked
            .iter()
            .filter(|w| w.size == 0)
            .map(|w| w.file)
            .collect();
        assert_eq!(full, vec![1], "{asked:?}");
    }
    let whole = |st: &State, file: usize| cull::Loaded::Ok {
        file,
        frame: st.key_of(file).unwrap(),
        size: 0,
        preview: Arc::new(cull::Preview::new(8, 6, vec![0; 192], (8, 6), true)),
    };
    for file in [1, 0] {
        let loaded = whole(&state.borrow(), file);
        deliver_preview(&app, loaded);
    }
    let st = state.borrow();
    let cull = st.culling.cull.as_ref().unwrap();
    assert!(cull.cache.full(1).is_some() && cull.cache.full(0).is_none());
}

/// In Compare versions zoomed in, the tiles that keep their edit
/// pictures are the ones labeled as such.
#[test]
fn a_versions_tile_zoomed_on_its_edit_is_labeled() {
    let mut cull = Cull::new("".into(), 1024);
    let picture = |edited| {
        let mut p = cull::Preview::new(8, 6, vec![0; 192], (8, 6), false);
        p.edited = edited;
        Arc::new(p)
    };
    cull.cache.insert(0, picture(true));
    cull.cache.insert(1, picture(true));
    cull.cache.insert(2, picture(false));
    assert!(!cull.zoomed_on_edit(0, &[]), "before the first draw");
    cull.magnified = Some(vec![0, 1, 2]);
    assert!(cull.zoomed_on_edit(0, &[1]));
    assert!(!cull.zoomed_on_edit(1, &[1]), "its camera JPEG is loaded");
    assert!(!cull.zoomed_on_edit(2, &[1]), "the camera's picture");
    cull.magnified = Some(Vec::new());
    assert!(!cull.zoomed_on_edit(0, &[]), "at a fit");
}

/// The pill of each Compare tile zoomed in: in Compare versions the
/// chosen tile names its camera JPEG and the others say they are on
/// their edits, and in any other Compare no tile says so while its
/// camera JPEG is on its way.
#[test]
fn the_tile_pill_says_which_tiles_stay_on_their_edits() {
    let mut cull = Cull::new("".into(), 1024);
    let picture = |edited| {
        let mut p = cull::Preview::new(8, 6, vec![0; 192], (8, 6), false);
        p.edited = edited;
        Arc::new(p)
    };
    let raw = Path::new("a.nef");
    let shown = [0, 1];
    cull.compare = 2;
    cull.edits = true;
    cull.cache.insert(0, picture(true));
    cull.cache.insert(1, picture(true));
    cull.magnified = Some(vec![0, 1]);
    // Compare on Developed: both tiles load their camera JPEG.
    let whole = cull.whole(1, &shown);
    assert_eq!(whole, [1, 0]);
    assert_eq!(tile_pill(&cull, 0, raw, false, &whole), "");
    assert_eq!(tile_pill(&cull, 1, raw, false, &whole), "");
    // Compare versions: the chosen tile alone does.
    cull.versions_of = Some(PathBuf::from("a.nef"));
    cull.set = Some(vec![0, 1]);
    let whole = cull.whole(1, &shown);
    assert_eq!(whole, [1]);
    assert_eq!(tile_pill(&cull, 0, raw, false, &whole), "Edit preview");
    assert_eq!(tile_pill(&cull, 1, raw, false, &whole), "");
    // A tile meant to show the camera's picture and still on an edit
    // picture kept from Developed says what it is drawn from.
    assert_eq!(tile_pill(&cull, 0, raw, true, &whole), "Edit preview");
    // The other tile chosen: the label moves with it.
    let whole = cull.whole(0, &shown);
    assert_eq!(tile_pill(&cull, 0, raw, false, &whole), "");
    assert_eq!(tile_pill(&cull, 1, raw, false, &whole), "Edit preview");
    // A tile held at its fit is not labeled.
    cull.magnified = Some(vec![0]);
    let whole = cull.whole(0, &shown);
    assert_eq!(tile_pill(&cull, 1, raw, false, &whole), "");
    // On the camera's picture a tile names it, zoomed or not.
    cull.cache.insert(1, picture(false));
    cull.magnified = Some(vec![0, 1]);
    let whole = cull.whole(0, &shown);
    assert_eq!(
        tile_pill(&cull, 1, raw, true, &whole),
        "Small camera preview"
    );
    // No picture yet.
    assert_eq!(tile_pill(&cull, 2, raw, false, &whole), "");
}

/// The frame's full-size copy held from 1:1 and no view-size one
/// (the compare view entered from 1:1 sets the fit and asks again
/// before the next frame lets the full copy go): the view-size copy
/// is asked for all the same, or its tile would stay blank.
#[test]
fn a_held_full_copy_does_not_stand_in_for_the_view_size_one() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    let mut st = state.borrow_mut();
    st.current = Some(1);
    enter_cull(&mut st, &app, 1);
    let size = st.culling.cull.as_ref().unwrap().size;
    let full = Arc::new(cull::Preview::new(8, 6, vec![0; 192], (8192, 5464), true));
    st.culling.cull.as_mut().unwrap().cache.insert(1, full);
    st.develop.zoom = 0.0;
    cull_refresh(&mut st);
    let asked = st.culling.prefetch.asked();
    assert!(
        asked
            .iter()
            .any(|w| w.file == 1 && w.size == size && w.from == cull::Source::File),
        "{asked:?}"
    );
}

/// A frame chosen in the develop view shows its camera JPEG at
/// once and keeps it until its develop lands, and the panel takes
/// its readings of the developed picture off the screen while it
/// is up. Driven through the window's own select callback.
#[test]
fn a_frame_chosen_shows_its_camera_picture_until_its_develop_lands() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    // A scope and a navigator from the frame before it, and the
    // color under a pointer resting on the picture.
    app.set_nav_partial(true);
    app.set_clip_highlights_lit(true);
    app.set_scope_readout("R 1  G 2  B 3  L 2".into());
    app.set_scope_marks(ModelRc::new(VecModel::from(vec![ScopeMark {
        x: 0.5,
        y: 0.5,
        channel: 3,
    }])));
    state.borrow_mut().develop.hover = Some((300.0, 200.0));
    app.invoke_select(1);
    {
        let st = state.borrow();
        let wait = st
            .culling
            .placeholder
            .as_ref()
            .expect("a frame is waited on");
        assert_eq!(wait.file, 1);
        assert!(!wait.up(), "nothing stands in until the JPEG is decoded");
        assert_eq!(standing_in(&st), None);
    }
    assert!(
        !app.get_placeholder(),
        "the picture on screen is still ours"
    );

    // The decode comes back: the camera's picture stands in.
    let loaded = camera_picture(&state.borrow(), 1, (8192, 5464));
    deliver_preview(&app, loaded);
    {
        let st = state.borrow();
        assert!(st.culling.placeholder.as_ref().unwrap().up());
        assert_eq!(standing_in(&st), Some(1));
        assert_eq!(st.develop.zoom, 0.0, "a placeholder is the fit view's");
    }
    assert!(app.get_placeholder());
    assert_eq!(
        app.get_placeholder_status(),
        "camera preview: the camera JPEG, 8192 \u{d7} 5464, fitted; developing..."
    );
    // The readings of a picture that is not on screen wait.
    assert!(!app.get_nav_partial());
    assert!(!app.get_clip_highlights_lit());
    assert!(state.borrow().develop.bins.is_none());
    assert_eq!(app.get_scope_picture().size().width, 0);
    assert_eq!(app.get_scope_readout(), "");
    assert_eq!(app.get_scope_marks().row_count(), 0);

    // The develop lands: ours takes its place and the panel comes
    // back to it.
    let generation = state.borrow().develop.generation;
    assert!(develop_landed(&mut state.borrow_mut(), &app, generation));
    assert!(!app.get_placeholder());
    assert_eq!(app.get_placeholder_status(), "");
    assert!(state.borrow().culling.placeholder.is_none());
    assert!(
        state
            .borrow()
            .culling
            .hold
            .as_ref()
            .unwrap()
            .cache
            .get(1)
            .is_some(),
        "the picture is kept for the arrow back"
    );
}

/// The command line's zoom stands through the first file's camera
/// picture, as it does into the develop, and the line under it
/// says so; a frame opened from one that is on screen still opens
/// fitted.
#[test]
fn the_command_lines_zoom_stands_through_the_first_placeholder() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    state.borrow_mut().develop.zoom = 1.0;
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (8192, 5464));
    deliver_preview(&app, loaded);
    assert_eq!(standing_in(&state.borrow()), Some(1));
    assert_eq!(state.borrow().develop.zoom, 1.0, "the command line's zoom");
    assert_eq!(
        app.get_placeholder_status(),
        "camera preview: the camera JPEG, 8192 \u{d7} 5464, 100%, \
         screen-size copy until the full one decodes; developing..."
    );

    // Its develop lands at that zoom, and the user moves on from
    // it: the next frame is fitted.
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(&app, developed(generation, (6000, 4000)));
    assert_eq!(state.borrow().develop.zoom, 1.0, "the develop keeps it");
    state.borrow_mut().develop.base_white = Some(crate::worker::WhiteBase::IDENTITY);
    app.invoke_select(2);
    assert!(
        state.borrow().develop.held.is_some(),
        "the picture on screen is held"
    );
    let loaded = camera_picture(&state.borrow(), 2, (8192, 5464));
    deliver_preview(&app, loaded);
    assert_eq!(standing_in(&state.borrow()), Some(2));
    assert_eq!(
        state.borrow().develop.zoom,
        0.0,
        "a later frame opens fitted"
    );
    assert!(
        app.get_placeholder_status()
            .ends_with("fitted; developing...")
    );
}

/// A run started in culling (`--cull`) opens its first file in the
/// loupe, where no mask is painted: the command line's mask and
/// patch go with that open, and are not left for a frame opened
/// later.
#[test]
fn a_first_open_in_culling_leaves_no_mask_for_a_later_frame() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    {
        let mut st = state.borrow_mut();
        st.launch.show_mask = Some(0);
        st.launch.show_patch = Some(0);
        st.launch.cull_at_start = Some(1);
    }
    app.invoke_select(1);
    let st = state.borrow();
    assert!(st.culling.cull.is_some());
    assert!(st.launch.opened);
    assert_eq!((st.launch.show_mask, st.launch.show_patch), (None, None));
    assert!(
        !st.launch.zoom_stands,
        "no develop for the zoom to stand into"
    );
}

/// The frame on screen deleted, zoomed in: the nearest frame left
/// opens fitted, as a click on it would, and not at the zoom the
/// deleted one was at. With no frame current there is nothing to
/// leave, so only the open's being the session's first or not can
/// say the zoom is the command line's.
#[test]
fn a_frame_after_one_deleted_while_zoomed_opens_fitted() {
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(&app, developed(generation, (6000, 4000)));
    {
        let mut st = state.borrow_mut();
        st.develop.base_white = Some(crate::worker::WhiteBase::IDENTITY);
        st.develop.zoom = 2.0;
    }
    drop_files(&mut state.borrow_mut(), &app, &worker, &[1], "gone".into());
    assert_eq!(state.borrow().current, None);
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (8192, 5464));
    deliver_preview(&app, loaded);
    assert_eq!(standing_in(&state.borrow()), Some(1));
    assert_eq!(
        state.borrow().develop.zoom,
        0.0,
        "fitted under the camera's picture"
    );
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(&app, developed(generation, (6000, 4000)));
    assert_eq!(state.borrow().develop.zoom, 0.0, "and under the develop");
}

/// Frame `file` chosen in Develop after a developed one, so the
/// picture on screen is held, with its camera picture of `source`
/// standing in (and its focus point told), laid out as `cull_frame`
/// lays it: fitted, centered.
fn stand_in_for(
    app: &App,
    state: &Rc<Shared>,
    file: usize,
    source: (u32, u32),
    point: Option<(
        greycard_core::raw::FocusPoint,
        greycard_core::raw::Orientation,
    )>,
) {
    app.invoke_select(file as i32);
    let mut st = state.borrow_mut();
    assert!(st.develop.held.is_some(), "the last frame is held");
    focus_frame(&mut st, file, source, point);
    assert_eq!(standing_in(&st), Some(file));
    st.develop.zoom = 0.0;
    st.develop.image_size = source;
    st.develop.center = (source.0 as f32 / 2.0, source.1 as f32 / 2.0);
}

/// A frame drawn by the render as far as a window without a GPU
/// goes: a develop that landed taken up (`land_pending`), and the
/// develop's frame laid out by the render's own layout
/// (`viewport::frame_on_show`) when no stand-in draws.
fn draw_laid_out(app: &App, state: &Rc<Shared>) {
    draw(app, state);
    let mut st = state.borrow_mut();
    if loupe_draws(&st) {
        return;
    }
    let panel = crate::panel::edit::read_edit(app, &st.develop.edit, st.develop.target);
    let edit = crate::panel::startup::view_edit(&st, &panel);
    crate::panel::viewport::frame_on_show(&mut st, app, &edit, &panel);
}

/// The open frame's develop of `size` landing and drawn.
fn land_and_lay_out(app: &App, state: &Rc<Shared>, size: (u32, u32)) {
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(app, developed(generation, size));
    draw_laid_out(app, state);
    assert_eq!(
        standing_in(&state.borrow()),
        None,
        "the develop replaced the stand-in"
    );
}

fn view_of(state: &Rc<Shared>) -> (f32, (f32, f32)) {
    let st = state.borrow();
    (st.develop.zoom, st.develop.center)
}

fn near_view(got: (f32, (f32, f32)), want: (f32, (f32, f32)), what: &str) {
    assert!(
        (got.0 - want.0).abs() < 1e-3
            && (got.1.0 - want.1.0).abs() < 1.0
            && (got.1.1 - want.1.1).abs() < 1.0,
        "{what}: {got:?}, not {want:?}"
    );
}

/// A window with frame 0 developed and its white known, so the
/// next frame chosen holds it while it develops.
fn developed_window(count: usize, names: Option<&str>) -> (App, Rc<Shared>, Rc<Worker>) {
    let files = match names {
        Some(dir) => (0..count)
            .map(|i| format!("/nowhere/{dir}/IMG_{i:04}.CR3").into())
            .collect(),
        None => folder(count),
    };
    developed_window_of(files)
}

/// The same, of `files`.
fn developed_window_of(files: Vec<PathBuf>) -> (App, Rc<Shared>, Rc<Worker>) {
    let app = window(files.len());
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = state_for(&app, files);
    app.invoke_select(0);
    land_and_lay_out(&app, &state, (6000, 4000));
    state.borrow_mut().develop.base_white = Some(crate::worker::WhiteBase::IDENTITY);
    (app, state, worker)
}

/// A frame zoomed into by Space or Z while its camera picture
/// stands in stays zoomed on the same place when its develop
/// lands, at the level the key named: Space on the camera's focus
/// point at 1:1, Z at 3:1 about the middle and a pan on a JPEG half
/// the frame's size. It once snapped to fit.
#[test]
fn a_zoom_key_pressed_over_the_stand_in_stays_when_the_develop_lands() {
    use greycard_core::raw::{FocusPoint, Orientation};
    let (app, state, _worker) = developed_window(4, Some("stood-zoom"));

    // Space: 1:1 on the camera's point.
    let point = FocusPoint {
        area: [0.7, 0.2, 0.1, 0.1],
        aspect: 1.5,
    };
    stand_in_for(
        &app,
        &state,
        1,
        (6000, 4000),
        Some((point, Orientation::Normal)),
    );
    press(&app, " ");
    near_view(view_of(&state), (1.0, (4500.0, 1000.0)), "Space");
    land_and_lay_out(&app, &state, (6024, 4016));
    near_view(
        view_of(&state),
        (1.0, (4518.0, 1004.0)),
        "Space, the develop landed",
    );

    // Z: 3:1 about the middle, then a pan, on a JPEG half the
    // frame's size: 3:1 of the develop, on the same place.
    stand_in_for(&app, &state, 2, (3000, 2000), None);
    press(&app, "z");
    near_view(view_of(&state), (3.0, (1500.0, 1000.0)), "Z");
    app.invoke_pan(30.0, -60.0);
    let (_, (cx, cy)) = view_of(&state);
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(
        view_of(&state),
        (3.0, (cx * 2.0, cy * 2.0)),
        "Z, the develop landed",
    );
}

/// On a camera JPEG a quarter of the frame's width (the small
/// preview some raws carry), Space stays 1:1 of the develop on the
/// focus point, while a wheel's zoom keeps its scale on screen.
#[test]
fn a_small_stand_in_keeps_a_named_level_and_a_wheels_scale() {
    use greycard_core::raw::{FocusPoint, Orientation};
    let (app, state, _worker) = developed_window(4, Some("stood-small"));
    let point = FocusPoint {
        area: [0.7, 0.2, 0.1, 0.1],
        aspect: 1.5,
    };
    stand_in_for(
        &app,
        &state,
        1,
        (1500, 1000),
        Some((point, Orientation::Normal)),
    );
    press(&app, " ");
    near_view(view_of(&state), (1.0, (1125.0, 250.0)), "Space");
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(
        view_of(&state),
        (1.0, (4500.0, 1000.0)),
        "1:1 of the develop",
    );

    stand_in_for(&app, &state, 2, (1500, 1000), None);
    app.invoke_zoom(1.25, 500.0, 300.0);
    app.invoke_zoom(4.0, 500.0, 300.0);
    let (z, (cx, cy)) = view_of(&state);
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(
        view_of(&state),
        (z / 4.0, (cx * 4.0, cy * 4.0)),
        "the wheel's scale on screen",
    );
}

/// The worker's open of `file` says the frame is `size`, as
/// `deliver`'s `Opened` arm records it.
fn open_said(app: &App, state: &Rc<Shared>, file: usize, size: (u32, u32)) {
    let mut st = state.borrow_mut();
    let path = st.path_of(file).clone();
    st.develop.opened_sizes.push((path, Some(size)));
    size_opened(&mut st, app);
}

/// The loupe's current picture laid out as `draw_cull` lays it.
fn lay_out_stand_in(app: &App, state: &Rc<Shared>) {
    let mut st = state.borrow_mut();
    let c = standing_in(&st).expect("a picture stands in");
    let panel = Some(c) == st.current;
    lay_out_current(&mut st, app, c, panel);
}

/// The tile `draw_cull` draws a small camera picture standing in
/// with (`tile_views`) covers on screen what the develop will when
/// fitted: it is drawn as the develop's size, not its own. At the
/// develop's 1:1 it is held to its own pixels or the fit, whichever
/// is larger (`stand_in_most`).
#[test]
fn the_stand_ins_tile_covers_what_the_develop_will() {
    let (app, state, _worker) = developed_window(4, Some("small-tile"));
    app.invoke_select(1);
    open_said(&app, &state, 1, (5912, 2896));
    focus_frame(&mut state.borrow_mut(), 1, (400, 196), None);
    let mut st = state.borrow_mut();
    st.develop.mat = false;
    let current = lay_out_current(&mut st, &app, 1, true);
    let rows = cull::row_of_shown(&st.views.shown, 1)
        .into_iter()
        .collect::<Vec<_>>();
    // A room 1000 by 600, where the develop fits at 1000 / 5912; the
    // copy on the GPU is 8 by 6 (`focus_frame`).
    let mut on_screen = |zoom: f32| {
        st.develop.zoom = zoom;
        let planned = tile_views(&st, &app, 1, current, &rows, &[(0, 0, 1000, 600)], [0.0; 3]);
        let (view, named) = planned[0].clone().expect("a tile");
        // The line names the camera's picture by its own size.
        assert_eq!(named, (400, 196));
        view.zoom * 8.0
    };
    assert!((on_screen(0.0) - 1000.0).abs() < 0.5, "fitted");
    // At 1:1 it is held to its own pixels or the fit, whichever is
    // larger (`stand_in_most`): here the fit, never smaller.
    assert!((on_screen(1.0) - 1000.0).abs() < 0.5, "1:1, the fit");
}

/// A camera JPEG far smaller than its raw (a merge's DNG carries
/// one of 1024 px) stands in at the develop's footprint: it
/// waits for the open to say the frame's size rather than go up at
/// its own pixels, which a fit never enlarges, and is then laid out
/// at the develop's size, so the develop lands fitted where it
/// stood. It once sat small in the view and grew when the develop
/// landed.
#[test]
fn a_small_camera_picture_stands_in_at_the_develops_size() {
    let (app, state, _worker) = developed_window(4, Some("small-camera"));
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (400, 196));
    deliver_preview(&app, loaded);
    assert_ne!(
        standing_in(&state.borrow()),
        Some(1),
        "the small picture waits for the frame's size"
    );
    open_said(&app, &state, 1, (5912, 2896));
    assert_eq!(standing_in(&state.borrow()), Some(1), "then goes up");
    lay_out_stand_in(&app, &state);
    let stood = view_of(&state);
    assert_eq!(state.borrow().develop.image_size, (5912, 2896));
    assert_eq!(stood.0, 0.0, "fitted");
    land_and_lay_out(&app, &state, (5912, 2896));
    assert_eq!(state.borrow().develop.image_size, (5912, 2896));
    near_view(view_of(&state), stood, "the develop landed");
}

/// Space on a small camera JPEG standing in, its frame's size
/// known, goes to 1:1 of the develop on the focus point, so the
/// develop lands with nothing moving.
#[test]
fn space_on_a_small_camera_picture_is_the_develops_one_to_one() {
    use greycard_core::raw::{FocusPoint, Orientation};
    let (app, state, _worker) = developed_window(4, Some("small-space"));
    app.invoke_select(1);
    open_said(&app, &state, 1, (5912, 2896));
    let point = FocusPoint {
        area: [0.7, 0.2, 0.1, 0.1],
        aspect: 400.0 / 196.0,
    };
    focus_frame(
        &mut state.borrow_mut(),
        1,
        (400, 196),
        Some((point, Orientation::Normal)),
    );
    lay_out_stand_in(&app, &state);
    assert_eq!(state.borrow().develop.image_size, (5912, 2896));
    press(&app, " ");
    let stood = view_of(&state);
    near_view(stood, (1.0, (4434.0, 724.0)), "Space");
    land_and_lay_out(&app, &state, (5912, 2896));
    near_view(view_of(&state), stood, "the develop landed");
}

/// A camera picture already up in its own pixels when the open says
/// the frame's size is taken into the develop's: a wheel's zoom on
/// it keeps its scale and its place on screen through the change and
/// through the develop.
#[test]
fn a_wheel_zoom_on_the_camera_picture_stays_as_the_size_comes() {
    let (app, state, _worker) = developed_window(4, Some("small-wheel"));
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (3000, 2000));
    deliver_preview(&app, loaded);
    assert_eq!(
        standing_in(&state.borrow()),
        Some(1),
        "no room to spare: up at once"
    );
    lay_out_stand_in(&app, &state);
    assert_eq!(state.borrow().develop.image_size, (3000, 2000));
    app.invoke_zoom(1.25, 500.0, 300.0);
    app.invoke_zoom(4.0, 500.0, 300.0);
    let (z, (cx, cy)) = view_of(&state);
    assert!(z > 0.0, "the wheel zoomed");
    open_said(&app, &state, 1, (6000, 4000));
    lay_out_stand_in(&app, &state);
    assert_eq!(state.borrow().develop.image_size, (6000, 4000));
    let want = (z / 2.0, (cx * 2.0, cy * 2.0));
    near_view(view_of(&state), want, "the size came");
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), want, "the develop landed");
}

/// The size frame 1's camera picture of `source` is laid out at in
/// Develop once the open has said `opened`: cut by the camera's
/// `frame` where one is given, on a file of the kind that has one.
fn stood_size(
    dir: &str,
    source: (u32, u32),
    opened: (u32, u32),
    frame: Option<greycard_core::raw::CameraFrame>,
) -> (u32, u32) {
    let ext = if frame.is_some() { "ORF" } else { "CR3" };
    let files = (0..3)
        .map(|i| format!("/nowhere/{dir}/IMG_{i:04}.{ext}").into())
        .collect();
    let (app, state, _worker) = developed_window_of(files);
    app.invoke_select(1);
    open_said(&app, &state, 1, opened);
    {
        let mut st = state.borrow_mut();
        focus_frame(&mut st, 1, source, None);
        if let Some(frame) = frame {
            let path = st.path_of(1).clone();
            crate::edited_pictures::note_decoded(&path, Some(frame));
            let hold = st.culling.hold.as_mut().unwrap();
            let mut preview = cull::Preview::new(8, 6, vec![0; 192], source, false);
            preview.cut = true;
            hold.cache.insert(1, Arc::new(preview));
        }
    }
    lay_out_stand_in(&app, &state);
    state.borrow().develop.image_size
}

/// In Cull the camera's picture is the picture, and 1:1 is its own
/// pixels: a small JPEG is laid out at its own size there, though
/// the open has said the frame's.
#[test]
fn in_cull_a_small_camera_picture_keeps_its_own_size() {
    let (app, state, _worker) = developed_window(4, Some("small-cull"));
    app.invoke_select(1);
    open_said(&app, &state, 1, (5912, 2896));
    let mut st = state.borrow_mut();
    enter_cull(&mut st, &app, 1);
    assert!(st.culling.cull.is_some());
    focus_frame(&mut st, 1, (400, 196), None);
    lay_out_current(&mut st, &app, 1, false);
    assert_eq!(st.develop.image_size, (400, 196));
}

/// A camera picture of another shape than its raw (the camera set
/// to 16:9, 1:1, or 4:3 on a 3:2 sensor) is the largest of its shape
/// inside the develop: a small one grows until it meets the
/// develop's nearer side, and a full-size one stays its own size,
/// so 1:1 on it is the develop's 1:1.
#[test]
fn a_camera_picture_of_another_shape_keeps_its_shape() {
    let open = (6000, 4000);
    assert_eq!(
        stood_size("shape-small", (1600, 900), open, None),
        (6000, 3375)
    );
    for (dir, own) in [
        ("shape-wide", (6000, 3375)),
        ("shape-square", (4000, 4000)),
        ("shape-four-three", (5328, 4000)),
    ] {
        assert_eq!(stood_size(dir, own, open, None), own, "{dir}");
    }
}

/// A portrait frame, its picture lying as the develop does or the
/// other way, takes the develop's size as the picture lies.
#[test]
fn a_portrait_camera_picture_takes_the_develops_size() {
    assert_eq!(
        stood_size("portrait", (400, 600), (4000, 6000), None),
        (4000, 6000)
    );
    assert_eq!(
        stood_size("portrait-across", (400, 600), (6000, 4000), None),
        (4000, 6000)
    );
}

/// A camera picture cut to the camera's frame (the middle 3:2 band of
/// a 4:3 sensor) takes the develop cut the same way, lying as the
/// develop does or the other way.
#[test]
fn a_cut_camera_picture_takes_the_develop_cut_alike() {
    use greycard_core::raw::{CameraFrame, Orientation, Rect};
    let band = |orientation| CameraFrame {
        area: Rect {
            x: 0,
            y: 0,
            width: 4000,
            height: 3000,
        },
        frame: Rect {
            x: 0,
            y: 166,
            width: 4000,
            height: 2667,
        },
        orientation,
    };
    assert_eq!(
        stood_size(
            "cut",
            (1000, 667),
            (4000, 3000),
            Some(band(Orientation::Normal))
        ),
        (4000, 2667)
    );
    // Turned by the tag: the develop and the cut stand, the picture
    // lies across them.
    assert_eq!(
        stood_size(
            "cut-across",
            (1000, 667),
            (3000, 4000),
            Some(band(Orientation::Rotate90))
        ),
        (4000, 2667)
    );
}

/// Each tile's view as `draw_cull` worked it out before the tiles
/// were planned apart from the draw (at f8af2e05), for
/// `tiles_are_planned_as_they_were_drawn`.
fn views_as_drawn_before(
    st: &State,
    app: &App,
    c: usize,
    rows: &[usize],
    rects: &[(u32, u32, u32, u32)],
) -> Vec<Option<View>> {
    let holding = st.culling.cull.is_none();
    let from_panel = |file: usize| holding && Some(file) == st.current;
    let stand_in = stands_for(st, app, c);
    let cull = st
        .culling
        .cull
        .as_ref()
        .or(st.culling.hold.as_ref())
        .unwrap();
    let current_full = cull.cache.best(c).map(|p| {
        let source = stand_in.unwrap_or(p.source);
        let (turns, flip) =
            thumb_turns_of(&st.sidecars, &st.from_row, &st.cells, c, app, from_panel(c));
        Geometry {
            turns,
            flip,
            ..Geometry::default()
        }
        .plane_size(source.0 as f32, source.1 as f32)
    });
    rows.iter()
        .zip(rects)
        .map(|(&row, rect)| {
            let file = st.views.shown[row];
            let preview = cull.cache.best(file)?;
            let (turns, flip) = thumb_turns_of(
                &st.sidecars,
                &st.from_row,
                &st.cells,
                file,
                app,
                from_panel(file),
            );
            let geometry = Geometry {
                turns,
                flip,
                ..Geometry::default()
            };
            let (tw, th) = (preview.width as f32, preview.height as f32);
            let source = stand_in.filter(|_| file == c).unwrap_or(preview.source);
            let (fw, fh) = (source.0 as f32, source.1 as f32);
            let scale = tw / fw;
            let full = geometry.plane_size(fw, fh);
            let frame = geometry.frame(tw, th, None);
            let room = if st.develop.mat && rows.len() <= 1 {
                crate::zoom::matted((rect.2, rect.3))
            } else {
                (rect.2, rect.3)
            };
            let zoom = if st.develop.zoom > 0.0 {
                st.develop.zoom
            } else {
                (room.0 as f32 / full.0)
                    .min(room.1 as f32 / full.1)
                    .min(1.0)
            };
            let center = match current_full {
                Some(cur) if file != c => (
                    st.develop.center.0 / cur.0.max(1.0) * full.0,
                    st.develop.center.1 / cur.1.max(1.0) * full.1,
                ),
                _ => st.develop.center,
            };
            Some(View {
                zoom: zoom / scale,
                pixel: scale,
                center: (center.0 * scale, center.1 * scale),
                on_grid: true,
                matrix: geometry.matrix(tw, th),
                plane: geometry.plane_size(tw, th),
                frame_origin: frame.origin,
                frame_size: frame.size,
                canvas: [0.1, 0.2, 0.3],
                ..View::blank()
            })
        })
        .collect()
}

/// Ordinary frames in Cull, one, two, and four to a compare, fitted
/// and zoomed off the middle, the mat on and off, turned and not,
/// with a full-size copy in hand: each tile is planned exactly as
/// it was drawn before the tiles were planned apart from the draw,
/// the shared center, the mat, and the fit with them.
#[test]
fn tiles_are_planned_as_they_were_drawn() {
    let app = window(6);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(6));
    let mut st = state.borrow_mut();
    st.current = Some(1);
    let mut checked = 0;
    for compare in [1usize, 2, 4] {
        st.culling.cull = None;
        enter_cull(&mut st, &app, compare);
        st.sidecars[2].turn = 1;
        st.sidecars[3].turn = 2;
        {
            let cull = st.culling.cull.as_mut().unwrap();
            let sizes = [
                (6000, 4000),
                (4000, 6000),
                (5328, 4000),
                (6000, 3375),
                (1616, 1080),
                (3000, 3000),
            ];
            for (f, s) in sizes.iter().enumerate() {
                let preview = cull::Preview::new(8, 6, vec![0; 192], *s, false);
                cull.cache.insert(f, Arc::new(preview));
            }
            // And frame 1's full-size copy.
            let full = cull::Preview::new(16, 12, vec![0; 768], (6000, 4000), true);
            cull.cache.insert(1, Arc::new(full));
        }
        for c in [1usize, 2] {
            for mat in [false, true] {
                for (zoom, off) in [
                    (0.0, (0.0, 0.0)),
                    (1.0, (-700.0, 333.0)),
                    (2.5, (911.0, -42.0)),
                ] {
                    st.develop.mat = mat;
                    st.develop.zoom = zoom;
                    st.develop.image_size = (0, 0);
                    let current = lay_out_current(&mut st, &app, c, false);
                    let (cx, cy) = st.develop.center;
                    st.develop.center = (cx + off.0, cy + off.1);
                    let rows = st.culling.cull.as_ref().unwrap().rows(&st.views.shown);
                    let rects = cull::tile_rects(1400, 900, rows.len().max(1));
                    let planned = tile_views(&st, &app, c, current, &rows, &rects, [0.1, 0.2, 0.3]);
                    let before = views_as_drawn_before(&st, &app, c, &rows, &rects);
                    assert_eq!(planned.len(), before.len());
                    for (now, then) in planned.iter().zip(&before) {
                        let now = now.as_ref().map(|(view, _)| view);
                        assert_eq!(
                            now,
                            then.as_ref(),
                            "{compare} to a compare, frame {c}, mat {mat}, zoom {zoom}"
                        );
                        checked += usize::from(now.is_some());
                    }
                }
            }
        }
    }
    assert!(checked > 30, "{checked}");
}

/// The first fit after 1:1 lets the full-size copy go before the
/// tiles are planned (`plan_tiles`), so the tile is planned on the
/// screen-size copy it is drawn from: fitted, which never enlarges,
/// an 80 px picture is 80 px on screen. It was once planned on the
/// full copy and drawn from the small one, a tenth the size.
#[test]
fn a_fit_after_one_to_one_plans_the_copy_it_draws() {
    let app = window(4);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(4));
    let mut st = state.borrow_mut();
    st.current = Some(1);
    enter_cull(&mut st, &app, 1);
    {
        let cull = st.culling.cull.as_mut().unwrap();
        let small = cull::Preview::new(8, 6, vec![0; 192], (80, 60), false);
        cull.cache.insert(1, Arc::new(small));
        let full = cull::Preview::new(80, 60, vec![0; 19200], (80, 60), true);
        cull.cache.insert(1, Arc::new(full));
    }
    st.develop.mat = false;
    st.develop.zoom = 0.0;
    let current = lay_out_current(&mut st, &app, 1, false);
    let rows = st.culling.cull.as_ref().unwrap().rows(&st.views.shown);
    let rects = cull::tile_rects(1000, 600, rows.len().max(1));
    let planned = plan_tiles(&mut st, &app, 1, current, &rows, &rects, [0.0; 3]);
    let drawn = st
        .culling
        .cull
        .as_ref()
        .unwrap()
        .cache
        .best(1)
        .unwrap()
        .clone();
    let (view, _) = planned[0].clone().unwrap();
    let on_screen = view.zoom * drawn.width as f32;
    assert!(
        (on_screen - 80.0).abs() < 0.5,
        "{on_screen} px on screen from a copy {} x {}",
        drawn.width,
        drawn.height
    );
}

/// The wheel and a click to 1:1 over the stand-in are kept as the
/// keys are; a crop in the edit takes the place through it, the
/// camera's picture being of the whole sensor; and the next frame,
/// chosen while zoomed, still opens fitted under its stand-in and
/// its develop.
#[test]
fn a_wheel_or_click_zoom_over_the_stand_in_stays_through_a_crop() {
    let (app, state, _worker) = developed_window(4, None);

    // The wheel, about a point off the middle.
    stand_in_for(&app, &state, 1, (6000, 4000), None);
    app.invoke_zoom(1.25, 500.0, 300.0);
    app.invoke_zoom(8.0, 500.0, 300.0);
    let wheeled = view_of(&state);
    assert!(wheeled.0 > 0.0, "the wheel zoomed");
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), wheeled, "the wheel");

    // A click to 1:1, with the edit's crop the right half.
    stand_in_for(&app, &state, 2, (6000, 4000), None);
    app.set_click_zoom(1.0);
    app.set_geo_has_crop(true);
    app.set_geo_crop_x(0.5);
    app.set_geo_crop_y(0.0);
    app.set_geo_crop_w(0.5);
    app.set_geo_crop_h(1.0);
    let (vx, vy) = (
        app.get_view_width() as f32 / 2.0,
        app.get_view_height() as f32 / 2.0,
    );
    app.invoke_toggle_zoom(vx + 150.0, vy - 50.0);
    let (zoom, (cx, cy)) = view_of(&state);
    assert_eq!(zoom, 1.0, "the click went to 1:1");
    assert!(
        cx > 3500.0 && cy < 2000.0,
        "on the crop, off its middle: {cx}, {cy}"
    );
    land_and_lay_out(&app, &state, (6000, 4000));
    assert_eq!(state.borrow().develop.image_size, (3000, 4000));
    near_view(
        view_of(&state),
        (1.0, (cx - 3000.0, cy)),
        "1:1 through the crop",
    );
    app.set_geo_has_crop(false);

    // The next frame, chosen at that zoom: fitted, as ever.
    app.invoke_select(3);
    let loaded = camera_picture(&state.borrow(), 3, (6000, 4000));
    deliver_preview(&app, loaded);
    assert_eq!(
        state.borrow().develop.zoom,
        0.0,
        "fitted under the stand-in"
    );
    land_and_lay_out(&app, &state, (6000, 4000));
    assert_eq!(state.borrow().develop.zoom, 0.0, "and under the develop");
}

/// A zoom on the stand-in noted as its develop lands is for that
/// frame alone: the next frame chosen before the window draws,
/// whose own develop then fails, shows the held picture fitted,
/// not at the last frame's place.
#[test]
fn a_frame_chosen_before_the_draw_takes_no_zoom_from_the_last() {
    let (app, state, _worker) = developed_window(4, None);
    stand_in_for(&app, &state, 1, (3000, 2000), None);
    press(&app, "z");
    app.invoke_pan(30.0, -60.0);
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(&app, developed(generation, (6000, 4000)));
    assert!(state.borrow().develop.stood_view.is_some(), "noted");
    app.invoke_select(2);
    assert!(
        state.borrow().develop.stood_view.is_none(),
        "gone with its frame"
    );
    let loaded = camera_picture(&state.borrow(), 2, (6000, 4000));
    deliver_preview(&app, loaded);
    draw_laid_out(&app, &state);
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(
        &app,
        crate::worker::Outcome::Failed {
            generation,
            message: "unreadable".into(),
        },
    );
    draw_laid_out(&app, &state);
    assert_eq!(state.borrow().current, Some(2));
    assert_eq!(view_of(&state).0, 0.0, "fitted");
}

/// Leaving Cull for Develop, the loupe's picture stands in for the
/// develop: a zoom and a pan on it are kept when it lands.
#[test]
fn a_zoom_on_the_loupes_picture_after_cull_stays_into_develop() {
    let (app, state, worker) = developed_window(4, None);
    {
        let mut st = state.borrow_mut();
        enter_cull(&mut st, &app, 1);
        cull_select(&mut st, &app, 1);
        focus_frame(&mut st, 1, (6000, 4000), None);
        leave_cull(&mut st, &app, &worker, None);
        assert!(st.develop.held.is_some(), "the last develop is held");
        assert_eq!(standing_in(&st), Some(1), "the loupe's picture stands in");
        st.develop.image_size = (6000, 4000);
        st.develop.center = (3000.0, 2000.0);
    }
    press(&app, "z");
    app.invoke_pan(30.0, -60.0);
    let before = view_of(&state);
    assert!(before.0 > 0.0);
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), before, "from Cull");
}

/// A zoom on the stand-in taken back to fit before the develop
/// lands leaves it fitted and centered.
#[test]
fn a_zoom_taken_back_to_fit_over_the_stand_in_lands_fitted() {
    let (app, state, _worker) = developed_window(4, None);
    stand_in_for(&app, &state, 1, (6000, 4000), None);
    press(&app, "z");
    assert!(view_of(&state).0 > 0.0);
    press(&app, "z");
    assert_eq!(view_of(&state).0, 0.0, "Z again fits");
    land_and_lay_out(&app, &state, (6000, 4000));
    assert_eq!(view_of(&state), (0.0, (3000.0, 2000.0)));
}

/// Arrows taken while zoomed open each frame fitted: a late develop
/// of a frame left notes nothing, and a develop that lands while
/// the frame before's picture still stands in is fitted.
#[test]
fn frames_arrowed_through_while_zoomed_open_fitted() {
    let (app, state, _worker) = developed_window(5, None);
    stand_in_for(&app, &state, 1, (6000, 4000), None);
    press(&app, "z");
    let left = state.borrow().develop.generation;
    app.invoke_select(2);
    let loaded = camera_picture(&state.borrow(), 2, (6000, 4000));
    deliver_preview(&app, loaded);
    assert_eq!(view_of(&state).0, 0.0, "2 fitted under its stand-in");
    crate::panel::deliver::deliver(&app, developed(left, (6000, 4000)));
    assert!(
        state.borrow().develop.stood_view.is_none(),
        "a late develop notes nothing"
    );
    {
        let mut st = state.borrow_mut();
        st.develop.image_size = (6000, 4000);
        st.develop.center = (3000.0, 2000.0);
    }
    press(&app, "z");
    assert!(view_of(&state).0 > 0.0);
    app.invoke_select(3);
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(&app, developed(generation, (6000, 4000)));
    draw_laid_out(&app, &state);
    assert_eq!(view_of(&state).0, 0.0, "3 opens fitted");
}

/// Frame 0 of a developed window viewed at 1:1 on the point three
/// quarters across and a quarter down, the zoom kept between frames.
fn kept_at_one_to_one(dir: &str) -> (App, Rc<Shared>, Rc<Worker>) {
    let (app, state, worker) = developed_window(4, Some(dir));
    app.set_keep_zoom(true);
    let mut st = state.borrow_mut();
    assert_eq!(st.develop.image_size, (6000, 4000));
    st.develop.zoom = 1.0;
    st.develop.center = (4500.0, 1000.0);
    drop(st);
    (app, state, worker)
}

/// With the zoom kept between frames, a step at 1:1 in Develop opens
/// the next frame at 1:1 on the same spot: on its camera picture
/// standing in, and on its develop when that lands.
#[test]
fn with_the_zoom_kept_a_step_lands_at_one_to_one_on_the_same_spot() {
    let (app, state, _worker) = kept_at_one_to_one("keep-stand-in");
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    lay_out_stand_in(&app, &state);
    near_view(view_of(&state), (1.0, (4500.0, 1000.0)), "on the stand-in");
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), (1.0, (4500.0, 1000.0)), "on the develop");
}

/// With no camera picture to stand in, the develop of the frame
/// stepped to lands at the zoom kept, on the same spot of a frame of
/// another shape: a portrait after a landscape.
#[test]
fn with_the_zoom_kept_a_develop_with_no_stand_in_lands_on_the_same_spot() {
    let (app, state, _worker) = kept_at_one_to_one("keep-no-stand-in");
    app.invoke_select(1);
    assert_eq!(standing_in(&state.borrow()), None);
    land_and_lay_out(&app, &state, (4000, 6000));
    near_view(view_of(&state), (1.0, (3000.0, 1500.0)), "the same spot");
}

/// The view of the open frame moved by hand to `center`, a point of
/// its picture on screen, as a drag pans there.
fn pan_to(app: &App, state: &Rc<Shared>, center: (f32, f32)) {
    let (dx, dy) = {
        let st = state.borrow();
        let (vw, vh) = (
            app.get_view_width().max(1) as u32,
            app.get_view_height().max(1) as u32,
        );
        let zoom = crate::panel::viewport::effective_zoom(&st, vw, vh);
        let scale = app.window().scale_factor();
        (
            (st.develop.center.0 - center.0) * zoom / scale,
            (st.develop.center.1 - center.1) * zoom / scale,
        )
    };
    app.invoke_pan(dx, dy);
}

/// A frame moved about in by hand while zoomed, left, and come back to
/// returns at its own place, at the zoom carried; a frame with no place
/// of its own takes the place of the frame left.
#[test]
fn with_the_zoom_kept_a_frame_comes_back_at_its_own_place() {
    let (app, state, _worker) = kept_at_one_to_one("keep-own-place");
    pan_to(&app, &state, (4200.0, 1200.0));
    app.invoke_select(1);
    land_and_lay_out(&app, &state, (6000, 4000));
    state.borrow_mut().develop.zoom = 2.0;
    pan_to(&app, &state, (1500.0, 2000.0));
    app.invoke_select(0);
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), (2.0, (4200.0, 1200.0)), "frame 0's own");
    app.invoke_select(1);
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), (2.0, (1500.0, 2000.0)), "frame 1's own");
    app.invoke_select(2);
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), (2.0, (1500.0, 2000.0)), "the place left");
}

/// Frames only passed through keep no place: a burst stepped through on
/// the eyes, gone back to its start, and panned there to the hands
/// shows the hands on every frame of the second pass, whether the
/// frames' develops landed on the first or not.
#[test]
fn with_the_zoom_kept_frames_passed_untouched_keep_no_place() {
    for landed in [true, false] {
        let (app, state, _worker) = kept_at_one_to_one("keep-passed");
        let eyes = (1.0, (4500.0, 1000.0));
        let hands = (1.0, (2000.0, 3000.0));
        let step = |to: i32| {
            app.invoke_select(to);
            let loaded = camera_picture(&state.borrow(), to as usize, (6000, 4000));
            deliver_preview(&app, loaded);
            lay_out_stand_in(&app, &state);
            if landed {
                land_and_lay_out(&app, &state, (6000, 4000));
            }
        };
        for to in [1, 2, 3, 2, 1, 0] {
            step(to);
            near_view(view_of(&state), eyes, "the first pass, on the eyes");
        }
        pan_to(&app, &state, hands.1);
        for to in [1, 2, 3] {
            step(to);
            near_view(view_of(&state), hands, "the second, on the hands");
        }
        step(0);
        near_view(view_of(&state), hands, "where it was moved");
        let st = state.borrow();
        assert_eq!(st.develop.places.len(), 1, "only the frame moved has one");
    }
}

/// The zoom kept between frames keeps a fit too: a step at fit
/// stays fitted under the stand-in and the develop.
#[test]
fn with_the_zoom_kept_a_step_at_fit_stays_fitted() {
    let (app, state, _worker) = developed_window(4, Some("keep-fit"));
    app.set_keep_zoom(true);
    assert_eq!(view_of(&state).0, 0.0);
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    lay_out_stand_in(&app, &state);
    assert_eq!(view_of(&state).0, 0.0, "fitted under the stand-in");
    land_and_lay_out(&app, &state, (6000, 4000));
    assert_eq!(view_of(&state), (0.0, (3000.0, 2000.0)), "and the develop");
}

/// The camera picture of `file` at every pixel of its `source`, as the
/// ask for the full-size copy delivers it.
fn whole_picture(st: &State, file: usize, source: (u32, u32)) -> cull::Loaded {
    let (w, h) = source;
    cull::Loaded::Ok {
        file,
        frame: st.key_of(file).unwrap(),
        size: 0,
        preview: Arc::new(cull::Preview::new(
            w,
            h,
            vec![0; (w * h * 4) as usize],
            source,
            true,
        )),
    }
}

/// With the zoom kept between frames, a small camera picture standing
/// in is never drawn past its own pixels, at every pixel of it or not:
/// the zoom carried waits beneath it, and the develop lands there.
#[test]
fn with_the_zoom_kept_a_small_stand_in_is_not_enlarged() {
    let (app, state, _worker) = kept_at_one_to_one("keep-small-stand-in");
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (1920, 1280));
    deliver_preview(&app, loaded);
    open_said(&app, &state, 1, (6000, 4000));
    lay_out_stand_in(&app, &state);
    assert_eq!(standing_in(&state.borrow()), Some(1), "standing in");
    near_view(view_of(&state), (1.0, (4500.0, 1000.0)), "carried beneath");
    let held = |what: &str| {
        let most = stand_in_most(&state.borrow()).expect(what);
        assert!((most - 0.32).abs() < 1e-3, "{what}: {most}");
    };
    held("the screen-size copy at its own pixels");
    let whole = whole_picture(&state.borrow(), 1, (1920, 1280));
    deliver_preview(&app, whole);
    lay_out_stand_in(&app, &state);
    held("and the full one");
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), (1.0, (4500.0, 1000.0)), "on the develop");
}

/// With the zoom kept between frames, a full-size camera JPEG smaller
/// than the develop (an X-T5's) stands in at its own pixels while only
/// its screen-size copy is in, and at the zoom carried once every pixel
/// of it is: the view the develop lands on. A pan keeps it there,
/// another zoom by hand holds it to its pixels again.
#[test]
fn with_the_zoom_kept_a_full_size_stand_in_takes_the_zoom_once_whole() {
    let (app, state, _worker) = kept_at_one_to_one("keep-whole-stand-in");
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (3000, 2000));
    deliver_preview(&app, loaded);
    open_said(&app, &state, 1, (6000, 4000));
    lay_out_stand_in(&app, &state);
    assert_eq!(
        stand_in_most(&state.borrow()),
        Some(0.5),
        "held until whole"
    );
    let whole = whole_picture(&state.borrow(), 1, (3000, 2000));
    deliver_preview(&app, whole);
    lay_out_stand_in(&app, &state);
    assert_eq!(stand_in_most(&state.borrow()), None, "at the zoom carried");
    near_view(view_of(&state), (1.0, (4500.0, 1000.0)), "on the same spot");
    pan_to(&app, &state, (4000.0, 1500.0));
    assert_eq!(stand_in_most(&state.borrow()), None, "panned at that zoom");
    press(&app, "z");
    assert_eq!(view_of(&state).0, 3.0);
    assert_eq!(stand_in_most(&state.borrow()), Some(0.5), "held again");
}

/// A free zoom carried (the wheel's) stays the develop's own through a
/// stand-in smaller than it, whether the frame's size is said while the
/// picture is up or only the develop says it: a step never shrinks it.
#[test]
fn with_the_zoom_kept_a_free_zoom_comes_through_a_smaller_stand_in() {
    for said in [true, false] {
        let (app, state, _worker) = kept_at_one_to_one("keep-free-zoom");
        {
            let mut st = state.borrow_mut();
            st.develop.zoom = 0.8;
            st.develop.zoom_free = true;
        }
        app.invoke_select(1);
        let loaded = camera_picture(&state.borrow(), 1, (3000, 2000));
        deliver_preview(&app, loaded);
        lay_out_stand_in(&app, &state);
        if said {
            open_said(&app, &state, 1, (6000, 4000));
            lay_out_stand_in(&app, &state);
        }
        land_and_lay_out(&app, &state, (6000, 4000));
        near_view(
            view_of(&state),
            (0.8, (4500.0, 1000.0)),
            &format!("size said {said}"),
        );
        assert!(state.borrow().develop.zoom_free, "still free");
    }
}

/// With the zoom kept between frames, a step at 1:1 asks for the
/// camera's full-size JPEG of the frame stepped to, and only once the
/// screen-size copy is up. Not at fit, with the switch off, at a zoom
/// the screen-size copy covers, nor of a file out of reach or on a
/// network mount.
#[test]
fn with_the_zoom_kept_the_full_camera_picture_is_asked_only_where_it_shows() {
    for (keep, zoom, root, want) in [
        (true, 1.0, "local", vec![1]),
        (true, 0.0, "local", vec![]),
        (false, 1.0, "local", vec![]),
        // 6000 px at 0.2 are 1200, under the copy's 1500.
        (true, 0.2, "local", vec![]),
        (true, 0.3, "local", vec![1]),
        (true, 1.0, "offline", vec![]),
        (true, 1.0, "share", vec![]),
    ] {
        let what = format!("keep {keep}, zoom {zoom}, {root}");
        let (app, state, _worker) = kept_at_one_to_one("keep-full-stand-in");
        app.set_keep_zoom(keep);
        {
            let mut st = state.borrow_mut();
            st.develop.zoom = zoom;
            let folder = st.path_of(1).parent().unwrap().to_path_buf();
            match root {
                "offline" => drop(st.views.library.offline.insert(folder)),
                "share" => st.views.library.remote.push((folder, "nfs4".into())),
                _ => {}
            }
            st.culling.prefetch.record();
        }
        let from = state.borrow().culling.prefetch.pushed().len();
        app.invoke_select(1);
        assert!(
            pushed_whole(&state.borrow(), from).is_empty(),
            "{what}: nothing ahead of the screen-size copy"
        );
        let loaded = cull::Loaded::Ok {
            file: 1,
            frame: state.borrow().key_of(1).unwrap(),
            size: 1500,
            preview: Arc::new(cull::Preview::new(
                1500,
                1000,
                vec![0; 1500 * 1000 * 4],
                (6000, 4000),
                false,
            )),
        };
        deliver_preview(&app, loaded);
        assert_eq!(pushed_whole(&state.borrow(), from), want, "{what}");
    }
}

/// The local preview of `file`, `w` by `h`, as a decode thread
/// delivers one.
fn local_preview(st: &State, file: usize, (w, h): (u32, u32)) -> cull::Loaded {
    let thumb = greycard_library::thumbs::Thumb {
        width: w,
        height: h,
        rgb: vec![0; (w * h * 3) as usize],
    };
    cull::Loaded::Ok {
        file,
        frame: st.key_of(file).unwrap(),
        size: 1024,
        preview: Arc::new(cull::Preview::local(thumb, false)),
    }
}

/// A window of four frames, frame 0 developed, their folder a network
/// share when `share`, and frame 1 standing in from its row with a
/// local preview to ask by, its sidecar still to read.
fn pick_window(dir: &str, share: bool) -> (App, Rc<Shared>, Rc<Worker>) {
    let (app, state, worker) = developed_window(4, Some(dir));
    {
        let mut st = state.borrow_mut();
        let folder = st.path_of(1).parent().unwrap().to_path_buf();
        if share {
            st.views.library.remote.push((folder, "nfs4".into()));
        }
        st.from_row = (0..4).map(|_| crate::rows::FromRow::read()).collect();
        st.from_row[1] = crate::rows::FromRow {
            read: false,
            key: Some(("hash".into(), 7)),
            ..crate::rows::FromRow::read()
        };
        st.culling.prefetch.record();
    }
    (app, state, worker)
}

/// A pick whose sidecar is still being read (issue 615) asks for its
/// own picture at the pick, not when the read lands, its local preview
/// ahead of the file on a network share. The picture before stays
/// while that local ask is out, as it does on a local disk for the
/// moment a decode takes; once the local ask comes back with nothing
/// the view goes empty, its line with it, rather than keep another
/// frame's picture through the read over the share. A frame with no
/// local preview to ask is empty at once. Its own picture stands in as
/// it comes, and comes down when its develop lands.
#[test]
fn a_pick_on_a_share_shows_its_own_picture_or_none() {
    for share in [true, false] {
        let what = if share { "share" } else { "local" };
        let (app, state, worker) = pick_window("share-pick", share);
        // Frame 2 opened, its local preview standing in for its develop.
        app.invoke_select(2);
        let loaded = local_preview(&state.borrow(), 2, (8, 6));
        deliver_preview(&app, loaded);
        assert_eq!(standing_in(&state.borrow()), Some(2), "{what}");
        assert_ne!(app.get_placeholder_status(), "", "{what}: frame 2's line");
        app.invoke_select(1);
        {
            let st = state.borrow();
            assert_eq!(
                st.views.pick_pending.as_ref(),
                Some(st.path_of(1)),
                "{what}: its sidecar on its way"
            );
            assert_eq!(
                st.culling.placeholder.as_ref().map(|w| w.file),
                Some(1),
                "{what}: its own picture waited on from the pick"
            );
            let local: Vec<bool> = st
                .culling
                .prefetch
                .asked()
                .iter()
                .map(|w| w.from != cull::Source::File)
                .collect();
            let want = if share {
                vec![true, false]
            } else {
                vec![false]
            };
            assert_eq!(local, want, "{what}: the local preview first on a share");
            assert_eq!(
                standing_in(&st),
                Some(2),
                "{what}: frame 2's picture stays while the local ask is out"
            );
            assert!(!waits_bare(&st), "{what}");
        }
        if !share {
            continue;
        }
        // No local preview kept: empty from now, the file still to come.
        let frame = state.borrow().key_of(1).unwrap();
        deliver_preview(&app, cull::Loaded::NoPreview { file: 1, frame });
        {
            let st = state.borrow();
            assert_eq!(st.culling.placeholder.as_ref().map(|w| w.file), Some(1));
            assert_eq!(standing_in(&st), None, "frame 2's picture down");
            assert!(waits_bare(&st), "empty");
        }
        assert_eq!(app.get_placeholder_status(), "", "frame 2's line gone");
        assert!(
            crate::panel::startup::land_pending(&mut state.borrow_mut(), &app).loupe,
            "drawn empty by the loupe, not frame 0's develop"
        );
        // Its own picture as it comes.
        let loaded = local_preview(&state.borrow(), 1, (8, 6));
        deliver_preview(&app, loaded);
        assert_eq!(standing_in(&state.borrow()), Some(1), "its own preview up");
        // The read lands, the open goes out, and its develop lands.
        {
            let mut st = state.borrow_mut();
            st.from_row[1].read = true;
            crate::panel::browser::open_frame(&mut st, &app, &worker, 1);
        }
        let generation = state.borrow().develop.generation;
        crate::panel::deliver::deliver(&app, developed(generation, (6000, 4000)));
        draw(&app, &state);
        {
            let st = state.borrow();
            assert!(
                st.culling.placeholder.is_none(),
                "the develop took the wait down"
            );
            assert!(!loupe_draws(&st));
        }
        // Frame 3, with no local preview to ask: empty at once, its
        // line cleared of frame 1's.
        app.invoke_select(2);
        assert_eq!(
            standing_in(&state.borrow()),
            Some(2),
            "frame 2's kept preview"
        );
        assert_ne!(app.get_placeholder_status(), "", "frame 2's line");
        app.invoke_select(3);
        let st = state.borrow();
        assert_eq!(st.current, Some(3));
        assert_eq!(standing_in(&st), None, "no picture carried");
        assert!(waits_bare(&st), "empty at once");
        drop(st);
        assert_eq!(app.get_placeholder_status(), "", "no stale line");
    }
}

/// With the zoom kept between frames, a pick on a share whose local
/// preview stands in at the zoom carried keeps that view when its
/// sidecar's read lands and the open goes out: the picture is not put
/// up a second time, fitted.
#[test]
fn with_the_zoom_kept_a_picks_read_landing_keeps_the_view() {
    let (app, state, worker) = pick_window("share-pick-zoom", true);
    app.set_keep_zoom(true);
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 1.0;
        st.develop.center = (4500.0, 1000.0);
    }
    app.invoke_select(1);
    let loaded = local_preview(&state.borrow(), 1, (1500, 1000));
    deliver_preview(&app, loaded);
    lay_out_stand_in(&app, &state);
    let before = view_of(&state);
    assert_eq!(before.0, 1.0, "at the zoom carried");
    {
        let mut st = state.borrow_mut();
        st.from_row[1].read = true;
        crate::panel::browser::open_frame(&mut st, &app, &worker, 1);
    }
    assert_eq!(standing_in(&state.borrow()), Some(1));
    lay_out_stand_in(&app, &state);
    near_view(view_of(&state), before, "after the read landed");
}

/// A pick's picture standing in when its read lands is kept only if
/// the sidecar read leaves it one that may stand in: a camera JPEG cut
/// to the camera's frame, up while the row stood in, gives way to the
/// whole picture once the sidecar says the frame has a crop of its own.
#[test]
fn a_picks_cut_picture_gives_way_when_its_read_brings_a_crop() {
    let (app, state, worker) = pick_window("share-pick-cut", true);
    app.invoke_select(1);
    let mut cut = cull::Preview::new(8, 6, vec![0; 8 * 6 * 4], (6000, 4000), false);
    cut.cut = true;
    let loaded = cull::Loaded::Ok {
        file: 1,
        frame: state.borrow().key_of(1).unwrap(),
        size: 1024,
        preview: Arc::new(cut),
    };
    deliver_preview(&app, loaded);
    assert_eq!(standing_in(&state.borrow()), Some(1), "the cut picture up");
    // The read lands: the sidecar holds a crop.
    {
        let mut st = state.borrow_mut();
        st.from_row[1].read = true;
        let mut edit = st.line(1).unwrap().current().clone();
        edit.geometry.crop = Some(greycard_edit::geometry::Crop {
            x: 0.0,
            y: 0.0,
            w: 0.5,
            h: 1.0,
        });
        st.line_mut(1).unwrap().record(edit);
        crate::panel::browser::open_frame(&mut st, &app, &worker, 1);
    }
    let st = state.borrow();
    let asked = st.culling.prefetch.asked();
    assert!(
        !asked.is_empty() && asked.iter().all(|w| w.file == 1 && w.whole),
        "the whole picture asked for: {asked:?}"
    );
    assert!(
        !st.culling.placeholder.as_ref().unwrap().up(),
        "waiting on it"
    );
}

/// On a share a picture held goes up at once, before the open has said
/// the frame's size (which comes over the share); when the size comes,
/// the view and the line under it are the frame's, not the copy's.
#[test]
fn on_a_share_a_held_picture_goes_up_before_the_size() {
    let (app, state, _worker) = pick_window("share-held-size", true);
    {
        let mut st = state.borrow_mut();
        let thumb = greycard_library::thumbs::Thumb {
            width: 8,
            height: 6,
            rgb: vec![0; 8 * 6 * 3],
        };
        let hold = st
            .culling
            .hold
            .get_or_insert_with(|| Cull::new("".into(), 1500));
        hold.cache.insert(2, Arc::new(cull::Preview::edited(thumb)));
    }
    app.invoke_select(2);
    assert_eq!(standing_in(&state.borrow()), Some(2), "up before the size");
    lay_out_stand_in(&app, &state);
    assert_eq!(state.borrow().develop.image_size, (8, 6), "the copy's size");
    open_said(&app, &state, 2, (6000, 4000));
    assert_eq!(
        state.borrow().develop.image_size,
        (6000, 4000),
        "the frame's"
    );
    let line = app.get_placeholder_status();
    assert!(
        line.contains("6000"),
        "the line says the frame's size: {line}"
    );
}

/// A fit asked for while the frame stepped to develops is the view
/// it lands at: the view carried from the frame left gives way.
#[test]
fn with_the_zoom_kept_a_fit_asked_for_before_the_develop_lands_stays() {
    let (app, state, _worker) = kept_at_one_to_one("keep-fit-asked");
    app.invoke_select(1);
    app.invoke_reset_view();
    land_and_lay_out(&app, &state, (6000, 4000));
    assert_eq!(view_of(&state).0, 0.0, "fitted, as asked");
}

/// A pan or a zoom made after a step and before the frame's own picture
/// is in, on the picture of the frame before still on screen, is the
/// view the frame arrives at, whether its camera picture comes first or
/// the develop does.
#[test]
fn with_the_zoom_kept_a_pan_or_a_zoom_before_the_picture_arrives_stays() {
    for stands in [true, false] {
        for zoomed in [true, false] {
            let what = format!("stand-in {stands}, zoomed {zoomed}");
            let (app, state, _worker) = kept_at_one_to_one("keep-moved-before");
            app.invoke_select(1);
            // The frame before, still on screen.
            draw_laid_out(&app, &state);
            let want = if zoomed {
                press(&app, "z");
                (3.0, view_of(&state).1)
            } else {
                pan_to(&app, &state, (2000.0, 3000.0));
                (1.0, (2000.0, 3000.0))
            };
            if stands {
                let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
                deliver_preview(&app, loaded);
                lay_out_stand_in(&app, &state);
                near_view(view_of(&state), want, &format!("{what}: on the stand-in"));
            }
            land_and_lay_out(&app, &state, (6000, 4000));
            near_view(view_of(&state), want, &format!("{what}: on the develop"));
        }
    }
}

/// The same from a fit: a zoom made before the frame's picture is in is
/// the frame's, which carried none.
#[test]
fn with_the_zoom_kept_a_zoom_from_fit_before_the_picture_arrives_stays() {
    let (app, state, _worker) = developed_window(4, Some("keep-fit-zoomed"));
    app.set_keep_zoom(true);
    app.invoke_select(1);
    draw_laid_out(&app, &state);
    assert_eq!(view_of(&state).0, 0.0);
    app.invoke_zoom_to(1.0, 300.0, 200.0);
    let want = view_of(&state);
    assert_eq!(want.0, 1.0);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    lay_out_stand_in(&app, &state);
    near_view(view_of(&state), want, "on the stand-in");
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), want, "on the develop");
}

/// A zoom by the wheel before the frame's picture is in is the
/// develop's own, as the one carried is: a camera picture smaller than
/// the develop does not shrink it on the way.
#[test]
fn with_the_zoom_kept_a_wheel_zoom_before_the_picture_arrives_keeps_its_scale() {
    for said in [true, false] {
        for zoomed in [true, false] {
            let what = format!("size said {said}, from a zoom {zoomed}");
            let (app, state, _worker) = kept_at_one_to_one("keep-wheel-before");
            if !zoomed {
                app.invoke_reset_view();
            }
            app.invoke_select(1);
            draw_laid_out(&app, &state);
            app.invoke_zoom(1.25, 400.0, 300.0);
            let want = view_of(&state);
            let loaded = camera_picture(&state.borrow(), 1, (3000, 2000));
            deliver_preview(&app, loaded);
            lay_out_stand_in(&app, &state);
            if said {
                open_said(&app, &state, 1, (6000, 4000));
                lay_out_stand_in(&app, &state);
            }
            land_and_lay_out(&app, &state, (6000, 4000));
            near_view(view_of(&state), want, &what);
        }
    }
}

/// A focus point of the camera's, `area` of its picture.
fn focused_at(
    area: [f32; 4],
) -> Option<(
    greycard_core::raw::FocusPoint,
    greycard_core::raw::Orientation,
)> {
    let point = greycard_core::raw::FocusPoint { area, aspect: 1.5 };
    Some((point, greycard_core::raw::Orientation::Normal))
}

/// Z from a fit while the camera picture of the frame before still
/// stands in goes to the open frame's focus point once its own picture
/// is in, not to the one of the frame on screen.
#[test]
fn with_the_zoom_kept_the_zoom_key_waits_for_the_open_frames_focus_point() {
    let (app, state, _worker) = developed_window(4, Some("keep-focus-waits"));
    app.set_keep_zoom(true);
    stand_in_for(
        &app,
        &state,
        1,
        (6000, 4000),
        focused_at([0.7, 0.2, 0.1, 0.1]),
    );
    lay_out_stand_in(&app, &state);
    app.invoke_select(2);
    assert_eq!(
        standing_in(&state.borrow()),
        Some(1),
        "frame 1 still stands in"
    );
    press(&app, "z");
    let mut st = state.borrow_mut();
    crate::panel::viewport::focus_arrived(&mut st, &app);
    let middle = (st.develop.zoom, st.develop.center);
    near_view(middle, (3.0, (3000.0, 2000.0)), "not frame 1's");
    focus_frame(&mut st, 2, (6000, 4000), focused_at([0.2, 0.6, 0.1, 0.1]));
    placeholder_arrived(&mut st, &app, 2);
    lay_out_current(&mut st, &app, 2, true);
    crate::panel::viewport::focus_arrived(&mut st, &app);
    let own = (st.develop.zoom, st.develop.center);
    near_view(own, (3.0, (1500.0, 2600.0)), "frame 2's own");
}

/// A pan before the frame's picture is in goes on from the frame's own
/// place, not from where the frame before is seen, and is remembered
/// when the frame is left before its picture came.
#[test]
fn with_the_zoom_kept_a_pan_before_the_picture_arrives_moves_the_frames_own_place() {
    let (app, state, _worker) = kept_at_one_to_one("keep-own-moved");
    app.invoke_select(1);
    land_and_lay_out(&app, &state, (6000, 4000));
    pan_to(&app, &state, (1500.0, 3000.0));
    app.invoke_select(0);
    land_and_lay_out(&app, &state, (6000, 4000));
    pan_to(&app, &state, (4500.0, 1000.0));
    app.invoke_select(1);
    draw_laid_out(&app, &state);
    pan_to(&app, &state, (4400.0, 1200.0));
    app.invoke_select(0);
    land_and_lay_out(&app, &state, (6000, 4000));
    app.invoke_select(1);
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), (1.0, (1400.0, 3200.0)), "its own, moved");
}

/// What is left of a touchpad's scroll begun on the frame before moves
/// the view of the frame stepped to, and gives it no place of its own;
/// a scroll begun on it does.
#[test]
fn with_the_zoom_kept_a_scroll_left_from_the_frame_before_keeps_no_place() {
    for glides in [true, false] {
        let (app, state, _worker) = kept_at_one_to_one("keep-glide");
        app.invoke_wheel_pan(-10.0, 0.0);
        // The last of it just before the step, or long before.
        let last = std::time::Instant::now() + std::time::Duration::from_secs(60);
        {
            let mut st = state.borrow_mut();
            let scrolled = st.develop.scrolled.as_mut().expect("scrolled");
            assert!(scrolled.1.is_some());
            scrolled.0 = last;
            if !glides {
                st.develop.scrolled = None;
            }
        }
        app.invoke_select(1);
        draw_laid_out(&app, &state);
        let before = view_of(&state).1;
        app.invoke_wheel_pan(-10.0, 0.0);
        let after = view_of(&state).1;
        assert!(after.0 > before.0, "panned");
        land_and_lay_out(&app, &state, (6000, 4000));
        near_view(view_of(&state), (1.0, after), "moved all the same");
        app.invoke_select(2);
        let st = state.borrow();
        let key = st.key_of(1).unwrap();
        assert_eq!(st.develop.places.contains_key(&key), !glides);
    }
}

/// A pan or a press on the navigator between the camera picture's
/// arrival and its first draw is taken on the picture still on screen,
/// whatever the loupe laid out before it.
#[test]
fn with_the_zoom_kept_a_move_before_the_stand_ins_first_draw_lands_where_aimed() {
    for navigated in [false, true] {
        let (app, state, _worker) = kept_at_one_to_one("keep-first-draw");
        // A portrait laid out by the loupe earlier.
        app.invoke_select(2);
        let loaded = camera_picture(&state.borrow(), 2, (4000, 6000));
        deliver_preview(&app, loaded);
        lay_out_stand_in(&app, &state);
        app.invoke_select(0);
        land_and_lay_out(&app, &state, (6000, 4000));
        pan_to(&app, &state, (4500.0, 1000.0));
        app.invoke_select(1);
        draw_laid_out(&app, &state);
        let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
        deliver_preview(&app, loaded);
        assert_eq!(state.borrow().develop.image_size, (0, 0), "not drawn yet");
        let want = if navigated {
            app.invoke_navigate(0.5, 0.5);
            (3000.0, 2000.0)
        } else {
            pan_to(&app, &state, (4400.0, 1100.0));
            (4400.0, 1100.0)
        };
        lay_out_stand_in(&app, &state);
        near_view(
            view_of(&state),
            (1.0, want),
            &format!("navigated {navigated}"),
        );
    }
}

/// A zoom made before the session has drawn any picture is about the
/// middle of the first, and the zoom key's goes on to the focus point
/// once the frame says it.
#[test]
fn with_the_zoom_kept_a_zoom_before_the_first_picture_is_about_its_middle() {
    for focused in [false, true] {
        let app = window(4);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(4));
        app.set_keep_zoom(true);
        app.invoke_select(0);
        press(&app, "z");
        let mut st = state.borrow_mut();
        crate::panel::viewport::focus_arrived(&mut st, &app);
        let point = focused.then(|| focused_at([0.2, 0.6, 0.1, 0.1])).flatten();
        focus_frame(&mut st, 0, (6000, 4000), point);
        placeholder_arrived(&mut st, &app, 0);
        lay_out_current(&mut st, &app, 0, true);
        crate::panel::viewport::focus_arrived(&mut st, &app);
        let want = if focused {
            (1500.0, 2600.0)
        } else {
            (3000.0, 2000.0)
        };
        let view = (st.develop.zoom, st.develop.center);
        near_view(view, (3.0, want), &format!("focused {focused}"));
    }
}

/// Z between the camera picture's arrival and its first draw goes to its
/// focus point in its own size, not in the one of the frame before.
#[test]
fn with_the_zoom_kept_the_zoom_key_before_the_first_draw_finds_the_focus_point() {
    let (app, state, _worker) = developed_window(4, Some("keep-focus-undrawn"));
    app.set_keep_zoom(true);
    app.invoke_select(1);
    draw_laid_out(&app, &state);
    {
        let mut st = state.borrow_mut();
        focus_frame(&mut st, 1, (3000, 2000), focused_at([0.7, 0.2, 0.1, 0.1]));
        placeholder_arrived(&mut st, &app, 1);
    }
    press(&app, "z");
    let mut st = state.borrow_mut();
    lay_out_current(&mut st, &app, 1, true);
    crate::panel::viewport::focus_arrived(&mut st, &app);
    let view = (st.develop.zoom, st.develop.center);
    near_view(view, (3.0, (2250.0, 500.0)), "its own point");
}

/// A raw's quick develop, kept from Cull for want of a camera picture,
/// is never drawn past its own pixels, nor a full one asked for.
#[test]
fn with_the_zoom_kept_a_quick_develop_standing_in_is_not_enlarged() {
    let (app, state, _worker) = kept_at_one_to_one("keep-quick-develop");
    app.invoke_select(1);
    let mut preview = cull::Preview::new(1500, 1000, vec![0; 1500 * 1000 * 4], (1500, 1000), false);
    preview.developed = true;
    let loaded = cull::Loaded::Ok {
        file: 1,
        frame: state.borrow().key_of(1).unwrap(),
        size: 1500,
        preview: Arc::new(preview),
    };
    deliver_preview(&app, loaded);
    open_said(&app, &state, 1, (6000, 4000));
    lay_out_stand_in(&app, &state);
    assert_eq!(stand_in_most(&state.borrow()), Some(0.25));
}

/// A middle click to 200% and back before the frame's picture is in
/// leaves the frame at its own place.
#[test]
fn with_the_zoom_kept_a_middle_click_and_back_keeps_the_frames_own_place() {
    let (app, state, _worker) = kept_at_one_to_one("keep-middle-click");
    app.invoke_select(1);
    land_and_lay_out(&app, &state, (6000, 4000));
    pan_to(&app, &state, (1500.0, 3000.0));
    app.invoke_select(0);
    land_and_lay_out(&app, &state, (6000, 4000));
    pan_to(&app, &state, (4500.0, 1000.0));
    app.invoke_select(1);
    draw_laid_out(&app, &state);
    app.invoke_toggle_zoom_200(300.0, 300.0);
    assert_eq!(view_of(&state).0, 2.0);
    app.invoke_toggle_zoom_200(300.0, 300.0);
    assert_eq!(view_of(&state).0, 1.0);
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), (1.0, (1500.0, 3000.0)), "its own");
}

/// Frames stepped through before the session's first develop has landed,
/// where nothing can be held on screen and the view is fitted meanwhile,
/// still carry the zoom, a pan on the way or not; a fit asked for does
/// not.
#[test]
fn with_the_zoom_kept_steps_before_the_first_develop_carry_it() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Then {
        Step,
        Pan,
        Fit,
    }
    for then in [Then::Step, Then::Pan, Then::Fit] {
        let app = window(4);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, folder(4));
        app.set_keep_zoom(true);
        app.invoke_select(0);
        let loaded = camera_picture(&state.borrow(), 0, (6000, 4000));
        deliver_preview(&app, loaded);
        lay_out_stand_in(&app, &state);
        app.invoke_zoom_to(1.0, 400.0, 300.0);
        pan_to(&app, &state, (4500.0, 1000.0));
        assert!(state.borrow().develop.base_white.is_none());
        app.invoke_select(1);
        match then {
            Then::Step => app.invoke_select(2),
            Then::Pan => app.invoke_pan(0.0, 0.0),
            Then::Fit => app.invoke_reset_view(),
        }
        let open = state.borrow().current.unwrap();
        let loaded = camera_picture(&state.borrow(), open, (6000, 4000));
        deliver_preview(&app, loaded);
        lay_out_stand_in(&app, &state);
        if then == Then::Fit {
            assert_eq!(view_of(&state).0, 0.0);
        } else {
            near_view(
                view_of(&state),
                (1.0, (4500.0, 1000.0)),
                &format!("{then:?}"),
            );
        }
    }
}

/// The switch turned off while the frame stepped to develops: the
/// frame opens fitted, as with the switch never on.
#[test]
fn with_the_zoom_kept_turned_off_before_the_develop_lands_it_opens_fitted() {
    let (app, state, _worker) = kept_at_one_to_one("keep-turned-off");
    app.invoke_select(1);
    app.set_keep_zoom(false);
    app.invoke_keep_zoom_changed();
    land_and_lay_out(&app, &state, (6000, 4000));
    assert_eq!(view_of(&state).0, 0.0, "fitted");
}

/// A level named on the stand-in, after a free zoom carried, is the
/// view the develop lands at, named as it was chosen: the stand-in
/// laid out took the carried view, which never reaches the develop.
#[test]
fn with_the_zoom_kept_a_level_named_on_the_stand_in_is_the_one_kept() {
    let (app, state, _worker) = kept_at_one_to_one("keep-named-on-stand-in");
    state.borrow_mut().develop.zoom_free = true;
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    lay_out_stand_in(&app, &state);
    press(&app, "z");
    assert_eq!(view_of(&state).0, 3.0, "Z on the stand-in");
    land_and_lay_out(&app, &state, (6000, 4000));
    let st = state.borrow();
    assert_eq!(st.develop.zoom, 3.0, "the level named");
    assert!(!st.develop.zoom_free, "and named, not free");
}

/// A frame left while its view waits to be re-centered, as after a
/// develop of a new size not laid out yet, still carries its zoom
/// and place: the center is a point of the frame laid out last.
#[test]
fn with_the_zoom_kept_a_frame_left_before_its_new_size_is_laid_out_carries() {
    let (app, state, _worker) = kept_at_one_to_one("keep-new-size");
    state.borrow_mut().develop.image_size = (0, 0);
    app.invoke_select(1);
    land_and_lay_out(&app, &state, (6000, 4000));
    near_view(view_of(&state), (1.0, (4500.0, 1000.0)), "the same spot");
}

/// Cull drawn developed opens each frame as Develop does: fitted
/// with the switch off, at the zoom kept on the same spot with it on.
#[test]
fn cull_drawn_developed_keeps_the_zoom_as_develop_does() {
    for keep in [false, true] {
        let (app, state, _worker) = kept_at_one_to_one("keep-cull-developed");
        app.set_keep_zoom(keep);
        enter_developed(&mut state.borrow_mut(), &app);
        app.invoke_select(1);
        land_and_lay_out(&app, &state, (6000, 4000));
        if keep {
            near_view(view_of(&state), (1.0, (4500.0, 1000.0)), "kept");
        } else {
            assert_eq!(view_of(&state).0, 0.0, "fitted");
        }
    }
}

/// Cull's loupe on the camera's pictures: with the zoom kept between
/// frames, a frame of another shape lands at the zoom on the same
/// spot, and a frame come back to at its own place. With the switch
/// off, the zoom stays and a frame of another size is centered, as it
/// always was.
#[test]
fn in_cull_the_zoom_kept_lands_on_the_same_spot_and_a_frames_own() {
    for keep in [true, false] {
        let (app, state, _worker) = developed_window(4, Some("keep-cull"));
        app.set_keep_zoom(keep);
        let mut st = state.borrow_mut();
        enter_cull(&mut st, &app, 1);
        focus_frame(&mut st, 0, (6000, 4000), None);
        focus_frame(&mut st, 1, (4000, 6000), None);
        focus_frame(&mut st, 2, (6000, 4000), None);
        lay_out_current(&mut st, &app, 0, false);
        assert_eq!(st.develop.image_size, (6000, 4000));
        st.develop.zoom = 1.0;
        st.develop.center = (4500.0, 1000.0);
        // As a pan there leaves it.
        crate::panel::viewport::view_taken(&mut st, &app, crate::panel::viewport::Moved::To);
        cull_select(&mut st, &app, 1);
        lay_out_current(&mut st, &app, 1, false);
        let view = (st.develop.zoom, st.develop.center);
        if keep {
            near_view(view, (1.0, (3000.0, 1500.0)), "the same spot");
        } else {
            near_view(view, (1.0, (2000.0, 3000.0)), "centered");
            continue;
        }
        st.develop.center = (1000.0, 5000.0);
        cull_select(&mut st, &app, 2);
        lay_out_current(&mut st, &app, 2, false);
        let view = (st.develop.zoom, st.develop.center);
        near_view(view, (1.0, (1500.0, 3333.3)), "the place left");
        cull_select(&mut st, &app, 0);
        lay_out_current(&mut st, &app, 0, false);
        let view = (st.develop.zoom, st.develop.center);
        near_view(view, (1.0, (4500.0, 1000.0)), "frame 0's own");
    }
}

/// The whole sensor's camera picture onto a crop, under each of the
/// edit's four quarter turns, mirrored and not: the same place.
#[test]
fn the_stand_ins_place_goes_through_every_turn_and_mirror_to_a_crop() {
    for turns in 0..4i32 {
        for flip in [false, true] {
            let (app, state, _worker) = developed_window(4, None);
            app.invoke_select(1);
            app.set_geo_turns(turns);
            app.set_geo_flip(flip);
            let plane = if turns % 2 == 1 {
                (4000u32, 6000u32)
            } else {
                (6000, 4000)
            };
            {
                let mut st = state.borrow_mut();
                focus_frame(&mut st, 1, (6000, 4000), None);
                st.develop.zoom = 1.0;
                st.develop.image_size = plane;
                st.develop.center = (0.7 * plane.0 as f32, 0.3 * plane.1 as f32);
            }
            app.set_geo_has_crop(true);
            app.set_geo_crop_x(0.5);
            app.set_geo_crop_y(0.0);
            app.set_geo_crop_w(0.5);
            app.set_geo_crop_h(1.0);
            land_and_lay_out(&app, &state, (6000, 4000));
            let want = (0.2 * plane.0 as f32, 0.3 * plane.1 as f32);
            near_view(
                view_of(&state),
                (1.0, want),
                &format!("{turns} turns, mirrored {flip}"),
            );
        }
    }
}

/// A develop as the worker delivers one: a picture of `size` and
/// nothing else of interest.
fn developed(generation: u64, size: (u32, u32)) -> crate::worker::Outcome {
    developed_at(generation, size, 0)
}

/// The same, developed at `turn` quarter turns of the frame.
fn developed_at(generation: u64, size: (u32, u32), turn: u8) -> crate::worker::Outcome {
    developed_as(generation, size, turn, crate::finish::Source::SCENE)
}

/// The same, of a picture of `kind`: a raw's scene, or a picture
/// already rendered.
fn developed_as(
    generation: u64,
    size: (u32, u32),
    turn: u8,
    kind: crate::finish::Source,
) -> crate::worker::Outcome {
    crate::worker::Outcome::Developed {
        generation,
        turn,
        kind,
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

/// The worker's open of the frame chosen last: a raw, or a
/// picture already rendered.
fn opened(generation: u64, kind: crate::worker::SourceKind) -> crate::worker::Outcome {
    crate::worker::Outcome::Opened {
        generation,
        as_shot: (5500.0, 0.0),
        frame: None,
        profile: None,
        lens: crate::worker::LensReport::NoDatabase,
        lens_options: Vec::new(),
        kind,
        shot: Default::default(),
        taken: None,
        blend: None,
    }
}

/// A frame drawn, as far as a window without a GPU goes: the
/// render's own start, which takes up a develop that has landed,
/// and the kind the view is given for the picture on the GPU.
fn draw(app: &App, state: &Rc<Shared>) -> crate::finish::Source {
    crate::panel::startup::land_pending(&mut state.borrow_mut(), app).kind
}

/// The look the view is given: of the edit it draws the picture on
/// the GPU under, as the render reads it.
fn drawn_look(app: &App, state: &Rc<Shared>) -> f32 {
    let st = state.borrow();
    let panel = crate::panel::edit::read_edit(app, &st.develop.edit, st.develop.target);
    View::with_look(&crate::panel::startup::view_edit(&st, &panel))
        .light
        .exposure
}

/// The picture on screen is finished as what it is, whatever the
/// open frame is: a raw's develop held up while a picture file
/// opens is still drawn as a raw's scene, through its baseline and
/// its shoulder, until the picture's own develop lands in its
/// place, and the other way about. Drawn as the open frame's kind,
/// a picture already rendered would flash over a stop too bright
/// and too contrasty, and a raw's scene would go dark and flat.
#[test]
fn the_picture_on_screen_is_drawn_as_its_own_kind_until_the_next_lands() {
    use crate::finish::Source;
    use crate::worker::SourceKind;
    let files: Vec<std::path::PathBuf> = ["IMG_0000.CR3", "IMG_0001.JPG", "IMG_0002.CR3"]
        .iter()
        .map(|f| std::path::PathBuf::from("/nowhere").join(f))
        .collect();
    let app = window(3);
    let (state, _worker) = state_for(&app, files);
    let picture = || SourceKind::Picture {
        space: "sRGB".into(),
        bits: 8,
    };
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;

    // A raw opens and develops: its scene is what the view draws.
    let raw = Source::raw("Canon", "EOS R5");
    app.invoke_select(0);
    crate::panel::deliver::deliver(&app, opened(generation(&state), SourceKind::Raw));
    let developed = developed_as(generation(&state), (6000, 4000), 0, raw);
    crate::panel::deliver::deliver(&app, developed);
    assert_eq!(draw(&app, &state), raw);

    // On to a picture file: its open says what it is, to the
    // panel, and the raw's develop held on screen meanwhile is
    // still drawn as the raw's scene.
    app.invoke_select(1);
    assert!(
        state.borrow().develop.held.is_some(),
        "the raw's develop is held"
    );
    crate::panel::deliver::deliver(&app, opened(generation(&state), picture()));
    assert!(!app.get_raw_input(), "the panel's is the picture's");
    assert_eq!(draw(&app, &state), raw, "the picture on screen's");
    // Its develop delivered, the frame that takes it up draws it
    // as what it is.
    let developed = developed_as(generation(&state), (4000, 3000), 0, Source::Display);
    crate::panel::deliver::deliver(&app, developed);
    assert_eq!(draw(&app, &state), Source::Display);

    // And the other way: a raw opened over the picture's develop.
    app.invoke_select(2);
    assert!(state.borrow().develop.held.is_some());
    crate::panel::deliver::deliver(&app, opened(generation(&state), SourceKind::Raw));
    assert!(app.get_raw_input());
    assert_eq!(draw(&app, &state), Source::Display);
    let developed = developed_as(generation(&state), (6000, 4000), 0, raw);
    crate::panel::deliver::deliver(&app, developed);
    assert_eq!(draw(&app, &state), raw);
}

/// A frame chosen and left before its develop lands leaves the
/// picture on screen what it was, under that picture's own look:
/// the frame it is a develop of, as the panel last had it, and not
/// the look of the frame passed through. Its late develop is
/// dropped, and the next frame's own takes the held look away.
#[test]
fn a_frame_left_before_its_develop_keeps_the_last_picture_under_its_look() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    // Z develops, and its exposure moves on the panel after.
    app.invoke_select(0);
    crate::panel::deliver::deliver(&app, developed(generation(&state), (6000, 4000)));
    draw(&app, &state);
    app.set_exposure(1.5);
    assert_eq!(drawn_look(&app, &state), 1.5);

    // On to A, whose own look is other, and on to B before A's
    // develop lands: Z's picture is drawn under Z's look all along.
    app.invoke_select(1);
    app.set_exposure(-1.0);
    assert_eq!(drawn_look(&app, &state), 1.5);
    let late = generation(&state);
    app.invoke_select(2);
    draw(&app, &state);
    assert_eq!(drawn_look(&app, &state), 1.5, "Z's look over Z's picture");

    // A's develop, landing late, is not B's.
    crate::panel::deliver::deliver(&app, developed(late, (6000, 4000)));
    assert!(state.borrow().develop.pending.is_none());
    assert_eq!(drawn_look(&app, &state), 1.5);
    // B's own lands, and is drawn under B's panel.
    app.set_exposure(0.25);
    crate::panel::deliver::deliver(&app, developed(generation(&state), (6000, 4000)));
    draw(&app, &state);
    assert!(state.borrow().develop.held.is_none());
    assert_eq!(drawn_look(&app, &state), 0.25);
}

/// The droppers that read the picture's pixels wait for the open
/// frame's develop: the last frame's held up meanwhile is another
/// frame's, and a camera picture standing in is not the develop
/// the texture holds. The status line says so, as the Neutral
/// dropper's does.
#[test]
fn a_dropper_waits_for_the_open_frames_develop() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    app.invoke_select(0);
    crate::panel::deliver::deliver(&app, developed(generation(&state), (6000, 4000)));
    draw(&app, &state);
    app.set_picking("Curve".into());
    let wait = "curve: wait for the develop";

    // The last frame's develop held.
    app.invoke_select(1);
    app.set_status("".into());
    app.invoke_pick_pressed(400.0, 300.0);
    assert_eq!(app.get_status(), wait);
    assert!(state.borrow().develop.picking.is_none());

    // Its camera picture standing in.
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    app.set_status("".into());
    app.invoke_pick_pressed(400.0, 300.0);
    assert_eq!(app.get_status(), wait);

    // Its develop delivered, and not yet up on the GPU: the
    // texture and the size the view maps by are still the last's.
    crate::panel::deliver::deliver(&app, developed(generation(&state), (6000, 4000)));
    app.set_status("".into());
    app.invoke_pick_pressed(400.0, 300.0);
    assert_eq!(app.get_status(), wait);

    // Up: the dropper reads it (here, with no GPU to sample, it
    // finds nothing and says nothing).
    draw(&app, &state);
    app.set_status("".into());
    app.invoke_pick_pressed(400.0, 300.0);
    assert_eq!(app.get_status(), "");

    // In and out of Cull on the same frame, its loupe picture
    // standing in for the develop that asks for: nothing held, the
    // develop on the GPU the frame's own, and still the texture is
    // not what is on screen. The Neutral dropper waits too.
    crate::testing::cull_toggled(&app);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    app.invoke_cull_leave();
    {
        let st = state.borrow();
        assert!(st.develop.held.is_none());
        assert_eq!(standing_in(&st), Some(1));
    }
    for (dropper, said) in [
        ("Curve", wait),
        ("White", "white balance: wait for the develop"),
    ] {
        app.set_picking(dropper.into());
        app.set_status("".into());
        app.invoke_pick_pressed(400.0, 300.0);
        assert_eq!(app.get_status(), said, "{dropper}");
    }
}

/// Cull left onto another frame than the one developed, with no
/// camera picture of it to stand in: the develop still on the GPU
/// is drawn under its own frame's look, as it was saved on the way
/// into the mode, until this frame's lands.
#[test]
fn leaving_cull_onto_another_frame_keeps_the_last_picture_under_its_look() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    app.invoke_select(0);
    crate::panel::deliver::deliver(&app, developed(generation(&state), (6000, 4000)));
    draw(&app, &state);
    app.set_exposure(1.5);

    // Into Cull, on to frame 1, whose camera picture never comes,
    // and out.
    crate::testing::cull_toggled(&app);
    app.invoke_select(1);
    app.invoke_cull_leave();
    assert_eq!(state.borrow().current, Some(1));
    assert_eq!(standing_in(&state.borrow()), None);
    assert_eq!(app.get_exposure(), 0.0, "the panel is frame 1's");
    draw(&app, &state);
    assert_eq!(
        drawn_look(&app, &state),
        1.5,
        "frame 0's look over its picture"
    );

    // Frame 1's own develop lands, under frame 1's panel.
    crate::panel::deliver::deliver(&app, developed(generation(&state), (6000, 4000)));
    draw(&app, &state);
    assert!(state.borrow().develop.held.is_none());
    assert_eq!(drawn_look(&app, &state), 0.0);

    // Back into Cull and out on the same frame: its own develop,
    // under its own panel, with nothing held.
    crate::testing::cull_toggled(&app);
    app.invoke_cull_leave();
    assert!(state.borrow().develop.held.is_none());
}

/// A frame come back to whose camera picture is still kept from
/// the first visit stands in with it at once, as on that visit,
/// rather than leaving the last frame's develop on screen under
/// a line that says it is the camera's preview.
#[test]
fn a_frame_come_back_to_stands_in_with_its_kept_camera_picture() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    assert_eq!(standing_in(&state.borrow()), Some(1));
    crate::panel::deliver::deliver(&app, developed(generation(&state), (6000, 4000)));
    draw(&app, &state);
    assert_eq!(
        standing_in(&state.borrow()),
        None,
        "its develop in its place"
    );

    // Frame 2 develops with no camera picture of its own in time.
    app.invoke_select(2);
    crate::panel::deliver::deliver(&app, developed(generation(&state), (6000, 4000)));
    draw(&app, &state);
    assert_eq!(standing_in(&state.borrow()), None);

    // Back to 1: frame 2's develop is held, and frame 1's camera
    // picture stands in over it, not that develop.
    app.invoke_select(1);
    assert!(state.borrow().develop.held.is_some());
    assert_eq!(standing_in(&state.borrow()), Some(1));
    assert!(app.get_placeholder());
    assert!(
        app.get_placeholder_status()
            .starts_with("camera preview: the camera JPEG, 6000 \u{d7} 4000")
    );
    // Until its develop lands.
    crate::panel::deliver::deliver(&app, developed(generation(&state), (6000, 4000)));
    draw(&app, &state);
    assert_eq!(standing_in(&state.borrow()), None);
    assert!(!app.get_placeholder());
    assert_eq!(app.get_placeholder_status(), "");
}

/// A camera picture Cull on the camera's JPEG asked for alone, kept
/// for a frame with an edit, does not stand in for that frame's
/// develop: the picture of its edit is asked for, as on a first
/// visit. One kept for a frame with no edit stands in at once, as
/// any kept camera picture does.
#[test]
fn a_kept_camera_only_picture_stands_in_only_for_a_frame_with_no_edit() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    {
        let mut st = state.borrow_mut();
        let mut edit = Edit::default();
        edit.bw.enabled = true;
        st.sidecars[1].record(edit);
        assert!(crate::edited::held_edited(&st, 1));
        assert!(!crate::edited::held_edited(&st, 2));
    }
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        for f in [1, 2] {
            let cull::Loaded::Ok { preview, .. } = camera_picture(&st, f, (6000, 4000)) else {
                unreachable!()
            };
            let preview = Arc::new(cull::Preview {
                camera_only: true,
                ..Arc::into_inner(preview).unwrap()
            });
            st.culling.hold.as_mut().unwrap().cache.insert(f, preview);
        }
    }
    // No edit: up at once.
    app.invoke_select(2);
    assert_eq!(standing_in(&state.borrow()), Some(2));
    crate::panel::deliver::deliver(&app, developed(generation(&state), (6000, 4000)));
    draw(&app, &state);
    assert_eq!(standing_in(&state.borrow()), None);
    // An edit: its stand-in asked for, the camera's not put up.
    app.invoke_select(1);
    assert_eq!(standing_in(&state.borrow()), None);
    let asked = state.borrow().culling.prefetch.asked();
    assert!(asked.iter().any(|w| w.file == 1 && !w.camera), "{asked:?}");
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    assert_eq!(standing_in(&state.borrow()), Some(1));
}

/// The edit's picture standing in is a 2048 px copy of the frame
/// with the crop in it: drawn as the frame its develop lands as,
/// once the open has said that frame's size, so a view wider than
/// the copy fits it as it will fit the develop (issue 76). Until
/// the open says, it waits and the picture on screen stays. A
/// frame cropped smaller than the view is drawn at 1:1 of the
/// frame, never enlarged; the camera's picture, the frame's own
/// size, fits as it did. Skipped without a GPU for the stand-in's
/// frame to draw through.
#[test]
fn an_edits_stand_in_fits_the_view_as_the_develop_will() {
    use crate::panel::viewport::{drawn_picture, effective_zoom};
    let Some((device, queue)) = greycard_viewport::testing::device("edit_stand_in") else {
        return;
    };
    let app = window(4);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(4));
    // The device goes with the test, even a failing one, not with
    // the thread's last timer.
    struct Unload(Rc<Shared>);
    impl Drop for Unload {
        fn drop(&mut self) {
            if let Ok(mut st) = self.0.try_borrow_mut() {
                st.develop.renderer = None;
            }
        }
    }
    let _unload = Unload(state.clone());
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    {
        let mut st = state.borrow_mut();
        st.develop.renderer = Some(crate::render::Renderer::new(&device, &queue));
        let mut edit = Edit::default();
        edit.bw.enabled = true;
        st.sidecars[1].record(edit.clone());
        // Frame 2 cropped to the middle half each way.
        edit.geometry.crop = Some(greycard_edit::geometry::Crop {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5,
        });
        st.sidecars[2].record(edit);
    }
    // A frame as the window draws one: the stand-in's draw only
    // while the loupe's picture is what is up.
    let frame = |state: &Rc<Shared>| {
        let mut st = state.borrow_mut();
        if crate::panel::startup::land_pending(&mut st, &app).loupe {
            cull_frame(&mut st, &app, state);
        }
    };
    // The edit's picture of `file`: 8 by 6, its own size.
    let edit_picture = |file: usize| {
        let cull::Loaded::Ok {
            file,
            frame: key,
            size,
            preview,
        } = camera_picture(&state.borrow(), file, (8, 6))
        else {
            unreachable!()
        };
        let preview = Arc::new(cull::Preview {
            edited: true,
            ..Arc::into_inner(preview).unwrap()
        });
        cull::Loaded::Ok {
            file,
            frame: key,
            size,
            preview,
        }
    };
    // The worker's open of a raw of `size`.
    let open = |state: &Rc<Shared>, size: (usize, usize)| {
        let mut outcome = opened(generation(state), crate::worker::SourceKind::Raw);
        if let crate::worker::Outcome::Opened { frame, .. } = &mut outcome {
            *frame = Some(Arc::new(greycard_core::raw::RawFrame {
                width: size.0,
                height: size.1,
                ..crate::panel::viewport::tests::daylight_frame()
            }));
        }
        crate::panel::deliver::deliver(&app, outcome);
    };
    assert!(app.get_view_width() > 8 && app.get_view_height() > 6);
    app.invoke_select(1);
    deliver_preview(&app, edit_picture(1));
    frame(&state);
    assert_eq!(standing_in(&state.borrow()), None);
    // The open says 60 by 40: up, as that frame, fitted below 1:1.
    open(&state, (60, 40));
    frame(&state);
    {
        let st = state.borrow();
        assert_eq!(standing_in(&st), Some(1));
        assert_eq!(st.develop.image_size, (60, 40));
        assert!((effective_zoom(&st, 30, 20) - 0.5).abs() < 1e-6);
    }
    // The develop lands at the size the stand-in had, with pixels,
    // since the renderer takes it up.
    let mut developed = developed(generation(&state), (60, 40));
    if let crate::worker::Outcome::Developed { image, .. } = &mut developed {
        *image = crate::worker::Developed::Halves(Arc::new(crate::worker::Halves {
            width: 60,
            height: 40,
            pixels: vec![Default::default(); 60 * 40 * 4],
        }));
    }
    crate::panel::deliver::deliver(&app, developed);
    frame(&state);
    {
        let st = state.borrow();
        assert_eq!(standing_in(&st), None);
        assert_eq!(drawn_picture(&st).0, (60, 40));
    }
    // Frame 2's edit's picture in hand before it is chosen; its
    // open says 40 by 30, cropped to 20 by 15: smaller than the
    // view, so 1:1 of the frame and not enlarged to fill it.
    deliver_preview(&app, edit_picture(2));
    app.invoke_select(2);
    frame(&state);
    assert_eq!(standing_in(&state.borrow()), None);
    open(&state, (40, 30));
    // The line says the frame's size from the first, not the copy's.
    assert!(
        app.get_placeholder_status()
            .contains("the edit, 20 \u{d7} 15")
    );
    frame(&state);
    {
        let st = state.borrow();
        assert_eq!(standing_in(&st), Some(2));
        assert_eq!(st.develop.image_size, (20, 15));
        assert_eq!(effective_zoom(&st, 30, 20), 1.0);
        // Frame 1's open is still known, for its picture if it
        // were still on screen.
        assert_eq!(opened_size(&st, 1), Some(Some((60, 40))));
    }
    // The camera's picture smaller than the view waits for the
    // open too, and is then drawn as the develop's size, fitted
    // as the develop will be; one of another shape (4:3 of a 3:2
    // frame) keeps its own, grown to meet the develop's height.
    app.invoke_select(3);
    let loaded = camera_picture(&state.borrow(), 3, (8, 6));
    deliver_preview(&app, loaded);
    frame(&state);
    assert_ne!(standing_in(&state.borrow()), Some(3));
    open(&state, (60, 40));
    frame(&state);
    let st = state.borrow();
    assert_eq!(standing_in(&st), Some(3));
    assert_eq!(st.develop.image_size, (53, 40));
    assert!((effective_zoom(&st, 30, 20) - 0.5).abs() < 1e-6);
}

/// A frame whose camera picture is kept, chosen while another
/// frame's still stands in, stands in with its own: not with the
/// other frame's under its own line.
#[test]
fn a_kept_frame_chosen_while_another_stands_in_shows_its_own_picture() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    app.invoke_select(2);
    let loaded = camera_picture(&state.borrow(), 2, (8192, 5464));
    deliver_preview(&app, loaded);
    crate::panel::deliver::deliver(&app, developed(generation(&state), (8192, 5464)));
    draw(&app, &state);

    // Frame 1's camera picture is up and its develop on the way.
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    assert_eq!(standing_in(&state.borrow()), Some(1));
    let first = generation(&state);

    // Back to 2, kept from before: its own picture, and its line.
    app.invoke_select(2);
    assert_eq!(standing_in(&state.borrow()), Some(2));
    assert!(
        app.get_placeholder_status()
            .starts_with("camera preview: the camera JPEG, 8192 \u{d7} 5464")
    );
    // Frame 1's develop, landing late, is dropped by the generation
    // guard, and 2's camera picture stays up.
    crate::panel::deliver::deliver(&app, developed(first, (6000, 4000)));
    draw(&app, &state);
    assert_eq!(standing_in(&state.borrow()), Some(2));
}

/// The picture on screen stays there until something replaces it.
/// A frame chosen whose camera JPEG never comes — its file has
/// none, or its decode came back with nothing — is drawn from the
/// develop still on the GPU and not from the open frame's own
/// size, which a select clears. Read from that, the viewport
/// draws into a one-pixel frame: the canvas over the whole of it,
/// dark until the develop lands.
#[test]
fn a_frame_with_no_camera_picture_keeps_the_last_develop_on_screen() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(&app, developed(generation, (6000, 4000)));
    assert_eq!(
        state.borrow().develop.shown_size,
        (6000, 4000),
        "the develop delivered is the picture the viewport draws"
    );

    // On to a frame whose file has no camera JPEG in it: the
    // decode comes back with nothing and the wait is given up.
    app.invoke_select(2);
    let frame = state.borrow().key_of(2).unwrap();
    deliver_preview(
        &app,
        cull::Loaded::Failed {
            file: 2,
            frame,
            size: 1024,
            message: "no camera preview in the file".into(),
        },
    );
    let st = state.borrow();
    assert!(st.culling.placeholder.is_none(), "nothing stands in for it");
    assert_eq!(
        st.develop.source_size,
        (0, 0),
        "the open frame has no develop of its own yet"
    );
    assert_eq!(
        placeholder::drawn_source(st.develop.source_size, st.develop.shown_size),
        (6000, 4000),
        "the picture on screen is drawn at its own size, not at nothing"
    );
}

/// A second frame chosen before the first has developed shows the
/// second frame's camera picture; the first frame's stays on
/// screen until the second's is decoded, rather than the viewport
/// going blank between them.
#[test]
fn a_second_frame_chosen_first_keeps_the_picture_there_is() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    assert_eq!(standing_in(&state.borrow()), Some(1));

    app.invoke_select(2);
    {
        let st = state.borrow();
        let wait = st
            .culling
            .placeholder
            .as_ref()
            .expect("the second frame waits");
        assert_eq!(wait.file, 2);
        assert!(!wait.up());
        assert_eq!(standing_in(&st), Some(1), "the picture there is stays");
    }
    assert!(app.get_placeholder(), "a camera picture is still on screen");

    // The first frame's develop, landing late for a frame no
    // longer selected, is not this frame's picture.
    assert!(
        !state
            .borrow()
            .culling
            .placeholder
            .as_ref()
            .unwrap()
            .replaced_by(1)
    );

    let loaded = camera_picture(&state.borrow(), 2, (6000, 4000));
    deliver_preview(&app, loaded);
    {
        let st = state.borrow();
        assert!(st.culling.placeholder.as_ref().unwrap().up());
        assert_eq!(standing_in(&st), Some(2));
    }
}

/// The develop wins the race: it lands before the JPEG is
/// decoded, and the JPEG coming back afterwards must not put a
/// camera picture over the developed one.
#[test]
fn a_develop_that_lands_first_keeps_the_late_camera_picture_down() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let generation = state.borrow().develop.generation;
    assert!(develop_landed(&mut state.borrow_mut(), &app, generation));
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    let st = state.borrow();
    assert!(
        st.culling.placeholder.is_none(),
        "the late JPEG re-armed the wait"
    );
    assert_eq!(standing_in(&st), None, "the late JPEG went up over ours");
    assert!(!app.get_placeholder());
    assert!(
        st.culling.hold.as_ref().unwrap().cache.get(1).is_some(),
        "the picture is still kept for the arrow back"
    );
}

/// A develop asked for before the frame on the panel was chosen
/// is a picture of another frame: it leaves the placeholder
/// standing, whether it arrives as a picture or as a failure.
#[test]
fn an_older_develop_leaves_the_placeholder_standing() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let older = state.borrow().develop.generation;
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    app.invoke_select(2);
    let loaded = camera_picture(&state.borrow(), 2, (6000, 4000));
    deliver_preview(&app, loaded);
    assert_eq!(standing_in(&state.borrow()), Some(2));
    // The render loop's question, asked of the older develop.
    assert!(!develop_landed(&mut state.borrow_mut(), &app, older));
    // And the same develop failing rather than landing.
    crate::panel::deliver::deliver(
        &app,
        crate::worker::Outcome::Failed {
            generation: older,
            message: "late".into(),
        },
    );
    let st = state.borrow();
    assert!(st.culling.placeholder.is_some());
    assert_eq!(standing_in(&st), Some(2));
    assert!(app.get_placeholder());
}

/// A control moved while the camera's picture stands in asks for
/// a develop, which writes "developing..." into the status line.
/// The line the window shows is the placeholder's own until that
/// develop lands, so the word over the picture and the line under
/// it cannot say different things.
#[test]
fn a_slider_over_the_placeholder_keeps_it_up_and_says_so() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    let said = app.get_placeholder_status().to_string();
    assert!(said.starts_with("camera preview: "), "{said}");
    let before = state.borrow().develop.generation;
    app.set_exposure(1.25);
    app.invoke_develop_changed();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(400));
    {
        let st = state.borrow();
        assert!(st.develop.generation > before, "no develop was asked for");
        assert!(
            st.culling.placeholder.is_some(),
            "the placeholder went down early"
        );
        assert!(
            st.culling
                .placeholder
                .as_ref()
                .unwrap()
                .replaced_by(st.develop.generation)
        );
    }
    assert!(app.get_placeholder());
    assert_eq!(app.get_placeholder_status(), said.as_str());
    assert_eq!(app.get_exposure(), 1.25, "the panel lost the slider");
    // That develop lands, and the line goes with the picture.
    let generation = state.borrow().develop.generation;
    assert!(develop_landed(&mut state.borrow_mut(), &app, generation));
    assert!(!app.get_placeholder());
    assert_eq!(app.get_placeholder_status(), "");
}

/// Undo, redo and a snapshot restored over the placeholder: each
/// re-keys a develop and leaves the camera picture standing until
/// it lands.
#[test]
fn undo_and_redo_over_the_placeholder_keep_it_up() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    for e in [1.25f32, 2.0] {
        app.set_exposure(e);
        app.invoke_develop_changed();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(400));
    }
    app.invoke_snapshot_taken();
    app.invoke_undo();
    let undone = app.get_exposure();
    assert_eq!(standing_in(&state.borrow()), Some(1), "undo took it down");
    assert!(app.get_placeholder());
    app.invoke_redo();
    let redone = app.get_exposure();
    assert_eq!(standing_in(&state.borrow()), Some(1), "redo took it down");
    assert!(app.get_placeholder());
    assert_ne!(undone, redone, "undo and redo did not move the panel");
    app.invoke_undo();
    app.invoke_snapshot_restored(0);
    assert_eq!(standing_in(&state.borrow()), Some(1));
    assert!(app.get_placeholder());
}

/// A frame turned while the placeholder is up: the camera picture
/// is drawn the other way up from the same bytes, a develop is
/// re-keyed, and nothing of the last frame's readings comes back
/// behind it.
#[test]
fn a_turn_over_the_placeholder_keeps_it_up_and_turns_the_picture() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    state.borrow_mut().develop.bins = Some((
        greycard_viewport::render::Tap::BeforeGlobalCurves,
        None,
        (0..768).map(|i| (i % 97) as u32 + 1).collect(),
    ));
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    let before = state.borrow().develop.generation;
    let turns_before = {
        let st = state.borrow();
        thumb_turns_of(&st.sidecars, &st.from_row, &st.cells, 1, &app, true)
    };
    app.invoke_frame_turned(1);
    let st = state.borrow();
    assert!(
        st.develop.generation > before,
        "the develop was not re-keyed"
    );
    assert_eq!(standing_in(&st), Some(1), "the turn took it down");
    assert_ne!(
        turns_before,
        thumb_turns_of(&st.sidecars, &st.from_row, &st.cells, 1, &app, true),
        "the camera picture would be drawn the same way up"
    );
    assert!(app.get_placeholder());
    assert!(st.develop.bins.is_none(), "the last frame's bins came back");
}

/// A frame turned with its develop on screen is drawn turned on
/// the frame the key was pressed on: the develop there is read
/// through the turn and the size the edit is measured by stands
/// on end, without waiting for the develop at the new turn. A
/// second turn before that lands stacks on the first, a develop
/// asked for at the turn between is dropped when it lands late,
/// and the one at the turn on screen settles it to no difference.
#[test]
fn a_turn_is_drawn_at_once_from_the_develop_on_screen() {
    use crate::panel::viewport::drawn_picture;
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    // What the render does with a develop that has landed.
    let land = |outcome| {
        crate::panel::deliver::deliver(&app, outcome);
        let mut st = state.borrow_mut();
        st.develop.pending.take().expect("the develop was taken");
        st.develop.source_size = st.develop.shown_size;
        crate::panel::viewport::settle_source_size(&mut st);
    };
    let generation = state.borrow().develop.generation;
    land(developed(generation, (6000, 4000)));
    assert_eq!(drawn_picture(&state.borrow()), ((6000, 4000), 0));

    app.invoke_frame_turned(1);
    let first = state.borrow().develop.generation;
    {
        let st = state.borrow();
        assert_eq!(st.sidecars[1].turn, 1);
        assert_eq!(
            drawn_picture(&st),
            ((4000, 6000), 1),
            "the turn waited for its develop"
        );
        assert_eq!(st.develop.source_size, (4000, 6000));
        // The edit is measured on the source standing on end.
        let frame = st.develop.edit.geometry.frame(4000.0, 6000.0, None);
        assert!(frame.size.1 > frame.size.0, "{:?}", frame.size);
    }

    app.invoke_frame_turned(1);
    assert_eq!(drawn_picture(&state.borrow()), ((6000, 4000), 2));
    // The first turn's develop, late: stale, and nothing moves.
    land_if_taken(&app, &state, developed_at(first, (4000, 6000), 1));
    assert_eq!(drawn_picture(&state.borrow()), ((6000, 4000), 2));

    // The second's lands, and the picture on the GPU is turned.
    let generation = state.borrow().develop.generation;
    land(developed_at(generation, (6000, 4000), 2));
    assert_eq!(drawn_picture(&state.borrow()), ((6000, 4000), 0));

    // Turned under the culling loupe, which draws the camera's
    // picture: once culling is left, the develop on screen is
    // drawn turned by the same rule, measured the way up it is.
    crate::testing::cull_toggled(&app);
    app.invoke_frame_turned(1);
    app.invoke_cull_leave();
    {
        let st = state.borrow();
        assert_eq!(drawn_picture(&st), ((4000, 6000), 1));
        assert_eq!(st.develop.source_size, (4000, 6000));
    }

    // Another frame chosen: the develop on screen is the last
    // frame's, under its own edit, and no turn of this one is
    // read into it.
    app.invoke_select(2);
    app.invoke_frame_turned(1);
    assert_eq!(drawn_picture(&state.borrow()), ((6000, 4000), 0));
}

/// A delivery that may be dropped as stale: taken, if it was not.
fn land_if_taken(app: &App, state: &Rc<Shared>, outcome: crate::worker::Outcome) {
    crate::panel::deliver::deliver(app, outcome);
    let mut st = state.borrow_mut();
    if st.develop.pending.take().is_some() {
        st.develop.source_size = st.develop.shown_size;
        crate::panel::viewport::settle_source_size(&mut st);
    }
}

/// The size the open frame is measured by follows its turn
/// however the turn came: a selection turned from the culling
/// loupe while another frame was under it, and a turn pressed
/// between a develop's delivery and the frame that takes it up.
#[test]
fn the_measured_size_follows_a_turn_however_it_came() {
    use crate::panel::viewport::drawn_picture;
    let app = window(4);
    let (state, worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let generation = state.borrow().develop.generation;
    land_if_taken(&app, &state, developed(generation, (6000, 4000)));
    assert_eq!(state.borrow().develop.source_size, (6000, 4000));

    // Culling, on to frame 2, and both turned together; then
    // back to frame 1 and out, with no camera picture of it.
    crate::testing::cull_toggled(&app);
    app.invoke_select(2);
    crate::panel::browser::turn_frames(&mut state.borrow_mut(), &app, &worker, &[1, 2], 1);
    app.invoke_select(1);
    {
        let st = state.borrow();
        assert_eq!(st.current, Some(1));
        assert_eq!(
            st.develop.source_size,
            (4000, 6000),
            "back on frame 1 under the loupe"
        );
    }
    app.invoke_cull_leave();
    {
        let st = state.borrow();
        assert_eq!(drawn_picture(&st), ((4000, 6000), 1));
        assert_eq!(st.develop.source_size, (4000, 6000));
    }

    // Its develop delivered, and a turn before the frame that
    // takes it up: that frame measures it on end again.
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(&app, developed_at(generation, (4000, 6000), 1));
    app.invoke_frame_turned(1);
    {
        let mut st = state.borrow_mut();
        // What the render does with it.
        st.develop.pending.take().expect("the develop was taken");
        st.develop.source_size = (4000, 6000);
        crate::panel::viewport::settle_source_size(&mut st);
        assert_eq!(st.develop.source_size, (6000, 4000));
        assert_eq!(drawn_picture(&st), ((6000, 4000), 1));
    }
}

/// The culling mode entered over a placeholder takes it, and
/// leaving the mode hands one back — but only where the loupe had
/// a picture of the frame to hold. A mode left before its first
/// decode has nothing standing in, and the developed picture on
/// screen keeps the panel.
#[test]
fn culling_entered_over_a_placeholder_takes_it_and_gives_it_back() {
    for decoded in [false, true] {
        let app = window(4);
        let (state, _worker) = state_for(&app, folder(4));
        app.invoke_select(1);
        let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
        deliver_preview(&app, loaded);
        assert!(app.get_placeholder());
        crate::testing::cull_toggled(&app);
        {
            let st = state.borrow();
            assert!(
                st.culling.placeholder.is_none(),
                "a wait survived into the mode"
            );
            assert!(
                st.culling.hold.is_none(),
                "the develop view's pictures survived"
            );
            assert!(st.culling.cull.is_some(), "the mode did not start");
        }
        assert!(!app.get_placeholder(), "the mode draws with the gate on");
        if decoded {
            let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
            deliver_preview(&app, loaded);
        }
        app.invoke_cull_leave();
        let st = state.borrow();
        assert!(st.culling.cull.is_none());
        assert_eq!(st.culling.placeholder.is_some(), decoded);
        assert_eq!(app.get_placeholder(), decoded);
        assert_eq!(
            app.get_placeholder_status().starts_with("camera preview: "),
            decoded,
            "the loupe's picture said {:?}",
            app.get_placeholder_status()
        );
    }
}

/// A frame with no camera JPEG in it is remembered as having
/// none: choosing it again costs no second decode, and the
/// picture on screen stays where it is either time.
#[test]
fn a_frame_with_no_camera_jpeg_is_not_asked_for_again() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let failed = {
        let st = state.borrow();
        cull::Loaded::Failed {
            file: 1,
            frame: st.key_of(1).unwrap(),
            size: 1024,
            message: "no camera preview in the file".into(),
        }
    };
    deliver_preview(&app, failed);
    app.invoke_select(2);
    app.invoke_select(1);
    let st = state.borrow();
    assert!(
        st.culling.hold.as_ref().unwrap().failed.contains_key(&1),
        "the frame is asked for again on every select"
    );
    assert!(
        st.culling.placeholder.is_none(),
        "it waits for a decode nobody sent"
    );
    assert!(!app.get_placeholder());
}

/// A picture file chosen while a placeholder is up takes it down
/// — there is no camera JPEG in a JPEG — and the pictures kept
/// are still trimmed to the window about it.
#[test]
fn a_picture_file_chosen_takes_the_placeholder_down_and_still_prunes() {
    let app = window(5);
    let mut files = folder(5);
    files[4] = std::path::PathBuf::from("/nowhere/scan.jpg");
    let (state, _worker) = state_for(&app, files);
    app.invoke_select(0);
    let loaded = camera_picture(&state.borrow(), 0, (6000, 4000));
    deliver_preview(&app, loaded);
    assert!(app.get_placeholder());
    app.invoke_select(4);
    let st = state.borrow();
    assert!(
        st.culling.placeholder.is_none(),
        "a picture file got a placeholder"
    );
    assert!(!app.get_placeholder());
    assert!(
        st.culling.hold.as_ref().unwrap().cache.get(0).is_none(),
        "the window was not trimmed on the way past"
    );
}

/// The histogram behind the curve editor goes with the scopes
/// while the camera picture stands in, and a touch of the curve
/// does not paint the last frame's back: the bins go with it.
#[test]
fn the_curve_editor_does_not_paint_the_last_frames_histogram_back() {
    fn bytes(img: &slint::Image) -> Vec<u8> {
        img.to_rgba8()
            .map(|b| b.as_bytes().to_vec())
            .unwrap_or_default()
    }
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    let last = (0..768).map(|i| (i % 97) as u32 + 1).collect::<Vec<u32>>();
    state.borrow_mut().develop.bins = Some((
        greycard_viewport::render::Tap::BeforeGlobalCurves,
        None,
        last.clone(),
    ));
    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    assert!(app.get_placeholder());
    let blank = bytes(&draw_curve(&app, None));
    assert_eq!(
        bytes(&app.get_curve_image()),
        blank,
        "the histogram was not taken off the curve"
    );
    // A point put on the curve, as the panel's own touch area
    // does: the curve is redrawn from whatever bins are in hand.
    app.invoke_curve_press(0.5, 0.5);
    assert_ne!(
        bytes(&app.get_curve_image()),
        bytes(&draw_curve(&app, Some(&last))),
        "the last frame's histogram came back behind the camera picture"
    );
}

/// A frame with no camera JPEG in it — a DNG written without one —
/// falls back to what the editor did before there were
/// placeholders: the picture on screen stays where it is until the
/// develop lands, and nothing says otherwise.
#[test]
fn a_frame_with_no_camera_jpeg_keeps_the_picture_on_screen() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let failed = {
        let st = state.borrow();
        cull::Loaded::Failed {
            file: 1,
            frame: st.key_of(1).unwrap(),
            size: 1024,
            message: "no camera preview in the file".into(),
        }
    };
    deliver_preview(&app, failed);
    let st = state.borrow();
    assert!(
        st.culling.placeholder.is_none(),
        "nothing is waited on any more"
    );
    assert_eq!(standing_in(&st), None);
    assert!(!app.get_placeholder());
    // Asked for once: the frame is not re-decoded every frame.
    assert!(st.culling.hold.as_ref().unwrap().failed.contains_key(&1));
}

/// Nothing that belongs to the developed picture is drawn over a
/// camera picture standing in for it: a mask handle is neither
/// drawn nor pressable while one is up, and both come back when
/// the develop does.
#[test]
fn a_mask_handle_is_not_pressable_over_a_camera_picture() {
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.set_mask_kind("Linear".into());
    let grabbed = Rc::new(std::cell::Cell::new(false));
    {
        let grabbed = grabbed.clone();
        app.on_mask_grabbed(move |_, _| grabbed.set(true));
    }
    // A handle at these view pixels sits at edge_l + 240 + x of the window.
    let left = app.get_edge_l() + 240.0;
    let press_handle = || {
        app.set_mask_handles(ModelRc::new(VecModel::from(vec![Pt {
            x: 360.0,
            y: 400.0,
        }])));
        grabbed.set(false);
        click(&app, left + 360.0, crate::testing::TOP_BAR + 400.0);
        grabbed.get()
    };
    assert!(press_handle(), "a handle on the developed picture");

    app.invoke_select(1);
    let loaded = camera_picture(&state.borrow(), 1, (6000, 4000));
    deliver_preview(&app, loaded);
    assert!(app.get_placeholder());
    assert!(
        !press_handle(),
        "a handle took a click over the camera's picture"
    );

    drop_placeholder(&mut state.borrow_mut(), &app);
    assert!(press_handle(), "the handle did not come back");
}

/// The frame on screen taken out of the list (moved with the
/// rejects, or deleted): the nearest frame left is chosen and
/// opens, in culling as in the loupe. The first cut left the old
/// picture up with no row chosen, since the row to select was
/// asked of `rebuild_browser`, which has no current frame then.
#[test]
fn the_frame_on_screen_dropped_from_the_list_hands_on_to_the_next() {
    let app = window(5);
    let (state, worker) = state_for(&app, folder(5));
    app.invoke_select(2);
    crate::testing::cull_toggled(&app);
    assert!(state.borrow().culling.cull.is_some());
    assert_eq!(state.borrow().current, Some(2));
    drop_files(&mut state.borrow_mut(), &app, &worker, &[2], "gone".into());
    assert_eq!(state.borrow().files.len(), 4);
    // The select is a timer away, as a click's would be.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        state.borrow().current,
        Some(2),
        "the frame after took its place"
    );
    assert_eq!(app.get_selected(), 2);
    assert_eq!(app.get_file_name(), "IMG_0003.CR3");
    assert!(state.borrow().culling.cull.is_some(), "culling was left");

    // The last frame: the one before takes over.
    app.invoke_select(3);
    drop_files(&mut state.borrow_mut(), &app, &worker, &[3], "gone".into());
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
    slint::platform::update_timers_and_animations();
    assert_eq!(state.borrow().current, Some(2));
    assert_eq!(app.get_file_name(), "IMG_0003.CR3");
}

/// Run what a turn of the event loop would: the change handlers
/// and the zero-length timers, the select after a drop among them.
fn settle() {
    for _ in 0..4 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
        slint::platform::update_timers_and_animations();
    }
}

/// Row `row` whole in the strip at its scroll, the pad beside it.
fn whole_in_strip(app: &App, row: i32) -> bool {
    let layout = crate::cells::strip_layout(app);
    let scroll = app.get_strip_scroll();
    layout.reveal(scroll, app.get_strip_view(), row) == scroll
}

/// Forty frames in a strip 1200 wide, frame `selected` chosen.
fn long_strip(selected: i32) -> (App, Rc<Shared>, Rc<Worker>) {
    let app = window(40);
    app.window()
        .set_size(slint::LogicalSize::new(1200.0, 800.0));
    let (state, worker) = state_for(&app, folder(40));
    settle();
    app.invoke_select(selected);
    settle();
    (app, state, worker)
}

/// The selected frame deleted mid-strip: the strip stays where it
/// was, the frames before it where they were, and the frame that
/// takes its place is chosen where it stood (issues 83 and 84).
#[test]
fn a_frame_deleted_mid_strip_leaves_the_strip_where_it_was() {
    let (app, state, worker) = long_strip(20);
    let layout = crate::cells::strip_layout(&app);
    let (left, width) = layout.place(20).unwrap();
    let mid = left + width / 2.0 - app.get_strip_view() / 2.0;
    app.invoke_strip_hold(mid);
    settle();
    let scroll = app.get_strip_scroll();
    assert!(scroll > 0.0 && whole_in_strip(&app, 20));
    drop_files(&mut state.borrow_mut(), &app, &worker, &[20], "gone".into());
    settle();
    assert_eq!(app.get_selected(), 20, "the frame after took its place");
    assert_eq!(app.get_strip_scroll(), scroll, "the strip jumped");
    assert!(whole_in_strip(&app, 20));
    // A new list after it is laid out afresh, from the start.
    crate::cells::set_rows(&app, vec![Default::default(); 30]);
    settle();
    let fresh = crate::cells::strip_layout(&app).reveal_ahead(0.0, app.get_strip_view(), 20);
    assert_eq!(app.get_strip_scroll(), fresh);
}

/// The selected frame deleted while the wheel had taken it off
/// screen, or cut it at the edge: the strip moves the least that
/// shows the frame chosen in its place and the frame before it, and
/// no further.
#[test]
fn a_frame_deleted_off_screen_brings_the_next_on_with_the_frame_before() {
    for away in [false, true] {
        let (app, state, worker) = long_strip(20);
        let layout = crate::cells::strip_layout(&app);
        let (left, _) = layout.place(20).unwrap();
        // Cut at the left edge by ten pixels, or a screen past it.
        let to = if away { left + 1500.0 } else { left + 10.0 };
        app.invoke_strip_hold(to);
        settle();
        assert!(!whole_in_strip(&app, 20));
        drop_files(&mut state.borrow_mut(), &app, &worker, &[20], "gone".into());
        settle();
        assert_eq!(app.get_selected(), 20);
        let (left, _) = crate::cells::strip_layout(&app).place(19).unwrap();
        assert_eq!(
            app.get_strip_scroll(),
            left - crate::strip::PAD,
            "the least scroll (away: {away})"
        );
    }
}

/// The grid holds still the same way: the selected frame deleted
/// mid-sheet leaves the sheet's scroll where it was.
#[test]
fn a_frame_deleted_mid_sheet_leaves_the_grid_where_it_was() {
    let (app, state, worker) = long_strip(0);
    app.set_grid_open(true);
    settle();
    app.invoke_select(20);
    settle();
    // Down a little: the selected frame still whole.
    app.invoke_scroll_by(30.0);
    settle();
    assert!(app.get_grid_scroll() > 0.0);
    // Where the cells are on screen: the sheet's top less the scroll.
    // A header that gains or loses a line as the counts change moves
    // the scroll with it, and the cells stay put.
    let on_screen = |app: &App| {
        i_slint_backend_testing::ElementHandle::find_by_element_id(app, "GridSheet::grid-sheet")
            .next()
            .map(|e| e.absolute_position().y)
            .expect("the sheet")
            - app.get_grid_scroll()
    };
    let at = on_screen(&app);
    drop_files(&mut state.borrow_mut(), &app, &worker, &[20], "gone".into());
    settle();
    assert_eq!(app.get_selected(), 20);
    assert_eq!(on_screen(&app), at, "the sheet jumped");
}

/// The last frames deleted from a sheet scrolled to its end: a row
/// goes, the sheet comes back up to its new end and no further, and
/// the frame before them is chosen, whole. A new list after that is
/// laid out afresh, from the top.
#[test]
fn the_last_frames_deleted_pull_the_sheet_back_to_its_new_end() {
    let (app, state, worker) = long_strip(0);
    app.set_grid_open(true);
    settle();
    app.invoke_select(39);
    settle();
    let end = app.get_grid_scroll();
    assert!(end > 0.0);
    // Twelve frames: at least a row of the sheet, whatever its
    // columns.
    let gone: Vec<usize> = (28..40).collect();
    drop_files(&mut state.borrow_mut(), &app, &worker, &gone, "gone".into());
    settle();
    assert_eq!(app.get_selected(), 27, "the frame before them");
    let held = app.get_grid_scroll();
    assert!(0.0 < held && held < end, "{held} against {end}");
    app.invoke_scroll_by(10_000.0);
    assert_eq!(app.get_grid_scroll(), held, "held at the new end");
    // Nothing chosen and the sheet part way down: a new list puts
    // it at the top.
    app.set_selected(-1);
    app.invoke_scroll_by(-30.0);
    settle();
    assert!(app.get_grid_scroll() > 0.0);
    crate::cells::set_rows(&app, vec![Default::default(); 40]);
    settle();
    assert_eq!(app.get_grid_scroll(), 0.0);
}

#[test]
fn e_enters_culling_return_and_escape_leave_it_and_c_compares() {
    let app = window(11);
    let leaves = Rc::new(RefCell::new(0));
    let counted = leaves.clone();
    app.on_cull_leave(move || *counted.borrow_mut() += 1);
    let compares = Rc::new(RefCell::new(Vec::new()));
    let seen = compares.clone();
    app.on_compare_asked(move || seen.borrow_mut().push("compare"));
    let seen = compares.clone();
    app.on_keep_asked(move || seen.borrow_mut().push("pin"));
    let rated = Rc::new(RefCell::new(Vec::new()));
    let seen = rated.clone();
    app.on_meta_key(move |key| {
        let known = meta::Change::from_key(&key).is_some();
        if known {
            seen.borrow_mut().push(key.to_string());
        }
        known
    });
    let answers = Rc::new(RefCell::new(Vec::new()));
    let seen = answers.clone();
    let weak = app.as_weak();
    app.on_rejects_answered(move |yes| {
        seen.borrow_mut().push(yes);
        weak.unwrap().set_rejects_open(false);
    });
    // E from the grid asks for Library's loupe (culling). Out of the
    // mode Return is nobody's.
    let asked = Rc::new(RefCell::new(0));
    let seen = asked.clone();
    app.on_cull_asked(move || *seen.borrow_mut() += 1);
    app.set_grid_open(true);
    press(&app, "e");
    assert_eq!(*asked.borrow(), 1);
    assert!(!app.get_grid_open());
    press(&app, Key::Return);
    assert_eq!(*leaves.borrow(), 0);
    // In it: C in the Loupe asks for Compare, and in Compare pins or
    // unpins. V is nobody's. The culling keys still reach the browser,
    // Return leaves to Develop, and Escape goes to the grid.
    app.set_culling(true);
    press(&app, "v");
    assert!(compares.borrow().is_empty());
    press(&app, "c");
    app.set_compare(2);
    press(&app, "C");
    assert_eq!(*compares.borrow(), ["compare", "pin"]);
    app.set_compare(1);
    press(&app, "3");
    press(&app, "x");
    assert_eq!(*rated.borrow(), ["3", "X"]);
    press(&app, Key::Return);
    assert_eq!(*leaves.borrow(), 1);
    press(&app, Key::Escape);
    assert!(app.get_grid_open());
    // The grid over the mode: Return closes the grid, and the
    // mode stays.
    press(&app, Key::Return);
    assert!(!app.get_grid_open());
    assert_eq!(*leaves.borrow(), 1);
    // The rejects sheet takes every key it is shown; Return is
    // its Move, once, and Escape its no.
    app.set_rejects_open(true);
    a_moment_on(&app);
    let asked_before = *asked.borrow();
    press(&app, "e");
    press(&app, "4");
    assert_eq!(*asked.borrow(), asked_before, "the sheet keeps E");
    assert_eq!(*leaves.borrow(), 1);
    assert_eq!(rated.borrow().len(), 2);
    press(&app, Key::Return);
    assert_eq!(*answers.borrow(), vec![true]);
    assert!(!app.get_rejects_open());
    assert_eq!(*leaves.borrow(), 1);
    app.set_rejects_open(true);
    a_moment_on(&app);
    press(&app, Key::Escape);
    assert_eq!(*answers.borrow(), vec![true, false]);
    // Ctrl+C is not the mode's.
    app.set_rejects_open(false);
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    press(&app, "c");
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    assert_eq!(*asked.borrow(), asked_before);
    assert!(!app.get_crop_mode(), "nor the crop's");
}

/// Everything the filter does to the browser, driven through the
/// window's own callbacks rather than the functions behind them:
/// the rows it leaves, the counts it puts on the chips, and what
/// happens to the selection when a star takes the frame on screen
/// out of the list.
///
/// A row and a file are two different numbers under a filter, and
/// confusing them is a bug this crate has shipped once already,
/// so the rows are checked by name and not by count.
#[test]
fn a_filter_leaves_the_rows_it_says_it_leaves() {
    let app = window(0);
    let (state, _worker) = state_for(&app, folder(6));
    {
        let mut st = state.borrow_mut();
        // Two five-star frames, two threes, two nothing.
        for (i, stars) in [0u8, 5, 3, 0, 5, 3].into_iter().enumerate() {
            st.sidecars[i].meta.set_rating(stars);
        }
        st.sidecars[1].meta.flag = meta::Flag::Pick;
        st.sidecars[4].meta.flag = meta::Flag::Reject;
        st.sidecars[2].meta.label = meta::Label::Red;
        st.sidecars[2].meta.keywords = vec!["harbor".into()];
        st.views.shown = (0..6).collect();
        st.current = Some(2);
    }
    rebuild_browser(&mut state.borrow_mut(), &app);
    assert_eq!(app.global::<FilterState>().get_total(), 6);
    assert_eq!(app.global::<FilterState>().get_shown(), 6);
    assert!(
        !app.global::<FilterState>().get_on(),
        "nothing asked of a frame yet"
    );

    // Three stars or more: the two fives and the two threes, and
    // the chips say so before they are pressed.
    let stars = app.global::<FilterState>().get_stars();
    assert_eq!(stars.row_data(3).unwrap().text, "3+");
    assert_eq!(stars.row_data(3).unwrap().count, 4);
    assert_eq!(stars.row_data(5).unwrap().count, 2);
    app.global::<FilterState>().invoke_star_picked(3);
    assert_eq!(state.borrow().views.shown, vec![1, 2, 4, 5]);
    assert_eq!(app.global::<FilterState>().get_shown(), 4);
    assert!(app.global::<FilterState>().get_on());
    assert_eq!(app.get_thumbs().row_count(), 4);
    assert_eq!(app.get_thumbs().row_data(0).unwrap().name, "IMG_0001.CR3");

    // The flag chips read how the frames the stars left are
    // flagged — their own group set aside, the other groups as
    // they stand: of those four, one is a pick and one a reject.
    let flags = app.global::<FilterState>().get_flags();
    assert_eq!(flags.row_data(1).unwrap().text, "Picked");
    assert_eq!(flags.row_data(1).unwrap().count, 1);
    assert_eq!(flags.row_data(2).unwrap().count, 1);
    app.global::<FilterState>().invoke_flag_toggled(1, false);
    assert_eq!(state.borrow().views.shown, vec![1]);
    // Any-of: the rejects as well, and then neither again.
    app.global::<FilterState>().invoke_flag_toggled(2, false);
    assert_eq!(state.borrow().views.shown, vec![1, 4]);
    app.global::<FilterState>().invoke_flag_toggled(1, false);
    app.global::<FilterState>().invoke_flag_toggled(2, false);
    assert_eq!(state.borrow().views.shown, vec![1, 2, 4, 5]);
    // Ctrl+click holds the rejects out, and the chip says so; a
    // plain click lets them back.
    app.global::<FilterState>().invoke_flag_toggled(2, true);
    assert_eq!(state.borrow().views.shown, vec![1, 2, 5]);
    let reject = app.global::<FilterState>().get_flags().row_data(2).unwrap();
    assert!(reject.out && !reject.on);
    assert_eq!(reject.count, 1, "the row still reads the shoot");
    app.global::<FilterState>().invoke_flag_toggled(2, false);
    assert_eq!(state.borrow().views.shown, vec![1, 2, 4, 5]);
    assert!(
        !app.global::<FilterState>()
            .get_flags()
            .row_data(2)
            .unwrap()
            .out
    );

    // "Exactly" reads the same chip the other way.
    app.global::<FilterState>().invoke_exact_toggled();
    assert!(app.global::<FilterState>().get_exact());
    assert_eq!(state.borrow().views.shown, vec![2, 5]);
    app.global::<FilterState>().invoke_exact_toggled();

    // A word: a keyword one frame carries, then part of a name,
    // and both of them narrow what the stars already left.
    app.global::<FilterState>()
        .invoke_text_edited("harbor".into());
    assert_eq!(state.borrow().views.shown, vec![2]);
    app.global::<FilterState>()
        .invoke_text_edited("0004".into());
    assert_eq!(state.borrow().views.shown, vec![4]);

    // Clear puts the folder back, the field with it.
    app.global::<FilterState>().invoke_cleared();
    assert_eq!(state.borrow().views.shown, vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(app.global::<FilterState>().get_text(), "");
    assert!(!app.global::<FilterState>().get_on());
}

/// In French the flag chips say the catalog's words for the flags,
/// which English names and compares, and a press still filters by
/// the flag.
#[test]
fn the_flag_chips_say_their_flags_in_the_window_language() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(0);
    let (state, _worker) = state_for(&app, folder(4));
    {
        let mut st = state.borrow_mut();
        st.sidecars[1].meta.flag = meta::Flag::Pick;
        st.sidecars[3].meta.flag = meta::Flag::Reject;
        st.views.shown = (0..4).collect();
    }
    let _french = crate::testing::in_language("fr");
    app.set_culling(true);
    app.set_panel_tab(crate::panel::cull::CULL_TAB.into());
    rebuild_browser(&mut state.borrow_mut(), &app);
    crate::testing::settle(&app);
    let english = ["Unflagged", "Picked", "Rejected"];
    let said: Vec<String> = english.iter().map(|s| crate::i18n::text(s)).collect();
    assert_ne!(said[0], "Unflagged", "French has a word for Unflagged");
    assert_ne!(said[2], "Rejected", "French has a word for Rejected");
    // The toolbar's Attribute section open.
    app.set_loupe_attribute_open(true);
    crate::testing::settle(&app);
    let chips: std::collections::BTreeSet<String> =
        ElementHandle::find_by_element_id(&app, "FlagTray::flag-item")
            .filter_map(|c| c.accessible_label())
            .map(|s| s.to_string())
            .collect();
    let expected: std::collections::BTreeSet<String> = said.iter().cloned().collect();
    assert_eq!(chips, expected, "the flag chips in French");
    app.global::<FilterState>().invoke_flag_toggled(1, false);
    assert_eq!(state.borrow().views.shown, vec![1]);
    assert!(
        state
            .borrow()
            .views
            .filter
            .flags
            .contains(&meta::Flag::Pick)
    );
}

/// The Library filter's toggles over the grid:
/// all three sections default to closed; each of Text, Attribute and
/// Metadata turns on and off by itself, the others as they were, and
/// all three on lie top to bottom in that order; a section's criteria
/// stay while it is off and its toggle says so; Clear takes them off.
#[test]
fn the_filters_toggles_turn_their_sections_on_and_off_alone() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(3));
    app.invoke_select(0);
    app.set_grid_open(true);
    crate::panel::cull::show_filter(&state.borrow(), &app);
    // The window's own start, which the test window shuts.
    app.set_filter_metadata_open(true);
    crate::testing::settle(&app);
    let tab = |name: &str| {
        ElementHandle::find_by_element_id(&app, &format!("LibraryBar::{name}-tab"))
            .find(|e| e.size().height > 0.0)
            .unwrap_or_else(|| panic!("the {name} toggle"))
    };
    let open = || {
        (
            app.get_filter_text_open(),
            app.get_filter_attribute_open(),
            app.get_filter_metadata_open(),
        )
    };
    assert_eq!(open(), (false, false, true));
    assert!(
        crate::testing::all_by_id(&app, "FilterBar::none-tab").is_empty(),
        "no None"
    );
    tab("attribute").invoke_accessible_default_action();
    tab("text").invoke_accessible_default_action();
    crate::testing::settle(&app);
    assert_eq!(open(), (true, true, true), "each on beside the others");
    // Top to bottom: the field, the Attribute row, the columns.
    let y = |id: &str| {
        ElementHandle::find_by_element_id(&app, id)
            .find(|e| e.size().height > 0.0)
            .unwrap_or_else(|| panic!("{id}"))
            .absolute_position()
            .y
    };
    let (field, row, column) = (
        y("FilterBar::field"),
        y("Attributes::flag-chip"),
        y("FilterColumn::root"),
    );
    assert!(field < row && row < column, "{field} {row} {column}");
    let pick = meta::Flag::ALL
        .iter()
        .position(|f| *f == meta::Flag::Pick)
        .unwrap() as i32;
    app.global::<FilterState>().invoke_flag_toggled(pick, false);
    tab("attribute").invoke_accessible_default_action();
    crate::testing::settle(&app);
    assert_eq!(open(), (true, false, true), "Attribute alone off");
    assert_eq!(
        tab("attribute").accessible_description().as_deref(),
        Some("in use")
    );
    assert!(!state.borrow().views.filter.is_empty(), "still in force");
    app.global::<FilterState>().invoke_cleared();
    crate::testing::settle(&app);
    assert!(state.borrow().views.filter.is_empty());
    assert!(!app.global::<FilterState>().get_attribute_in_force());
}

/// The filter's sections opened over the grid stay shut over the
/// Loupe and are there again back in the grid; those opened over the
/// Loupe are its own and the grid's are left as they were. The filter
/// in force is one for both, and its toggle says so with its section
/// shut. The lightbox's sheet goes with the grid, its loupe with the
/// Loupe.
#[test]
fn the_grids_filter_sections_are_not_the_loupes() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(3));
    state.borrow_mut().sidecars[0].meta.flag = meta::Flag::Pick;
    app.invoke_select(0);
    press(&app, "g");
    assert!(app.get_grid_open());
    crate::testing::settle(&app);
    let tab = |name: &str| {
        ElementHandle::find_by_element_id(&app, &format!("LibraryBar::{name}-tab"))
            .find(|e| e.size().height > 0.0)
            .unwrap_or_else(|| panic!("the {name} toggle"))
    };
    let shut = app.get_library_bar_h();
    tab("attribute").invoke_accessible_default_action();
    crate::testing::settle(&app);
    let grid = app.get_library_bar_h();
    assert!(grid > shut, "Attribute open over the grid");
    let pick = meta::Flag::ALL
        .iter()
        .position(|f| *f == meta::Flag::Pick)
        .unwrap() as i32;
    app.global::<FilterState>().invoke_flag_toggled(pick, false);
    // Return opens the Loupe on the frame chosen.
    press(&app, Key::Return);
    crate::testing::settle(&app);
    assert!(!app.get_grid_open());
    assert_eq!(app.get_library_bar_h(), shut, "shut over the Loupe");
    assert!(!app.get_filter_metadata_shown());
    assert_eq!(
        tab("attribute").accessible_description().as_deref(),
        Some("in use"),
        "the filter in force said with its section shut"
    );
    assert!(!state.borrow().views.filter.is_empty(), "the same filter");
    // Text opened over the Loupe is the Loupe's alone.
    tab("text").invoke_accessible_default_action();
    crate::testing::settle(&app);
    assert!(app.get_library_bar_h() > shut);
    assert!(app.get_loupe_text_open() && !app.get_filter_text_open());
    press(&app, "g");
    crate::testing::settle(&app);
    assert!(app.get_grid_open());
    assert_eq!(app.get_library_bar_h(), grid, "the grid's, as it was");
    assert!(!app.get_loupe_attribute_open());
    // The lightbox's sheet is the grid's; its loupe is the Loupe's.
    press(&app, "l");
    crate::testing::settle(&app);
    assert!(app.get_lightbox() && app.get_grid_open());
    assert_eq!(app.get_library_bar_h(), grid, "the lightbox's sheet");
    press(&app, Key::Return);
    crate::testing::settle(&app);
    assert!(app.get_lightbox_loupe() && !app.get_grid_open());
    let text_only = app.get_library_bar_h();
    assert!(text_only > shut && text_only != grid, "the Loupe's Text");
    tab("text").invoke_accessible_default_action();
    crate::testing::settle(&app);
    assert_eq!(app.get_library_bar_h(), shut, "Text shut in the loupe");
    press(&app, Key::Return);
    crate::testing::settle(&app);
    assert!(app.get_lightbox() && app.get_grid_open());
    assert_eq!(app.get_library_bar_h(), grid, "back on the sheet");
    assert!(app.get_filter_attribute_open() && !app.get_loupe_text_open());
}

/// The Metadata columns are counted once a time they come on screen:
/// once for their toggle; once as the Loupe, whose set alone has them
/// open, comes from the grid; and never in Develop, where the bar is
/// away, rating or not, until Library's bar is back.
#[test]
fn the_metadata_columns_are_counted_once_and_only_on_screen() {
    use crate::panel::filter_columns::COLUMN_PASSES;
    use i_slint_backend_testing::ElementHandle;
    let passes = || COLUMN_PASSES.with(|n| n.replace(0));
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = state_for(&app, folder(3));
    app.invoke_select(0);
    press(&app, "g");
    crate::testing::settle(&app);
    passes();
    ElementHandle::find_by_element_id(&app, "LibraryBar::metadata-tab")
        .find(|e| e.size().height > 0.0)
        .expect("the Metadata toggle")
        .invoke_accessible_default_action();
    crate::testing::settle(&app);
    assert!(app.get_filter_metadata_shown());
    assert_eq!(passes(), 1, "a toggle counts once");
    // Shut in the grid, open in the Loupe's set alone.
    app.set_filter_metadata_open(false);
    app.set_loupe_metadata_open(true);
    crate::testing::settle(&app);
    passes();
    press(&app, Key::Return);
    crate::testing::settle(&app);
    assert!(!app.get_grid_open() && app.get_filter_metadata_shown());
    assert_eq!(passes(), 1, "counted as the Loupe came");
    assert!(app.global::<FilterState>().get_columns().row_count() > 0);
    // Develop: the bar is away, and so are the counts.
    app.set_culling(false);
    crate::testing::settle(&app);
    assert_eq!(app.get_workspace(), "develop");
    assert!(!app.get_filter_metadata_shown());
    app.invoke_meta_key("3".into());
    app.invoke_meta_key("p".into());
    crate::testing::settle(&app);
    assert_eq!(passes(), 0, "nothing counted in Develop");
    app.set_culling(true);
    crate::testing::settle(&app);
    assert!(app.get_filter_metadata_shown());
    assert_eq!(passes(), 1, "counted with the bar back");
}

/// A star that takes the frame on screen out of the filtered list
/// does what a reject under "No rejects" has always done: the
/// selection goes to the nearest frame still shown and that one
/// opens. It never goes nowhere, and it never stays on a row that
/// is no longer there.
#[test]
fn a_rating_that_hides_the_shown_frame_hands_the_selection_on() {
    let app = window(0);
    let (state, _worker) = state_for(&app, folder(5));
    {
        let mut st = state.borrow_mut();
        for (i, stars) in [4u8, 4, 4, 0, 4].into_iter().enumerate() {
            st.sidecars[i].meta.set_rating(stars);
        }
        st.views.shown = (0..5).collect();
        st.current = Some(2);
        app.set_selected(2);
    }
    app.global::<FilterState>().invoke_star_picked(4);
    assert_eq!(state.borrow().views.shown, vec![0, 1, 2, 4]);
    assert_eq!(app.get_selected(), 2, "the frame kept its own row");

    // One star on it: it leaves the list, and file 4 — the next
    // one still shown, at row 2 now — is what opens.
    app.invoke_meta_key("1".into());
    assert_eq!(state.borrow().views.shown, vec![0, 1, 4]);
    assert_eq!(state.borrow().current, Some(4));
    assert_eq!(app.get_selected(), 2);
    assert_eq!(app.get_thumbs().row_data(2).unwrap().name, "IMG_0004.CR3");
    assert_eq!(app.get_file_name(), "IMG_0004.CR3");

    // And a star that does not hide anything leaves the selection
    // where it is, and still moves the counts.
    app.invoke_meta_key("5".into());
    assert_eq!(state.borrow().current, Some(4));
    assert_eq!(state.borrow().views.shown, vec![0, 1, 4]);
    assert_eq!(
        app.global::<FilterState>()
            .get_stars()
            .row_data(5)
            .unwrap()
            .count,
        1
    );

    // The last frame the filter shows, rated out of it: there is
    // nothing after it, so the one before takes the selection.
    app.invoke_select(2);
    app.invoke_meta_key("0".into());
    assert_eq!(state.borrow().views.shown, vec![0, 1]);
    assert_eq!(state.borrow().current, Some(1));
    assert_eq!(app.get_selected(), 1);
}

/// A key that takes the frame out of the filtered list says so in a
/// warning toast, with the filter in its words and the way back,
/// and the selection goes on to the next frame shown. Without the
/// word a frame rated 0 under a one-star filter was simply gone.
/// The same key with no filter on says nothing of the kind.
#[test]
fn a_rating_under_a_hiding_filter_says_where_the_frame_went() {
    let app = window(0);
    let (state, _worker) = state_for(&app, folder(3));
    {
        let mut st = state.borrow_mut();
        for s in st.sidecars.iter_mut().take(3) {
            s.meta.set_rating(2);
        }
        st.views.shown = (0..3).collect();
        st.current = Some(1);
        app.set_selected(1);
    }
    app.global::<FilterState>().invoke_star_picked(1);
    assert_eq!(state.borrow().views.shown, vec![0, 1, 2]);

    app.invoke_meta_key("0".into());
    assert_eq!(state.borrow().views.shown, vec![0, 2]);
    assert_eq!(state.borrow().current, Some(2), "on to the next frame");
    assert_eq!(app.get_selected(), 1);
    assert_eq!(
        crate::testing::toast(&app),
        "IMG_0001.CR3 rated 0 and hidden by the filter (1 star or more); \
         Clear the filter to see it"
    );
    assert_eq!(
        crate::testing::toast_kind(&app),
        Some(crate::ToastKind::Warning)
    );
    assert!(!app.get_status().as_str().contains("filter"), "said once");

    // A flag key that hides the frame says it the same way.
    app.invoke_meta_key("p".into());
    app.global::<FilterState>().invoke_flag_toggled(1, false);
    assert_eq!(state.borrow().views.shown, vec![2]);
    app.invoke_meta_key("u".into());
    assert!(state.borrow().views.shown.is_empty());
    let said = crate::testing::toast(&app);
    assert!(
        said.starts_with("IMG_0002.CR3 unflagged and hidden by the filter"),
        "{said}"
    );

    // No filter: the same rating key hides nothing and says
    // nothing of the filter.
    app.global::<FilterState>().invoke_cleared();
    app.invoke_select(0);
    app.invoke_meta_key("0".into());
    assert_eq!(state.borrow().sidecars[0].meta.rating, 0);
    assert_eq!(state.borrow().current, Some(0));
    let said = crate::testing::toast(&app);
    assert!(!said.contains("filter"), "{said}");
    assert_eq!(
        crate::testing::toast_kind(&app),
        Some(crate::ToastKind::Info)
    );
}

/// A rating, flag, or label key's word is a toast in every view, and
/// the next key of the same kind takes the last one's down. Its undo
/// takes the mark's own toast down too. A key that hides the frame
/// under the filter puts up only the warning.
#[test]
fn a_keys_word_is_a_toast_in_every_view() {
    let app = window(0);
    let (state, _worker) = state_for(&app, folder(2));
    app.invoke_select(0);
    let toasts = |state: &Rc<Shared>| state.borrow().window.toasts.texts();

    app.invoke_meta_key("1".into());
    app.invoke_meta_key("2".into());
    app.invoke_meta_key("p".into());
    assert_eq!(toasts(&state), ["2 stars", "Pick"]);
    assert_eq!(
        crate::testing::toast_kind(&app),
        Some(crate::ToastKind::Info)
    );
    app.invoke_undo();
    assert_eq!(toasts(&state), ["2 stars", "Undo: Unflagged"]);

    enter_cull(&mut state.borrow_mut(), &app, 1);
    app.invoke_meta_key("3".into());
    assert_eq!(toasts(&state), ["Undo: Unflagged", "3 stars"]);

    app.global::<FilterState>().invoke_star_picked(1);
    app.invoke_meta_key("0".into());
    assert_eq!(
        crate::testing::toast_kind(&app),
        Some(crate::ToastKind::Warning)
    );
    assert!(
        !toasts(&state).iter().any(|t| t == "No stars"),
        "only the warning"
    );
}

/// Ctrl+Z in culling steps back the ratings, flags and labels the
/// session gave, newest first, going to each frame it changes;
/// Ctrl+Shift+Z makes them again. No develop moves, and culling
/// stays up.
#[test]
fn undo_in_culling_takes_back_the_tags_and_nothing_else() {
    use greycard_edit::meta::Flag;
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        // A develop step on the frame, for undo to leave alone.
        let mut e = st.sidecars[0].current().clone();
        e.light.exposure = 1.0;
        st.sidecars[0].record(e);
        enter_cull(&mut st, &app, 1);
    }
    let develop = |st: &State| (st.sidecars[0].states(), st.sidecars[0].position());
    let before = develop(&state.borrow());
    let tags = |st: &State, i: usize| (st.sidecars[i].meta.rating, st.sidecars[i].meta.flag);

    app.invoke_meta_key("3".into());
    app.invoke_select(1);
    app.invoke_meta_key("p".into());
    assert_eq!(tags(&state.borrow(), 0), (3, Flag::None));
    assert_eq!(tags(&state.borrow(), 1), (0, Flag::Pick));

    // The pick first, on the frame on screen.
    app.invoke_undo();
    assert_eq!(tags(&state.borrow(), 1), (0, Flag::None));
    assert_eq!(state.borrow().current, Some(1));
    // Then the stars, and over to the frame that had them.
    app.invoke_undo();
    assert_eq!(tags(&state.borrow(), 0), (0, Flag::None));
    assert_eq!(state.borrow().current, Some(0));
    assert_eq!(
        app.get_thumbs().row_data(0).unwrap().rating,
        0,
        "the badge too"
    );
    // Nothing left: nothing moves.
    app.invoke_undo();
    assert_eq!(state.borrow().current, Some(0));

    app.invoke_redo();
    assert_eq!(tags(&state.borrow(), 0), (3, Flag::None));
    assert!(state.borrow().culling.cull.is_some(), "still culling");
    assert_eq!(
        develop(&state.borrow()),
        before,
        "the develop was not touched"
    );

    // A new rating drops what was left to redo.
    app.invoke_meta_key("5".into());
    app.invoke_redo();
    assert_eq!(tags(&state.borrow(), 1), (0, Flag::None));
}

/// The CULLING section's switch: off, a key leaves the selection
/// where it is; on, a rating, a flag or a label moves it on to
/// the next frame by the arrow's path and stops at the end, and
/// each key's tags land on the frame it was pressed over. Undo
/// still puts that frame back and goes to it, and the word over
/// the picture and the loupe's badge say what the frame carries.
#[test]
fn move_on_advances_after_a_key_stops_at_the_end_and_undo_goes_back() {
    use greycard_edit::meta::{Flag, Label};
    let app = window(4);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(0);
    enter_cull(&mut state.borrow_mut(), &app, 1);
    assert!(!app.get_cull_move_on(), "off by default");
    assert!(!state.borrow().culling.cull_move_on);

    // Off: the key and the arrow are two presses.
    app.invoke_meta_key("2".into());
    assert_eq!(state.borrow().current, Some(0));
    assert_eq!(crate::testing::toast(&app), "2 stars");
    assert_eq!(app.get_frame_rating(), 2, "the loupe's badge");

    app.set_cull_move_on(true);
    app.invoke_cull_move_on_changed();
    assert!(state.borrow().culling.cull_move_on);

    app.invoke_meta_key("3".into());
    assert_eq!(state.borrow().current, Some(1));
    assert_eq!(app.get_selected(), 1);
    assert_eq!(app.get_frame_rating(), 0, "the next frame's badge");
    assert_eq!(crate::testing::toast(&app), "3 stars");
    app.invoke_meta_key("p".into());
    assert_eq!(state.borrow().current, Some(2));
    app.invoke_meta_key("6".into());
    assert_eq!(state.borrow().current, Some(3));
    assert_eq!(crate::testing::toast(&app), "Red");
    // At the end: nothing past it, and the key still lands.
    app.invoke_meta_key("x".into());
    assert_eq!(state.borrow().current, Some(3));
    assert_eq!(app.get_selected(), 3);
    assert_eq!(crate::testing::toast(&app), "Rejected");

    // Each on the frame it was pressed over, and on no other.
    let tags = |st: &State, i: usize| {
        let m = &st.sidecars[i].meta;
        (m.rating, m.flag, m.label)
    };
    {
        let st = state.borrow();
        assert_eq!(tags(&st, 0), (3, Flag::None, Label::None));
        assert_eq!(tags(&st, 1), (0, Flag::Pick, Label::None));
        assert_eq!(tags(&st, 2), (0, Flag::None, Label::Red));
        assert_eq!(tags(&st, 3), (0, Flag::Reject, Label::None));
    }
    assert_eq!(app.get_frame_flag(), Flag::Reject.code());

    // Undo: the reject off frame 3, which is on screen; then the
    // label off frame 2, and over to it.
    app.invoke_undo();
    assert_eq!(tags(&state.borrow(), 3), (0, Flag::None, Label::None));
    assert_eq!(state.borrow().current, Some(3));
    assert_eq!(app.get_frame_flag(), 0);
    assert_eq!(
        crate::testing::toast(&app),
        "Undo: Unflagged",
        "the step's word"
    );
    app.invoke_undo();
    assert_eq!(tags(&state.borrow(), 2), (0, Flag::None, Label::None));
    assert_eq!(state.borrow().current, Some(2));
    assert_eq!(app.get_frame_label(), 0);
    assert_eq!(crate::testing::toast(&app), "Undo: No label");
    // Redo makes it again and stays: a redo is not a key.
    app.invoke_redo();
    assert_eq!(tags(&state.borrow(), 2), (0, Flag::None, Label::Red));
    assert_eq!(state.borrow().current, Some(2));
    assert_eq!(app.get_frame_label(), Label::Red.code());
    assert_eq!(crate::testing::toast(&app), "Redo: Red");
    // A key after the undo rates this frame and moves on again;
    // the label key on the red frame clears it, and says so.
    app.invoke_meta_key("4".into());
    assert_eq!(tags(&state.borrow(), 2), (4, Flag::None, Label::Red));
    assert_eq!(state.borrow().current, Some(3));
    app.invoke_select(2);
    app.invoke_meta_key("6".into());
    assert_eq!(tags(&state.borrow(), 2), (4, Flag::None, Label::None));
    assert_eq!(crate::testing::toast(&app), "No label");
}

/// A frame the loupe is on before the index has its row says when it was
/// taken once the pass reaches it, as it says its camera, with no step to
/// another frame and back.
#[test]
fn the_time_fills_when_the_pass_reaches_the_frame_under_the_loupe() {
    use greycard_library::fixture::{R6, write_frame};
    let dir = crate::testing::scratch_dir("cull-late-time");
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let file = dir.join("a.tif");
    write_frame(&file, &R6, 1);
    let db = dir.join("index").join("library.sqlite");
    drop(greycard_library::Library::open(&db).unwrap());
    let app = window(1);
    let (state, _worker) = state_for(&app, vec![file]);
    state.borrow_mut().views.index_reader =
        Some(greycard_library::Library::open_read_only(&db).unwrap());
    app.invoke_select(0);
    enter_cull(&mut state.borrow_mut(), &app, 1);
    cull_select(&mut state.borrow_mut(), &app, 0);
    assert_eq!(app.get_shot_camera(), "", "not indexed yet");
    assert_eq!(app.get_shot_time(), "");

    let mut writer = greycard_library::Library::open(&db).unwrap();
    writer.index_folder(&dir, &mut |_| {}).unwrap();
    drop(writer);
    crate::library::reread(&state, &app, false);
    assert!(app.get_shot_camera().contains("EOS R6"), "the pass's");
    assert_eq!(app.get_shot_time(), "2026-09-21 20:05:00");
    assert_eq!(app.get_shot_when(), "Sep 21, 20:05");
    // The window's callbacks hold the state, so the reader must
    // be closed here or Windows keeps the folder locked.
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The camera and the exposure under the file's name follow the
/// focus in culling, one compared frame to the next, from the
/// index; a frame the index lacks reads empty.
#[test]
fn the_shot_lines_follow_the_focus_in_culling() {
    use greycard_library::fixture::{A7, R5, R6, write_frame};
    let dir = crate::testing::scratch_dir("cull-shot");
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let files: Vec<PathBuf> = ["a.tif", "b.tif", "c.tif", "d.tif"]
        .iter()
        .map(|n| dir.join(n))
        .collect();
    write_frame(&files[0], &R5, 1);
    write_frame(&files[1], &A7, 2);
    write_frame(&files[2], &R6, 3);
    let db = dir.join("index").join("library.sqlite");
    let mut writer = greycard_library::Library::open(&db).unwrap();
    writer.index_folder(&dir, &mut |_| {}).unwrap();
    drop(writer);
    // Written after the pass: no row for it yet.
    write_frame(&files[3], &R6, 4);
    let app = window(files.len());
    let (state, _worker) = state_for(&app, files);
    state.borrow_mut().views.index_reader =
        Some(greycard_library::Library::open_read_only(&db).unwrap());
    app.invoke_select(0);
    crate::library::refresh_ids(&mut state.borrow_mut());
    enter_cull(&mut state.borrow_mut(), &app, 2);
    assert_eq!(
        app.get_shot_camera(),
        "Canon EOS R5 \u{b7} RF 35mm F1.4L VCM"
    );
    assert_eq!(
        app.get_shot_exposure(),
        "35 mm \u{b7} f/2 \u{b7} 1/2500 s \u{b7} ISO 100"
    );
    let (a, b) = (app.get_shot_camera(), app.get_shot_exposure());
    cull_select(&mut state.borrow_mut(), &app, 1);
    assert_ne!(app.get_shot_camera(), a, "the camera followed the focus");
    assert_ne!(app.get_shot_exposure(), b, "and the exposure");
    assert!(app.get_shot_camera().contains("ILCE-7M4"));
    assert!(app.get_shot_exposure().contains("ISO 3200"));
    cull_select(&mut state.borrow_mut(), &app, 2);
    assert!(app.get_shot_exposure().contains("ISO 6400"));
    cull_select(&mut state.borrow_mut(), &app, 3);
    assert_eq!(app.get_shot_camera(), "", "not indexed yet");
    assert_eq!(app.get_shot_exposure(), "");
    // The pass reaches it while the loupe is on it: the lines fill.
    let mut writer = greycard_library::Library::open(&db).unwrap();
    writer.index_folder(&dir, &mut |_| {}).unwrap();
    drop(writer);
    crate::library::refresh_ids(&mut state.borrow_mut());
    show_shot(&state.borrow(), &app);
    assert!(app.get_shot_exposure().contains("ISO 6400"));
    // The window's callbacks hold the state, so the reader must
    // be closed here or Windows keeps the folder locked.
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// How the camera was set, in words: only what the file says, a
/// compensation only where one was set, a white balance by its light
/// where one was named, and a flash only fired.
#[test]
fn how_the_camera_was_set_is_said_in_words() {
    use greycard_core::raw::Taking;
    let xt5 = Taking {
        bias: Some(-4.0 / 3.0),
        program: Some(3),
        metering: Some(5),
        flash: Some(0),
        white_balance: Some(1),
        light_source: Some(1),
    };
    assert_eq!(
        taking_words(&xt5),
        "Aperture priority \u{b7} Pattern metering \u{b7} -1.3 EV \u{b7} Daylight white balance"
    );
    let flash = Taking {
        bias: Some(0.0),
        program: Some(1),
        flash: Some(9),
        white_balance: Some(1),
        light_source: Some(0),
        ..Default::default()
    };
    assert_eq!(
        taking_words(&flash),
        "Manual exposure \u{b7} Manual white balance \u{b7} Flash fired"
    );
    let auto = Taking {
        program: Some(77),
        white_balance: Some(0),
        light_source: Some(1),
        ..Default::default()
    };
    assert_eq!(taking_words(&auto), "Auto white balance");
    let scene = Taking {
        program: Some(8),
        metering: Some(2),
        ..Default::default()
    };
    assert_eq!(
        taking_words(&scene),
        "Landscape mode \u{b7} Center-weighted metering"
    );
    assert_eq!(taking_words(&Taking::default()), "");
}

/// The camera's style under the camera is the index's, without the
/// maker, and the settings on top of it: in Develop, and following the focus in culling. A frame the
/// index has no style for shows none, not the last one's, and a style
/// the pass reads later fills in.
#[test]
fn the_camera_style_follows_the_frame() {
    use greycard_library::fixture::{A7, R5, write_frame};
    let dir = crate::testing::scratch_dir("cull-style");
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let files: Vec<PathBuf> = ["a.tif", "b.tif"].iter().map(|n| dir.join(n)).collect();
    write_frame(&files[0], &R5, 1);
    write_frame(&files[1], &A7, 2);
    let db = dir.join("index").join("library.sqlite");
    let mut writer = greycard_library::Library::open(&db).unwrap();
    writer.index_folder(&dir, &mut |_| {}).unwrap();
    drop(writer);
    let style = |name: &str, maker: &str, style: &str, settings: &str| {
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute(
                "UPDATE files SET maker = ?2, style = ?3, style_settings = NULLIF(?4, ''),
                     program = 3, metering = 3 WHERE name = ?1",
                [name, maker, style, settings],
            )
            .unwrap();
    };
    style(
        "a.tif",
        "Fujifilm",
        "Fujifilm Classic Chrome",
        "DR400, Color +2",
    );
    let app = window(files.len());
    let (state, _worker) = state_for(&app, files);
    state.borrow_mut().views.index_reader =
        Some(greycard_library::Library::open_read_only(&db).unwrap());
    app.invoke_select(0);
    crate::library::refresh_ids(&mut state.borrow_mut());
    assert!(state.borrow().culling.cull.is_none());
    show_style(&state.borrow(), &app);
    assert_eq!(app.get_shot_style(), "Classic Chrome", "in Develop");
    assert_eq!(app.get_shot_settings(), "DR400, Color\u{a0}+2");
    assert_eq!(
        app.get_shot_taking(),
        "Aperture priority \u{b7} Spot metering"
    );

    enter_cull(&mut state.borrow_mut(), &app, 1);
    assert_eq!(app.get_shot_style(), "Classic Chrome", "in culling");
    assert_eq!(app.get_shot_settings(), "DR400, Color\u{a0}+2");
    assert_eq!(
        app.get_shot_taking(),
        "Aperture priority \u{b7} Spot metering"
    );
    cull_select(&mut state.borrow_mut(), &app, 1);
    assert_eq!(app.get_shot_style(), "", "none read for this one");
    assert_eq!(app.get_shot_settings(), "");
    assert_eq!(app.get_shot_taking(), "");
    style("b.tif", "Sony", "Sony Standard", "");
    show_style(&state.borrow(), &app);
    assert_eq!(app.get_shot_style(), "Standard");
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// With a version in the list, a cell is not its file's place: the
/// shot lines are read at the cell's own file.
#[test]
fn the_shot_lines_read_the_cells_own_file_with_a_version_before_it() {
    use crate::versions::Cell;
    use greycard_library::fixture::{A7, R5, R6, write_frame};
    let dir = crate::testing::scratch_dir("cull-shot-cell");
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let files: Vec<PathBuf> = ["a.tif", "b.tif", "c.tif"]
        .iter()
        .map(|n| dir.join(n))
        .collect();
    write_frame(&files[0], &R5, 1);
    write_frame(&files[1], &A7, 2);
    write_frame(&files[2], &R6, 3);
    let db = dir.join("index").join("library.sqlite");
    let mut writer = greycard_library::Library::open(&db).unwrap();
    writer.index_folder(&dir, &mut |_| {}).unwrap();
    drop(writer);
    let app = window(files.len());
    let (state, _worker) = state_for(&app, files);
    state.borrow_mut().views.index_reader =
        Some(greycard_library::Library::open_read_only(&db).unwrap());
    app.invoke_select(0);
    crate::library::refresh_ids(&mut state.borrow_mut());
    enter_cull(&mut state.borrow_mut(), &app, 1);
    {
        let mut st = state.borrow_mut();
        // File 0 has a version, so cell 2 is file 1's own.
        let cell = |file, version: Option<&str>| Cell {
            file,
            version: version.map(Arc::from),
        };
        st.cells = vec![
            cell(0, None),
            cell(0, Some("v")),
            cell(1, None),
            cell(2, None),
        ];
        st.current = Some(2);
    }
    show_shot(&state.borrow(), &app);
    assert!(app.get_shot_camera().contains("ILCE-7M4"));
    assert!(app.get_shot_exposure().contains("ISO 3200"));
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A culling key held down is one press. The window's repeats of
/// it are dropped before they reach the browser, so with move-on
/// on a held 3 rates one frame and steps once, not a run of them.
#[test]
fn a_held_culling_key_is_one_press_and_one_step() {
    let app = window(6);
    let (state, _worker) = state_for(&app, folder(6));
    app.invoke_select(0);
    enter_cull(&mut state.borrow_mut(), &app, 1);
    app.set_cull_move_on(true);
    app.invoke_cull_move_on_changed();
    let text: slint::SharedString = "3".into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    for _ in 0..3 {
        app.window()
            .dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
    }
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    let st = state.borrow();
    assert_eq!(st.current, Some(1), "one step");
    let ratings: Vec<u8> = st.sidecars.iter().map(|s| s.meta.rating).collect();
    assert_eq!(ratings, vec![3, 0, 0, 0, 0, 0], "one frame rated");
    assert_eq!(crate::testing::toast(&app), "3 stars");
}

/// Move-on stays out of two cases: a set of several frames, whose
/// arrow would collapse it, and a frame the key took out of the
/// filtered list, whose nearest is already the next.
#[test]
fn move_on_leaves_a_set_alone_and_does_not_skip_past_the_filters_nearest() {
    let app = window(5);
    let (state, _worker) = state_for(&app, folder(5));
    app.invoke_select(1);
    enter_cull(&mut state.borrow_mut(), &app, 1);
    app.set_cull_move_on(true);
    app.invoke_cull_move_on_changed();

    // Frames 1 and 2 as a set: rated together, and left there.
    app.invoke_frame_clicked(2, false, true);
    assert_eq!(
        crate::panel::browser::chosen_frames(&state.borrow()),
        vec![1, 2]
    );
    app.invoke_meta_key("4".into());
    assert_eq!(state.borrow().current, Some(1));
    assert_eq!(state.borrow().sidecars[1].meta.rating, 4);
    assert_eq!(state.borrow().sidecars[2].meta.rating, 4);
    assert_eq!(state.borrow().sidecars[3].meta.rating, 0);

    // Under "No rejects", a reject leaves the list: the nearest
    // frame shown takes the selection, once, not the one after.
    {
        let mut st = state.borrow_mut();
        st.views.filter = filter::Filter::from_name("No rejects").expect("it parses");
        rebuild_browser(&mut st, &app);
    }
    app.invoke_select(0);
    assert_eq!(state.borrow().current, Some(0));
    app.invoke_meta_key("x".into());
    assert_eq!(state.borrow().views.shown, vec![1, 2, 3, 4]);
    assert_eq!(state.borrow().current, Some(1));
    assert_eq!(app.get_selected(), 0);
}

/// Ctrl+F and / both ask for the filter's text field, and neither
/// is eaten by anything else in the window. The culling keys keep
/// their own keys, and a sheet over the window keeps all of them.
#[test]
fn ctrl_f_and_slash_ask_for_the_filter_and_nothing_else_does() {
    let app = window(11);
    let asked = Rc::new(RefCell::new(0));
    let counted = asked.clone();
    app.on_filter_asked(move || *counted.borrow_mut() += 1);
    let rated = Rc::new(RefCell::new(Vec::new()));
    let seen = rated.clone();
    app.on_meta_key(move |key| {
        let known = meta::Change::from_key(&key).is_some();
        if known {
            seen.borrow_mut().push(key.to_string());
        }
        known
    });
    press(&app, "/");
    assert_eq!(*asked.borrow(), 1);
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    press(&app, "f");
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    assert_eq!(*asked.borrow(), 2);
    // A rating key is still a rating key, and it did not ask.
    press(&app, "3");
    assert_eq!(*rated.borrow(), ["3"]);
    assert_eq!(*asked.borrow(), 2);
    // Nor does a sheet over the window let it through.
    app.set_export_open(true);
    press(&app, "/");
    assert_eq!(*asked.borrow(), 2);
}

/// Where the key puts the cursor, through the handler itself and
/// not a stand-in for it: the grid, from Develop and from the Loupe
/// alike. The press is answered when the bar is
/// already up and when the same press is what built it, so the
/// proof either way is a character typed afterwards landing in
/// the field rather than rating the frame.
#[test]
fn the_filter_key_opens_the_grid_from_develop() {
    // A develop tab, no grid: Library's toolbar is away, so the key
    // opens the grid under it.
    let app = window(0);
    let (state, _worker) = state_for(&app, folder(4));
    state.borrow_mut().current = Some(0);
    rebuild_browser(&mut state.borrow_mut(), &app);
    assert!(!app.get_grid_open());
    press(&app, "/");
    assert!(app.get_grid_open(), "the key opened the grid");
    // The header is built with the grid and takes the ask on the
    // next turn of the loop, where the timer puts it.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
    assert!(
        !app.global::<FilterState>().get_focus(),
        "the bar answered and put it back"
    );
    press(&app, "5");
    assert_eq!(
        app.global::<FilterState>().get_text(),
        "5",
        "the character went to the field"
    );
    assert_eq!(
        state.borrow().sidecars[0].meta.rating,
        0,
        "and rated nothing"
    );
}

#[test]
fn the_filter_key_opens_the_grid_from_the_loupe() {
    let app = window(0);
    let (state, _worker) = state_for(&app, folder(4));
    state.borrow_mut().current = Some(0);
    rebuild_browser(&mut state.borrow_mut(), &app);
    // The Loupe: the key goes to the grid, as from Develop.
    app.set_culling(true);
    app.set_panel_tab(CULL_TAB.into());
    press(&app, "/");
    assert!(app.get_grid_open(), "the key opened the grid");
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
    assert!(
        !app.global::<FilterState>().get_focus(),
        "the bar answered and put it back"
    );
    press(&app, "5");
    assert_eq!(
        app.global::<FilterState>().get_text(),
        "5",
        "the character went to the field"
    );
    assert_eq!(
        state.borrow().sidecars[0].meta.rating,
        0,
        "and rated nothing"
    );
}

/// A shoot with a rejects folder in it: c.tif in the shoot, a.tif
/// and b.tif in its rejects folder flagged reject, a's sidecar
/// beside it with an XMP, b's under the hidden folder. The scratch
/// folder, the shoot, and the three frames in that order.
fn shoot_with_rejects(what: &str) -> (crate::testing::Scratch, PathBuf, Vec<PathBuf>) {
    use greycard_library::fixture::{A7, R5, R6, write_frame};
    let dir = crate::testing::Scratch::new(&format!("ui-back-{what}"));
    let shoot = dir.join("shoot");
    let rejects = cull::rejects_dir(&shoot);
    std::fs::create_dir_all(&rejects).unwrap();
    let shoot = dunce::canonicalize(&shoot).unwrap();
    let rejects = cull::rejects_dir(&shoot);
    let files = vec![
        shoot.join("c.tif"),
        rejects.join("a.tif"),
        rejects.join("b.tif"),
    ];
    for (i, (f, camera)) in files.iter().zip([&R6, &R5, &A7]).enumerate() {
        write_frame(f, camera, i as u16 + 1);
    }
    let mut s = Sidecar::default();
    s.meta.flag = meta::Flag::Reject;
    s.save_unchecked(&files[1], greycard_edit::Placement::Beside)
        .unwrap();
    greycard_edit_io::xmp::save(&files[1], &s.meta, None).unwrap();
    s.save_unchecked(&files[2], greycard_edit::Placement::Folder)
        .unwrap();
    (dir, shoot, files)
}

/// `files` open with their sidecars read and writes on, the first
/// frame on screen.
fn opened_with_sidecars(app: &App, files: &[PathBuf]) -> (Rc<Shared>, Rc<Worker>) {
    let (state, worker) = state_for(app, files.to_vec());
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        for (i, f) in files.iter().enumerate() {
            if let Some(s) = Sidecar::load_as_file(f).unwrap() {
                st.sidecars[i] = s;
            }
        }
        st.current = Some(0);
        rebuild_browser(&mut st, app);
    }
    (state, worker)
}

/// Move back is offered for a frame in a rejects folder and not for
/// one in the shoot, on the menu and in CULLING alike; asked, it
/// takes the frame home with its sidecar and XMP and the flag off,
/// and a frame whose name is taken above stays whole, said.
#[test]
fn move_back_takes_the_frame_home_unflagged_and_leaves_a_taken_name_whole() {
    let (dir, shoot, files) = shoot_with_rejects("menu");
    let rejects = cull::rejects_dir(&shoot);
    let app = window(files.len());
    let (state, worker) = opened_with_sidecars(&app, &files);
    // c, in the shoot: nothing to move back.
    app.invoke_frame_menu_asked(0);
    assert_eq!(app.get_back_count(), 0);
    assert_eq!(app.get_back_to(), "");
    // a, in the rejects folder: back to the shoot.
    app.invoke_select(1);
    assert_eq!(app.get_back_count(), 1);
    assert_eq!(app.get_back_to(), "shoot");
    app.invoke_frame_menu_asked(1);
    assert_eq!(app.get_back_count(), 1);
    // The set of all three: the two in the rejects folder.
    {
        let mut st = state.borrow_mut();
        st.views.picked = vec![0, 1, 2];
        crate::panel::browser::show_set(&mut st, &app);
    }
    assert_eq!(app.get_back_count(), 2);
    // b's name is taken in the shoot already.
    std::fs::write(shoot.join("b.tif"), b"another").unwrap();
    app.invoke_move_back_asked();

    let status = app.get_status().to_string();
    assert!(
        status.starts_with(&format!(
            "moved 1 frame and 1 sidecar back to {}",
            shoot.display()
        )),
        "{status}"
    );
    assert!(
        status.contains("1 left where it was (b.tif is in"),
        "{status}"
    );
    // a is home, with its sidecar beside and its XMP, and no longer
    // a reject.
    let home = shoot.join("a.tif");
    assert!(home.exists() && !files[1].exists());
    assert!(shoot.join("a.tif.gcd").exists() && shoot.join("a.xmp").exists());
    assert!(!rejects.join("a.tif.gcd").exists() && !rejects.join("a.xmp").exists());
    let s = Sidecar::load_as_file(&home).unwrap().unwrap();
    assert_eq!(s.meta.flag, meta::Flag::None);
    // b is whole where it was, still a reject; the file above as
    // it was.
    assert!(files[2].exists());
    let hidden = rejects
        .join(greycard_edit::SIDECAR_FOLDER)
        .join("b.tif.gcd");
    assert!(hidden.exists());
    let s = Sidecar::load_as_file(&files[2]).unwrap().unwrap();
    assert_eq!(s.meta.flag, meta::Flag::Reject);
    assert_eq!(std::fs::read(shoot.join("b.tif")).unwrap(), b"another");
    // a went out of the list, as Move rejects takes its frames out.
    let st = state.borrow();
    assert_eq!(st.files, [files[0].clone(), files[2].clone()]);
    assert_eq!(st.sidecars[1].meta.flag, meta::Flag::Reject);
    drop(st);
    // Asked again for b alone: nothing goes, and the line says so.
    app.invoke_select(1);
    app.invoke_move_back_asked();
    let status = app.get_status().to_string();
    assert!(
        status.starts_with("nothing moved back; 1 left where it was (b.tif is in"),
        "{status}"
    );
    assert!(files[2].exists());
    drop(state);
    drop(worker);
    crate::testing::remove_dir_retry(&dir);
}

/// In the Loupe, Move back is offered for a frame in a rejects folder
/// and not for one that is not.
#[test]
fn the_loupe_offers_move_back_for_a_frame_in_rejects() {
    let (dir, shoot, files) = shoot_with_rejects("section");
    let app = window(files.len());
    // Tall enough for the button under the scopes' room, which the
    // camera's JPEG keeps as Developed fills it.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 1000.0));
    let (state, _worker) = opened_with_sidecars(&app, &files);
    {
        let mut st = state.borrow_mut();
        // The hidden folder is the setting here: the flag's write
        // after the move settles a sidecar where the setting says,
        // as every save does.
        st.window.placement = greycard_edit::Placement::Folder;
        enter_cull(&mut st, &app, 0);
    }
    assert_eq!(app.get_panel_tab(), "Cull");
    assert_eq!(app.get_back_count(), 0);
    app.invoke_select(2);
    assert_eq!(app.get_back_count(), 1);
    app.invoke_move_back_asked();
    assert!(shoot.join("b.tif").exists());
    assert!(
        shoot
            .join(greycard_edit::SIDECAR_FOLDER)
            .join("b.tif.gcd")
            .exists(),
        "the sidecar kept its place under the hidden folder"
    );
    assert_eq!(app.get_back_count(), 0, "{}", app.get_status());
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// Move back of every frame in the rejects folder, which empties
/// it, and Move rejects after: each move told to the index, so the
/// rows follow with their ids, nothing is left at an old path, and
/// nothing is missing. A pass over the emptied folder takes it for
/// a drive that is away and sees no move, which is why it is told.
#[test]
fn the_rows_follow_both_moves_even_out_of_an_emptied_folder() {
    use crate::library::{Indexer, Told};
    use std::time::Duration;
    let (dir, shoot, files) = shoot_with_rejects("emptied");
    let rejects = cull::rejects_dir(&shoot);
    let db = dir.join("data").join("library.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db.clone(), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    let wait = |want: &dyn Fn(&Told) -> bool| loop {
        let told = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the indexer answers");
        if want(&told) {
            return told;
        }
    };
    // Both folders' passes over, by a word of either kind.
    let passed = |a: &Path, b: &Path| {
        let mut seen: Vec<PathBuf> = Vec::new();
        while !(seen.iter().any(|p| p == a) && seen.iter().any(|p| p == b)) {
            match wait(&|t| matches!(t, Told::Background { .. } | Told::Skipped { .. })) {
                Told::Background { path, .. } | Told::Skipped { path, .. } => seen.push(path),
                _ => {}
            }
        }
    };
    wait(&|t| matches!(t, Told::Opened(_)));
    indexer.folders(vec![shoot.clone(), rejects.clone()], 1);
    wait(&|t| matches!(t, Told::Indexed { .. }));
    let ids: Vec<i64> = {
        let reader = greycard_library::Library::open_read_only(&db).unwrap();
        files
            .iter()
            .map(|f| reader.by_path(f).unwrap().expect("indexed").id)
            .collect()
    };

    let app = window(files.len());
    let (state, worker) = opened_with_sidecars(&app, &files);
    {
        let mut st = state.borrow_mut();
        st.views.index = Some(indexer);
        // a has an XMP, which the index reads too: written with the
        // flag, as the editor does with XMPs on.
        st.window.xmp_sidecars = true;
    }
    app.invoke_select(1);
    {
        let mut st = state.borrow_mut();
        st.views.picked = vec![1, 2];
        crate::panel::browser::show_set(&mut st, &app);
    }
    app.invoke_move_back_asked();
    let (a, b) = (shoot.join("a.tif"), shoot.join("b.tif"));
    assert!(a.exists() && b.exists(), "{}", app.get_status());
    passed(&shoot, &rejects);
    {
        let reader = greycard_library::Library::open_read_only(&db).unwrap();
        for (f, (old, id)) in [&a, &b].iter().zip(files[1..].iter().zip(&ids[1..])) {
            let row = reader.by_path(f).unwrap().expect("the row at the new path");
            assert_eq!(row.id, *id, "{}", f.display());
            assert!(!row.missing);
            assert_eq!(row.meta.flag, meta::Flag::None, "the flag's write read");
            assert!(reader.by_path(old).unwrap().is_none(), "{}", old.display());
        }
    }

    // Move rejects, the other way, the same: c out.
    {
        let mut st = state.borrow_mut();
        assert_eq!(st.files[0], files[0]);
        st.sidecars[0].meta.flag = meta::Flag::Reject;
        crate::sidecars::write_sidecar(&mut st, 0);
    }
    app.invoke_rejects_answered(true);
    let out = rejects.join("c.tif");
    assert!(out.exists(), "{}", app.get_status());
    passed(&shoot, &rejects);
    {
        let reader = greycard_library::Library::open_read_only(&db).unwrap();
        let row = reader.by_path(&out).unwrap().expect("c's row in rejects");
        assert_eq!(row.id, ids[0]);
        assert!(!row.missing);
        assert!(reader.by_path(&files[0]).unwrap().is_none());
    }
    let indexer = state.borrow_mut().views.index.take().unwrap();
    indexer.stop(Duration::from_secs(20));
    drop(state);
    drop(worker);
    crate::testing::remove_dir_retry(&dir);
}

/// A frame in a rejects folder under a root that is offline is not
/// offered, and asked anyway nothing moves.
#[test]
fn move_back_leaves_a_frame_under_an_offline_root_alone() {
    let (dir, shoot, files) = shoot_with_rejects("offline");
    let app = window(files.len());
    let (state, worker) = opened_with_sidecars(&app, &files);
    app.invoke_select(1);
    assert_eq!(app.get_back_count(), 1);
    {
        let mut st = state.borrow_mut();
        st.views.library.offline.insert(shoot.clone());
        assert!(!to_move_back(&st, 1));
        crate::panel::browser::show_set(&mut st, &app);
    }
    assert_eq!(app.get_back_count(), 0);
    app.invoke_move_back_asked();
    assert_eq!(app.get_status(), "no frame selected is in a rejects folder");
    assert!(files[1].exists() && !shoot.join("a.tif").exists());
    drop(state);
    drop(worker);
    crate::testing::remove_dir_retry(&dir);
}

/// A folder with no name in its path, "." or "..", is named by its
/// canonical form, never as the dot.
#[test]
fn a_folder_without_a_name_in_its_path_is_named_all_the_same() {
    let here = std::env::current_dir().unwrap();
    let name = here.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(folder_name(Path::new(".")), name);
    assert_eq!(folder_name(&here), name);
    let up = here
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy();
    assert_eq!(folder_name(Path::new("..")), up);
}

/// The rejects folder and the folder above are handed to the
/// indexer at once, so the index has the frame at its new path
/// without waiting for the watcher or a poll.
#[test]
fn move_back_hands_both_folders_to_the_indexer() {
    use crate::library::{Indexer, Told};
    use std::time::Duration;
    let (dir, shoot, files) = shoot_with_rejects("index");
    let rejects = cull::rejects_dir(&shoot);
    let db = dir.join("data").join("library.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db.clone(), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    let wait = |want: &dyn Fn(&Told) -> bool| loop {
        let told = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the indexer answers");
        if want(&told) {
            return told;
        }
    };
    wait(&|t| matches!(t, Told::Opened(_)));
    indexer.folders(vec![shoot.clone(), rejects.clone()], 1);
    wait(&|t| matches!(t, Told::Indexed { .. }));

    let app = window(files.len());
    let (state, worker) = opened_with_sidecars(&app, &files);
    state.borrow_mut().views.index = Some(indexer);
    app.invoke_select(1);
    app.invoke_move_back_asked();
    assert!(shoot.join("a.tif").exists());
    let mut passed: Vec<PathBuf> = Vec::new();
    while !(passed.contains(&shoot) && passed.contains(&rejects)) {
        if let Told::Background { path, .. } = wait(&|t| matches!(t, Told::Background { .. })) {
            passed.push(path);
        }
    }
    let reader = greycard_library::Library::open_read_only(&db).unwrap();
    let row = reader
        .by_path(&shoot.join("a.tif"))
        .unwrap()
        .expect("a's row at its new path");
    assert!(!row.missing);
    drop(reader);
    let indexer = state.borrow_mut().views.index.take().unwrap();
    indexer.stop(Duration::from_secs(20));
    drop(state);
    drop(worker);
    crate::testing::remove_dir_retry(&dir);
}

/// The window's rejects callbacks, each recorded by name and
/// nothing more: no state behind them, so a click that reaches one
/// moves, deletes and opens nothing.
fn recorded_rejects(app: &App) -> Rc<RefCell<Vec<String>>> {
    let got = Rc::new(RefCell::new(Vec::new()));
    let g = got.clone();
    app.on_rejects_asked(move || g.borrow_mut().push("move rejects".into()));
    let g = got.clone();
    app.on_move_back_asked(move || g.borrow_mut().push("move back".into()));
    let g = got.clone();
    app.on_delete_asked(move |w| g.borrow_mut().push(format!("delete {w}")));
    let g = got.clone();
    app.on_archive_rejects_asked(move |i| g.borrow_mut().push(format!("archive {i}")));
    got
}

/// Move rejects' title in the toolbar's Rejects menu, in the window's
/// language.
fn move_rejects_title(n: usize) -> String {
    crate::tr!("Move {n} reject..." | "Move {n} rejects..." % n)
}

/// Library toolbar's Rejects menu opened by a click on its button,
/// and the item `downs` steps down it (the menu skips its
/// separators) taken with Return, `title` the item's. The menu's
/// items are not clicked: the testing backend places them in the
/// popup's own coordinates, and a click there would land on the
/// window under it instead.
fn rejects_menu_pick(app: &App, title: &str, downs: usize) {
    crate::testing::click_id(app, "LibraryBar::rejects-button");
    let titles: Vec<String> = crate::testing::menu_entries(app)
        .iter()
        .filter_map(|e| e.accessible_label().map(|l| l.to_string()))
        .collect();
    assert_eq!(
        titles.iter().filter(|t| *t == title).count(),
        1,
        "{title:?} in {titles:?}"
    );
    for _ in 0..downs {
        press(app, Key::DownArrow);
    }
    press(app, Key::Return);
    slint::platform::update_timers_and_animations();
}

/// Library's toolbar holds the rejects' actions in its Rejects menu,
/// over the grid and over the Loupe alike, each the window callback
/// that runs the one handler and opens the one sheet.
#[test]
fn the_toolbars_rejects_menu_asks_over_the_grid_and_the_loupe() {
    let app = window(3);
    // The tall desktop window the test was written at.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let got = recorded_rejects(&app);
    app.set_reject_count(2);
    app.set_back_count(1);
    app.set_back_to("shoot".into());
    app.set_archive_rejects_choices(ModelRc::new(VecModel::from(vec![
        slint::SharedString::from("Remove rejects from nas..."),
    ])));
    // Each item's title in the menu, and what it asks.
    let items = [
        (move_rejects_title(2), "move rejects"),
        (crate::tr!("Move back to {}", "shoot"), "move back"),
        (crate::tr!("Delete rejects folder..."), "delete rejects"),
        ("Remove rejects from nas...".to_string(), "archive 0"),
    ];
    app.set_grid_open(true);
    for (downs, (title, call)) in items.iter().enumerate() {
        rejects_menu_pick(&app, title, downs + 1);
        assert_eq!(got.borrow_mut().drain(..).collect::<Vec<_>>(), [*call]);
    }
    // The Loupe: the same menu, in the same toolbar.
    app.set_grid_open(false);
    app.set_culling(true);
    app.set_panel_tab(CULL_TAB.into());
    assert!(app.get_library_bar_on());
    for (downs, (title, call)) in items.iter().enumerate() {
        rejects_menu_pick(&app, title, downs + 1);
        assert_eq!(got.borrow_mut().drain(..).collect::<Vec<_>>(), [*call]);
    }
}

/// The Rejects menu keeps no focus once Move rejects' sheet is up: the
/// sheet takes the keys, so Return confirms once instead of asking
/// again, Escape closes it, and the window has the keys after.
#[test]
fn the_move_rejects_sheet_takes_the_keys_from_the_button_that_opened_it() {
    let app = window(3);
    app.set_reject_count(2);
    app.set_grid_open(true);
    let asked = Rc::new(RefCell::new(0));
    let answers = Rc::new(RefCell::new(Vec::new()));
    let n = asked.clone();
    let weak = app.as_weak();
    app.on_rejects_asked(move || {
        *n.borrow_mut() += 1;
        weak.unwrap().set_rejects_open(true);
    });
    let seen = answers.clone();
    let weak = app.as_weak();
    app.on_rejects_answered(move |yes| {
        seen.borrow_mut().push(yes);
        weak.unwrap().set_rejects_open(false);
    });
    let open = |app: &App| {
        rejects_menu_pick(app, &move_rejects_title(2), 1);
        assert!(app.get_rejects_open());
    };
    open(&app);
    assert_eq!(*asked.borrow(), 1);
    press(&app, Key::Return);
    assert_eq!(*asked.borrow(), 1, "Return does not ask again");
    assert_eq!(*answers.borrow(), [true]);
    assert!(!app.get_rejects_open());
    open(&app);
    press(&app, Key::Escape);
    assert_eq!(*answers.borrow(), [true, false]);
    assert!(!app.get_rejects_open());
    // The keys are the window's again: D reaches Develop.
    let leaves = Rc::new(RefCell::new(0));
    let seen = leaves.clone();
    app.on_cull_leave(move || *seen.borrow_mut() += 1);
    press(&app, "d");
    assert_eq!(*leaves.borrow(), 1);
}

/// The same for the archive's sheet, opened by its item in the menu.
#[test]
fn the_archive_rejects_sheet_takes_the_keys_from_its_menu_too() {
    let app = window(3);
    // Move rejects, Delete rejects folder, then the archive's.
    app.set_reject_count(2);
    app.set_grid_open(true);
    app.set_archive_rejects_choices(ModelRc::new(VecModel::from(vec![
        slint::SharedString::from("Remove rejects from nas..."),
    ])));
    let asked = Rc::new(RefCell::new(0));
    let answers = Rc::new(RefCell::new(Vec::new()));
    let n = asked.clone();
    let weak = app.as_weak();
    app.on_archive_rejects_asked(move |_| {
        *n.borrow_mut() += 1;
        let app = weak.unwrap();
        app.set_archive_rejects_move("Move to rejects".into());
        app.set_archive_rejects_open(true);
    });
    let seen = answers.clone();
    let weak = app.as_weak();
    app.on_archive_rejects_answered(move |a| {
        seen.borrow_mut().push(a);
        weak.unwrap().set_archive_rejects_open(false);
    });
    let open = |app: &App| {
        rejects_menu_pick(app, "Remove rejects from nas...", 3);
        assert!(app.get_archive_rejects_open());
    };
    open(&app);
    press(&app, Key::Return);
    assert_eq!(*asked.borrow(), 1);
    assert_eq!(*answers.borrow(), [1]);
    open(&app);
    press(&app, Key::Escape);
    assert_eq!(*answers.borrow(), [1, 0]);
}

/// A sheet closed from Rust, as the `--move-rejects` driver does,
/// leaves the window its keys.
#[test]
fn a_sheet_closed_from_rust_gives_the_window_its_keys() {
    let app = window(3);
    app.set_reject_count(2);
    app.set_grid_open(true);
    let weak = app.as_weak();
    app.on_rejects_asked(move || weak.unwrap().set_rejects_open(true));
    // As the real handler: the answer closes the sheet from Rust.
    let weak = app.as_weak();
    app.on_rejects_answered(move |_| weak.unwrap().set_rejects_open(false));
    let leaves = Rc::new(RefCell::new(0));
    let seen = leaves.clone();
    app.on_cull_leave(move || *seen.borrow_mut() += 1);
    rejects_menu_pick(&app, &move_rejects_title(2), 1);
    a_moment_on(&app);
    assert!(app.get_rejects_open());
    app.invoke_rejects_answered(true);
    a_moment_on(&app);
    assert!(!app.get_rejects_open());
    press(&app, "d");
    assert_eq!(*leaves.borrow(), 1);
}

/// A sheet that closes in the turn another opens leaves the keys
/// with the one that opened: the closed one's handler runs after
/// the turn and finds a sheet up.
#[test]
fn a_sheet_closed_as_another_opens_leaves_it_the_keys() {
    let app = window(3);
    let answers = Rc::new(RefCell::new(Vec::new()));
    let seen = answers.clone();
    app.on_rejects_answered(move |yes| seen.borrow_mut().push(yes));
    app.set_archive_open(true);
    a_moment_on(&app);
    app.set_archive_open(false);
    app.set_rejects_open(true);
    a_moment_on(&app);
    press(&app, Key::Return);
    assert_eq!(*answers.borrow(), [true]);
}

/// The menu grays and leaves out what it cannot do: no rejects
/// grays Move rejects, none of the selection in a rejects folder
/// leaves Move back out, and Delete rejects folder is always there
/// to ask, its handler saying when there is no folder.
#[test]
fn the_toolbars_rejects_menu_grays_and_hides_what_it_cannot_do() {
    let app = window(3);
    let got = recorded_rejects(&app);
    // A name with no frame to move back: the count alone decides.
    app.set_back_to("shoot".into());
    app.set_grid_open(true);
    // Keyboard navigation skips disabled items, so click the greyed item directly.
    crate::testing::click_id(&app, "LibraryBar::rejects-button");
    let grayed = crate::tr!("No rejects to move");
    crate::testing::menu_entries(&app)
        .into_iter()
        .find(|e| e.accessible_label().as_deref() == Some(grayed.as_str()))
        .expect("the grayed item")
        .mock_single_click(slint::platform::PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
    assert!(got.borrow().is_empty(), "a grayed item asks nothing");
    // Still open, a grayed pick closing nothing: what it holds.
    assert_eq!(crate::testing::menu_entries_starting(&app, "Move back"), 0);
    assert_eq!(
        crate::testing::count_menu_entries(&app, "Delete rejects folder..."),
        1
    );
    press(&app, Key::Escape);
    slint::platform::update_timers_and_animations();
    // Down skips the greyed Move rejects item, landing on Delete.
    rejects_menu_pick(&app, &crate::tr!("Delete rejects folder..."), 2);
    assert_eq!(
        got.borrow_mut().drain(..).collect::<Vec<_>>(),
        ["delete rejects"]
    );
}

/// A moment past the menu's 1 ms refocus, with any sheet a pick
/// brought in built first: what a person's next key meets.
fn a_moment_on(app: &App) {
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(5));
    slint::platform::update_timers_and_animations();
}

/// Delete rejects folder and Remove rejects, picked from the grid's
/// menu, open sheets that keep the focus, so Return answers them
/// as it does when they come from CULLING. The window's callbacks
/// open the sheets and record the answers, and nothing else: no
/// state behind them, nothing deleted or moved.
#[test]
fn return_answers_the_sheets_the_grids_rejects_menu_opens() {
    let app = window(3);
    let got = Rc::new(RefCell::new(Vec::<String>::new()));
    let (g, weak) = (got.clone(), app.as_weak());
    app.on_delete_asked(move |w| {
        g.borrow_mut().push(format!("delete {w}"));
        weak.unwrap().set_delete_open(true);
    });
    let (g, weak) = (got.clone(), app.as_weak());
    app.on_delete_answered(move |a| {
        g.borrow_mut().push(format!("delete answered {a}"));
        weak.unwrap().set_delete_open(false);
    });
    let (g, weak) = (got.clone(), app.as_weak());
    app.on_archive_rejects_asked(move |i| {
        g.borrow_mut().push(format!("archive {i}"));
        let app = weak.unwrap();
        app.set_archive_rejects_move("Move to rejects".into());
        app.set_archive_rejects_open(true);
    });
    let (g, weak) = (got.clone(), app.as_weak());
    app.on_archive_rejects_answered(move |a| {
        g.borrow_mut().push(format!("archive answered {a}"));
        weak.unwrap().set_archive_rejects_open(false);
    });
    let (g, weak) = (got.clone(), app.as_weak());
    app.on_rejects_asked(move || {
        g.borrow_mut().push("move rejects".into());
        weak.unwrap().set_rejects_open(true);
    });
    let (g, weak) = (got.clone(), app.as_weak());
    app.on_rejects_answered(move |yes| {
        g.borrow_mut().push(format!("move answered {yes}"));
        weak.unwrap().set_rejects_open(false);
    });
    app.set_delete_trash(true);
    app.set_reject_count(2);
    app.set_archive_rejects_choices(ModelRc::new(VecModel::from(vec![
        slint::SharedString::from("Remove rejects from nas..."),
    ])));
    let items = [
        (
            move_rejects_title(2),
            1,
            "move rejects",
            "move answered true",
        ),
        (
            crate::tr!("Delete rejects folder..."),
            2,
            "delete rejects",
            "delete answered 1",
        ),
        (
            "Remove rejects from nas...".to_string(),
            3,
            "archive 0",
            "archive answered 1",
        ),
    ];
    // From the grid, then from the Loupe under the same toolbar.
    for (grid, culling, from) in [(true, false, "the grid"), (false, true, "the Loupe")] {
        app.set_grid_open(grid);
        app.set_culling(culling);
        for (item, downs, asked, answered) in &items {
            let (item, downs, asked, answered) = (item.as_str(), *downs, *asked, *answered);
            rejects_menu_pick(&app, item, downs);
            a_moment_on(&app);
            press(&app, Key::Return);
            assert_eq!(
                got.borrow_mut().drain(..).collect::<Vec<_>>(),
                [asked, answered],
                "{item} from {from}"
            );
        }
    }
}

/// Two frames on disk, a edited (+1.5 EV, its sidecar written) and
/// b never touched (no sidecar), in a folder of `what`'s own.
fn an_edited_frame_and_one_untouched(what: &str) -> (PathBuf, Vec<PathBuf>) {
    use greycard_library::fixture::{A7, R5, write_frame};
    let dir = crate::testing::scratch_dir(&format!("ui-cull-quit-{what}"));
    std::fs::create_dir_all(&dir).unwrap();
    // Canonical already; the callers remove it.
    let dir = dir.keep();
    let files = vec![dir.join("a.tif"), dir.join("b.tif")];
    write_frame(&files[0], &R5, 1);
    write_frame(&files[1], &A7, 2);
    let mut edited = Edit::default();
    edited.light.exposure = 1.5;
    let mut s = Sidecar::default();
    s.record(edited);
    s.save(&files[0]).unwrap();
    (dir, files)
}

/// The quit's saves, as `startup::main` makes them once the window
/// has closed: the panel read, then `save_at_quit`.
fn quit(state: &Rc<Shared>, app: &App) -> crate::sync::QuitWrites {
    let edit = {
        let st = state.borrow();
        read_edit(app, &st.develop.edit, st.develop.target)
    };
    crate::panel::startup::save_at_quit(&mut state.borrow_mut(), edit, crate::sync::QUIT_WRITE_WAIT)
}

/// `--cull` over an edited frame, and quit: the run developed
/// nothing, so the panel never held the frame's edit, only the
/// default; the quit records none of it on the frame, whose
/// sidecar on disk is as it was.
#[test]
fn a_quit_from_culling_at_launch_leaves_the_edited_frame_alone() {
    let (dir, files) = an_edited_frame_and_one_untouched("launch");
    let app = window(files.len());
    let (state, _worker) = opened_with_sidecars(&app, &files);
    {
        let mut st = state.borrow_mut();
        // As the window starts: nothing open yet, the mode asked for.
        st.current = None;
        st.launch.cull_at_start = Some(1);
    }
    let on_disk = std::fs::read(Sidecar::path_for(&files[0])).unwrap();
    app.invoke_select(0);
    {
        let st = state.borrow();
        assert!(st.culling.cull.is_some());
        assert_eq!(st.current, Some(0));
        assert_ne!(
            read_edit(&app, &st.develop.edit, st.develop.target),
            *st.sidecars[0].current(),
            "the panel is not the frame's"
        );
    }
    quit(&state, &app);
    assert_eq!(
        std::fs::read(Sidecar::path_for(&files[0])).unwrap(),
        on_disk,
        "nothing written over it"
    );
    assert_eq!(state.borrow().sidecars[0].current().light.exposure, 1.5);
    assert_eq!(state.borrow().sidecars[0].history.len(), 1);
    assert!(Sidecar::load_as_file(&files[1]).unwrap().is_none());
    crate::testing::remove_scratch(state, &dir);
}

/// Developed on an edited frame, culled on to an untouched one,
/// and quit: the panel still holds the first frame's edit, and
/// none of it reaches the second, which still has no sidecar; the
/// first frame's is as it was, the way in having found nothing new
/// on the panel to record.
#[test]
fn a_quit_from_culling_writes_no_frames_edit_onto_another() {
    let (dir, files) = an_edited_frame_and_one_untouched("moved-on");
    let app = window(files.len());
    let (state, _worker) = opened_with_sidecars(&app, &files);
    state.borrow_mut().current = None;
    let on_disk = std::fs::read(Sidecar::path_for(&files[0])).unwrap();
    // a opens in the develop view: its edit on the panel.
    app.invoke_select(0);
    assert!(state.borrow().culling.cull.is_none());
    assert_eq!(app.get_exposure(), 1.5);
    // Open Library's loupe (culling), then step on to b.
    crate::testing::open_loupe(&app);
    assert!(state.borrow().culling.cull.is_some(), "culling");
    press(&app, Key::RightArrow);
    assert_eq!(state.borrow().current, Some(1));
    assert_eq!(app.get_exposure(), 1.5, "the panel is still a's");
    quit(&state, &app);
    assert!(
        Sidecar::load_as_file(&files[1]).unwrap().is_none(),
        "b has no sidecar"
    );
    assert!(state.borrow().sidecars[1].history.is_empty());
    assert_eq!(*state.borrow().sidecars[1].current(), Edit::default());
    assert_eq!(
        std::fs::read(Sidecar::path_for(&files[0])).unwrap(),
        on_disk,
        "a's is as it was"
    );
    crate::testing::remove_scratch(state, &dir);
}

// The window's two views, Library and Loupe, and the Loupe's two
// modes, Cull and Develop; Library has no mode of its own.

/// A click on VIEW's Picture row: "camera" or "developed".
fn pick_picture(app: &App, option: &str) {
    crate::testing::click_segment(app, "ViewSection::picture-choice", option);
    crate::testing::settle(app);
}

/// The option VIEW's Picture row has lit.
fn picture_lit(app: &App) -> String {
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, "ViewSection::picture-choice")
        .flat_map(|row| {
            row.query_descendants()
                .match_id("Segmented::seg")
                .find_all()
        })
        .find(|seg| seg.accessible_checked() == Some(true))
        .and_then(|seg| crate::testing::key_of(&seg))
        .unwrap_or_default()
}

/// A tall window over six frames, the third one open in Develop.
fn modes_window() -> (App, Rc<Shared>, Rc<Worker>) {
    let app = window(6);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = state_for(&app, folder(6));
    app.invoke_select(2);
    (app, state, worker)
}

/// The selection: the frame open, its row and the set.
fn chosen(app: &App, state: &Rc<Shared>) -> (Option<usize>, i32, Vec<usize>) {
    let st = state.borrow();
    (st.current, app.get_selected(), st.views.picked.clone())
}

/// Which state the window is in, as the controls and the state
/// both say it: Library, the Loupe in Cull from the camera's JPEG,
/// the Loupe in Cull developed, or the Loupe in Develop.
#[derive(Debug, PartialEq)]
enum Seen {
    Library,
    CullCamera,
    CullDeveloped,
    Develop,
}

fn seen(app: &App, state: &Rc<Shared>) -> Seen {
    let st = state.borrow();
    // Never both at once.
    assert!(!(st.culling.cull.is_some() && st.culling.developed.is_some()));
    assert_eq!(app.get_culling(), st.culling.cull.is_some());
    assert_eq!(app.get_cull_developed(), st.culling.developed.is_some());
    if app.get_grid_open() {
        return Seen::Library;
    }
    if st.culling.cull.is_some() {
        assert_eq!(app.get_panel_tab(), CULL_TAB);
        Seen::CullCamera
    } else if st.culling.developed.is_some() {
        assert_eq!(app.get_panel_tab(), CULL_TAB);
        Seen::CullDeveloped
    } else {
        assert_ne!(app.get_panel_tab(), CULL_TAB);
        Seen::Develop
    }
}

/// A double-click on the grid's cell for `row`, with Alt held when
/// `alt`.
fn double_click_cell(app: &App, row: usize, alt: bool) {
    app.invoke_grid_range(0.0, 773.0, 8, 0.0);
    crate::testing::settle(app);
    let cell = crate::testing::keyed(app, "GridSheet::cell", row)
        .and_then(|c| c.query_descendants().match_id("GridSheet::ct").find_first())
        .expect("the cell on the sheet");
    let (at, size) = (cell.absolute_position(), cell.size());
    let position = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    let button = slint::platform::PointerEventButton::Left;
    let alt_key: slint::SharedString = Key::Alt.into();
    if alt {
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: alt_key.clone(),
        });
    }
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    for _ in 0..2 {
        app.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        app.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
    }
    if alt {
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: alt_key });
    }
}

/// Alt and a double-click in the grid open the photo in Develop; with
/// Develop the setting, a plain one does, and Alt opens the Loupe.
#[test]
fn alt_and_a_double_click_open_the_photo_in_develop() {
    let (app, state, _worker) = modes_window();
    press(&app, "g");
    crate::testing::settle(&app);
    assert_eq!(seen(&app, &state), Seen::Library);
    double_click_cell(&app, 3, true);
    assert_eq!(seen(&app, &state), Seen::Develop, "Alt: Develop");
    assert_eq!(state.borrow().current, Some(3));
    press(&app, "g");
    double_click_cell(&app, 1, false);
    assert_eq!(seen(&app, &state), Seen::CullCamera, "plain: the Loupe");
    assert_eq!(state.borrow().current, Some(1));
    app.set_double_click("Develop".into());
    press(&app, "g");
    double_click_cell(&app, 4, false);
    assert_eq!(seen(&app, &state), Seen::Develop, "the setting");
    assert_eq!(state.borrow().current, Some(4));
    press(&app, "g");
    double_click_cell(&app, 2, true);
    assert_eq!(seen(&app, &state), Seen::CullCamera, "Alt the other way");
}

/// C opens Compare from the Loupe and the lightbox with the open frame
/// pinned and the next one beside it open. E goes back to the Loupe,
/// and V is nobody's in Library.
#[test]
fn c_opens_compare_pinned_and_e_goes_back_to_the_loupe() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    press(&app, "v");
    assert_eq!(app.get_library_view(), "loupe", "V is not Compare");
    press(&app, "c");
    assert_eq!(app.get_library_view(), "compare");
    assert!(app.get_frame_kept());
    assert_eq!(tiles_and_open(&state), (vec![2, 3], Some(3)));
    press(&app, "e");
    assert_eq!(app.get_library_view(), "loupe");
    assert!(!app.get_frame_kept());
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    app.invoke_lightbox_enter();
    assert!(app.get_lightbox());
    press(&app, "c");
    assert!(!app.get_lightbox());
    assert_eq!(app.get_library_view(), "compare");
    assert!(app.get_frame_kept());
    // In Compare, C unpins and pins again.
    press(&app, "c");
    assert!(!app.get_frame_kept());
    assert_eq!(app.get_library_view(), "compare");
    press(&app, "c");
    assert!(app.get_frame_kept());
    // V steps between two and four, the pin kept, and stays in Compare.
    press(&app, "v");
    assert_eq!((app.get_compare(), app.get_frame_kept()), (4, true));
    press(&app, "v");
    assert_eq!((app.get_compare(), app.get_frame_kept()), (2, true));
    assert_eq!(app.get_library_view(), "compare");
}

/// Frames chosen in the grid are the tiles when C opens Compare: the
/// open one pinned first, then the others in grid order, four at most,
/// the first ones in grid order taken when more are chosen.
#[test]
fn c_compares_the_frames_chosen_the_open_one_pinned() {
    let (app, state, _worker) = modes_window();
    press(&app, "g");
    // The third open, the fifth and the first chosen with it.
    app.invoke_frame_clicked(4, true, false);
    app.invoke_frame_clicked(0, true, false);
    app.invoke_frame_clicked(2, true, false);
    let open = state.borrow().current;
    assert_eq!(open, Some(2));
    press(&app, "c");
    assert_eq!(app.get_compare(), 3);
    assert!(app.get_frame_kept());
    assert_eq!(tiles_and_open(&state), (vec![2, 0, 4], Some(0)));
    // The candidate steps on through every frame, with the pinned one
    // staying first. Past the chosen frames, a run goes beside it.
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state).1, Some(1));
    assert_eq!(tiles_and_open(&state).0[0], 2);
    // Six chosen: the open one and the first three others.
    press(&app, "g");
    app.invoke_select(5);
    for f in [4, 3, 2, 1, 0] {
        app.invoke_frame_clicked(f, true, false);
    }
    app.invoke_frame_clicked(5, true, false);
    press(&app, "c");
    assert_eq!(app.get_compare(), 4);
    assert_eq!(tiles_and_open(&state), (vec![5, 0, 1, 2], Some(0)));
}

/// Backslash with a frame pinned opens the other of the two without
/// moving either tile. The arrows continue from the candidate.
#[test]
fn backslash_opens_the_pinned_frame_or_the_candidate() {
    let (app, state, _worker) = culling_on(6, 1, 1);
    press(&app, "c");
    assert_eq!(tiles_and_open(&state), (vec![1, 2], Some(2)));
    press(&app, "\\");
    assert_eq!(tiles_and_open(&state), (vec![1, 2], Some(1)));
    press(&app, "\\");
    assert_eq!(tiles_and_open(&state), (vec![1, 2], Some(2)));
    press(&app, "\\");
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state), (vec![1, 3], Some(3)));
}

/// Back to Library from Develop: the Loupe it was left in, or the grid
/// with Grid the setting.
#[test]
fn library_comes_back_to_its_last_view_or_the_grid() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    crate::testing::click_workspace_tab(&app, "develop");
    assert_eq!(seen(&app, &state), Seen::Develop);
    crate::testing::click_workspace_tab(&app, "library");
    assert_eq!(seen(&app, &state), Seen::CullCamera, "the last view");
    app.set_library_return("Grid".into());
    crate::testing::click_workspace_tab(&app, "develop");
    crate::testing::click_workspace_tab(&app, "library");
    assert_eq!(seen(&app, &state), Seen::Library, "the grid");
}

/// Library is the grid with the left pane, Loupe the one frame:
/// the header's own buttons are there in the one and not the
/// other, and the pane's Library | Loupe say which is on.
#[test]
fn library_shows_the_grid_and_the_left_pane_and_the_loupe_one_picture() {
    let (app, state, _worker) = modes_window();
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert_eq!(
        crate::testing::workspace_tab_on(&app, "develop"),
        Some(true)
    );
    assert_eq!(
        crate::testing::count_id(&app, "ViewSwitch::lightbox-item"),
        0
    );
    crate::testing::click_workspace_tab(&app, "library");
    assert_eq!(seen(&app, &state), Seen::Library);
    assert!(!app.get_left_hidden(), "the left pane is the library's");
    assert_eq!(
        crate::testing::workspace_tab_on(&app, "library"),
        Some(true)
    );
    assert_eq!(
        crate::testing::workspace_tab_on(&app, "develop"),
        Some(false)
    );
    assert_eq!(
        crate::testing::count_id(&app, "ViewSwitch::lightbox-item"),
        1,
        "Library's toolbar"
    );
    crate::testing::click_workspace_tab(&app, "develop");
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert_eq!(chosen(&app, &state), (Some(2), 2, vec![2]));
}

/// Library's loupe comes back from its grid on the selected frame by
/// double-click, Return, G, or E; G from the loupe returns to the grid.
#[test]
fn the_loupe_comes_back_from_library_in_the_mode_it_was_left_in() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert_eq!(
        crate::testing::workspace_tab_on(&app, "library"),
        Some(true)
    );
    assert!(state.borrow().culling.loupe_cull);
    for back in ["double-click", "return", "g", "e"] {
        press(&app, "g");
        assert_eq!(seen(&app, &state), Seen::Library, "{back}");
        match back {
            "double-click" => {
                // The cell's name (the test window's names, not the
                // files'), the topmost: the grid's, over its picture,
                // not the strip's under the sheet.
                let (at, size) = crate::testing::cell_names(&app, "f02.CR3")
                    .iter()
                    .map(|e| (e.absolute_position(), e.size()))
                    .min_by(|a, b| a.0.y.total_cmp(&b.0.y))
                    .expect("the grid's cell");
                let (x, y) = (at.x + size.width / 2.0, at.y + size.height + 40.0);
                let position = slint::LogicalPosition::new(x, y);
                let button = slint::platform::PointerEventButton::Left;
                app.window()
                    .dispatch_event(WindowEvent::PointerMoved { position });
                for _ in 0..2 {
                    app.window()
                        .dispatch_event(WindowEvent::PointerPressed { position, button });
                    app.window()
                        .dispatch_event(WindowEvent::PointerReleased { position, button });
                }
            }
            "return" => press(&app, Key::Return),
            "g" => press(&app, "g"),
            _ => press(&app, "e"),
        }
        assert_eq!(seen(&app, &state), Seen::CullCamera, "{back}");
        assert_eq!(chosen(&app, &state), (Some(2), 2, vec![2]), "{back}");
    }
    // Switching back to Develop leaves culling.
    crate::testing::click_workspace_tab(&app, "develop");
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert!(!state.borrow().culling.loupe_cull);
    crate::testing::click_workspace_tab(&app, "library");
    crate::testing::click_workspace_tab(&app, "develop");
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert_eq!(chosen(&app, &state), (Some(2), 2, vec![2]));
}

/// Develop from Library is the Loupe in Develop, the edit panel
/// up, whatever mode the Loupe was left in: D from the grid.
#[test]
fn develop_from_library_lands_in_the_loupe_in_develop_with_the_edit_panel() {
    let (app, state, _worker) = modes_window();
    app.set_panel_tab("Crop".into());
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    press(&app, "g");
    assert_eq!(seen(&app, &state), Seen::Library);
    press(&app, "d");
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert_eq!(app.get_panel_tab(), "Crop", "the tab Cull was entered from");
    assert_eq!(
        crate::testing::workspace_tab_on(&app, "library"),
        Some(false)
    );
    assert_eq!(chosen(&app, &state), (Some(2), 2, vec![2]));
    // From the developed Cull too.
    crate::testing::open_loupe(&app);
    pick_picture(&app, "developed");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    press(&app, "g");
    press(&app, "d");
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert_eq!(app.get_panel_tab(), "Crop");
}

/// D is Develop from anywhere: from Cull on either picture, from
/// Library over either, and from the lightbox, the selection
/// carried; in Develop it changes nothing. Under a sheet it is the
/// sheet's, and with the filter's field focused it is typed.
#[test]
fn d_goes_straight_to_develop_from_cull_library_and_the_lightbox() {
    let (app, state, _worker) = modes_window();
    press(&app, "d");
    assert_eq!(seen(&app, &state), Seen::Develop);
    for developed in [false, true] {
        crate::testing::open_loupe(&app);
        let cull = if developed {
            pick_picture(&app, "developed");
            Seen::CullDeveloped
        } else {
            Seen::CullCamera
        };
        assert_eq!(seen(&app, &state), cull);
        press(&app, "d");
        assert_eq!(seen(&app, &state), Seen::Develop, "{developed}");
        crate::testing::open_loupe(&app);
        press(&app, "g");
        assert_eq!(seen(&app, &state), Seen::Library);
        press(&app, "d");
        assert_eq!(seen(&app, &state), Seen::Develop, "{developed}");
        assert_eq!(chosen(&app, &state), (Some(2), 2, vec![2]));
    }
    crate::testing::open_loupe(&app);
    app.invoke_lightbox_enter();
    assert!(app.get_lightbox());
    press(&app, "d");
    assert!(!app.get_lightbox());
    assert_eq!(seen(&app, &state), Seen::Develop);
    // A sheet takes it.
    crate::testing::open_loupe(&app);
    app.set_keys_open(true);
    press(&app, "d");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped, "the sheet's key");
    app.set_keys_open(false);
    // Typed into the filter, not a key of the window's.
    press(&app, "g");
    app.global::<FilterState>().set_focus(true);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
    press(&app, "d");
    assert_eq!(seen(&app, &state), Seen::Library);
    assert_eq!(app.global::<FilterState>().get_text(), "d");
}

/// The Loupe's Cull | Develop: Cull draws the camera's JPEG (a step
/// develops nothing) with the CULLING section in place of the edit
/// panel; Develop develops the frame and brings the panel back.
#[test]
fn the_cull_and_develop_switch_changes_the_picture_and_the_panel() {
    let (app, state, _worker) = modes_window();
    assert_eq!(crate::testing::count_id(&app, "LightSection::exposure"), 1);
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert_eq!(picture_lit(&app), "camera");
    // The camera's picture: a step reaches the next frame without a
    // develop.
    let generation = state.borrow().develop.generation;
    press(&app, Key::RightArrow);
    assert_eq!(state.borrow().current, Some(3));
    assert_eq!(
        state.borrow().develop.generation,
        generation,
        "nothing developed"
    );
    assert!(!app.get_busy());
    crate::testing::click_workspace_tab(&app, "develop");
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert_eq!(app.get_panel_tab(), "Develop");
    assert!(
        state.borrow().develop.generation > generation,
        "the frame develops"
    );
    assert_eq!(chosen(&app, &state), (Some(3), 3, vec![3]));
    // G then E returns to Library's loupe; D returns to Develop.
    press(&app, "g");
    press(&app, "e");
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    press(&app, "d");
    assert_eq!(seen(&app, &state), Seen::Develop);
}

/// Cull's Developed switch: the developed picture, each frame
/// developed as it is reached, still with the CULLING section and
/// no edit panel, the key's word over the picture, Move on and
/// culling's own undo; Camera JPEG goes back. The switch is kept
/// for the next Cull.
#[test]
fn the_developed_switch_inside_cull_shows_the_developed_picture_with_no_edit_panel() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    pick_picture(&app, "developed");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    assert!(state.borrow().culling.show_developed);
    assert!(state.borrow().culling.loupe_cull);
    assert_eq!(picture_lit(&app), "developed");
    assert_eq!(
        crate::testing::workspace_tab_on(&app, "library"),
        Some(true)
    );
    assert_eq!(
        crate::testing::count_id(&app, "LightSection::exposure"),
        0,
        "no edit panel"
    );
    assert_eq!(chosen(&app, &state), (Some(2), 2, vec![2]));
    // A step develops the next frame: the develop view's own path.
    let generation = state.borrow().develop.generation;
    press(&app, Key::RightArrow);
    assert_eq!(state.borrow().current, Some(3));
    assert!(state.borrow().develop.generation > generation, "developed");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    // The culling keys: the word, and Move on.
    app.set_cull_move_on(true);
    app.invoke_cull_move_on_changed();
    app.invoke_meta_key("4".into());
    assert_eq!(state.borrow().sidecars[3].meta.rating, 4);
    assert_eq!(crate::testing::toast(&app), "4 stars");
    assert_eq!(state.borrow().current, Some(4), "moved on");
    // Culling's undo: the rating, and back to its frame; the mode
    // stays.
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[3].meta.rating, 0);
    assert_eq!(state.borrow().current, Some(3));
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    // Camera JPEG, and back.
    pick_picture(&app, "camera");
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert!(!state.borrow().culling.show_developed);
    pick_picture(&app, "developed");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    // Develop, then Cull again: developed, as the switch was left.
    crate::testing::click_workspace_tab(&app, "develop");
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert_eq!(app.get_panel_tab(), "Develop");
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    // A tab of the edit is the way out, as it is from Cull on the
    // camera's JPEG.
    app.invoke_tab_changed("Crop".into());
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert_eq!(app.get_panel_tab(), "Crop");
    assert_eq!(chosen(&app, &state), (Some(3), 3, vec![3]));
}

/// In Library the culling keys are culling's whatever the Loupe's
/// mode: a rating lands, and with the switch on moves on along the
/// grid, by culling's rules (one frame chosen, not past the end);
/// with the switch off it stays. Over Develop, so no Cull is on.
#[test]
fn a_rating_in_library_works_and_moves_on_with_no_toggle() {
    let (app, state, _worker) = modes_window();
    crate::testing::click_workspace_tab(&app, "library");
    assert_eq!(seen(&app, &state), Seen::Library);
    assert!(state.borrow().culling.cull.is_none());
    press(&app, "3");
    assert_eq!(state.borrow().sidecars[2].meta.rating, 3);
    assert_eq!(state.borrow().current, Some(2), "the switch is off");
    app.set_cull_move_on(true);
    app.invoke_cull_move_on_changed();
    press(&app, "4");
    assert_eq!(state.borrow().sidecars[2].meta.rating, 4);
    assert_eq!(state.borrow().current, Some(3), "moved on");
    assert_eq!(app.get_selected(), 3);
    press(&app, "p");
    assert_eq!(state.borrow().current, Some(4));
    // A set of two is rated together and left where it is.
    app.invoke_frame_clicked(5, true, false);
    press(&app, "2");
    assert_eq!(state.borrow().sidecars[4].meta.rating, 2);
    assert_eq!(state.borrow().sidecars[5].meta.rating, 2);
    assert_eq!(state.borrow().current, Some(4));
    // At the end, nothing past it.
    press(&app, Key::Escape);
    app.invoke_select(5);
    press(&app, "1");
    assert_eq!(state.borrow().current, Some(5));
    assert_eq!(seen(&app, &state), Seen::Library, "still the grid");
    // The lightbox is a view apart: no Move on there over Develop.
    app.invoke_select(0);
    app.invoke_lightbox_enter();
    press(&app, "5");
    assert_eq!(state.borrow().sidecars[0].meta.rating, 5);
    assert_eq!(state.borrow().current, Some(0));
}

/// The setting that has a rating key pressed again clear the rating, in
/// every view the keys work in: off, the second press leaves it; on,
/// the second press clears it, and another key's stars replace it.
#[test]
fn a_rating_key_pressed_again_clears_only_with_the_setting_on() {
    let (app, state, _worker) = modes_window();
    assert!(!app.get_rating_key_clears(), "off by default");
    let rating = |i: usize| state.borrow().sidecars[i].meta.rating;
    let check = |view: &str| {
        let i = state.borrow().current.expect("a frame");
        app.set_rating_key_clears(false);
        app.invoke_rating_key_clears_changed();
        press(&app, "3");
        press(&app, "3");
        assert_eq!(rating(i), 3, "{view}: off, it stays");
        app.set_rating_key_clears(true);
        app.invoke_rating_key_clears_changed();
        press(&app, "3");
        assert_eq!(rating(i), 0, "{view}: on, it clears");
        press(&app, "1");
        assert_eq!(rating(i), 1, "{view}: set");
        press(&app, "3");
        assert_eq!(rating(i), 3, "{view}: another key's stars");
        press(&app, "0");
        press(&app, "0");
        assert_eq!(rating(i), 0, "{view}: 0 is no toggle");
        assert_eq!(state.borrow().current, Some(i), "{view}: stayed");
    };
    assert_eq!(seen(&app, &state), Seen::Develop);
    check("Develop");
    crate::testing::click_workspace_tab(&app, "library");
    assert_eq!(seen(&app, &state), Seen::Library);
    check("grid");
    app.invoke_lightbox_enter();
    assert!(app.get_lightbox());
    check("lightbox");
    app.invoke_lightbox_leave();
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    check("Loupe");
    pick_picture(&app, "developed");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    check("Loupe, developed");
    pick_picture(&app, "camera");
    press(&app, "c");
    crate::testing::settle(&app);
    assert!(app.get_compare() > 1);
    check("Compare");
}

/// With the setting on: a mixed selection is made uniform before a
/// press clears it, a held key is one press, undo brings the stars
/// back, Move on steps after a clear as after any key, and the frame
/// menu's Rating still sets what it names.
#[test]
fn a_rating_key_that_clears_keeps_the_other_keys_rules() {
    let (app, state, _worker) = modes_window();
    crate::testing::click_workspace_tab(&app, "library");
    app.set_rating_key_clears(true);
    app.invoke_rating_key_clears_changed();
    let ratings = || -> Vec<u8> {
        let st = state.borrow();
        st.sidecars.iter().map(|s| s.meta.rating).collect()
    };
    press(&app, "3");
    app.invoke_frame_clicked(3, true, false);
    press(&app, "3");
    assert_eq!(ratings(), [0, 0, 3, 3, 0, 0], "mixed: all set");
    press(&app, "3");
    assert_eq!(ratings(), [0; 6], "all the same: cleared");
    assert_eq!(crate::testing::toast(&app), "No stars");
    app.invoke_undo();
    assert_eq!(ratings(), [0, 0, 3, 3, 0, 0], "one step back");
    app.invoke_undo();
    assert_eq!(ratings(), [0, 0, 3, 0, 0, 0], "each its own stars");
    press(&app, Key::Escape);

    // Held: the repeats do not flicker the rating.
    app.invoke_select(0);
    let text: slint::SharedString = "2".into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    assert_eq!(ratings()[0], 2);

    // The menu names a value.
    app.invoke_menu_meta("rating".into(), 2);
    assert_eq!(ratings()[0], 2);

    app.set_cull_move_on(true);
    app.invoke_cull_move_on_changed();
    press(&app, "2");
    assert_eq!(ratings()[0], 0);
    assert_eq!(state.borrow().current, Some(1), "moved on");
}

/// A rating in Library's loupe (culling) moves on.
#[test]
fn a_rating_in_the_loupes_cull_moves_on() {
    let (app, state, _worker) = modes_window();
    app.set_cull_move_on(true);
    app.invoke_cull_move_on_changed();
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    press(&app, "5");
    assert_eq!(state.borrow().sidecars[2].meta.rating, 5);
    assert_eq!(state.borrow().current, Some(3));
    assert_eq!(crate::testing::toast(&app), "5 stars");
    // In Develop it does not: the switch is culling's.
    crate::testing::click_workspace_tab(&app, "develop");
    press(&app, "1");
    assert_eq!(state.borrow().sidecars[3].meta.rating, 1);
    assert_eq!(state.borrow().current, Some(3));
}

/// The Loupe's mode and Cull's switch are kept in the settings, and
/// the next run's first frame opens in them; not for a capture, and
/// not over a `--cull` that asked for its own.
#[test]
fn the_loupes_mode_is_kept_across_a_settings_round_trip() {
    let kept = crate::settings::Settings {
        loupe_cull: true,
        cull_developed: true,
        ..Default::default()
    };
    let text = serde_json::to_string(&kept).unwrap();
    let read: crate::settings::Settings = serde_json::from_str(&text).unwrap();
    assert!(read.loupe_cull && read.cull_developed);
    let old: crate::settings::Settings = serde_json::from_str("{}").unwrap();
    assert!(!old.loupe_cull && !old.cull_developed, "Develop by default");

    // Cull on the camera's JPEG: the first frame culls.
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(3));
    take_remembered_mode(&mut state.borrow_mut(), true, false);
    assert_eq!(state.borrow().launch.cull_at_start, Some(1));
    app.invoke_select(0);
    assert_eq!(seen(&app, &state), Seen::CullCamera);

    // Developed: the first frame opens under the CULLING section.
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(3));
    take_remembered_mode(
        &mut state.borrow_mut(),
        read.loupe_cull,
        read.cull_developed,
    );
    assert!(state.borrow().launch.developed_at_start);
    assert_eq!(state.borrow().launch.cull_at_start, None);
    app.invoke_select(0);
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    assert_eq!(state.borrow().current, Some(0));

    // Develop, a run the command line starts and a `--cull` leave
    // the start alone.
    for (cull, scripted, flag) in [
        (false, false, None),
        (true, true, None),
        (true, false, Some(2)),
    ] {
        let app = window(3);
        let (state, _worker) = state_for(&app, folder(3));
        {
            let mut st = state.borrow_mut();
            st.launch.scripted = scripted;
            st.launch.cull_at_start = flag;
            take_remembered_mode(&mut st, cull, true);
            assert!(!st.launch.developed_at_start, "{cull} {scripted} {flag:?}");
            assert_eq!(st.launch.cull_at_start, flag, "{cull} {scripted} {flag:?}");
        }
    }
}

/// The keys: G is a round trip, Library from the Loupe and back to
/// the Loupe in its mode; E the Loupe in its mode; D Develop; C Cull
/// from Library and Cull or Develop in turn in the Loupe; Return and
/// Escape in Cull are Develop. The selection and the set ride
/// through every one.
#[test]
fn g_e_and_c_switch_the_views_and_the_modes_and_carry_the_selection() {
    let (app, state, _worker) = modes_window();
    app.invoke_frame_clicked(3, true, false);
    let set = chosen(&app, &state);
    assert_eq!(set.2.len(), 2, "a set of two");
    let steps: [(&str, Seen); 12] = [
        ("g", Seen::Library),
        ("g", Seen::CullCamera),
        ("g", Seen::Library),
        ("e", Seen::CullCamera),
        ("g", Seen::Library),
        ("g", Seen::CullCamera),
        ("d", Seen::Develop),
        ("e", Seen::Develop),
        ("g", Seen::Library),
        ("d", Seen::Develop),
        ("g", Seen::Library),
        ("e", Seen::CullCamera),
    ];
    for (key, then) in steps {
        press(&app, key);
        assert_eq!(seen(&app, &state), then, "{key}");
        assert_eq!(chosen(&app, &state), set, "{key}: the selection carries");
    }
    // Return in the Loupe is Develop, from either picture.
    press(&app, Key::Return);
    assert_eq!(seen(&app, &state), Seen::Develop);
    crate::testing::open_loupe(&app);
    // C compares the set of two, and Developed keeps the compare: its
    // tiles are drawn from the develops.
    press(&app, "c");
    pick_picture(&app, "developed");
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert!(app.get_compare_developed());
    assert_eq!(picture_lit(&app), "developed");
    // One frame with the switch on Developed is the developed Loupe.
    app.invoke_compare_changed(1);
    assert_eq!(app.get_compare(), 1);
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    assert!(!app.get_compare_developed());
    // Escape goes to Library's grid.
    press(&app, Key::Escape);
    assert_eq!(seen(&app, &state), Seen::Library);
    // E back to Library's loupe, its picture as it was left.
    press(&app, "e");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
}

/// The command line owns the start of a capture or a timing run:
/// the mode the last session left is not taken for it (a timing run
/// opened in Cull would wait for a develop that never comes), and
/// nothing it does to the mode is kept.
#[test]
fn a_timing_run_or_a_capture_opens_in_no_remembered_mode() {
    use clap::Parser;
    let parse = |args: &[&str]| {
        let mut all = vec!["greycard-ui"];
        all.extend_from_slice(args);
        crate::Cli::try_parse_from(all).unwrap()
    };
    let runs: [&[&str]; 10] = [
        &["--snapshot", "a.png", "x"],
        &["--screenshot", "a.png", "x"],
        &["--time-sharpen", "3", "x"],
        &["--time-clarity", "3", "x"],
        &["--time-dehaze", "3", "x"],
        &["--time-texture", "3", "x"],
        &["--time-drag", "exposure,clarity", "x"],
        &["--time-cull", "3", "x"],
        &["--time-select", "3", "x"],
        &["--time-scroll", "3", "x"],
    ];
    for args in runs {
        assert!(
            crate::panel::startup::scripted_start(&parse(args)),
            "{args:?}"
        );
    }
    assert!(!crate::panel::startup::scripted_start(&parse(&["x"])));
    assert!(!crate::panel::startup::scripted_start(&parse(&[
        "--cull", "x"
    ])));

    let app = window(3);
    let (state, _worker) = state_for(&app, folder(3));
    state.borrow_mut().launch.scripted = true;
    take_remembered_mode(&mut state.borrow_mut(), true, false);
    assert_eq!(state.borrow().launch.cull_at_start, None);
    assert!(!state.borrow().culling.loupe_cull);
    app.invoke_select(0);
    assert_eq!(seen(&app, &state), Seen::Develop, "the timing run develops");
}

/// `--cull-developed` is refused beside every flag that asks for
/// Cull on the camera's JPEG, as `--cull` and `--cull-compare` are.
#[test]
fn cull_developed_is_refused_beside_the_camera_culls_flags() {
    use clap::Parser;
    let parse = |args: &[&str]| {
        let mut all = vec!["greycard-ui", "--cull-developed"];
        all.extend_from_slice(args);
        crate::Cli::try_parse_from(all)
    };
    assert!(parse(&["x"]).is_ok());
    let others: [&[&str]; 7] = [
        &["--cull"],
        &["--cull-compare", "2"],
        &["--cull-key", "3"],
        &["--ask-rejects"],
        &["--move-rejects"],
        &["--cull-develop"],
        &["--time-cull", "3"],
    ];
    for other in others {
        let mut args = other.to_vec();
        args.push("x");
        assert!(parse(&args).is_err(), "{other:?}");
    }
}

/// With Developed on, a Cull a compare put up on the camera's JPEG
/// (Compare versions and Compare stack enter it directly) holds
/// through a click on the lit Cull tab, and through G and then C:
/// neither ends the compare nor develops.
#[test]
fn a_compare_on_the_camera_jpeg_holds_through_cull_asked_again() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    pick_picture(&app, "developed");
    assert!(state.borrow().culling.show_developed);
    crate::testing::click_workspace_tab(&app, "develop");
    assert_eq!(seen(&app, &state), Seen::Develop);
    // As Compare stack puts it up.
    enter_cull(&mut state.borrow_mut(), &app, 2);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    let generation = state.borrow().develop.generation;
    app.invoke_cull_asked();
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert_eq!(app.get_compare(), 2, "the compare stands");
    press(&app, "g");
    press(&app, "c");
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert_eq!(app.get_compare(), 2);
    assert_eq!(
        state.borrow().develop.generation,
        generation,
        "nothing developed"
    );
}

/// D in Cull leaves it even with no frame open, as after a folder
/// with no pictures in it.
#[test]
fn c_leaves_cull_with_no_frame_open() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    state.borrow_mut().current = None;
    press(&app, "d");
    assert_eq!(seen(&app, &state), Seen::Develop);
    // And with no frame, cull_asked has nothing to cull.
    app.invoke_cull_asked();
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert_eq!(app.get_status(), "nothing to cull: open a folder");
}

/// A preset applied in Cull moves the edit, so the white As shot's
/// switch replaced before Cull is not given back after it.
#[test]
fn a_preset_in_cull_forgets_what_as_shot_replaced() {
    use greycard_edit::preset::{Entry, Preset, Section};
    let (app, state, _worker) = modes_window();
    let mut edit = Edit::default();
    edit.light.exposure = 0.5;
    state.borrow_mut().develop.presets = vec![Entry {
        path: PathBuf::new(),
        preset: Preset::from_edit("Bright", &edit, &[Section::Light]),
    }];
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    {
        let mut st = state.borrow_mut();
        let key = st.current.and_then(|c| st.key_of(c)).expect("a frame");
        st.develop.before_as_shot = Some((key, (4000.0, 0.01)));
    }
    app.invoke_preset_applied(0);
    assert_eq!(seen(&app, &state), Seen::Develop);
    assert!(state.borrow().develop.before_as_shot.is_none());
    app.set_as_shot(false);
    app.invoke_as_shot_toggled();
    assert_ne!((app.get_temperature(), app.get_tint()), (4000.0, 0.01));
}

/// An edit made in Cull drawn developed (a preset clicked) leaves to
/// Develop as one made in Cull on the camera's JPEG does: the panel
/// shows the edit, and Ctrl+Z takes back the preset, not a rating.
#[test]
fn an_edit_in_developed_cull_leaves_to_develop() {
    use greycard_edit::preset::{Entry, Preset, Section};
    let (app, state, _worker) = modes_window();
    let mut edit = Edit::default();
    edit.light.exposure = 0.5;
    state.borrow_mut().develop.presets = vec![Entry {
        path: PathBuf::new(),
        preset: Preset::from_edit("Bright", &edit, &[Section::Light]),
    }];
    crate::testing::open_loupe(&app);
    pick_picture(&app, "developed");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    app.invoke_meta_key("3".into());
    assert_eq!(state.borrow().sidecars[2].meta.rating, 3);
    app.invoke_preset_applied(0);
    assert_eq!(seen(&app, &state), Seen::Develop, "the edit is the way out");
    assert_eq!(app.get_panel_tab(), "Develop");
    assert_eq!(state.borrow().sidecars[2].current().light.exposure, 0.5);
    assert_eq!(app.get_exposure(), 0.5, "on the panel");
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[2].current().light.exposure, 0.0);
    assert_eq!(
        state.borrow().sidecars[2].meta.rating,
        3,
        "the rating stays"
    );
    // The switch is still on for the next Cull.
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
}

/// Two frames whose edits are black and white, with the pictures of
/// those edits kept (as once a develop has landed and been saved),
/// over camera pictures in color: Cull on the camera's JPEG shows the
/// camera's picture, entered from Develop and switched to from
/// Developed Cull alike, and the develop view's stand-in, which is
/// the edit's, never goes up in its place. The other way, Developed
/// stands each frame in with its edit's picture until its develop
/// lands, not with the camera picture the mode had decoded.
#[test]
fn cull_on_the_camera_jpeg_shows_the_camera_s_picture_of_an_edited_frame() {
    use crate::versions::Key as Frame;
    let dir = crate::testing::scratch_dir("ui-cull-camera-of-edited");
    let files = vec![dir.join("a.png"), dir.join("b.png")];
    // Each of its own content, a in red.
    for (i, f) in files.iter().enumerate() {
        image::RgbImage::from_pixel(600, 400, image::Rgb([200, 40 + i as u8, 30]))
            .save(f)
            .unwrap();
    }
    let mut edit = Edit::for_picture();
    edit.bw.enabled = true;
    for f in &files {
        greycard_edit::Sidecar {
            line: greycard_edit::Line::of(edit.clone(), 0).unwrap(),
            ..greycard_edit::Sidecar::default()
        }
        .save(f)
        .unwrap();
    }
    // The edit's pictures of both, grey, kept as a develop keeps them.
    let cache: crate::worker::ThumbCache = Arc::new(std::sync::Mutex::new(Some(
        greycard_library::thumbs::Thumbs::at(
            dir.join("thumbs"),
            greycard_library::thumbs::DEFAULT_CAP,
        )
        .with_previews(
            crate::edited_pictures::BIG,
            greycard_library::thumbs::DEFAULT_PREVIEW_CAP,
        ),
    )));
    let edited = Arc::new(crate::edited_pictures::Edited::new(cache.clone()));
    edited.note_all([
        (Frame::file(files[0].clone()), true, None, None),
        (Frame::file(files[1].clone()), true, None, None),
    ]);
    let grey = |size: u32| {
        let (w, h) = (size, size * 2 / 3);
        greycard_library::thumbs::Thumb {
            width: w,
            height: h,
            rgb: vec![128; (w * h * 3) as usize],
        }
    };
    let made = crate::edited_pictures::Made {
        big: grey(crate::edited_pictures::BIG),
        thumbs: crate::grid::MADE.iter().map(|&s| (s, grey(s))).collect(),
    };
    for f in &files {
        let hash = greycard_library::hash_file(f).unwrap();
        edited
            .store_reduced(
                &hash,
                edited.key_of(f, &edit),
                &made,
                &edited
                    .mark(
                        &hash,
                        edited.key_of(f, &edit),
                        crate::edited_pictures::REDUCED_RECIPE,
                    )
                    .unwrap(),
            )
            .unwrap();
    }
    let previews = Arc::new(crate::previews::Previews::new(cache).with_edited(edited));

    let app = window(files.len());
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = opened_with_sidecars(&app, &files);
    {
        let mut st = state.borrow_mut();
        st.current = None;
        st.culling.prefetch.set_previews(previews.clone());
    }
    let generation = |state: &Rc<Shared>| state.borrow().develop.generation;
    let picture = || crate::worker::SourceKind::Picture {
        space: "sRGB".into(),
        bits: 8,
    };
    let develop = |app: &App| {
        crate::panel::deliver::deliver(app, opened(generation(&state), picture()));
        let developed = developed_as(
            generation(&state),
            (600, 400),
            0,
            crate::finish::Source::Display,
        );
        crate::panel::deliver::deliver(app, developed);
        draw(app, &state);
    };
    // The decode threads' work, here: every picture of `file` the
    // loupe asked for, delivered.
    let decode_asked = |app: &App, file: usize| {
        let asked = state.borrow().culling.prefetch.asked();
        let wants: Vec<_> = asked.into_iter().filter(|w| w.file == file).collect();
        assert!(!wants.is_empty(), "{file}'s picture asked for");
        for want in wants {
            let got = std::cell::RefCell::new(Vec::new());
            cull::fetch(&want, Some(&previews), &|l| got.borrow_mut().push(l));
            for loaded in got.into_inner() {
                deliver_preview(app, loaded);
            }
        }
    };
    // What the loupe draws of a: where it came from, and its red
    // against its blue.
    let shown = |state: &Rc<Shared>| {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().expect("Cull on the camera's JPEG");
        let p = cull.cache.best(0).expect("a picture of a");
        let px = p.rgba.as_chunks::<4>().0;
        let mean = |k: usize| px.iter().map(|q| q[k] as f64).sum::<f64>() / px.len() as f64;
        (p.origin(), mean(0) - mean(2))
    };

    // a opens in Develop and its develop lands.
    app.invoke_select(0);
    assert_eq!(seen(&app, &state), Seen::Develop);
    develop(&app);
    // Cull, on the camera's JPEG, b decoded ahead.
    app.invoke_cull_asked();
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    decode_asked(&app, 0);
    decode_asked(&app, 1);
    let (from, warmth) = shown(&state);
    assert_eq!(from, cull::Origin::Camera, "the camera's picture");
    assert!(warmth > 100.0, "in color: {warmth:.0}");

    // Developed: until a's develop lands it stands in with the
    // picture of its edit, the camera's up only until that is read,
    // and b's camera picture is not kept to stand in with.
    let stand_in = |state: &Rc<Shared>, file: usize| {
        let st = state.borrow();
        assert_eq!(standing_in(&st), Some(file), "a stand-in up");
        let hold = st.culling.hold.as_ref().expect("the hold");
        hold.cache.get(file).map(|p| p.origin())
    };
    app.invoke_cull_source_asked(true);
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    assert_eq!(stand_in(&state, 0), Some(cull::Origin::Camera));
    assert!(
        state
            .borrow()
            .culling
            .hold
            .as_ref()
            .unwrap()
            .cache
            .get(1)
            .is_none(),
        "b's camera picture let go"
    );
    decode_asked(&app, 0);
    assert_eq!(stand_in(&state, 0), Some(cull::Origin::Edit));
    develop(&app);

    // Camera JPEG again.
    app.invoke_cull_source_asked(false);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    decode_asked(&app, 0);
    let (from, warmth) = shown(&state);
    assert_eq!(from, cull::Origin::Camera, "the camera's picture again");
    assert!(warmth > 100.0, "in color: {warmth:.0}");

    // The develop view's stand-in for a is the edit's picture, and
    // one still on its way when Cull came does not go up there.
    let stand_in = cull::Want::of_file(0, files[0].clone(), 1024);
    let got = std::cell::RefCell::new(Vec::new());
    cull::fetch(&stand_in, Some(&previews), &|l| got.borrow_mut().push(l));
    let got = got.into_inner();
    assert!(
        matches!(&got[..], [cull::Loaded::Ok { preview, .. }] if preview.edited),
        "the stand-in is the edit's"
    );
    for loaded in got {
        deliver_preview(&app, loaded);
    }
    assert_eq!(shown(&state).0, cull::Origin::Camera, "still the camera's");
    crate::testing::remove_scratch(state, &dir);
}

/// Into culling with the repair tool in hand: the tool is put down
/// and its hint, with its Esc, goes off the status line.
#[test]
fn culling_entered_with_a_repair_in_hand_drops_its_hint() {
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    app.invoke_select(0);
    app.invoke_retouch_toggled("Clone".into());
    assert_eq!(app.get_status(), crate::panel::retouch::retouch_hint());
    enter_cull(&mut state.borrow_mut(), &app, 1);
    assert_eq!(app.get_retouch_mode(), "");
    assert_eq!(app.get_status(), "");
}

/// Move back of the frame on screen: its file moves out of the list
/// (and back again in the bookkeeping), and the frame chosen after
/// it starts a visit of its own, with no earlier path, no open again
/// due, and no open but its own.
#[test]
fn move_back_of_the_frame_on_screen_leaves_no_move_behind() {
    let (dir, _shoot, files) = shoot_with_rejects("on-screen");
    let app = window(files.len());
    let (state, worker) = opened_with_sidecars(&app, &files);
    app.invoke_select(1);
    app.invoke_move_back_asked();
    {
        let st = state.borrow();
        assert!(!st.files.contains(&files[1]));
        assert!(st.develop.moved_from.is_none());
        assert!(!st.develop.reopen_due);
        let on_screen = st.current.and_then(|c| st.path_at(c)).cloned();
        if let Some((_, (sent, _))) = &st.develop.open_sent {
            assert_eq!(Some(sent), on_screen.as_ref());
        }
    }
    drop(state);
    drop(worker);
    crate::testing::remove_dir_retry(&dir);
}

/// A camera picture of a frame in the loupe's cache, `source` its
/// size as the file's tag turns it, with its focus point told. Out
/// of Cull, it is the picture standing in for the frame's develop.
pub(crate) fn focus_frame(
    st: &mut State,
    file: usize,
    source: (u32, u32),
    point: Option<(
        greycard_core::raw::FocusPoint,
        greycard_core::raw::Orientation,
    )>,
) {
    let preview = Arc::new(cull::Preview::new(8, 6, vec![0; 192], source, false));
    if st.culling.cull.is_none() {
        let generation = st.develop.generation;
        let hold = st
            .culling
            .hold
            .get_or_insert_with(|| Cull::new("".into(), 2048));
        hold.cache.insert(file, preview);
        st.culling.placeholder = Some(placeholder::Wait::in_hand(file, generation));
        crate::focus_points::tell(&st.path_of(file).clone(), point);
        return;
    }
    let cull = st.culling.cull.as_mut().expect("culling");
    cull.cache.insert(file, preview);
    crate::focus_points::tell(&st.path_of(file).clone(), point);
}

fn near(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5
}

/// In Cull, from the camera's JPEG: Space and Z from fit go to each
/// frame's own point as the frames are stepped through, through the
/// file's tag, the frame's quarter turns, and its mirror, and never
/// through the edit's crop or straightening, which the camera's
/// picture is not drawn by; a frame with no point zooms about the
/// middle as before.
#[test]
fn the_zoom_key_in_cull_goes_to_each_frames_own_point() {
    use greycard_core::raw::{FocusPoint, Orientation};
    let app = window(5);
    let names = (0..5).map(|i| format!("/nowhere/focus-cull/IMG_{i:04}.CR3").into());
    let (state, _worker) = state_for(&app, names.collect());
    app.invoke_select(0);
    {
        let mut st = state.borrow_mut();
        enter_cull(&mut st, &app, 1);
    }
    // Right of and above the middle of the sensor.
    let point = FocusPoint {
        area: [0.7, 0.2, 0.1, 0.1],
        aspect: 1.5,
    };
    {
        let mut st = state.borrow_mut();
        // A landscape frame; a portrait one, turned by its tag; one
        // the user turned a quarter; one mirrored and cropped and
        // straightened in its edit; and one with no point.
        focus_frame(&mut st, 0, (6000, 4000), Some((point, Orientation::Normal)));
        focus_frame(
            &mut st,
            1,
            (4000, 6000),
            Some((point, Orientation::Rotate270)),
        );
        focus_frame(&mut st, 2, (6000, 4000), Some((point, Orientation::Normal)));
        st.sidecars[2].turn = 1;
        focus_frame(&mut st, 3, (6000, 4000), Some((point, Orientation::Normal)));
        {
            let mut e = st.sidecars[3].current().clone();
            {
                let g = &mut e.geometry;
                g.flip = true;
                g.angle = 4.0;
                g.crop = Some(greycard_edit::geometry::Crop {
                    x: 0.5,
                    y: 0.0,
                    w: 0.5,
                    h: 1.0,
                });
            }
            st.sidecars[3].record(e);
        }
        focus_frame(&mut st, 4, (6000, 4000), None);
    }
    let expected = [
        Some((4500.0, 1000.0)),
        // (u, v) to (v, 1 - u) on the 4000 by 6000 picture.
        Some((1000.0, 1500.0)),
        // A quarter clockwise on screen: (u, v) to (1 - v, u).
        Some((3000.0, 4500.0)),
        // Mirrored left to right, crop and angle not counted.
        Some((1500.0, 1000.0)),
        None,
    ];
    for level in [1.0, 3.0] {
        for (file, want) in expected.iter().enumerate() {
            app.invoke_select(file as i32);
            let middle = {
                let mut st = state.borrow_mut();
                st.develop.zoom = 0.0;
                st.develop.center = (1234.0, 567.0);
                st.develop.center
            };
            app.invoke_zoom_key(level);
            let st = state.borrow();
            assert_eq!(st.develop.zoom, level, "frame {file}");
            let at = st.develop.center;
            match want {
                Some(w) => assert!(near(at, *w), "frame {file} at {level}: {at:?}"),
                None => assert!(near(at, middle), "frame {file}: {at:?}"),
            }
        }
    }
}

/// Waits for the head read of `path` off the window's thread.
fn read_landed(path: &Path) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while crate::focus_points::known(path).is_none() {
        assert!(
            std::time::Instant::now() < until,
            "the head read never came"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// A Cull window on `names` written in a scratch folder, each with
/// its bytes, the loupe on the first frame.
fn cull_on_files(
    what: &str,
    files: &[&[u8]],
) -> (
    App,
    Rc<Shared>,
    Rc<crate::worker::Worker>,
    crate::testing::Scratch,
) {
    let dir = crate::testing::scratch_dir(what);
    let names: Vec<PathBuf> = files
        .iter()
        .enumerate()
        .map(|(i, bytes)| {
            let path = dir.join(format!("IMG_{i:04}.CR3"));
            std::fs::write(&path, bytes).unwrap();
            path
        })
        .collect();
    let app = window(files.len());
    let (state, worker) = state_for(&app, names);
    app.invoke_select(0);
    enter_cull(&mut state.borrow_mut(), &app, 1);
    (app, state, worker, dir)
}

const SEED: &[u8] = include_bytes!("../../../../../fuzz/corpus/focus_point/seed-cr3-two-in-focus");

/// In Cull, a frame whose picture came from the local previews has
/// its file's head read when the key is pressed, off the window's
/// thread; the point coming in takes the key's untouched zoom there,
/// and leaves a panned one be. The seed's point, turned by its tag
/// (Rotate270), is at (2400, 3900) of the 4000 by 6000 picture.
#[test]
fn a_point_read_late_in_cull_takes_an_untouched_key_zoom_there() {
    let (app, state, _worker, dir) = cull_on_files("focus-late", &[SEED, SEED]);
    for (file, panned) in [(0, false), (1, true)] {
        app.invoke_select(file as i32);
        let path = {
            let mut st = state.borrow_mut();
            let preview = Arc::new(cull::Preview::new(8, 6, vec![0; 192], (4000, 6000), false));
            st.culling
                .cull
                .as_mut()
                .unwrap()
                .cache
                .insert(file, preview);
            st.develop.image_size = (4000, 6000);
            st.develop.zoom = 0.0;
            st.develop.center = (2000.0, 3000.0);
            st.path_of(file).clone()
        };
        assert!(crate::focus_points::known(&path).is_none());
        app.invoke_zoom_key(1.0);
        assert_eq!(state.borrow().develop.center, (2000.0, 3000.0));
        assert!(state.borrow().develop.focus_pending.is_some());
        if panned {
            state.borrow_mut().develop.center = (1000.0, 3000.0);
        }
        read_landed(&path);
        let mut st = state.borrow_mut();
        crate::panel::viewport::focus_arrived(&mut st, &app);
        let want = if panned {
            (1000.0, 3000.0)
        } else {
            (2400.0, 3900.0)
        };
        assert!(near(st.develop.center, want), "{:?}", st.develop.center);
        assert!(st.develop.focus_pending.is_none());
    }
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A head read that finds no point answers the press: the wait is
/// dropped and the view stays about the middle. Leaving Cull drops
/// a wait made in it, and Compare waits the same way.
#[test]
fn a_wait_in_cull_ends_with_its_answer_a_mode_switch_or_never_starts() {
    let not_a_raw: &[u8] = b"not a raw at all";
    let (app, state, _worker, dir) = cull_on_files("focus-answered", &[not_a_raw, SEED, SEED]);
    let pending = || state.borrow().develop.focus_pending.clone();
    let at_fit = |file: usize, in_hand: bool| {
        let mut st = state.borrow_mut();
        if in_hand {
            let preview = Arc::new(cull::Preview::new(8, 6, vec![0; 192], (6000, 4000), false));
            st.culling
                .cull
                .as_mut()
                .unwrap()
                .cache
                .insert(file, preview);
        }
        st.develop.image_size = (6000, 4000);
        st.develop.zoom = 0.0;
        st.develop.center = (3000.0, 2000.0);
        st.path_of(file).clone()
    };

    // No point in the file: answered, dropped, about the middle.
    let path = at_fit(0, true);
    app.invoke_zoom_key(1.0);
    assert!(pending().is_some());
    read_landed(&path);
    {
        let mut st = state.borrow_mut();
        crate::panel::viewport::focus_arrived(&mut st, &app);
        assert!(st.develop.focus_pending.is_none());
        assert_eq!(st.develop.center, (3000.0, 2000.0));
    }
    // Pressed again, the answer known: no wait at all.
    state.borrow_mut().develop.zoom = 0.0;
    app.invoke_zoom_key(1.0);
    assert!(pending().is_none());

    // A wait made in Cull, its picture not in hand, and Cull left.
    app.invoke_select(1);
    at_fit(1, false);
    app.invoke_zoom_key(1.0);
    assert!(pending().is_some_and(|p| p.culling));
    {
        let mut st = state.borrow_mut();
        let left = st.culling.cull.take();
        crate::panel::viewport::focus_arrived(&mut st, &app);
        assert!(st.develop.focus_pending.is_none(), "dropped on leaving");
        st.culling.cull = left;
    }

    // Compare waits for the active frame's focus point.
    app.invoke_select(2);
    at_fit(2, false);
    state.borrow_mut().culling.cull.as_mut().unwrap().compare = 2;
    app.invoke_zoom_key(1.0);
    assert!(pending().is_some());
    state.borrow_mut().culling.cull.as_mut().unwrap().compare = 1;
    // Let the reads started here land before the folder goes.
    read_landed(&state.borrow().path_of(1).clone());
    read_landed(&state.borrow().path_of(2).clone());
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// In Compare, Space and Z zoom to the active frame's focus point on
/// both Camera JPEG and Developed (when uncropped).
#[test]
fn in_compare_the_zoom_key_finds_the_open_frames_focus_point() {
    let app = window(4);
    let names = (0..4).map(|i| format!("/nowhere/focus-compare/P{i:04}.NEF").into());
    let (state, _worker) = state_for(&app, names.collect());
    let mut st = state.borrow_mut();
    st.current = Some(1);
    enter_cull(&mut st, &app, 2);
    focus_frame(&mut st, 1, (6000, 4000), focused_at([0.7, 0.2, 0.1, 0.1]));
    lay_out_current(&mut st, &app, 1, false);
    let c = crate::panel::viewport::focus_target(&st, &app).unwrap();
    assert!(near(c, (4500.0, 1000.0)), "the camera's picture: {c:?}");

    // Developed preview: 2048 px copy of a 6000 px frame.
    st.culling.show_developed = true;
    cull_refresh(&mut st);
    let mut edit = cull::Preview::new(8, 6, vec![0; 192], (2048, 1365), false);
    edit.edited = true;
    edit.frame = Some((6000, 4000));
    let cull = st.culling.cull.as_mut().unwrap();
    cull.cache.insert(1, Arc::new(edit));
    st.develop.image_size = (0, 0);
    lay_out_current(&mut st, &app, 1, false);
    assert_eq!(st.develop.image_size, (6000, 4000));
    let c = crate::panel::viewport::focus_target(&st, &app).unwrap();
    assert!(near(c, (4500.0, 1000.0)), "the edit's picture: {c:?}");

    let mut cropped = st.line(1).unwrap().current().clone();
    cropped.geometry.crop = Some(greycard_edit::geometry::Crop {
        x: 0.0,
        y: 0.0,
        w: 0.5,
        h: 0.5,
    });
    st.line_mut(1).unwrap().record(cropped);
    assert_eq!(crate::panel::viewport::focus_target(&st, &app), None);
}

/// Clicking an unselected tile in Compare selects it. Clicking the
/// active tile's picture toggles click-to-zoom at that point.
#[test]
fn a_click_on_the_open_frame_in_compare_zooms_there_and_back() {
    let app = window(4);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    crate::testing::settle(&app);
    let (state, _worker) = state_for(&app, folder(4));
    app.invoke_select(1);
    let (vw, vh) = (app.get_view_width() as u32, app.get_view_height() as u32);
    let (open, other) = {
        let mut st = state.borrow_mut();
        enter_cull(&mut st, &app, 2);
        for file in 0..4 {
            focus_frame(&mut st, file, (6000, 4000), None);
        }
        lay_out_current(&mut st, &app, 1, false);
        let rows = st.culling.cull.as_ref().unwrap().rows(&st.views.shown);
        let rects = cull::tile_rects(vw, vh, rows.len());
        let middle = |k: usize| {
            let (x, y, w, h) = rects[k];
            ((x + w / 2) as f32, (y + h / 2) as f32)
        };
        let k = rows.iter().position(|&r| st.views.shown[r] == 1).unwrap();
        (middle(k), middle(1 - k))
    };
    app.set_click_zoom(2.0);
    let scale = app.window().scale_factor();
    let click = |(x, y): (f32, f32)| app.invoke_toggle_zoom(x / scale, y / scale);

    // Upper-left of the active tile's picture.
    click((open.0 - 40.0, open.1 - 20.0));
    let (zoom, (cx, cy)) = view_of(&state);
    assert_eq!(zoom, 2.0);
    assert!(cx < 3000.0 && cy < 2000.0, "toward the click: {cx}, {cy}");
    assert_eq!(state.borrow().current, Some(1));
    click(open);
    assert_eq!(view_of(&state).0, 0.0, "back to the fit");

    // Clicking the other tile selects it without zooming.
    click(other);
    assert_ne!(state.borrow().current, Some(1));
    assert_eq!(view_of(&state).0, 0.0);
}

/// Side by side on Developed, a tile zoomed in is the one that shows
/// the camera's full picture. A tile held at its fit with Shift keeps
/// its developed picture, and a view zoomed out past the fit asks for
/// no full picture at all.
#[test]
fn only_the_tiles_zoomed_in_take_the_cameras_full_picture() {
    let app = window(4);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(4));
    let mut st = state.borrow_mut();
    st.current = Some(1);
    st.culling.show_developed = true;
    enter_cull(&mut st, &app, 2);
    let tiles = developed_tiles(&st);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    for &t in &tiles {
        let mut edit = cull::Preview::new(8, 6, vec![0; 192], (2048, 1365), false);
        edit.edited = true;
        edit.frame = Some((6000, 4000));
        let cull = st.culling.cull.as_mut().unwrap();
        cull.cache.insert(t, Arc::new(edit));
    }
    let plan = |st: &mut State, zoom: f32| {
        st.develop.zoom = zoom;
        let current = lay_out_current(st, &app, 1, false);
        let rows = st.culling.cull.as_ref().unwrap().rows(&st.views.shown);
        let rects = cull::tile_rects(1400, 900, rows.len().max(1));
        plan_tiles(st, &app, 1, current, &rows, &rects, [0.0; 3]);
        let cull = st.culling.cull.as_ref().unwrap();
        let mut whole = cull.whole(1, &st.views.shown);
        whole.sort_unstable();
        whole
    };
    let mut both = tiles.clone();
    both.sort_unstable();
    assert_eq!(plan(&mut st, 1.0), both, "both zoomed to 1:1");
    // The other tile let go with Shift at its fit.
    st.culling
        .cull
        .as_mut()
        .unwrap()
        .held_views
        .insert(other, (HeldZoom::Fit, (0.5, 0.5)));
    assert_eq!(plan(&mut st, 1.0), vec![1], "the open frame alone");
    st.culling.cull.as_mut().unwrap().held_views.clear();
    // Zoomed out past the fit: smaller than the tile, no full picture.
    assert_eq!(plan(&mut st, 0.02), Vec::<usize>::new(), "past the fit");
    // A full copy that landed for a tile no longer zoomed in is let go.
    let full = cull::Preview::new(16, 12, vec![0; 768], (6000, 4000), true);
    let cull = st.culling.cull.as_mut().unwrap();
    cull.cache.insert(1, Arc::new(full));
    assert!(plan(&mut st, 0.02).is_empty());
    assert!(st.culling.cull.as_ref().unwrap().cache.full(1).is_none());
}

/// A developed copy of `source` pixels for `file`, of a frame of `frame`
/// when it says.
fn developed_copy(st: &mut State, file: usize, source: (u32, u32), frame: Option<(u32, u32)>) {
    let mut edit = cull::Preview::new(8, 6, vec![0; 192], source, false);
    edit.edited = true;
    edit.frame = frame;
    let cull = st.culling.cull.as_mut().unwrap();
    cull.cache.insert(file, Arc::new(edit));
}

/// The camera's full picture of `file`, of `source` pixels, landed.
fn full_copy(st: &mut State, file: usize, source: (u32, u32)) {
    let full = cull::Preview::new(16, 12, vec![0; 768], source, true);
    let cull = st.culling.cull.as_mut().unwrap();
    cull.cache.insert(file, Arc::new(full));
}

/// The view laid out and its tiles planned, as a draw does: the frames
/// whose full pictures it wants, in order of number, and each tile's
/// width on screen.
fn drawn(st: &mut State, app: &App) -> (Vec<usize>, Vec<f32>) {
    let view = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    let c = st.current.unwrap();
    let current = lay_out_current(st, app, c, false);
    let rows = st.culling.cull.as_ref().unwrap().rows(&st.views.shown);
    let rects = cull::tile_rects(view.0, view.1, rows.len().max(1));
    follow_view(st, app, c, current.map(|(_, full)| full), &rows, &rects);
    let planned = plan_tiles(st, app, c, current, &rows, &rects, [0.0; 3]);
    let widths = planned
        .iter()
        .flatten()
        .map(|(view, _)| view.zoom * view.plane.0)
        .collect();
    let mut whole = st.culling.cull.as_ref().unwrap().whole(c, &st.views.shown);
    whole.sort_unstable();
    (whole, widths)
}

/// The view at `zoom`, chosen by the wheel on the open frame when
/// `free`, else a level.
fn zoomed(st: &mut State, zoom: f32, free: bool) {
    st.develop.zoom = zoom;
    st.develop.zoom_free = free;
    st.develop.placed = st.current.and_then(|c| st.key_of(c));
}

/// The camera's full picture taking the place of a developed tile at a
/// zoom leaves the view where it was. The developed copy is drawn as
/// the frame it is of, so the zoom and the place are the same numbers
/// on both. A copy that does not say its frame keeps its place, and 1:1
/// stays 1:1, now of the camera's picture; a free zoom keeps its scale
/// on screen.
#[test]
fn the_cameras_full_picture_takes_a_zoomed_tiles_place_without_a_jump() {
    for frame in [Some((6000, 4000)), None] {
        for (zoom, free) in [(1.0, false), (2.0, false), (0.7, true)] {
            let said = format!("{frame:?} at {zoom}");
            let (app, state, _worker, _) = compare_developed(2);
            let mut st = state.borrow_mut();
            developed_copy(&mut st, 1, (2048, 1365), frame);
            drawn(&mut st, &app);
            let (w, h) = st.develop.image_size;
            assert_eq!((w, h), frame.unwrap_or((2048, 1365)));
            zoomed(&mut st, zoom, free);
            st.develop.center = (w as f32 * 0.25, h as f32 * 0.75);
            drawn(&mut st, &app);
            full_copy(&mut st, 1, (6000, 4000));
            drawn(&mut st, &app);
            assert_eq!(st.develop.image_size, (6000, 4000), "{said}");
            let (cx, cy) = st.develop.center;
            assert!(
                (cx / 6000.0 - 0.25).abs() < 1e-3 && (cy / 4000.0 - 0.75).abs() < 1e-3,
                "{said}: {cx} {cy}"
            );
            if free {
                // The picture's size on screen: the zoom times its width.
                let on_screen = st.develop.zoom * 6000.0;
                assert!(
                    (on_screen - w as f32 * zoom).abs() < 1.0,
                    "{said}: {on_screen}"
                );
            } else {
                assert_eq!(st.develop.zoom, zoom, "{said}: the level stays");
            }
        }
    }
}

/// 1:1 on a crop of another shape is 1:1 of the camera's picture once
/// that lands, and the tile that follows it keeps its size on screen.
#[test]
fn one_to_one_on_a_crop_stays_so_and_does_not_shrink_the_others() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let mut st = state.borrow_mut();
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    developed_copy(&mut st, 1, (2048, 2048), None);
    developed_copy(&mut st, other, (2048, 1365), Some((6000, 4000)));
    drawn(&mut st, &app);
    zoomed(&mut st, 1.0, false);
    let k = tiles.iter().position(|&t| t == other).unwrap();
    let before = drawn(&mut st, &app).1[k];
    full_copy(&mut st, 1, (6000, 4000));
    let after = drawn(&mut st, &app).1[k];
    assert_eq!(st.develop.zoom, 1.0);
    assert!((before - after).abs() < 1.0, "{before} then {after}");
}

/// A tile let go with Shift keeps its own zoom when the open frame's
/// free zoom is taken into the pixels of the picture that lands.
#[test]
fn a_tile_let_go_keeps_its_zoom_as_the_open_ones_full_picture_lands() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let mut st = state.borrow_mut();
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    developed_copy(&mut st, 1, (2048, 1365), None);
    developed_copy(&mut st, other, (2048, 1365), Some((6000, 4000)));
    drawn(&mut st, &app);
    zoomed(&mut st, 0.9, true);
    drawn(&mut st, &app);
    let held = |st: &mut State| {
        let cull = st.culling.cull.as_mut().unwrap();
        let held = (HeldZoom::Free(1.3), (0.5, 0.5));
        cull.held_views.entry(other).or_insert(held).0
    };
    held(&mut st);
    drawn(&mut st, &app);
    full_copy(&mut st, 1, (6000, 4000));
    drawn(&mut st, &app);
    assert!((st.develop.zoom - 0.9 * 2048.0 / 6000.0).abs() < 1e-3);
    assert_eq!(held(&mut st), HeldZoom::Free(1.3));
}

/// The Loupe on a network share shows the small local preview first:
/// 1:1 chosen on it is 1:1 of the camera's picture that follows, and a
/// free zoom carried from the frame before keeps its number, or each
/// frame stepped to would be smaller than the last.
#[test]
fn the_loupes_zoom_comes_through_a_smaller_local_preview() {
    for (zoom, free) in [(1.0, false), (0.5, true)] {
        let (app, state, _worker, _) = compare_developed(1);
        let mut st = state.borrow_mut();
        let small = cull::Preview::new(8, 6, vec![0; 192], (2048, 1365), false);
        let camera = cull::Preview::new(8, 6, vec![0; 192], (6000, 4000), false);
        let put = |st: &mut State, p: cull::Preview| {
            let cull = st.culling.cull.as_mut().unwrap();
            cull.cache.insert(1, Arc::new(p));
        };
        zoomed(&mut st, zoom, free);
        if free {
            st.develop.placed = None;
        }
        put(&mut st, small);
        drawn(&mut st, &app);
        put(&mut st, camera);
        drawn(&mut st, &app);
        assert_eq!(st.develop.image_size, (6000, 4000));
        assert_eq!(st.develop.zoom, zoom, "free {free}");
    }
}

/// The camera's picture landing while the view still glides to 1:1
/// does not end the glide part way: it goes on from the same size on
/// screen, and ends at 1:1.
#[test]
fn a_picture_landing_during_a_glide_leaves_it_ending_at_one_to_one() {
    use crate::panel::viewport::{GLIDES, glide_step_at};
    let (app, state, _worker, _) = compare_developed(2);
    {
        let mut st = state.borrow_mut();
        developed_copy(&mut st, 1, (2048, 1365), None);
        drawn(&mut st, &app);
    }
    GLIDES.with(|g| g.set(true));
    app.invoke_zoom_to(1.0, 100.0, 100.0);
    GLIDES.with(|g| g.set(false));
    let mut st = state.borrow_mut();
    let started = st.develop.zoom_glide.expect("gliding").started;
    glide_step_at(&mut st, &app, started + crate::zoom::GLIDE / 2);
    assert_eq!(drawn(&mut st, &app).0, vec![1], "asked for as it starts");
    let before = st.develop.zoom * 2048.0;
    full_copy(&mut st, 1, (6000, 4000));
    assert_eq!(drawn(&mut st, &app).0, vec![1], "and kept");
    let after = st.develop.zoom * 6000.0;
    assert!((before - after).abs() < 1.0, "{before} then {after}");
    let started = st.develop.zoom_glide.expect("still gliding").started;
    glide_step_at(&mut st, &app, started + crate::zoom::GLIDE);
    assert_eq!(st.develop.zoom, 1.0);
}

/// The frames zoomed in are the same whichever copy is up, so a full
/// picture that lands is kept and not asked for again: a square crop of
/// a wide frame just past its fit, and a camera whose full JPEG is
/// smaller than the frame.
#[test]
fn a_full_picture_that_lands_is_kept_whatever_its_shape() {
    for free in [true, false] {
        for (copy, frame, full) in [
            ((2048, 2048), None, (6000, 4000)),
            ((2048, 1365), Some((6000, 4000)), (1620, 1080)),
        ] {
            for past in [1.05, 1.2, 1.45, 2.5] {
                let said = format!("{copy:?} to {full:?} at {past} fits, free {free}");
                let (app, state, _worker, _) = compare_developed(4);
                let mut st = state.borrow_mut();
                developed_copy(&mut st, 1, copy, frame);
                drawn(&mut st, &app);
                let (w, h) = st.develop.image_size;
                let (vw, vh) = (app.get_view_width() as u32, app.get_view_height() as u32);
                let (_, _, rw, rh) = cull::tile_rects(vw, vh, 4)[0];
                let fit = (rw as f32 / w as f32).min(rh as f32 / h as f32);
                zoomed(&mut st, fit * past, free);
                assert!(drawn(&mut st, &app).0.contains(&1), "{said}: asked");
                full_copy(&mut st, 1, full);
                for _ in 0..3 {
                    assert!(drawn(&mut st, &app).0.contains(&1), "{said}: wanted");
                    let cull = st.culling.cull.as_ref().unwrap();
                    assert!(cull.cache.full(1).is_some(), "{said}: kept");
                }
            }
        }
    }
}

/// Four up with only two frames shown draws two tiles side by side, not
/// quarters: a portrait's wide crop wheeled in keeps the full picture
/// that lands, at the zoom it was.
#[test]
fn four_up_with_two_frames_keeps_the_full_picture_that_lands() {
    let app = window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(2));
    app.invoke_select(1);
    {
        let mut st = state.borrow_mut();
        st.culling.show_developed = true;
        enter_cull(&mut st, &app, 4);
    }
    crate::testing::settle(&app);
    for clicks in 1..5 {
        app.invoke_reset_view();
        {
            let mut st = state.borrow_mut();
            assert_eq!(developed_tiles(&st).len(), 2);
            drawn(&mut st, &app);
            developed_copy(&mut st, 1, (2048, 1152), None);
            drawn(&mut st, &app);
        }
        for _ in 0..clicks {
            wheel(&app, 1.25);
        }
        let mut st = state.borrow_mut();
        assert!(drawn(&mut st, &app).0.contains(&1), "{clicks}: asked");
        full_copy(&mut st, 1, (4000, 6000));
        for _ in 0..3 {
            assert!(drawn(&mut st, &app).0.contains(&1), "{clicks}: wanted");
            let cull = st.culling.cull.as_ref().unwrap();
            assert!(cull.cache.full(1).is_some(), "{clicks}: kept");
        }
    }
}

/// A wheel's click over the middle of the view.
fn wheel(app: &App, factor: f32) {
    let scale = app.window().scale_factor();
    app.invoke_zoom(
        factor,
        app.get_view_width() as f32 / 4.0 / scale,
        app.get_view_height() as f32 / 2.0 / scale,
    );
}

/// Each tile's height or width on screen over its room's, whichever is
/// nearer it: 1 at the fit.
fn filled(st: &mut State, app: &App) -> Vec<f32> {
    let c = st.current.unwrap();
    let current = lay_out_current(st, app, c, false);
    let rows = st.culling.cull.as_ref().unwrap().rows(&st.views.shown);
    let view = (app.get_view_width() as u32, app.get_view_height() as u32);
    let rects = cull::tile_rects(view.0, view.1, rows.len());
    follow_view(st, app, c, current.map(|(_, full)| full), &rows, &rects);
    plan_tiles(st, app, c, current, &rows, &rects, [0.0; 3])
        .iter()
        .flatten()
        .zip(&rects)
        .map(|((view, size), rect)| {
            // The copies are a few pixels, only nearly of their shape.
            let w = view.zoom * view.plane.0;
            let h = w * size.1 as f32 / size.0 as f32;
            (w / rect.2 as f32).max(h / rect.3 as f32)
        })
        .collect()
}

fn near_fills(got: &[f32], want: &[f32], said: &str) {
    assert_eq!(got.len(), want.len(), "{said}");
    assert!(
        got.iter()
            .zip(want)
            .all(|(a, b)| (a / b - 1.0).abs() < 0.01),
        "{said}: {got:?} for {want:?}"
    );
}

/// A crop beside an uncropped frame, whichever is open: the wheel zooms
/// both by as much from their fits, both want their full pictures, and
/// neither moves as either's lands, nor as the other is opened.
#[test]
fn a_wheel_zooms_a_crop_and_its_neighbor_alike() {
    for open_is_crop in [false, true] {
        for lands in [[true, false], [false, true]] {
            let said = format!("crop open {open_is_crop}, {lands:?}");
            let (app, state, _worker, tiles) = compare_developed(2);
            let other = *tiles.iter().find(|&&t| t != 1).unwrap();
            let (crop, plain) = if open_is_crop { (1, other) } else { (other, 1) };
            {
                let mut st = state.borrow_mut();
                developed_copy(&mut st, crop, (2048, 2048), None);
                developed_copy(&mut st, plain, (2048, 1365), Some((6000, 4000)));
                near_fills(&filled(&mut st, &app), &[1.0, 1.0], &said);
            }
            wheel(&app, 1.1);
            {
                let mut st = state.borrow_mut();
                near_fills(&filled(&mut st, &app), &[1.1, 1.1], &said);
                let mut both = tiles.clone();
                both.sort_unstable();
                assert_eq!(drawn(&mut st, &app).0, both, "{said}: both wanted");
                // One lands, then the other.
                for open in lands {
                    let t = if open { 1 } else { other };
                    full_copy(&mut st, t, (6000, 4000));
                    near_fills(&filled(&mut st, &app), &[1.1, 1.1], &said);
                    assert_eq!(drawn(&mut st, &app).0, both, "{said}: still wanted");
                }
            }
            wheel(&app, 1.25);
            let mut st = state.borrow_mut();
            near_fills(&filled(&mut st, &app), &[1.375, 1.375], &said);
        }
    }
}

/// A crop wheeled in, then its neighbor opened before any full picture
/// lands: nothing moves, then or as they land.
#[test]
fn opening_the_neighbor_of_a_wheeled_crop_moves_nothing() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    {
        let mut st = state.borrow_mut();
        developed_copy(&mut st, 1, (2048, 2048), None);
        developed_copy(&mut st, other, (2048, 1365), Some((6000, 4000)));
        filled(&mut st, &app);
    }
    wheel(&app, 1.25);
    wheel(&app, 1.25);
    let mut st = state.borrow_mut();
    let before = filled(&mut st, &app);
    near_fills(&before, &[1.5625, 1.5625], "wheeled");
    st.current = Some(other);
    near_fills(&filled(&mut st, &app), &before, "opened");
    full_copy(&mut st, 1, (6000, 4000));
    near_fills(&filled(&mut st, &app), &before, "the crop's landed");
    full_copy(&mut st, other, (6000, 4000));
    near_fills(&filled(&mut st, &app), &before, "the neighbor's landed");
}

/// A developed copy of a crop whose file says its frame is `whole`.
fn crop_copy(st: &mut State, file: usize, source: (u32, u32), whole: (u32, u32)) {
    let mut edit = cull::Preview::new(8, 6, vec![0; 192], source, false);
    edit.edited = true;
    edit.uncropped = Some(whole);
    let cull = st.culling.cull.as_mut().unwrap();
    cull.cache.insert(file, Arc::new(edit));
}

/// At a level the crop beside, or open, is as far in as the uncropped
/// frame, before its full picture lands and after, and the neighbor
/// opened moves nothing.
#[test]
fn a_level_under_one_to_one_keeps_the_tiles_alike() {
    for (open_is_crop, count) in [(false, 2), (true, 2), (true, 4)] {
        for level in UNDER.into_iter().chain([1.0]) {
            let (app, state, _worker, tiles) = compare_developed(count);
            wide(&app);
            let other = *tiles.iter().find(|&&t| t != 1).unwrap();
            let (crop, plain) = if open_is_crop { (1, other) } else { (other, 1) };
            {
                let mut st = state.borrow_mut();
                for &t in &tiles {
                    developed_copy(&mut st, t, (2048, 1365), Some((6000, 4000)));
                }
                crop_copy(&mut st, crop, (2048, 2048), (6000, 4000));
                filled(&mut st, &app);
            }
            app.invoke_zoom_to(level, 100.0, 100.0);
            let mut st = state.borrow_mut();
            let before = filled(&mut st, &app);
            near_fills(&before, &vec![before[0]; count], "alike");
            assert!(drawn(&mut st, &app).0.contains(&crop), "wanted");
            full_copy(&mut st, crop, (6000, 4000));
            near_fills(&filled(&mut st, &app), &before, "landed");
            full_copy(&mut st, plain, (6000, 4000));
            st.current = Some(other);
            for _ in 0..2 {
                near_fills(&filled(&mut st, &app), &before, "opened");
                assert_eq!(st.develop.zoom, level);
                let cull = st.culling.cull.as_ref().unwrap();
                assert!(cull.cache.full(crop).is_some(), "kept");
            }
        }
    }
}

/// A free zoom on a crop is the same zoom in a window of another size.
#[test]
fn a_free_zoom_on_a_crop_comes_through_a_resized_window() {
    let (app, state, _worker, _) = compare_developed(2);
    {
        let mut st = state.borrow_mut();
        crop_copy(&mut st, 1, (2048, 1024), (6000, 4000));
        filled(&mut st, &app);
    }
    wheel(&app, 1.6);
    let zoom = {
        let mut st = state.borrow_mut();
        filled(&mut st, &app);
        st.develop.zoom
    };
    app.window()
        .set_size(slint::LogicalSize::new(2200.0, 700.0));
    crate::testing::settle(&app);
    let mut st = state.borrow_mut();
    filled(&mut st, &app);
    assert_eq!(st.develop.zoom, zoom);
}

/// The window wide enough that a tile's fit of a 2048 px crop is over
/// 25%.
fn wide(app: &App) {
    app.window()
        .set_size(slint::LogicalSize::new(2200.0, 1300.0));
    crate::testing::settle(app);
    assert!(app.get_view_width() > 1400, "{}", app.get_view_width());
}

/// The levels of the zoom menu under 1:1.
const UNDER: [f32; 4] = [0.25, 1.0 / 3.0, 0.5, 2.0 / 3.0];

/// At a level under 1:1 with both full pictures in, opening the crop
/// beside moves nothing and lets no full picture go.
#[test]
fn opening_a_crop_at_a_level_under_one_to_one_moves_nothing() {
    for level in UNDER {
        let (app, state, _worker, tiles) = compare_developed(2);
        wide(&app);
        let other = *tiles.iter().find(|&&t| t != 1).unwrap();
        {
            let mut st = state.borrow_mut();
            developed_copy(&mut st, 1, (2048, 1365), Some((6000, 4000)));
            developed_copy(&mut st, other, (2048, 2048), None);
            filled(&mut st, &app);
        }
        app.invoke_zoom_to(level, 100.0, 100.0);
        let mut st = state.borrow_mut();
        filled(&mut st, &app);
        full_copy(&mut st, 1, (6000, 4000));
        full_copy(&mut st, other, (6000, 4000));
        let before = filled(&mut st, &app);
        st.current = Some(other);
        for _ in 0..3 {
            near_fills(&filled(&mut st, &app), &before, "opened");
            assert_eq!(st.develop.zoom, level);
            let cull = st.culling.cull.as_ref().unwrap();
            assert!(tiles.iter().all(|&t| cull.cache.full(t).is_some()), "kept");
        }
    }
}

/// A level chosen on an open crop asks for its full picture and keeps
/// it, though on the small copy the level is under its fit.
#[test]
fn a_level_on_an_open_crop_brings_its_full_picture() {
    let (app, state, _worker, _) = compare_developed(2);
    wide(&app);
    {
        let mut st = state.borrow_mut();
        developed_copy(&mut st, 1, (2048, 2048), None);
        filled(&mut st, &app);
    }
    app.invoke_zoom_to(0.25, 100.0, 100.0);
    let mut st = state.borrow_mut();
    assert!(drawn(&mut st, &app).0.contains(&1), "asked");
    full_copy(&mut st, 1, (6000, 4000));
    for _ in 0..3 {
        assert!(drawn(&mut st, &app).0.contains(&1), "kept");
    }
    assert_eq!(
        (st.develop.zoom, st.develop.image_size),
        (0.25, (6000, 4000))
    );
}

/// A level is the same pixel scale on a portrait beside a landscape,
/// from the fit, from 1:1, and from a free zoom.
#[test]
fn a_level_is_one_pixel_scale_on_every_tile_from_anywhere() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    {
        let mut st = state.borrow_mut();
        developed_copy(&mut st, 1, (2048, 1365), Some((6000, 4000)));
        developed_copy(&mut st, other, (1365, 2048), Some((4000, 6000)));
        filled(&mut st, &app);
    }
    let k = tiles.iter().position(|&t| t == other).unwrap();
    for level in UNDER.into_iter().chain([1.0, 2.0]) {
        for from in 0..3 {
            app.invoke_reset_view();
            drawn(&mut state.borrow_mut(), &app);
            match from {
                1 => app.invoke_zoom_to(1.0, 100.0, 100.0),
                2 => wheel(&app, 1.3),
                _ => {}
            }
            drawn(&mut state.borrow_mut(), &app);
            app.invoke_zoom_to(level, 100.0, 100.0);
            let widths = drawn(&mut state.borrow_mut(), &app).1;
            assert!(
                (widths[k] / 4000.0 - level).abs() < 1e-3,
                "{level}: {widths:?}"
            );
            assert!(
                (widths[1 - k] / 6000.0 - level).abs() < 1e-3,
                "{level}: {widths:?}"
            );
        }
    }
}

/// With the actual pixels shown, the wheel's steps to whole zooms are
/// whole on every tile, and a step under them is the free wheel's.
#[test]
fn the_wheels_whole_zooms_are_whole_on_every_tile() {
    let (app, state, _worker, tiles) = compare_developed(2);
    app.set_actual_pixels(true);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    {
        let mut st = state.borrow_mut();
        developed_copy(&mut st, 1, (2048, 1365), Some((6000, 4000)));
        developed_copy(&mut st, other, (1365, 2048), Some((4000, 6000)));
        filled(&mut st, &app);
    }
    let k = tiles.iter().position(|&t| t == other).unwrap();
    let mut whole = 0;
    for _ in 0..22 {
        wheel(&app, 1.25);
        let widths = drawn(&mut state.borrow_mut(), &app).1;
        let zoom = state.borrow().develop.zoom;
        if zoom >= 2.0 {
            whole += 1;
            assert_eq!(zoom, zoom.round());
            assert!(
                (widths[k] / 4000.0 - zoom).abs() < 1e-3,
                "{zoom}: {widths:?}"
            );
        }
    }
    assert!(whole > 2);
    // Out again under them: free.
    app.invoke_zoom_to(2.0, 100.0, 100.0);
    wheel(&app, 0.8);
    assert!(state.borrow().develop.zoom_free);
}

/// Frames of two sizes at 1:1 are both at 1:1, and a wheel's click out
/// from there takes both by as much, no tile stepping aside from it.
#[test]
fn a_wheel_out_from_one_to_one_takes_every_tile_by_as_much() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    {
        let mut st = state.borrow_mut();
        developed_copy(&mut st, 1, (2048, 1365), Some((6000, 4000)));
        developed_copy(&mut st, other, (1365, 2048), Some((5504, 8256)));
        filled(&mut st, &app);
    }
    app.invoke_zoom_to(1.0, 100.0, 100.0);
    let widths = drawn(&mut state.borrow_mut(), &app).1;
    let of = |t: usize| tiles.iter().position(|&x| x == t).unwrap();
    assert!((widths[of(1)] - 6000.0).abs() < 1.0, "{widths:?}");
    assert!((widths[of(other)] - 5504.0).abs() < 1.0, "{widths:?}");
    wheel(&app, 0.8);
    let out = drawn(&mut state.borrow_mut(), &app).1;
    for (a, b) in out.iter().zip(&widths) {
        assert!((a / b - 0.8).abs() < 1e-3, "{out:?} from {widths:?}");
    }
}

/// The glide to 1:1 starts with every tile at its own fit and ends with
/// every tile at 1:1.
#[test]
fn a_glide_to_one_to_one_carries_each_tile_from_its_fit() {
    use crate::panel::viewport::{GLIDES, glide_step_at};
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    {
        let mut st = state.borrow_mut();
        developed_copy(&mut st, 1, (2048, 1365), Some((6000, 4000)));
        developed_copy(&mut st, other, (1365, 2048), Some((4000, 6000)));
        filled(&mut st, &app);
    }
    GLIDES.with(|g| g.set(true));
    app.invoke_zoom_to(1.0, 100.0, 100.0);
    GLIDES.with(|g| g.set(false));
    let mut st = state.borrow_mut();
    near_fills(&filled(&mut st, &app), &[1.0, 1.0], "the start");
    let started = st.develop.zoom_glide.unwrap().started;
    glide_step_at(&mut st, &app, started + crate::zoom::GLIDE / 2);
    let k = tiles.iter().position(|&t| t == other).unwrap();
    let half = drawn(&mut st, &app).1[k];
    assert!(half > 700.0 && half < 4000.0, "{half}");
    // Just short of the end, just short of 1:1.
    glide_step_at(&mut st, &app, started + crate::zoom::GLIDE * 99 / 100);
    let near = drawn(&mut st, &app).1[k];
    assert!((near / 4000.0 - 1.0).abs() < 0.05, "{near}");
    glide_step_at(&mut st, &app, started + crate::zoom::GLIDE);
    assert!((drawn(&mut st, &app).1[k] - 4000.0).abs() < 1.0);
}

/// Compare versions zoomed out below its fit asks for no full picture,
/// since one that landed would be let go and asked for again.
#[test]
fn compare_versions_below_its_fit_wants_no_full_picture() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let mut st = state.borrow_mut();
    let path = st.path_of(1).clone();
    let cull = st.culling.cull.as_mut().unwrap();
    cull.versions_of = Some(path);
    cull.set = Some(tiles.clone());
    for &t in &tiles {
        developed_copy(&mut st, t, (2048, 1365), Some((6000, 4000)));
    }
    zoomed(&mut st, 0.02, true);
    assert_eq!(drawn(&mut st, &app).0, Vec::<usize>::new(), "below the fit");
    zoomed(&mut st, 1.0, false);
    assert_eq!(drawn(&mut st, &app).0, vec![1], "the open version at 1:1");
}

/// A touchpad's scroll over Compare at its fit moves nothing, also with
/// a frame of another shape beside the open one; zoomed in it pans.
#[test]
fn a_scroll_at_the_fit_leaves_the_tiles_centered() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    for (own, beside) in [((4000, 6000), (6000, 4000)), ((6000, 4000), (4000, 6000))] {
        {
            let mut st = state.borrow_mut();
            developed_copy(&mut st, 1, own, Some(own));
            developed_copy(&mut st, other, beside, Some(beside));
            st.develop.zoom = 0.0;
            drawn(&mut st, &app);
        }
        let center = state.borrow().develop.center;
        app.invoke_wheel_pan(40.0, 40.0);
        let (x, y) = state.borrow().develop.center;
        assert!(
            (x - center.0).abs() < 0.1 && (y - center.1).abs() < 0.1,
            "{own:?} at the fit: {x} {y}"
        );
        zoomed(&mut state.borrow_mut(), 1.0, false);
        app.invoke_wheel_pan(40.0, 40.0);
        assert_ne!(state.borrow().develop.center, center, "{own:?} at 1:1");
    }
}

/// Every tile's read is one of a frame on screen, also at the fit where
/// no tile wants its full picture, so none waits behind the work in the
/// background.
#[test]
fn tiles_at_the_fit_are_read_as_frames_on_screen() {
    let (app, state, _worker, tiles) = compare_developed(4);
    let mut st = state.borrow_mut();
    st.culling.prefetch.record();
    assert_eq!(drawn(&mut st, &app).0, Vec::<usize>::new(), "at the fit");
    cull_refresh(&mut st);
    let asked = st.culling.prefetch.asked();
    for t in tiles {
        let want = asked.iter().find(|w| w.file == t).expect("the tile's");
        assert!(want.on_screen(), "{t}");
    }
}

/// The camera's cut: a frame the camera framed comes cut to its
/// frame, and the point is taken into the cut; one outside it is
/// none.
#[test]
fn the_point_in_cull_is_taken_into_the_cameras_cut() {
    use greycard_core::raw::{FocusPoint, Orientation};
    let app = window(2);
    let names = (0..2).map(|i| format!("/nowhere/focus-cut/P{i:04}.ORF").into());
    let (state, _worker) = state_for(&app, names.collect());
    app.invoke_select(0);
    let mut st = state.borrow_mut();
    enter_cull(&mut st, &app, 1);
    let path = st.path_of(0).clone();
    let area = greycard_core::raw::Rect {
        x: 0,
        y: 0,
        width: 4000,
        height: 3000,
    };
    // The middle 3:2 band of a 4:3 sensor.
    let frame = greycard_core::raw::CameraFrame {
        area,
        frame: greycard_core::raw::Rect {
            x: 0,
            y: 166,
            width: 4000,
            height: 2667,
        },
        orientation: Orientation::Normal,
    };
    crate::edited_pictures::note_decoded(&path, Some(frame));
    let mut preview = cull::Preview::new(8, 6, vec![0; 192], (4000, 2667), false);
    preview.cut = true;
    st.culling
        .cull
        .as_mut()
        .unwrap()
        .cache
        .insert(0, Arc::new(preview));
    let at = |st: &State, area: [f32; 4]| {
        // Of the 4:3 sensor, which the cut makes 3:2.
        let point = FocusPoint {
            area,
            aspect: 4.0 / 3.0,
        };
        crate::focus_points::tell(&path, Some((point, Orientation::Normal)));
        loupe_focus_center(st, &app)
    };
    // At three quarters down the sensor: (2250 - 166) of the cut.
    let c = at(&st, [0.45, 0.7, 0.1, 0.1]).unwrap();
    assert!(near(c, (2000.0, 2084.0)), "{c:?}");
    assert_eq!(at(&st, [0.45, 0.0, 0.1, 0.02]), None, "above the cut");
}

/// A camera JPEG beside the raw of another shape than the picture
/// the point is of (shot at 16:9, 1:1, or 4:3 beside a 3:2 point) is
/// not the one the fractions are of: no point. One of the point's
/// shape, turned by the tag or within 1%, takes it.
#[test]
fn a_paired_jpeg_of_another_shape_has_no_point() {
    use greycard_core::raw::{FocusPoint, Orientation};
    let app = window(2);
    let names = (0..2).map(|i| format!("/nowhere/focus-shape/IMG_{i:04}.CR3").into());
    let (state, _worker) = state_for(&app, names.collect());
    app.invoke_select(0);
    let mut st = state.borrow_mut();
    enter_cull(&mut st, &app, 1);
    let path = st.path_of(0).clone();
    let point = FocusPoint {
        area: [0.45, 0.45, 0.1, 0.1],
        aspect: 1.5,
    };
    let at = |st: &mut State, source: (u32, u32), tag: Orientation| {
        let mut preview = cull::Preview::new(8, 6, vec![0; 192], source, false);
        preview.companion = true;
        st.culling
            .cull
            .as_mut()
            .unwrap()
            .cache
            .insert(0, Arc::new(preview));
        crate::focus_points::tell(&path, Some((point, tag)));
        loupe_focus_center(st, &app)
    };
    for source in [(6000, 3376), (4000, 4000), (5328, 4000)] {
        assert_eq!(at(&mut st, source, Orientation::Normal), None, "{source:?}");
    }
    assert_eq!(at(&mut st, (6000, 4000), Orientation::Rotate90), None);
    let c = at(&mut st, (6000, 4000), Orientation::Normal).unwrap();
    assert!(near(c, (3000.0, 2000.0)), "{c:?}");
    assert!(at(&mut st, (6000, 3990), Orientation::Normal).is_some());
    assert!(at(&mut st, (4000, 6000), Orientation::Rotate270).is_some());
}

/// Move back whose flag will not come off where the frame lands (a
/// file stands where the hidden folder would be made): the frame leaves
/// the list, and with it the note, so the status line says over the
/// move's own line that its edit is not saved.
#[test]
fn a_move_back_whose_flag_will_not_come_off_says_so() {
    let (dir, shoot, files) = shoot_with_rejects("unsaved");
    let app = window(files.len());
    let (state, _worker) = opened_with_sidecars(&app, &files);
    state.borrow_mut().window.placement = greycard_edit::Placement::Folder;
    std::fs::write(shoot.join(greycard_edit::SIDECAR_FOLDER), b"in the way").unwrap();
    app.invoke_select(1);
    app.invoke_move_back_asked();
    assert!(shoot.join("a.tif").exists());
    let status = app.get_status().to_string();
    assert!(status.contains("is not saved"), "status: {status}");
    // Out of the list, the edit is let go: nothing left to count.
    assert_eq!(app.get_sync_note(), "");
    assert!(state.borrow().work.unsaved.edits.is_empty());
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A reject flag taken off where the frame's folder will not take the
/// sidecar: the edit is not saved, and the note says so until a save
/// of it lands.
#[test]
fn an_unreject_that_will_not_save_is_noted() {
    let (app, state, dir, missing) = crate::sidecars::tests::unwritable("unreject-unsaved", 1);
    let mut st = state.borrow_mut();
    st.sidecars[0].meta.flag = meta::Flag::Reject;
    unreject(&mut st, 0);
    assert_eq!(st.sidecars[0].meta.flag, meta::Flag::None);
    assert_eq!(app.get_sync_note(), "1 edit not saved");
    std::fs::create_dir_all(&missing).expect("the folder");
    crate::sidecars::retry(&mut st);
    assert_eq!(app.get_sync_note(), "");
    let back = Sidecar::load_as_file(&st.files[0])
        .unwrap()
        .expect("written");
    assert_eq!(back.meta.flag, meta::Flag::None);
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// A reject standing in from its index row, its XMP written by another
/// program since the `.gcd` was: the flag comes off, and the rating and
/// keyword that program gave stay in the XMP and reach the `.gcd`.
#[test]
fn an_unreject_from_a_row_keeps_what_another_program_wrote_in_the_xmp() {
    let dir = crate::testing::scratch_dir("unreject-newer-xmp");
    let raw = dir.join("a.tif");
    greycard_library::fixture::write_frame(&raw, &greycard_library::fixture::R5, 1);
    let mut ours = Sidecar::default();
    ours.meta.rating = 1;
    ours.meta.flag = meta::Flag::Reject;
    ours.xmp = xmp::save(&raw, &ours.meta, None).unwrap();
    ours.save_unchecked(&raw, greycard_edit::Placement::Beside)
        .unwrap();
    // The other program's: a rating and a keyword, and the flag as we
    // left it.
    let mut theirs = ours.meta.clone();
    theirs.rating = 4;
    theirs.set_keywords(vec!["harbor".into()]);
    xmp::save(&raw, &theirs, None).unwrap();
    let packet = xmp::path_of(&raw).expect("the XMP");

    let mut lib = greycard_library::Library::open_in_memory().unwrap();
    lib.index_folder(&dir, &mut |_| {}).unwrap();
    let row = lib
        .rows_of_with(std::slice::from_ref(&raw), &mut |p| p.to_path_buf())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!((row.meta.rating, row.meta.flag), (4, meta::Flag::Reject));

    let app = window(1);
    let (state, _worker) = state_for(&app, vec![raw.clone()]);
    let mut st = state.borrow_mut();
    st.window.write_sidecars = true;
    st.window.xmp_sidecars = true;
    let held = crate::rows::from_row(&raw, &row, true, &Default::default());
    st.sidecars[0] = held.sidecar;
    st.from_row[0] = held.from_row;
    assert!(!crate::sidecars::file_writable(&st, 0), "standing in");
    unreject(&mut st, 0);

    let said = xmp::read(&std::fs::read_to_string(&packet).unwrap()).unwrap();
    assert_eq!((said.meta.rating, said.meta.flag), (4, meta::Flag::None));
    assert_eq!(said.meta.keywords, ["harbor"]);
    let mut back = Sidecar::load_as_file(&raw).unwrap().expect("the .gcd");
    assert_eq!((back.meta.rating, back.meta.flag), (4, meta::Flag::None));
    assert_eq!(back.meta.keywords, ["harbor"]);
    // The mark is of the XMP as written, so nothing is left to take.
    let mark = back.xmp.clone();
    assert!(mark.is_some());
    assert!(!xmp::adopt(&raw, &mut back, || None).moved());
    assert_eq!(back.xmp, mark);
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// The same for a frame whose sidecar the window holds, its XMP written
/// by another program since the window read it: the flag comes off, and
/// what that program gave stays and is the window's. Culling's undo of a
/// mark made before does not put the old rating back.
#[test]
fn an_unreject_keeps_what_another_program_wrote_in_the_xmp_since() {
    let dir = crate::testing::scratch_dir("unreject-held-xmp");
    let raw = dir.join("a.tif");
    greycard_library::fixture::write_frame(&raw, &greycard_library::fixture::R5, 1);
    let app = window(1);
    let (state, _worker) = state_for(&app, vec![raw.clone()]);
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        st.window.xmp_sidecars = true;
    }
    app.invoke_select(0);
    app.invoke_meta_key("1".into());
    app.invoke_meta_key("x".into());
    let mut st = state.borrow_mut();
    assert_eq!(st.sidecars[0].meta.rating, 1);
    assert_eq!(st.sidecars[0].meta.flag, meta::Flag::Reject);
    let packet = xmp::path_of(&raw).expect("the XMP");
    let mut theirs = st.sidecars[0].meta.clone();
    theirs.rating = 4;
    theirs.set_keywords(vec!["harbor".into()]);
    xmp::save(&raw, &theirs, None).unwrap();

    assert!(crate::sidecars::file_writable(&st, 0), "held");
    unreject(&mut st, 0);
    let mut want = theirs;
    want.flag = meta::Flag::None;
    let said = |p: &Path| {
        xmp::read(&std::fs::read_to_string(p).unwrap())
            .unwrap()
            .meta
    };
    assert_eq!(said(&packet), want);
    assert_eq!(st.sidecars[0].meta, want);
    let back = Sidecar::load_as_file(&raw).unwrap().expect("the .gcd");
    assert_eq!(back.meta, want);
    drop(st);
    app.invoke_undo();
    app.invoke_undo();
    assert_eq!(state.borrow().sidecars[0].meta, want);
    assert_eq!(said(&packet), want);
    crate::testing::remove_scratch(state, &dir);
}

/// A reject only another program's XMP says, the `.gcd` beside it
/// silent: the flag comes off a frame standing in from its row, and
/// the XMP's -1 with it.
#[test]
fn an_unreject_from_a_row_takes_off_a_reject_only_the_xmp_says() {
    let dir = crate::testing::scratch_dir("unreject-xmp-only");
    let raw = dir.join("a.tif");
    greycard_library::fixture::write_frame(&raw, &greycard_library::fixture::R5, 1);
    let mut ours = Sidecar::default();
    ours.meta.set_title("Low tide");
    ours.save_unchecked(&raw, greycard_edit::Placement::Beside)
        .unwrap();
    let packet = raw.with_extension("xmp");
    std::fs::write(
        &packet,
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="-1"/>
 </rdf:RDF>
</x:xmpmeta>
"#,
    )
    .unwrap();

    let mut lib = greycard_library::Library::open_in_memory().unwrap();
    lib.index_folder(&dir, &mut |_| {}).unwrap();
    let row = lib
        .rows_of_with(std::slice::from_ref(&raw), &mut |p| p.to_path_buf())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(row.meta.flag, meta::Flag::Reject);

    let app = window(1);
    let (state, _worker) = state_for(&app, vec![raw.clone()]);
    let mut st = state.borrow_mut();
    st.window.write_sidecars = true;
    st.window.xmp_sidecars = true;
    let held = crate::rows::from_row(&raw, &row, true, &Default::default());
    st.sidecars[0] = held.sidecar;
    st.from_row[0] = held.from_row;
    assert!(!crate::sidecars::file_writable(&st, 0), "standing in");
    unreject(&mut st, 0);

    let text = std::fs::read_to_string(&packet).unwrap();
    assert!(!text.contains("-1"), "{text}");
    assert_eq!(xmp::read(&text).unwrap().meta.flag, meta::Flag::None);
    let back = Sidecar::load_as_file(&raw).unwrap().expect("the .gcd");
    assert_eq!(back.meta.flag, meta::Flag::None);
    assert_eq!(back.meta.title, "Low tide");
    drop(st);
    crate::testing::remove_scratch(state, &dir);
}

/// The loupe's blocks past 1:1 are the drawn picture's pixels, not
/// the copy's: a copy half the picture's size at 100% is drawn
/// magnified on the GPU but is not past 1:1, and at 200% it is, its
/// blocks half a copy pixel a side; a full-size copy likewise.
#[test]
fn the_loupes_1_to_1_is_the_pictures_whatever_copy_stands() {
    use greycard_viewport::render::magnify::magnified;
    let drawn = (6000u32, 4000u32);
    for copy in [(3000u32, 2000u32), (1620, 1080), drawn] {
        let scale = copy.0 as f32 / drawn.0 as f32;
        for (zoom, past) in [(0.5f32, false), (1.0, false), (2.0, true), (4.0, true)] {
            let (view, _) = tile_view(
                copy,
                drawn,
                &Geometry::default(),
                (1500, 1000),
                zoom,
                (3000.0, 2000.0),
                TileDraw::default(),
            );
            assert_eq!(view.pixel, scale, "{copy:?}");
            assert_eq!(
                magnified(view.zoom, view.pixel),
                past,
                "{copy:?} at {zoom}: drawn at {} a copy pixel",
                view.zoom
            );
        }
    }
}

/// A loupe tile at the default view fits its frame, or with Fill
/// fills the tile: a 3:2 frame in a square room, and a portrait.
#[test]
fn a_loupe_tile_fills_when_fill_is_chosen() {
    for (drawn, room) in [
        ((6000u32, 4000u32), (1000u32, 1000u32)),
        ((4000, 6000), (1500, 1000)),
    ] {
        let at = |fill: bool| {
            let (view, full) = tile_view(
                drawn,
                drawn,
                &Geometry::default(),
                room,
                0.0,
                (drawn.0 as f32 / 2.0, drawn.1 as f32 / 2.0),
                TileDraw {
                    fill,
                    ..TileDraw::default()
                },
            );
            (full.0 * view.zoom, full.1 * view.zoom)
        };
        let (fw, fh) = at(false);
        assert!(
            fw <= room.0 as f32 + 0.5 && fh <= room.1 as f32 + 0.5,
            "{drawn:?} fits"
        );
        let (lw, lh) = at(true);
        assert!(
            lw >= room.0 as f32 - 0.5 && lh >= room.1 as f32 - 0.5,
            "{drawn:?} fills"
        );
        assert!(lw > fw + 1.0 || lh > fh + 1.0, "{drawn:?}");
    }
}

/// The camera pictures' size in the turn tests below.
const TURNED_SOURCE: (u32, u32) = (6000, 4000);

/// A window in Cull with `compare` frames up from frame 1, every
/// frame's camera picture of `TURNED_SOURCE` in hand, frame 1
/// mirrored if `mirror`, at `zoom` (0 the fit) about `at` on frame 1
/// (the middle for none).
fn loupe_at(
    compare: usize,
    mirror: bool,
    zoom: f32,
    at: Option<(f32, f32)>,
) -> (App, Rc<Shared>, Rc<Worker>) {
    let app = window(4);
    app.window()
        .set_size(slint::LogicalSize::new(1200.0, 800.0));
    let (state, worker) = state_for(&app, folder(4));
    {
        let mut st = state.borrow_mut();
        st.current = Some(1);
        {
            let mut e = st.sidecars[1].current().clone();
            e.geometry.flip = mirror;
            st.sidecars[1].record(e);
        }
        enter_cull(&mut st, &app, compare);
        let cull = st.culling.cull.as_mut().unwrap();
        for f in 0..4 {
            let preview = cull::Preview::new(8, 6, vec![0; 192], TURNED_SOURCE, false);
            cull.cache.insert(f, Arc::new(preview));
        }
        st.develop.zoom = zoom;
    }
    lay_out_loupe(&app, &state);
    if let Some(at) = at {
        state.borrow_mut().develop.center = at;
    }
    (app, state, worker)
}

/// The loupe's frame laid out, as `draw_cull` does first.
fn lay_out_loupe(app: &App, state: &Rc<Shared>) -> Option<((u32, u32), (f32, f32))> {
    let mut st = state.borrow_mut();
    let c = st.current.unwrap();
    lay_out_current(&mut st, app, c, false)
}

/// The point of `file`'s picture under `center` as the loupe draws it.
fn picture_point(st: &State, app: &App, file: usize, center: (f32, f32)) -> (f32, f32) {
    let (turns, flip) = thumb_turns_of(&st.sidecars, &st.from_row, &st.cells, file, app, false);
    let (sw, sh) = (TURNED_SOURCE.0 as f32, TURNED_SOURCE.1 as f32);
    Geometry {
        turns,
        flip,
        ..Geometry::default()
    }
    .to_source(center, sw, sh)
}

/// `p`, a point of a frame of `TURNED_SOURCE` standing as it was
/// shot, on the frame turned `quarters` quarter turns clockwise.
fn turned_on_screen((x, y): (f32, f32), quarters: i32) -> (f32, f32) {
    let (w, h) = (TURNED_SOURCE.0 as f32, TURNED_SOURCE.1 as f32);
    match quarters.rem_euclid(4) {
        1 => (h - y, x),
        2 => (w - x, h - y),
        3 => (y, w - x),
        _ => (x, y),
    }
}

fn within_a_pixel(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0
}

/// The point the zoomed view is turned about, off the middle.
const TURNED_AT: (f32, f32) = (1500.0, 1200.0);

/// The frame's own Turn left and Turn right in Cull's loupe and in a
/// compare of two, zoomed in off the middle: the picture turns about
/// the view's center, so the same picture point stays there at the
/// same zoom, mirrored or not, and four turns bring the view back
/// where it was. It went back to the middle of the frame.
#[test]
fn the_frames_own_turn_in_the_loupe_while_zoomed_keeps_the_point() {
    let cases: [&[i32]; 5] = [&[1], &[-1], &[1, 1], &[-1, 1, 1], &[1, 1, 1, 1]];
    for compare in [1, 2] {
        for mirror in [false, true] {
            for turns in cases {
                let (app, state, _worker) = loupe_at(compare, mirror, 2.0, Some(TURNED_AT));
                let what = format!("{compare} up, mirrored {mirror}, {turns:?}");
                let point = picture_point(&state.borrow(), &app, 1, TURNED_AT);
                let mut total = 0;
                for &q in turns {
                    app.invoke_frame_turned(q);
                    total += q;
                    assert_eq!(
                        i32::from(state.borrow().sidecars[1].turn),
                        total.rem_euclid(4),
                        "{what}: turned"
                    );
                    // Laid out twice: a frame drawn again does not drift.
                    lay_out_loupe(&app, &state);
                    lay_out_loupe(&app, &state);
                    let st = state.borrow();
                    assert_eq!(st.develop.zoom, 2.0, "{what}: the zoom");
                    let center = st.develop.center;
                    let under = picture_point(&st, &app, 1, center);
                    assert!(
                        within_a_pixel(under, point),
                        "{what}: {under:?} under the middle, not {point:?}"
                    );
                    if !mirror {
                        let want = turned_on_screen(TURNED_AT, total);
                        assert!(
                            within_a_pixel(center, want),
                            "{what}: {center:?}, not {want:?}"
                        );
                    }
                }
                if total.rem_euclid(4) == 0 {
                    let center = state.borrow().develop.center;
                    assert!(
                        within_a_pixel(center, TURNED_AT),
                        "{what}: {center:?} after four turns"
                    );
                }
            }
        }
    }
}

/// A compare zoomed in, its panes' pan linked: the frame turned
/// alone keeps its point, and the pane not turned follows the shared
/// center as a fraction of its frame, as it always does, so the link
/// holds afterward; both turned together each keep their point.
#[test]
fn a_compare_turned_while_zoomed_keeps_the_turned_frames_point_and_its_link() {
    for both in [false, true] {
        let (app, state, worker) = loupe_at(2, false, 2.0, Some(TURNED_AT));
        // The pane beside frame 1.
        let (rows, other_file) = {
            let st = state.borrow();
            let rows = st.culling.cull.as_ref().unwrap().rows(&st.views.shown);
            let other = rows
                .iter()
                .map(|&r| st.views.shown[r])
                .find(|&f| f != 1)
                .expect("another frame is up");
            (rows, other)
        };
        assert_eq!(rows.len(), 2);
        let other_point = picture_point(&state.borrow(), &app, other_file, TURNED_AT);
        if both {
            let frames = [1, other_file];
            crate::panel::browser::turn_frames(&mut state.borrow_mut(), &app, &worker, &frames, 1);
        } else {
            app.invoke_frame_turned(1);
        }
        let current = lay_out_loupe(&app, &state);
        let st = state.borrow();
        assert_eq!(st.sidecars[1].turn, 1, "frame 1 turned");
        assert_eq!(
            st.sidecars[other_file].turn,
            u8::from(both),
            "the other turned"
        );
        let center = st.develop.center;
        let want = turned_on_screen(TURNED_AT, 1);
        assert!(
            within_a_pixel(center, want),
            "both {both}: {center:?}, not {want:?}"
        );
        let rects = cull::tile_rects(1200, 800, 2);
        let views = tile_views(&st, &app, 1, current, &rows, &rects, [0.0; 3]);
        let other = rows
            .iter()
            .position(|&r| st.views.shown[r] == other_file)
            .unwrap();
        let (view, _) = views[other].clone().expect("the other's picture");
        let other_center = (view.center.0 / view.pixel, view.center.1 / view.pixel);
        let (_, cur) = current.expect("frame 1 laid out");
        let (turns, flip) = thumb_turns_of(
            &st.sidecars,
            &st.from_row,
            &st.cells,
            other_file,
            &app,
            false,
        );
        let other_full = Geometry {
            turns,
            flip,
            ..Geometry::default()
        }
        .plane_size(TURNED_SOURCE.0 as f32, TURNED_SOURCE.1 as f32);
        let linked = (
            center.0 / cur.0 * other_full.0,
            center.1 / cur.1 * other_full.1,
        );
        assert!(
            within_a_pixel(other_center, linked),
            "both {both}: the other pane at {other_center:?}, not {linked:?}"
        );
        if both {
            let under = picture_point(&st, &app, other_file, other_center);
            assert!(
                within_a_pixel(under, other_point),
                "the other pane's {under:?}, not {other_point:?}"
            );
        }
    }
}

/// At fit, the frame's own turn in the loupe and in a compare leaves
/// the frame fitted and in the middle.
#[test]
fn the_frames_own_turn_in_the_loupe_at_fit_stays_fitted_in_the_middle() {
    for compare in [1, 2] {
        for q in [1, -1, 2] {
            let (app, state, _worker) = loupe_at(compare, false, 0.0, None);
            app.invoke_frame_turned(q);
            let (_, full) = lay_out_loupe(&app, &state).expect("laid out");
            let st = state.borrow();
            assert_eq!(st.develop.zoom, 0.0, "{compare} up, {q}");
            assert_eq!(
                st.develop.center,
                (full.0 / 2.0, full.1 / 2.0),
                "{compare} up, {q}"
            );
        }
    }
}

/// Frame 1 of a developed window at UI `scale`, its camera JPEG of
/// `jpeg` standing in for a develop of `frame`, laid out in the
/// editor with no mat and the actual pixels switch on: the window, the
/// state, the worker, and the view's size in physical pixels.
fn standing(
    dir: &str,
    scale: f32,
    jpeg: (u32, u32),
    frame: (u32, u32),
) -> (App, Rc<Shared>, Rc<Worker>, (u32, u32)) {
    let (app, state, worker) = developed_window(4, Some(dir));
    if scale != 1.0 {
        app.window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
    }
    app.set_actual_pixels(true);
    app.invoke_select(1);
    open_said(&app, &state, 1, frame);
    focus_frame(&mut state.borrow_mut(), 1, jpeg, None);
    state.borrow_mut().develop.mat = false;
    lay_out_stand_in(&app, &state);
    assert_eq!(state.borrow().develop.image_size, frame, "{dir}");
    let view = (
        app.get_view_width().max(1) as u32,
        app.get_view_height().max(1) as u32,
    );
    (app, state, worker, view)
}

/// The stand-in's width on screen in physical pixels as `draw_cull`
/// draws it (the copy on the GPU is 8 wide, `focus_frame`), checked
/// against the pointer's zoom (`effective_zoom`) and drawn smooth.
fn stand_in_width(app: &App, state: &Rc<Shared>, (vw, vh): (u32, u32)) -> f32 {
    let mut st = state.borrow_mut();
    let current = lay_out_current(&mut st, app, 1, true);
    let rows = cull::row_of_shown(&st.views.shown, 1)
        .into_iter()
        .collect::<Vec<_>>();
    let planned = tile_views(&st, app, 1, current, &rows, &[(0, 0, vw, vh)], [0.0; 3]);
    let (view, _) = planned[0].clone().expect("a tile");
    assert!(!view.blocks, "a stand-in is never blocks");
    let wide = view.zoom * 8.0;
    let pointer =
        crate::panel::viewport::effective_zoom(&st, vw, vh) * st.develop.image_size.0 as f32;
    assert!(
        (pointer - wide).abs() < 0.5,
        "the pointer's zoom is what is drawn: {pointer} and {wide}"
    );
    wide
}

/// A camera JPEG standing in for a develop is never drawn past its
/// own 1:1 or the fit, whichever is larger, and never smaller than
/// the fit for a zoom in: a double-click at the fit, and the wheel in
/// from it, for a 1024 px and a 1620 px JPEG on 24 and 61 MP frames,
/// at UI scales of 1 and 2. A zoom below the fit draws as it always
/// did, and the double-click back goes to the fit.
#[test]
fn zooming_in_on_a_stand_in_never_draws_it_smaller_than_the_fit() {
    for (jpeg, frame) in [
        ((1024, 683), (6000, 4000)),
        ((1620, 1080), (6000, 4000)),
        ((1024, 683), (9504, 6336)),
        ((1620, 1080), (9504, 6336)),
    ] {
        for scale in [1.0f32, 2.0] {
            let what = format!("{jpeg:?} on {frame:?} at {scale}");
            let dir = format!("grow-{}-{}-{scale}", jpeg.0, frame.0);
            let (app, state, _worker, view) = standing(&dir, scale, jpeg, frame);
            let width = || stand_in_width(&app, &state, view);
            let fit = width();
            let own = jpeg.0 as f32;
            let most = own.max(fit);
            let (mx, my) = (view.0 as f32 / scale / 2.0, view.1 as f32 / scale / 2.0);
            app.set_click_zoom(1.0);
            app.invoke_toggle_zoom(mx, my);
            assert_eq!(state.borrow().develop.zoom, 1.0, "{what}: 1:1 chosen");
            let one = width();
            assert!(
                (one - most).abs() < 0.5,
                "{what}: 1:1 drawn {one}, not {most}"
            );
            app.invoke_toggle_zoom(mx, my);
            assert_eq!(state.borrow().develop.zoom, 0.0, "{what}: back to fit");
            assert!((width() - fit).abs() < 0.5, "{what}: the fit again");
            let mut last = fit;
            for click in 0..3 {
                app.invoke_zoom(1.25, mx, my);
                let now = width();
                assert!(
                    now >= last - 0.5,
                    "{what}: wheel click {click}: {now} after {last}"
                );
                assert!(
                    now <= most + 0.5,
                    "{what}: wheel click {click}: {now} past {most}"
                );
                last = now;
            }
            app.invoke_zoom_to(0.25 * fit / frame.0 as f32, mx, my);
            let below = width();
            assert!(
                (below - 0.25 * fit).abs() < 0.5,
                "{what}: below the fit, as asked: {below}"
            );
        }
    }
}

/// The point under the cursor on a camera picture standing in, at the
/// fit, is still under the cursor when the develop lands at the zoom
/// a double-click or a wheel click chose there, at UI scales of 1 and
/// 2: the zoom anchors at the level chosen, as 0.13.0 did, and the
/// stand-in is drawn held about that place meanwhile.
#[test]
fn the_point_clicked_on_a_stand_in_is_under_the_cursor_when_the_develop_lands() {
    for scale in [1.0f32, 2.0] {
        for how in ["double-click", "wheel"] {
            let what = format!("{how} at {scale}");
            let dir = format!("anchor-{how}-{scale}");
            let frame = (6000, 4000);
            let (app, state, _worker, view) = standing(&dir, scale, (1620, 1080), frame);
            let (vw, vh) = view;
            // Off the middle, on the picture.
            let (dx, dy) = (0.3 * vw as f32, 0.1 * vh as f32);
            let (x, y) = (
                (vw as f32 / 2.0 + dx) / scale,
                (vh as f32 / 2.0 + dy) / scale,
            );
            let under = |st: &State| {
                let z = crate::panel::viewport::effective_zoom(st, vw, vh);
                (st.develop.center.0 + dx / z, st.develop.center.1 + dy / z)
            };
            let before = under(&state.borrow());
            match how {
                "double-click" => app.invoke_toggle_zoom(x, y),
                _ => app.invoke_zoom(1.25, x, y),
            }
            let chosen = state.borrow().develop.zoom;
            assert!(chosen > 0.0, "{what}");
            land_and_lay_out(&app, &state, frame);
            let st = state.borrow();
            assert!(
                (st.develop.zoom - chosen).abs() < 1e-5 * chosen,
                "{what}: the level chosen, {} not {chosen}",
                st.develop.zoom
            );
            let after = under(&st);
            assert!(
                (after.0 - before.0).abs() < 1.0 && (after.1 - before.1).abs() < 1.0,
                "{what}: {after:?} under the cursor, not {before:?}"
            );
        }
    }
}

/// The wheel over a camera picture standing in, off the middle, for a
/// small JPEG (held under the level chosen) and a full-size one, at UI
/// scales of 1 and 2. Six clicks in keep the view's center on the
/// frame, and the point first aimed at is under the cursor when the
/// develop lands. Six in and three out keep it on the frame too; the
/// first click out from a held picture shrinks what is drawn, and the
/// point under the cursor just before the develop lands is under it
/// after. The wheel once walked the picture off the frame here.
#[test]
fn the_wheel_over_a_stand_in_keeps_its_aim() {
    let frame = (6000u32, 4000u32);
    for jpeg in [(1620u32, 1080u32), (6000, 4000)] {
        for scale in [1.0f32, 2.0] {
            for outs in [0usize, 3] {
                let what = format!("{jpeg:?} at {scale}, {outs} out");
                let dir = format!("aim-{}-{scale}-{outs}", jpeg.0);
                let (app, state, _worker, view) = standing(&dir, scale, jpeg, frame);
                let (vw, vh) = view;
                let (dx, dy) = (0.3 * vw as f32, 0.1 * vh as f32);
                let (x, y) = (
                    (vw as f32 / 2.0 + dx) / scale,
                    (vh as f32 / 2.0 + dy) / scale,
                );
                let under = |st: &State| {
                    let z = crate::panel::viewport::effective_zoom(st, vw, vh);
                    (st.develop.center.0 + dx / z, st.develop.center.1 + dy / z)
                };
                let on_frame = |what: &str| {
                    let c = state.borrow().develop.center;
                    assert!(
                        (0.0..=frame.0 as f32).contains(&c.0)
                            && (0.0..=frame.1 as f32).contains(&c.1),
                        "{what}: the center {c:?} is off the frame"
                    );
                };
                let aimed = under(&state.borrow());
                for click in 0..6 {
                    app.invoke_zoom(1.25, x, y);
                    on_frame(&format!("{what}, in {click}"));
                }
                let held =
                    stand_in_width(&app, &state, view) < 6000.0 * state.borrow().develop.zoom - 0.5;
                for click in 0..outs {
                    let before = stand_in_width(&app, &state, view);
                    app.invoke_zoom(0.8, x, y);
                    on_frame(&format!("{what}, out {click}"));
                    if click == 0 && held {
                        let after = stand_in_width(&app, &state, view);
                        assert!(
                            after < before - 0.5,
                            "{what}: the first click out shows, {before} to {after}"
                        );
                    }
                }
                if jpeg.0 < frame.0 {
                    assert!(held || outs == 0, "{what}: held under the level chosen");
                }
                let want = if outs == 0 {
                    aimed
                } else {
                    under(&state.borrow())
                };
                land_and_lay_out(&app, &state, frame);
                let got = under(&state.borrow());
                assert!(
                    (got.0 - want.0).abs() < 1.0 && (got.1 - want.1).abs() < 1.0,
                    "{what}: {got:?} under the cursor, not {want:?}"
                );
            }
        }
    }
}

/// A window in Cull over `count` frames, `compare` up, `open` open.
fn culling_on(count: usize, compare: usize, open: i32) -> (App, Rc<Shared>, Rc<Worker>) {
    let app = window(count);
    app.window()
        .set_size(slint::LogicalSize::new(1200.0, 800.0));
    let (state, worker) = state_for(&app, folder(count));
    app.invoke_select(open);
    enter_cull(&mut state.borrow_mut(), &app, compare);
    (app, state, worker)
}

/// The compare's cells in tile order, and the open one.
fn tiles_and_open(state: &Rc<Shared>) -> (Vec<usize>, Option<usize>) {
    let st = state.borrow();
    let cull = st.culling.cull.as_ref().expect("in Cull");
    let cells = cull.rows(&st.views.shown);
    (
        cells.into_iter().map(|r| st.views.shown[r]).collect(),
        st.current,
    )
}

/// A click in the middle of the left one of two tiles.
fn click_left(app: &App) {
    let scale = app.window().scale_factor();
    let (w, h) = (app.get_view_width() as f32, app.get_view_height() as f32);
    app.invoke_toggle_zoom(w / scale / 4.0, h / scale / 2.0);
}

/// A right-click at a fraction of the view, and the frame the menu it
/// opens is about.
fn right_click_view(app: &App, state: &Rc<Shared>, (fx, fy): (f32, f32)) -> Option<usize> {
    let scale = app.window().scale_factor();
    let view = i_slint_backend_testing::ElementHandle::find_by_element_type_name(app, "Viewport")
        .next()
        .expect("the view");
    let from = view.absolute_position();
    let position = slint::LogicalPosition::new(
        from.x + app.get_view_width() as f32 / scale * fx,
        from.y + app.get_view_height() as f32 / scale * fy,
    );
    let button = slint::platform::PointerEventButton::Right;
    for event in [
        slint::platform::WindowEvent::PointerPressed { position, button },
        slint::platform::WindowEvent::PointerReleased { position, button },
    ] {
        app.window().dispatch_event(event);
    }
    assert!(app.get_menu_up(), "the menu is up");
    state.borrow().views.menu_file
}

/// A right-click in Compare is about the frame under the pointer: the
/// pinned one opens as a click opens it, with the tiles where they
/// were, and its menu is its own.
#[test]
fn a_right_click_in_compare_is_about_the_frame_under_it() {
    for (at, frame) in [((0.25, 0.5), 1), ((0.75, 0.5), 2)] {
        let (app, state, _worker) = culling_on(6, 1, 1);
        press(&app, "c");
        assert_eq!(tiles_and_open(&state), (vec![1, 2], Some(2)));
        assert_eq!(right_click_view(&app, &state, at), Some(frame));
        assert_eq!(tiles_and_open(&state), (vec![1, 2], Some(frame)));
        let name = file_name(state.borrow().path_at(frame).expect("its path"));
        assert_eq!(app.get_menu_file(), name.as_str());
    }
}

/// On one of the frames chosen, a right-click keeps the set and the
/// open frame, as in the filmstrip, and the menu's own frame is the one
/// under the pointer.
#[test]
fn a_right_click_in_compare_on_a_chosen_frame_keeps_the_set() {
    let (app, state, _worker) = culling_on(6, 1, 1);
    press(&app, "c");
    state.borrow_mut().views.picked = vec![1, 2];
    assert_eq!(right_click_view(&app, &state, (0.25, 0.5)), Some(1));
    assert_eq!(tiles_and_open(&state), (vec![1, 2], Some(2)));
    assert_eq!(app.get_menu_count(), 2);
}

/// With one picture up the menu is the open frame's, wherever in the
/// view the click is.
#[test]
fn a_right_click_in_the_loupe_is_about_the_open_frame() {
    let (app, state, _worker) = culling_on(6, 1, 1);
    assert_eq!(right_click_view(&app, &state, (0.25, 0.5)), Some(1));
    assert_eq!(state.borrow().current, Some(1));
}

fn filter_to(app: &App, state: &Rc<Shared>, name: &str) {
    state.borrow_mut().views.filter = filter::Filter::from_name(name).expect("it parses");
    refilter(state, app, true);
}

/// C keeps the open frame on the left, the other of the two open on
/// the right; the arrows then change the right one alone, past the
/// kept one; C again lets it go, two neighbors up about the open one.
#[test]
fn c_keeps_the_open_frame_on_the_left_and_the_arrows_change_the_other() {
    let (app, state, _worker) = culling_on(6, 2, 2);
    press(&app, Key::RightArrow);
    press(&app, Key::LeftArrow);
    assert_eq!(tiles_and_open(&state), (vec![2, 3], Some(2)));
    press(&app, "c");
    assert!(app.get_frame_kept());
    assert!(!app.get_crop_mode());
    assert_eq!(tiles_and_open(&state), (vec![2, 3], Some(3)));
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state), (vec![2, 4], Some(4)));
    press(&app, Key::LeftArrow);
    press(&app, Key::LeftArrow);
    assert_eq!(tiles_and_open(&state), (vec![2, 1], Some(1)), "past it");
    press(&app, Key::LeftArrow);
    press(&app, Key::LeftArrow);
    assert_eq!(tiles_and_open(&state), (vec![2, 0], Some(0)), "the first");
    press(&app, Key::End);
    assert_eq!(tiles_and_open(&state), (vec![2, 5], Some(5)));
    press(&app, "c");
    assert!(!app.get_frame_kept());
    assert_eq!(app.get_compare(), 2);
    assert_eq!(tiles_and_open(&state), (vec![4, 5], Some(5)));
    // The right one of two kept: the left one goes beside it.
    press(&app, "c");
    assert_eq!(tiles_and_open(&state), (vec![5, 4], Some(4)));
}

/// The kept frame at an end of the folder: the arrow toward it stays,
/// and Home and End stop at the frame next to it.
#[test]
fn a_frame_kept_at_an_end_is_never_stepped_onto() {
    let (app, state, _worker) = culling_on(4, 2, 3);
    press(&app, "c");
    assert_eq!(tiles_and_open(&state), (vec![3, 2], Some(2)));
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state), (vec![3, 2], Some(2)));
    press(&app, Key::Home);
    assert_eq!(tiles_and_open(&state), (vec![3, 0], Some(0)));
    press(&app, Key::End);
    assert_eq!(tiles_and_open(&state), (vec![3, 2], Some(2)));
}

/// From one frame C goes to two; four stays four, the pinned frame
/// first and the others where they stood. With one frame shown there is
/// nothing to put beside it.
#[test]
fn keeping_a_frame_goes_to_two_up_from_the_loupe_and_four_stays_four() {
    for (open, want) in [(1, vec![1, 2]), (4, vec![4, 3])] {
        let (app, state, _worker) = culling_on(5, 1, open);
        state.borrow_mut().develop.zoom = 1.0;
        app.invoke_keep_asked();
        assert_eq!(app.get_compare(), 2);
        assert_eq!(tiles_and_open(&state), (want.clone(), Some(want[1])));
        assert_eq!(state.borrow().develop.zoom, 0.0, "tiles of another size");
    }
    let (app, state, _worker) = culling_on(6, 4, 2);
    let before = tiles_and_open(&state).0;
    state.borrow_mut().develop.zoom = 1.0;
    app.invoke_keep_asked();
    assert!(app.get_frame_kept());
    assert_eq!(app.get_compare(), 4);
    let (tiles, open) = tiles_and_open(&state);
    assert_eq!(tiles[0], 2, "pinned first");
    let mut rest = tiles[1..].to_vec();
    rest.sort();
    let mut was: Vec<usize> = before.into_iter().filter(|&t| t != 2).collect();
    was.sort();
    assert_eq!(rest, was, "the others stay");
    assert_eq!(open, Some(3));
    assert_eq!(state.borrow().develop.zoom, 1.0, "the same tiles");
    // Two up already: the zoom stands.
    let (app, state, _worker) = culling_on(5, 2, 1);
    state.borrow_mut().develop.zoom = 1.0;
    app.invoke_keep_asked();
    assert_eq!(state.borrow().develop.zoom, 1.0);
    let (app, state, _worker) = culling_on(1, 1, 0);
    press(&app, "c");
    assert!(!app.get_frame_kept());
    assert_eq!(app.get_compare(), 1);
    assert_eq!(tiles_and_open(&state), (vec![0], Some(0)));
}

/// Four up with a frame pinned: it stays in the first tile, the arrows
/// go through the others past it, and two and four switch with it kept.
#[test]
fn a_frame_pinned_at_four_stays_first_as_the_arrows_go() {
    let (app, state, _worker) = culling_on(8, 1, 1);
    press(&app, "c");
    assert_eq!(tiles_and_open(&state), (vec![1, 2], Some(2)));
    app.invoke_compare_changed(4);
    assert!(app.get_frame_kept());
    assert_eq!(app.get_compare(), 4);
    assert_eq!(tiles_and_open(&state), (vec![1, 2, 3, 4], Some(2)));
    press(&app, Key::RightArrow);
    press(&app, Key::RightArrow);
    assert_eq!(
        tiles_and_open(&state),
        (vec![1, 2, 3, 4], Some(4)),
        "the run stands"
    );
    press(&app, Key::RightArrow);
    assert_eq!(
        tiles_and_open(&state),
        (vec![1, 3, 4, 5], Some(5)),
        "slid by one"
    );
    press(&app, Key::Home);
    assert_eq!(
        tiles_and_open(&state),
        (vec![1, 0, 2, 3], Some(0)),
        "past the pinned one"
    );
    app.invoke_compare_changed(2);
    assert!(app.get_frame_kept());
    assert_eq!(tiles_and_open(&state), (vec![1, 0], Some(0)));
    app.invoke_compare_changed(4);
    assert!(app.get_frame_kept());
    assert_eq!(tiles_and_open(&state).0[0], 1);
    app.invoke_compare_changed(1);
    assert!(!app.get_frame_kept(), "the Loupe lets it go");
}

/// Down swaps the two and the arrows go on from there; Up keeps the one
/// beside and brings in the next, and at the last frame the one it
/// replaces. With none kept neither does anything.
#[test]
fn down_swaps_the_two_and_up_keeps_the_one_beside() {
    let (app, state, _worker) = culling_on(5, 2, 0);
    press(&app, Key::DownArrow);
    press(&app, Key::UpArrow);
    assert_eq!(tiles_and_open(&state), (vec![0, 1], Some(0)));
    press(&app, "c");
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state), (vec![0, 2], Some(2)));
    press(&app, Key::DownArrow);
    assert_eq!(tiles_and_open(&state), (vec![2, 0], Some(0)));
    press(&app, Key::RightArrow);
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state), (vec![2, 3], Some(3)));
    press(&app, Key::UpArrow);
    assert_eq!(tiles_and_open(&state), (vec![3, 4], Some(4)));
    press(&app, Key::UpArrow);
    assert_eq!(tiles_and_open(&state), (vec![4, 3], Some(3)));
    assert!(app.get_frame_kept());
}

/// Up with the frame beside just before the kept one brings in the
/// frame after the kept one, not the kept one back; with nothing after
/// the kept one, it brings that back.
#[test]
fn up_beside_a_kept_frame_just_after_skips_it() {
    let (app, state, _worker) = culling_on(5, 2, 2);
    press(&app, Key::RightArrow);
    press(&app, Key::LeftArrow);
    press(&app, "c");
    press(&app, Key::LeftArrow);
    assert_eq!(tiles_and_open(&state), (vec![2, 1], Some(1)));
    press(&app, Key::UpArrow);
    assert_eq!(tiles_and_open(&state), (vec![1, 3], Some(3)), "past it");
    let (app, state, _worker) = culling_on(4, 2, 3);
    press(&app, "c");
    assert_eq!(tiles_and_open(&state), (vec![3, 2], Some(2)));
    press(&app, Key::UpArrow);
    assert_eq!(tiles_and_open(&state), (vec![2, 3], Some(3)), "the end");
}

/// A click on the kept frame opens it where it stands: rated there,
/// with Move on leaving it alone, and the arrows still change the other.
#[test]
fn a_click_on_the_kept_frame_opens_it_in_its_place() {
    let (app, state, _worker) = culling_on(6, 2, 1);
    app.set_cull_move_on(true);
    app.invoke_cull_move_on_changed();
    press(&app, "c");
    press(&app, Key::RightArrow);
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state), (vec![1, 3], Some(3)));
    click_left(&app);
    assert_eq!(tiles_and_open(&state), (vec![1, 3], Some(1)));
    press(&app, "4");
    assert_eq!(tiles_and_open(&state), (vec![1, 3], Some(1)), "no move");
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state), (vec![1, 4], Some(4)));
    // The one beside is rated and moved on from.
    press(&app, "2");
    assert_eq!(tiles_and_open(&state), (vec![1, 5], Some(5)));
    let ratings: Vec<u8> = {
        let st = state.borrow();
        st.sidecars.iter().map(|s| s.meta.rating).collect()
    };
    assert_eq!(ratings, [0, 4, 0, 0, 2, 0]);
    // Down from the kept one open swaps too, the same frame open.
    click_left(&app);
    press(&app, Key::DownArrow);
    assert_eq!(tiles_and_open(&state), (vec![5, 1], Some(1)));
}

/// The Loupe and leaving Cull let the kept frame go; the 2 it is
/// already at does not, nor the grid over Cull.
#[test]
fn the_loupe_or_leaving_cull_lets_the_kept_frame_go() {
    let (app, state, worker) = culling_on(6, 1, 1);
    // Two up from the Loupe pins the open frame.
    let keep = || {
        app.invoke_compare_changed(2);
        assert!(app.get_frame_kept());
    };
    keep();
    app.invoke_compare_changed(1);
    assert!(!app.get_frame_kept());
    assert_eq!(tiles_and_open(&state).0.len(), 1);
    keep();
    let was = tiles_and_open(&state);
    app.invoke_compare_changed(2);
    assert!(app.get_frame_kept(), "two up as it was");
    press(&app, "g");
    press(&app, "g");
    assert_eq!(tiles_and_open(&state), was);
    leave_cull(&mut state.borrow_mut(), &app, &worker, None);
    assert!(!app.get_frame_kept());
    assert_eq!(state.borrow().culling.hold.as_ref().unwrap().pair, None);
    enter_cull(&mut state.borrow_mut(), &app, 2);
    assert!(!app.get_frame_kept());
}

/// A filter narrows what the arrows reach, hands a frame it hides from
/// beside the kept one on to the nearest other, and lets the kept one
/// go when it hides that.
#[test]
fn a_filter_steps_past_a_hidden_frame_and_lets_a_hidden_kept_one_go() {
    let (app, state, _worker) = culling_on(6, 2, 4);
    filter_to(&app, &state, "No rejects");
    press(&app, "c");
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state), (vec![4, 5], Some(5)));
    // The last frame rejected: the nearest row is the kept one's, and
    // the one before it comes in instead.
    press(&app, "x");
    assert_eq!(tiles_and_open(&state), (vec![4, 3], Some(3)));
    press(&app, "x");
    assert_eq!(tiles_and_open(&state), (vec![4, 2], Some(2)), "past it");
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state), (vec![4, 2], Some(2)));
    // The kept one rejected where it is.
    click_left(&app);
    assert_eq!(state.borrow().current, Some(4));
    press(&app, "x");
    assert!(!app.get_frame_kept());
    assert_eq!(app.get_compare(), 2);
    assert_eq!(tiles_and_open(&state), (vec![1, 2], Some(2)));
}

/// With Move on, the last frame beside a kept one, rejected under a
/// filter, hands on as a step would.
#[test]
fn move_on_at_the_end_beside_a_kept_frame_stays_beside_it() {
    let (app, state, _worker) = culling_on(4, 2, 3);
    filter_to(&app, &state, "No rejects");
    app.set_cull_move_on(true);
    app.invoke_cull_move_on_changed();
    press(&app, "c");
    assert_eq!(tiles_and_open(&state), (vec![3, 2], Some(2)));
    press(&app, "5");
    assert_eq!(tiles_and_open(&state), (vec![3, 2], Some(2)));
    press(&app, "x");
    assert_eq!(tiles_and_open(&state), (vec![3, 1], Some(1)));
    assert!(app.get_frame_kept());
}

/// The frames an arrow shows next beside a kept one are the ones asked
/// for ahead, with the kept one's neighbor across it among them.
#[test]
fn the_decodes_ahead_follow_the_frame_beside() {
    let (app, state, _worker) = culling_on(40, 2, 1);
    press(&app, "c");
    app.invoke_select(30);
    assert_eq!(tiles_and_open(&state), (vec![1, 30], Some(30)));
    app.invoke_select(1);
    assert_eq!(tiles_and_open(&state), (vec![1, 30], Some(1)));
    // Every position is unwrapped: an Option compared with `<` passes
    // on None, which would prove nothing of a frame never asked for.
    let asked = |state: &Rc<Shared>| state.borrow().culling.prefetch.asked();
    let at = |asked: &[cull::Want], f: usize| {
        asked
            .iter()
            .position(|w| w.file == f)
            .unwrap_or_else(|| panic!("frame {f} is asked for"))
    };
    // The frame an arrow shows next reads as one on screen does.
    let next = |asked: &[cull::Want], f: usize| asked.iter().any(|w| w.file == f && w.shown);
    let list = asked(&state);
    assert!(at(&list, 1) < at(&list, 31), "the two shown first");
    assert!(at(&list, 30) < at(&list, 31), "the two shown first");
    assert!(at(&list, 30) < at(&list, 29));
    assert!(next(&list, 31) && next(&list, 29), "one each side of it");
    assert!(
        !list.iter().any(|w| w.file == 2) || at(&list, 31) < at(&list, 2),
        "about the one beside"
    );
    // Beside the kept one: the next back is across it.
    app.invoke_select(2);
    assert_eq!(tiles_and_open(&state), (vec![1, 2], Some(2)));
    let list = asked(&state);
    assert!(next(&list, 0) && next(&list, 3), "across the kept one");
}

/// The kept frame is followed through a list renumbered under it, and
/// goes when its cell does; a frame deleted from beside it hands on.
#[test]
fn a_kept_frame_follows_the_list() {
    let (app, state, worker) = culling_on(6, 2, 3);
    press(&app, "c");
    press(&app, Key::RightArrow);
    assert_eq!(tiles_and_open(&state), (vec![3, 4], Some(4)));
    let drop_file = |gone: usize| {
        let mut st = state.borrow_mut();
        let cells: Vec<crate::versions::Cell> = st.cells.clone();
        let from: Vec<Option<usize>> = (0..cells.len()).filter(|&c| c != gone).map(Some).collect();
        let cells = from.iter().map(|c| cells[c.unwrap()].clone()).collect();
        crate::versions::carry(&mut st, &app, &worker, cells, &from);
        st.culling.cull.as_ref().unwrap().pair
    };
    assert_eq!(drop_file(0), Some(Pair { kept: 2, beside: 3 }));
    assert_eq!(drop_file(3), Some(Pair { kept: 2, beside: 3 }));
    assert!(app.get_frame_kept());
    assert_eq!(drop_file(2), None);
    assert!(!app.get_frame_kept());
}

/// The word is on the kept frame's tile and no other, the rule round
/// the open one's. Skipped
/// without a GPU.
#[test]
fn the_kept_frame_wears_its_word() {
    let Some(kept) = Kept::new("kept-word", 4) else {
        return;
    };
    let (app, state) = (&kept.app, &kept.state);
    app.invoke_compare_changed(2);
    assert!(app.get_frame_kept());
    let picture = camera_picture(&state.borrow(), 0, (8, 6));
    deliver_preview(app, picture);
    kept.step(2);
    let tiles = || -> Vec<(String, bool, bool)> {
        let model = state.borrow().culling.compare_tiles.clone();
        model
            .iter()
            .map(|t| (t.name.to_string(), t.kept, t.on))
            .collect()
    };
    assert_eq!(
        tiles(),
        [
            ("IMG_0000.CR3".to_string(), true, false),
            ("IMG_0002.CR3".to_string(), false, true)
        ]
    );
    assert_eq!(app.get_status(), "", "the tile's word is enough");
    app.invoke_keep_asked();
    kept.redraw();
    assert!(tiles().iter().all(|(_, k, _)| !k));
}

/// VIEW's Picture choice moves nothing under the panel's head: the
/// camera's JPEG shows the scopes as Developed does, for each scope,
/// and folded neither shows any.
#[test]
fn the_picture_choice_moves_nothing_under_the_head() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    app.set_panel_tab(CULL_TAB.into());
    let top = |app: &App| {
        ElementHandle::find_by_element_id(app, "ViewSection::picture-choice")
            .next()
            .expect("the Picture choice is built")
            .absolute_position()
            .y
    };
    for (scope, companion) in [
        ("RGB", ""),
        ("Wave", ""),
        ("Parade", ""),
        ("Vector", ""),
        ("Vector", "+ JPEG"),
    ] {
        app.set_scope(scope.into());
        app.set_file_companion(companion.into());
        for folded in [false, true] {
            app.set_head_folded(folded);
            app.set_cull_developed(false);
            app.set_culling(true);
            let jpeg = top(&app);
            let shown = ElementHandle::find_by_element_id(&app, "PanelHead::scope-box")
                .next()
                .is_some();
            assert_eq!(shown, !folded, "the JPEG's scope, {scope} folded {folded}");
            app.set_culling(false);
            app.set_cull_developed(true);
            let developed = top(&app);
            assert_eq!(jpeg, developed, "{scope} {companion:?}, folded {folded}");
        }
        app.set_cull_developed(false);
    }
    // Folded, no scopes in either.
    app.set_head_folded(false);
    app.set_culling(true);
    let open = top(&app);
    app.set_head_folded(true);
    assert!(top(&app) < open);
}

/// The camera's picture of `file` as a decode thread delivers one, an
/// 8 by 6 run of levels about `rgb`, so two frames bin apart.
fn colored_picture(st: &State, file: usize, rgb: [u8; 3]) -> cull::Loaded {
    let (w, h) = (8u32, 6u32);
    let rgba = (0..w * h)
        .flat_map(|i| {
            let d = (i % 16) as u8;
            [
                rgb[0].saturating_add(d),
                rgb[1].saturating_add(d),
                rgb[2].saturating_add(d),
                255,
            ]
        })
        .collect();
    cull::Loaded::Ok {
        file,
        frame: st.key_of(file).unwrap(),
        size: 1024,
        preview: Arc::new(cull::Preview::new(w, h, rgba, (w, h), false)),
    }
}

type Caught = Arc<std::sync::Mutex<Vec<(cull::scope::Key, Vec<u32>)>>>;

impl Kept {
    /// The scopes' thread made again to hand what it makes to the test
    /// rather than to the event loop.
    fn catch_scopes(&self) -> Caught {
        let got: Caught = Arc::default();
        let g = got.clone();
        self.state.borrow_mut().culling.scope =
            cull::scope::Binner::new(move |key, bins, _| g.lock().unwrap().push((key, bins)));
        got
    }

    /// The arrow onto `cell`, its picture `rgb` in, the loupe drawn.
    fn show(&self, cell: usize, rgb: [u8; 3]) {
        cull_select(&mut self.state.borrow_mut(), &self.app, cell);
        let picture = colored_picture(&self.state.borrow(), cell, rgb);
        deliver_preview(&self.app, picture);
        self.redraw();
    }

    fn scope_asked(&self) -> Option<cull::scope::Key> {
        self.state
            .borrow()
            .culling
            .cull
            .as_ref()
            .unwrap()
            .scope_asked
    }

    fn scope_shown(&self) -> Option<cull::scope::Key> {
        self.state
            .borrow()
            .culling
            .cull
            .as_ref()
            .unwrap()
            .scope_shown
    }

    fn scope_drawn(&self) -> bool {
        self.app.get_scope_picture().size().width > 0
    }
}

/// What the scopes' thread made until one of `cell` is among it, landed
/// on the window in the order made.
fn land_scopes_until(kept: &Kept, got: &Caught, cell: usize) -> Vec<(cull::scope::Key, Vec<u32>)> {
    let start = std::time::Instant::now();
    while !got.lock().unwrap().iter().any(|(k, _)| k.cell == cell) {
        assert!(start.elapsed().as_secs() < 30, "no scope of frame {cell}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let made = std::mem::take(&mut *got.lock().unwrap());
    for (key, bins) in &made {
        scope_landed(&kept.app, *key, bins.clone(), std::time::Instant::now());
    }
    made
}

/// On Cull's camera JPEG the scopes show the picture the loupe shows,
/// binned as the reference bins its pixels; an arrow takes the last
/// frame's scope down at once, and after two quick arrows the first
/// one's scope, landing late, is never shown. Skipped without a GPU.
#[test]
fn the_camera_jpeg_shows_the_scope_of_the_frame_on_screen() {
    let Some(kept) = Kept::new("cull-jpeg-scope", 3) else {
        return;
    };
    let got = kept.catch_scopes();
    kept.show(0, [200, 40, 40]);
    let asked = kept.scope_asked().expect("the frame's scope asked");
    assert_eq!(asked.cell, 0);
    let made = land_scopes_until(&kept, &got, 0);
    assert_eq!(kept.scope_shown(), Some(asked));
    assert!(kept.scope_drawn());
    // The reference's bins over the picture's own pixels.
    let picture = kept
        .state
        .borrow()
        .culling
        .cull
        .as_ref()
        .unwrap()
        .cache
        .get(0)
        .unwrap()
        .clone();
    let pixels: Vec<[f32; 3]> = picture
        .rgba
        .chunks(4)
        .map(|c| {
            [
                c[0] as f32 / 255.0,
                c[1] as f32 / 255.0,
                c[2] as f32 / 255.0,
            ]
        })
        .collect();
    let reference = greycard_viewport::scope::bins(asked.scope, &pixels, 8, 6);
    assert_eq!(made.last().unwrap().1, reference);

    // Two arrows before anything lands: the first frame's scope is
    // down at the first, and only the second's is shown.
    kept.show(1, [40, 200, 40]);
    assert!(!kept.scope_drawn(), "frame 0's scope under frame 1");
    let first = kept.scope_asked().unwrap();
    kept.show(2, [40, 40, 200]);
    assert!(!kept.scope_drawn());
    land_scopes_until(&kept, &got, 2);
    assert_eq!(kept.scope_shown().map(|k| k.cell), Some(2));
    // Frame 1's, made late, lands on nothing.
    let bins = cull::scope::bins(first.scope, &[0; 4], 1, 1, &cull::scope::UPRIGHT, None);
    scope_landed(&kept.app, first, bins, std::time::Instant::now());
    assert_eq!(kept.scope_shown().map(|k| k.cell), Some(2));

    // Another scope, the same frame: asked again, of the same pixels.
    kept.state.borrow_mut().develop.scope = greycard_viewport::scope::Scope::Waveform;
    kept.redraw();
    let wave = kept.scope_asked().unwrap();
    assert_eq!(
        (wave.cell, wave.scope),
        (2, greycard_viewport::scope::Scope::Waveform)
    );
    let made = land_scopes_until(&kept, &got, 2);
    assert_eq!(
        made.last().unwrap().1.len(),
        greycard_viewport::scope::Scope::Waveform.bin_count()
    );
    assert_eq!(kept.scope_shown(), Some(wave));
}

/// Folded, the head asks nothing of the scopes' thread, which makes
/// nothing; unfolded, the frame's scope is asked. Skipped without a
/// GPU.
#[test]
fn a_folded_head_makes_no_scope_of_the_camera_jpeg() {
    let Some(kept) = Kept::new("cull-jpeg-scope-folded", 2) else {
        return;
    };
    let got = kept.catch_scopes();
    kept.app.set_head_folded(true);
    kept.show(0, [120, 120, 120]);
    kept.show(1, [60, 60, 60]);
    assert_eq!(kept.scope_asked(), None);
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(got.lock().unwrap().is_empty(), "a scope made while folded");
    kept.app.set_head_folded(false);
    kept.redraw();
    assert_eq!(kept.scope_asked().map(|k| k.cell), Some(1));
    land_scopes_until(&kept, &got, 1);
    assert!(kept.scope_drawn());
}

/// An arrow onto a frame with no picture yet, or one whose decode
/// failed, takes the last frame's scope down, and that frame's scope,
/// made late, is not put up over it. Skipped without a GPU.
#[test]
fn a_frame_with_no_picture_takes_the_last_scope_down() {
    let Some(kept) = Kept::new("cull-jpeg-scope-none", 3) else {
        return;
    };
    let got = kept.catch_scopes();
    kept.show(0, [200, 120, 40]);
    let first = kept.scope_asked().unwrap();
    land_scopes_until(&kept, &got, 0);
    assert!(kept.scope_drawn());
    // Frame 1: nothing decoded yet.
    cull_select(&mut kept.state.borrow_mut(), &kept.app, 1);
    kept.redraw();
    assert!(!kept.scope_drawn(), "frame 0's scope under frame 1");
    assert_eq!(kept.scope_asked(), None);
    let bins = cull::scope::bins(first.scope, &[0; 4], 1, 1, &cull::scope::UPRIGHT, None);
    scope_landed(&kept.app, first, bins, std::time::Instant::now());
    assert!(!kept.scope_drawn(), "frame 0's late scope over frame 1");
    // Frame 2: its decode failed.
    kept.show(0, [200, 120, 40]);
    land_scopes_until(&kept, &got, 0);
    assert!(kept.scope_drawn());
    cull_select(&mut kept.state.borrow_mut(), &kept.app, 2);
    let failed = cull::Loaded::Failed {
        file: 2,
        frame: kept.state.borrow().key_of(2).unwrap(),
        size: 1024,
        message: "no picture".into(),
    };
    deliver_preview(&kept.app, failed);
    kept.redraw();
    assert!(!kept.scope_drawn(), "frame 0's scope under a failed frame");
    assert_eq!(kept.scope_asked(), None);
}

/// A turned frame's waveform is of the picture as the loupe shows it,
/// turned, and the turn key asks for it again. Skipped without a GPU.
#[test]
fn a_turned_frames_waveform_is_of_the_turned_picture() {
    use greycard_viewport::scope::Scope;
    let Some(kept) = Kept::new("cull-jpeg-scope-turn", 2) else {
        return;
    };
    let got = kept.catch_scopes();
    kept.state.borrow_mut().develop.scope = Scope::Waveform;
    kept.show(0, [10, 90, 170]);
    let upright = kept.scope_asked().unwrap();
    land_scopes_until(&kept, &got, 0);
    kept.app.invoke_frame_turned(1);
    kept.redraw();
    let turned = kept.scope_asked().unwrap();
    assert_ne!(turned.orient, upright.orient, "the turn did not ask again");
    let made = land_scopes_until(&kept, &got, 0);
    assert_eq!(kept.scope_shown(), Some(turned));
    // The reference over the stored picture laid out as shown: each
    // shown pixel's center through the loupe's own geometry.
    let (turns, flip) = {
        let st = kept.state.borrow();
        thumb_turns_of(&st.sidecars, &st.from_row, &st.cells, 0, &kept.app, false)
    };
    let geometry = Geometry {
        turns,
        flip,
        ..Geometry::default()
    };
    let picture = kept
        .state
        .borrow()
        .culling
        .cull
        .as_ref()
        .unwrap()
        .cache
        .best(0)
        .unwrap()
        .clone();
    let (w, h) = (picture.width as f32, picture.height as f32);
    let (sw, sh) = geometry.plane_size(w, h);
    let mut shown = Vec::new();
    for y in 0..sh as usize {
        for x in 0..sw as usize {
            let (sx, sy) = geometry.to_source((x as f32 + 0.5, y as f32 + 0.5), w, h);
            let i = (sy as usize * picture.width as usize + sx as usize) * 4;
            let c = &picture.rgba[i..i + 3];
            shown.push([
                c[0] as f32 / 255.0,
                c[1] as f32 / 255.0,
                c[2] as f32 / 255.0,
            ]);
        }
    }
    let reference =
        greycard_viewport::scope::bins(Scope::Waveform, &shown, sw as usize, sh as usize);
    assert_eq!(made.last().unwrap().1, reference);
    // And it is not the upright picture's.
    let upright_bins = cull::scope::bins(
        Scope::Waveform,
        &picture.rgba,
        picture.width,
        picture.height,
        &cull::scope::UPRIGHT,
        None,
    );
    assert_ne!(upright_bins, reference);
}

/// Cull left with no frame open: no develop comes to take the camera's
/// scope's place, so it goes with the mode. Skipped without a GPU.
#[test]
fn leaving_cull_with_no_frame_takes_the_scope_down() {
    let Some(kept) = Kept::new("cull-jpeg-scope-leave", 2) else {
        return;
    };
    let got = kept.catch_scopes();
    kept.show(0, [90, 90, 90]);
    land_scopes_until(&kept, &got, 0);
    assert!(kept.scope_drawn());
    let mut st = kept.state.borrow_mut();
    st.current = None;
    leave_cull(&mut st, &kept.app, &kept.worker, None);
    drop(st);
    assert!(!kept.scope_drawn());
}

#[test]
fn the_navigator_shows_the_camera_picture_standing_in() {
    let Some((device, queue)) = greycard_viewport::testing::device("the stand-in's navigator")
    else {
        return;
    };
    let app = window(4);
    app.window()
        .set_size(slint::LogicalSize::new(1200.0, 800.0));
    let (state, _worker) = state_for(&app, folder(4));
    struct Unload(Rc<Shared>);
    impl Drop for Unload {
        fn drop(&mut self) {
            if let Ok(mut st) = self.0.try_borrow_mut() {
                st.develop.renderer = None;
            }
        }
    }
    let _unload = Unload(state.clone());
    state.borrow_mut().develop.renderer = Some(crate::render::Renderer::new(&device, &queue));
    let frame = || {
        let mut st = state.borrow_mut();
        cull_frame(&mut st, &app, &state);
    };
    // Each frame's picture its own shape, to tell them apart.
    let deliver = |file: usize, (w, h): (u32, u32)| {
        let loaded = cull::Loaded::Ok {
            file,
            frame: state.borrow().key_of(file).unwrap(),
            size: 1024,
            preview: Arc::new(cull::Preview::new(
                w,
                h,
                vec![0; (w * h * 4) as usize],
                (w * 100, h * 100),
                false,
            )),
        };
        deliver_preview(&app, loaded);
    };
    let nav = |app: &App| {
        let s = app.get_navigator().size();
        (s.width, s.height)
    };
    app.set_nav_partial(true);
    app.invoke_select(1);
    deliver(1, (8, 6));
    assert_eq!(standing_in(&state.borrow()), Some(1));
    frame();
    assert_eq!(nav(&app), (8, 6), "the camera's picture");
    assert!(!app.get_nav_partial(), "no box on it");
    // After Develop replaces the Navigator image, switching away and back
    // must redraw the cached camera preview even though it matches the last
    // placeholder frame.
    let generation = state.borrow().develop.generation;
    assert!(develop_landed(&mut state.borrow_mut(), &app, generation));
    app.set_navigator(slint::Image::default());
    frame();
    app.invoke_select(2);
    frame();
    app.invoke_select(1);
    assert_eq!(standing_in(&state.borrow()), Some(1));
    frame();
    assert_eq!(nav(&app), (8, 6), "drawn again");
}

#[test]
fn cull_navigator_image_scales_and_orients_to_match_geometry() {
    // 1024 x 512 image with distinct colors in each quadrant:
    // top-left = red, top-right = green, bottom-left = blue, bottom-right = white.
    let (w, h) = (1024u32, 512u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let p = ((y * w + x) * 4) as usize;
            let color = match (x >= w / 2, y >= h / 2) {
                (false, false) => [255, 0, 0, 255],
                (true, false) => [0, 255, 0, 255],
                (false, true) => [0, 0, 255, 255],
                (true, true) => [255, 255, 255, 255],
            };
            rgba[p..p + 4].copy_from_slice(&color);
        }
    }
    let preview = cull::Preview::new(w, h, rgba, (w, h), false);
    // Unrotated: 512 x 256, top-left stays red.
    let plain = super::cull_navigator_image(&preview, 0, false);
    assert_eq!((plain.size().width, plain.size().height), (512, 256));
    let buf = plain.to_rgba8().unwrap();
    let px = buf.as_slice()[0];
    assert_eq!((px.r, px.g, px.b), (255, 0, 0));

    // 1 quarter turn CCW (rotate270): 256 x 512, old top-right (green)
    // lands at top-left.
    let turned = super::cull_navigator_image(&preview, 1, false);
    assert_eq!((turned.size().width, turned.size().height), (256, 512));
    let buf = turned.to_rgba8().unwrap();
    let px = buf.as_slice()[0];
    assert_eq!((px.r, px.g, px.b), (0, 255, 0));

    // Horizontal flip + 1 quarter turn CCW: flip puts red at top-right,
    // then CCW puts it back at top-left.
    let flipped = super::cull_navigator_image(&preview, 1, true);
    assert_eq!((flipped.size().width, flipped.size().height), (256, 512));
    let buf = flipped.to_rgba8().unwrap();
    let px = buf.as_slice()[0];
    assert_eq!((px.r, px.g, px.b), (255, 0, 0));
}

#[test]
fn culls_navigator_shows_the_frame_and_the_part_in_view() {
    let Some((device, queue)) = greycard_viewport::testing::device("Cull's navigator") else {
        return;
    };
    let app = window(4);
    app.window()
        .set_size(slint::LogicalSize::new(1200.0, 800.0));
    let (state, _worker) = state_for(&app, folder(4));
    struct Unload(Rc<Shared>);
    impl Drop for Unload {
        fn drop(&mut self) {
            if let Ok(mut st) = self.0.try_borrow_mut() {
                st.develop.renderer = None;
            }
        }
    }
    let _unload = Unload(state.clone());
    {
        let mut st = state.borrow_mut();
        st.develop.renderer = Some(crate::render::Renderer::new(&device, &queue));
        st.current = Some(1);
        enter_cull(&mut st, &app, 1);
    }
    let frame = || {
        let mut st = state.borrow_mut();
        cull_frame(&mut st, &app, &state);
    };
    app.set_nav_partial(true);
    // A small copy of an 8192 by 5464 JPEG.
    let picture = camera_picture(&state.borrow(), 1, (8192, 5464));
    deliver_preview(&app, picture);
    frame();
    let nav = app.get_navigator().size();
    assert_eq!((nav.width, nav.height), (8, 6), "the camera's picture");
    assert!(!app.get_nav_partial(), "the whole frame in view");
    // Zoomed in about the middle: the box is the part in view.
    let (x, y) = (
        app.get_view_width() as f32 / 2.0 / app.window().scale_factor(),
        app.get_view_height() as f32 / 2.0 / app.window().scale_factor(),
    );
    app.invoke_zoom_to(4.0, x, y);
    frame();
    assert!(app.get_nav_partial(), "a part in view");
    assert!(app.get_nav_width() < 1.0 && app.get_nav_height() < 1.0);
    assert_eq!(app.get_zoom_mode(), "custom");
}

/// Two frames chosen in the grid: E opens the Loupe on the open one,
/// and C compares the two, the open one pinned.
#[test]
fn a_selection_of_two_opens_the_loupe_or_compares() {
    let (app, state, _worker) = modes_window();
    app.invoke_frame_clicked(3, true, false);
    let set = chosen(&app, &state);
    assert_eq!(set.2.len(), 2, "a set of two");
    press(&app, "g");
    press(&app, "e");
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert_eq!(app.get_library_view(), "loupe");
    assert_eq!(chosen(&app, &state), set, "the set kept");
    press(&app, "g");
    press(&app, "c");
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert_eq!(app.get_library_view(), "compare");
    assert!(app.get_frame_kept());
    let open = set.0.expect("a frame open");
    let other = *set.2.iter().find(|&&f| f != open).expect("the other");
    assert_eq!(tiles_and_open(&state), (vec![open, other], Some(other)));
}

/// From the developed Loupe, the selection's Compare is the camera
/// JPEG's loupe drawing each tile from its edit's picture, and VIEW
/// keeps saying Developed; back to one, the developed Loupe again.
#[test]
fn compare_on_developed_draws_the_edits_and_goes_back_to_the_developed_loupe() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    pick_picture(&app, "developed");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    press(&app, "c");
    crate::testing::settle(&app);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert_eq!(app.get_compare(), 2);
    assert!(app.get_frame_kept(), "pinned on Developed too");
    {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().expect("culling");
        assert!(cull.edits, "the tiles are the edits'");
        assert!(st.culling.show_developed, "the switch as it was");
    }
    assert!(app.get_compare_developed());
    assert_eq!(picture_lit(&app), "developed");
    // Four, then back to one: the developed Loupe.
    app.invoke_compare_changed(4);
    crate::testing::settle(&app);
    assert_eq!(app.get_compare(), 4);
    app.invoke_compare_changed(1);
    crate::testing::settle(&app);
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    assert!(!app.get_compare_developed());
}

/// Back from Develop to Compare on Developed shows its two frames.
#[test]
fn back_from_develop_opens_compare_on_developed_again() {
    let (app, state, _worker) = modes_window();
    crate::panel::visited::placed(&mut state.borrow_mut(), "/photos");
    crate::testing::open_loupe(&app);
    pick_picture(&app, "developed");
    press(&app, "c");
    crate::testing::settle(&app);
    assert_eq!(app.get_screen(), "library/compare");
    app.invoke_workspace_asked("develop".into());
    crate::testing::settle(&app);
    assert_eq!(app.get_screen(), "develop/");
    app.invoke_visit(true);
    crate::testing::settle(&app);
    assert_eq!(app.get_screen(), "library/compare");
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert_eq!(tiles_and_open(&state).0.len(), 2);
    assert!(app.get_compare_developed());
}

/// VIEW's Picture row says which picture the Loupe shows, and the
/// other option shows the other one.
#[test]
fn views_picture_row_names_the_loupes_picture_and_swaps_it() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert_eq!(
        crate::testing::segments_shown(&app, "ViewSection::picture-choice"),
        2
    );
    assert_eq!(picture_lit(&app), "camera");
    pick_picture(&app, "developed");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    assert_eq!(picture_lit(&app), "developed");
    pick_picture(&app, "camera");
    assert_eq!(seen(&app, &state), Seen::CullCamera);
}

/// VIEW's Side by side row is Compare's: none in the Loupe, two
/// options in Compare, and 4 shows four.
#[test]
fn views_count_row_is_compares() {
    let (app, _state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    assert_eq!(
        crate::testing::segments_shown(&app, "ViewSection::count-choice"),
        0
    );
    press(&app, "c");
    crate::testing::settle(&app);
    assert_eq!(app.get_compare(), 2);
    assert_eq!(
        crate::testing::segments_shown(&app, "ViewSection::count-choice"),
        2
    );
    crate::testing::click_segment(&app, "ViewSection::count-choice", "4");
    crate::testing::settle(&app);
    assert_eq!(app.get_compare(), 4);
}

/// Library's toolbar is over the grid, the Loupe and Compare alike,
/// its switch lit on the view shown, and the frame starts under it;
/// Develop has none. The switch's items and C move between the views.
#[test]
fn librarys_toolbar_is_over_every_view_of_it() {
    let (app, state, _worker) = modes_window();
    let bar = |app: &App| crate::testing::count_id(app, "LibraryBar::view-switch");
    let lit = |app: &App, id: &str| {
        crate::testing::all_by_id(app, id)
            .first()
            .and_then(|e| e.accessible_checked())
    };
    let photo_top = |app: &App| crate::testing::by_id(app, "App::view").0.y;
    press(&app, "g");
    crate::testing::settle(&app);
    assert_eq!((app.get_workspace().as_str(), bar(&app)), ("library", 1));
    assert_eq!(lit(&app, "ViewSwitch::grid-item"), Some(true));
    // C from the grid: Compare.
    press(&app, "c");
    crate::testing::settle(&app);
    assert_eq!(app.get_library_view(), "compare");
    assert_eq!(lit(&app, "ViewSwitch::compare-item"), Some(true));
    assert_eq!(bar(&app), 1, "over Compare");
    // The switch's Loupe: one frame.
    crate::testing::all_by_id(&app, "ViewSwitch::loupe-item")[0].invoke_accessible_default_action();
    crate::testing::settle(&app);
    assert_eq!(app.get_library_view(), "loupe");
    assert_eq!(seen(&app, &state), Seen::CullCamera);
    assert_eq!(bar(&app), 1, "over the Loupe");
    assert!(app.get_library_bar_h() > 0.0);
    assert_eq!(
        photo_top(&app),
        crate::testing::TOP_BAR + app.get_library_bar_h(),
        "the frame under it"
    );
    // The switch's Grid.
    crate::testing::all_by_id(&app, "ViewSwitch::grid-item")[0].invoke_accessible_default_action();
    crate::testing::settle(&app);
    assert_eq!(seen(&app, &state), Seen::Library);
    crate::testing::click_workspace_tab(&app, "develop");
    crate::testing::settle(&app);
    assert_eq!(bar(&app), 0, "none in Develop");
    assert_eq!(photo_top(&app), crate::testing::TOP_BAR);
}

/// The frame menu turns the frame as [ and ] do: Turn left and Turn
/// right, offered in the Loupe now that CULLING's Turn row is gone.
#[test]
fn the_frame_menu_turns_the_frame() {
    use slint::platform::PointerEventButton;
    let (app, _state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    let turns = Rc::new(RefCell::new(Vec::new()));
    let seen = turns.clone();
    app.on_frame_turned(move |q| seen.borrow_mut().push(q));
    for (title, q) in [("Turn left", -1), ("Turn right", 1)] {
        // The middle of the picture, clear of the panels and the strip.
        let position = slint::LogicalPosition::new(700.0, 400.0);
        let button = PointerEventButton::Right;
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            app.window().dispatch_event(event);
        }
        assert!(app.get_menu_up());
        let words = crate::i18n::text(title);
        let entries = crate::testing::menu_entries(&app);
        let item = entries
            .iter()
            .find(|e| e.accessible_label().as_deref() == Some(words.as_str()))
            .unwrap_or_else(|| panic!("{title} on the menu"));
        item.mock_single_click(PointerEventButton::Left);
        crate::testing::settle(&app);
        assert_eq!(turns.borrow().last(), Some(&q), "{title}");
    }
}

#[test]
fn pin_in_developed_loupe_opens_compare_on_developed() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    pick_picture(&app, "developed");
    assert_eq!(seen(&app, &state), Seen::CullDeveloped);
    press(&app, "c");
    crate::testing::settle(&app);
    assert_eq!(app.get_compare(), 2);
    assert!(app.get_frame_kept(), "pinned in Compare on Developed");
    assert!(app.get_compare_developed());
    assert_eq!(picture_lit(&app), "developed");
}

/// Leaving Compare for Develop (via D or Return), navigating to another
/// frame, and returning to Library under "Last view" restores Compare
/// with the view selector and tile count in sync, in both Camera JPEG
/// and Developed modes.
#[test]
fn compare_left_for_develop_comes_back_as_compare() {
    for (picture, use_return) in [("camera", false), ("developed", false), ("developed", true)] {
        let (app, state, _worker) = modes_window();
        crate::testing::open_loupe(&app);
        pick_picture(&app, picture);
        press(&app, "c");
        crate::testing::settle(&app);
        assert_eq!(app.get_library_view(), "compare", "{picture}");
        if use_return {
            press(&app, Key::Return);
        } else {
            press(&app, "d");
        }
        crate::testing::settle(&app);
        assert_eq!(app.get_workspace(), "develop", "{picture}/{use_return}");
        assert_eq!(
            app.get_compare(),
            1,
            "{picture}/{use_return}: one frame in Develop"
        );
        press(&app, "right");
        crate::testing::settle(&app);
        crate::testing::press_ctrl(&app, "1");
        crate::testing::settle(&app);
        assert_eq!(app.get_library_view(), "compare", "{picture}/{use_return}");
        assert_eq!(app.get_compare(), 2, "{picture}/{use_return}");
        let tiles = state
            .borrow()
            .culling
            .cull
            .as_ref()
            .map_or(0, |c| c.compare);
        assert_eq!(tiles, 2, "{picture}/{use_return}: the view is Compare too");
        assert_eq!(app.get_compare_developed(), picture == "developed");
    }
}

/// A failed reduced develop pushes an error toast only for a visible
/// Compare tile, not off-screen or aside frames. A full develop failure
/// in Library Loupe on Developed pushes a toast and sets the warning
/// badge.
#[test]
fn develop_failure_toasts_visible_compare_tile_and_developed_loupe() {
    let app = window(6);
    let (state, _worker) = state_for(&app, folder(6));
    {
        let mut st = state.borrow_mut();
        st.current = Some(1);
        st.culling.show_developed = true;
        enter_cull(&mut st, &app, 2);
    }
    let (visible, offscreen, visible_name) = {
        let st = state.borrow();
        let tiles = developed_tiles(&st);
        let vis = tiles[0];
        let off = (0..st.cells.len()).find(|c| !tiles.contains(c)).unwrap();
        let name = crate::panel::browser::file_name(st.path_of(vis));
        (st.key_of(vis).unwrap(), st.key_of(off).unwrap(), name)
    };
    // Off-screen failure: no toast.
    crate::panel::deliver::deliver(
        &app,
        greycard_engine::worker::Outcome::EditedFailed {
            frame: offscreen,
            error: Some("unsupported raw".into()),
        },
    );
    assert!(state.borrow().window.toasts.texts().is_empty());
    // Visible tile left aside (error: None): no toast.
    crate::panel::deliver::deliver(
        &app,
        greycard_engine::worker::Outcome::EditedFailed {
            frame: visible.clone(),
            error: None,
        },
    );
    assert!(state.borrow().window.toasts.texts().is_empty());
    // Visible tile error: toast names the file.
    crate::panel::deliver::deliver(
        &app,
        greycard_engine::worker::Outcome::EditedFailed {
            frame: visible,
            error: Some("unsupported raw".into()),
        },
    );
    assert_eq!(
        state.borrow().window.toasts.texts(),
        [format!("{visible_name}: could not render the edit")]
    );
    assert!(!app.get_edit_unmade());
    // Developed Loupe failure: toast names the current file.
    let (generation, loupe_name) = {
        let mut st = state.borrow_mut();
        st.culling.cull = None;
        st.culling.developed = Some("edit".into());
        st.current = Some(2);
        let name = crate::panel::browser::file_name(st.path_of(2));
        (st.develop.generation, name)
    };
    crate::panel::deliver::deliver(
        &app,
        greycard_engine::worker::Outcome::Failed {
            generation,
            message: "decode error".into(),
        },
    );
    assert!(
        state
            .borrow()
            .window
            .toasts
            .texts()
            .iter()
            .any(|t| t == &format!("{loupe_name}: could not render the edit"))
    );
    assert!(
        app.get_edit_unmade(),
        "the picture carries the warning mark"
    );
}

#[test]
fn lightbox_return_and_double_click_leave_lightbox_cleanly() {
    let (app, _state, _worker) = modes_window();
    press(&app, "g");
    press(&app, "l");
    assert!(app.get_lightbox());
    // Develop and back with Last view restores Lightbox.
    press(&app, "d");
    assert!(!app.get_lightbox());
    assert_eq!(app.get_workspace(), "develop");
    crate::testing::press_ctrl(&app, "1");
    crate::testing::settle(&app);
    assert!(
        app.get_lightbox(),
        "Back to Library: Last view restores Lightbox"
    );
    // With Back to Library: Grid, returns to Grid instead.
    app.set_library_return("Grid".into());
    press(&app, "d");
    crate::testing::press_ctrl(&app, "1");
    crate::testing::settle(&app);
    assert!(
        !app.get_lightbox() && app.get_grid_open(),
        "Back to Library: Grid"
    );
    // Double-clicking a cell in Lightbox leaves Lightbox cleanly.
    press(&app, "l");
    assert!(app.get_lightbox());
    double_click_cell(&app, 0, false);
    assert!(!app.get_lightbox(), "double-click leaves Lightbox");
    assert_eq!(app.get_library_view(), "loupe");
}

/// With Shift held, a pan or a zoom in Compare moves the open tile
/// alone. Letting go moves the others with it again from where they
/// were, and a fit joins them all. The tile left by Backslash keeps
/// its view and the one opened takes up its own.
#[test]
fn shift_lets_the_open_tile_move_alone() {
    let (app, state, worker) = modes_window();
    crate::testing::open_loupe(&app);
    press(&app, "c");
    crate::testing::settle(&app);
    let (tiles, open) = tiles_and_open(&state);
    let open = open.expect("a frame open");
    let other = *tiles
        .iter()
        .find(|&&t| t != open)
        .expect("a tile beside it");
    let rows: Vec<usize> = {
        let st = state.borrow();
        st.culling.cull.as_ref().unwrap().rows(&st.views.shown)
    };
    let full = Some((1000.0, 500.0));
    let rects = [(0, 0, 500, 500), (500, 0, 500, 500)];
    let draw = |c: usize| follow_view(&mut state.borrow_mut(), &app, c, full, &rows, &rects);
    let view = |st: &State| (st.develop.zoom, st.develop.center);
    let held = |st: &State| {
        st.culling
            .cull
            .as_ref()
            .unwrap()
            .held_views
            .get(&other)
            .map(|&(zoom, at)| (zoom.zoom(0.5), at))
    };
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 1.0;
        st.develop.center = (500.0, 250.0);
    }
    draw(open);
    // Shift held: the other stays at the middle.
    app.set_shift_held(true);
    state.borrow_mut().develop.center = (600.0, 250.0);
    draw(open);
    assert_eq!(held(&state.borrow()), Some((1.0, (0.5, 0.5))));
    // Let go: both move on together, the other from where it was.
    app.set_shift_held(false);
    {
        let mut st = state.borrow_mut();
        st.develop.center = (600.0, 300.0);
        st.develop.zoom = 2.0;
    }
    draw(open);
    assert_eq!(held(&state.borrow()), Some((2.0, (0.5, 0.6))));
    // Backslash: the other opens on its own view, the one left keeps its.
    switch_pinned(&mut state.borrow_mut(), &app, &worker);
    let now = state.borrow().current.unwrap();
    assert_eq!(now, other);
    draw(other);
    {
        let st = state.borrow();
        assert_eq!(view(&st), (2.0, (500.0, 300.0)));
        let left = st
            .culling
            .cull
            .as_ref()
            .unwrap()
            .held_views
            .get(&open)
            .map(|&(zoom, at)| (zoom.zoom(0.5), at));
        assert_eq!(left, Some((2.0, (0.6, 0.6))));
    }
    // A fit joins them.
    state.borrow_mut().develop.zoom = 0.0;
    draw(other);
    assert!(
        state
            .borrow()
            .culling
            .cull
            .as_ref()
            .unwrap()
            .held_views
            .is_empty()
    );
}

#[test]
fn shift_held_views_survive_undecoded_frame_and_clamp() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    press(&app, "c");
    crate::testing::settle(&app);
    let (tiles, open) = tiles_and_open(&state);
    let open = open.expect("a frame open");
    let other = *tiles
        .iter()
        .find(|&&t| t != open)
        .expect("a tile beside it");
    let rows: Vec<usize> = {
        let st = state.borrow();
        st.culling.cull.as_ref().unwrap().rows(&st.views.shown)
    };
    let rects = [(0, 0, 500, 500), (500, 0, 500, 500)];
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 1.0;
        st.develop.center = (500.0, 250.0);
    }
    follow_view(
        &mut state.borrow_mut(),
        &app,
        open,
        Some((1000.0, 500.0)),
        &rows,
        &rects,
    );
    app.set_shift_held(true);
    state.borrow_mut().develop.center = (600.0, 250.0);
    follow_view(
        &mut state.borrow_mut(),
        &app,
        open,
        Some((1000.0, 500.0)),
        &rows,
        &rects,
    );
    // An undecoded frame (full == None) must not wipe held_views.
    follow_view(&mut state.borrow_mut(), &app, open, None, &rows, &rects);
    assert_eq!(
        state
            .borrow()
            .culling
            .cull
            .as_ref()
            .unwrap()
            .held_views
            .get(&other)
            .copied(),
        Some((HeldZoom::Level(1.0), (0.5, 0.5)))
    );
    // Releasing Shift and panning/zooming far clamps held tile values.
    app.set_shift_held(false);
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 16.0;
        st.develop.center = (2000.0, 1000.0);
    }
    follow_view(
        &mut state.borrow_mut(),
        &app,
        open,
        Some((1000.0, 500.0)),
        &rows,
        &rects,
    );
    let (z, (x, y)) = state
        .borrow()
        .culling
        .cull
        .as_ref()
        .unwrap()
        .held_views
        .get(&other)
        .map(|&(zoom, at)| (zoom.zoom(0.5), at))
        .expect("held view kept");
    assert!((0.02..=16.0).contains(&z), "zoom clamped: {z}");
    assert!(
        (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y),
        "center clamped: ({x}, {y})"
    );
    // Shift-zooming from Fit (0.0) holds the other tile at Fit, then
    // releasing Shift and zooming in scales the other tile from its Fit
    // zoom (500 / 1000 = 0.5) by the same factor.
    state.borrow_mut().develop.zoom = 0.0;
    follow_view(
        &mut state.borrow_mut(),
        &app,
        open,
        Some((1000.0, 500.0)),
        &rows,
        &rects,
    );
    app.set_shift_held(true);
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 1.0;
        st.develop.center = (500.0, 250.0);
    }
    follow_view(
        &mut state.borrow_mut(),
        &app,
        open,
        Some((1000.0, 500.0)),
        &rows,
        &rects,
    );
    assert_eq!(
        state
            .borrow()
            .culling
            .cull
            .as_ref()
            .unwrap()
            .held_views
            .get(&other)
            .map(|&(z, _)| z),
        Some(HeldZoom::Fit)
    );
    app.set_shift_held(false);
    state.borrow_mut().develop.zoom = 2.0;
    follow_view(
        &mut state.borrow_mut(),
        &app,
        open,
        Some((1000.0, 500.0)),
        &rows,
        &rects,
    );
    assert_eq!(
        state
            .borrow()
            .culling
            .cull
            .as_ref()
            .unwrap()
            .held_views
            .get(&other)
            .map(|&(z, _)| z.zoom(0.5)),
        Some(1.0),
        "held tile zoomed 2x from its 0.5 fit zoom"
    );
}

#[test]
fn down_swap_keeps_three_selected_compare_tiles() {
    let (app, state, _worker) = modes_window();
    press(&app, "g");
    app.invoke_frame_clicked(4, true, false);
    app.invoke_frame_clicked(0, true, false);
    app.invoke_frame_clicked(2, true, false);
    press(&app, "c");
    assert_eq!(tiles_and_open(&state), (vec![2, 0, 4], Some(0)));
    press(&app, Key::DownArrow);
    assert_eq!(tiles_and_open(&state), (vec![0, 2, 4], Some(2)));
}

#[test]
fn compare_on_single_photo_folder_keeps_app_compare_at_one() {
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        enter_cull(&mut st, &app, 1);
    }
    assert_eq!(app.get_compare(), 1);
    app.invoke_compare_changed(2);
    crate::testing::settle(&app);
    assert_eq!(
        app.get_compare(),
        1,
        "1-photo folder cannot enter 2-up Compare"
    );
}

/// With every tile in step, opening another tile keeps the zoom and the
/// place they share, though the open lays the new frame out afresh.
#[test]
fn opening_another_tile_keeps_the_shared_view() {
    let (app, state, worker) = modes_window();
    crate::testing::open_loupe(&app);
    press(&app, "c");
    crate::testing::settle(&app);
    let (tiles, open) = tiles_and_open(&state);
    let open = open.expect("a frame open");
    let other = *tiles
        .iter()
        .find(|&&t| t != open)
        .expect("a tile beside it");
    let rows: Vec<usize> = {
        let st = state.borrow();
        st.culling.cull.as_ref().unwrap().rows(&st.views.shown)
    };
    let full = Some((1000.0, 500.0));
    let rects = [(0, 0, 500, 500), (500, 0, 500, 500)];
    let draw = |c: usize| follow_view(&mut state.borrow_mut(), &app, c, full, &rows, &rects);
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 2.0;
        st.develop.center = (600.0, 300.0);
    }
    draw(open);
    switch_pinned(&mut state.borrow_mut(), &app, &worker);
    assert_eq!(state.borrow().current, Some(other));
    // The open laid the frame out afresh.
    {
        let mut st = state.borrow_mut();
        st.develop.zoom = 0.0;
        st.develop.center = (500.0, 250.0);
    }
    draw(other);
    let st = state.borrow();
    assert_eq!((st.develop.zoom, st.develop.center), (2.0, (600.0, 300.0)));
    assert!(st.culling.cull.as_ref().unwrap().held_views.is_empty());
}

/// A tile let go with Shift and zoomed in keeps its full picture while
/// the open one is at its fit, and is asked for it there.
#[test]
fn a_tile_let_go_zoomed_in_keeps_its_full_picture_beside_one_at_the_fit() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let mut st = state.borrow_mut();
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    for &t in &tiles {
        developed_copy(&mut st, t, (2048, 1365), Some((6000, 4000)));
    }
    drawn(&mut st, &app);
    let cull = st.culling.cull.as_mut().unwrap();
    cull.held_views
        .insert(other, (HeldZoom::Level(1.0), (0.5, 0.5)));
    assert!(any_zoomed(&st));
    drawn(&mut st, &app);
    assert_eq!(drawn(&mut st, &app).0, vec![other], "asked for");
    full_copy(&mut st, other, (6000, 4000));
    for _ in 0..2 {
        drawn(&mut st, &app);
        let cull = st.culling.cull.as_ref().unwrap();
        assert!(cull.cache.full(other).is_some(), "kept at the fit beside");
    }
    // At its own fit too, nothing is zoomed in and the full copy goes.
    let cull = st.culling.cull.as_mut().unwrap();
    cull.held_views.insert(other, (HeldZoom::Fit, (0.5, 0.5)));
    assert!(!any_zoomed(&st));
    drawn(&mut st, &app);
    assert!(
        st.culling
            .cull
            .as_ref()
            .unwrap()
            .cache
            .full(other)
            .is_none()
    );
}

/// A tile let go with Shift at a free zoom is as large on screen when
/// its full picture lands, of another size than the copy it was let go
/// on, and keeps it.
#[test]
fn a_tile_let_go_at_a_free_zoom_is_as_large_when_its_full_picture_lands() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    let at = tiles.iter().position(|&t| t == other).unwrap();
    {
        let mut st = state.borrow_mut();
        developed_copy(&mut st, 1, (2048, 1365), Some((6000, 4000)));
        // A small crop, which does not say its frame's size.
        developed_copy(&mut st, other, (1000, 1000), None);
        drawn(&mut st, &app);
    }
    wheel(&app, 1.6);
    let mut st = state.borrow_mut();
    drawn(&mut st, &app);
    let before = drawn(&mut st, &app).1[at];
    // The open one moved alone: the other is let go on its small copy,
    // and its full picture lands after.
    app.set_shift_held(true);
    st.develop.center.0 += 10.0;
    assert!(drawn(&mut st, &app).0.contains(&other), "asked for");
    full_copy(&mut st, other, (6000, 4000));
    for _ in 0..2 {
        let width = drawn(&mut st, &app).1[at];
        assert!((width / before - 1.0).abs() < 0.01, "{width} of {before}");
        let cull = st.culling.cull.as_ref().unwrap();
        assert!(cull.cache.full(other).is_some(), "the full copy kept");
    }
    let held = st.culling.cull.as_ref().unwrap().held_views[&other].0;
    assert!(
        matches!(held, HeldZoom::Free(fill) if fill > 1.0),
        "{held:?}"
    );
    app.set_shift_held(false);
}

/// A window of another size, or a panel shown or hidden, leaves the
/// tiles at a free zoom as large on screen, a neighbor of another shape
/// than the open one too.
#[test]
fn a_free_zoom_keeps_every_tile_as_large_in_a_resized_window() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    {
        let mut st = state.borrow_mut();
        developed_copy(&mut st, 1, (2048, 1365), Some((6000, 4000)));
        developed_copy(&mut st, other, (1365, 2048), Some((4000, 6000)));
        drawn(&mut st, &app);
    }
    wheel(&app, 1.6);
    let before = drawn(&mut state.borrow_mut(), &app).1;
    app.window()
        .set_size(slint::LogicalSize::new(2200.0, 950.0));
    crate::testing::settle(&app);
    let mut st = state.borrow_mut();
    for _ in 0..2 {
        let after = drawn(&mut st, &app).1;
        for (after, before) in after.iter().zip(&before) {
            assert!((after / before - 1.0).abs() < 0.01, "{after} of {before}");
        }
    }
}

/// A raw's small camera picture landing on a tile at a level takes the
/// developed copy's place at the same size.
#[test]
fn a_small_camera_picture_lands_as_large_as_the_copy_it_replaces() {
    let (app, state, _worker, _) = compare_developed(2);
    let mut st = state.borrow_mut();
    developed_copy(&mut st, 1, (2048, 1365), Some((6000, 4000)));
    drawn(&mut st, &app);
    zoomed(&mut st, 1.0, false);
    let before = drawn(&mut st, &app).1[0];
    full_copy(&mut st, 1, (1620, 1080));
    for _ in 0..2 {
        let after = drawn(&mut st, &app).1[0];
        assert!((after / before - 1.0).abs() < 0.01, "{after} of {before}");
        assert_eq!(st.develop.zoom, 1.0);
    }
}

/// The open crop's full picture let go at the fit: the tile is drawn
/// from the copy left at once, as it is on every draw after.
#[test]
fn a_crop_back_at_the_fit_is_drawn_from_the_copy_left_at_once() {
    let (app, state, _worker, _) = compare_developed(2);
    let mut st = state.borrow_mut();
    // Tall and narrow, so its fit is another width than the whole
    // frame's in a tile's room.
    crop_copy(&mut st, 1, (512, 2048), (6000, 4000));
    drawn(&mut st, &app);
    zoomed(&mut st, 1.0, false);
    drawn(&mut st, &app);
    full_copy(&mut st, 1, (6000, 4000));
    drawn(&mut st, &app);
    zoomed(&mut st, 0.0, false);
    let first = drawn(&mut st, &app).1[0];
    assert!(st.culling.cull.as_ref().unwrap().cache.full(1).is_none());
    let after = drawn(&mut st, &app).1[0];
    assert!((first / after - 1.0).abs() < 0.01, "{first} then {after}");
}

/// A scroll's reach with Shift held is the open tile's own, before the
/// next draw lets the others go, and at a zoom changed since the last
/// draw it is still the picture's own size.
#[test]
fn a_scroll_reaches_no_further_than_the_tiles_it_moves() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let mut st = state.borrow_mut();
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    developed_copy(&mut st, 1, (1365, 2048), Some((4000, 6000)));
    developed_copy(&mut st, other, (2048, 1365), Some((6000, 4000)));
    drawn(&mut st, &app);
    zoomed(&mut st, 1.0, false);
    drawn(&mut st, &app);
    assert_eq!(largest_following(&st, &app), Some((6000.0, 6000.0)));
    app.set_shift_held(true);
    assert_eq!(largest_following(&st, &app), Some((4000.0, 6000.0)));
    app.set_shift_held(false);
    // Another level, not drawn yet: each picture is still its own size.
    zoomed(&mut st, 0.25, false);
    assert_eq!(largest_following(&st, &app), Some((6000.0, 6000.0)));
}

/// A zoom begun with Shift held ends with the others where they were,
/// though the key is let go before the glide is over; and a glide to
/// the fit takes a tile let go to its own fit with it, not to a jump at
/// the end.
#[test]
fn a_glide_ends_under_the_shift_it_began_with() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    press(&app, "c");
    crate::testing::settle(&app);
    let (tiles, open) = tiles_and_open(&state);
    let open = open.expect("a frame open");
    let other = *tiles.iter().find(|&&t| t != open).unwrap();
    let rows: Vec<usize> = {
        let st = state.borrow();
        st.culling.cull.as_ref().unwrap().rows(&st.views.shown)
    };
    let full = Some((1000.0, 500.0));
    let rects = [(0, 0, 500, 500), (500, 0, 500, 500)];
    let at = (500.0, 250.0);
    // When the glide under way began.
    let began = std::cell::Cell::new(std::time::Instant::now());
    // One step of a glide to `asked`, or its landing with the glide over.
    let step = |zoom: f32, asked: f32, over: bool| {
        let mut st = state.borrow_mut();
        st.develop.zoom = zoom;
        st.develop.center = at;
        st.develop.zoom_glide = (!over).then(|| crate::owners::ZoomGlide {
            from: (0.5, at),
            to: (asked, at),
            asked,
            started: began.get(),
            last: (zoom, at),
        });
        follow_view(&mut st, &app, open, full, &rows, &rects);
    };
    let held = || {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().unwrap();
        cull.held_views.get(&other).map(|&(zoom, _)| zoom)
    };
    step(0.0, 0.0, true);
    app.set_shift_held(true);
    step(0.6, 1.0, false);
    assert_eq!(held(), Some(HeldZoom::Fit));
    app.set_shift_held(false);
    step(0.8, 1.0, false);
    assert_eq!(held(), Some(HeldZoom::Fit), "let go mid-glide");
    step(1.0, 1.0, true);
    assert_eq!(held(), Some(HeldZoom::Fit), "the landing");
    // To the fit: the tile let go, four times its fit and off to a
    // corner, eases to its own fit and the middle as far along as the
    // open one, which goes from twice its fit. Going in by as much as
    // the open one would leave it at 2.8 and then 2.2.
    {
        let mut st = state.borrow_mut();
        let cull = st.culling.cull.as_mut().unwrap();
        cull.held_views
            .insert(other, (HeldZoom::Free(4.0), (0.1, 0.1)));
    }
    let place = || {
        let st = state.borrow();
        st.culling.cull.as_ref().unwrap().held_views[&other].1
    };
    began.set(began.get() + std::time::Duration::from_millis(5));
    step(0.7, 0.0, false);
    let Some(HeldZoom::Free(part)) = held() else {
        panic!("still let go: {:?}", held());
    };
    assert!(part > 1.0 && part < 2.5, "on its way to its fit: {part}");
    let (x, y) = place();
    assert!(x > 0.1 && x < 0.5 && y > 0.1 && y < 0.5, "{x} {y}");
    step(0.55, 0.0, false);
    let Some(HeldZoom::Free(nearer)) = held() else {
        panic!("still let go: {:?}", held());
    };
    assert!(nearer > 1.0 && nearer < 1.6, "{nearer} after {part}");
    assert!(place().0 > x, "nearer the middle");
    step(0.0, 0.0, true);
    assert_eq!(held(), None, "joined at the fit");
}

/// A tile opened from being let go takes its own kind of zoom with it:
/// a free one stays free, a level a level.
#[test]
fn a_tile_let_go_opens_with_its_own_kind_of_zoom() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    press(&app, "c");
    crate::testing::settle(&app);
    let (tiles, open) = tiles_and_open(&state);
    let open = open.expect("a frame open");
    let other = *tiles.iter().find(|&&t| t != open).unwrap();
    let rows: Vec<usize> = {
        let st = state.borrow();
        st.culling.cull.as_ref().unwrap().rows(&st.views.shown)
    };
    let full = Some((1000.0, 500.0));
    let rects = [(0, 0, 500, 500), (500, 0, 500, 500)];
    for (held, zoom, free) in [
        (HeldZoom::Free(1.5), 0.75, true),
        (HeldZoom::Level(1.0), 1.0, false),
    ] {
        let mut st = state.borrow_mut();
        st.develop.zoom = 2.0;
        st.develop.zoom_free = !free;
        st.develop.center = (500.0, 250.0);
        let cull = st.culling.cull.as_mut().unwrap();
        cull.drawn_view = None;
        cull.held_views.clear();
        follow_view(&mut st, &app, open, full, &rows, &rects);
        let cull = st.culling.cull.as_mut().unwrap();
        cull.held_views.insert(other, (held, (0.5, 0.5)));
        follow_view(&mut st, &app, other, full, &rows, &rects);
        assert_eq!(st.develop.zoom, zoom, "{held:?}");
        assert_eq!(st.develop.zoom_free, free, "{held:?}");
    }
}

/// The edit's picture found by its key alone says nothing of its
/// frame, and its file is read all the same; one the file's read
/// brought is not read again.
#[test]
fn an_edits_picture_found_unread_has_its_file_read_too() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    for unread in [true, false] {
        let loaded = {
            let st = state.borrow();
            st.culling.prefetch.record();
            let mut p = cull::Preview::new(8, 6, vec![0; 192], (2048, 1365), false);
            p.edited = true;
            p.unread = unread;
            cull::Loaded::Ok {
                file: other,
                frame: st.key_of(other).unwrap(),
                size: 1024,
                preview: Arc::new(p),
            }
        };
        deliver_preview(&app, loaded);
        let mut st = state.borrow_mut();
        cull_refresh(&mut st);
        let asked = st.culling.prefetch.asked();
        let read = asked.iter().any(|w| w.file == other && w.size > 0);
        assert_eq!(read, unread, "unread: {unread}");
    }
}

/// Library's Last view is the Loupe or Compare as it last stood,
/// however it was left for Develop: by a paste, a reset, or a history
/// step, which leave it without the module strip.
#[test]
fn last_view_follows_the_loupe_and_compare_however_they_are_left() {
    let (app, state, worker) = modes_window();
    crate::testing::open_loupe(&app);
    press(&app, "c");
    crate::testing::settle(&app);
    assert_eq!(app.get_library_view(), "compare");
    let leave = || {
        leave_cull(&mut state.borrow_mut(), &app, &worker, None);
        crate::testing::settle(&app);
        assert_eq!(app.get_workspace(), "develop");
    };
    leave();
    crate::testing::press_ctrl(&app, "1");
    crate::testing::settle(&app);
    assert_eq!(app.get_library_view(), "compare", "left from Compare");
    assert_eq!(app.get_compare(), 2);
    // Down to one frame, then left the same way: the Loupe comes back.
    app.invoke_compare_changed(1);
    crate::testing::settle(&app);
    assert_eq!(app.get_library_view(), "loupe");
    leave();
    crate::testing::press_ctrl(&app, "1");
    crate::testing::settle(&app);
    assert_eq!(app.get_library_view(), "loupe", "left from the Loupe");
    assert_eq!(app.get_compare(), 1);
}

/// A view moved out of a glide by the user is under the Shift held
/// then, not the one the glide began with, though the zoom is the
/// level the glide was going to.
#[test]
fn a_view_moved_out_of_a_glide_is_under_the_shift_held_now() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    press(&app, "c");
    crate::testing::settle(&app);
    let (tiles, open) = tiles_and_open(&state);
    let open = open.expect("a frame open");
    let other = *tiles.iter().find(|&&t| t != open).unwrap();
    let rows: Vec<usize> = {
        let st = state.borrow();
        st.culling.cull.as_ref().unwrap().rows(&st.views.shown)
    };
    let full = Some((1000.0, 500.0));
    let rects = [(0, 0, 500, 500), (500, 0, 500, 500)];
    let draw = |center: (f32, f32), to: Option<(f32, f32)>| {
        let mut st = state.borrow_mut();
        st.develop.zoom = 1.0;
        st.develop.center = center;
        st.develop.zoom_glide = to.map(|to| crate::owners::ZoomGlide {
            from: (1.0, (500.0, 250.0)),
            to: (1.0, to),
            asked: 1.0,
            started: std::time::Instant::now(),
            last: (1.0, center),
        });
        follow_view(&mut st, &app, open, full, &rows, &rects);
    };
    let held = || {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().unwrap();
        cull.held_views.contains_key(&other)
    };
    draw((500.0, 250.0), None);
    // A glide across the picture at 1:1, begun without Shift.
    draw((520.0, 250.0), Some((600.0, 250.0)));
    assert!(!held());
    // Shift, and a drag out of the glide: the open one moves alone.
    app.set_shift_held(true);
    draw((540.0, 300.0), None);
    assert!(held(), "let go by the drag");
    app.set_shift_held(false);
}

/// A window resized while a tile has no picture yet leaves its room to
/// be taken up when the picture lands: the others are as large on
/// screen then as before.
#[test]
fn a_resize_with_a_picture_still_to_land_is_taken_up_when_it_lands() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    let at = tiles.iter().position(|&t| t == other).unwrap();
    {
        let mut st = state.borrow_mut();
        developed_copy(&mut st, 1, (2048, 1365), Some((6000, 4000)));
        developed_copy(&mut st, other, (1365, 2048), Some((4000, 6000)));
        drawn(&mut st, &app);
    }
    wheel(&app, 1.6);
    let before = drawn(&mut state.borrow_mut(), &app).1[at];
    // The open one's picture is gone for a draw, across the resize.
    let kept = {
        let mut st = state.borrow_mut();
        let cull = st.culling.cull.as_mut().unwrap();
        let kept = cull.cache.get(1).cloned().unwrap();
        cull.cache.forget(1);
        kept
    };
    app.window()
        .set_size(slint::LogicalSize::new(2200.0, 950.0));
    crate::testing::settle(&app);
    let mut st = state.borrow_mut();
    let c = st.current.unwrap();
    let rows = st.culling.cull.as_ref().unwrap().rows(&st.views.shown);
    let view = (app.get_view_width() as u32, app.get_view_height() as u32);
    let rects = cull::tile_rects(view.0, view.1, rows.len());
    follow_view(&mut st, &app, c, None, &rows, &rects);
    st.culling.cull.as_mut().unwrap().cache.insert(1, kept);
    for _ in 0..2 {
        let after = drawn(&mut st, &app).1[at];
        assert!((after / before - 1.0).abs() < 0.01, "{after} of {before}");
    }
}

/// The file's read for an edit's picture found unread is asked once:
/// when it brings the camera's picture, which does not take the edit's
/// place, it is not asked again.
#[test]
fn an_unread_pictures_file_is_read_once() {
    let (app, state, _worker, tiles) = compare_developed(2);
    let other = *tiles.iter().find(|&&t| t != 1).unwrap();
    let deliver = |edited: bool, unread: bool| {
        let loaded = {
            let st = state.borrow();
            let mut p = cull::Preview::new(8, 6, vec![0; 192], (2048, 1365), false);
            p.edited = edited;
            p.unread = unread;
            cull::Loaded::Ok {
                file: other,
                frame: st.key_of(other).unwrap(),
                size: 1024,
                preview: Arc::new(p),
            }
        };
        deliver_preview(&app, loaded);
    };
    let asked = || {
        let mut st = state.borrow_mut();
        st.culling.prefetch.record();
        cull_refresh(&mut st);
        let asked = st.culling.prefetch.asked();
        asked.iter().any(|w| w.file == other && w.size > 0)
    };
    deliver(true, true);
    assert!(asked(), "the file read for it");
    // The file's read brings the camera's picture: the edit's stays up.
    deliver(false, false);
    {
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().unwrap();
        assert!(cull.cache.get(other).is_some_and(|p| p.edited));
    }
    assert!(!asked(), "not read again");
    // One found unread landing late does not take a read one's place.
    deliver(true, false);
    deliver(true, true);
    let st = state.borrow();
    let cull = st.culling.cull.as_ref().unwrap();
    assert!(cull.cache.get(other).is_some_and(|p| !p.unread));
}

/// A raw's small camera picture up alone at a free zoom, its developed
/// copy landing after and saying the frame: the tile is as large on
/// screen, drawn as the frame now.
#[test]
fn a_small_camera_picture_is_as_large_when_its_frame_is_said_after() {
    let (app, state, _worker, _) = compare_developed(2);
    let mut st = state.borrow_mut();
    zoomed(&mut st, 0.9, true);
    full_copy(&mut st, 1, (1620, 1080));
    drawn(&mut st, &app);
    let before = drawn(&mut st, &app).1[0];
    developed_copy(&mut st, 1, (2048, 1365), Some((6000, 4000)));
    for _ in 0..2 {
        let after = drawn(&mut st, &app).1[0];
        assert!((after / before - 1.0).abs() < 0.01, "{after} of {before}");
    }
}

/// Compare as it stands: its tiles, the open frame, and the pair kept.
fn compare_stands(state: &Rc<Shared>) -> (Vec<usize>, Option<usize>, Option<Pair>) {
    let (tiles, open) = tiles_and_open(state);
    let st = state.borrow();
    let cull = st.culling.cull.as_ref().unwrap();
    (tiles, open, cull.pair_at(st.current))
}

/// Compare left for Develop and come back to by Last view stands as it
/// was left: the same tiles, the same frame pinned or none, and the
/// same frame open, on the camera's picture and on the developed one.
#[test]
fn compare_comes_back_from_develop_as_it_was_left() {
    for (picture, pinned) in [
        ("camera", true),
        ("camera", false),
        ("developed", true),
        ("developed", false),
    ] {
        let said = format!("{picture}, pinned {pinned}");
        let (app, state, _worker) = modes_window();
        crate::testing::open_loupe(&app);
        pick_picture(&app, picture);
        press(&app, "c");
        crate::testing::settle(&app);
        if !pinned {
            let mut st = state.borrow_mut();
            let row = st.current.and_then(|c| row_of(&st, c)).unwrap();
            let cull = st.culling.cull.as_mut().unwrap();
            cull.keep_pair(&app, None);
            cull.anchor = row.saturating_sub(1);
        }
        let before = compare_stands(&state);
        assert_eq!(before.2.is_some(), pinned, "{said}");
        press(&app, "d");
        crate::testing::settle(&app);
        assert_eq!(app.get_workspace(), "develop", "{said}");
        crate::testing::press_ctrl(&app, "1");
        crate::testing::settle(&app);
        assert_eq!(app.get_library_view(), "compare", "{said}");
        assert_eq!(compare_stands(&state), before, "{said}");
        assert_eq!(app.get_frame_kept(), pinned, "{said}");
        assert_eq!(app.get_compare(), 2, "{said}");
    }
}

/// Three frames compared, and a set of three, come back from Develop as
/// three, the set still the set.
#[test]
fn three_compared_come_back_from_develop_as_three() {
    for set in [false, true] {
        let (app, state, _worker) = modes_window();
        press(&app, "g");
        app.invoke_frame_clicked(4, true, false);
        app.invoke_frame_clicked(0, true, false);
        app.invoke_frame_clicked(2, true, false);
        press(&app, "c");
        crate::testing::settle(&app);
        if set {
            let mut st = state.borrow_mut();
            let cull = st.culling.cull.as_mut().unwrap();
            cull.keep_pair(&app, None);
            cull.set = Some(vec![0, 2, 4]);
            cull.stack_of = Some("a stack".to_string());
        }
        let before = compare_stands(&state);
        assert_eq!(before.0.len(), 3, "set {set}");
        press(&app, "d");
        crate::testing::settle(&app);
        assert_eq!(app.get_workspace(), "develop", "set {set}");
        crate::testing::press_ctrl(&app, "1");
        crate::testing::settle(&app);
        assert_eq!(app.get_library_view(), "compare", "set {set}");
        assert_eq!(app.get_compare(), 3, "set {set}");
        assert_eq!(compare_stands(&state), before, "set {set}");
        let st = state.borrow();
        let cull = st.culling.cull.as_ref().unwrap();
        assert_eq!(cull.set.is_some(), set);
        assert_eq!(cull.stack_of.is_some(), set);
    }
}

/// Another frame opened in the develop view: the pinned frame stays
/// pinned on the way back, with the frame now open beside it.
#[test]
fn a_pinned_frame_stays_pinned_with_another_frame_opened_in_develop() {
    let (app, state, _worker) = modes_window();
    crate::testing::open_loupe(&app);
    press(&app, "c");
    crate::testing::settle(&app);
    let (_, _, pair) = compare_stands(&state);
    let kept = pair.expect("a frame pinned").kept;
    press(&app, "d");
    crate::testing::settle(&app);
    press(&app, "right");
    crate::testing::settle(&app);
    let now = state.borrow().current.unwrap();
    assert_ne!(now, kept);
    crate::testing::press_ctrl(&app, "1");
    crate::testing::settle(&app);
    let (tiles, open, pair) = compare_stands(&state);
    assert_eq!(open, Some(now), "the open frame left where it is");
    assert_eq!(pair, Some(Pair { kept, beside: now }));
    assert_eq!(tiles, vec![kept, now]);
}

/// `LineFor` changes on zoom, decode state, picture size, or tile
/// count, and stays equal across redraws.
#[test]
fn a_message_stays_until_the_view_changes() {
    let mut cull = Cull::new("".into(), 1024);
    let named = |size| {
        [Named {
            file: 0,
            size,
            small: false,
            own: true,
            local: cull::Origin::Camera,
            version: None,
        }]
    };
    let names = named((6000, 4000));
    let line =
        |cull: &Cull, zoom, shown, names: &[Named]| LineFor::new(cull, 0, zoom, shown, names);
    let was = line(&cull, 0.0, true, &names);
    assert_eq!(was, line(&cull, 0.0, true, &names), "a redraw");
    assert_ne!(was, line(&cull, 1.0, true, &names), "a zoom");
    assert_ne!(was, line(&cull, 0.0, false, &[]), "a frame still decoding");
    assert_ne!(was, line(&cull, 0.0, true, &named((4000, 6000))));
    cull.compare = 2;
    assert_ne!(was, line(&cull, 0.0, true, &names), "more frames");
    assert_eq!(cull_status(&cull, 0), "", "nothing at rest");
    assert_eq!(camera_pill(&cull, 0, Path::new("/x/a.CR3")), "Decoding...");
    cull.failed
        .insert(0, "no camera preview in the file".into());
    assert_eq!(camera_pill(&cull, 0, Path::new("/x/a.CR3")), "");
    assert!(cull_status(&cull, 0).starts_with("no camera preview ("));
}

/// The pill names the drawn picture in the Loupe, clears with an empty
/// filter, and stays off a developed picture. Skipped without a GPU.
#[test]
fn the_pill_follows_the_picture_drawn() {
    let Some(kept) = Kept::new("picture-pill", 3) else {
        return;
    };
    let (app, state) = (&kept.app, &kept.state);
    kept.redraw();
    assert_eq!(app.get_picture_pill(), "Decoding...");
    kept.show(1, [90, 90, 90]);
    assert_eq!(app.get_picture_pill(), "Small camera preview");
    let shown = std::mem::take(&mut state.borrow_mut().views.shown);
    app.set_status("no frame passes the filter".into());
    kept.redraw();
    assert_eq!(app.get_picture_pill(), "", "no frame shown");
    assert_eq!(app.get_status(), "no frame passes the filter");
    state.borrow_mut().views.shown = shown;
    kept.redraw();
    assert_eq!(app.get_picture_pill(), "Small camera preview");
    assert_eq!(app.get_status(), "", "a frame shown again");
    clear_placeholder_words(app);
    assert_eq!(app.get_picture_pill(), "");
}

/// Compare on Developed with one frame left to show keeps its tile, so
/// its develop is still reported. Skipped without a GPU.
#[test]
fn one_frame_left_in_compare_on_developed_keeps_its_tile() {
    let Some(kept) = Kept::new("one-tile", 1) else {
        return;
    };
    let (app, state) = (&kept.app, &kept.state);
    {
        let mut st = state.borrow_mut();
        let cull = st.culling.cull.as_mut().unwrap();
        cull.compare = 2;
        cull.edits = true;
        let picture = |edited| {
            let mut p = cull::Preview::new(8, 6, vec![0; 8 * 6 * 4], (8, 6), false);
            p.edited = edited;
            Arc::new(p)
        };
        cull.cache.insert(0, picture(false));
        assert!(camera_pill(cull, 0, Path::new("/x/a.CR3")).starts_with("Small"));
        cull.cache.insert(0, picture(true));
        assert_eq!(camera_pill(cull, 0, Path::new("/x/a.CR3")), "");
    }
    kept.redraw();
    assert_eq!(state.borrow().culling.compare_tiles.iter().count(), 1);
    assert_eq!(app.get_picture_pill(), "", "the tile has its own");
}

/// Film switched on in Cull goes to the culled frame at the format that
/// frame's size picks, not the last-opened one's; one that has its film
/// already keeps its own format.
#[test]
fn a_film_switched_on_in_cull_picks_by_the_culled_frame() {
    use greycard_edit::FilmFormat;
    let app = window(3);
    let (state, _worker) = state_for(&app, folder(3));
    app.invoke_select(0);
    crate::panel::film::offer(&app, greycard_engine::film::made_pack());
    let mut st = state.borrow_mut();
    for (f, long) in [(0, 6000), (1, 21_016), (2, 21_016)] {
        let path = st.path_of(f).clone();
        st.develop.opened_sizes.retain(|(p, _)| *p != path);
        st.develop.opened_sizes.push((path, Some((long, 4000))));
    }
    let mut own = Edit::default();
    own.film.negative = "test_film".into();
    own.film.paper = "test_paper".into();
    own.film.base = Some(0.0);
    st.sidecars[2].record(own);
    enter_cull(&mut st, &app, 1);
    let plain = st.develop.edit.clone();
    for (frame, want) in [
        (0, FilmFormat::Mm35),
        (1, FilmFormat::SixNine),
        (2, FilmFormat::Mm35),
    ] {
        st.current = Some(frame);
        crate::panel::film::show(&app, &plain.film);
        app.set_film_enabled(true);
        let edit = control_over_frame(&mut st, &app).expect("the switch moved");
        assert!(edit.film.acts());
        assert_eq!(edit.film.format, want, "{frame}");
    }
}
