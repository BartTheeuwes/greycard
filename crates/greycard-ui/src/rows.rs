//! The index's rows standing in for sidecars.
//!
//! A frame in the browser's list has a `Sidecar` in `State::sidecars`
//! from the moment it is listed. Where the list came from the index (a
//! view of the roots, a folder the index knows) that sidecar was not
//! read from disk: it is a stand-in built from the frame's row, which
//! mirrors the sidecar's meta, whether it holds a develop and which way
//! up its picture is shown (`greycard_library::RowMeta`). That is all
//! the grid, the strip, the badges and the filter ask of a frame, so a
//! view of ten thousand frames opens without a sidecar read, and a
//! frame under a root that is offline is listed like any other.
//!
//! The sidecar itself is read the first time something needs the whole
//! of it — the edit, the history, the snapshots, the turn, the XMP mark
//! — through [`load_frame`] or [`load_frames`], and from then on the
//! copy in memory is the one that counts, as it always was. The rule
//! for the code that reaches into `st.sidecars`:
//!
//! - `.meta` may be read from any frame's sidecar, stand-in or not.
//! - The turns a picture is shown at come from the row while the frame
//!   stands in (`FromRow::turns`): `thumb_turns`, `thumb_turns_of`.
//! - Anything else (`.current`, `.history`, `.turn`, `.xmp`, the
//!   snapshots, a `record`) wants the frame loaded first. Every action
//!   that wants it is a [`request`]: the frames it is pressed on (each
//!   a file and a version of it, `versions::Key`) and what to do with
//!   them, run when their sidecars are in, on exactly those frames, in
//!   the order the requests were made. Opening a frame is one (the
//!   frame is current from the pick, its panel read-only until its
//!   sidecar lands); so are a key, a turn, a sync, a paste, a preset
//!   and an export over a selection. A request never cancels another.
//!   The frame on screen is loaded, unless its root is offline or its
//!   sidecar is still on its way (`Views::pick_pending`). A file and a
//!   version of it are one sidecar, read once.
//! - The row lists the versions the sidecar keeps, each with its own
//!   marks and key (`FromRow::versions`), so a version's cell stands
//!   in as its file's does; the stand-in sidecar lists them too, with
//!   the default edit, so the cells are the same whether or not the
//!   sidecar was read.
//! - A sidecar that is standing in is never written
//!   (`sidecars::writable`): a save of a stand-in would put the
//!   default edit over the frame's own.
//! - A frame under a root that is offline cannot be loaded. A key, a
//!   turn, a sync, a paste, a preset, an export, a delete or the
//!   rejects' move leaves it out and says so; nothing runs from it as
//!   a source; nothing is written under its root.
//!
//! The stand-in is as right as the row, which is as right as the last
//! pass over the folder or the last save indexed. A pass that finds the
//! sidecar changed rewrites the row, and the window takes the new meta
//! into every frame still standing in ([`apply_row`]); a frame already
//! loaded keeps what memory holds, as a merge always did.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use greycard_edit::Sidecar;
use greycard_edit_io::on_disk::{Lift, Trouble, line_never_developed};
use greycard_library::RowMeta;
use greycard_library::held::Knows;
#[cfg(test)]
pub(crate) use greycard_library::held::{DISK_READS, from_nothing};
pub(crate) use greycard_library::held::{FromRow, Held, from_row, versions_of_row};

/// [`greycard_library::held::from_disk`] as the window reads a frame on
/// its own thread: what waits on the frame's shape asks the frame's
/// header through a memory map (`browser::header_shape`), as the window
/// measures a frame, never the unmapped read that takes a raw whole
/// (§724). The frame's lift is read for a line holding no state, and
/// the camera's stars for a raw with no `.gcd` ([`from_disk_knowing`]
/// with what is known of them). A test's.
#[cfg(test)]
pub(crate) fn from_disk(
    path: &std::path::Path,
    sidecars: Option<greycard_edit::Placement>,
    fresh: &greycard_edit_io::on_disk::Fresh,
) -> Held {
    from_disk_knowing(path, sidecars, fresh, Ask::NOTHING)
}

/// File `file`, standing in from a row a pass has not read for its
/// lift (a row from before the column), given the lift read from its
/// head now, once, and kept for its sidecar's read: for an open, whose
/// panel and first develop take the stand-in's edit before that read
/// lands. Nothing for a loaded frame, nor for a row that knows it.
pub(crate) fn lift_standing_in(st: &mut State, file: usize) {
    let (Some(row), Some(path)) = (st.from_row.get(file), st.files.get(file)) else {
        return;
    };
    if row.read || row.start.is_some() {
        return;
    }
    let start = greycard_edit_io::on_disk::frame_start(path);
    let path = path.clone();
    st.from_row[file].start = Some(start);
    greycard_edit_io::on_disk::lift_unrecorded(&path, &mut st.sidecars[file], Lift::Known(start));
}

/// [`from_disk`] with what the frame's row asks of the read ([`Ask`]):
/// what is known of its capture lift and its camera's stars, so a frame
/// whose row has them opens nothing, and whether a `.gcd` not found is
/// looked at again ([`look_again`]).
pub(crate) fn from_disk_knowing(
    path: &std::path::Path,
    sidecars: Option<greycard_edit::Placement>,
    fresh: &greycard_edit_io::on_disk::Fresh,
    ask: Ask,
) -> Held {
    let mut held = greycard_library::held::from_disk_knowing(
        path,
        sidecars,
        fresh,
        crate::panel::browser::header_shape,
        ask.knows,
    );
    if ask.xmp {
        greycard_edit_io::xmp::remember(path, &mut held.sidecar);
    }
    look_again(
        std::slice::from_ref(&path.to_path_buf()),
        std::slice::from_mut(&mut held),
        &[ask.looks],
    );
    held
}

/// What a frame's row asks of a read of its sidecar.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ask {
    /// What the row knows of the frame's lift and its camera's stars
    /// ([`FromRow::knows`]).
    pub(crate) knows: Knows,
    /// The row stands in with a `.gcd`, an edit, an export, or a version
    /// on record ([`on_record`]): a `.gcd` not found is looked at again
    /// ([`look_again`]).
    pub(crate) looks: bool,
    /// The frame's saves write its XMP: what it says is kept with its
    /// mark ([`greycard_edit_io::xmp::remember`]).
    pub(crate) xmp: bool,
}

impl Ask {
    /// Nothing known, nothing on record.
    pub(crate) const NOTHING: Ask = Ask {
        knows: Knows::NOTHING,
        looks: false,
        xmp: false,
    };

    /// What `row` asks, with `xmp` as the window writes XMPs or not.
    pub(crate) fn of(row: &FromRow, xmp: bool) -> Ask {
        Ask {
            knows: row.knows(),
            looks: on_record(row),
            xmp,
        }
    }
}

/// Whether `row` stands in with a `.gcd` (marks alone in it are the
/// frame's), an edit, an export, or a version on record: a read that
/// finds no `.gcd` then is not believed over it, unless it was surely
/// deleted ([`take`]).
fn on_record(row: &FromRow) -> bool {
    !row.read && (row.gcd || row.edited || row.exported || !row.versions.is_empty())
}

/// The status line's words for a frame left alone, its `.gcd` not found
/// where its row has one ([`take`]).
pub(crate) fn missing_words(path: &Path) -> String {
    tr!(
        "{name}: sidecar missing, left alone",
        name = file_name(path)
    )
}

/// [`missing_words`] for `n` frames: one by its name, more by their
/// count.
fn missing_words_for(st: &State, files: &[usize]) -> Option<String> {
    match files {
        [] => None,
        [one] => st.files.get(*one).map(|p| missing_words(p)),
        many => Some(tr!("{n} frame: sidecar missing, left alone"
            | "{n} frames: sidecars missing, left alone" % many.len())),
    }
}

/// The status line's words for those of `cells` whose files were left
/// alone, their `.gcd` not found ([`missing_words`]); none when none
/// were. What an action over a set says over its own report, the
/// refusal being the word that matters.
pub(crate) fn missing_said(st: &State, cells: &[usize]) -> Option<String> {
    let mut files: Vec<usize> = Vec::new();
    for &c in cells {
        if let Some(f) = st.file_at(c)
            && left_missing(st, f)
            && !files.contains(&f)
        {
            files.push(f);
        }
    }
    missing_words_for(st, &files)
}

/// Whether file `file`'s last read did not take for its `.gcd` not
/// found ([`FromRow::missing`]).
fn left_missing(st: &State, file: usize) -> bool {
    st.from_row
        .get(file)
        .is_some_and(|r| r.unread.is_some() && r.missing)
}

/// Each of `held` (`paths`' reads) that found no `.gcd` where `looks`
/// says its row has one on record, looked at again
/// ([`Sidecar::surely_none_in`]) and marked `gone` when it was surely
/// deleted; one whose places would not be looked at (`Sidecar::look`,
/// a hidden folder locked) is a sidecar that could not be read, not one
/// missing. Only on a local volume ([`local_volume`]): on a share the
/// stat's "not found" and the save's own check read the same cached
/// view, and the row's refusal stands. Each folder is listed once,
/// whatever number of its frames are looked at, and the folders on the
/// rayon pool. It asks the disk, as the read does, on the read's thread.
fn look_again(paths: &[PathBuf], held: &mut [Held], looks: &[bool]) {
    use rayon::prelude::*;
    let mut folders: HashMap<&Path, Vec<usize>> = HashMap::new();
    for (i, (path, h)) in paths.iter().zip(held.iter()).enumerate() {
        if looks.get(i).copied().unwrap_or(false) && h.trouble == Some(Trouble::Missing) {
            folders
                .entry(path.parent().unwrap_or(Path::new(".")))
                .or_default()
                .push(i);
        }
    }
    if folders.is_empty() {
        return;
    }
    // Each frame: surely deleted (`Ok(true)`), or not (`Ok(false)`), or
    // its sidecar's places would not be looked at (the error).
    let found: Vec<(usize, Result<bool, String>)> = folders
        .into_par_iter()
        .flat_map_iter(|(folder, frames)| {
            // A look that failed otherwise than "not there": a sidecar
            // that could not be read, not one missing.
            let (unlooked, frames): (Vec<_>, Vec<_>) = frames
                .into_iter()
                .map(|i| (i, Sidecar::look(&paths[i])))
                .partition(|(_, look)| look.is_err());
            let mut out: Vec<(usize, Result<bool, String>)> = unlooked
                .into_iter()
                .map(|(i, look)| {
                    (
                        i,
                        Err(look.err().map(|e| e.to_string()).unwrap_or_default()),
                    )
                })
                .collect();
            if !local_volume(folder) {
                tracing::info!(
                    "{}: not on a local volume; {} sidecar(s) not found there are not taken \
                     for deleted",
                    folder.display(),
                    frames.len()
                );
                return out;
            }
            let beside = greycard_edit::Listing::of(folder);
            let hidden = greycard_edit::Listing::of(&folder.join(greycard_edit::SIDECAR_FOLDER));
            out.extend(
                frames
                    .into_iter()
                    .map(|(i, _)| (i, Ok(Sidecar::surely_none_in(&paths[i], &beside, &hidden)))),
            );
            out
        })
        .collect();
    for (i, found) in found {
        match found {
            Ok(gone) => held[i].gone = gone,
            Err(e) => held[i].trouble = Some(Trouble::Unreadable(e)),
        }
    }
}

/// Whether `folder` is on a local volume: its canonical form (a symbolic
/// link or a junction into a share followed, `dunce::canonicalize`; one
/// that will not resolve is not local) judged by the system's list of
/// mounts alone (`mounts::not_to_peek`: the mount table on Linux,
/// `getfsstat` on macOS, the path's form and `GetDriveTypeW` on Windows;
/// anything it cannot tell is not local). In a test, a folder the test
/// puts on a share ([`ON_A_SHARE`]) is not, by its canonical form.
fn local_volume(folder: &Path) -> bool {
    let Ok(folder) = dunce::canonicalize(folder) else {
        return false;
    };
    #[cfg(test)]
    if ON_A_SHARE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|d| folder.starts_with(d))
    {
        return false;
    }
    greycard_ui::mounts::not_to_peek(&folder).is_none()
}

/// The folders a test says are on a share, for [`local_volume`].
#[cfg(test)]
pub(crate) static ON_A_SHARE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// `sidecar`, about to become file `file`'s in place of what memory
/// holds (another writer's copy, a join, a copy read before the lens
/// switch for new edits flipped), with its lines that hold no state
/// given the frame's start: the lift the one memory's own line holds,
/// when that holds no state either, else the row's, else read from the
/// file; and the lens section the switch says now ([`follow_fresh`]).
pub(crate) fn held_start(st: &State, file: usize, sidecar: &mut Sidecar) {
    let Some(path) = st.files.get(file) else {
        return;
    };
    let line = st.sidecars.get(file).map(|s| &s.line);
    let lift = match (line, st.from_row.get(file)) {
        (Some(l), _) if !l.recorded() => greycard_edit_io::on_disk::start_of(l.current()),
        (_, Some(row)) => row.lift(),
        _ => Lift::Read,
    };
    greycard_edit_io::on_disk::lift_unrecorded(path, sidecar, lift);
    greycard_edit_io::on_disk::follow_fresh(path, sidecar, &st.window.fresh());
}

use crate::panel::browser::file_name;
use slint::ComponentHandle;

use crate::roots::Progress;
use crate::versions::Key;
use crate::worker::{Job, Worker};
use crate::{App, Shared, State, tr};

/// Whether cell `c`'s line still waits for its ISO's learned-denoiser
/// blend: its file is a raw and the line was never developed (the
/// default edit, no history, no snapshot: `on_disk::line_never_developed`),
/// which while the row stands in for the sidecar is the row's word on
/// the line (`FromRow::marks`). Decided a line at a time: a version made
/// from the original before the raw was opened waits on its own, one
/// edited apart does not, and the seed goes to the line that asked.
pub(crate) fn wants_seed(st: &State, c: usize) -> bool {
    let Some(cell) = st.cell(c) else {
        return false;
    };
    let Some(path) = st.files.get(cell.file) else {
        return false;
    };
    if greycard_core::picture::is_picture_path(path) {
        return false;
    }
    match st.from_row.get(cell.file) {
        Some(row) if !row.read => !row.marks(cell.version.as_deref()).0,
        _ => st.line(c).is_some_and(line_never_developed),
    }
}

/// The ISO's seed landed for cell `c`'s line, as the open's develop or
/// an export brought it: onto that line alone, as its start before it
/// holds any state (§724), when the line still waits for one. True when
/// it took it.
pub(crate) fn seed_landed(st: &mut State, c: usize, blend: f32) -> bool {
    if !wants_seed(st, c) {
        return false;
    }
    match st.line_mut(c) {
        Some(mut line) => line.seed(|e| e.noise.learned_strength = blend),
        None => false,
    }
}

/// A list's files as the window keeps them, one of each a file, taken
/// apart off its thread: a list of hundreds of thousands is a gigabyte
/// of sidecars, and moving it there held the window for as long as
/// reading a folder does.
#[derive(Default)]
pub(crate) struct HeldList {
    pub(crate) sidecars: crate::sidecar_list::Sidecars,
    pub(crate) from_row: Vec<FromRow>,
    pub(crate) ids: Vec<Option<i64>>,
    /// The files' names for their tiles; those not here are made when the
    /// list is shown.
    pub(crate) titles: Vec<crate::panel::browser::Title>,
    /// What a raw with no edit started with as these were held, when it
    /// is known ([`follow_read`]).
    pub(crate) under: Option<greycard_edit_io::on_disk::Fresh>,
}

impl From<Vec<Held>> for HeldList {
    fn from(held: Vec<Held>) -> Self {
        let mut from_row = Vec::with_capacity(held.len());
        let mut ids = Vec::with_capacity(held.len());
        let sidecars = held
            .into_iter()
            .map(|h| {
                from_row.push(h.from_row);
                ids.push(h.id);
                h.sidecar
            })
            .collect();
        HeldList {
            sidecars,
            from_row,
            ids,
            ..HeldList::default()
        }
    }
}

/// Each of `files` held: from its row where the index has one, else
/// read from disk on the rayon pool. `read`, when given, is bumped for
/// each sidecar read from disk, for the window's bar. The order is the
/// list's. `sidecars` is where the session writes them, none with
/// sidecars off (`Window::sidecars`), and `fresh` what a raw with none
/// starts with (`Window::fresh`). `shape` measures a frame whose
/// sidecar waits on its shape (§724): the unmapped
/// [`greycard_edit_io::on_disk::frame_shape`] for a read the window does
/// not wait on, the mapped [`crate::panel::browser::header_shape`] for
/// one it does, which never reads a raw whole.
pub(crate) fn bring(
    files: &[PathBuf],
    rows: &[Option<RowMeta>],
    sidecars: Option<greycard_edit::Placement>,
    fresh: &greycard_edit_io::on_disk::Fresh,
    read: Option<&AtomicUsize>,
    shape: greycard_edit_io::on_disk::FrameShape,
    xmp: bool,
) -> Vec<Held> {
    use rayon::prelude::*;
    debug_assert_eq!(files.len(), rows.len());
    files
        .par_iter()
        .zip(rows.par_iter())
        .map(|(path, row)| match row {
            Some(row) => {
                // The camera's frame as the row has it, for the cut of
                // the camera's pictures and the keys, with nothing read.
                note_camera_of_row(path, row);
                from_row(path, row, sidecars.is_some(), fresh)
            }
            None => {
                // No row: the frame's lift read from a RAF's head, for a
                // line holding no state, and its camera's stars from the
                // raw's head, for one with no `.gcd`.
                let mut held = greycard_library::held::from_disk_knowing(
                    path,
                    sidecars,
                    fresh,
                    shape,
                    Knows::NOTHING,
                );
                if xmp {
                    greycard_edit_io::xmp::remember(path, &mut held.sidecar);
                }
                hold_unreadable(&mut held, path);
                if let Some(read) = read {
                    read.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                held
            }
        })
        .collect()
}

/// Each of `paths` read from disk on the rayon pool, as [`bring`] reads
/// a file with no row, with what its row knows of its lift and its
/// camera's stars and whether a `.gcd` not found is looked at again
/// (`knows`, one a path: [`knows_of`]).
pub(crate) fn bring_knowing(
    paths: &[PathBuf],
    knows: &[Ask],
    sidecars: Option<greycard_edit::Placement>,
    fresh: &greycard_edit_io::on_disk::Fresh,
    read: Option<&AtomicUsize>,
    shape: greycard_edit_io::on_disk::FrameShape,
) -> Vec<Held> {
    use rayon::prelude::*;
    debug_assert_eq!(paths.len(), knows.len());
    let mut held: Vec<Held> = paths
        .par_iter()
        .zip(knows.par_iter())
        .map(|(path, ask)| {
            let mut held = greycard_library::held::from_disk_knowing(
                path,
                sidecars,
                fresh,
                shape,
                ask.knows.clone(),
            );
            if ask.xmp {
                greycard_edit_io::xmp::remember(path, &mut held.sidecar);
            }
            hold_unreadable(&mut held, path);
            if let Some(read) = read {
                read.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            held
        })
        .collect();
    let looks: Vec<bool> = knows.iter().map(|a| a.looks).collect();
    look_again(paths, &mut held, &looks);
    held
}

/// What each of `paths`' rows asks of its read ([`Ask::of`]); a path not
/// in the list has nothing to say, and is read.
pub(crate) fn knows_of(st: &State, paths: &[PathBuf]) -> Vec<Ask> {
    let at: HashMap<&Path, usize> = st
        .files
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_path(), i))
        .collect();
    paths
        .iter()
        .map(|p| {
            at.get(p.as_path())
                .and_then(|&f| st.from_row.get(f))
                .map_or(Ask::NOTHING, |r| Ask::of(r, st.window.xmp_sidecars))
        })
        .collect()
}

/// A frame whose `.gcd` was read from disk and would not read (a later
/// build's, or one damaged) held as a frame standing in from its row
/// is when its read fails (`take`): the default edit shown and nothing
/// written over the file. Without this a frame the index has no row
/// for was listed with the default edit as its own, and its next save
/// wrote that over the file.
fn hold_unreadable(held: &mut Held, path: &Path) {
    if let Some(Trouble::Unreadable(e)) = &held.trouble {
        held.from_row.read = false;
        held.from_row.unread = Some(unreadable_words(path, e));
    }
}

/// The status line's words for a sidecar that would not read.
fn unreadable_words(path: &Path, e: &str) -> String {
    tr!(
        "{}'s sidecar could not be read ({e}); nothing is written over it",
        file_name(path),
        e = e
    )
}

/// How many of `rows` have no row, which is how many sidecars
/// [`bring`] reads from disk.
pub(crate) fn to_read(rows: &[Option<RowMeta>]) -> usize {
    rows.iter().filter(|r| r.is_none()).count()
}

/// The root cell `c`'s file is under that is offline, if any.
pub(crate) fn offline_root(st: &State, c: usize) -> Option<PathBuf> {
    offline_root_of(st, st.path_at(c)?)
}

/// The root `path` is under that is offline, if any.
pub(crate) fn offline_root_of(st: &State, path: &Path) -> Option<PathBuf> {
    st.views
        .library
        .offline
        .iter()
        .find(|r| path.starts_with(r))
        .cloned()
}

/// Whether cell `c`'s file is under a root that is offline.
pub(crate) fn is_offline(st: &State, c: usize) -> bool {
    !st.views.library.offline.is_empty() && offline_root(st, c).is_some()
}

/// Whether file `file` is under a root that is offline.
pub(crate) fn file_is_offline(st: &State, file: usize) -> bool {
    !st.views.library.offline.is_empty()
        && st
            .files
            .get(file)
            .is_some_and(|p| offline_root_of(st, p).is_some())
}

/// The status line's word for a frame that cannot be reached, and what
/// that costs (`", nothing to sync from"`), or nothing more.
fn say_offline(st: &State, app: &App, root: &Path, what: &str) {
    let name = crate::roots::root_name(&st.views.library.roots, root);
    app.set_status(tr!("{name} is offline{what}", name = name, what = what).into());
}

/// Say that cell `c`'s root is offline, and what that costs. For a
/// frame under no offline root nothing is said.
pub(crate) fn say_offline_for(st: &State, app: &App, c: usize, what: &str) {
    if let Some(root) = offline_root(st, c) {
        say_offline(st, app, &root, what);
    }
}

/// [`say_offline_for`] by the file.
pub(crate) fn say_offline_for_file(st: &State, app: &App, file: usize, what: &str) {
    if let Some(root) = st.files.get(file).and_then(|p| offline_root_of(st, p)) {
        say_offline(st, app, &root, what);
    }
}

/// Whether cell `c`'s whole sidecar is in memory: read from disk, or
/// nothing to read. False while its file's row stands in.
pub(crate) fn is_loaded(st: &State, c: usize) -> bool {
    st.file_at(c).is_none_or(|f| file_is_loaded(st, f))
}

/// Whether file `file`'s whole sidecar is in memory.
pub(crate) fn file_is_loaded(st: &State, file: usize) -> bool {
    st.from_row.get(file).is_none_or(|r| r.read)
}

/// Whether the panel holds cell `c`'s own edit, so what it does may be
/// recorded on the frame: the frame is loaded, and the panel is not
/// still the stand-in's it showed while the sidecar was on its way.
pub(crate) fn panel_is_frames(st: &State, c: usize) -> bool {
    // A frame of the export queue's view holds its queued edit, which
    // is not the frame's own to record.
    !crate::panel::queue_view::frozen(st)
        && is_loaded(st, c)
        && (st.views.panel_stand_in.is_none()
            || st.views.panel_stand_in.as_deref() != st.path_at(c).map(PathBuf::as_path))
}

/// Why nothing the panel does over frame `i` may be recorded, when its
/// sidecar still stands in: its root is offline, its read is still
/// out (the pick pending), or the read was given up on. A change
/// recorded on the stand-in could not be written (`writable`), and the
/// read's landing would put the whole sidecar over it; so it is
/// refused, and this is what the status line says. None for a frame
/// loaded.
pub(crate) fn not_kept(st: &State, i: usize) -> Option<String> {
    refused(st, i, &tr!("the change is not kept"))
}

/// [`not_kept`]'s reason, ending in `what` was refused ("nothing is
/// exported") rather than a change.
pub(crate) fn refused(st: &State, c: usize, what: &str) -> Option<String> {
    // The export queue's view refuses its own way, in the log alone
    // (`queue_view::refused`), at whatever asked: nothing to say here.
    if crate::panel::queue_view::frozen(st) {
        return None;
    }
    if panel_is_frames(st, c) {
        return None;
    }
    if is_loaded(st, c) {
        let name = file_name(st.path_at(c)?);
        return Some(tr!(
            "the panel is not {name}'s own yet: {what}",
            name = name,
            what = what
        ));
    }
    if let Some(root) = offline_root(st, c) {
        let name = crate::roots::root_name(&st.views.library.roots, &root);
        return Some(tr!("{name} is offline: {what}", name = name, what = what));
    }
    let name = file_name(st.path_at(c)?);
    let file = st.file_at(c)?;
    Some(if left_missing(st, file) {
        missing_words(&st.files[file])
    } else if st.from_row.get(file).is_some_and(|r| r.unread.is_some()) {
        tr!(
            "{name}'s sidecar could not be read: {what}",
            name = name,
            what = what
        )
    } else if st.views.pick_pending.as_deref() == st.path_at(c).map(PathBuf::as_path) {
        tr!(
            "{name}'s sidecar is still being read: {what}",
            name = name,
            what = what
        )
    } else {
        tr!(
            "{name}'s sidecar did not come in: {what}",
            name = name,
            what = what
        )
    })
}

/// What runs on the window's thread once a request's sidecars are in:
/// handed, for each frame the request named, the cell it is at now, or
/// `None` for one no longer listed. Never the selection as it is by
/// then: what was pressed on is what is acted on.
pub(crate) type Action = Box<dyn FnOnce(&Rc<Shared>, &App, &Rc<Worker>, Vec<Option<usize>>)>;

/// What a request acts on: a frame's own line (a paste, a sync, a
/// preset, an export, the open of a frame), or its file (a culling key,
/// a turn, the tags' undo and redo), whose meta and turn every version
/// shares. The scope says what a frame whose version is gone resolves
/// to: nothing for a line, since there is no line to lay on, and the
/// file's own cell for a file, since the file is still there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Line,
    File,
}

/// What a request is for, for the status line when it is dropped or a
/// frame it named is gone: each kind's words whole, so a translator
/// sees sentences, not a noun with an "s" put on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Request {
    /// The open of a frame, by its file's name.
    Open(String),
    RatingKey,
    FlagKey,
    LabelKey,
    Keyword,
    Title,
    /// A caption, or a part of the location.
    Words,
    TimeShift,
    /// A position pasted, cleared, or geotagged.
    Position,
    Turn,
    Export,
    /// A raw handed to the app by its name, with no export.
    Send(String),
    Queue,
    Reset,
    Preset,
    Paste,
    Sync,
    Undo,
    Redo,
}

impl Request {
    /// The kind in English, for the log and the tests.
    pub(crate) fn log(&self) -> String {
        match self {
            Request::Open(name) => format!("open of {name}"),
            Request::RatingKey => "rating key".into(),
            Request::FlagKey => "flag key".into(),
            Request::LabelKey => "label key".into(),
            Request::Keyword => "keyword".into(),
            Request::Title => "title".into(),
            Request::Words => "caption or location".into(),
            Request::TimeShift => "time shift".into(),
            Request::Position => "position".into(),
            Request::Turn => "turn".into(),
            Request::Export => "export".into(),
            Request::Send(app) => format!("raw hand-over to {app}"),
            Request::Queue => "queue".into(),
            Request::Reset => "reset".into(),
            Request::Preset => "preset".into(),
            Request::Paste => "paste".into(),
            Request::Sync => "sync".into(),
            Request::Undo => "undo".into(),
            Request::Redo => "redo".into(),
        }
    }

    /// One request of the kind: "the rating key", "the open of x.cr3".
    pub(crate) fn the(&self) -> String {
        match self {
            // The request's name in 'X was not applied to it' and 'X dropped'
            Request::Open(name) => tr!("the open of {name}", name = name),
            Request::RatingKey => tr!("the rating key"),
            Request::FlagKey => tr!("the flag key"),
            Request::LabelKey => tr!("the label key"),
            Request::Keyword => tr!("the keyword"),
            Request::Title => tr!("the title"),
            Request::Words => tr!("the metadata"),
            Request::TimeShift => tr!("the time shift"),
            // A position pasted, cleared, or geotagged
            Request::Position => tr!("the position"),
            Request::Turn => tr!("the turn"),
            Request::Export => tr!("the export"),
            Request::Send(_) => self.counted(1),
            Request::Queue => tr!("the queue"),
            Request::Reset => tr!("the reset"),
            Request::Preset => tr!("the preset"),
            Request::Paste => tr!("the paste"),
            Request::Sync => tr!("the sync"),
            Request::Undo => tr!("the undo"),
            Request::Redo => tr!("the redo"),
        }
    }

    /// `n` requests of the kind: "3 rating keys".
    pub(crate) fn counted(&self, n: usize) -> String {
        match self {
            // A pick is one, however many asked for it.
            Request::Open(_) => self.the(),
            Request::RatingKey => tr!("{n} rating key" | "{n} rating keys" % n),
            Request::FlagKey => tr!("{n} flag key" | "{n} flag keys" % n),
            Request::LabelKey => tr!("{n} label key" | "{n} label keys" % n),
            Request::Keyword => tr!("{n} keyword" | "{n} keywords" % n),
            Request::Title => tr!("{n} title" | "{n} titles" % n),
            Request::Words => tr!("{n} metadata change" | "{n} metadata changes" % n),
            Request::TimeShift => tr!("{n} time shift" | "{n} time shifts" % n),
            // Positions pasted, cleared, or geotagged
            Request::Position => tr!("{n} position" | "{n} positions" % n),
            Request::Turn => tr!("{n} turn" | "{n} turns" % n),
            Request::Export => tr!("{n} export" | "{n} exports" % n),
            Request::Send(app) => {
                // Raws Edit in was to hand to the app {app}, with no export
                tr!("{n} raw for {app}" | "{n} raws for {app}" % n, app = app)
            }
            Request::Queue => tr!("{n} queue" | "{n} queues" % n),
            Request::Reset => tr!("{n} reset" | "{n} resets" % n),
            Request::Preset => tr!("{n} preset" | "{n} presets" % n),
            Request::Paste => tr!("{n} paste" | "{n} pastes" % n),
            Request::Sync => tr!("{n} sync" | "{n} syncs" % n),
            Request::Undo => tr!("{n} undo" | "{n} undos" % n),
            Request::Redo => tr!("{n} redo" | "{n} redos" % n),
        }
    }

    /// What became of the request for the `n` frames it named that are
    /// gone: "the rating key was not applied to it".
    pub(crate) fn not_applied(&self, n: usize) -> String {
        match self {
            // A pick names its one frame.
            Request::Open(_) => tr!("not opened"),
            Request::RatingKey => tr!("the rating key was not applied to it"
                | "the rating key was not applied to them" % n),
            Request::FlagKey => {
                tr!("the flag key was not applied to it"
                    | "the flag key was not applied to them" % n)
            }
            Request::LabelKey => {
                tr!("the label key was not applied to it"
                    | "the label key was not applied to them" % n)
            }
            Request::Keyword => {
                tr!("the keyword was not applied to it" | "the keyword was not applied to them" % n)
            }
            Request::Title => {
                tr!("the title was not applied to it" | "the title was not applied to them" % n)
            }
            Request::Words => {
                tr!("the metadata was not applied to it"
                    | "the metadata was not applied to them" % n)
            }
            Request::TimeShift => tr!("the time shift was not applied to it"
                | "the time shift was not applied to them" % n),
            Request::Position => {
                // A position pasted, cleared, or geotagged, on frames gone
                // before it ran
                tr!("the position was not applied to it"
                    | "the position was not applied to them" % n)
            }
            Request::Turn => {
                tr!("the turn was not applied to it" | "the turn was not applied to them" % n)
            }
            Request::Export => {
                tr!("the export was not applied to it" | "the export was not applied to them" % n)
            }
            Request::Send(_) => tr!("not sent" | "not sent" % n),
            Request::Queue => {
                tr!("the queue was not applied to it" | "the queue was not applied to them" % n)
            }
            Request::Reset => {
                tr!("the reset was not applied to it" | "the reset was not applied to them" % n)
            }
            Request::Preset => {
                tr!("the preset was not applied to it" | "the preset was not applied to them" % n)
            }
            Request::Paste => {
                tr!("the paste was not applied to it" | "the paste was not applied to them" % n)
            }
            Request::Sync => {
                tr!("the sync was not applied to it" | "the sync was not applied to them" % n)
            }
            Request::Undo => {
                tr!("the undo was not applied to it" | "the undo was not applied to them" % n)
            }
            Request::Redo => {
                tr!("the redo was not applied to it" | "the redo was not applied to them" % n)
            }
        }
    }
}

/// A request for some frames' sidecars, with what to do once they are
/// in. Requests run in the order they were made, each on exactly the
/// frames it named; a later one never cancels an earlier one.
pub(crate) struct Pending {
    id: u64,
    frames: Vec<Key>,
    scope: Scope,
    action: Option<Action>,
    /// What the action is, for the status line when it is dropped or a
    /// frame it named is gone.
    what: Request,
    /// The request is a frame's pick (`open_row`): dropped, it lets the
    /// pick go.
    pick: bool,
    /// The read is in, or there was nothing to read: ready to run once
    /// every request before it has.
    landed: bool,
    /// When the request was made: what it records when it runs stands
    /// in the session's order where the press did
    /// ([`greycard_edit::Order::during`]), not where its read landed.
    at: greycard_edit::Order,
}

/// The dropped requests, said: "3 rating keys and the open of x.cr3".
fn describe(dropped: &[Pending]) -> String {
    let mut kinds: Vec<(&Request, usize, bool)> = Vec::new();
    for p in dropped {
        match kinds.iter_mut().find(|(w, _, _)| **w == p.what) {
            Some((_, n, _)) => *n += 1,
            None => kinds.push((&p.what, 1, p.pick)),
        }
    }
    let words: Vec<String> = kinds
        .iter()
        // A pick is one, however many asked for it.
        .map(|&(what, n, pick)| {
            if pick || n == 1 {
                what.the()
            } else {
                what.counted(n)
            }
        })
        .collect();
    match words.len() {
        0 => String::new(),
        1 => words[0].clone(),
        n => tr!("{} and {}", words[..n - 1].join(", "), words[n - 1]),
    }
}

/// The requests out, in order, and the bar over their reads: state of
/// its own, beside the roots view's read and its bar (`roots::Library`),
/// which a frames' read never touches.
#[derive(Default)]
pub(crate) struct Loads {
    pub(crate) queue: VecDeque<Pending>,
    next: u64,
    /// Every read out on its thread, by its request's id, with the
    /// paths it reads: a request dropped from the queue still lands its
    /// read, so this, not the queue, is what is in flight.
    pub(crate) in_flight: std::collections::HashMap<u64, Vec<PathBuf>>,
    /// How many sidecars the reads out cover, and how many are in.
    pub(crate) progress: Option<Arc<Progress>>,
    /// Since when a read has been out.
    pub(crate) since: Option<Instant>,
    /// The count read and its total as the timer last saw them, when
    /// the count last moved (for the give-up), and when either did: a
    /// request joining a read out adds to the total, and is not
    /// "Waiting" from its first tick.
    seen: (usize, usize),
    moved: Option<Instant>,
    counted: Option<Instant>,
    pub(crate) timer: slint::Timer,
}

impl Loads {
    /// Whether any request is still waiting on its read.
    pub(crate) fn reading(&self) -> bool {
        self.queue.iter().any(|p| !p.landed)
    }

    /// Whether a request waiting here will record a mark or step the
    /// marks: a culling key, a keyword, a title, a time shift, or an
    /// undo or redo queued behind one. An undo pressed meanwhile waits
    /// its turn, so it takes back the last change asked for, not the
    /// last that landed.
    pub(crate) fn marks_waiting(&self) -> bool {
        self.queue.iter().any(|p| {
            matches!(
                p.what,
                Request::RatingKey
                    | Request::FlagKey
                    | Request::LabelKey
                    | Request::Keyword
                    | Request::Title
                    | Request::Words
                    | Request::TimeShift
                    | Request::Position
                    | Request::Undo
                    | Request::Redo
            )
        })
    }

    /// Whether a frame's open is waiting here: the pick is current,
    /// its line a stand-in until the read lands.
    pub(crate) fn open_waiting(&self) -> bool {
        self.queue
            .iter()
            .any(|p| matches!(p.what, Request::Open(_)))
    }

    /// What is queued, in order, for the tests.
    #[cfg(test)]
    pub(crate) fn whats(&self) -> Vec<String> {
        self.queue.iter().map(|p| p.what.log()).collect()
    }
}

/// How long a frames' read may be out, its count not moving, before
/// it is given up on: the roots view's two limits (§192).
const FRAMES_GIVE_UP: Duration = Duration::from_secs(60);
const FRAMES_STALLED: Duration = Duration::from_secs(10);

/// Where each of `frames` is in the list now, as a cell, for an action
/// of `scope`. A version whose line a read has found gone (the sidecar
/// rewritten outside, the version deleted from another cell) is, for a
/// line action, nobody's: `None`, said as a frame gone, and nothing is
/// laid on it or claimed of it. For a file action it is its file, which
/// is there still: its cell while the cells have not followed, else the
/// file's own cell.
pub(crate) fn resolve(st: &State, frames: &[Key], scope: Scope) -> Vec<Option<usize>> {
    let file_at: HashMap<&Path, usize> = st
        .files
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_path(), i))
        .collect();
    frames
        .iter()
        .map(|k| {
            let file = *file_at.get(k.path.as_path())?;
            match (scope, st.cell_of(file, k.version())) {
                (Scope::Line, Some(c)) => st.line(c).is_some().then_some(c),
                (Scope::Line, None) => None,
                (Scope::File, Some(c)) => Some(c),
                (Scope::File, None) => st.file_cell(file),
            }
        })
        .collect()
}

/// What a request left to do after it was queued.
enum Queued {
    /// Nothing to read and nothing ahead: the action runs now.
    Inline(Action, Vec<Key>),
    /// Queued; these paths are to be read for it (none when an earlier
    /// request is reading them, or there is nothing to read).
    Later { id: u64, to_read: Vec<PathBuf> },
}

/// Queue a request for `frames`' sidecars with `action`, from the
/// window's state: which of them are to be read (standing in, under no
/// offline root, and not already being read for an earlier request). A
/// file and a version of it are one sidecar, read once.
fn queue(
    st: &mut State,
    frames: Vec<Key>,
    scope: Scope,
    what: Request,
    pick: bool,
    action: Action,
) -> Queued {
    let listed = resolve(st, &frames, scope);
    let reading: HashSet<&Path> = st
        .views
        .loads
        .queue
        .iter()
        .filter(|p| !p.landed)
        .flat_map(|p| p.frames.iter().map(|k| k.path.as_path()))
        .collect();
    let mut once = HashSet::new();
    let to_read: Vec<PathBuf> = frames
        .iter()
        .zip(&listed)
        .filter(|(k, i)| {
            i.is_some_and(|i| !is_loaded(st, i) && !is_offline(st, i))
                && !reading.contains(k.path.as_path())
                && once.insert(k.path.as_path())
        })
        .map(|(k, _)| k.path.clone())
        .collect();
    if to_read.is_empty() && st.views.loads.queue.is_empty() {
        return Queued::Inline(action, frames);
    }
    st.views.loads.next += 1;
    let id = st.views.loads.next;
    let landed = to_read.is_empty();
    st.views.loads.queue.push_back(Pending {
        id,
        frames,
        scope,
        action: Some(action),
        what,
        pick,
        landed,
        at: greycard_edit::Order::act(),
    });
    Queued::Later { id, to_read }
}

/// A request for `frames`' sidecars, and `action` once they are in: run
/// at once when every one is in memory already and nothing is queued
/// ahead; else queued, the sidecars not yet read read on the pool with
/// the bar up, and the action run on the window's thread in its turn.
/// Frames under an offline root are not read and not waited for; each
/// action says what it does about them. True when the action ran now.
pub(crate) fn request(
    state: &Rc<Shared>,
    app: &App,
    worker: &Rc<Worker>,
    frames: Vec<Key>,
    scope: Scope,
    what: Request,
    action: Action,
) -> bool {
    let queued = queue(
        &mut state.borrow_mut(),
        frames,
        scope,
        what.clone(),
        false,
        action,
    );
    match queued {
        Queued::Inline(action, frames) => {
            let at = resolve(&state.borrow(), &frames, scope);
            action(state, app, worker, at.clone());
            say_gone(app, &frames, &at, &what);
            true
        }
        Queued::Later { id, to_read } => {
            if to_read.is_empty() {
                run_ready(state, app, worker);
            } else {
                read(&mut state.borrow_mut(), app, id, to_read);
            }
            false
        }
    }
}

/// [`request`] from inside the window's state, for a caller that holds
/// it (`open_row`): always queued, never run inline. When nothing is to
/// be read and nothing is ahead, the action runs at the next turn of
/// the event loop; a test's `land_pending` runs it.
pub(crate) fn request_in(
    st: &mut State,
    app: &App,
    frames: Vec<Key>,
    scope: Scope,
    what: Request,
    pick: bool,
    action: Action,
) {
    match queue(st, frames, scope, what.clone(), pick, action) {
        Queued::Inline(action, frames) => {
            st.views.loads.next += 1;
            let id = st.views.loads.next;
            st.views.loads.queue.push_back(Pending {
                id,
                frames,
                scope,
                action: Some(action),
                what,
                pick,
                landed: true,
                at: greycard_edit::Order::act(),
            });
            if !cfg!(test) {
                let app_weak = app.as_weak();
                slint::Timer::single_shot(Duration::ZERO, move || {
                    let (Some(app), Some(state), Some(worker)) = (
                        app_weak.upgrade(),
                        crate::STATE.with(|s| s.borrow().clone()),
                        crate::WORKER.with(|w| w.borrow().clone()),
                    ) else {
                        return;
                    };
                    run_ready(&state, &app, &worker);
                });
            }
        }
        Queued::Later { id, to_read } => {
            if !to_read.is_empty() {
                read(st, app, id, to_read);
            }
        }
    }
}

/// What a request reads of a frame's file off the window's thread
/// before its action runs: its mosaic, or how it stands
/// (`decode::stance_path`: its orientation and its size); or the camera
/// profile directory's first listing ([`after_profiles`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wanted {
    Mosaic(PathBuf),
    Stance(PathBuf),
    Profiles(PathBuf),
}

/// What a [`Wanted`] read found.
#[derive(Debug, Clone)]
pub(crate) enum Found {
    Mosaic(PathBuf, crate::panel::browser::OpenMosaic),
    /// None where the file would not say, said in the log.
    Stance(PathBuf, Option<greycard_core::decode::Stance>),
    /// The listing is held where `assets::profiles_for_sync` finds it.
    Profiles,
}

/// `action` on `frames` once `paths` are read, for a request whose
/// action is running and finds it needs them (a sync carrying a
/// demosaic onto frames the library has not indexed yet, a paste or a
/// sync carrying a crop onto frames whose stance is not known). Run now
/// when there are none to read; else queued at the front, ahead of
/// every request behind the one running, read on a thread of their own
/// and kept for the session (`browser::learn_mosaic`, the stances
/// beside the panel's), and the action run on the window's thread once
/// they are in.
// A request's frames, scope, words, and action, passed apart in every
// call of this module, and the paths to read.
#[allow(clippy::too_many_arguments)]
pub(crate) fn after_mosaics(
    state: &Rc<Shared>,
    app: &App,
    worker: &Rc<Worker>,
    paths: Vec<Wanted>,
    frames: Vec<Key>,
    scope: Scope,
    what: Request,
    action: Action,
) {
    // A test that does not hold the read has it here, in place.
    #[cfg(test)]
    let paths = if HOLD_MOSAICS.with(|h| h.get()) {
        paths
    } else {
        let read = read_mosaics_here(paths);
        let mut st = state.borrow_mut();
        learn(&mut st, app, read);
        Vec::new()
    };
    if paths.is_empty() {
        let at = resolve(&state.borrow(), &frames, scope);
        action(state, app, worker, at);
        return;
    }
    let files = {
        let mut files: Vec<&Path> = paths
            .iter()
            .flat_map(|w| match w {
                Wanted::Mosaic(p) | Wanted::Stance(p) => vec![p.as_path()],
                Wanted::Profiles(_) => frames.iter().map(|k| k.path.as_path()).collect(),
            })
            .collect();
        files.sort();
        files.dedup();
        files.len()
    };
    let mut st = state.borrow_mut();
    st.views.loads.next += 1;
    let id = st.views.loads.next;
    st.views.loads.queue.push_front(Pending {
        id,
        frames,
        scope,
        action: Some(action),
        what,
        pick: false,
        landed: false,
        at: greycard_edit::Order::act(),
    });
    let line = tr!("reading {n} frame..." | "reading {n} frames..." % files);
    app.set_status(line.as_str().into());
    st.views.reading_line = Some(line);
    #[cfg(test)]
    {
        MOSAICS_QUEUED.with(|q| q.borrow_mut().push((id, paths)));
    }
    #[cfg(not(test))]
    {
        let app_weak = app.as_weak();
        if paths.iter().any(|w| matches!(w, Wanted::Profiles(_))) {
            let app_weak = app_weak.clone();
            slint::Timer::single_shot(FRAMES_GIVE_UP, move || {
                let (Some(app), Some(state), Some(worker)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                    crate::WORKER.with(|w| w.borrow().clone()),
                ) else {
                    return;
                };
                give_up_on(&state, &app, &worker, id);
            });
        }
        let kept = paths.clone();
        let spawned = std::thread::Builder::new()
            .name("greycard mosaics read".into())
            .spawn(move || {
                let started = Instant::now();
                let n = paths.len();
                let results = read_mosaics(paths);
                tracing::debug!(
                    "{n} mosaic(s) read off the window's thread in {:.1} ms",
                    started.elapsed().as_secs_f64() * 1e3
                );
                let _ = slint::invoke_from_event_loop(move || {
                    let (Some(app), Some(state), Some(worker)) = (
                        app_weak.upgrade(),
                        crate::STATE.with(|s| s.borrow().clone()),
                        crate::WORKER.with(|w| w.borrow().clone()),
                    ) else {
                        return;
                    };
                    mosaics_landed(&state, &app, &worker, id, results);
                });
            });
        if let Err(e) = spawned {
            // No thread to be had: read at the next turn, on the
            // window's thread, as before; the caller holds the state.
            tracing::warn!("{e}; the mosaics read on the window's thread");
            let app_weak = app.as_weak();
            slint::Timer::single_shot(Duration::ZERO, move || {
                let (Some(app), Some(state), Some(worker)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                    crate::WORKER.with(|w| w.borrow().clone()),
                ) else {
                    return;
                };
                mosaics_landed(&state, &app, &worker, id, read_mosaics_here(kept));
            });
        }
    }
}

/// `action` on `frames` once the camera profile directory has a listing,
/// for a sync, a paste, or a preset that carries a `named` profile: which
/// frames it fits, and whether it has a tone curve, is the listing's to
/// say. Run now when there is one, as from the first moments of a
/// session on; else the whole of it waits, as for a mosaic
/// ([`after_mosaics`]), so it is one step or none. A directory that does
/// not answer is given up on ([`give_up_on`]).
// As `after_mosaics`, whose arguments these are.
#[allow(clippy::too_many_arguments)]
pub(crate) fn after_profiles(
    state: &Rc<Shared>,
    app: &App,
    worker: &Rc<Worker>,
    named: bool,
    frames: Vec<Key>,
    scope: Scope,
    what: Request,
    action: Action,
) {
    let wanted = named
        .then(crate::panel::assets::profiles_unlisted)
        .flatten()
        .map(Wanted::Profiles);
    after_mosaics(
        state,
        app,
        worker,
        wanted.into_iter().collect(),
        frames,
        scope,
        what,
        action,
    );
}

/// Request `id` still waits on a read that does not end: dropped whole
/// and said, and the requests behind it run.
pub(crate) fn give_up_on(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, id: u64) {
    {
        let mut st = state.borrow_mut();
        let queue = &mut st.views.loads.queue;
        let Some(at) = queue.iter().position(|p| p.id == id && !p.landed) else {
            return;
        };
        let dropped = queue.remove(at);
        say_unlaid(app, dropped.iter(), "the read it waits on does not end");
        if !st.views.loads.reading() {
            bar_done(&mut st, app);
        }
    }
    run_ready(state, app, worker);
}

/// The syncs, pastes, and presets among `dropped`, which lay nothing now:
/// each logged, and the last said.
fn say_unlaid<'a>(app: &App, dropped: impl Iterator<Item = &'a Pending>, why: &str) {
    for (p, onto) in dropped.filter_map(|p| Some((p, lays_onto(p)?))) {
        tracing::warn!("the {} onto {onto} frame(s) dropped: {why}", p.what.log());
        app.set_status(p.what.not_applied(onto).into());
    }
}

/// How many frames `p` lays an edit's sections onto: `None` for another
/// kind of request.
fn lays_onto(p: &Pending) -> Option<usize> {
    match p.what {
        Request::Preset | Request::Paste => Some(p.frames.len()),
        // The first is the one synced from.
        Request::Sync => Some(p.frames.len().saturating_sub(1)),
        _ => None,
    }
}

/// The window closes with syncs, pastes, or presets still waiting on
/// their reads: none of them laid anything, and the log says so.
pub(crate) fn log_unlaid(st: &State) {
    for (p, onto) in st
        .views
        .loads
        .queue
        .iter()
        .filter_map(|p| Some((p, lays_onto(p)?)))
    {
        tracing::warn!(
            "the {} onto {onto} frame(s) was still waiting as the window closed: not laid",
            p.what.log()
        );
    }
}

/// [`read_mosaics`] on the window's thread, which must never wait at
/// the gate on the buffers a file's length.
fn read_mosaics_here(paths: Vec<Wanted>) -> Vec<Found> {
    greycard_core::decode::foreground(|| read_mosaics(paths))
}

/// Each of `paths` read: a mosaic from its image description
/// (`decode::mosaic_path`, a millisecond or two locally), a file that
/// will not say unreadable; a stance from the file's header
/// (`decode::stance_path`), none where it will not say. Each said in
/// the log when it fails.
fn read_mosaics(paths: Vec<Wanted>) -> Vec<Found> {
    use crate::panel::browser::OpenMosaic;
    paths
        .into_iter()
        .map(|wanted| match wanted {
            Wanted::Mosaic(path) => {
                let m = match greycard_core::decode::mosaic_path(&path) {
                    Ok(Some(m)) => OpenMosaic::Known(m),
                    Ok(None) => OpenMosaic::NotMosaic,
                    Err(e) => {
                        tracing::warn!("{}: its mosaic: {e}", file_name(&path));
                        OpenMosaic::Unreadable
                    }
                };
                Found::Mosaic(path, m)
            }
            Wanted::Stance(path) => {
                let s = greycard_core::decode::stance_path(&path)
                    .inspect_err(|e| {
                        tracing::warn!("{}: how the frame stands: {e}", file_name(&path))
                    })
                    .ok();
                Found::Stance(path, s)
            }
            Wanted::Profiles(dir) => {
                greycard_edit_io::profiles::refresh_in(&dir, false, &[]);
                Found::Profiles
            }
        })
        .collect()
}

/// What `read` found, kept for the session.
fn learn(st: &mut State, app: &App, read: Vec<Found>) {
    for found in read {
        match found {
            Found::Mosaic(path, m) => crate::panel::browser::learn_mosaic(st, app, &path, m),
            Found::Stance(path, Some(s)) => {
                st.develop.stances.insert(path, s);
            }
            Found::Stance(_, None) | Found::Profiles => {}
        }
    }
}

/// The mosaics read for request `id`, on the window's thread: kept,
/// the request marked, and the requests ready run in order.
fn mosaics_landed(
    state: &Rc<Shared>,
    app: &App,
    worker: &Rc<Worker>,
    id: u64,
    results: Vec<Found>,
) {
    {
        let mut st = state.borrow_mut();
        learn(&mut st, app, results);
        match st.views.loads.queue.iter_mut().find(|p| p.id == id) {
            Some(p) => p.landed = true,
            None => tracing::debug!("a mosaics read came in for a request since dropped"),
        }
        // A sidecar read that landed while this was out left the bar
        // to whoever landed last.
        if !st.views.loads.reading() {
            bar_done(&mut st, app);
        }
    }
    run_ready(state, app, worker);
}

/// A held test's mosaic reads, each read in place, not yet landed.
#[cfg(test)]
pub(crate) type HeldMosaics = Vec<(u64, Vec<Found>)>;

/// The mosaic reads a held test asked for, read here.
#[cfg(test)]
pub(crate) fn read_held_mosaics() -> HeldMosaics {
    let held: Vec<(u64, Vec<Wanted>)> = MOSAICS_QUEUED.with(|q| q.borrow_mut().drain(..).collect());
    held.into_iter()
        .map(|(id, paths)| (id, read_mosaics(paths)))
        .collect()
}

/// [`read_held_mosaics`]' reads landed, in order.
#[cfg(test)]
pub(crate) fn land_mosaics(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, read: HeldMosaics) {
    for (id, results) in read {
        mosaics_landed(state, app, worker, id, results);
    }
}

#[cfg(test)]
thread_local! {
    /// Whether a test's mosaic reads wait for `land_pending`, as off
    /// the window's thread they would; else they are read in place.
    pub(crate) static HOLD_MOSAICS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The mosaic reads a held test's requests asked for, by id.
    static MOSAICS_QUEUED: std::cell::RefCell<Vec<(u64, Vec<Wanted>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A read a test's request asked for: the request's id, the list's
/// generation, the paths to read, whether sidecars are on, and
/// what a raw with none starts with.
#[cfg(test)]
type QueuedRead = (
    u64,
    u64,
    Vec<PathBuf>,
    Vec<Ask>,
    Option<greycard_edit::Placement>,
    greycard_edit_io::on_disk::Fresh,
);

#[cfg(test)]
thread_local! {
    /// The reads a test's requests asked for, waiting for the test to
    /// run and land them (`land_pending`): there is no event loop to
    /// land them on, as the roots' reads are queued.
    pub(crate) static QUEUED: std::cell::RefCell<Vec<QueuedRead>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The read for request `id`: `to_read`'s sidecars on the pool, landed
/// on the window's thread when in, under the list it was started on
/// (`Views::view_generation`): started under another list, it fills
/// nothing. In a test, queued for `land_pending`.
fn read(st: &mut State, app: &App, id: u64, to_read: Vec<PathBuf>) {
    let write = st.window.sidecars();
    let fresh = st.window.fresh();
    let generation = st.views.view_generation;
    // What each frame's row knows of its lift and its camera's stars,
    // so a read opens no raw for them.
    let lifts = knows_of(st, &to_read);
    bar_started(st, app, to_read.len());
    st.views.loads.in_flight.insert(id, to_read.clone());
    #[cfg(test)]
    {
        QUEUED.with(|q| {
            q.borrow_mut()
                .push((id, generation, to_read, lifts, write, fresh))
        });
    }
    #[cfg(not(test))]
    {
        let progress = st.views.loads.progress.clone();
        let app_weak = app.as_weak();
        let paths = to_read.clone();
        let spawned = std::thread::Builder::new()
            .name("greycard sidecars read".into())
            .spawn(move || {
                let started = Instant::now();
                // Nothing waits on it: the frame's header unmapped, as
                // every reader off the window's thread asks it.
                let held = bring_knowing(
                    &to_read,
                    &lifts,
                    write,
                    &fresh,
                    progress.as_deref().map(|p| &p.read),
                    greycard_edit_io::on_disk::frame_shape,
                );
                tracing::debug!(
                    "{} sidecar(s) read on the pool in {:.1} ms",
                    to_read.len(),
                    started.elapsed().as_secs_f64() * 1e3
                );
                let results: Vec<(PathBuf, Held)> = to_read.into_iter().zip(held).collect();
                let _ = slint::invoke_from_event_loop(move || {
                    let (Some(app), Some(state), Some(worker)) = (
                        app_weak.upgrade(),
                        crate::STATE.with(|s| s.borrow().clone()),
                        crate::WORKER.with(|w| w.borrow().clone()),
                    ) else {
                        return;
                    };
                    landed(&state, &app, &worker, id, generation, results);
                });
            });
        if let Err(e) = spawned {
            // No thread to be had: read here, on the window's thread.
            tracing::warn!("{e}; the sidecars read on the window's thread");
            st.views.loads.in_flight.remove(&id);
            // The window waits on it: its mapped header read.
            let lifts = knows_of(st, &paths);
            let held = bring_knowing(
                &paths,
                &lifts,
                write,
                &st.window.fresh(),
                None,
                crate::panel::browser::header_shape,
            );
            let results: Vec<(PathBuf, Held)> = paths.into_iter().zip(held).collect();
            for (path, h) in results {
                if let Some(file) = st.file_by_path(&path)
                    && !file_is_loaded(st, file)
                {
                    take(st, app, file, h);
                }
            }
            if let Some(p) = st.views.loads.queue.iter_mut().find(|p| p.id == id) {
                p.landed = true;
            }
            if !st.views.loads.reading() {
                bar_done(st, app);
            }
            // The actions run at the next turn: the caller holds the
            // state.
            let app_weak = app.as_weak();
            slint::Timer::single_shot(Duration::ZERO, move || {
                let (Some(app), Some(state), Some(worker)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                    crate::WORKER.with(|w| w.borrow().clone()),
                ) else {
                    return;
                };
                run_ready(&state, &app, &worker);
            });
        }
    }
}

/// A test's turn at the reads its requests queued: each read in place
/// and landed, its action run in its turn; how many reads landed.
#[cfg(test)]
pub(crate) fn land_pending(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>) -> usize {
    let mut n = 0;
    loop {
        let reads: Vec<QueuedRead> = QUEUED.with(|q| q.borrow_mut().drain(..).collect());
        let mosaics = read_held_mosaics();
        if reads.is_empty() && mosaics.is_empty() {
            break;
        }
        n += mosaics.len();
        land_mosaics(state, app, worker, mosaics);
        for (id, generation, to_read, lifts, write, fresh) in reads {
            let held = bring_knowing(
                &to_read,
                &lifts,
                write,
                &fresh,
                None,
                greycard_edit_io::on_disk::frame_shape,
            );
            landed(
                state,
                app,
                worker,
                id,
                generation,
                to_read.into_iter().zip(held).collect(),
            );
            n += 1;
        }
    }
    run_ready(state, app, worker);
    n
}

/// A read done, on the window's thread: each sidecar into the frame
/// its path is at, where that frame still stands in (a request dropped
/// meanwhile still brings the sidecars it read; they are as good), the
/// request marked, the bar moved on, and the requests ready to run
/// run in order. A read started under another list fills nothing: the
/// path may have been written since it started (a culling control, an
/// export's record), and its older bytes would be saved over the newer
/// by the next key. A stand-in is filled only by a read of its own list.
fn landed(
    state: &Rc<Shared>,
    app: &App,
    worker: &Rc<Worker>,
    id: u64,
    generation: u64,
    results: Vec<(PathBuf, Held)>,
) {
    {
        let mut st = state.borrow_mut();
        if st.views.view_generation == generation {
            for (path, h) in results {
                if let Some(file) = st.file_by_path(&path)
                    && !file_is_loaded(&st, file)
                {
                    take(&mut st, app, file, h);
                }
            }
        } else {
            tracing::debug!(
                "a read of {} sidecar(s) started under another list; nothing taken from it",
                results.len()
            );
        }
        match st.views.loads.queue.iter_mut().find(|p| p.id == id) {
            Some(p) => p.landed = true,
            None => tracing::debug!("a sidecar read came in for a request since dropped"),
        }
        st.views.loads.in_flight.remove(&id);
        crate::panel::look_rename::read_landed(&mut st, app, id);
        if !st.views.loads.reading() {
            bar_done(&mut st, app);
        }
    }
    run_ready(state, app, worker);
}

/// Run every request at the front of the queue whose read is in, in
/// order, each on the frames its paths are at now.
pub(crate) fn run_ready(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>) {
    loop {
        let next = {
            let mut st = state.borrow_mut();
            match st.views.loads.queue.front() {
                Some(p) if p.landed => st.views.loads.queue.pop_front(),
                _ => None,
            }
        };
        let Some(mut p) = next else {
            return;
        };
        let at = resolve(&state.borrow(), &p.frames, p.scope);
        if let Some(action) = p.action.take() {
            greycard_edit::Order::during(p.at, || action(state, app, worker, at.clone()));
        }
        say_gone(app, &p.frames, &at, &p.what);
    }
}

/// A frame a request named that is no longer in the list when the
/// request runs (moved, or gone, or a version since deleted) took
/// nothing of it: said, after the action has had its say.
fn say_gone(app: &App, frames: &[Key], at: &[Option<usize>], what: &Request) {
    let gone: Vec<&Key> = frames
        .iter()
        .zip(at)
        .filter(|(_, i)| i.is_none())
        .map(|(p, _)| p)
        .collect();
    let said = match gone.as_slice() {
        [] => return,
        [one] => tr!(
            "{frame} moved or is gone; {not_applied}",
            frame = one.said(),
            not_applied = what.not_applied(1)
        ),
        many => tr!(
            "{n} frame moved or is gone; {not_applied}"
                | "{n} frames moved or are gone; {not_applied}" % many.len(),
            not_applied = what.not_applied(many.len())
        ),
    };
    tracing::info!(
        "{} frame(s) moved or gone; the {} was not applied to them",
        gone.len(),
        what.log()
    );
    app.set_status(said.into());
}

/// The pick whose sidecar was on its way is over, opened or not: no
/// pick pending, and the "reading X's sidecar..." line it put up goes
/// with it, when it is still up (an undo that selected another frame,
/// Escape out of culling, a click elsewhere, the read given up on).
/// In culling the bar goes with it even when the line is gone: the
/// mode's own line takes the status over while a slow read is out,
/// and nothing else there puts the bar up.
pub(crate) fn pick_over(st: &mut State, app: &App) {
    if st.views.pick_pending.take().is_none() {
        return;
    }
    let line = st.views.reading_line.take();
    if line.is_some_and(|l| app.get_status() == l.as_str()) {
        app.set_status("".into());
        app.set_busy(false);
    } else if st.culling.cull.is_some() {
        app.set_busy(false);
    }
}

/// The list was replaced: every request out is dropped, actions and
/// all, since the frames they named are gone; a read still out lands
/// on whatever of its paths the new list has.
pub(crate) fn list_replaced(st: &mut State, app: &App) {
    if !st.views.loads.queue.is_empty() {
        tracing::debug!(
            "{} request(s) for sidecars dropped with the list",
            st.views.loads.queue.len()
        );
    }
    say_unlaid(app, st.views.loads.queue.iter(), "the list was replaced");
    st.views.loads.queue.clear();
    pick_over(st, app);
    bar_done(st, app);
}

/// A read of `n` sidecars going out: the bar's count, and the bar's
/// timer if it is not running. The bar itself is the roots view's
/// (`loading_shown` and its line), shown here only while no view's
/// read owns it.
fn bar_started(st: &mut State, app: &App, n: usize) {
    let now = Instant::now();
    let progress = st
        .views
        .loads
        .progress
        .get_or_insert_with(|| Arc::new(Progress::default()));
    let total = progress.total.fetch_add(n, Ordering::Relaxed) + n;
    let read = progress.read.load(Ordering::Relaxed);
    if st.views.loads.since.is_none() {
        st.views.loads.since = Some(now);
        st.views.loads.moved = Some(now);
        st.views.loads.counted = Some(now);
        st.views.loads.seen = (read, total);
        let app_weak = app.as_weak();
        st.views.loads.timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                let (Some(app), Some(state), Some(worker)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                    crate::WORKER.with(|w| w.borrow().clone()),
                ) else {
                    return;
                };
                bar_tick(&state, &app, &worker, Instant::now());
            },
        );
    }
}

/// The timer's tick while frames' reads are out, at `now`: the bar
/// filled to the sidecars read, once a read has been out
/// `roots::LOADING_SHOWN_AFTER`; a read out past the give-up whose
/// count has stood still is given up on, its requests dropped.
pub(crate) fn bar_tick(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, now: Instant) {
    let gave_up = {
        let mut st = state.borrow_mut();
        let (Some(since), Some(progress)) = (st.views.loads.since, st.views.loads.progress.clone())
        else {
            bar_done(&mut st, app);
            return;
        };
        let total = progress.total.load(Ordering::Relaxed);
        let read = progress.read.load(Ordering::Relaxed).min(total);
        if (read, total) != st.views.loads.seen {
            if read != st.views.loads.seen.0 {
                st.views.loads.moved = Some(now);
            }
            st.views.loads.seen = (read, total);
            st.views.loads.counted = Some(now);
        }
        let out = now.saturating_duration_since(since);
        let still = now.saturating_duration_since(st.views.loads.moved.unwrap_or(since));
        let settled = now.saturating_duration_since(st.views.loads.counted.unwrap_or(since));
        if st.views.loads.queue.is_empty() {
            // Nothing left to wait on: the bar's work is done.
            bar_done(&mut st, app);
            false
        } else if out > FRAMES_GIVE_UP && still > FRAMES_STALLED {
            // Every request is dropped, those waiting on the read and
            // those queued behind them alike, and said by name; a pick
            // among them is let go, the frame left as an offline one is
            // shown, its stand-in on the panel.
            let dropped: Vec<Pending> = st.views.loads.queue.drain(..).collect();
            if let Some(pick) = dropped.iter().rfind(|p| p.pick) {
                // A pick left for another frame is dropped without a toast.
                let current = st.views.pick_pending.is_some();
                pick_over(&mut st, app);
                app.set_busy(false);
                if current {
                    given_up_pick(&mut st, app, pick);
                }
            }
            let said = tr!(
                "gave up on {}: the sidecars took too long to read",
                describe(&dropped)
            );
            let kinds: Vec<String> = dropped.iter().map(|p| p.what.log()).collect();
            tracing::warn!(
                "requests dropped, the sidecars did not come in: {}",
                kinds.join(", ")
            );
            bar_done(&mut st, app);
            app.set_status(said.into());
            true
        } else {
            if out >= crate::roots::LOADING_SHOWN_AFTER && !st.views.library.loading {
                let fraction = if total == 0 {
                    0.0
                } else {
                    read as f32 / total as f32
                };
                app.set_loading_fraction(fraction);
                let waiting = (settled >= crate::roots::LOADING_WAITING_AFTER && read < total)
                    .then(|| {
                        let out = st.views.loads.queue.iter().filter(|p| !p.landed);
                        let paths = out.flat_map(|p| &p.frames);
                        crate::roots::one_root_named(
                            &st.views.library.roots,
                            paths.map(|k| k.path.as_path()),
                        )
                    })
                    .flatten();
                app.set_loading_line(
                    crate::roots::loading_words(read, total, waiting.as_deref()).into(),
                );
                app.set_loading_shown(true);
            }
            false
        }
    };
    if gave_up {
        run_ready(state, app, worker);
    }
}

/// Push an error toast naming the frame when its sidecar read times out,
/// since the next status message can overwrite the status line. The camera
/// JPEG stays up and editing stays blocked until the sidecar is read.
fn given_up_pick(st: &mut State, app: &App, pick: &Pending) {
    let Some(c) = pick.frames.first().and_then(|f| st.find_cell(f)) else {
        return;
    };
    let name = file_name(st.path_of(c));
    let word = tr!("{name}: could not read its sidecar", name = name);
    st.window.toasts.push(app, crate::toast::Kind::Error, word);
}

/// No frames' read is out: the bar's timer stopped, and the bar gone
/// unless a view's read has it.
pub(crate) fn bar_done(st: &mut State, app: &App) {
    st.views.loads.since = None;
    st.views.loads.progress = None;
    st.views.loads.moved = None;
    st.views.loads.counted = None;
    st.views.loads.seen = (0, 0);
    st.views.loads.timer.stop();
    if !st.views.library.loading {
        app.set_loading_shown(false);
    }
}

/// Cell `c`'s whole sidecar in hand: read now if it was standing in
/// from its row, one read on this thread. False when it cannot be
/// read, its root being offline, which the status line then says.
/// The meta the read brings replaces the row's (a stale row, an XMP
/// beside the frame taken), and the frame's badges follow.
pub(crate) fn load_frame(st: &mut State, app: &App, c: usize) -> bool {
    let Some(file) = st.file_at(c) else {
        return false;
    };
    load_file(st, app, file)
}

/// [`load_frame`] by the file.
pub(crate) fn load_file(st: &mut State, app: &App, file: usize) -> bool {
    if file_is_loaded(st, file) {
        return true;
    }
    if let Some(root) = offline_root_of(st, &st.files[file]) {
        tracing::info!(
            "{}: its sidecar is not read, {} being offline",
            file_name(&st.files[file]),
            root.display()
        );
        say_offline(st, app, &root, "");
        return false;
    }
    if let Some(why) = st.from_row[file].unread.clone() {
        // A request's read just failed on it: not tried again here, on
        // the window's thread; said again.
        app.set_status(why.into());
        return false;
    }
    let ask = Ask::of(&st.from_row[file], st.window.xmp_sidecars);
    let held = from_disk_knowing(
        &st.files[file],
        st.window.sidecars(),
        &st.window.fresh(),
        ask,
    );
    take(st, app, file, held)
}

/// File `file`'s sidecar read again from the disk on the window's
/// thread and taken, as [`retake_file`] takes it: for a test.
#[cfg(test)]
pub(crate) fn reread_file(st: &mut State, app: &App, file: usize) -> bool {
    let path = st.files[file].clone();
    let ask = Ask::of(&st.from_row[file], st.window.xmp_sidecars);
    let held = from_disk_knowing(&path, st.window.sidecars(), &st.window.fresh(), ask);
    retake_file(st, app, file, held)
}

/// File `file`'s sidecar, read again off the window's thread, taken
/// whatever the window held of it: another writer (an import) wrote
/// it. False when the read did not take.
pub(crate) fn retake_file(st: &mut State, app: &App, file: usize, held: Held) -> bool {
    let path = st.files[file].clone();
    crate::sidecars::reread(st, &path);
    take(st, app, file, held)
}

/// [`load_frames`] for a change to each frame's file: those whose
/// sidecar is read-only (§724) left out too, each logged and the
/// status line saying so.
pub(crate) fn writable_frames(st: &mut State, app: &App, cells: &[usize]) -> Vec<usize> {
    let mut kept = load_frames(st, app, cells);
    let before = kept.len();
    kept.retain(|&c| !crate::panel::browser::refused_read_only(st, c));
    if kept.len() < before {
        app.set_status(crate::panel::browser::newer_words().into());
    }
    kept
}

/// Every cell of `cells` loaded, those under an offline root left out
/// and said; the ones in hand, in the order given. A file is read once
/// however many of its cells are named; more than one to read is read
/// on the rayon pool.
pub(crate) fn load_frames(st: &mut State, app: &App, cells: &[usize]) -> Vec<usize> {
    let mut kept = Vec::with_capacity(cells.len());
    let mut to_read: Vec<usize> = Vec::new();
    let mut offline: Option<PathBuf> = None;
    let mut unread: Option<String> = None;
    // Files left alone, their `.gcd` not found: said once, by their
    // number when more than one, after the reads.
    let mut missing: Vec<usize> = Vec::new();
    for &c in cells {
        let Some(file) = st.file_at(c) else {
            continue;
        };
        if file_is_loaded(st, file) {
            kept.push(c);
        } else if let Some(root) = offline_root(st, c) {
            offline.get_or_insert(root);
        } else if left_missing(st, file) {
            if !missing.contains(&file) {
                missing.push(file);
            }
        } else if let Some(why) = &st.from_row[file].unread {
            // A request's read just failed on it: left out, not read
            // again on the window's thread.
            unread.get_or_insert_with(|| why.clone());
        } else {
            kept.push(c);
            if !to_read.contains(&file) {
                to_read.push(file);
            }
        }
    }
    if let Some(root) = offline {
        let left_out = cells.len() - kept.len();
        tracing::info!(
            "{left_out} frame(s) under {} left out: it is offline",
            root.display()
        );
        say_offline(st, app, &root, &tr!(": left out"));
    }
    if let Some(why) = unread {
        app.set_status(why.into());
    }
    let mut failed: Vec<usize> = Vec::new();
    match to_read.len() {
        0 => {}
        1 => {
            let file = to_read[0];
            let ask = Ask::of(&st.from_row[file], st.window.xmp_sidecars);
            let held = from_disk_knowing(
                &st.files[file],
                st.window.sidecars(),
                &st.window.fresh(),
                ask,
            );
            if !take(st, app, file, held) {
                failed.push(file);
            }
        }
        n => {
            let started = std::time::Instant::now();
            let paths: Vec<PathBuf> = to_read.iter().map(|&f| st.files[f].clone()).collect();
            let xmp = st.window.xmp_sidecars;
            let lifts: Vec<Ask> = to_read
                .iter()
                .map(|&f| Ask::of(&st.from_row[f], xmp))
                .collect();
            // The window waits on the pool: its mapped header read,
            // never a raw read whole; each frame's lift and stars its
            // row's.
            let held = bring_knowing(
                &paths,
                &lifts,
                st.window.sidecars(),
                &st.window.fresh(),
                None,
                crate::panel::browser::header_shape,
            );
            for (file, h) in to_read.into_iter().zip(held) {
                if !take(st, app, file, h) {
                    failed.push(file);
                }
            }
            tracing::debug!(
                "{n} sidecars read on the pool in {:.1} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
        }
    }
    for &file in &failed {
        if left_missing(st, file) && !missing.contains(&file) {
            missing.push(file);
        }
    }
    if let Some(said) = missing_words_for(st, &missing) {
        app.set_status(said.into());
    }
    // A sidecar that could not be read is left out: whatever the
    // caller would write, it would write over the frame's own. A
    // version's cell whose line the read found gone stays: a file action
    // (a key, a turn) is the file's still, and a line action asks the
    // line and lays nothing on none (`State::line_mut`).
    kept.retain(|&c| st.file_at(c).is_some_and(|f| !failed.contains(&f)));
    kept
}

/// A read of file `file`'s sidecar landing with `sidecar`, as a
/// request's does: for a test of what comes in late.
#[cfg(test)]
pub(crate) fn land_read(st: &mut State, app: &App, file: usize, sidecar: Sidecar) -> bool {
    let held = Held {
        sidecar,
        ..from_nothing(&st.files[file], &st.window.fresh(), Lift::Left)
    };
    take(st, app, file, held)
}

/// `held` becomes file `file`'s: the sidecar, the seed, and the row no
/// longer standing in. Badges follow the meta the read brought, on
/// every cell of the file. A read that did not take is not taken — a
/// `.gcd` that could not be read, over any frame, or none found where
/// the row of a frame standing in says there is a develop — since the
/// next save would write the default edit over the frame's own: the
/// frame is held (standing in, what it held kept), the status line
/// says why, and false. A read that
/// found other versions than the row listed moves the list at the next
/// turn ([`crate::versions::settle_later`]): the caller may hold cell
/// numbers.
fn take(st: &mut State, app: &App, file: usize, held: Held) -> bool {
    let Held {
        sidecar,
        from_row,
        trouble,
        gone,
        ..
    } = held;
    let recorded = st.from_row.get(file).is_some_and(on_record);
    // A sidecar the row has on record, which the read looked at again
    // and found surely deleted on a local volume (`look_again`): the row
    // is stale, and the frame opens as new (issue 603). Nothing here asks
    // the disk.
    let deleted = recorded && trouble == Some(Trouble::Missing) && gone;
    let missing = trouble == Some(Trouble::Missing) && recorded && !deleted;
    let why = match &trouble {
        Some(Trouble::Unreadable(e)) => Some(unreadable_words(&st.files[file], e)),
        Some(Trouble::Missing) if missing => {
            // A version, edited or not, is data the default must not go
            // over: its cell would go at the next turn, and the next save
            // would write a sidecar without it over the real one. Marks
            // alone in a `.gcd` are the frame's too.
            tracing::warn!(
                "{}: its sidecar was not found, though the library has a sidecar, an edit, \
                 an export or a version of it on record; nothing is written over it",
                st.files[file].display()
            );
            Some(missing_words(&st.files[file]))
        }
        _ => None,
    };
    if deleted {
        tracing::info!(
            "{}: its sidecar is gone, though the library had a sidecar, an edit, an export \
             or a version of it on record; opened as a new frame",
            file_name(&st.files[file])
        );
        // The row brought up to date, its marks and versions with it.
        if let Some(indexer) = &st.views.index {
            indexer.file(st.files[file].clone());
        }
    }
    if let Some(why) = why {
        // The missing case said its detail above.
        if !missing {
            tracing::warn!("{why}");
        }
        app.set_status(why.clone().into());
        // A loaded frame read again (another writer's file) is held
        // too, keeping what it held.
        st.from_row[file].read = false;
        st.from_row[file].unread = Some(why);
        st.from_row[file].missing = missing;
        return false;
    }
    st.sidecars[file] = sidecar;
    // A read that was out when the lens setting for new edits flipped
    // starts as it says now.
    follow_fresh_file(st, file);
    // A read that was out when a look it names was renamed: it takes the
    // new name, the open frame's too, before the panel is opened on it.
    crate::panel::look_rename::caught_up(st, file);
    // A merged file's edit held in memory, sidecars being off.
    crate::panel::merge::held(st);
    let iso = st.from_row[file].iso;
    st.from_row[file] = FromRow { iso, ..from_row };
    // The versions the read found against the cells the row made: a
    // version the row did not list, or one it listed that is gone,
    // moves the list once the caller is done with its numbers.
    if versions_differ(st, file) {
        crate::versions::settle_later(app);
    }
    // The cells follow what the read found: the meta, and the marks
    // for an edit and an export, which the row only stood in for.
    for c in st.cells_of_file(file) {
        crate::panel::browser::show_badges(st, app, c);
    }
    // Its edits are known now: shown in its cells, or the camera's.
    crate::edited::refresh_file(st, file);
    // The frame on screen, its panel the stand-in's: opened on its own
    // sidecar now, whatever brought it in (a stalled read after the
    // give-up, a key's read, a preset's load), so the next slider
    // moves from the frame's edit and not over it. A pick still
    // pending is opened by its own request; culling's panel is not
    // the frame's.
    if let Some(c) = st.current
        && st.file_at(c) == Some(file)
        && st.culling.cull.is_none()
        && st.views.pick_pending.is_none()
        && st.views.panel_stand_in.as_deref() == st.files.get(file).map(PathBuf::as_path)
        && let Some(worker) = crate::WORKER.with(|w| w.borrow().clone())
    {
        crate::panel::browser::open_frame(st, app, &worker, c);
    }
    true
}

/// Every frame held brought to what a raw's new edit starts with now
/// (`Window::fresh`): each line nobody developed (§724), read or
/// standing in, restarted as the setting says, its seed kept; a line
/// with a recorded state keeps its own. Nothing is recorded or written,
/// and the frames stay untouched. What a frame held since its list was
/// read would otherwise keep the setting as it was then. The files whose
/// start changed.
pub(crate) fn follow_fresh(st: &mut State) -> Vec<usize> {
    (0..st.files.len().min(st.sidecars.len()))
        .filter(|&file| follow_fresh_file(st, file))
        .collect()
}

/// [`follow_fresh`] for a list just read, its frames held `under` what
/// the settings said when the read was sent. A frame standing in from its
/// row that nobody has changed since has nothing to follow: it was made
/// under that same say, or followed when the settings last changed. With
/// `under` not known or not what they say now, every frame follows.
pub(crate) fn follow_read(st: &mut State, under: Option<&greycard_edit_io::on_disk::Fresh>) {
    let same = under.is_some_and(|under| under.is(&st.window.fresh()));
    for file in 0..st.files.len().min(st.sidecars.len()) {
        if !same || file_is_loaded(st, file) {
            follow_fresh_file(st, file);
        }
    }
}

/// [`follow_fresh`] for file `file` alone; whether its start changed.
fn follow_fresh_file(st: &mut State, file: usize) -> bool {
    let fresh = st.window.fresh();
    match (st.files.get(file), st.sidecars.get_mut(file)) {
        (Some(path), Some(sidecar)) => {
            greycard_edit_io::on_disk::follow_fresh(path, sidecar, &fresh)
        }
        _ => false,
    }
}

/// Whether file `file`'s cells are not its sidecar's versions, in
/// order: the list is to follow the sidecar.
pub(crate) fn versions_differ(st: &State, file: usize) -> bool {
    let listed: Vec<Option<&str>> = st
        .cells_of_file(file)
        .into_iter()
        .map(|c| st.version_of(c))
        .collect();
    let wants = st.wanted_of_file(file);
    let wants: Vec<Option<&str>> = wants.iter().map(|v| v.as_deref()).collect();
    listed != wants
}

/// File `file`'s row as the index has it now, taken into the frame
/// while its sidecar stands in: the meta, the seed, the turns and the
/// versions. A frame already loaded keeps what memory holds. True when
/// what the browser shows of the frame changed (its badges, its turns,
/// a version's name, what the filter would say). A version the row now
/// lists that the cells lack, or one gone, moves the list at the next
/// turn: the caller may hold cell numbers.
pub(crate) fn apply_row(st: &mut State, file: usize, row: &RowMeta) -> bool {
    apply_camera(st, file, row);
    take_row(st, file, row)
}

/// [`apply_row`]'s first half: a frame whose camera's frame the row read
/// anew asks again for its pictures, which are cut to it (a row whose
/// maker's tags the step to schema 17 left unread, read since).
pub(crate) fn apply_camera(st: &mut State, file: usize, row: &RowMeta) {
    if st
        .files
        .get(file)
        .is_some_and(|path| note_camera_of_row(path, row))
    {
        reframed(st, file);
    }
}

/// Whether [`take_row`] of `row` would leave a frame held as `from` and
/// `held` as it is: one read, or one its row stands in for unchanged.
fn is_as_row(from: &FromRow, held: &Sidecar, row: &RowMeta) -> bool {
    from.read
        || (from.is_of(row)
            && held.meta == row.meta
            && (held.versions.iter().map(|v| (&v.id, &v.name)))
                .eq(row.versions.iter().map(|v| (&v.id, &v.name))))
}

/// [`take_row`] of each of `rows`, by file; whether any said so. Nearly
/// every row of a list read again says what is held already, and in a
/// long list each is a look at memory no longer at hand: those are told
/// on a few threads side by side, which the window waits for.
pub(crate) fn take_rows(st: &mut State, rows: &[(usize, &RowMeta)]) -> bool {
    const A_THREAD: usize = 10_000;
    let (from_row, sidecars) = (&st.from_row, &st.sidecars);
    let moved_of = |rows: &[(usize, &RowMeta)]| -> Vec<usize> {
        (rows.iter().enumerate())
            .filter(
                |(_, (file, row))| match (from_row.get(*file), sidecars.get(*file)) {
                    (Some(from), Some(held)) => !is_as_row(from, held, row),
                    _ => false,
                },
            )
            .map(|(n, _)| n)
            .collect()
    };
    let each = rows.len().div_ceil(4).max(A_THREAD);
    let moved: Vec<usize> = if rows.len() <= each {
        moved_of(rows)
    } else {
        std::thread::scope(|scope| {
            let parts: Vec<_> = (rows.chunks(each))
                .map(|part| {
                    std::thread::Builder::new()
                        .name("greycard rows compared".into())
                        .spawn_scoped(scope, || moved_of(part))
                        // With no thread to be had, compared here.
                        .map_err(|_| moved_of(part))
                })
                .collect();
            (parts.into_iter().enumerate())
                .flat_map(|(n, part)| {
                    let part = match part {
                        Ok(thread) => thread.join().expect("a row compared"),
                        Err(here) => here,
                    };
                    part.into_iter().map(move |at| n * each + at)
                })
                .collect()
        })
    };
    let mut shows = false;
    for n in moved {
        let (file, row) = rows[n];
        shows |= take_row(st, file, row);
    }
    shows
}

/// [`apply_row`]'s second half: all but the camera's frame.
fn take_row(st: &mut State, file: usize, row: &RowMeta) -> bool {
    let Some(from) = st.from_row.get_mut(file) else {
        return false;
    };
    if from.read {
        return false;
    }
    let next = FromRow::of(row);
    let edited = from.edited != next.edited || from.versions != next.versions;
    let rewritten = from.sidecar != next.sidecar || from.develop_key != next.develop_key;
    let turned = from.turns != next.turns
        || edited
        || from.exported != next.exported
        || from.edit_marks != next.edit_marks;
    *from = next;
    // Whether each cell shows an edit, and under what key, as the row
    // now says.
    if rewritten {
        for c in st.cells_of_file(file) {
            crate::edited::changed(st, c);
        }
    } else if edited {
        crate::edited::refresh_file(st, file);
    }
    let mut moved = st.sidecars[file].meta != row.meta;
    if moved {
        st.sidecars[file].meta = row.meta.clone();
    }
    // The capture's lift a pass read since (a row from before the
    // column), on the stand-in's lines; a row not read for it changes
    // nothing.
    if let (Some(start), Some(path)) = (row.start, st.files.get(file)) {
        let path = path.clone();
        let was = st.sidecars[file].line.current().clone();
        greycard_edit_io::on_disk::lift_unrecorded(
            &path,
            &mut st.sidecars[file],
            Lift::Known(start),
        );
        moved |= *st.sidecars[file].line.current() != was;
    }
    // The versions as the row lists them now, on the stand-in: a name
    // changed shows on its cell, and one made or deleted elsewhere
    // moves the list.
    let named = |versions: &[greycard_edit::Version]| -> Vec<(String, String)> {
        versions
            .iter()
            .map(|v| (v.id.clone(), v.name.clone()))
            .collect()
    };
    let listed: Vec<(String, String)> = row
        .versions
        .iter()
        .map(|v| (v.id.clone(), v.name.clone()))
        .collect();
    if named(&st.sidecars[file].versions) != listed {
        let line = st.sidecars[file].line.clone();
        st.sidecars[file].versions = versions_of_row(row, || line.clone());
        moved = true;
        if versions_differ(st, file)
            && let Some(app) = st.window.app.upgrade()
        {
            crate::versions::settle_later(&app);
        }
    }
    moved || turned
}

/// File `file`'s camera frame became known (its row read since its
/// pictures were made): the culling loupe's, the stand-in's and the
/// lightbox's copies of the camera's picture go, to be asked for again
/// cut; and its cells' thumbnails are asked for again as they are in
/// view, those in view now at once ([`ask_reframed`]).
fn reframed(st: &mut State, file: usize) {
    let Some(path) = st.files.get(file).cloned() else {
        return;
    };
    st.views.reframed.insert(path);
    for c in st.cells_of_file(file) {
        crate::lightbox::forget(st, c);
        for cull in [st.culling.cull.as_mut(), st.culling.hold.as_mut()]
            .into_iter()
            .flatten()
        {
            if cull.cache.get(c).is_some_and(|p| !p.edited) {
                cull.cache.forget(c);
            }
        }
    }
    if st.culling.cull.is_some() {
        crate::panel::cull::cull_refresh(st);
    }
    let Some(worker) = crate::WORKER.with(|w| w.borrow().clone()) else {
        return;
    };
    for (first, last) in [st.views.grid_shown, st.views.strip_shown]
        .into_iter()
        .flatten()
    {
        ask_reframed(st, &worker, first.max(0) as usize, last.max(0) as usize);
    }
}

/// The cells shown in rows `first..=last` whose file was reframed
/// ([`reframed`]) and has a picture in hand ask for it again, cut; a
/// file goes off the list once asked. Called where the grid and the
/// strip say what they show.
pub(crate) fn ask_reframed(st: &mut State, worker: &Worker, first: usize, last: usize) {
    if st.views.reframed.is_empty() {
        return;
    }
    let mut asked = Vec::new();
    for row in first..=last {
        let Some(&c) = st.views.shown.get(row) else {
            break;
        };
        let path = st.path_of(c);
        if st.views.reframed.contains(path) && st.views.thumb_made.get(c).is_some_and(|&m| m > 0) {
            asked.push(path.clone());
            ask_shown(st, worker, c);
        }
    }
    for path in asked {
        st.views.reframed.remove(&path);
    }
}

/// The camera's frame of the file at `path` as its row says, where the
/// row's maker's tags are read; what was known goes where they are not,
/// to be read with them. True when the row moved what a picture of the
/// file is cut to.
fn note_camera_of_row(path: &std::path::Path, row: &RowMeta) -> bool {
    match row.camera_frame {
        Some(camera) => crate::edited_pictures::note_camera(path, camera),
        None => {
            crate::edited_pictures::forget_camera(path);
            false
        }
    }
}

/// Cell `c`, which may show a picture already, asked for it again:
/// the ask noted by frame, with when, until a picture the worker began
/// after it lands (`deliver::take_thumbnail`). A list renumbered before
/// then drops what the pool has queued or in hand, and asks again only
/// for the cells it owes (`roots::owed_thumbnails`), which a tile still
/// showing its old picture would not be without the note. Every ask
/// for a picture past a cell's first goes through here.
pub(crate) fn ask_shown(st: &mut State, worker: &Worker, c: usize) {
    if let Some(frame) = st.key_of(c) {
        st.views.asked_again.insert(frame, Instant::now());
    }
    worker.send(thumb_job(st, c));
}

/// The thumbnail job for cell `c`: its frame's picture made from the
/// file, or, under a root that is offline, looked up in the cache by
/// the row's key and nothing else, since the file cannot be read.
pub(crate) fn thumb_job(st: &State, c: usize) -> Job {
    let frame = st.key_of(c).expect("a cell of the list");
    if is_offline(st, c)
        && let Some((hash, stamp)) = st.from_row.get(st.file_of(c)).and_then(|r| r.key.clone())
    {
        return Job::CachedThumbnail {
            index: c,
            frame,
            hash,
            stamp,
        };
    }
    Job::Thumbnail { index: c, frame }
}

/// [`thumb_job`] for each of `cells`, sent: the pool looks at its queue
/// once for them all ([`crate::worker::Worker::ask_thumbnails`]).
pub(crate) fn ask_all(st: &State, worker: &Worker, cells: impl IntoIterator<Item = usize>) {
    let mut asked = Vec::new();
    for c in cells {
        match thumb_job(st, c) {
            Job::Thumbnail { index, frame } => asked.push((index, frame)),
            cached => worker.send(cached),
        }
    }
    worker.ask_thumbnails(asked);
}

/// The roots found offline changed under the list: a frame whose root
/// came back has its picture asked for again, since a miss in the
/// cache while it was offline was counted as a failure, and so has one
/// whose picture is smaller than the cells want, since a miss at the
/// larger size left the smaller up; every tile's dimming follows in the
/// rebuild the caller does.
pub(crate) fn roots_changed(
    st: &mut State,
    worker: &crate::worker::Worker,
    was: &HashSet<PathBuf>,
    now: &HashSet<PathBuf>,
) {
    let back: Vec<&PathBuf> = was.iter().filter(|r| !now.contains(*r)).collect();
    if back.is_empty() {
        return;
    }
    crate::panel::cull::read_again_under(st, &back);
    crate::panel::cull::tiles_ask_again(st, worker);
    let mut again = Vec::new();
    let want = st.views.thumb_want;
    for c in 0..st.cells.len() {
        if !back.iter().any(|r| st.path_of(c).starts_with(r)) {
            continue;
        }
        let failed = st.views.thumb_failed.get(c) == Some(&true)
            && st.views.thumb_base.get(c).is_some_and(Option::is_none);
        // A picture in hand smaller than the cells want, a larger one
        // missed in the cache while the root was away.
        let made = st.views.thumb_made.get(c).copied().unwrap_or(0);
        let small = made > 0 && crate::grid::wants_bigger(made, want);
        if failed || small {
            st.views.thumb_failed[c] = false;
            if small {
                st.views.thumb_asked[c] = want;
            }
            again.push(c);
        }
    }
    if !again.is_empty() {
        let now = Instant::now();
        let frames: Vec<_> = again.iter().filter_map(|&c| st.key_of(c)).collect();
        (st.views.asked_again).extend(frames.into_iter().map(|frame| (frame, now)));
        let asked = again.len();
        ask_all(st, worker, again);
        tracing::info!("library: {asked} picture(s) asked for again, their root back online");
    }
}

#[cfg(test)]
mod unreadable {
    use super::*;
    use crate::testing::{remove_dir_retry, scratch_dir, state_for, window};

    /// The two `.gcd`s that will not read: an edit at a schema past
    /// this build's, as a later build writes, and one damaged.
    fn bodies() -> [(&'static str, String); 2] {
        let newer = greycard_edit::VERSION + 1;
        [
            ("A.CR3", format!(r#"{{"current": {{"version": {newer}}}}}"#)),
            ("B.CR3", "{ not json".to_string()),
        ]
    }

    /// A frame the index has no row for, whose `.gcd` will not read:
    /// held as a frame standing in from its row is, and never written
    /// over, however its meta is set. Before, it was listed with the
    /// default edit as its own, and the next save wrote that over the
    /// file.
    #[test]
    fn a_sidecar_from_disk_that_will_not_read_is_never_written_over() {
        let dir = scratch_dir("unreadable-from-disk");
        for (name, body) in bodies() {
            let raw = dir.join(name);
            std::fs::write(&raw, b"raw").unwrap();
            let gcd = greycard_edit::Sidecar::path_for(&raw);
            std::fs::write(&gcd, &body).unwrap();

            let held = bring(
                std::slice::from_ref(&raw),
                &[None],
                Some(greycard_edit::Placement::Beside),
                &Default::default(),
                None,
                greycard_edit_io::on_disk::frame_shape,
                false,
            )
            .remove(0);
            assert!(!held.from_row.read, "{name}");
            assert!(held.from_row.unread.is_some(), "{name}");

            let app = window(1);
            let (state, _worker) = state_for(&app, vec![raw.clone()]);
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            st.sidecars[0] = held.sidecar;
            st.from_row[0] = held.from_row;
            assert!(!crate::sidecars::file_writable(&st, 0), "{name}");
            st.sidecars[0].meta.rating = 3;
            crate::sidecars::write_file(&mut st, 0);
            assert_eq!(std::fs::read_to_string(&gcd).unwrap(), body, "{name}");
        }
        remove_dir_retry(&dir);
    }

    /// `n` raws their camera rated 3, none read, with no row, under a
    /// scratch folder named for `what`; the window over them, sidecars
    /// on.
    fn rated_never_read(
        what: &str,
        n: usize,
    ) -> (
        crate::testing::Scratch,
        Vec<PathBuf>,
        App,
        Rc<crate::Shared>,
        Rc<Worker>,
    ) {
        rated_in(
            what,
            n,
            Some(&greycard_library::fixture::camera_packet("3")),
        )
    }

    /// [`rated_never_read`] with `packet` as each raw's camera XMP, none for none.
    fn rated_in(
        what: &str,
        n: usize,
        packet: Option<&[u8]>,
    ) -> (
        crate::testing::Scratch,
        Vec<PathBuf>,
        App,
        Rc<crate::Shared>,
        Rc<Worker>,
    ) {
        let dir = scratch_dir(what);
        let rated = greycard_library::fixture::Rated { packet, tag: None };
        let raws: Vec<PathBuf> = (0..n)
            .map(|i| dir.join(format!("IMG_{i:04}.dng")))
            .collect();
        for raw in &raws {
            greycard_library::fixture::write_rated_dng(raw, (320, 240), &rated);
        }
        let app = window(n);
        let (state, worker) = state_for(&app, raws.clone());
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            for row in &mut st.from_row {
                *row = FromRow {
                    read: false,
                    ..FromRow::read()
                };
            }
        }
        (dir, raws, app, state, worker)
    }

    fn meta_on_disk(raw: &Path) -> greycard_edit::meta::Meta {
        Sidecar::load_as_file(raw).unwrap().unwrap().meta
    }

    /// Keys on raws their camera rated, never read and with no row: the
    /// load of each sidecar reads its raw's head once and lays the
    /// stars, as read, so the first `.gcd` has them. A rating given
    /// stands.
    #[test]
    fn a_key_on_a_frame_never_read_writes_the_camera_s_stars_in_its_first_gcd() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        use greycard_edit::meta::{Change, Label};
        let (dir, raws, app, state, _worker) = rated_never_read("first-gcd-stars", 2);
        let mut st = state.borrow_mut();
        watch_reads_under(&dir, Duration::ZERO);
        assert!(load_file(&mut st, &app, 0) && load_file(&mut st, &app, 1));
        let loaded: Vec<u64> = raws.iter().map(|r| reads_of(r)).collect();
        let shown = st.sidecars[0].meta.rating;
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Label(Label::Green));
        crate::panel::browser::set_meta(&mut st, &app, &[1], Change::Rating(1));
        let read: Vec<u64> = raws.iter().map(|r| reads_of(r)).collect();
        unwatch_reads_under(&dir);
        let a = meta_on_disk(&raws[0]);
        let b = meta_on_disk(&raws[1]).rating;
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!(loaded, [1, 1], "one head read at each load");
        assert_eq!(shown, 3, "laid at the load");
        assert_eq!(read, [1, 1], "none at the save");
        assert_eq!((a.rating, a.label), (3, Label::Green), "the first .gcd");
        assert_eq!(b, 1, "the rating given stands");
    }

    /// Another writer saves the frame's `.gcd` with the rating cleared,
    /// after the window laid the camera's stars: read again, the 0
    /// stands, in the window and on disk.
    #[test]
    fn another_writer_s_cleared_rating_stands_over_the_stars() {
        let (dir, raws, app, state, _worker) = rated_never_read("stars-after-gcd", 1);
        let mut st = state.borrow_mut();
        assert!(load_file(&mut st, &app, 0));
        assert_eq!(st.sidecars[0].meta.rating, 3);
        let mut other = greycard_edit_io::on_disk::load_sidecar_said(
            &raws[0],
            Some(greycard_edit::Placement::Beside),
            &Default::default(),
            greycard_edit_io::on_disk::frame_shape,
            greycard_edit_io::on_disk::Lift::Read,
        )
        .0;
        assert_eq!(other.meta.rating, 3);
        other.meta.set_rating(0);
        other
            .save_checked_said(
                &raws[0],
                greycard_edit::Placement::Beside,
                &greycard_edit::sync::Stamp::now(),
            )
            .unwrap();
        assert!(reread_file(&mut st, &app, 0));
        let held = st.sidecars[0].meta.rating;
        crate::sidecars::write_file(&mut st, 0);
        let on_disk = meta_on_disk(&raws[0]).rating;
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!((held, on_disk), (0, 0), "the cleared rating stands");
    }

    /// A key on forty frames never read goes as one batch: their loads
    /// lay the stars, and every first `.gcd` the batch writes has them.
    #[test]
    fn a_batch_key_on_frames_never_read_writes_every_first_gcd_with_the_stars() {
        use greycard_edit::meta::{Change, Label};
        let (dir, raws, app, state, _worker) = rated_never_read("batch-stars", 40);
        let mut st = state.borrow_mut();
        let all: Vec<usize> = (0..raws.len()).collect();
        crate::panel::browser::set_meta(&mut st, &app, &all, Change::Label(Label::Green));
        assert!(crate::panel::saves::finish(&mut st, None));
        let on_disk: Vec<(u8, Label)> = raws
            .iter()
            .map(|r| {
                let m = meta_on_disk(r);
                (m.rating, m.label)
            })
            .collect();
        let held: Vec<u8> = all.iter().map(|&f| st.sidecars[f].meta.rating).collect();
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!(on_disk, vec![(3, Label::Green); 40]);
        assert_eq!(held, vec![3; 40]);
    }

    /// An action on frames the index has rows for, read with their
    /// camera's stars (`camera_stars`), reads no raw; on as many frames of
    /// a folder the index never saw, with no `.gcd`, each raw's head is
    /// read once, at its load, and a second action reads none.
    #[test]
    fn an_action_reads_a_raw_s_head_only_for_a_frame_no_row_says() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        use greycard_edit::meta::{Change, Label};
        const N: usize = 100;
        let reads = |raws: &[PathBuf]| raws.iter().map(|r| reads_of(r)).sum::<u64>();
        // Indexed: every frame stands in from its row.
        let (dir, raws, app, state, _worker) = rated_never_read("count-indexed", N);
        let mut lib = greycard_library::Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut |_| {}).unwrap();
        let indexed = {
            let mut st = state.borrow_mut();
            let rows = lib.rows_of_with(&raws, &mut |p| p.to_path_buf()).unwrap();
            for (i, (raw, row)) in raws.iter().zip(rows).enumerate() {
                let row = row.unwrap();
                assert_eq!((row.camera_stars, row.meta.rating), (Some(3), 3));
                let held = from_row(raw, &row, true, &Default::default());
                st.sidecars[i] = held.sidecar;
                st.from_row[i] = held.from_row;
            }
            watch_reads_under(&dir, Duration::ZERO);
            let all: Vec<usize> = (0..N).collect();
            crate::panel::browser::set_meta(&mut st, &app, &all, Change::Label(Label::Green));
            assert!(crate::panel::saves::finish(&mut st, None));
            let ratings: Vec<u8> = raws.iter().map(|r| meta_on_disk(r).rating).collect();
            assert_eq!(ratings, vec![3; N], "the row's stars in each first .gcd");
            reads(&raws)
        };
        unwatch_reads_under(&dir);
        drop((state, app));
        remove_dir_retry(&dir);
        // Never indexed.
        let (dir, raws, app, state, _worker) = rated_never_read("count-unindexed", N);
        let mut st = state.borrow_mut();
        watch_reads_under(&dir, Duration::ZERO);
        let all: Vec<usize> = (0..N).collect();
        crate::panel::browser::set_meta(&mut st, &app, &all, Change::Label(Label::Green));
        assert!(crate::panel::saves::finish(&mut st, None));
        let first = reads(&raws);
        let each: Vec<u64> = raws.iter().map(|r| reads_of(r)).collect();
        crate::panel::browser::set_meta(&mut st, &app, &all, Change::Label(Label::Red));
        assert!(crate::panel::saves::finish(&mut st, None));
        let second = reads(&raws) - first;
        unwatch_reads_under(&dir);
        let ratings: Vec<u8> = raws.iter().map(|r| meta_on_disk(r).rating).collect();
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!(indexed, 0, "no raw read for frames the index read");
        assert!(each.iter().all(|&n| n == 1), "{each:?}");
        assert_eq!((first, second), (N as u64, 0));
        assert_eq!(ratings, vec![3; N]);
    }

    /// A label on every frame of a folder the index never saw goes as a
    /// batch; a rating on one of them while it is out is saved by the
    /// writer, waits on no batch, and is what lands.
    #[test]
    fn a_rating_after_a_label_on_an_unindexed_folder_waits_on_no_batch() {
        use crate::panel::saves::{finish, out, tests::HOLD, tests::wait_moved};
        use greycard_edit::meta::{Change, Label};
        let (dir, raws, app, state, _worker) = rated_never_read("no-wait", 6);
        HOLD.set(true);
        let mut st = state.borrow_mut();
        let all: Vec<usize> = (0..raws.len()).collect();
        crate::panel::browser::set_meta(&mut st, &app, &all, Change::Label(Label::Green));
        wait_moved(&st);
        let before = out(&st);
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Rating(2));
        let after = out(&st);
        let saved_here = st.sidecars[0].meta.clone();
        HOLD.set(false);
        assert!(finish(&mut st, None));
        let on_disk = meta_on_disk(&raws[0]);
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!((before, after), (true, true), "the batch left out");
        assert_eq!((saved_here.rating, saved_here.label), (2, Label::Green));
        assert_eq!((on_disk.rating, on_disk.label), (2, Label::Green));
    }

    /// A key, then the window gone before its save lands: the `.gcd` the
    /// saver wrote has the stars the load laid.
    #[test]
    fn a_key_then_the_window_gone_leaves_the_stars_in_the_gcd() {
        use greycard_edit::meta::{Change, Label};
        let (dir, raws, app, state, worker) = rated_never_read("window-gone", 1);
        crate::panel::saves::tests::HOLD.set(true);
        {
            let mut st = state.borrow_mut();
            crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Label(Label::Green));
            crate::panel::saves::tests::wait_moved(&st);
        }
        crate::panel::saves::tests::HOLD.set(false);
        drop((state, worker, app));
        let m = meta_on_disk(&raws[0]);
        remove_dir_retry(&dir);
        assert_eq!((m.rating, m.label), (3, Label::Green));
    }

    /// A key, then the frame moved before its save landed (a reject, out
    /// to the rejects folder): the `.gcd` that goes with the frame has
    /// the stars.
    #[test]
    fn a_move_between_the_key_and_its_save_keeps_the_stars() {
        use greycard_edit::meta::{Change, Flag};
        let (dir, raws, app, state, worker) = rated_never_read("moved-stars", 2);
        crate::panel::saves::tests::HOLD.set(true);
        let mut st = state.borrow_mut();
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Flag(Flag::Reject));
        crate::panel::saves::tests::HOLD.set(false);
        crate::panel::cull::move_rejects(&mut st, &app, &worker);
        let moved = greycard_ui::cull::rejects_dir(&dir).join(raws[0].file_name().unwrap());
        let found = Sidecar::find(&moved).is_some();
        let rating = found.then(|| meta_on_disk(&moved).rating);
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!(rating, Some(3), "{}", moved.display());
    }

    /// A label set on a frame never read, then undone: the stars the
    /// load laid stay, and the label goes back.
    #[test]
    fn an_undo_of_a_key_keeps_the_stars_the_load_laid() {
        use greycard_edit::meta::{Change, Label};
        let (dir, raws, app, state, worker) = rated_never_read("undo-stars", 1);
        let mut st = state.borrow_mut();
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Label(Label::Green));
        assert_eq!(st.sidecars[0].meta.rating, 3);
        let _ = crate::panel::browser::step_tags_at(&mut st, &app, &worker, true, None);
        let held = (st.sidecars[0].meta.rating, st.sidecars[0].meta.label);
        assert!(crate::panel::saves::finish(&mut st, None));
        let m = meta_on_disk(&raws[0]);
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!(held, (3, Label::None), "the label taken back");
        assert_eq!((m.rating, m.label), (3, Label::None));
    }

    /// A label on two frames never read goes as a batch; before it
    /// lands, a rating is given to one. The rating stands, on disk and
    /// in the window, and the other keeps the camera's stars.
    #[test]
    fn a_rating_given_while_a_batch_is_out_stands() {
        use greycard_edit::meta::{Change, Label};
        let (dir, raws, app, state, _worker) = rated_never_read("rate-mid-batch", 2);
        crate::panel::saves::tests::HOLD.set(true);
        let mut st = state.borrow_mut();
        crate::panel::browser::set_meta(&mut st, &app, &[0, 1], Change::Label(Label::Green));
        crate::panel::saves::tests::wait_moved(&st);
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Rating(2));
        crate::panel::saves::tests::HOLD.set(false);
        assert!(crate::panel::saves::finish(&mut st, None));
        let held = (st.sidecars[0].meta.rating, st.sidecars[1].meta.rating);
        let (a, b) = (meta_on_disk(&raws[0]), meta_on_disk(&raws[1]));
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!(held, (2, 3));
        assert_eq!((a.rating, a.label, b.rating), (2, Label::Green, 3));
    }

    /// As above, the 0 key pressed instead: the frame shows the stars
    /// the load laid, so the 0 is a change, written, and window and
    /// disk agree.
    #[test]
    fn a_clear_given_while_a_batch_is_out_is_written() {
        use greycard_edit::meta::{Change, Label};
        let (dir, raws, app, state, _worker) = rated_never_read("clear-mid-batch", 2);
        crate::panel::saves::tests::HOLD.set(true);
        let mut st = state.borrow_mut();
        crate::panel::browser::set_meta(&mut st, &app, &[0, 1], Change::Label(Label::Green));
        crate::panel::saves::tests::wait_moved(&st);
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Rating(0));
        crate::panel::saves::tests::HOLD.set(false);
        assert!(crate::panel::saves::finish(&mut st, None));
        let held = (st.sidecars[0].meta.rating, st.sidecars[1].meta.rating);
        let on_disk = (meta_on_disk(&raws[0]).rating, meta_on_disk(&raws[1]).rating);
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!((held, on_disk), ((0, 3), (0, 3)));
    }

    /// The 0 key on a frame whose camera rated it 3 (finding 6.3): the
    /// load laid the 3, so the 0 is a change, written; read again, the
    /// frame still says 0.
    #[test]
    fn a_zero_over_the_camera_s_stars_holds_across_a_reread() {
        use greycard_edit::meta::Change;
        let (dir, raws, app, state, _worker) = rated_never_read("zero-then-stars", 1);
        let mut st = state.borrow_mut();
        assert!(load_file(&mut st, &app, 0));
        assert_eq!(st.sidecars[0].meta.rating, 3);
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Rating(0));
        let shown = st.sidecars[0].meta.rating;
        assert!(reread_file(&mut st, &app, 0));
        let again = st.sidecars[0].meta.rating;
        let on_disk = meta_on_disk(&raws[0]).rating;
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!((shown, again, on_disk), (0, 0, 0));
    }

    /// The first key on a frame its camera rated is a rating, then
    /// undone: the frame goes back to the camera's stars the load laid,
    /// as master's undo goes back to any earlier rating, stamped as the
    /// user's. A redo gives the rating again.
    #[test]
    fn an_undo_of_the_first_rating_given_goes_back_to_the_camera_s_stars() {
        use greycard_edit::meta::Change;
        let (dir, raws, app, state, worker) = rated_never_read("undo-first-rating", 1);
        let mut st = state.borrow_mut();
        assert!(load_file(&mut st, &app, 0));
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Rating(4));
        assert_eq!(meta_on_disk(&raws[0]).rating, 4);
        let _ = crate::panel::browser::step_tags_at(&mut st, &app, &worker, true, None);
        let undone = (st.sidecars[0].meta.rating, meta_on_disk(&raws[0]).rating);
        let rating_at = Sidecar::load_as_file(&raws[0])
            .unwrap()
            .unwrap()
            .meta_at
            .rating;
        let _ = crate::panel::browser::step_tags_at(&mut st, &app, &worker, false, None);
        let redone = (st.sidecars[0].meta.rating, meta_on_disk(&raws[0]).rating);
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!(undone, (3, 3), "the undo");
        let mut four = greycard_edit::meta::Facts::default();
        four.meta.set_rating(4);
        assert!(!rating_at.rev.is_empty(), "the undo stamped");
        assert_eq!(
            rating_at.was,
            greycard_edit::meta::Field::Rating.value_hash(&four),
            "as replacing the 4"
        );
        assert_eq!(redone, (4, 4), "the redo");
    }

    /// `--preset` at launch on a raw its camera rated and the index has
    /// no row for: the launch's read lays the stars, and the preset's
    /// save writes the first `.gcd` with them.
    #[test]
    fn a_preset_at_launch_keeps_the_camera_s_stars() {
        let (dir, raws, app, state, _worker) = rated_never_read("preset-at-launch", 1);
        let mut st = state.borrow_mut();
        assert!(load_file(&mut st, &app, 0));
        let mut edit = greycard_edit::Edit::default();
        edit.light.exposure = 0.5;
        let preset =
            greycard_edit::Preset::from_edit("Faded film", &edit, &[greycard_edit::Section::Light]);
        let st = &mut *st;
        assert!(crate::panel::startup::preset_at_start(
            &mut st.sidecars[0],
            None,
            &st.files[0],
            &preset,
            Some(greycard_edit::Placement::Beside),
        ));
        let on_disk = meta_on_disk(&raws[0]).rating;
        remove_dir_retry(&dir);
        assert_eq!(on_disk, 3, "the first .gcd has {on_disk}");
    }

    /// A single save of a frame its camera rated and never saved is done
    /// with the stars once the quit's bounded wait for the saves out
    /// returns, as the hook at a Mac's Quit (which ends the process in
    /// the loop) relies on: the save itself is the writer's.
    #[test]
    fn a_single_first_save_is_done_by_the_quits_wait() {
        let (dir, raws, app, state, _worker) = rated_never_read("single-first-save", 1);
        crate::panel::saves::tests::HOLD.set(true);
        let mut st = state.borrow_mut();
        assert!(load_file(&mut st, &app, 0));
        let mut e = greycard_edit::Edit::default();
        e.light.exposure = 0.5;
        st.sidecars[0].record(e);
        assert!(crate::sidecars::save_file(&mut st, 0));
        let landed = crate::panel::saves::finish(&mut st, Some(crate::sync::QUIT_WRITE_WAIT));
        let out = crate::panel::saves::out(&st);
        let on_disk = Sidecar::find(&raws[0]).map(|_| meta_on_disk(&raws[0]).rating);
        crate::panel::saves::tests::HOLD.set(false);
        drop(st);
        remove_dir_retry(&dir);
        assert!(landed && !out, "the save is still on the writer");
        assert_eq!(on_disk, Some(3));
    }

    /// The raw cannot be read when its sidecar is loaded (no
    /// permission): the frame loads with no stars, and a load once the
    /// raw reads again, its `.gcd` not yet written, lays them. A key
    /// pressed while it would not read writes the `.gcd` as master
    /// does, rating 0 with no time on it.
    #[cfg(unix)]
    #[test]
    fn a_raw_unreadable_at_its_load_loads_unrated_and_is_read_again() {
        use greycard_edit::meta::{Change, Label};
        use std::os::unix::fs::PermissionsExt;
        let (dir, raws, app, state, _worker) = rated_never_read("unreadable-at-load", 2);
        let mut st = state.borrow_mut();
        let mode =
            |raw: &Path, m| std::fs::set_permissions(raw, std::fs::Permissions::from_mode(m));
        for raw in &raws {
            mode(raw, 0o000).unwrap();
        }
        assert!(load_file(&mut st, &app, 0) && load_file(&mut st, &app, 1));
        let unread = (st.sidecars[0].meta.rating, st.sidecars[1].meta.rating);
        crate::panel::browser::set_meta(&mut st, &app, &[1], Change::Label(Label::Green));
        for raw in &raws {
            mode(raw, 0o644).unwrap();
        }
        assert!(reread_file(&mut st, &app, 0));
        let again = st.sidecars[0].meta.rating;
        let written = Sidecar::load_as_file(&raws[1]).unwrap().unwrap();
        let first = (
            written.meta.rating,
            written.meta.label,
            written.meta_at.rating.is_unset(),
        );
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!(unread, (0, 0), "loaded with none");
        assert_eq!(again, 3, "read again at the next load");
        assert_eq!(first, (0, Label::Green, true), "as master writes it");
    }

    /// The folder is away (an unmounted share) when a key is pressed on
    /// a frame loaded with its stars: the save fails and writes nothing,
    /// and the save made once the folder is back has the stars.
    #[test]
    fn a_first_save_that_failed_with_the_share_away_keeps_the_stars() {
        use greycard_edit::meta::{Change, Label};
        let (dir, raws, app, state, _worker) = rated_never_read("share-away", 1);
        let away = dir.with_extension("away");
        let mut st = state.borrow_mut();
        assert!(load_file(&mut st, &app, 0));
        greycard_core::testing::rename_retry(&dir, &away);
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Label(Label::Green));
        let failed = Sidecar::find(&raws[0]).is_none();
        greycard_core::testing::rename_retry(&away, &dir);
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Label(Label::Red));
        let held = st.sidecars[0].meta.rating;
        let m = meta_on_disk(&raws[0]);
        drop(st);
        remove_dir_retry(&dir);
        assert!(failed, "the save with the share away wrote nothing");
        assert_eq!((held, m.rating, m.label), (3, 3, Label::Red));
    }

    /// Two batches on the same frames never read, the second before the
    /// first lands: the second's revisions go on from the first's, as on
    /// master, so nothing is kept aside as another writer's.
    #[test]
    fn a_second_batch_before_the_first_lands_keeps_nothing_aside() {
        use crate::panel::saves::{finish, tests::HOLD, tests::wait_moved};
        use greycard_edit::meta::{Change, Label};
        for (what, packet) in [
            (
                "two-batches",
                Some(greycard_library::fixture::camera_packet("3")),
            ),
            ("two-batches-unrated", None),
        ] {
            let (dir, raws, app, state, _worker) = rated_in(what, 2, packet.as_deref());
            HOLD.set(true);
            let mut st = state.borrow_mut();
            crate::panel::browser::set_meta(&mut st, &app, &[0, 1], Change::Label(Label::Green));
            wait_moved(&st);
            crate::panel::browser::set_meta(&mut st, &app, &[0, 1], Change::Label(Label::Red));
            wait_moved(&st);
            HOLD.set(false);
            assert!(finish(&mut st, None));
            let labels: Vec<Label> = raws.iter().map(|r| meta_on_disk(r).label).collect();
            drop(st);
            let extra = kept_aside(&dir);
            remove_dir_retry(&dir);
            assert_eq!(labels, vec![Label::Red; 2], "{what}");
            assert_eq!(extra, Vec::<String>::new(), "{what}: nothing kept aside");
        }
    }

    /// Every file under `dir`, at any depth, that is neither a raw nor a
    /// `.gcd`: what a save kept aside.
    fn kept_aside(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut todo = vec![dir.to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    todo.push(p);
                } else {
                    let n = e.file_name().to_string_lossy().into_owned();
                    if !n.ends_with(".dng") && !n.ends_with(".gcd") {
                        out.push(n);
                    }
                }
            }
        }
        out.sort();
        out
    }

    /// Sidecars off: nothing is read beside a raw, but the camera's stars
    /// are, read from the raw's head for a frame no row knows, so the
    /// window shows what a search on the rating finds (an indexed frame:
    /// `with_sidecars_off_an_indexed_frame_shows_the_camera_s_stars`).
    #[test]
    fn with_sidecars_off_the_window_shows_the_camera_s_stars() {
        let (dir, raws, app, state, _worker) = rated_never_read("sidecars-off", 2);
        let mut st = state.borrow_mut();
        st.window.write_sidecars = false;
        assert!(load_file(&mut st, &app, 0));
        let read = st.sidecars[0].meta.rating;
        let written = raws.iter().any(|r| Sidecar::find(r).is_some());
        drop(st);
        remove_dir_retry(&dir);
        assert_eq!(read, 3);
        assert!(!written, "nothing written with sidecars off");
    }

    /// A frame already loaded whose `.gcd` turned unreadable before a
    /// read again (another writer's, as the Lightroom import's): the
    /// read is not taken, the frame keeps what it held and is held,
    /// and nothing is written over the file.
    #[test]
    fn a_loaded_frame_read_again_unreadable_is_held() {
        let dir = scratch_dir("unreadable-reread");
        for (name, body) in bodies() {
            let raw = dir.join(name);
            std::fs::write(&raw, b"raw").unwrap();
            let gcd = greycard_edit::Sidecar::path_for(&raw);
            let app = window(1);
            let (state, _worker) = state_for(&app, vec![raw.clone()]);
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            st.sidecars[0].meta.rating = 2;
            crate::sidecars::write_file(&mut st, 0);
            assert!(gcd.exists(), "{name}");
            std::fs::write(&gcd, &body).unwrap();

            assert!(!reread_file(&mut st, &app, 0), "{name}");
            assert_eq!(st.sidecars[0].meta.rating, 2, "{name}: what it held");
            assert!(st.from_row[0].unread.is_some(), "{name}");
            assert!(!crate::sidecars::file_writable(&st, 0), "{name}");
            st.sidecars[0].meta.rating = 5;
            crate::sidecars::write_file(&mut st, 0);
            assert_eq!(std::fs::read_to_string(&gcd).unwrap(), body, "{name}");
        }
        remove_dir_retry(&dir);
    }

    /// Frames standing in from rows the index read with the camera's
    /// stars, under the window, as an open of an indexed folder leaves
    /// them.
    fn indexed_frames(
        what: &str,
        n: usize,
        sidecars: bool,
    ) -> (
        crate::testing::Scratch,
        Vec<PathBuf>,
        App,
        Rc<crate::Shared>,
        Rc<Worker>,
    ) {
        let (dir, raws, app, state, worker) = rated_never_read(what, n);
        let mut lib = greycard_library::Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut |_| {}).unwrap();
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = sidecars;
            let rows = lib.rows_of_with(&raws, &mut |p| p.to_path_buf()).unwrap();
            for (i, (raw, row)) in raws.iter().zip(rows).enumerate() {
                let row = row.unwrap();
                assert_eq!((row.camera_stars, row.meta.rating), (Some(3), 3));
                let held = from_row(raw, &row, sidecars, &Default::default());
                st.sidecars[i] = held.sidecar;
                st.from_row[i] = held.from_row;
            }
        }
        (dir, raws, app, state, worker)
    }

    /// Sidecars off: a frame of an indexed folder shows the camera's
    /// stars its row has, as one of a folder never indexed shows those
    /// its head gives (`with_sidecars_off_...`).
    #[test]
    fn with_sidecars_off_an_indexed_frame_shows_the_camera_s_stars() {
        let (dir, _raws, _app, state, _worker) = indexed_frames("off-indexed", 1, false);
        let shown = state.borrow().sidecars[0].meta.rating;
        crate::testing::remove_scratch(state, &dir);
        assert_eq!(shown, 3);
    }

    /// A row summed from a `.gcd` that rated the frame 5 (the camera
    /// says 3), the `.gcd` since deleted: the load lays the camera's 3,
    /// never the row's 5, and with sidecars off the frame shows 3 too.
    #[test]
    fn a_row_rated_by_a_deleted_gcd_lays_only_the_camera_s_stars() {
        let (dir, raws, app, state, _worker) = rated_never_read("deleted-gcd", 1);
        let mut five = Sidecar::default();
        five.meta.set_rating(5);
        five.save(&raws[0]).unwrap();
        let mut lib = greycard_library::Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut |_| {}).unwrap();
        let row = lib
            .rows_of_with(&raws, &mut |p| p.to_path_buf())
            .unwrap()
            .remove(0)
            .unwrap();
        assert_eq!((row.meta.rating, row.camera_stars), (5, Some(3)));
        std::fs::remove_file(Sidecar::find(&raws[0]).unwrap()).unwrap();
        let off = from_row(&raws[0], &row, false, &Default::default())
            .sidecar
            .meta
            .rating;
        let mut st = state.borrow_mut();
        let held = from_row(&raws[0], &row, true, &Default::default());
        st.sidecars[0] = held.sidecar;
        st.from_row[0] = held.from_row;
        assert!(load_file(&mut st, &app, 0));
        let loaded = st.sidecars[0].meta.rating;
        drop(st);
        crate::testing::remove_scratch(state, &dir);
        assert_eq!((loaded, off), (3, 3));
    }

    /// A request (a sync, a reset, an export) over frames
    /// standing in from rows that read the camera's stars reads their
    /// sidecars on the pool: no raw's head is read for them.
    #[test]
    fn a_request_on_indexed_frames_reads_no_raw() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        const N: usize = 8;
        let (dir, raws, app, state, worker) = indexed_frames("request-indexed", N, true);
        watch_reads_under(&dir, Duration::ZERO);
        let keys: Vec<_> = (0..N).map(|i| state.borrow().key_of(i).unwrap()).collect();
        let ran = Rc::new(std::cell::Cell::new(false));
        let r = ran.clone();
        request(
            &state,
            &app,
            &worker,
            keys,
            Scope::File,
            Request::RatingKey,
            Box::new(move |_, _, _, _| r.set(true)),
        );
        land_pending(&state, &app, &worker);
        let reads: u64 = raws.iter().map(|r| reads_of(r)).sum();
        unwatch_reads_under(&dir);
        let shown: Vec<u8> = (0..N)
            .map(|i| state.borrow().sidecars[i].meta.rating)
            .collect();
        crate::testing::remove_scratch(state, &dir);
        assert!(ran.get());
        assert_eq!(shown, vec![3; N]);
        assert_eq!(reads, 0, "a head read for each indexed frame");
    }

    /// A frame its camera rated, opened and left, and the
    /// window's saves finished: no `.gcd` is written, as on master.
    #[test]
    fn an_open_of_a_rated_frame_writes_nothing() {
        let (dir, raws, app, state, _worker) = rated_never_read("open-writes-nothing", 2);
        app.invoke_select(0);
        app.invoke_select(1);
        app.invoke_select(0);
        let shown = {
            let mut st = state.borrow_mut();
            assert!(load_file(&mut st, &app, 0) && load_file(&mut st, &app, 1));
            assert!(crate::panel::saves::finish(&mut st, None));
            (st.sidecars[0].meta.rating, st.sidecars[1].meta.rating)
        };
        let written = raws.iter().any(|r| Sidecar::find(r).is_some());
        let unsaved = !state.borrow().work.unsaved.edits.is_empty();
        crate::testing::remove_scratch(state, &dir);
        assert_eq!(shown, (3, 3));
        assert!(!written && !unsaved);
    }

    /// A DR400 RAF's head whose embedded JPEG carries the camera's XMP
    /// rating `stars`, after its EXIF, as Fujifilm writes it.
    fn rated_dr400(stars: &str) -> Vec<u8> {
        let mut raf = greycard_core::testing::raf::raf_head(Some(1), Some(400), None);
        let packet = greycard_library::fixture::camera_packet(stars);
        let tag = b"http://ns.adobe.com/xap/1.0/\0";
        let sos = raf.len() - 4;
        assert_eq!(raf[sos..], [0xff, 0xda, 0, 2]);
        let mut app1 = vec![0xff, 0xe1];
        app1.extend(((packet.len() + tag.len() + 2) as u16).to_be_bytes());
        app1.extend(tag);
        app1.extend(&packet);
        raf.splice(sos..sos, app1.iter().copied());
        let jpeg = u32::from_be_bytes(raf[88..92].try_into().unwrap()) + app1.len() as u32;
        raf[88..92].copy_from_slice(&jpeg.to_be_bytes());
        raf
    }

    /// One DR400 frame its camera rated 3, no `.gcd`, never indexed: its
    /// load holds the lift and the stars; opening writes nothing; the
    /// first save writes the stars, its line still holding no state
    /// (which every reader lifts); and a save after another writer's
    /// `.gcd` came keeps that writer's rating and the lift.
    #[test]
    fn a_dr400_frame_s_lift_and_camera_stars_both_ride_to_its_first_gcd() {
        use greycard_edit::meta::{Change, Label};
        let dir = scratch_dir("dr400-stars");
        let raws: Vec<PathBuf> = (0..2)
            .map(|i| dir.join(format!("DSCF{i:04}.RAF")))
            .collect();
        for raw in &raws {
            std::fs::write(raw, rated_dr400("3")).unwrap();
        }
        let app = window(2);
        let (state, _worker) = state_for(&app, raws.clone());
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        for row in &mut st.from_row {
            *row = FromRow {
                read: false,
                ..FromRow::read()
            };
        }
        assert!(load_file(&mut st, &app, 0) && load_file(&mut st, &app, 1));
        for (f, s) in st.sidecars.iter().enumerate() {
            assert_eq!((s.current().lift, s.meta.rating), (Some(2.0), 3), "{f}");
            assert!(!s.line.recorded(), "{f}");
        }
        assert!(crate::panel::saves::finish(&mut st, None));
        assert!(
            raws.iter().all(|r| Sidecar::find(r).is_none()),
            "an open writes nothing"
        );
        // The first save: a label.
        crate::panel::browser::set_meta(&mut st, &app, &[0], Change::Label(Label::Green));
        assert!(crate::panel::saves::finish(&mut st, None));
        let first = Sidecar::load_as_file(&raws[0]).unwrap().unwrap();
        // Another writer's `.gcd` for the other frame, rated 1.
        let mut other = greycard_edit_io::on_disk::load_sidecar_said(
            &raws[1],
            Some(greycard_edit::Placement::Beside),
            &Default::default(),
            greycard_edit_io::on_disk::frame_shape,
            Lift::Read,
        )
        .0;
        other.meta.set_rating(1);
        other
            .save_checked_said(
                &raws[1],
                greycard_edit::Placement::Beside,
                &greycard_edit::sync::Stamp::now(),
            )
            .unwrap();
        crate::panel::browser::set_meta(&mut st, &app, &[1], Change::Label(Label::Red));
        assert!(crate::panel::saves::finish(&mut st, None));
        let taken = Sidecar::load_as_file(&raws[1]).unwrap().unwrap();
        let held = (st.sidecars[1].meta.rating, st.sidecars[1].current().lift);
        drop(st);
        crate::testing::remove_scratch(state, &dir);
        assert_eq!((first.meta.rating, first.meta.label), (3, Label::Green));
        assert!(!first.line.recorded(), "a line with no state: read lifted");
        assert_eq!((taken.meta.rating, taken.meta.label), (1, Label::Red));
        assert_eq!(held, (1, Some(2.0)), "their rating, and the lift");
    }

    /// A hundred DR400 frames an index read, each row holding the lift
    /// and the camera's stars: listing them, with sidecars on or off,
    /// reads no raw, nor does an action that loads them all.
    #[test]
    fn indexed_dr400_frames_list_and_load_reading_no_raw() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        use greycard_edit::meta::{Change, Label};
        const N: usize = 100;
        let dir = scratch_dir("dr400-indexed");
        let raws: Vec<PathBuf> = (0..N)
            .map(|i| dir.join(format!("DSCF{i:04}.RAF")))
            .collect();
        for raw in &raws {
            std::fs::write(raw, rated_dr400("3")).unwrap();
        }
        let mut lib = greycard_library::Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut |_| {}).unwrap();
        let mut rows = lib.rows_of_with(&raws, &mut |p| p.to_path_buf()).unwrap();
        for row in &mut rows {
            let row = row.as_mut().unwrap();
            assert_eq!((row.camera_stars, row.meta.rating), (Some(3), 3));
            // The lift as a pass reads it into the row: this head is
            // too bare for the probe that gives a new row its own.
            row.start = Some(greycard_edit::baseline::FrameStart::lifted(Some(2.0)));
        }
        let app = window(N);
        let (state, _worker) = state_for(&app, raws.clone());
        let heads = greycard_core::decode::lift_heads_read_under(&dir);
        watch_reads_under(&dir, Duration::ZERO);
        let fresh = &Default::default();
        let shape = greycard_edit_io::on_disk::frame_shape;
        let off = bring(&raws, &rows, None, fresh, None, shape, false);
        let beside = Some(greycard_edit::Placement::Beside);
        let held = bring(&raws, &rows, beside, fresh, None, shape, false);
        let listed = raws.iter().map(|r| reads_of(r)).sum::<u64>();
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        for (i, h) in held.into_iter().enumerate() {
            st.sidecars[i] = h.sidecar;
            st.from_row[i] = h.from_row;
        }
        let all: Vec<usize> = (0..N).collect();
        // Loaded for an action, each with what its row knows.
        assert_eq!(load_frames(&mut st, &app, &all), all);
        assert!(st.from_row.iter().all(|r| r.read), "all loaded");
        crate::panel::browser::set_meta(&mut st, &app, &all, Change::Label(Label::Green));
        assert!(crate::panel::saves::finish(&mut st, None));
        let acted = raws.iter().map(|r| reads_of(r)).sum::<u64>() - listed;
        unwatch_reads_under(&dir);
        let lift_heads = greycard_core::decode::lift_heads_read_under(&dir) - heads;
        let shown: Vec<(u8, Option<f32>)> = st
            .sidecars
            .iter()
            .map(|s| (s.meta.rating, s.current().lift))
            .collect();
        let off: Vec<(u8, Option<f32>)> = off
            .iter()
            .map(|h| (h.sidecar.meta.rating, h.sidecar.current().lift))
            .collect();
        let first = Sidecar::load_as_file(&raws[0]).unwrap().unwrap();
        drop(st);
        crate::testing::remove_scratch(state, &dir);
        assert_eq!((listed, acted, lift_heads), (0, 0, 0), "no raw read");
        assert_eq!(off, vec![(3, Some(2.0)); N], "sidecars off");
        assert_eq!(shown, vec![(3, Some(2.0)); N]);
        assert_eq!(first.meta.rating, 3);
    }
}

#[cfg(test)]
mod camera_frames {
    use super::*;
    use greycard_core::raw::Orientation;
    use std::path::PathBuf;

    fn row(camera_frame: Option<Option<greycard_core::raw::CameraFrame>>) -> RowMeta {
        RowMeta {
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
            versions: Vec::new(),
            taken: None,
            edited_at: None,
            focus: None,
            camera_frame,
            start: None,
            camera_stars: None,
            camera_words: None,
            gps: None,
            gcd: false,
            marks: Default::default(),
            owed: false,
        }
    }

    /// Rows past what one thread compares, taken all at once: each frame
    /// left as taken one at a time, whichever thread's part it is in.
    #[test]
    fn a_long_list_of_rows_is_taken_as_one_by_one() {
        const N: usize = 45_003;
        let files: Vec<PathBuf> = (0..N)
            .map(|i| PathBuf::from(format!("/r/{i}.CR3")))
            .collect();
        let plain = row(None);
        let rows: Vec<(usize, RowMeta)> = (0..N)
            .filter(|i| i % 11 != 0)
            .map(|i| {
                let mut r = plain.clone();
                if i % 977 == 0 || i == N - 1 || i == 1 {
                    r.meta.rating = 1 + (i % 5) as u8;
                    r.edited = i % 2 == 0;
                }
                (i, r)
            })
            .collect();
        let taken = |at_once: bool| {
            let app = crate::testing::window(0);
            let (state, _worker) = crate::testing::state_for(&app, files.clone());
            let mut st = state.borrow_mut();
            for (f, row) in st.from_row.iter_mut().enumerate() {
                if f % 7 != 0 {
                    *row = FromRow::of(&plain);
                }
            }
            let hits: Vec<(usize, &RowMeta)> = rows.iter().map(|(i, r)| (*i, r)).collect();
            let moved = if at_once {
                take_rows(&mut st, &hits)
            } else {
                hits.iter()
                    .fold(false, |m, (i, r)| take_row(&mut st, *i, r) | m)
            };
            let metas: Vec<_> = (0..N).map(|f| st.sidecars[f].meta.clone()).collect();
            (moved, st.from_row.clone(), metas)
        };
        let (a, b) = (taken(true), taken(false));
        assert_eq!(a.0, b.0);
        assert!(a.1 == b.1 && a.2 == b.2);
        assert!(a.2.iter().any(|m| m.rating > 0));
    }

    /// A row that comes to say a frame's camera frame, after the
    /// migration, drops the stand-in's camera picture of it (asked for
    /// again, cut) and marks its cells to ask for their thumbnails again
    /// as they come into view, not all at once: one out of view stays
    /// marked until it is shown.
    #[test]
    fn a_frame_told_its_camera_frame_asks_again_as_it_is_shown() {
        let dir = crate::testing::scratch_dir("rows-reframed");
        let files: Vec<PathBuf> = (0..3)
            .map(|i| {
                let p = dir.join(format!("P000000{i}.ORF"));
                std::fs::write(&p, b"not a raw").unwrap();
                p
            })
            .collect();
        let app = crate::testing::window(files.len());
        let (state, worker) = crate::testing::state_for(&app, files.clone());
        let mut st = state.borrow_mut();
        st.views.thumb_made[..3].fill(256);
        let mut hold = crate::panel::cull::Cull::new("".into(), 1024);
        hold.cache.insert(
            2,
            Arc::new(crate::cull::Preview::new(4, 3, vec![0; 48], (4, 3), false)),
        );
        st.culling.hold = Some(hold);
        st.views.strip_shown = Some((0, 0));
        let frame = greycard_core::testing::three_two_frame(Orientation::Normal);
        apply_row(&mut st, 2, &row(Some(Some(frame))));
        assert!(st.views.reframed.contains(&files[2]), "marked, out of view");
        assert!(
            st.culling.hold.as_ref().unwrap().cache.get(2).is_none(),
            "the stand-in's camera picture goes, to come back cut"
        );
        // Told the same again: nothing moves.
        st.views.reframed.clear();
        apply_row(&mut st, 2, &row(Some(Some(frame))));
        assert!(st.views.reframed.is_empty());
        // Shown: asked, and off the list.
        st.views.reframed.insert(files[2].clone());
        ask_reframed(&mut st, &worker, 0, 1);
        assert!(
            st.views.reframed.contains(&files[2]),
            "rows 0 and 1 are others"
        );
        ask_reframed(&mut st, &worker, 2, 2);
        assert!(st.views.reframed.is_empty());
        drop(st);
        crate::edited_pictures::forget_camera(&files[2]);
        crate::testing::remove_scratch(state, &dir);
    }

    /// The shape of a frame whose camera frame is not known yet is never
    /// read off a picture that may be cut to it: it waits. Known framed,
    /// it is the area's; known whole, a picture still says nothing of it
    /// (§724), and with no header to read it waits.
    #[test]
    fn a_frames_aspect_waits_rather_than_read_a_cut_picture() {
        let dir = crate::testing::scratch_dir("rows-aspect-unknown");
        let raw = dir.join("P0000001.ORF");
        std::fs::write(&raw, b"not a raw").unwrap();
        let app = crate::testing::window(1);
        let (state, _worker) = crate::testing::state_for(&app, vec![raw.clone()]);
        let mut st = state.borrow_mut();
        st.views.thumb_base[0] = Some((300, 200, vec![0; 300 * 200 * 3]));
        crate::edited_pictures::forget_camera(&raw);
        assert_eq!(crate::panel::browser::frame_aspect(&mut st, 0), None);
        let frame = greycard_core::testing::three_two_frame(Orientation::Normal);
        crate::edited_pictures::note_camera(&raw, Some(frame));
        let a = crate::panel::browser::frame_aspect(&mut st, 0).unwrap();
        assert!((a - 5184.0 / 3888.0).abs() < 1e-4, "{a}");
        crate::edited_pictures::note_camera(&raw, None);
        assert_eq!(crate::panel::browser::frame_aspect(&mut st, 0), None);
        drop(st);
        crate::edited_pictures::forget_camera(&raw);
        crate::testing::remove_scratch(state, &dir);
    }
}

#[cfg(test)]
mod gate {
    use super::*;

    /// The mosaics read on the window's thread go through a full gate
    /// on the buffers a file's length: the window never waits there.
    #[test]
    fn the_window_s_mosaics_go_through_a_full_gate() {
        let dir = crate::testing::scratch_dir("mosaics-full-gate");
        let raw = dir.join("A.CR3");
        std::fs::write(&raw, b"no mosaic in here").unwrap();
        let held = greycard_core::decode::hold_budget();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let found = read_mosaics_here(vec![Wanted::Mosaic(raw)]);
            let _ = tx.send(found.len());
        });
        let through = rx.recv_timeout(Duration::from_secs(5));
        drop(held);
        assert_eq!(through.ok(), Some(1), "waited at the gate");
        crate::testing::remove_dir_retry(&dir);
    }
}
