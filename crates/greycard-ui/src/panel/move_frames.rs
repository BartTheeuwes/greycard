//! Move to folder: the selected frames moved to a chosen folder with
//! their sidecars, XMPs, and camera companion JPEGs, off the window's
//! thread so cross-device moves never stall the UI.
//!
//! Disk operations live in [`crate::move_frames`]; this module handles
//! the folder chooser, drag-and-drop onto folders and roots (confirming
//! drops that cross drives), the in-flight guard (including snapshotting
//! edits made while a move is running so they survive folder switches and
//! waiting cleanly at window close), per-frame catalog recording, progress
//! updates, and updating the index, stacks, and browser list when the move
//! lands.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use greycard_edit::{Placement, Sidecar};
use greycard_edit_io::xmp;
use slint::ComponentHandle;

use crate::move_frames::{self, MoveOptions, MoveResult};
use crate::panel::browser::{camera_tag, chosen_frames, file_name, rebuild_browser};
use crate::panel::cull::drop_files;
use crate::panel::edit::{read_edit, save_edit};
use crate::sort::View;
use crate::worker::Worker;
use crate::{App, Shared, State, chooser, tr};

/// Snapshot of a frame's in-memory sidecar state, captured whenever the
/// user edits or rates a frame while its move or its delete is in flight so
/// the edit still reaches disk even if the user opens another folder before
/// that lands.
pub(crate) struct PendingSave {
    sidecar: Sidecar,
    placement: Placement,
    xmp_sidecars: bool,
    turn: Option<xmp::Turn>,
    taken: Option<String>,
}

/// A cross-drive drag-and-drop waiting for the user's answer on the
/// confirmation sheet.
pub(crate) struct PendingConfirm {
    pub(crate) frames: Vec<PathBuf>,
    pub(crate) dest: PathBuf,
}

/// State of a move job currently running off the window's thread.
pub(crate) struct InFlight {
    /// Source paths handed to the background thread.
    pub(crate) planned: HashSet<PathBuf>,
    /// Source paths edited in memory while the move was running, with a
    /// snapshot of their sidecar so [`land`] can flush them even if the
    /// user switched to another folder in the meantime.
    pub(crate) dirty: HashMap<PathBuf, PendingSave>,
    /// Source paths already reported to `indexer.moved` as individual
    /// frames landed.
    pub(crate) recorded: HashSet<PathBuf>,
    /// Where each of `recorded` went, and from where: a frame there is
    /// the one that was edited here ([`source_of`]).
    pub(crate) arrived: HashMap<PathBuf, PathBuf>,
    /// Cooperative cancel flag checked between frames.
    pub(crate) cancel: Arc<AtomicBool>,
    /// True when the user asked to close the window while the move was
    /// running; `land` quits the event loop once the current frame lands.
    pub(crate) closing: bool,
    /// Periodic timer updating the status line during multi-frame moves.
    _progress: slint::Timer,
}

/// The source path of the frame at `path` that the move `m` holds: its
/// own while it is one of those moving, or, where it has landed already
/// with an edit made here still to be written, the one it left. Until
/// the landing writes that edit, its frame is held in both places, so a
/// later edit joins it and is not written ahead of it.
fn source_of<'a>(m: &'a InFlight, path: &'a Path) -> Option<&'a Path> {
    if m.planned.contains(path) {
        return Some(path);
    }
    m.arrived
        .get(path)
        .filter(|from| m.dirty.contains_key(*from))
        .map(PathBuf::as_path)
}

/// Whether file `file`'s sidecar is held by an in-flight move.
pub(crate) fn held_file(st: &State, file: usize) -> bool {
    st.sheets.moving.as_ref().is_some_and(|m| {
        st.files
            .get(file)
            .is_some_and(|f| source_of(m, f).is_some())
    })
}

/// Record that `file` was edited in memory while held by an in-flight move,
/// snapshotting its sidecar so [`land`] flushes the edit once the file
/// reaches its destination, even if the user opens another folder first.
pub(crate) fn mark_dirty(st: &mut State, file: usize) {
    let Some(path) = st.files.get(file).cloned() else {
        return;
    };
    let Some(from) = st
        .sheets
        .moving
        .as_ref()
        .and_then(|m| source_of(m, &path))
        .map(Path::to_path_buf)
    else {
        return;
    };
    let Some(snapshot) = snapshot(st, file) else {
        return;
    };
    if let Some(m) = st.sheets.moving.as_mut() {
        m.dirty.insert(from, snapshot);
    }
}

/// File `file`'s sidecar as it is in memory, with what its write needs of
/// the window, to be written later by [`flush_detached_save`].
pub(crate) fn snapshot(st: &mut State, file: usize) -> Option<PendingSave> {
    let sidecar = st.sidecars.get(file)?.clone();
    let turn = st
        .file_cell(file)
        .and_then(|c| camera_tag(st, c))
        .map(|o| xmp::Turn::new(o, sidecar.xmp_turn()));
    let taken = crate::panel::time_shift::camera_time(st, file);
    Some(PendingSave {
        sidecar,
        placement: st.window.placement,
        xmp_sidecars: st.window.xmp_sidecars,
        turn,
        taken,
    })
}

/// The sidecar of the frame at `path` as edited while a move held it,
/// not on disk until the move lands: what a list read meanwhile shows
/// in place of the file's, where the frame was and where it has gone.
pub(crate) fn edit_waiting(st: &State, path: &Path) -> Option<Sidecar> {
    let m = st.sheets.moving.as_ref()?;
    m.dirty.get(source_of(m, path)?).map(|p| p.sidecar.clone())
}

/// Every frame's [`edit_waiting`], by path.
pub(crate) fn edits_waiting(st: &State) -> Vec<(PathBuf, Sidecar)> {
    st.sheets.moving.as_ref().map_or_else(Vec::new, |m| {
        let gone_to = m
            .arrived
            .iter()
            .filter_map(|(to, from)| Some((to, m.dirty.get(from)?)));
        m.dirty
            .iter()
            .chain(gone_to)
            .map(|(path, p)| (path.clone(), p.sidecar.clone()))
            .collect()
    })
}

/// File `file`'s sidecar in the list replaced by `sidecar`, the edit
/// made while its frame moved, and shown.
fn put_over(st: &mut State, file: usize, sidecar: Sidecar) {
    if st.sidecars[file] == sidecar {
        return;
    }
    st.sidecars[file] = sidecar;
    st.from_row[file] = crate::rows::FromRow::read();
    crate::sidecars::taken_from_disk(st, file);
}

/// Called on window close: if a move is running, cancel remaining frames
/// and keep the window open until the frame in hand lands cleanly, so
/// moved frames reach the catalog and no temporary files are left behind.
pub(crate) fn close_asked(st: &mut State, app: &App) -> bool {
    let Some(m) = st.sheets.moving.as_mut() else {
        return false;
    };
    m.cancel.store(true, Ordering::Relaxed);
    m.closing = true;
    app.set_status(tr!("finishing the move... the window closes once it has landed").into());
    true
}

/// Each of `roots` as written and resolved, resolved once for every
/// path [`under`] is asked about.
fn resolved(roots: &[PathBuf]) -> Vec<(PathBuf, PathBuf)> {
    roots
        .iter()
        .map(|r| {
            let rc = dunce::canonicalize(r).unwrap_or_else(|_| r.clone());
            (r.clone(), rc)
        })
        .collect()
}

/// Whether `path` lies under any of `roots` (from [`resolved`]), as
/// written or resolved.
fn under(path: &Path, roots: &[(PathBuf, PathBuf)]) -> bool {
    let path_c = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    roots
        .iter()
        .any(|(r, rc)| path.starts_with(r) || path_c.starts_with(rc))
}

/// Check that none of `frames` sits in an archive root: an archive is a
/// backup, so taking a frame out of it is refused as putting one in is.
fn sources_allowed(st: &State, frames: &[PathBuf]) -> Result<(), String> {
    let archives = resolved(st.views.library.roots.archives());
    if archives.is_empty() {
        return Ok(());
    }
    if frames.iter().any(|f| under(f, &archives)) {
        return Err(tr!("frames cannot be moved out of an archive root"));
    }
    Ok(())
}

/// Check that `dest` is allowed as a move destination: never inside an
/// archive root, and when library roots are configured, always inside one
/// of the non-archive roots so moved frames stay in the library with their
/// catalog rows. An archive path, as written or resolved, is refused. For
/// the library, `dest` is judged by the folder it resolves to, so a link
/// inside a root that leads out of the library is refused. A `dest` that
/// cannot be resolved (some Windows drives that are there do not) is
/// judged as written; a missing folder is refused by the move itself.
fn dest_allowed(st: &State, dest: &Path) -> Result<(), String> {
    let archives = st.views.library.roots.archives();
    if under(dest, &resolved(archives)) {
        return Err(tr!("frames cannot be moved into an archive root"));
    }
    let roots = st.views.library.roots.list();
    if !roots.is_empty() {
        let dest_c = dunce::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
        // A resolved path holds no link, so it starts with a root as
        // written only when it is really in it.
        let in_root = resolved(roots).iter().any(|(r, rc)| {
            !archives.contains(r) && (dest_c.starts_with(rc) || dest_c.starts_with(r))
        });
        if !in_root {
            return Err(tr!("destination is outside the library roots"));
        }
    }
    Ok(())
}

/// Whether `dest` falls under an offline root.
fn dest_is_offline(st: &State, dest: &Path) -> bool {
    let dest_c = dunce::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
    st.views.library.offline.iter().any(|r| {
        let rc = dunce::canonicalize(r).unwrap_or_else(|_| r.clone());
        dest.starts_with(r) || dest_c.starts_with(&rc)
    })
}

/// Whether moving any of `frames` into `dest` crosses drives or filesystems.
fn crosses_drives(frames: &[PathBuf], dest: &Path) -> bool {
    #[cfg(test)]
    if let Some(cross) = tests::CROSS.with(std::cell::Cell::get) {
        return cross;
    }
    frames.iter().any(|f| {
        let parent = f
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        crate::import::same_device(parent, dest) == Some(false)
    })
}

/// Open the confirmation sheet for a cross-drive drag-and-drop.
fn open_confirm(st: &mut State, app: &App, frames: Vec<PathBuf>, dest: PathBuf) {
    let n = frames.len();
    let shown_dest = dunce::simplified(&dest).display().to_string();
    let title = tr!("Move {n} frame to another drive?" | "Move {n} frames to another drive?" % n);
    let note = tr!(
        "Moving across drives copies and verifies each file before removing the original, and cannot be undone."
    );
    st.sheets.move_confirm = Some(PendingConfirm { frames, dest });
    app.set_move_confirm_title(title.into());
    app.set_move_confirm_dest(shown_dest.into());
    app.set_move_confirm_note(note.into());
    app.set_move_confirm_open(true);
}

/// Handle the user's answer on the cross-drive move confirmation sheet.
pub(crate) fn confirm_answered(st: &mut State, app: &App, worker: &Worker, confirmed: bool) {
    app.set_move_confirm_open(false);
    let Some(pending) = st.sheets.move_confirm.take() else {
        return;
    };
    if confirmed {
        start_move(st, app, worker, pending.frames, pending.dest);
    } else {
        crate::panel::plate::say_done(st, app, tr!("move canceled"));
    }
}

/// Ask the user for a destination folder and move the chosen frames there.
pub(crate) fn ask(app: &App, state: &Rc<Shared>, _worker: &Rc<Worker>) {
    let (frames, start) = {
        let st = state.borrow();
        if st.sheets.deleting.is_some() {
            app.set_status(tr!("a delete is still under way").into());
            return;
        }
        if st.sheets.moving.is_some() {
            app.set_status(tr!("a move is still under way").into());
            return;
        }
        let indices: Vec<usize> = st
            .files_of(&chosen_frames(&st))
            .into_iter()
            .filter(|&i| !crate::rows::file_is_offline(&st, i))
            .collect();
        if indices.is_empty() {
            app.set_status(tr!("no frame to move").into());
            return;
        }
        let frames: Vec<PathBuf> = indices
            .iter()
            .filter_map(|&i| st.files.get(i).cloned())
            .collect();
        if let Err(why) = sources_allowed(&st, &frames) {
            app.set_status(why.into());
            return;
        }
        let start = frames
            .first()
            .and_then(|f| f.parent())
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        (frames, start)
    };

    let app_weak = app.as_weak();
    app.set_status(tr!("choosing a folder to move to...").into());
    chooser::choose_folder(tr!("Move to folder"), start, move |chosen| {
        let app_weak = app_weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let (Some(state), Some(worker)) = (
                crate::STATE.with(|s| s.borrow().clone()),
                crate::WORKER.with(|w| w.borrow().clone()),
            ) else {
                return;
            };
            picked(&mut state.borrow_mut(), &app, &worker, frames, chosen);
        });
    });
}

/// The folder chooser's answer for Move to folder...: a chosen folder
/// goes through [`begin`], so it is checked and asked about as a drop is.
fn picked(
    st: &mut State,
    app: &App,
    worker: &Worker,
    frames: Vec<PathBuf>,
    chosen: anyhow::Result<Option<PathBuf>>,
) {
    match chosen {
        Ok(Some(dest)) => begin(st, app, worker, frames, dest),
        Ok(None) => crate::panel::plate::say_done(st, app, tr!("move canceled")),
        Err(e) => {
            tracing::warn!("file chooser: {e:#}");
            app.set_status(chooser::chooser_failed(&e).into());
        }
    }
}

/// Start moving `frames` into `dest` from a drop or the folder chooser:
/// check the move, then ask first when it crosses drives.
fn begin(st: &mut State, app: &App, worker: &Worker, frames: Vec<PathBuf>, dest: PathBuf) {
    if let Err(why) = check(st, &frames, &dest) {
        app.set_status(why.into());
        return;
    }
    if crosses_drives(&frames, &dest) {
        open_confirm(st, app, frames, dest);
    } else {
        start_move(st, app, worker, frames, dest);
    }
}

/// Why moving `frames` into `dest` cannot start now, if it cannot.
fn check(st: &State, frames: &[PathBuf], dest: &Path) -> Result<(), String> {
    if st.sheets.deleting.is_some() {
        return Err(tr!("a delete is still under way"));
    }
    if st.sheets.moving.is_some() {
        return Err(tr!("a move is still under way"));
    }
    if dest_is_offline(st, dest) {
        return Err(tr!("that folder is offline"));
    }
    dest_allowed(st, dest)?;
    if frames.is_empty() {
        return Err(tr!("no frame to move"));
    }
    sources_allowed(st, frames)
}

/// Resolve the files that dragging display row `source_row` would move:
/// the whole selection when `source_row` is part of it, otherwise that
/// single frame, skipping offline files.
fn drag_frames(st: &State, source_row: i32) -> Vec<PathBuf> {
    let Ok(row) = usize::try_from(source_row) else {
        return Vec::new();
    };
    let Some(&cell) = st.views.shown.get(row) else {
        return Vec::new();
    };
    let chosen = chosen_frames(st);
    let indices: Vec<usize> = if chosen.contains(&cell) {
        st.files_of(&chosen)
    } else {
        st.file_at(cell).into_iter().collect()
    };
    indices
        .into_iter()
        .filter(|&i| !crate::rows::file_is_offline(st, i))
        .filter_map(|i| st.files.get(i).cloned())
        .collect()
}

/// How many frames dragging display row `source_row` would move, for the
/// floating drag badge.
pub(crate) fn drag_count(st: &State, source_row: i32) -> i32 {
    drag_frames(st, source_row).len().max(1) as i32
}

/// Common entry point for drag-and-drop onto a folder or root: validates
/// the destination and asks for confirmation before starting a cross-drive
/// copy.
fn handle_drop(st: &mut State, app: &App, worker: &Worker, source_row: i32, dest: PathBuf) {
    let frames = drag_frames(st, source_row);
    begin(st, app, worker, frames, dest);
}

/// Handle dropping a dragged frame (or selection) onto row `folder_row`
/// of the folder tree.
pub(crate) fn drop_on_folder(
    st: &mut State,
    app: &App,
    worker: &Worker,
    source_row: i32,
    folder_row: i32,
) {
    let Some(dest) = crate::tree::row_folder(st, folder_row) else {
        return;
    };
    handle_drop(st, app, worker, source_row, dest);
}

/// Handle dropping a dragged frame (or selection) directly onto a root
/// row in ROOTS, moving the frames into that root's directory.
pub(crate) fn drop_on_root(
    st: &mut State,
    app: &App,
    worker: &Worker,
    source_row: i32,
    root_path: &str,
) {
    if root_path.is_empty() {
        return;
    }
    handle_drop(st, app, worker, source_row, PathBuf::from(root_path));
}

/// A move handed to its background thread.
pub(crate) struct Job {
    chosen: Vec<PathBuf>,
    listed: Vec<PathBuf>,
    dest: PathBuf,
    apart: bool,
    far: bool,
    /// What the index knew of the frames' folders when the move was
    /// asked for.
    marks: Option<HashMap<PathBuf, greycard_library::Mark>>,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicUsize>,
    bytes: Arc<AtomicU64>,
    /// Test hook: the move's beat, to panic mid-frame.
    #[cfg(test)]
    beat: Option<Box<dyn Fn()>>,
}

impl Job {
    /// Run the move, writing each frame's outcome into `out` as it goes.
    fn run_into(&self, on_moved: move_frames::OnMoved<'_>, out: &mut MoveResult) {
        #[cfg(test)]
        let beat: &dyn Fn() = self.beat.as_deref().unwrap_or(&|| {});
        #[cfg(not(test))]
        let beat: &dyn Fn() = &|| {};
        #[allow(clippy::needless_update)]
        let opts = MoveOptions {
            far: self.far,
            cancel: Some(&self.cancel),
            done: Some(&self.done),
            bytes: Some(&self.bytes),
            beat,
            on_moved,
            marks: self.marks.as_ref(),
            ..MoveOptions::default()
        };
        move_frames::move_into(
            &self.chosen,
            &self.listed,
            &self.dest,
            self.apart,
            &opts,
            out,
        );
    }

    #[cfg(test)]
    fn run(self) -> (PathBuf, MoveResult) {
        let mut out = MoveResult::default();
        self.run_into(&|_| {}, &mut out);
        (self.dest, out)
    }

    /// Run the move, and if it panics, keep every outcome written before
    /// the panic and mark the result failed, so [`land`] still runs: it
    /// reports what happened, asks for fresh looks at the folders, and
    /// clears the in-flight guard that keeps the window from closing.
    fn run_guarded(self, on_moved: move_frames::OnMoved<'_>) -> (PathBuf, MoveResult) {
        let mut out = MoveResult::default();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.run_into(on_moved, &mut out);
        }));
        if let Err(panic) = caught {
            let why = panic
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            tracing::error!("move to {}: stopped on a panic: {why}", self.dest.display());
            out.failed = true;
        }
        (self.dest, out)
    }
}

/// Start moving `frames` into `dest` on a background thread.
pub(crate) fn start_move(
    st: &mut State,
    app: &App,
    _worker: &Worker,
    frames: Vec<PathBuf>,
    dest: PathBuf,
) {
    if let Err(why) = check(st, &frames, &dest) {
        app.set_status(why.into());
        return;
    }
    // Flush any pending develop save for the currently open frame before
    // moving its sidecar, just as delete::confirm does.
    if st.develop.save_timer.running()
        && st
            .current
            .and_then(|c| st.path_at(c))
            .is_some_and(|p| frames.iter().any(|f| f == p))
    {
        st.develop.save_timer.stop();
        let edit = read_edit(app, &st.develop.edit, st.develop.target);
        save_edit(st, edit);
    }
    crate::panel::saves::finish(st, None);

    let n = frames.len();
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicUsize::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let far = greycard_ui::mounts::remote(&dest).is_some();

    let progress = slint::Timer::default();
    if n > 1 {
        let done_c = done.clone();
        let app_weak = app.as_weak();
        progress.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(200),
            move || {
                let Some(app) = app_weak.upgrade() else {
                    return;
                };
                let k = done_c.load(Ordering::Relaxed);
                if k > 0 && k < n {
                    app.set_status(
                        tr!("moving {done} of {total} frames...", done = k, total = n).into(),
                    );
                }
            },
        );
    }

    st.sheets.moving = Some(InFlight {
        planned: frames.iter().cloned().collect(),
        dirty: HashMap::new(),
        recorded: HashSet::new(),
        arrived: HashMap::new(),
        cancel: cancel.clone(),
        closing: false,
        _progress: progress,
    });
    app.set_status(tr!("moving {n} frame..." | "moving {n} frames..." % n).into());

    let job = Job {
        marks: crate::delete::marks_of(st.views.index_reader.as_ref(), &frames),
        chosen: frames,
        listed: st.files.clone(),
        dest,
        apart: st.views.jpegs_apart,
        far,
        cancel,
        done,
        bytes,
        #[cfg(test)]
        beat: None,
    };
    if !send_off(app, job) {
        st.sheets.moving = None;
        app.set_status(tr!("the move could not be started; nothing was moved").into());
    }
}

/// Record a single completed frame's `(from, to)` pairs in the catalog
/// immediately as it lands, so an interruption later in a long batch never
/// loses catalog rows for frames already moved. A list that read a frame
/// where it landed before this was heard takes the edit waiting for it.
fn record_moved_frame(st: &mut State, pairs: Vec<(PathBuf, PathBuf)>) {
    if pairs.is_empty() {
        return;
    }
    if let Some(m) = st.sheets.moving.as_mut() {
        for (from, to) in &pairs {
            m.recorded.insert(from.clone());
            m.arrived.insert(to.clone(), from.clone());
        }
    }
    for (_, to) in &pairs {
        if let Some(sidecar) = edit_waiting(st, to)
            && let Some(file) = st.file_by_path(to)
        {
            put_over(st, file, sidecar);
        }
    }
    if let Some(indexer) = &st.views.index {
        indexer.moved(pairs);
    }
}

#[cfg(not(test))]
fn send_off(app: &App, job: Job) -> bool {
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard move".into())
        .spawn(move || {
            let (dest, result) = job.run_guarded(&|pairs| {
                let pairs = pairs.to_vec();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(state) = crate::STATE.with(|s| s.borrow().clone()) else {
                        return;
                    };
                    record_moved_frame(&mut state.borrow_mut(), pairs);
                });
            });
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state), Some(worker)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                    crate::WORKER.with(|w| w.borrow().clone()),
                ) else {
                    return;
                };
                land(&mut state.borrow_mut(), &app, &worker, dest, result);
            });
        });
    match spawned {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!("move: {e}");
            false
        }
    }
}

#[cfg(test)]
fn send_off(_app: &App, job: Job) -> bool {
    tests::SENT.with(|s| s.borrow_mut().push(job));
    true
}

/// Flush a snapshotted sidecar directly to `target` when the user opened
/// another folder while the move, or the delete, was running and the frame
/// is no longer in `st.files`.
pub(crate) fn flush_detached_save(st: &mut State, target: &Path, mut pending: PendingSave) {
    if pending.xmp_sidecars {
        let taken = pending.taken;
        let sidecar = &mut pending.sidecar;
        let base = sidecar.xmp_base();
        let (meta, had) = (&sidecar.meta, sidecar.xmp.as_ref());
        match xmp::save_merged(target, meta, pending.turn, || taken, had, base.as_ref()) {
            Ok(Some((mark, took))) => {
                sidecar.xmp_written(mark, took);
                sidecar.make_owed_turn(|_| None);
            }
            Ok(None) => {}
            Err(e) => {
                xmp::not_written(target, &e);
                crate::panel::saves::owe_xmp(st, target);
            }
        }
    }
    let stamp = greycard_edit::sync::Stamp::now();
    match pending
        .sidecar
        .save_checked_said(target, pending.placement, &stamp)
    {
        Ok(_) => {
            if let Some(indexer) = &st.views.index
                && let Some(dir) = target.parent()
            {
                indexer
                    .asker()
                    .changes(vec![greycard_library::Change::Folder(dir.to_path_buf())]);
            }
        }
        Err(greycard_edit::NotSaved { error, .. }) => {
            tracing::warn!("{}: sidecar not saved: {error}", file_name(target));
        }
    }
}

/// Whether `dest` falls inside the view currently shown in the browser.
fn dest_in_view(st: &State, dest: &Path) -> bool {
    let dest_c = dunce::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
    match &st.views.view {
        View::Folder => false,
        View::Branch { folder, deep, .. } => {
            if !deep {
                return false;
            }
            let folder_c = dunce::canonicalize(folder).unwrap_or_else(|_| folder.clone());
            dest_c.starts_with(&folder_c)
        }
        View::Roots(Some(root)) => {
            let root_c = dunce::canonicalize(root).unwrap_or_else(|_| root.clone());
            dest_c.starts_with(&root_c)
        }
        View::Roots(None) => {
            let archives = st.views.library.roots.archives();
            st.views.library.roots.list().iter().any(|r| {
                if archives.contains(r) {
                    return false;
                }
                let rc = dunce::canonicalize(r).unwrap_or_else(|_| r.clone());
                dest_c.starts_with(&rc)
            })
        }
        View::Collection { .. } => true,
        View::Queue => false,
    }
}

/// The sidecars a move left behind their frames, as the status line's
/// tail. Empty for none.
pub(crate) fn sidecars_left_words(left: &[(PathBuf, String)]) -> String {
    let Some((sc, why)) = left.first() else {
        return String::new();
    };
    tr!(
        "; {n} sidecar stayed behind ({name}: {why})"
            | "; {n} sidecars stayed behind ({name}: {why})" % left.len(),
        name = file_name(sc),
        why = why
    )
}

/// The files that stayed where a move put them when their frame was put
/// back, as the status line's tail. Empty for none.
pub(crate) fn rollback_left_words(left: &[(PathBuf, String)]) -> String {
    let Some((stranded, why)) = left.first() else {
        return String::new();
    };
    tr!(
        "; {n} file stayed at the destination after rollback failed ({name}: {why})"
            | "; {n} files stayed at the destination after rollback failed ({name}: {why})"
                % left.len(),
        name = file_name(stranded),
        why = why
    )
}

/// Land a completed move on the window's thread: flush any edits made
/// while the move ran, update the index, stacks, and browser list, and
/// report what happened on the status line.
pub(crate) fn land(st: &mut State, app: &App, worker: &Worker, dest: PathBuf, result: MoveResult) {
    // Capture any develop adjustment still debouncing on save_timer before
    // dropping sheets.moving, so save_edit records it in memory and snapshots
    // the moving frame for flushing at its destination below.
    if st.develop.save_timer.running()
        && st.current.and_then(|c| st.path_at(c)).is_some_and(|p| {
            st.sheets
                .moving
                .as_ref()
                .is_some_and(|m| m.planned.contains(p))
        })
    {
        st.develop.save_timer.stop();
        let edit = read_edit(app, &st.develop.edit, st.develop.target);
        save_edit(st, edit);
    }

    let in_flight = st.sheets.moving.take();
    let (planned, dirty, recorded, closing) = match in_flight {
        Some(m) => (m.planned, m.dirty, m.recorded, m.closing),
        None => (HashSet::new(), HashMap::new(), HashSet::new(), false),
    };

    for (path, why) in &result.skipped {
        tracing::warn!("{} left where it is: {why}", file_name(path));
    }

    let shown_dest = dunce::simplified(&dest).display().to_string();
    let mut status = if result.failed {
        tr!("the move stopped on an error")
    } else if result.moved.is_empty() {
        if result.canceled {
            tr!("move canceled")
        } else {
            tr!("nothing moved")
        }
    } else {
        let sidecars = tr!("{n} sidecar" | "{n} sidecars" % result.sidecars);
        tr!(
            "moved {n} frame{companions} and {sidecars} to {folder}"
                | "moved {n} frames{companions} and {sidecars} to {folder}" % result.moved.len(),
            companions = crate::delete::companion_words(result.companions.len()),
            sidecars = sidecars,
            folder = shown_dest
        )
    };
    if let Some((_, why)) = result.skipped.first() {
        status.push_str(&tr!(
            "; {n} left where it was ({why})"
                | "; {n} left where they were ({why}; see the log for each)" % result.skipped.len(),
            why = why
        ));
    }
    if let Some((jpeg, why)) = result.companions_left.first() {
        status.push_str(&tr!(
            "; {n} camera JPEG stayed behind its raw ({name}: {why})"
                | "; {n} camera JPEGs stayed behind their raws ({name}: {why})"
                    % result.companions_left.len(),
            name = file_name(jpeg),
            why = why
        ));
    }
    status.push_str(&sidecars_left_words(&result.sidecars_left));
    if let Some((src, why)) = result.sources_left.first() {
        status.push_str(&tr!(
            "; {n} source file stayed behind ({name}: {why})"
                | "; {n} source files stayed behind ({name}: {why})" % result.sources_left.len(),
            name = file_name(src),
            why = why
        ));
    }
    status.push_str(&rollback_left_words(&result.rollback_left));
    if result.canceled && !result.failed && !result.moved.is_empty() {
        status.push_str(&tr!("; stopped early"));
    }
    tracing::info!("move: {status}");

    // Build path -> index map once (O(m)) instead of linear scanning per
    // moved file (O(n * m)).
    let index_by_path: HashMap<PathBuf, usize> = st
        .files
        .iter()
        .enumerate()
        .map(|(i, p)| (p.clone(), i))
        .collect();

    // Flush any edits/ratings/flags made in memory while the move was
    // running: moved frames are written at their new destination paths,
    // while skipped/unmoved frames are written at their original paths.
    // A frame listed at its destination (its folder opened during the
    // move) is written from that listing, with the snapshot, the latest
    // edit made of it in either place.
    // Frames no longer in `st.files` (because the user switched folders
    // during the move) are flushed directly from their snapshot.
    if !dirty.is_empty() {
        let moved_map: HashMap<&Path, &Path> = result
            .moved
            .iter()
            .map(|(from, to)| (from.as_path(), to.as_path()))
            .collect();
        for (from, pending) in dirty {
            let target = moved_map
                .get(from.as_path())
                .copied()
                .unwrap_or(from.as_path());
            if target != from.as_path()
                && let Some(&i) = index_by_path.get(target)
            {
                put_over(st, i, pending.sidecar);
                crate::sidecars::write_file_now(st, i);
            } else if let Some(&i) = index_by_path.get(&from) {
                if target != from.as_path() {
                    st.move_file(i, target.to_path_buf());
                    crate::sidecars::write_file_now(st, i);
                    st.move_file(i, from);
                } else {
                    crate::sidecars::write_file_now(st, i);
                }
            } else {
                flush_detached_save(st, target, pending);
            }
        }
    }

    // An XMP a moved frame owes is owed at its new path.
    for (from, to) in result.moved.iter().chain(&result.companions) {
        crate::panel::saves::debt_moved(st, from, to);
    }

    // Tell the indexer about any moves not already recorded per-frame so
    // catalog rows keep their IDs (preserving versions, keywords, and looks),
    // then ask for folder passes on every touched folder so tree counts and
    // views update immediately.
    if let Some(indexer) = &st.views.index {
        let unrecorded: Vec<(PathBuf, PathBuf)> = result
            .moved
            .iter()
            .chain(result.companions.iter())
            .filter(|(from, _)| !recorded.contains(from))
            .cloned()
            .collect();
        if !unrecorded.is_empty() {
            indexer.moved(unrecorded);
        }
        let folders = rescan_folders(&planned, &dest, &result);
        if !folders.is_empty() {
            indexer.asker().changes(
                folders
                    .into_iter()
                    .map(greycard_library::Change::Folder)
                    .collect(),
            );
        }
    }

    let matched: Vec<(usize, PathBuf)> = result
        .moved
        .iter()
        .filter_map(|(from, to)| index_by_path.get(from).map(|&i| (i, to.clone())))
        .collect();

    if matched.is_empty() {
        app.set_status(status.clone().into());
    } else if dest_in_view(st, &dest) {
        let indices: Vec<usize> = matched.iter().map(|(i, _)| *i).collect();
        // Stacks are per-folder, so moved frames leave their old folder's stack.
        crate::stacks::left_files(st, &indices);
        for (i, to) in matched {
            st.move_file(i, to);
        }
        crate::tree::loose_changed(st, app);
        let _ = rebuild_browser(st, app);
        crate::edited::note_editing(st, app, worker);
        app.set_status(status.clone().into());
    } else {
        let gone: Vec<usize> = matched.into_iter().map(|(i, _)| i).collect();
        drop_files(st, app, worker, &gone, status.clone());
    }

    // A move that stopped on an error may have taken the frame in hand
    // from its folder without reporting it: the window lets go of any
    // planned frame no longer where it was listed.
    if result.failed {
        let vanished: Vec<usize> = st
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| planned.contains(*f) && gone(f))
            .map(|(i, _)| i)
            .collect();
        if !vanished.is_empty() {
            drop_files(st, app, worker, &vanished, status);
        }
    }

    if closing {
        let _ = slint::quit_event_loop();
    }
}

/// Whether `path` is surely not there: only a not-found answer counts,
/// so a frame on a share that just dropped stays listed with its edits.
pub(crate) fn gone(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// The folders a landed move asks the indexer to look at again: those
/// each moved frame left and reached, and after a move that stopped on an
/// error, every planned frame's folder and the destination too, since the
/// frame in hand may be split between them.
fn rescan_folders(planned: &HashSet<PathBuf>, dest: &Path, result: &MoveResult) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = Vec::new();
    let mut add = |dir: &Path| {
        if !dir.as_os_str().is_empty() && !folders.iter().any(|f| f == dir) {
            folders.push(dir.to_path_buf());
        }
    };
    for (from, to) in &result.moved {
        for dir in [from.parent(), to.parent()].into_iter().flatten() {
            add(dir);
        }
    }
    if result.failed {
        let mut sources: Vec<&Path> = planned.iter().filter_map(|f| f.parent()).collect();
        sources.sort();
        for dir in sources {
            add(dir);
        }
        add(dest);
    }
    folders
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::testing::{state_for, window};
    use greycard_edit::{Placement, Sidecar};

    thread_local! {
        pub(super) static SENT: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
        /// Whether a move crosses drives, for tests that need one to.
        pub(super) static CROSS: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-panel-move-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn land_all(st: &mut State, app: &App, worker: &Worker) {
        let jobs: Vec<Job> = SENT.with(|s| std::mem::take(&mut *s.borrow_mut()));
        for job in jobs {
            let (dest, res) = job.run();
            land(st, app, worker, dest, res);
        }
    }

    #[test]
    fn moving_a_frame_from_folder_view_moves_file_and_sidecar_and_drops_it_from_list() {
        let root = scratch("folder-view");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();
        let a_gcd = Sidecar::path_in(&a, Placement::Beside);
        std::fs::write(&a_gcd, b"sidecar-a").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        start_move(
            &mut state.borrow_mut(),
            &app,
            &worker,
            vec![a.clone()],
            dst.clone(),
        );
        assert!(state.borrow().sheets.moving.is_some());
        assert!(held_file(&state.borrow(), 0));

        land_all(&mut state.borrow_mut(), &app, &worker);
        let st = state.borrow();
        assert!(st.sheets.moving.is_none());
        assert!(!a.exists());
        assert!(!a_gcd.exists());
        let moved_a = dst.join("A.CR3");
        assert!(moved_a.exists());
        assert!(Sidecar::path_in(&moved_a, Placement::Beside).exists());
        assert_eq!(st.files, vec![b]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn moving_a_frame_in_collection_view_keeps_it_listed_at_new_path() {
        let root = scratch("collection-view");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        state.borrow_mut().views.view = View::Collection { id: "col-1".into() };

        start_move(
            &mut state.borrow_mut(),
            &app,
            &worker,
            vec![a.clone()],
            dst.clone(),
        );
        land_all(&mut state.borrow_mut(), &app, &worker);

        let moved_a = dst.join("A.CR3");
        assert!(moved_a.exists());
        assert!(!a.exists());
        assert_eq!(state.borrow().files, vec![moved_a, b]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn dropping_selected_or_unselected_frame_onto_folder_row_moves_right_set() {
        let root = scratch("drop-tree");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        let c = src.join("C.CR3");
        for f in [&a, &b, &c] {
            std::fs::write(f, b"raw").unwrap();
        }
        std::fs::write(Sidecar::path_in(&a, Placement::Beside), b"gcd-a").unwrap();
        std::fs::write(Sidecar::path_in(&b, Placement::Beside), b"gcd-b").unwrap();

        let app = window(3);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone(), c.clone()]);
        {
            let mut st = state.borrow_mut();
            let _ = rebuild_browser(&mut st, &app);
            crate::tree::push_row_for_test(&st, dst.clone());
            st.current = Some(0);
            st.views.picked.push(0);
            st.views.picked.push(1);
            assert_eq!(drag_count(&st, 0), 2);
            assert_eq!(drag_count(&st, 2), 1);

            st.views.library.offline.insert(dst.clone());
            drop_on_folder(&mut st, &app, &worker, 0, 0);
            assert!(st.sheets.moving.is_none());

            st.views.library.offline.remove(&dst);
            drop_on_folder(&mut st, &app, &worker, 0, 0);
            assert!(st.sheets.moving.is_some());
        }

        land_all(&mut state.borrow_mut(), &app, &worker);
        assert!(dst.join("A.CR3").exists());
        assert!(dst.join("B.CR3").exists());
        assert!(Sidecar::path_in(&dst.join("A.CR3"), Placement::Beside).exists());
        assert!(Sidecar::path_in(&dst.join("B.CR3"), Placement::Beside).exists());
        assert!(c.exists());
        assert_eq!(state.borrow().files, vec![c]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn dropping_onto_root_and_spring_loading_preview_work() {
        let root = scratch("drop-root");
        let root_a = root.join("root_a");
        let root_b = root.join("root_b");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();

        let a = root_a.join("A.CR3");
        let b = root_a.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();
        std::fs::write(Sidecar::path_in(&a, Placement::Beside), b"gcd-a").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        {
            let mut st = state.borrow_mut();
            let _ = rebuild_browser(&mut st, &app);
            st.current = Some(0);

            assert!(crate::tree::shown_for(&st).is_none());
            crate::tree::spring_root(&mut st, &app, &root_b);
            assert_eq!(
                crate::tree::shown_for(&st),
                Some((root_b.as_path(), root_b.as_path()))
            );
            crate::tree::clear_spring_root(&mut st, &app);
            assert!(crate::tree::shown_for(&st).is_none());

            drop_on_root(&mut st, &app, &worker, 0, &root_b.to_string_lossy());
            assert!(st.sheets.moving.is_some());
        }

        land_all(&mut state.borrow_mut(), &app, &worker);
        assert!(!a.exists());
        assert!(root_b.join("A.CR3").exists());
        assert!(Sidecar::path_in(&root_b.join("A.CR3"), Placement::Beside).exists());
        assert_eq!(state.borrow().files, vec![b]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn edits_made_during_in_flight_move_are_flushed_at_destination() {
        let root = scratch("edit-in-flight");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());
            // Edit rating while A is in flight; write_file must hold off on
            // disk write but record A as dirty.
            st.sidecars[0].meta.rating = 5;
            crate::sidecars::write_file(&mut st, 0);
            assert!(!Sidecar::path_in(&a, Placement::Beside).exists());
            assert!(st.sheets.moving.as_ref().unwrap().dirty.contains_key(&a));
        }

        land_all(&mut state.borrow_mut(), &app, &worker);

        let moved_a = dst.join("A.CR3");
        assert!(moved_a.exists());
        let loaded = Sidecar::load(&moved_a, &greycard_edit::Edit::default())
            .unwrap()
            .expect("sidecar flushed at destination");
        assert_eq!(loaded.meta.rating, 5);
        assert_eq!(state.borrow().files, vec![b]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn rejects_are_blocked_while_move_is_in_flight_and_sidecars_left_warns_user() {
        let root = scratch("guards-and-warn");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        {
            let mut st = state.borrow_mut();
            st.sidecars[1].meta.flag = greycard_edit::meta::Flag::Reject;
            start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());

            // Concurrent ask_rejects and move_rejects are refused.
            crate::panel::cull::ask_rejects(&st, &app);
            assert!(!app.get_rejects_open());
            assert_eq!(app.get_status(), "a move is still under way");

            crate::panel::cull::move_rejects(&mut st, &app, &worker);
            assert!(
                b.exists(),
                "rejected frame must stay untouched while moving"
            );
        }

        // Discard queued job and land a synthetic result with a failed sidecar
        // to verify the status bar reports sidecars_left instead of silent success.
        SENT.with(|s| s.borrow_mut().clear());
        let moved_a = dst.join("A.CR3");
        greycard_core::testing::rename_retry(&a, &moved_a);
        let res = MoveResult {
            moved: vec![(a.clone(), moved_a)],
            sidecars_left: vec![(
                Sidecar::path_in(&a, Placement::Beside),
                "disk full".to_string(),
            )],
            ..MoveResult::default()
        };
        land(&mut state.borrow_mut(), &app, &worker, dst.clone(), res);
        let status = app.get_status().to_string();
        assert!(
            status.contains("sidecar stayed behind") && status.contains("disk full"),
            "status should warn about stranded sidecar, got: {status}"
        );

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn develop_edits_via_save_edit_and_pending_save_timer_survive_move() {
        let root = scratch("save-edit-in-flight");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();

        // 1. Direct save_edit during an in-flight move marks A dirty via
        //    save_sidecar_if_writable and flushes the exposure edit at dst.
        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            st.current = Some(0);
            start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());

            let mut edit = greycard_edit::Edit::default();
            edit.light.exposure = 1.25;
            save_edit(&mut st, edit);
            assert!(
                !Sidecar::path_in(&a, Placement::Beside).exists(),
                "must not write to source while moving"
            );
            assert!(st.sheets.moving.as_ref().unwrap().dirty.contains_key(&a));
        }
        land_all(&mut state.borrow_mut(), &app, &worker);

        let moved_a = dst.join("A.CR3");
        let loaded = Sidecar::load(&moved_a, &greycard_edit::Edit::default())
            .unwrap()
            .expect("sidecar flushed at destination after save_edit");
        assert!(
            (loaded.current().light.exposure - 1.25).abs() < 1e-4,
            "exposure edit should survive move, got {}",
            loaded.current().light.exposure
        );

        // 2. A slider change still sitting on save_timer when land() runs is
        //    flushed before moving.take() and written at destination.
        let app2 = window(2);
        let (state2, worker2) = state_for(&app2, vec![b.clone(), moved_a.clone()]);
        {
            let mut st = state2.borrow_mut();
            st.window.write_sidecars = true;
            st.current = Some(0);
            start_move(&mut st, &app2, &worker2, vec![b.clone()], dst.clone());

            app2.set_light_enabled(true);
            app2.set_exposure(0.75);
            st.develop.save_timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_secs(10),
                || {},
            );
        }
        land_all(&mut state2.borrow_mut(), &app2, &worker2);

        let moved_b = dst.join("B.CR3");
        let loaded_b = Sidecar::load(&moved_b, &greycard_edit::Edit::default())
            .unwrap()
            .expect("sidecar flushed at destination from pending save_timer");
        assert!(
            (loaded_b.current().light.exposure - 0.75).abs() < 1e-4,
            "pending save_timer exposure should survive move, got {}",
            loaded_b.current().light.exposure
        );

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn held_edit_survives_switching_to_another_folder_before_move_lands() {
        let root = scratch("folder-switch-dirty");
        let src = root.join("src");
        let dst = root.join("dest");
        let other = root.join("other");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::create_dir_all(&other).unwrap();

        let a = src.join("A.CR3");
        let c = other.join("C.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&c, b"raw-c").unwrap();

        let app = window(1);
        let (state, worker) = state_for(&app, vec![a.clone()]);
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());

            // Rate A while it is moving, then switch st.files to `other`
            // before the move lands so A is no longer in the open folder.
            st.sidecars[0].meta.rating = 4;
            crate::sidecars::write_file(&mut st, 0);
            st.files = vec![c.clone()];
            st.sidecars = vec![Sidecar::default()].into();
        }

        land_all(&mut state.borrow_mut(), &app, &worker);

        let moved_a = dst.join("A.CR3");
        assert!(moved_a.exists());
        let loaded = Sidecar::load(&moved_a, &greycard_edit::Edit::default())
            .unwrap()
            .expect("held edit flushed at destination even after switching folders");
        assert_eq!(loaded.meta.rating, 4);

        greycard_core::testing::remove_dir_retry(&root);
    }

    /// Another program's rating and cleared title in the XMP, and a label
    /// given here while the frame moves: the save after the move keeps
    /// all three, the frame still listed or its folder left meanwhile.
    #[test]
    fn a_save_after_a_move_keeps_what_another_program_wrote_in_the_xmp() {
        for left in [false, true] {
            let root = scratch(&format!("xmp-{left}"));
            let (src, dst) = (root.join("src"), root.join("dest"));
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(&dst).unwrap();
            let (a, c) = (src.join("A.CR3"), root.join("C.CR3"));
            std::fs::write(&a, b"raw-a").unwrap();
            std::fs::write(&c, b"raw-c").unwrap();
            let app = window(1);
            let (state, worker) = state_for(&app, vec![a.clone()]);
            {
                let mut st = state.borrow_mut();
                st.window.write_sidecars = true;
                st.window.xmp_sidecars = true;
                st.sidecars[0].meta.rating = 2;
                st.sidecars[0].meta.set_title("Low tide");
                crate::sidecars::write_file(&mut st, 0);
                let xmp_at = a.with_extension("xmp");
                let text = std::fs::read_to_string(&xmp_at).unwrap();
                let theirs = greycard_edit::Meta {
                    rating: 4,
                    ..Default::default()
                };
                let mut text = xmp::write(&text, &theirs, None).unwrap();
                // Cleared: there, and empty.
                let end = text.find("</rdf:Description>").unwrap();
                let empty = "<dc:title xmlns:dc=\"http://purl.org/dc/elements/1.1/\"/>";
                text.insert_str(end, empty);
                std::fs::write(&xmp_at, text).unwrap();
                start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());
                st.sidecars[0].meta.label = greycard_edit::meta::Label::Red;
                crate::sidecars::write_file(&mut st, 0);
                if left {
                    st.files = vec![c.clone()];
                    st.sidecars = vec![Sidecar::default()].into();
                }
            }
            land_all(&mut state.borrow_mut(), &app, &worker);
            let moved = dst.join("A.CR3");
            let want = greycard_edit::Meta {
                rating: 4,
                label: greycard_edit::meta::Label::Red,
                ..Default::default()
            };
            let text = std::fs::read_to_string(moved.with_extension("xmp")).unwrap();
            assert_eq!(xmp::read(&text).unwrap().meta, want, "left {left}");
            let mut back = Sidecar::load_as_file(&moved).unwrap().unwrap();
            assert_eq!(back.meta, want, "left {left}");
            assert!(!xmp::adopt(&moved, &mut back, || None).moved());
            greycard_core::testing::remove_dir_retry(&root);
        }
    }

    #[test]
    fn archive_roots_and_folders_outside_library_roots_are_refused() {
        let root = scratch("root-bounds");
        let lib_a = root.join("lib_a");
        let lib_b = root.join("lib_b");
        let archive = root.join("archive");
        let outside = root.join("outside");
        std::fs::create_dir_all(&lib_a).unwrap();
        std::fs::create_dir_all(&lib_b).unwrap();
        std::fs::create_dir_all(&archive).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let a = lib_a.join("A.CR3");
        std::fs::write(&a, b"raw-a").unwrap();

        let app = window(1);
        let (state, worker) = state_for(&app, vec![a.clone()]);
        {
            let mut st = state.borrow_mut();
            let _ = st.views.library.roots.add(&lib_a).unwrap();
            let _ = st.views.library.roots.add(&lib_b).unwrap();
            let _ = st.views.library.roots.add(&archive).unwrap();
            let archive_root = st.views.library.roots.list().last().unwrap().clone();
            assert!(st.views.library.roots.set_archive(&archive_root, true));

            // Moving into an archive root is refused.
            start_move(&mut st, &app, &worker, vec![a.clone()], archive.clone());
            assert!(st.sheets.moving.is_none());
            assert_eq!(
                app.get_status(),
                "frames cannot be moved into an archive root"
            );

            // Moving outside all library roots is refused.
            start_move(&mut st, &app, &worker, vec![a.clone()], outside.clone());
            assert!(st.sheets.moving.is_none());
            assert_eq!(app.get_status(), "destination is outside the library roots");

            // Moving into another non-archive library root succeeds.
            start_move(&mut st, &app, &worker, vec![a.clone()], lib_b.clone());
            assert!(st.sheets.moving.is_some());
        }
        land_all(&mut state.borrow_mut(), &app, &worker);
        assert!(lib_b.join("A.CR3").exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_folder_is_judged_by_where_it_leads() {
        let root = scratch("dest-link");
        std::fs::create_dir_all(root.join("lib").join("sub")).unwrap();
        std::fs::create_dir_all(root.join("archive")).unwrap();
        std::fs::create_dir_all(root.join("outside")).unwrap();

        let app = window(1);
        let (state, _worker) = state_for(&app, Vec::new());
        let mut st = state.borrow_mut();
        let _ = st.views.library.roots.add(&root.join("lib")).unwrap();
        let _ = st.views.library.roots.add(&root.join("archive")).unwrap();
        // The roots as stored, so each destination starts as a folder
        // row's path does.
        let lib = st.views.library.roots.list()[0].clone();
        let archive = st.views.library.roots.list()[1].clone();
        assert!(st.views.library.roots.set_archive(&archive, true));
        let outside = dunce::canonicalize(root.join("outside")).unwrap();
        std::os::unix::fs::symlink(&outside, lib.join("out")).unwrap();
        std::os::unix::fs::symlink(&archive, lib.join("vault")).unwrap();
        std::os::unix::fs::symlink(&lib, root.join("lib-link")).unwrap();
        std::os::unix::fs::symlink(lib.join("sub"), archive.join("back")).unwrap();

        // A link inside a root that leads out of the library.
        assert_eq!(
            dest_allowed(&st, &lib.join("out")),
            Err("destination is outside the library roots".to_string())
        );
        // A link inside a root that leads into the archive.
        assert_eq!(
            dest_allowed(&st, &lib.join("vault")),
            Err("frames cannot be moved into an archive root".to_string())
        );
        // A folder that cannot be resolved is judged as written.
        assert_eq!(dest_allowed(&st, &lib.join("gone")), Ok(()));
        assert_eq!(
            dest_allowed(&st, &root.join("gone")),
            Err("destination is outside the library roots".to_string())
        );
        assert_eq!(
            dest_allowed(&st, &archive.join("gone")),
            Err("frames cannot be moved into an archive root".to_string())
        );
        // A real folder in the root, and one reached through a link to it.
        assert_eq!(dest_allowed(&st, &lib.join("sub")), Ok(()));
        assert_eq!(
            dest_allowed(&st, &root.join("lib-link").join("sub")),
            Ok(())
        );
        // A link inside the archive is an archive path, wherever it leads.
        assert_eq!(
            dest_allowed(&st, &archive.join("back")),
            Err("frames cannot be moved into an archive root".to_string())
        );

        drop(st);
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn frames_in_an_archive_root_are_not_moved_out() {
        let root = scratch("archive-source");
        let lib = root.join("lib");
        let archive = root.join("archive");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&archive).unwrap();

        let a = archive.join("A.CR3");
        std::fs::write(&a, b"raw-a").unwrap();

        let app = window(1);
        let (state, worker) = state_for(&app, vec![a.clone()]);
        {
            let mut st = state.borrow_mut();
            let _ = st.views.library.roots.add(&lib).unwrap();
            let _ = st.views.library.roots.add(&archive).unwrap();
            let archive_root = st.views.library.roots.list().last().unwrap().clone();
            assert!(st.views.library.roots.set_archive(&archive_root, true));
            let _ = rebuild_browser(&mut st, &app);

            // Move to folder... lands here once a folder is chosen.
            begin(&mut st, &app, &worker, vec![a.clone()], lib.clone());
            assert!(st.sheets.moving.is_none());
            assert_eq!(
                app.get_status(),
                "frames cannot be moved out of an archive root"
            );

            // A drop is refused the same way.
            app.set_status("".into());
            drop_on_root(&mut st, &app, &worker, 0, &lib.to_string_lossy());
            assert!(st.sheets.moving.is_none());
            assert!(st.sheets.move_confirm.is_none());
            assert_eq!(
                app.get_status(),
                "frames cannot be moved out of an archive root"
            );
            st.current = Some(0);
        }
        // Move to folder... refuses before the chooser opens.
        app.set_status("".into());
        ask(&app, &state, &worker);
        assert_eq!(
            app.get_status(),
            "frames cannot be moved out of an archive root"
        );
        assert!(SENT.with(|s| s.borrow().is_empty()));
        assert!(a.exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn a_chosen_folder_on_another_drive_asks_first() {
        let root = scratch("chosen-cross-drive");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        std::fs::write(&a, b"raw-a").unwrap();

        let app = window(1);
        let (state, worker) = state_for(&app, vec![a.clone()]);
        CROSS.with(|c| c.set(Some(true)));
        {
            let mut st = state.borrow_mut();
            begin(&mut st, &app, &worker, vec![a.clone()], dst.clone());
            assert!(app.get_move_confirm_open());
            assert!(st.sheets.moving.is_none());
            confirm_answered(&mut st, &app, &worker, true);
            assert!(st.sheets.moving.is_some());
        }
        CROSS.with(|c| c.set(None));
        land_all(&mut state.borrow_mut(), &app, &worker);
        assert!(dst.join("A.CR3").exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn a_panicking_move_still_lands_and_frees_the_window_to_close() {
        let root = scratch("panic-guard");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        start_move(
            &mut state.borrow_mut(),
            &app,
            &worker,
            vec![a.clone(), b.clone()],
            dst.clone(),
        );
        let job = SENT.with(|s| s.borrow_mut().pop()).unwrap();
        let (dest, res) = job.run_guarded(&|_| panic!("simulated move thread panic"));
        assert_eq!(res.moved, vec![(a.clone(), dst.join("A.CR3"))]);
        assert!(res.failed && !res.canceled);
        land(&mut state.borrow_mut(), &app, &worker, dest, res);

        assert_eq!(app.get_status(), "the move stopped on an error");
        assert!(state.borrow().sheets.moving.is_none());
        assert!(!close_asked(&mut state.borrow_mut(), &app));
        assert_eq!(state.borrow().files, vec![b.clone()]);
        assert!(b.exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn a_panic_mid_frame_keeps_earlier_leftovers_and_rescans_every_folder() {
        let root = scratch("panic-mid-frame");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        // A is taken at the destination, so it is left where it was; B's
        // raw is renamed and the move panics on its sidecar.
        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        let b_gcd = Sidecar::path_in(&b, Placement::Beside);
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(dst.join("A.CR3"), b"other-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();
        std::fs::write(&b_gcd, b"gcd-b").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        start_move(
            &mut state.borrow_mut(),
            &app,
            &worker,
            vec![a.clone(), b.clone()],
            dst.clone(),
        );
        let mut job = SENT.with(|s| s.borrow_mut().pop()).unwrap();
        // B's first beat is before its raw, the second before its sidecar.
        let beats = std::cell::Cell::new(0);
        job.beat = Some(Box::new(move || {
            beats.set(beats.get() + 1);
            if beats.get() == 2 {
                panic!("simulated panic mid-frame");
            }
        }));
        let (dest, res) = job.run_guarded(&|_| {});
        assert!(res.failed);
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        assert_eq!(res.skipped[0].0, a);
        assert!(dst.join("B.CR3").exists() && b_gcd.exists());

        let planned: HashSet<PathBuf> = [a.clone(), b.clone()].into_iter().collect();
        assert_eq!(
            rescan_folders(&planned, &dest, &res),
            vec![src.clone(), dst.clone()]
        );

        land(&mut state.borrow_mut(), &app, &worker, dest, res);
        let status = app.get_status().to_string();
        assert!(
            status.starts_with("the move stopped on an error; 1 left where it was ("),
            "got: {status}"
        );
        assert!(!status.contains("stopped early") && !status.contains("canceled"));
        let st = state.borrow();
        assert!(st.sheets.moving.is_none());
        // B's raw left its folder unreported, so the window lets it go.
        assert_eq!(st.files, vec![a.clone()]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn only_a_frame_not_found_counts_as_gone() {
        let root = scratch("gone");
        let here = root.join("A.CR3");
        std::fs::write(&here, b"raw").unwrap();
        assert!(!gone(&here));
        assert!(gone(&root.join("B.CR3")));
        // Errors other than not-found (a share that dropped answers with
        // one) keep the frame: a file standing in for a folder, and an
        // unreadable folder.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(!gone(&here.join("C.CR3")));
            let shut = root.join("shut");
            std::fs::create_dir_all(&shut).unwrap();
            std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
            let denied = std::fs::symlink_metadata(shut.join("D.CR3"));
            std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
            if let Err(e) = denied
                && e.kind() == std::io::ErrorKind::PermissionDenied
            {
                std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
                let shut_gone = gone(&shut.join("D.CR3"));
                std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
                assert!(!shut_gone);
            }
        }

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn a_folder_picked_for_move_to_folder_goes_through_the_same_checks() {
        let root = scratch("picked-folder");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        std::fs::write(&a, b"raw-a").unwrap();

        let app = window(1);
        let (state, worker) = state_for(&app, vec![a.clone()]);
        let mut st = state.borrow_mut();
        picked(&mut st, &app, &worker, vec![a.clone()], Ok(None));
        assert_eq!(crate::testing::toast(&app), "move canceled");

        CROSS.with(|c| c.set(Some(true)));
        picked(
            &mut st,
            &app,
            &worker,
            vec![a.clone()],
            Ok(Some(dst.clone())),
        );
        CROSS.with(|c| c.set(None));
        assert!(app.get_move_confirm_open());
        assert!(st.sheets.moving.is_none());
        confirm_answered(&mut st, &app, &worker, false);
        assert!(SENT.with(|s| s.borrow().is_empty()));
        assert!(a.exists());
        drop(st);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn cross_drive_confirm_sheet_starts_move_on_confirm_and_cancels_on_decline() {
        let root = scratch("cross-drive-confirm");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        std::fs::write(&a, b"raw-a").unwrap();

        let app = window(1);
        let (state, worker) = state_for(&app, vec![a.clone()]);
        {
            let mut st = state.borrow_mut();
            open_confirm(&mut st, &app, vec![a.clone()], dst.clone());
            assert!(app.get_move_confirm_open());
            assert!(st.sheets.move_confirm.is_some());

            // Declining closes the sheet and starts nothing.
            confirm_answered(&mut st, &app, &worker, false);
            assert!(!app.get_move_confirm_open());
            assert!(st.sheets.move_confirm.is_none());
            assert!(st.sheets.moving.is_none());
            assert_eq!(crate::testing::toast(&app), "move canceled");

            // Confirming closes the sheet and starts the move.
            open_confirm(&mut st, &app, vec![a.clone()], dst.clone());
            confirm_answered(&mut st, &app, &worker, true);
            assert!(!app.get_move_confirm_open());
            assert!(st.sheets.move_confirm.is_none());
            assert!(st.sheets.moving.is_some());
        }
        land_all(&mut state.borrow_mut(), &app, &worker);
        assert!(dst.join("A.CR3").exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The same with the folder opened again before the move lands: the
    /// list is read from the disk, which has not the edit, and the one
    /// held for the move is still the one written.
    #[test]
    fn held_edit_survives_leaving_the_folder_and_coming_back_before_move_lands() {
        let root = scratch("folder-return-dirty");
        let (src, dst, other) = (root.join("src"), root.join("dest"), root.join("other"));
        for d in [&src, &dst, &other] {
            std::fs::create_dir_all(d).unwrap();
        }
        let (a, c) = (src.join("A.CR3"), other.join("C.CR3"));
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&c, b"raw-c").unwrap();

        let app = window(1);
        let (state, worker) = state_for(&app, vec![a.clone()]);
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());
            st.sidecars[0].meta.rating = 4;
            crate::sidecars::write_file(&mut st, 0);
        }
        for f in [&c, &a] {
            let held = crate::rows::from_disk(f, Some(Placement::Beside), &Default::default());
            let files = vec![f.clone()];
            crate::panel::browser::open_loaded(&state, &app, &worker, files, vec![held], true, 0);
        }
        land_all(&mut state.borrow_mut(), &app, &worker);

        let moved_a = dst.join("A.CR3");
        assert!(moved_a.exists());
        let rating = Sidecar::load_as_file(&moved_a)
            .unwrap()
            .map(|s| s.meta.rating);
        assert_eq!(rating, Some(4));

        crate::testing::remove_scratch(state, &root);
    }

    /// A Quick Brush's size set while its frame moves is no step, and is
    /// written where the frame lands all the same.
    #[test]
    fn a_quick_brush_s_size_set_while_its_frame_moves_is_kept() {
        for heard_first in [true, false] {
            let root = scratch("move-brush-size");
            let (src, dst) = (root.join("src"), root.join("dest"));
            for d in [&src, &dst] {
                std::fs::create_dir_all(d).unwrap();
            }
            let a = src.join("A.CR3");
            std::fs::write(&a, b"raw").unwrap();
            let with = |radius: f32| {
                let mut e = greycard_edit::Edit::default();
                e.adjustments.push(greycard_edit::Adjustment {
                    id: 1,
                    quick_brush: Some(greycard_edit::brush::QuickBrush {
                        id: "midtones-minus".into(),
                        radius,
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                e
            };
            let mut old = Sidecar::default();
            old.record(with(0.05));
            old.save(&a).unwrap();
            let app = window(1);
            let (state, worker) = state_for(&app, vec![a.clone()]);
            {
                let mut st = state.borrow_mut();
                st.window.write_sidecars = true;
                st.sidecars[0] = Sidecar::load_as_file(&a).unwrap().unwrap();
                start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());
                assert!(st.sidecars[0].keep_brush_settings(&with(0.2)));
                crate::sidecars::write_file(&mut st, 0);
            }
            let job = SENT.with(|s| s.borrow_mut().pop()).unwrap();
            let (dest, result) = job.run();
            let moved_a = dst.join("A.CR3");
            let hear = || record_moved_frame(&mut state.borrow_mut(), result.moved.clone());
            if heard_first {
                hear();
            }
            let files = vec![moved_a.clone()];
            let held: Vec<_> = files
                .iter()
                .map(|f| crate::rows::from_disk(f, Some(Placement::Beside), &Default::default()))
                .collect();
            crate::panel::browser::open_loaded(&state, &app, &worker, files, held, true, 0);
            if !heard_first {
                hear();
            }
            land(&mut state.borrow_mut(), &app, &worker, dest, result);
            let on_disk = Sidecar::load_as_file(&moved_a).unwrap().unwrap();
            let r = on_disk.current().adjustments[0]
                .quick_brush
                .as_ref()
                .unwrap()
                .radius;
            assert_eq!(r, 0.2, "heard first: {heard_first}");
            crate::testing::remove_scratch(state, &root);
        }
    }

    /// The same with the destination opened before a move of two lands:
    /// the frame that is there already shows the edit made while it
    /// moved, whether its list was read before or after the window heard
    /// of it, takes a second edit there, and is written with both; the
    /// other frame of the folder keeps its own.
    #[test]
    fn held_edit_shows_at_the_destination_before_the_move_lands() {
        for heard_first in [true, false] {
            let root = scratch("folder-destination-dirty");
            let (src, dst) = (root.join("src"), root.join("dest"));
            for d in [&src, &dst] {
                std::fs::create_dir_all(d).unwrap();
            }
            let (a, b) = (src.join("A.CR3"), src.join("B.CR3"));
            let theirs = dst.join("C.CR3");
            for f in [&a, &b, &theirs] {
                std::fs::write(f, b"raw").unwrap();
            }
            let mut old = Sidecar::default();
            old.meta.rating = 1;
            old.save(&a).unwrap();
            let app = window(2);
            let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
            {
                let mut st = state.borrow_mut();
                st.window.write_sidecars = true;
                st.sidecars[0] = Sidecar::load_as_file(&a).unwrap().unwrap();
                let both = vec![a.clone(), b.clone()];
                start_move(&mut st, &app, &worker, both, dst.clone());
                st.sidecars[0].meta.rating = 4;
                crate::sidecars::write_file(&mut st, 0);
            }
            let job = SENT.with(|s| s.borrow_mut().pop()).unwrap();
            let (dest, result) = job.run();
            let moved_a = dst.join("A.CR3");
            let hear = || record_moved_frame(&mut state.borrow_mut(), result.moved.clone());
            if heard_first {
                hear();
            }
            let files = vec![moved_a.clone(), theirs.clone()];
            let held: Vec<_> = files
                .iter()
                .map(|f| crate::rows::from_disk(f, Some(Placement::Beside), &Default::default()))
                .collect();
            crate::panel::browser::open_loaded(&state, &app, &worker, files, held, true, 0);
            if !heard_first {
                hear();
            }
            {
                let mut st = state.borrow_mut();
                assert_eq!(st.sidecars[0].meta.rating, 4, "{heard_first}");
                assert_eq!(st.sidecars[1].meta.rating, 0);
                assert!(held_file(&st, 0) && !held_file(&st, 1));
                st.sidecars[0].meta.title = "There".into();
                crate::sidecars::write_file(&mut st, 0);
                land(&mut st, &app, &worker, dest, result);
                assert_eq!(st.sidecars[0].meta.rating, 4);
                assert!(!held_file(&st, 0));
            }
            let on_disk = Sidecar::load_as_file(&moved_a).unwrap().unwrap();
            assert_eq!(on_disk.meta.rating, 4);
            assert_eq!(on_disk.meta.title, "There");
            assert!(greycard_edit::asides_of(&Sidecar::path_for(&moved_a)).is_empty());
            crate::testing::remove_scratch(state, &root);
        }
    }

    /// The pointer over the window: moved to, pressed at, or released
    /// at a place.
    fn pointer(app: &App, what: &str, (x, y): (f32, f32)) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let (position, button) = (slint::LogicalPosition::new(x, y), PointerEventButton::Left);
        app.window().dispatch_event(match what {
            "down" => WindowEvent::PointerPressed { position, button },
            "up" => WindowEvent::PointerReleased { position, button },
            _ => WindowEvent::PointerMoved { position },
        });
        slint::platform::update_timers_and_animations();
    }

    /// The middle of the third frame's cell, in the grid or the strip.
    fn third(app: &App, grid: bool) -> (f32, f32) {
        use i_slint_backend_testing::ElementHandle;
        if !grid {
            return crate::testing::strip_cell(app, 2);
        }
        let mut cells: Vec<_> = ElementHandle::find_by_element_id(app, "GridSheet::cell")
            .filter(|e| e.size().width > 0.0)
            .map(|e| (e.absolute_position(), e.size()))
            .collect();
        cells.sort_by(|a, b| (a.0.y, a.0.x).partial_cmp(&(b.0.y, b.0.x)).unwrap());
        let (at, size) = cells[2];
        (at.x + size.width / 2.0, at.y + size.height / 2.0)
    }

    /// A window over `count` frames, the grid or the strip, with the
    /// third frame dragged off its place and still held; and where.
    fn dragging(count: usize, grid: bool) -> (App, Rc<Shared>, (f32, f32)) {
        let app = window(count);
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (state, _worker) = state_for(&app, crate::testing::folder(count));
        app.set_grid_open(grid);
        app.invoke_select(0);
        crate::testing::settle(&app);
        let at = third(&app, grid);
        pointer(&app, "move", at);
        pointer(&app, "down", at);
        let held = (at.0 + 30.0, at.1);
        pointer(&app, "move", held);
        let drag = app.global::<crate::FrameDrag>();
        assert!(drag.get_active(), "a drag, grid {grid}");
        assert_eq!(drag.get_source_row(), 2);
        (app, state, held)
    }

    /// The list made afresh under a drag, as when a pass brings new
    /// frames in, takes the cell that held it: the drag ends there, with
    /// its badge down, Back and Forward free, and the folders as they
    /// were before it. The release moves nothing.
    #[test]
    fn a_drag_ends_when_the_list_is_made_afresh() {
        for grid in [false, true] {
            let (app, state, held) = dragging(6, grid);
            crate::tree::spring_root(&mut state.borrow_mut(), &app, Path::new("/elsewhere"));
            assert!(crate::tree::shown_for(&state.borrow()).is_some());
            crate::panel::browser::rebuild_browser(&mut state.borrow_mut(), &app);
            crate::testing::settle(&app);
            let drag = app.global::<crate::FrameDrag>();
            assert!(!drag.get_active(), "ended, grid {grid}");
            assert_eq!(drag.get_source_row(), -1);
            assert!(crate::tree::shown_for(&state.borrow()).is_none());
            pointer(&app, "move", (held.0 + 20.0, held.1));
            pointer(&app, "up", held);
            assert!(!drag.get_active());
            assert!(SENT.with(|s| s.borrow().is_empty()));
            // The next drag is a drag as before.
            let at = third(&app, grid);
            pointer(&app, "move", at);
            pointer(&app, "down", at);
            pointer(&app, "move", (at.0 + 30.0, at.1));
            assert!(drag.get_active(), "the next, grid {grid}");
            pointer(&app, "up", (at.0 + 30.0, at.1));
            assert!(!drag.get_active());
        }
    }

    /// Esc puts a drag back, and the folders a root opened under it.
    #[test]
    fn esc_puts_a_drag_and_its_folders_back() {
        for grid in [false, true] {
            let (app, state, held) = dragging(6, grid);
            crate::tree::spring_root(&mut state.borrow_mut(), &app, Path::new("/elsewhere"));
            assert!(crate::tree::shown_for(&state.borrow()).is_some());
            crate::testing::press(&app, slint::platform::Key::Escape);
            slint::platform::update_timers_and_animations();
            assert!(!app.global::<crate::FrameDrag>().get_active());
            assert!(crate::tree::shown_for(&state.borrow()).is_none());
            pointer(&app, "up", held);
            assert!(SENT.with(|s| s.borrow().is_empty()));
        }
    }

    /// A view scrolled past the dragged frame gives its cell to another
    /// row, and the drag ends; one that keeps the cell, and the other
    /// view's scroll, leave the drag in hand.
    #[test]
    fn a_drag_ends_when_its_cell_is_scrolled_away() {
        use crate::cells::View;
        for grid in [false, true] {
            let (app, _state, held) = dragging(300, grid);
            let (view, other) = if grid {
                (View::Grid, View::Strip)
            } else {
                (View::Strip, View::Grid)
            };
            let drag = app.global::<crate::FrameDrag>();
            let (_, slots) = crate::cells::window(&app, view);
            let (_, others) = crate::cells::window(&app, other);
            crate::cells::show(&app, other, 150, others.max(4));
            crate::cells::show(&app, view, 1, slots);
            slint::platform::update_timers_and_animations();
            assert!(drag.get_active(), "its cell is there, grid {grid}");
            crate::cells::show(&app, view, 5, slots);
            slint::platform::update_timers_and_animations();
            assert!(!drag.get_active(), "its cell is gone, grid {grid}");
            pointer(&app, "up", held);
            assert!(!drag.get_active());
        }
    }
}
